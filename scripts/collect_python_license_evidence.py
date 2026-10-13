#!/usr/bin/env python3
"""Collect authenticated Python license evidence for the reviewed uv locks.

For every registry package occurrence in the reviewed uv locks this tool tries
to locate the exact locked wheel in the local uv cache (`$UV_CACHE_DIR`, else
`~/.cache/uv`), bind it to the lock, and extract the primary license artifact
from the unpacked `*.dist-info` tree. Two cache bindings are recognized,
strongest first, and the achieved binding is recorded per row:

- `primary-artifact-hash-verified`: the uv cache revision record embeds the
  SHA-256 that uv verified at download time and it equals the locked artifact
  hash for that wheel filename.
- `primary-artifact-url-locked`: the revision record embeds the exact locked
  artifact URL (pythonhosted URLs are immutable and content-addressed; the
  lock pins both URL and SHA-256 for the same artifact).

With `--fetch-missing` (explicit opt-in; the only mode that touches the
network) rows that cannot be authenticated locally are completed by
downloading the exact locked artifact from its lockfile-recorded URL into
`target/tmp/wheel-evidence/`. The downloaded bytes' SHA-256 must equal the
lock hash BEFORE anything is extracted; a mismatch is a fatal typed failure,
never a downgrade. No version drift, no substitute artifacts, no index
resolution: only URLs recorded in the reviewed locks are ever fetched. Wheel
evidence is recorded as `primary-artifact-fetch-verified`; an explicitly
allowlisted same-release sdist fallback is recorded separately as
`primary-sdist-license-fetch-verified`. Both use an evidence source of
`locked-artifact:<file>@sha256=<lock hash>!<member>`.
For the releases allowlisted in `SDIST_FALLBACK_RELEASES` whose locked wheels
provably ship no license artifact, fetch mode escalates to the locked sdist
(hash-verified against the lock and re-confirmed against the PyPI-published
digest) and records the root-most license member with an explicit
`wheel-absent-sdist-present` review note.

The primary artifact is the root-most `LICENSE*`/`COPYING*` member of the
dist-info tree (PEP 639 `licenses/` included); when a wheel ships none, the
`METADATA` file is used only if it declares License/License-Expression or a
license classifier. The chosen artifact must verify against its dist-info
`RECORD` entry (SHA-256 and size) and `METADATA` must carry the expected
canonical package name and exact version. Rows that cannot be authenticated
this way keep their curated claim unchanged; authenticated rows are never
downgraded (a vanished local artifact is an error, not a silent downgrade;
fetch-verified rows are kept verbatim by offline runs because reproducing
them requires the network, and fetch runs must reproduce them or fail).
Reviewer/date/expiry stamps are refreshed only when a row's evidence bytes
or expiry window actually change, so re-verification never rewrites a
previous reviewer's attribution.

The rewritten 12-column `security/python-license-evidence.tsv` is printed to
stdout; the caller reviews the diff and regenerates the dependency inventory
with `validate_non_rust_licenses.py --template --reviewer ID --reviewed YYYY-MM-DD
--review-by YYYY-MM-DD`. Cache recovery requires both `--fetch-missing` and
`--recover-cached`, plus a separate `--recovery-output` audit sidecar. Historical
UV bindings remain historical; recovery reproduces the exact original locked
wheel/member, never a replacement platform artifact or fabricated cache record.
Use `--evidence-input` for an explicitly reviewed seed ledger when dependency
identities change; collection never needs to overwrite the admitted input first.
This is technical evidence collection, not legal advice or clearance.
"""

import argparse
import base64
import csv
import hashlib
import json
import os
import re
import sys
import tarfile
import tempfile
import tomllib
import urllib.request
import zipfile
from pathlib import Path
import validate_non_rust_licenses as policy

