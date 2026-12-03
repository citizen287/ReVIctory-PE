# Shelved large-refresh-filter experiment

This experiment is archived outside the repository and is not active in
the working source or the main launcher. After the bounded game trial, the
exact pre-experiment host.rs/watch.rs were restored and the unused retain
helper removed. Those baselines include all earlier user-approved changes.

The combined user-approved executable is preserved separately from this
experiment. Its follow-up run closed through the title's window lifecycle;
the launcher service exited successfully. No game process remained when
the checks below ran.

Its last detailed preparation sample reported 5,129 refresh requests per
frame, 4,365 known to copy nothing, with 7.2 ms asking the write watch and
49.7 ms in buffer preparation. These are one scene's timings, not a promise
of that much recoverable work. The existing optional prefilter
(`VICTORY_FLUSH_SIFT=1`) removes known-clean requests before constructing
the write-watch ranges. It was off in the user-approved run.

The prefilter previously allocated shared wrappers and a flag vector,
scheduled individual work items and collected survivors into another
vector. Both optional front/flush filters now use the existing scoped
workers, one reusable byte per input and stable in-place compaction.
The front/flush callers reuse their Batch's journal snapshot. With
`VICTORY_REFRESH_SNAPSHOT=0` the existing per-range predicate is retained.
The snapshot never caches clean results: generations, page epochs and
pending shader writes are still checked by the existing predicates.

The first five-repetition component comparison found no CPU gain from
filter reuse alone: roughly 0.57 ms in both versions. Ownership lookups
still took the same shared lock for every unknown range. The next candidate
also captures the complete owner-range table in AheadSnapshot. Own/disown
operations advance a generation under their write guard; stale readers
fall back to the live lookup. Current snapshots can prove membership or
absence without that lock. Owner writes still update/read the live page
epochs. The two locks are acquired separately during capture.

The flags retain no resources. Compaction moves owners without cloning
them; dropped entries release their reference once. A check that panics
cannot compact a partial mask. There is no change to texture quality,
resolution, refresh intervals, upload bytes or submission order. Both sift
switches remain optional; the game experiment enables only FLUSH_SIFT.

Three native checks passed for stable order, all/none/mixed masks, reused
input and mask allocations, reference lifetimes, and scratch recovery
after a panicking predicate. The game-free Windows fixture checks 512
overlapping ranges against the old sequential predicate and complete
mirror bytes, including pending shader writes and an initially unknown
page in ordinary, section-backed and owner-tracked memory. A second
fixture enters the actual large Batch::flush branch with 300 distinct
copies and repeated CPU writes. The focused suite passed in both tracking
modes. With the ownership change, the final release cross-build passed;
307 GPU/memory checks passed in
each of four configurations: guards/page writes, snapshot/scalar predicate
and filter-off control. Physical descriptor, readback and mip markers were
required. Twenty-four rig/timing checks were ignored per configuration.

Two additional checks cover ownership removal, address reuse with changed
extent, live writes after snapshot capture and membership/absence while the
ownership write lock is held. Twelve focused checks passed per tracker.
Five idle CPU component repetitions per tracker measured median reductions
from 0.554 to 0.440 ms (guards) and 0.571 to 0.435 ms (page writes), about
21–24%, for 4,400 alias ranges with immutable watch state. This isolates
filter/lookup overhead and checks equal survivor ranges. It does not measure
game FPS, load times or total memory savings.

Baseline source, isolated patch, native checks, focused/full runners and
timings are under `/gay/gta/victory-tests/refresh-filter-*`. Trial identity,
logs, memory records and captures use
`/gay/gta/victory-linux/refresh-filter-game-*`. The main launcher keeps the
preserved user-approved build.

The six-minute trial averaged 11.82 FPS over its final 30 seconds (10.13 for
frames with more than 1,000 draws), peaked at 16.50 GiB and recorded 6,230
memory.high events. There were no maximum/OOM or storage-read errors.
Captures show intentional credits, the car woman and a later woman with
the longstanding facial artifact. The owned service and exact game scope
were verified stopped. Compared with the approved run's 14.84 GiB peak,
this does not establish the user's required absence of downsides;
scene/cache/VRAM pressure differ, so causality is not claimed. The user
also requested prioritising costs larger than one millisecond. The source
patch, experimental executable and tests are retained for later analysis;
the approved binary remains the only main-launcher target.

Next measured targets are buffer refresh/copy work (roughly 14–50 ms in
sampled sections), landing/readback work (roughly 15–49 ms), and heavy GPU
sections exceeding 100 ms. The changed-word upload path reads adjacent
title pages through the kernel in 64 KiB pieces. Coalescing those reads,
while preserving page-local merges, pending-write exclusions and sparse
read semantics, is a candidate to evaluate against the large copy cost.
