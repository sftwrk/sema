from __future__ import annotations

import base64
import contextlib
import copy
import hashlib
import io
import json
import re
import stat
import struct
import tarfile
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path
from datetime import datetime, timedelta, timezone
from unittest import mock

import validate_non_rust_licenses as licenses

# Synthetic test bytes only; never used as release qualification evidence.
LEGAL_FIXTURE = {name: f"synthetic {name} notice\n".encode() for name in licenses.NATIVE_LEGAL_SOURCES}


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


def write_archive(path: Path, policy: dict, extra_member: bool = False,
                  legal: dict[str, bytes] | None = None, duplicate: str | None = None,
                  unsafe: str | None = None) -> None:
    executable = next(asset[2] for asset in policy["assets"] if asset[0] == "executable")
    files = {"README.md": b"# Sema fixture\n", executable: binary_fixture(policy["target"]),
             **(LEGAL_FIXTURE if legal is None else legal)}
    if extra_member:
        files["unexpected"] = b"x"
    entries = list(files.items())
    if duplicate is not None:
        entries.append((duplicate, files[duplicate]))
    if path.name.endswith(".tar.xz"):
        root = path.name.removesuffix(".tar.xz")
        with tarfile.open(path, "w:xz") as archive:
            directory = tarfile.TarInfo(root)
            directory.type = tarfile.DIRTYPE
            archive.addfile(directory)
            for name, value in entries:
                member = tarfile.TarInfo(f"{root}/{name}")
                member.size = len(value)
                if name == unsafe:
                    member.type = tarfile.SYMTYPE
                    member.linkname = "outside"
                    member.size = 0
                archive.addfile(member, io.BytesIO(value))
    else:
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
            for name, value in entries:
                member = zipfile.ZipInfo(name)
                if name == unsafe:
                    member.create_system = 3
                    member.external_attr = (stat.S_IFLNK | 0o777) << 16
                archive.writestr(member, value)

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


def python_evidence_fixture() -> tuple[list[list[str]], str]:
    """Synthetic parser inputs, never authenticated release evidence."""
    today = datetime.now(timezone.utc).date().isoformat()
    registry = "https://pypi.org/simple"
    lock = ['[[package]]', 'name = "sema-lang-sdk"', 'version = "0.0.0"', 'source = { editable = "." }']
    rows = []
    for name, version, kind in (
        ("fixture-cache", "1.0", "primary-artifact-hash-verified"),
        ("fixture-fetch", "1.0", licenses.FETCH_EVIDENCE_KIND),
        ("sentencepiece", "0.2.1", licenses.SDIST_FETCH_EVIDENCE_KIND),
    ):
        wheel = f"{name}-{version}-py3-none-any.whl"
        artifacts = {"wheels": [{"url": f"https://files.pythonhosted.org/fixtures/{wheel}", "hash": "sha256:" + "a" * 64}]}
        if kind == licenses.SDIST_FETCH_EVIDENCE_KIND:
            artifact = f"{name}-{version}.tar.gz"
            artifacts["sdist"] = {"url": f"https://files.pythonhosted.org/fixtures/{artifact}", "hash": "sha256:" + "b" * 64}
            source = f"locked-artifact:{artifact}@sha256={'b' * 64}!{name}-{version}/LICENSE"
        elif kind == licenses.FETCH_EVIDENCE_KIND:
            source = f"locked-artifact:{wheel}@sha256={'a' * 64}!{name}-{version}.dist-info/LICENSE"
        else:
            source = f"uv-cache:{wheel}!{name}-{version}.dist-info/LICENSE"
        rows.append([name, version, registry, licenses.digest(artifacts), "MIT", source,
                     "sha256:" + "c" * 64, kind, "unit-fixture", today, today, "synthetic parser fixture"])
        lock.extend(["[[package]]", f"name = {json.dumps(name)}", f"version = {json.dumps(version)}",
                     f"source = {{ registry = {json.dumps(registry)} }}"])
        for field, value in artifacts.items():
            members = value if isinstance(value, list) else [value]
            encoded = ["{ " + ", ".join(f"{key} = {json.dumps(item)}" for key, item in member.items()) + " }" for member in members]
            lock.append(f"{field} = " + ("[" + ", ".join(encoded) + "]" if isinstance(value, list) else encoded[0]))
    return rows, "\n".join(lock) + "\n"


