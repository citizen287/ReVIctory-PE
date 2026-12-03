#!/usr/bin/env bash
# Build only the server from a pinned Proton Wine tree; never install into Steam.
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
[[ $# == 1 ]] || { echo "usage: $0 /outside/source/build-directory" >&2; exit 2; }
root=$(python3 - "$1" <<'PY'
from pathlib import Path
import sys
p = Path(sys.argv[1]).expanduser().resolve()
if any((a / '.victory-root').is_file() for a in (p, *p.parents)):
    raise SystemExit('keep the Wine source and binaries outside the repository')
print(p)
PY
)
mkdir -p "$root"
# ValveSoftware/Proton 7d2df865ff88's Wine submodule, updated just before
# the installed runtime's 2026-11-25 build timestamp. The older release
# label alone selected an incompatible thread-context ABI. Still verify
# client startup before selecting this server for another Proton build.
revision=4c5e47d409a8012da3c678f09650acef4a7a27a1
python3 - "$root/wine-source.tar.gz" "$revision" <<'PY'
import hashlib
from pathlib import Path
import sys
import urllib.request
p, revision = Path(sys.argv[1]), sys.argv[2]
expected = '8555b5ee842f32b1489b6d5c0c10d122a3963070c77f3caf8c08539fa5aa482c'
if not p.exists():
    with urllib.request.urlopen(f'https://codeload.github.com/ValveSoftware/wine/tar.gz/{revision}', timeout=60) as src, p.open('wb') as out:
        while block := src.read(1024 * 1024):
            out.write(block)
h = hashlib.sha256()
with p.open('rb') as src:
    for block in iter(lambda: src.read(1024 * 1024), b''):
        h.update(block)
digest = h.hexdigest()
if digest != expected:
    raise SystemExit('Wine source checksum differs; use a fresh build directory for this pinned revision')
PY
if [[ ! -f "$root/source/configure.ac" ]]; then
    mkdir -p "$root/source"
    tar --no-same-owner -xzf "$root/wine-source.tar.gz" --strip-components=1 -C "$root/source"
fi
patch_file="$repo/patches/wineserver-proton-view-tree.patch"
if ! patch --dry-run --reverse --fuzz=0 -p0 -d "$root/source/server" -i "$patch_file" >/dev/null 2>&1; then
    patch --dry-run --fuzz=0 -p0 -d "$root/source/server" -i "$patch_file"
    patch --fuzz=0 -p0 -d "$root/source/server" -i "$patch_file"
fi
if [[ ! -f "$root/source/configure" ]]; then
    (cd "$root/source" && ./autogen.sh)
fi
mkdir -p "$root/build"
cd "$root/build"
if [[ ! -f Makefile ]]; then
    "$root/source/configure" --enable-win64 --without-mingw --disable-tests \
        --without-x --without-wayland --without-freetype --without-fontconfig \
        --without-alsa --without-pulse --without-dbus --without-vulkan \
        --without-gstreamer --without-opengl --without-gnutls
fi
make -j"${VICTORY_BUILD_JOBS:-4}" server/wineserver
printf 'Built %s\n' "$root/build/server/wineserver"
