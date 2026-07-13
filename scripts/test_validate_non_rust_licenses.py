from __future__ import annotations

import contextlib
import copy
import hashlib
import io
import json
import re
import struct
import tarfile
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path

import validate_non_rust_licenses as licenses


def binary_fixture(target: str) -> bytes:
    if target == "aarch64-apple-darwin":
        return b"\xcf\xfa\xed\xfe" + struct.pack("<I", 0x0100000C) + bytes(120)
    if target == "x86_64-unknown-linux-gnu":
        value = bytearray(128)
        value[:6] = b"\x7fELF\x02\x01"
        value[18:20] = struct.pack("<H", 62)
        return bytes(value)
    value = bytearray(256)
    value[:2] = b"MZ"
    value[60:64] = struct.pack("<I", 128)
    value[128:132] = b"PE\0\0"
    value[132:134] = struct.pack("<H", 0x8664)
    return bytes(value)


def write_archive(path: Path, policy: dict, extra_member: bool = False) -> None:
    executable = next(asset[2] for asset in policy["assets"] if asset[0] == "executable")
    binary = binary_fixture(policy["target"])
    readme = b"# Sema fixture\n"
    if path.name.endswith(".tar.xz"):
        root = path.name.removesuffix(".tar.xz")
        with tarfile.open(path, "w:xz") as archive:
            directory = tarfile.TarInfo(root)
            directory.type = tarfile.DIRTYPE
            archive.addfile(directory)
            for name, value in ((f"{root}/README.md", readme), (f"{root}/{executable}", binary)):
                member = tarfile.TarInfo(name)
                member.size = len(value)
                archive.addfile(member, io.BytesIO(value))
            if extra_member:
                member = tarfile.TarInfo(f"{root}/unexpected")
                member.size = 1
                archive.addfile(member, io.BytesIO(b"x"))
    else:
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
            archive.writestr("README.md", readme)
            archive.writestr(executable, binary)
            if extra_member:
                archive.writestr("unexpected", b"x")


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_release_files(directory: Path, expected: dict[str, dict]) -> None:
    for name, policy in expected.items():
        if policy["kind"] == "executable-zip":
            write_archive(directory / name, policy)
        elif policy["kind"] == "installer":
            (directory / name).write_text(f"# generated {name}\n", encoding="utf-8")
    archives = sorted(
        name for name, policy in expected.items() if policy["kind"] == "executable-zip"
    )
    for archive in archives:
        (directory / f"{archive}.sha256").write_text(
            f"{sha256(directory / archive)} *{archive}\n", encoding="utf-8"
        )
    (directory / "sha256.sum").write_text(
        "".join(f"{sha256(directory / name)} *{name}\n" for name in archives) + "\n",
        encoding="utf-8",
    )
    installers = sorted(
        name for name, policy in expected.items() if policy["kind"] == "installer"
    )
    (directory / licenses.INSTALLER_CHECKSUM_FILE).write_text(
        "".join(f"{sha256(directory / name)} *{name}\n" for name in installers),
        encoding="utf-8",
    )


class NonRustLicenseSurfaceTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.document = tomllib.loads(licenses.RELEASE_SURFACES.read_text())

    def test_full_audit_and_cargo_dist_surface_are_clear(self) -> None:
        stdout = io.StringIO()
        stderr = io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            self.assertEqual(licenses.check(), 0)
        self.assertIn("review_debt=0; blockers=0; surface=full-audit", stdout.getvalue())
        self.assertEqual(stderr.getvalue().count("non-rust-license-gate: BLOCKED "), 0)
        self.assertEqual(stderr.getvalue().count("non-rust-license-gate: ERROR "), 0)

        stdout = io.StringIO()
        stderr = io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            self.assertEqual(licenses.check("github-cargo-dist"), 0)
        self.assertIn(
            "review_debt=0; blockers=0; surface=github-cargo-dist", stdout.getvalue()
        )
        self.assertEqual(stderr.getvalue().count("non-rust-license-gate: REVIEW_DEBT "), 0)

    def test_surface_binds_exact_cargo_dist_applications_targets_and_installers(self) -> None:
        surface = licenses.load_release_surface("github-cargo-dist")
        self.assertEqual(surface["redistributed_locks"], frozenset())
        self.assertEqual(surface["excluded_locks"], licenses.ALL_LOCKS)
        self.assertEqual(
            {application["package"] for application in surface["applications"]},
            {"sema-cli", "sema-lsp"},
        )

    def test_unknown_or_unmapped_locks_and_application_drift_fail_closed(self) -> None:
        missing = copy.deepcopy(self.document)
        missing["surfaces"]["github-cargo-dist"]["excluded_locks"].pop()
        with self.assertRaisesRegex(ValueError, "partition every reviewed"):
            licenses.validate_release_surface(missing, licenses.ROOT, "github-cargo-dist")

        unknown = copy.deepcopy(self.document)
        unknown["surfaces"]["github-cargo-dist"]["excluded_locks"].append(
            "unknown/package-lock.json"
        )
        with self.assertRaisesRegex(ValueError, "partition every reviewed"):
            licenses.validate_release_surface(unknown, licenses.ROOT, "github-cargo-dist")

        application = copy.deepcopy(self.document)
        application["surfaces"]["github-cargo-dist"]["applications"][0]["binaries"] = [
            "not-sema"
        ]
        with self.assertRaisesRegex(ValueError, "application drifted"):
            licenses.validate_release_surface(application, licenses.ROOT, "github-cargo-dist")

    def test_not_redistributed_decisions_fail_if_the_lock_becomes_redistributed(self) -> None:
        document = copy.deepcopy(self.document)
        surface = document["surfaces"]["github-cargo-dist"]
        lock = "sdk/python/uv.lock"
        surface["excluded_locks"].remove(lock)
        surface["redistributed_locks"].append(lock)
        stdout = io.StringIO()
        stderr = io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            self.assertEqual(
                licenses.check("github-cargo-dist", surface_document=document), 1
            )
        self.assertIn("surface=github-cargo-dist", stdout.getvalue())
        self.assertIn("non-rust-license-gate: ERROR ", stderr.getvalue())
        self.assertIn(
            "not-redistributed obligations decision conflicts with redistributed lock",
            stderr.getvalue(),
        )
        self.assertIn(
            "sdist-only license evidence conflicts with redistributed wheel lock",
            stderr.getvalue(),
        )

    def test_generated_manifest_and_exact_host_directory_are_allowlisted(self) -> None:
        surface = licenses.load_release_surface("github-cargo-dist")
        expected = licenses.expected_dist_artifacts(surface)
        artifacts = {}
        for name, policy in expected.items():
            artifact = {"name": name, "kind": policy["kind"]}
            if "target" in policy:
                artifact["target_triples"] = [policy["target"]]
            if "targets" in policy:
                artifact["target_triples"] = policy["targets"]
            if "checksum" in policy:
                artifact["checksum"] = policy["checksum"]
            artifact["assets"] = [
                {"kind": kind, "name": asset_name, "path": path}
                for kind, asset_name, path in sorted(policy["assets"])
            ]
            artifacts[name] = artifact
        releases = []
        for application in surface["applications"]:
            package = application["package"]
            releases.append(
                {
                    "app_name": package,
                    "artifacts": sorted(
                        {"sha256.sum"}
                        | {name for name in expected if name.startswith(f"{package}-")}
                    ),
                }
            )
        document = {
            "dist_version": "0.32.0",
            "artifacts": artifacts,
            "releases": releases,
            "upload_files": [],
        }
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            manifest = directory / "dist-manifest.json"
            manifest.write_text(json.dumps(document), encoding="utf-8")
            write_release_files(directory, expected)
            for name in surface["hosted_support_files"]:
                (directory / name).touch(exist_ok=True)
            licenses.validate_dist_manifest(manifest, surface, directory)
            (directory / "unreviewed-python-payload.whl").touch()
            with self.assertRaisesRegex(ValueError, "exact surface allowlist"):
                licenses.validate_dist_manifest(manifest, surface, directory)

        forged = copy.deepcopy(document)
        forged["artifacts"]["payload.whl"] = {
            "name": "payload.whl",
            "kind": "extra-artifact",
        }
        with tempfile.TemporaryDirectory() as temporary:
            manifest = Path(temporary) / "dist-manifest.json"
            manifest.write_text(json.dumps(forged), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "artifact inventory"):
                licenses.validate_dist_manifest(manifest, surface)

    def test_release_payload_content_and_manifest_paths_fail_closed(self) -> None:
        surface = licenses.load_release_surface("github-cargo-dist")
        expected = licenses.expected_dist_artifacts(surface)
        artifacts = {}
        for name, policy in expected.items():
            artifact = {
                "name": name,
                "kind": policy["kind"],
                "assets": [
                    {"kind": kind, "name": asset_name, "path": path}
                    for kind, asset_name, path in sorted(policy["assets"])
                ],
            }
            if "target" in policy:
                artifact["target_triples"] = [policy["target"]]
            if "targets" in policy:
                artifact["target_triples"] = policy["targets"]
            if "checksum" in policy:
                artifact["checksum"] = policy["checksum"]
            artifacts[name] = artifact
        releases = [
            {
                "app_name": application["package"],
                "artifacts": sorted(
                    {"sha256.sum"}
                    | {
                        name
                        for name in expected
                        if name.startswith(f"{application['package']}-")
                    }
                ),
            }
            for application in surface["applications"]
        ]
        document = {
            "dist_version": "0.32.0",
            "artifacts": artifacts,
            "releases": releases,
            "upload_files": [],
        }
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            write_release_files(directory, expected)
            manifest = directory / "dist-manifest.json"
            manifest.write_text(json.dumps(document), encoding="utf-8")
            for name in surface["hosted_support_files"]:
                (directory / name).touch(exist_ok=True)

            archive = "sema-lsp-aarch64-apple-darwin.tar.xz"
            write_archive(directory / archive, expected[archive], extra_member=True)
            with self.assertRaisesRegex(ValueError, "member inventory"):
                licenses.validate_dist_manifest(manifest, surface, directory)
            write_release_files(directory, expected)

            (directory / f"{archive}.sha256").write_text(
                f"{'0' * 64} *{archive}\n", encoding="utf-8"
            )
            with self.assertRaisesRegex(ValueError, "does not bind"):
                licenses.validate_dist_manifest(manifest, surface, directory)
            write_release_files(directory, expected)

            forged = copy.deepcopy(document)
            for name in expected:
                forged["artifacts"][name]["path"] = f"target/distrib/{name}"
            forged["artifacts"][archive]["path"] = f"../../target/distrib/{archive}"
            manifest.write_text(json.dumps(forged), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "escapes target/distrib"):
                licenses.validate_dist_manifest(manifest, surface, directory)

            manifest.write_text(json.dumps(document), encoding="utf-8")
            installer = directory / "sema-cli-installer.sh"
            installer.unlink()
            installer.symlink_to(directory / "sema-lsp-installer.sh")
            with self.assertRaisesRegex(ValueError, "non-file"):
                licenses.validate_dist_manifest(manifest, surface, directory)

    def test_prehost_build_manifests_are_complete_checked_and_normalized(self) -> None:
        surface = licenses.load_release_surface("github-cargo-dist")
        expected = licenses.expected_dist_artifacts(surface)
        artifacts = {}
        for name, policy in expected.items():
            artifact = {
                "name": name,
                "kind": policy["kind"],
                "assets": [
                    {"kind": kind, "name": asset_name, "path": path}
                    for kind, asset_name, path in sorted(policy["assets"])
                ],
            }
            if "target" in policy:
                artifact["target_triples"] = [policy["target"]]
            if "checksum" in policy:
                artifact["checksum"] = policy["checksum"]
            if "targets" in policy:
                artifact["target_triples"] = policy["targets"]
            artifacts[name] = artifact
        releases = [
            {
                "app_name": application["package"],
                "artifacts": sorted(
                    {"sha256.sum"}
                    | {
                        name
                        for name in expected
                        if name.startswith(f"{application['package']}-")
                    }
                ),
            }
            for application in surface["applications"]
        ]
        plan = {
            "dist_version": "0.32.0",
            "announcement_github_body": "fixture",
            "artifacts": artifacts,
            "ci": {},
            "releases": releases,
            "systems": {},
            "linkage": [],
            "upload_files": [],
        }
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            write_release_files(directory, expected)
            plan_path = directory / "plan-dist-manifest.json"
            plan_path.write_text(json.dumps(plan), encoding="utf-8")
            for name in surface["prehost_support_files"]:
                (directory / name).touch(exist_ok=True)
            for filename, subset in licenses._build_manifest_subsets(
                surface, expected
            ).items():
                build_artifacts = {}
                uploads = []
                for name in subset:
                    artifact = copy.deepcopy(artifacts[name])
                    artifact["path"] = f"/foreign/target/distrib/{name}"
                    if subset[name]["kind"] == "executable-zip":
                        artifact["checksums"] = {"sha256": sha256(directory / name)}
                    build_artifacts[name] = artifact
                    uploads.append(f"/foreign/target/distrib/{name}")
                if filename == "global-dist-manifest.json":
                    uploads.append("/foreign/target/distrib/sha256.sum")
                build_releases = []
                for release in releases:
                    package = release["app_name"]
                    names = sorted(
                        name for name in subset if name.startswith(f"{package}-")
                    )
                    if "sha256.sum" in subset:
                        names.append("sha256.sum")
                    build_releases.append({"app_name": package, "artifacts": names})
                build_document = {
                    "dist_version": "0.32.0",
                    "announcement_github_body": "fixture",
                    "artifacts": build_artifacts,
                    "ci": {},
                    "releases": build_releases,
                    "systems": {},
                    "linkage": [],
                    "upload_files": uploads,
                }
                if filename != "global-dist-manifest.json":
                    target = filename.removesuffix("-dist-manifest.json")
                    build_document["assets"] = {
                        f"{application['package']}-{target}-exe-{application['binaries'][0]}": {
                            "id": f"{application['package']}-{target}-exe-{application['binaries'][0]}",
                            "name": application["binaries"][0],
                            "system": f"build:local:{target}",
                            "target_triples": [target],
                            "linkage": {},
                        }
                        for application in surface["applications"]
                    }
                (directory / filename).write_text(
                    json.dumps(build_document),
                    encoding="utf-8",
                )

            licenses.validate_dist_manifest(
                plan_path, surface, directory, "prehost", True
            )
            local_name = "aarch64-apple-darwin-dist-manifest.json"
            local_path = directory / local_name
            normalized = json.loads(local_path.read_text())
            self.assertTrue(
                all(
                    Path(artifact["path"]).parent == directory.resolve()
                    for artifact in normalized["artifacts"].values()
                )
            )

            first = next(iter(normalized["artifacts"]))
            normalized["artifacts"][first]["path"] = (
                f"../../target/distrib/{first}"
            )
            local_path.write_text(json.dumps(normalized), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "escapes target/distrib"):
                licenses.validate_dist_manifest(
                    plan_path, surface, directory, "prehost"
                )

    def _patched_evidence(self, mutate) -> None:
        original = licenses.PYTHON_EVIDENCE
        lines = original.read_text().splitlines()
        rows = [line.split("\t") for line in lines[1:]]
        mutate(rows)
        with tempfile.TemporaryDirectory() as temporary:
            replacement = Path(temporary) / "python-license-evidence.tsv"
            replacement.write_text(
                "\n".join(["\t".join(licenses.EVIDENCE_HEADER)] + ["\t".join(row) for row in rows])
                + "\n"
            )
            licenses.PYTHON_EVIDENCE = replacement
            try:
                licenses.python_evidence()
            finally:
                licenses.PYTHON_EVIDENCE = original

    def _authenticated_row(self, rows: list[list[str]]) -> list[str]:
        for row in rows:
            if row[7] in licenses.UV_CACHE_EVIDENCE_KINDS:
                return row
        raise AssertionError("no uv-cache-authenticated evidence row available")

    def _fetch_verified_row(self, rows: list[list[str]]) -> list[str]:
        for row in rows:
            if row[7] == licenses.FETCH_EVIDENCE_KIND:
                return row
        raise AssertionError("no fetch-verified evidence row available")

    def _sdist_fetch_verified_row(self, rows: list[list[str]]) -> list[str]:
        for row in rows:
            if row[7] == licenses.SDIST_FETCH_EVIDENCE_KIND:
                return row
        raise AssertionError("no sdist-fetch-verified evidence row available")

    def test_cleared_evidence_missing_hash_reviewer_or_expiry_is_rejected(self) -> None:
        def missing_hash(rows):
            self._authenticated_row(rows)[6] = ""

        with self.assertRaisesRegex(ValueError, "malformed Python evidence row"):
            self._patched_evidence(missing_hash)

        def non_sha_hash(rows):
            self._authenticated_row(rows)[6] = "sha256:not-a-digest"

        with self.assertRaisesRegex(ValueError, "malformed Python evidence row"):
            self._patched_evidence(non_sha_hash)

        def missing_reviewer(rows):
            self._authenticated_row(rows)[8] = "-"

        with self.assertRaisesRegex(ValueError, "lacks a reviewer"):
            self._patched_evidence(missing_reviewer)

        def missing_expiry(rows):
            self._authenticated_row(rows)[10] = "-"

        with self.assertRaisesRegex(ValueError, "invalid review dates"):
            self._patched_evidence(missing_expiry)

        def foreign_source(rows):
            self._authenticated_row(rows)[5] = "https://example.com/claim"

        with self.assertRaisesRegex(ValueError, "names no locked wheel artifact"):
            self._patched_evidence(foreign_source)

        def unknown_kind(rows):
            self._authenticated_row(rows)[7] = "somebody-said-so"

        with self.assertRaisesRegex(ValueError, "unknown evidence kind"):
            self._patched_evidence(unknown_kind)

    def test_expired_or_overlong_evidence_attestations_are_rejected(self) -> None:
        def expired(rows):
            row = self._authenticated_row(rows)
            row[9] = "2026-01-01"
            row[10] = "2026-02-01"

        with self.assertRaisesRegex(ValueError, "expired"):
            self._patched_evidence(expired)

        def overlong(rows):
            row = self._authenticated_row(rows)
            row[9] = "2026-07-01"
            row[10] = "2027-07-01"

        with self.assertRaisesRegex(ValueError, "review window exceeds 92 days"):
            self._patched_evidence(overlong)

        def future(rows):
            row = self._authenticated_row(rows)
            row[9] = "2099-01-01"
            row[10] = "2099-01-02"

        with self.assertRaisesRegex(ValueError, "reviewed in the future"):
            self._patched_evidence(future)

        def dated_curated_claim(rows):
            # The live ledger carries no curated rows anymore; synthesize the
            # condition by demoting an authenticated row that has real dates.
            self._authenticated_row(rows)[7] = "curated-claim"

        with self.assertRaisesRegex(ValueError, "placeholder review dates"):
            self._patched_evidence(dated_curated_claim)

    def test_authenticated_evidence_must_name_a_locked_wheel(self) -> None:
        original = licenses.PYTHON_EVIDENCE
        lines = original.read_text().splitlines()
        rows = [line.split("\t") for line in lines[1:]]
        row = self._authenticated_row(rows)
        row[5] = "uv-cache:forged-1.0-py3-none-any.whl!forged-1.0.dist-info/LICENSE"
        with tempfile.TemporaryDirectory() as temporary:
            replacement = Path(temporary) / "python-license-evidence.tsv"
            replacement.write_text(
                "\n".join(["\t".join(licenses.EVIDENCE_HEADER)] + ["\t".join(r) for r in rows])
                + "\n"
            )
            licenses.PYTHON_EVIDENCE = replacement
            try:
                with self.assertRaisesRegex(ValueError, "does not name a locked artifact"):
                    licenses.uv_rows()
            finally:
                licenses.PYTHON_EVIDENCE = original

    def _patched_uv_rows(self, mutate) -> None:
        original = licenses.PYTHON_EVIDENCE
        lines = original.read_text().splitlines()
        rows = [line.split("\t") for line in lines[1:]]
        mutate(rows)
        with tempfile.TemporaryDirectory() as temporary:
            replacement = Path(temporary) / "python-license-evidence.tsv"
            replacement.write_text(
                "\n".join(["\t".join(licenses.EVIDENCE_HEADER)] + ["\t".join(r) for r in rows])
                + "\n"
            )
            licenses.PYTHON_EVIDENCE = replacement
            try:
                licenses.uv_rows()
            finally:
                licenses.PYTHON_EVIDENCE = original

    def test_fetch_verified_grammar_requires_lock_hash_binding(self) -> None:
        def forged_prefix(rows):
            row = self._fetch_verified_row(rows)
            row[5] = "uv-cache:" + row[5].removeprefix("locked-artifact:")

        with self.assertRaisesRegex(ValueError, "no lock-hash-bound locked artifact"):
            self._patched_evidence(forged_prefix)

        def missing_hash_binding(rows):
            row = self._fetch_verified_row(rows)
            artifact, _, member = row[5].removeprefix("locked-artifact:").partition("!")
            row[5] = f"locked-artifact:{artifact.split('@', 1)[0]}!{member}"

        with self.assertRaisesRegex(ValueError, "no lock-hash-bound locked artifact"):
            self._patched_evidence(missing_hash_binding)

        def non_hex_hash_binding(rows):
            row = self._fetch_verified_row(rows)
            row[5] = re.sub(r"@sha256=[0-9a-f]{64}!", "@sha256=" + "z" * 64 + "!", row[5])

        with self.assertRaisesRegex(ValueError, "no lock-hash-bound locked artifact"):
            self._patched_evidence(non_hex_hash_binding)

        def foreign_source(rows):
            self._fetch_verified_row(rows)[5] = "https://example.com/claim"

        with self.assertRaisesRegex(ValueError, "no lock-hash-bound locked artifact"):
            self._patched_evidence(foreign_source)

        def expired_fetch_row(rows):
            row = self._fetch_verified_row(rows)
            row[9] = "2026-01-01"
            row[10] = "2026-02-01"

        with self.assertRaisesRegex(ValueError, "expired"):
            self._patched_evidence(expired_fetch_row)

        def sdist_source_on_uv_cache_kind(rows):
            row = self._authenticated_row(rows)
            row[5] = "uv-cache:forged-1.0.tar.gz!forged-1.0/LICENSE"

        with self.assertRaisesRegex(ValueError, "names no locked wheel artifact"):
            self._patched_evidence(sdist_source_on_uv_cache_kind)

        def sdist_on_wheel_fetch_kind(rows):
            row = self._sdist_fetch_verified_row(rows)
            row[7] = licenses.FETCH_EVIDENCE_KIND

        with self.assertRaisesRegex(ValueError, "requires a locked .whl artifact"):
            self._patched_evidence(sdist_on_wheel_fetch_kind)

        def wheel_on_sdist_fetch_kind(rows):
            row = self._fetch_verified_row(rows)
            row[7] = licenses.SDIST_FETCH_EVIDENCE_KIND

        with self.assertRaisesRegex(ValueError, "requires a locked .tar.gz artifact"):
            self._patched_evidence(wheel_on_sdist_fetch_kind)

        def unreviewed_sdist_release(rows):
            self._sdist_fetch_verified_row(rows)[0] = "unreviewed-package"

        with self.assertRaisesRegex(ValueError, "not allowlisted for sdist license evidence"):
            self._patched_evidence(unreviewed_sdist_release)

    def test_fetch_verified_artifact_hash_must_match_the_lock(self) -> None:
        def wrong_hash(rows):
            row = self._fetch_verified_row(rows)
            row[5] = re.sub(r"@sha256=[0-9a-f]{64}!", "@sha256=" + "0" * 64 + "!", row[5])

        with self.assertRaisesRegex(ValueError, "artifact hash does not match the lock"):
            self._patched_uv_rows(wrong_hash)

    def test_fetch_verified_artifact_must_be_a_locked_artifact(self) -> None:
        def substitute_version(rows):
            row = self._fetch_verified_row(rows)
            row[5] = re.sub(re.escape(row[1]), "9.9.9", row[5])

        with self.assertRaisesRegex(ValueError, "does not name a locked artifact"):
            self._patched_uv_rows(substitute_version)

    def _patched_obligations(self, mutate) -> None:
        original = licenses.COPYLEFT_OBLIGATIONS
        lines = original.read_text().splitlines()
        rows = [line.split("\t") for line in lines[1:]]
        mutate(rows)
        with tempfile.TemporaryDirectory() as temporary:
            replacement = Path(temporary) / "copyleft-obligations.tsv"
            replacement.write_text(
                "\n".join(
                    ["\t".join(licenses.OBLIGATIONS_HEADER)] + ["\t".join(row) for row in rows]
                )
                + "\n"
            )
            licenses.COPYLEFT_OBLIGATIONS = replacement
            try:
                licenses.copyleft_obligations()
            finally:
                licenses.COPYLEFT_OBLIGATIONS = original

    def test_obligations_decisions_reject_incomplete_or_expired_rows(self) -> None:
        with self.assertRaisesRegex(ValueError, "lacks a reviewer"):
            self._patched_obligations(lambda rows: rows[0].__setitem__(8, "-"))
        with self.assertRaisesRegex(ValueError, "invalid review dates"):
            self._patched_obligations(lambda rows: rows[0].__setitem__(10, "-"))
        with self.assertRaisesRegex(ValueError, "malformed copyleft obligations row"):
            self._patched_obligations(lambda rows: rows[0].__setitem__(11, ""))

        def expired(rows):
            rows[0][9] = "2026-01-01"
            rows[0][10] = "2026-02-01"

        with self.assertRaisesRegex(ValueError, "expired"):
            self._patched_obligations(expired)
        with self.assertRaisesRegex(ValueError, "unknown obligation class"):
            self._patched_obligations(lambda rows: rows[0].__setitem__(5, "gpl-anything"))
        with self.assertRaisesRegex(ValueError, "applicability must be"):
            self._patched_obligations(lambda rows: rows[0].__setitem__(6, "redistributed"))
        with self.assertRaisesRegex(ValueError, "machine-check reference drifted"):
            self._patched_obligations(lambda rows: rows[0].__setitem__(7, "trust-me"))
        with self.assertRaisesRegex(ValueError, "not machine-checked as excluded"):
            self._patched_obligations(lambda rows: rows[0].__setitem__(1, "unknown/lock.json"))
        with self.assertRaisesRegex(ValueError, "duplicate copyleft obligations decision"):
            self._patched_obligations(lambda rows: rows.append(list(rows[0])))

        def class_mismatch(rows):
            for row in rows:
                if row[5] == "lgpl-3.0-relink":
                    row[5] = "mpl-2.0-file-level"
                    return
            raise AssertionError("no LGPL obligations row available")

        with self.assertRaisesRegex(ValueError, "obligation class does not match"):
            self._patched_obligations(class_mismatch)

    def test_unmatched_obligations_decision_is_reported(self) -> None:
        original = licenses.COPYLEFT_OBLIGATIONS
        text = original.read_text()
        first = text.splitlines()[1].split("\t")
        first[2] = "node_modules/nonexistent-package"
        with tempfile.TemporaryDirectory() as temporary:
            replacement = Path(temporary) / "copyleft-obligations.tsv"
            replacement.write_text(text + "\t".join(first) + "\n")
            licenses.COPYLEFT_OBLIGATIONS = replacement
            stdout = io.StringIO()
            stderr = io.StringIO()
            try:
                with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
                    self.assertEqual(licenses.check(), 1)
            finally:
                licenses.COPYLEFT_OBLIGATIONS = original
        self.assertIn(
            "copyleft obligations decisions drifted from the reviewed inventory",
            stderr.getvalue(),
        )


if __name__ == "__main__":
    unittest.main()
