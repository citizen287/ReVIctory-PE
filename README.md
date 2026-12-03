# ReVIctory-PE — Potato Edition

Compatibility-layer work for Linux/Proton, HDD storage and lower-end PCs,
with a **30 FPS maximum** and ray tracing available as an optional toggle.
The targets are faster scene loading, better FPS and under 10 GB of RAM,
while retaining rendering quality. Those targets are still being worked on.

This is a fork of [ReVIctory](https://github.com/ReTerryDavis/ReVIctory).
The initial Potato Edition source snapshot imports our existing
[VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA)-based Linux
work, including the latest tested physical-page mapping fix. Later changes
from the two upstreams need individual integration and testing.

## Current measured performance

Measured on **Intel Core i7-9700F (8 cores / 8 threads), NVIDIA GTX 1660 SUPER
(6 GB VRAM), 48 GB system RAM (about 47 GiB visible to Linux), and a rotational
HDD**, running **Arch Linux**, kernel 7.2.11-arch1-1 and NVIDIA driver 615.78.08,
through the locally patched Proton/wineserver setup documented in
[the Linux notes](docs/linux-lowspec.md).

The latest six-minute cutscene test used the Series S profile, **1280×720
rendering**, **1920×1080 output**, **ray tracing off** and a **30 FPS cap**:

| Measurement | Result |
| --- | --- |
| Retained heavy-scene frames, over 1,000 draws | **6.10 FPS average** |
| Heavy-scene median / p95 frame time | **127.4 / 339.4 ms** |
| Peak game cgroup memory | **13.02 GiB** |
| Memory throttle / OOM events | **0 / 0** |
| Scene loading | More of the scene rendered than in prior runs; user observed improvement |

This is work in progress: 30 FPS and under 10 GB RAM are **not achieved**.
Some scenery and character/material rendering remain incomplete. The run
used 17 GiB hard / 16.5 GiB soft game memory limits with swap disabled; the
PC's installed RAM is separate from game usage. CSV output is buffered and
does not contain every trailing frame. Different scene progress and cache
conditions prevent treating comparisons with older runs as a controlled
FPS or RAM gain. See [the mapping investigation](docs/native-page-views.md).

## Build and Linux setup

The renderer is a Windows D3D12 build run through Proton; this is not a
native Linux rendering backend. The current machine uses patched Wine
view mapping. Follow [Linux/Proton](docs/linux-proton.md) and
[the low-spec setup and test notes](docs/linux-lowspec.md) for the build,
Proton preparation and known limitations. All runtime output and caches
should be placed outside the source tree on the intended HDD.

```sh
./scripts/build-linux.sh
python3 scripts/play-linux.py /path/to/your/game.exe \
  --proton /path/to/prepared/Proton \
  --state-dir /path/on/hdd/revictory-pe-state \
  --dxc /path/to/pc/dxcompiler.dll \
  --ray-tracing off --set VICTORY_NATIVE_PAGE_VIEWS=1
```

`--ray-tracing on` enables the optional ray-tracing path. The low-spec
launcher caps presentation at 30 FPS; a cap does not guarantee that rate.
The example is a starting configuration; the measured machine's full set
of enabled optimizations is recorded in [the current profile](docs/potato-profile.md).
The local paths in historical investigation notes identify local evidence,
which is not included in this source repository.

## Work included

- Linux launch/build tools and Wine view-mapping interoperability work.
- HDD request locality, mapped archive reads and streaming improvements.
- Physical-page neighbour retention and cross-view protection handling.
- Incremental heap-span indexing and guarded buffer-copy optimizations.
- Texture mip ownership, staging lifetime and memory-budget fixes.
- Game-free synthetic correctness tests and documented experiments.

Experiments that regressed rendering or memory pressure remain disabled;
experimental code in this snapshot is not a measured performance promise.
The original NVIDIA fork's documentation is preserved in
[README-VIctory-NVIDIA](docs/README-VIctory-NVIDIA.md), with its original
hardware claims and feature descriptions attributed to that fork.

## Credits and license

GPL-3.0-or-later; see [LICENSE](LICENSE). Upstream attribution and source
comments are retained. Thanks to ReVIctory, VIctory-NVIDIA, the original
VIctory contributors, and the Jaxe, Mandy and other forks credited in
[the port notes](docs/fork-performance-ports.md).

Supply your own game files. No game assets, executable, extracted shaders,
GDK/GDKX SDK, logs or game captures are added by Potato Edition. The inherited
BCPack format-table exception is described in [the asset policy](docs/asset-policy.md).
