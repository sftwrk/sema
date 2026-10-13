#!/usr/bin/env python3
import argparse
import base64
import binascii
import contextlib
import hashlib
import json
import os
import re
import stat
import struct
import sys
import tarfile
import tomllib
import zipfile
from collections import Counter
from datetime import datetime, timezone
from io import BufferedReader
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[1]
INVENTORY = ROOT / "security/non-rust-licenses.tsv"
ADVISORY_EXCEPTIONS = ROOT / "security/advisory-exceptions.tsv"
PYTHON_EVIDENCE = ROOT / "security/python-license-evidence.tsv"
PYTHON_RECOVERY = ROOT / "security/python-license-recovery.json"
NPM_PRIMARY_EVIDENCE = ROOT / "security/npm-license-review.json"
RELEASE_SURFACES = ROOT / "security/license-release-surfaces.toml"
COPYLEFT_OBLIGATIONS = ROOT / "security/copyleft-obligations.tsv"
UV_LOCKS = (
    ".github/framework-oracles/uv.lock",
    ".github/quarks-oracle/uv.lock",
    ".github/science-oracles/uv.lock",
    "crates/sema-py/uv.lock",
    "packaging/pypi/uv.lock",
    "pilot/showcase/uv.lock",
    "sdk/python/uv.lock",
)
NPM_LOCKS = (
    "debug-ui/package-lock.json",
    "docs-site/package-lock.json",
    "editors/vscode/package-lock.json",
    "grammar/tree-sitter-sema/package-lock.json",
    "tools/intelligence/package-lock.json",
)
ALL_LOCKS = frozenset(UV_LOCKS + NPM_LOCKS)
SCOPES = {
    ".github/framework-oracles/uv.lock": "oracle-not-bundled",
    ".github/quarks-oracle/uv.lock": "oracle-not-bundled",
    ".github/science-oracles/uv.lock": "oracle-not-bundled",
    "crates/sema-py/uv.lock": "build-not-bundled",
    "packaging/pypi/uv.lock": "build-not-bundled",
    "pilot/showcase/uv.lock": "optional-visualization-not-release-artifact",
    "sdk/python/uv.lock": "optional-model-not-bundled",
}
FIRST_PARTY_ROOTS = {
    ".github/framework-oracles/uv.lock": ("sema-framework-oracles", "virtual"),
    ".github/quarks-oracle/uv.lock": ("sema-quarks-oracle", "virtual"),
    ".github/science-oracles/uv.lock": ("sema-science-oracles", "virtual"),
    "crates/sema-py/uv.lock": ("sema-lang-native", "editable"),
    "packaging/pypi/uv.lock": ("sema-lang", "editable"),
    "pilot/showcase/uv.lock": ("sema-adaptive-showcase", "virtual"),
    "sdk/python/uv.lock": ("sema-lang-sdk", "editable"),
}
REGISTRY_ARTIFACT_PREFIXES = {
    "https://pypi.org/simple": "https://files.pythonhosted.org/",
    "https://download.pytorch.org/whl/cpu": "https://download-r2.pytorch.org/whl/cpu/",
}
ALLOWED_EXPRESSIONS = {
    "0BSD",
    "Apache-2.0",
    "Apache-2.0 AND CNRI-Python",
    "Apache-2.0 AND Apache-2.0 WITH LLVM-exception AND BSD-2-Clause AND BSD-3-Clause AND BSL-1.0 AND MIT",
    "Apache-2.0 AND MIT",
    "Apache-2.0 OR BSD-2-Clause",
    "Apache-2.0 OR BSD-3-Clause",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSD-3-Clause AND 0BSD AND MIT AND Zlib AND CC0-1.0",
    "BlueOak-1.0.0",
    "CC0-1.0",
    "ISC",
    "MIT",
    "MIT-CMU",
    "MIT OR Apache-2.0",
    "PSF-2.0",
    "Python-2.0",
}
EVIDENCE_HEADER = (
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
UV_CACHE_EVIDENCE_KINDS = frozenset(
    {"primary-artifact-hash-verified", "primary-artifact-url-locked"}
)
FETCH_EVIDENCE_KIND = "primary-artifact-fetch-verified"
SDIST_FETCH_EVIDENCE_KIND = "primary-sdist-license-fetch-verified"
FETCH_EVIDENCE_KINDS = frozenset({FETCH_EVIDENCE_KIND, SDIST_FETCH_EVIDENCE_KIND})
PRIMARY_EVIDENCE_KINDS = UV_CACHE_EVIDENCE_KINDS | FETCH_EVIDENCE_KINDS
EVIDENCE_KINDS = PRIMARY_EVIDENCE_KINDS | {"curated-claim"}
SDIST_EVIDENCE_RELEASES = frozenset(
    {("sentencepiece", "0.2.1", "https://pypi.org/simple")}
)
# A fetched source binds either a wheel or an explicitly distinguished sdist.
FETCH_EVIDENCE_SOURCE = re.compile(
    r"locked-artifact:(?P<artifact>[A-Za-z0-9][A-Za-z0-9._%+-]*\.(?:whl|tar\.gz))"
    r"@sha256=(?P<sha256>[0-9a-f]{64})!(?P<member>.+)\Z"
)
CLEARED_STATUSES = frozenset({"approved", "reviewed-not-redistributed"})
OBLIGATIONS_HEADER = (
    "ecosystem",
    "lock",
    "package_key",
    "version",
    "license",
    "obligation_class",
    "applicability",
    "machine_check",
    "reviewer",
    "reviewed",
    "expires",
    "note",
)
OBLIGATION_CLASSES = {
    "mpl-2.0-file-level": "MPL-2.0",
    "lgpl-3.0-relink": "LGPL-3.0",
}
OBLIGATIONS_APPLICABILITY = "not-redistributed-in-release-artifacts"
OBLIGATIONS_MACHINE_CHECK = "license-release-surfaces.toml:github-cargo-dist:excluded_locks"
OBLIGATIONS_SURFACE = "github-cargo-dist"
MAX_REVIEW_WINDOW_DAYS = 92
HEADER = (
    "ecosystem",
    "lock",
    "package_key",
    "name",
    "version",
    "source",
    "scope",
    "directness",
    "markers",
    "artifact_digest",
    "license",
    "evidence_digest",
    "review",
    "owner",
    "reason",
    "review_by",
    "notice",
)
SHA256 = re.compile(r"sha256:[0-9a-f]{64}\Z")
NPM_INTEGRITY = re.compile(r"sha512-[A-Za-z0-9+/]+={0,2}\Z")
# A checksum line contains 64 lowercase hex digits, a binary/text marker, and a basename.
CHECKSUM_LINE = re.compile(r"([0-9a-f]{64}) [ *]([^/\\\r\n]+)\Z")
MAX_MANIFEST_BYTES = 1024 * 1024
MAX_ARCHIVE_BYTES = 512 * 1024 * 1024
MAX_BINARY_BYTES = 256 * 1024 * 1024
MAX_README_BYTES = 2 * 1024 * 1024
MAX_LEGAL_BYTES = 8 * 1024 * 1024
# The full native corpus is admitted only after exact linked-payload review.
NATIVE_LEGAL_SOURCES = {'LICENSE': 'LICENSE', 'TERMS.txt': 'TERMS.txt', 'NOTICE': 'NOTICE', 'sema-math-NOTICES.txt': 'security/native-notices/sema-math-NOTICES.txt', 'THIRD-PARTY-NOTICES.txt': 'security/native-notices/THIRD-PARTY-NOTICES.txt'}
MAX_INSTALLER_BYTES = 2 * 1024 * 1024
MAX_SBOM_BYTES = 16 * 1024 * 1024
MAX_ATTESTATION_BYTES = 16 * 1024 * 1024
MAX_SUBJECT_CHECKSUM_BYTES = 512 * 1024
RELEASE_SBOM_FILE = "sema-release.spdx.json"
RELEASE_SUBJECTS_FILE = "sema-release-subjects.sha256"
PROVENANCE_BUNDLE_FILE = "sema-build-provenance.sigstore.json"
SBOM_BUNDLE_FILE = "sema-release-sbom.sigstore.json"
INSTALLER_CHECKSUM_FILE = "sema-installers.sha256"
INSTALLER_TARGETS = {
    "sh": [
        "aarch64-apple-darwin",
        "x86_64-pc-windows-gnu",
        "x86_64-unknown-linux-gnu",
    ],
    "ps1": [
        "aarch64-pc-windows-msvc",
        "x86_64-pc-windows-gnu",
        "x86_64-pc-windows-msvc",
    ],
}


def digest(value: object) -> str:
    encoded = json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
    return f"sha256:{hashlib.sha256(encoded).hexdigest()}"


def _review_window(reviewer: str, reviewed: str, expires: str, label: str) -> None:
    if not reviewer.strip() or reviewer.strip().lower() in {"-", "unknown", "todo", "placeholder"}:
        raise ValueError(f"{label} lacks a reviewer")
    if not all(re.fullmatch(r"\d{4}-\d{2}-\d{2}", value) for value in (reviewed, expires)):
        raise ValueError(f"{label} has noncanonical review dates")
    try:
        reviewed_on = datetime.strptime(reviewed, "%Y-%m-%d").date()
        expires_on = datetime.strptime(expires, "%Y-%m-%d").date()
    except ValueError:
        raise ValueError(f"{label} has invalid review dates") from None
    if expires_on < reviewed_on:
        raise ValueError(f"{label} deadline precedes review")
    today = datetime.now(timezone.utc).date()
    if reviewed_on > today:
        raise ValueError(f"{label} is reviewed in the future")
    if today > expires_on:
        raise ValueError(f"{label} expired (expires={expires})")
    if (expires_on - reviewed_on).days > MAX_REVIEW_WINDOW_DAYS:
        raise ValueError(f"{label} review window exceeds {MAX_REVIEW_WINDOW_DAYS} days")


def direct_uv_names(data: dict) -> set[str]:
    direct = set()
    for package in data["package"]:
        if "registry" in package.get("source", {}):
            continue
        for key in ("dependencies", "dev-dependencies"):
            items = package.get(key, ())
            if isinstance(items, dict):
                items = (item for group in items.values() for item in group)
            direct.update(item["name"] for item in items)
        for items in package.get("optional-dependencies", {}).values():
            direct.update(item["name"] for item in items)
    return direct


RECOVERY_MARKER = "; recovery-v1: "


def recovery_binding(row: dict[str, str], prior_rows: dict) -> dict | None:
    """Bind historical cache provenance to a resolvable, complete prior row."""
    note = row["review_note"]
    if "recovery-v1:" not in note:
        return None
    if note.count(RECOVERY_MARKER) != 1:
        raise ValueError("malformed recovery attestation")
    original_note, encoded = note.split(RECOVERY_MARKER)
    binding = json.loads(encoded)
    if (
        not isinstance(binding, dict)
        or set(binding) != {"source", "prior_row", "provenance"}
        or not all(isinstance(value, str) for value in binding.values())
        or encoded != json.dumps(binding, sort_keys=True, separators=(",", ":"))
        or binding["provenance"] != "historical-uv-binding-retained"
        or row["evidence_kind"] not in UV_CACHE_EVIDENCE_KINDS
    ):
        raise ValueError("invalid recovery attestation")
    bound = FETCH_EVIDENCE_SOURCE.fullmatch(binding["source"])
    if bound is None or not bound["artifact"].endswith(".whl"):
        raise ValueError("recovery requires an exact locked wheel")
    if row["evidence_source"] != f"uv-cache:{bound['artifact']}!{bound['member']}":
        raise ValueError("recovery substituted the historical wheel or member")
    prior = prior_rows.get(binding["prior_row"])
    if (
        not isinstance(prior, list) or len(prior) != len(EVIDENCE_HEADER)
        or not all(isinstance(value, str) for value in prior)
        or digest(prior) != binding["prior_row"]
        or prior[:8] != [row[column] for column in EVIDENCE_HEADER[:8]]
        or prior[11] != original_note or "recovery-v1:" in prior[11]
    ):
        raise ValueError("recovery prior-row audit binding does not resolve")
    return binding


def read_recovery_rows(path: Path) -> dict:
    if not path.exists():
        return {}
    data = json.loads(path.read_text())
    if not isinstance(data, dict) or set(data) != {"schema", "rows"} or data["schema"] != 1 or not isinstance(data["rows"], dict):
        raise ValueError("invalid Python recovery evidence sidecar")
    return data["rows"]


def python_evidence() -> dict[tuple[str, ...], tuple[str, str, str, str | None, str | None]]:
    lines = PYTHON_EVIDENCE.read_text().splitlines()
    if not lines or tuple(lines[0].split("\t")) != EVIDENCE_HEADER:
        raise ValueError("Python evidence header mismatch")
    evidence = {}
    for line in lines[1:]:
        fields = line.split("\t")
        if (
            len(fields) != len(EVIDENCE_HEADER)
            or not SHA256.fullmatch(fields[3])
            or not SHA256.fullmatch(fields[6])
            or not fields[5]
            or not fields[11]
        ):
            raise ValueError(f"malformed Python evidence row: {line}")
        name, version, registry, _artifact_digest = fields[:4]
        license_id, source, _evidence_sha = fields[4:7]
        kind, reviewer, reviewed, expires = fields[7:11]
        label = f"Python evidence for {name} {version}"
        if kind not in EVIDENCE_KINDS:
            raise ValueError(f"{label} has unknown evidence kind: {kind}")
        artifact_name = None
        artifact_sha = None
        if kind in UV_CACHE_EVIDENCE_KINDS:
            artifact_name, separator, artifact_path = source.removeprefix("uv-cache:").partition("!")
            if (
                not source.startswith("uv-cache:")
                or not separator
                or not artifact_name.endswith(".whl")
                or not artifact_path
            ):
                raise ValueError(f"{label} names no locked wheel artifact: {source}")
            _review_window(reviewer, reviewed, expires, label)
        elif kind in FETCH_EVIDENCE_KINDS:
            bound = FETCH_EVIDENCE_SOURCE.fullmatch(source)
            if bound is None:
                raise ValueError(f"{label} names no lock-hash-bound locked artifact: {source}")
            artifact_name = bound.group("artifact")
            suffix = ".tar.gz" if kind == SDIST_FETCH_EVIDENCE_KIND else ".whl"
            if not artifact_name.endswith(suffix):
                raise ValueError(f"{label} evidence kind requires a locked {suffix} artifact")
            if (
                kind == SDIST_FETCH_EVIDENCE_KIND
                and (name, version, registry) not in SDIST_EVIDENCE_RELEASES
            ):
                raise ValueError(f"{label} is not allowlisted for sdist license evidence")
            artifact_sha = f"sha256:{bound.group('sha256')}"
            _review_window(reviewer, reviewed, expires, label)
        elif (reviewed, expires) != ("-", "-") or not reviewer:
            raise ValueError(f"{label} curated claim must carry placeholder review dates")
        binding = recovery_binding(dict(zip(EVIDENCE_HEADER, fields)), read_recovery_rows(PYTHON_RECOVERY))
        if binding is not None:
            artifact_sha = f"sha256:{FETCH_EVIDENCE_SOURCE.fullmatch(binding['source'])['sha256']}"
        key = tuple(fields[:4])
        if key in evidence:
            raise ValueError(f"duplicate Python evidence identity: {key}")
        evidence[key] = (license_id, digest(fields), kind, artifact_name, artifact_sha)
    return evidence


def uv_rows() -> list[tuple[tuple[str, ...], str, str, str]]:
    rows = []
    evidence = python_evidence()
    used_evidence = set()
    for lock in UV_LOCKS:
        data = tomllib.loads((ROOT / lock).read_text())
        direct = direct_uv_names(data)
        first_party = FIRST_PARTY_ROOTS[lock]
        root_count = 0
        for package in data["package"]:
            source_data = package.get("source", {})
            source = source_data.get("registry")
            if source is None:
                if package["name"] != first_party[0] or source_data != {first_party[1]: "."}:
                    raise ValueError(
                        f"unapproved uv source in {lock}: {package['name']} {source_data}"
                    )
                root_count += 1
                continue
            if source not in REGISTRY_ARTIFACT_PREFIXES:
                raise ValueError(f"unapproved uv registry in {lock}: {source}")
            markers = package.get("resolution-markers", package.get("resolution-marker", ()))
            if isinstance(markers, str):
                markers = (markers,)
            artifacts = {key: package.get(key) for key in ("sdist", "wheels") if key in package}
            artifact_items = ([artifacts["sdist"]] if "sdist" in artifacts else []) + artifacts.get(
                "wheels", []
            )
            if not artifact_items:
                raise ValueError(f"uv package has no hashed artifacts in {lock}: {package['name']}")
            for artifact in artifact_items:
                if not artifact["url"].startswith(
                    REGISTRY_ARTIFACT_PREFIXES[source]
                ) or not SHA256.fullmatch(artifact.get("hash", "")):
                    raise ValueError(f"invalid uv artifact provenance in {lock}: {package['name']}")
            core = (
                "python",
                lock,
                package["name"],
                package["name"],
                package["version"],
                source,
                SCOPES[lock],
                "direct" if package["name"] in direct else "transitive",
                " || ".join(sorted(markers)) or "<all>",
                digest(artifacts),
            )
            evidence_key = (package["name"], package["version"], source, core[9])
            license_id, evidence_digest, kind, artifact_name, artifact_sha = evidence[
                evidence_key
            ]
            locked_files = {
                item["url"].rsplit("/", 1)[-1]: item["hash"] for item in artifact_items
            }
            if artifact_name is not None and artifact_name not in locked_files:
                raise ValueError(
                    f"Python evidence does not name a locked artifact in {lock}: "
                    f"{package['name']} {artifact_name}"
                )
            if artifact_sha is not None and locked_files[artifact_name] != artifact_sha:
                raise ValueError(
                    f"Python evidence artifact hash does not match the lock in {lock}: "
                    f"{package['name']} {artifact_name}"
                )
            used_evidence.add(evidence_key)
            rows.append((core, license_id, evidence_digest, kind))
        if root_count != 1:
            raise ValueError(
                f"expected exactly one first-party uv root in {lock}, found {root_count}"
            )
    if used_evidence != evidence.keys():
        raise ValueError(
            f"Python evidence identity drift: expected={len(evidence)} actual={len(used_evidence)}"
        )
    return rows


def npm_name(package_key: str) -> str:
    return package_key.rsplit("node_modules/", 1)[-1]


def npm_primary_evidence() -> dict[tuple[str, str], dict]:
    """Authenticate retained notice bytes, not registry signatures or payload closure."""
    document = json.loads(NPM_PRIMARY_EVIDENCE.read_text())
    if document.get("schema") != 1 or document.get("kind") != "technical-candidate-evidence-not-approval" or not isinstance(document.get("rows"), list):
        raise ValueError("invalid primary npm evidence document")
    records = {}
    for row in document["rows"]:
        if not isinstance(row, dict) or not all(isinstance(row.get(field), str) and row[field] for field in
                ("lock", "package_key", "name", "version", "source", "sri", "declared_license", "tarball_sha256")):
            raise ValueError("malformed primary npm identity")
        key = (row["lock"], row["package_key"])
        if key in records or row["lock"] not in NPM_LOCKS or not SHA256.fullmatch("sha256:" + row["tarball_sha256"]):
            raise ValueError("duplicate, unmapped, or unbound primary npm evidence")
        if not isinstance(row.get("notices"), list):
            raise ValueError("primary npm evidence lacks an explicit notice inventory")
        names = set()
        for notice in row["notices"]:
            if not isinstance(notice, dict) or not isinstance(notice.get("text"), str) or not isinstance(notice.get("path"), str):
                raise ValueError("malformed primary npm notice")
            encoded = notice["text"].encode("utf-8")
            if notice["path"] in names or len(encoded) != notice.get("size") or hashlib.sha256(encoded).hexdigest() != notice.get("sha256"):
                raise ValueError("primary npm notice bytes differ from retained evidence")
            names.add(notice["path"])
        records[key] = row
    return records


def npm_rows() -> list[tuple[tuple[str, ...], str, str, None]]:
    rows = []
    primary = npm_primary_evidence()
    used_primary = set()
    for lock in NPM_LOCKS:
        data = json.loads((ROOT / lock).read_text())
        root = data["packages"][""]
        direct = set().union(
            *(
                root.get(key, {})
                for key in ("dependencies", "devDependencies", "optionalDependencies")
            )
        )
        for package_key, package in data["packages"].items():
            if not package_key:
                continue
            if package.get("link", False):
                raise ValueError(f"npm link dependency is forbidden in {lock}: {package_key}")
            name = npm_name(package_key)
            flags = [flag for flag in ("dev", "optional") if package.get(flag, False)]
            scope = "+".join(flags) if flags else "runtime"
            distribution = f"{scope}-dependency"
            if lock == "docs-site/package-lock.json":
                # The website is a distinct distribution surface from cargo-dist.
                # validate-site.py binds this source decision to actual public assets.
                if name == "minisearch":
                    distribution = "browser-runtime-website-artifact"
                elif name in ("parse5", "entities", "pagefind") or name.startswith("@pagefind/"):
                    distribution = f"{scope}-private-builder-not-website-artifact"
            source = package.get("resolved", "<missing>")
            integrity = package.get("integrity", "<missing>")
            license_id = package.get("license", "<missing>")
            version = package.get("version", "<missing>")
            if (
                version == "<missing>"
                or license_id == "<missing>"
                or not source.startswith("https://registry.npmjs.org/")
                or not NPM_INTEGRITY.fullmatch(integrity)
            ):
                raise ValueError(f"invalid npm provenance in {lock}: {package_key}")
            core = (
                "npm",
                lock,
                package_key,
                name,
                version,
                source,
                distribution,
                "direct"
                if package_key == f"node_modules/{name}" and name in direct
                else "transitive",
                "<all>",
                digest((source, integrity)),
            )
            record = primary.get((lock, package_key))
            if record is not None:
                if (record["name"], record["version"], record["source"], record["sri"], record["declared_license"]) != (name, version, source, integrity, license_id):
                    raise ValueError(f"npm primary evidence identity drift: {lock}:{package_key}")
                used_primary.add((lock, package_key))
                evidence_digest = digest(record)
            else:
                # Historical unselected declarations retain their old evidence and deadline.
                evidence_digest = digest((lock, package_key, license_id, integrity))
            rows.append((core, license_id, evidence_digest, None))
    if used_primary != primary.keys():
        raise ValueError("npm primary evidence has stale or unmapped lock identities")
    return rows


def is_allowed(expression: str) -> bool:
    return expression in ALLOWED_EXPRESSIONS


def copyleft_obligations() -> dict[tuple[str, str, str, str], dict[str, str]]:
    lines = COPYLEFT_OBLIGATIONS.read_text().splitlines()
    if not lines or tuple(lines[0].split("\t")) != OBLIGATIONS_HEADER:
        raise ValueError("copyleft obligations header mismatch")
    surface = load_release_surface(OBLIGATIONS_SURFACE)
    decisions = {}
    for line in lines[1:]:
        fields = line.split("\t")
        if len(fields) != len(OBLIGATIONS_HEADER) or not all(fields):
            raise ValueError(f"malformed copyleft obligations row: {line}")
        row = dict(zip(OBLIGATIONS_HEADER, fields))
        label = f"copyleft obligations decision for {row['lock']}:{row['package_key']}"
        token = OBLIGATION_CLASSES.get(row["obligation_class"])
        if token is None:
            raise ValueError(f"{label} has unknown obligation class: {row['obligation_class']}")
        if token not in row["license"]:
            raise ValueError(f"{label} obligation class does not match the license expression")
        if (
            row["obligation_class"] != "lgpl-3.0-relink"
            and OBLIGATION_CLASSES["lgpl-3.0-relink"] in row["license"]
        ):
            raise ValueError(f"{label} must use the stronger LGPL relink class")
        if row["applicability"] != OBLIGATIONS_APPLICABILITY:
            raise ValueError(f"{label} applicability must be {OBLIGATIONS_APPLICABILITY}")
        if row["machine_check"] != OBLIGATIONS_MACHINE_CHECK:
            raise ValueError(f"{label} machine-check reference drifted")
        if row["lock"] not in surface["excluded_locks"]:
            raise ValueError(f"{label} lock is not machine-checked as excluded")
        _review_window(row["reviewer"], row["reviewed"], row["expires"], label)
        key = (row["ecosystem"], row["lock"], row["package_key"], row["version"])
        if key in decisions:
            raise ValueError(f"duplicate copyleft obligations decision: {key}")
        decisions[key] = row
    return decisions


def match_obligation(
    obligations: dict,
    used: set,
    core: tuple[str, ...],
    license_id: str,
    errors: list[str] | None = None,
) -> dict[str, str] | None:
    key = (core[0], core[1], core[2], core[4])
    decision = obligations.get(key)
    if decision is None:
        return None
    used.add(key)
    if decision["license"] != license_id:
        message = (
            f"copyleft obligations license pin drifted: {key} "
            f"({decision['license']} != {license_id})"
        )
        if errors is None:
            raise ValueError(message)
        errors.append(message)
        return None
    return decision


def expected_review(
    core: tuple[str, ...],
    license_id: str,
    evidence_kind: str | None = None,
    obligation: dict[str, str] | None = None,
) -> tuple[str, str, str]:
    if not is_allowed(license_id):
        if obligation is not None:
            return (
                "reviewed-not-redistributed",
                "copyleft obligations reviewed as a scoped per-row decision; "
                "machine-checked excluded from every release artifact",
                "obligations-apply-if-redistributed",
            )
        return (
            "blocked-copyleft-or-unapproved",
            "license contains an expression outside the technical allowlist",
            "required-if-redistributed",
        )
    if core[0] == "python":
        if evidence_kind == SDIST_FETCH_EVIDENCE_KIND:
            return (
                "approved",
                "reviewed declaration authenticated by a hash-bound primary license "
                "artifact from the locked sdist; wheel notice remains required if redistributed",
                "required-if-redistributed",
            )
        if evidence_kind in PRIMARY_EVIDENCE_KINDS:
            return (
                "approved",
                "reviewed declaration authenticated by a hash-bound primary license "
                "artifact from the locked wheel",
                "required-if-redistributed",
            )
        return (
            "blocked-curated-claim-only",
            "evidence digest is a curated claim; evidence bytes are not committed or re-fetched",
            "required-if-redistributed",
        )
    return (
        "approved",
        "reviewed license declaration; distributed payload and full notices require separate artifact review",
        "required-if-redistributed",
    )


def template(reviewer: str, reviewed: str, review_by: str) -> None:
    _review_window(reviewer, reviewed, review_by, "inventory template review")
    output = []
    obligations = copyleft_obligations()
    used = set()
    for core, declared, local_evidence, kind in uv_rows() + npm_rows():
        decision = match_obligation(obligations, used, core, declared)
        review, reason, notice = expected_review(core, declared, kind, decision)
        output.append(
            core + (declared, local_evidence, review, "security", reason, review_by, notice)
        )
    if used != set(obligations):
        raise ValueError("unused copyleft obligations decisions")
    print(f"inventory template review: reviewer={reviewer}; reviewed={reviewed}; review_by={review_by}", file=sys.stderr)
    print("\t".join(HEADER))
    for row in sorted(output):
        print("\t".join(row))


def validate_advisory_exceptions(errors: list[str]) -> None:
    today = datetime.now(timezone.utc).date()
    config = tomllib.loads((ROOT / "deny.toml").read_text())
    configured = {}
    for item in config["advisories"]["ignore"]:
        if item["id"] in configured:
            errors.append(f"duplicate deny.toml advisory exception: {item['id']}")
        configured[item["id"]] = item["reason"]
    osv = tomllib.loads((ROOT / "osv-scanner.toml").read_text())
    osv_configured = {}
    for item in osv["IgnoredVulns"]:
        if item["id"] in osv_configured:
            errors.append(f"duplicate OSV advisory exception: {item['id']}")
        osv_configured[item["id"]] = (str(item["ignoreUntil"]), item["reason"])
    reviewed = {}
    reviewed_osv = {}
    for line in ADVISORY_EXCEPTIONS.read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        advisory_id, review_by, reason = line.split("\t")
        if advisory_id in reviewed:
            errors.append(f"duplicate reviewed advisory exception: {advisory_id}")
        reviewed[advisory_id] = reason
        reviewed_osv[advisory_id] = (review_by, reason)
        if today > datetime.strptime(review_by, "%Y-%m-%d").date():
            errors.append(f"expired advisory exception {advisory_id} (review_by={review_by})")
    if configured != reviewed:
        errors.append("deny.toml advisory ignores do not exactly match advisory-exceptions.tsv")
    if osv_configured != reviewed_osv:
        errors.append("OSV advisory ignores do not exactly match advisory-exceptions.tsv")
    print(f"non-rust-license-gate: UTC review date {today}")


def _safe_relative_path(value: object, label: str) -> str:
    if not isinstance(value, str):
        raise ValueError(f"{label} must be a relative path")
    path = PurePosixPath(value)
    if path.is_absolute() or any(part in {"", ".", ".."} for part in path.parts):
        raise ValueError(f"{label} must be a safe relative path")
    return value


def validate_release_surface(document: object, root: Path, name: str) -> dict:
    if not isinstance(document, dict) or set(document) != {"schema", "surfaces"}:
        raise ValueError("release-surface root fields must be exactly schema/surfaces")
    if document["schema"] != 1 or not isinstance(document["surfaces"], dict):
        raise ValueError("release-surface schema must be 1 with a surfaces table")
    if name not in document["surfaces"]:
        raise ValueError(f"unknown release surface: {name}")
    surface = document["surfaces"][name]
    fields = {
        "installers",
        "targets",
        "excluded_locks",
        "redistributed_locks",
        "prehost_support_files",
        "hosted_support_files",
        "applications",
    }
    if not isinstance(surface, dict) or set(surface) != fields:
        raise ValueError(f"release surface {name} fields must be exactly {sorted(fields)}")
    installers = surface["installers"]
    targets = surface["targets"]
    if not isinstance(installers, list) or not installers or len(set(installers)) != len(installers):
        raise ValueError(f"release surface {name} installers must be unique and nonempty")
    if not isinstance(targets, list) or not targets or len(set(targets)) != len(targets):
        raise ValueError(f"release surface {name} targets must be unique and nonempty")
    excluded = surface["excluded_locks"]
    redistributed = surface["redistributed_locks"]
    if not isinstance(excluded, list) or not isinstance(redistributed, list):
        raise ValueError(f"release surface {name} lock maps must be arrays")
    if any(not isinstance(lock, str) for lock in excluded + redistributed):
        raise ValueError(f"release surface {name} lock maps must contain strings")
    if set(excluded) & set(redistributed) or set(excluded) | set(redistributed) != ALL_LOCKS:
        raise ValueError(f"release surface {name} must partition every reviewed non-Rust lock")
    for phase in ("prehost", "hosted"):
        support_files = surface[f"{phase}_support_files"]
        if (
            not isinstance(support_files, list)
            or not support_files
            or len(set(support_files)) != len(support_files)
            or any(_safe_relative_path(path, "support file") != path for path in support_files)
            or any("/" in path for path in support_files)
        ):
            raise ValueError(
                f"release surface {name} {phase} support files must be unique basenames"
            )

    cargo = tomllib.loads((root / "Cargo.toml").read_text())
    dist = cargo["workspace"]["metadata"]["dist"]
    expected_includes = ["README.md", *NATIVE_LEGAL_SOURCES.values()]
    if dist.get("auto-includes") is not False or dist.get("include") != expected_includes:
        raise ValueError(f"release surface {name} legal archive generation drifted")
    if installers != dist["installers"] or targets != dist["targets"]:
        raise ValueError(f"release surface {name} installers/targets drifted from cargo-dist")
    if dist.get("source-tarball") is not False or "extra-artifacts" in dist:
        raise ValueError(f"release surface {name} requires no source or extra cargo-dist artifacts")
    applications = surface["applications"]
    if not isinstance(applications, list) or not applications:
        raise ValueError(f"release surface {name} applications must be nonempty")
    configured = set()
    for application in applications:
        app_fields = {"manifest", "package", "binaries"}
        if not isinstance(application, dict) or set(application) != app_fields:
            raise ValueError(f"release surface {name} application fields drifted")
        manifest = _safe_relative_path(application["manifest"], "application manifest")
        package = application["package"]
        binaries = application["binaries"]
        if (
            not isinstance(package, str)
            or not package
            or not isinstance(binaries, list)
            or len(binaries) != 1
            or any(not isinstance(binary, str) or not binary for binary in binaries)
            or len(set(binaries)) != len(binaries)
        ):
            raise ValueError(f"release surface {name} application identity is malformed")
        manifest_data = tomllib.loads((root / manifest).read_text())
        app_dist = manifest_data.get("package", {}).get("metadata", {}).get("dist", {})
        if any(key in app_dist for key in ("include", "auto-includes")):
            raise ValueError(f"release application overrides the legal archive contract: {manifest}")
        actual = (
            manifest,
            manifest_data["package"]["name"],
            tuple(binary["name"] for binary in manifest_data.get("bin", [])),
        )
        if manifest_data.get("package", {}).get("metadata", {}).get("dist", {}).get("dist") is not True:
            raise ValueError(f"release surface {name} application is not cargo-dist enabled: {manifest}")
        expected = (manifest, package, tuple(binaries))
        if actual != expected or expected in configured:
            raise ValueError(f"release surface {name} application drifted: {manifest}")
        configured.add(expected)
    enabled = set()
    for member in cargo["workspace"]["members"]:
        manifest = f"{member}/Cargo.toml"
        member_data = tomllib.loads((root / manifest).read_text())
        if member_data.get("package", {}).get("metadata", {}).get("dist", {}).get("dist") is True:
            enabled.add(
                (
                    manifest,
                    member_data["package"]["name"],
                    tuple(binary["name"] for binary in member_data.get("bin", [])),
                )
            )
    if configured != enabled:
        raise ValueError(f"release surface {name} applications drifted from cargo-dist packages")
    return {**surface, "excluded_locks": frozenset(excluded), "redistributed_locks": frozenset(redistributed)}


def load_release_surface(name: str, root: Path = ROOT) -> dict:
    return validate_release_surface(tomllib.loads((root / RELEASE_SURFACES.relative_to(ROOT)).read_text()), root, name)


def expected_dist_artifacts(surface: dict) -> dict[str, dict]:
    expected = {"sha256.sum": {"kind": "unified-checksum", "assets": set()}}
    for application in surface["applications"]:
        package = application["package"]
        binary = application["binaries"][0]
        for extension in ("sh", "ps1"):
            name = f"{package}-installer.{extension}"
            expected[name] = {
                "kind": "installer",
                "targets": INSTALLER_TARGETS[extension],
                "assets": set(),
            }
        for target in surface["targets"]:
            suffix = ".zip" if target == "x86_64-pc-windows-msvc" else ".tar.xz"
            archive = f"{package}-{target}{suffix}"
            executable = f"{binary}.exe" if suffix == ".zip" else binary
            expected[archive] = {
                "kind": "executable-zip",
                "target": target,
                "assets": {("unknown", "README.md", "README.md"), ("executable", binary, executable)}
                | {("unknown", name, name) for name in NATIVE_LEGAL_SOURCES},
                "checksum": f"{archive}.sha256",
            }
            expected[f"{archive}.sha256"] = {
                "kind": "checksum",
                "target": target,
                "assets": set(),
            }
    return expected


@contextlib.contextmanager
def _regular_reader(path: Path, maximum_bytes: int):
    before = path.lstat()
    if path.is_symlink() or not stat.S_ISREG(before.st_mode) or not 0 < before.st_size <= maximum_bytes:
        raise ValueError(f"release file must be bounded, regular, and non-symlink: {path.name}")
    with path.open("rb") as stream:
        after = os.fstat(stream.fileno())
        if (before.st_dev, before.st_ino, before.st_size) != (
            after.st_dev,
            after.st_ino,
            after.st_size,
        ):
            raise ValueError(f"release file changed while opening: {path.name}")
        yield stream


def _stream_digest(stream: BufferedReader) -> str:
    value = hashlib.sha256()
    while chunk := stream.read(1024 * 1024):
        value.update(chunk)
    stream.seek(0)
    return value.hexdigest()


def _consume_member(stream, maximum_bytes: int, retained_bytes: int = 4096) -> bytes:
    prefix = bytearray()
    total = 0
    while chunk := stream.read(1024 * 1024):
        total += len(chunk)
        if total > maximum_bytes:
            raise ValueError("archive member exceeds its bounded size")
        if len(prefix) < retained_bytes:
            prefix.extend(chunk[: retained_bytes - len(prefix)])
    return bytes(prefix)


def _validate_executable_header(prefix: bytes, target: str) -> None:
    if target == "aarch64-apple-darwin":
        valid = len(prefix) >= 8 and prefix[:4] == b"\xcf\xfa\xed\xfe"
        valid = valid and struct.unpack("<I", prefix[4:8])[0] == 0x0100000C
    elif target == "x86_64-unknown-linux-gnu":
        valid = (
            len(prefix) >= 20
            and prefix[:6] == b"\x7fELF\x02\x01"
            and struct.unpack("<H", prefix[18:20])[0] == 62
        )
    elif target == "x86_64-pc-windows-msvc":
        valid = len(prefix) >= 64 and prefix[:2] == b"MZ"
        offset = struct.unpack("<I", prefix[60:64])[0] if valid else len(prefix)
        valid = (
            valid
            and offset + 6 <= len(prefix)
            and prefix[offset : offset + 4] == b"PE\0\0"
            and struct.unpack("<H", prefix[offset + 4 : offset + 6])[0] == 0x8664
        )
    else:
        valid = False
    if not valid:
        raise ValueError(f"archive executable format does not match {target}")


def _validate_readme(prefix: bytes) -> None:
    try:
        text = prefix.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise ValueError("archive README is not UTF-8") from exc
    if "\0" in text or not text.strip():
        raise ValueError("archive README is empty or contains NUL")


def _archive_legal_bytes() -> dict[str, bytes]:
    """Read exact admitted legal bytes; absent full native notices are a hard failure."""
    result = {}
    for name, relative in NATIVE_LEGAL_SOURCES.items():
        with _regular_reader(ROOT / relative, MAX_LEGAL_BYTES) as stream:
            data = stream.read()
        _validate_readme(data)
        result[name] = data
    if result["sema-math-NOTICES.txt"] != (ROOT / "crates/sema-math/THIRD-PARTY-NOTICES.txt").read_bytes():
        raise ValueError("native sema-math notices differ from current source notices")
    return result


def _validate_archive(path: Path, policy: dict) -> str:
    target = policy["target"]
    executable = next(asset[2] for asset in policy["assets"] if asset[0] == "executable")
    legal = _archive_legal_bytes()
    payload_names = {"README.md", executable, *legal}

    def payload(stream, name, size):
        maximum = MAX_LEGAL_BYTES if name in legal else MAX_README_BYTES if name == "README.md" else MAX_BINARY_BYTES
        if not 0 < size <= maximum:
            raise ValueError(f"archive member size is invalid: {path.name}")
        data = _consume_member(stream, maximum, maximum if name in legal or name == "README.md" else 4096)
        if name in legal:
            if data != legal[name]:
                raise ValueError(f"archive legal bytes differ: {path.name}:{name}")
        elif name == "README.md":
            _validate_readme(data)
        else:
            _validate_executable_header(data, target)

    with _regular_reader(path, MAX_ARCHIVE_BYTES) as stream:
        digest_value = _stream_digest(stream)
        if path.name.endswith(".tar.xz"):
            root = path.name.removesuffix(".tar.xz")
            expected = {root, *(f"{root}/{name}" for name in payload_names)}
            with tarfile.open(fileobj=stream, mode="r:xz") as archive:
                members = archive.getmembers()
                names = [member.name for member in members]
                if len(names) != len(set(names)) or set(names) != expected:
                    raise ValueError(f"archive member inventory drifted: {path.name}")
                for member in members:
                    if member.name == root:
                        if not member.isdir():
                            raise ValueError(f"archive root is not a directory: {path.name}")
                        continue
                    if not member.isfile() or member.issym() or member.islnk():
                        raise ValueError(f"archive payload is not a regular file: {path.name}")
                    extracted = archive.extractfile(member)
                    if extracted is None:
                        raise ValueError(f"archive member is unreadable: {path.name}")
                    with extracted:
                        payload(extracted, member.name[len(root) + 1:], member.size)
        else:
            with zipfile.ZipFile(stream) as archive:
                members = archive.infolist()
                names = [member.filename for member in members]
                if len(names) != len(set(names)) or set(names) != payload_names:
                    raise ValueError(f"archive member inventory drifted: {path.name}")
                for member in members:
                    mode = member.external_attr >> 16
                    if member.flag_bits & 1 or member.is_dir() or stat.S_IFMT(mode) not in (0, stat.S_IFREG):
                        raise ValueError(f"archive contains an unsafe member: {path.name}")
                    with archive.open(member) as extracted:
                        payload(extracted, member.filename, member.file_size)
        return digest_value

def _bounded_text_digest(path: Path, maximum_bytes: int) -> tuple[str, str]:
    with _regular_reader(path, maximum_bytes) as stream:
        digest_value = _stream_digest(stream)
        raw = stream.read()
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise ValueError(f"release text file is not UTF-8: {path.name}") from exc
    if "\0" in text or not text.strip():
        raise ValueError(f"release text file is empty or contains NUL: {path.name}")
    return digest_value, text


def _checksum_entries(text: str, label: str) -> dict[str, str]:
    lines = text.splitlines()
    if lines and lines[-1] == "":
        lines.pop()
    if not lines or any(not line for line in lines):
        raise ValueError(f"{label} checksum ledger is empty or contains blank lines")
    entries = {}
    for line in lines:
        match = CHECKSUM_LINE.fullmatch(line)
        if match is None or match.group(2) in entries:
            raise ValueError(f"{label} checksum ledger is malformed or duplicated")
        entries[match.group(2)] = match.group(1)
    return entries


def _validate_release_files(directory: Path, expected: dict[str, dict]) -> dict[str, str]:
    digests = {}
    texts = {}
    for name, policy in expected.items():
        path = directory / name
        if policy["kind"] == "executable-zip":
            digests[name] = _validate_archive(path, policy)
        elif policy["kind"] == "installer":
            digests[name], texts[name] = _bounded_text_digest(path, MAX_INSTALLER_BYTES)
        else:
            digests[name], texts[name] = _bounded_text_digest(path, MAX_MANIFEST_BYTES)
    archives = {name for name, policy in expected.items() if policy["kind"] == "executable-zip"}
    for archive in archives:
        entries = _checksum_entries(texts[f"{archive}.sha256"], f"{archive}.sha256")
        if entries != {archive: digests[archive]}:
            raise ValueError(f"per-archive checksum does not bind {archive}")
    unified = _checksum_entries(texts["sha256.sum"], "sha256.sum")
    if unified != {archive: digests[archive] for archive in archives}:
        raise ValueError("sha256.sum does not exactly bind every release archive")
    _, installer_text = _bounded_text_digest(directory / INSTALLER_CHECKSUM_FILE, MAX_MANIFEST_BYTES)
    installers = {name for name, policy in expected.items() if policy["kind"] == "installer"}
    if _checksum_entries(installer_text, INSTALLER_CHECKSUM_FILE) != {
        name: digests[name] for name in installers
    }:
        raise ValueError("installer checksum ledger does not exactly bind every installer")
    return digests


def _validate_manifest_path(
    value: object, name: str, directory: Path, allow_foreign_root: bool = False
) -> None:
    if not isinstance(value, str):
        raise ValueError(f"cargo-dist artifact path is missing: {name}")
    normalized = value.replace("\\", "/")
    path = PurePosixPath(normalized)
    if ".." in path.parts or path.name != name or tuple(path.parts[-3:-1]) != ("target", "distrib"):
        raise ValueError(f"cargo-dist artifact path escapes target/distrib: {name}")
    if (
        not allow_foreign_root
        and Path(value).is_absolute()
        and Path(value).resolve() != (directory / name).resolve()
    ):
        raise ValueError(f"cargo-dist artifact absolute path escapes the checked directory: {name}")


def _expected_uploads(expected: dict[str, dict]) -> Counter:
    values = Counter(expected.keys())
    values["sha256.sum"] = 2
    return values


def _validate_artifact_inventory(artifacts: object, expected: dict[str, dict]) -> dict:
    if not isinstance(artifacts, dict) or set(artifacts) != set(expected):
        raise ValueError("cargo-dist artifact inventory differs from the exact surface allowlist")
    for name, policy in expected.items():
        artifact = artifacts[name]
        if not isinstance(artifact, dict) or artifact.get("name") != name:
            raise ValueError(f"cargo-dist artifact identity drifted: {name}")
        if artifact.get("kind") != policy["kind"]:
            raise ValueError(f"cargo-dist artifact kind drifted: {name}")
        triples = artifact.get("target_triples", [])
        if not isinstance(triples, list) or any(not isinstance(target, str) for target in triples):
            raise ValueError(f"cargo-dist artifact targets are malformed: {name}")
        if "target" in policy and triples != [policy["target"]]:
            raise ValueError(f"cargo-dist artifact target drifted: {name}")
        if "targets" in policy and triples != policy["targets"]:
            raise ValueError(f"cargo-dist installer targets drifted: {name}")
        if artifact.get("checksum") != policy.get("checksum"):
            raise ValueError(f"cargo-dist artifact checksum link drifted: {name}")
        raw_assets = artifact.get("assets", [])
        if not isinstance(raw_assets, list):
            raise ValueError(f"cargo-dist artifact assets are malformed: {name}")
        assets = set()
        for asset in raw_assets:
            if not isinstance(asset, dict):
                raise ValueError(f"cargo-dist artifact asset is malformed: {name}")
            identity = (asset.get("kind"), asset.get("name"), asset.get("path"))
            if any(not isinstance(value, str) for value in identity):
                raise ValueError(f"cargo-dist artifact asset identity is malformed: {name}")
            assets.add(identity)
        if assets != policy["assets"] or len(assets) != len(raw_assets):
            raise ValueError(f"cargo-dist artifact assets drifted: {name}")
    return artifacts


def _validate_manifest_checksums(artifacts: dict, expected: dict, digests: dict[str, str]) -> None:
    for name, policy in expected.items():
        checksums = artifacts[name].get("checksums", {})
        if not isinstance(checksums, dict):
            raise ValueError(f"cargo-dist artifact checksums are malformed: {name}")
        if checksums and checksums != {"sha256": digests[name]}:
            raise ValueError(f"cargo-dist artifact checksum value drifted: {name}")
        if policy["kind"] == "executable-zip" and "checksums" in artifacts[name] and not checksums:
            raise ValueError(f"cargo-dist archive checksum value is empty: {name}")


def _build_manifest_subsets(surface: dict, expected: dict) -> dict[str, dict[str, dict]]:
    subsets = {}
    for target in surface["targets"]:
        names = {
            name
            for name, policy in expected.items()
            if policy.get("target") == target
        }
        subsets[f"{target}-dist-manifest.json"] = {
            name: expected[name] for name in names
        }
    global_names = {
        name
        for name, policy in expected.items()
        if policy["kind"] in {"installer", "unified-checksum"}
    }
    subsets["global-dist-manifest.json"] = {
        name: expected[name] for name in global_names
    }
    return subsets


def validate_build_manifests(
    directory: Path,
    surface: dict,
    expected: dict,
    digests: dict[str, str],
    plan_document: dict,
    normalize: bool,
) -> None:
    for filename, subset in _build_manifest_subsets(surface, expected).items():
        path = directory / filename
        with _regular_reader(path, MAX_MANIFEST_BYTES) as stream:
            document = json.load(stream)
        if document.get("dist_version") != "0.32.0":
            raise ValueError(f"cargo-dist build manifest version drifted: {filename}")
        base_fields = set(document) - {"assets"}
        if base_fields != set(plan_document):
            raise ValueError(f"cargo-dist build manifest top-level fields drifted: {filename}")
        fixed = {
            "announcement_is_prerelease",
            "announcement_tag",
            "announcement_tag_is_implicit",
            "announcement_title",
            "dist_version",
            "force_latest",
            "publish_prereleases",
        }
        if any(document[key] != plan_document[key] for key in fixed & set(document)):
            raise ValueError(f"cargo-dist build announcement/hosting plan drifted: {filename}")
        if (
            not isinstance(document.get("announcement_github_body"), str)
            or not isinstance(document.get("ci"), dict)
            or not isinstance(document.get("systems"), dict)
            or not isinstance(document.get("linkage"), list)
        ):
            raise ValueError(f"cargo-dist build system/linkage metadata is malformed: {filename}")
        if filename == "global-dist-manifest.json":
            if "assets" in document:
                raise ValueError(f"cargo-dist global build unexpectedly declares assets: {filename}")
        else:
            target = filename.removesuffix("-dist-manifest.json")
            assets = document.get("assets")
            expected_assets = {
                f"{application['package']}-{target}-exe-{application['binaries'][0]}": application
                for application in surface["applications"]
            }
            if not isinstance(assets, dict) or set(assets) != set(expected_assets):
                raise ValueError(f"cargo-dist build executable assets drifted: {filename}")
            for asset_id, application in expected_assets.items():
                asset = assets[asset_id]
                if (
                    not isinstance(asset, dict)
                    or set(asset) != {"id", "linkage", "name", "system", "target_triples"}
                    or asset["id"] != asset_id
                    or asset["name"] != application["binaries"][0]
                    or asset["system"] != f"build:local:{target}"
                    or asset["target_triples"] != [target]
                    or not isinstance(asset["linkage"], dict)
                ):
                    raise ValueError(f"cargo-dist build executable asset drifted: {asset_id}")
        artifacts = _validate_artifact_inventory(document.get("artifacts"), subset)
        plan_releases = {
            release["app_name"]: release for release in plan_document["releases"]
        }
        build_releases = document.get("releases")
        if not isinstance(build_releases, list) or len(build_releases) != len(plan_releases):
            raise ValueError(f"cargo-dist build release inventory drifted: {filename}")
        for release in build_releases:
            if not isinstance(release, dict) or release.get("app_name") not in plan_releases:
                raise ValueError(f"cargo-dist build release identity drifted: {filename}")
            package = release["app_name"]
            expected_names = sorted(name for name in subset if name.startswith(f"{package}-"))
            if "sha256.sum" in subset:
                expected_names.append("sha256.sum")
            baseline = plan_releases[package]
            if set(release) != set(baseline) or any(
                release[key] != baseline[key] for key in release if key != "artifacts"
            ):
                raise ValueError(f"cargo-dist build release metadata drifted: {filename}")
            if Counter(release.get("artifacts", [])) != Counter(expected_names):
                raise ValueError(f"cargo-dist build release artifacts drifted: {filename}")
        upload_files = document.get("upload_files")
        if not isinstance(upload_files, list):
            raise ValueError(f"cargo-dist build upload list is malformed: {filename}")
        paths = {name: artifact.get("path") for name, artifact in artifacts.items()}
        if any(value is None for value in paths.values()):
            raise ValueError(f"cargo-dist build manifest path coverage is incomplete: {filename}")
        for name, value in paths.items():
            _validate_manifest_path(value, name, directory, allow_foreign_root=True)
        upload_names = []
        for value in upload_files:
            if not isinstance(value, str):
                raise ValueError(f"cargo-dist build upload path is malformed: {filename}")
            name = PurePosixPath(value.replace("\\", "/")).name
            if name not in subset:
                raise ValueError(f"cargo-dist build upload escapes its artifact subset: {filename}")
            _validate_manifest_path(value, name, directory, allow_foreign_root=True)
            upload_names.append(name)
        expected_uploads = Counter(subset.keys())
        if filename == "global-dist-manifest.json":
            expected_uploads["sha256.sum"] = len(surface["applications"])
        if Counter(upload_names) != expected_uploads:
            raise ValueError(f"cargo-dist build upload coverage drifted: {filename}")
        _validate_manifest_checksums(artifacts, subset, digests)
        for name, policy in subset.items():
            if policy["kind"] == "executable-zip" and artifacts[name].get("checksums") != {
                "sha256": digests[name]
            }:
                raise ValueError(f"cargo-dist build checksum does not bind {name}")
        if normalize:
            for name, artifact in artifacts.items():
                artifact["path"] = str((directory / name).resolve())
            document["upload_files"] = [
                str((directory / name).resolve())
                for name in sorted(expected_uploads.elements())
            ]
            temporary = path.with_suffix(path.suffix + ".tmp")
            temporary.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
            os.replace(temporary, path)


def _unique_json_object(pairs: list[tuple[str, object]]) -> dict[str, object]:
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key in release evidence: {key}")
        result[key] = value
    return result


def _reject_json_constant(value: str):
    raise ValueError(f"non-finite JSON value in release evidence: {value}")


def _bounded_json(path: Path, maximum_bytes: int) -> object:
    with _regular_reader(path, maximum_bytes) as stream:
        try:
            return json.loads(
                stream.read().decode("utf-8"),
                object_pairs_hook=_unique_json_object,
                parse_constant=_reject_json_constant,
            )
        except (UnicodeError, json.JSONDecodeError) as error:
            raise ValueError(f"invalid JSON release evidence: {path.name}: {error}") from None


def _file_digest(path: Path, maximum_bytes: int = MAX_ARCHIVE_BYTES) -> str:
    with _regular_reader(path, maximum_bytes) as stream:
        return _stream_digest(stream)


def _release_subjects(directory: Path, actual: set[str]) -> dict[str, str]:
    path = directory / RELEASE_SUBJECTS_FILE
    with _regular_reader(path, MAX_SUBJECT_CHECKSUM_BYTES) as stream:
        try:
            lines = stream.read().decode("utf-8").splitlines()
        except UnicodeError as error:
            raise ValueError("release subject inventory is not UTF-8") from error
    subjects = {}
    for line in lines:
        match = CHECKSUM_LINE.fullmatch(line)
        if match is None:
            raise ValueError("release subject inventory has a malformed checksum row")
        digest_value, name = match.groups()
        if name in subjects:
            raise ValueError(f"release subject inventory duplicates {name}")
        subjects[name] = digest_value
    expected = actual - {
        RELEASE_SUBJECTS_FILE,
        PROVENANCE_BUNDLE_FILE,
        SBOM_BUNDLE_FILE,
    }
    if list(subjects) != sorted(subjects) or set(subjects) != expected:
        raise ValueError("release subject inventory differs from the exact attested surface")
    for name, digest_value in subjects.items():
        if _file_digest(directory / name) != digest_value:
            raise ValueError(f"release subject digest does not bind {name}")
    return subjects


def _validate_release_sbom(directory: Path, actual: set[str]) -> dict[str, object]:
    document = _bounded_json(directory / RELEASE_SBOM_FILE, MAX_SBOM_BYTES)
    if not isinstance(document, dict):
        raise ValueError("release SBOM must be a JSON object")
    if (
        document.get("spdxVersion") != "SPDX-2.3"
        or document.get("SPDXID") != "SPDXRef-DOCUMENT"
        or document.get("dataLicense") != "CC0-1.0"
    ):
        raise ValueError("release SBOM identity drifted")
    packages = document.get("packages")
    if not isinstance(packages, list) or not packages:
        raise ValueError("release SBOM package inventory is empty")
    release_packages = [
        package
        for package in packages
        if isinstance(package, dict) and package.get("name") == "sema-release"
    ]
    if len(release_packages) != 1 or release_packages[0].get("filesAnalyzed") is not False:
        raise ValueError("release SBOM root package is malformed")
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    expected_packages = Counter(
        (package["name"], package["version"]) for package in lock.get("package", [])
    )
    actual_packages = Counter(
        (package.get("name"), package.get("versionInfo"))
        for package in packages
        if isinstance(package, dict) and package.get("name") != "sema-release"
    )
    if actual_packages != expected_packages:
        raise ValueError("release SBOM does not bind the exact Cargo.lock package inventory")
    files = document.get("files")
    if not isinstance(files, list):
        raise ValueError("release SBOM file inventory is malformed")
    sbom_files = {}
    for item in files:
        if not isinstance(item, dict):
            raise ValueError("release SBOM file row is malformed")
        name = item.get("fileName")
        if (
            not isinstance(name, str)
            or not name.startswith("./")
            or "/" in name[2:]
            or "\\" in name
        ):
            raise ValueError("release SBOM file name is unsafe")
        name = name[2:]
        checksums = item.get("checksums")
        if (
            name in sbom_files
            or not isinstance(checksums, list)
            or len(checksums) != 1
            or not isinstance(checksums[0], dict)
            or checksums[0].get("algorithm") != "SHA256"
            or not isinstance(checksums[0].get("checksumValue"), str)
        ):
            raise ValueError(f"release SBOM checksum row is malformed: {name}")
        sbom_files[name] = checksums[0]["checksumValue"]
    expected_files = actual - {
        RELEASE_SBOM_FILE,
        RELEASE_SUBJECTS_FILE,
        PROVENANCE_BUNDLE_FILE,
        SBOM_BUNDLE_FILE,
    }
    if set(sbom_files) != expected_files:
        raise ValueError("release SBOM file inventory differs from the staged release surface")
    for name, digest_value in sbom_files.items():
        if _file_digest(directory / name) != digest_value:
            raise ValueError(f"release SBOM digest does not bind {name}")
    return document


def _validate_attestation_bundle(
    path: Path,
    subjects: dict[str, str],
    predicate_type: str,
    sbom: dict[str, object] | None = None,
) -> None:
    bundle = _bounded_json(path, MAX_ATTESTATION_BYTES)
    if (
        not isinstance(bundle, dict)
        or bundle.get("mediaType") != "application/vnd.dev.sigstore.bundle.v0.3+json"
        or not isinstance(bundle.get("verificationMaterial"), dict)
    ):
        raise ValueError(f"attestation bundle identity is malformed: {path.name}")
    envelope = bundle.get("dsseEnvelope")
    if (
        not isinstance(envelope, dict)
        or envelope.get("payloadType") != "application/vnd.in-toto+json"
        or not isinstance(envelope.get("payload"), str)
        or not isinstance(envelope.get("signatures"), list)
        or not envelope["signatures"]
    ):
        raise ValueError(f"attestation envelope is malformed: {path.name}")
    try:
        payload_bytes = base64.b64decode(envelope["payload"], validate=True)
        statement = json.loads(
            payload_bytes.decode("utf-8"),
            object_pairs_hook=_unique_json_object,
            parse_constant=_reject_json_constant,
        )
    except (binascii.Error, UnicodeError, json.JSONDecodeError) as error:
        raise ValueError(f"attestation payload is malformed: {path.name}: {error}") from None
    if (
        not isinstance(statement, dict)
        or statement.get("_type") != "https://in-toto.io/Statement/v1"
        or statement.get("predicateType") != predicate_type
        or not isinstance(statement.get("subject"), list)
    ):
        raise ValueError(f"attestation statement identity drifted: {path.name}")
    attested = {}
    for item in statement["subject"]:
        if (
            not isinstance(item, dict)
            or not isinstance(item.get("name"), str)
            or not isinstance(item.get("digest"), dict)
            or set(item["digest"]) != {"sha256"}
            or not isinstance(item["digest"]["sha256"], str)
            or item["name"] in attested
        ):
            raise ValueError(f"attestation subject is malformed: {path.name}")
        attested[item["name"]] = item["digest"]["sha256"]
    if attested != subjects:
        raise ValueError(f"attestation subjects differ from the release inventory: {path.name}")
    predicate = statement.get("predicate")
    if sbom is not None:
        if predicate != sbom:
            raise ValueError("SBOM attestation predicate differs from the released SBOM")
    elif not isinstance(predicate, dict) or not {
        "buildDefinition",
        "runDetails",
    }.issubset(predicate):
        raise ValueError("provenance attestation predicate is malformed")


def validate_release_evidence(directory: Path, actual: set[str]) -> None:
    sbom = _validate_release_sbom(directory, actual)
    subjects = _release_subjects(directory, actual)
    _validate_attestation_bundle(
        directory / PROVENANCE_BUNDLE_FILE,
        subjects,
        "https://slsa.dev/provenance/v1",
    )
    _validate_attestation_bundle(
        directory / SBOM_BUNDLE_FILE,
        subjects,
        "https://spdx.dev/Document/v2.3",
        sbom,
    )


def validate_dist_manifest(
    path: Path,
    surface: dict,
    artifacts_directory: Path | None = None,
    artifact_phase: str = "hosted",
    prepare_host: bool = False,
) -> None:
    info = path.lstat()
    if path.is_symlink() or not path.is_file() or not 0 < info.st_size <= MAX_MANIFEST_BYTES:
        raise ValueError("cargo-dist manifest must be a bounded regular non-symlink file")
    document = json.loads(path.read_text(encoding="utf-8"))
    if document.get("dist_version") != "0.32.0":
        raise ValueError("cargo-dist manifest version drifted")
    expected = expected_dist_artifacts(surface)
    artifacts = _validate_artifact_inventory(document.get("artifacts"), expected)
    releases = document.get("releases")
    if not isinstance(releases, list) or len(releases) != len(surface["applications"]):
        raise ValueError("cargo-dist release application inventory drifted")
    release_artifacts = {}
    for release in releases:
        if not isinstance(release, dict) or not isinstance(release.get("app_name"), str):
            raise ValueError("cargo-dist release application is malformed")
        names = release.get("artifacts")
        if not isinstance(names, list) or any(not isinstance(name, str) for name in names):
            raise ValueError("cargo-dist release artifact list is malformed")
        release_artifacts[release["app_name"]] = set(names)
    for application in surface["applications"]:
        package = application["package"]
        allowed = {"sha256.sum"} | {name for name in expected if name.startswith(f"{package}-")}
        if release_artifacts.get(package) != allowed:
            raise ValueError(f"cargo-dist release artifact list drifted: {package}")
    upload_files = document.get("upload_files", [])
    if not isinstance(upload_files, list):
        raise ValueError("cargo-dist upload file list is malformed")
    if artifacts_directory is None:
        if upload_files or any("path" in artifact for artifact in artifacts.values()):
            raise ValueError("path-free cargo-dist plan unexpectedly contains local paths")
        return
    directory = artifacts_directory.resolve()
    if artifacts_directory.is_symlink() or not directory.is_dir():
        raise ValueError("release artifact directory must be a regular non-symlink directory")
    actual = set()
    for candidate in directory.iterdir():
        if candidate.is_symlink() or not candidate.is_file():
            raise ValueError(f"release artifact directory contains a non-file: {candidate.name}")
        actual.add(candidate.name)
    if artifact_phase not in {"prehost", "hosted"}:
        raise ValueError("artifact phase must be prehost or hosted")
    if prepare_host and artifact_phase != "prehost":
        raise ValueError("manifest normalization is allowed only for the prehost phase")
    support = surface[f"{artifact_phase}_support_files"]
    allowed = set(expected) | set(support)
    if actual != allowed:
        raise ValueError("hosted artifact directory differs from the exact surface allowlist")
    paths = {name: artifact.get("path") for name, artifact in artifacts.items() if "path" in artifact}
    if paths and set(paths) != set(expected):
        raise ValueError("cargo-dist manifest contains partial artifact path coverage")
    for name, value in paths.items():
        _validate_manifest_path(value, name, directory)
    if upload_files:
        names = []
        for value in upload_files:
            if not isinstance(value, str):
                raise ValueError("cargo-dist upload file path is malformed")
            name = PurePosixPath(value.replace("\\", "/")).name
            _validate_manifest_path(value, name, directory)
            names.append(name)
        if Counter(names) != _expected_uploads(expected):
            raise ValueError("cargo-dist upload file list lacks exact artifact coverage")
    digests = _validate_release_files(directory, expected)
    _validate_manifest_checksums(artifacts, expected, digests)
    if artifact_phase == "prehost":
        validate_build_manifests(
            directory, surface, expected, digests, document, prepare_host
        )
    else:
        validate_release_evidence(directory, actual)


def publication_blockers(review_debt: list[tuple[tuple[str, ...], str]], surface: dict | None):
    if surface is None:
        return review_debt
    return [item for item in review_debt if item[0][1] in surface["redistributed_locks"]]


def check(
    surface_name: str | None = None,
    dist_manifest: Path | None = None,
    artifacts_directory: Path | None = None,
    artifact_phase: str = "hosted",
    prepare_host: bool = False,
    surface_document: object | None = None,
) -> int:
    errors = []
    review_debt = []
    current = {
        core: (declared, evidence, kind)
        for core, declared, evidence, kind in uv_rows() + npm_rows()
    }
    obligations = copyleft_obligations()
    used_obligations = set()
    scoped_cores = []
    sdist_evidence_cores = []
    lines = INVENTORY.read_text().splitlines()
    if not lines or tuple(lines[0].split("\t")) != HEADER:
        errors.append("non-rust inventory header mismatch")
        lines = lines[1:]
    else:
        lines = lines[1:]
    reviewed = {}
    today = datetime.now(timezone.utc).date()
    for line in lines:
        fields = line.split("\t")
        if len(fields) != len(HEADER):
            errors.append(f"malformed inventory row: {line}")
            continue
        core = tuple(fields[:10])
        if core in reviewed:
            errors.append(f"duplicate inventory identity: {core}")
            continue
        reviewed[core] = fields[10:]
        license_id, evidence, review, owner, reason, review_by, notice = fields[10:]
        if not SHA256.fullmatch(evidence):
            errors.append(f"invalid evidence digest: {core}")
        if not all((owner, reason, notice)):
            errors.append(f"incomplete review metadata: {core}")
        if owner != "security":
            errors.append(f"unapproved review owner: {core} ({owner})")
        try:
            deadline = datetime.strptime(review_by, "%Y-%m-%d").date()
        except ValueError:
            errors.append(f"invalid review deadline: {core}")
            continue
        if today > deadline:
            errors.append(f"expired license review: {core} (review_by={review_by})")
        if (deadline - today).days > 92:
            errors.append(f"license review interval exceeds 92 days: {core}")
        if review == "approved" and not is_allowed(license_id):
            errors.append(f"approved license uses unapproved SPDX token: {core} ({license_id})")
        if review == "reviewed-not-redistributed":
            if is_allowed(license_id):
                errors.append(
                    f"scoped obligations decision applied to an allowlisted license: {core}"
                )
            scoped_cores.append(core)
        evidence_kind = current.get(core, (None, None, None))[2]
        if evidence_kind == SDIST_FETCH_EVIDENCE_KIND:
            sdist_evidence_cores.append(core)
        obligation = match_obligation(obligations, used_obligations, core, license_id, errors)
        expected_status, expected_reason, expected_notice = expected_review(
            core, license_id, evidence_kind, obligation
        )
        if (review, reason, notice) != (expected_status, expected_reason, expected_notice):
            errors.append(f"review decision drift: {core}")
        if review not in CLEARED_STATUSES:
            review_debt.append(
                (
                    core,
                    f"{review}: {core[1]}:{core[2]} "
                    f"({license_id}; owner={owner}; review_by={review_by})",
                )
            )
    if used_obligations != set(obligations):
        errors.append(
            "copyleft obligations decisions drifted from the reviewed inventory: "
            f"unused={sorted(set(obligations) - used_obligations)}"
        )
    if current.keys() != reviewed.keys():
        errors.append(f"inventory identity drift: expected={len(reviewed)} actual={len(current)}")
    for core, (declared, local_evidence, _kind) in current.items():
        if core not in reviewed:
            continue
        license_id, evidence = reviewed[core][:2]
        if declared is not None and declared != license_id:
            errors.append(f"npm license declaration drift: {core}")
        if local_evidence != evidence:
            errors.append(f"evidence digest drift: {core}")
    validate_advisory_exceptions(errors)
    surface = None
    if surface_name is not None:
        try:
            surface = (
                load_release_surface(surface_name)
                if surface_document is None
                else validate_release_surface(surface_document, ROOT, surface_name)
            )
            if dist_manifest is not None:
                validate_dist_manifest(
                    dist_manifest,
                    surface,
                    artifacts_directory,
                    artifact_phase,
                    prepare_host,
                )
            elif artifacts_directory is not None:
                raise ValueError("--artifacts-dir requires --dist-manifest")
        except (OSError, KeyError, TypeError, ValueError, tomllib.TOMLDecodeError) as exc:
            errors.append(f"invalid release surface {surface_name!r}: {exc}")
    if surface is not None:
        for core in scoped_cores:
            if core[1] in surface["redistributed_locks"]:
                errors.append(
                    "not-redistributed obligations decision conflicts with "
                    f"redistributed lock in surface {surface_name}: {core}"
                )
        for core in sdist_evidence_cores:
            if core[1] in surface["redistributed_locks"]:
                errors.append(
                    "sdist-only license evidence conflicts with redistributed wheel lock in "
                    f"surface {surface_name}: {core}"
                )
    blockers = publication_blockers(review_debt, surface)
    blocked_identities = {core for core, _description in blockers}
    print(
        f"non-rust-license-gate: reviewed {len(reviewed)} rows; "
        f"review_debt={len(review_debt)}; blockers={len(blockers)}; "
        f"surface={surface_name or 'full-audit'}"
    )
    for core, description in review_debt:
        status = "BLOCKED" if core in blocked_identities else "REVIEW_DEBT"
        print(f"non-rust-license-gate: {status} {description}", file=sys.stderr)
    for error in errors:
        print(f"non-rust-license-gate: ERROR {error}", file=sys.stderr)
    return int(bool(errors or blockers))


def main() -> int:
    global PYTHON_RECOVERY
    parser = argparse.ArgumentParser()
    parser.add_argument("--template", action="store_true")
    parser.add_argument("--reviewer")
    parser.add_argument("--reviewed")
    parser.add_argument("--review-by")
    parser.add_argument("--recovery-evidence", type=Path, default=PYTHON_RECOVERY)
    parser.add_argument("--surface")
    parser.add_argument("--dist-manifest", type=Path)
    parser.add_argument("--artifacts-dir", type=Path)
    parser.add_argument(
        "--artifact-phase", choices=("prehost", "hosted"), default="hosted"
    )
    parser.add_argument("--prepare-host", action="store_true")
    args = parser.parse_args()
    PYTHON_RECOVERY = args.recovery_evidence
    review_inputs = (args.reviewer, args.reviewed, args.review_by)
    if args.template and not all(review_inputs):
        parser.error("--template requires --reviewer, --reviewed and --review-by")
    if not args.template and any(value is not None for value in review_inputs):
        parser.error("review inputs require --template")
    if args.template:
        template(*review_inputs)
        return 0
    if (args.dist_manifest or args.artifacts_dir) and not args.surface:
        parser.error("--dist-manifest/--artifacts-dir require --surface")
    if args.prepare_host and (not args.artifacts_dir or args.artifact_phase != "prehost"):
        parser.error("--prepare-host requires --artifacts-dir and --artifact-phase prehost")
    return check(
        args.surface,
        args.dist_manifest,
        args.artifacts_dir,
        args.artifact_phase,
        args.prepare_host,
    )


if __name__ == "__main__":
    raise SystemExit(main())
