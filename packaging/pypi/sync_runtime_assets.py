#!/usr/bin/env python3
"""Synchronize the bounded assets embedded by the Rust runtime."""

import argparse
from pathlib import Path
import shutil


ROOT = Path(__file__).resolve().parents[2]
DESTINATION = ROOT / "crates/sema-runtime/assets"
SIZE_LIMITS_BYTES = {
    "debug-ui/index.html": 16 * 1024,
    "debug-ui/styles.css": 32 * 1024,
    "debug-ui/dist/app.js": 128 * 1024,
    "stdlib/sema/agent_loop.sema": 16 * 1024,
    "stdlib/sema/adaptive_dynamics.sema": 16 * 1024,
    "stdlib/sema/agents.sema": 16 * 1024,
    "stdlib/sema/belief.sema": 16 * 1024,
    "stdlib/sema/binary.sema": 16 * 1024,
    "stdlib/sema/cache.sema": 16 * 1024,
    "stdlib/sema/circuits.sema": 16 * 1024,
    "stdlib/sema/collections.sema": 16 * 1024,
    "stdlib/sema/completion.sema": 16 * 1024,
    "stdlib/sema/document.sema": 16 * 1024,
    "stdlib/sema/epistemic.sema": 16 * 1024,
    "stdlib/sema/provenance.sema": 16 * 1024,
    "stdlib/sema/quantities.sema": 16 * 1024,
    "stdlib/sema/usage.sema": 16 * 1024,
    "stdlib/sema/web.sema": 16 * 1024,
    "stdlib/sema/world_model.sema": 16 * 1024,
}
ASSETS = tuple(SIZE_LIMITS_BYTES)
TOTAL_LIMIT_BYTES = 224 * 1024


def fail(message: str) -> None:
    raise SystemExit(f"runtime-assets: {message}")


def validate_sizes(sizes: dict[str, int]) -> None:
    oversized = {
        path: (sizes[path], limit)
        for path, limit in SIZE_LIMITS_BYTES.items()
        if sizes[path] > limit
    }
    if oversized:
        fail(f"per-asset byte limit exceeded: {oversized}")
    total = sum(sizes.values())
    if total > TOTAL_LIMIT_BYTES:
        fail(f"aggregate byte limit exceeded: {total} > {TOTAL_LIMIT_BYTES}")


def validate() -> None:
    expected = {Path(path) for path in ASSETS} | {Path("README.md")}
    actual = {
        path.relative_to(DESTINATION)
        for path in DESTINATION.rglob("*")
        if path.is_file()
    }
    if actual != expected:
        missing = sorted(expected - actual)
        extra = sorted(actual - expected)
        fail(f"asset set differs: missing={missing}, extra={extra}")
    drift = [
        path
        for path in ASSETS
        if (ROOT / path).read_bytes() != (DESTINATION / path).read_bytes()
    ]
    if drift:
        fail(f"byte drift in {', '.join(drift)}; run with --sync")


def limit_negative_test() -> None:
    sizes = {path: (ROOT / path).stat().st_size for path in ASSETS}
    first = ASSETS[0]
    for candidate in (
        sizes | {first: SIZE_LIMITS_BYTES[first] + 1},
        {path: TOTAL_LIMIT_BYTES // len(ASSETS) + 1 for path in ASSETS},
    ):
        try:
            validate_sizes(candidate)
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
    validate_sizes({path: (ROOT / path).stat().st_size for path in ASSETS})
    if mode == "sync":
        for relative in ASSETS:
            target = DESTINATION / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / relative, target)
    validate()
    print(f"runtime-assets: {len(ASSETS)} byte-identical copies valid")


if __name__ == "__main__":
    main()
