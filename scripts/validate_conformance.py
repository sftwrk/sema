#!/usr/bin/env python3
"""Fail-closed validator for Sema's machine-readable conformance inventory."""

from __future__ import annotations

import argparse
import json
from pathlib import Path, PurePosixPath
from typing import Any


LAYERS = (
    "lexer",
    "parser",
    "ast",
    "runtime",
    "checker",
    "grammar",
    "tree_sitter",
    "textmate",
    "lsp",
    "tests",
    "evidence",
)
STATES = {"implemented", "partial", "planned", "missing", "not_applicable"}
STATUSES = {"implemented", "partial", "planned"}
KINDS = {"construct", "operator", "math_family"}
RUNTIME_DISPOSITIONS = {"executes", "declaration", "typed_error", "unavailable"}
UNKNOWN_BEHAVIORS = {
    "typed_error",
    "not_applicable",
    "generic_undefined",
    "inert",
    "unchecked",
}
ROOT_FIELDS = {
    "schema_version",
    "scope",
    "coverage_profiles",
    "anchors",
    "catalog",
    "rows",
}
ROW_FIELDS = {
    "id",
    "kind",
    "surface",
    "status",
    "shipping",
    "runtime_disposition",
    "unknown_behavior",
    "coverage_profile",
    "coverage_overrides",
    "gaps",
    "evidence",
    "not_applicable",
    "contract",
}


def _strings(value: Any) -> bool:
    return (
        isinstance(value, list)
        and bool(value)
        and all(isinstance(item, str) and item for item in value)
    )


def _coverage(row: dict[str, Any], profiles: dict[str, Any], errors: list[str]) -> dict[str, str]:
    row_id = row.get("id", "<missing-id>")
    profile_name = row.get("coverage_profile")
    profile = profiles.get(profile_name)
    if not isinstance(profile_name, str) or not isinstance(profile, dict):
        errors.append(f"{row_id}: unknown coverage_profile {profile_name!r}")
        return {}
    coverage = dict(profile)
    overrides = row.get("coverage_overrides", {})
    if not isinstance(overrides, dict):
        errors.append(f"{row_id}: coverage_overrides must be an object")
        return coverage
    coverage.update(overrides)
    unknown = set(coverage) - set(LAYERS)
    missing = set(LAYERS) - set(coverage)
    if unknown:
        errors.append(f"{row_id}: unknown coverage layers {sorted(unknown)}")
    if missing:
        errors.append(f"{row_id}: missing coverage layers {sorted(missing)}")
    for layer in LAYERS:
        if coverage.get(layer) not in STATES:
            errors.append(f"{row_id}: invalid {layer} state {coverage.get(layer)!r}")
    return coverage


def _validate_anchor(anchor_id: str, anchor: Any, repo_root: Path, errors: list[str]) -> None:
    if not isinstance(anchor, dict):
        errors.append(f"anchor {anchor_id}: definition must be an object")
        return
    rel = anchor.get("path")
    marker = anchor.get("contains")
    if not isinstance(rel, str) or not rel:
        errors.append(f"anchor {anchor_id}: path must be a nonempty string")
        return
    pure = PurePosixPath(rel)
    if pure.is_absolute() or ".." in pure.parts:
        errors.append(f"anchor {anchor_id}: path must stay inside the Sema root")
        return
    if not isinstance(marker, str) or not marker:
        errors.append(f"anchor {anchor_id}: contains must be a nonempty string")
        return
    path = repo_root / pure
    if not path.is_file():
        errors.append(f"anchor {anchor_id}: missing file {rel}")
        return
    if set(anchor) != {"path", "contains"}:
        errors.append(f"anchor {anchor_id}: only path and contains are allowed")
    if not path.resolve().is_relative_to(repo_root.resolve()):
        errors.append(f"anchor {anchor_id}: resolved path escapes the Sema root")
        return
    try:
        text = path.read_text(encoding="utf-8")
    except UnicodeDecodeError:
        errors.append(f"anchor {anchor_id}: {rel} is not UTF-8 text")
        return
    except OSError as exc:
        errors.append(f"anchor {anchor_id}: cannot read {rel}: {exc}")
        return
    if marker not in text:
        errors.append(f"anchor {anchor_id}: marker not found in {rel}: {marker!r}")


