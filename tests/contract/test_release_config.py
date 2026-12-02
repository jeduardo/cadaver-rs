import json
from pathlib import Path
import unittest


ROOT = Path(__file__).resolve().parents[2]


class ReleaseConfigTests(unittest.TestCase):
    def test_manifest_config_starts_with_rust_version(self):
        config_path = ROOT / ".release-please-config.json"
        manifest_path = ROOT / ".release-please-manifest.json"
        self.assertTrue(config_path.is_file(), config_path)
        self.assertTrue(manifest_path.is_file(), manifest_path)

        config = json.loads(config_path.read_text())
        manifest = json.loads(manifest_path.read_text())
        self.assertEqual(set(config["packages"]), {"."})
        self.assertEqual(config["packages"]["."]["release-type"], "rust")
        self.assertIs(config["draft"], True)
        self.assertEqual(
            config["bootstrap-sha"],
            "21011284900259dc519862d48d16e8440cba7453",
        )
        self.assertEqual(manifest, {".": "0.1.0"})


if __name__ == "__main__":
    unittest.main()
