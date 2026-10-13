#!/usr/bin/env python3
"""Generate a deterministic SPDX release SBOM and attestation subject inventory."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import tomllib
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import quote

from validate_rust_vendor import load_vendor, vendor_source

MAX_ARTIFACTS = 1024
MAX_LOCK_BYTES = 16 * 1024 * 1024
PROVENANCE_BUNDLE = "sema-build-provenance.sigstore.json"
SBOM_BUNDLE = "sema-release-sbom.sigstore.json"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def regular_files(directory: Path, excluded: set[str]) -> list[Path]:
    files = []
    for path in directory.iterdir():
        metadata = path.lstat()
        if path.name in excluded:
            continue
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"release surface contains a non-regular file: {path.name}")
        if metadata.st_size < 0:
            raise ValueError(f"release artifact has an invalid size: {path.name}")
        files.append(path)
    if not files or len(files) > MAX_ARTIFACTS:
        raise ValueError(f"release surface must contain 1..{MAX_ARTIFACTS} files")
    return sorted(files, key=lambda path: path.name)


def spdx_id(kind: str, identity: str) -> str:
    slug = "".join(character if character.isalnum() else "-" for character in identity)
    slug = "-".join(part for part in slug.split("-") if part)[:80] or "item"
    suffix = hashlib.sha256(identity.encode()).hexdigest()[:16]
    return f"SPDXRef-{kind}-{slug}-{suffix}"


def package_component(
    package: dict[str, object], vendor: dict | None = None
) -> dict[str, object]:
    name = str(package["name"])
    version = str(package["version"])
    record = (vendor or {}).get((name, version)) if not package.get("source") else None
    source = vendor_source(record) if record else str(package.get("source", "workspace"))
    identity = f"{name}@{version}#{source}"
    component = {
        "SPDXID": spdx_id("Package", identity),
        "name": name,
        "versionInfo": version,
        "downloadLocation": "NOASSERTION",
        "filesAnalyzed": False,
        "licenseConcluded": "NOASSERTION",
        "licenseDeclared": "NOASSERTION",
        "copyrightText": "NOASSERTION",
    }
    checksum = package.get("checksum")
    if isinstance(checksum, str):
        component["checksums"] = [{"algorithm": "SHA256", "checksumValue": checksum}]
    if source.startswith("registry+") and "crates.io" in source:
        component["externalRefs"] = [
            {
                "referenceCategory": "PACKAGE-MANAGER",
                "referenceType": "purl",
                "referenceLocator": f"pkg:cargo/{quote(name)}@{quote(version)}",
            }
        ]
    if record:
        component["downloadLocation"] = "NOASSERTION"
        component["licenseDeclared"] = record["license"]
        component["sourceInfo"] = (
            f'Local third-party modification of {record["archive_url"]}; '
            f'upstream archive SHA256 {record["archive_sha256"]}; '
            f'modified tree SHA256 {record["tree_sha256"]}. '
            "Only Cargo.toml changes: paste aliases pastey =0.2.3. "
            "The upstream archive is not the modified package download."
        )
        component["externalRefs"] = [{
            "referenceCategory": "OTHER",
            "referenceType": "sema-vendored-source",
            "referenceLocator": source,
        }]
    return component


def atomic_json(path: Path, document: dict[str, object]) -> None:
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_text(
        json.dumps(document, ensure_ascii=True, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    os.replace(temporary, path)


def generate(
    root: Path,
    artifacts: Path,
    sbom_path: Path,
    subjects_path: Path,
    tag: str,
    commit: str,
    epoch: int,
) -> None:
    root = root.resolve()
    artifacts = artifacts.resolve()
    if not artifacts.is_dir() or artifacts.is_symlink():
        raise ValueError("artifacts directory must be a regular non-symlink directory")
    if sbom_path.parent.resolve() != artifacts or subjects_path.parent.resolve() != artifacts:
        raise ValueError("SBOM and subject inventory must be direct artifact-directory children")
    if len(commit) != 40 or any(character not in "0123456789abcdef" for character in commit):
        raise ValueError("commit must be a lowercase 40-character Git object id")
    if not tag or len(tag) > 256 or any(character in "\r\n\0" for character in tag):
        raise ValueError("release tag has an invalid shape")

    lock_path = root / "Cargo.lock"
    lock_bytes = lock_path.read_bytes()
    if not lock_bytes or len(lock_bytes) > MAX_LOCK_BYTES:
        raise ValueError("Cargo.lock is empty or exceeds the release SBOM bound")
    lock = tomllib.loads(lock_bytes.decode("utf-8"))
    packages = lock.get("package")
    if not isinstance(packages, list) or not packages:
        raise ValueError("Cargo.lock has no package inventory")
    vendor = load_vendor(root)
    components = [package_component(package, vendor) for package in packages]
    component_ids = [str(component["SPDXID"]) for component in components]

    excluded = {sbom_path.name, subjects_path.name, PROVENANCE_BUNDLE, SBOM_BUNDLE}
    release_files = regular_files(artifacts, excluded)
    file_components = []
    relationships = []
    release_id = spdx_id("Package", f"sema-release@{tag}")
    for path in release_files:
        file_id = spdx_id("File", path.name)
        file_components.append(
            {
                "SPDXID": file_id,
                "fileName": f"./{path.name}",
                "checksums": [{"algorithm": "SHA256", "checksumValue": sha256_file(path)}],
                "licenseConcluded": "NOASSERTION",
                "copyrightText": "NOASSERTION",
            }
        )
        relationships.append(
            {"spdxElementId": release_id, "relationshipType": "CONTAINS", "relatedSpdxElement": file_id}
        )
    relationships.extend(
        {
            "spdxElementId": release_id,
            "relationshipType": "DEPENDS_ON",
            "relatedSpdxElement": component_id,
        }
        for component_id in component_ids
    )
    relationships.append(
        {
            "spdxElementId": "SPDXRef-DOCUMENT",
            "relationshipType": "DESCRIBES",
            "relatedSpdxElement": release_id,
        }
    )
    created = datetime.fromtimestamp(epoch, timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    document = {
        "spdxVersion": "SPDX-2.3",
        "dataLicense": "CC0-1.0",
        "SPDXID": "SPDXRef-DOCUMENT",
        "name": f"sema-release-{tag}",
        "documentNamespace": (
            f"https://github.com/Xpitfire/sema/releases/tag/{quote(tag, safe='')}/sbom/{commit}"
        ),
        "creationInfo": {"created": created, "creators": ["Tool: sema-release-sbom/1"]},
        "documentDescribes": [release_id],
        "packages": [
            {
                "SPDXID": release_id,
                "name": "sema-release",
                "versionInfo": tag,
                "downloadLocation": "NOASSERTION",
                "filesAnalyzed": False,
                "licenseConcluded": "LicenseRef-Proprietary",
                "licenseDeclared": "LicenseRef-Proprietary",
                "copyrightText": "NOASSERTION",
                "supplier": "Organization: Alpha Omega Labs",
                "externalRefs": [
                    {
                        "referenceCategory": "OTHER",
                        "referenceType": "vcs",
                        "referenceLocator": f"git+https://github.com/Xpitfire/sema.git@{commit}",
                    }
                ],
            },
            *components,
        ],
        "files": file_components,
        "relationships": relationships,
        "hasExtractedLicensingInfos": [
            {
                "licenseId": "LicenseRef-Proprietary",
                "name": "Sema proprietary license",
                "extractedText": "See the LICENSE file shipped with the Sema source repository.",
            }
        ],
    }
    atomic_json(sbom_path, document)

    subjects = regular_files(artifacts, {subjects_path.name, PROVENANCE_BUNDLE, SBOM_BUNDLE})
    temporary = subjects_path.with_suffix(subjects_path.suffix + ".tmp")
    temporary.write_text(
        "".join(f"{sha256_file(path)}  {path.name}\n" for path in subjects),
        encoding="utf-8",
    )
    os.replace(temporary, subjects_path)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--artifacts-dir", type=Path, required=True)
    parser.add_argument("--sbom", type=Path, required=True)
    parser.add_argument("--subjects", type=Path, required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--epoch", type=int, required=True)
    args = parser.parse_args()
    try:
        generate(
            args.root,
            args.artifacts_dir,
            args.sbom,
            args.subjects,
            args.tag,
            args.commit,
            args.epoch,
        )
    except (OSError, UnicodeError, ValueError, tomllib.TOMLDecodeError) as error:
        parser.error(str(error))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
