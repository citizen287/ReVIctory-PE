# Resource references retained until GPU completion

This experiment is shelved. Its implementation was removed from the active
tree, and both the release output and main HDD launcher retain the approved
`7a49e49a` executable. The complete patch is saved outside the repository at
`/gay/gta/victory-tests/retirement-dedup.patch`; its candidate executable is
`/gay/gta/victory-tests/retirement-dedup-candidate.exe` (`f92e4f8b`).
`VICTORY_RETIRE_DEDUP=1` only applies to that archived candidate.

An approved-build diagnostic on the i7-9700F / GTX 1660 Super found 452
retirement operations taking at least 5 ms during six minutes. Those alone
released 16,461,465 objects and took 6,307 ms: median 8.57 ms, 95th
percentile 42.36 ms, maximum 111.32 ms. Time draining queues was 1,427 ms;
destruction took 4,869 ms. These are individual operation times and lower
bounds on the total work. They must not be added to overlapping GPU or
relay times as separate frame costs. Diagnostic logging adds overhead.

Repeated descriptor replacement can queue many COM references to the same
resource for the same submission. The candidate recognises these within
each existing retirement shard. A fixed 1,024-entry table holds resource
identities for its current submission. An identical entry returns the
redundant reference to the caller, which drops it after releasing the
shard lock. A collision keeps another reference. The table allocates at
most 16 KiB per shard and allocates nothing with the option disabled.

The accepted reference stays in the original ordered queue with the same
submission number and safety lag. Changing submissions resets the table;
draining its submission invalidates the table before removing references.
Unkeyed objects retain their original behaviour. No resource data, GPU
command, fidelity setting, fence signal or completion rule changes. There
is no background deletion queue and no extra delay retaining resources.

The initial hash-set implementation passed its GPU checks but added more
CPU work on entirely unique resources. The fixed table bounds storage and
avoids set growth; lookup overhead still exists. Native measurements of
131,072 Arc references are component evidence, not a GPU/FPS prediction:
with 32 distinct identities per submission, total work was 1.99 ms before
and 1.75 ms after, and the final drain dropped from 0.99 ms to 0.008 ms.
With all identities unique, total work increased from 2.44 to 3.06 ms.
The game test must determine whether removing expensive relay batches
outweighs work moved onto the threads replacing descriptors.

Nine pure checks cover repeated identities, separate deadlines, address
reuse, unkeyed objects, out-of-order submissions, destructor re-entry,
generated retirement streams and deliberate hash collisions. A physical
GPU fixture retains 40,000 references across two synthetic submissions,
releases its original owner, and reads every byte through GPU copies and
completed fences at both deadlines. A reused identity gets fresh storage
and an independent payload. The fixture also exercises the production
enqueue with the option both enabled and disabled.

All 305 selected GPU/memory checks passed in each of three configurations:
guards with deduplication, page-write tracking with deduplication, and
guards with the option disabled. Each run required physical descriptor,
readback, mip-ordering, fence and retirement-payload markers; unavailable
adapter skips were not accepted as evidence.

## Game gate

Three bounded six-minute diagnostics used the HDD launch chain, 17 GiB
memory limit, 30 FPS cap, ray tracing off and unchanged quality settings.
The first profiled the approved executable. The next two used the identical
candidate executable and differed only in the deduplication switch and
output paths. Every owned service/scope was verified inactive afterwards;
there were no logged errors or OOM events.

| Measurement | Approved diagnostic | Candidate enabled | Same candidate disabled |
|---|---:|---:|---:|
| Slow retirement operations (at least 5 ms) | 452 | 162 | 412 |
| Their total time | 6,307 ms | 2,827 ms | 5,013 ms |
| Their queue-drain time | 1,427 ms | 48 ms | 1,366 ms |
| Their object count | 16,461,465 | 303,971 | 14,319,845 |
| Last 30 seconds, FPS | 13.66 | 12.11 | 14.86 |
| Peak scope memory | 16.50 GiB | 13.18 GiB | 11.43 GiB |
| Memory-high events | 548 | 0 | 0 |
| First frame over 1,000 draws, frame-clock time | 61.14 s | 78.64 s | 55.38 s |

The enabled candidate combined at least 77,529,533 references by its last
slow-retirement message. Slow-operation time decreased about 44% against
the same-executable disabled control. These censored sums omit operations
under 5 ms and are not complete CPU-time measurements.

Over the first common 254 seconds after each run's first frame with over
1,000 draws, the enabled candidate averaged 10.75 FPS versus 10.06 disabled.
Mean draws differed (1,541 versus 1,774), and that alignment does not identify
matching camera frames. Last-30-second FPS gave the opposite ordering.
Character captures showed detailed models in both modes; later captures
were intentional illustrated credits at different progression points.
Neither comparison proves a general FPS gain or a new fidelity defect.

The disabled control's lower RAM peak invalidates attributing the earlier
3.3 GiB reduction to this code. Different scene progress, cache state,
driver charges and launch times remain confounders. The synthetic queue
work reduction is real, but the user's condition of no material downsides
was not established for RAM, loading and whole-game performance. The
approved source and executable were restored byte-for-byte; no launcher
or quality settings were changed. The next investigation should target
remaining expensive final resource destruction or another measured large
cost, rather than claim success from the reduced queue-drain time alone.

Evidence is outside the source tree under `/gay/gta/victory-tests` and
`/gay/gta/victory-linux/large-wait-profile-*`. The three-run comparison is
`/gay/gta/victory-linux/retirement-control-comparison.json`, and restoration
is recorded in `/gay/gta/victory-tests/retirement-dedup-shelved.json`.
The approved executable remains under `/gay/gta/victory-linux/current-build`.
