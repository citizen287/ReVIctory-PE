//! Layout of synchronous GPU readbacks from already completed flights.
//!
//! Settling used to fetch and wait once per flight, even though all of their
//! GPU work had finished and no upload runs between their CPU merges. Pack
//! those copies into bounded transfers, retaining plan boundaries for the CPU
//! merge: two plans can name overlapping title bytes and must not merge them
//! concurrently. The queue/fence and title completion order stay unchanged.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Piece {
    pub plan: usize,
    pub range: usize,
    pub lo: usize,
    pub hi: usize,
    pub at: u64,
}

#[derive(Debug)]
pub(super) struct Batch { pub pieces: Vec<Piece>, pub bytes: u64 }

/// Pressure limits new transfer storage. Splitting a buffer we already own
/// saves no memory, but each split adds a queue submission and fence wait.
pub(super) fn budget(join: bool, pressure: bool, capacity: u64) -> usize {
    if !join { usize::MAX }
    else if pressure { capacity.clamp(1 << 20, 16 << 20) as usize }
    else { 16 << 20 }
}

/// Coalesce only adjacent source AND destination bytes of the same buffer.
/// The key identifies the buffer, not a plan/range: CPU merge pieces retain
/// their original boundaries and ordering independently of these GPU copies.
pub(super) fn copies(
    pieces: impl Iterator<Item = (usize, usize, usize, u64)>,
) -> impl Iterator<Item = (usize, usize, usize, u64)> {
    let mut pieces = pieces.peekable();
    std::iter::from_fn(move || {
        let (key, lo, mut hi, at) = pieces.next()?;
        while let Some(&(next_key, next_lo, next_hi, next_at)) = pieces.peek() {
            if key != next_key || hi != next_lo || at.checked_add((hi - lo) as u64) != Some(next_at) { break; }
            hi = next_hi;
            pieces.next();
        }
        Some((key, lo, hi, at))
    })
}

