#!/usr/bin/env python3
"""Fail-closed validator for Sema's machine-readable advertised release profile.

The advertised profile draws the reviewable v0.1 release boundary sanctioned by
docs/PRODUCTION-READINESS.md: the per-row shipping bar applies to rows the
release advertises, while every other documented construct keeps an honest
ledger status (`partial`/`planned`) instead of a silent claim. This validator
never edits either conformance ledger; it re-validates both and then checks the
profile against their resolved rows, failing closed on any drift.
"""

from __future__ import annotations

import argparse
import datetime
import json
from pathlib import Path
from typing import Any

import validate_conformance as language_ledger
import validate_scientific_conformance as scientific_ledger

PROFILE_SCHEMA = "sema.advertised-profile/v1"
PROFILE_VERSION = "0.1"
LANGUAGE_LEDGER = "impl/conformance.json"
SCIENTIFIC_LEDGER = "impl/scientific-conformance.json"
ROOT_FIELDS = {
    "schema",
    "profile_version",
    "metadata",
    "ledgers",
    "language_rows",
    "scientific_rows",
}
METADATA_FIELDS = {"status", "proposer", "date", "review_required", "reviewers", "rationale"}
METADATA_STATUSES = {"proposed", "approved"}
LANGUAGE_ENTRY_FIELDS = {"id", "status", "missing_evidence"}
SCIENTIFIC_ENTRY_FIELDS = {"id", "spelling", "status", "missing_evidence"}
ADVERTISABLE_STATUSES = {"implemented", "partial"}
HONEST_STATUSES = {"implemented", "partial", "planned"}
LANGUAGE_CLASSES = language_ledger.LAYERS
SCIENTIFIC_CLASSES = scientific_ledger.EVIDENCE_FIELDS


