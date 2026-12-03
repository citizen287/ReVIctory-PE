"""Offline campaign tests with a synthetic compiler; no title or GPU needed."""
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "optimize_shaders.py"
spec = importlib.util.spec_from_file_location("optimize_shaders", SCRIPT)
tool = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tool)
A, B, C = (f"{i:016x}" for i in (1, 2, 3))


def interval(frames, *entries):
    return {"frames": frames, "passes": [{"name": f"[compute {shader}]", "ms": ms}
                                         for shader, ms in entries]}


class OptimizationCampaign(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.sources = self.root / "inputs with spaces"
        self.sources.mkdir()
        self.source = self.sources / f"{A}.bc"
        self.source.write_bytes(b"synthetic bitcode")
        self.profile = self.root / "profile.json"
        self.profile.write_text(json.dumps({"intervals": [interval(8, (A, 12))]}))
        self.output = self.root / "output"
        self.compiler = self.root / "compiler with spaces.py"
        self.compiler.write_text(
            "import pathlib, sys, time\n"
            "mode = sys.argv[1]\n"
            "if mode == 'fail': sys.exit(9)\n"
            "if mode == 'sleep': time.sleep(5)\n"
            "if mode == 'empty': sys.exit(0)\n"
            "src = pathlib.Path(sys.argv[2])\n"
            "data = src.read_bytes()\n"
            "if mode == 'validate': sys.exit(0 if data else 8)\n"
            "if mode == 'change': src.write_bytes(b'changed input')\n"
            "pathlib.Path(sys.argv[3]).write_bytes(data + b' compiled')\n"
        )
        prefix = [sys.executable, str(self.compiler)]
        self.config = {"commands": {
            "assemble_original": prefix + ["copy", "{input}", "{original}"],
            "validate_original": prefix + ["validate", "{original}"],
            "optimize": prefix + ["copy", "{input}", "{bitcode}"],
            "assemble": prefix + ["copy", "{bitcode}", "{candidate}"],
            "validate": prefix + ["validate", "{candidate}"],
        }}

    def run_tool(self, **options):
        return tool.run(self.profile, self.sources, self.output, self.config, **options)

    def test_weights_frames_instead_of_averaging_intervals_and_leaves_graphics_unassigned(self):
        profile = {"intervals": [interval(10, (A, 10)), interval(90, (B, 2))]}
        profile["intervals"][0]["passes"].append({"name": f"[vertex {A}, pixel {C}]", "ms": 99})
        rows = tool.hotspots(profile, 1, 4)
        self.assertEqual([r["shader"] for r in rows], [B, A])
        self.assertEqual([r["mean_attributed_ms"] for r in rows], [1.8, 1])
        self.assertEqual(rows[1]["reported_frames"], 10)
        self.assertEqual(rows[1]["peak_attributed_ms"], 10)

    def test_completed_dispatch_logs_merge_command_kinds_and_preserve_missing_coverage(self):
        module = "INFO victory_gpu::host::dispatch_times: "
        log = (module + "dispatch timestamps: completed recordings only; largest command spans follow (not baseline FPS) frames=10.0 skipped=3 discarded=2 allocated=4\n"
               "INFO another thread: unrelated work\n" + module +
               f"dispatch time 2.500 ms/frame, 10 samples, mean 2.500 ms, max 3.000 ms: direct [compute {A}]\n" + module +
               f"dispatch time 1.000 ms/frame, 5 samples, mean 2.000 ms, max 3.000 ms: indirect [compute {A}]\n" + module +
               "dispatch timestamps: completed recordings only; largest command spans follow (not baseline FPS) frames=30.0 skipped=0 discarded=0 sample_rate=64 sampled_out=100 allocated=4\n")
        profile = tool.read_profile(log.encode())
        self.assertEqual(profile["intervals"][0]["skipped_samples"], 3)
        self.assertEqual(profile["intervals"][0]["discarded_samples"], 2)
        self.assertEqual(tool.hotspots(profile, 0.1, 4)[0]["mean_attributed_ms"], 0.875)
        self.assertEqual(profile["intervals"][1]["passes"], [])
        self.assertEqual(profile["intervals"][1]["sample_rate"], 64)
        self.assertEqual(profile["intervals"][1]["sampled_out"], 100)
        dispatch = tool.hotspots(profile, 1, 4, "dispatch")[0]
        self.assertAlmostEqual(dispatch["mean_dispatch_ms"], 35 / 15)
        self.assertEqual(dispatch["dispatch_samples"], 15)
        self.assertEqual(dispatch["max_dispatch_ms"], 3)

    def test_dispatch_ranking_uses_sample_counts_rather_than_interval_frames(self):
        profile = {"intervals": [interval(10, (A, 8), (B, 1)), interval(90, (A, 2))]}
        for i, row in enumerate(profile["intervals"][0]["passes"]):
            row.update(samples=10 if i == 0 else 1, command_total_ms=10 if i == 0 else 5, max_command_ms=5)
        profile["intervals"][1]["passes"][0].update(samples=90, command_total_ms=90, max_command_ms=1)
        self.assertEqual([r["shader"] for r in tool.hotspots(profile, 1, 4, "frame")], [A])
        rows = tool.hotspots(profile, 1, 4, "dispatch")
        self.assertEqual([r["shader"] for r in rows], [B, A])
        self.assertEqual([r["mean_dispatch_ms"] for r in rows], [5, 1])
        with self.assertRaisesRegex(ValueError, "requires completed dispatch"):
            tool.hotspots({"intervals": [interval(1, (A, 2))]}, 1, 4, "dispatch")

    def test_unpaired_or_unrecognized_log_rows_are_rejected(self):
        for data in (b"unrelated log", b"{}broken JSON",
                     b"INFO victory_gpu::host::dispatch_times: dispatch time bad row",
                     b"INFO victory_gpu::host::dispatch_times: dispatch timestamps: completed recordings only; frames=1.0"):
            with self.subTest(data=data), self.assertRaises(ValueError):
                tool.read_profile(data)

    def test_rejects_bad_profile_measurements(self):
        for value in (-1, float("nan"), float("inf"), True, "2"):
            with self.subTest(value=value), self.assertRaises(ValueError):
                tool.hotspots({"intervals": [interval(1, (A, value))]}, 1, 4)
        for value in (0, -1, 1.5, True):
            with self.subTest(frames=value), self.assertRaises(ValueError):
                tool.hotspots({"intervals": [interval(value, (A, 2))]}, 1, 4)
        with self.assertRaises(ValueError):
            tool.hotspots({"intervals": [interval(1, (A, 2), (A.upper(), 3))]}, 1, 4)

    def test_full_pipeline_validates_both_and_records_provenance_without_approval(self):
        before = self.source.read_bytes()
        row = self.run_tool()["results"][0]
        self.assertEqual(row["status"], "validated candidate")
        self.assertEqual([s["step"] for s in row["steps"]], list(tool.STEPS))
        self.assertEqual(row["source_sha256"], tool.digest(self.source))
        self.assertEqual(row["candidate_sha256"], tool.digest(Path(row["candidate"])))
        self.assertFalse(row["approved"])
        self.assertEqual(row["performance"], "not measured")
        self.assertEqual(row["correctness"], "not established")
        self.assertEqual(self.source.read_bytes(), before)
        self.assertFalse(json.loads((self.output / "report.json").read_text())["approved"])

    def test_each_tool_failure_stops_the_candidate(self):
        for step in tool.STEPS:
            with self.subTest(step=step):
                config = json.loads(json.dumps(self.config))
                config["commands"][step][2] = "fail"
                row = tool.optimize({"shader": A}, self.source, self.root / step, config, 10)
                self.assertEqual(row["status"], "failed")
                self.assertEqual(row["steps"][-1]["step"], step)
                self.assertEqual(row["steps"][-1]["exit"], 9)
                self.assertNotIn("candidate", row)
                self.assertFalse(row["approved"])

    def test_empty_tool_output_is_not_success(self):
        self.config["commands"]["optimize"][2] = "empty"
        row = self.run_tool()["results"][0]
        self.assertEqual(row["status"], "failed")
        self.assertIn("nonempty", row["error"])

    def test_timeout_is_recorded_and_not_approved(self):
        self.config["commands"]["optimize"][2] = "sleep"
        row = self.run_tool(timeout=0.2)["results"][0]
        self.assertEqual(row["status"], "failed")
        self.assertIn("timed out", row["error"])
        self.assertFalse(row["approved"])

    def test_source_change_invalidates_the_result(self):
        self.config["commands"]["optimize"][2] = "change"
        row = self.run_tool()["results"][0]
        self.assertEqual(row["status"], "failed")
        self.assertIn("input changed", row["error"])

    def test_missing_and_duplicate_inputs_are_not_chosen_arbitrarily(self):
        self.profile.write_text(json.dumps({"intervals": [interval(1, (A, 5), (B, 4))]}))
        nested = self.sources / "duplicate"
        nested.mkdir()
        (nested / self.source.name).write_bytes(b"different version")
        rows = self.run_tool()["results"]
        self.assertEqual([r["status"] for r in rows], ["ambiguous input", "missing input"])
        self.assertFalse((self.output / A).exists())

    def test_previous_candidates_and_near_matches_are_not_inputs(self):
        (self.sources / f"{A}.optimized.bc").write_bytes(b"old candidate")
        (self.sources / f"{A}0.bc").write_bytes(b"unrelated")
        self.assertEqual(tool.find_sources(self.sources), {A: [self.source]})

    def test_minimum_and_limit_keep_only_large_spans(self):
        profile = {"intervals": [interval(1, (A, 12), (B, 0.1), (C, 5))]}
        self.assertEqual([r["shader"] for r in tool.hotspots(profile, 1, 1)], [A])
        for options in ({"minimum": float("nan")}, {"minimum": 0}, {"limit": 0}, {"timeout": -1}):
            with self.subTest(options=options), self.assertRaises(ValueError):
                self.run_tool(**options)

    def test_no_selected_shaders_still_produces_a_report(self):
        self.assertEqual(self.run_tool(minimum=20)["results"], [])
        self.assertTrue((self.output / "report.json").is_file())

    def test_never_overwrites_an_output_or_writes_inside_repo_or_inputs(self):
        self.output.mkdir()
        with self.assertRaises(FileExistsError):
            self.run_tool()
        for output in (tool.REPO / "derived-shaders", self.sources / "derived", self.root):
            with self.subTest(output=output), self.assertRaises(ValueError):
                tool.run(self.profile, self.sources, output, self.config)

    def test_shell_command_strings_are_rejected(self):
        self.config["commands"]["validate"] = "validator {candidate}"
        with self.assertRaises(ValueError):
            self.run_tool()


if __name__ == "__main__":
    unittest.main()
