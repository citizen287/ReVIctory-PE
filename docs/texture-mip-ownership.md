# Submission-ordered ownership of copied texture levels

## Reproduced fault

The local whole-texture host-write guard prevented a large mip from loading
after a GPU copy into the small mip. This was reproduced without a game:
two 8x8 RGBA textures with two mip levels, a source buffer with a different
byte pattern, and calls through the runtime's actual title list/queue ABI.

A sampling list is recorded first. Another list copies only the small mip
and is submitted first. CPU texture memory changes before the sampling list
is submitted. The large mip should upload the new CPU bytes and the small
mip should retain the GPU copy. Before the fix, physical GPU readback gave
`(0, 170)` instead of `(34, 170)`: the copied mip survived, but the large mip
was never populated. The full-texture bake case already passed the old guard.

Source idea and fixture:
[VIctory-xmem dbd059f8](https://github.com/lobomfz/VIctory-xmem/commit/dbd059f86b0504aa23846af0f09d94da056d96af)
(upstream `1eac3323`). The local GDKX `CopyTextureRegion` reference was used
to check subresource coordinates and copy-source/destination state contracts.
The fixture uses synthetic bytes, not game assets or shaders.

## Implementation

Each `HostTexture` lifetime has a fresh ownership record: a recorded-copy
flag, a submitted-subresource bitmask, and the first mip from which all
layers are GPU-owned. It occupies at most 24 bytes. A recording list holds
the host-copy Arc and the subresources its copies/resolves write, coalescing
adjacent notes of the same copy. Reset releases those references.

Only submitted writes suppress a prelude upload. This intentionally differs
from xmem's recorded-whole shortcut: recording a future bake does not grant
it ownership over a draw submitted before it. The submission loop decides
each list's prelude first, then publishes that list's copied-mip mask. Each
prelude is placed immediately before its own title list. Copy-only lists
publish their masks even when they have no upload of their own.

Uploads omit GPU-owned subresources and continue bringing the remaining
levels from CPU memory. A fully spared upload does not claim the staging
buffer's dirty state. Opaque external writers retain their prior whole-
texture protection. Lists without uploads or copied-mip notes retain a
lock-free early exit from the prelude-work path.

`VICTORY_KEEP_GPU_WRITTEN=0` restores the previous behavior. The change
applies to submission-time prelude uploads (`VICTORY_PRELUDE_UPLOADS=1`,
already in the low-spec preset). Recording-time bake uploads retain their
existing guard. Textures with more than 64 subresources retain the coarse
guard, and a partial-region GPU copy still protects its entire mip, as the
previous guard protected the entire texture. Those limitations remain.

## Validation

- The original physical GPU test failed on the pre-fix executable and
  passed after the change. Disabling the feature on the fixed executable
  reproduced the original failure as a negative control.
- Extended physical readback checks cover full bakes, copied small mips
  with continuing CPU updates to the large mip, a draw submitted before a
  previously recorded future bake, and copy/draw lists in one queue call.
- Six metadata tests cover submission versus recording, mixed mip owners,
  array layers, planes, bit 63, long arrays, volumes, fresh host-copy
  lifetimes and concurrent recorders/submitters.
- **284 GPU/memory checks passed in each of two tracking modes**, with
  18 measurement/rig tests ignored per mode. Hardware-executed payload and
  descriptor markers were required by the runner.
- The release cross-build passed. An authorised six-minute game check is
  recorded separately under `/gay/gta/victory-linux/mip-order-game-*`.

Evidence, baseline sources/executables, the negative control and isolated
patch live outside the repository under `/gay/gta/victory-tests/mip-order-*`.
This proves the synthetic missing-mip bug was fixed. It does not establish
that the user's face artifact has the same cause, a frame-rate gain, faster
complete scene loads, full visual correctness, or the under-10-GB goal.

The six-minute trial ended at 13.66 FPS over its final 30 seconds, with a
16.50 GiB peak and no storage-request errors or OOM. A captured car scene
shows both characters, clothing and the car. No matching close-up verified
the reported face artifact. Read workers remained almost entirely occupied
by source reads late in the run. The candidate was not promoted to the
normal recovery launcher. Its owned service and scope were verified stopped.

A later opt-in extension, `VICTORY_BAKE_MIXED_MIPS=1`, also handles CPU-owned
mips of mixed synchronous bake sources. Its negative/positive physical GPU
readbacks and runtime limitations are documented in
`ranked-fork-performance-review.md`. It has not fixed the observed face
artifact.