/// Input order and whole piece boundaries are preserved. The merge updates
/// the CPU mirror from the first changed byte to the last *within a piece*;
/// splitting one would change that result for a later overlapping plan.
/// `budget` must hold the largest piece (production pieces are <=64 KiB and
/// allocation stepdown never goes below 64 KiB).
pub(super) fn pack(
    pieces: impl IntoIterator<Item = (usize, usize, usize, usize)>,
    budget: usize,
    join_plans: bool,
) -> Vec<Batch> {
    assert!(budget != 0);
    let mut batches = Vec::new();
    let mut current = Batch { pieces: Vec::new(), bytes: 0 };
    for (plan, range, lo, hi) in pieces {
        if lo >= hi { continue; }
        let n = hi - lo;
        assert!(n <= budget, "fetch budget must hold a complete merge piece");
        if !current.pieces.is_empty() && (current.bytes as usize > budget - n
            || !join_plans && current.pieces.last().is_some_and(|p| p.plan != plan)) {
            batches.push(current);
            current = Batch { pieces: Vec::new(), bytes: 0 };
        }
        current.pieces.push(Piece { plan, range, lo, hi, at: current.bytes });
        current.bytes += n as u64;
    }
    if !current.pieces.is_empty() { batches.push(current); }
    batches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_reuses_capacity_without_allocating_a_larger_batch() {
        assert_eq!(budget(true, true, 0), 1 << 20);
        assert_eq!(budget(true, true, 64 << 10), 1 << 20);
        assert_eq!(budget(true, true, 4 << 20), 4 << 20);
        assert_eq!(budget(true, true, 16 << 20), 16 << 20);
        assert_eq!(budget(true, true, 64 << 20), 16 << 20);
        assert_eq!(budget(true, false, 0), 16 << 20);
        assert_eq!(budget(false, true, 0), usize::MAX);
        let input: Vec<_> = (0..160).map(|i| (i / 16, i, i * 65536, (i + 1) * 65536)).collect();
        let small = pack(input.clone(), budget(true, true, 0), true);
        let reused = pack(input, budget(true, true, 16 << 20), true);
        assert_eq!((small.len(), reused.len()), (10, 1));
        let pieces = |batches: &[Batch]| -> Vec<_> {
            batches.iter().flat_map(|b| b.pieces.iter().map(|p| (p.plan, p.range, p.lo, p.hi))).collect()
        };
        assert_eq!(pieces(&small), pieces(&reused));
    }

    #[test]
    fn adjacent_gpu_copies_preserve_every_source_destination_and_gap() {
        let expand = |input: &[(usize, usize, usize, u64)]| -> Vec<_> {
            input.iter().flat_map(|&(key, lo, hi, at)| (lo..hi).map(move |i| (key, i, at + (i - lo) as u64))).collect()
        };
        let mut seed = 91u64;
        for case in 0..4096 {
            let mut input = Vec::new();
            let (mut key, mut source, mut destination) = (0usize, 3usize, 7u64);
            for i in 0..case % 97 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                match (seed >> 32) % 7 {
                    0 => key = (key + 1) % 3,
                    1 => source += 3,
                    2 => destination += 5,
                    3 => source = source.saturating_sub(7),
                    _ => (),
                }
                let len = 1 + i % 31;
                input.push((key, source, source + len, destination));
                source += len;
                destination += len as u64;
            }
            let merged: Vec<_> = copies(input.iter().copied()).collect();
            assert_eq!(expand(&input), expand(&merged), "case {case}");
            assert!(merged.len() <= input.len());
        }
        let contiguous: Vec<_> = (0..256).map(|i| (7, i * 65536, (i + 1) * 65536, (i * 65536) as u64)).collect();
        assert_eq!(copies(contiguous.into_iter()).collect::<Vec<_>>(), [(7, 0, 16 << 20, 0)]);
        assert_eq!(copies([(1, 0, 4, u64::MAX - 1), (1, 4, 8, 2)].into_iter()).count(), 2);
    }

    fn bytes(batches: &[Batch]) -> Vec<(usize, usize, usize)> {
        let mut out = Vec::new();
        for batch in batches {
            let mut at = 0;
            for p in &batch.pieces {
                assert_eq!(p.at, at);
                assert!(p.lo < p.hi);
                at += (p.hi - p.lo) as u64;
                out.extend((p.lo..p.hi).map(|i| (p.plan, p.range, i)));
            }
            assert_eq!(batch.bytes, at);
        }
        out
    }

    #[test]
    fn combines_flights_but_preserves_overlapping_plan_order() {
        let input = [(0, 0, 10, 20), (0, 1, 40, 50), (1, 2, 15, 25), (2, 3, 0, 16)];
        let joined = pack(input, 128, true);
        let separate = pack(input, 128, false);
        assert_eq!(joined.len(), 1);
        assert_eq!(separate.len(), 3);
        assert_eq!(bytes(&joined), bytes(&separate));
        assert_eq!(joined[0].pieces.chunk_by(|a, b| a.plan == b.plan).map(|g| g.len()).collect::<Vec<_>>(), [2, 1, 1]);
    }

    #[test]
    fn bounded_packing_matches_individual_copies_for_varied_sizes_and_budgets() {
        let mut seed = 17u64;
        let mut next = || { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1); (seed >> 32) as usize };
        for case in 0..4096 {
            let mut input = Vec::new();
            for i in 0..case % 37 {
                let lo = next() % 127;
                input.push((i / 4, i, lo, lo + next() % 129));
            }
            let wanted: Vec<_> = input.iter().flat_map(|&(plan, range, lo, hi)| (lo..hi).map(move |i| (plan, range, i))).collect();
            let budget = 128 + next() % 257;
            for join in [false, true] {
                let batches = pack(input.clone(), budget, join);
                assert!(batches.iter().all(|b| b.bytes <= budget as u64));
                if !join { assert!(batches.iter().all(|b| b.pieces.iter().all(|p| p.plan == b.pieces[0].plan))); }
                assert_eq!(bytes(&batches), wanted);
                let kept: Vec<_> = batches.iter().flat_map(|b| b.pieces.iter().map(|p| (p.plan, p.range, p.lo, p.hi))).collect();
                assert_eq!(kept, input.iter().copied().filter(|p| p.2 < p.3).collect::<Vec<_>>(), "merge pieces must never split");
            }
        }
    }

    #[test]
    fn a_batch_boundary_never_splits_a_merge_piece() {
        let batches = pack([(0, 0, 0, 70), (0, 1, 5, 85)], 100, true);
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].pieces[0].hi, 70);
        assert_eq!((batches[1].pieces[0].lo, batches[1].pieces[0].hi), (5, 85));
    }

    #[test]
    fn allocation_stepdown_preserves_every_piece_and_its_merge_order() {
        let original = pack([(0, 0, 5, 134), (1, 1, 0, 140), (1, 2, 12, 12)], 512, true);
        let smaller = pack(original[0].pieces.iter().map(|p| (p.plan, p.range, p.lo, p.hi)), 140, true);
        assert!(smaller.iter().all(|b| b.bytes <= 140));
        assert_eq!(bytes(&smaller), bytes(&original));
        assert!(pack([(0, 0, 1, 1), (1, 1, 10, 3)], 8, true).is_empty());
    }
}
