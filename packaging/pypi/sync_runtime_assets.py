#!/usr/bin/env python3
"""Synchronize the bounded assets embedded by the Rust runtime."""

import argparse
from pathlib import Path
import shutil


ROOT = Path(__file__).resolve().parents[2]
DESTINATION = ROOT / "crates/sema-runtime/assets"
# Assets whose canonical copy lives at the repository root; `--sync` mirrors them
# into the crate so Cargo and Maturin source distributions stay self-contained.
MIRRORED_SIZE_LIMITS_BYTES = {
    "debug-ui/index.html": 16 * 1024,
    "debug-ui/styles.css": 32 * 1024,
    "debug-ui/dist/app.js": 128 * 1024,
}
# The Sema stdlib is authored directly in the crate: `sema-runtime/src/stdlib.rs`
# embeds it with `include_str!`, so the crate copy is the only build input and a
# root-level copy could only ever drift. It did — the former `stdlib/sema/` tree
# never gained the crypto/files/json/toml modules and left this gate red. These
# files are therefore budgeted here but never mirrored.
EMBEDDED_DIR = "stdlib/sema"
EMBEDDED_SIZE_LIMIT_BYTES = 16 * 1024
TOTAL_LIMIT_BYTES = 224 * 1024


def embedded_assets() -> tuple[str, ...]:
    """Crate-authored stdlib modules, discovered so a new module needs no edit here."""
    modules = (DESTINATION / EMBEDDED_DIR).glob("*.sema")
    return tuple(sorted(f"{EMBEDDED_DIR}/{path.name}" for path in modules))


def size_limits() -> dict[str, int]:
    limits = {path: EMBEDDED_SIZE_LIMIT_BYTES for path in embedded_assets()}
    return MIRRORED_SIZE_LIMITS_BYTES | limits


# Import-time snapshot: `validate_packages.py` consumes this as the set of files
# that must be present under the runtime asset directory of a built sdist.
ASSETS = tuple(MIRRORED_SIZE_LIMITS_BYTES) + embedded_assets()


def asset_source(relative: str) -> Path:
    """Mirrored assets are authored at the repo root, embedded ones in the crate."""
    base = ROOT if relative in MIRRORED_SIZE_LIMITS_BYTES else DESTINATION
    return base / relative


def fail(message: str) -> None:
    raise SystemExit(f"runtime-assets: {message}")


def validate_sizes(sizes: dict[str, int], limits: dict[str, int]) -> None:
    oversized = {
        path: (sizes[path], limit)
        for path, limit in limits.items()
        if sizes[path] > limit
    }
    if oversized:
        fail(f"per-asset byte limit exceeded: {oversized}")
    total = sum(sizes.values())
    if total > TOTAL_LIMIT_BYTES:
        fail(f"aggregate byte limit exceeded: {total} > {TOTAL_LIMIT_BYTES}")


def validate() -> None:
    expected = {Path(path) for path in size_limits()} | {Path("README.md")}
    actual = {
        path.relative_to(DESTINATION)
        for path in DESTINATION.rglob("*")
        if path.is_file()
    }
    if actual != expected:
        missing = sorted(expected - actual)
        extra = sorted(actual - expected)
        fail(f"asset set differs: missing={missing}, extra={extra}")
    # Only mirrored assets have a second copy that can drift; the stdlib has one.
    drift = [
        path
        for path in MIRRORED_SIZE_LIMITS_BYTES
        if (ROOT / path).read_bytes() != (DESTINATION / path).read_bytes()
    ]
    if drift:
        fail(f"byte drift in {', '.join(drift)}; run with --sync")


def limit_negative_test() -> None:
    limits = size_limits()
    sizes = {path: asset_source(path).stat().st_size for path in limits}
    first = next(iter(limits))
    for candidate in (
        sizes | {first: limits[first] + 1},
        {path: TOTAL_LIMIT_BYTES // len(limits) + 1 for path in limits},
    ):
        try:
            validate_sizes(candidate, limits)
        except SystemExit:
            continue
        fail("negative byte-limit test accepted oversized assets")
    print("runtime-assets: per-asset and aggregate negative limits rejected")


def main() -> None:
    parser = argparse.ArgumentParser()
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--check", action="store_const", const="check", dest="mode")
    modes.add_argument("--sync", action="store_const", const="sync", dest="mode")
    modes.add_argument(
        "--self-test-limit",
        action="store_const",
        const="self-test-limit",
        dest="mode",
    )
    mode = parser.parse_args().mode
    if mode == "self-test-limit":
        limit_negative_test()
        return
    limits = size_limits()
    validate_sizes({path: asset_source(path).stat().st_size for path in limits}, limits)
    if mode == "sync":
        for relative in MIRRORED_SIZE_LIMITS_BYTES:
            target = DESTINATION / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / relative, target)
    validate()
    mirrored = len(MIRRORED_SIZE_LIMITS_BYTES)
    print(
        f"runtime-assets: {len(limits)} bounded assets valid "
        f"({mirrored} mirrored, {len(limits) - mirrored} crate-authored)"
    )


if __name__ == "__main__":
    main()
