# Ranked fork performance review

The user's corrected order is VIctory-xmem, ReVIctory, Mandy, Leila, Jaxe.
Heads were fetched and pinned before comparing source. Hardware, scenes,
OS, storage and memory budgets differ, so their headline FPS numbers are
not measurements of this GTX 1660 SUPER/HDD setup.

| Repository | Pinned head | Relevant result |
| --- | --- | --- |
| lobomfz/VIctory-xmem | f7f03601dcc8839aa3f2fb3cb013dc64fa52f5ff | Same head as the earlier review. Its main zero-copy path depends on AMD's patched RADV. The portable mip-ownership fix is already adapted here, with submission-based whole-mip ownership. |
| ReTerryDavis/ReVIctory | 925ac0a32f6a05c31373a2843bc555f57afba4f7 | Same head as the earlier review. Registered-buffer creation under a shared registry lock, the pointer-key host map and texture best-fit placement were already adapted and tested here. Larger streaming limits are not a memory-saving change. |
| ProjectLeonida/mandy | 393901a5b869de1d4dbbde8180c301e1a055bf48 | Its incremental heap-buffer span index is now adapted behind VICTORY_INDEX_HEAP_SPANS=1. Slot replacement, overlapping ranges, shrinking extrema and takeover invalidation are checked against the existing backend and a separate slot oracle. See heap-span-index.md for measurements and limits. |
| tshadofr/Leila | 9f22c1ab143fc49abb7dbb12741015423403ca4c | Patches 26–29 cover AVX2 comparisons, batched dirty marking, binary range lookup and word-at-a-time clean checks; these or equivalent paths already exist locally. Patch 30's no-op filtering before write-watch queries exists as the optional local FLUSH_SIFT path. Its working-set trimming is not evidence of lower committed RAM or faster HDD reads. |
| eikkapine/jaxe | a60ac13880928c61c1cc3013b07ae1781039bbc1 | A portable AVX2 three-way readback merge was missing here and is adapted in this patch. Its async sweeping/reaping and direct backing modes need separate lifetime/coherency evaluation. |

Sources: the pinned `shadow.rs` in Jaxe, `draw.rs` in Mandy, and
`engine/patches` in Leila. Fetched source, readmes and the five-head manifest
are preserved under `/gay/gta/victory-tests/ranked-fork-research` outside the
repository. Earlier xmem/ReVIctory review: `fork-performance-ports.md`.

## Adapted merge

`shadow/byte_merge.rs` retains the old scalar loop exactly as its fallback.
The AVX2 path compares GPU bytes with their held reference, skipping
unchanged chunks without reading or writing title memory. Changed GPU bytes
replace the corresponding title bytes; CPU-only writes survive. The GPU
snapshot remains immutable. The hot path allocates no storage.

The verbatim Jaxe version regressed dense streams in the local component
check. The adaptation accumulates differences in a vector, reducing once at
the end. For buffers at least 4 KiB, three bounded probes at the start,
middle and end choose the branchless original loop when all sampled bytes
were GPU-changed. The choice changes work, never byte semantics.
`VICTORY_RELAY_MERGE_AVX2=0` restores the scalar wrapper. Non-AVX2 CPUs retain
the scalar fallback.

Five independent byte-oracle checks cover every alignment, vector tails,
unequal lengths, all byte values and masks, CPU-only changes, repeated
merges, dense samples and unsampled holes. The original scalar body was
source-compared before extraction. Native checks passed.

Five idle component repetitions measured median reductions of about 51–67%
for unchanged buffers, 44–63% for sparse writes, 4–5% for alternating-byte
writes, and 20–50% for fully changed buffers at the tested 4 KiB/64 KiB/1 MiB
sizes. These are warm CPU component timings, not end-to-end frame times or
RAM savings. Cross-target checks and a game trial are recorded separately.

## Separate material-bake correction

A physical NVIDIA readback fixture reproduced a blank large mip when a
synchronous material bake read a source whose small mip had been copied by
the GPU. Ordinary draws had per-mip protection; this bake still applied a
whole-texture guard. The source readback was `(0, 170)` instead of
`(119, 170)` before the correction and matched afterward.

`VICTORY_BAKE_MIXED_MIPS=1` opts mixed bake sources into submission-time
prelude uploads with the same per-mip protection. Entirely GPU-owned bake
sources keep their existing guard. Exact staging refreshes are retained;
late CPU changes must reach that bake, while copied GPU mips must survive.
This proves a synthetic upload fault, not the cause or resolution of the
longstanding dark face/flat clothing image. The later cutscene must still
be checked visually. The faster-loading HDD trial build remains preserved
separately.

## Cross-target verification

The release cross-build passed. 289 GPU/memory checks passed in each of
three prepared-Proton configurations: both write-tracking modes with the
vector merge on, and a scalar-wrapper control. The runner required actual
GPU payload, descriptor, coalesced-readback and mip-ordering markers,
including the synchronous mixed-bake source and a CPU change after list
recording. Eighteen rig/measurement checks were ignored per configuration.
The five pure byte-oracle checks also passed natively.

The combined trial uses the prior HDD locality settings plus
`VICTORY_BAKE_MIXED_MIPS=1` and `VICTORY_RELAY_MERGE_AVX2=1`.
Runtime identity, logs, captures and memory limits are recorded outside the
repository under `/gay/gta/victory-linux/ranked-perf-game-*`. The earlier
locality-on executable and its separate launcher are retained.

The six-minute combined trial ended at 10.90 FPS over its final 30 seconds,
with a 16.50 GiB cgroup peak and 5,149 memory.high events (no maximum/OOM
or storage-read errors). No mixed-bake event was logged, so its fixed
synthetic case does not establish the cause of the visible face artifact.
The captured close-up reproduces that longstanding artifact; the early
woman/scene shot renders in 3D. A planned later room capture missed the
bounded stop and was safely refused. The owned service and exact game scope
were verified stopped. The executable is preserved as
`/gay/gta/victory-linux/ranked-perf-tested-build/victory.exe` for comparisons;
the normal launcher was not changed. No end-to-end FPS or RAM gain is
established by this run. The 30 FPS and under-10-GB goals remain unmet.