ROOT = Path(__file__).resolve().parents[1]
EVIDENCE = ROOT / "security/python-license-evidence.tsv"
UV_LOCKS = (
    ".github/framework-oracles/uv.lock",
    ".github/quarks-oracle/uv.lock",
    ".github/science-oracles/uv.lock",
    "crates/sema-py/uv.lock",
    "packaging/pypi/uv.lock",
    "pilot/showcase/uv.lock",
    "sdk/python/uv.lock",
)
LEGACY_HEADER = (
    "name",
    "version",
    "registry",
    "artifact_digest",
    "license",
    "evidence_source",
    "evidence_sha256",
    "review_note",
)
HEADER = (
    "name",
    "version",
    "registry",
    "artifact_digest",
    "license",
    "evidence_source",
    "evidence_sha256",
    "evidence_kind",
    "reviewer",
    "reviewed",
    "expires",
    "review_note",
)
PRIMARY_KINDS = ("primary-artifact-hash-verified", "primary-artifact-url-locked")
FETCH_KIND = "primary-artifact-fetch-verified"
SDIST_FETCH_KIND = "primary-sdist-license-fetch-verified"
FETCH_KINDS = frozenset({FETCH_KIND, SDIST_FETCH_KIND})
FETCH_SOURCE_PREFIX = "locked-artifact:"
FETCH_DIR = ROOT / "target/tmp/wheel-evidence"
SDIST_FALLBACK_RELEASES = frozenset({("sentencepiece", "0.2.1")})
PYPI_REGISTRY = "https://pypi.org/simple"
AUTHENTICATED_NOTE = (
    "dist-info primary license artifact; RECORD-hash and METADATA name/version verified"
)
FETCHED_NOTE = (
    "dist-info primary license artifact; wheel fetched from the exact locked URL and "
    "SHA-256-verified against the lock before extraction; RECORD-hash and METADATA "
    "name/version verified"
)
SHA256_HEX = re.compile(r"[0-9a-f]{64}")
SAFE_ARTIFACT_NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9._%+-]*")
SAFE_DIST_INFO_NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9._+-]*\.dist-info")
MAX_RECORD_FILE_BYTES = 64 * 1024
MAX_RECORD_MANIFEST_BYTES = 16 * 1024 * 1024
MAX_ARTIFACT_BYTES = 8 * 1024 * 1024
MAX_DOWNLOAD_BYTES = 512 * 1024 * 1024
MAX_EXTRACTED_TOTAL_BYTES = 64 * 1024 * 1024
MAX_PYPI_METADATA_BYTES = 8 * 1024 * 1024
DOWNLOAD_CHUNK_BYTES = 1024 * 1024
DOWNLOAD_TIMEOUT_SECONDS = 180.0


class CollectionError(ValueError):
    """A typed, message-bearing failure of evidence collection."""


def digest_row(value: object) -> str:
    encoded = json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
    return f"sha256:{hashlib.sha256(encoded).hexdigest()}"


def bounded_bytes(path: Path, maximum: int, label: str) -> bytes:
    size = path.stat().st_size
    if size > maximum:
        raise CollectionError(f"{label} exceeds {maximum} bytes: {path} ({size})")
    return path.read_bytes()


def canonical_name(name: str) -> str:
    return re.sub(r"[-_.]+", "-", name).lower()


def lock_identities() -> dict[tuple[str, str, str, str], dict]:
    """Map evidence identity -> locked artifacts {filename: (sha256hex, url)}."""
    identities: dict[tuple[str, str, str, str], dict] = {}
    for lock in UV_LOCKS:
        data = tomllib.loads((ROOT / lock).read_text())
        for package in data["package"]:
            source = package.get("source", {}).get("registry")
            if source is None:
                continue
            artifacts = {key: package.get(key) for key in ("sdist", "wheels") if key in package}
            items = ([artifacts["sdist"]] if "sdist" in artifacts else []) + artifacts.get(
                "wheels", []
            )
            key = (package["name"], package["version"], source, digest_row(artifacts))
            entry = identities.setdefault(key, {"files": {}, "locks": set(), "sdist": None})
            entry["locks"].add(lock)
            if "sdist" in artifacts:
                sdist = artifacts["sdist"]
                entry["sdist"] = (sdist["url"], sdist["hash"])
            for item in items:
                url = item["url"]
                entry["files"][url.rsplit("/", 1)[-1]] = (
                    item["hash"].removeprefix("sha256:"),
                    url,
                )
    return identities


def read_evidence_rows(evidence: Path | None = None) -> list[dict[str, str]]:
    if evidence is None:
        evidence = EVIDENCE
    lines = evidence.read_text().splitlines()
    if not lines:
        raise CollectionError("evidence file is empty")
    header = tuple(lines[0].split("\t"))
    if header == LEGACY_HEADER:
        upgrade = True
    elif header == HEADER:
        upgrade = False
    else:
        raise CollectionError(f"unrecognized evidence header: {header}")
    rows = []
    for line in lines[1:]:
        fields = line.split("\t")
        if len(fields) != len(header):
            raise CollectionError(f"malformed evidence row: {line}")
        row = dict(zip(header, fields))
        if upgrade:
            row.update(
                evidence_kind="curated-claim", reviewer="security", reviewed="-", expires="-"
            )
        rows.append(row)
    return rows


def uv_cache_root() -> Path:
    configured = os.environ.get("UV_CACHE_DIR")
    root = Path(configured) if configured else Path.home() / ".cache" / "uv"
    wheels = root / "wheels-v5"
    if not wheels.is_dir():
        raise CollectionError(f"uv wheel cache not found: {wheels}")
    return wheels


