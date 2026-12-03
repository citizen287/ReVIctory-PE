#!/usr/bin/env python3
"""Pack traced DirectStorage source ranges on the user's data drive.

Only the cache contains game bytes; it must live outside the checkout. The
original archives are read-only. Build a new directory, then point
VICTORY_DSTORAGE_ARCHIVE_CACHE at its Windows path. No title launch is needed.
"""
import argparse
import hashlib
import errno
import json
import os
from pathlib import Path, PureWindowsPath
import shutil
import time

REPO = Path(__file__).resolve().parents[1]


def source_name(name):
    path = PureWindowsPath(name)
    if path.drive.lower() != 'g:' or not path.root or '..' in path.parts:
        raise ValueError('trace source must be an absolute G: path without traversal')
    parts = path.parts[1:]
    if not parts or any('\t' in p or '\n' in p or ':' in p for p in parts):
        raise ValueError('invalid archive path')
    return '/'.join(parts).lower()


def stamp(path):
    st = path.stat()
    # Windows FILETIME has 100 ns precision; use Unix-relative ticks in the index.
    return st.st_size, st.st_mtime_ns // 100


def plan(trace, game, gap=4096):
    handles, requests, identities = {}, {}, {}
    rank = 0
    traces = [trace] if isinstance(trace, Path) else trace
    for trace in traces:
        handles = {}
        with trace.open(encoding='utf-8') as lines:
            for line in lines:
                p = line.rstrip('\n').split('\t')
                if p[0] == 'F':
                    name = source_name(p[2])
                    source = game.joinpath(*name.split('/')).resolve()
                    if not source.is_relative_to(game.resolve()):
                        raise ValueError('source escapes game directory')
                    identity = stamp(source)
                    if name in identities and identities[name] != identity:
                        raise ValueError('source changed while planning')
                    identities[name] = identity
                    handles[p[1]] = name
                elif p[0] == 'R' and not int(p[7], 16) & (1 << 22) and int(p[-1], 16) == 0:
                    name = handles[p[3]]
                    start, length = int(p[4]), int(p[5])
                    if start < 0 or length < 0 or start + length > identities[name][0]:
                        raise ValueError('trace range outside source archive')
                    if length:
                        requests.setdefault(name, []).append((start, start + length, rank))
                        rank += 1
    spans = []
    for name, ranges in requests.items():
        merged = []
        for start, end, order in sorted(ranges):
            if merged and start <= merged[-1][1] + gap:
                old = merged[-1]
                merged[-1] = old[0], max(old[1], end), min(old[2], order)
            else:
                merged.append((start, end, order))
        spans.extend((order, name, start, end - start) for start, end, order in merged)
    spans.sort()
    return identities, spans


def build(trace, game, output, gap=4096, dry_run=False):
    game, output = game.resolve(), output.resolve()
    if output.is_relative_to(REPO) or game.is_relative_to(REPO):
        raise ValueError('game and cache must be outside the repository')
    if output == game or output.is_relative_to(game):
        raise ValueError('cache must be separate from the original game files')
    identities, spans = plan(trace, game, gap)
    total = sum(s[3] for s in spans)
    report = dict(files=len(identities), ranges=len(spans), bytes=total, profiles=1 if isinstance(trace, Path) else len(trace))
    if dry_run:
        return report
    if output.exists():
        raise ValueError('use a new cache directory; existing caches are never overwritten')
    output.parent.mkdir(parents=True, exist_ok=True)
    if shutil.disk_usage(output.parent).free < total + 2 * 1024**3:
        raise ValueError('cache needs its size plus 2 GiB of free space')
    output.mkdir()
    started = time.monotonic()
    records, digest = [], hashlib.sha256()
    try:
        with (output / 'archive.data').open('xb') as packed:
            # Reserve the finished file before alternating source reads and
            # cache writes. Besides failing early on ENOSPC, this reduces
            # fragmentation of the file later read sequentially at startup.
            if total and hasattr(os, 'posix_fallocate'):
                try:
                    os.posix_fallocate(packed.fileno(), 0, total)
                except OSError as error:
                    if error.errno not in (errno.EOPNOTSUPP, errno.ENOSYS, errno.EINVAL):
                        raise
            # Buffer a batch before writing: avoid one source/cache disk seek per tiny range.
            batch, batch_bytes, position = [], 0, 0
            def flush():
                nonlocal batch_bytes
                for data in batch:
                    packed.write(data)
                    digest.update(data)
                batch.clear()
                batch_bytes = 0
            sources = {name: game.joinpath(*name.split('/')).open('rb', buffering=0)
                       for name in identities}
            try:
                for _, name, start, length in spans:
                    source = sources[name]
                    source.seek(start)
                    # Ranges can coalesce into large extents; retain a bounded working buffer.
                    remaining = length
                    records.append((name, start, length, position))
                    while remaining:
                        data = source.read(min(remaining, 8 * 1024**2))
                        if not data:
                            raise ValueError('unexpected source EOF')
                        batch.append(data)
                        batch_bytes += len(data)
                        remaining -= len(data)
                        position += len(data)
                        if batch_bytes >= 64 * 1024**2:
                            flush()
                flush()
                packed.flush()
                os.fsync(packed.fileno())
            finally:
                for source in sources.values():
                    source.close()
        if any(stamp(game.joinpath(*name.split('/'))) != ident for name, ident in identities.items()):
            raise ValueError('source archive changed during cache build')
        # A complete sequential read verifies every byte written, without rereading random sources.
        check = hashlib.sha256()
        with (output / 'archive.data').open('rb') as packed:
            for data in iter(lambda: packed.read(8 * 1024**2), b''):
                check.update(data)
        if check.digest() != digest.digest():
            raise ValueError('cache read-back verification failed')
        size, modified = stamp(output / 'archive.data')
        with (output / 'archive.index').open('x', encoding='utf-8', newline='\n') as index:
            index.write(f'VICTORY_ARCHIVE_CACHE\t1\t{size}\t{modified}\n')
            for name, (size, modified) in sorted(identities.items()):
                index.write(f'F\t{name}\t{size}\t{modified}\n')
            for name, start, length, offset in sorted(records):
                index.write(f'R\t{name}\t{start}\t{length}\t{offset}\n')
            index.flush()
            os.fsync(index.fileno())
        report.update(seconds=round(time.monotonic() - started, 3), sha256=digest.hexdigest(), verified=True)
        (output / 'build.json').write_text(json.dumps(report, indent=2) + '\n')
        return report
    except BaseException:
        shutil.rmtree(output)
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--trace', type=Path, action='append', required=True, help='repeat to cover several completed runs')
    parser.add_argument('--game', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--gap', type=int, default=4096)
    parser.add_argument('--dry-run', action='store_true')
    args = parser.parse_args()
    if not 0 <= args.gap <= 65536:
        parser.error('--gap must be between 0 and 65536')
    print(json.dumps(build(args.trace, args.game, args.output, args.gap, args.dry_run), indent=2))


if __name__ == '__main__':
    main()
