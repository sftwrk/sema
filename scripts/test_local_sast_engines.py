#!/usr/bin/env python3
"""Required real-scanner positive/negative contract regression (never a mock gate)."""
import argparse
from pathlib import Path
import sys

import run_local_sast as sast


CASES = {
    "rust": ("rs", "sema.rust.tls-validation-disabled",
             'fn configure() { let client = reqwest::Client::builder().danger_accept_invalid_certs(true); }\n',
             'fn configure() { let client = reqwest::Client::builder().danger_accept_invalid_certs(false); }\n'),
    "javascript-typescript": ("mjs", "sema.javascript.dynamic-evaluation",
                              'export function evaluate(value) { return eval(value); }\n',
                              'export function evaluate(value) { return JSON.parse(value); }\n'),
    "python": ("py", "sema.python.unsafe-deserialization",
               'import pickle\ndef decode(data):\n    return pickle.loads(data)\n',
               'import json\ndef decode(data):\n    return json.loads(data)\n'),
}
# Both forms were rejected by Opengrep 1.30.2's Rust grammar in actual repository
# source; the adapter's errors == [] contract makes any parser regression fatal.
SYNTAX = {
    "rust": '''pub enum Value { Int(i64) }

pub fn bounded(events: Option<&Value>) -> bool {
    match events {
        None | Some(Value::Int(0..)) => true,
        Some(Value::Int(_)) => false,
    }
}

#[cfg(unix)]
pub fn owner() -> u32 {
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    unsafe { geteuid() }
}
''',
}
WORKFLOW = '''name: Injection contract
on: pull_request
permissions:
  contents: read
jobs:
  check:
    name: Check input handling
    runs-on: ubuntu-22.04
    steps:
      - name: Handle issue text
%s
'''


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tools-dir", required=True, type=Path)
    parser.add_argument("--work", required=True, type=Path, help="Fresh absent directory outside the repository")
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    tools, work = args.tools_dir.resolve(strict=True), args.work.resolve()
    lock = sast.read_lock(root)
    sast.check_tools(root, tools, lock)
    sast.require(not work.is_relative_to(root), "regression work must be outside repository")
    work.mkdir(mode=0o700, exist_ok=False)
    snapshot = work / "snapshot"
    snapshot.mkdir()
    observations = []
    for language, (suffix, target_rule, positive, negative) in CASES.items():
        expected = {}
        fixtures = [("positive", positive), ("negative", negative)]
        if language in SYNTAX:
            fixtures.append(("syntax", SYNTAX[language]))
        for label, source in fixtures:
            original = label + "." + suffix
            name = original + sast.ALIASES.get("." + suffix, "")
            (snapshot / name).write_text(source)
            expected[name] = {"path": original, "scan_path": name, "language": language, "sha256": sast.sha(snapshot / name)}
        command = sast.run(sast.scanner_argv(language, sorted(expected), root, tools), snapshot, work, language, library_dir=sast.scanner_library_dir(language, tools))
        sast.require(command["exit_code"] == 0, f"real {language} scanner failed")
        engine = sast.ENGINES[language]
        findings = sast.adapt_pattern_engine(sast.load(work / command["stdout"]), expected, snapshot, sast.selected_rules(lock, language), engine, lock["tools"][engine]["version"])
        matches = [f for f in findings if f["rule"] == target_rule]
        sast.require(any(f["path"].startswith("positive.") for f in matches), f"real engine missed {target_rule}")
        sast.require(not any(f["path"].startswith("negative.") for f in matches), f"real engine false-positive in negative {target_rule} contract")
        observations.append({"language": language, "command": command, "findings": findings})
    for label, steps in (("positive", '        run: echo "${{ github.event.pull_request.title }}"'),
                         ("negative", '        env:\n          TITLE: ${{ github.event.pull_request.title }}\n        run: printf "%s\\n" "$TITLE"')):
        name = label + ".yml"
        (snapshot / name).write_text(WORKFLOW % steps)
        row = {"path": name, "scan_path": name, "language": "actions", "sha256": sast.sha(snapshot / name)}
        command = sast.run(sast.scanner_argv("actions", [name], root, tools), snapshot, work, "actions-" + label)
        sast.require(command["exit_code"] == 0, "real Actions scanner failed")
        findings = sast.adapt_zizmor(sast.load(work / command["stdout"]), {name: row}, snapshot, lock["tools"]["zizmor"]["version"])
        injection = any(f["rule"] == "zizmor/template-injection" for f in findings)
        sast.require(injection == (label == "positive"), "real Actions template-injection regression")
        observations.append({"language": "actions", "case": label, "command": command, "findings": findings})
    sast.save(work / "engine-contract.json", {"schema": "sema.sast-engine-contract/v1", "observations": observations})
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (sast.Incomplete, OSError, ValueError, KeyError, TypeError) as exc:
        print(f"real SAST engine regression: {exc}", file=sys.stderr)
        raise SystemExit(1)
