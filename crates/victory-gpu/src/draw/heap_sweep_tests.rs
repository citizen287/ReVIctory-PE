//! Slot-level oracle checks for the Mandy-derived incremental index.
use super::{HEAP_ROUND, Span, SweepState, copy_key};
use std::collections::BTreeMap;
use std::sync::Arc;

fn observed(sweep: &mut SweepState<u32>) -> (u32, Vec<(usize, u64, u64)>) {
    let snapshot = sweep.snapshot(0);
    let (copies, views) = snapshot.counts();
    let mut output = Vec::new();
    snapshot.for_each(|(copy, low, high)| output.push((copy_key(copy), *low, *high)));
    assert_eq!(output.len(), copies);
    output.sort_unstable();
    (views, output)
}

fn oracle(slots: &BTreeMap<u32, Span<u32>>) -> (u32, Vec<(usize, u64, u64)>) {
    let mut joined = BTreeMap::new();
    for (copy, low, high) in slots.values() {
        let span = joined.entry(copy_key(copy)).or_insert((*low, *high));
        (span.0, span.1) = (span.0.min(*low), span.1.max(*high));
    }
    (slots.len() as u32, joined.into_iter().map(|(key, (low, high))| (key, low, high)).collect())
}

#[test]
fn indexed_spans_match_slot_oracle_through_rotations_replacement_and_clear() {
    let owners: Vec<_> = (0..32).map(Arc::new).collect();
    let mut sweeps = [SweepState::new(false), SweepState::new(true)];
    let mut slots = BTreeMap::new();
    let mut state = 142u64;
    let mut random = |n: usize| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((state >> 32) as usize) % n
    };
    for frame in 0..192 {
        if frame % 53 == 0 {
            slots.clear();
            for sweep in &mut sweeps { sweep.clear(); }
        }
        let part = frame % HEAP_ROUND as u32;
        for _ in 0..if frame % 7 == 0 { 2 } else { 1 } {
            slots.retain(|slot, _| slot % HEAP_ROUND as u32 != part);
            for sweep in &mut sweeps { sweep.forget_part(part, HEAP_ROUND as u32); }
            for turn in 0..160 {
                let slot = if turn < 100 { random(120) as u32 * HEAP_ROUND as u32 + part } else { random(9000) as u32 };
                let range = match random(5) {
                    0 => None,
                    1 => slots.get(&slot).cloned(),
                    2 => slots.get(&slot).map(|(copy, low, high): &Span<u32>| (copy.clone(), low.saturating_sub(2), high + 1)),
                    _ => {
                        let low = random(140) as u64;
                        Some((owners[random(owners.len())].clone(), low, low + random(500) as u64))
                    }
                };
                match &range {
                    Some(range) => { slots.insert(slot, range.clone()); }
                    None => { slots.remove(&slot); }
                }
                for sweep in &mut sweeps { sweep.set(slot, range.clone()); }
            }
        }
        let expected = oracle(&slots);
        for sweep in &mut sweeps {
            assert_eq!(observed(sweep), expected, "frame {frame}");
            assert_eq!(observed(sweep), expected, "unchanged frame {frame}");
        }
    }
    slots.clear();
    for sweep in &mut sweeps {
        sweep.clear();
        assert_eq!(observed(sweep), (0, vec![]));
    }
    assert!(owners.iter().all(|owner| Arc::strong_count(owner) == 1));
}

#[test]
fn indexed_spans_repair_tied_endpoints_and_release_the_last_owner() {
    let a = Arc::new(8);
    let b = Arc::new(8); // Equal contents must not merge distinct copies.
    for indexed in [false, true] {
        let mut sweep = SweepState::new(indexed);
        let mut slots = BTreeMap::new();
        for (slot, low, high) in [(0, 10, 67), (16, 10, 55), (32, 13, 67), (7, 11, 51)] {
            let span = (a.clone(), low, high);
            sweep.set(slot, Some(span.clone())); slots.insert(slot, span);
        }
        for (slot, next) in [(0, None), (16, Some((a.clone(), 12, 60))), (32, None), (16, Some((b.clone(), u64::MAX, u64::MAX))), (7, None)] {
            match &next {
                Some(span) => { slots.insert(slot, span.clone()); }
                None => { slots.remove(&slot); }
            }
            sweep.set(slot, next);
            assert_eq!(observed(&mut sweep), oracle(&slots));
        }
        sweep.set(999_999, Some((a.clone(), 0, 0)));
        sweep.forget_part(0, HEAP_ROUND as u32);
        assert_eq!(observed(&mut sweep), (1, vec![(copy_key(&a), 0, 0)]));
        slots.clear(); sweep.clear();
        assert_eq!(Arc::strong_count(&a), 1);
        assert_eq!(Arc::strong_count(&b), 1);
    }
}

