# Low-spec Linux launcher

The game runs through the **Windows build under Proton**, using vkd3d-proton
for D3D12 to Vulkan. There is no native Linux title loader or renderer.

## Build and launch

Install the pinned Rust toolchain, clang, and cargo-xwin, plus Proton Experimental
in Steam. `cargo-xwin` obtains Microsoft's Windows build SDK under its own terms.

```sh
cargo install --locked cargo-xwin
scripts/build-linux.sh
python3 scripts/play-linux.py /path/to/game_scarlett_master.exe --check
python3 scripts/play-linux.py /path/to/game_scarlett_master.exe
```

The default executable is `target/x86_64-pc-windows-msvc/release/victory.exe`.
Use `--victory /path/to/victory.exe` for another build and
`--proton '/path/to/Proton - Experimental'` to select Proton explicitly.
Steam's library list is searched automatically. Without a game argument the
launcher looks in `../game/game_scarlett_master.exe` relative to the checkout.
`--dry-run` shows the command and environment without starting or writing anything.

Wine's built-in HLSL compiler omits root signatures needed by the Series S
composer. Supply the **PC** `dxcompiler.dll`, with its matching `dxil.dll`,
using `--dxc /path/to/bin/dxcompiler.dll` (or the directory). The launcher can
also find the common PC compiler in an adjacent `Xbox-DEV-Microsoft-GDKX/Files`
extraction, under `Microsoft GDK/bin`. It does not choose the Scarlett compiler,
copy SDK binaries into the checkout, or download SDKs. SDK files remain under
their original licence. `VICTORY_DXC` and `VICTORY_DXIL` survive `play`'s
environment cleanup; `--set` can override them.

Runtime files go in `${XDG_DATA_HOME:-$HOME/.local/share}/victory-linux`.
`--state-dir /path/outside/the/source` chooses another location. That folder
contains a dedicated Proton prefix (`compatdata/pfx`), `home/logs`, `cache`,
`saves`, and separate NVIDIA and vkd3d shader caches. Deleting shader caches
does not delete saves. State paths inside a VIctory source tree, including
symlinks into one, are refused.

## What the low-spec option does

`victory play <exe> --low-spec` and the Python launcher select:

| Setting | Value |
| --- | --- |
| Console / scene | Series S / 1280x720, the title's upscaler |
| Frame interval | 33,333 microseconds, approximately 30 FPS |
| DLSS / frame generation | Off; no vendor SDK download offered for these |
| Ray tracing | Off; existing ambient-light estimate retained |
| Maximum budget used by the layer | 5,120 MiB, or the driver's lower budget |
| Initial reserve for render targets | 1,536 MiB, released after targets settle for 8 seconds |
| Empty texture-block cache | At most two 64 MiB blocks per pool |
| Texture placement | Fullest suitable block first, allowing sparse blocks to empty |

