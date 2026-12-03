# Small GPU buffer allocation measurement

The xmem fork's small-buffer pool targets AMD driver allocation padding.
Its card_pool.rs at commit d04424865976b18bc0eab85f376e8fef1fe71218 reports
2,156 MB of VRAM backing 463 MB of buffers in an RX 7800 XT trace. That is
not evidence of the same overhead on NVIDIA through Proton.

The game-free host/allocation_measure.rs probe compared 4,096 committed
default-heap UAV buffers with 4,096 fresh placed UAV buffers in 64 private
4 MiB heaps. Every placement occupies a distinct 64 KiB slot. Both paths
use ordinary zero-initialized allocation flags, the same resource widths
and initial states, and the same physical GTX 1660 SUPER and prepared
Proton/vkd3d stack as the other hardware fixtures.

## Result on 2026-12-02

Six isolated processes ran sequentially: committed/placed at 64 KiB,
committed/placed at 256 bytes, then placed/committed at 64 KiB in reverse
order. All six passed. At both sizes, and in every repetition:

| Measurement for 4,096 buffers | Committed | Placed |
| --- | --- | --- |
| Additional local GPU memory | 256 MiB | 256 MiB |
| Additional non-local GPU memory before readback | 0 | 0 |
| Allocation-query alignment and extent per buffer | 64 KiB | 64 KiB |
| Returned local GPU memory after all resources/heaps drop | 256 MiB | 256 MiB |

Packing these resources at 64 KiB granularity does not recover device-local
memory on this stack. The 256-byte case still pays the 64 KiB placement
minimum under both methods; finer ranges within a resource would require
a different API/ownership design and are not tested here.

Process commit rose about 3.84–3.86 MiB for committed resources and
3.375 MiB for placed resources. Working-set growth was about 9.84–9.87 MiB
versus 3.375 MiB. These small host/driver differences do not establish a
large system-RAM saving or an FPS improvement.

Allocation times for the 64 KiB groups were 31.333/13.861 ms committed and
18.778/11.922 ms placed. The tiny-buffer groups took 41.893/29.054 ms.
These few cold/warm component observations are not per-frame savings.
GPU copy timings varied between repetitions and do not show a reliable
throughput improvement. Do not promote this allocator as a game speedup.

## What was checked

A private, bounded-wait GPU queue reads every logical byte of every fresh
buffer and checks zero initialization. It then writes a resource-specific
pattern, a separate tail for the larger buffers, and reads every byte back
again, including untouched gaps. Owners remain live through completed
queue fences; resources are released before their backing heaps. This
checks fresh placements, not aliasing, recycling or in-flight slot reuse.

Each process ran under a 4 GiB memory maximum, no swap, and a 180-second
runtime maximum. All ended successfully with no memory.high/max/OOM events.
DXGI local/non-local usage, process commit/working set, Linux cgroup
counters and external GPU usage were recorded at each phase. Cross-process
cgroup peaks differ greatly with cold page-cache/driver ownership; they
must not be presented as the allocator's RAM saving. The within-process
DXGI allocation deltas were identical across all six tests.

## Reproduction and disposition

Build the Windows release test harness with cargo xwin test --release
--locked -p victory-gpu --target x86_64-pc-windows-msvc --no-run. In the
prepared Proton prefix, select either ignored test:

- host::allocation_measure::bench_small_committed_buffers
- host::allocation_measure::bench_small_placed_buffers

Use VICTORY_BUFFER_PROBE_BYTES=256 or 65536 and --exact --ignored
--nocapture --test-threads=1. These explicitly ignored measurements require
the physical NVIDIA adapter and fail if it is absent; they do not silently
pass on a stub. The harness is excluded from normal builds.

Full runner, sources, logs and per-phase counters are outside the repository
under /gay/gta/build-tools/view-tree-runtime-tests/run-small-buffer-probe.py
and /gay/gta/victory-tests/small-buffer-*. The summary is
/gay/gta/victory-tests/small-buffer-comparison.json. The working executable,
launcher and fidelity settings were not changed. Continue prioritising
large measured frame-time costs; this result does not meet either the
30 FPS or under-10-GB goal.

The normal release application cross-target check passed with the existing
warnings. The asset-policy run reported only the pre-existing long hex
literal run in crates/victory-loader/src/heap_sites/frame_users.rs; that
file was not changed. No normal runtime allocator code was added.
