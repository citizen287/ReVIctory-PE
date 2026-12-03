#!/usr/bin/env bash
# Exercise the actual patched mapping.c; no Wine client or title is started.
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
[[ $# == 1 ]] || { echo "usage: $0 /outside/source/build-directory" >&2; exit 2; }
root=$(python3 - "$1" <<'PYCODE'
from pathlib import Path
import sys
p = Path(sys.argv[1]).expanduser().resolve()
if any((a / '.victory-root').is_file() for a in (p, *p.parents)):
    raise SystemExit('keep test binaries outside the repository')
print(p)
PYCODE
)
flags=(-O2 -g)
if [[ ${VICTORY_SANITIZE:-0} == 1 ]]; then
    flags=(-O1 -g -fsanitize=address,undefined --param asan-globals=0 -fno-omit-frame-pointer)
fi
"${CC:-cc}" "${flags[@]}" -D__WINESRC__ -DWINE_UNIX_LIB -ffunction-sections -fdata-sections \
    -I "$root/build/include" -I "$root/source/include" -I "$root/source" \
    -Wl,--gc-sections "$repo/tests/linux/wineserver_views.c" -o "$root/test-views"
"$root/test-views"
