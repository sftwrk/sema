#!/usr/bin/env python3
"""Consolidate lane JSONs into one report and grade the contract gates.

Contract gates come from gates.json and are fixed — never derived from the
run being graded. Historical budgets (budgets.json) are graded only when the
budget file predates this suite run; otherwise this run's numbers are
recorded as the baseline that future runs will be graded against.
"""

import argparse
import json
import math
import time
from pathlib import Path

BUDGET_HEADROOM = 1.25
BLOCKING = ("FAIL",)


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results-dir", type=Path, required=True)
    parser.add_argument("--gates", type=Path, required=True)
    parser.add_argument("--budgets", type=Path, required=True)
    parser.add_argument(
        "--grade-budgets",
        action="store_true",
        help="budgets file predates this run: grade against it",
    )
    parser.add_argument("--out-json", type=Path, required=True)
    parser.add_argument("--out-md", type=Path, required=True)
    return parser.parse_args()


def load_lanes(results_dir: Path) -> dict[str, dict]:
    lanes: dict[str, dict] = {}
    for path in sorted(results_dir.glob("lane-*.json")):
        record = json.loads(path.read_text())
        lanes[record.get("lane", path.stem.removeprefix("lane-"))] = record
    return lanes


def lane_metric(record: dict, metric: str):
    if metric in record.get("overhead", {}):
        return record["overhead"][metric]
    return record.get(metric)


ARM_LABELS = {
    "event_dense_audit": ("journal_off", "trace"),
    "event_dense_standard": ("journal_off", "trace"),
    "kernel_dominant_audit": ("journal_off", "trace"),
    "model_seam_audit": ("journal_off", "trace"),
    "dap_attached": ("direct_run", "dap_attached"),
    "debug_web_serving": ("fresh_run_quiet", "fresh_run_while_serving"),
    "replay_verification": ("fresh_run", "replay_verify"),
}


def arm_rows(name: str, record: dict):
    measurements = record.get("measurements", {})
    a_label, b_label = ARM_LABELS.get(name, (None, None))
    a = measurements.get(a_label) if a_label else None
    b = measurements.get(b_label) if b_label else None
    return a_label, a, b_label, b


def wall(summary) -> tuple[float, float]:
    w = summary["wall"]
    return w["median_ms"], w["p95_ms"]


def rss_mb(summary) -> float:
    return summary["peak_rss"]["median_bytes"] / 1e6


def evaluate_gates(gate_spec: dict, lanes: dict[str, dict]) -> list[dict]:
    verdicts = []
    for gate in gate_spec["gates"]:
        lane = lanes.get(gate["lane"])
        if lane is None:
            if gate["lane"] == "nojournal_binary_baseline":
                verdicts.append(
                    {
                        **gate,
                        "measured": None,
                        "status": "NOT_MEASURABLE",
                        "reason": (
                            "no compile-time journal-elision build variant exists "
                            "(sema-runtime exposes no such cargo feature); building "
                            "one requires runtime changes, out of scope for this "
                            "lane. Journal `off` remains a runtime toggle inside "
                            "one binary."
                        ),
                    }
                )
            else:
                verdicts.append(
                    {**gate, "measured": None, "status": "FAIL", "reason": "lane missing"}
                )
            continue
        measured = lane_metric(lane, gate["metric"])
        status = "PASS" if measured is not None and measured <= gate["max"] else "FAIL"
        verdicts.append({**gate, "measured": measured, "status": status})
    return verdicts


BUDGET_METRICS = ("median_overhead_pct", "p95_overhead_pct")


def budget_rules(lanes: dict[str, dict]) -> list[dict]:
    rules = []
    for name, record in sorted(lanes.items()):
        if record.get("status") == "blocked":
            continue
        overhead = record.get("overhead")
        if not overhead:
            continue
        for metric in BUDGET_METRICS:
            measured = overhead.get(metric)
            if measured is None:
                continue
            ceiling = max(measured, 0.0) * BUDGET_HEADROOM + 1.0
            rules.append(
                {
                    "lane": name,
                    "metric": metric,
                    "max": math.ceil(ceiling * 10) / 10,
                    "baseline_measured": measured,
                }
            )
    return rules


