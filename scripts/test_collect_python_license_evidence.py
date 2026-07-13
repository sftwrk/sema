from __future__ import annotations

import base64
import hashlib
import io
import json
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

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


if __name__ == "__main__":
    unittest.main()