#[test]
fn indexed_takeover_candidates_match_eager_forget_before_and_after_revisits() {
    for indexed in [false, true] {
        let mut sweep = SweepState::new(indexed);
        let taken = Arc::new(1);
        let normal = Arc::new(0);
        for slot in [1, 5, 17, 33, 49] { sweep.set(slot, Some((taken.clone(), 0, 8))); }
        sweep.set(65, Some((normal.clone(), 0, 8)));
        let selected = |s: &SweepState<u32>| s.slots_where(|owner| *owner == 1);
        assert_eq!(selected(&sweep), [1, 5, 17, 33, 49]);
        sweep.forget_part(1, HEAP_ROUND as u32);
        assert_eq!(selected(&sweep), [5]);
        sweep.set(17, Some((taken.clone(), 8, 16)));
        sweep.set(33, None);
        sweep.set(49, Some((normal.clone(), 0, 8)));
        assert_eq!(selected(&sweep), [5, 17]);
        observed(&mut sweep);
        assert_eq!(selected(&sweep), [5, 17]);
        sweep.clear();
        assert!(selected(&sweep).is_empty());
    }
}

#[test]
fn a_replaced_copy_is_not_kept_alive_by_a_snapshot_or_reused_index() {
    let mut sweep = SweepState::new(true);
    let old = Arc::new(7);
    let weak = Arc::downgrade(&old);
    sweep.set(900, Some((old, 10, 20)));
    observed(&mut sweep);
    assert!(weak.upgrade().is_some());
    sweep.set(900, None);
    assert!(weak.upgrade().is_none());
    let new = Arc::new(7);
    sweep.set(12, Some((new.clone(), 40, 60)));
    assert_eq!(observed(&mut sweep), (1, vec![(copy_key(&new), 40, 60)]));
}

#[test]
#[ignore = "run each selection in a fresh process"]
fn production_heap_span_backend_matches_request() {
    let expected = std::env::var("VICTORY_INDEX_HEAP_SPANS").is_ok_and(|v| v == "1");
    let sweep = super::BufferSweep::default();
    assert_eq!(matches!(sweep.ranges, SweepState::Indexed(_)), expected);
    println!("production heap span backend executed: indexed={expected}");
}

#[test]
#[ignore = "component timing and storage measurement, no game"]
fn compare_heap_span_bookkeeping() {
    use std::hint::black_box;
    use std::time::Instant;
    let owners: Vec<_> = (0..4400).map(Arc::new).collect();
    let records: Vec<_> = (0..72_000u32).map(|slot| {
        let owner = slot as usize * 7919 % owners.len();
        let low = (owner as u64) << 20 | u64::from(slot);
        (slot, (owners[owner].clone(), low, low + 64))
    }).collect();
    let mut sweeps = [SweepState::new(false), SweepState::new(true)];
    for sweep in &mut sweeps {
        for (slot, span) in &records { sweep.set(*slot, Some(span.clone())); }
    }
    let mut times = [Vec::new(), Vec::new()];
    let mut last = [0, 0];
    for frame in 0..80 {
        let part = frame % HEAP_ROUND as u32;
        let mut results = Vec::new();
        for n in if frame % 2 == 0 { [0, 1] } else { [1, 0] } {
            let sweep = &mut sweeps[n];
            let start = Instant::now();
            sweep.forget_part(part, HEAP_ROUND as u32);
            for (slot, span) in records.iter().filter(|(slot, _)| slot % HEAP_ROUND as u32 == part) {
                sweep.set(*slot, Some(span.clone()));
            }
            let snapshot = sweep.snapshot(last[n]);
            let (copies, views) = snapshot.counts();
            let mut refreshes = Vec::with_capacity(copies);
            snapshot.for_each_owned(|span| refreshes.push(span));
            last[n] = copies;
            assert_eq!((copies, views), (4400, 72_000));
            black_box(&refreshes);
            if frame >= 16 { times[n].push(start.elapsed().as_nanos()); }
            let mut canonical: Vec<_> = refreshes.iter().map(|(c, l, h)| (copy_key(c), *l, *h)).collect();
            canonical.sort_unstable(); results.push(canonical);
        }
        assert_eq!(results[0], results[1]);
    }
    for (n, samples) in times.iter_mut().enumerate() {
        samples.sort_unstable();
        println!("heap span component indexed={} median_ns={}", n == 1, samples[samples.len() / 2]);
    }
    let SweepState::Legacy(old) = &sweeps[0] else { unreachable!() };
    let SweepState::Indexed(new) = &sweeps[1] else { unreachable!() };
    let old_arrays = std::mem::size_of_val(old) + old.index.capacity() * 4 + old.dense.capacity() * std::mem::size_of_val(&records[0]);
    let (new_arrays, new_hash_capacity) = new.storage();
    println!("heap span retained arrays legacy={old_arrays} indexed={new_arrays} index_hash_capacity={new_hash_capacity}");
}
