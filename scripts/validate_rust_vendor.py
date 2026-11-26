#!/usr/bin/env python3
"""Validate manifest-only third-party migrations; never classify path crates by source=None."""
from __future__ import annotations

import argparse
import hashlib
import json
import sys
import tomllib
from pathlib import Path


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def tree_digest(files: dict[str, str]) -> str:
    return digest("".join(f"{files[path]}  {path}\n" for path in sorted(files)).encode())


def load_vendor(root: Path) -> dict[tuple[str, str], dict]:
    root = root.resolve()
    document = json.loads((root / "security/rust-vendor.json").read_text())
    if document.get("schema") != 1 or not document.get("packages"):
        raise ValueError("invalid or empty Rust vendor provenance")
    records = {}
    paths = set()
    for record in document["packages"]:
        name, version = record["name"], record["version"]
        key = (name, version)
        relative = f"vendor/{name}-{version}"
        if key in records or record["path"] != relative:
            raise ValueError(f"duplicate or invalid vendor identity: {key}")
        directory = root / relative
        if directory.is_symlink() or not directory.is_dir():
            raise ValueError(f"vendor directory must be regular: {relative}")
        actual = {}
        for path in directory.rglob("*"):
            if path.is_symlink() or not (path.is_file() or path.is_dir()):
                raise ValueError(f"non-regular vendor entry: {path}")
            if path.is_file():
                actual[path.relative_to(directory).as_posix()] = digest(path.read_bytes())
        upstream = record["upstream_files"]
        if actual != record["files"] or tree_digest(actual) != record["tree_sha256"]:
            raise ValueError(f"vendor tree changed: {relative}")
        if actual.keys() != upstream.keys():
            raise ValueError(f"vendor file set differs from upstream: {relative}")
        if any(actual[p] != upstream[p] for p in actual if p != "Cargo.toml"):
            raise ValueError(f"vendor change exceeds manifest-only migration: {relative}")
        original = record["upstream_manifest"]
        if digest(original.encode()) != upstream["Cargo.toml"]:
            raise ValueError(f"upstream manifest identity mismatch: {relative}")
        old = tomllib.loads(original)["dependencies"]["paste"]
        before = f'[dependencies.paste]\nversion = "{old["version"]}"'
        after = (
            '[dependencies.paste]\n'
            '# SEMA: replace unmaintained paste with pastey; upstream source code unchanged.\n'
            'version = "=0.2.3"\npackage = "pastey"'
        )
        expected_manifest = original.replace(before, after, 1)
        if key in {("metal", "0.27.0"), ("metal", "0.29.0")}:
            expected_manifest += (
                "\n# SEMA: declare the legacy cfg emitted by objc macros without enabling it.\n"
                "[lints.rust]\n"
                "unexpected_cfgs = { level = \"warn\", check-cfg = ['cfg(feature, values(\"cargo-clippy\"))'] }\n"
            )
        if original.count(before) != 1 or (directory / "Cargo.toml").read_text() != expected_manifest:
            raise ValueError(f"unexpected vendor manifest patch: {relative}")
        manifest = tomllib.loads((directory / "Cargo.toml").read_text())
        package = manifest["package"]
        if (package["name"], package["version"], package["license"]) != (name, version, record["license"]):
            raise ValueError(f"vendor manifest identity/license mismatch: {relative}")
        licenses = record["license_files"]
        if not licenses or any(p not in upstream or actual[p] != upstream[p] for p in licenses):
            raise ValueError(f"vendor licenses missing or changed: {relative}")
        expected_url = f"https://static.crates.io/crates/{name}/{name}-{version}.crate"
        archive_hash = record["archive_sha256"]
        if record["archive_url"] != expected_url or len(archive_hash) != 64 or any(c not in "0123456789abcdef" for c in archive_hash):
            raise ValueError(f"invalid upstream archive provenance: {relative}")
        records[key] = record
        paths.add(directory)
    vendor = root / "vendor"
    if vendor.is_symlink() or set(vendor.iterdir()) != paths:
        raise ValueError("unreviewed entry in Rust vendor root")
    return records


def attribution_rows(root: Path, metadata: dict, records: dict) -> list[tuple[str, str, str]]:
    workspace = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]
    first_party = {}
    for member in workspace["members"] + workspace.get("exclude", []):
        manifest = (root / member / "Cargo.toml").resolve()
        # Excluded vendor roots are not first-party identities.
        if member.startswith("crates/sema-") and manifest.is_file():
            first_party[manifest] = tomllib.loads(manifest.read_text())["package"]["name"]
    rows = []
    for package in metadata["packages"]:
        key = (package["name"], package["version"])
        if package["name"] == "paste":
            raise ValueError("unmaintained paste remains in resolved Cargo graph")
        if package.get("source") is not None:
            rows.append((*key, package.get("license") or "<missing>"))
            continue
        manifest = Path(package["manifest_path"]).resolve()
        record = records.get(key)
        if record and manifest == (root / record["path"] / "Cargo.toml").resolve():
            if package.get("license") != record["license"]:
                raise ValueError(f"metadata vendor license mismatch: {key}")
            rows.append((*key, record["license"]))
        elif first_party.get(manifest) != package["name"]:
            raise ValueError(f"unclassified path dependency: {key} at {manifest}")
    return rows


def vendor_source(record: dict) -> str:
    return f'vendored:{record["path"]}@sha256:{record["tree_sha256"]}'


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--metadata", type=Path)
    args = parser.parse_args()
    try:
        root = args.root.resolve()
        records = load_vendor(root)
        if args.metadata:
            metadata = json.loads(args.metadata.read_text())
            for row in sorted(set(attribution_rows(root, metadata, records))):
                print("\t".join(row))
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"Rust vendor provenance: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
