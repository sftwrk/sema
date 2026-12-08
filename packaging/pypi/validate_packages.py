#!/usr/bin/env python3
"""Build and validate Sema's three proprietary Python package candidates."""

import base64
from dataclasses import dataclass
import csv
from email.parser import BytesParser
import hashlib
import importlib
import importlib.util
import io
import json
from pathlib import Path, PurePosixPath
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile

from sync_runtime_assets import ASSETS as ASSET_PATHS


ROOT = Path(__file__).resolve().parents[2]
PYTHON_CONTRACT = ">=3.12,<3.13"
PROJECTS = {
    ROOT / "packaging/pypi": ("sema-lang", "py3-none-"),
    ROOT / "sdk/python": ("sema-lang-sdk", "py3-none-any"),
    ROOT / "crates/sema-py": ("sema-lang-native", "cp312-cp312-"),
}
UNVERIFIED_MODELS = {"torchvision", "soundfile", "sacremoses", "easyocr"}
MAX_ARCHIVE_MEMBERS = 2_048
# The stripped release `sema` binary (Cranelift JIT + physics engines) measures
# ~20 MiB on macOS arm64; the aggregate expanded-bytes cap stays the real bound.
MAX_ARCHIVE_FILE_BYTES = 32 * 1024 * 1024
MAX_ARCHIVE_EXPANDED_BYTES = 64 * 1024 * 1024
MAX_ARCHIVE_PATH_CHARS = 512
ALLOWED_CRATES = {
    "sema-cli",
    "sema-core",
    "sema-kernel",
    "sema-lsp",
    "sema-math",
    # Optional `real-model` crate: maturin's PEP 517 sdist hook resolves all
    # features, so it packages every optional path dependency.
    "sema-model",
    "sema-physics",
    "sema-runtime",
    "sema-syntax",
}
# maturin flattens the standalone sema-py graph into sibling crate roots.
NATIVE_SDIST_CRATES = {
    "sema-core",
    "sema-kernel",
    "sema-math",
    "sema-model",
    "sema-physics",
    "sema-py",
    "sema-runtime",
    "sema-syntax",
}
# Third-party notices travel with the crate sources that embed that code.
ALLOWED_NOTICE_NAMES = {"THIRD-PARTY-NOTICES.txt"}
ALLOWED_SOURCE_SUFFIXES = {
    ".bytes",
    ".css",
    ".html",
    ".js",
    ".json",
    ".jsonl",
    ".lock",
    ".md",
    ".orig",
    ".py",
    ".rs",
    ".sema",
    ".toml",
}
FORBIDDEN_NAMES = {".env", "credentials", "credentials.json", "id_rsa", "secrets", "token"}
RUST_VENDOR_MANIFEST = ROOT / "security/rust-vendor.json"
# Archive members under `vendor/` are exactly the hash-pinned vendored files.
SDIST_VENDOR_ROOT = "vendor"
SDIST_VENDOR_INCLUDE = {"path": f"{SDIST_VENDOR_ROOT}/**/*", "format": "sdist"}


@dataclass(frozen=True)
class SdistStage:
    """How one Rust sdist is staged in the exact layout maturin writes.

    `stage_dir` is where the staged pyproject.toml lives; maturin places that
    pyproject at the sdist root and resolves `include` globs against it, so
    the staged `vendor/`, the rewritten `manifest-path` and the
    `[patch.crates-io]` paths of `patch_manifest` resolve identically in the
    staged tree and in the extracted sdist.
    """

    project: str
    stage_dir: str
    manifest_path: tuple[str, str]
    patch_manifest: str
    patch_prefix: tuple[str, str] | None


SDIST_STAGES = {
    "sema-lang": SdistStage(
        project="packaging/pypi",
        stage_dir="",
        manifest_path=("../../crates/sema-cli/Cargo.toml", "crates/sema-cli/Cargo.toml"),
        patch_manifest="Cargo.toml",
        patch_prefix=None,
    ),
    "sema-lang-native": SdistStage(
        project="crates/sema-py",
        stage_dir="crates",
        manifest_path=("Cargo.toml", "sema-py/Cargo.toml"),
        patch_manifest="crates/sema-py/Cargo.toml",
        patch_prefix=("../../vendor/", "../vendor/"),
    ),
}


class ValidationError(Exception):
    """A release invariant is absent or has drifted."""


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValidationError(message)


def project_metadata(project: Path) -> dict:
    with (project / "pyproject.toml").open("rb") as stream:
        return tomllib.load(stream)


def package_name(requirement: str) -> str:
    return requirement.split("[", 1)[0].split("==", 1)[0].lower()


def python_contract_matches(value: str) -> bool:
    return {part.strip() for part in value.split(",")} == {">=3.12", "<3.13"}


