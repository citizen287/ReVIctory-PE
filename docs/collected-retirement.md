# Collected resource retirement

This is an opt-in experiment, disabled unless `VICTORY_RETIRE_BATCH=1`.
The main HDD launcher and release output retain the approved executable.

The low-FPS investigation of 2026-12-02 separated 3D intervals with over
1,000 draws from loading graphics. The approved run's worst reported
interval was 1.7 FPS (592.1 ms/frame), with 291.7 ms preparing, 235.8 ms
waiting for GPU work and 26.0 ms copying back. Another was 2.2 FPS with
337.1 ms waiting. GPU waits include transfers, resource access and queue
backpressure; they do not identify shader arithmetic as the cause.
Five-second frame summaries and one-second subsystem counters overlap
and cannot simply be added. The ranked intervals and nearby counters are
saved outside the repository in
`/gay/gta/victory-linux/low-fps-analysis-20261202.json`.

Cleanup is one independently measured CPU bottleneck: the approved-build
large-wait diagnostic recorded 452 retirement operations of at least
5 ms, releasing 16.46 million references in 6.307 seconds, with a maximum
of 111.32 ms. These censored sums exclude shorter operations.

Dynamic-slot reclamation already collects resource references into a
vector under its existing locks. It previously unpacked that vector into
one retirement queue entry per reference, repeatedly sampling submission
counts and acquiring the same shard lock. `host::retire_resources` instead
hands the existing vector to the ordinary retirement path as one owned
object. Excess batched-indirect scratch uses the same helper. Empty
batches do nothing; singletons retain the unboxed resource path.
`VICTORY_RETIRE_BATCH=1` selects batching; unset or `0` retains the old
per-reference path.

Every reference remains owned, including duplicates. Completion checks,
safety lag, GPU commands, descriptor slot allocation and image quality
are unchanged. The deadline is sampled after all resources have been
removed from their slots, as with the first reference before. There is
no worker queue, extra lag, resource-identity table, shader change or
additional persistent cache. A vector uses the existing `Retired::Any`
variant, preserving the enum size for unrelated retirements.

All 300 selected GPU/memory checks passed in three configurations:
guards with batching, page-write tracking with batching, and guards
without batching. The new physical GPU fixture retains 4,096 owners of
four resources behind a blocked private queue, checks the original
submission deadline, then verifies every byte of four 4 KiB readbacks
and exact COM reference counts after release. It also checks empty and
singleton paths. Existing descriptor checks exercise wrong heap IDs,
repeated/overlapping ranges, stale heaps and unaffected slots.

An alternating disabled/enabled/enabled/disabled component measurement
used 262,144 real COM references per sample, excluding source cloning.
After excluding each process's first iteration, 16 samples per mode gave:

| Median time | Per reference | Collected batch |
|---|---:|---:|
| Enqueue | 6.234 ms | 0.001 ms |
| Drain | 1.981 ms | below 0.001 ms |
| Release | 2.538 ms | 2.164 ms |
| Total | 10.726 ms | 2.166 ms |
| Queue entries | 262,144 | 1 |

This is an approximately 80% reduction in that synthetic cleanup workload,
not an 80% FPS increase. References still require final destruction; GPU
waits and transfer costs remain separate bottlenecks. Test logs and the
reversible patch are under `/gay/gta/victory-tests/collected-retirement-*`.
## Game comparison and decision

An initial 16 GiB hard / 15.5 GiB soft control was stopped after memory
throttling; it is not a clean FPS baseline. After the user freed RAM,
two bounded six-minute runs used the same executable and the usual
17 GiB hard / 16.5 GiB soft limit. They differed only in batching and
output paths. Neither had memory-high/max/OOM events or logged errors.

| Measurement | Batching enabled | Same executable, disabled |
|---|---:|---:|
| Last 30 seconds, FPS | 9.42 | 10.22 |
| Frames over 1,000 draws, conditional mean FPS | 6.70 | 7.46 |
| Peak scope memory | 11.35 GiB | 10.76 GiB |
| First frame over 1,000 draws, frame-clock elapsed | 85.12 s | 57.52 s |
| Retirement operations at least 5 ms | 170 | 440 |
| Their total time | 2.893 s | 5.370 s |
| Their drain time | 0.159 s | 1.495 s |
| Their release time | 2.727 s | 3.872 s |
| Longest measured retirement | 125.74 ms | 126.06 ms |

The logged slow-operation sum fell about 46%, and its draining component
about 89%. These are censored sums, not total CPU work; a collected vector
also counts as one object rather than one object per resource reference.
Aligned by the first heavy frame, the first three one-minute segments
were 8.10 / 6.79 / 9.76 FPS enabled and 8.18 / 6.92 / 9.19 disabled.
They still do not identify exactly matching camera frames. Different
loading times, scene progress, HDD warmth and driver charges prevent
attributing either the higher memory peak or the FPS difference solely
to batching. The data do not establish a general FPS or RAM improvement.
The longest cleanup stall was essentially unchanged.

Early and car-scene captures contain detailed characters. A late candidate
capture contains incomplete scenery; the later disabled capture is an
intentional illustrated credits frame, so this is not a matched fidelity
comparison and does not establish a new defect or a fix for the earlier
streaming issue. The facial/material issue remains unresolved.

A host GPU sample during the disabled run showed 92% activity, 9% local
memory utilization, 5,748 MiB VRAM use and full graphics clocks. Six PCIe
samples ranged from 0 to 1,742 MB/s toward the card and 0 to 958 MB/s back.
These counters, together with the large GPU waits and CPU refresh times,
motivate investigating resource locality and transfers. They do not prove
PCIe bandwidth saturation or identify a single cause of the GPU waits.

No experiment was promoted. Batching was changed to explicit opt-in after
the comparison; the normal per-reference path remains the default.
The tested candidate is preserved at
`/gay/gta/victory-tests/collected-retirement-candidate.exe`. The final
source patch is `/gay/gta/victory-tests/collected-retirement.patch`, and
the game comparison is
`/gay/gta/victory-linux/collected-retirement-comparison.json`.
All owned game services and exact scopes were verified inactive/dead.
The approved main executable and the release output were verified to
have the original SHA-256 after restoration. The 30 FPS and under-10-GB
objectives remain unmet.

The final opt-in source passed 300 selected checks in each of four
configurations, including the option unset, with physical payload markers
required. The normal application cross-target release check also passed.
`cargo xtask policy` still reports the pre-existing long hex-literal run
in `crates/victory-loader/src/heap_sites/frame_users.rs`; that file was
not changed by this work. No files were staged or committed.
