# Portable performance changes from xmem and ReVIctory

Reviewed 2026-12-01 against the working NVIDIA/Linux checkout. Sources pinned
to xmem `f7f03601dcc8839aa3f2fb3cb013dc64fa52f5ff` and ReVIctory
`925ac0a32f6a05c31373a2843bc555f57afba4f7`. This is a selective port, not a
merge of either fork's memory backend, shader translator or launcher.

## Changes in this batch

1. **Registered-buffer creation under a shared registry guard.** Inspired by
   [ReVIctory 3e5cb1d4](https://github.com/ReTerryDavis/ReVIctory/commit/3e5cb1d449ce6624786503b6b67391c93e33aae0).
   Existing-buffer lookups can proceed while a different buffer is allocated
   by the driver. The old path held the registry exclusively during driver
   calls. A miss-only mutex retains the single-maker limit, avoiding duplicate
   CPU/GPU allocations. The shared guard protects the registration throughout
   construction; an epoch check rejects unregister/re-register during the
   upgrade to exclusive publication, including same-address, same-size reuse.
   Three unsuccessful handoffs fall back to exclusive construction to ensure
   progress. Abandoned buffers are dropped after releasing the registry.
   Allocation sizes, backing choices and budget accounting are preserved.
   `VICTORY_BUFFER_CREATE_READ_LOCK=0` restores exclusive construction.

2. **Cheaper per-list texture-state bookkeeping.** ReVIctory's same commit
   uses the existing address hasher for the prelude's temporary copy-state
   table. These are exclusively our texture addresses. The table is queried
   by key, not iterated, so changing the hash does not change barrier order,
   state transitions, uploads or resource lifetimes. The local empty-table
   shortcut was already present and is retained.

3. **Tighter texture placement.** From
   [xmem ce61ce3a](https://github.com/lobomfz/VIctory-xmem/commit/ce61ce3a0a23233a2e5d7e54b51810550aca1d45):
   take the fitting hole with least trailing free space, lowest address on a
   tie, ending the search on an exact fit. Small textures can then use small
   holes while large contiguous holes remain available for larger textures.
   Applied to both normal and small-alignment texture pools; staging and
   buffer pools retain first-fit. The local size-count index still rejects
   impossible requests without scanning every hole. Splits, alignment
   prefixes, coalescing, rest periods, resource ownership and aliasing barriers
   are retained. `VICTORY_TEXTURE_BEST_FIT=0` restores first-fit textures.

The placement change can reduce fragmentation and block growth; it does not
reduce texture resolution, model detail or lighting. Searching non-exact holes
can cost more CPU than first-fit, so game measurement is required before
claiming a net frame-rate improvement.

## Headless validation

- Six creation-protocol tests passed natively on Linux and through Wine:
  readers during blocked allocation, 16 racing misses/one identity, same-key
  lifetime reuse, unregister during handoff, bounded retries, failed creation.
- Three placement tests check the preserved large hole, aligned/tied holes,
  and 12,000 allocations/frees against an independent byte-occupancy oracle.
- The GPU/memory regression selection passed **277 checks in each of two
  write-tracking modes**, with 18 measurement/rig tests ignored per mode.
  It includes real GPU buffer payloads, alias lifetime isolation, descriptor
  writes reaching both heaps, texture allocation, readback and merge checks.
- A source-equivalence check confirms that all branches of the registered
  buffer factory retain their original size, backing and accounting choices.
- Release build passed. The requested bounded game run completed 360.73 s;
  its service and exact scope were verified inactive/dead/success afterward.
  Synthetic checks establish correctness of these paths, not an FPS gain.

## Game result and unresolved rendering

The last 30 seconds contained 469 frames at 15.56 FPS (median 61.07 ms,
p95 116.50 ms). A diagnostic subset above 1,000 draws contained 139 frames
at 11.17 FPS; draw count is not a visual completeness test. The prior run's
mixed tail was 13.46 FPS, but these are not matched scenes or controlled
comparisons, so no percentage improvement is claimed.

Peak group memory was 16.502 GiB, with 10,145 memory.high events, no max/OOM
events, and no storage-request or host-read errors. The 30 FPS/under-10-GB
goal remains unmet. GPU imports stayed off, ray tracing stayed off, the cap
stayed 30, and persistent test files stayed on the HDD.

The man's 3D face, cap and clothing rendered, but the user reported blotchy
face/beard shading and malformed edges, preserved in an external screenshot.
A later capture showed a woman with missing surroundings/floating objects.
The cause is not isolated to these ports versus existing streaming/texture
problems. This candidate is **not accepted as quality-preserving** and has
not replaced the recovery launcher. Intentional credit graphics were not
counted as missing-geometry failures.

In the last five-second read-timing interval, 725 host reads spent 36,242 ms
in aggregate across workers, about 50 ms per read; the storage line showed
7.82 reading workers out of 7.88 busy, 1,097 requests waiting, and only 0.26
BCPack workers. Times overlap and memory pressure can amplify I/O latency.
This points to read-side waiting rather than decode arithmetic in that
interval. Next load-time work should measure source-read coalescing/batching
on the HDD, preserving priority, staging limits and destination/completion
ordering, together with reducing the charged CPU/GPU duplicate allocations.

The newer xmem per-subresource GPU-write protection is also relevant to
investigate: this checkout already has whole-texture host-write tracking,
placed-view propagation, and a submission-time prelude recheck. The newer
code distinguishes recorded and submitted mip writes, so newly streamed
levels can still upload while copied levels are preserved. It needs a
targeted GPU race reproduction here before being treated as the character
artifact's fix; the screenshot alone does not prove that cause.

Artifacts and the pre-port source/executable are outside the repository under
`/gay/gta/victory-tests/fork-port-*`. Game results are recorded separately under
`/gay/gta/victory-linux/fork-ports-game-*`; the normal launcher retains its
previous recovery executable until a candidate is accepted.

## Other findings

- [xmem's memory backend](https://github.com/lobomfz/VIctory-xmem/blob/f7f03601dcc8839aa3f2fb3cb013dc64fa52f5ff/crates/victory-gpu/src/um.rs)
  explicitly selects an AMD adapter and uses a private RADV memory-alias ABI.
  Its [Mesa patch](https://github.com/lobomfz/VIctory-xmem/blob/f7f03601dcc8839aa3f2fb3cb013dc64fa52f5ff/patches/mesa.patch)
  implements AMDGPU page aliasing and migration. This is not an NVIDIA
  configuration switch. The file-backed Wine import exclusion here stays.
- ReVIctory's remaining descriptor optimisations (placed-view memoisation,
  generation checks, changed-slot handling) are further candidates, but its
  view representation and invalidation scheme differ from ours. Copying
  those patches without equivalent invalidation tests risks stale geometry.
- The local tree already has lock-free pending/range checks, partial texture
  backlog selection, batched dynamic releases, committed-texture alias-barrier
  exclusion, and free-space accounting that excludes resting pieces. These
  are not new benefits available by merging the forks.
- [xmem d8fd34b4](https://github.com/lobomfz/VIctory-xmem/commit/d8fd34b4f760103425bdef90e37460fd49d2da46)
  moves first-use pipeline file writes off compilation workers and avoids
  redundant metadata saves, addressing HDD/Wine server stalls. Its prepared
  pipeline backend differs from this checkout. Our known-pipeline writer
  already avoids explicit fsync, but metadata replacement is worth measuring.
- ReVIctory's SIMD audio work could reduce CPU contention on this AVX2 CPU;
  its newer DSP implementation differs substantially from our fixed-size one.
  Its ray-tracing arena/traversal changes do not address this RT-off run.

Neither fork demonstrates the current goal of under 10 GB at unchanged
quality on this PC. ReVIctory's README reports about 30 GB committed per
process on a 64 GB/16 GB VRAM/NVMe system; xmem warns of stuttering below a
12 GiB cap. Their FPS figures are not measurements on this GTX 1660 SUPER.