The Proton launcher also sets `VKD3D_FRAME_RATE=30`, enforcing the maximum
at presentation, including loading screens. The title's own interval remains
33,333 microseconds. See [vkd3d-proton's frame limiter](https://github.com/HansKristian-Work/vkd3d-proton#frame-rate-limit).

The smaller empty-block cache releases reusable allocations sooner; it does
not evict live textures or reuse pieces still held by command lists. It
reduces potential idle storage, rather than guaranteeing a particular total
VRAM use. The measured 6 GiB run also exhausted texture admission with few
empty blocks, so this alone cannot resolve its missing detail or reach 30 FPS.

The preset assigns one pipeline worker exclusively to requested work, gives
the current frame's requests priority over old requests, and takes the slow
background queue's known short cache hits first. These use the existing
scheduler; shader work is retained. This prevents background prewarming from
occupying every worker eligible for a newly requested pipeline. A matched
loading-time and gameplay comparison is still needed to measure the benefit.

The compiler priority boost also opens its own worker with
`THREAD_SET_INFORMATION`: Proton refused the limited-information handle,
leaving a requested worker at its low background priority. The existing
priority regression failed with the limited handle and passed after the
correction; all 30 scheduler tests passed under Proton.

The preset overrides saved console, resolution, DLSS, frame generation, FPS and
ray tracing choices. Input settings and other F1 preferences still apply.
`--set VICTORY_NAME=value` overrides individual switches for experiments.
For a 4 GiB card try `--set VICTORY_CARD_ROOM_FOR_TARGETS_MB=768`; actual
render-target allocations always count against the budget.

The Python launcher also keeps driver shader caches between starts and merges
the `no_descriptor_heap` and `VK_NV_raw_access_chains` workarounds described in
[the Proton run notes](linux-proton.md). Existing user workarounds are retained.
It does not enable speculative pass skipping or change the title watchdog.

## Ray tracing and settings restarts

```sh
python3 scripts/play-linux.py /path/to/game.exe --ray-tracing off
python3 scripts/play-linux.py /path/to/game.exe --ray-tracing on
```

This is the fork's expensive **compute** ray tracing. Disabling DXR in vkd3d
alone does not disable it. The explicit option controls the structure builder
and miss-only shader translation together and overrides saved F1 settings.
Enabling it also clears the experimental `VICTORY_BVH_NO_HIT` switch. The
existing all-or-none builder safety rule still applies. A new process is
required; shader and pipeline caches distinguish the shader modes.

Without `--low-spec` or an explicit ray tracing option, the F1 ray tracing
choice continues to control the next start. With an explicit option, change
that command-line option to change the mode; saved F1 preferences do not win.

F1 restarts from the built-in `play` launcher now invoke the executable
directly, retaining argv and the original working directory. They wait three
seconds before launching again, and support preloading and clearing shaders
without Windows PowerShell. Script-based Windows launchers retain their own
restart path.

The Python launcher holds its prefix lock until the restarted child exits as
well, so a supervising service does not kill the game when the original exe
finishes. A second launch or capability check using that state directory is
refused while it is busy.

## Measuring this PC

The first check on an i7-9700F / GTX 1660 SUPER 6 GiB, NVIDIA 615.78.08,
Proton Experimental 11.0-100, reported shader model **6.8**, above the layer's
6.6 requirement. Supplying the local GDK's PC DXC fixed the repeated
`two-plane composer not made` errors. The game reached the first-run setup
screens with the low-spec preset. Menu intervals near 33.3 ms are **not**
evidence of 30 FPS gameplay.

The next world-loading trial reached audio and thousands of submitted draws,
but the screen stayed black, with measured intervals of roughly 2.5-8.4 seconds
and hundreds of pipelines still being compiled. It later stopped presenting
while shader compilation continued. This is not a successful gameplay launch.
Memory pressure and disk-backed pages were also present; the measurements do
not isolate one cause of the stall.

That run exposed a DXC error in the indirect-lighting substitute used with ray
tracing off: vector short-circuit expressions are refused by the newer HLSL
language. The replacement sanitizes each channel with scalar expressions,
preserving finite neighbouring channels. All eight ambient shader entries now
compile with the local PC DXC, and the existing lighting output checks passed
on the GTX 1660 SUPER through Proton. WARP was unavailable and skipped. This
proves the helper works, not that it resolves the entire black-screen issue.

A subsequent capped trial with a warm cache loaded 1,288 pipelines in about
27 seconds and eventually reached the cutscene. The user reported missing
detail; late frame intervals were roughly 70-150 ms, with longer stalls.
Texture admission was blocked near the driver's roughly 4.5 GiB budget.
This is progress beyond loading artwork, but it still fails both visual
correctness and the 30 FPS target. Small-texture placement at 4 KiB is being
measured separately; it remains off in the preset because of earlier flicker
reports. No game data or caches need to move to an SSD for this trial.

The small-texture trial reached a 3D scene with about 3.8 GiB of local memory
in use and room for texture uploads. During loading, about 12,100 small
textures occupied 58 MiB of pieces instead of at least 758 MiB at 64 KiB
each. Scene performance remained roughly 3-7 FPS in the measured sections;
these are different scenes from the preceding cutscene, not a matched FPS
comparison. This establishes a memory saving, not a visual-correctness or
frame-rate fix.

Buffer-refresh filtering now reuses a submission's range snapshot instead
of taking shared ownership and journal locks for every covered copy. It
still checks live page-write epochs and pending GPU writes. The snapshot
does not cache a clean result, and a generation check rejects it when its
asking ends or is replaced, including replacement by identical ranges.
`--set VICTORY_REFRESH_SNAPSHOT=0` selects the
previous per-copy check for comparisons. A gameplay comparison is required
before attributing an FPS improvement to this change.

A 30-second alternating comparison under Proton reached the 3D scene but
did not establish a frame-rate improvement: completed phases remained about
168-179 ms per frame, with substantially different draw counts as the scene
advanced. The loading-screen phases ran at the 30 FPS cap and are excluded
from that comparison.

The front-of-submission path now uses the same generation-checked snapshot,
including its parallel sift. After asking the write watch, it rechecks spans
that were previously unknown before entering the full refresh path. Pending
shader writes still require the full update. The preceding comparison did
not contain this extension, so its results do not measure this version.

`VICTORY_WIDE_CHUNK` now also controls the scoped front refresh path: small
buffer refreshes share a claim, while each texture retains a separate job.
It previously had no production caller in this checkout. The default of
one retains the previous grouping; a bounded trial uses four. The mixed-job
regression checks complete, exactly-once coverage and nested dispatch. These
changes and the existing descriptor-hook journal/stub tests passed under
Proton before the combined runtime trial (19 focused Rust tests).

On the i7-9700F under Proton, an isolated diagnostic-build measurement of
800,000 clean checks on eight threads took 97 ms with per-copy locks and
31 ms with the shared snapshot, including the generation safeguard. This deliberately exercises unpublished
ranges already covered by the submission and is not a gameplay benchmark.
The snapshot invalidation regression passed. The current wider watch run
passed 46 tests and skipped the measurement. Its Wine placeholder fixture
now records the reservation notification that production xmem supplies;
Wine cannot answer the placeholder information class itself.

Further component fixes require no title launch to check:

- Submission splitting builds its list-index remap in one prefix pass,
  preserving repeats within a half and the placement of unused lists.
  Invalid cuts and indices return the unchanged submission.
- Idle resource trimming extracts eligible entries in one pass, preserving
  oldest-fitting order and accounting without repeatedly shifting the vector.
- Copy-back comparison dispatches flat scoped jobs into separate result
  slots. It no longer boxes each job, appends all results under one lock or
  sorts their completion order. Byte-level piece boundaries stay unchanged.
- Partial frees subtract only the released interval from placeholder
  tracking, retaining both untouched sides. The reference test checks every
  remaining byte across partial, spanning, zero-length and overflowing frees.
- Texture residency no longer treats two absent endpoint pages as proof
  that the whole texture is absent. A region walk now counts committed
  middle pages in that case. The regression reserves three pages, commits
  only the middle one, checks unaligned extents, then decommits it. This is
  a correctness fix; the extra region-query cost has not been measured in
  the title. The runtime's tracked-view fast path is unchanged.

The combined synthetic memory, submission, trimming and worker suite passed
65 tests under Wine, with four measurements ignored. On the GTX 1660 SUPER,
a headless D3D12 test held 64 production-pool BC1/BC7 textures alive together
and checked every byte of all 448 mip levels after upload and readback.
Both small placements (64 resources using 4 KiB alignment) and ordinary
placements (none using 4 KiB alignment) passed. This checks copy integrity;
it does not establish correct shader sampling, mesh LOD or cutscene playback.

The last title log also reports 191 textures changed after upload without
a notification, with some found 578 frames later, plus thousands waiting
and many unmapped candidates. These counters warrant further streaming and
alias-write investigation; they do not identify the cutscene's cause.

Physical-write notifications now use a bounded shared history with separate
ordinary/bake cursors for every descriptor heap. Previously the first heap
drained the ordinary list, and the first bake drained the retained bake list;
later consumers missed the write. A lagged consumer now rescans its uploaded
placed slots once after history eviction. A changed uploaded slot also keeps
that status while its refresh is queued, so a bake can bring a delayed refresh
forward without waiting for the ordinary pass. New descriptor writes still
clear the old upload's identity, fingerprint and partial-mapping count.

Synthetic D3D12 tests on this card verify delivery to two heaps and both bake
passes, including overflow recovery, in both `VICTORY_PAGE_WRITES=guards`
and `=1` processes. In each mode the descriptor suite passed 74 tests with
one benchmark ignored and one unrelated test excluded after recording its
failure: `formats_without_buffer_support_fail_the_host_check` assumes the
driver reports no buffer support for its selected formats; this Proton
driver reports that bit set for at least one. The excluded test and format
validation code are unchanged. This is not a fully green descriptor suite.
The notification fixes have not been tested in a title run and do not prove
the cutscene is fixed or that its missing detail has the same cause.

The isolated Wine view-tree server now passes Windows-client startup after
correcting its source pin to the installed Proton's actual build timestamp.
With the new server and ntsync enabled, both notification-mode processes
passed 139 component tests each, including GPU mip readback; the loader's
79 tests also passed, including suspending another thread and reading its
context for stack unwinding. The native view-tree reference fixture passed
again with address and undefined-behaviour sanitizers.

At 40,000 simultaneous synthetic views, mapping took 595 ms with the tree
against 6,920 ms with stock Proton, 5,000 mapped-name queries took 32 ms
against 1,087 ms, and alternating unmaps took 477 ms against 2,466 ms.
These are one-run component measurements, not gameplay results. The normal
launcher remains unchanged. The local optional
`/gay/gta/PLAY_LINUX_FAST_LOAD_TREE.sh` selects the tested private runtime
and RAM-backed loading, checks the selected server hash, and keeps the
low-spec preset, ray-tracing control and 30 FPS maximum. Its dry-run plan and
capability-only check passed (shader model 6.8). A subsequent title trial
reached 3D rendering, as described below.
The source build and private-copy recipe are in `docs/linux-proton.md`.

The combined runtime trial before these further fixes first exceeded 1,000
draws at 279.4 seconds after the first captured frame. It still rendered the
scene at roughly 5 FPS initially, with missing detail and broken cutscene
behaviour reported by the user. Faster loading does not establish visual
correctness or the requested 30 FPS. The user subsequently requested a title launch after the synthetic fix batch.
That trial used the private tree runtime, RAM-backed pages, the new streaming
fixes and ordinary texture placement (small placements stayed off). Its
first frame with over 1,000 draws arrived at 478.6 seconds after the first
captured frame, with time spent at the Player prompt included. Initial
cutscene samples ranged roughly 5–13 FPS; the first 527 scene intervals
had a median of 117.8 ms. The actual cutscene appeared, but a background
character remained visibly low-poly. This does not establish a loading
improvement: the prior trial used different placement settings and prompt
timing. The user identified the artwork loading screen as the load-time
target. Host I/O pressure was substantial during that phase; storage API
timings are needed to distinguish reads from decompression and other waits.

`VICTORY_DSTORAGE_READ_AHEAD_KB=<0..1024>` now offers an experimental
archive window per storage worker, shared across that worker’s files; it
is off by default and was not in the title trial above. It only applies to
buffered per-worker or overlapped DirectStorage handles, whose read-only
opens deny writers. File identities prevent reuse after closing/reopening.
Short reads and EOF are preserved; failed speculative reads retry the
original request. Synthetic byte-oracle and locality tests pass, including
6,000 mixed-size requests, but a gameplay loading benefit is not yet
measured. All 33 DirectStorage regression tests passed under the matched
Proton runtime (two benchmarks ignored), including actual file reads with
read-ahead enabled in both buffered-worker and overlapped modes. The
release log now includes the existing five-second storage
summary (reading/busy workers, throughput and staging waits).

The cutscene trial also exposed high CPU synchronization cost: late samples
reported roughly 60–70 ms per frame landing results and 80–120 ms preparing
submissions. Its texture notification history had evicted over 315,000
ranges. The history previously sorted its entire unpublished suffix on each
full-queue insertion; disjoint bursts repeatedly sorted the same backlog.
Unpublished ranges now merge incrementally in an address-indexed map, then
become immutable sequence-ordered history when any consumer takes a
snapshot. Every heap and bake retains its own cursor; overflow still forces
a conservative rescan, and the combined pending/history count stays bounded.

A native optimized component trial with 60,000 disjoint writes and an 8,192
range limit took 2,391.9 ms before and 9.9 ms after, with the same 51,808
evictions. This is a queue stress measurement, not a measured game FPS gain.
The randomized coverage oracle checks independent consumers, overlapping
writes and overflow without allowing missing or invented byte ranges.

Landing notifications also prepare unique per-block page masks before
locking the journal and resolve each source block’s aliases once per batch.
This removes repeated page scans and duplicate alias invalidations when
several pieces land in the same memory. The real two-view regression uses
repeated, out-of-order pages and checks that every changed page is visible
through the other view while each source block gets one journal update.
Both write-notification modes passed all 141 selected descriptor, watch,
worker, memory and GPU-readback tests (five measurements ignored), including
448 texture mips and the new two-view notification case. The optimized
release build succeeded. The 478.6-second trial above predates these changes. A subsequent
combined trial is described below; there is no isolated A/B comparison.

The last trial’s pool census also found 18,769 textures eligible for small
placements: they occupied 1,231 MiB at ordinary alignment, versus a queried
233 MiB at small alignment. The queue was above its admission line with
about 19,700 slots still waiting. This identifies wasted placement space as
a concrete memory constraint; it does not show that every low-poly object
is caused by textures. Small placements remain an explicit experiment
because earlier title runs reported flicker.

The no-title GPU coverage now includes 4,032 point-sampled colours from
64 neighbouring BC1 textures across seven mip levels, nine positions per
level, and SRVs starting at different mips (including last-mip clamping).
These passed together with the 448 BC1/BC7 raw mip readbacks and pool tests
in both ordinary and small-placement processes: 31 tests passed per mode,
three measurements ignored. All 64 sampled textures used 4 KiB alignment
in the small-placement run. This checks sampler addressing, not live
streaming while older title lists are still reading descriptors.

Texture creation now avoids repeating the identical default-alignment
allocation-info query. Freshness lookup uses a pointer index with the same
one-second window rather than scanning all recently created textures;
reused pointers retain their newer timestamp when an older entry expires.
A 10,000-step reference comparison passed. In an optimized native stress
trial of 200,000 lookups over 4,000 recent entries (half missing), scans took
1,243.8 ms and indexed lookup 18.1 ms with identical hit counts. These are
component results; no game FPS or loading-time improvement is established
for this batch. The optimized release build succeeded.

An earlier uncapped loading trial also faulted on a CPU instruction another
thread had already replaced. Console-instruction handlers now snapshot code
under the publication lock and retry only an exact recorded replacement with
the faulting registers unchanged. The queued-fault regression failed before
the correction; all 76 Windows loader tests passed under Proton afterward,
including checks rejecting an unrelated jump or modified replacement.

The texture-detiling, fallback-upscaling and mesh-rest helpers now also use
the shared system-compiler/DXC path. On this card under Proton, synthetic
checks passed for GPU detiling byte for byte against the CPU across the
existing format/layout/mip cases, fallback upscaling's output pixels, and
binding/drawing the rest pipeline. GPU detiling remains opt-in
(`--set VICTORY_GPU_DETILE=1`); its frame-rate effect has not been measured.

To reproduce those hardware checks, cross-build the GPU library tests with
`--features diagnostics`, use Proton's native `d3d12,d3d12core,dxgi=n` DLL
overrides, and set `VICTORY_TEST_GPU_DETILE=1` plus `VICTORY_DXC` to the PC
compiler's Windows path. Run these filters, with `--test-threads=1 --nocapture`:

```text
gpudetile::tests::the_card_detiles_as_the_cpu_does
mesh_rest::tests::rest_pipeline_binds_draws_and_runs
upscale_fallback::tests::the_render_region_is_stretched_over_the_output
```

The focused launcher and GPU checks pass. Whole-tree validation is not green
on the starting checkout: native Linux compilation has unguarded Windows
references; PE tests assume the test executable is PE rather than ELF; three
BCPack oracle-parity checks fail; all-features Clippy rejects existing shader
warnings; and the asset-policy command rejects an existing long signature run
in `victory-loader/src/heap_sites/frame_users.rs`. The files changed for this
launcher and compiler fix pass that policy independently. None of those
whole-tree failures is being suppressed by this change.

For RAM pressure under recent Wine, opt into disk-backed console pages:

```sh
python3 scripts/play-linux.py /path/to/game.exe --set VICTORY_FILE_BACKED_PAGES=1
```

For a RAM-constrained host, use a disk filesystem with several GiB free,
rather than tmpfs. This can trade RAM pressure for disk stalls, especially
on a hard disk. See
[the file-backing measurements](linux-proton.md#wine-on-a-16-gib-rtx-4060-laptop-host).

On the 48 GB i7-9700F / GTX 1660 SUPER host, a bounded trial instead put
`[paths].physical_pages_dir` in Linux tmpfs, leaving the title and persistent
caches on the HDD. With the same A/B executable, 720p/30 FPS cap, RT off and
separated small-texture pools, the first frame with over 1,000 draws arrived
335.6 seconds after the first captured frame, versus 555.5 seconds with
HDD-backed pages. Including process startup, this was roughly 6 versus
9.5 minutes. These are single sequential runs with warm shader caches,
not a controlled repeated benchmark or proof of correct scene rendering.

The RAM-backed files peaked at 4.31 GiB, the process group at 16.5 GiB,
and no cgroup memory-limit or OOM events were recorded. Disk writes were
about 61 MB by the last sample, over 23 minutes into that run; the preceding
HDD-backed run had written over 11 GB by roughly 12 minutes. The different
durations preclude treating those totals as a matched throughput comparison.
This option needs substantial spare RAM, a process-group memory limit and
enough tmpfs capacity; it is unsuitable as a universal low-spec default.
Keep persistent caches and saves on disk. It does not establish a gameplay
FPS improvement: the scene advances and its workload changes.

Record actual present intervals with a unique CSV path visible to Wine:

```sh
python3 scripts/play-linux.py /path/to/game.exe \
  --set 'VICTORY_BENCH_CSV=Z:\path\outside\the\source\frames.csv'
```

Compare the same scene after shader compilation has settled, and exclude
menus/loading. The CSV records intervals and draw counts; a steady 30 FPS
needs about 33.3 ms per rendered frame. No sustained gameplay performance
claim follows from the graphics capability check or the 30 FPS limiter.


The subsequent combined trial reached its first frame with over 1,000 draws
at 251.9 seconds. It included the queue/landing/freshness fixes, small texture
placements, 64 KiB worker-local read-ahead and the private Wine server.
This is not a causal comparison: shader/OS caches, prompt timing and the
scene workload differed. Cutscene performance remained below the 30 FPS
target, with low-detail people and missing scenery before detailed assets
arrived. The user stopped the game. A late storage sample had about 560
requests waiting, 7.72 worker-equivalents spent reading and 3 MB/s output;
archive reads are a measured bottleneck rather than a proven sole cause.
Observed cgroup memory peaked around 14.94 GiB with no limit/OOM events.
The external RAM launcher now reserves at least 2 GiB of available RAM,
selects a 17–18 GiB hard limit and refuses to launch below 19 GiB available.
Persistent data and caches remain on the HDD.

A new opt-in `VICTORY_DSTORAGE_SHARED_READ_AHEAD=1` shares read-ahead blocks
between storage workers when `VICTORY_DSTORAGE_READ_AHEAD_KB` is nonzero.
There are 64 fixed slots: 4 MiB at 64 KiB per slot, at most 64 MiB with the
1 MiB width limit. Each slot serializes concurrent fills; different slots
read independently. Large reads and unbuffered/direct modes bypass it.
No request submission, scheduling, destination or completion order changes.
Errors retry the exact original read; short speculative reads ending before
the requested offset cannot report a false EOF. File identities prevent
reuse after closing/reopening files. New summary counters distinguish host
read calls/bytes from compressed source bytes, exposing speculative read
amplification. These are API byte counts, not physical disk-sector counts.

Seven portable cache tests cover 12,000 mixed file/offset/size requests,
short reads, EOF, failed speculation, collisions and simultaneous workers.
The concurrent locality fixture serves 256 nearby requests across eight
workers with one host fill. This establishes byte correctness and reuse
for that workload, not a measured title loading improvement. Shared mode
remains off by default pending a title comparison. The Windows/Proton
DirectStorage suite also passed: 36 tests, two benchmarks ignored, including
real buffered/overlapped file reads with shared caching enabled. The
optimized Windows release build succeeded; the game was not relaunched.


The CPU copy-back merge also had redundant work: it built byte-level change
runs although the caller only tested whether any existed, then allocated a
fresh vector to recover the original title bytes from its XOR mask. The
writer independently computes changed dwords from original and merged data.
The merge now retains original bytes directly in reusable scratch and leaves
that writer unchanged. CPU/GPU conflict handling is unchanged: a byte changed
by both retains the title's value. Unchanged gaps are still conditional writes;
no whole-range write or skipped synchronization was introduced.

A 4,096-case mixed CPU/GPU-write oracle checks merged bytes, retained original
bytes, exact read extents, unchanged surrounding bytes and no-write results.
In an optimized native stress benchmark, 2,000 64 KiB pieces with interspersed
CPU/GPU changes took 111.0 ms before and 31.6 ms after (alternating execution
order, seven measured samples per implementation). This compares the merge
and original-byte reconstruction, not a full frame; it excludes kernel reads
and actual writes into live title memory. No title FPS claim follows.

A separate native `O_DIRECT` archive-read probe was inconclusive for choosing
worker count: repeated deterministic offsets showed substantial cache effects,
so its apparent queue-depth speedups do not establish a useful game setting.
The worker count and request scheduling remain unchanged.

The copy-back change passed 137 selected GPU, merge, descriptor, watch and
worker regressions under Proton in each of the two write-notification modes
(five measurements ignored per mode). The runner requires the actual GPU
marker that physical writes reached both descriptor heaps. The optimized
Windows release build succeeded. These changes have not had a title run;
cutscene fidelity and the 30 FPS target remain unverified.


The current title log contains no calls to the HLE working-set or global
memory-status APIs. Their whole-process commit accounting is therefore not
an established cause of the observed delayed models, and was not changed.

The pooled texture allocator now keeps a counted index of free-range sizes
alongside its address-ordered ranges. A block whose largest free range is
smaller than a request can be rejected immediately, rather than walking all
its fragments under the pool lock. Widest-free queries also examine one
indexed maximum per block, instead of every free range. Address ordering,
first-fit selection, alignment, split/coalescing rules, resting periods and
GPU resource lifetimes are unchanged. The index adds one entry per distinct
free-range length, rather than one extra entry per fragment of equal size.

A 6,000-operation bitmap oracle verifies exact returned addresses, free ranges,
size counts and maxima after mixed allocations and releases; a separate
fragmentation regression preserves all 2,048 small holes after repeated
larger allocations fail. An optimized native stress probe of 25,000 impossible
allocations among those holes took 128.5–185.6 ms before and 0.030–0.031 ms
after. Building the fragmented state took 0.34–0.66 ms before and 0.44–0.46 ms
after, exposing the added index-maintenance cost as well. This is a deliberately
fragmented allocator workload, not a game-frame or load-time measurement.

The allocator change passed 33 selected pool and compressed-texture GPU tests
under Proton in each of ordinary and small-placement modes (three measurements
ignored). Actual GPU checks preserved 448 BC1/BC7 mip readbacks and 4,032 sampled
mip colours in each run; all 64 sampled textures used 4 KiB alignment in the
small-placement mode. The tests do not establish live-cutscene fidelity.
The optimized Windows release build succeeded; the game was not relaunched.


A bounded title trial with shared 64 KiB read-ahead reached its first frame
with over 1,000 draws at 293.9 seconds; the earlier worker-local/combined trial
reached that proxy at 251.9 seconds. The new run also included the copy-back
and free-range index changes. It is not an isolated cache A/B: caches and
scene timing differed. Both runs had a 17.5 GiB hard / 17 GiB high limit. No user prompt was observed and no automated input was sent.
A transient launcher invocation first rejected an unsupported `--fps`
argument without starting the game; the corrected command used the existing
low-spec 30 FPS preset and was dry-run checked before launch.

In the new run the first 527 scene intervals had an 82.6 ms median, versus
73.1 ms in the earlier run; these are changing scene workloads. The observed
cutscene still had late low-poly people and missing scenery, around 10 FPS
in one capture. The trial was stopped after roughly 6.3 minutes of captured
frames. This does not establish the 30 FPS target or a fidelity improvement.
The kernel cgroup peak was about 16.32 GiB (periodic samples saw 16.12 GiB),
with no high/max/OOM events.

Storage counters over completed reporting intervals summed to 59,691 host
read calls and about 5,106 MB fetched versus 2,297 MB of requested file source
(the MB counters truncate within each interval; unfinished work is excluded).
Later intervals could fetch 34–38 MB for only 4–8 MB requested, with nearly
all eight workers occupied reading. Shared prefetch reduces some calls but
also adds substantial read amplification on this workload. It remains off
by default; this run gives no reason to make it the low-spec preset.
A request-metadata trace was recorded in tmpfs and copied to the HDD after
stopping. Offline cache models expose call/byte tradeoffs, but omit real
concurrent replacement order, OS caching and physical seek costs; their
outputs are not predictions of load time.


Shared read-ahead now uses a cover of known submitted source ranges instead
of blindly filling the aligned window. The worker examines at most 64 reads
per lane and 256 total, at its own priority and from the same file object,
while it already holds the scheduler lock. Unsubmitted commands, memory
sources and raw reads cannot enlarge the cover. No request is started,
decoded, written or completed by this look-ahead. A copied hint is scoped to
the executing worker and restored on exit; there is no scheduler lock during
I/O. Covers stay within one configured-width block, can include gaps between
submitted ranges, and are validated again by the cache. Isolated misses read
exactly the original bytes. A hit can reuse an earlier cover even without a
new hint. All of this remains behind the existing opt-in shared-cache switch.

The expanded Windows suite exposed an earlier read-ahead correctness bug:
a raw read may target temporarily read-only title memory. A kernel file read
reports that as a retryable error, whereas copying from the cached source can
fault inside the layer. Both shared and worker-local caching now apply only
to compressed sources, whose destination at read time is the layer's own
scratch buffer. Raw direct/page destinations retain the existing kernel
read/retry path. The protected-destination regression passes with read-ahead
configured; disabling caching entirely is not needed to retain that contract.

Ten portable cache/planner tests passed, covering exact isolated reads,
invalid covers, EOF/errors, overflow, file changes, known-neighbour reuse
and concurrent fills. A scheduler regression checks submission, source-kind,
file and priority filtering without changing queue/running counts, plus hint
restoration through unwinding. A replay of all 80,508 completed file requests
from the saved trace, with generated synthetic bytes, preserved every byte.
The aligned-window path fetched 5,158,151,269 bytes in 59,681 calls; the revised
path fetched 2,391,165,204 bytes in 60,756 calls for 2,347,104,908 requested bytes.
This replay uses recorded start/submission times and same-lane nearby requests;
it does not reproduce simultaneous I/O, priority changes, OS caching, HDD
latency or game logic. It demonstrates the call/byte tradeoff on that metadata,
not faster loading or improved cutscene FPS.

All 40 Windows/Proton DirectStorage tests passed with shared caching off and
on, both with a 64 KiB read-ahead setting (two benchmarks ignored per run).
This includes protected raw destinations, file read modes, pending covers,
queue priority, staging limits and ordered completion/failure reporting.
The corrected optimized release build succeeded. No game launch was performed
for this revision; the shared mode remains opt-in pending a new title trial.


The machine-specific RAM launcher also has an explicit
`VICTORY_FAST_LOAD_MEMORY_GIB=16|17|18` process-group ceiling. Its default
remains 18 GiB (and still requires at least 19 GiB available for its smallest
17 GiB default group). An explicit 16 GiB ceiling requires at least 18 GiB
available, sets MemoryHigh to 15.5 GiB and retains the same 2 GiB desktop
reserve. Three launcher tests cover the original defaults, rejection limits
and headroom across both budget ranges. This is a bounded trial option, not
a verified lower memory requirement for the full game. The preceding run's
16.12 GiB peak sample included about 1.46 GiB inactive file cache; whether a
smaller ceiling causes throttling must be measured, not assumed.

The subsequent queue-aware title trial reached its first frame above 1,000
recorded draws at 263.080 seconds (frame 7,732), versus 293.867 seconds in the
preceding aligned-cache trial. These runs differ in memory limits and cache
state, so this is not an isolated speedup measurement. Completed 5-second
intervals reported about 2,680 MB fetched for 2,635 MB requested, compared with
5,106/2,297 MB previously. The read queue still took minutes to drain. The
16 GiB group reached a kernel-recorded peak of 16,643,960,832 bytes and **838
MemoryHigh events**, although there were no max/OOM events. Later frame times
are consequently confounded by memory throttling. People and scenery still
arrived late; the title was stopped. This does not establish correct cutscenes
or 30 FPS.

An optional **archive layout cache** now addresses the remaining scattered HDD
reads. `scripts/build-archive-cache.py --trace PATH --game GAME_DIR --output NEW_DIR`
merges overlapping/nearby successful file-source requests and packs their exact
bytes in first-use order. All game-derived output must be outside this checkout,
and the original archives are only read. The builder requires its planned size
plus 2 GiB free space, bounds its copy buffer, rejects traversal/out-of-file
ranges, checks source size/mtime before and after, and verifies a SHA-256 of the
entire written cache by reading it back. An existing output directory is never
overwritten. Building the cache is a one-time cost and can itself take minutes
on a HDD; it is intended to accelerate subsequent loads.

Set `VICTORY_DSTORAGE_ARCHIVE_CACHE` to the cache directory's **Windows path**
(e.g. with the Linux launcher's `--set`). It is off by default. At source open,
the reader checks archive size/mtime and packed-file size/mtime. The packed file
is opened without write sharing. Only completely contained ranges are mapped;
uncovered, stale or unreadable entries fall back to the original archive.
Kernel file I/O remains responsible for writing raw title destinations, including
temporarily protected pages. Request priority, decompression and completion
order are unchanged. Runtime identity checks are metadata checks, not a fresh
cryptographic verification of every archive or cache byte at launch.

Synthetic checks cover every packed byte against two source files, first-use
ordering, overlap merging, excluded failed/memory requests, path/bounds rejection,
15,000 range boundary queries, index overflow/overlap rejection, all four Windows
read modes, truncation fallback and actual protected-memory retry. All 45
Windows/Proton DirectStorage tests pass with shared read-ahead both off and on
(two benchmarks ignored each); four portable Rust and two Python tests pass.
The optimized Windows release builds successfully. These tests establish cache
routing correctness on synthetic data, not an observed game load-time gain.

The first layout-cache trial exposed a path-normalisation mismatch: the builder
normalised `G:\.\...` through `PureWindowsPath`, while the reader rejected the
harmless dot component and bypassed many data files. The reader now normalises
these components while continuing to reject parent traversal. Both portable
path tests and an optional Proton metadata check use the actual dotted path
form. All 79 source identities match between Linux and Windows/Proton.

With that correction, a bounded cold-pack trial reached its first frame above
1,000 draws at 120.497 seconds and above 5,000 draws at 203.079 seconds. The
previous queue-aware trial crossed both thresholds at 263.080 seconds. These
are draw-count milestones, not complete loading/cutscene correctness measures:
the early scene was sky, and a later capture showed characters/buildings with
tearing and late detail at about 12 FPS. Memory limits/cache state differ from
the previous run. The 17 GiB group peaked at 14,371,721,216 bytes with no
MemoryHigh/max/OOM events. The game was stopped, and subsequent work was
explicitly restricted to checks without launching it.

The builder now accepts repeated `--trace` arguments. Combining three profiles
plans 2,794,087,801 packed bytes in 38,062 ranges, versus 2,352,088,299 bytes in
the original single-profile cache. A headless replay through the **production
Rust index parser and lookup** contains all 280,573 successful nonempty
file-source requests across those profiles (7,803,649,723 requested bytes),
with zero uncovered requests. This proves coverage of these recorded profiles,
not future areas or memory-source requests. Linux preallocation reserves the
packed file before writing, reducing fragmentation and discovering ENOSPC early.

Read-ahead now checks packed coverage before speculation. If the current
request fits the packed file but a larger proposed fill does not, the fill
cannot turn that hit into an original-archive read. Existing window hits remain
usable; absent cache entries preserve the original read-ahead behaviour. A
synthetic regression deliberately gives the original and packed files different
bytes, exercising both handle/overlapped modes and shared/local windows, so an
accidental archive fallback is observable. All 47 Windows/Proton storage tests
pass in both shared modes (two benchmarks ignored each), and the release builds.

`scripts/warm-archive-cache.py --cache DIR -- COMMAND...` optionally verifies
and reads the small packed file sequentially before starting the launcher. It
checks file size/mtime and the builder's complete SHA-256, hashes 8 MiB views of
a read-only file mapping, limits the cache to 4 GiB and requires cache-size-plus-2-GiB available
RAM. The mapping stays open while the delegated command runs. Pages remain
reclaimable; it neither locks memory nor copies to an SSD or RAM file. `--dry-run`/`--check` do not preload. A sequential read/verification of
the 2.2 GiB pack took 27.048 seconds on this HDD. Residency and headless I/O replay
are checked separately: a preload time alone does not show an end-to-end load
gain, and competing I/O/memory use can evict cached pages. Python tests also
reject same-size/same-mtime cache corruption using its full digest; all 18 Linux
helper tests pass. The combined cache and sequential-preload launch path have
not been tested by launching the game.

Preload validation caught a real distinction between a closed buffered read
stream and faulting the file through a read-only mapping. In a controlled
residency check with the builder briefly paused, the buffered pass left 89.242%
of the 2.2 GiB pack resident. The mapped implementation left **100% resident**
immediately after verification and five seconds later. The launch helper keeps
that mapping open while its delegated command runs; it is still reclaimable,
not mlocked. This is a measured residency observation, not a promise against
later system-wide pressure.

A subsequent headless read replay, run as the mapped preloader's child while
the HDD cache build continued, read all 93,647 file requests of the first
profile (2,684,895,952 bytes) in 5.501 seconds, including a SHA-256 of the returned
stream. The digest matches the earlier replay. Its preceding verification pass
took 4.427 seconds with much of the pack already resident. The earlier 27.048
second measurement was a cold-file sequential verification, not this warm pass.
An earlier buffered diagnostic replay was interrupted for the residency check
and competed with the builder; it is not a fair timing baseline. None of these
headless read timings includes decompression, title code, pipeline creation,
GPU work, or frame rendering, so they must not be presented as game load times.

The combined 2.6 GiB cache finished building and passed full read-back SHA-256
verification (617.915 seconds including competing headless I/O/residency checks).
Its published index, parsed by the production Rust reader, covers all 280,573
recorded successful file requests; the optional Proton check matches all 79
source identities using dotted paths. The preallocated file has 175 extents
versus 189 for the smaller original pack. The machine-specific
`/gay/gta/PLAY_LINUX_HDD_CACHE.sh` delegates through the mapped preloader to the
existing private-runtime RAM-pages launcher, keeps the 30 FPS/RT-off settings,
and passes a dry-run check. It has **not** launched the title: the latest user
instruction is to continue with code/tests without further game launches.

### Non-cache work: completed GPU readback batching

The synchronous card-back path now groups readbacks from already completed
flights before waiting for their fetched bytes. `VICTORY_CARD_FETCH_BATCH=0`
restores per-plan grouping; batching is enabled by default. Transfers are
bounded to 16 MiB, or 1 MiB under residency pressure. Allocation refusal can
step down to complete 64 KiB pieces. Original pieces and per-plan CPU merge
order are preserved: splitting a piece changes the mirror update boundaries,
and overlapping plans must not merge concurrently. The relay backend is
unchanged. This removes queue submissions/waits, not disk reads or game work.

Card merge jobs also reuse their original-byte scratch allocation and avoid
clearing already initialised scratch before a successful read overwrites it.
The GPU-wins synchronous merge and CPU-wins back-piece merge retain their
separate semantics. A 6,000-case byte oracle checks the synchronous merge,
including its retained original bytes and CPU mirror, with varying sizes.

Optimised headless Proton tests passed 150 checks in each of four combinations
of batching on/off and guard/page-write tracking. A real-device test exercises
nine partially overlapping completed plans and checks every resulting title
byte against the former per-plan algorithm. It records nine fetch waits with
batching off and one with batching on. The pure layout oracle also covers
4,096 generated cases, whole-piece preservation and allocation stepdown.

An ignored Windows/Proton benchmark compares scratch reuse with the previous
per-piece allocation over 2,000 64 KiB pieces per worker. Median elapsed times
were 21.648 ms before versus 22.347 ms after with one worker, and 47.872 ms
versus 42.783 ms with eight workers. This is a parallel allocation improvement
with a small serial regression, not evidence of an overall FPS or loading-time
gain. No game launch was used for these tests; cutscene correctness and the
30 FPS goal still require eventual end-to-end validation.


### Non-cache work: direct texture invalidation collection

Placed-texture remap and physical-write passes now append selected descriptor
slots into one result vector. The remap path previously built a temporary
start-address vector and a temporary slot vector for every range, including
another B-tree lookup for each start it had just found. Physical-write passes
built a slot vector for each range. Short-upload retries also append directly
from the start's slot set. Final sorting, deduplication, table ownership,
first-upload handling, per-heap cursors and bake timing remain in place.

The lookup preserves the distinction between remaps and physical writes:
a write starting exactly at a packed texture excludes its predecessor,
whereas a remap includes that predecessor when its full span reaches the
range. Per-slot viewed-level ends still filter the candidates. A generated
4,096-query test compares both modes against the former selection over a
2,048-start map with two aliases of different viewed lengths at each start.
An extracted native build of these actual selection functions passes; the
Windows/Proton integration passes 151 checks in each of guard and page-write
tracking modes, including physical writes reaching both descriptor heaps and
the completed-flight readback test. Seven measurements remain ignored in the
ordinary runs.

The ignored collection benchmark ran separately under Proton, using the
optimised Windows build, eight interleaved rounds and 262,144 queries per
sample (first round discarded). It includes final sorting/deduplication and
checks identical result vectors. Median remap collection was 205.510 ms before
versus 100.155 ms after (51.3% less time); physical-write collection was
129.184 ms versus 101.167 ms (21.7% less). These are synthetic collection
measurements, not end-to-end load-time or FPS improvements. No game was
launched, and no new asset cache is involved.


### Snapshot scheduling experiment: production path retained

The existing synthetic frame-refresh measurement under Proton, with chunk
size four and guard tracking, took 33.08 ms per synthetic frame (7.37 ms for
the full-range submission and 25.72 ms for the other 29 combined). This is a
headless workload with concurrent landings, not a game frame or FPS result.
The previous game log recorded roughly 26–64 MiB of snapshots per frame in
sampled intervals, alongside 887 MiB of GPU buffer copies already allocated.

A scoped snapshot scheduler was compared with the owned-job scheduler. It
preserves the original 1 MiB boundaries and copy/store-fence instructions,
using a flat part list and the existing scoped workers. Short measurements
were mixed: the largest case initially improved 3–7%, then slightly regressed.
A longer run, timing 32 batches per sample over eight interleaved rounds and
discarding the first round, found these median milliseconds per batch:

| Batch | Existing jobs | Candidate (existing path below 16 MiB) |
| --- | ---: | ---: |
| 8 MiB / 2,048 ranges | 1.010 | 0.995 |
| 64 MiB / 1,024 ranges | 5.015 | 5.002 |
| 144 MiB / 144 ranges | 11.550 | 11.418 |

That difference is insufficient to justify changing production scheduling.
`take_snapshots` retains the established owned-job path; there is no new
runtime switch. The candidate is compiled only for tests, with the ignored
`bench_scoped_snapshot_jobs` measurement. A new 20 MiB oracle checks both
schedulers against independent expected bytes, including gaps, empty ranges,
unaligned edges, multiple job boundaries, and ordinary/streaming modes. The
optimised Proton suite passed 152 checks in both guard/page-write modes while
exercising those copy paths; eight measurements were ignored in ordinary runs.
No game was launched and no additional asset cache was introduced. Further
work should target actual copy/comparison volume rather than assuming that
fewer scheduling allocations necessarily improve frame time.


### Partial-word SIMD comparisons

GPU merge ranges are clipped at their first/last changed byte. Previously,
`word_runs` and `word_runs_and_update` required both a four-byte-aligned title
address and a length divisible by four before using AVX2. An edge-cut range
therefore used scalar byte-run extraction over its entire length, even when
nearly all of it consisted of full dwords.

The AVX2 path now compares a clipped head of at most three bytes, full interior
dwords, and a clipped tail. Boundaries follow the title address rather than
the host pointer's alignment. Adjacent emitted runs still coalesce, and the
fused update changes the same complete/clipped words as the former scalar
path. Edge-cut spans shorter than 259 bytes keep the scalar path, avoiding a
larger vector run allocation where there may be no full 256-byte SIMD block.
Unequal lengths and processors without AVX2 retain the scalar fallback.
No additional asset cache or VRAM allocation is involved.

A 4,096-case oracle varies lengths, title-address alignment, host slice offsets
and changed runs. It checks exact run vectors against the scalar algorithm
and every resulting byte of the fused update. Extracted original/current
production functions also pass this oracle as native Linux and optimised
Windows binaries. The standalone Windows comparison includes unchanged,
sparse, mixed, dense and last-byte-only cases, plus the original aligned
65,536-byte path as a control. An initially noisy last-byte update sample was
repeated; the repeat improved that case too. Full raw timings remain outside
the repository with the other machine-specific test artifacts.


The final extracted-function Windows/Proton run compared 512 pieces per sample,
six interleaved rounds with the first discarded, at title address `0x1001`
with 65,533 bytes per piece. Median times, in milliseconds:

| Contents | Old compare | SIMD compare | Old compare/update | SIMD compare/update |
| --- | ---: | ---: | ---: | ---: |
| Unchanged | 1.711 | 0.897 | 2.476 | 1.950 |
| Sparse changes | 5.799 | 1.056 | 6.887 | 2.235 |
| Mixed changes | 27.820 | 6.069 | 37.250 | 7.372 |
| Dense changes | 12.225 | 1.192 | 14.486 | 2.640 |
| Last byte only | 1.823 | 0.960 | 2.707 | 1.989 |

The aligned control remained broadly similar with small gains/losses across
patterns; these are not blanket speedups for the existing aligned path. The
large benefit is removing the scalar fallback for substantial clipped spans.
These timings do not establish a game load-time or FPS improvement. No game
launch was used.

The final repository GPU test build passed 153 checks in each of guard and
page-write tracking modes (nine measurements ignored), including the exact
edge oracle, actual overlapping-plan GPU readback and descriptor alias/write
checks. The oracle also explicitly checks every address alignment around
256/512-byte boundaries and tiny/64 KiB spans. The ignored in-crate Windows
measurement corroborates the extracted harness: mixed-change comparison took
27.436 ms before versus 6.398 ms after; compare/update took 37.654 ms versus
7.716 ms, each over 512 pieces with eight interleaved rounds (first discarded).
Unchanged and last-byte controls improved in that run as well. Those component
results are not evidence that the title meets its 30 FPS cap.


### Reusable upload run scratch and scalar run emission

The page upload comparison now fills a worker-owned run vector instead of
allocating and freeing one for each page. It is cleared before every
comparison; page-local run counts and conversion to buffer offsets remain as
before. The existing thread-local title-byte buffer and the run vector are
borrowed together. Retention is bounded by one page's run density, not by the
number of frames. This is CPU scratch reuse, with no new asset cache or VRAM
allocation; source reads keep their original 64 KiB page boundaries.

Short scalar spans now emit clipped dword runs directly from the existing
byte walk, eliminating its intermediate byte-run vector and final temporary
word-run vector. Stores still happen once per complete emitted run, preserving
the original behaviour for dense spans. The fallback for unequal lengths and
large non-AVX2 comparisons remains available.

A 4,096-case oracle reuses the same output through varying lengths, word
alignments and changes, checking exact ranges, every resulting mirror byte and
retained capacity. Additional alternating-word 64 KiB cases grow the list to
thousands of entries, followed by empty/short unchanged inputs to catch stale
runs. A real GPU-backed upload-refresh test executes the production `take`
loop under the submission lock and checks every mirror byte plus independent
byte-wise dirty-word coverage, including partial pages, short spans, a page
boundary, and unchanged passes after changed passes. Both guard/page-write
configurations pass 155 targeted checks (nine measurements ignored), with
positive markers for that refresh, GPU readback and descriptor alias checks.

An extracted-original/current Windows harness also passes the range/mirror
oracle. Its eight interleaved timing rounds discard the first and include
common input resets and thread creation in both modes. Each worker processes
2,000 pieces at smaller sizes or 512 at 64 KiB. Representative mixed-change
medians from the final run, in milliseconds:

| Piece size | Workers | Original allocation | Reused output |
| --- | ---: | ---: | ---: |
| 127 bytes | 1 | 0.903 | 0.296 |
| 127 bytes | 4 | 1.186 | 0.651 |
| 4 KiB | 1 | 4.307 | 1.687 |
| 4 KiB | 4 | 7.443 | 2.485 |
| 64 KiB | 1 | 12.367 | 6.500 |
| 64 KiB | 4 | 25.078 | 7.016 |

Repeated four-worker mixed-change cases improved roughly 3–5 times; other
patterns showed smaller gains and timing variation, including regressions in
some unchanged/dense controls. These component measurements do not establish
an overall frame-time or loading improvement. No game launch was used.

### Controlled title test and launch-budget pool sizing

A controlled HDD run after the readback, invalidation and upload-comparison
changes used the union archive pack with mapped warmup, RT off, the 30 FPS cap,
and the same 17 GiB cgroup maximum / 16.5 GiB throttle line as the previous
corrected-cache test. Warmup verification took 18.063 seconds. The first frame
above 1,000 draws arrived at 69.066 seconds of the game's frame clock, and the
first above 5,000 at 109.898 seconds (previously 120.497 / 203.079). These are
render-work milestones, not full loading completion. The cache/preload and
several GPU changes differ together, so this does not isolate any one fix.
A captured cutscene showed detailed faces and clothing; the user still reported
brief loading screens on camera changes. That issue is unresolved.

Frame rate remained unacceptable: about 6 FPS over an early 30-second scene
interval, then about 2–3 FPS, and below 1 FPS at the end. The final interval was
heavily affected by cgroup throttling: `memory.high` events climbed to 24,004,
with a peak of 17,888,051,200 bytes and no OOM/max events. The isolated game was
stopped and its remaining Wine helpers cleared. Test artifacts are outside the
repository under `/gay/gta/victory-linux/noncache-speedups-*`.

The run exposed a pool-sizing mismatch: Wine reports the machine's roughly
48 GB of RAM while this game group can use only 17 GiB. The Linux launcher now
finds the smallest finite cgroup-v2 `memory.high`/`memory.max`, including parent
groups, and passes its MiB budget as `VICTORY_HOST_RAM_MB`. The residency
classifier clamps the OS total to that value when sizing existing pools.
Explicit inherited and `--set` values retain precedence, and individual pool
switches continue to override their defaults. Unknown/zero/overflowing values
cannot inflate the OS total or invent a successful memory sample.

This enables the existing small/limited-memory defaults inside a limited
launch: for example, upload spare ceilings are 128 rather than 1,024 MiB per
kind, exact-view recycling 64 rather than 320 MiB, and buffers made ahead 512
rather than 4,096. These are ceilings and defaults, not guaranteed reclaimed
bytes. Live resources and retirement/quarantine rules are unchanged. This
addresses retention before pressure builds; it is not evidence of improved
FPS, and has not yet been tested in another title launch.

Validation of launch-budget sizing: 20 Linux helper tests passed, including
nested parent limits, the soft throttle line, unlimited/malformed inputs and
explicit-setting precedence. The optimized Windows GPU suite passed 161 tests
in each of guard and page-write modes (nine measurements ignored), with an
explicit 16,896 MiB classification marker in both, plus the positive hardware
markers for upload mirrors, overlapping-plan readbacks and descriptor aliases.
Texture expiry still samples actual system RAM independently of pool sizing.
The production release build also passed (55.04 seconds); its log is outside
the repository at `/gay/gta/victory-tests/ram-budget-release-build.txt`.

### Reuse resident readback capacity under pressure

The synchronous card-readback batch limit formerly fell from 16 MiB to 1 MiB
under host-memory pressure regardless of the fetch buffer already owned.
Ordinary fetch allocations round to 16 MiB, so a 10 MiB fetch could submit and
wait ten times while retaining the same 16 MiB mapping throughout. The limit
now reuses existing capacity up to 16 MiB; pressure still starts at 1 MiB when
there is no reusable capacity. Allocation refusal retains the existing bounded
stepdown path. No flight completion or CPU merge dependencies are relaxed.
A structural check packs the same 160 whole 64 KiB pieces into ten batches
without reusable capacity and one with a retained 16 MiB buffer, verifying
identical piece order and coverage.

Adjacent GPU copy commands are now joined only when they name the same live
buffer and contiguous source and destination bytes. The iterator performs no
allocation. Gaps, overlaps, different buffers and destination gaps remain
separate. CPU merge pieces and plan boundaries are unchanged: combining the
copy commands must never combine the first/last-change stretches of CPU
merges. A 4,096-case byte oracle covers changing buffers, source gaps,
destination gaps and backwards/overlapping source spans, plus overflow and
an explicit 256-piece / one-command contiguous case. The real overlapping-plan
GPU regression also counts emitted copy commands and requires fewer commands
than selected pieces while checking the full title-memory result.

### Recoverable pipeline allocation failures

The controlled run recorded graphics/mesh pipeline creation failures with
`E_OUTOFMEMORY`. Those failures used to become permanent `None` results for
that pipeline, even after memory recovered. A healthy device's OOM now uses
the existing pending/requeue mechanism with a five-second cooldown; admission
refused by the memory guard keeps its one-second cooldown. Missing device
capabilities, invalid arguments, device removal and panics remain terminal.
A later successful build is still recorded even if an earlier fallback in the
same attempt reported OOM. The guard cannot shorten a driver OOM's cooldown.
This is recovery from transient failure, not proof that it caused the user's
camera-change loading screens or that those screens are fixed.

### Exact live buffer aliases share one mirror

Two simultaneously registered buffer objects with the same virtual start and
end now share one host `Shadow`, including its CPU/GPU storage and writeback
tracking. Allocation publishes the mirror to all existing exact aliases; a new
registration can reuse an exact live alias. Different extents and starts do
not share, and no weak cache can resurrect a mirror after registrations end.
The fast lookup path remains unchanged. This removes redundant allocation and
refresh work rather than changing assets or rendering quality; the actual
savings depend on the title's live aliases and are not yet measured in-game.
The asset-free GPU check exercises aliases registered before and after
allocation, releases one alias, checks every byte after two refreshes, keeps a
different extent separate, and requires a fresh allocation after all original
registrations end even while an old mirror is still referenced.

Validation for these changes: the final optimized GPU test build passed 184
targeted checks in each of four configurations (batch on/off crossed with
guard/page-write tracking; nine measurements ignored). Each run positively
executed the live-buffer alias test and verified the overlapping-plan byte
oracle. That hardware oracle emitted 17 GPU copy commands for 25 selected
pieces, with one fetch wait when batching is enabled and nine with it off.
The suite also covers the driver OOM cooldown/terminal-error distinction,
retryable pending pipelines, existing memory-guard deferral and panic recovery.
All 20 Linux helper checks pass. No title launch was used for these fixes;
actual game memory savings, FPS, and camera-transition correctness remain
unverified. Logs are outside the repository in `victory-tests/alias-recovery-*`
and `build-tools/view-tree-runtime-tests/alias-recovery-*` under `/gay/gta`.
The production release build passed in 55.12 seconds; the build log is
`/gay/gta/victory-tests/alias-recovery-release-build.txt`.

### Share completed indirect scratch across live command lists

`HostList::indirect_args` previously stayed attached to its list at reset,
retaining that list's largest indirect-argument scratch until the list itself
was destroyed. Batched scratch already returned to a common pool, but this
unbatched buffer did not. With many long-lived title command lists this kept
one allocation per historical list rather than per concurrent recording.

A reset now offers eligible, GPU-complete indirect scratch to the existing
UAV pool (`VICTORY_INDIRECT_SCRATCH_RECYCLE=0` retains the former ownership for
comparison). This adds no new pool or asset cache and uses the existing size
buckets. Both the explicit close transition and the buffer decay relied on by
`VICTORY_CLOSE_LEAN` leave completed storage in COMMON. Active recordings and
in-flight lists retain exclusive ownership. Scratch larger than the pool's
16 MiB item limit remains on its list, as does an allocation rejected by a
full pool: neither case forces repeated driver allocation. Pool admission
moves ownership directly without allocating an intermediate vector. Shader
inputs, output sizes, and rendering settings are unchanged.

The asset-free GPU test keeps 32 lists alive, copies a different complete
1 MiB payload through each list's indirect scratch into a mapped fetch buffer,
waits for completion and checks every byte before reset. Recycling should use
one shared allocation where the old ownership uses 32, with no buffer pinned
by reset lists in the shared case. The test also verifies that a full pool
leaves a usable allocation on its owner. The existing UAV-pool lifecycle test
checks growth within a recording, GPU barriers, reuse, and in-flight retirement.
Actual title memory savings and frame-rate effects remain to be measured.

The final GPU suite passed 188 targeted tests in each of four configurations:
recycling on/off crossed with guard/page-write tracking (10 measurements
ignored). With recycling on, the live-list test used one 1 MiB scratch buffer
and reset lists pinned zero bytes; with it off, the same payloads used 32
allocations and reset lists pinned 33,554,432 bytes. Every complete GPU payload
matched in all four runs. This saves 31 MiB of scratch in that sequential-list
case and avoids 31 allocations; it does not establish a game-wide RAM or FPS
change. The full-pool fallback and the existing in-flight retirement/growth/
reuse checks also pass. Test/build logs are outside the repository under
`/gay/gta/victory-tests/indirect-scratch-*` and
`/gay/gta/build-tools/view-tree-runtime-tests/indirect-scratch-*`.
The production release build passed in 51.41 seconds; its log is
`/gay/gta/victory-tests/indirect-scratch-release-build.txt`. No game launch was
used for this change.

### Preserve the launch memory budget through Windows startup cleanup

The first controlled `memory-fps` attempt exposed an integration gap: Linux
correctly passed `VICTORY_HOST_RAM_MB=16896`, but `play::prepare` cleared that
setting before the renderer initialized. The renderer still chose five workers
and did not log the effective pool budget. The attempt was stopped before a
scene-heavy frame and preserved as an invalid budget-sizing comparison.

The startup cleanup now treats this value as launch infrastructure alongside
paths and adapter selection, preserving it across `play` and menu restarts.
A new check executes the actual case-insensitive cleanup predicate for upper,
lower and mixed-case names; similarly prefixed stale names and old frame-rate
settings still clear. All 31 Windows `play` tests and all 20 Linux helper tests
pass, and the production release build passed in 5.56 seconds. This corrects
propagation, not the cgroup limit itself. Logs are outside the repository under
`/gay/gta/victory-tests/launch-budget-kept-*`.


### Controlled run with the effective launch budget retained

The corrected run (`victory-nvidia-play-20261130-200232-300.log`) positively
logged physical 48,094 MiB and effective 16,896 MiB. Its game group peaked at
16,657,776,640 bytes (15.51 GiB), with zero memory.high, max, OOM or OOM-kill
events. The last 30 seconds of the complete frame CSV averaged 11.28 FPS,
with median 75.218 ms and p95 195.302 ms. The first >1,000-draw frame was at
93.591 seconds and the first >5,000 at 100.039 seconds. Those milestones are
not scene-matched comparisons. The game trace ends at 344.340 seconds;
launcher/cleanup wall time includes waiting for Wine helpers to exit.

Detailed characters appeared, but this does not establish full cutscene
correctness. The user still reports loading-screen flashes at camera cuts.
There were 66 unique logged pipeline-allocation failures despite avoiding
cgroup throttling. The log contains no compositor base-plane fallback warning.
Both pipeline memory and frame preparation/readback remain investigation
priorities. No 30 FPS or camera-transition fix is claimed. Full artifacts and
the final summary are outside the repository under
`/gay/gta/victory-linux/memory-fps-fixed-*`.


### Reduce CPU allocation and comparison work in completed readbacks

The default serial `card_backs` merge now keeps its two temporary byte vectors
across completed plans and transfer batches within the call. Previously each
plan allocated and dropped its own scratch. Access order and merge boundaries
are unchanged; nothing persists beyond the call and no asset cache is added.

For optional `VICTORY_WIDE_MERGE=1`, per-plan counters cover only the selected
plan's contiguous range-ID envelope. They previously allocated and scanned
counters for every range in every plan, once per parallel plan. Missing range
IDs remain zero and CPU merges still finish one plan before the next begins.

The kernel-copy fallback (`VICTORY_SAFE_COPY=0`) used to re-scan both byte
arrays and allocate new vectors when exact writeback found over 64 runs.
Joining the existing exact dword runs in place produces the same 32-byte-gap
fallback without that second scan. The normal fault-safe AVX2 put is unchanged.
These optional-path improvements are not claimed as default-game FPS gains.

Validation compares gap joining against the original byte-rescan oracle over
4,096 inputs, all four absolute dword alignments and seven gap sizes, including
full pages and partial words. The asset-free GPU readback oracle now includes
many overlapping, differently cut ranges per plan, exercising parallel merges
at nonzero range IDs as well as the default serial path. Both wide-merge configurations passed 189 targeted tests (11 measurements
ignored), crossing guard and page-write tracking. The serial GPU oracle also
passed with fault-safe copying disabled and batching on/off: all title bytes
matched, with one joined GPU fetch or nine separate fetches as requested.
The expanded case exercised 226 distinct pieces and 130 coalesced GPU copies.
No game was launched for these changes.

The production release build passed in 49.64 seconds. The kernel-copy fallback
run-selection benchmark uses 512 clipped 65,533-byte inputs per sample,
alternates old/new order and reports the median after warmup. This measures
only fallback CPU run selection, not the default fault-safe write or FPS.
Logs are outside the repository under
`/gay/gta/victory-tests/writeback-cpu-*` and
`/gay/gta/build-tools/view-tree-runtime-tests/writeback-cpu-*`.


### Coalesce readback commands in the active relay path

The preceding synchronous `card_backs` optimizations did not change the
relay's own `relay_card_back` recording loop. The controlled run uses
`VICTORY_RELAY=2 VICTORY_RELAY_COPY=1`; its landing statistics show hundreds
of pieces per frame. That loop still issued one `CopyBufferRegion` per piece,
including contiguous pieces of one live buffer and contiguous destinations.

The relay now uses the same adjacency-only GPU-copy iterator as synchronous
readbacks. Original landing pieces, hashes, suspect tracking, fetched offsets,
queue/fence order and CPU merge boundaries stay intact. Hash-validation mode
coalesces its whole-piece copies rather than the clipped landing inputs.
The Arc owners remain alive through GPU completion and CPU merging. No buffer
size, memory budget, image setting or persistent cache changes.

An asset-free test uploads a synthetic payload to an actual device-local
buffer, calls the production relay, and compares every fetched byte and
merged title byte against the independent expected result. Unrelated CPU
changes survive. Seventeen contiguous pieces record one GPU copy command.
Five isolated runs passed: graphics queue with landing off/on, copy queue
with landing on, and copy queue with whole-piece hash checking and landing
off/on. Every run positively confirms the actual queue and hardware path.
The reduction is a command-count result, not a measured game FPS gain.
Logs are outside the repository under `/gay/gta/victory-tests/relay-coalesce-*`
and `/gay/gta/build-tools/view-tree-runtime-tests/relay-coalesce-*`.

The wider regression suite passed 195 targeted tests in each of guard and
page-write tracking modes (12 measurements ignored), including relay ordering,
flagged-range selection, suspect/hash checks, GPU payloads, overlapping merges,
allocation recovery and descriptor consistency. The production release build
passed in 47.15 seconds. No game launch was used for this change; actual frame
rate and camera-change loading remain unverified by this component test.


### Avoid event calls for already completed host fences

`wait_host_fence` previously always armed an event and waited on it, including
when overlapping CPU work had already allowed its GPU target to finish.
It now queries completion once and returns only for a valid completed target.
There is no spin loop. An incomplete target still arms and waits on the owned
event, checks wait status and verifies completion afterwards. The device-loss
sentinel `u64::MAX` remains a failure, including at the initial check.

Relay readbacks now use this checked helper as well. Previously they ignored
the wait status and did not verify the fence value before reading the mapped
results. Queue ordering and the `meanwhile` callback remain as before; only
the wait after that callback changes. Diagnostic fetch-wait time now includes
event arming when needed, in addition to the actual wait.

A new device-backed test deliberately starts with a signalled event and a
completed fence. The completed path must leave that event signal intact.
For an incomplete target, a separate thread waits until this particular
fence enters event arming before signalling it; the test checks completion
at return and that the completion event was consumed. Per-fence test-only
instrumentation prevents unrelated concurrent tests from satisfying the gate.
An isolated alternating benchmark measures the previous event path against
the completion query on the same already completed D3D12 fence. Results are
component timings, not evidence of a game FPS increase.


All five isolated queue/landing/hash configurations passed four tests each,
including the real GPU relay payload and completed/incomplete fence checks.
Both wider tracking configurations passed 196 targeted tests (12 measurements
ignored). The production release build passed in 47.02 seconds.
The completed-fence benchmark measured 0.3676 ms for 512 previous event waits
versus 0.0271 ms for 512 completion-query returns. This is about 0.665
microseconds saved per already completed call on this host: useful cleanup,
but far too small by itself to explain the missing frame rate. No game FPS
increase is established. Logs are outside the repository under
`/gay/gta/victory-tests/fence-ready-*` and
`/gay/gta/build-tools/view-tree-runtime-tests/fence-ready-*`.


### Descriptor comparison and hooked-round visibility

Hooked heap rounds count changed records rather than changed pages. The old
`sync_line` guard suppressed their timing whenever the page count was zero;
it now reports rounds with looked-at or mirrored records too. Empty rounds
skip acquiring the seen-record snapshot and allocating worker state after
handling deferred records from earlier frames.

For 32-byte descriptor records, changed blocks now use AVX2 record comparison
and copying where available. The existing whole-block equality shortcut and
scalar fallback for other record sizes/platforms remain. An independent byte
oracle covers 4,096 inputs, different source/destination alignments, partial
records, unchanged/sparse/dense changes and nonzero output prefixes. Both
tracking configurations passed 200 targeted tests (13 measurements ignored),
including physical descriptor writes and raw heap synchronization. The release
build passed in 54.02 seconds. The 2,048-record component benchmark measured
15.9131 ms versus 2.6459 ms per 512 dense comparisons; unchanged records were
3.1154 versus 2.4246 ms. These are CPU component results, not game FPS.
Logs are outside the repository under `victory-tests/descriptor-compare-*`
and `build-tools/view-tree-runtime-tests/descriptor-compare-*` in `/gay/gta`.

### New memory target and AMD-fork comparison

The user requests game RAM below 10 GB while retaining the prior fidelity,
performance and HDD-only requirements. The existing 15.51 GiB group peak does
not meet that target. Use complete game-group accounting, including anonymous,
tmpfs/shared and driver/kernel charges, rather than just Windows private bytes.
A late sample of the controlled run was about 4.84 GiB anonymous, 4.99 GiB file
(of which 4.34 GiB shmem) and 5.52 GiB kernel. Those categories are accounting,
not proof that all kernel charges come from one renderer allocation type.

Public comparison source: eikkapine/victory-amd at
`5d91fde951a419696372cd79e692f5c308563a0c`. Reference files/commit metadata are
outside this repository in `/gay/gta/victory-tests/amd-reference`.
Its launcher combines lean idle pools and allocator purge settings with
texture-size limits and, on smaller-RAM hosts, SSD-backed physical pages.
The latter policies cannot be copied as a fidelity-preserving, HDD-only RAM
saving. The reported 13 GB is not independently reproduced on this PC.
The source commit `ecd57c1d3860` fixes futile reclaim loops and upload ownership;
this tree has a different pooling implementation, so its patch is not a blind
cherry-pick candidate. Ordinary pageable CPU mirrors are an existing local
experiment worth measuring for sparse resident storage before changing defaults.


### Low-spec pageable CPU mirrors: first isolated RAM result

The trial requested `VICTORY_CARD_CPU_HEAP=1`, an existing renderer
path. This is no longer a low-spec default after the combined game trial below;
separate controlled comparisons are needed before enabling it. Its CPU-only mirror is ordinary zero-filled pageable memory; each
submission still owns the upload bytes that GPU commands read. The renderer
retains its shared-resource fallback when own sends are disabled, upload
checking needs the resource, or private allocation fails. Explicit
`--set VICTORY_CARD_CPU_HEAP=0` restores the former storage choice without
changing any graphics or pacing setting. No texture size or detail reduction
is part of this change.

In isolated 4 GiB-capped services, a synthetic eight-by-32-MiB mirror workload
writes 64 KiB per MiB (16 MiB of 256 MiB total). The first D3D12-backed sparse
case charged about 266 MiB to the group; the private sparse case about 80 MiB.
Every written byte and untouched zero was checked afterwards. Full-touch
private mirrors charged about 257 MiB, as expected. A warm shared full-touch
case reused driver allocations whose charges were outside its new unit; it
cannot be interpreted as zero physical memory and is excluded from a fresh
allocation comparison. Saved samples include this accounting caveat, and use
early steady before/live windows rather than later verification/drop activity.
This proves a sparse component opportunity, not a title-wide memory saving.

With private mirrors requested, both guard/page-write GPU suites passed 200
targeted tests (13 measurements ignored), including full GPU payloads, alias
sharing, overlapping readbacks and relay/hash checks. All 32 Windows play
preset tests passed, including the explicit storage fallback preserving the
entire remaining graphics/pacing map. The production release build passed in
5.56 seconds. Logs and measurements are outside the repository under
`/gay/gta/victory-tests/{mirror-residency,private-mirror-gpu,low-memory-preset}-*`
and `/gay/gta/build-tools/view-tree-runtime-tests/`.

The subsequent `private-window-import` game trial used only the existing
private-memory import path (`VICTORY_INPLACE=1`, 4,096 MiB ceiling); the
file-backed eligibility restriction stayed in force. It ended after 350.76
seconds with launcher exit 5, before the six-minute deadline, and no title
processes remained. Its exact service and scope were verified inactive.
The recorded group peak was 17,716,649,984 bytes (16.500 GiB), with 4,306
memory-high events in the last sample and no recorded max/OOM events.
The last 30 seconds averaged 9.92 FPS. This fails the RAM goal; private
imports are not promoted into the low-spec preset. Scene progression and
driver/cache accounting differ between trials, so this is not an isolated
FPS comparison or proof that imports caused the increased group charge.

One late frame-stat interval reported the card about 98% busy, 68.5 ms in
the title's lists and present copies, 1.4 ms in upload/rehash lists and
2.9 ms in compare lists. CPU preparation was 45.3 ms per frame. These
overlapping timings must not be added as independent wall time, but they
show that general frame throughput needs attention beyond loading cuts:
30 FPS allows 33.33 ms per frame. The remaining priorities are lowering
rendering and compatibility-copy costs while reducing duplicate storage,
without lowering model/texture detail. Faster disk reads alone cannot
establish that target. Evidence is under
`/gay/gta/victory-linux/private-window-import-*`; both the 10 GB RAM goal
and sustained 30 FPS remain unverified.

### Standalone compare-work batch

The following `pipeline-fps-profile` run collected per-pipeline GPU spans
using the existing meter. Its bounded six-minute window finished with the
exact scope inactive, no title processes remaining, a 12.267 GiB group
peak and no recorded high/max/OOM events. The final 30-second sample was
10.61 FPS. This is diagnostic attribution, not an FPS comparison: queries
add overhead and scene progression differs between runs. The compute
pipeline named `cabb87599722e59a` occupied 18.96 and 22.27 ms per frame in
two reported intervals; other recurring compute passes occupied about
3–5 ms each. These spans also include commands between pipeline bindings.
The report and selected cache-record metadata are outside the repository
in `/gay/gta/victory-linux/pipeline-fps-profile-{hotspots,shader-records}.json`.

Subsequent work used standalone tests, without another game launch:

- Compare-shader loop variants preserve all 128 hash bits on full and edge
  pieces, and all packed change flags across repeated GPU dispatches.
  A fenced GPU timestamp fixture excludes recording and fence-wakeup
  overhead. The baseline measured 0.3278 ms for 32 dispatches over 64
  pieces; four-, eight- and fully unrolled reductions measured 0.3280,
  0.3286 and 0.3262 ms. This is insufficient evidence to change the
  production shader, which remains unchanged.
- CPU comparison grouping now keeps the first range index inline, avoiding
  an index-vector allocation for singleton groups. Beyond eight groups it
  uses an index with the existing internal-address hasher instead of an
  unbounded linear key search. Group order, range order, piece totals and
  every binding/mode key remain identical to the previous implementation.
  An oracle checks 512 generated workloads across the transition. On this
  CPU, 1,000 synthetic groupings at 4/16/64/256 copies measured
  0.342/1.682/9.760/72.040 ms before and
  0.122/1.313/6.547/26.541 ms after. These are component measurements,
  not demonstrated game FPS or whole-game RAM savings. The temporary
  lookup index also uses metadata storage; this is not a claim of a
  smaller total allocation footprint for every workload.

Both GPU regression configurations passed 238 targeted checks (18
measurements ignored), including physical-adapter upload/readback payloads,
buffer ownership, descriptor alias propagation, guards and the grouping
oracle. The existing intermittent raw-sampler synchronisation issue did
not reproduce in these runs; its cause is still unresolved. Evidence is
under `/gay/gta/victory-tests/compare-{groups,reduction,group}-*` and
`/gay/gta/build-tools/view-tree-runtime-tests/compare-*`.
A complete game run below 10 GB, unchanged FPS and camera-cut correctness
remain unproven; the last actual game-group peak was 15.51 GiB before this
preset change.


### Finer bounded windows without exclusive lookup locks

The trial requested `VICTORY_WINDOW_KB=512` for asks with explicit
lengths, rather than the default 4 MiB grid. The preset has since returned to
the renderer default after the combined game trial below. Unsized root/mesh views still
retain their original cell end plus reach; this does not cap mesh streams or
texture detail. `--set VICTORY_WINDOW_KB=4096` restores the previous grid.

Fine-grid and tail hits previously took LOOSE's writer lock even when an
existing window covered the request. Selection now runs under its reader lock
and retains the chosen Arc directly, avoiding a second B-tree key lookup.
The write path still rechecks after a miss. Selection preserves the previous
longest-covering/tail rules and keeps GPU/in-flight ownership intact.

The isolated GPU test creates sixteen small bounded reads in separate cells,
refreshes each three times and compares every byte through actual GPU copies.
The windows occupy 96 MiB on the original grid and 8 MiB on the finer grid.
It verifies exact live reuse, a bounded hit completing while another reader
holds the map, and GPU reads beyond the root view's original cell boundary.
With tails requested it also checks that an existing tail hit shares the read
lock and retains its original high reach. All twelve process configurations
passed (five alternating comparisons per grid, plus tails on each grid).

After avoiding the second lookup, median allocation time was 16.468 ms versus
7.800 ms for the sixteen windows. Median 80,000 concurrent lookups was
12.528 ms versus 12.991 ms; the sample ranges overlapped. These are component
measurements and do not establish an unchanged game frame rate or total RAM.
Both guard/page-write suites passed 220 targeted tests with the fine grid and
private mirrors enabled (14 measurements ignored). The preset regression also
checks that either memory-storage fallback leaves all other graphics and
frame-pacing choices unchanged. Artifacts are outside the repository under
`/gay/gta/victory-tests/bounded-window*` and
`/gay/gta/build-tools/view-tree-runtime-tests/bounded-window*`.


### Real game memory gate: combined trial rejected

The bounded HDD run `bounded-memory-fps` completed 361 seconds of wall time
(302.68 seconds in the frame CSV). The startup header confirms both private
CPU mirrors and 512 KiB windows; launch-budget sizing remained 16,896 MiB.
Its complete game-group peak was 17,719,341,056 bytes (16.502 GiB), above the
previous 15.514 GiB peak and far above the user's 10 GB goal. The 16.5 GiB
memory.high threshold fired 4,192 times; memory.max and OOM counters stayed
zero. A late sample was 5.62 GiB anonymous, 4.62 GiB file (4.33 GiB shmem),
and 6.26 GiB kernel. The warmup supervisor can hold additional archive-cache
charges outside the game group; those cannot be counted as savings.

The last 30 seconds averaged 15.14 FPS, median 60.64 ms and p95 112.85 ms.
This is not a causal improvement over the earlier 11.28 FPS sample: their
scenes, shader compilation, load warmth and timing differ. A detailed face was
visible in a game-window capture; this does not establish correctness across
camera cuts. The under-10-GB requirement, sustained 30 FPS and camera-change
loading remain unresolved.

Both trial storage defaults have therefore been removed from the low-spec
preset; explicit `--set` experiments still work. The shared-lock window-hit
fix and GPU payload/ownership tests remain. Preset tests now verify neither
experiment is enabled implicitly and that either opt-in changes only its own
setting. Separate game comparisons are needed to attribute the combined
trial's larger peak; the synthetic allocation savings do not justify shipping
both settings as a memory optimization. The exact test scope and its Wine
helpers were stopped, with no title processes remaining. Evidence is outside
the repository in `/gay/gta/victory-linux/bounded-memory-fps-*`.

After removal, all 32 Windows play-preset tests passed through the prepared
HDD Proton prefix. The graphics/pacing map stays identical when either
storage experiment is explicitly requested. Rollback validation artifacts are
`/gay/gta/victory-tests/memory-preset-rollback-*` and
`/gay/gta/build-tools/view-tree-runtime-tests/memory-preset-rollback-tests.txt`.


### Opt-in buffer storage breakdown

`--set VICTORY_COPY_STORAGE_STATS=1` adds a metadata-only breakdown on the
existing process-memory reporting thread. It deduplicates registry aliases by
shadow ID across title buffers, loose windows, exact views and takeover
windows. Kinds report count, logical length and resource width for shared
single-sided, two-sided, CPU-mapped card, and in-place buffers. CPU mirrors,
CPU snapshot capacity, GPU hash snapshots and idle snapshot capacity are
reported separately. Sorted title spans report unique coverage and repeated
coverage; repeated coverage is an investigation lead, not automatically
reclaimable storage. Registry snapshots can race harmlessly with registrations
and omit copies held only by flights/descriptors; this is not resident-memory
accounting and must not replace Linux process-group measurements.

The census reads no title contents and submits/waits for no GPU work. It
releases each registry lock before acquiring another and before examining
per-shadow snapshots or resource descriptions. It is off by default. The first baseline guard suite passed 220 targeted
tests (14 measurements ignored). The page-write suite initially failed the
raw sampler-copy synchronization check (219 passed); that failure is being
investigated rather than being counted as a clean run. Build and check artifacts are outside
the repository under `/gay/gta/victory-tests/copy-storage-*`.

The failed page-write configuration subsequently passed on its immediate repeat
and in three additional fresh processes, each with 220 checks passing and
14 measurements ignored. The initial failure remains preserved and its cause
is unresolved; repeated passes do not prove it fixed. The production build
passed in 54.18 seconds. No new real-game memory saving is established by
this instrumentation work.


### Measured window storage and complete enclosing-buffer queries

The six-minute `copy-storage-profile` run used the restored CPU-mirror and
4 MiB window defaults, with metadata reporting enabled. It reached a
13,223,874,560-byte game-group peak (12.316 GiB), with no high/max/OOM events.
The first >1,000-draw frame arrived at 191.91 seconds in the CSV; the last
30 seconds averaged 9.46 FPS. This is not an improvement claim over prior
runs: scene progression/load warmth differed and late kernel charges were
2.61 GiB rather than the previous 5–6 GiB. Reused driver allocations can be
charged outside a new scope, so a lower group peak alone cannot establish a
physical-memory saving. The game and exact test scope were stopped cleanly.

The metadata identified window copies as the larger opportunity: their
maximum observed logical storage was 5,450,498,048 bytes, and repeated title
address coverage reached 2,360,499,204 bytes. Live CPU snapshots were only
about 35 MiB in the late sample. Window coverage overlap is not automatically
reclaimable: unsized mesh/root streams still require their original reach.
The reporting walk's largest observed time was 6,538 microseconds on its own
thread. Raw measurements are under `/gay/gta/victory-linux/copy-storage-profile-*`.

Buffer lookup previously stopped after 64 preceding registrations. A larger
parent buffer hidden behind many non-covering children could be missed,
causing a loose window allocation even when its parent mirror already existed.
A range index now finds the same innermost registration as an uncapped reverse
scan. Four-MiB bins bound local searches; per-bin length counts exclude starts
that cannot reach a query, and intervals spanning more than 64 bins stay in a
separate map so giant reservations cannot allocate unbounded bin references.
Index insert/removal/replacement uses the existing registry lock. Buffer
lookups, peeks and extents use the index; overlap/barrier and in-place-remapping
queries also see enclosing parents beyond the old caps. Barrier results
remove repeated references to the same shadow. This introduces no smaller
mesh ranges, texture caps or changes to shader writeback ordering.

Three deterministic CPU oracle tests cover deep parents, extreme address
ranges, cross-bin overlaps and 1,200 mutations with 9,600 queries. An isolated
GPU check registers 180 children after the parent, verifies parent reuse,
checks four complete GPU payloads, preserves the child's independent mirror,
checks unique overlap/barrier ownership and replaces the parent's lifetime.
It passed both guard/page-write modes. Both broad GPU suites passed 223 checks
(14 measurements ignored). A native CPU comparison of 80,000 queries over
20,000 registrations measured successful queries at 7.378 ms capped versus
8.201 ms indexed, and gap queries at 19.429 ms versus 7.914 ms; outputs matched
for these workloads. This is a component measurement, not a game FPS or RAM
claim. The separate deep-parent oracle demonstrates a case where the capped
lookup gives the wrong answer. Artifacts are outside the repository under
`/gay/gta/victory-tests/range-index-*` and
`/gay/gta/build-tools/view-tree-runtime-tests/range-index-*`.


The indexed-lookup release build passed in 43.01 seconds. Its follow-up
`range-index-profile` game run completed the bounded six-minute window and
stopped its exact scope with no title processes remaining. The game-group
peak was 15,873,302,528 bytes (14.783 GiB), with no high/max/OOM events.
The last 30-second CSV sample averaged 7.22 FPS, median 79.92 ms and p95
544.64 ms. A detailed cutscene character was visible; camera-change loading
and correct rendering through every cut remain unresolved. This is not a
verified improvement over the previous run: this sample progressed through
scenes earlier and carried substantially more file-cache charge (late file
6.53 GiB, of which 4.33 GiB shmem, versus 4.77/4.33 previously). The scoped
RAM and FPS goals are not met, and the lookup correction is retained for its
directly verified enclosing-buffer/ownership correctness rather than being
advertised as a measured whole-game RAM saving. Evidence is under
`/gay/gta/victory-linux/range-index-profile-*`.

An actual post-game `vulkaninfo` query confirms this GTX 1660 SUPER driver
advertises `VK_EXT_external_memory_host` with 4,096-byte imported-pointer
alignment. This is only an API-capability lead: native import remains gated,
and the existing Wine file-backed-section coherence restriction is unchanged.
A hardware coherence test of the specific memory backing is required before
considering direct title-memory reads as a replacement for these copies.
The capability inventory is outside the repository in
`/gay/gta/victory-tests/nvidia-vulkan-memory-capabilities.txt`.


### Physical-adapter memory import coherence

The isolated physical-adapter probe confirms this runtime exposes both
ID3D12Device3 and ID3D12Device13. Imported private memory initially appeared to
fail compute writes because the probe called Wine's system HLSL compiler
directly. The same raw-buffer shader succeeds through the existing DXC
fallback used by renderer helpers. The probe now uses that fallback; it is
not a change to memory-import eligibility or game shader semantics.

After that correction, the private-memory probe verifies GPU reads before and
after CPU changes, GPU copy writes and GPU compute writes. The committed
pagefile-section probe verifies aliases, writes through a read-only CPU view,
and a section outliving a CPU view. Reserved pagefile sections are refused.
A second fixture creates a small file in a host-verified tmpfs directory,
maps two CPU aliases and tests both address-part and section-handle imports.
Each path preserved repeated CPU alias writes, complete GPU readbacks, GPU
copy writes and compute writes through both CPU aliases for four rounds.
Both adapter tests passed; the device stayed healthy. These are small,
private fixtures, not proof of game-wide scatter/remap/flight semantics.
File-backed game imports remain excluded by the existing backing gate.

Both guard/page-write regression suites then passed 235 targeted checks
(16 measurements ignored), including import-generation bookkeeping, shader
compiler fallback, buffer ownership and writeback. Test files/caches remain
on the HDD; the backing fixture itself used `/tmp/victory-ram-import-test`,
verified as tmpfs before execution. No game was involved in these tests.
Evidence is outside the repository under
`/gay/gta/victory-tests/{physical-memory-import,ram-file-import,memory-import}-*`
and `/gay/gta/build-tools/view-tree-runtime-tests/`.

### GDKX compiler references and validation

The installed GDKX's Xbox Dev Days 2024 GPU performance guide recommends
measuring a compute pass for batches of independent buffer copies. The
test-only `host/multicopy.rs` candidate uses PC buffer objects and validates
alignment, bounds, disjoint destinations and job limits before emitting
jobs. Its 256 generated CPU workloads preserve every copied byte and gap;
the physical-GPU fixture also checks complete outputs in alternating order.
On this GTX 1660 SUPER, copy/compute medians in milliseconds were:

| Copies | Bytes per range | CopyBufferRegion | Compute batch |
| --- | --- | --- | --- |
| 8 | 260 | 0.00195 | 0.00595 |
| 32 | 4,096 | 0.01155 | 0.01536 |
| 193 | 12,348 | 0.18685 | 0.19677 |
| 64 | 65,540 | 0.34957 | 0.34426 |

There is no convincing gain for these upload-memory workloads, so the
candidate remains test-only. Console UMA results must not be assumed to
apply to this discrete GPU. The GDKX Scarlett header also confirms the
existing dispatch-thread-dimensions flag is `0x20`; that path was not
changed on speculation.

The GDK PC DXC DLL and Scarlett compiler now run the existing synthetic
shader differential tests under Proton. A small external command-line
adapter invokes the installed PC DLL; it neither copies SDK binaries nor
modifies the SDK. Smoke tests verify compilation on both compilers, PC
disassembly and rejection of invalid HLSL. All helper source, output and
prefix/cache files are outside the repository on `/gay/gta`.

This uncovered a genuine vertex-shader validation error: our PSV string
table reused an arbitrary semantic name across signature elements. The
GDK assembler appends each element's name separately, even when the text
repeats. Reassembling our unchanged synthetic shader bitcode with that
assembler produced identical disassembled instructions/metadata but a
different PSV string table. The validator compares that canonical layout.
`container::psv` now follows the SDK layout; a regression checks repeated
input/output names, offsets and preserved semantic-index sharing.
This source change updates the translator fingerprint, so existing shader
translations must be regenerated for the corrected layout; initial loading
after the update is not a representative warm-run performance measurement.

After the fix, all 21 compute cases and 13 pixel cases passed comparisons
against PC-compiled references on the physical GPU, including validation.
Floating-point output comparisons use the differential harness's existing
tolerance; this is not a claim of byte equality for all floating-point
operations. The broad metadata/optimizer selection passed 53 checks but
failed two platform-specific expectations: Microsoft WARP is unavailable
(DXGI returns the NVIDIA adapter), and vkd3d accepts the intentionally
corrupted container hashes rejected by the Windows-runtime test. Those
tests were not weakened. A separate supported subset passed 53 checks
(two measurements ignored), and both GPU memory-tracking regression modes
passed 240 checks (19 measurements ignored).

The release build passed in 56.03 seconds. No game was launched in this
GDKX batch. It fixes shader-container validity and strengthens independent
correctness testing; a game FPS improvement
or a full run below 10 GB RAM is not established. Evidence is under
`/gay/gta/victory-tests/gdk-*` and
`/gay/gta/build-tools/view-tree-runtime-tests/gdk-*`.

### GDKX-guided texture-feedback branch reduction

Offline inspection with the installed GDK PC compiler/validator identified
many layer-added texture-feedback checks in four compute shaders from the
existing pipeline profile. The most expensive recorded pass included 61
checks. They each used a first-active-lane branch enclosing a second
read-before-atomic branch. The bitmap is still needed to recover sampled
textures, so disabling feedback would compromise residency correctness.

`Lower::mark_sampled` now reads the same bounded bitmap dword on all active
lanes for a wave-uniform handle, then combines `missing` and
`WaveIsFirstLane` into a single atomic guard. Only the first active lane may
OR the bit; the per-lane handle path retains its original guard. Concurrent
waves can only set bits between the existing ordered copy/clear operations,
so an already-set observation can skip the atomic and a stale missing
observation merely performs an extra OR. No texture or model quality,
sampling arithmetic, bitmap capacity or persistent allocation is reduced.

The test-only `host/sampled_tests.rs` GDK-compiled benchmark checks complete
512 KiB bitmaps and every lane's independent output for empty, alternating
and full initial bitmaps, uniform/per-lane handles, and full/divergent active
masks. All 12 cases passed, with alternating candidate order and GPU
timestamps. Uniform-handle nested/combined medians in milliseconds were:

| Active mask | Initial bitmap | Nested | Combined |
| --- | --- | --- | --- |
| Full | Empty | 0.09507 | 0.09021 |
| Full | Alternating | 0.08925 | 0.07654 |
| Full | Full | 0.09082 | 0.07264 |
| Divergent | Empty | 0.09779 | 0.09462 |
| Divergent | Alternating | 0.09357 | 0.08250 |
| Divergent | Full | 0.09386 | 0.07814 |

These are isolated feedback workloads (2,048 groups of 64 threads, 61 sites),
not frame times or a projected game FPS gain. The per-lane candidate did
not consistently improve, and production leaves that path unchanged.

The actual translator additionally passed nine physical-GPU cases checking
all bitmap words and sampled texels: uniform handles, a uniform handle with
only lanes 16–31 active, and per-lane handles, each with three initial fill
patterns. The GDK validator accepted these shaders. Microsoft WARP was
unavailable and was explicitly skipped. All 34 existing SDK differential
cases passed again; the supported emitter/metadata/optimizer selection,
including all waterfall tests, passed 61 checks with two measurements
ignored. The two previously documented unsupported Windows-only contracts
remain explicitly excluded from that selection.

The four captured shaders also translated and passed GDK validation offline.
Their conditional branch counts changed 195→134, 433→279, 121→76 and 92→63;
static atomic and first-lane intrinsic counts were preserved. DXIL sizes
fell from 67,544→66,616, 331,316→327,572, 59,620→58,568 and 31,160→30,788 bytes.
This verifies removal of 61, 154, 45 and 29 branches in real translated
programs, without claiming their full rendering results were exercised.

No title was launched for this batch. The 30 FPS cap, optional RT policy and
under-10-GB RAM goal remain unchanged; neither the FPS target nor that RAM
target has been established. The final release build passed in 52.09 seconds.
Translator changes update its fingerprint, so
existing translations must be regenerated before a representative warm-run
comparison. Evidence is outside the repository in
`/gay/gta/victory-tests/gdk-feedback-*`,
`/gay/gta/victory-tests/gdk-hotspot-code-feedback/` and the corresponding
`/gay/gta/build-tools/view-tree-runtime-tests/` runners and logs.

### GDKX-guided selection transport cleanup

The next offline batch checked two further hypotheses against the same
captured compute bottlenecks. A test-only first-lane LDS ticket allocator
preserved a complete thread-ID bijection in every one of 2,048 groups per
dispatch, across eight group shapes (including 31, 33 and 48 threads,
8×8 and 4×4×4), over 16 alternating rounds. Most measured differences were
only microseconds, and 33×1×1 regressed (0.00698→0.00733 ms). Production
keeps its existing allocator; the experiment is retained in
`host/wave_ticket_tests.rs` rather than introducing a new entry CFG for
these small, inconsistent gains.

An external adapter for the installed PC SDK's `IDxcOptimizer` lists its
156 passes and can validate containers with `IDxcValidator`. A positive
synthetic container and deliberately damaged synthetic container verify
accept/reject behaviour. The experimental sequence loads DXIL, marks
convergent operations, runs instcombine/simplifycfg/DCE, removes unused
declarations, clears the temporary convergence markings and emits DXIL.
All four reassembled candidates validate after unused-declaration cleanup;
the initial candidate without that cleanup failed one shader because it
left an unused intrinsic declaration. These external compiler passes are
not enabled in production: validation alone does not prove rendered output
or runtime improvement, and several resulting bitcode blobs grew.

Inspection of that output identified an exact rewrite suitable for the
layer's own optimizer. `fold_selection_bitcasts` replaces a bitcast of a
selection with a selection of existing values in the consumer's type.
It requires a single consumer and arms that need no new instructions;
i32/f32 constants are reinterpreted bit for bit. Multiple consumers and
uncast dynamic arms are negative controls, preventing duplicated GPU
selection work. Usage counts are built once after the other folds and
updated conservatively, followed by the existing dead-code elimination.
No extra SDK compiler step or persistent allocation is added to loading.

The new interpreter oracle checks 3,216 edge/generated input combinations,
including NaN payloads, infinities, denormals and both zero signs. The
supported emitter/metadata/optimizer/waterfall selection passes 62 checks
(two measurements ignored), including the existing random-program oracle
and nine physical-GPU texture/feedback cases. The same two unsupported
Windows-only contracts documented above remain excluded. All 34 SDK
compute/pixel differential cases pass again. The final release build
passes in 57.71 seconds.

Offline translation of the four captured bottlenecks verifies the final
single-consumer rewrite directly:

| Program | Static instructions before→after | Bitcasts removed | Selects before→after |
| --- | --- | --- | --- |
| cabb87599722e59a | 8,165→8,109 | 56 | 870→870 |
| 2561af9577c47289 | 46,365→46,044 | 321 | 12,737→12,737 |
| 22f4971293b8fdcc | 7,290→7,133 | 157 | 1,092→1,092 |
| 34fb51b8a0312e82 | 3,677→3,572 | 105 | 420→420 |

All four pass SDK validation; DXIL operation call counts are unchanged.
This removes 639 intermediate bitcasts, not a measured count of physical
GPU instructions: a driver may already optimize some bitcasts away. Game
FPS, load-time and full-run RAM gains remain unmeasured. No game was
launched. The 30 FPS cap, optional RT policy and under-10-GB RAM target
remain in force and are not declared achieved. Evidence is in
`/gay/gta/victory-tests/gdk-selection-*`,
`/gay/gta/victory-tests/gdk-hotspot-code-selection-final/`,
`/gay/gta/victory-tests/gdk-wave-ticket-*`, and
`/gay/gta/victory-tests/gdk-optimizer/`, with runners under
`/gay/gta/build-tools/view-tree-runtime-tests/`.

### GDKX-validated guarded register forwarding

The shader optimizer now forwards register values through arithmetic whose
consumers all demand the same SSA predicate and polarity. This removes
intermediate selections inside a guarded calculation while retaining its
visible final selection. Every consumer must agree; unguarded consumers,
opposing guards, metadata references, phis, resources, wave/derivative
operations and potentially trapping arithmetic stop the rewrite. No
instructions or control-flow blocks are introduced. `PREDICATED` is bit
512; ALL is 1023. Following the runtime trial below, the default remains
447; `VICTORY_SHADER_OPT=959` opts into guarded forwarding. Explicit
numeric masks 447 and 511 retain their previous meanings.

The interpreter oracle covers 1,024 guarded input comparisons, including
fanout and inverted guards, with negative controls for shared values,
opposing predicates, memory, wave operations and divisors. The random
program oracle also exercises this pass independently. The supported
emitter/metadata suite passes 63 checks, expanded wave/crosslane coverage
passes 52, and all 34 SDK compute/pixel differential cases pass. WARP and
hardware-native wave64 subpaths unavailable on this machine remain
explicitly skipped. The two previously documented Windows contract tests
remain excluded. Release builds pass.

On the physical GTX 1660 SUPER, a synthetic 128-update guarded integer
chain reduces 128 selections to one. Complete GPU output matches an
independent CPU oracle for four masks. After warmup, median timestamped
dispatch time falls from 11.94–12.19 microseconds to 8.48–8.51 microseconds
across those masks, about 29–30 percent for this isolated calculation.
This is not a game FPS measurement.

All 16 captured expensive compute programs validate with the SDK both
with mask 447 and 959. Across them the rewrite removes 5,534 static IR
instructions and 5,466 selections; no program increases either count.
CPU translation timing on four captured programs costs roughly 5–8
percent more with this analysis. Smaller driver input may help subsequent
compilation, but that has not been measured; this change is not claimed
as a loading-speed improvement. Game FPS and the under-10-GB target
require a separate runtime measurement.

Evidence is outside the repository in
`/gay/gta/victory-tests/gdk-predicated-final-*-runtime.txt`,
`/gay/gta/victory-tests/gdk-predicated-dag-benchmark-runtime.txt`,
`/gay/gta/victory-tests/gdk-predicated-corpus-comparison.json`, and
`/gay/gta/victory-tests/gdk-predicated-dag-translation-bench.txt`.

### Guarded-forwarding runtime gate

The requested Linux game trial with mask 959 ran for 271 seconds under
the 17-GiB group ceiling, RT off and the 30-FPS cap. It stalled during
loading before a rendered cutscene could be verified. Peak group memory
was 16.939 GiB, with 317,292 memory.high events and no OOM kill. The last
host sample attributed about 6.24 GiB to anonymous memory, 4.26 GiB to
files (including 4.25 GiB shmem), and 6.44 GiB to kernel allocations.
Kernel accounting alone does not identify an owning allocation site.
The loading-screen FPS is not a gameplay result. Only the exact test
scope was stopped, and both scope and supervisor were verified inactive.

This was the first run after translator changes and cache invalidation;
it does not isolate which change caused the pressure. Guarded forwarding
therefore remains opt-in (959) and the production default returns to 447
until a controlled runtime comparison succeeds. Headless correctness and
synthetic speedups are retained as component evidence. The full trial
evidence is `/gay/gta/victory-linux/predicated-fps-test-summary.json` and
the matching host, frame, early-stop and screenshot files outside the
repository. Neither the 30-FPS gameplay nor under-10-GB goal is achieved.

### Readback allocation concurrency and idle cleanup

Readback creation previously acquired the shared cache mutex even when
`VICTORY_READ_BACK_POOL` was disabled and held it through driver creation
and the optional retry sleep. Cache misses now allocate without that
mutex; admission rechecks the current entry and byte limits afterward.
Evicted resource references are also released outside the mutex. The
existing sizes, resource states, cache limits and opt-in policy are
preserved; no rendering settings or payload contents change.

Upload allocation-failure cleanup previously drained ordinary scratch
and upload-copy spares but omitted shared scratch and the legacy
readback cache. It now also drains shared scratch and readback entries
for which the cache is the sole COM owner. Active callers continue to
hold their resource references; scratch counters exclude readback bytes.
This is failure recovery, not aggressive steady-state eviction. With the
legacy cache disabled it offers no idle-readback RAM savings.

Seventeen selected checks pass, with two existing measurements ignored,
on the physical GTX 1660 SUPER without a game launch. The new concurrency
check deliberately blocks one allocation and proves that a cache hit and
a disabled-cache allocation both finish before it is released. GPU copies
into 51 distinct held readbacks verify all 4,097 payload bytes per buffer;
cleanup protects held resources, respects the 48-entry cap and reclaims
exactly those entries after their holders release them. Another hardware
case frees exactly 256 KiB across both scratch types and an idle readback,
checks scratch byte counters and verifies repeated cleanup frees zero.
Existing scratch, UAV and texture-readback regressions also pass.

Evidence: `/gay/gta/victory-tests/readback-unlocked-runtime.txt` and
`/gay/gta/build-tools/view-tree-runtime-tests/readback-unlocked-hardware.txt`.
These are lock/lifetime correctness results, not measured game-wide FPS
or RAM gains; the under-10-GB and 30-FPS targets remain unverified.

### Cutscene regression recovery and Linux pressure accounting

The cgroup-aware runtime pressure path reads the launcher's explicit
finite groups (including ancestors and sibling charges) through Wine.
It samples the virtual memory.current/high/max files at most four times
a second, bounds free physical/commit headroom without changing reported
total RAM, and expires stale samples after two seconds. Fifteen Python
launcher checks, eleven residency checks under a finite Linux test scope,
and the startup-setting preservation check pass. Real virtual files are
read through Wine; evidence is `cgroup-headroom-{runtime,python-tests}.txt`
under `/gay/gta/victory-tests/`.

Runtime checks still failed: the cgroup-aware build peaked at 16.683 GiB
and stalled in Linux memory.high handling. Two general compiler workers
did not fix it. Raising only that trial's soft limit to its unchanged
17-GiB hard cap resumed some presents, but the user observed missing
cutscene imagery. Host pipeline allocation failures caused dropped work;
the trial ultimately reached memory.max and suffered one OOM kill. This
is a failed gate, not an FPS improvement. Its summaries are under
`/gay/gta/victory-linux/cgroup-{headroom-game,two-workers}-summary.json`.

The default shader path has therefore been restored: texture feedback
again reads/marks only the first active lane for uniform handles, and
selection transport is opt-in bit 1024 rather than part of FOLD. The
default remains 447; ALL is now 2047. Existing numeric masks retain their
bit meanings, and 1471 enables transport on top of the default. The
selection oracle verifies ordinary FOLD leaves the earlier cast path
intact before checking the experimental rewrite. The rollback passes
63 supported emitter/metadata/optimizer/feedback checks and a release
build; this alone does not certify game rendering.

A separate preserved executable,
`/gay/gta/victory-linux/refresh-normal-build/victory.exe`, did recover
visible 3D rendering and a subsequent subtitled cutscene camera change;
the user confirmed the recovery and better FPS. Over 360.57 seconds the
game group peaked at 14.260 GiB, with no high/max/OOM events. Its final
30-second sample was 13.034 FPS, median 73.009 ms and p95 122.811 ms.
First over-1000-draw frame occurred at 234.488 seconds after frame timing
began. Some characters still lacked detail, so full fidelity and loading
latency remain unresolved. Older code, shader caches and scene timing
differ; this is a recovery baseline, not a controlled FPS comparison.

The HDD launcher temporarily selects that visually verified executable;
`--victory` can explicitly select a candidate instead. The previous
launcher is preserved at
`/gay/gta/victory-linux/launch-backups/PLAY_LINUX_HDD_CACHE-before-cutscene-recovery.sh`.
Both default and explicit-candidate dry-run plans were checked. Current
source candidates must pass the visible cutscene gate before replacing
this recovery default. Evidence is
`/gay/gta/victory-linux/cutscene-baseline-recovery-summary.json` and its
matching screenshots, all outside the repository.

The newer compiler scheduler also had a measurable accounting bug:
PrivateUsage stayed zero under this Wine build, so its learned compile
estimate fell to 256 MiB despite several GiB of process commit. It now
uses PagefileUsage when the extended field is absent/zero, preserving a
valid extended value. Microsoft documents both as process commit counters:
https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex2
A real 64-MiB private allocation under Wine changes the selected counter
from 22,487,040 to 89,612,288 bytes and freeing it returns the counter to
22,503,424. Twenty compile-admission, memory-guard and OOM-retry checks
pass. Evidence: `/gay/gta/victory-tests/compile-commit-counter-runtime.txt`.
The subsequent bounded candidate trial did render the cutscene, and the
user reported much faster loading but about 3 FPS. The six-minute run
finished with its owned scope inactive: 16.501 GiB peak, 3,713 memory.high
events, no memory.max or OOM events, and 11.297 FPS over its final 30
seconds (p95 197.778 ms). Its first over-1000-draw frame was at 59.729
seconds; draw counts do not establish when the full scene became ready.
This candidate has not replaced the recovery executable in the launcher.

Twenty rendered log intervals below 5 FPS had median 2.9 FPS, 81.7 ms
preparing, 37.35 ms in the relay's landing total, and 482 pipelines still
being made. The last twenty rendered intervals had median 12.75 FPS,
34.95 ms preparing, 23.1 ms landing, and zero pipelines being made. These
are different scene intervals, so the correlation does not isolate a
compiler scheduling cause. In particular, the frame line's copying-back
number includes landing and waiting; it is not raw memcpy time. One
141-ms sample must not be used to justify replacing CPU copy routines.
The slow early frames and continued memory pressure remain failed gates.
Detailed evidence is in
`/gay/gta/victory-linux/cutscene-restored-current-summary.json` and
`/gay/gta/victory-linux/cutscene-restored-current-render-costs.json`.

### Staging destruction outside the texture registry

Texture staging cleanup formerly dropped its last staging reference in
`HashMap::retain` while holding the global STAGING mutex. That destructor
can release driver allocations and return pool pieces; unrelated staging
lookups waited for all of it. Cleanup now detaches eligible entries under
the lock and destroys them afterwards. Explicit unstage does the same.
Resource release preserves the ordering of all its registry invalidations
and drops removed staging after those registry locks have been released.
The allocation path, idle thresholds and active-list ownership checks are
unchanged; no texture levels or scene detail are removed by this change.

Five focused Wine checks pass: blocked destruction leaves the registry
available for both removal paths, idle retirement preserves live/recent
entries, partial texture updates are re-read, first upload and immediate
same-frame re-upload work, and a three-buffer video ring stays current.
These verify the concurrency change and upload rules, not an FPS gain or
a successful cutscene. Evidence is
`/gay/gta/victory-tests/staging-retire-runtime.txt`. The repository asset
policy check still reports an encoded-literal run in the unchanged,
tracked `crates/victory-loader/src/heap_sites/frame_users.rs`; it is not
reported as a clean repository-wide policy result.

Staging creation now has a separate single-maker gate. A cache hit only
locks the staging registry briefly, so an unrelated blocked driver
allocation no longer holds it up. Misses recheck after taking the gate,
then make and map their buffers with the registry unlocked; the limit
of one new staging allocation at a time is retained. Explicit unstage
and resource release take the creation gate before invalidating entries,
preserving their ordering against creation. Replaced staging is dropped
outside both locks, while lists holding the older staging keep it alive.

Nine focused checks pass under Wine, including concurrent misses sharing
one allocation, an existing entry remaining accessible during a blocked
allocation, failed creation retaining the old entry, serial/mip matching,
and reading back every byte of both old and replacement real GPU upload
buffers. Evidence is `/gay/gta/victory-tests/staging-create-runtime.txt`.
This establishes the lock and reuse behaviour, not the whole-game FPS or
memory targets.

The staging candidate's six-minute game test rendered the cutscene with
detailed faces and subtitles. Its final 30-second average was 10.820 FPS,
with a 16.502 GiB group peak, 5,777 memory.high events, and no max/OOM
events. Both the owned service and scope finished inactive. The user
subsequently clarified that the transition's loading graphic is intentional;
its appearance is not a rendering-regression criterion. The current focus
remains FPS and load latency. This trial does not establish a game-wide
gain from the lock changes, and the recovery launcher remains selected.

### Lossless BC7 index-packing CPU path

The BC7 decoder now packs sixteen signed indices with SSSE3 and BMI2 on
supported Intel x86-64 CPUs, retaining the scalar path on other CPUs or
widths. SIMD first masks and combines the low four bits of each lane;
bit extraction removes unused bits and the anchors' omitted high bits.
One write then appends the complete index field to the existing two-word
writer. No compression setting, texture resolution or decoded byte changes.

Every anchor mask is checked for each supported width against an
independent scalar oracle; writer checks cover all legal offsets across
the 64-bit boundary, signed values and existing destination bits. Complete
scalar/fast decoder comparisons cover both built-in and synthetic tables,
strip/fragment boundaries and guarded destinations. The native and Wine
suites each pass 83 checks, with nine ignored and the same three existing
oracle-parity failures excluded. Those three failures were reproduced in
the preserved unchanged baseline binary; their reference dictionary parser
disagrees with the existing Microsoft-compatible parser. Neither parser nor
those tests was weakened or changed for this optimization.

In three alternating Windows/Wine measurement rounds on this i7-9700F,
the medians of complete BC7 decoding were 746.49 ns/block scalar and
723.92 ns/block fast, a 3.02% CPU-time reduction for synthetic streams.
The packing step alone measured 4.655 versus 0.607 ms for 262,144 index
sets. These are decompression component gains; game load latency and FPS
gains have not been measured. Evidence lives outside the repository under
`/gay/gta/victory-tests/bc7-packing-*`, including the baseline test binary,
full-stream checks and Windows measurement JSON.
The production release build and `victory-formats` all-targets Clippy with
warnings denied also pass. No additional game launch was used for this
decompression change.

The user then requested a game test. The bounded `bc7-game` trial ran
360.59 seconds, rendered detailed faces and subtitles, and finished with
its service and exact scope inactive and no title process remaining. Its
final 30-second average was 12.749 FPS (median 71.34 ms, p95 130.53 ms),
with a 16.501 GiB group peak, 4,922 memory.high events and no max/OOM
events. Early cutscene samples were around 2–5 FPS. Some later geometry
looked incomplete; full visual fidelity is still unverified. The first
over-1000-draw frame occurred 84.776 seconds after frame timing began;
that is neither complete scene readiness nor a controlled loading gain.
The recovery launcher remains selected.

The recorded workload also changes the next optimization priority:
190,074 zlib requests produced 13.84 GB, while 912 BCPack7 requests
produced only 133.9 MB and BCPack6 only 3.1 MB. About 96.1% of reported
busy worker time was inside the read path, including its waits. That does
not isolate physical HDD time, but extending BC6 packing is unlikely to
address the dominant loading cost in this scene. Read-path I/O and lock
latency attribution, together with GPU memory/transfer costs for FPS,
take priority. Evidence is in `/gay/gta/victory-linux/bc7-game-summary.json`
and `bc7-game-stream-analysis.json`; no game-wide gain is claimed from
the synthetic BC7 speedup.

### Exact archive reads outside shared read-ahead slot locks

The shared read-ahead path previously held a slot's mutex even for a miss
without a submitted-neighbour cover: it read exactly the original request
and changed no window, yet serialized unrelated requests hashing to that
slot through the entire host I/O. It now checks for a cached hit under the
lock, then releases the lock before an exact read that will not fill a
window. Real shared fills retain the same locked single-fill path. The
window remains intact if another thread fills it while the exact read
runs. No new read-ahead bytes, cache slots, allocations or texture changes
are introduced by this change.

A deterministic test stalls the exact read and verifies a colliding fill
finishes while that read remains blocked, then checks both payloads and
that the completed exact read did not erase the new cached window. All
48 supported DirectStorage checks pass under Wine, with two ignored,
including existing concurrent single-fill, short-read, archive fallback,
queue-ordering, compression and physical-page destination checks. The
release build passes. Evidence is
`/gay/gta/victory-tests/read-ahead-unlocked-{runtime,release-build}.txt`.
This proves removal of an avoidable serialization point; its share of the
last game's read-path time and any loading/FPS gain remain unmeasured.


### Busy unrelated-fill bypass and optional read timing

`VICTORY_DSTORAGE_READ_TIMING=1` now separates shared-slot admission spans
from actual host-read calls and reports hit/exact/fill/bypass counts. It is
off by default and performs no clock queries or counter updates when off.
Host spans include OS/cache waits; they do not isolate physical HDD service
time. Counters cross interval boundaries independently, so accumulated
worker spans are more useful than a single five-second ratio. `locks`
includes a busy-slot bypass decision as well as acquired mutexes.

A three-minute pre-bypass diagnostic accumulated 75.15 worker-seconds in
slot admission and 432.28 in host reads, with no host-read errors. The
14.81% admission share is not a predicted loading or FPS improvement:
only some waits are avoidable. This short trial reached 14.150 GiB group
peak and 7.526 FPS over its final 30-second window; scene progression,
shader work and HDD warmth prevent a controlled comparison with earlier
six-minute trials. Its exact service/scope were stopped and no title
process remained. Evidence: `/gay/gta/victory-linux/read-timing-game-*`.

An exact request that finds a slot occupied by a fill for a different
file/block now reads its original bytes without waiting for that fill.
An atomic fingerprint is only a busy-fill hint: it never authorises a
cached hit, and a fingerprint collision conservatively waits. Full file
identity and byte ranges still validate every cached hit under the mutex.
Requests for the same block retain the locked shared-fill path. A guard
clears the hint when the fill returns, including error and unwind paths.
This adds 512 bytes of slot metadata, with no extra cache capacity,
workers, speculative ranges or changes to decoded assets.

All 51 supported DirectStorage checks pass under Wine, with two ignored,
including two new blocked-fill concurrency tests: a different-block exact
read completes while the first fill is blocked; a same-block exact read
waits and uses that single fill without another host call. The full
release build passes. Evidence is
`/gay/gta/victory-tests/read-collision-{runtime,release-build}.txt`.
Game-wide benefit requires the subsequent bounded test; no admission-time
percentage is claimed as a game speedup.


The subsequent `read-collision-game` trial ran 180.35 seconds and visibly
rendered detailed cutscene characters and subtitles. It recorded 546
collision bypasses and no reported host-read errors. Final 30-second
average was 6.059 FPS (median 91.393 ms, p95 473.414 ms), and the game
group peaked at 15.114 GiB, with no memory.high/max/OOM events. Samples
included 133–195 ms GPU spans plus preparation and transfer costs, so
read-path concurrency alone does not address the FPS bottleneck.
The first >1000-draw frame occurred 49.390 seconds after frame timing
began, but that is not complete scene readiness or a controlled gain:
HDD warmth, shader work and scene progression differ between launches.
The three-minute result cannot be compared directly with earlier six-minute
samples. Full fidelity and the 30 FPS / under-10-GB targets remain unmet.
Both the test service and exact game scope were verified inactive with no
remaining title process. The recovery launcher remains selected. Summary
and attribution are `/gay/gta/victory-linux/read-collision-game-summary.json`
and `read-collision-game-attribution.json`; images remain outside the repo.


### One visit per heap-buffer slot in a sweep

The periodic sixteenth of the heap-buffer slots was concatenated with the
changed-slot set. Their intersection could therefore mirror the same
slot twice, sometimes on different workers, repeating its descriptor lock,
view construction and host-copy lookup. The production pass now performs
a linear sorted union of these ordered bitset results before dispatch.
Every distinct changed slot survives, including one no longer present in
the buffer set. The existing takeover path still sorts and deduplicates its
additional visits. A report counts duplicate visits avoided; its game-wide
frequency and FPS benefit have not yet been measured.

This preserves the periodic sweep cadence, changed-slot coverage, range
refreshes and texture quality. It neither limits the number of descriptors
processed nor skips slots on a time budget. The final refresh ranges and
per-slot cache logic remain unchanged. Three standalone native checks
cover empty/extreme indices, changed non-buffer slots, and 128 generated
workloads across all 16 sweep partitions against an independent set union.
A Windows/Wine broad regression run and a baseline comparison are recorded
under `/gay/gta/victory-tests/heap-slot-union-*`.


The broad Windows/Wine run passed 103 checks, with four ignored. Two
additional checks failed identically in both an otherwise unchanged
pre-optimization binary and the candidate: the adapter reports buffer
support for a format that its test expects to reject, and Wine's system
`D3DCompile` rejects the scissor test's shader (HRESULT 0x80004005). Neither
failure nor its expectation was changed. Their separate baseline/candidate
reproduction is `heap-slot-union-baseline-comparison.txt`; the supported
103-check run is `heap-slot-union-supported-runtime.txt`. The three native
checks also compile with warnings denied. Production release build passes
in 52.48 seconds. Candidate source was restored byte for byte after the
isolated baseline build, and the candidate unit binary is preserved outside
the repository. No game was launched for this change; no FPS or RAM saving
is claimed from these headless results.


### Flight ordering and completion visibility for imported memory

Two correctness gaps blocked safe expansion of native title-memory imports.
In-place buffers previously returned before recording GPU-written ranges,
so a later submission's CPU fill could miss an unfinished GPU write. Their
GPU stores also bypass CPU page guards, leaving other copies and texture
consumers unaware of completed writes. Direct-memory writes now enter the
same per-flight declarations and pending-range counts as copied buffers.
They retain those counts until the final overlapping flight completes.
On completion, the existing alias-aware landing journal publishes the
written ranges before pending state is released. Snapshot creation,
comparison and merge remain absent for these directly shared bytes.

The physical-GPU fixture imports its own private 64-KiB allocation. It
records both shader and copy declaration routes, verifies deduplication,
and places a real GPU copy behind a fence. Reader construction finishes
before the gate; a second submission's CPU fill must stay blocked until
the fence opens, then receive every byte of the 256-byte generated payload.
A second fixture checks overlapping flights, repeated declarations, final
release, and visibility of each completion to a separate tracked consumer.
Both checks pass. They both fail with the production changes removed from
an otherwise matching binary; baseline and current binaries are preserved
outside the repository. These checks need no title or game assets.

The existing 237 memory/import/write-watch/descriptor/relay checks pass in
each of the guard and page-write modes (16 rig/measurement checks ignored
in each). The production release build passes. Additional isolated GPU
relay checks pass for card-backed submission isolation and CPU/GPU writes
beside one another. A third check, submission isolation for a single-sided
CPU-backed GPU buffer, fails in both baseline and candidate: earlier
submissions read a later submission's value. It is an existing correctness
problem requiring separate work; no expectations were weakened or removed.
Evidence is `/gay/gta/victory-tests/inplace-ordering-*` and the matching
runtime runners under `/gay/gta/build-tools/view-tree-runtime-tests/`.

This fixes ordering and invalidation prerequisites; it is not a measured
RAM or FPS saving. File-backed Wine sections remain excluded from native
imports, and no game launch or default-launcher promotion accompanies this
change. Actual game-backing/remap coherence, CPU-buffer submission isolation
and a full bounded render trial remain required before expanding imports.


### CPU fallbacks wait for one-sided buffer readers

The existing isolated relay test confirmed that three CPU fallback copies
into the same one-sided GPU buffer made the first two submissions read the
third submission's value. Shader-write tracking missed this case because
the earlier flights only read the buffer. The same test passes with the
new guard: each flight retains only ordered address-range metadata for its
one-sided buffer reads. Before CPU fallback copies run, overlapping GPU
readers must complete. Copies already planned on the GPU remain excluded;
unknown CPU-writing callbacks conservatively wait for any such readers.
The relay waits only until overlapping flights leave the queue, allowing
unrelated later flights to remain active. No full-buffer snapshots or
larger GPU/CPU buffer pools are added. The frame report counts guard waits
and their elapsed microseconds so the actual cost can be assessed.

The new range union/intersection checks pass natively with warnings denied
and under Wine, including generated byte-coverage oracles and disjoint,
empty, touching and overflowing CPU mutations. All 237 existing regression
checks pass in each write-tracking mode (16 measurements/rig checks ignored
per mode). Three isolated GPU relay checks pass, including the formerly
failing PC-memory submission-isolation case. Both imported-memory ordering
checks still pass. The production release build passes in 54.61 seconds.

A broader randomised GPU-copy stress test for PC-memory buffers still
fails on the saved pre-change executable and candidate. In the four-test
comparison the baseline has two failures; the candidate fixes submission
isolation and retains the separate stress-test failure. Its expectations
were not changed. The narrower regression result does not establish
complete rendering correctness or a game-wide FPS/RAM gain. Evidence is
`/gay/gta/victory-tests/shared-read-isolation-*` and the matching runners
under `/gay/gta/build-tools/view-tree-runtime-tests/`. The requested bounded
game trial is `shared-read-game`, with persistent output on the HDD.

### Rendering regression: buffer experiments reverted

The `shared-read-game` trial ended after 170.61 seconds, before its planned
six-minute limit. The user reported that 3D models were missing and FPS was
worse. Its headless correctness checks did not establish game rendering
correctness. The shared-reader flight guard is therefore reverted, together
with the preceding direct-import write/landing experiment and heap-slot-union
experiment. The three historical sections above describe rejected experiments,
not active production behaviour. Earlier work, including the visually checked
`read-collision-game` read-path changes, remains intact. Both the test service
and its exact game scope were verified inactive with no restart.

The rollback release builds successfully (55.90 seconds) and is preserved at
`/gay/gta/victory-linux/buffer-experiments-rollback-build/victory.exe`.
The default HDD launcher still selects the previous recovery executable;
neither the failed candidate nor this rebuilt rollback has been promoted.
Archived experiment source and the exact rollback manifest are under
`/gay/gta/victory-tests/buffer-experiments-reverted/`.

### Opt-in compressed-source reads from the immutable HDD pack

The installed GDKX `features/console/storage/directstorage/directstorage-overview.md`
identifies a kernel transition per small Win32 read as CPU overhead. The
recorded `read-collision-game` performed 132,565 host reads totalling 4.907 GB;
its accumulated 560.75 worker-seconds of host-read spans include waits and do
not establish how much of that time can be removed. The failed later run also
had a large pipeline backlog, including 114 distinct driver library loads
lasting at least two seconds (623.39 accumulated worker-seconds). Faster
storage alone cannot establish a 30 FPS result.

`VICTORY_DSTORAGE_ARCHIVE_MAP=1` tests one narrower change: an immutable
read-only view of the existing HDD pack supplies fully contained compressed
source reads directly into owned decompression scratch. This avoids the
read-ahead slot and per-read file call for those hits. No new pack, larger
read-ahead window, locked pages or private copy of the pack is created. The
file-backed pages can be reclaimed and share the existing launcher's warm
mapping. Mapping failure, an uncovered extent or an invalid mapped range
retains the existing file path. Raw requests still use kernel file reads
because their title destination can be concurrently guarded. GPU command
ordering, shader code, model detail and completion order are unchanged.
The option remains off by default pending a bounded visual game trial.

The final supported DirectStorage suite passes 54 checks (three measurements
ignored), including 1,024 concurrent full-payload mapped reads, zlib byte
parity, edge/overflow rejection, writer exclusion, original-file misses,
and proof that raw requests still increment host file reads rather than
mapped reads. The reverted GPU baseline separately passes 237 checks in
each of the guard and page-write modes (16 rig/measurement checks ignored
per mode). Production release build passes in 53.09 seconds.

An alternating same-process Wine benchmark uses eight threads, 262,144
reads per sample and a 32-MiB synthetic HDD file with warm pages, matching
the warm-pack launch condition. Five paired rounds after the first warmup
pair gave these median source-read times, with timing instrumentation off:

| Source bytes/read | Existing path | Mapped path | Elapsed reduction |
| --- | --- | --- | --- |
| 1,024 | 46.080 ms | 18.837 ms | 59.12% |
| 16,384 | 118.043 ms | 97.418 ms | 17.47% |
| 65,536 | 159.446 ms | 126.837 ms | 20.45% |

Checksums match for every paired workload. All builds finished before this
final measurement; an earlier contended measurement is retained separately
and excluded. Offline metadata analysis found 129,209 of 153,651 compressed
file requests (84.09%, 3.575 GB of compressed source) fully contained in the
existing HDD pack. Some were already served by read-ahead, so this count is
not a predicted number of saved host calls. These are component results;
cold-page fault performance, actual game load times, visual correctness and
FPS remain unverified. The switch is still opt-in, and no further game was
launched for this batch. Results and raw samples are
`/gay/gta/victory-tests/archive-map-summary.json`; trace eligibility is
`/gay/gta/victory-linux/archive-map-eligibility.json`.

The subsequent `archive-map-game` trial completed its six-minute bound. It
rendered 3D characters, hair, clothing, scenery and subtitles in a verified
game-window capture; the user reported "a bit better but we need more".
Final 30 seconds averaged 13.459 FPS (median 69.339 ms, p95 133.837 ms).
The subset of those frames with >1000 draws averaged 10.296 FPS; this draw
threshold is not a visual completeness test. Peak game-group RAM was
16.501 GiB, with 9,948 memory.high events, no memory.max/OOM events and
no reported DirectStorage request or host-read errors. Logged intervals
counted 142,366 mapped reads and 46,835 host reads. Different duration,
scene progress, shader-cache state and HDD warmth prevent a controlled
comparison with earlier runs. Full fidelity, camera-cut correctness,
30 FPS and under-10-GB RAM remain unmet. The option remains off by default.
Both the owned service and exact game scope were verified inactive, with
no title process remaining. Results are
`/gay/gta/victory-linux/archive-map-game-summary.json`. The tested mapping
copy executable and its sources are preserved separately under
`/gay/gta/victory-tests/archive-borrow-baseline/` before the next experiment.

### Isolated pageable CPU mirror check

A separate six-minute run used the approved executable with only
`VICTORY_CARD_CPU_HEAP=1` as its performance experiment; `VICTORY_INPLACE=0`
remained unchanged. It peaked at 15.265 GiB with no memory.high/max/OOM events.
The final 30 seconds averaged 10.579 FPS; frames with over 1,000 draws averaged
6.819 FPS. Scene progression and the lack of a matched control prevent a causal
comparison with earlier tests. It establishes neither the 10 GB RAM target nor
30 FPS, so the main launcher retains shared CPU mirrors. The isolated fallback
and scatter GPU checks passed beforehand. Runtime evidence is outside the repo,
under `/gay/gta/victory-linux/private-mirror-isolated-game-*`.
