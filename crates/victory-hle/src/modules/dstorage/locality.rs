//! Bounded source locality for the HDD, without buffering request payloads.
//!
//! The GDK DirectStorage white paper permits operation reordering while
//! requiring FIFO notifications. We only pick within the first 32 submitted
//! reads of the chosen lane, before its next notification and before an
//! unknown/memory source. Priority and lane byte clocks remain unchanged.
//! Four bypasses force the oldest read next, even under continuous arrivals.
//! Locations describe the actual backing file (including packed redirects),
//! not offsets in unrelated title archives. They are captured at enqueue so
//! selection neither dereferences title pointers nor performs file I/O.

pub(super) const WINDOW: usize = 32;
pub(super) const MAX_BYPASSES: u8 = 4;
const MIN_SAVING: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Location {
    pub file: u64,
    pub offset: u64,
}

/// Index into the still sequence-sorted deque. Removal preserves that order,
/// which `Lane::flush` relies on to find the oldest unfinished read.
pub(super) fn pick(
    last: Option<Location>, bypasses: u8, mark: Option<u64>,
    reads: impl Iterator<Item = (u64, Option<Location>)>,
) -> usize {
    if bypasses >= MAX_BYPASSES { return 0; }
    let Some(last) = last else { return 0; };
    let mut reads = reads.take(WINDOW).enumerate();
    let Some((_, (seq, Some(first)))) = reads.next() else { return 0; };
    if first.file != last.file || mark.is_some_and(|m| seq >= m) { return 0; }
    let original = first.offset.abs_diff(last.offset);
    let (mut best, mut distance) = (0, original);
    for (index, (seq, location)) in reads {
        if mark.is_some_and(|m| seq >= m) { break; }
        let Some(location) = location else { break; };
        if location.file != last.file { break; }
        let next = location.offset.abs_diff(last.offset);
        if next < distance { (best, distance) = (index, next); }
    }
    if original.saturating_sub(distance) >= MIN_SAVING { best } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(offset: u64) -> Option<Location> { Some(Location { file: 1, offset }) }
    fn choose(offsets: &[u64], mark: Option<u64>, bypasses: u8) -> usize {
        pick(at(100), bypasses, mark, offsets.iter().enumerate().map(|(i, &at_)| (i as u64, at(at_))))
    }
    #[test]
    fn nearest_uses_both_directions_and_keeps_ties_in_sequence_order() {
        assert_eq!(choose(&[1_000_000, 90, 110, 2_000_000], None, 0), 1);
        assert_eq!(choose(&[1_000_000, 90, 99, 101], None, 0), 2);
        assert_eq!(choose(&[100, 100], None, 0), 0);
    }
    #[test]
    fn small_savings_and_bypassed_heads_keep_fifo() {
        assert_eq!(choose(&[1000, 100], None, 0), 0);
        assert_eq!(choose(&[1_000_000, 100], None, MAX_BYPASSES), 0);
        assert_eq!(choose(&[1_000_000, 100], Some(1), 0), 0);
        assert_eq!(choose(&[1_000_000, 100], Some(2), 0), 1);
    }
    #[test]
    fn other_files_memory_and_missing_cursor_are_boundaries() {
        let reads = [(0, at(1_000_000)), (1, None), (2, at(100))];
        assert_eq!(pick(at(100), 0, None, reads.into_iter()), 0);
        let reads = [(0, at(1_000_000)), (1, Some(Location { file: 2, offset: 100 })), (2, at(100))];
        assert_eq!(pick(at(100), 0, None, reads.into_iter()), 0);
        assert_eq!(pick(None, 0, None, reads.into_iter()), 0);
        assert_eq!(pick(Some(Location { file: 2, offset: 100 }), 0, None, reads.into_iter()), 0);
    }
    #[test]
    fn lookahead_is_bounded_and_arithmetic_does_not_wrap() {
        let mut offsets = vec![u64::MAX; WINDOW + 1];
        offsets[WINDOW] = 100;
        assert_eq!(choose(&offsets, None, 0), 0);
        offsets[WINDOW - 1] = 100;
        assert_eq!(choose(&offsets, None, 0), WINDOW - 1);
        assert_eq!(pick(at(u64::MAX), 0, None, [(0, at(0)), (1, at(u64::MAX))].into_iter()), 1);
    }
    #[test]
    fn continual_nearby_arrivals_cannot_starve_the_head() {
        let mut queue = std::collections::VecDeque::from([(0, at(1_000_000))]);
        let mut bypasses = 0;
        for seq in 1..=1000 {
            queue.push_back((seq, at(100)));
            let index = pick(at(100), bypasses, None, queue.iter().copied());
            bypasses = if index == 0 { 0 } else { bypasses + 1 };
            let item = queue.remove(index).unwrap();
            if item.0 == 0 { assert!(seq <= u64::from(MAX_BYPASSES) + 1); return; }
        }
        panic!("oldest read starved");
    }
}
