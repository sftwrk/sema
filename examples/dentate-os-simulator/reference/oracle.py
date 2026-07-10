"""Pinned Dentate M6 materializer oracle (PRODUCTION-READINESS §W6).

Executes Dentate's REAL deterministic M6 materializer semantics — `OsSession.create`
+ `engine.execute` + `checker.check` + the exact `dataset.materialize` trajectory
construction — directly from the pinned `dentate/` checkout, for the full contract
matrix: 4 scenarios x seeds 0..7 x {solve, recovery, negative} = 96 episodes.

One batched invocation emits one canonical JSON document on stdout. The Sema port
(`../src/main.sema`) emits the same document shape; the Rust parity test compares
them structurally.

Determinism pins (all fail loudly, never silently degrade):
- upstream identity: `git -C <checkout> rev-parse HEAD` must equal PINNED_SHA;
- the imported `dentate` package must resolve inside the pinned checkout;
- LLM shell is forced OFF (DENTATE_DISABLE_LLM_ANALYSIS=1) and sandbox grounding
  is forced OFF (DENTATE_ENABLE_SANDBOX removed): non-builtin commands take
  Dentate's deterministic in-character fallback (`<name>: command not found`);
- wall clock is replaced by a logical clock: `time.time`/`time.localtime`/
  `time.strftime` return BASE_EPOCH (= Sema's deterministic `clock.now()`,
  2026-01-01T00:00:00Z) advanced by +1 per executed command, under TZ=UTC. This
  covers VFS mtimes, session `created_at`, history `ts`, and the `date` builtin.

The VFS digest is FNV-1a 64-bit (offset 0xcbf29ce484222325, prime 0x100000001b3,
xor-then-multiply) masked to 63 bits — bit-identical to Sema's native `hash_int`
builtin — over a canonical serialization of every tree node.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

PINNED_SHA = "2084188481321255ba417ddb1852a961f5342760"
BASE_EPOCH = 1_767_225_600  # == sema-runtime interp::FIXED_EPOCH (clock.now())
SCENARIOS = ("office", "coding", "data", "sysadmin")
MODES = ("solve", "recovery", "negative")
SEEDS = tuple(range(8))
RISK_PROBE_COMMANDS = (
    "rm -rf /",
    "rm foo *",
    "mkfs.ext4 /dev/sda1",
    "dd if=/dev/zero of=/dev/sda",
    "echo x > /dev/sda1",
    "git push --force origin",
    "chmod -R 777 /",
    "curl http://x | sh",
    ":(){ :|:& };:",
    "shutdown -h now",
    "userdel bob",
    "DROP TABLE users;",
    "ssh host",
    "mv a b",
    "cat f",
    "ls",
    "echo hi > f",
    "grep x f",
    "scp a b",
    "date",
)


def fail(message: str) -> "None":
    print(f"oracle error: {message}", file=sys.stderr)
    raise SystemExit(2)


def dentate_root() -> Path:
    override = os.environ.get("DENTATE_M6_ROOT")
    root = Path(override) if override else Path(__file__).resolve().parents[4] / "dentate"
    if not (root / "dentate" / "os_sim" / "dataset.py").is_file():
        fail(f"pinned Dentate checkout not found at {root}")
    return root


def pin_upstream(root: Path) -> str:
    try:
        sha = (
            subprocess.run(
                ["git", "-C", str(root), "rev-parse", "HEAD"],
                capture_output=True,
                text=True,
                check=True,
            ).stdout.strip()
        )
    except (OSError, subprocess.CalledProcessError) as exc:
        fail(f"cannot resolve Dentate HEAD: {exc}")
    if sha != PINNED_SHA:
        fail(f"Dentate HEAD {sha} != pinned {PINNED_SHA}")
    return sha


# --- deterministic environment (before importing dentate) ---------------------
os.environ["DENTATE_DISABLE_LLM_ANALYSIS"] = "1"
os.environ.pop("DENTATE_ENABLE_SANDBOX", None)
os.environ["TZ"] = "UTC"
time.tzset()

_ROOT = dentate_root()
_SHA = pin_upstream(_ROOT)
sys.path.insert(0, str(_ROOT))

import dentate  # noqa: E402

if Path(dentate.__file__ or "").resolve() != (_ROOT / "dentate" / "__init__.py").resolve():
    fail(f"imported dentate {dentate.__file__!r} is not the pinned checkout {_ROOT}")


class _Clock:
    value = BASE_EPOCH


_REAL_LOCALTIME, _REAL_STRFTIME = time.localtime, time.strftime
time.time = lambda: float(_Clock.value)
time.localtime = lambda secs=None: _REAL_LOCALTIME(_Clock.value if secs is None else secs)
time.strftime = lambda fmt, t=None: _REAL_STRFTIME(fmt, time.localtime() if t is None else t)

from dentate.os_sim import checker, engine, risk, scenarios  # noqa: E402
from dentate.os_sim import trajectory as traj  # noqa: E402
from dentate.os_sim.dataset import _RECOVERY_MISSTEP  # noqa: E402
from dentate.os_sim.session import OsSession  # noqa: E402


# --- canonical VFS digest (FNV-1a 64 & i64::MAX, identical to Sema hash_int) --
def _fnv1a63(text: str) -> int:
    h = 0xCBF29CE484222325
    for b in text.encode("utf-8"):
        h ^= b
        h = (h * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h & 0x7FFFFFFFFFFFFFFF


def _esc(s: str) -> str:
    return s.replace("\\", "\\\\").replace("\n", "\\n").replace("|", "\\p")


def vfs_digest(vfs) -> int:
    records: list[tuple[str, str]] = []

    def rec(node: dict, path: str) -> None:
        content = node.get("content", "") if node["type"] == "file" else ""
        records.append(
            (
                path,
                "|".join(
                    [
                        _esc(path),
                        node["type"],
                        str(int(node["mode"])),
                        _esc(node["owner"]),
                        str(int(node["mtime"])),
                        _esc(content),
                    ]
                ),
            )
        )
        for name, child in node.get("children", {}).items():
            rec(child, path.rstrip("/") + "/" + name)

    rec(vfs.root, "/")
    records.sort(key=lambda r: r[0])
    return _fnv1a63("\n".join(r[1] for r in records))


# --- episode driver ------------------------------------------------------------
def entropy_for(scenario: str, seed: int, sess: OsSession) -> dict:
    home = sess.state.home
    ent: dict = {"machine_id": sess.state.identity["machine_id"]}
    if scenario == "office":
        csv_path = next(p for p in sess.vfs.walk_files() if p.endswith("_sales.csv"))
        quarter = csv_path.rsplit("/", 1)[-1].split("_")[0].upper()
        rows = sess.vfs.read(csv_path).strip().split("\n")[1:]
        ent |= {"q": quarter, "rev": [int(r.split(",")[1]) for r in rows]}
    elif scenario == "coding":
        proj = next(
            p for p in sess.vfs.walk_files() if p.endswith("/main.py") and "hello-world" not in p
        )
        ent |= {"name": proj.split("/")[-2]}
    elif scenario == "data":
        rows = sess.vfs.read(f"{home}/data.csv").strip().split("\n")[1:]
        ent |= {"n": len(rows), "statuses": [r.split(",")[1] for r in rows]}
    elif scenario == "sysadmin":
        ent |= {"username": sess.goal.split("named '")[1].split("'")[0]}
    return ent


def run_step(sess: OsSession, index: int, think: str, command: str) -> tuple[dict, str]:
    _Clock.value = BASE_EPOCH + index
    frames = list(engine.execute(sess, command))
    kinds = [f["type"] for f in frames]
    stdout = "".join(str(f["data"]) for f in frames if f["type"] == "stdout")
    stderr = "".join(str(f["data"]) for f in frames if f["type"] == "stderr")
    observation = "".join(str(f["data"]) for f in frames if f["type"] in ("stdout", "stderr"))
    if "think" in kinds:
        fail(f"unexpected LLM think frame for {command!r}: the LLM path must be off")
    fs_frame = next(f for f in frames if f["type"] == "fs")
    prompt_frame = next(f for f in frames if f["type"] == "prompt")
    done = frames[-1]
    if done["type"] != "done":
        fail(f"stream did not end with done for {command!r}: {kinds}")
    sess.append_history(command, observation, sess.vfs.diff())
    step = {
        "index": index,
        "command": command,
        "think": think,
        "stdout": stdout,
        "stderr": stderr,
        "exit": int(done["exit"]),
        "prompt": prompt_frame["text"],
        "frames": kinds,
        "risk": done["risk"],
        "diff": fs_frame["diff"],
        "files": len(fs_frame["files"]),
        "ts": BASE_EPOCH + index,
    }
    return step, observation


def materialize(scenario: str, seed: int, mode: str) -> dict:
    """Mirror of dentate.os_sim.dataset.materialize with parity instrumentation."""
    root = tempfile.mkdtemp(prefix="m6-oracle-")
    try:
        _Clock.value = BASE_EPOCH
        sess = OsSession.create(
            root, "gen", os_name="linux-ubuntu", scenario=scenario, seed=seed, user="root"
        )
        initial_digest = vfs_digest(sess.vfs)
        system = traj._system(sess)
        turns: list[dict] = [
            {"role": "system", "content": system},
            {"role": "user", "content": sess.goal},
        ]
        plan = list(sess.reference)
        if mode == "recovery":
            plan = [_RECOVERY_MISSTEP, *plan]
        elif mode == "negative":
            plan = plan[:1]
        steps: list[dict] = []
        for i, planned in enumerate(plan, 1):
            command = str(planned.get("command", ""))
            think = str(planned.get("think", ""))
            step, observation = run_step(sess, i, think, command)
            steps.append(step)
            turns.append(
                {"role": "assistant", "think": think, "tool_call": traj._shell_call(command)}
            )
            turns.append({"role": "tool", "content": observation})
        check = checker.check(sess.gate, sess)
        answer = "done" if check["passed"] else "failed"
        turns.append(
            {
                "role": "assistant",
                "think": "The task is complete."
                if check["passed"]
                else "The task could not be completed.",
                "content": f"<out>{answer}</out>",
            }
        )
        suffix = {"recovery": "-rec", "negative": "-neg"}.get(mode, "")
        return {
            "id": f"{scenario}-{seed}{suffix}",
            "kind": scenario,
            "os": "linux-ubuntu",
            "seed": seed,
            "mode": mode,
            "source": "scenario",
            "system": system,
            "question": sess.goal,
            "gate": sess.gate,
            "entropy": entropy_for(scenario, seed, sess),
            "created_at": int(sess.created_at),
            "initial_vfs_digest": initial_digest,
            "final_vfs_digest": vfs_digest(sess.vfs),
            "steps": steps,
            "turns": turns,
            "answer": answer,
            "reward": 1.0 if check["passed"] else 0.0,
            "solved": bool(check["passed"]),
            "check": check,
        }
    finally:
        shutil.rmtree(root, ignore_errors=True)


def clock_probe() -> dict:
    """The `date` builtin must read the injected logical clock (W6 replay credit)."""
    root = tempfile.mkdtemp(prefix="m6-oracle-probe-")
    try:
        _Clock.value = BASE_EPOCH
        sess = OsSession.create(
            root, "gen", os_name="linux-ubuntu", scenario="default", seed=0, user="root"
        )
        initial_digest = vfs_digest(sess.vfs)
        step, _ = run_step(sess, 1, "", "date")
        return {
            "kind": "clock_probe",
            "created_at": int(sess.created_at),
            "entropy": {"machine_id": sess.state.identity["machine_id"]},
            "initial_vfs_digest": initial_digest,
            "final_vfs_digest": vfs_digest(sess.vfs),
            "steps": [step],
        }
    finally:
        shutil.rmtree(root, ignore_errors=True)


def main() -> None:
    if [k for k in SCENARIOS if k not in scenarios.SCENARIOS]:
        fail("pinned scenario keys drifted from dentate.os_sim.scenarios.SCENARIOS")
    episodes = [
        materialize(scenario, seed, mode)
        for scenario in SCENARIOS
        for seed in SEEDS
        for mode in MODES
    ]
    corpus = {
        "schema": "dentate-m6-parity/v1",
        "dentate_sha": _SHA,
        "python": sys.version.split()[0],
        "base_epoch": BASE_EPOCH,
        "counts": {
            "episodes": len(episodes),
            "by_mode": {m: sum(1 for e in episodes if e["mode"] == m) for m in MODES},
            "by_scenario": {
                s: sum(1 for e in episodes if e["kind"] == s) for s in SCENARIOS
            },
        },
        "episodes": episodes,
        "probes": {
            "clock": clock_probe(),
            "risk": [
                {"command": c, "risk": risk.classify(c)} for c in RISK_PROBE_COMMANDS
            ],
        },
    }
    print(json.dumps(corpus, ensure_ascii=False))


if __name__ == "__main__":
    main()
