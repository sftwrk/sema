#!/usr/bin/env python3
"""Regression coverage for local third-party identity and manifest-only migration."""
import json
import tempfile
import unittest
from pathlib import Path

import validate_rust_vendor as vendor
from release_sbom import package_component


class RustVendorTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.folder = self.root / "vendor/example-1.0.0"
        self.folder.mkdir(parents=True)
        (self.root / "security").mkdir()
        self.original = (
            '[package]\nname = "example"\nversion = "1.0.0"\nlicense = "MIT"\n'
            '[dependencies.paste]\nversion = "1.0"\n'
        )
        self.modified = self.original.replace(
            'version = "1.0"',
            '# SEMA: replace unmaintained paste with pastey; upstream source code unchanged.\n'
            'version = "=0.2.3"\npackage = "pastey"'
        )
        (self.folder / "Cargo.toml").write_text(self.modified)
        (self.folder / "LICENSE").write_text("Test-only license fixture\n")
        (self.root / "Cargo.toml").write_text('[workspace]\nmembers = []\n')
        files = {p.name: vendor.digest(p.read_bytes()) for p in self.folder.iterdir()}
        self.record = {
            "name": "example", "version": "1.0.0", "path": "vendor/example-1.0.0",
            "license": "MIT", "license_files": ["LICENSE"],
            "archive_url": "https://static.crates.io/crates/example/example-1.0.0.crate",
            "archive_sha256": "a" * 64, "upstream_manifest": self.original,
            "upstream_files": {**files, "Cargo.toml": vendor.digest(self.original.encode())},
            "files": files, "tree_sha256": vendor.tree_digest(files),
        }
        self.save()
        vendor.load_vendor(self.root)

    def save(self):
        (self.root / "security/rust-vendor.json").write_text(
            json.dumps({"schema": 1, "packages": [self.record]})
        )

    def test_exact_migration_preserves_third_party_attribution(self):
        records = vendor.load_vendor(self.root)
        metadata = {"packages": [{
            "name": "example", "version": "1.0.0", "source": None,
            "license": "MIT", "manifest_path": str(self.folder / "Cargo.toml"),
        }]}
        self.assertEqual(vendor.attribution_rows(self.root, metadata, records),
                         [("example", "1.0.0", "MIT")])
        component = package_component({"name": "example", "version": "1.0.0"}, records)
        self.assertEqual(component["licenseDeclared"], "MIT")
        self.assertIn(self.record["archive_sha256"], component["sourceInfo"])
        self.assertIn(self.record["tree_sha256"], component["sourceInfo"])
        self.assertEqual(component["downloadLocation"], "NOASSERTION")
        self.assertNotIn("checksums", component)

    def test_unknown_local_package_is_not_first_party(self):
        records = vendor.load_vendor(self.root)
        metadata = {"packages": [{
            "name": "unknown", "version": "1", "source": None,
            "manifest_path": str(self.root / "unknown/Cargo.toml"),
        }]}
        with self.assertRaises(ValueError):
            vendor.attribution_rows(self.root, metadata, records)

    def test_unmaintained_registry_package_is_rejected(self):
        metadata = {"packages": [{"name": "paste", "version": "1.0.15",
                                   "source": "registry+https://github.com/rust-lang/crates.io-index"}]}
        with self.assertRaises(ValueError):
            vendor.attribution_rows(self.root, metadata, vendor.load_vendor(self.root))

    def test_changed_file_is_rejected(self):
        (self.folder / "LICENSE").write_text("changed")
        with self.assertRaises(ValueError):
            vendor.load_vendor(self.root)

    def test_removed_license_is_rejected(self):
        (self.folder / "LICENSE").unlink()
        with self.assertRaises(ValueError):
            vendor.load_vendor(self.root)

    def test_symlink_is_rejected(self):
        (self.folder / "escape").symlink_to(self.root / "Cargo.toml")
        with self.assertRaises(ValueError):
            vendor.load_vendor(self.root)

    def test_unlisted_vendor_directory_is_rejected(self):
        (self.root / "vendor/unreviewed").mkdir()
        with self.assertRaises(ValueError):
            vendor.load_vendor(self.root)

    def test_refreshed_tree_hash_cannot_hide_source_change(self):
        (self.folder / "LICENSE").write_text("changed")
        self.record["files"]["LICENSE"] = vendor.digest(b"changed")
        self.record["tree_sha256"] = vendor.tree_digest(self.record["files"])
        self.save()
        with self.assertRaises(ValueError):
            vendor.load_vendor(self.root)

    def test_refreshed_tree_hash_cannot_hide_extra_manifest_change(self):
        (self.folder / "Cargo.toml").write_text(self.modified + "# unrelated change\n")
        self.record["files"]["Cargo.toml"] = vendor.digest((self.folder / "Cargo.toml").read_bytes())
        self.record["tree_sha256"] = vendor.tree_digest(self.record["files"])
        self.save()
        with self.assertRaises(ValueError):
            vendor.load_vendor(self.root)

    def test_known_macro_cfg_does_not_allow_lint_suppression(self):
        folder = self.root / "vendor/metal-0.29.0"
        self.folder.rename(folder)
        self.folder = folder
        original = self.original.replace('name = "example"', 'name = "metal"').replace('version = "1.0.0"', 'version = "0.29.0"')
        modified = self.modified.replace('name = "example"', 'name = "metal"').replace('version = "1.0.0"', 'version = "0.29.0"')
        modified += (
            "\n# SEMA: declare the legacy cfg emitted by objc macros without enabling it.\n"
            "[lints.rust]\n"
            "unexpected_cfgs = { level = \"warn\", check-cfg = ['cfg(feature, values(\"cargo-clippy\"))'] }\n"
        )
        (folder / "Cargo.toml").write_text(modified)
        self.record.update(
            name="metal",
            version="0.29.0",
            path="vendor/metal-0.29.0",
            archive_url="https://static.crates.io/crates/metal/metal-0.29.0.crate",
            upstream_manifest=original,
        )
        self.record["upstream_files"]["Cargo.toml"] = vendor.digest(original.encode())
        self.record["files"]["Cargo.toml"] = vendor.digest(modified.encode())
        self.record["tree_sha256"] = vendor.tree_digest(self.record["files"])
        self.save()
        vendor.load_vendor(self.root)
        altered = modified.replace('level = "warn"', 'level = "allow"')
        (folder / "Cargo.toml").write_text(altered)
        self.record["files"]["Cargo.toml"] = vendor.digest(altered.encode())
        self.record["tree_sha256"] = vendor.tree_digest(self.record["files"])
        self.save()
        with self.assertRaises(ValueError):
            vendor.load_vendor(self.root)


if __name__ == "__main__":
    unittest.main()
