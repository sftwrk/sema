#!/usr/bin/env python3
"""Stage qualified, exact-byte release downloads; never creates qualification evidence.

Main must complete the existing technical gates and provide their reviewed report.
Reads archives without extracting or executing their contents. Requires Python 3.11+.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import stat
import tarfile
import unicodedata
import zipfile

TERMS_VERSION = "2026-10-12"
TARGETS = {"aarch64-apple-darwin", "x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"}
KINDS = {"native-cli", "native-lsp", "native-toolchain", "vscode-extension"}
GATES = {"security", "licenses", "platform", "packaging", "provenance"}
MAX_NOTICE = 8 * 1024 * 1024


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def file_sha(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def safe_name(value: object) -> bool:
    return isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*", value) is not None and ".." not in value


def digest(value: object) -> bool:
    return isinstance(value, str) and re.fullmatch(r"[a-f0-9]{64}", value) is not None


def local_path(root: Path, path: str, prefix: str) -> Path:
    require(isinstance(path, str) and path.startswith(prefix), "Invalid public path")
    require(all(safe_name(part) for part in path[1:].split("/")), "Unsafe public path")
    candidate = root.joinpath(path[1:])
    require(candidate.resolve().is_relative_to(root.resolve()), "Public path escapes root")
    return candidate


def archive_members(path: Path, requested: set[str], target: str,
                    inventory: dict[str, str], directories: list[str]) -> dict[str, bytes]:
    """Bind every regular member to reviewed bytes; retain only requested legal text."""
    require(isinstance(inventory, dict) and inventory and
            all(isinstance(name, str) and digest(value) for name, value in inventory.items()),
            "Exact reviewed archive member inventory required")
    require(isinstance(directories, list) and all(isinstance(name, str) for name in directories) and
            len(set(directories)) == len(directories), "Exact directory inventory required")
    require(requested <= inventory.keys(), "Legal member absent from reviewed inventory")
    seen_files: set[str] = set()
    seen_directories: set[str] = set()
    insensitive = target in {"aarch64-apple-darwin", "x86_64-pc-windows-msvc", "vscode"}
    windows = target in {"x86_64-pc-windows-msvc", "vscode"}
    explicit: set[tuple[str, ...]] = set()
    spellings: dict[tuple[str, ...], tuple[str, ...]] = {}
    node_types: dict[tuple[str, ...], str] = {}
    found: dict[str, bytes] = {}
    reserved = {"CON", "PRN", "AUX", "NUL", "CLOCK$", "CONIN$", "CONOUT$"}
    reserved.update(f"{prefix}{digit}" for prefix in ("COM", "LPT") for digit in "123456789¹²³")

    def name_ok(name: str, directory: bool) -> None:
        require(isinstance(name, str) and name and not name.startswith("/") and
                "\\" not in name and ":" not in name and "\0" not in name, "Unsafe archive member")
        require(not name.endswith("/") or directory, "File name has directory suffix")
        parts = tuple((name[:-1] if name.endswith("/") else name).split("/"))
        require(all(part not in {"", ".", ".."} for part in parts), "Unsafe archive path component")
        for part in parts:
            if windows:
                require(part == part.rstrip(" .") and
                        not any(ord(char) < 32 or char in '<>"|?*' for char in part),
                        "Windows-unsafe archive name")
                require(part.split(".", 1)[0].rstrip(" ").upper() not in reserved,
                        "Windows reserved device name")
        # Conservative NFD/case folding also rejects canonical Unicode aliases on
        # case-insensitive targets. VSIX must be safe on every supported host.
        keys = tuple(unicodedata.normalize("NFD", part).casefold() if insensitive else part for part in parts)
        for depth in range(1, len(parts) + 1):
            key, spelling = keys[:depth], parts[:depth]
            require(key not in spellings or spellings[key] == spelling,
                    "Target filesystem archive alias, including ancestor spelling")
            spellings[key] = spelling
            if depth < len(parts):
                require(node_types.get(key) != "file", "Archive path descends through a file")
                node_types[key] = "directory"
        require(keys not in explicit, "Duplicate archive member")
        required_type = "directory" if directory else "file"
        require(keys not in node_types or node_types[keys] == required_type,
                "Archive file/directory alias")
        explicit.add(keys)
        node_types[keys] = required_type

    def consume(name: str, size: int, stream) -> None:
        require(name in inventory, f"Unexpected archive file: {name}")
        maximum = MAX_NOTICE if name in requested else 256 * 1024 * 1024
        require(0 <= size <= maximum and (name not in requested or size > 0), "Invalid archive member size")
        checksum = hashlib.sha256()
        total = 0
        retained = bytearray()
        while chunk := stream.read(1024 * 1024):
            total += len(chunk)
            require(total <= maximum, "Archive member exceeds limit")
            checksum.update(chunk)
            if name in requested:
                retained.extend(chunk)
        require(total == size, "Truncated archive member")
        require(checksum.hexdigest() == inventory[name], f"Archive file digest mismatch: {name}")
        seen_files.add(name)
        if name in requested:
            found[name] = bytes(retained)

    if zipfile.is_zipfile(path):
        with zipfile.ZipFile(path) as archive:
            for member in archive.infolist():
                name_ok(member.filename, member.is_dir())
                mode = stat.S_IFMT(member.external_attr >> 16)
                require(not member.flag_bits & 1 and mode in (0, stat.S_IFREG, stat.S_IFDIR),
                        "Archive encrypted/nonregular member not allowed")
                if member.is_dir():
                    require(mode in (0, stat.S_IFDIR), "Archive directory type mismatch")
                    seen_directories.add(member.filename)
                else:
                    require(mode in (0, stat.S_IFREG), "Archive file type mismatch")
                    with archive.open(member) as stream:
                        consume(member.filename, member.file_size, stream)
    else:
        with tarfile.open(path, "r:*") as archive:
            for member in archive:
                name_ok(member.name, member.isdir())
                require(member.isdir() or member.isfile(), "Archive links/devices not allowed")
                if member.isdir():
                    seen_directories.add(member.name)
                else:
                    stream = archive.extractfile(member)
                    require(stream is not None, "Unreadable archive member")
                    with stream:
                        consume(member.name, member.size, stream)
    require(seen_files == inventory.keys(), "Missing reviewed archive files")
    require(seen_directories == set(directories), "Archive directory inventory differs")
    require(found.keys() == requested, f"Missing legal members: {sorted(requested - found.keys())}")
    return found

def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--evidence", type=Path, required=True)
    parser.add_argument("--artifacts-dir", type=Path, required=True)
    parser.add_argument("--repository", type=Path, default=Path(__file__).resolve().parents[1])
    args = parser.parse_args()
    repo = args.repository.resolve()
    public = repo / "docs-site/public"
    raw = args.evidence.read_bytes()
    evidence = json.loads(raw)
    require(evidence.get("schema") == 1 and evidence.get("approved") is True, "Reviewed approved evidence required")
    require(evidence.get("termsVersion") == TERMS_VERSION, "Wrong terms version")
    version = evidence.get("version")
    require(isinstance(version, str) and re.fullmatch(r"\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?", version) is not None, "Invalid release version")
    require(isinstance(evidence.get("reviewer"), str) and evidence["reviewer"].strip(), "Reviewer identity required")
    require(re.fullmatch(r"[a-f0-9]{40}", evidence.get("sourceCommit", "")) is not None, "Source commit required")
    subjects = evidence.get("artifacts")
    require(isinstance(subjects, list) and len(subjects) > 0, "No qualified artifacts")
    writes: dict[Path, bytes | Path] = {}
    artifacts = []
    ids: set[str] = set()
    filenames: set[str] = set()
    for subject in subjects:
        require(isinstance(subject, dict), "Invalid artifact subject")
        for key in ("id", "filename"):
            require(safe_name(subject.get(key)), f"Unsafe artifact {key}")
        require(subject["id"] not in ids and subject["filename"] not in filenames, "Duplicate artifact")
        ids.add(subject["id"])
        filenames.add(subject["filename"])
        kind, target = subject.get("kind"), subject.get("target")
        require(kind in KINDS, "Unsupported artifact kind")
        extension = kind == "vscode-extension"
        require(target == "vscode" if extension else target in TARGETS, "Unsupported target")
        require(subject["filename"].endswith(".vsix") if extension else subject["filename"].endswith((".tar.gz", ".tar.xz", ".zip")), "Unsupported archive format")
        require(isinstance(subject.get("label"), str) and 0 < len(subject["label"].strip()) <= 160, "Artifact label required")
        require(all(subject.get("gates", {}).get(gate) == "pass" for gate in GATES), "Technical gates incomplete")
        refs = subject.get("evidenceRefs")
        require(isinstance(refs, list) and len(refs) > 0, "Gate evidence references required")
        for reference in refs:
            path = local_path(public, reference["path"], "/downloads/evidence/")
            require(digest(reference.get("sha256")) and file_sha(path) == reference["sha256"], "Evidence reference mismatch")
        bundle = (args.artifacts_dir / subject["filename"]).resolve()
        require(bundle.is_relative_to(args.artifacts_dir.resolve()) and bundle.is_file(), "Missing or escaped bundle")
        require(digest(subject.get("sha256")) and file_sha(bundle) == subject["sha256"], "Bundle checksum mismatch")
        require(type(subject.get("bytes")) is int and subject["bytes"] > 0 and bundle.stat().st_size == subject["bytes"], "Bundle size mismatch")
        legal = subject.get("legalMembers")
        notices = subject.get("notices")
        require(isinstance(legal, dict) and isinstance(notices, list) and len(notices) > 0, "Archive notice inventory required")
        expected = {
            "license": (repo / ("editors/vscode/LICENSE" if extension else "LICENSE")).read_bytes(),
            "terms": (repo / "TERMS.txt").read_bytes(),
            "notice": (repo / ("editors/vscode/NOTICE" if extension else "NOTICE")).read_bytes(),
        }
        required = [legal[key] for key in expected] + notices
        require(all(isinstance(entry, dict) and isinstance(entry.get("member"), str) and digest(entry.get("sha256")) for entry in required), "Invalid legal member inventory")
        member_names = [entry["member"] for entry in required]
        require(len(set(member_names)) == len(member_names), "Legal members must be distinct")
        require(any(PurePosixPath(entry["member"]).name == "THIRD-PARTY-NOTICES.txt" for entry in notices), "Consolidated third-party notices required")
        members = archive_members(bundle, set(member_names), target, subject.get("members"), subject.get("directories"))
        for entry in required:
            require(sha(members[entry["member"]]) == entry["sha256"], "Archive member digest mismatch")
        for key, contents in expected.items():
            require(members[legal[key]["member"]] == contents, f"Embedded {key} differs from approved release text")
        if extension:
            for key, filename in (("license", "LICENSE"), ("terms", "TERMS.txt"), ("notice", "NOTICE")):
                require(legal[key]["member"] == f"extension/{filename}", "VSIX legal member path drifted")
            required_notices = {"extension/THIRD-PARTY-NOTICES.txt": (repo / "editors/vscode/THIRD-PARTY-NOTICES.txt").read_bytes()}
        else:
            required_notices = {}
            for filename, source in (
                ("sema-math-NOTICES.txt", "crates/sema-math/THIRD-PARTY-NOTICES.txt"),
                ("THIRD-PARTY-NOTICES.txt", "security/native-notices/THIRD-PARTY-NOTICES.txt"),
            ):
                matches = [entry["member"] for entry in notices if PurePosixPath(entry["member"]).name == filename]
                require(len(matches) == 1, f"Exact native {filename} member required")
                required_notices[matches[0]] = (repo / source).read_bytes()
        for member, contents in required_notices.items():
            require(member in {entry["member"] for entry in notices} and members.get(member) == contents,
                    f"Embedded upstream notices differ: {member}")
        artifact_notices = []
        for entry in notices:
            path = local_path(public, entry["path"], "/downloads/notices/")
            contents = members[entry["member"]]
            require(contents.decode("utf-8").strip(), "Empty upstream notice")
            require(path not in writes or writes[path] == contents, "Conflicting notice destination")
            writes[path] = contents
            artifact_notices.append({"path": entry["path"], "sha256": entry["sha256"]})
        writes[local_path(public, f"/downloads/artifacts/{subject['filename']}", "/downloads/artifacts/")] = bundle
        artifacts.append({**{key: subject[key] for key in ("id", "label", "kind", "target", "filename", "sha256", "bytes")}, "notices": artifact_notices})
    evidence_path = f"/downloads/evidence/release-{version}-{sha(raw)}.json"
    writes[local_path(public, evidence_path, "/downloads/evidence/")] = raw
    release = {"version": version, "termsVersion": TERMS_VERSION,
               "evidence": {"path": evidence_path, "sha256": sha(raw)}, "artifacts": artifacts}
    manifest_path = repo / "docs-site/src/data/downloads.json"
    manifest = json.loads(manifest_path.read_bytes())
    require(manifest.get("schema") == 1 and isinstance(manifest.get("releases"), list), "Invalid existing manifest")
    old = next((item for item in manifest["releases"] if item.get("version") == version), None)
    require(old is None or old == release, "Published version is immutable; use a new version")
    for item in manifest["releases"]:
        if item.get("version") != version:
            for artifact in item["artifacts"]:
                require(artifact["id"] not in ids and artifact["filename"] not in filenames, "Artifact identity collides with earlier release")
    if old is None:
        manifest["releases"].append(release)
    # Complete preflight before writes. Existing artifact/notice/evidence URLs are immutable.
    for destination, content in writes.items():
        if destination.exists():
            expected_sha = file_sha(content) if isinstance(content, Path) else sha(content)
            require(file_sha(destination) == expected_sha, f"Refusing to replace immutable asset: {destination}")
    for destination, content in writes.items():
        if destination.exists():
            continue
        destination.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(content, Path):
            # Publish the manifest only after copied bytes match the qualified subject.
            import shutil
            with content.open("rb") as source, destination.open("xb") as output:
                shutil.copyfileobj(source, output)
            qualified_sha = next(item["sha256"] for item in artifacts if item["filename"] == destination.name)
            require(file_sha(destination) == qualified_sha, "Source bundle changed during staging")
        else:
            destination.write_bytes(content)
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"Staged {len(artifacts)} qualified artifact(s) for {version}; no build or publication performed.")


if __name__ == "__main__":
    main()