def validate_source(project: Path, expected_name: str) -> None:
    config = project_metadata(project)
    build_requires = config["build-system"]["requires"]
    require(
        build_requires == config["dependency-groups"]["build"],
        f"{expected_name}: build group differs from build-system requirements",
    )
    require(
        all("==" in requirement for requirement in build_requires),
        f"{expected_name}: build requirements must use exact versions",
    )
    metadata = config["project"]
    require(metadata["name"] == expected_name, f"{expected_name}: project name drift")
    require(
        metadata["requires-python"] == PYTHON_CONTRACT,
        f"{expected_name}: Python consumer contract drift",
    )
    require(metadata["license"] == "LicenseRef-Proprietary", f"{expected_name}: license drift")
    require(
        not any(value.startswith("License ::") for value in metadata["classifiers"]),
        f"{expected_name}: deprecated license classifier present",
    )
    packaging = config["tool"]["sema-packaging"]
    require(
        packaging["release-python"] == "3.12.12" and packaging["uv"] == "0.9.17",
        f"{expected_name}: release tool contract drift",
    )
    require(
        packaging["registry-evidence"]
        == {
            "checked-at": "2026-07-11",
            "pypi-json-status": 404,
            "reserved": False,
            "release-requires": ["owner-reservation", "trusted-publisher"],
        },
        f"{expected_name}: fail-closed registry evidence drift",
    )
    lock = (project / "uv.lock").read_text(encoding="utf-8")
    require(
        'requires-python = "==3.12.*"' in lock,
        f"{expected_name}: lock Python contract drift",
    )
    require('hash = "sha256:' in lock, f"{expected_name}: lock has no hashes")
    if expected_name == "sema-lang-sdk":
        models = metadata["optional-dependencies"]["models"]
        require(
            all("==" in requirement for requirement in models),
            "sema-lang-sdk: direct model requirements must use exact versions",
        )
        direct_models = {package_name(requirement) for requirement in models}
        require(
            not (direct_models & UNVERIFIED_MODELS),
            "sema-lang-sdk: unverified packages leaked into the models extra",
        )
        evidence = config["tool"]["sema-sdk"]["model-evidence"]
        require(
            set(evidence["unverified-direct-packages"]) == UNVERIFIED_MODELS,
            "sema-lang-sdk: unverified model evidence drift",
        )
        require(
            not any(f'name = "{name}"' in lock for name in UNVERIFIED_MODELS),
            "sema-lang-sdk: unverified package leaked into the lock",
        )
        require(
            config["tool"]["uv"]["index"][0]
            == {
                "name": "pytorch-cpu",
                "url": "https://download.pytorch.org/whl/cpu",
                "explicit": True,
            },
            "sema-lang-sdk: official CPU torch index drift",
        )
    if expected_name == "sema-lang-native":
        with (project / "Cargo.toml").open("rb") as stream:
            cargo = tomllib.load(stream)
        require(
            cargo["dependencies"]["pyo3"]["version"] == "=0.29.0",
            "sema-lang-native: PyO3 ABI dependency drift",
        )
        require(
            cargo["dependencies"]["pyo3"]["features"] == ["extension-module"],
            "sema-lang-native: unqualified abi3/free-threaded feature present",
        )
        source = project.joinpath("src/lib.rs").read_text(encoding="utf-8")
        require("#[pyclass(unsendable)]" in source, "sema-lang-native: ownership contract drift")
        require("gil_used = false" not in source, "sema-lang-native: unsafe free-thread claim")


def read_metadata(artifact: Path):
    if artifact.suffix == ".whl":
        with zipfile.ZipFile(artifact) as archive:
            names = [name for name in archive.namelist() if name.endswith(".dist-info/METADATA")]
            require(len(names) == 1, f"{artifact.name}: expected one wheel METADATA")
            return BytesParser().parsebytes(archive.read(names[0]))
    with tarfile.open(artifact, "r:gz") as archive:
        members = validate_sdist_archive(archive, artifact)
        members = [
            member
            for member in members
            if member.name.endswith("/PKG-INFO") and member.name.count("/") == 1
        ]
        require(len(members) == 1, f"{artifact.name}: expected one sdist PKG-INFO")
        stream = archive.extractfile(members[0])
        require(stream is not None, f"{artifact.name}: cannot read PKG-INFO")
        return BytesParser().parsebytes(stream.read())


def forbidden_archive_part(part: str) -> bool:
    """Dotfiles (except Cargo's VCS stamp) and build output never ship."""
    return (part.startswith(".") and part != ".cargo_vcs_info.json") or part == "target"


def safe_archive_paths(names: list[str], artifact: Path) -> None:
    require(len(names) == len(set(names)), f"{artifact.name}: duplicate archive path")
    for name in names:
        require(name and len(name) <= MAX_ARCHIVE_PATH_CHARS, f"{artifact.name}: path size")
        require("\0" not in name and "\\" not in name, f"{artifact.name}: invalid path byte")
        require(":" not in name and "//" not in name, f"{artifact.name}: unsafe path form")
        path = PurePosixPath(name)
        require(not path.is_absolute(), f"{artifact.name}: absolute archive path")
        require(
            all(part not in ("", ".", "..") for part in path.parts),
            f"{artifact.name}: path traversal",
        )
        require(
            not any(forbidden_archive_part(part) for part in path.parts),
            f"{artifact.name}: forbidden dotfile/target path: {name}",
        )
        require(
            not any(part.lower() in FORBIDDEN_NAMES for part in path.parts),
            f"{artifact.name}: credential-like path",
        )


def validate_sdist_archive(archive: tarfile.TarFile, artifact: Path) -> list[tarfile.TarInfo]:
    members = archive.getmembers()
    validate_tar_members(members, artifact)
    return members


def validate_tar_members(members: list[tarfile.TarInfo], artifact: Path) -> None:
    require(len(members) <= MAX_ARCHIVE_MEMBERS, f"{artifact.name}: member cap exceeded")
    safe_archive_paths([member.name for member in members], artifact)
    expanded = 0
    for member in members:
        require(member.isfile() or member.isdir(), f"{artifact.name}: non-file/dir tar member")
        if member.isfile():
            require(member.size <= MAX_ARCHIVE_FILE_BYTES, f"{artifact.name}: file size cap")
            expanded += member.size
    require(expanded <= MAX_ARCHIVE_EXPANDED_BYTES, f"{artifact.name}: expanded size cap")


