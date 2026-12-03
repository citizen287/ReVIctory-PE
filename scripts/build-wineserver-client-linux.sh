#!/usr/bin/env bash
# Build a synthetic Windows mapping client, without launching Wine or a title.
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
[[ $# == 1 ]] || { echo "usage: $0 /outside/source/output-directory" >&2; exit 2; }
output=$(python3 - "$1" <<'PYCODE'
from pathlib import Path
import sys
p = Path(sys.argv[1]).expanduser().resolve()
if any((a / '.victory-root').is_file() for a in (p, *p.parents)):
    raise SystemExit('keep test executables outside the repository')
print(p)
PYCODE
)
cd -- "$repo"
cache=${XWIN_CACHE_DIR:-$repo/../build-tools/xwin}/xwin
for library in "$cache/crt/lib/x86_64" "$cache/sdk/lib/um/x86_64" "$cache/sdk/lib/ucrt/x86_64"; do
    [[ -d $library ]] || { echo "Missing xwin library directory: $library (set XWIN_CACHE_DIR)" >&2; exit 2; }
done
sysroot=$(rustc --print sysroot)
host=$(rustc -vV | sed -n 's/^host: //p')
mkdir -p -- "$output"
rustc --edition=2024 --target x86_64-pc-windows-msvc -O \
    -C "linker=$sysroot/lib/rustlib/$host/bin/rust-lld" \
    -L "native=$cache/crt/lib/x86_64" \
    -L "native=$cache/sdk/lib/um/x86_64" \
    -L "native=$cache/sdk/lib/ucrt/x86_64" \
    "$repo/tests/linux/wineserver_client.rs" -o "$output/wineserver-client.exe"
echo "Built $output/wineserver-client.exe"