def obligations_fixture() -> list[list[str]]:
    today = datetime.now(timezone.utc).date().isoformat()
    return [
        ["python", "sdk/python/uv.lock", "fixture-mpl", "1.0", "MPL-2.0",
         "mpl-2.0-file-level", licenses.OBLIGATIONS_APPLICABILITY, licenses.OBLIGATIONS_MACHINE_CHECK,
         "unit-fixture", today, today, "synthetic scoped decision"],
        ["npm", "docs-site/package-lock.json", "node_modules/fixture-lgpl", "1.0", "LGPL-3.0",
         "lgpl-3.0-relink", licenses.OBLIGATIONS_APPLICABILITY, licenses.OBLIGATIONS_MACHINE_CHECK,
         "unit-fixture", today, today, "synthetic scoped decision"],
    ]


def write_tsv(path: Path, header, rows) -> None:
    path.write_text("\n".join("\t".join(row) for row in [header, *rows]) + "\n", encoding="utf-8")


def write_release_evidence_fixture(directory: Path) -> None:
    """Structurally valid synthetic metadata, not signed release qualification."""
    excluded = {licenses.RELEASE_SBOM_FILE, licenses.RELEASE_SUBJECTS_FILE,
                licenses.PROVENANCE_BUNDLE_FILE, licenses.SBOM_BUNDLE_FILE}
    lock = tomllib.loads((licenses.ROOT / "Cargo.lock").read_text())
    document = {
        "spdxVersion": "SPDX-2.3", "SPDXID": "SPDXRef-DOCUMENT", "dataLicense": "CC0-1.0",
        "packages": [{"name": "sema-release", "filesAnalyzed": False}] + [
            {"name": package["name"], "versionInfo": package["version"]}
            for package in lock["package"]
        ],
        "files": [{"fileName": "./" + path.name, "checksums": [{"algorithm": "SHA256", "checksumValue": sha256(path)}]}
                  for path in sorted(directory.iterdir()) if path.name not in excluded],
    }
    (directory / licenses.RELEASE_SBOM_FILE).write_text(json.dumps(document))
    subjects = {path.name: sha256(path) for path in sorted(directory.iterdir())
                if path.name not in excluded - {licenses.RELEASE_SBOM_FILE}}
    (directory / licenses.RELEASE_SUBJECTS_FILE).write_text(
        "".join(f"{digest} *{name}\n" for name, digest in subjects.items())
    )
    for filename, predicate_type, predicate in (
        (licenses.PROVENANCE_BUNDLE_FILE, "https://slsa.dev/provenance/v1",
         {"buildDefinition": {"fixture": True}, "runDetails": {"fixture": True}}),
        (licenses.SBOM_BUNDLE_FILE, "https://spdx.dev/Document/v2.3", document),
    ):
        statement = {"_type": "https://in-toto.io/Statement/v1", "predicateType": predicate_type,
                     "subject": [{"name": name, "digest": {"sha256": digest}} for name, digest in subjects.items()],
                     "predicate": predicate}
        bundle = {"mediaType": "application/vnd.dev.sigstore.bundle.v0.3+json",
                  "verificationMaterial": {"syntheticUnitFixture": True},
                  "dsseEnvelope": {"payloadType": "application/vnd.in-toto+json",
                                   "payload": base64.b64encode(json.dumps(statement).encode()).decode(),
                                   "signatures": [{"sig": base64.b64encode(b"synthetic-not-a-signature").decode()}]}}
        (directory / filename).write_text(json.dumps(bundle))


