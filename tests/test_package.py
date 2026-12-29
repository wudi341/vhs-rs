"""Exercise release checks with both real Linux binaries, including swapped builds."""
import os
from pathlib import Path
import tomllib
import unittest

from scripts.package import ROOT, check_linux_program


class ReleaseBuilds(unittest.TestCase):
    @unittest.skipUnless(os.environ.get("VHS_BIN_DIR"), "set VHS_BIN_DIR to the two Linux builds")
    def test_linux_variants_are_not_interchangeable(self):
        folder = Path(os.environ["VHS_BIN_DIR"]).resolve(strict=True)
        version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
        for name, ssh in (("vhs", True), ("vhs-local", False)):
            with self.subTest(binary=name):
                check_linux_program(folder / name, version, ssh=ssh)
                with self.assertRaisesRegex(SystemExit, "Expected SSH"):
                    check_linux_program(folder / name, version, ssh=not ssh)
