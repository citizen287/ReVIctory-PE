"""Runtime preparation uses independent files and never modifies Steam."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[2] / "scripts/prepare-proton-wineserver-linux.py"
spec = importlib.util.spec_from_file_location("prepare_proton", SCRIPT)
runtime = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runtime)


class PreparationTests(unittest.TestCase):
    def fixture(self, root):
        proton = root / "Steam Proton"
        (proton / "files/bin").mkdir(parents=True)
        (proton / "proton").write_text("synthetic launcher")
        original = proton / "files/bin/wineserver"
        original.write_text("synthetic original server")
        (proton / "files/bin/server-link").symlink_to("wineserver")
        server = root / "custom-server"
        server.write_text("synthetic rebuilt server")
        return proton, original, server

    def test_copy_is_independent_and_preserves_relative_links(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            proton, original, server = self.fixture(root)
            output = root / "Isolated Proton"
            identity = runtime.prepare(proton, server, output)
            copied = output / "files/bin/wineserver"
            self.assertEqual(copied.read_bytes(), server.read_bytes())
            self.assertNotEqual(copied.stat().st_ino, original.stat().st_ino)
            self.assertEqual((output / "files/bin/server-link").readlink(), Path("wineserver"))
            copied.write_text("a later private runtime fixup")
            self.assertEqual(original.read_text(), "synthetic original server")
            self.assertFalse(identity["client_startup_verified"])
            self.assertEqual(json.loads((output / "victory-server-identity.json").read_text()), identity)

    def test_original_server_symlink_is_replaced_only_in_copy(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            proton, original, server = self.fixture(root)
            original.rename(original.with_name("original-server"))
            original.symlink_to("original-server")
            output = root / "copy"
            runtime.prepare(proton, server, output)
            self.assertTrue(original.is_symlink())
            self.assertFalse((output / "files/bin/wineserver").is_symlink())
            self.assertEqual(original.read_text(), "synthetic original server")

    def test_rejects_existing_nested_and_repository_outputs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            proton, _, server = self.fixture(root)
            repo = root / "source"
            repo.mkdir()
            (repo / ".victory-root").touch()
            for output in (proton, proton / "nested", repo / "target", root):
                with self.subTest(output=output), self.assertRaises(ValueError):
                    runtime.prepare(proton, server, output)
            self.assertFalse((proton / "nested").exists())
            self.assertFalse((repo / "target").exists())

    def test_invalid_inputs_create_no_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            proton, _, server = self.fixture(root)
            output = root / "copy"
            with self.assertRaises(ValueError):
                runtime.prepare(proton, server.with_name("missing"), output)
            self.assertFalse(output.exists())