def archive_negative_test() -> None:
    artifact = Path("negative.tar.gz")
    invalid_names = (
        "",
        "../escape",
        "/absolute",
        "C:/drive",
        "root//empty",
        "root\\windows",
        "root/\0nul",
        "root/.env",
        "root/target/file",
        "root/credentials",
    )
    for name in invalid_names:
        try:
            safe_archive_paths([name], artifact)
        except ValidationError:
            continue
        raise ValidationError(f"archive negative path accepted: {name}")
    link = tarfile.TarInfo("root/link")
    link.type = tarfile.SYMTYPE
    oversized = tarfile.TarInfo("root/large.bin")
    oversized.size = MAX_ARCHIVE_FILE_BYTES + 1
    for member in (link, oversized):
        try:
            validate_tar_members([member], artifact)
        except ValidationError:
            continue
        raise ValidationError(f"archive negative member accepted: {member.name}")
    print("python-packaging: unsafe archive negative controls rejected")


def component_license(component: dict) -> tuple[str, ...]:
    values = []
    for entry in component.get("licenses", []):
        if "expression" in entry:
            values.append(entry["expression"])
        elif "license" in entry:
            license_data = entry["license"]
            values.append(license_data.get("id") or license_data.get("name", ""))
    return tuple(sorted(values))


def walk_components(component: dict):
    yield component
    for child in component.get("components", []):
        yield from walk_components(child)


def sbom_semantics(data: bytes, expected_root: str, expected_internal: set[str]) -> tuple:
    document = json.loads(data)
    require(document["bomFormat"] == "CycloneDX", f"{expected_root}: SBOM format drift")
    root = document["metadata"]["component"]
    require(root["name"] == expected_root, f"{expected_root}: SBOM root name drift")
    require(root["version"] == "0.1.0", f"{expected_root}: SBOM root version drift")
    require(
        component_license(root) == ("LicenseRef-Proprietary",),
        f"{expected_root}: SBOM root license drift",
    )
    components = list(walk_components(root)) + [
        nested
        for component in document.get("components", [])
        for nested in walk_components(component)
    ]
    refs = {component.get("bom-ref") for component in components}
    require(None not in refs and len(refs) == len(components), f"{expected_root}: SBOM ref drift")
    identities = {
        (component["name"], component["version"], component["type"], component_license(component))
        for component in components
    }
    internal = {
        component["name"]: component
        for component in components
        if component["name"] in expected_internal
    }
    require(set(internal) == expected_internal, f"{expected_root}: SBOM internal components drift")
    for name, component in internal.items():
        require(component["version"] == "0.1.0", f"{name}: SBOM version drift")
        require(
            component_license(component) == ("LicenseRef-Proprietary",),
            f"{name}: SBOM license drift",
        )
    dependencies = document.get("dependencies", [])
    dependency_refs = [dependency["ref"] for dependency in dependencies]
    require(
        len(dependency_refs) == len(set(dependency_refs)),
        f"{expected_root}: duplicate SBOM dependency",
    )
    for dependency in dependencies:
        require(dependency["ref"] in refs, f"{expected_root}: unresolved SBOM dependency")
        targets = dependency.get("dependsOn", [])
        require(len(targets) == len(set(targets)), f"{expected_root}: duplicate SBOM edge")
        require(set(targets) <= refs, f"{expected_root}: unresolved SBOM edge")
    edges = {
        (dependency["ref"], target)
        for dependency in dependencies
        for target in dependency.get("dependsOn", [])
    }
    return root["name"], root["version"], component_license(root), identities, len(edges)


def validate_wheel_contents(wheel: Path, expected_name: str) -> None:
    normalized = expected_name.replace("-", "_")
    info = f"{normalized}-0.1.0.dist-info"
    with zipfile.ZipFile(wheel) as archive:
        entries = archive.infolist()
        require(len(entries) <= MAX_ARCHIVE_MEMBERS, f"{wheel.name}: member cap exceeded")
        require(
            sum(entry.file_size for entry in entries) <= MAX_ARCHIVE_EXPANDED_BYTES,
            f"{wheel.name}: expanded size cap",
        )
        for entry in entries:
            require(not entry.is_dir(), f"{wheel.name}: unexpected directory entry")
            require(entry.file_size <= MAX_ARCHIVE_FILE_BYTES, f"{wheel.name}: file size cap")
            mode = entry.external_attr >> 16
            require(not stat.S_ISLNK(mode), f"{wheel.name}: symlink entry")
        names = [entry.filename for entry in entries]
        safe_archive_paths(names, wheel)
        if expected_name == "sema-lang":
            sbom = f"{info}/sboms/sema-cli.cyclonedx.json"
            expected = {
                f"{normalized}-0.1.0.data/scripts/sema",
                f"{info}/METADATA",
                f"{info}/WHEEL",
                sbom,
                f"{info}/RECORD",
            }
        elif expected_name == "sema-lang-sdk":
            expected = {
                "sema_lang_sdk/__init__.py",
                "sema_lang_sdk/ocr.py",
                "sema_lang_sdk/stt.py",
                "sema_lang_sdk/tts.py",
                "sema_lang_sdk/vision.py",
                f"{info}/METADATA",
                f"{info}/WHEEL",
                f"{info}/top_level.txt",
                f"{info}/RECORD",
            }
        else:
            sbom = f"{info}/sboms/sema-py.cyclonedx.json"
            extensions = [
                name for name in names if name.startswith("sema_lang_native/sema_lang_native.")
            ]
            require(len(extensions) == 1, "sema-lang-native: expected one native extension")
            require(
                extensions[0].endswith((".so", ".pyd")),
                "sema-lang-native: unexpected native extension suffix",
            )
            expected = {
                "sema_lang_native/__init__.py",
                extensions[0],
                f"{info}/METADATA",
                f"{info}/WHEEL",
                sbom,
                f"{info}/RECORD",
            }
        require(set(names) == expected, f"{wheel.name}: unexpected wheel contents")
        rows = list(csv.reader(io.StringIO(archive.read(f"{info}/RECORD").decode())))
        require({row[0] for row in rows} == expected, f"{wheel.name}: RECORD path drift")
        for path, digest, size in rows:
            if path == f"{info}/RECORD":
                require(not digest and not size, f"{wheel.name}: RECORD self-hash present")
                continue
            content = archive.read(path)
            encoded = base64.urlsafe_b64encode(hashlib.sha256(content).digest()).rstrip(b"=")
            require(digest == f"sha256={encoded.decode()}", f"{wheel.name}: hash drift for {path}")
            require(size == str(len(content)), f"{wheel.name}: size drift for {path}")
        if expected_name == "sema-lang":
            sbom_semantics(
                archive.read(sbom),
                "sema-cli",
                {"sema-cli", "sema-core", "sema-lsp", "sema-math", "sema-runtime"},
            )
        elif expected_name == "sema-lang-native":
            sbom_semantics(
                archive.read(sbom),
                "sema-py",
                {"sema-py", "sema-core", "sema-math", "sema-runtime"},
            )


