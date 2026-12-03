//! Exact enclosing-buffer queries without the old 64-registration search cap.
//! A small buffer occurs in a few 4 MiB bins; intervals covering more than
//! 64 bins stay in a separate map. Thus a giant virtual reservation cannot
//! allocate a bin for every cell. The owning registry supplies the old end
//! on removal/replacement and holds the same lock for both maps.
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Key = (u64, usize);
const SHIFT: u32 = 22;
const MOST_BINS: u64 = 64;

#[derive(Default)]
pub(super) struct Index {
    bins: BTreeMap<u64, Bin>,
    wide: BTreeMap<Key, u64>,
}

#[derive(Default)]
struct Bin {
    entries: BTreeMap<Key, u64>,
    lengths: BTreeMap<u64, usize>,
}

impl Bin {
    fn insert(&mut self, key: Key, end: u64) {
        if let Some(old) = self.entries.insert(key, end) { self.forget_length(old - key.0); }
        *self.lengths.entry(end - key.0).or_default() += 1;
    }

    fn forget_length(&mut self, length: u64) {
        if let Some(count) = self.lengths.get_mut(&length) {
            *count -= 1;
            if *count == 0 { self.lengths.remove(&length); }
        }
    }

    fn remove(&mut self, key: Key) {
        if let Some(end) = self.entries.remove(&key) { self.forget_length(end - key.0); }
    }

    fn longest(&self) -> u64 { self.lengths.last_key_value().map_or(0, |(&length, _)| length) }
}

impl Index {
    pub(super) const fn new() -> Self {
        Self { bins: BTreeMap::new(), wide: BTreeMap::new() }
    }

    fn cells(start: u64, end: u64) -> Option<(u64, u64)> {
        (end > start).then(|| (start >> SHIFT, (end - 1) >> SHIFT))
    }

    pub(super) fn insert(&mut self, key: Key, end: u64) {
        let Some((first, last)) = Self::cells(key.0, end) else { return };
        if last - first >= MOST_BINS {
            self.wide.insert(key, end);
        } else {
            for cell in first..=last { self.bins.entry(cell).or_default().insert(key, end); }
        }
    }

    pub(super) fn remove(&mut self, key: Key, end: u64) {
        let Some((first, last)) = Self::cells(key.0, end) else { return };
        if last - first >= MOST_BINS {
            self.wide.remove(&key);
        } else {
            for cell in first..=last {
                let empty = self.bins.get_mut(&cell).is_some_and(|bin| {
                    bin.remove(key);
                    bin.entries.is_empty()
                });
                if empty { self.bins.remove(&cell); }
            }
        }
    }

    /// Same innermost/tied-resource ordering as a complete reverse scan.
    pub(super) fn containing(&self, address: u64, end: u64) -> Option<Key> {
        if end <= address { return None; }
        let last = (address, usize::MAX);
        let local = self.bins.get(&(address >> SHIFT)).and_then(|bin| {
            // No buffer can begin before this and still reach `end`. This
            // avoids walking every preceding small registration for a gap.
            let lower = end.saturating_sub(bin.longest());
            if lower > address { return None; }
            bin.entries.range((lower, 0)..=last).rev().find(|(_, past)| **past >= end).map(|(&key, _)| key)
        });
        let wide = self.wide.range(..=last).rev().find(|(_, past)| **past >= end).map(|(&key, _)| key);
        local.into_iter().chain(wide).max()
    }

    /// Each registration once even when the query crosses several bins.
    pub(super) fn overlapping(&self, address: u64, end: u64) -> Vec<Key> {
        let Some((first, last)) = Self::cells(address, end) else { return Vec::new() };
        let mut found = BTreeSet::new();
        for bin in self.bins.range(first..=last).map(|(_, bin)| bin) {
            let lower = address.saturating_sub(bin.longest());
            for (&key, &past) in bin.entries.range((lower, 0)..(end, 0)) {
                if past > address { found.insert(key); }
            }
        }
        for (&key, &past) in self.wide.range(..(end, 0)) {
            if past > address { found.insert(key); }
        }
        found.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parent_behind_more_than_64_small_registrations_is_found() {
        let mut index = Index::new();
        let mut oracle = BTreeMap::new();
        oracle.insert((0, 1), 1 << 20);
        for i in 1..=180 { oracle.insert((i * 4096, i as usize + 1), i * 4096 + 512); }
        for (&key, &end) in &oracle { index.insert(key, end); }
        let address = 800_000;
        assert!(oracle.range(..=(address, usize::MAX)).rev().take(64).all(|(_, end)| *end < address + 4096));
        assert_eq!(index.containing(address, address + 4096), Some((0, 1)));
        assert_eq!(index.containing((1 << 20) - 1, 1 << 20), Some((0, 1)));
        assert_eq!(index.containing(1 << 20, (1 << 20) + 1), None);
    }

    #[test]
    fn wide_ranges_bound_index_storage_and_keep_ordering() {
        let mut index = Index::new();
        index.insert((0, 1), u64::MAX);
        index.insert((1 << 22, 2), (1 << 22) + 4096);
        index.insert((1 << 22, 3), (1 << 22) + 2048);
        assert_eq!(index.bins.len(), 1);
        assert_eq!(index.wide.len(), 1);
        assert_eq!(index.containing(1 << 22, (1 << 22) + 1024), Some((1 << 22, 3)));
        assert_eq!(index.containing(1 << 22, (1 << 22) + 3000), Some((1 << 22, 2)));
        assert_eq!(index.containing(u64::MAX - 1, u64::MAX), Some((0, 1)));
        assert_eq!(index.overlapping(0, u64::MAX), vec![(0, 1), (1 << 22, 2), (1 << 22, 3)]);
        index.remove((0, 1), u64::MAX);
        index.remove((1 << 22, 2), (1 << 22) + 4096);
        index.remove((1 << 22, 3), (1 << 22) + 2048);
        assert!(index.bins.is_empty() && index.wide.is_empty());
    }

    #[test]
    fn mutations_and_cross_bin_queries_match_complete_interval_oracle() {
        let mut index = Index::new();
        let mut oracle = BTreeMap::new();
        let mut seed = 0x9473_8172_3581_3349u64;
        let mut next = || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed };
        for round in 0..1200 {
            let key = ((next() % 100) << 20, (next() % 24) as usize);
            if let Some(old) = oracle.remove(&key) { index.remove(key, old); }
            if round % 4 != 0 {
                let end = key.0 + next() % (600 << 20) + 1;
                oracle.insert(key, end);
                index.insert(key, end);
            }
            for _ in 0..8 {
                let address = next() % (800 << 20);
                let end = address + next() % (8 << 20) + 1;
                let expected = oracle.range(..=(address, usize::MAX)).rev().find(|(_, past)| **past >= end).map(|(&key, _)| key);
                assert_eq!(index.containing(address, end), expected, "round {round}");
                let expected: Vec<_> = oracle.iter().filter(|(key, past)| key.0 < end && **past > address).map(|(&key, _)| key).collect();
                assert_eq!(index.overlapping(address, end), expected, "round {round}");
            }
        }
        for (key, end) in oracle { index.remove(key, end); }
        assert!(index.bins.is_empty() && index.wide.is_empty());
        index.insert((42, 1), 42);
        assert!(index.containing(42, 43).is_none());
        assert!(index.overlapping(42, 42).is_empty());
    }
}
