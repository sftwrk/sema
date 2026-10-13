from __future__ import annotations

import base64
import contextlib
import copy
import hashlib
import io
import json
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from datetime import datetime, timedelta, timezone
from unittest import mock

import collect_python_license_evidence as collect

HOST = "https://files.pythonhosted.org/packages/aa"


def record_digest(payload: bytes) -> str:
    return base64.urlsafe_b64encode(hashlib.sha256(payload).digest()).rstrip(b"=").decode()


def build_wheel(
    name: str = "demo",
    version: str = "1.0",
    with_license: bool = True,
    declare_license: bool = False,
    metadata_version: str | None = None,
    record_quoted: bool = False,
    extra_members: dict[str, bytes] | None = None,
) -> bytes:
    dist = f"{name}-{version}.dist-info"
    license_line = "License: MIT\n" if declare_license else ""
    metadata = (
        f"Metadata-Version: 2.1\nName: {name}\nVersion: {metadata_version or version}\n"
        f"{license_line}\nbody\n"
    ).encode()
    members: dict[str, bytes] = {f"{name}/__init__.py": b"", f"{dist}/METADATA": metadata}
    if with_license:
        members[f"{dist}/licenses/LICENSE"] = b"MIT license text\n"
    rows = []
    for member, payload in members.items():
        path = f'"{member}"' if record_quoted else member
        rows.append(f"{path},sha256={record_digest(payload)},{len(payload)}")
    rows.append(f"{dist}/RECORD,,")
    members[f"{dist}/RECORD"] = ("\n".join(rows) + "\n").encode()
    members.update(extra_members or {})
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        for member, payload in members.items():
            archive.writestr(member, payload)
    return buffer.getvalue()


def build_sdist(
    name: str = "demo",
    version: str = "1.0",
    with_license: bool = True,
    pkg_version: str | None = None,
) -> bytes:
    top = f"{name}-{version}"
    pkg_info = (
        f"Metadata-Version: 2.1\nName: {name}\nVersion: {pkg_version or version}\n"
    ).encode()
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz") as archive:

        def add(path: str, payload: bytes) -> None:
            info = tarfile.TarInfo(path)
            info.size = len(payload)
            archive.addfile(info, io.BytesIO(payload))

        add(f"{top}/PKG-INFO", pkg_info)
        add(f"{top}/setup.py", b"")
        if with_license:
            add(f"{top}/LICENSE", b"Apache License 2.0 text\n")
    return buffer.getvalue()


def entry_for(files: dict[str, bytes], sdist_filename: str | None = None) -> dict:
    entry = {
        "files": {
            filename: (hashlib.sha256(payload).hexdigest(), f"{HOST}/{filename}")
            for filename, payload in files.items()
        },
        "locks": {"sdk/python/uv.lock"},
        "sdist": None,
    }
    if sdist_filename is not None:
        sha = entry["files"][sdist_filename][0]
        entry["sdist"] = (f"{HOST}/{sdist_filename}", f"sha256:{sha}")
    return entry


class StubResponse:
    def __init__(self, payload: bytes, content_length: bool = True):
        self._stream = io.BytesIO(payload)
        self.headers = {"Content-Length": str(len(payload))} if content_length else {}

    def read(self, amount: int = -1) -> bytes:
        return self._stream.read(amount)

    def __enter__(self) -> "StubResponse":
        return self

    def __exit__(self, *exc: object) -> bool:
        return False