def sdist_vendor_files() -> dict[str, str]:
    """Vendored patch-tree files an sdist must carry, keyed by sdist path.

    Every `security/rust-vendor.json` tree ships with its pinned digests;
    upstream CI/VCS dotfiles (`.github/`, `.gitignore`) are not build inputs
    and stay out under the same rule that rejects dotfiles in any archive.
    """
    manifest = json.loads(RUST_VENDOR_MANIFEST.read_text(encoding="utf-8"))
    files = {}
    for package in manifest["packages"]:
        base = PurePosixPath(package["path"])
        require(
            len(base.parts) == 2 and base.parts[0] == SDIST_VENDOR_ROOT,
            f"rust-vendor: {base} is not a direct {SDIST_VENDOR_ROOT}/ tree",
        )
        for name, digest in package["files"].items():
            if not any(forbidden_archive_part(part) for part in PurePosixPath(name).parts):
                files[str(base / name)] = digest
    return files


def validate_sdist_vendor(
    archive: tarfile.TarFile, members: list[tarfile.TarInfo], root: str, sdist: Path
) -> None:
    expected = sdist_vendor_files()
    shipped = {
        member.name.removeprefix(f"{root}/"): member
        for member in members
        if member.isfile() and member.name.startswith(f"{root}/{SDIST_VENDOR_ROOT}/")
    }
    missing = sorted(set(expected) - set(shipped))
    extra = sorted(set(shipped) - set(expected))
    require(
        not missing and not extra,
        f"{sdist.name}: vendored patch trees drift: missing {missing[:5]} "
        f"({len(missing)}), unexpected {extra[:5]} ({len(extra)})",
    )
    for name, member in shipped.items():
        stream = archive.extractfile(member)
        require(stream is not None, f"{sdist.name}: cannot read {name}")
        require(
            hashlib.sha256(stream.read()).hexdigest() == expected[name],
            f"{sdist.name}: {name} differs from security/rust-vendor.json",
        )


def validate_sdist_contents(sdist: Path, expected_name: str) -> None:
    normalized = expected_name.replace("-", "_")
    root = f"{normalized}-0.1.0"
    with tarfile.open(sdist, "r:gz") as archive:
        members = validate_sdist_archive(archive, sdist)
        names = [member.name for member in members if member.isfile()]
        require(all(name.startswith(f"{root}/") for name in names), f"{sdist.name}: root drift")
        if expected_name in SDIST_STAGES:
            validate_sdist_vendor(archive, members, root, sdist)
    relative = {name.removeprefix(f"{root}/") for name in names}
    if expected_name == "sema-lang-sdk":
        expected = {
            "PKG-INFO",
            "README.md",
            "pyproject.toml",
            "setup.cfg",
            "sema_lang_sdk/__init__.py",
            "sema_lang_sdk/ocr.py",
            "sema_lang_sdk/stt.py",
            "sema_lang_sdk/tts.py",
            "sema_lang_sdk/vision.py",
            f"{normalized}.egg-info/PKG-INFO",
            f"{normalized}.egg-info/SOURCES.txt",
            f"{normalized}.egg-info/dependency_links.txt",
            f"{normalized}.egg-info/requires.txt",
            f"{normalized}.egg-info/top_level.txt",
        }
        require(relative == expected, f"{sdist.name}: unexpected sdist contents")
        return
    allowed = {"Cargo.lock", "Cargo.toml", "PKG-INFO", "README.md", "pyproject.toml"}
    unexpected = set()
    for name in relative - allowed:
        path = PurePosixPath(name)
        if path.parts[0] == SDIST_VENDOR_ROOT:
            continue  # exact membership and digests checked by validate_sdist_vendor
        if expected_name == "sema-lang":
            valid_root = (
                len(path.parts) > 2
                and path.parts[0] == "crates"
                and path.parts[1] in ALLOWED_CRATES
            )
        else:
            valid_root = len(path.parts) > 1 and path.parts[0] in NATIVE_SDIST_CRATES
        allowed_file = path.suffix in ALLOWED_SOURCE_SUFFIXES or path.name in ALLOWED_NOTICE_NAMES
        if not valid_root or not allowed_file:
            unexpected.add(name)
    require(not unexpected, f"{sdist.name}: unexpected sdist paths: {sorted(unexpected)}")
    runtime = (
        "crates/sema-runtime/assets/" if expected_name == "sema-lang" else "sema-runtime/assets/"
    )
    assets = {f"{runtime}{path}" for path in ASSET_PATHS} | {f"{runtime}README.md"}
    require(assets <= relative, f"{sdist.name}: embedded runtime assets missing")