def _reject_duplicate_keys(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    obj: dict[str, Any] = {}
    for key, value in pairs:
        if key in obj:
            raise ValueError(f"duplicate JSON object key {key!r}")
        obj[key] = value
    return obj


def load_strict_json(path: Path) -> tuple[list[str], Any]:
    """Parse JSON rejecting duplicate object keys; duplicates could smuggle fields."""
    try:
        text = path.read_text(encoding="utf-8")
    except FileNotFoundError:
        return [f"profile not found: {path}"], None
    except UnicodeDecodeError:
        return [f"profile is not UTF-8: {path}"], None
    except OSError as exc:
        return [f"cannot read profile {path}: {exc}"], None
    try:
        return [], json.loads(text, object_pairs_hook=_reject_duplicate_keys)
    except json.JSONDecodeError as exc:
        return [f"invalid JSON at {exc.lineno}:{exc.colno}: {exc.msg}"], None
    except ValueError as exc:
        return [str(exc)], None


def language_missing_evidence(row: dict[str, Any], profiles: dict[str, Any]) -> list[str]:
    """Evidence classes still blocking the shipping flip of one language-ledger row.

    A language row ships only when every coverage layer is `implemented` or
    justified `not_applicable` (validate_conformance enforces that every
    implemented layer already carries live evidence).
    """
    coverage = dict(profiles[row["coverage_profile"]])
    coverage.update(row.get("coverage_overrides", {}))
    return [
        layer
        for layer in LANGUAGE_CLASSES
        if coverage.get(layer) not in {"implemented", "not_applicable"}
    ]


def _bound_exclusively(anchors: dict[str, Any], refs: list[str], operation_id: str) -> bool:
    return any(anchors[ref]["operations"] == [operation_id] for ref in refs)


def scientific_missing_evidence(anchors: dict[str, Any], row: dict[str, Any]) -> list[str]:
    """Evidence classes still blocking the shipping flip of one resolved spelling row.

    Mirrors the scientific ledger's shipping bar: each implementation layer must
    be `implemented`, the oracle/comparator/benchmark/platform registry cells
    must be `implemented`, every evidence field needs an anchor bound
    exclusively to this operation, and the platform matrix must be complete.
    """
    operation_id = row["operation_id"]
    missing = []
    for field in SCIENTIFIC_CLASSES:
        satisfied = _bound_exclusively(anchors, row["evidence"][field], operation_id)
        if field in scientific_ledger.LAYERS:
            satisfied = satisfied and row["implementation"][field] == "implemented"
        else:
            satisfied = satisfied and row[field]["status"] == "implemented"
        if field == "platform":
            cell = row["platform"]
            satisfied = satisfied and set(cell["verified"]) == set(cell["required"])
        if not satisfied:
            missing.append(field)
    return missing


def _strings(value: Any, *, allow_empty: bool = False) -> bool:
    return isinstance(value, list) and all(isinstance(item, str) and item for item in value) and (
        allow_empty or bool(value)
    )


def _validate_metadata(metadata: Any, errors: list[str]) -> None:
    if not isinstance(metadata, dict):
        errors.append("metadata must be an object")
        return
    if set(metadata) != METADATA_FIELDS:
        errors.append(f"metadata fields must be exactly {sorted(METADATA_FIELDS)}")
        return
    status = metadata["status"]
    if status not in METADATA_STATUSES:
        errors.append(f"metadata.status must be one of {sorted(METADATA_STATUSES)}, not {status!r}")
    if metadata["review_required"] is not True:
        errors.append("metadata.review_required must be exactly true; the boundary is reviewed")
    if not isinstance(metadata["proposer"], str) or not metadata["proposer"]:
        errors.append("metadata.proposer must be a nonempty string")
    if not isinstance(metadata["rationale"], str) or not metadata["rationale"]:
        errors.append("metadata.rationale must be a nonempty string")
    date = metadata["date"]
    if not isinstance(date, str):
        errors.append("metadata.date must be an ISO date string")
    else:
        try:
            datetime.date.fromisoformat(date)
        except ValueError:
            errors.append(f"metadata.date is not a valid ISO date: {date!r}")
    reviewers = metadata["reviewers"]
    if not _strings(reviewers, allow_empty=True):
        errors.append("metadata.reviewers must be an array of nonempty strings")
    elif len(reviewers) != len(set(reviewers)):
        errors.append("metadata.reviewers must be unique")
    elif status == "approved" and not reviewers:
        errors.append("an approved profile must name at least one reviewer")


def _validate_entries(
    entries: Any, section: str, fields: set[str], classes: tuple[str, ...], errors: list[str]
) -> list[dict[str, Any]]:
    if not isinstance(entries, list) or not entries:
        errors.append(f"{section} must be a nonempty array")
        return []
    valid = []
    for index, entry in enumerate(entries):
        label = f"{section}[{index}]"
        if not isinstance(entry, dict):
            errors.append(f"{label}: must be an object")
            continue
        if set(entry) != fields:
            errors.append(f"{label}: fields must be exactly {sorted(fields)}")
            continue
        if not isinstance(entry["id"], str) or not entry["id"]:
            errors.append(f"{label}: id must be a nonempty string")
            continue
        if entry["status"] not in HONEST_STATUSES:
            errors.append(f"{entry['id']}: invalid status {entry['status']!r}")
        missing = entry["missing_evidence"]
        if not _strings(missing, allow_empty=True):
            errors.append(f"{entry['id']}: missing_evidence must be a string array")
            continue
        unknown = set(missing) - set(classes)
        if unknown:
            errors.append(f"{entry['id']}: unknown evidence classes {sorted(unknown)}")
        if len(missing) != len(set(missing)):
            errors.append(f"{entry['id']}: missing_evidence must be unique")
        valid.append(entry)
    ids = [entry["id"] for entry in valid]
    if len(ids) != len(set(ids)):
        errors.append(f"{section}: duplicate row ids")
    elif ids != sorted(ids):
        errors.append(f"{section}: row ids must be sorted ascending")
    return valid


def _check_in_profile_row(
    entry: dict[str, Any],
    ledger_status: str,
    expected_missing: list[str],
    errors: list[str],
) -> None:
    row_id = entry["id"]
    if ledger_status not in ADVERTISABLE_STATUSES:
        errors.append(
            f"{row_id}: in-profile rows must be implemented or partial in the ledger, "
            f"not {ledger_status!r}"
        )
    if entry["status"] != ledger_status:
        errors.append(
            f"{row_id}: profile status {entry['status']!r} drifted from "
            f"ledger status {ledger_status!r}"
        )
    if entry["missing_evidence"] != expected_missing:
        errors.append(
            f"{row_id}: missing_evidence drifted from the ledger; expected {expected_missing}"
        )


def validate_profile(data: Any, root: Path) -> tuple[list[str], dict[str, Any] | None]:
    """Return (errors, summary-inputs); a None summary means validation failed."""
    errors: list[str] = []
    if not isinstance(data, dict):
        return ["profile root must be an object"], None
    if set(data) != ROOT_FIELDS:
        return [f"profile fields must be exactly {sorted(ROOT_FIELDS)}"], None
    if data["schema"] != PROFILE_SCHEMA:
        errors.append(f"schema must be exactly {PROFILE_SCHEMA!r}")
    if data["profile_version"] != PROFILE_VERSION:
        errors.append(f"profile_version must be exactly {PROFILE_VERSION!r}")
    _validate_metadata(data["metadata"], errors)
    if data["ledgers"] != {"language": LANGUAGE_LEDGER, "scientific": SCIENTIFIC_LEDGER}:
        errors.append(
            "ledgers must bind exactly "
            f"language={LANGUAGE_LEDGER!r} and scientific={SCIENTIFIC_LEDGER!r}"
        )
    language_rows = _validate_entries(
        data["language_rows"], "language_rows", LANGUAGE_ENTRY_FIELDS, LANGUAGE_CLASSES, errors
    )
    scientific_rows = _validate_entries(
        data["scientific_rows"],
        "scientific_rows",
        SCIENTIFIC_ENTRY_FIELDS,
        SCIENTIFIC_CLASSES,
        errors,
    )
    if errors:
        return errors, None

    language_path = root / LANGUAGE_LEDGER
    ledger_errors = language_ledger.load_and_validate(language_path, root)
    errors.extend(f"language ledger: {error}" for error in ledger_errors)
    scientific_errors, resolved_rows = scientific_ledger.load_and_validate(
        root / SCIENTIFIC_LEDGER, root
    )
    errors.extend(f"scientific ledger: {error}" for error in scientific_errors)
    if errors:
        return errors, None
    language_data = json.loads(language_path.read_text(encoding="utf-8"))
    scientific_data = json.loads((root / SCIENTIFIC_LEDGER).read_text(encoding="utf-8"))

    profiles = language_data["coverage_profiles"]
    ledger_language = {row["id"]: row for row in language_data["rows"]}
    for entry in language_rows:
        row = ledger_language.get(entry["id"])
        if row is None:
            errors.append(f"{entry['id']}: unknown language-ledger row id")
            continue
        _check_in_profile_row(
            entry, row["status"], language_missing_evidence(row, profiles), errors
        )

    anchors = scientific_data["anchors"]
    resolved = {row["id"]: row for row in resolved_rows}
    for entry in scientific_rows:
        row = resolved.get(entry["id"])
        if row is None:
            errors.append(f"{entry['id']}: unknown scientific-ledger spelling row id")
            continue
        if entry["spelling"] != row["spelling"]:
            errors.append(
                f"{entry['id']}: profile spelling {entry['spelling']!r} drifted from "
                f"ledger spelling {row['spelling']!r} (spelling indices moved?)"
            )
        _check_in_profile_row(
            entry, row["status"], scientific_missing_evidence(anchors, row), errors
        )

    in_language = {entry["id"] for entry in language_rows}
    in_scientific = {entry["id"] for entry in scientific_rows}
    for row_id, row in ledger_language.items():
        if row_id not in in_language and row["status"] not in HONEST_STATUSES:
            errors.append(f"{row_id}: out-of-profile row lacks an honest ledger status")
    for row_id, row in resolved.items():
        if row_id not in in_scientific and row["status"] not in HONEST_STATUSES:
            errors.append(f"{row_id}: out-of-profile spelling lacks an honest ledger status")
    if errors:
        return errors, None

    return [], {
        "metadata": data["metadata"],
        "language": {
            "in": [ledger_language[entry["id"]] for entry in language_rows],
            "in_missing": [entry["missing_evidence"] for entry in language_rows],
            "in_statuses": [entry["status"] for entry in language_rows],
            "out_statuses": [
                row["status"] for row_id, row in ledger_language.items()
                if row_id not in in_language
            ],
            "total": len(ledger_language),
        },
        "scientific": {
            "in_rows": [resolved[entry["id"]] for entry in scientific_rows],
            "in_missing": [entry["missing_evidence"] for entry in scientific_rows],
            "in_statuses": [entry["status"] for entry in scientific_rows],
            "out_statuses": [
                row["status"] for row_id, row in resolved.items() if row_id not in in_scientific
            ],
            "total": len(resolved),
            "total_operations": len({row["operation_id"] for row in resolved_rows}),
            "total_families": len({row["family"] for row in resolved_rows}),
        },
    }


def _counts(statuses: list[str]) -> str:
    if not statuses:
        return "none"
    tally: dict[str, int] = {}
    for status in statuses:
        tally[status] = tally.get(status, 0) + 1
    return ", ".join(f"{status}={count}" for status, count in sorted(tally.items()))


def _histogram(classes: tuple[str, ...], missing_lists: list[list[str]]) -> str:
    return " ".join(
        f"{name}={sum(1 for missing in missing_lists if name in missing)}" for name in classes
    )


def summarize(summary: dict[str, Any]) -> str:
    """Deterministic remaining-to-ship summary; docs/CONFORMANCE.md pins this format."""
    metadata = summary["metadata"]
    language = summary["language"]
    scientific = summary["scientific"]
    lang_in, sci_in = len(language["in"]), len(scientific["in_rows"])
    lang_blocked = sum(
        1
        for status, missing in zip(language["in_statuses"], language["in_missing"])
        if status != "implemented" or missing
    )
    sci_blocked = sum(
        1
        for status, missing in zip(scientific["in_statuses"], scientific["in_missing"])
        if status != "implemented" or missing
    )
    lang_gaps = sum(len(missing) for missing in language["in_missing"])
    sci_gaps = sum(len(missing) for missing in scientific["in_missing"])
    in_operations = len({row["operation_id"] for row in scientific["in_rows"]})
    in_families = len({row["family"] for row in scientific["in_rows"]})
    review = "true" if metadata["review_required"] else "false"
    return "\n".join(
        (
            f"profile: version={PROFILE_VERSION} status={metadata['status']} "
            f"review_required={review} reviewers={len(metadata['reviewers'])}",
            f"language: in-profile {lang_in}/{language['total']} rows "
            f"({_counts(language['in_statuses'])}); "
            f"out-of-profile {len(language['out_statuses'])} "
            f"({_counts(language['out_statuses'])})",
            f"scientific: in-profile {sci_in}/{scientific['total']} spelling rows "
            f"({_counts(scientific['in_statuses'])}) covering "
            f"{in_operations}/{scientific['total_operations']} operations, "
            f"{in_families}/{scientific['total_families']} families; "
            f"out-of-profile {len(scientific['out_statuses'])} "
            f"({_counts(scientific['out_statuses'])})",
            "language-gaps: " + _histogram(LANGUAGE_CLASSES, language["in_missing"]),
            "scientific-gaps: " + _histogram(SCIENTIFIC_CLASSES, scientific["in_missing"]),
            f"remaining-to-ship: language rows blocked {lang_blocked}/{lang_in} "
            f"(class gaps {lang_gaps}); scientific rows blocked {sci_blocked}/{sci_in} "
            f"(class gaps {sci_gaps}); blocked total {lang_blocked + sci_blocked}/"
            f"{lang_in + sci_in}",
        )
    )


def load_and_validate(path: Path, root: Path) -> tuple[list[str], dict[str, Any] | None]:
    errors, data = load_strict_json(path)
    if errors:
        return errors, None
    return validate_profile(data, root)


def build_proposal(
    root: Path, proposer: str, date: str, rationale: str
) -> tuple[list[str], dict[str, Any] | None]:
    """Generate a conservative proposal: every ledger-green implemented/partial row."""
    language_path = root / LANGUAGE_LEDGER
    errors = [
        f"language ledger: {error}"
        for error in language_ledger.load_and_validate(language_path, root)
    ]
    scientific_errors, resolved_rows = scientific_ledger.load_and_validate(
        root / SCIENTIFIC_LEDGER, root
    )
    errors.extend(f"scientific ledger: {error}" for error in scientific_errors)
    if errors:
        return errors, None
    language_data = json.loads(language_path.read_text(encoding="utf-8"))
    scientific_data = json.loads((root / SCIENTIFIC_LEDGER).read_text(encoding="utf-8"))
    profiles = language_data["coverage_profiles"]
    anchors = scientific_data["anchors"]
    language_rows = [
        {
            "id": row["id"],
            "status": row["status"],
            "missing_evidence": language_missing_evidence(row, profiles),
        }
        for row in sorted(language_data["rows"], key=lambda row: row["id"])
        if row["status"] in ADVERTISABLE_STATUSES
    ]
    scientific_rows = [
        {
            "id": row["id"],
            "spelling": row["spelling"],
            "status": row["status"],
            "missing_evidence": scientific_missing_evidence(anchors, row),
        }
        for row in sorted(resolved_rows, key=lambda row: row["id"])
        if row["status"] in ADVERTISABLE_STATUSES
    ]
    return [], {
        "schema": PROFILE_SCHEMA,
        "profile_version": PROFILE_VERSION,
        "metadata": {
            "status": "proposed",
            "proposer": proposer,
            "date": date,
            "review_required": True,
            "reviewers": [],
            "rationale": rationale,
        },
        "ledgers": {"language": LANGUAGE_LEDGER, "scientific": SCIENTIFIC_LEDGER},
        "language_rows": language_rows,
        "scientific_rows": scientific_rows,
    }


DEFAULT_RATIONALE = (
    "Conservative v0.1 boundary: every ledger row that is implemented or partial with "
    "live fail-closed evidence anchors is advertised; every planned row stays out of "
    "profile as honest unsupported/planned surface. Review must prune or extend this "
    "boundary before approval; per-row missing_evidence lists the classes that still "
    "block each shipping flip."
)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sema_root = Path(__file__).resolve().parents[1]
    parser.add_argument(
        "profile",
        nargs="?",
        type=Path,
        default=sema_root / "impl" / "advertised-profile-v0.1.json",
    )
    parser.add_argument("--root", type=Path, default=sema_root)
    parser.add_argument("--propose", action="store_true", help="emit a fresh proposal")
    parser.add_argument("--proposer", help="proposal author (required with --propose)")
    parser.add_argument("--date", help="ISO proposal date (required with --propose)")
    parser.add_argument("--rationale", default=DEFAULT_RATIONALE)
    parser.add_argument("--out", type=Path, help="write the proposal here instead of stdout")
    args = parser.parse_args()
    root = args.root.resolve()
    if args.propose:
        if not args.proposer or not args.date:
            parser.error("--propose requires --proposer and --date")
        errors, proposal = build_proposal(root, args.proposer, args.date, args.rationale)
        if not errors:
            check_errors, summary = validate_profile(proposal, root)
            errors.extend(f"self-check: {error}" for error in check_errors)
        if errors:
            for error in errors:
                print(f"advertised-profile: error: {error}")
            return 1
        text = json.dumps(proposal, indent=2, ensure_ascii=False) + "\n"
        if args.out:
            args.out.write_text(text, encoding="utf-8")
            print(f"advertised-profile: proposed: {args.out}")
        else:
            print(text, end="")
        print(summarize(summary))
        return 0
    errors, summary = load_and_validate(args.profile.resolve(), root)
    if errors:
        for error in errors:
            print(f"advertised-profile: error: {error}")
        return 1
    print(f"advertised-profile: {args.profile}: valid")
    print(summarize(summary))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
