//! Stable grouping of compare work. A range used to allocate an index
//! vector even when it was its copy's only range. Keep that first index
//! inline, and bound linear key searches when a submission names many
//! copies. Both group order and the ranges within a group stay unchanged.

use std::collections::HashMap;
use std::hash::BuildHasherDefault;
use super::AddressHash;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Key {
    pub buf_gpu: u64,
    pub before_gpu: u64,
    pub skew: u32,
    pub size: u32,
    pub mode: u32,
}

pub(super) struct Group {
    pub key: Key,
    pub pieces: u64,
    first: usize,
    rest: Vec<usize>,
}

impl Group {
    pub fn len(&self) -> usize { 1 + self.rest.len() }
    pub fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        std::iter::once(self.first).chain(self.rest.iter().copied())
    }
}

pub(super) fn group(input: impl IntoIterator<Item = (Key, u32, usize)>) -> Vec<Group> {
    const LINEAR: usize = 8;
    let mut groups: Vec<Group> = Vec::new();
    let mut index: Option<HashMap<Key, usize, BuildHasherDefault<AddressHash>>> = None;
    for (key, pieces, range) in input {
        let found = match &index {
            Some(index) => index.get(&key).copied(),
            None => groups.iter().position(|g| g.key == key),
        };
        if let Some(at) = found {
            let g = &mut groups[at];
            g.pieces += u64::from(pieces);
            g.rest.push(range);
        } else {
            if let Some(index) = &mut index { index.insert(key, groups.len()); }
            groups.push(Group { key, pieces: u64::from(pieces), first: range, rest: Vec::new() });
            if index.is_none() && groups.len() > LINEAR {
                index = Some(groups.iter().enumerate().map(|(i, g)| (g.key, i)).collect());
            }
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: usize) -> Key {
        Key { buf_gpu: (n / 4) as u64 * 65536, before_gpu: (n / 16) as u64 * 4096, skew: n as u32 % 3, size: 65536 * (1 + n as u32 % 5), mode: n as u32 % 3 }
    }

    fn original(input: &[(Key, u32, usize)]) -> Vec<(Key, u64, Vec<usize>)> {
        let mut groups: Vec<(Key, u64, Vec<usize>)> = Vec::new();
        for &(key, pieces, range) in input {
            if let Some((_, n, indices)) = groups.iter_mut().find(|(k, _, _)| *k == key) {
                *n += u64::from(pieces); indices.push(range);
            } else { groups.push((key, u64::from(pieces), vec![range])); }
        }
        groups
    }

    #[test]
    fn groups_and_ranges_match_the_original_order_across_the_index_transition() {
        let mut random = 31u64;
        for n in 0..512 {
            let input: Vec<_> = (0..n).map(|i| {
                random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
                (key((random >> 32) as usize % (1 + n % 97)), (random >> 16) as u32 % 65537, i)
            }).collect();
            let actual: Vec<_> = group(input.iter().copied()).into_iter().map(|g| {
                assert_eq!(g.len(), g.indices().count());
                (g.key, g.pieces, g.indices().collect::<Vec<_>>())
            }).collect();
            assert_eq!(actual, original(&input));
        }
    }

    #[test]
    fn singleton_groups_keep_no_heap_storage_for_indices() {
        let groups = group((0..128).map(|i| (key(i), u32::MAX, i)));
        assert_eq!(groups.len(), 128);
        assert!(groups.iter().all(|g| g.len() == 1 && g.rest.capacity() == 0 && g.pieces == u64::from(u32::MAX)));
        let same = group((0..128).map(|i| (key(0), u32::MAX, i)));
        assert_eq!(same[0].pieces, 128 * u64::from(u32::MAX));
        assert_eq!(same[0].indices().collect::<Vec<_>>(), (0..128).collect::<Vec<_>>());
    }

    #[test]
    #[ignore = "CPU grouping measurement, no game or GPU needed"]
    fn measure_grouping_work() {
        for (copies, ranges) in [(4, 16), (16, 64), (64, 256), (256, 1024)] {
            let input: Vec<_> = (0..ranges).map(|i| (key(i % copies), 16, i)).collect();
            let mut samples = [Vec::new(), Vec::new()];
            for round in 0..9 {
                for n in 0..2 {
                    let variant = (n + round) % 2;
                    let start = std::time::Instant::now();
                    for _ in 0..1000 {
                        if variant == 0 { std::hint::black_box(original(std::hint::black_box(&input))); }
                        else { std::hint::black_box(group(std::hint::black_box(input.iter().copied()))); }
                    }
                    samples[variant].push(start.elapsed().as_secs_f64() * 1000.0);
                }
            }
            for s in &mut samples { s.sort_by(f64::total_cmp); }
            println!("compare groups copies={copies} ranges={ranges} original_ms={:.3} grouped_ms={:.3}", samples[0][4], samples[1][4]);
        }
    }
}