def validate_artifacts(project: Path, expected_name: str, wheel_tag: str, work: Path) -> None:
    artifacts = work / f"{expected_name}-dist"
    wheels = list(artifacts.glob("*.whl"))
    sdists = list(artifacts.glob("*.tar.gz"))
    require(len(wheels) == 1, f"{expected_name}: expected one wheel, got {len(wheels)}")
    require(len(sdists) == 1, f"{expected_name}: expected one sdist, got {len(sdists)}")
    normalized = expected_name.replace("-", "_")
    require(sdists[0].name == f"{normalized}-0.1.0.tar.gz", f"{expected_name}: sdist name drift")
    require(wheel_tag in wheels[0].name, f"{expected_name}: unexpected wheel tag")
    for artifact in [wheels[0], sdists[0]]:
        metadata = read_metadata(artifact)
        require(metadata["Name"] == expected_name, f"{artifact.name}: project name drift")
        require(metadata["Version"] == "0.1.0", f"{artifact.name}: version drift")
        require(
            python_contract_matches(metadata["Requires-Python"]),
            f"{artifact.name}: Python contract drift",
        )
        require(
            metadata["License-Expression"] == "LicenseRef-Proprietary",
            f"{artifact.name}: license expression drift",
        )
        require(not metadata["License"], f"{artifact.name}: deprecated License metadata present")
        require(
            not any(value.startswith("License ::") for value in metadata.get_all("Classifier", [])),
            f"{artifact.name}: deprecated license classifier present",
        )
        rendered = metadata.as_string().lower()
        for forbidden_claim in ("abi3", "free-thread", "gil_used"):
            require(
                forbidden_claim not in rendered,
                f"{artifact.name}: unqualified {forbidden_claim} claim",
            )
    validate_wheel_contents(wheels[0], expected_name)
    validate_sdist_contents(sdists[0], expected_name)


def extract_sdist(sdist: Path, destination: Path, expected_name: str) -> None:
    validate_sdist_contents(sdist, expected_name)
    destination.mkdir(parents=True, exist_ok=False)
    with tarfile.open(sdist, "r:gz") as archive:
        archive.extractall(destination, filter="data")
    print(f"python-packaging: {expected_name} sdist safely extracted")


def vendored_packages() -> dict[tuple[str, str], str]:
    manifest = json.loads(RUST_VENDOR_MANIFEST.read_text(encoding="utf-8"))
    return {
        (package["name"], package["version"]): package["path"]
        for package in manifest["packages"]
    }


def require_patch_targets(manifest: Path, project_root: Path) -> None:
    """`[patch.crates-io]` must map every vendored crate into `project_root/vendor`."""
    with manifest.open("rb") as stream:
        patches = tomllib.load(stream).get("patch", {}).get("crates-io", {})
    by_path = {
        (project_root / path).resolve(): name for (name, _), path in vendored_packages().items()
    }
    targets = set()
    for key, spec in patches.items():
        require(
            isinstance(spec, dict) and "path" in spec,
            f"{manifest}: patch {key} is not a vendored path patch",
        )
        target = (manifest.parent / spec["path"]).resolve()
        require(
            target in by_path,
            f"{manifest}: patch {key} -> {spec['path']} is outside {project_root / SDIST_VENDOR_ROOT}",
        )
        require(spec.get("package", key) == by_path[target], f"{manifest}: patch {key} crate drift")
        targets.add(target)
    unpatched = sorted(str(path) for path in set(by_path) - targets)
    require(not unpatched, f"{manifest}: vendored trees without a patch entry: {unpatched}")


def staged_source_files() -> list[str]:
    """Workspace files exactly as cargo lists them from the git checkout."""
    listing = subprocess.run(
        [
            "git", "-C", str(ROOT), "ls-files", "-z", "--cached", "--others",
            "--exclude-standard", "--", "Cargo.toml", "Cargo.lock", "crates",
        ],
        check=True,
        capture_output=True,
    ).stdout.decode("utf-8")
    return sorted({name for name in listing.split("\0") if name})


def stage_sdist_source(expected_name: str, destination: Path) -> Path:
    """Copy a Rust package into the layout its sdist has; return the pyproject dir.

    The repository tree is never modified. Vendored trees are copied from the
    digests in security/rust-vendor.json beside the staged pyproject, and the
    staged `include` globs carry them into the sdist root, where the staged
    `[patch.crates-io]` paths already point.
    """
    require(expected_name in SDIST_STAGES, f"{expected_name}: no Rust sdist stage")
    stage = SDIST_STAGES[expected_name]
    destination = destination.resolve()
    require(
        not destination.is_relative_to(ROOT),
        f"{expected_name}: sdist staging must stay outside the repository",
    )
    destination.mkdir(parents=True, exist_ok=False)
    project = ROOT / stage.project
    for name in staged_source_files():
        source = ROOT / name
        if name == f"{stage.project}/pyproject.toml" or not (source.exists() or source.is_symlink()):
            continue  # the staged pyproject is written below; deleted files are not sources
        require(
            source.is_file() and not source.is_symlink(),
            f"{name}: staged sources must be regular files",
        )
        target = destination / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
    project_root = destination / stage.stage_dir
    for name, digest in sdist_vendor_files().items():
        data = (ROOT / name).read_bytes()
        require(
            hashlib.sha256(data).hexdigest() == digest,
            f"{name}: differs from security/rust-vendor.json",
        )
        # The repository workspace patches `vendor/` (member crates such as
        # sema-physics load it while being listed); the sdist ships the copy
        # beside the staged pyproject.
        for vendor_root in {destination, project_root}:
            target = vendor_root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
    require_patch_targets(destination / "Cargo.toml", destination)
    patch_manifest = destination / stage.patch_manifest
    if stage.patch_prefix is not None:
        old, new = stage.patch_prefix
        text = patch_manifest.read_text(encoding="utf-8")
        patch_manifest.write_text(
            text.replace(f'path = "{old}', f'path = "{new}'), encoding="utf-8"
        )
    require_patch_targets(patch_manifest, project_root)
    old, new = stage.manifest_path
    line = f'manifest-path = "{old}"'
    pyproject = (project / "pyproject.toml").read_text(encoding="utf-8")
    require(pyproject.count(line) == 1, f"{expected_name}: pyproject manifest-path drift")
    include = ", ".join(f'{key} = "{value}"' for key, value in SDIST_VENDOR_INCLUDE.items())
    project_root.joinpath("pyproject.toml").write_text(
        pyproject.replace(line, f'manifest-path = "{new}"\ninclude = [{{ {include} }}]'),
        encoding="utf-8",
    )
    maturin = project_metadata(project_root)["tool"]["maturin"]
    require(
        maturin["manifest-path"] == new
        and maturin["include"] == [SDIST_VENDOR_INCLUDE]
        and (project_root / new).is_file(),
        f"{expected_name}: staged pyproject drift",
    )
    shutil.copyfile(project / "README.md", project_root / "README.md")
    return project_root