def cache_package_dirs(wheels: Path, name: str) -> list[Path]:
    candidates = [wheels / "pypi" / canonical_name(name)]
    index = wheels / "index"
    if index.is_dir():
        candidates.extend(entry / canonical_name(name) for entry in sorted(index.iterdir()))
    return [candidate for candidate in candidates if candidate.is_dir()]


def revision_blob(unpacked: Path) -> bytes:
    blob = b""
    for suffix in (".http", ".msgpack"):
        record = unpacked.parent / (unpacked.name + suffix)
        if record.is_file():
            blob += bounded_bytes(record, MAX_RECORD_FILE_BYTES, "uv revision record")
    return blob


def bind_unpacked_wheel(entry: dict, unpacked: Path) -> tuple[str, str] | None:
    """Return (wheel filename, binding kind) when the dir binds to the lock."""
    blob = revision_blob(unpacked)
    if not blob:
        return None
    embedded = set(SHA256_HEX.findall(blob.decode("latin-1")))
    for filename, (sha, url) in sorted(entry["files"].items()):
        if unpacked.name not in filename:
            continue
        if sha in embedded:
            return filename, "primary-artifact-hash-verified"
        if url.encode() in blob:
            return filename, "primary-artifact-url-locked"
    return None


def artifact_priority(relative: str) -> tuple[int, int, str]:
    base = relative.rsplit("/", 1)[-1].lower()
    if base.startswith(("license", "licence")):
        rank = 0
    elif base.startswith("copying"):
        rank = 1
    else:
        rank = 2
    return (rank, relative.count("/"), relative)


def primary_license_artifact(dist_info: Path) -> tuple[str, bytes] | None:
    candidates = []
    for path in sorted(dist_info.rglob("*")):
        if not path.is_file():
            continue
        relative = path.relative_to(dist_info).as_posix()
        base = relative.rsplit("/", 1)[-1].lower()
        if relative.lower().startswith("licenses/") or base.startswith(
            ("license", "licence", "copying")
        ):
            candidates.append(relative)
    if candidates:
        chosen = min(candidates, key=artifact_priority)
        return chosen, bounded_bytes(dist_info / chosen, MAX_ARTIFACT_BYTES, "license artifact")
    metadata = dist_info / "METADATA"
    if metadata.is_file():
        payload = bounded_bytes(metadata, MAX_ARTIFACT_BYTES, "wheel METADATA")
        head = payload.split(b"\n\n", 1)[0].decode("utf-8", "replace")
        declares = any(
            line.startswith(("License:", "License-Expression:", "Classifier: License"))
            for line in head.splitlines()
        )
        if declares:
            return "METADATA", payload
    return None


def record_entry_matches(dist_info: Path, relative: str, payload: bytes) -> None:
    record = dist_info / "RECORD"
    if not record.is_file():
        raise CollectionError(f"dist-info RECORD missing: {dist_info}")
    text = bounded_bytes(record, MAX_RECORD_MANIFEST_BYTES, "dist-info RECORD").decode(
        "utf-8", "replace"
    )
    wanted = f"{dist_info.name}/{relative}"
    for fields in csv.reader(text.splitlines()):
        if len(fields) != 3 or fields[0] != wanted:
            continue
        scheme, _, encoded = fields[1].partition("=")
        if scheme != "sha256" or not encoded:
            raise CollectionError(f"RECORD entry for {wanted} lacks a sha256 hash")
        actual = base64.urlsafe_b64encode(hashlib.sha256(payload).digest()).rstrip(b"=")
        if actual.decode() != encoded:
            raise CollectionError(f"RECORD hash mismatch for {wanted}")
        if fields[2] and int(fields[2]) != len(payload):
            raise CollectionError(f"RECORD size mismatch for {wanted}")
        return
    raise CollectionError(f"RECORD lists no entry for {wanted}")


def verify_identity_fields(payload: bytes, name: str, version: str, label: str) -> None:
    head = payload.split(b"\n\n", 1)[0].decode("utf-8", "replace")
    fields = {}
    for line in head.splitlines():
        key, separator, value = line.partition(": ")
        if separator and key in ("Name", "Version") and key not in fields:
            fields[key] = value.strip()
    if canonical_name(fields.get("Name", "")) != canonical_name(name):
        raise CollectionError(f"{label} Name mismatch: {fields.get('Name')}")
    if fields.get("Version") != version:
        raise CollectionError(f"{label} Version mismatch: {fields.get('Version')}")