class CollectFetchPathTest(unittest.TestCase):
    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.fetch_dir = Path(temporary.name)
        self.calls: list[str] = []
        self._urlopen = collect._urlopen
        self.addCleanup(setattr, collect, "_urlopen", self._urlopen)

    def serve(self, mapping: dict[str, bytes], content_length: bool = True) -> None:
        def _open(url: str) -> StubResponse:
            self.calls.append(url)
            if url not in mapping:
                raise AssertionError(f"unexpected URL fetched: {url}")
            return StubResponse(mapping[url], content_length=content_length)

        collect._urlopen = _open

    def refuse_network(self) -> None:
        def _open(url: str) -> StubResponse:
            raise AssertionError(f"network touched for {url}")

        collect._urlopen = _open

    def test_fetch_refuses_unpinned_forged_or_insecure_urls(self) -> None:
        wheel = build_wheel()
        entry = entry_for({"demo-1.0-py3-none-any.whl": wheel})
        self.refuse_network()
        with self.assertRaisesRegex(collect.CollectionError, "lock does not pin"):
            collect.fetch_locked_artifact(entry, "other-2.0-py3-none-any.whl", self.fetch_dir)
        sha = entry["files"]["demo-1.0-py3-none-any.whl"][0]
        forged = {"files": {"demo-1.0-py3-none-any.whl": (sha, f"{HOST}/other-2.0.whl")}}
        with self.assertRaisesRegex(collect.CollectionError, "does not name"):
            collect.fetch_locked_artifact(forged, "demo-1.0-py3-none-any.whl", self.fetch_dir)
        insecure = {
            "files": {
                "demo-1.0-py3-none-any.whl": (
                    sha,
                    "http://files.pythonhosted.org/packages/aa/demo-1.0-py3-none-any.whl",
                )
            }
        }
        with self.assertRaisesRegex(collect.CollectionError, "not https"):
            collect.fetch_locked_artifact(insecure, "demo-1.0-py3-none-any.whl", self.fetch_dir)

    def test_downloaded_hash_mismatch_is_fatal_and_leaves_no_artifact(self) -> None:
        wheel = build_wheel()
        entry = entry_for({"demo-1.0-py3-none-any.whl": wheel})
        self.serve({f"{HOST}/demo-1.0-py3-none-any.whl": wheel + b"tampered"})
        with self.assertRaisesRegex(collect.CollectionError, "hash mismatch"):
            collect.fetch_locked_artifact(entry, "demo-1.0-py3-none-any.whl", self.fetch_dir)
        self.assertFalse((self.fetch_dir / "demo-1.0-py3-none-any.whl").exists())
        self.assertFalse((self.fetch_dir / "demo-1.0-py3-none-any.whl.part").exists())

    def test_substitute_version_wheel_is_rejected(self) -> None:
        wheel = build_wheel(metadata_version="9.9.9")
        entry = entry_for({"demo-1.0-py3-none-any.whl": wheel})
        self.serve({f"{HOST}/demo-1.0-py3-none-any.whl": wheel})
        with self.assertRaisesRegex(collect.CollectionError, "Version mismatch"):
            collect.authenticate_fetched(entry, "demo", "1.0", self.fetch_dir)

    def test_cached_artifact_is_reused_without_network(self) -> None:
        wheel = build_wheel()
        entry = entry_for({"demo-1.0-py3-none-any.whl": wheel})
        self.fetch_dir.mkdir(exist_ok=True)
        (self.fetch_dir / "demo-1.0-py3-none-any.whl").write_bytes(wheel)
        self.refuse_network()
        path = collect.fetch_locked_artifact(entry, "demo-1.0-py3-none-any.whl", self.fetch_dir)
        self.assertEqual(path.read_bytes(), wheel)

    def test_stale_cached_bytes_are_refetched_and_verified(self) -> None:
        wheel = build_wheel()
        entry = entry_for({"demo-1.0-py3-none-any.whl": wheel})
        (self.fetch_dir / "demo-1.0-py3-none-any.whl").write_bytes(b"corrupted")
        self.serve({f"{HOST}/demo-1.0-py3-none-any.whl": wheel})
        path = collect.fetch_locked_artifact(entry, "demo-1.0-py3-none-any.whl", self.fetch_dir)
        self.assertEqual(path.read_bytes(), wheel)
        self.assertEqual(self.calls, [f"{HOST}/demo-1.0-py3-none-any.whl"])

    def test_download_ceilings_are_preflighted_and_enforced(self) -> None:
        wheel = build_wheel()
        entry = entry_for({"demo-1.0-py3-none-any.whl": wheel})
        self.serve({f"{HOST}/demo-1.0-py3-none-any.whl": wheel})
        original = collect.MAX_DOWNLOAD_BYTES
        self.addCleanup(setattr, collect, "MAX_DOWNLOAD_BYTES", original)
        collect.MAX_DOWNLOAD_BYTES = 8
        with self.assertRaisesRegex(collect.CollectionError, "byte ceiling"):
            collect.fetch_locked_artifact(entry, "demo-1.0-py3-none-any.whl", self.fetch_dir)
        self.serve({f"{HOST}/demo-1.0-py3-none-any.whl": wheel}, content_length=False)
        with self.assertRaisesRegex(collect.CollectionError, "exceeded the 8 byte ceiling"):
            collect.fetch_locked_artifact(entry, "demo-1.0-py3-none-any.whl", self.fetch_dir)
        self.assertFalse((self.fetch_dir / "demo-1.0-py3-none-any.whl.part").exists())

    def test_wheel_without_license_falls_through_to_next_locked_wheel(self) -> None:
        bare = build_wheel(with_license=False)
        licensed = build_wheel()
        entry = entry_for(
            {
                "demo-1.0-cp312-cp312-aaa_bare.whl": bare,
                "demo-1.0-py3-none-any.whl": licensed,
            }
        )
        self.serve(
            {
                f"{HOST}/demo-1.0-cp312-cp312-aaa_bare.whl": bare,
                f"{HOST}/demo-1.0-py3-none-any.whl": licensed,
            }
        )
        result = collect.authenticate_fetched(entry, "demo", "1.0", self.fetch_dir)
        self.assertEqual(result["evidence_kind"], collect.FETCH_KIND)
        sha = entry["files"]["demo-1.0-py3-none-any.whl"][0]
        self.assertEqual(
            result["evidence_source"],
            f"locked-artifact:demo-1.0-py3-none-any.whl@sha256={sha}"
            "!demo-1.0.dist-info/licenses/LICENSE",
        )

    def test_all_wheels_without_license_report_absence(self) -> None:
        bare_a = build_wheel(with_license=False)
        bare_b = build_wheel(with_license=False, extra_members={"demo/extra.py": b""})
        entry = entry_for(
            {
                "demo-1.0-cp312-cp312-aaa.whl": bare_a,
                "demo-1.0-py3-none-any.whl": bare_b,
            }
        )
        self.serve(
            {
                f"{HOST}/demo-1.0-cp312-cp312-aaa.whl": bare_a,
                f"{HOST}/demo-1.0-py3-none-any.whl": bare_b,
            }
        )
        result = collect.authenticate_fetched(entry, "demo", "1.0", self.fetch_dir)
        self.assertIn("all 2 fetch-verified locked wheels", result["absent"])

    def test_metadata_declared_license_counts_when_no_license_member(self) -> None:
        wheel = build_wheel(with_license=False, declare_license=True)
        entry = entry_for({"demo-1.0-py3-none-any.whl": wheel})
        self.serve({f"{HOST}/demo-1.0-py3-none-any.whl": wheel})
        result = collect.authenticate_fetched(entry, "demo", "1.0", self.fetch_dir)
        self.assertTrue(result["evidence_source"].endswith("!demo-1.0.dist-info/METADATA"))

    def test_csv_quoted_record_paths_verify(self) -> None:
        wheel = build_wheel(record_quoted=True)
        entry = entry_for({"demo-1.0-py3-none-any.whl": wheel})
        self.serve({f"{HOST}/demo-1.0-py3-none-any.whl": wheel})
        result = collect.authenticate_fetched(entry, "demo", "1.0", self.fetch_dir)
        self.assertEqual(result["evidence_kind"], collect.FETCH_KIND)

    def test_multiple_dist_info_trees_and_traversal_members_fail(self) -> None:
        doubled = build_wheel(extra_members={"other-2.0.dist-info/METADATA": b"Name: other\n"})
        entry = entry_for({"demo-1.0-py3-none-any.whl": doubled})
        self.serve({f"{HOST}/demo-1.0-py3-none-any.whl": doubled})
        with self.assertRaisesRegex(collect.CollectionError, "exactly one dist-info tree"):
            collect.authenticate_fetched(entry, "demo", "1.0", self.fetch_dir)
        traversal = build_wheel(extra_members={"demo-1.0.dist-info/../evil": b"x"})
        entry = entry_for({"demo-1.0-py3-none-any.whl": traversal})
        self.serve({f"{HOST}/demo-1.0-py3-none-any.whl": traversal})
        with self.assertRaisesRegex(collect.CollectionError, "unsafe dist-info member path"):
            collect.authenticate_fetched(entry, "demo", "1.0", self.fetch_dir)

    def pypi_payload(self, filename: str, sha: str) -> bytes:
        return json.dumps({"urls": [{"filename": filename, "digests": {"sha256": sha}}]}).encode()

    def test_sdist_fallback_binds_lock_and_pypi_digests(self) -> None:
        sdist = build_sdist()
        entry = entry_for({"demo-1.0.tar.gz": sdist}, sdist_filename="demo-1.0.tar.gz")
        sha = entry["files"]["demo-1.0.tar.gz"][0]
        self.serve(
            {
                f"{HOST}/demo-1.0.tar.gz": sdist,
                "https://pypi.org/pypi/demo/1.0/json": self.pypi_payload("demo-1.0.tar.gz", sha),
            }
        )
        result = collect.sdist_license_evidence(
            entry, "demo", "1.0", collect.PYPI_REGISTRY, self.fetch_dir, "2026-07-12", "no wheel"
        )
        self.assertEqual(result["evidence_kind"], collect.SDIST_FETCH_KIND)
        self.assertEqual(
            result["evidence_source"],
            f"locked-artifact:demo-1.0.tar.gz@sha256={sha}!demo-1.0/LICENSE",
        )
        self.assertIn("wheel-absent-sdist-present: no wheel", result["note"])
        self.assertIn("PyPI-published digest", result["note"])

    def test_sdist_fallback_rejects_pypi_digest_disagreement(self) -> None:
        sdist = build_sdist()
        entry = entry_for({"demo-1.0.tar.gz": sdist}, sdist_filename="demo-1.0.tar.gz")
        self.serve(
            {
                "https://pypi.org/pypi/demo/1.0/json": self.pypi_payload(
                    "demo-1.0.tar.gz", "0" * 64
                ),
            }
        )
        with self.assertRaisesRegex(collect.CollectionError, "disagrees with the lock"):
            collect.sdist_license_evidence(
                entry, "demo", "1.0", collect.PYPI_REGISTRY, self.fetch_dir, "2026-07-12", "x"
            )

    def test_sdist_fallback_requires_pypi_registry(self) -> None:
        sdist = build_sdist()
        entry = entry_for({"demo-1.0.tar.gz": sdist}, sdist_filename="demo-1.0.tar.gz")
        self.refuse_network()
        with self.assertRaisesRegex(collect.CollectionError, "only reviewed for PyPI rows"):
            collect.sdist_license_evidence(
                entry, "demo", "1.0", "https://example.com/simple", self.fetch_dir, "d", "x"
            )

    def test_sdist_without_license_reports_absence(self) -> None:
        sdist = build_sdist(with_license=False)
        entry = entry_for({"demo-1.0.tar.gz": sdist}, sdist_filename="demo-1.0.tar.gz")
        sha = entry["files"]["demo-1.0.tar.gz"][0]
        self.serve(
            {
                f"{HOST}/demo-1.0.tar.gz": sdist,
                "https://pypi.org/pypi/demo/1.0/json": self.pypi_payload("demo-1.0.tar.gz", sha),
            }
        )
        result = collect.sdist_license_evidence(
            entry, "demo", "1.0", collect.PYPI_REGISTRY, self.fetch_dir, "2026-07-12", "no wheel"
        )
        self.assertIn("also ships no license member", result["absent"])

    def test_sdist_pkg_info_identity_mismatch_is_fatal(self) -> None:
        sdist = build_sdist(pkg_version="9.9.9")
        entry = entry_for({"demo-1.0.tar.gz": sdist}, sdist_filename="demo-1.0.tar.gz")
        sha = entry["files"]["demo-1.0.tar.gz"][0]
        self.serve(
            {
                f"{HOST}/demo-1.0.tar.gz": sdist,
                "https://pypi.org/pypi/demo/1.0/json": self.pypi_payload("demo-1.0.tar.gz", sha),
            }
        )
        with self.assertRaisesRegex(collect.CollectionError, "Version mismatch"):
            collect.sdist_license_evidence(
                entry, "demo", "1.0", collect.PYPI_REGISTRY, self.fetch_dir, "2026-07-12", "x"
            )