def check_sdist_graph(metadata: dict, source: Path, expected_name: str) -> list[str]:
    """Every vendored crate in the graph must be the vendored tree inside `source`."""
    vendored = vendored_packages()
    vendored_names = {name for name, _ in vendored}
    packages = {package["id"]: package for package in metadata["packages"]}
    graph = sorted(
        (packages[node["id"]] for node in metadata["resolve"]["nodes"]),
        key=lambda package: (package["name"], package["version"]),
    )
    require(
        not any(package["name"] == "paste" for package in graph),
        f"{expected_name}: unmaintained `paste` resolved in the sdist graph",
    )
    report = []
    for package in graph:
        name, version = package["name"], package["version"]
        if name not in vendored_names:
            continue
        label = f"{expected_name}: {name} {version}"
        require((name, version) in vendored, f"{label} is not a vendored patch target")
        require(package["source"] is None, f"{label} resolved from {package['source']}")
        expected = (source / vendored[(name, version)] / "Cargo.toml").resolve()
        actual = Path(package["manifest_path"]).resolve()
        require(actual == expected, f"{label} resolved to {actual}, not {expected}")
        report.append(f"{name} {version} -> path {vendored[(name, version)]}")
    require(report, f"{expected_name}: no vendored patch target in the graph")
    pastey = [f"pastey {p['version']} -> {p['source']}" for p in graph if p["name"] == "pastey"]
    require(
        pastey or not any(line.startswith("gemm") for line in report),
        f"{expected_name}: vendored gemm resolved without pastey",
    )
    return report + pastey + ["paste absent"]


def cargo_output(arguments: list[str], cwd: Path) -> str:
    result = subprocess.run(["cargo", *arguments], cwd=cwd, capture_output=True, text=True)
    require(
        result.returncode == 0,
        f"cargo {' '.join(arguments)} failed:\n{result.stderr.strip()}",
    )
    return result.stdout


def verify_sdist_graph(source: Path, expected_name: str) -> None:
    """Resolve the extracted sdist offline and locked; require the patched graph."""
    source = source.resolve()
    manifest = (source / project_metadata(source)["tool"]["maturin"]["manifest-path"]).resolve()
    require(
        manifest.is_relative_to(source) and manifest.is_file(),
        f"{expected_name}: sdist manifest-path escapes the sdist",
    )
    common = ["--offline", "--manifest-path", str(manifest)]
    workspace = Path(
        cargo_output(["locate-project", "--workspace", "--message-format", "plain", *common], source)
        .strip()
    ).resolve()
    require(
        workspace.is_relative_to(source) and workspace.with_name("Cargo.lock").is_file(),
        f"{expected_name}: sdist must carry its workspace Cargo.lock",
    )
    metadata = json.loads(
        cargo_output(
            ["metadata", "--format-version", "1", "--locked", "--all-features", *common], source
        )
    )
    report = check_sdist_graph(metadata, source, expected_name)
    print(
        f"python-packaging: {expected_name} extracted sdist cargo graph (offline, locked, "
        f"all features, {len(metadata['resolve']['nodes'])} packages) is the vendored patch graph:"
    )
    for line in report:
        print(f"python-packaging:   {line}")


def synthetic_graph(source: Path, packages: list[tuple[str, str, str | None]]) -> dict:
    """Minimal `cargo metadata` shape: (name, version, source-or-None) per package."""
    entries = [
        {
            "id": f"{name} {version} {origin}",
            "name": name,
            "version": version,
            "source": origin,
            "manifest_path": str(source / f"vendor/{name}-{version}/Cargo.toml"),
        }
        for name, version, origin in packages
    ]
    return {"packages": entries, "resolve": {"nodes": [{"id": entry["id"]} for entry in entries]}}


