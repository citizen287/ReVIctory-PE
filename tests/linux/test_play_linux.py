"""The launcher can be checked without Proton, a GPU or title files."""
import argparse
from contextlib import redirect_stderr, redirect_stdout
import io
import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch


SCRIPT = Path(__file__).resolve().parents[2] / "scripts/play-linux.py"
spec = importlib.util.spec_from_file_location("play_linux", SCRIPT)
launcher = importlib.util.module_from_spec(spec)
spec.loader.exec_module(launcher)


class LaunchPlanTests(unittest.TestCase):
    def test_memory_budget_includes_parent_groups_and_soft_throttle_limit(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "cgroups"
            leaf = root / "user/game"
            leaf.mkdir(parents=True)
            proc = Path(tmp) / "cgroup"
            proc.write_text("0::/user/game\n")
            (leaf / "memory.max").write_text(str(17 * 1024**3))
            (leaf / "memory.high").write_text(str(16896 * 1024**2))
            (root / "user/memory.max").write_text("max\n")
            (root / "memory.max").write_text(str(32 * 1024**3))
            self.assertEqual(launcher.cgroup_memory_limit(proc, root), 16896 * 1024**2)
            (root / "user/memory.max").write_text(str(16 * 1024**3))
            self.assertEqual(launcher.cgroup_memory_limit(proc, root), 16 * 1024**3)
            for file in root.rglob("memory.*"):
                file.write_text("max\n")
            self.assertIsNone(launcher.cgroup_memory_limit(proc, root))
            (leaf / "memory.high").write_text("invalid")
            (leaf / "memory.max").write_text(str(2**64))
            self.assertIsNone(launcher.cgroup_memory_limit(proc, root))
            proc.write_text("0::/../../outside\n")
            self.assertIsNone(launcher.cgroup_memory_limit(proc, root))
            proc.unlink()
            self.assertIsNone(launcher.cgroup_memory_limit(proc, root))

    def test_launch_budget_is_passed_without_overriding_explicit_pool_settings(self):
        groups = [(Path("/sys/fs/cgroup/user/game"), 16896 * 1024**2)]
        with tempfile.TemporaryDirectory() as tmp, patch.object(launcher, "cgroup_memory_groups", return_value=groups):
            _, env, _ = launcher.launch_plan(self.options(tmp), {}, Path("proton"), Path("Steam"))
            self.assertEqual(env["VICTORY_HOST_RAM_MB"], "16896")
            self.assertEqual(env["VICTORY_HOST_MEMORY_GROUPS"], '"Z:\\sys\\fs\\cgroup\\user\\game"')
            args = self.options(tmp, settings=["VICTORY_HOST_RAM_MB=12000"])
            command, env, _ = launcher.launch_plan(args, {"VICTORY_HOST_RAM_MB": "14000"}, Path("proton"), Path("Steam"))
            self.assertEqual(env["VICTORY_HOST_RAM_MB"], "14000")
            self.assertEqual(command[-2:], ["--set", "VICTORY_HOST_RAM_MB=12000"])

    def options(self, state, **overrides):
        values = dict(state_dir=state, victory="/Layer with spaces/victory.exe",
                      game="/Player’s files/game.exe", check=False,
                      ray_tracing="off", preload=False, settings=[], dxc=None)
        return argparse.Namespace(**(values | overrides))

    def test_paths_are_single_arguments_and_no_settings_are_lost(self):
        with tempfile.TemporaryDirectory() as tmp:
            args = self.options(Path(tmp) / "runtime", settings=["VICTORY_X=a b's"])
            command, env, state = launcher.launch_plan(args, {}, Path("/Proton/proton"), Path("/Steam"))
            self.assertEqual(command[3:6], ["play", "Z:\\Player’s files\\game.exe", "--low-spec"])
            self.assertEqual(command[-4:], ["--ray-tracing", "off", "--set", "VICTORY_X=a b's"])
            self.assertEqual(env["VICTORY_DATA_DIR"], launcher.windows_path(state / "saves"))
            self.assertNotEqual(env["VICTORY_DATA_DIR"], env["VICTORY_CACHE_DIR"])
            self.assertFalse(state.exists(), "planning must not create a prefix or cache")

    def test_workarounds_are_merged_and_other_games_prefix_is_not_used(self):
        with tempfile.TemporaryDirectory() as tmp:
            inherited = {"VKD3D_CONFIG": "breadcrumbs,no_descriptor_heap", "WINEPREFIX": "/other-game", "VKD3D_FRAME_RATE": "0",
                         "VKD3D_DISABLE_EXTENSIONS": "other_extension", "WINEDEBUG": "+seh"}
            _, env, _ = launcher.launch_plan(self.options(tmp), inherited, Path("proton"), Path("Steam"))
            self.assertEqual(env["VKD3D_CONFIG"], inherited["VKD3D_CONFIG"])
            self.assertEqual(env["VKD3D_DISABLE_EXTENSIONS"], "other_extension,VK_NV_raw_access_chains")
            self.assertEqual(env["WINEDEBUG"], "+seh")
            self.assertEqual(env["VKD3D_FRAME_RATE"], "30")
            self.assertNotIn("WINEPREFIX", env)
            self.assertEqual(inherited["WINEPREFIX"], "/other-game")

    def test_capability_check_does_not_load_the_title(self):
        with tempfile.TemporaryDirectory() as tmp:
            command, _, _ = launcher.launch_plan(self.options(tmp, check=True), {}, Path("proton"), Path("Steam"))
            self.assertEqual(command[-3:-1], ["shader-model", "--output"])
            self.assertNotIn("play", command)

    def test_runtime_state_cannot_land_in_source_even_through_a_symlink(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "source"
            source.mkdir()
            (source / ".victory-root").touch()
            alias = Path(tmp) / "alias"
            alias.symlink_to(source, target_is_directory=True)
            with self.assertRaisesRegex(ValueError, "outside the source tree"):
                launcher.outside_source(alias / "cache")

    def test_invalid_set_is_rejected_before_any_launch(self):
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaisesRegex(ValueError, "expected --set"):
                launcher.launch_plan(self.options(tmp, settings=["WRONG=1"]), {}, Path("proton"), Path("Steam"))

    def test_local_compiler_and_validator_are_passed_as_windows_paths(self):
        with tempfile.TemporaryDirectory() as tmp:
            compiler = Path(tmp) / "SDK bin/dxcompiler.dll"
            compiler.parent.mkdir()
            compiler.touch()
            compiler.with_name("dxil.dll").touch()
            _, env, _ = launcher.launch_plan(self.options(tmp, dxc=compiler), {}, Path("proton"), Path("Steam"))
            self.assertEqual(env["VICTORY_DXC"], launcher.windows_path(compiler))
            self.assertEqual(env["VICTORY_DXIL"], launcher.windows_path(compiler.with_name("dxil.dll")))

    def test_restart_wait_uses_only_the_selected_protons_own_prefix(self):
        with tempfile.TemporaryDirectory() as tmp:
            proton = Path(tmp) / "Proton/proton"
            server = proton.parent / "files/bin/wineserver"
            server.parent.mkdir(parents=True)
            server.touch()
            state = Path(tmp) / "runtime"
            env = {"WINEPREFIX": "/other-game", "PATH": "/usr/bin"}
            with patch.object(launcher.subprocess, "call", return_value=0) as run:
                launcher.wait_for_prefix(proton, state, env)
            run.assert_called_once_with([str(server), "-w"], env={"WINEPREFIX": str(state / "compatdata/pfx"), "PATH": "/usr/bin"})
            self.assertEqual(env["WINEPREFIX"], "/other-game")

    def test_capability_check_cannot_reuse_a_stale_success(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            exe, proton, state = root / "victory.exe", root / "proton", root / "runtime"
            exe.touch()
            proton.touch()
            state.mkdir()
            report = state / "shader-model.txt"
            report.write_text("card old GPU\n6.8\n")
            with patch.object(launcher, "steam_roots", return_value=[root]), \
                 patch.object(launcher, "find_dxc", return_value=None), \
                 patch.object(launcher.subprocess, "call", return_value=0), \
                 redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
                code = launcher.main(["--check", "--victory", str(exe), "--proton", str(proton), "--state-dir", str(state)])
            self.assertEqual(code, 2, "a process that wrote no new answer must not pass")
            self.assertFalse(report.exists())

    def test_a_second_launcher_cannot_enter_a_busy_prefix(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            exe, proton, state = root / "victory.exe", root / "proton", root / "runtime"
            exe.touch()
            proton.touch()
            state.mkdir()
            with (state / "launcher.lock").open("a") as lock:
                launcher.fcntl.flock(lock, launcher.fcntl.LOCK_EX | launcher.fcntl.LOCK_NB)
                with patch.object(launcher, "steam_roots", return_value=[root]), \
                     patch.object(launcher, "find_dxc", return_value=None), \
                     patch.object(launcher.subprocess, "call") as run, \
                     redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
                    code = launcher.main(["--check", "--victory", str(exe), "--proton", str(proton), "--state-dir", str(state)])
                self.assertEqual(code, 2)
                run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
