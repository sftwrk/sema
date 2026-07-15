#!/usr/bin/env python3
"""Install the immutable, byte-verified Sema model bundle."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import secrets
import stat
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path, PurePosixPath
from typing import BinaryIO

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_MANIFEST = ROOT / "packaging/models/manifest-v1.json"
SCHEMA = "sema-model-bundle-v1"
MAX_MANIFEST_BYTES = 256 * 1024
MAX_ARTIFACTS = 64
MAX_ARTIFACT_BYTES = 16 * 1024**3
MAX_BUNDLE_BYTES = 32 * 1024**3
CHUNK_BYTES = 1024 * 1024
TIMEOUT_SECONDS = 180
MAX_DOWNLOAD_SECONDS = 60 * 60
REDIRECT_LIMIT = 5
CONFIG_KEYS = frozenset({"generate", "tokenizer"})
CAPABILITIES = frozenset({"embed", "generate", "ocr", "stt", "tts", "vision", "vqa"})
LICENSES = frozenset({"Apache-2.0", "BSD-3-Clause", "MIT"})
SERIALIZATIONS = {"gguf": ".gguf", "json": ".json", "safetensors": ".safetensors"}
MANIFEST_KEYS = frozenset({"schema", "bundle", "version", "release_complete", "gaps", "artifacts"})
ARTIFACT_KEYS = frozenset(
    {
        "id",
        "capability",
        "config_key",
        "backend",
        "serialization",
        "repository",
        "revision",
        "filename",
        "target",
        "source",
        "size",
        "sha256",
        "license",
        "license_source",
        "provenance",
    }
)


class ModelBundleError(ValueError):
    """A typed model-manifest or installation failure."""


class HttpsRedirectHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, fp, code, message, headers, new_url):
        parsed = urllib.parse.urlsplit(new_url)
        if parsed.scheme != "https":
            raise ModelBundleError(f"redirect is not HTTPS: {new_url}")
        if (
            parsed.username
            or parsed.password
            or checked_port(parsed, "redirect") not in (None, 443)
        ):
            raise ModelBundleError(
                f"redirect must use credential-free HTTPS on port 443: {new_url}"
            )
        if not allowed_download_host(parsed.hostname):
            raise ModelBundleError(f"redirect host is not an approved Hugging Face host: {new_url}")
        count = getattr(request, "redirect_count", 0) + 1
        if count > REDIRECT_LIMIT:
            raise ModelBundleError(f"redirect count exceeds {REDIRECT_LIMIT}")
        redirected = super().redirect_request(request, fp, code, message, headers, new_url)
        if redirected is not None:
            redirected.redirect_count = count
            if download_origin(request.full_url) != download_origin(new_url):
                redirected.remove_header("Authorization")
        return redirected


_OPENER = urllib.request.build_opener(HttpsRedirectHandler())


def _open(request: urllib.request.Request):
    return _OPENER.open(request, timeout=TIMEOUT_SECONDS)


def fail_duplicates(pairs: list[tuple[str, object]]) -> dict[str, object]:
    result = {}
    for key, value in pairs:
        if key in result:
            raise ModelBundleError(f"duplicate JSON key: {key}")
        result[key] = value
    return result


def exact_keys(value: dict, expected: frozenset[str], label: str) -> None:
    actual = frozenset(value)
    if actual != expected:
        raise ModelBundleError(
            f"{label} keys differ: missing={sorted(expected - actual)}, "
            f"unknown={sorted(actual - expected)}"
        )


def safe_component(value: object, label: str) -> str:
    if not isinstance(value, str) or not value or len(value) > 128:
        raise ModelBundleError(f"{label} must be a non-empty string of at most 128 bytes")
    if value in (".", ".."):
        raise ModelBundleError(f"{label} must not be a dot path component")
    if not value.isascii() or any(not (char.isalnum() or char in "._-") for char in value):
        raise ModelBundleError(f"{label} contains unsafe characters: {value!r}")
    return value


def safe_repo(value: object) -> str:
    if not isinstance(value, str) or len(value.split("/")) != 2:
        raise ModelBundleError("repository must be exactly owner/name")
    for component in value.split("/"):
        safe_component(component, "repository component")
    return value


def safe_source(value: object, repository: str, revision: str, filename: str) -> str:
    expected = f"https://huggingface.co/{repository}/resolve/{revision}/{filename}"
    if value != expected:
        raise ModelBundleError(f"source must be the immutable Hugging Face URL: {expected}")
    return expected


def allowed_download_host(hostname: str | None) -> bool:
    if hostname is None:
        return False
    host = hostname.lower().rstrip(".")
    return host == "huggingface.co" or host.endswith((".huggingface.co", ".hf.co"))


def checked_port(parsed: urllib.parse.SplitResult, label: str) -> int | None:
    try:
        return parsed.port
    except ValueError as error:
        raise ModelBundleError(f"{label} has an invalid port") from error


def download_origin(value: str) -> tuple[str, str | None, int]:
    parsed = urllib.parse.urlsplit(value)
    return parsed.scheme.lower(), parsed.hostname, checked_port(parsed, "URL") or 443


def safe_https(value: object, label: str) -> str:
    if not isinstance(value, str):
        raise ModelBundleError(f"{label} must be a string")
    parsed = urllib.parse.urlsplit(value)
    if parsed.scheme != "https" or not parsed.hostname or parsed.username or parsed.password:
        raise ModelBundleError(f"{label} must be an HTTPS URL without credentials")
    if parsed.query or parsed.fragment:
        raise ModelBundleError(f"{label} must not contain a query or fragment")
    return value


def open_regular(path: Path, label: str) -> tuple[BinaryIO, os.stat_result]:
    flags = os.O_RDONLY | getattr(os, "O_CLOEXEC", 0) | getattr(os, "O_NOFOLLOW", 0)
    try:
        descriptor = os.open(path, flags)
    except FileNotFoundError:
        raise
    except OSError as error:
        raise ModelBundleError(
            f"cannot open {label} as a regular non-symlink file: {path}"
        ) from error
    try:
        opened = os.fstat(descriptor)
        named = os.stat(path, follow_symlinks=False)
        if not stat.S_ISREG(opened.st_mode) or not stat.S_ISREG(named.st_mode):
            raise ModelBundleError(f"{label} must be a regular non-symlink file: {path}")
        if (opened.st_dev, opened.st_ino) != (named.st_dev, named.st_ino):
            raise ModelBundleError(f"{label} changed while it was opened: {path}")
        return os.fdopen(descriptor, "rb"), opened
    except (ModelBundleError, OSError):
        os.close(descriptor)
        raise


def load_manifest(path: Path) -> dict:
    try:
        stream, metadata = open_regular(path, "manifest")
    except FileNotFoundError as error:
        raise ModelBundleError(f"manifest does not exist: {path}") from error
    try:
        with stream:
            payload = stream.read(MAX_MANIFEST_BYTES + 1)
        if metadata.st_size > MAX_MANIFEST_BYTES or len(payload) > MAX_MANIFEST_BYTES:
            raise ModelBundleError(f"manifest exceeds {MAX_MANIFEST_BYTES} bytes")
        manifest = json.loads(payload, object_pairs_hook=fail_duplicates)
    except (json.JSONDecodeError, UnicodeDecodeError) as error:
        raise ModelBundleError(f"invalid manifest JSON: {error}") from error
    validate_manifest(manifest)
    return manifest


def canonical_manifest(manifest: dict) -> bytes:
    return (json.dumps(manifest, sort_keys=True, separators=(",", ":")) + "\n").encode()


def generation_name(manifest: dict) -> str:
    digest = hashlib.sha256(canonical_manifest(manifest)).hexdigest()
    return f"{manifest['bundle']}-v{manifest['version']}-{digest}"


def validate_manifest(manifest: object) -> None:
    if not isinstance(manifest, dict):
        raise ModelBundleError("manifest root must be an object")
    exact_keys(manifest, MANIFEST_KEYS, "manifest")
    if manifest["schema"] != SCHEMA:
        raise ModelBundleError(f"unsupported schema: {manifest['schema']!r}")
    safe_component(manifest["bundle"], "bundle")
    if (
        type(manifest["version"]) is not int
        or manifest["version"] < 1
        or manifest["version"] > 2**64 - 1
    ):
        raise ModelBundleError("version must be a positive unsigned 64-bit integer")
    if type(manifest["release_complete"]) is not bool:
        raise ModelBundleError("release_complete must be boolean")
    if manifest["release_complete"]:
        raise ModelBundleError("schema v1 cannot declare a release-complete model bundle")
    gaps = manifest["gaps"]
    if not isinstance(gaps, list) or any(gap not in CAPABILITIES for gap in gaps):
        raise ModelBundleError("gaps must contain only known capabilities")
    if gaps != sorted(set(gaps)):
        raise ModelBundleError("gaps must be unique and sorted")
    if not gaps:
        raise ModelBundleError("schema v1 requires at least one explicit release gap")
    artifacts = manifest["artifacts"]
    if not isinstance(artifacts, list) or not 1 <= len(artifacts) <= MAX_ARTIFACTS:
        raise ModelBundleError(f"artifacts must contain 1..{MAX_ARTIFACTS} entries")
    ids, targets, config_keys, covered, total = set(), set(), set(), set(), 0
    for index, artifact in enumerate(artifacts):
        if not isinstance(artifact, dict):
            raise ModelBundleError(f"artifact {index} must be an object")
        exact_keys(artifact, ARTIFACT_KEYS, f"artifact {index}")
        artifact_id = safe_component(artifact["id"], f"artifact {index} id")
        capability = artifact["capability"]
        if capability not in CAPABILITIES:
            raise ModelBundleError(f"artifact {artifact_id} has unknown capability")
        covered.add(capability)
        config_key = artifact["config_key"]
        if config_key is not None and config_key not in CONFIG_KEYS:
            raise ModelBundleError(f"artifact {artifact_id} has unknown config_key")
        if config_key is not None and capability != "generate":
            raise ModelBundleError(
                f"artifact {artifact_id} config_key requires generate capability"
            )
        safe_component(artifact["backend"], f"artifact {artifact_id} backend")
        serialization = artifact["serialization"]
        if serialization not in SERIALIZATIONS:
            raise ModelBundleError(f"artifact {artifact_id} has unsupported serialization")
        repository = safe_repo(artifact["repository"])
        revision = artifact["revision"]
        if (
            not isinstance(revision, str)
            or len(revision) != 40
            or any(char not in "0123456789abcdef" for char in revision)
        ):
            raise ModelBundleError(f"artifact {artifact_id} revision must be 40 lowercase hex")
        filename = artifact["filename"]
        if not isinstance(filename, str):
            raise ModelBundleError(f"artifact {artifact_id} filename must be a string")
        parts = PurePosixPath(filename).parts
        if (
            not parts
            or str(PurePosixPath(filename)) != filename
            or any(part in ("", ".", "..") for part in parts)
        ):
            raise ModelBundleError(f"artifact {artifact_id} filename is unsafe")
        for part in parts:
            safe_component(part, f"artifact {artifact_id} filename component")
        target = safe_component(artifact["target"], f"artifact {artifact_id} target")
        if not filename.endswith(SERIALIZATIONS[serialization]) or not target.endswith(
            SERIALIZATIONS[serialization]
        ):
            raise ModelBundleError(f"artifact {artifact_id} filename/target/serialization mismatch")
        safe_source(artifact["source"], repository, revision, filename)
        provenance = safe_https(artifact["provenance"], f"artifact {artifact_id} provenance")
        expected_provenance = f"https://huggingface.co/{repository}/blob/{revision}/{filename}"
        if provenance != expected_provenance:
            raise ModelBundleError(
                f"artifact {artifact_id} provenance must be {expected_provenance}"
            )
        size = artifact["size"]
        max_size = 64 * 1024**2 if serialization == "json" else MAX_ARTIFACT_BYTES
        if type(size) is not int or not 1 <= size <= max_size:
            raise ModelBundleError(f"artifact {artifact_id} size is outside the allowed range")
        digest = artifact["sha256"]
        if (
            not isinstance(digest, str)
            or len(digest) != 64
            or any(char not in "0123456789abcdef" for char in digest)
        ):
            raise ModelBundleError(f"artifact {artifact_id} sha256 must be 64 lowercase hex")
        license_id = artifact["license"]
        if license_id not in LICENSES:
            raise ModelBundleError(f"artifact {artifact_id} license is not reviewed")
        license_source = safe_https(
            artifact["license_source"], f"artifact {artifact_id} license_source"
        )
        expected_license_source = f"https://huggingface.co/{repository}/blob/{revision}/README.md"
        if license_source != expected_license_source:
            raise ModelBundleError(
                f"artifact {artifact_id} license_source must be {expected_license_source}"
            )
        folded_target = target.casefold()
        if artifact_id in ids or folded_target in targets or config_key in config_keys:
            raise ModelBundleError(
                f"artifact {artifact_id} duplicates an id, target, or config key"
            )
        ids.add(artifact_id)
        targets.add(folded_target)
        if config_key is not None:
            config_keys.add(config_key)
        total += size
    if total > MAX_BUNDLE_BYTES:
        raise ModelBundleError(f"bundle size {total} exceeds {MAX_BUNDLE_BYTES}")
    if len(artifacts) != 2 or covered != {"generate"} or config_keys != CONFIG_KEYS:
        raise ModelBundleError(
            "schema v1 requires exactly GGUF generate and JSON tokenizer artifacts"
        )
    for artifact in artifacts:
        expected = "gguf" if artifact["config_key"] == "generate" else "json"
        if artifact["backend"] != "candle-quantized-llama" or artifact["serialization"] != expected:
            raise ModelBundleError(
                "schema v1 generation artifacts require candle-quantized-llama and role-matched serialization"
            )
    expected_gaps = sorted(CAPABILITIES - covered)
    if gaps != expected_gaps:
        raise ModelBundleError(f"gaps must equal missing capabilities: {expected_gaps}")


def open_directory_at(parent: int, name: str, label: str, create: bool = False) -> int:
    if create:
        try:
            os.mkdir(name, 0o755, dir_fd=parent)
        except FileExistsError:
            pass
    flags = os.O_RDONLY | os.O_CLOEXEC | os.O_DIRECTORY | os.O_NOFOLLOW
    try:
        descriptor = os.open(name, flags, dir_fd=parent)
    except FileNotFoundError:
        raise
    except OSError as error:
        raise ModelBundleError(f"{label} must be a non-symlink directory") from error
    try:
        revalidate_directory_at(parent, name, descriptor, label)
        return descriptor
    except (ModelBundleError, OSError):
        os.close(descriptor)
        raise


def revalidate_directory_at(parent: int, name: str, descriptor: int, label: str) -> None:
    try:
        opened = os.fstat(descriptor)
        named = os.stat(name, dir_fd=parent, follow_symlinks=False)
    except OSError as error:
        raise ModelBundleError(f"{label} changed while it was open") from error
    if not stat.S_ISDIR(opened.st_mode) or not stat.S_ISDIR(named.st_mode):
        raise ModelBundleError(f"{label} must be a non-symlink directory")
    if (opened.st_dev, opened.st_ino) != (named.st_dev, named.st_ino):
        raise ModelBundleError(f"{label} changed while it was open")


def open_regular_at(parent: int, name: str, label: str) -> tuple[BinaryIO, os.stat_result]:
    try:
        descriptor = os.open(name, os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW, dir_fd=parent)
    except FileNotFoundError:
        raise
    except OSError as error:
        raise ModelBundleError(f"{label} must be a regular non-symlink file") from error
    try:
        opened = os.fstat(descriptor)
        named = os.stat(name, dir_fd=parent, follow_symlinks=False)
        if not stat.S_ISREG(opened.st_mode) or not stat.S_ISREG(named.st_mode):
            raise ModelBundleError(f"{label} must be a regular non-symlink file")
        if (opened.st_dev, opened.st_ino) != (named.st_dev, named.st_ino):
            raise ModelBundleError(f"{label} changed while it was opened")
        return os.fdopen(descriptor, "rb"), opened
    except (ModelBundleError, OSError):
        os.close(descriptor)
        raise


def remove_tree_at(parent: int, name: str) -> None:
    try:
        metadata = os.stat(name, dir_fd=parent, follow_symlinks=False)
    except FileNotFoundError:
        return
    if not stat.S_ISDIR(metadata.st_mode):
        os.unlink(name, dir_fd=parent)
        return
    directory = open_directory_at(parent, name, "cleanup directory")
    try:
        for child in os.listdir(directory):
            remove_tree_at(directory, child)
    finally:
        os.close(directory)
    os.rmdir(name, dir_fd=parent)


def unique_directory_at(parent: int, prefix: str, mode: int = 0o700) -> tuple[str, int]:
    for _ in range(32):
        name = f"{prefix}{secrets.token_hex(12)}"
        try:
            os.mkdir(name, mode, dir_fd=parent)
        except FileExistsError:
            continue
        return name, open_directory_at(parent, name, "private staging directory")
    raise ModelBundleError("could not allocate a unique private staging directory")


def verify_file_at(parent: int, name: str, artifact: dict) -> bool:
    try:
        stream, metadata = open_regular_at(parent, name, "artifact target")
    except FileNotFoundError:
        return False
    with stream:
        if metadata.st_size != artifact["size"]:
            return False
        digest = hashlib.sha256()
        total = 0
        while chunk := stream.read(CHUNK_BYTES):
            total += len(chunk)
            if total > artifact["size"]:
                return False
            digest.update(chunk)
    return total == artifact["size"] and digest.hexdigest() == artifact["sha256"]


def verify_generation_at(parent: int, generation: str, manifest: dict) -> bool:
    try:
        directory = open_directory_at(parent, generation, "model generation")
    except FileNotFoundError:
        return False
    try:
        try:
            stream, metadata = open_regular_at(directory, "manifest.json", "generation manifest")
        except FileNotFoundError:
            return False
        with stream:
            payload = stream.read(MAX_MANIFEST_BYTES + 1)
        if metadata.st_size > MAX_MANIFEST_BYTES or payload != canonical_manifest(manifest):
            return False
        return all(
            verify_file_at(directory, artifact["target"], artifact)
            for artifact in manifest["artifacts"]
        )
    finally:
        os.close(directory)


def download_artifact_at(parent: int, artifact: dict) -> None:
    temporary = f".{artifact['target']}.part.{secrets.token_hex(12)}"
    descriptor = os.open(
        temporary,
        os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC | os.O_NOFOLLOW,
        0o600,
        dir_fd=parent,
    )
    published = False
    try:
        request = urllib.request.Request(
            artifact["source"], headers={"User-Agent": "sema-models/1"}
        )
        with os.fdopen(descriptor, "wb") as output, _open(request) as response:
            descriptor = -1
            final_url = response.geturl()
            final = urllib.parse.urlsplit(final_url)
            if (
                final.scheme != "https"
                or final.username
                or final.password
                or checked_port(final, "final response URL") not in (None, 443)
                or not allowed_download_host(final.hostname)
            ):
                raise ModelBundleError(f"final response URL is not approved HTTPS: {final_url}")
            stream_artifact(response, output, artifact)
            output.flush()
            os.fsync(output.fileno())
        os.rename(temporary, artifact["target"], src_dir_fd=parent, dst_dir_fd=parent)
        published = True
        os.fsync(parent)
        if not verify_file_at(parent, artifact["target"], artifact):
            raise ModelBundleError(f"published artifact failed verification: {artifact['target']}")
    finally:
        if descriptor >= 0:
            os.close(descriptor)
        if not published:
            try:
                os.unlink(temporary, dir_fd=parent)
            except FileNotFoundError:
                pass


def import_artifact_at(source: int, parent: int, artifact: dict) -> None:
    stream, metadata = open_regular_at(
        source, artifact["target"], f"offline source artifact {artifact['id']}"
    )
    temporary = f".{artifact['target']}.part.{secrets.token_hex(12)}"
    try:
        descriptor = os.open(
            temporary,
            os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC | os.O_NOFOLLOW,
            0o600,
            dir_fd=parent,
        )
    except OSError:
        stream.close()
        raise
    published = False
    try:
        with stream, os.fdopen(descriptor, "wb") as output:
            descriptor = -1
            if metadata.st_size != artifact["size"]:
                raise ModelBundleError(
                    f"offline source artifact {artifact['id']} has size "
                    f"{metadata.st_size}, expected {artifact['size']}"
                )
            digest, received = hashlib.sha256(), 0
            while chunk := stream.read(CHUNK_BYTES):
                received += len(chunk)
                if received > artifact["size"]:
                    raise ModelBundleError(
                        f"offline source artifact {artifact['id']} exceeds its byte bound"
                    )
                digest.update(chunk)
                output.write(chunk)
            if received != artifact["size"] or digest.hexdigest() != artifact["sha256"]:
                raise ModelBundleError(
                    f"offline source artifact {artifact['id']} failed size/SHA-256 verification"
                )
            output.flush()
            os.fsync(output.fileno())
        os.rename(temporary, artifact["target"], src_dir_fd=parent, dst_dir_fd=parent)
        published = True
        os.fsync(parent)
        if not verify_file_at(parent, artifact["target"], artifact):
            raise ModelBundleError(f"imported artifact failed verification: {artifact['target']}")
    finally:
        if descriptor >= 0:
            os.close(descriptor)
        if not published:
            try:
                os.unlink(temporary, dir_fd=parent)
            except FileNotFoundError:
                pass


def write_generation_manifest_at(parent: int, manifest: dict) -> None:
    descriptor = os.open(
        "manifest.json",
        os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC | os.O_NOFOLLOW,
        0o600,
        dir_fd=parent,
    )
    try:
        write_all(descriptor, canonical_manifest(manifest))
        os.fsync(descriptor)
    finally:
        os.close(descriptor)


def stage_generation_at(parent: int, manifest: dict, source: int | None = None) -> str:
    name, directory = unique_directory_at(parent, f".{generation_name(manifest)}.stage.")
    complete = False
    try:
        for artifact in manifest["artifacts"]:
            if source is None:
                print(f"fetching {artifact['id']} ({artifact['size']} bytes)")
                download_artifact_at(directory, artifact)
            else:
                print(f"importing {artifact['id']} ({artifact['size']} bytes)")
                import_artifact_at(source, directory, artifact)
        write_generation_manifest_at(directory, manifest)
        os.fsync(directory)
        complete = verify_file_at(
            directory,
            "manifest.json",
            {
                "size": len(canonical_manifest(manifest)),
                "sha256": hashlib.sha256(canonical_manifest(manifest)).hexdigest(),
            },
        ) and all(
            verify_file_at(directory, artifact["target"], artifact)
            for artifact in manifest["artifacts"]
        )
        if not complete:
            raise ModelBundleError("staged generation failed final verification")
        return name
    finally:
        os.close(directory)
        if not complete:
            remove_tree_at(parent, name)


def publish_generation_at(parent: int, stage: str, generation: str) -> None:
    quarantine = None
    quarantine_fd = None
    published = False
    try:
        try:
            os.stat(generation, dir_fd=parent, follow_symlinks=False)
        except FileNotFoundError:
            pass
        else:
            quarantine, quarantine_fd = unique_directory_at(parent, ".quarantine.")
            os.rename(generation, generation, src_dir_fd=parent, dst_dir_fd=quarantine_fd)
        os.rename(stage, generation, src_dir_fd=parent, dst_dir_fd=parent)
        published = True
        os.fsync(parent)
    except OSError as error:
        if published:
            remove_tree_at(parent, generation)
        if quarantine_fd is not None:
            os.rename(generation, generation, src_dir_fd=quarantine_fd, dst_dir_fd=parent)
            os.fsync(parent)
        raise ModelBundleError(f"publish generation failed: {error}") from error
    finally:
        if quarantine_fd is not None:
            os.close(quarantine_fd)
        if quarantine is not None:
            remove_tree_at(parent, quarantine)


def write_config_at(root: int, generation: str) -> bool:
    try:
        os.stat("sema.toml", dir_fd=root, follow_symlinks=False)
    except FileNotFoundError:
        pass
    else:
        return False
    temporary = f".sema.toml.{secrets.token_hex(12)}"
    descriptor = os.open(
        temporary,
        os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC | os.O_NOFOLLOW,
        0o600,
        dir_fd=root,
    )
    temporary_exists = True
    try:
        payload = (
            "# Generated from packaging/models/manifest-v1.json.\n"
            "[models]\n"
            f'bundle = "models/bundles/{generation}/manifest.json"\n'
        ).encode()
        write_all(descriptor, payload)
        os.fsync(descriptor)
        try:
            os.link(
                temporary,
                "sema.toml",
                src_dir_fd=root,
                dst_dir_fd=root,
                follow_symlinks=False,
            )
        except FileExistsError:
            return False
        os.unlink(temporary, dir_fd=root)
        temporary_exists = False
        try:
            os.fsync(root)
        except OSError:
            staged = os.fstat(descriptor)
            published = os.stat("sema.toml", dir_fd=root, follow_symlinks=False)
            if (staged.st_dev, staged.st_ino) == (published.st_dev, published.st_ino):
                os.unlink("sema.toml", dir_fd=root)
                os.fsync(root)
            raise
        return True
    finally:
        os.close(descriptor)
        if temporary_exists:
            try:
                os.unlink(temporary, dir_fd=root)
            except FileNotFoundError:
                pass
            os.fsync(root)


def install_at(
    root: Path,
    root_identity: os.stat_result,
    manifest: dict,
    offline: bool,
    configure: bool,
    source: int | None = None,
) -> list[Path]:
    flags = os.O_RDONLY | os.O_CLOEXEC | os.O_DIRECTORY | os.O_NOFOLLOW
    try:
        root_descriptor = os.open(root, flags)
    except OSError as error:
        raise ModelBundleError("project root changed before it could be opened") from error
    descriptors = [root_descriptor]
    try:
        opened = os.fstat(root_descriptor)
        named = os.stat(root, follow_symlinks=False)
        expected = (root_identity.st_dev, root_identity.st_ino)
        if (
            not stat.S_ISDIR(opened.st_mode)
            or (opened.st_dev, opened.st_ino) != expected
            or (named.st_dev, named.st_ino) != expected
        ):
            raise ModelBundleError("project root changed while it was opened")
        models = open_directory_at(root_descriptor, "models", "models directory", create=True)
        descriptors.append(models)
        bundles = open_directory_at(models, "bundles", "model bundles directory", create=True)
        descriptors.append(bundles)
        generation = generation_name(manifest)
        if verify_generation_at(bundles, generation, manifest):
            print(f"verified model generation: {root / 'models/bundles' / generation}")
        elif offline and source is None:
            raise ModelBundleError(
                f"offline model generation is missing or corrupt: {root / 'models/bundles' / generation}"
            )
        else:
            stage = stage_generation_at(bundles, manifest, source)
            publish_generation_at(bundles, stage, generation)
            if not verify_generation_at(bundles, generation, manifest):
                raise ModelBundleError("published generation failed descriptor verification")
        if configure:
            action = write_config_at(root_descriptor, generation)
            print("wrote sema.toml" if action else "preserved sema.toml")
        revalidate_directory_at(root_descriptor, "models", models, "models directory")
        revalidate_directory_at(models, "bundles", bundles, "model bundles directory")
        named_root = os.stat(root, follow_symlinks=False)
        if (opened.st_dev, opened.st_ino) != (named_root.st_dev, named_root.st_ino):
            raise ModelBundleError("project root changed while installation was active")
        if not manifest["release_complete"]:
            print(f"partial bundle; release gaps: {', '.join(manifest['gaps'])}", file=sys.stderr)
        destination = root / "models/bundles" / generation
        return [destination / artifact["target"] for artifact in manifest["artifacts"]]
    finally:
        for descriptor in reversed(descriptors):
            os.close(descriptor)


def stream_artifact(response: BinaryIO, output: BinaryIO, artifact: dict) -> None:
    length = response.headers.get("Content-Length")
    if length is not None:
        try:
            declared = int(length)
        except ValueError as error:
            raise ModelBundleError("response Content-Length is not an integer") from error
        if declared != artifact["size"]:
            raise ModelBundleError(
                f"response size {declared} differs from manifest size {artifact['size']}"
            )
    digest, received, started = hashlib.sha256(), 0, time.monotonic()
    while chunk := response.read(min(CHUNK_BYTES, artifact["size"] + 1 - received)):
        if time.monotonic() - started > MAX_DOWNLOAD_SECONDS:
            raise ModelBundleError(
                f"artifact {artifact['id']} exceeded {MAX_DOWNLOAD_SECONDS} seconds"
            )
        received += len(chunk)
        if received > artifact["size"]:
            raise ModelBundleError(f"artifact {artifact['id']} exceeds its byte bound")
        digest.update(chunk)
        output.write(chunk)
    if received != artifact["size"]:
        raise ModelBundleError(
            f"artifact {artifact['id']} is truncated: {received} != {artifact['size']}"
        )
    if digest.hexdigest() != artifact["sha256"]:
        raise ModelBundleError(f"artifact {artifact['id']} SHA-256 mismatch")


def write_all(descriptor: int, payload: bytes) -> None:
    remaining = memoryview(payload)
    while remaining:
        written = os.write(descriptor, remaining)
        if written <= 0:
            raise OSError("write made no progress")
        remaining = remaining[written:]


def open_external_directory(path: Path, label: str) -> tuple[Path, int, os.stat_result]:
    path = Path(os.path.abspath(path))
    try:
        identity = path.lstat()
    except OSError as error:
        raise ModelBundleError(f"{label} is unavailable: {path}") from error
    if stat.S_ISLNK(identity.st_mode) or not stat.S_ISDIR(identity.st_mode):
        raise ModelBundleError(f"{label} must be a non-symlink directory: {path}")
    flags = os.O_RDONLY | os.O_CLOEXEC | os.O_DIRECTORY | os.O_NOFOLLOW
    try:
        descriptor = os.open(path, flags)
    except OSError as error:
        raise ModelBundleError(f"{label} changed before it could be opened") from error
    try:
        opened = os.fstat(descriptor)
        named = os.stat(path, follow_symlinks=False)
        expected = (identity.st_dev, identity.st_ino)
        if (
            not stat.S_ISDIR(opened.st_mode)
            or (opened.st_dev, opened.st_ino) != expected
            or (named.st_dev, named.st_ino) != expected
        ):
            raise ModelBundleError(f"{label} changed while it was opened")
        return path, descriptor, opened
    except (ModelBundleError, OSError):
        os.close(descriptor)
        raise


def revalidate_external_directory(
    path: Path, descriptor: int, identity: os.stat_result, label: str
) -> None:
    opened = os.fstat(descriptor)
    named = os.stat(path, follow_symlinks=False)
    expected = (identity.st_dev, identity.st_ino)
    if (
        not stat.S_ISDIR(opened.st_mode)
        or (opened.st_dev, opened.st_ino) != expected
        or (named.st_dev, named.st_ino) != expected
    ):
        raise ModelBundleError(f"{label} changed while installation was active")


def install(
    root: Path,
    manifest: dict,
    offline: bool,
    configure: bool,
    source: Path | None = None,
) -> list[Path]:
    validate_manifest(manifest)
    if os.name == "nt":
        raise ModelBundleError(
            "Windows model installation is unqualified until handle, reparse-point, and durability gates pass"
        )
    if source is not None and not offline:
        raise ModelBundleError("offline source requires --offline")
    root, root_descriptor, root_identity = open_external_directory(root, "project root")
    os.close(root_descriptor)
    if source is None:
        return install_at(root, root_identity, manifest, offline, configure)
    source, source_descriptor, source_identity = open_external_directory(
        source, "offline source directory"
    )
    try:
        installed = install_at(root, root_identity, manifest, offline, configure, source_descriptor)
        revalidate_external_directory(
            source, source_descriptor, source_identity, "offline source directory"
        )
        return installed
    finally:
        os.close(source_descriptor)


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", type=Path, default=DEFAULT_MANIFEST)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--source-dir", type=Path)
    parser.add_argument("--write-config", action="store_true")
    parser.add_argument("--validate-only", action="store_true")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    try:
        manifest = load_manifest(args.manifest)
        if not args.validate_only:
            install(
                args.root,
                manifest,
                args.offline,
                args.write_config,
                args.source_dir,
            )
    except (ModelBundleError, OSError) as error:
        print(f"model bundle error: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