def verify_metadata_identity(dist_info: Path, name: str, version: str) -> None:
    payload = bounded_bytes(dist_info / "METADATA", MAX_ARTIFACT_BYTES, "wheel METADATA")
    verify_identity_fields(payload, name, version, f"METADATA in {dist_info}")


def authenticate(entry: dict, name: str, version: str, wheels: Path | None) -> dict[str, str] | None:
    if wheels is None:
        return None
    candidates = []
    for package_dir in cache_package_dirs(wheels, name):
        for unpacked in sorted(package_dir.iterdir()):
            if not unpacked.is_dir():
                continue
            bound = bind_unpacked_wheel(entry, unpacked)
            if bound is None:
                continue
            filename, kind = bound
            candidates.append((PRIMARY_KINDS.index(kind), filename, unpacked, kind))
    if not candidates:
        return None
    _, filename, unpacked, kind = min(candidates)
    dist_infos = [
        child
        for child in unpacked.iterdir()
        if child.is_dir() and child.name.endswith(".dist-info")
    ]
    if len(dist_infos) != 1:
        raise CollectionError(f"expected one dist-info in {unpacked}")
    dist_info = dist_infos[0]
    verify_metadata_identity(dist_info, name, version)
    primary = primary_license_artifact(dist_info)
    if primary is None:
        return {
            "absent": (
                f"hash-verified local wheel {filename} contains no license member "
                "and its METADATA declares no License/License-Expression/Classifier"
            )
        }
    relative, payload = primary
    record_entry_matches(dist_info, relative, payload)
    return {
        "evidence_source": f"uv-cache:{filename}!{dist_info.name}/{relative}",
        "evidence_sha256": f"sha256:{hashlib.sha256(payload).hexdigest()}",
        "evidence_kind": kind,
    }


def file_sha256(path: Path, maximum: int, label: str) -> str:
    size = path.stat().st_size
    if size > maximum:
        raise CollectionError(f"{label} exceeds {maximum} bytes: {path} ({size})")
    value = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(DOWNLOAD_CHUNK_BYTES), b""):
            value.update(chunk)
    return value.hexdigest()


def _urlopen(url: str):
    """Network seam; tests replace this. Only https URLs are ever passed."""
    request = urllib.request.Request(
        url, headers={"User-Agent": "sema-license-evidence-collector"}
    )
    return urllib.request.urlopen(request, timeout=DOWNLOAD_TIMEOUT_SECONDS)


def fetch_source(filename: str, sha: str, member: str) -> str:
    return f"{FETCH_SOURCE_PREFIX}{filename}@sha256={sha}!{member}"


def fetch_locked_artifact(entry: dict, filename: str, fetch_dir: Path) -> Path:
    """Download one exact locked artifact, SHA-256-verified before any use.

    The URL comes verbatim from the reviewed lock; the download is refused for
    any filename the lock does not pin, preflighted and streamed against a
    byte ceiling, and the received bytes must hash to the locked SHA-256 or
    the partial file is destroyed and collection fails. A cached file that
    already matches the lock hash is reused without touching the network.
    """
    if filename not in entry["files"]:
        raise CollectionError(
            f"refusing to fetch an artifact the lock does not pin: {filename}"
        )
    expected, url = entry["files"][filename]
    if not url.startswith("https://"):
        raise CollectionError(f"locked artifact URL is not https: {url}")
    if url.rsplit("/", 1)[-1] != filename or not SAFE_ARTIFACT_NAME.fullmatch(filename):
        raise CollectionError(f"locked artifact URL does not name {filename}: {url}")
    fetch_dir.mkdir(parents=True, exist_ok=True)
    destination = fetch_dir / filename
    if destination.is_file():
        if file_sha256(destination, MAX_DOWNLOAD_BYTES, "cached artifact") == expected:
            return destination
        destination.unlink()  # stale bytes are refetched, never trusted
    partial = fetch_dir / (filename + ".part")
    value = hashlib.sha256()
    received = 0
    try:
        with _urlopen(url) as response, partial.open("wb") as sink:
            length = response.headers.get("Content-Length")
            if length is not None and length.isdigit() and int(length) > MAX_DOWNLOAD_BYTES:
                raise CollectionError(
                    f"locked artifact exceeds the {MAX_DOWNLOAD_BYTES} byte ceiling: "
                    f"{url} ({length})"
                )
            while True:
                chunk = response.read(DOWNLOAD_CHUNK_BYTES)
                if not chunk:
                    break
                received += len(chunk)
                if received > MAX_DOWNLOAD_BYTES:
                    raise CollectionError(
                        f"download exceeded the {MAX_DOWNLOAD_BYTES} byte ceiling: {url}"
                    )
                value.update(chunk)
                sink.write(chunk)
    except BaseException:
        partial.unlink(missing_ok=True)
        raise
    actual = value.hexdigest()
    if actual != expected:
        partial.unlink(missing_ok=True)
        raise CollectionError(
            f"downloaded artifact hash mismatch for {filename}: "
            f"lock pins sha256:{expected}, received sha256:{actual}"
        )
    os.replace(partial, destination)
    return destination


