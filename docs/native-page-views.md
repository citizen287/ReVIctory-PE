# Retaining untouched title pages on Wine

The existing XMem concurrent-retention test intermittently lost writes to
the first page of a four-page native view while another thread repeatedly
unmapped and remapped its neighbours. The title writer never accessed the
pages being changed. An isolated original-source harness failed one of
three runs on this Wine stack, without any page-index experiment enabled.

The grouped implementation must unmap a whole host view to replace part
of it, then restore the surviving pieces. That changes the native mapping
of pages outside the title's requested range and also broadens remap
invalidation. The installed GDKX documentation describes replacing the
requested physical-page range; it does not require unrelated pages to
stop being used.

## Implementation

VICTORY_NATIVE_PAGE_VIEWS=1 makes native title mappings use one host view
per 64 KiB title page. Changing a neighbour therefore leaves the original
page mapped. Lazy GPU aliases retain their existing grouping. The switch
is frozen for the process and remains off by default in the library.
The tested Linux HDD launcher now explicitly enables it.

Windows VirtualProtect cannot span these distinct native allocations in
one call. The title adapter first tries the original host API, then falls
back only for known, committed, non-lazy physical views. It rounds to host
pages, preflights the complete range while holding the mapping lock and
uses the original first-page protection as the caller's output. If a later
host call fails, it attempts to restore every earlier changed region and
preserves the failure status. Missing tails and invalid output pointers
are rejected without changing earlier pages in the tested cases.

No logical title pages, textures, resolution or quality settings are
removed. More native mapping calls may cost more for large initial runs;
this is not a claim that page-sized views make every mapping call faster.
The change addresses neighbour retention, rather than establishing the
cause of every longstanding material or cutscene defect.

## Game-free validation

The final source passed the complete XMem suite with both guard-based and
explicit page-write tracking: 47 passed and one benchmark ignored in each
configuration. Two selected retention/lazy-alias checks also passed with
the actual game's SOFT_VIEWS=copies setting. The final retention oracle
passed 20 independent processes, totalling 4,000 concurrent neighbour-remap
rounds, with the original writer/value assertion intact.

The protection oracle checks an entire two-view range, an unaligned request
crossing the boundary, original protection reporting, an unmapped tail,
a null output pointer and distinct payloads on both sides. Existing
zero-count mapping checks now compare the complete mapping entries before
and after, rather than assuming a particular internal view grouping.

The normal release cross-build and diff whitespace check passed. The
asset-policy check still reports the pre-existing long literal in
frame_users.rs; it is unrelated and was not changed.

## Bounded game result and disposition

The candidate completed a 360.5-second game trial with the existing HDD
cache, RT off, a 30 FPS cap, the unchanged 17 GiB hard / 16.5 GiB soft
limits and no swap. Peak game cgroup usage was 13.020 GiB, with zero high,
maximum or OOM events and no error-level game-log messages. The controller
and its exact owned game scope were verified inactive/dead afterwards.

The user reported that more of the scene loaded than in previous runs.
Captures show detailed characters and later scene progression; the middle
capture still contains incomplete scenery. Complete visual correctness is
not established.

Retained frames with over 1,000 draws averaged 6.10 FPS; their median frame
time was 127.4 ms and p95 was 339.4 ms. The preceding control averaged
6.23 FPS by that same filter and peaked at 13.709 GiB. These are different
scene progressions and cache conditions, so neither their FPS nor RAM
difference is a causal improvement measurement. CSV output is buffered
and omits trailing unflushed or unfinished frames. Neither 30 FPS nor the
under-10-GB target has been reached.

The exact tested candidate is now in current-build and selected by the
normal HDD launcher. The prior executable, build metadata and launcher
are preserved together outside the repository for rollback. Mip residency
and the separate retirement experiment remain disabled. No SSD location
or enlarged memory limit was introduced.

Late frame intervals still spend tens of milliseconds in CPU preparation
and readback/synchronisation. For example, one 91.2 ms interval reports
24.9 ms in copies and 20.5 ms copying back, with 7.8 ms waiting on the GPU.
These are overlapping pipeline diagnostics, not independent costs to add
together. They remain stronger investigation targets than sub-millisecond
cleanup changes. An attempted external CPU sample was denied by the OS;
no sample data was collected and no kernel policy was changed. The older
thread-suspending Wine profiler was not used because it previously hung
the title.

Evidence and rollback files, all outside the source repository:

- /gay/gta/victory-tests/native-page-validation.json
- /gay/gta/victory-tests/native-page-views.patch
- /gay/gta/victory-tests/native-page-regressions-*.txt
- /gay/gta/victory-tests/xmem-retention-final-summary.json
- /gay/gta/victory-linux/native-page-game-summary.json
- /gay/gta/victory-linux/native-page-game-state.json
- /gay/gta/victory-linux/rollback-before-native-pages/
