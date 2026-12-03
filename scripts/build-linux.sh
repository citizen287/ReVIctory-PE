#!/usr/bin/env bash
# Cross-build the Windows layer used by Proton; no native Linux renderer is built.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
# Also accept tools/cache kept beside the checkout by a local setup.
if ! command -v cargo-xwin >/dev/null && [[ -x ../tools/bin/cargo-xwin ]]; then
    export PATH="$(pwd)/../tools/bin:$PATH"
fi
if [[ -z ${XWIN_CACHE_DIR:-} && -d ../build-tools/xwin ]]; then
    export XWIN_CACHE_DIR="$(pwd)/../build-tools/xwin"
fi
command -v cargo-xwin >/dev/null || {
    echo 'Install cargo-xwin first: cargo install --locked cargo-xwin' >&2
    exit 2
}
# Rust ships an LLVM linker. cargo-xwin calls it as lld-link through its
# MSVC wrapper, so a separate system lld package is unnecessary.
sysroot=$(rustc --print sysroot)
host=$(rustc -vV | sed -n 's/^host: //p')
export PATH="$sysroot/lib/rustlib/$host/bin:$PATH"
exec cargo xwin build --release --locked -p victory --target x86_64-pc-windows-msvc "$@"