def extract_wheel_dist_info(wheel: Path, workspace: Path) -> Path:
    """Extract only the single `*.dist-info/` tree of a hash-verified wheel."""
    with zipfile.ZipFile(wheel) as archive:
        members = [info for info in archive.infolist() if not info.is_dir()]
        roots = sorted(
            {
                info.filename.split("/", 1)[0]
                for info in members
                if "/" in info.filename and info.filename.split("/", 1)[0].endswith(".dist-info")
            }
        )
        if len(roots) != 1 or not SAFE_DIST_INFO_NAME.fullmatch(roots[0]):
            raise CollectionError(
                f"expected exactly one dist-info tree in {wheel.name}: {roots}"
            )
        root = roots[0]
        total = 0
        for info in members:
            name = info.filename
            if not name.startswith(root + "/"):
                continue
            if "\\" in name or any(part in ("", ".", "..") for part in name.split("/")):
                raise CollectionError(f"unsafe dist-info member path in {wheel.name}: {name}")
            if (info.external_attr >> 16) & 0o170000 == 0o120000:
                raise CollectionError(f"symlink dist-info member in {wheel.name}: {name}")
            with archive.open(info) as source:
                payload = source.read(MAX_RECORD_MANIFEST_BYTES + 1)
            if len(payload) > MAX_RECORD_MANIFEST_BYTES:
                raise CollectionError(
                    f"dist-info member exceeds {MAX_RECORD_MANIFEST_BYTES} bytes: {name}"
                )
            total += len(payload)
            if total > MAX_EXTRACTED_TOTAL_BYTES:
                raise CollectionError(
                    f"dist-info tree exceeds {MAX_EXTRACTED_TOTAL_BYTES} bytes: {wheel.name}"
                )
            target = workspace / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(payload)
    dist_info = workspace / root
    if not dist_info.is_dir():
        raise CollectionError(f"wheel ships no dist-info members: {wheel.name}")
    return dist_info


def authenticate_fetched(entry: dict, name: str, version: str, fetch_dir: Path) -> dict[str, str]:
    """Authenticate a row from exact locked wheels fetched by lock URL.

    Locked wheels are tried in deterministic (sorted-filename) order; a wheel
    that ships no license artifact is a per-wheel miss and the next locked
    wheel is tried. Integrity failures (lock-hash mismatch, METADATA identity
    drift, RECORD verification failure) are always fatal, never skipped.
    """
    wheels = sorted(filename for filename in entry["files"] if filename.endswith(".whl"))
    if not wheels:
        raise CollectionError("identity pins no wheel artifact to fetch")
    for filename in wheels:
        locked_sha = entry["files"][filename][0]
        artifact = fetch_locked_artifact(entry, filename, fetch_dir)
        with tempfile.TemporaryDirectory(dir=fetch_dir) as workspace:
            dist_info = extract_wheel_dist_info(artifact, Path(workspace))
            verify_metadata_identity(dist_info, name, version)
            primary = primary_license_artifact(dist_info)
            if primary is None:
                continue
            relative, payload = primary
            record_entry_matches(dist_info, relative, payload)
            return {
                "evidence_source": fetch_source(
                    filename, locked_sha, f"{dist_info.name}/{relative}"
                ),
                "evidence_sha256": f"sha256:{hashlib.sha256(payload).hexdigest()}",
                "evidence_kind": FETCH_KIND,
                "note": FETCHED_NOTE,
            }
    return {
        "absent": (
            f"all {len(wheels)} fetch-verified locked wheels (first {wheels[0]}) "
            "contain no license member and their METADATA declares no "
            "License/License-Expression/Classifier"
        )
    }


