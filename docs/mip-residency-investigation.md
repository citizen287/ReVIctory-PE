# Mip residency and resource locality on NVIDIA/Proton

The small-buffer packing probe recovered no VRAM on the GTX 1660 SUPER.
The next investigation targeted transfers and resource placement, rather
than treating every long GPU command as an arithmetic/shader problem.

## Hardware evidence

The existing ignored host::bus::shader_reads_and_stores_by_where_a_buffer_lies
probe completed on the current physical GPU. Its synthetic shader accesses
a 256 MiB buffer four times, reporting the median of seven timestamped
runs after warm-up:

| Location | Shader reads | Shader stores |
| --- | --- | --- |
| CPU-visible system-memory buffer | 7.1 GB/s | 0.8 GB/s |
| Local GPU buffer | 159.0 GB/s | 46.8 GB/s |

That is a 22.4x read and 57.8x store ratio in this workload, not a prediction
of game FPS. CPU-mapped local GPU_UPLOAD memory was unavailable. It supports
investigating locality for the several gigabytes of host buffers recorded
in the game, not blindly raising the card-memory budget.

## Physical texture check

The installed GDKX CHM's D3D12_TILED_RESOURCES_TIER entry documents the Tier 2
contract: null tiles read zero and discard writes. The old tiles rig
requires a Windows D3D12 debug layer and skipped on Proton. Its gate and
expectations were not changed.

A separate explicitly ignored test now exercises host_texture_as's actual
reserved-texture creation path with the Vulkan validation layer:
resource::mip_residency_tests::production_reserved_mips_preserve_every_loaded_byte.
It creates 128 textures, with BC1/BC3/BC5/BC7 formats and eleven mip levels,
and runs five phases: refused allocation under pressure, smaller levels
arriving, larger levels arriving, all levels present, and title residency
shrinking. Every logical compressed row byte is read back; patterns differ
by texture, phase, mip, row and byte. Unheld and unbacked levels must read
zero, and first-visible-mip bookkeeping must match the backed held levels.

It passed 782,951,680 byte checks. Partial residency added 64 MiB of local
GPU heap usage; full residency added 192 MiB. Shrinking held levels still
retains previously allocated tiles, as the existing implementation says.
This is not a proof of complete game texture/view/coherency correctness.

The runner verifies the loader's actual insertion of
VK_LAYER_KHRONOS_validation and rejects VUID/validation errors. Wine consumes
the native layer environment before constructing the Windows environment,
so an explicit test-rig marker accompanies that external check. No layer
was installed or faked, and no errors were ignored. An initial attempt
failed at the environment gate before issuing texture work; that evidence
is retained separately. The final GPU test and wrapper exited successfully
without validation errors. Its systemd unit hit its five-second helper-stop
timeout after the main process exited zero; the remaining owned Wine helpers
were killed by the service and the unit was verified terminal. It was not
a GPU-operation timeout.

## Bounded game trials

Both runs used the unchanged approved executable, RT off, the 30 FPS cap,
the existing HDD cache, 17 GiB hard / 16.5 GiB soft game limits and no swap.
The only performance-flag difference was VICTORY_LEVELS_ON_DEMAND=1 versus
0; diagnostic output paths differed. No Vulkan validation library was
mapped in the control game. The main launcher was not edited.

| Trial | Runtime | Peak game cgroup | memory.high events | Result |
| --- | --- | --- | --- | --- |
| Mip residency enabled | 241.8 s, stopped early | 16.667 GiB | 42,241 | Sustained throttling; a logged interval reached 0.6 FPS |
| Existing setting, disabled | 360.7 s | 13.709 GiB | 0 | Completed its bound without maximum/OOM events |

The enabled log reported as much as 1,515 MB of texture mip allocation
avoided, but this did not establish an FPS or RAM improvement. An early
capture renders a detailed character; a pressure capture renders a car,
scenery and part of a character. The control's later indoor capture
reproduces the longstanding dark/noisy face and flat clothing appearance.
Fidelity and cutscene correctness remain incomplete.

The processes are not exact camera-matched comparisons. HDD warmth, scene
progress and driver memory ownership differ. At the largest sampled cgroup
usage, enabled/disabled kernel charges were about 7.78/0.88 GiB. Their peak
difference must not be called the option's physical-RAM cost. The control's
separate proportional-memory snapshot also differs from its cgroup usage.
CSV output is buffered; its last retained sample precedes process shutdown.
Tail CSV rates are not the last wall-clock thirty seconds, and exclude
unfinished or unflushed frames. No performance gain is claimed from them.

The enabled run's late storage census counted about 5.32 GB of single-sided
logical buffer contents, including 5.24 GB of loose windows, with 1.87 GB
of overlapping logical title ranges. The inspected control census counted
4.39 GB, including 4.34 GB of loose windows, with 1.39 GB overlap. These
are registry-visible spans, not physical RAM. Texture staging in the
throttled run was only about 43 MB. The large host-copy footprint and
50-ms-class CPU copy costs deserve investigation before increasing GPU
buffer budgets or porting another cache/pool.

## Disposition and evidence

Mip residency remains disabled in the working configuration. The only
repository changes from this investigation are a test-only resource module
and this document; no normal allocator or shader behavior changed. The
normal release cross-target check passed with existing warnings. The
asset-policy result is recorded outside the repo; the known pre-existing
long literal in frame_users.rs is unrelated to these changes.

Evidence outside the repository:

- /gay/gta/victory-tests/mip-locality-{bus,tiles,reserved}.txt
- /gay/gta/victory-tests/mip-production-{runtime.txt,summary.json}
- /gay/gta/build-tools/view-tree-runtime-tests/run-production-mip-probe.py
- /gay/gta/victory-linux/mip-residency-comparison.json and sibling captures/logs

Both game controllers and their exact scopes were verified inactive/dead.
The main executable's identity remains unchanged. Neither 30 FPS nor
under-10-GB memory use has been achieved.
