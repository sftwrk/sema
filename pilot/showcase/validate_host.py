"""Actual installed-extension pilot consumer; no builds, viewers, or oracle replacement.
Run: MANAGED_PYTHON validate_host.py --pilot-root ISOLATED_ADMITTED_PILOT
     --showcase-module ABS_REPO/pilot/showcase/sema_runtime.py
"""
import argparse
import importlib
import importlib.util
import json
from pathlib import Path
import sys


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--pilot-root", type=Path, required=True)
    parser.add_argument("--showcase-module", type=Path, required=True)
    parser.add_argument("--evidence", type=Path)
    args = parser.parse_args()
    importlib.import_module("sema_lang_native")  # absent module fails, never builds
    spec = importlib.util.spec_from_file_location("sema_showcase_host_validation", args.showcase_module)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    config = module.ShowcaseConfig()
    prior = set(args.pilot_root.glob(".sema/runs/*/journal.jsonl"))
    host = module.SemaShowcase(args.pilot_root)
    try:
        envelope = host.initialize(config)
        frames = []
        for expected_step in range(config.steps + 1):
            require(envelope["schema"] == module.ENVELOPE_SCHEMA, "envelope schema")
            frame = envelope["frame"]
            require(frame["schema"] == module.FRAME_SCHEMA, "frame schema")
            require(frame["step"] == expected_step, "nonsequential progression")
            require(frame["semantics"]["causal_prefix_samples"] == expected_step + 1, "noncausal prefix")
            require(frame["truth"]["step"] == expected_step, "truth progression")
            require(frame["observation"]["step"] == expected_step, "observation progression")
            frames.append(frame)
            if envelope["done"]:
                require(expected_step == config.steps, "premature termination")
                break
            envelope = host.advance(envelope["state"])
        require(envelope["done"], "bounded progression did not terminate")
        final = frames[-1]
        detected = final["detector"]["detected_step"]
        adapted = final["candidates"]["adaptation_step"]
        recovered = final["horizon"]["recovery_step"]
        require(config.shift_step <= detected < adapted < recovered <= config.steps, "missing ordered detection/adaptation/recovery")
        require(final["horizon"]["restored"], "horizon not restored")
    finally:
        host.close()
    host.close()
    rejected = False
    try:
        host.advance(envelope["state"])
    except RuntimeError as error:
        rejected = "closed" in str(error)
    require(rejected, "use after close accepted")
    failed_host = module.SemaShowcase(args.pilot_root)
    failed_call = False
    try:
        try:
            failed_host.advance({})
        except RuntimeError:
            failed_call = True
    finally:
        failed_host.close()
    require(failed_call, "malformed pilot state accepted")
    failed_host.close()
    journals = set(args.pilot_root.glob(".sema/runs/*/journal.jsonl")) - prior
    require(len(journals) == 2, "unexpected consumer run count")
    snapshots = {journal: journal.read_bytes() for journal in journals}
    outcomes = []
    for contents in snapshots.values():
        rows = [json.loads(line) for line in contents.splitlines()]
        terminal = [row for row in rows if row.get("kind") == "run.end"]
        require(len(terminal) == 1 and rows[-1].get("kind") == "run.end", "missing unique terminal journal")
        outcomes.append(terminal[0]["outcome"])
    require(sorted(outcomes) == ["error", "ok"], "consumer terminal outcomes")
    host.close()
    failed_host.close()
    require(all(journal.read_bytes() == data for journal, data in snapshots.items()), "idempotent close mutated journals")
    if args.evidence is not None:
        from dataclasses import asdict
        import hashlib
        args.evidence.mkdir(parents=True, exist_ok=False)
        (args.evidence / "frames.json").write_text(json.dumps(frames, sort_keys=True) + "\n")
        (args.evidence / "config.json").write_text(json.dumps(asdict(config), sort_keys=True) + "\n")
        (args.evidence / "closed-journals.json").write_text(json.dumps({str(path.relative_to(args.pilot_root)): hashlib.sha256(data).hexdigest() for path, data in snapshots.items()}, sort_keys=True) + "\n")
    print(json.dumps({"profile": "installed-python-pilot-host", "frames": len(frames), "detection_step": detected, "adaptation_step": adapted, "recovery_step": recovered, "terminal_outcomes": sorted(outcomes)}, sort_keys=True))


if __name__ == "__main__":
    main()