def sdist_graph_negative_test() -> None:
    source = Path(tempfile.gettempdir()) / "sema-sdist-graph-self-test"
    registry = "registry+https://github.com/rust-lang/crates.io-index"
    valid = [("gemm", "0.19.0", None), ("pastey", "0.2.3", registry), ("metal", "0.29.0", None)]
    check_sdist_graph(synthetic_graph(source, valid), source, "self-test")
    outside = synthetic_graph(source, valid)
    outside["packages"][0]["manifest_path"] = str(ROOT / "vendor/gemm-0.19.0/Cargo.toml")
    negatives = {
        "paste": synthetic_graph(source, [*valid, ("paste", "1.0.15", registry)]),
        "registry gemm": synthetic_graph(source, [("gemm", "0.19.0", registry), *valid[1:]]),
        "unvendored metal": synthetic_graph(source, [*valid, ("metal", "0.28.0", registry)]),
        "vendor outside sdist": outside,
        "gemm without pastey": synthetic_graph(source, [valid[0]]),
        "vacuous graph": synthetic_graph(source, [("pastey", "0.2.3", registry)]),
    }
    for label, metadata in negatives.items():
        try:
            check_sdist_graph(metadata, source, "self-test")
        except ValidationError:
            continue
        raise ValidationError(f"sdist graph negative control accepted: {label}")
    print("python-packaging: sdist cargo graph negative controls rejected")


def compare_wheels(direct: Path, rebuilt: Path, expected_name: str) -> None:
    validate_wheel_contents(direct, expected_name)
    validate_wheel_contents(rebuilt, expected_name)
    normalized = expected_name.replace("-", "_")
    info = f"{normalized}-0.1.0.dist-info"
    with zipfile.ZipFile(direct) as first, zipfile.ZipFile(rebuilt) as second:
        names = set(first.namelist())
        require(names == set(second.namelist()), f"{expected_name}: rebuilt wheel path drift")
        for name in names:
            if name.endswith(("/RECORD", ".so", ".pyd", "/scripts/sema", ".cyclonedx.json")):
                continue
            require(
                first.read(name) == second.read(name),
                f"{expected_name}: rebuilt file drift: {name}",
            )
        require(
            first.read(f"{info}/METADATA") == second.read(f"{info}/METADATA"),
            f"{expected_name}: rebuilt metadata drift",
        )
        if expected_name in {"sema-lang", "sema-lang-native"}:
            root = "sema-cli" if expected_name == "sema-lang" else "sema-py"
            sbom_name = (
                "sema-cli.cyclonedx.json" if root == "sema-cli" else "sema-py.cyclonedx.json"
            )
            internal = (
                {"sema-cli", "sema-core", "sema-lsp", "sema-math", "sema-runtime"}
                if root == "sema-cli"
                else {"sema-py", "sema-core", "sema-math", "sema-runtime"}
            )
            path = f"{info}/sboms/{sbom_name}"
            require(
                sbom_semantics(first.read(path), root, internal)
                == sbom_semantics(second.read(path), root, internal),
                f"{expected_name}: rebuilt SBOM semantics drift",
            )
    print(f"python-packaging: {expected_name} direct/rebuilt wheel semantics match")


def smoke_native_lifecycle(module, evidence_dir: Path | None = None) -> None:
    observations = {}

    def observe(label, operation):
        value = operation()
        observations[label] = value
        return value

    main_source = '''pub def echo(value: str) -> str !{}:
    return value
pub def typed(value: dict[str, any]) -> dict[str, any] !{}:
    return {"n": value["n"] + 1, "items": value["items"], "ok": true}
pub def identity(value: any) -> any !{}:
    return value
pub def guarded(value: str) -> str !{}:
    require value != "reject"
    return value
'''
    other_source = '''pub def echo(value: str) -> str !{}:
    return "other:" + value
pub def identity(value: any) -> any !{}:
    return {"module": "other", "value": value}
'''

    def rejected(operation, label, fragment=None):
        try:
            operation()
        except RuntimeError as error:
            observations[label] = {"type": type(error).__name__, "message": str(error)}
            if fragment is not None:
                require(fragment in str(error), f"{label}: unexpected error: {error}")
        else:
            raise ValidationError(f"{label}: accepted forbidden operation")

    def journals(root):
        return {path: path.read_bytes() for path in root.glob(".sema/runs/*/journal.jsonl")}

    with tempfile.TemporaryDirectory(prefix="sema-native-host-") as directory:
        root = Path(directory)
        (root / "src").mkdir()
        (root / "sema.toml").write_text('[package]\nname="host_smoke"\n[journal]\nlevel="audit"\n')
        (root / "src/main.sema").write_text(main_source)
        (root / "src/other.sema").write_text(other_source)
        project = module.SemaProject(str(root))
        try:
            require(observe("string", lambda: project.call("echo", "payload")) == "payload", "string export")
            require(observe("string-default", lambda: project.call("echo")) == "", "default string argument")
            require(observe("string-module", lambda: project.call("echo", "payload", "other")) == "other:payload", "module selection")
            require(observe("json", lambda: json.loads(project.call_json("typed", '{"n":4,"items":[1,"x"]}'))) == {"n": 5, "items": [1, "x"], "ok": True}, "typed JSON export")
            require(observe("json-default", lambda: json.loads(project.call_json("identity"))) is None, "default JSON argument")
            require(observe("json-module", lambda: json.loads(project.call_json("identity", '[1,"x"]', "other"))) == {"module": "other", "value": [1, "x"]}, "JSON module selection")
        finally:
            project.close()
        sealed = journals(root)
        project.close()
        rejected(lambda: project.call("echo", "late"), "string use after close", "closed")
        rejected(lambda: project.call_json("identity", "null"), "JSON use after close", "closed")
        require(journals(root) == sealed, "post-close call mutated terminal journal")

        failing = module.SemaProject(str(root))
        try:
            rejected(lambda: failing.call("absent", "payload"), "missing string export", "no function")
            rejected(lambda: failing.call("echo", "payload", "absent"), "missing string module", "no module")
            rejected(lambda: failing.call_json("absent", "null"), "missing JSON export", "no function")
            rejected(lambda: failing.call_json("identity", "null", "absent"), "missing JSON module", "no module")
            rejected(lambda: failing.call("guarded", "reject"), "contract error", "ContractViolation")
        finally:
            failing.close()
        failing.close()

        unused = module.SemaProject(str(root))
        try:
            rejected(lambda: unused.call_json("identity", "{"), "malformed public JSON")
        finally:
            unused.close()
        unused.close()

        with module.SemaProject(str(root)) as scoped:
            require(observe("context", lambda: scoped.call("echo", "scope")) == "scope", "context call")
        rejected(lambda: scoped.call("echo", "late"), "context use after close", "closed")
        propagated = False
        try:
            with module.SemaProject(str(root)) as exceptional:
                raise ValueError("host sentinel")
        except ValueError as error:
            propagated = str(error) == "host sentinel"
            observations["context-exception"] = {"type": type(error).__name__, "message": str(error)}
        require(propagated, "context swallowed host exception")
        rejected(lambda: exceptional.call_json("identity"), "exceptional context did not close", "closed")

        endings = []
        snapshots = journals(root)
        require(len(snapshots) == 5, "expected five distinct host sessions")
        for contents in snapshots.values():
            rows = [json.loads(line) for line in contents.splitlines()]
            terminal = [row for row in rows if row.get("kind") == "run.end"]
            require(len(terminal) == 1 and rows[-1].get("kind") == "run.end", "missing unique terminal event")
            endings.append(terminal[0]["outcome"])
        require(sorted(endings) == ["error", "ok", "ok", "session.unused", "session.unused"], "terminal outcome mismatch")
        for session in (project, failing, unused, scoped, exceptional):
            session.close()
        require(journals(root) == snapshots, "idempotent close mutated terminal journals")
        if evidence_dir is not None:
            evidence_dir.mkdir(parents=True, exist_ok=False)
            import shutil
            shutil.copytree(root, evidence_dir / "project")
            observations["terminal-outcomes"] = sorted(endings)
            observations["closed-journal-sha256"] = {
                str(path.relative_to(root)): hashlib.sha256(data).hexdigest()
                for path, data in snapshots.items()
            }
            (evidence_dir / "observations.json").write_text(json.dumps(observations, sort_keys=True) + "\n")