def validate_inventory(data: Any, repo_root: Path) -> list[str]:
    """Return every conformance error; an empty list means the inventory is valid."""
    errors = []
    if not isinstance(data, dict):
        return ["inventory root must be an object"]
    unknown_root = set(data) - ROOT_FIELDS
    if unknown_root:
        errors.append(f"unknown inventory fields: {sorted(unknown_root)}")
    if data.get("schema_version") != 1:
        errors.append("schema_version must be exactly 1")
    if not isinstance(data.get("scope"), str) or not data["scope"]:
        errors.append("scope must be a nonempty string")

    profiles = data.get("coverage_profiles")
    anchors = data.get("anchors")
    rows = data.get("rows")
    catalog = data.get("catalog")
    if not isinstance(profiles, dict):
        errors.append("coverage_profiles must be an object")
        profiles = {}
    if not isinstance(anchors, dict):
        errors.append("anchors must be an object")
        anchors = {}
    if not isinstance(rows, list):
        errors.append("rows must be an array")
        rows = []
    if not _strings(catalog):
        errors.append("catalog must be a nonempty array of feature ids")
        catalog = []

    for name, profile in profiles.items():
        if not isinstance(profile, dict) or set(profile) != set(LAYERS):
            errors.append(f"coverage profile {name}: must define exactly {list(LAYERS)}")
            continue
        for layer, state in profile.items():
            if state not in STATES:
                errors.append(f"coverage profile {name}: invalid {layer} state {state!r}")

    row_ids = []
    referenced_anchors = set()
    for index, row in enumerate(rows):
        if not isinstance(row, dict):
            errors.append(f"row {index}: must be an object")
            continue
        unknown_row = set(row) - ROW_FIELDS
        if unknown_row:
            errors.append(f"row {index}: unknown fields {sorted(unknown_row)}")
        row_id = row.get("id")
        if not isinstance(row_id, str) or not row_id:
            errors.append(f"row {index}: id must be a nonempty string")
            row_id = f"<row-{index}>"
        row_ids.append(row_id)
        status = row.get("status")
        shipping = row.get("shipping")
        if row.get("kind") not in KINDS:
            errors.append(f"{row_id}: invalid kind {row.get('kind')!r}")
        if not _strings(row.get("surface")):
            errors.append(f"{row_id}: surface must be a nonempty string array")
        if status not in STATUSES:
            errors.append(f"{row_id}: invalid status {status!r}")
        if not isinstance(shipping, bool):
            errors.append(f"{row_id}: shipping must be boolean")
        elif shipping != (status == "implemented"):
            errors.append(f"{row_id}: shipping must be true exactly for implemented rows")
        if row.get("runtime_disposition") not in RUNTIME_DISPOSITIONS:
            errors.append(
                f"{row_id}: invalid runtime_disposition {row.get('runtime_disposition')!r}"
            )
        unknown_behavior = row.get("unknown_behavior")
        if unknown_behavior not in UNKNOWN_BEHAVIORS:
            errors.append(f"{row_id}: invalid unknown_behavior {unknown_behavior!r}")

        gaps = row.get("gaps")
        if not isinstance(gaps, list) or not all(isinstance(gap, str) and gap for gap in gaps):
            errors.append(f"{row_id}: gaps must be a nonempty-string array")
            gaps = []
        if status in {"partial", "planned"} and not gaps:
            errors.append(f"{row_id}: {status} rows must name at least one gap")
        if status == "implemented" and gaps:
            errors.append(f"{row_id}: implemented rows cannot retain gaps")

        coverage = _coverage(row, profiles, errors)
        evidence = row.get("evidence")
        if not isinstance(evidence, dict):
            errors.append(f"{row_id}: evidence must be an object")
            evidence = {}
        unknown_evidence = set(evidence) - ({"documentation"} | set(LAYERS))
        if unknown_evidence:
            errors.append(f"{row_id}: unknown evidence groups {sorted(unknown_evidence)}")
        for group, refs in evidence.items():
            if not _strings(refs):
                errors.append(f"{row_id}: evidence.{group} must be a nonempty string array")
                continue
            for ref in refs:
                referenced_anchors.add(ref)
                if ref not in anchors:
                    errors.append(f"{row_id}: unknown evidence anchor {ref!r}")
        if not evidence.get("documentation"):
            errors.append(f"{row_id}: documented surface requires documentation evidence")
        for layer, state in coverage.items():
            if state == "implemented" and not evidence.get(layer):
                errors.append(f"{row_id}: implemented {layer} layer lacks evidence")

        not_applicable = row.get("not_applicable", {})
        if not isinstance(not_applicable, dict):
            errors.append(f"{row_id}: not_applicable must be an object")
            not_applicable = {}
        unknown_not_applicable = set(not_applicable) - set(LAYERS)
        if unknown_not_applicable:
            errors.append(
                f"{row_id}: unknown not_applicable layers {sorted(unknown_not_applicable)}"
            )
        for layer, rationale in not_applicable.items():
            if not isinstance(rationale, str) or not rationale:
                errors.append(f"{row_id}: {layer} rationale must be a nonempty string")
        for layer, state in coverage.items():
            if state == "not_applicable" and not not_applicable.get(layer):
                errors.append(f"{row_id}: {layer} needs a not_applicable rationale")

        if shipping:
            if not isinstance(row.get("contract"), str) or not row["contract"]:
                errors.append(f"{row_id}: shipped row requires an explicit semantic contract")
            incomplete = {
                layer: state
                for layer, state in coverage.items()
                if state not in {"implemented", "not_applicable"}
            }
            if incomplete:
                errors.append(f"{row_id}: shipped row has incomplete layers {incomplete}")
            if row.get("runtime_disposition") in {"unavailable"}:
                errors.append(f"{row_id}: shipped row cannot be unavailable or inert")
            if unknown_behavior not in {"typed_error", "not_applicable"}:
                errors.append(
                    f"{row_id}: shipped row must fail with a typed error, not {unknown_behavior!r}"
                )
            for required in ("tests", "evidence"):
                if not evidence.get(required):
                    errors.append(f"{row_id}: shipped row lacks {required} evidence")

    if len(row_ids) != len(set(row_ids)):
        errors.append("row ids must be unique")
    if len(catalog) != len(set(catalog)):
        errors.append("catalog ids must be unique")
    if catalog != row_ids:
        errors.append("catalog must list every row exactly once, in row order")

    for anchor_id, anchor in anchors.items():
        _validate_anchor(anchor_id, anchor, repo_root, errors)
    unused = set(anchors) - referenced_anchors
    if unused:
        errors.append(f"unused evidence anchors: {sorted(unused)}")
    return errors


def load_and_validate(inventory_path: Path, repo_root: Path) -> list[str]:
    try:
        data = json.loads(inventory_path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return [f"inventory not found: {inventory_path}"]
    except UnicodeDecodeError:
        return [f"inventory is not UTF-8: {inventory_path}"]
    except OSError as exc:
        return [f"cannot read inventory {inventory_path}: {exc}"]
    except json.JSONDecodeError as exc:
        return [f"invalid JSON at {exc.lineno}:{exc.colno}: {exc.msg}"]
    return validate_inventory(data, repo_root)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sema_root = Path(__file__).resolve().parents[1]
    parser.add_argument(
        "inventory",
        nargs="?",
        type=Path,
        default=sema_root / "impl" / "conformance.json",
    )
    parser.add_argument("--root", type=Path, default=sema_root)
    args = parser.parse_args()
    errors = load_and_validate(args.inventory.resolve(), args.root.resolve())
    if errors:
        for error in errors:
            print(f"conformance: error: {error}")
        return 1
    print(f"conformance: {args.inventory}: valid")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
