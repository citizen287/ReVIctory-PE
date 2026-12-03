# Bounded HDD source locality

The recent Linux cutscene trace kept almost all eight DirectStorage workers
waiting on source reads late in the run. Source I/O, rather than BCPack CPU
time, is the next target for location-change pop-in. This does not establish
that every source wait is a disk seek: memory pressure and Wine can also
contribute.

The installed GDK DirectStorage white paper's Notification section permits
hardware operation reordering while requiring FIFO completion notifications.
Its Priority section specifies weighted byte shares. The optional
`VICTORY_DSTORAGE_LOCALITY=1` path therefore retains class and lane selection,
byte clocks, staging admission, request execution and completion handling.
Only the selected lane's pending source-read choice can change.

The selector scans at most 32 already-submitted reads, stopping at the next
notification, an unknown/memory source, or a different backing file. It picks
the nearest offset only when the estimated seek-distance saving is at least
64 KiB. Four bypasses force the oldest read next. Deque removal preserves
sequence sorting, so completion and first-error reporting still use the
oldest outstanding sequence. No waiting period is added to collect a batch.

Each read's immutable backing-file identity and offset are captured on the
enqueue thread. Packed redirects use the pack's identity and actual offset;
uncovered requests use the original file. Selection does no file I/O and
never dereferences title pointers. There is no new payload cache or asset
copy, and no change to requested textures, geometry, resolution or shaders.
The extra metadata is 24 bytes per enqueued read on the 64-bit target, plus
small cursor/counter fields per scheduler and lane.

Logical file distance is only an estimate of HDD head movement. Filesystem
fragmentation, already resident pages, asynchronous worker dispatch and
backing-file fallback can weaken it. A game trial is required before claiming
faster loads or enabling this by default. `VICTORY_DSTORAGE_LOCALITY=0` (or
unset) keeps the original request order.

## Checks before the game trial

Five standalone selector checks passed natively. All 67 DirectStorage checks
passed under the prepared Proton prefix with the option off, then again
with it on (four rig/measurement checks ignored per mode). These include
priority byte shares with actual reordering, staging admission, unsubmitted
reads, notification boundaries, first failure by enqueue order, packed-file
identity and fallback, plus reordered zlib reads checked byte for byte.
The release cross-build also passed. Isolated patch and baseline sources
are under `/gay/gta/victory-tests/hdd-locality.patch` and
`/gay/gta/victory-tests/locality-baseline` outside the repository.

## Six-minute game trial

The locality-on trial completed with no storage-request or host-read errors.
82,525 pending reads were selected out of FIFO order. The final 30 seconds
averaged 11.27 FPS; peak cgroup memory was 16.43 GiB, with no memory.high,
maximum or OOM events. These scenes/cache states differ from prior trials,
so the numbers do not establish an FPS gain. The user reported that the
change helped loading. The scene captures also reproduce the longstanding
dark-patched face and flat clothing later in the cutscene; full visual
correctness and camera-cut completion remain unverified.

The exact executable is preserved outside the repository at
`/gay/gta/victory-linux/hdd-locality-tested-build/victory.exe`, with a
`/gay/gta/PLAY_LINUX_HDD_LOCALITY.sh` wrapper retaining its tested switches,
720p scene, 30 FPS cap, RT off and 17 GiB safety budget. It adds no SSD use.
The previous HDD launcher is unchanged. Both the trial's service and its
owned scope were verified inactive/dead/success after the bounded stop.