def pypi_published_sdist_digest(name: str, version: str, filename: str) -> str:
    """PyPI's published SHA-256 for one exact release file (corroboration only)."""
    url = f"https://pypi.org/pypi/{canonical_name(name)}/{version}/json"
    with _urlopen(url) as response:
        payload = response.read(MAX_PYPI_METADATA_BYTES + 1)
    if len(payload) > MAX_PYPI_METADATA_BYTES:
        raise CollectionError(
            f"PyPI release metadata exceeds {MAX_PYPI_METADATA_BYTES} bytes: {url}"
        )
    try:
        data = json.loads(payload)
    except ValueError as error:
        raise CollectionError(f"PyPI release metadata is not JSON: {url}") from error
    files = data.get("urls", [])
    if not isinstance(files, list):
        raise CollectionError(f"PyPI release metadata lacks a file list: {url}")
    for item in files:
        if isinstance(item, dict) and item.get("filename") == filename:
            digest = item.get("digests", {}).get("sha256", "")
            if not isinstance(digest, str) or not SHA256_HEX.fullmatch(digest):
                raise CollectionError(f"PyPI publishes no sha256 digest for {filename}")
            return digest
    raise CollectionError(f"PyPI publishes no file named {filename} for {name} {version}")


def sdist_license_evidence(
    entry: dict,
    name: str,
    version: str,
    registry: str,
    fetch_dir: Path,
    reviewed: str,
    wheel_absent: str,
) -> dict[str, str]:
    """Escalate a license-less locked wheel to the same release's locked sdist.

    Applies only to `SDIST_FALLBACK_RELEASES`. The sdist must be pinned by the
    reviewed lock, its lock hash must equal the digest PyPI publishes for the
    same filename, and the downloaded bytes must hash to that value before the
    tar is opened. Members are read in memory only; nothing is extracted to
    disk. Returns primary evidence with a `wheel-absent-sdist-present` note,
    or an `absent` finding when the sdist ships no license member either.
    """
    if entry.get("sdist") is None:
        return {"absent": f"{wheel_absent}; the lock pins no sdist to fall back to"}
    url, locked = entry["sdist"]
    locked_sha = locked.removeprefix("sha256:")
    filename = url.rsplit("/", 1)[-1]
    if registry != PYPI_REGISTRY:
        raise CollectionError(f"sdist fallback is only reviewed for PyPI rows: {registry}")
    if not filename.endswith(".tar.gz"):
        raise CollectionError(f"locked sdist is not a .tar.gz artifact: {filename}")
    published = pypi_published_sdist_digest(name, version, filename)
    if published != locked_sha:
        raise CollectionError(
            f"PyPI-published sdist digest disagrees with the lock for {filename}: "
            f"lock sha256:{locked_sha}, PyPI sha256:{published}"
        )
    artifact = fetch_locked_artifact(entry, filename, fetch_dir)
    candidates: dict[str, bytes] = {}
    identity = None
    with tarfile.open(artifact, mode="r:gz") as archive:
        for member in archive:
            if not member.isfile():
                continue  # directories, links, and specials are never evidence
            member_name = member.name
            segments = member_name.split("/")
            if "\\" in member_name or any(part in ("", ".", "..") for part in segments):
                raise CollectionError(f"unsafe sdist member path in {filename}: {member_name}")
            base = segments[-1].lower()
            is_license = base.startswith(("license", "licence", "copying"))
            is_identity = len(segments) == 2 and segments[1] == "PKG-INFO"
            if not (is_license or is_identity):
                continue
            source = archive.extractfile(member)
            if source is None:
                raise CollectionError(f"unreadable sdist member in {filename}: {member_name}")
            payload = source.read(MAX_ARTIFACT_BYTES + 1)
            if len(payload) > MAX_ARTIFACT_BYTES:
                raise CollectionError(
                    f"sdist member exceeds {MAX_ARTIFACT_BYTES} bytes: {member_name}"
                )
            if is_identity:
                if identity is not None:
                    raise CollectionError(f"multiple root PKG-INFO members in {filename}")
                identity = (segments[0], payload)
            if is_license:
                candidates[member_name] = payload
    if identity is None:
        raise CollectionError(f"locked sdist ships no root PKG-INFO: {filename}")
    top, pkg_info = identity
    verify_identity_fields(pkg_info, name, version, f"PKG-INFO in {filename}")
    rooted = {
        member: payload
        for member, payload in candidates.items()
        if member.split("/", 1)[0] == top
    }
    if not rooted:
        return {
            "absent": (
                f"{wheel_absent}; locked sdist {filename} "
                f"(sha256 {locked_sha}) also ships no license member"
            )
        }
    chosen = min(rooted, key=artifact_priority)
    payload = rooted[chosen]
    return {
        "evidence_source": fetch_source(filename, locked_sha, chosen),
        "evidence_sha256": f"sha256:{hashlib.sha256(payload).hexdigest()}",
        "evidence_kind": SDIST_FETCH_KIND,
        "note": (
            f"wheel-absent-sdist-present: {wheel_absent}; license text is the root-most "
            f"license member of locked sdist {filename}, whose sha256 {locked_sha} is "
            f"pinned by the reviewed uv lock and equal to the PyPI-published digest "
            f"(re-confirmed {reviewed}); sdist PKG-INFO name/version verified"
        ),
    }