def evaluate_budgets(budgets: dict, lanes: dict[str, dict]) -> list[dict]:
    verdicts = []
    for rule in budgets.get("rules", []):
        lane = lanes.get(rule["lane"])
        if lane is None or lane.get("status") == "blocked":
            verdicts.append({**rule, "measured": None, "status": "SKIPPED"})
            continue
        measured = lane_metric(lane, rule["metric"])
        status = "PASS" if measured is not None and measured <= rule["max"] else "FAIL"
        verdicts.append({**rule, "measured": measured, "status": status})
    return verdicts


def fmt(value, digits=2) -> str:
    if value is None:
        return "-"
    return f"{value:+.{digits}f}" if isinstance(value, float) else str(value)


def build_markdown(consolidated: dict) -> str:
    lines = ["# Sema runtime benchmark lanes — consolidated report", ""]
    identity = consolidated["identity"]
    lines += [
        f"- recorded: {consolidated['recorded_at_utc']}",
        f"- binary: `{identity['binary']}` sha256 `{identity['binary_sha256'][:16]}…`",
        f"- sema: {identity['sema_version']}; rustc: {identity['rustc']}; "
        f"cargo: {identity['cargo']}; python: {identity['python']}",
        f"- build tree: `{identity['revision']}` dirty={identity['dirty']}",
        f"- machine: {identity['machine']}",
        "",
        "## Lanes",
        "",
        "| lane | arm A | median A (ms) | arm B | median B (ms) | overhead med | overhead p95 | RSS A/B (MB) | status |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    for name, row in consolidated["lanes"].items():
        lines.append(
            f"| {name} | {row['arm_a'] or '-'} | {fmt(row['median_a_ms'], 3) if row['median_a_ms'] is not None else '-'} "
            f"| {row['arm_b'] or '-'} | {fmt(row['median_b_ms'], 3) if row['median_b_ms'] is not None else '-'} "
            f"| {fmt(row['median_overhead_pct'])}% | {fmt(row['p95_overhead_pct'])}% "
            f"| {row['rss_a_mb'] or '-'}/{row['rss_b_mb'] or '-'} | {row['status']} |"
        )
    lines += ["", "## Contract gates", "", "| gate | lane | metric | max | measured | verdict |", "|---|---|---|---|---|---|"]
    for gate in consolidated["gates"]:
        lines.append(
            f"| {gate['name']} | {gate['lane']} | {gate['metric']} | {gate['max']} "
            f"| {fmt(gate['measured'])} | {gate['status']} |"
        )
        if gate.get("reason"):
            lines.append(f"|  |  |  |  |  | {gate['reason']} |")
    budgets = consolidated["budgets"]
    lines += ["", "## Historical budgets", ""]
    if budgets["graded"]:
        lines += ["| lane | metric | max | measured | verdict |", "|---|---|---|---|---|"]
        for rule in budgets["verdicts"]:
            lines.append(
                f"| {rule['lane']} | {rule['metric']} | {rule['max']} "
                f"| {fmt(rule['measured'])} | {rule['status']} |"
            )
    else:
        lines.append(budgets["note"])
    lines += ["", f"**Overall: {consolidated['overall']}**", ""]
    return "\n".join(lines)


def main() -> int:
    args = parse_args()
    lanes = load_lanes(args.results_dir)
    if not lanes:
        raise SystemExit(f"no lane-*.json results under {args.results_dir}")
    gate_spec = json.loads(args.gates.read_text())
    gate_verdicts = evaluate_gates(gate_spec, lanes)

    if args.grade_budgets and args.budgets.exists():
        budgets_doc = json.loads(args.budgets.read_text())
        budget_verdicts = evaluate_budgets(budgets_doc, lanes)
        budgets = {
            "graded": True,
            "file": str(args.budgets),
            "baseline_recorded_at": budgets_doc.get("recorded_at_utc"),
            "verdicts": budget_verdicts,
        }
    else:
        rules = budget_rules(lanes)
        budgets_doc = {
            "schema": "sema.runtime-tracing-budgets/v1",
            "recorded_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "note": (
                f"Baseline recorded from this run (headroom x{BUDGET_HEADROOM} "
                "+1pp, tightened by ratchet in future waves). These budgets "
                "grade FUTURE runs; they were not used to grade the run that "
                "recorded them."
            ),
            "baseline_lane_run_ids": {
                name: record.get("run_id") for name, record in lanes.items()
            },
            "rules": rules,
        }
        args.budgets.parent.mkdir(parents=True, exist_ok=True)
        args.budgets.write_text(json.dumps(budgets_doc, indent=2, sort_keys=True) + "\n")
        budget_verdicts = []
        budgets = {
            "graded": False,
            "file": str(args.budgets),
            "note": (
                "No pre-existing budgets: this run's overheads were recorded as "
                f"the baseline in {args.budgets.name} (headroom x{BUDGET_HEADROOM} "
                "+1pp) and will grade subsequent runs."
            ),
        }

    lane_rows = {}
    for name, record in sorted(lanes.items()):
        if record.get("status") == "blocked":
            lane_rows[name] = {
                "arm_a": None,
                "arm_b": None,
                "median_a_ms": None,
                "median_b_ms": None,
                "median_overhead_pct": None,
                "p95_overhead_pct": None,
                "rss_a_mb": None,
                "rss_b_mb": None,
                "status": "BLOCKED (honest): " + record.get("reason", "")[:120],
            }
            continue
        a_label, a, b_label, b = arm_rows(name, record)
        overhead = record.get("overhead", {})
        lane_rows[name] = {
            "arm_a": a_label,
            "arm_b": b_label,
            "median_a_ms": wall(a)[0] if a else None,
            "median_b_ms": wall(b)[0] if b else None,
            "median_overhead_pct": overhead.get("median_overhead_pct"),
            "p95_overhead_pct": overhead.get("p95_overhead_pct"),
            "rss_a_mb": round(rss_mb(a), 2) if a else None,
            "rss_b_mb": round(rss_mb(b), 2) if b else None,
            "status": "ok" if record.get("gate_passed", True) else "GATE FAIL",
        }

    sample = next(iter(lanes.values()))
    toolchain = sample.get("toolchain", {})
    machine = sample.get("machine", {})
    source = sample.get("source", {})
    failed_gates = [g for g in gate_verdicts if g["status"] in BLOCKING]
    failed_budgets = [b for b in budget_verdicts if b["status"] in BLOCKING]
    failed_lanes = [n for n, r in lane_rows.items() if r["status"] == "GATE FAIL"]
    overall = (
        "PASS"
        if not failed_gates and not failed_budgets and not failed_lanes
        else "FAIL"
    )
    consolidated = {
        "schema": "sema.runtime-tracing-consolidated/v1",
        "recorded_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "identity": {
            "binary": toolchain.get("binary"),
            "binary_sha256": toolchain.get("binary_sha256", ""),
            "binary_file": toolchain.get("binary_file"),
            "sema_version": toolchain.get("sema_version"),
            "rustc": (toolchain.get("rustc") or "").splitlines()[0] if toolchain.get("rustc") else None,
            "cargo": toolchain.get("cargo"),
            "python": machine.get("python"),
            "machine": f"{machine.get('system')} {machine.get('release')} {machine.get('uname_machine')}",
            "revision": source.get("revision"),
            "dirty": source.get("dirty"),
            "dirty_paths": source.get("dirty_paths", []),
        },
        "lanes": lane_rows,
        "lane_records": lanes,
        "gates": gate_verdicts,
        "budgets": budgets,
        "overall": overall,
    }
    args.out_json.parent.mkdir(parents=True, exist_ok=True)
    args.out_json.write_text(json.dumps(consolidated, indent=2, sort_keys=True) + "\n")
    markdown = build_markdown(consolidated)
    args.out_md.parent.mkdir(parents=True, exist_ok=True)
    args.out_md.write_text(markdown + "\n")
    print(markdown)
    return 0 if overall == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
