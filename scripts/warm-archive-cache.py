#!/usr/bin/env python3
"""Verify and sequentially read an archive cache, then optionally run a command.

File-cache pages remain reclaimable: this does not pin memory, use swap, copy
assets to RAM files, or touch the original archives. Useful on an HDD whose
small scattered reads otherwise compete with the title's startup I/O.
"""
import argparse
import contextlib
import mmap
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

REPO = Path(__file__).resolve().parents[1]
GIB = 1024**3


@contextlib.contextmanager
def prepared(cache, available=None):
    cache = cache.resolve()
    if cache.is_relative_to(REPO):
        raise ValueError('archive cache must be outside the repository')
    header = (cache / 'archive.index').open(encoding='utf-8')
    with header:
        p = header.readline(1024).rstrip('\n').split('\t')
    if len(p) != 4 or p[:2] != ['VICTORY_ARCHIVE_CACHE', '1']:
        raise ValueError('invalid archive cache header')
    size, modified = map(int, p[2:])
    # Keep this optional launch helper small and bounded, even for an index
    # supplied by another program. It is not a whole-game preload.
    if not 0 < size <= 4 * GIB:
        raise ValueError('sequential warmup is limited to caches up to 4 GiB')
    if available is None:
        available = next(int(line.split()[1]) * 1024 for line in Path('/proc/meminfo').read_text().splitlines()
                         if line.startswith('MemAvailable:'))
    if available < size + 2 * GIB:
        raise ValueError('cache warmup requires its size plus 2 GiB available RAM')
    expected = json.loads((cache / 'build.json').read_text())['sha256']
    digest = hashlib.sha256()
    started, count = time.monotonic(), 0
    with (cache / 'archive.data').open('rb') as data:
        def identity():
            st = os.fstat(data.fileno())
            return st.st_size, st.st_mtime_ns // 100
        if identity() != (size, modified):
            raise ValueError('archive cache data changed since indexing')
        # Fault the verified file pages through a normal read-only mapping.
        # Keep it open until the command exits: the pages remain reclaimable,
        # but the sequential pass does not leave a closed, one-use read stream.
        with mmap.mmap(data.fileno(), 0, access=mmap.ACCESS_READ) as pages:
            for offset in range(0, size, 8 * 1024**2):
                with memoryview(pages)[offset:offset + 8 * 1024**2] as chunk:
                    digest.update(chunk)
                    count += len(chunk)
            if identity() != (size, modified) or count != size or digest.hexdigest() != expected:
                raise ValueError('archive cache verification failed')
            yield dict(bytes=count, seconds=round(time.monotonic() - started, 3), verified=True)


def warm(cache, available=None):
    with prepared(cache, available) as report:
        return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cache', required=True, type=Path)
    parser.add_argument('command', nargs=argparse.REMAINDER)
    args = parser.parse_args()
    command = args.command
    if command[:1] == ['--']:
        command = command[1:]
    # Dry runs must not turn into a multi-gigabyte preload.
    if '--dry-run' in command or '--check' in command:
        return subprocess.call(command) if command else 0
    with prepared(args.cache) as report:
        print(json.dumps(report), flush=True)
        return subprocess.call(command) if command else 0


if __name__ == '__main__':
    try:
        raise SystemExit(main())
    except (OSError, ValueError, KeyError, StopIteration) as error:
        raise SystemExit(f'archive warmup: {error}')
