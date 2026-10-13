from __future__ import annotations

import hashlib
import io
import shutil
import sys
import tarfile
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent / "pypi"))

import validate_packages as validator  # noqa: E402

REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"


def tar_with(files: dict[str, bytes]) -> tarfile.TarFile:
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w") as archive:
        for name, data in files.items():
            member = tarfile.TarInfo(name)
            member.size = len(data)
            archive.addfile(member, io.BytesIO(data))
    buffer.seek(0)
    return tarfile.open(fileobj=buffer, mode="r")


class SdistVendorTests(unittest.TestCase):
    def test_vendor_files_cover_every_pinned_tree_without_dotfiles(self) -> None:
        files = validator.sdist_vendor_files()
        trees = {name.split("/")[1] for name in files}
        self.assertEqual(
            trees, {Path(path).name for path in validator.vendored_packages().values()}
        )
        self.assertIn("vendor/gemm-0.18.2/Cargo.toml", files)
        self.assertIn("vendor/gemm-0.18.2/.cargo_vcs_info.json", files)
        self.assertFalse(any("/.github/" in name or name.endswith("/.gitignore") for name in files))

    def test_archive_vendor_members_must_match_pinned_digests_exactly(self) -> None:
        good = {"vendor/a-1.0.0/Cargo.toml": b"[package]\n", "vendor/a-1.0.0/src/lib.rs": b""}
        expected = {name: hashlib.sha256(data).hexdigest() for name, data in good.items()}
        root = "pkg-0.1.0"
        cases = {
            "valid": good,
            "tampered": {**good, "vendor/a-1.0.0/src/lib.rs": b"paste!{}"},
            "missing": {"vendor/a-1.0.0/Cargo.toml": b"[package]\n"},
            "extra": {**good, "vendor/a-1.0.0/build.rs": b""},
        }
        with patch.object(validator, "sdist_vendor_files", return_value=expected):
            for label, files in cases.items():
                archive = tar_with({f"{root}/{name}": data for name, data in files.items()})
                with self.subTest(label), archive:
                    check = lambda: validator.validate_sdist_vendor(
                        archive, archive.getmembers(), root, Path("pkg.tar.gz")
                    )
                    if label == "valid":
                        check()
                    else:
                        self.assertRaises(validator.ValidationError, check)


class SdistGraphTests(unittest.TestCase):
    source = Path(tempfile.gettempdir()) / "sdist-graph-test"
    valid = [("gemm", "0.18.2", None), ("pastey", "0.2.3", REGISTRY), ("metal", "0.29.0", None)]

    def test_patched_graph_reports_vendored_paths_and_absent_paste(self) -> None:
        report = validator.check_sdist_graph(
            validator.synthetic_graph(self.source, self.valid), self.source, "fixture"
        )
        self.assertIn("gemm 0.18.2 -> path vendor/gemm-0.18.2", report)
        self.assertIn(f"pastey 0.2.3 -> {REGISTRY}", report)
        self.assertEqual(report[-1], "paste absent")

    def test_unpatched_graphs_are_rejected(self) -> None:
        outside = validator.synthetic_graph(self.source, self.valid)
        outside["packages"][0]["manifest_path"] = str(
            validator.ROOT / "vendor/gemm-0.18.2/Cargo.toml"
        )
        cases = {
            "paste": validator.synthetic_graph(
                self.source, [*self.valid, ("paste", "1.0.15", REGISTRY)]
            ),
            "registry gemm": validator.synthetic_graph(
                self.source, [("gemm", "0.18.2", REGISTRY), *self.valid[1:]]
            ),
            "unvendored version": validator.synthetic_graph(
                self.source, [*self.valid, ("tokenizers", "0.21.0", REGISTRY)]
            ),
            "repository vendor tree": outside,
            "vacuous": validator.synthetic_graph(self.source, [self.valid[1]]),
        }
        for label, metadata in cases.items():
            with self.subTest(label):
                with self.assertRaises(validator.ValidationError):
                    validator.check_sdist_graph(metadata, self.source, "fixture")

    def test_gate_negative_controls_pass(self) -> None:
        validator.sdist_graph_negative_test()

    @unittest.skipUnless(shutil.which("cargo"), "cargo unavailable")
    def test_extracted_sdist_without_lock_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary)
            (source / "src").mkdir()
            (source / "src/lib.rs").write_text("", encoding="utf-8")
            (source / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n',
                encoding="utf-8",
            )
            (source / "pyproject.toml").write_text(
                '[tool.maturin]\nmanifest-path = "Cargo.toml"\n', encoding="utf-8"
            )
            with self.assertRaisesRegex(validator.ValidationError, "Cargo.lock"):
                validator.verify_sdist_graph(source, "fixture")


class SdistStagingTests(unittest.TestCase):
    def test_patch_targets_must_cover_every_vendored_tree(self) -> None:
        vendored = validator.vendored_packages()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            manifest = root / "Cargo.toml"

            def write(prefix: str, entries) -> None:
                lines = ["[patch.crates-io]"] + [
                    f'p{index} = {{ package = "{name}", path = "{prefix}{path}" }}'
                    for index, ((name, _), path) in enumerate(entries)
                ]
                manifest.write_text("\n".join(lines) + "\n", encoding="utf-8")

            write("", vendored.items())
            validator.require_patch_targets(manifest, root)
            for label, prefix, entries in (
                ("escaping", "../", vendored.items()),
                ("incomplete", "", list(vendored.items())[1:]),
            ):
                write(prefix, entries)
                with self.subTest(label), self.assertRaises(validator.ValidationError):
                    validator.require_patch_targets(manifest, root)

    def test_staging_inside_repository_is_rejected(self) -> None:
        destination = validator.ROOT / "packaging/never-staged"
        with self.assertRaises(validator.ValidationError):
            validator.stage_sdist_source("sema-lang-native", destination)
        self.assertFalse(destination.exists())

    def test_native_stage_matches_flattened_sdist_layout(self) -> None:
        repository_manifest = (validator.ROOT / "crates/sema-py/Cargo.toml").read_bytes()
        with tempfile.TemporaryDirectory() as temporary:
            destination = Path(temporary) / "stage"
            project = validator.stage_sdist_source("sema-lang-native", destination)
            self.assertEqual(project, destination.resolve() / "crates")
            maturin = validator.project_metadata(project)["tool"]["maturin"]
            self.assertEqual(maturin["manifest-path"], "sema-py/Cargo.toml")
            self.assertEqual(maturin["include"], [validator.SDIST_VENDOR_INCLUDE])
            self.assertFalse((project / "sema-py/pyproject.toml").exists())
            with (project / "sema-py/Cargo.toml").open("rb") as stream:
                patches = tomllib.load(stream)["patch"]["crates-io"]
            self.assertTrue(all(spec["path"].startswith("../vendor/") for spec in patches.values()))
            for vendor_root in (project, destination):
                self.assertTrue((vendor_root / "vendor/metal-0.29.0/Cargo.toml").is_file())
        self.assertEqual(
            (validator.ROOT / "crates/sema-py/Cargo.toml").read_bytes(), repository_manifest
        )


if __name__ == "__main__":
    unittest.main()