class NonRustLicenseSurfaceTest(unittest.TestCase):
    def test_exact_legal_archive_members_are_required_on_every_target(self):
        expected = licenses.expected_dist_artifacts(licenses.load_release_surface("github-cargo-dist"))
        with tempfile.TemporaryDirectory() as temporary:
            for name, policy in expected.items():
                if policy["kind"] != "executable-zip":
                    continue
                path = Path(temporary) / name
                with self.subTest(archive=name, case="valid"):
                    write_archive(path, policy)
                    self.assertEqual(licenses._validate_archive(path, policy), sha256(path))
                for notice in LEGAL_FIXTURE:
                    with self.subTest(archive=name, notice=notice, case="missing"):
                        missing = dict(LEGAL_FIXTURE)
                        del missing[notice]
                        write_archive(path, policy, legal=missing)
                        with self.assertRaisesRegex(ValueError, "member inventory"):
                            licenses._validate_archive(path, policy)
                    with self.subTest(archive=name, notice=notice, case="tampered"):
                        write_archive(path, policy, legal={**LEGAL_FIXTURE, notice: b"tampered"})
                        with self.assertRaisesRegex(ValueError, "legal bytes differ"):
                            licenses._validate_archive(path, policy)
                for case, options, message in (
                    ("unexpected", {"extra_member": True}, "member inventory"),
                    ("legacy-two-members", {"legal": {}}, "member inventory"),
                    ("duplicate", {"duplicate": "NOTICE"}, "member inventory"),
                    ("symlink", {"unsafe": "LICENSE"}, "regular file|unsafe member"),
                    ("unsafe-path", {"legal": {**LEGAL_FIXTURE, "../escape": b"x"}}, "member inventory"),
                ):
                    with self.subTest(archive=name, case=case):
                        write_archive(path, policy, **options)
                        with self.assertRaisesRegex(ValueError, message):
                            licenses._validate_archive(path, policy)

    def test_torch_exact_six_term_expression_is_deliberately_admitted(self):
        self.assertTrue(licenses.is_allowed(
            "Apache-2.0 AND Apache-2.0 WITH LLVM-exception AND BSD-2-Clause AND BSD-3-Clause AND BSL-1.0 AND MIT"
        ))
        self.assertFalse(licenses.is_allowed("Apache-2.0 AND GPL-3.0"))

    @classmethod
    def setUpClass(cls) -> None:
        cls.document = tomllib.loads(licenses.RELEASE_SURFACES.read_text())

    def setUp(self) -> None:
        patcher = mock.patch.object(licenses, "_archive_legal_bytes", return_value=LEGAL_FIXTURE)
        patcher.start()
        self.addCleanup(patcher.stop)

    @contextlib.contextmanager
    def _audit_fixture(self, case="all"):
        """Isolate check() policy behavior from real release review state."""
        decisions = [] if case == "sdist" else obligations_fixture()
        current = []
        inventory = []
        today = datetime.now(timezone.utc).date().isoformat()
        for decision_fields in decisions:
            decision = dict(zip(licenses.OBLIGATIONS_HEADER, decision_fields))
            ecosystem, lock, key, version, expression = decision_fields[:5]
            core = (ecosystem, lock, key, key, version, "fixture-source", "fixture-scope",
                    "transitive", "<all>", licenses.digest(key))
            kind = licenses.FETCH_EVIDENCE_KIND if ecosystem == "python" else None
            evidence = licenses.digest(decision_fields)
            current.append((core, expression, evidence, kind))
            status, reason, notice = licenses.expected_review(core, expression, kind, decision)
            inventory.append(core + (expression, evidence, status, "security", reason, today, notice))
        if case != "copyleft":
            core = ("python", "sdk/python/uv.lock", "sentencepiece", "sentencepiece", "0.2.1",
                    "fixture-source", "fixture-scope", "transitive", "<all>", licenses.digest("sdist"))
            evidence = licenses.digest(core)
            kind = licenses.SDIST_FETCH_EVIDENCE_KIND
            current.append((core, "MIT", evidence, kind))
            status, reason, notice = licenses.expected_review(core, "MIT", kind)
            inventory.append(core + ("MIT", evidence, status, "security", reason, today, notice))
        with tempfile.TemporaryDirectory() as temporary, contextlib.ExitStack() as stack:
            directory = Path(temporary)
            obligation_path = directory / "obligations.tsv"
            inventory_path = directory / "inventory.tsv"
            write_tsv(obligation_path, licenses.OBLIGATIONS_HEADER, decisions)
            write_tsv(inventory_path, licenses.HEADER, inventory)
            stack.enter_context(mock.patch.object(licenses, "COPYLEFT_OBLIGATIONS", obligation_path))
            stack.enter_context(mock.patch.object(licenses, "INVENTORY", inventory_path))
            stack.enter_context(mock.patch.object(licenses, "uv_rows", return_value=[row for row in current if row[0][0] == "python"]))
            stack.enter_context(mock.patch.object(licenses, "npm_rows", return_value=[row for row in current if row[0][0] == "npm"]))
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(licenses.check("github-cargo-dist"), 0)
            yield obligation_path, decisions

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
        for case in ("copyleft", "sdist"):
            with self.subTest(case=case), self._audit_fixture(case), \
                 contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(licenses.check("github-cargo-dist", surface_document=document), 1)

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
                path = directory / name
                if not path.exists():
                    path.write_text(json.dumps({"syntheticUnitFixture": True, "name": name}) + "\n")
            write_release_evidence_fixture(directory)
            licenses.validate_dist_manifest(manifest, surface, directory)
            (directory / "unreviewed-python-payload.whl").touch()
            with self.assertRaises(ValueError):
                licenses.validate_dist_manifest(manifest, surface, directory)

        forged = copy.deepcopy(document)
        forged["artifacts"]["payload.whl"] = {
            "name": "payload.whl",
            "kind": "extra-artifact",
        }
        with tempfile.TemporaryDirectory() as temporary:
            manifest = Path(temporary) / "dist-manifest.json"
            manifest.write_text(json.dumps(forged), encoding="utf-8")
            with self.assertRaises(ValueError):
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
        original_recovery = licenses.PYTHON_RECOVERY
        rows, _lock_text = python_evidence_fixture()
        with tempfile.TemporaryDirectory() as temporary:
            replacement = Path(temporary) / "python-license-evidence.tsv"
            replacement.write_text(
                "\n".join(["\t".join(licenses.EVIDENCE_HEADER)] + ["\t".join(row) for row in rows])
                + "\n"
            )
            licenses.PYTHON_EVIDENCE = replacement
            licenses.PYTHON_RECOVERY = Path(temporary) / "recovery.json"
            try:
                try:
                    baseline = licenses.python_evidence()
                except ValueError as error:
                    self.fail(f"invalid evidence test fixture: {error}")
                self.assertTrue(baseline)
                mutate(rows)
                replacement.write_text(
                    "\n".join(["\t".join(licenses.EVIDENCE_HEADER)] + ["\t".join(row) for row in rows]) + "\n"
                )
                licenses.python_evidence()
            finally:
                licenses.PYTHON_EVIDENCE = original
                licenses.PYTHON_RECOVERY = original_recovery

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

        with self.assertRaises(ValueError):
            self._patched_evidence(missing_hash)

        def non_sha_hash(rows):
            self._authenticated_row(rows)[6] = "sha256:not-a-digest"

        with self.assertRaises(ValueError):
            self._patched_evidence(non_sha_hash)

        def missing_reviewer(rows):
            self._authenticated_row(rows)[8] = "-"

        with self.assertRaises(ValueError):
            self._patched_evidence(missing_reviewer)

        def missing_expiry(rows):
            self._authenticated_row(rows)[10] = "-"

        with self.assertRaises(ValueError):
            self._patched_evidence(missing_expiry)

        today = datetime.now(timezone.utc).date()
        for reviewed, expires in (
            (today.isoformat(), "not-a-date"),
            (today.isoformat(), (today - timedelta(days=1)).isoformat()),
            ((today - timedelta(days=2)).isoformat(), (today - timedelta(days=1)).isoformat()),
        ):
            with self.subTest(reviewed=reviewed, expires=expires), self.assertRaises(ValueError):
                self._patched_evidence(lambda rows: self._authenticated_row(rows).__setitem__(slice(9, 11), [reviewed, expires]))

        def foreign_source(rows):
            self._authenticated_row(rows)[5] = "https://example.com/claim"

        with self.assertRaises(ValueError):
            self._patched_evidence(foreign_source)

        def unknown_kind(rows):
            self._authenticated_row(rows)[7] = "somebody-said-so"

        with self.assertRaises(ValueError):
            self._patched_evidence(unknown_kind)

    def test_curated_claim_rejects_authenticated_review_dates(self) -> None:
        def dated_curated_claim(rows):
            self._authenticated_row(rows)[7] = "curated-claim"
        with self.assertRaises(ValueError):
            self._patched_evidence(dated_curated_claim)

    def test_authenticated_evidence_must_name_a_locked_wheel(self) -> None:
        def forged_wheel(rows):
            self._authenticated_row(rows)[5] = "uv-cache:forged-1.0-py3-none-any.whl!forged-1.0.dist-info/LICENSE"
        with self.assertRaises(ValueError):
            self._patched_uv_rows(forged_wheel)

    def _patched_uv_rows(self, mutate) -> None:
        rows, lock_text = python_evidence_fixture()
        lock_name = "sdk/python/uv.lock"
        with tempfile.TemporaryDirectory() as temporary, contextlib.ExitStack() as stack:
            directory = Path(temporary)
            lock = directory / lock_name
            lock.parent.mkdir(parents=True)
            lock.write_text(lock_text)
            replacement = directory / "python-license-evidence.tsv"
            write_tsv(replacement, licenses.EVIDENCE_HEADER, rows)
            stack.enter_context(mock.patch.object(licenses, "ROOT", directory))
            stack.enter_context(mock.patch.object(licenses, "UV_LOCKS", (lock_name,)))
            stack.enter_context(mock.patch.object(licenses, "PYTHON_EVIDENCE", replacement))
            stack.enter_context(mock.patch.object(licenses, "PYTHON_RECOVERY", directory / "recovery.json"))
            try:
                baseline = licenses.uv_rows()
            except ValueError as error:
                self.fail(f"invalid UV test fixture: {error}")
            self.assertEqual(len(baseline), len(rows))
            mutate(rows)
            write_tsv(replacement, licenses.EVIDENCE_HEADER, rows)
            licenses.uv_rows()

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

        with self.assertRaises(ValueError):
            self._patched_uv_rows(wrong_hash)

    def test_fetch_verified_artifact_must_be_a_locked_artifact(self) -> None:
        def substitute_version(rows):
            row = self._fetch_verified_row(rows)
            row[5] = re.sub(re.escape(row[1]), "9.9.9", row[5])

        with self.assertRaises(ValueError):
            self._patched_uv_rows(substitute_version)

    def _patched_obligations(self, mutate) -> None:
        original = licenses.COPYLEFT_OBLIGATIONS
        rows = obligations_fixture()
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
                try:
                    baseline = licenses.copyleft_obligations()
                except ValueError as error:
                    self.fail(f"invalid obligations test fixture: {error}")
                self.assertTrue(baseline)
                mutate(rows)
                replacement.write_text(
                    "\n".join(["\t".join(licenses.OBLIGATIONS_HEADER)] + ["\t".join(row) for row in rows]) + "\n"
                )
                licenses.copyleft_obligations()
            finally:
                licenses.COPYLEFT_OBLIGATIONS = original

    def test_obligations_decisions_reject_incomplete_or_expired_rows(self) -> None:
        with self.assertRaises(ValueError):
            self._patched_obligations(lambda rows: rows[0].__setitem__(8, "-"))
        with self.assertRaises(ValueError):
            self._patched_obligations(lambda rows: rows[0].__setitem__(10, "-"))
        with self.assertRaises(ValueError):
            self._patched_obligations(lambda rows: rows[0].__setitem__(11, ""))

        today = datetime.now(timezone.utc).date()
        for reviewed, expires in (
            (today.isoformat(), "not-a-date"),
            (today.isoformat(), (today - timedelta(days=1)).isoformat()),
            ((today - timedelta(days=2)).isoformat(), (today - timedelta(days=1)).isoformat()),
        ):
            with self.subTest(reviewed=reviewed, expires=expires), self.assertRaises(ValueError):
                self._patched_obligations(lambda rows: rows[0].__setitem__(slice(9, 11), [reviewed, expires]))
        with self.assertRaises(ValueError):
            self._patched_obligations(lambda rows: rows[0].__setitem__(5, "gpl-anything"))
        with self.assertRaises(ValueError):
            self._patched_obligations(lambda rows: rows[0].__setitem__(6, "redistributed"))
        with self.assertRaises(ValueError):
            self._patched_obligations(lambda rows: rows[0].__setitem__(7, "trust-me"))
        with self.assertRaises(ValueError):
            self._patched_obligations(lambda rows: rows[0].__setitem__(1, "unknown/lock.json"))
        with self.assertRaises(ValueError):
            self._patched_obligations(lambda rows: rows.append(list(rows[0])))

        def class_mismatch(rows):
            for row in rows:
                if row[5] == "lgpl-3.0-relink":
                    row[5] = "mpl-2.0-file-level"
                    return
            raise AssertionError("no LGPL obligations row available")

        with self.assertRaises(ValueError):
            self._patched_obligations(class_mismatch)

    def test_unmatched_obligations_decision_is_reported(self) -> None:
        with self._audit_fixture() as (path, rows):
            extra = list(rows[0])
            extra[2] = "fixture-unused-package"
            write_tsv(path, licenses.OBLIGATIONS_HEADER, [*rows, extra])
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(licenses.check(), 1)