def recover_cached(entry: dict, row: dict[str, str], fetch_dir: Path, prior_rows: dict) -> dict[str, str]:
    """Reproduce exactly the historical license without claiming a new cache event."""
    try:
        binding = policy.recovery_binding(row, prior_rows)
    except ValueError as error:
        raise CollectionError(str(error)) from error
    source = row["evidence_source"]
    filename, separator, member = source.removeprefix("uv-cache:").partition("!")
    if (
        not source.startswith("uv-cache:") or not separator
        or not filename.endswith(".whl") or filename not in entry["files"]
        or not member or row["evidence_kind"] not in PRIMARY_KINDS
    ):
        raise CollectionError("historical cache source is not an exact locked wheel/member")
    locked_source = fetch_source(filename, entry["files"][filename][0], member)
    if binding is not None and binding["source"] != locked_source:
        raise CollectionError("recovery artifact no longer matches exact lock hash")
    artifact = fetch_locked_artifact(entry, filename, fetch_dir)
    with tempfile.TemporaryDirectory(dir=fetch_dir) as workspace:
        dist_info = extract_wheel_dist_info(artifact, Path(workspace))
        verify_metadata_identity(dist_info, row["name"], row["version"])
        primary = primary_license_artifact(dist_info)
        if primary is None:
            raise CollectionError("historical wheel no longer supplies a primary license")
        relative, payload = primary
        record_entry_matches(dist_info, relative, payload)
        if f"{dist_info.name}/{relative}" != member:
            raise CollectionError("recovery selected a different primary license member")
        if f"sha256:{hashlib.sha256(payload).hexdigest()}" != row["evidence_sha256"]:
            raise CollectionError("recovery license bytes differ from historical evidence")
    note = row["review_note"]
    if binding is None:
        prior = [row[column] for column in HEADER]
        prior_digest = policy.digest(prior)
        prior_rows[prior_digest] = prior
        binding = {
            "source": locked_source,
            "prior_row": prior_digest,
            "provenance": "historical-uv-binding-retained",
        }
        note += policy.RECOVERY_MARKER + json.dumps(binding, sort_keys=True, separators=(",", ":"))
    return {**{column: row[column] for column in ("evidence_source", "evidence_sha256", "evidence_kind")}, "note": note}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reviewer", required=True)
    parser.add_argument("--reviewed", required=True)
    parser.add_argument("--expires", required=True)
    parser.add_argument("--evidence-input", type=Path, default=EVIDENCE)
    parser.add_argument(
        "--fetch-missing",
        action="store_true",
        help=(
            "download exact locked artifacts (lock URLs only, SHA-256-verified before "
            "extraction) to complete rows the local uv cache cannot authenticate"
        ),
    )
    parser.add_argument("--recover-cached", action="store_true")
    parser.add_argument("--recovery-evidence", type=Path, default=policy.PYTHON_RECOVERY)
    parser.add_argument("--recovery-output", type=Path)
    args = parser.parse_args()
    if args.recover_cached and (not args.fetch_missing or args.recovery_output is None):
        parser.error("--recover-cached requires --fetch-missing and --recovery-output")
    if args.recovery_output is not None and not args.recover_cached:
        parser.error("--recovery-output requires --recover-cached")
    if args.recovery_output is not None and args.recovery_output.resolve() in {args.evidence_input.resolve(), args.recovery_evidence.resolve()}:
        parser.error("--recovery-output must not overwrite an input ledger or sidecar")
    try:
        policy._review_window(args.reviewer, args.reviewed, args.expires, "Python evidence review")
        prior_rows = policy.read_recovery_rows(args.recovery_evidence)
    except ValueError as error:
        raise CollectionError(str(error)) from error

    identities = lock_identities()
    try:
        wheels = uv_cache_root()
    except CollectionError:
        if not args.fetch_missing:
            raise
        wheels = None  # opt-in fetch mode treats a missing cache as "no local candidates"
    rows = read_evidence_rows(args.evidence_input)
    keyed = {(row["name"], row["version"], row["registry"], row["artifact_digest"]): row for row in rows}
    if len(keyed) != len(rows):
        raise CollectionError("duplicate evidence identity")
    if set(keyed) != set(identities):
        raise CollectionError("evidence identities drifted from the reviewed uv locks")

    upgraded = fetched = absent = unchanged = curated = kept_fetched = 0
    for key, row in keyed.items():
        entry = identities[key]
        name, version, registry, _artifact_digest = key
        previously_cached = row["evidence_kind"] in PRIMARY_KINDS
        previously_fetched = row["evidence_kind"] in FETCH_KINDS
        try:
            binding = policy.recovery_binding(row, prior_rows)
        except ValueError as error:
            raise CollectionError(str(error)) from error
        result = authenticate(entry, name, version, wheels)
        if previously_cached:
            if result is not None and "absent" not in result:
                different_wheel = result["evidence_source"].partition("!")[0] != row["evidence_source"].partition("!")[0]
                stronger_binding = (
                    row["evidence_kind"] == "primary-artifact-url-locked"
                    and result["evidence_kind"] == "primary-artifact-hash-verified"
                    and result["evidence_source"] == row["evidence_source"]
                    and result["evidence_sha256"] == row["evidence_sha256"]
                )
                if args.recover_cached and (different_wheel or stronger_binding):
                    # Reproduce the original locked wheel even if the cache now
                    # authenticates another wheel or a stronger binding. The
                    # historical kind remains unchanged in the recovery row.
                    result = recover_cached(entry, row, FETCH_DIR, prior_rows)
                else:
                    if any(result[column] != row[column] for column in ("evidence_source", "evidence_sha256", "evidence_kind")):
                        raise CollectionError("cache authentication changed historical evidence binding")
                    result["note"] = row["review_note"]
            elif args.recover_cached:
                result = recover_cached(entry, row, FETCH_DIR, prior_rows)
            if binding is not None:
                bound = policy.FETCH_EVIDENCE_SOURCE.fullmatch(binding["source"])
                if bound["artifact"] not in entry["files"] or entry["files"][bound["artifact"]][0] != bound["sha256"]:
                    raise CollectionError("recovery artifact drifted from locked hash")
        if (
            args.fetch_missing
            and not previously_cached
            and (result is None or "absent" in result)
        ):
            result = authenticate_fetched(entry, name, version, FETCH_DIR)
        if (
            result is not None
            and "absent" in result
            and args.fetch_missing
            and not previously_cached
            and (name, version) in SDIST_FALLBACK_RELEASES
        ):
            result = sdist_license_evidence(
                entry, name, version, registry, FETCH_DIR, args.reviewed, result["absent"]
            )
        if result is None:
            if previously_cached:
                raise CollectionError(
                    f"previously authenticated evidence no longer reproducible: {key[:2]}"
                )
            if previously_fetched:
                # Reproducing fetch-verified evidence needs the network; offline
                # runs keep the row verbatim instead of downgrading it.
                kept_fetched += 1
                continue
            curated += 1
            continue
        if "absent" in result:
            if previously_cached or (previously_fetched and args.fetch_missing):
                raise CollectionError(
                    f"previously authenticated evidence no longer reproducible: {key[:2]}"
                )
            if previously_fetched:
                kept_fetched += 1
                continue
            note = f"{result['absent']}; checked {args.reviewed} by {args.reviewer}"
            if note not in row["review_note"]:
                row["review_note"] = f"{row['review_note']}; {note}"
            absent += 1
            continue
        updates = dict(result)
        updates["review_note"] = updates.pop("note", AUTHENTICATED_NOTE)
        if (
            all(row[field] == value for field, value in updates.items())
            and row["expires"] == args.expires
        ):
            unchanged += 1
            continue
        if previously_cached and row["expires"] == args.expires:
            # Adding recovery provenance is not permission to renew approval.
            row.update(updates)
            unchanged += 1
            continue
        row.update(updates)
        row.update(reviewer=args.reviewer, reviewed=args.reviewed, expires=args.expires)
        if updates["evidence_kind"] in FETCH_KINDS:
            fetched += 1
        else:
            upgraded += 1

    if args.recovery_output is not None:
        # Publish only after every identity succeeds. The input stays untouched.
        args.recovery_output.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(mode="w", dir=args.recovery_output.parent, delete=False) as stream:
            json.dump({"schema": 1, "rows": prior_rows}, stream, sort_keys=True, indent=2)
            stream.write("\n")
            temporary = Path(stream.name)
        temporary.replace(args.recovery_output)

    print("\t".join(HEADER))
    for key in sorted(keyed):
        print("\t".join(keyed[key][column] for column in HEADER))
    summary = (
        f"authenticated={upgraded} fetch-verified={fetched} unchanged={unchanged} "
        f"license-artifact-absent={absent} curated={curated} kept-fetch-verified={kept_fetched}"
    )
    print(f"collect-python-license-evidence: {summary}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except CollectionError as error:
        print(f"collect-python-license-evidence: ERROR {error}", file=sys.stderr)
        raise SystemExit(1)
