#!/usr/bin/env python3
"""The cargo-dist bootstrap verifies its archive under any runner path."""
import hashlib
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().with_name('install-cargo-dist.sh')


class Sha256CheckTests(unittest.TestCase):
    def check(self, expected, path):
        return subprocess.run(['bash', str(SCRIPT), '--check-sha256', expected, str(path)], capture_output=True, text=True, check=False)

    def test_digest_of_a_path_with_backslashes(self):
        # Windows runners pass RUNNER_TEMP as D:\a\_temp; GNU sha256sum escapes such a name
        # and prefixes its output line with a backslash.
        with tempfile.TemporaryDirectory() as directory:
            archive = Path(directory) / 'D:\\a\\_temp' / 'cargo-dist-x86_64-pc-windows-msvc.zip'
            archive.parent.mkdir()
            archive.write_bytes(b'cargo-dist')
            accepted = self.check(hashlib.sha256(b'cargo-dist').hexdigest(), archive)
            self.assertEqual(accepted.returncode, 0, accepted.stderr)
            refused = self.check('0' * 64, archive)
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn('SHA-256 mismatch', refused.stderr)


if __name__ == '__main__':
    unittest.main()