class NpmPrimaryEvidenceTest(unittest.TestCase):
    def test_notice_hashes_and_exact_lock_identity_are_bound(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            lock = "docs-site/package-lock.json"
            evidence = root / "npm.json"
            source = "https://registry.npmjs.org/example/-/example-1.0.0.tgz"
            sri = "sha512-" + base64.b64encode(bytes(64)).decode()
            record = {"lock": lock, "package_key": "node_modules/example", "name": "example",
                      "version": "1.0.0", "source": source, "sri": sri, "declared_license": "MIT",
                      "tarball_sha256": "a" * 64, "notices": [{"path": "package/LICENSE",
                      "text": "synthetic notice", "size": 16,
                      "sha256": hashlib.sha256(b"synthetic notice").hexdigest()}]}
            document = {"schema": 1, "kind": "technical-candidate-evidence-not-approval", "rows": [record]}
            path = root / lock
            path.parent.mkdir(parents=True)
            path.write_text(json.dumps({"packages": {"": {}, "node_modules/example": {
                "name": "example", "version": "1.0.0", "resolved": source, "integrity": sri, "license": "MIT"}}}))
            evidence.write_text(json.dumps(document))
            with mock.patch.object(licenses, "ROOT", root), mock.patch.object(licenses, "NPM_LOCKS", (lock,)), \
                 mock.patch.object(licenses, "NPM_PRIMARY_EVIDENCE", evidence):
                current = licenses.npm_rows()
                self.assertEqual(current[0][2], licenses.digest(record))
                self.assertEqual(current[0][0][6], "runtime-dependency")
                record["notices"][0]["text"] = "tampered"
                evidence.write_text(json.dumps(document))
                with self.assertRaisesRegex(ValueError, "notice bytes differ"):
                    licenses.npm_rows()
                record["notices"][0]["text"] = "synthetic notice"
                record["version"] = "2.0.0"
                evidence.write_text(json.dumps(document))
                with self.assertRaisesRegex(ValueError, "identity drift"):
                    licenses.npm_rows()
                record["version"] = "1.0.0"
                document["rows"].append(copy.deepcopy(record))
                evidence.write_text(json.dumps(document))
                with self.assertRaisesRegex(ValueError, "duplicate"):
                    licenses.npm_rows()


class NativeLegalSourceTest(unittest.TestCase):
    def test_source_inventory_missing_tampered_math_and_exact_bytes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name, relative in licenses.NATIVE_LEGAL_SOURCES.items():
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(LEGAL_FIXTURE[name])
            math = root / "crates/sema-math/THIRD-PARTY-NOTICES.txt"
            math.parent.mkdir(parents=True, exist_ok=True)
            math.write_bytes(LEGAL_FIXTURE["sema-math-NOTICES.txt"])
            with mock.patch.object(licenses, "ROOT", root):
                self.assertEqual(licenses._archive_legal_bytes(), LEGAL_FIXTURE)
                math.write_bytes(b"new source notice")
                with self.assertRaisesRegex(ValueError, "sema-math notices differ"):
                    licenses._archive_legal_bytes()
                math.write_bytes(LEGAL_FIXTURE["sema-math-NOTICES.txt"])
                corpus = root / licenses.NATIVE_LEGAL_SOURCES["THIRD-PARTY-NOTICES.txt"]
                corpus.unlink()
                with self.assertRaises(FileNotFoundError):
                    licenses._archive_legal_bytes()


class ExplicitReviewInputsTest(unittest.TestCase):
    def test_review_window_boundaries_and_invalid_inputs(self):
        today = datetime.now(timezone.utc).date()
        iso = today.isoformat()
        licenses._review_window("reviewer", iso, (today + timedelta(days=92)).isoformat(), "test")
        bad = [
            ("-", iso, iso),
            (" ", iso, iso),
            ("reviewer", "2026-1-01", iso),
            ("reviewer", "2026-02-30", iso),
            ("reviewer", (today + timedelta(days=1)).isoformat(), (today + timedelta(days=2)).isoformat()),
            ("reviewer", (today - timedelta(days=2)).isoformat(), (today - timedelta(days=1)).isoformat()),
            ("reviewer", iso, (today - timedelta(days=1)).isoformat()),
            ("reviewer", iso, (today + timedelta(days=93)).isoformat()),
        ]
        for reviewer, reviewed, expiry in bad:
            with self.subTest(values=(reviewer, reviewed, expiry)), self.assertRaises(ValueError):
                licenses._review_window(reviewer, reviewed, expiry, "test")

    def test_template_cli_requires_complete_explicit_inputs(self):
        for options in (["--template"], ["--template", "--reviewer", "reviewer"], ["--reviewed", "2026-10-12"]):
            with self.subTest(options=options), mock.patch("sys.argv", ["validator", *options]), contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    licenses.main()

    def test_template_preserves_schema_owner_and_derived_decision(self):
        today = datetime.now(timezone.utc).date().isoformat()
        core = tuple("value" for _ in licenses.HEADER[:-7])
        stdout, stderr = io.StringIO(), io.StringIO()
        with mock.patch.object(licenses, "copyleft_obligations", return_value={}), \
             mock.patch.object(licenses, "uv_rows", return_value=[(core, "MIT", "digest", "kind")]), \
             mock.patch.object(licenses, "npm_rows", return_value=[]), \
             mock.patch.object(licenses, "match_obligation", return_value=None), \
             mock.patch.object(licenses, "expected_review", return_value=("approved", "reason", "notice")), \
             contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            licenses.template("actual-reviewer", today, today)
        header, row = stdout.getvalue().splitlines()
        self.assertEqual(header.split("\t"), list(licenses.HEADER))
        self.assertEqual(row.split("\t")[-7:], ["MIT", "digest", "approved", "security", "reason", today, "notice"])
        self.assertIn("actual-reviewer", stderr.getvalue())

    def test_recovery_requires_exact_resolvable_prior_and_historical_member(self):
        prior = ["demo", "1.0", "registry", "sha256:" + "a" * 64, "MIT",
                 "uv-cache:demo.whl!demo.dist-info/LICENSE", "sha256:" + "b" * 64,
                 "primary-artifact-url-locked", "original", "2026-07-01", "2026-07-02", "original note"]
        row = dict(zip(licenses.EVIDENCE_HEADER, prior))
        key = licenses.digest(prior)
        binding = {"source": "locked-artifact:demo.whl@sha256=" + "c" * 64 + "!demo.dist-info/LICENSE",
                   "prior_row": key, "provenance": "historical-uv-binding-retained"}
        row["review_note"] += licenses.RECOVERY_MARKER + json.dumps(binding, sort_keys=True, separators=(",", ":"))
        self.assertEqual(licenses.recovery_binding(row, {key: prior}), binding)
        for rows in ({}, {key: prior[:-1] + ["tampered"]}):
            with self.assertRaises(ValueError):
                licenses.recovery_binding(row, rows)
        for column, value in (("evidence_source", "uv-cache:other.whl!demo.dist-info/LICENSE"),
                              ("evidence_kind", "primary-artifact-fetch-verified"),
                              ("evidence_sha256", "sha256:" + "d" * 64),
                              ("review_note", row["review_note"] + licenses.RECOVERY_MARKER + "{}")):
            changed = {**row, column: value}
            with self.subTest(column=column), self.assertRaises(ValueError):
                licenses.recovery_binding(changed, {key: prior})


if __name__ == "__main__":
    unittest.main()