def smoke_package(expected_name: str) -> None:
    if expected_name == "sema-lang-sdk":
        module = importlib.import_module("sema_lang_sdk")
        require(
            module.__all__ == ["vision", "ocr", "stt", "tts"],
            "sema-lang-sdk: import surface drift",
        )
    elif expected_name == "sema-lang-native":
        module = importlib.import_module("sema_lang_native")
        require(callable(module.SemaProject), "sema-lang-native: SemaProject is not callable")
        smoke_native_lifecycle(module)
        try:
            module.SemaProject("/sema-package-smoke/missing-project")
        except RuntimeError:
            pass
        else:
            raise ValidationError("sema-lang-native: missing project did not fail safely")
    else:
        raise ValidationError(f"unsupported smoke package: {expected_name}")
    for legacy in ("sema", "sema_sdk"):
        require(
            importlib.util.find_spec(legacy) is None, f"legacy import surface present: {legacy}"
        )
    print(f"python-packaging: {expected_name} clean import smoke valid")


def optimized_negative_test() -> None:
    source = ROOT / "packaging/pypi"
    with tempfile.TemporaryDirectory() as directory:
        project = Path(directory)
        pyproject = (source / "pyproject.toml").read_text(encoding="utf-8")
        project.joinpath("pyproject.toml").write_text(
            pyproject.replace('license = "LicenseRef-Proprietary"', 'license = "MIT"'),
            encoding="utf-8",
        )
        project.joinpath("uv.lock").write_bytes(source.joinpath("uv.lock").read_bytes())
        try:
            validate_source(project, "sema-lang")
        except ValidationError:
            print("python-packaging: optimized negative validation rejected drift")
            return
    raise ValidationError("optimized negative validation accepted license drift")


def main() -> None:
    require(sys.version_info[:3] == (3, 12, 12), f"unexpected interpreter: {sys.version}")
    if sys.argv[1:] == ["--self-test-optimized"]:
        optimized_negative_test()
        return
    if sys.argv[1:] == ["--self-test-archive"]:
        archive_negative_test()
        return
    if sys.argv[1:] == ["--self-test-sdist-graph"]:
        sdist_graph_negative_test()
        return
    if len(sys.argv) == 3 and sys.argv[1] == "--smoke":
        smoke_package(sys.argv[2])
        return
    if len(sys.argv) == 5 and sys.argv[1] == "--extract-sdist":
        extract_sdist(Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4])
        return
    if len(sys.argv) == 5 and sys.argv[1] == "--compare-wheels":
        compare_wheels(Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4])
        return
    if len(sys.argv) == 4 and sys.argv[1] == "--stage-sdist-source":
        print(stage_sdist_source(sys.argv[2], Path(sys.argv[3])))
        return
    if len(sys.argv) == 4 and sys.argv[1] == "--verify-sdist-graph":
        verify_sdist_graph(Path(sys.argv[2]), sys.argv[3])
        return
    require(
        len(sys.argv) in (1, 3),
        "usage: validate_packages.py [--artifacts WORK|--smoke NAME|--self-test-optimized]",
    )
    for project, (name, _) in PROJECTS.items():
        validate_source(project, name)
    if len(sys.argv) == 3:
        require(sys.argv[1] == "--artifacts", f"unexpected arguments: {sys.argv[1:]}")
        work = Path(sys.argv[2])
        for project, (name, wheel_tag) in PROJECTS.items():
            validate_artifacts(project, name, wheel_tag, work)
        print("python-packaging: 3 locks and 6 clean artifacts valid")
    else:
        print("python-packaging: source metadata valid")


if __name__ == "__main__":
    main()
