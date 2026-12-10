from __future__ import annotations

import copy
import hashlib
import io
import json
import os
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import unittest
import warnings
import zipfile
from pathlib import Path
from unittest import mock

import scientific_machine_evidence as evidence
from scientific_machine_evidence import (
    EXTRACTION_SCHEMA,
    FINAL_SCHEMA,
    MAX_JSON_BYTES,
    OPERATION_ID,
    PLATFORMS,
    REQUIRED_PLATFORMS,
    EvidenceError,
    _binary_arguments,
    create_shard,
    extract_packaged_binary,
    merge_shards,
    verify_release,
)


SCRIPTS = Path(__file__).resolve().parent
TOOL = SCRIPTS / "scientific_machine_evidence.py"
FAKE_SEMA = """#!/usr/bin/env python3
import pathlib,sys
if sys.argv[1:] == ['--version']:
    print('sema 0.0.0-test')
    raise SystemExit(0)
source=(pathlib.Path(sys.argv[2])/'src'/'main.sema').read_text()
if 'echo.bounce' in source:
    kind='BridgeArgumentError'
    message='Python bridge does not understand modint values; convert explicitly to a tagged record or str'
    print('[sema] uncaught error — self-repair packet:\\n## Error\\n',file=sys.stderr)
    print(f'**{kind}** — {message} [main.sema:1:1]',file=sys.stderr)
    print(f'[sema] run failed: {kind}: {message} [main.sema:1:1]',file=sys.stderr)
    raise SystemExit(1)
if 'tensor([[' in source or 'tensor([' in source:
    kind='TypeError'
    message='modint value must be an exact integer'
    print('[sema] uncaught error — self-repair packet:\\n## Error\\n',file=sys.stderr)
    print(f'**{kind}** — {message} [main.sema:1:1]',file=sys.stderr)
    print(f'[sema] run failed: {kind}: {message} [main.sema:1:1]',file=sys.stderr)
    raise SystemExit(1)
sys.stdout.write('4\\n7\\n2\\n4\\n')
"""


def executor_fixture(spec) -> dict:
    """Synthetic identities for validator tests, never native qualification evidence."""
    return {
        "provenance": {"kind": "local", "id": "unit-test-only", "environment": "physical", "physical_architecture": "arm64" if spec.system == "darwin" else "x86_64", "basis": "Synthetic test fixture; not native execution evidence"},
        "host": {"system": spec.system, "release": "25.1.0" if spec.system == "darwin" else "fixture-release", "version": "fixture-version", "machine": spec.machines[0], "os_version": "fixture-os-version", "libc": "glibc" if spec.system == "linux" else ""},
        "tools": {name: {"path": f"/fixture/{name}", "binary_sha256": "a" * 64, "version_stdout": f"{name} 1.98.0 (fixture)\n" + (f"host: {spec.target_triple}\n" if name == "rustc" else ""), "version_stderr": ""} for name in ("rustc", "cargo")},
        "github": None,
    }


def executor_probe(_provenance, _rustc, _cargo, spec, _timeout):
    return executor_fixture(spec)


class ScientificMachineEvidenceTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.temporary = tempfile.TemporaryDirectory()
        cls.base = Path(cls.temporary.name)
        cls.root = cls.base / "repo"
        scripts = cls.root / "scripts"
        scripts.mkdir(parents=True)
        shutil.copyfile(TOOL, scripts / TOOL.name)
        (cls.root / "marker.txt").write_text("clean\n", encoding="utf-8")
        (cls.root / "Cargo.toml").write_text(
            '[workspace]\n[workspace.package]\nversion = "0.0.0-test"\n',
            encoding="utf-8",
        )
        cls._git("init", "-q")
        cls._git("config", "user.email", "evidence@example.invalid")
        cls._git("config", "user.name", "Evidence Test")
        cls._git("add", ".")
        cls._git("commit", "-qm", "fixture")
        cls.artifacts = cls.base / "artifacts"
        cls.artifacts.mkdir()
        cls.binaries = {}
        cls.archive_metadata = {}
        cls.shards = []
        for platform_name, spec in PLATFORMS.items():
            directory = cls.artifacts / platform_name
            directory.mkdir()
            binary = directory / spec.binary_name
            binary.write_text(FAKE_SEMA, encoding="utf-8")
            binary.chmod(0o755)
            cls.binaries[platform_name] = binary
            suffix = ".zip" if platform_name == "windows-x86_64" else ".tar.xz"
            archive_name = f"sema-cli-{spec.target_triple}{suffix}"
            member = spec.binary_name
            if suffix != ".zip":
                member = f"{archive_name.removesuffix(suffix)}/{spec.binary_name}"
            metadata = directory / "archive.json"
            metadata.write_text(
                json.dumps(
                    {
                        "schema": EXTRACTION_SCHEMA,
                        "target_triple": spec.target_triple,
                        "archive": {
                            "name": archive_name,
                            "sha256": "b" * 64,
                            "member": member,
                        },
                        "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
                    }
                ),
                encoding="utf-8",
            )
            cls.archive_metadata[platform_name] = metadata
            shard = directory / "shard.json"
            report = directory / "report.json"
            create_shard(
                root=cls.root,
                binary=binary,
                python=Path(sys.executable),
                platform_name=platform_name,
                executor_provenance=Path("fixture-only.json"),
                rustc=Path(sys.executable),
                cargo=Path(sys.executable),
                executor_probe=executor_probe,
                target_triple=spec.target_triple,
                output=shard,
                report_path=report,
                archive_metadata_path=metadata,
                host_probe=lambda spec=spec: (spec.system, spec.machines[0]),
                binary_probe=lambda _path, _spec: None,
                python_probe=cls._python_probe,
            )
            cls.shards.append(shard)

    @classmethod
    def tearDownClass(cls) -> None:
        cls.temporary.cleanup()

    @classmethod
    def _git(cls, *arguments: str) -> None:
        subprocess.run(
            ["git", *arguments],
            cwd=cls.root,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=True,
        )

    @staticmethod
    def _python_probe(_path: Path, spec, _timeout: float) -> dict[str, str]:
        return {
            "implementation": "cpython",
            "version": "3.12.12",
            "machine": spec.machines[0],
            "binary_sha256": "a" * 64,
        }

    def bundle(self) -> tuple[Path, list[Path]]:
        directory = Path(tempfile.mkdtemp(dir=self.base))
        shards = []
        for source in self.shards:
            target_dir = directory / source.parent.name
            target_dir.mkdir()
            shard = target_dir / source.name
            shutil.copyfile(source, shard)
            shutil.copyfile(source.parent / "report.json", target_dir / "report.json")
            shards.append(shard)
        return directory, shards

    def merge(
        self,
        shards: list[Path],
        output: Path,
        binaries: dict[str, Path] | None = None,
    ) -> dict:
        return merge_shards(
            root=self.root,
            shard_paths=shards,
            binaries=binaries or self.binaries,
            output=output,
            binary_probe=lambda _path, _spec: None,
        )

    @staticmethod
    def mutate(path: Path, field: str, value) -> None:
        document = json.loads(path.read_text(encoding="utf-8"))
        document[field] = value
        path.write_text(json.dumps(document), encoding="utf-8")

    @staticmethod
    def mutate_report(shard: Path, mutation) -> None:
        shard_document = json.loads(shard.read_text(encoding="utf-8"))
        report = shard.parent / shard_document["report"]
        report_document = json.loads(report.read_text(encoding="utf-8"))
        mutation(report_document)
        raw = (json.dumps(report_document, sort_keys=True, separators=(",", ":")) + "\n").encode()
        report.write_bytes(raw)
        shard_document["report_sha256"] = hashlib.sha256(raw).hexdigest()
        shard.write_text(json.dumps(shard_document), encoding="utf-8")

    def cargo_dist_bundle(
        self,
        *,
        platform_name: str = "linux-x86_64",
        archive_type: str = "zip",
        extra_entries: list[tuple[str, bytes, int]] | None = None,
        duplicate_cli: bool = False,
        checksum: str | None = None,
        binary_bytes: bytes | None = None,
    ) -> tuple[Path, Path, bytes]:
        directory = Path(tempfile.mkdtemp(dir=self.base))
        distrib = directory / "target" / "distrib"
        distrib.mkdir(parents=True)
        spec = PLATFORMS[platform_name]
        suffix = {"zip": ".zip", "tar.xz": ".tar.xz", "tar.gz": ".tar.gz"}[
            archive_type
        ]
        archive_name = f"sema-cli-{spec.target_triple}{suffix}"
        archive = distrib / archive_name
        binary = binary_bytes or b"packaged-sema-binary\n"
        if archive_type == "zip":
            with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as bundle:
                executable = zipfile.ZipInfo(spec.binary_name)
                executable.create_system = 3
                executable.external_attr = (stat.S_IFREG | 0o755) << 16
                executable.compress_type = zipfile.ZIP_DEFLATED
                bundle.writestr(executable, binary)
                with warnings.catch_warnings():
                    warnings.simplefilter("ignore", UserWarning)
                    for name, data, mode in extra_entries or []:
                        member = zipfile.ZipInfo(name)
                        member.create_system = 3
                        member.external_attr = mode << 16
                        member.compress_type = zipfile.ZIP_DEFLATED
                        bundle.writestr(member, data)
        else:
            root = archive_name.removesuffix(suffix)
            mode = {"tar.xz": "w:xz", "tar.gz": "w:gz"}[archive_type]
            with tarfile.open(archive, mode) as bundle:
                executable = tarfile.TarInfo(f"{root}/{spec.binary_name}")
                executable.mode = 0o755
                executable.size = len(binary)
                bundle.addfile(executable, io.BytesIO(binary))
                for name, data, member_type in extra_entries or []:
                    member = tarfile.TarInfo(name)
                    member.type = member_type
                    if member_type == tarfile.REGTYPE:
                        member.size = len(data)
                        bundle.addfile(member, io.BytesIO(data))
                    else:
                        member.linkname = f"{root}/{spec.binary_name}"
                        bundle.addfile(member)
        cli_artifact = {
            "name": archive_name,
            "kind": "executable-zip",
            "target_triples": [spec.target_triple],
            "assets": [
                {
                    "id": "sema-cli",
                    "name": "sema",
                    "path": spec.binary_name,
                    "kind": "executable",
                }
            ],
            "checksum": f"{archive_name}.sha256",
            "checksums": {
                "sha256": checksum or hashlib.sha256(archive.read_bytes()).hexdigest()
            },
        }
        artifacts = {
            f"sema-cli-{spec.target_triple}": cli_artifact,
            f"sema-lsp-{spec.target_triple}": {
                **copy.deepcopy(cli_artifact),
                "assets": [
                    {
                        "id": "sema-lsp",
                        "name": "sema-lsp",
                        "path": "sema-lsp.exe" if platform_name.startswith("windows") else "sema-lsp",
                        "kind": "executable",
                    }
                ],
            },
        }
        if duplicate_cli:
            artifacts["duplicate-sema-cli"] = copy.deepcopy(cli_artifact)
        manifest = directory / "dist-manifest.json"
        manifest.write_text(
            json.dumps(
                {
                    "dist_version": "0.32.0",
                    "artifacts": artifacts,
                    # cargo-dist 0.32.0 records no per-artifact path: upload_files
                    # names every built file, absolute under target/distrib.
                    "upload_files": [str(archive.resolve())],
                }
            ),
            encoding="utf-8",
        )
        return manifest, archive, binary

    def metadata_for_binary(self, binary: Path, platform_name: str) -> Path:
        metadata = binary.parent / f"{binary.name}.archive.json"
        document = copy.deepcopy(
            json.loads(self.archive_metadata[platform_name].read_text(encoding="utf-8"))
        )
        document["binary_sha256"] = hashlib.sha256(binary.read_bytes()).hexdigest()
        metadata.write_text(json.dumps(document), encoding="utf-8")
        return metadata

    def test_extracts_exact_cli_binary_from_cargo_dist_zip_and_tar_archives(self) -> None:
        cases = (
            ("windows-x86_64", "zip"),
            ("macos-arm64", "tar.xz"),
            ("linux-x86_64", "tar.gz"),
        )
        for platform_name, archive_type in cases:
            with self.subTest(platform=platform_name, archive=archive_type):
                manifest, _archive, binary = self.cargo_dist_bundle(
                    platform_name=platform_name,
                    archive_type=archive_type,
                )
                output = manifest.parent / PLATFORMS[platform_name].binary_name
                result = extract_packaged_binary(
                    manifest_path=manifest,
                    target_triple=PLATFORMS[platform_name].target_triple,
                    output=output,
                )
                self.assertEqual(result["target_triple"], PLATFORMS[platform_name].target_triple)
                self.assertEqual(result["binary_sha256"], hashlib.sha256(binary).hexdigest())
                self.assertEqual(output.read_bytes(), binary)
                self.assertTrue(os.access(output, os.X_OK))
                self.assertFalse(list(output.parent.glob(f".{output.name}.*")))

    def test_extract_cli_command_uses_manifest_target_and_atomic_output(self) -> None:
        manifest, _archive, binary = self.cargo_dist_bundle(
            platform_name="windows-x86_64"
        )
        output = manifest.parent / "sema.exe"
        metadata = manifest.parent / "archive.json"
        completed = subprocess.run(
            [
                sys.executable,
                str(TOOL),
                "extract",
                "--manifest",
                str(manifest),
                "--target-triple",
                PLATFORMS["windows-x86_64"].target_triple,
                "--out",
                str(output),
                "--metadata",
                str(metadata),
            ],
            cwd=SCRIPTS,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(completed.returncode, 0, completed.stderr)
        self.assertEqual(output.read_bytes(), binary)
        self.assertEqual(json.loads(metadata.read_text(encoding="utf-8"))["schema"], EXTRACTION_SCHEMA)

    def test_extract_allows_absolute_archive_only_inside_manifest_target_distrib(self) -> None:
        manifest, _archive, binary = self.cargo_dist_bundle()
        output = manifest.parent / "sema"
        extract_packaged_binary(
            manifest_path=manifest,
            target_triple=PLATFORMS["linux-x86_64"].target_triple,
            output=output,
        )
        self.assertEqual(output.read_bytes(), binary)

        # workflow_gate keeps the manifest beside the archives and names the directory.
        manifest, archive, binary = self.cargo_dist_bundle()
        beside = archive.parent / "x86_64-unknown-linux-gnu-dist-manifest.json"
        shutil.move(manifest, beside)
        output = manifest.parent / "beside" / "sema"
        output.parent.mkdir()
        extract_packaged_binary(
            manifest_path=beside,
            target_triple=PLATFORMS["linux-x86_64"].target_triple,
            output=output,
            distrib_dir=archive.parent,
        )
        self.assertEqual(output.read_bytes(), binary)

        manifest, archive, _binary = self.cargo_dist_bundle()
        document = json.loads(manifest.read_text(encoding="utf-8"))
        for uploads, error in (
            ([], "listed exactly once in upload_files"),
            ([str(archive.resolve())] * 2, "listed exactly once in upload_files"),
            ([f"target/distrib/{archive.name}"], "unsafe local path"),
        ):
            with self.subTest(uploads=uploads):
                manifest.write_text(json.dumps({**document, "upload_files": uploads}), encoding="utf-8")
                with self.assertRaisesRegex(EvidenceError, error):
                    extract_packaged_binary(
                        manifest_path=manifest,
                        target_triple=PLATFORMS["linux-x86_64"].target_triple,
                        output=manifest.parent / "rejected" / "sema",
                    )

        outside = manifest.parent / archive.name
        shutil.copyfile(archive, outside)
        document["upload_files"] = [str(outside.resolve())]
        manifest.write_text(json.dumps(document), encoding="utf-8")
        output = manifest.parent / "out" / "sema"
        output.parent.mkdir()
        output.write_text("stale", encoding="utf-8")
        with self.assertRaisesRegex(EvidenceError, "directly under target/distrib"):
            extract_packaged_binary(
                manifest_path=manifest,
                target_triple=PLATFORMS["linux-x86_64"].target_triple,
                output=output,
            )
        self.assertFalse(output.exists())

    def test_extract_parses_private_snapshot_after_source_archive_mutates(self) -> None:
        manifest, archive, binary = self.cargo_dist_bundle()
        output = manifest.parent / "sema"
        read_snapshot = evidence._zip_binary

        def mutate_source_then_read(snapshot, member_name, target) -> None:
            archive.write_bytes(b"mutated after verified snapshot")
            read_snapshot(snapshot, member_name, target)

        with mock.patch.object(
            evidence,
            "_zip_binary",
            side_effect=mutate_source_then_read,
        ):
            extract_packaged_binary(
                manifest_path=manifest,
                target_triple=PLATFORMS["linux-x86_64"].target_triple,
                output=output,
            )
        self.assertEqual(output.read_bytes(), binary)

    def test_extract_rejects_zip_traversal_links_devices_and_duplicates(self) -> None:
        unsafe_entries = (
            [("../escape", b"bad", stat.S_IFREG | 0o644)],
            [("link", b"sema", stat.S_IFLNK | 0o777)],
            [("device", b"", stat.S_IFCHR | 0o600)],
            [("sema", b"duplicate", stat.S_IFREG | 0o755)],
        )
        for entries in unsafe_entries:
            with self.subTest(entries=entries):
                manifest, _archive, _binary = self.cargo_dist_bundle(
                    extra_entries=entries
                )
                output = manifest.parent / "out" / "sema"
                output.parent.mkdir()
                output.write_text("stale", encoding="utf-8")
                with self.assertRaises(EvidenceError):
                    extract_packaged_binary(
                        manifest_path=manifest,
                        target_triple=PLATFORMS["linux-x86_64"].target_triple,
                        output=output,
                    )
                self.assertFalse(output.exists())

    def test_extract_rejects_tar_traversal_links_devices_and_duplicates(self) -> None:
        target = PLATFORMS["linux-x86_64"].target_triple
        root = f"sema-cli-{target}"
        unsafe_entries = (
            [("../escape", b"bad", tarfile.REGTYPE)],
            [(f"{root}/link", b"", tarfile.SYMTYPE)],
            [(f"{root}/hardlink", b"", tarfile.LNKTYPE)],
            [(f"{root}/device", b"", tarfile.CHRTYPE)],
            [(f"{root}/sema", b"duplicate", tarfile.REGTYPE)],
        )
        for entries in unsafe_entries:
            with self.subTest(entries=entries):
                manifest, _archive, _binary = self.cargo_dist_bundle(
                    archive_type="tar.xz",
                    extra_entries=entries,
                )
                output = manifest.parent / "out" / "sema"
                output.parent.mkdir()
                output.write_text("stale", encoding="utf-8")
                with self.assertRaises(EvidenceError):
                    extract_packaged_binary(
                        manifest_path=manifest,
                        target_triple=target,
                        output=output,
                    )
                self.assertFalse(output.exists())

    def test_extract_rejects_forged_checksum_ambiguous_selection_and_size_bomb(self) -> None:
        cases = (
            {"checksum": "0" * 64},
            {"duplicate_cli": True},
        )
        for arguments in cases:
            with self.subTest(arguments=arguments):
                manifest, _archive, _binary = self.cargo_dist_bundle(**arguments)
                output = manifest.parent / "out" / "sema"
                output.parent.mkdir()
                output.write_text("stale", encoding="utf-8")
                with self.assertRaises(EvidenceError):
                    extract_packaged_binary(
                        manifest_path=manifest,
                        target_triple=PLATFORMS["linux-x86_64"].target_triple,
                        output=output,
                    )
                self.assertFalse(output.exists())

        manifest, _archive, _binary = self.cargo_dist_bundle()
        output = manifest.parent / "sema"
        with mock.patch.object(evidence, "MAX_ARCHIVE_UNCOMPRESSED_BYTES", 1):
            with self.assertRaisesRegex(EvidenceError, "uncompressed size"):
                extract_packaged_binary(
                    manifest_path=manifest,
                    target_triple=PLATFORMS["linux-x86_64"].target_triple,
                    output=output,
                )
        self.assertFalse(output.exists())

        manifest, _archive, _binary = self.cargo_dist_bundle(
            extra_entries=[("bomb", b"0" * 100_000, stat.S_IFREG | 0o644)]
        )
        output = manifest.parent / "sema"
        with self.assertRaisesRegex(EvidenceError, "expansion ratio"):
            extract_packaged_binary(
                manifest_path=manifest,
                target_triple=PLATFORMS["linux-x86_64"].target_triple,
                output=output,
            )
        self.assertFalse(output.exists())

    def test_verify_release_replays_recorded_archives_and_binary_digests(self) -> None:
        directory = Path(tempfile.mkdtemp(dir=self.base))
        artifacts = directory / "artifacts"
        artifacts.mkdir()
        binaries = {}
        shards = []
        archive_types = {
            "macos-arm64": "tar.xz",
            "linux-x86_64": "tar.gz",
            "windows-x86_64": "zip",
        }
        for platform_name, archive_type in archive_types.items():
            spec = PLATFORMS[platform_name]
            manifest, archive, _binary = self.cargo_dist_bundle(
                platform_name=platform_name,
                archive_type=archive_type,
                binary_bytes=self.binaries[platform_name].read_bytes(),
            )
            shutil.copyfile(archive, artifacts / archive.name)
            extracted = manifest.parent / spec.binary_name
            metadata_path = manifest.parent / "archive.json"
            metadata = extract_packaged_binary(
                manifest_path=manifest,
                target_triple=spec.target_triple,
                output=extracted,
                metadata_path=metadata_path,
            )
            self.assertEqual(metadata["archive"]["name"], archive.name)
            shard = manifest.parent / "shard.json"
            create_shard(
                root=self.root,
                binary=extracted,
                python=Path(sys.executable),
                platform_name=platform_name,
                executor_provenance=Path("fixture-only.json"),
                rustc=Path(sys.executable),
                cargo=Path(sys.executable),
                executor_probe=executor_probe,
                target_triple=spec.target_triple,
                output=shard,
                report_path=manifest.parent / "report.json",
                archive_metadata_path=metadata_path,
                host_probe=lambda spec=spec: (spec.system, spec.machines[0]),
                binary_probe=lambda _path, _spec: None,
                python_probe=self._python_probe,
            )
            binaries[platform_name] = extracted
            shards.append(shard)
        evidence_path = directory / "final.json"
        final = merge_shards(
            root=self.root,
            shard_paths=shards,
            binaries=binaries,
            output=evidence_path,
            binary_probe=lambda _path, _spec: None,
        )
        verified = verify_release(
            root=self.root,
            evidence_path=evidence_path,
            artifacts_directory=artifacts,
            binary_probe=lambda _path, _spec: None,
        )
        self.assertEqual(verified["schema"], FINAL_SCHEMA)
        stale = copy.deepcopy(final)
        stale["source_sha256"] = "0" * 64
        evidence_path.write_text(json.dumps(stale), encoding="utf-8")
        with self.assertRaisesRegex(EvidenceError, "stale for checked-out source_sha256"):
            verify_release(
                root=self.root,
                evidence_path=evidence_path,
                artifacts_directory=artifacts,
                binary_probe=lambda _path, _spec: None,
            )
        evidence_path.write_text(json.dumps(final), encoding="utf-8")
        (artifacts / final["platforms"][0]["archive"]["name"]).write_bytes(b"tampered")
        with self.assertRaisesRegex(EvidenceError, "SHA-256 mismatch"):
            verify_release(
                root=self.root,
                evidence_path=evidence_path,
                artifacts_directory=artifacts,
                binary_probe=lambda _path, _spec: None,
            )

    def test_extract_rejects_manifest_path_escape_symlink_archive_and_wrong_binary(self) -> None:
        manifest, archive, _binary = self.cargo_dist_bundle()
        document = json.loads(manifest.read_text(encoding="utf-8"))
        cli = document["artifacts"][f"sema-cli-{PLATFORMS['linux-x86_64'].target_triple}"]
        cases = (
            ("upload", f"{archive.parent}/../{archive.name}"),
            ("dist_version", "0.31.0"),
            ("binary", "not-sema"),
        )
        for field, value in cases:
            with self.subTest(field=field):
                candidate = copy.deepcopy(document)
                artifact = candidate["artifacts"][
                    f"sema-cli-{PLATFORMS['linux-x86_64'].target_triple}"
                ]
                if field == "upload":
                    candidate["upload_files"] = [value]
                elif field == "dist_version":
                    candidate["dist_version"] = value
                else:
                    artifact["assets"][0]["name"] = value
                manifest.write_text(json.dumps(candidate), encoding="utf-8")
                output = manifest.parent / "out" / "sema"
                output.parent.mkdir(exist_ok=True)
                output.write_text("stale", encoding="utf-8")
                with self.assertRaises(EvidenceError):
                    extract_packaged_binary(
                        manifest_path=manifest,
                        target_triple=PLATFORMS["linux-x86_64"].target_triple,
                        output=output,
                    )
                self.assertFalse(output.exists())

        manifest.write_text(json.dumps(document), encoding="utf-8")
        linked = manifest.parent / "target" / "distrib" / "linked.zip"
        os.symlink(archive, linked)
        cli["name"] = linked.name
        document["upload_files"] = [str(linked)]
        manifest.write_text(json.dumps(document), encoding="utf-8")
        output = manifest.parent / "out" / "sema"
        output.write_text("stale", encoding="utf-8")
        with self.assertRaisesRegex(EvidenceError, "non-symlink"):
            extract_packaged_binary(
                manifest_path=manifest,
                target_triple=PLATFORMS["linux-x86_64"].target_triple,
                output=output,
            )
        self.assertFalse(output.exists())

    def test_three_native_shards_merge_to_canonical_v3(self) -> None:
        directory, shards = self.bundle()
        output = directory / "final.json"
        final = self.merge(shards, output)
        self.assertEqual(final, json.loads(output.read_text(encoding="utf-8")))
        self.assertEqual(final["operation_id"], OPERATION_ID)
        self.assertEqual(final["result"], "PASS")
        self.assertEqual(
            [platform["platform"] for platform in final["platforms"]],
            list(REQUIRED_PLATFORMS),
        )
        for shard in shards:
            document = json.loads(shard.read_text(encoding="utf-8"))
            report = shard.parent / document["report"]
            self.assertEqual(hashlib.sha256(report.read_bytes()).hexdigest(), document["report_sha256"])
        for platform in final["platforms"]:
            self.assertEqual(set(platform["archive"]), {"name", "sha256", "member"})
            report = output.parent / platform["report"]
            self.assertEqual(hashlib.sha256(report.read_bytes()).hexdigest(), platform["report_sha256"])

    def test_shard_executes_private_binary_snapshot_after_source_mutates(self) -> None:
        directory = Path(tempfile.mkdtemp(dir=self.base))
        binary = directory / "sema"
        binary.write_text(FAKE_SEMA, encoding="utf-8")
        binary.chmod(0o755)
        original_hash = hashlib.sha256(binary.read_bytes()).hexdigest()
        metadata = self.metadata_for_binary(binary, "linux-x86_64")
        real_execute = evidence._execute_protocol

        def mutate_source_then_execute(snapshot, python, timeout, version):
            binary.write_text("mutated after snapshot\n", encoding="utf-8")
            return real_execute(snapshot, python, timeout, version)

        spec = PLATFORMS["linux-x86_64"]
        with mock.patch.object(
            evidence,
            "_execute_protocol",
            side_effect=mutate_source_then_execute,
        ):
            shard = create_shard(
                root=self.root,
                binary=binary,
                python=Path(sys.executable),
                platform_name="linux-x86_64",
                executor_provenance=Path("fixture-only.json"),
                rustc=Path(sys.executable),
                cargo=Path(sys.executable),
                executor_probe=executor_probe,
                target_triple=spec.target_triple,
                output=directory / "shard.json",
                report_path=directory / "report.json",
                archive_metadata_path=metadata,
                host_probe=lambda: (spec.system, spec.machines[0]),
                binary_probe=lambda _path, _spec: None,
                python_probe=self._python_probe,
            )
        self.assertEqual(shard["binary_sha256"], original_hash)

    def test_shard_rejects_output_flood_wrong_version_and_panic_structure(self) -> None:
        scripts = (
            (
                "flood",
                "#!/usr/bin/env python3\nimport os\nos.write(1,b'x'*(2*1024*1024))\n",
                "output exceeds",
            ),
            (
                "version",
                "#!/usr/bin/env python3\nprint('sema 0.0.0-test-extra')\n",
                "packaged binary identity failed",
            ),
            (
                "panic",
                FAKE_SEMA.replace(
                    "print(f'[sema] run failed:",
                    "print('stack backtrace',file=sys.stderr);print(f'[sema] run failed:",
                ),
                "exact safe structure",
            ),
        )
        spec = PLATFORMS["linux-x86_64"]
        for name, script, error in scripts:
            with self.subTest(name=name):
                directory = Path(tempfile.mkdtemp(dir=self.base))
                binary = directory / "sema"
                binary.write_text(script, encoding="utf-8")
                binary.chmod(0o755)
                metadata = self.metadata_for_binary(binary, "linux-x86_64")
                with self.assertRaisesRegex(EvidenceError, error):
                    create_shard(
                        root=self.root,
                        binary=binary,
                        python=Path(sys.executable),
                        platform_name="linux-x86_64",
                        executor_provenance=Path("fixture-only.json"),
                        rustc=Path(sys.executable),
                        cargo=Path(sys.executable),
                        executor_probe=executor_probe,
                        target_triple=spec.target_triple,
                        output=directory / "shard.json",
                        report_path=directory / "report.json",
                        archive_metadata_path=metadata,
                        host_probe=lambda: (spec.system, spec.machines[0]),
                        binary_probe=lambda _path, _spec: None,
                        python_probe=self._python_probe,
                    )

    def test_shard_requires_exact_native_target_and_binary_format(self) -> None:
        platform_name = "linux-x86_64"
        spec = PLATFORMS[platform_name]
        for target, host in (
            ("aarch64-unknown-linux-gnu", (spec.system, spec.machines[0])),
            (spec.target_triple, (spec.system, "aarch64")),
        ):
            with self.subTest(target=target, host=host):
                directory = Path(tempfile.mkdtemp(dir=self.base))
                with self.assertRaises(EvidenceError):
                    create_shard(
                        root=self.root,
                        binary=self.binaries[platform_name],
                        python=Path(sys.executable),
                        platform_name=platform_name,
                        executor_provenance=Path("fixture-only.json"),
                        rustc=Path(sys.executable),
                        cargo=Path(sys.executable),
                        executor_probe=executor_probe,
                        target_triple=target,
                        output=directory / "shard.json",
                        report_path=directory / "report.json",
                        archive_metadata_path=self.archive_metadata[platform_name],
                        host_probe=lambda host=host: host,
                        binary_probe=lambda _path, _spec: None,
                        python_probe=self._python_probe,
                    )
        directory = Path(tempfile.mkdtemp(dir=self.base))
        with self.assertRaisesRegex(EvidenceError, "strict elf-x86_64"):
            create_shard(
                root=self.root,
                binary=self.binaries[platform_name],
                python=Path(sys.executable),
                platform_name=platform_name,
                executor_provenance=Path("fixture-only.json"),
                rustc=Path(sys.executable),
                cargo=Path(sys.executable),
                executor_probe=executor_probe,
                target_triple=spec.target_triple,
                output=directory / "shard.json",
                report_path=directory / "report.json",
                archive_metadata_path=self.archive_metadata[platform_name],
                host_probe=lambda: (spec.system, spec.machines[0]),
                python_probe=self._python_probe,
            )

    def test_failed_shard_invalidates_stale_outputs_and_dirty_checkout(self) -> None:
        directory = Path(tempfile.mkdtemp(dir=self.base))
        output, report = directory / "shard.json", directory / "report.json"
        output.write_text('{"result":"PASS"}', encoding="utf-8")
        report.write_text('{"result":"PASS"}', encoding="utf-8")
        marker = self.root / "marker.txt"
        original = marker.read_bytes()
        marker.write_text("dirty\n", encoding="utf-8")
        spec = PLATFORMS["linux-x86_64"]
        try:
            with self.assertRaisesRegex(EvidenceError, "tracked checkout must be clean"):
                create_shard(
                    root=self.root,
                    binary=self.binaries["linux-x86_64"],
                    python=Path(sys.executable),
                    platform_name="linux-x86_64",
                    executor_provenance=Path("fixture-only.json"),
                    rustc=Path(sys.executable),
                    cargo=Path(sys.executable),
                    executor_probe=executor_probe,
                    target_triple=spec.target_triple,
                    output=output,
                    report_path=report,
                    archive_metadata_path=self.archive_metadata["linux-x86_64"],
                    host_probe=lambda: (spec.system, spec.machines[0]),
                    binary_probe=lambda _path, _spec: None,
                    python_probe=self._python_probe,
                )
        finally:
            marker.write_bytes(original)
        self.assertFalse(output.exists())
        self.assertFalse(report.exists())

    def test_merge_recomputes_checkout_identity_and_rejects_failed_or_extra_fields(self) -> None:
        for field, value in (
            ("commit_sha", "0" * 40),
            ("tree_sha256", "0" * 64),
            ("source_sha256", "0" * 64),
            ("protocol_sha256", "0" * 64),
            ("test_sha256", "0" * 64),
            ("result", "FAIL"),
            ("operation_id", "domain_ops.construct_complex"),
            ("unexpected", True),
        ):
            with self.subTest(field=field):
                directory, shards = self.bundle()
                self.mutate(shards[0], field, value)
                output = directory / "final.json"
                output.write_text('{"result":"PASS"}', encoding="utf-8")
                with self.assertRaises(EvidenceError):
                    self.merge(shards, output)
                self.assertFalse(output.exists())

    def test_merge_requires_exact_platform_and_binary_sets(self) -> None:
        directory, shards = self.bundle()
        output = directory / "final.json"
        with self.assertRaisesRegex(EvidenceError, "exactly 3 shards"):
            self.merge(shards[:2], output)
        with self.assertRaisesRegex(EvidenceError, "exactly 3 shards"):
            self.merge([*shards, shards[0]], output)
        with self.assertRaisesRegex(EvidenceError, "binary map must be exactly"):
            self.merge(shards, output, {"linux-x86_64": self.binaries["linux-x86_64"]})
        duplicate = copy.deepcopy(json.loads(shards[-1].read_text(encoding="utf-8")))
        duplicate["platform"] = "linux-x86_64"
        duplicate["executor"] = executor_fixture(PLATFORMS["linux-x86_64"])
        duplicate["target_triple"] = PLATFORMS["linux-x86_64"].target_triple
        shards[-1].write_text(json.dumps(duplicate), encoding="utf-8")
        with self.assertRaises(EvidenceError):
            self.merge(shards, output)

    def test_merge_rehashes_binary_and_raw_report(self) -> None:
        directory, shards = self.bundle()
        binary_dir = directory / "changed"
        binary_dir.mkdir()
        changed = binary_dir / PLATFORMS["linux-x86_64"].binary_name
        changed.write_bytes(self.binaries["linux-x86_64"].read_bytes() + b"\n")
        changed.chmod(0o755)
        binaries = dict(self.binaries)
        binaries["linux-x86_64"] = changed
        with self.assertRaisesRegex(EvidenceError, "packaged binary digest mismatch"):
            self.merge(shards, directory / "binary-final.json", binaries)

        directory, shards = self.bundle()
        report = shards[0].parent / "report.json"
        report.write_bytes(report.read_bytes() + b" ")
        with self.assertRaisesRegex(EvidenceError, "raw report digest mismatch"):
            self.merge(shards, directory / "report-final.json")

        directory, shards = self.bundle()
        self.mutate(shards[0], "report", "../report.json")
        with self.assertRaisesRegex(EvidenceError, "basename-only"):
            self.merge(shards, directory / "path-final.json")

    def test_merge_rejects_forged_phase_and_python_results_even_when_rehashed(self) -> None:
        mutations = (
            lambda report: report["cases"][1].update(exit_code=1),
            lambda report: report["cases"][3].update(result="FAIL"),
            lambda report: report["cases"].reverse(),
            lambda report: report["python"].update(version="3.12.11"),
            lambda report: report["python"].update(machine="aarch64"),
        )
        for mutation in mutations:
            with self.subTest(mutation=mutation):
                directory, shards = self.bundle()
                self.mutate_report(shards[1], mutation)
                with self.assertRaises(EvidenceError):
                    self.merge(shards, directory / "final.json")

    def test_json_bounds_symlinks_timeouts_and_cli_binary_duplicates_fail_closed(self) -> None:
        directory, shards = self.bundle()
        shards[0].write_text("{", encoding="utf-8")
        with self.assertRaisesRegex(EvidenceError, "invalid UTF-8 JSON"):
            self.merge(shards, directory / "malformed.json")

        directory, shards = self.bundle()
        shards[0].write_bytes(b"{" + b" " * MAX_JSON_BYTES + b"}")
        with self.assertRaisesRegex(EvidenceError, "size must be"):
            self.merge(shards, directory / "oversized.json")

        directory, shards = self.bundle()
        link = directory / "linked.json"
        os.symlink(shards[0], link)
        with self.assertRaisesRegex(EvidenceError, "non-symlink"):
            self.merge([link, *shards[1:]], directory / "linked-final.json")

        slow_dir = Path(tempfile.mkdtemp(dir=self.base))
        slow = slow_dir / "sema"
        slow.write_text("#!/usr/bin/env python3\nimport time\ntime.sleep(2)\n", encoding="utf-8")
        slow.chmod(0o755)
        spec = PLATFORMS["linux-x86_64"]
        slow_metadata = slow_dir / "archive.json"
        slow_document = json.loads(
            self.archive_metadata["linux-x86_64"].read_text(encoding="utf-8")
        )
        slow_document["binary_sha256"] = hashlib.sha256(slow.read_bytes()).hexdigest()
        slow_metadata.write_text(json.dumps(slow_document), encoding="utf-8")
        output, report = slow_dir / "shard.json", slow_dir / "report.json"
        with self.assertRaisesRegex(EvidenceError, "timed out"):
            create_shard(
                root=self.root,
                binary=slow,
                python=Path(sys.executable),
                platform_name="linux-x86_64",
                executor_provenance=Path("fixture-only.json"),
                rustc=Path(sys.executable),
                cargo=Path(sys.executable),
                executor_probe=executor_probe,
                target_triple=spec.target_triple,
                output=output,
                report_path=report,
                archive_metadata_path=slow_metadata,
                host_probe=lambda: (spec.system, spec.machines[0]),
                binary_probe=lambda _path, _spec: None,
                python_probe=self._python_probe,
                timeout_seconds=0.01,
            )
        self.assertFalse(output.exists())
        self.assertFalse(report.exists())
        with self.assertRaises(EvidenceError):
            _binary_arguments(["linux-x86_64=a", "linux-x86_64=b"])


    def test_executor_preserves_actual_darwin_release_without_hosted_label(self) -> None:
        spec = PLATFORMS["macos-arm64"]
        executor = executor_fixture(spec)
        self.assertIs(evidence._validate_executor(executor, spec), executor)
        self.assertEqual(executor["host"]["release"], "25.1.0")
        self.assertIsNone(executor["github"])
        executor["provenance"]["environment"] = "native-vm"
        self.assertIs(evidence._validate_executor(executor, spec), executor)

    def test_executor_rejects_unknown_emulated_cross_native_and_tool_mismatch(self) -> None:
        spec = PLATFORMS["linux-x86_64"]
        mutations = (
            lambda e: e["provenance"].update(environment="emulated"),
            lambda e: e["provenance"].update(environment="unknown"),
            lambda e: e["provenance"].update(physical_architecture="arm64"),
            lambda e: e["provenance"].update(basis=""),
            lambda e: e["host"].update(machine="aarch64"),
            lambda e: e["host"].update(system="windows"),
            lambda e: e["host"].update(release=""),
            lambda e: e["host"].update(libc="musl"),
            lambda e: e["tools"]["rustc"].update(version_stdout="rustc 1.98.0 (fixture)\nhost: aarch64-unknown-linux-gnu\n"),
            lambda e: e["tools"]["cargo"].update(version_stdout="cargo 1.97.0 (fixture)\n"),
            lambda e: e.update(github={"run_id": "invented"}),
            lambda e: e["provenance"].update(kind="github-actions"),
        )
        for mutation in mutations:
            with self.subTest(mutation=mutation):
                executor = executor_fixture(spec)
                mutation(executor)
                with self.assertRaises(EvidenceError):
                    evidence._validate_executor(executor, spec)

    def test_executor_probe_records_observed_host_tools_and_rejects_fake_github(self) -> None:
        spec = PLATFORMS["macos-arm64"]
        directory = Path(tempfile.mkdtemp(dir=self.base))
        provenance = directory / "provenance.json"
        declaration = executor_fixture(spec)["provenance"]
        provenance.write_text(json.dumps(declaration), encoding="utf-8")
        rustc, cargo = directory / "rustc", directory / "cargo"
        rustc.write_bytes(b"synthetic rustc identity fixture")
        cargo.write_bytes(b"synthetic cargo identity fixture")

        def observed(command, **kwargs):
            if command[0] == "/usr/sbin/sysctl":
                return 0, "0\n", "", 0
            name = Path(command[0]).name
            return 0, executor_fixture(spec)["tools"][name]["version_stdout"], "", 0

        with mock.patch.dict(os.environ, {}, clear=True), mock.patch.object(evidence, "_run_bytes", side_effect=observed), mock.patch.object(evidence, "_default_host_probe", return_value=("darwin", "arm64")), mock.patch.object(evidence.host_platform, "release", return_value="25.1.0"), mock.patch.object(evidence.host_platform, "version", return_value="Darwin Kernel Version 25.1.0"), mock.patch.object(evidence.host_platform, "mac_ver", return_value=("26.1", ("", "", ""), "arm64")):
            executor = evidence._executor_identity(provenance, rustc, cargo, spec, 1.0)
            self.assertEqual(executor["host"]["release"], "25.1.0")
            self.assertEqual(executor["host"]["os_version"], "26.1")
            self.assertEqual(executor["tools"]["rustc"]["binary_sha256"], hashlib.sha256(rustc.read_bytes()).hexdigest())
            declaration["kind"] = "github-actions"
            provenance.write_text(json.dumps(declaration), encoding="utf-8")
            with self.assertRaises(EvidenceError):
                evidence._executor_identity(provenance, rustc, cargo, spec, 1.0)

    def test_rustup_proxy_resolution_binds_selected_toolchain_bytes(self) -> None:
        spec = PLATFORMS["linux-x86_64"]
        directory = Path(tempfile.mkdtemp(dir=self.base)).resolve()
        provenance = directory / "provenance.json"
        provenance.write_text(json.dumps(executor_fixture(spec)["provenance"]), encoding="utf-8")
        selected_dir = directory / "toolchain" / "bin"
        selected_dir.mkdir(parents=True)
        selected = {name: selected_dir / name for name in ("rustc", "cargo")}
        for name, path in selected.items():
            path.write_bytes(f"selected {name} executable generation one".encode())

        def observed(command, **kwargs):
            if command[1] == "which":
                self.assertEqual(Path(command[0]).name, "rustup")
                return 0, str(selected[command[2]]) + "\n", "", 0
            name = Path(command[0]).name
            self.assertEqual(Path(command[0]), selected[name])
            return 0, executor_fixture(spec)["tools"][name]["version_stdout"], "", 0

        for mode in ("symlink", "hardlink", "copy"):
            with self.subTest(mode=mode):
                proxy_dir = directory / mode
                proxy_dir.mkdir()
                launcher = proxy_dir / "rustup"
                launcher.write_bytes(b"synthetic rustup launcher")
                proxies = {name: proxy_dir / name for name in selected}
                for proxy in proxies.values():
                    if mode == "symlink":
                        proxy.symlink_to(launcher)
                    elif mode == "hardlink":
                        os.link(launcher, proxy)
                    else:
                        proxy.write_bytes(launcher.read_bytes())
                with mock.patch.dict(os.environ, {}, clear=True), mock.patch.object(evidence, "_run_bytes", side_effect=observed), mock.patch.object(evidence, "_default_host_probe", return_value=("linux", "x86_64")), mock.patch.object(evidence.host_platform, "libc_ver", return_value=("glibc", "2.35")):
                    first = evidence._executor_identity(provenance, proxies["rustc"], proxies["cargo"], spec, 1.0)
                    for name, executable in selected.items():
                        self.assertEqual(first["tools"][name]["path"], str(executable))
                        self.assertEqual(first["tools"][name]["binary_sha256"], hashlib.sha256(executable.read_bytes()).hexdigest())
                        self.assertNotEqual(first["tools"][name]["binary_sha256"], hashlib.sha256(launcher.read_bytes()).hexdigest())
                        executable.write_bytes(executable.read_bytes() + b" changed tool bytes")
                    second = evidence._executor_identity(provenance, proxies["rustc"], proxies["cargo"], spec, 1.0)
                    for name in selected:
                        self.assertNotEqual(first["tools"][name]["binary_sha256"], second["tools"][name]["binary_sha256"])
                    evidence._validate_executor(second, spec)

    def test_rustup_resolution_fails_closed_for_missing_relative_or_proxy_target(self) -> None:
        directory = Path(tempfile.mkdtemp(dir=self.base))
        launcher = directory / "rustup"
        launcher.write_bytes(b"synthetic rustup launcher")
        proxy = directory / "rustc"
        proxy.symlink_to(launcher)
        copied = directory / "copied-proxy"
        copied.write_bytes(launcher.read_bytes())
        for response in (
            (1, "", "toolchain missing", 0),
            (0, "relative/rustc\n", "", 0),
            (0, str(launcher) + "\n", "", 0),
            (0, str(copied) + "\n", "", 0),
            (0, str(copied) + "\nsecond-path\n", "", 0),
        ):
            with self.subTest(response=response), mock.patch.object(evidence, "_run_bytes", return_value=response):
                with self.assertRaises(EvidenceError):
                    evidence._resolve_rust_tool(proxy, "rustc", 1.0)

    def test_merge_rejects_rehashed_report_with_different_selected_tool_digest(self) -> None:
        for name in ("rustc", "cargo"):
            with self.subTest(tool=name):
                directory, shards = self.bundle()
                self.mutate_report(shards[1], lambda report: report["executor"]["tools"][name].update(binary_sha256="f" * 64))
                with self.assertRaises(EvidenceError):
                    self.merge(shards, directory / "final.json")

    @staticmethod
    def universal_python_bytes(endian="big", fat64=False, arm_cpu=0x0100000C, arm_header_cpu=0x0100000C):
        magic = {
            ("big", False): b"\xca\xfe\xba\xbe",
            ("little", False): b"\xbe\xba\xfe\xca",
            ("big", True): b"\xca\xfe\xba\xbf",
            ("little", True): b"\xbf\xba\xfe\xca",
        }[endian, fat64]
        width = 8 if fat64 else 4
        table = bytearray(magic + (2).to_bytes(4, endian))
        for cpu, offset in ((0x01000007, 128), (arm_cpu, 192)):
            table.extend(cpu.to_bytes(4, endian) + (0).to_bytes(4, endian))
            table.extend(offset.to_bytes(width, endian) + (64).to_bytes(width, endian))
            table.extend((6).to_bytes(4, endian))
            if fat64:
                table.extend(b"\0" * 4)
        table.extend(b"\0" * (128 - len(table)))
        for cpu in (0x01000007, arm_header_cpu):
            table.extend(b"\xcf\xfa\xed\xfe" + cpu.to_bytes(4, "little") + b"\0" * 56)
        return bytes(table)

    def test_native_universal_python_accepts_arm64_running_slice_not_packaged_sema(self) -> None:
        spec = PLATFORMS["macos-arm64"]
        directory = Path(tempfile.mkdtemp(dir=self.base))
        python = directory / "python3.12"
        for endian in ("big", "little"):
            for fat64 in (False, True):
                with self.subTest(endian=endian, fat64=fat64):
                    raw = self.universal_python_bytes(endian, fat64)
                    python.write_bytes(raw)
                    response = json.dumps({"implementation": "cpython", "version": "3.12.12", "machine": "arm64"})
                    with mock.patch.object(evidence, "_run_bytes", return_value=(0, response, "", 0)):
                        identity = evidence._python_identity(python, spec, 1.0, evidence._default_python_probe)
                    self.assertEqual(identity["machine"], "arm64")
                    self.assertEqual(identity["binary_sha256"], hashlib.sha256(raw).hexdigest())
                    with self.assertRaises(EvidenceError):
                        evidence._default_binary_probe(python, spec)
        response = json.dumps({"implementation": "cpython", "version": "3.12.12", "machine": "x86_64"})
        with mock.patch.object(evidence, "_run_bytes", return_value=(0, response, "", 0)):
            with self.assertRaises(EvidenceError):
                evidence._python_identity(python, spec, 1.0, evidence._default_python_probe)

    def test_universal_python_rejects_missing_arm_slice_bad_header_and_slice_bounds(self) -> None:
        spec = PLATFORMS["macos-arm64"]
        directory = Path(tempfile.mkdtemp(dir=self.base))
        python = directory / "python3.12"
        valid = self.universal_python_bytes()
        overlap = bytearray(valid)
        overlap[36:40] = (128).to_bytes(4, "big")
        inside_table = bytearray(valid)
        inside_table[36:40] = (8).to_bytes(4, "big")
        count_overflow = bytearray(valid)
        count_overflow[4:8] = (65).to_bytes(4, "big")
        malformed = (
            self.universal_python_bytes(arm_cpu=0x01000007, arm_header_cpu=0x01000007),
            self.universal_python_bytes(arm_header_cpu=0x01000007),
            valid[:10], valid[:-40], bytes(overlap), bytes(inside_table), bytes(count_overflow),
        )
        for raw in malformed:
            with self.subTest(raw=raw[:48]):
                python.write_bytes(raw)
                with self.assertRaises(EvidenceError):
                    evidence._python_binary_probe(python, spec)

    def test_rejection_uses_typed_runtime_stage_and_retains_actual_diagnostic(self) -> None:
        message = "actual diagnostic can gain actionable context"
        stderr = f"[sema] uncaught error — self-repair packet:\n## Error\n\n**BridgeArgumentError** — {message} [main.sema:1:1]\n[sema] run failed: BridgeArgumentError: {message} [main.sema:1:1]\n"
        expected = evidence.PROTOCOL["rejections"]["bridge"]
        identity = evidence._rejection_identity("reject.bridge.vm", 1, "", stderr, expected)
        self.assertEqual(identity, {"kind": "BridgeArgumentError", "stage": "runtime-self-repair", "message": message, "output": "stderr"})
        for invalid in (stderr.replace("BridgeArgumentError", "JsonError"), stderr.replace("[sema] uncaught error — self-repair packet:", "[sema] static checker:"), stderr + "panic: failed\n"):
            with self.assertRaises(EvidenceError):
                evidence._rejection_identity("reject.bridge.vm", 1, "", invalid, expected)
        with self.assertRaises(EvidenceError):
            evidence._rejection_identity("reject.bridge.vm", 1, "", stderr, {**expected, "stage": "static-check"})

    def test_v2_and_rehashed_executor_or_typed_error_mismatch_are_rejected(self) -> None:
        directory, shards = self.bundle()
        self.mutate(shards[0], "schema", "sema.scientific-platform-evidence-shard/v2")
        with self.assertRaises(EvidenceError):
            self.merge(shards, directory / "final.json")
        for mutation in (
            lambda r: r.update(schema="sema.scientific-machine-evidence-report/v2"),
            lambda r: r["executor"]["host"].update(release="different-native-host"),
            lambda r: r["cases"][-1]["error"].update(stage="static-check"),
            lambda r: r["cases"][-1]["error"].update(kind="JsonError"),
        ):
            directory, shards = self.bundle()
            self.mutate_report(shards[0], mutation)
            with self.assertRaises(EvidenceError):
                self.merge(shards, directory / "final.json")
        directory, shards = self.bundle()
        output = directory / "final.json"
        self.merge(shards, output)
        self.mutate(output, "schema", "sema.scientific-machine-evidence/v2")
        with self.assertRaises(EvidenceError):
            evidence._release_document(output, self.root)


if __name__ == "__main__":
    unittest.main()
