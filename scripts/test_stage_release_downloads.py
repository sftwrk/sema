"""Synthetic packaging regressions, never real release qualification evidence."""
import hashlib
import io
import json
from pathlib import Path
import stat
import tarfile
import tempfile
import unittest
from unittest import mock
import zipfile

import stage_release_downloads as staging


def write_bundle(path, files, *, extra=None, directory=None, link=None, duplicate=None):
    entries = list(files.items())
    if extra:
        entries.append(extra)
    if duplicate:
        entries.append((duplicate, files[duplicate]))
    if path.suffix == ".zip" or path.suffix == ".vsix":
        with zipfile.ZipFile(path, "w") as archive:
            if directory:
                archive.writestr(directory, b"")
            for name, data in entries:
                member = zipfile.ZipInfo(name)
                if name == link:
                    member.create_system = 3
                    member.external_attr = (stat.S_IFLNK | 0o777) << 16
                archive.writestr(member, data)
    else:
        with tarfile.open(path, "w:xz") as archive:
            if directory:
                member = tarfile.TarInfo(directory)
                member.type = tarfile.DIRTYPE
                archive.addfile(member)
            for name, data in entries:
                member = tarfile.TarInfo(name)
                member.size = len(data)
                if name == link:
                    member.type = tarfile.SYMTYPE
                    member.linkname = "outside"
                    member.size = 0
                archive.addfile(member, io.BytesIO(data))


class ExactArchiveMembersTest(unittest.TestCase):
    def test_exact_inventory_and_all_rejection_paths(self):
        files = {"root/LICENSE": b"synthetic license", "root/app": b"synthetic binary"}
        inventory = {name: staging.sha(data) for name, data in files.items()}
        with tempfile.TemporaryDirectory() as temporary:
            for suffix, target in ((".zip", "vscode"), (".tar.xz", "x86_64-unknown-linux-gnu")):
                path = Path(temporary) / ("fixture" + suffix)
                with self.subTest(suffix=suffix, case="valid"):
                    write_bundle(path, files)
                    self.assertEqual(staging.archive_members(path, {"root/LICENSE"}, target, inventory, []),
                                     {"root/LICENSE": files["root/LICENSE"]})
                for case, changed, options in (
                    ("missing", {"root/app": files["root/app"]}, {}),
                    ("tampered-binary", {**files, "root/app": b"altered"}, {}),
                    ("tampered-license", {**files, "root/LICENSE": b"altered"}, {}),
                    ("unexpected", files, {"extra": ("root/unreviewed.wasm", b"x")}),
                    ("directory", files, {"directory": "unexpected/"}),
                    ("link", files, {"link": "root/LICENSE"}),
                    ("duplicate", files, {"duplicate": "root/LICENSE"}),
                    ("traversal", files, {"extra": ("../escape", b"x")}),
                ):
                    with self.subTest(suffix=suffix, case=case):
                        write_bundle(path, changed, **options)
                        with self.assertRaises(ValueError):
                            staging.archive_members(path, {"root/LICENSE"}, target, inventory, [])
                with self.subTest(suffix=suffix, case="missing-inventory"):
                    write_bundle(path, files)
                    with self.assertRaises(ValueError):
                        staging.archive_members(path, {"root/LICENSE"}, target, None, [])

    def test_vsix_eight_package_notice_source_and_legal_paths_are_required(self):
        # Every value and gate below is explicitly synthetic test input in a temporary tree.
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            public = root / "docs-site/public"
            extension = root / "editors/vscode"
            extension.mkdir(parents=True)
            (root / "TERMS.txt").write_bytes(b"synthetic terms")
            for name in ("LICENSE", "NOTICE", "THIRD-PARTY-NOTICES.txt"):
                (extension / name).write_bytes(("synthetic " + name).encode())
            (root / "docs-site/src/data").mkdir(parents=True)
            (root / "docs-site/src/data/downloads.json").write_text('{"schema":1,"releases":[]}')
            (public / "downloads/evidence").mkdir(parents=True)
            report = public / "downloads/evidence/synthetic.txt"
            report.write_bytes(b"synthetic unit fixture; not release evidence")
            files = {"extension/" + name: (extension / name).read_bytes()
                     for name in ("LICENSE", "NOTICE", "THIRD-PARTY-NOTICES.txt")}
            files["extension/TERMS.txt"] = (root / "TERMS.txt").read_bytes()
            files["extension/dist/extension.js"] = b"synthetic bundle"
            archive = root / "fixture.vsix"
            evidence = root / "evidence.json"
            for case in ("tampered-notice", "wrong-legal-path", "valid"):
                with self.subTest(case=case):
                    payload = dict(files)
                    if case == "tampered-notice":
                        payload["extension/THIRD-PARTY-NOTICES.txt"] = b"incomplete SPDX labels"
                    legal = {key: {"member": "extension/" + name, "sha256": staging.sha(payload["extension/" + name])}
                             for key, name in (("license", "LICENSE"), ("terms", "TERMS.txt"), ("notice", "NOTICE"))}
                    if case == "wrong-legal-path":
                        payload["misplaced/LICENSE"] = payload.pop("extension/LICENSE")
                        legal["license"]["member"] = "misplaced/LICENSE"
                    write_bundle(archive, payload)
                    subject = {"id": "fixture", "filename": archive.name, "kind": "vscode-extension", "target": "vscode",
                               "label": "SYNTHETIC UNIT FIXTURE", "gates": {gate: "pass" for gate in staging.GATES},
                               "evidenceRefs": [{"path": "/downloads/evidence/synthetic.txt", "sha256": staging.file_sha(report)}],
                               "sha256": staging.file_sha(archive), "bytes": archive.stat().st_size, "legalMembers": legal,
                               "notices": [{"member": "extension/THIRD-PARTY-NOTICES.txt", "sha256": staging.sha(payload["extension/THIRD-PARTY-NOTICES.txt"]),
                                            "path": "/downloads/notices/fixture.txt"}],
                               "members": {name: staging.sha(data) for name, data in payload.items()}, "directories": []}
                    evidence.write_text(json.dumps({"schema": 1, "approved": True, "termsVersion": staging.TERMS_VERSION,
                        "version": "0.0.0-test", "reviewer": "SYNTHETIC UNIT FIXTURE", "sourceCommit": "0" * 40, "artifacts": [subject]}))
                    args = ["stage_release_downloads.py", "--evidence", str(evidence), "--artifacts-dir", str(root), "--repository", str(root)]
                    with mock.patch("sys.argv", args):
                        if case == "valid":
                            staging.main()
                            self.assertEqual((public / "downloads/notices/fixture.txt").read_bytes(), files["extension/THIRD-PARTY-NOTICES.txt"])
                        else:
                            with self.assertRaises(ValueError):
                                staging.main()
                            self.assertEqual(json.loads((root / "docs-site/src/data/downloads.json").read_text())["releases"], [])


if __name__ == "__main__":
    unittest.main()
