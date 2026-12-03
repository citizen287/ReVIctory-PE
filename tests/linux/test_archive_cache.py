"""Synthetic source bytes only; no game or GPU is needed."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('archive_builder', Path(__file__).resolve().parents[2] / 'scripts/build-archive-cache.py')
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)
warm_spec = importlib.util.spec_from_file_location('archive_warmer', Path(__file__).resolve().parents[2] / 'scripts/warm-archive-cache.py')
warmer = importlib.util.module_from_spec(warm_spec)
warm_spec.loader.exec_module(warmer)


class ArchiveCacheTests(unittest.TestCase):
    def test_packed_ranges_match_sources_and_uncovered_ranges_stay_out(self):
        with tempfile.TemporaryDirectory(dir='/tmp') as temp:
            root = Path(temp)
            game = root / 'game'
            game.mkdir()
            contents = bytes((i * 37 + i // 17) % 256 for i in range(50000))
            (game / 'first.rpf').write_bytes(contents)
            (game / 'second.rpf').write_bytes(contents[::-1])
            trace = root / 'trace.tsv'
            def request(handle, at, length, options='1', result='0'):
                return f'R\t0\t0\t{handle}\t{at}\t{length}\t65536\t{options}\t0\t0\t0\t0\t{result}\n'
            trace.write_text('F\t1\tG:\\first.rpf\nF\t2\tG:\\second.rpf\n'
                             + request('1', 30000, 1000) + request('2', 1000, 2000)
                             + request('1', 30010, 400) + request('1', 31100, 100)
                             + request('1', 100, 10) + request('1', 500, 10, '400000')
                             + request('1', 600, 10, result='80070001'))
            output = root / 'cache'
            report = builder.build(trace, game, output, gap=128)
            self.assertTrue(report['verified'])
            self.assertEqual(report['ranges'], 3)
            packed = (output / 'archive.data').read_bytes()
            for line in (output / 'archive.index').read_text().splitlines()[1:]:
                p = line.split('\t')
                if p[0] == 'R':
                    at, length, offset = map(int, p[2:])
                    self.assertEqual(packed[offset:offset + length], (game / p[1]).read_bytes()[at:at + length])
            self.assertEqual(packed[:1200], contents[30000:31200])
            self.assertEqual(report['bytes'], 3210)
            self.assertTrue(warmer.warm(output, available=3 * 1024**3)['verified'])
            with self.assertRaises(ValueError):
                warmer.warm(output, available=2 * 1024**3)
            data_path = output / 'archive.data'
            identity = data_path.stat()
            changed = bytearray(packed)
            changed[10] ^= 1
            data_path.write_bytes(changed)
            import os
            os.utime(data_path, ns=(identity.st_atime_ns, identity.st_mtime_ns))
            # Even same-size, same-mtime corruption is rejected by warmup.
            with self.assertRaises(ValueError):
                warmer.warm(output, available=3 * 1024**3)
            with self.assertRaises(ValueError):
                builder.build(trace, game, output)
            self.assertEqual((game / 'first.rpf').read_bytes(), contents)

    def test_multiple_profiles_merge_coverage_and_reset_file_handle_identity(self):
        with tempfile.TemporaryDirectory(dir='/tmp') as temp:
            root = Path(temp)
            (root / 'first.rpf').write_bytes(bytes(range(200)))
            (root / 'second.rpf').write_bytes(bytes(range(200)))
            a, b = root / 'a.tsv', root / 'b.tsv'
            a.write_text('F\t1\tG:\\first.rpf\nR\t0\t0\t1\t0\t10\t10\t1\t0\t0\t0\t0\t0\n')
            b.write_text('F\t1\tG:\\.\\second.rpf\nR\t0\t0\t1\t100\t10\t10\t1\t0\t0\t0\t0\t0\n')
            identities, spans = builder.plan([a, b], root, gap=0)
            self.assertEqual(len(identities), 2)
            self.assertEqual([(p[1], p[2], p[3]) for p in spans],
                             [('first.rpf', 0, 10), ('second.rpf', 100, 10)])
            b.write_text(b.read_text().split('\n', 1)[1])
            with self.assertRaises(KeyError):
                builder.plan([a, b], root)

    def test_paths_bounds_and_repository_destination_are_rejected(self):
        for path in ('C:\\foo', 'G:foo', 'G:\\..\\foo', 'G:\\foo\tbar'):
            with self.assertRaises(ValueError):
                builder.source_name(path)
        with tempfile.TemporaryDirectory(dir='/tmp') as temp:
            root = Path(temp)
            (root / 'data.rpf').write_bytes(b'1234')
            trace = root / 'trace.tsv'
            trace.write_text('F\t1\tG:\\data.rpf\nR\t0\t0\t1\t3\t2\t2\t1\t0\t0\t0\t0\t0\n')
            with self.assertRaises(ValueError):
                builder.plan(trace, root)
            with self.assertRaises(ValueError):
                builder.build(trace, root, builder.REPO / 'cache')


if __name__ == '__main__':
    unittest.main()