class CollectorReviewDatesTest(unittest.TestCase):
    def test_invalid_windows_fail_before_collection(self):
        today = datetime.now(timezone.utc).date()
        cases = [
            ("-", today.isoformat(), today.isoformat()),
            ("reviewer", "2026-1-01", today.isoformat()),
            ("reviewer", (today + timedelta(days=1)).isoformat(), (today + timedelta(days=2)).isoformat()),
            ("reviewer", today.isoformat(), (today - timedelta(days=1)).isoformat()),
            ("reviewer", (today - timedelta(days=2)).isoformat(), (today - timedelta(days=1)).isoformat()),
            ("reviewer", today.isoformat(), (today + timedelta(days=93)).isoformat()),
        ]
        for reviewer, reviewed, expires in cases:
            with self.subTest(values=(reviewer, reviewed, expires)), \
                 mock.patch("sys.argv", ["collector", "--reviewer", reviewer, "--reviewed", reviewed, "--expires", expires]), \
                 mock.patch.object(collect, "lock_identities", side_effect=AssertionError("collection started")), \
                 self.assertRaises(collect.CollectionError):
                collect.main()


class CacheRecoveryMainTest(unittest.TestCase):
    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.directory = Path(temporary.name)
        self.filename = "demo-1.0-py3-none-any.whl"
        self.wheel = build_wheel()
        self.entry = entry_for({self.filename: self.wheel})
        today = datetime.now(timezone.utc).date()
        self.today = today.isoformat()
        self.expiry = (today + timedelta(days=30)).isoformat()
        self.row = dict(zip(collect.HEADER, (
            "demo", "1.0", collect.PYPI_REGISTRY, "sha256:" + "a" * 64, "MIT",
            f"uv-cache:{self.filename}!demo-1.0.dist-info/licenses/LICENSE",
            "sha256:" + hashlib.sha256(b"MIT license text\n").hexdigest(),
            "primary-artifact-hash-verified", "original-reviewer", self.today, self.expiry,
            "historical authenticated review",
        )))
        self.key = tuple(self.row[column] for column in collect.HEADER[:4])
        self.output = self.directory / "recovery-output.json"
        self.prior = self.directory / "recovery-input.json"

    def invoke(self, row=None, recover=False, fetch=False, entry=None, expiry=None):
        argv = ["collector", "--reviewer", "new-reviewer", "--reviewed", self.today,
                "--expires", expiry or self.expiry, "--recovery-evidence", str(self.prior)]
        if fetch or recover:
            argv.append("--fetch-missing")
        if recover:
            argv.extend(("--recover-cached", "--recovery-output", str(self.output)))
        self.stdout = io.StringIO()
        with contextlib.ExitStack() as stack:
            stack.enter_context(mock.patch("sys.argv", argv))
            stack.enter_context(mock.patch.object(collect, "uv_cache_root", return_value=None))
            stack.enter_context(mock.patch.object(collect, "lock_identities", return_value={self.key: entry or self.entry}))
            stack.enter_context(mock.patch.object(collect, "read_evidence_rows", return_value=[copy.deepcopy(row or self.row)]))
            stack.enter_context(mock.patch.object(collect, "FETCH_DIR", self.directory))
            network = stack.enter_context(mock.patch.object(collect, "_urlopen", return_value=StubResponse(self.wheel)))
            stack.enter_context(contextlib.redirect_stdout(self.stdout))
            stack.enter_context(contextlib.redirect_stderr(io.StringIO()))
            collect.main()
            if not fetch and not recover:
                network.assert_not_called()
        return dict(zip(collect.HEADER, self.stdout.getvalue().splitlines()[1].split("\t")))

    def test_missing_cache_offline_and_fetch_only_fail_without_partial_output(self):
        for fetch in (False, True):
            with self.subTest(fetch=fetch), mock.patch.object(collect, "fetch_locked_artifact", side_effect=AssertionError("network")):
                with self.assertRaises(collect.CollectionError):
                    self.invoke(fetch=fetch)
                self.assertEqual(self.stdout.getvalue(), "")
                self.assertFalse(self.output.exists())

    def test_exact_recovery_retains_provenance_and_attribution_and_is_idempotent(self):
        result = self.invoke(recover=True)
        for column in collect.HEADER[:-1]:
            self.assertEqual(result[column], self.row[column])
        prior_rows = collect.policy.read_recovery_rows(self.output)
        self.assertIsNotNone(collect.policy.recovery_binding(result, prior_rows))
        self.output.rename(self.prior)
        repeated = self.invoke(row=result, recover=True)
        self.assertEqual(repeated, result)
        renewed = self.invoke(row=result, recover=True, expiry=(datetime.now(timezone.utc).date() + timedelta(days=31)).isoformat())
        self.assertEqual(renewed["reviewer"], "new-reviewer")
        self.assertNotEqual(collect.policy.digest(list(result.values())), collect.policy.digest(list(renewed.values())))

    def test_stronger_cache_binding_requires_opt_in_and_retains_historical_kind(self):
        row = {**self.row, "evidence_kind": "primary-artifact-url-locked"}
        stronger = {column: self.row[column] for column in ("evidence_source", "evidence_sha256", "evidence_kind")}
        with mock.patch.object(collect, "authenticate", return_value=stronger):
            with self.assertRaises(collect.CollectionError):
                self.invoke(row=row, fetch=True)
            self.assertEqual(self.stdout.getvalue(), "")
            result = self.invoke(row=row, recover=True)
        for column in collect.HEADER[:-1]:
            self.assertEqual(result[column], row[column])
        binding = collect.policy.recovery_binding(result, collect.policy.read_recovery_rows(self.output))
        self.assertIsNotNone(binding)

    def test_stronger_kind_does_not_mask_changed_license_or_member(self):
        row = {**self.row, "evidence_kind": "primary-artifact-url-locked"}
        for changed in (
            {"evidence_sha256": "sha256:" + "c" * 64},
            {"evidence_source": self.row["evidence_source"] + ".changed"},
        ):
            stronger = {column: self.row[column] for column in ("evidence_source", "evidence_sha256", "evidence_kind")}
            stronger.update(changed)
            with self.subTest(changed=changed), mock.patch.object(collect, "authenticate", return_value=stronger), \
                 mock.patch.object(collect, "recover_cached", side_effect=AssertionError("integrity downgraded")):
                with self.assertRaises(collect.CollectionError):
                    self.invoke(row=row, recover=True)
            self.assertEqual(self.stdout.getvalue(), "")
            self.assertFalse(self.output.exists())

    def test_alternative_cached_wheel_still_recovers_original(self):
        alternative = {column: self.row[column] for column in ("evidence_source", "evidence_sha256", "evidence_kind")}
        alternative["evidence_source"] = alternative["evidence_source"].replace(self.filename, "demo-1.0-cp312-win_amd64.whl")
        with mock.patch.object(collect, "authenticate", return_value=alternative):
            result = self.invoke(recover=True)
        self.assertEqual(result["evidence_source"], self.row["evidence_source"])

    def test_cache_integrity_error_is_not_a_recoverable_miss(self):
        with mock.patch.object(collect, "authenticate", side_effect=collect.CollectionError("RECORD integrity")), \
             mock.patch.object(collect, "recover_cached", side_effect=AssertionError("integrity downgraded")):
            with self.assertRaisesRegex(collect.CollectionError, "RECORD integrity"):
                self.invoke(recover=True)
        self.assertEqual(self.stdout.getvalue(), "")
        self.assertFalse(self.output.exists())

    def test_alternative_platform_cannot_replace_original(self):
        entry = entry_for({"demo-1.0-cp312-win_amd64.whl": self.wheel})
        with self.assertRaises(collect.CollectionError):
            self.invoke(recover=True, entry=entry)
        self.assertEqual(self.stdout.getvalue(), "")
        self.assertFalse(self.output.exists())

    def test_changed_member_license_hash_and_lock_hash_are_fatal(self):
        for change in ("member", "license", "lock", "record", "metadata", "absent"):
            with self.subTest(change=change):
                row = dict(self.row)
                entry = copy.deepcopy(self.entry)
                if change == "member":
                    row["evidence_source"] = row["evidence_source"].replace("licenses/LICENSE", "LICENSE")
                elif change == "license":
                    row["evidence_sha256"] = "sha256:" + "b" * 64
                elif change == "lock":
                    entry["files"][self.filename] = ("b" * 64, f"{HOST}/{self.filename}")
                else:
                    self.wheel = build_wheel(
                        with_license=change != "absent",
                        metadata_version="2.0" if change == "metadata" else None,
                        extra_members={"demo-1.0.dist-info/licenses/LICENSE": b"altered"} if change == "record" else None,
                    )
                    entry = entry_for({self.filename: self.wheel})
                (self.directory / self.filename).unlink(missing_ok=True)
                with self.assertRaises(collect.CollectionError):
                    self.invoke(row=row, recover=True, entry=entry)
                self.assertEqual(self.stdout.getvalue(), "")
                self.assertFalse(self.output.exists())

    def test_missing_prior_row_is_fatal(self):
        result = self.invoke(recover=True)
        self.output.unlink()
        with self.assertRaisesRegex(collect.CollectionError, "audit binding"):
            self.invoke(row=result, recover=True)
        self.assertEqual(self.stdout.getvalue(), "")

    def test_recovery_requires_explicit_network_opt_in(self):
        with mock.patch("sys.argv", ["collector", "--reviewer", "reviewer", "--reviewed", self.today,
                                   "--expires", self.expiry, "--recover-cached",
                                   "--recovery-output", str(self.output)]), contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit):
                collect.main()


if __name__ == "__main__":
    unittest.main()
