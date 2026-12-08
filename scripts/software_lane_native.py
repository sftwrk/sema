#!/usr/bin/env python3
"""Native software lane producers and independent content validators.

Preparation artifact: not installed or exercised. Common receipt layer must bind
required_inputs(), settings paths, compiled subjects and every work artifact.
No operational biology, automotive, production Lean or platform certification is
implied. Performance is evidence consumption, never an incidental benchmark run.
"""
from __future__ import annotations

import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import time
import urllib.error
import urllib.request

LANES = {
    "quarks-upstream-oracle": "quarks-workflow-engine",
    "lean-development": "lean-theorems",
    "graphrag-serving": "graphrag",
    "magna-live": "magna-ev-digital-twin",
    "biology-live-atomic": "biological-computer",
    "biology-calibration": "biological-computer",
    "biology-decode": "biological-computer",
    "runtime-tracing-v3-performance": None,
    "scientific-modular-performance": None,
}
PIN = "6ee2b2c9745e44a5fd3fdeb5209fea87561ba457"
SCENARIOS = ["happy_path", "redrive_after_invalidation", "snapshot_restart_rehydrate", "best_effort_budget_exhausted", "best_effort_no_target"]
QUARKS_TESTS = ["default_profile_matches_the_executed_pinned_upstream_engine", "snapshot_restart_rehydrates_without_duplicating_committed_phases", "strict_profile_fails_closed_where_upstream_settles_best_effort", "durable_checkpoint_fork_replays_the_whole_suite_without_reexecution"]
LEAN_SOURCE = "\n".join([
    "theorem succ_bound (x : Int) (y : Int) : ((x < y) → ((x + 1) ≤ y)) := by omega",
    "theorem div_mod_reconstructs (n : Int) : (((2 * (n / 2)) + (n % 2)) = n) := by omega",
    "theorem nat_is_non_negative (n : Nat) : (n ≥ 0) := by omega",
    "theorem range_is_half_open (n : Int) : (∀ (i : Int), 0 ≤ i → i < n → (i < n)) := by omega",
    "theorem positive_iff_at_least_one (x : Int) : ((x > 0) ↔ (x ≥ 1)) := by omega",
    "theorem product_is_exact : (((7 : Int) * (6 : Int)) = (42 : Int)) := by decide",
])
FALSE_SOURCE = "theorem always_less (x : Int) : (x < x) := by omega"
TRUST_FLAGS = ["accepted", "provenance_verified", "execution_confined", "origin_authenticated", "certificate_replayed"]
LIMITATIONS = ["Software evidence only; not biological validation", "Known fasting silence/upward drift retained", "Known ISR ratio approximately 1.14 is not a tuned acceptance band", "Historical calibration is not newly measured live science", "Zn-free structural window; 10 ps preparation is not an equilibrated ensemble"]
SETTINGS = {
    "quarks-upstream-oracle": {"quarks_root", "quarks_python", "quarks_test_binary", "quarks_environment_lock"},
    "lean-development": {"lean"},
    "graphrag-serving": set(),
    "magna-live": set(),
    "biology-live-atomic": {"biology_python", "atomic_assets", "atomic_asset_manifest", "md_platform_file"},
    "biology-calibration": set(),
    "biology-decode": {"frame", "frame_producer_evidence"},
    "runtime-tracing-v3-performance": {"runtime_attempts", "legacy_v2_results", "python", "runtime_subjects", "native_identity_module"},
    "scientific-modular-performance": {"scientific_bundles", "native_identity_module"},
}

class Incomplete(RuntimeError):
    """Missing prerequisite, invalid evidence, or bounded incomplete execution."""


def require(condition, message):
    if not condition:
        raise Incomplete(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def file_sha(path):
    return digest(Path(path).read_bytes())


def load(path):
    def unique(pairs):
        out = {}
        for key, value in pairs:
            require(key not in out, f"duplicate JSON key {key}")
            out[key] = value
        return out
    def bad(value):
        raise Incomplete(f"nonfinite JSON value: {value}")
    return json.loads(Path(path).read_text(), object_pairs_hook=unique, parse_constant=bad)


def save(path, value):
    Path(path).write_text(json.dumps(value, sort_keys=True, indent=2, allow_nan=False) + "\n")


def checked_settings(lane, settings):
    require(lane in LANES, f"unknown native lane {lane}")
    require(set(settings) == SETTINGS[lane], f"{lane} requires exactly {sorted(SETTINGS[lane])}")
    for key, value in settings.items():
        require(isinstance(value, str) and Path(value).is_absolute() and Path(value).exists(), f"missing absolute input path: {key}")


def _quarks_inputs(root):
    """Inventory upstream source without traversing private VCS or bytecode data."""
    for child in sorted(root.iterdir()):
        if child.name in {".git", "__pycache__"}:
            continue
        yield child
        if child.is_dir() and not child.is_symlink():
            yield from _quarks_inputs(child)


def required_inputs(lane, root, settings):
    """Exact files to bind, in addition to common compiler/source/tool identity.

    Returns repository-relative source files and absolute external settings files.
    Directory settings are recursively enumerated, without symlinks, at admission.
    Compiled test executable is a subject, not source identity inferred from name.
    """
    checked_settings(lane, settings)
    root = Path(root)
    files = {"scripts/examples-manifest.json", "scripts/software_lane_native.py"}
    project = LANES[lane]
    if project:
        entry = next(e for e in load(root / "scripts/examples-manifest.json")["entries"] if e["id"] == project)
        for field in ("source", "metadata", "data"):
            files.update(str(Path(entry["project"]) / name) for name in entry[field])
    if lane == "quarks-upstream-oracle":
        files.update(["crates/sema-runtime/tests/quarks_workflow_parity.rs", "crates/sema-runtime/tests/common/mod.rs", "examples/quarks-workflow-engine/oracle/quarks_upstream_oracle.py"])
    if lane.startswith("biology"):
        files.update(["examples/biological-computer/atomic_bridge.py", "examples/biological-computer/pyproject.toml", "examples/biological-computer/uv.lock", "crates/sema-physics/src/frame.rs"])
    if "performance" in lane:
        directories = ["benchmarks/runtime-tracing"]
        if lane == "scientific-modular-performance":
            directories += ["benchmarks/scientific-modular"]
        for directory in directories:
            files.update(str(p.relative_to(root)) for p in (root / directory).rglob("*") if p.is_file() and not set(p.parts).intersection({"results", "__pycache__", ".sema"}))
    external = []
    for key, value in settings.items():
        path = Path(value)
        admitted_tool_link = key in {"quarks_python", "biology_python", "python", "lean"} and path.is_symlink() and path.is_file()
        require(not path.is_symlink() or admitted_tool_link, f"symlink input requires explicit canonical admission: {path}")
        paths = _quarks_inputs(path) if key == "quarks_root" and path.is_dir() else path.rglob("*") if path.is_dir() else [path]
        for child in paths:
            require(not child.is_symlink() or (admitted_tool_link and child == path), f"symlink input requires explicit canonical admission: {child}")
            if child.is_file():
                external.append(str(child))
    return {"source_files": sorted(files), "external_files": sorted(set(external)), "compiled_subject_settings": [k for k in ("quarks_test_binary", "lean", "quarks_python", "biology_python", "python") if k in settings]}


def safe_copy(source, target):
    source, target = Path(source), Path(target)
    require(not source.is_symlink(), f"refusing symlink artifact {source}")
    if source.is_dir():
        target.mkdir(parents=True)
        for child in sorted(source.iterdir()):
            safe_copy(child, target / child.name)
    else:
        require(source.is_file(), f"missing regular input {source}")
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)


def project_copy(lane, root, work):
    entry = next(e for e in load(root / "scripts/examples-manifest.json")["entries"] if e["id"] == LANES[lane])
    target = work / "project"
    target.mkdir()
    for name in sorted(set(entry["source"] + entry["metadata"] + entry["data"])):
        safe_copy(root / entry["project"] / name, target / name)
    return target


def environment(work):
    # Deliberately do not inherit model/provider tokens, semantic overrides,
    # shell startup files, global Python path, or allow-missing switches.
    env = {k: os.environ[k] for k in ("PATH", "SYSTEMROOT", "WINDIR", "HOME") if k in os.environ}
    tmp = work / "tmp"
    tmp.mkdir(exist_ok=True)
    env.update({"TMPDIR": str(tmp), "TEMP": str(tmp), "TMP": str(tmp), "SEMA_STRICT": "1", "SEMA_VM": "0", "PYTHONNOUSERSITE": "1", "PYTHONDONTWRITEBYTECODE": "1"})
    return env


def terminate(child):
    # POSIX only: never inspect/kill unrelated listeners or arbitrary PIDs.
    require(child.pid != 42523, "refusing reserved unowned PID")
    try:
        os.killpg(child.pid, signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        child.wait(timeout=5)
    except subprocess.TimeoutExpired:
        os.killpg(child.pid, signal.SIGKILL)
        child.wait(timeout=5)
    # A parent may have exited before its descendants; remove its owned group.
    try:
        os.killpg(child.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass


def command(work, label, argv, cwd, env, expected=0):
    require(os.name == "posix", "producer needs owned POSIX process groups; Windows proof must be imported from native owner")
    start = time.time()
    out, err = work / (label + ".stdout"), work / (label + ".stderr")
    with out.open("wb") as stdout, err.open("wb") as stderr:
        child = subprocess.Popen([str(x) for x in argv], cwd=cwd, env=env, stdout=stdout, stderr=stderr, start_new_session=True)
        timed_out = False
        try:
            code = child.wait(timeout=300)
        except subprocess.TimeoutExpired:
            timed_out = True
            code = None
        finally:
            terminate(child)
    record = {"argv": [str(x) for x in argv], "cwd": str(cwd), "pid": child.pid, "started": start, "finished": time.time(), "exit_code": code, "timed_out": timed_out, "stdout": out.name, "stderr": err.name}
    save(work / (label + ".command.json"), record)
    require(not timed_out, f"{label}: incomplete at unchanged 300s command bound; retain logs, do not widen globally")
    require(code == 0 if expected == 0 else code is not None and code > 0, f"{label}: unexpected exit {code}")
    return record


def output_json(work, label):
    lines = (work / (label + ".stdout")).read_text().splitlines()
    values = []
    for line in lines:
        try:
            values.append(json.loads(line))
        except json.JSONDecodeError:
            continue
    require(len(values) == 1, f"{label}: expected exactly one JSON output")
    return values[0]


def _quarks(root, work, binary, settings):
    env = environment(work)
    env.update({"QUARKS_UPSTREAM_DIR": settings["quarks_root"], "QUARKS_ORACLE_PYTHON": settings["quarks_python"]})
    pins = {"pydantic": "2.13.0", "pydantic-settings": "2.14.0", "PyYAML": "6.0.3", "Jinja2": "3.1.6", "structlog": "25.5.0", "pydantic-ai-slim": "1.14.1"}
    code = "import importlib.metadata,json,platform; print(json.dumps({'python':platform.python_version(),'packages':{n:importlib.metadata.version(n) for n in " + repr(list(pins)) + "}}))"
    command(work, "quarks-environment", [settings["quarks_python"], "-I", "-c", code], work, env)
    observed = output_json(work, "quarks-environment")
    require(observed == {"python": "3.14.7", "packages": pins}, "Quarks interpreter/dependency pins mismatch")
    command(work, "oracle", [settings["quarks_python"], root / "examples/quarks-workflow-engine/oracle/quarks_upstream_oracle.py", "--quarks-root", settings["quarks_root"]], work, env)
    for index, test in enumerate(QUARKS_TESTS):
        command(work, f"quarks-{index}", [settings["quarks_test_binary"], "--exact", test, "--nocapture", "--test-threads=1"], work, env)
    return {"kind": "quarks", "tests": QUARKS_TESTS, "replay_leaves": 133}


def _lean(root, work, binary, settings):
    project = project_copy("lean-development", root, work)
    env = environment(work)
    require(Path(settings["lean"]).name == "lean", "Lean executable must retain its actual lean basename")
    env["PATH"] = str(Path(settings["lean"]).parent) + os.pathsep + env.get("PATH", "")
    command(work, "development", [binary, "run", project, "--", "--profile", "development"], project, env)
    command(work, "hermetic", [binary, "run", project], project, env)
    command(work, "gold", [binary, "assure", project, "--grade", "gold"], project, env)
    return {"kind": "lean", "development": output_json(work, "development"), "hermetic": output_json(work, "hermetic")}


class HTTPRun:
    def __init__(self, lane, root, work, binary, settings):
        self.work, self.rows = work, []
        self.project = project_copy(lane, root, work)
        env = environment(work)
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1", 0))
            self.port = reservation.getsockname()[1]
        require(self.port != 8790, "reserved unowned service port")
        if lane == "biology-live-atomic":
            platform = Path(settings["md_platform_file"]).read_text().strip()
            require(platform in {"OpenCL", "CPU"}, "explicit real OpenCL or CPU required")
            env["SEMA_MD_PLATFORM"] = platform
            config = self.project / "sema.toml"
            text = config.read_text()
            require(text.count('bin = ".venv/bin/python"') == 1, "biology Python config changed")
            config.write_text(text.replace('bin = ".venv/bin/python"', "bin = " + json.dumps(settings["biology_python"])))
            admitted = load(settings["atomic_asset_manifest"])
            require(set(admitted) == {"3W7Y.pdb", "6S34.pdb1", "1MSO.pdb1"}, "exact public PDB manifest required")
            for name, sha in admitted.items():
                source = Path(settings["atomic_assets"]) / name
                require(file_sha(source) == sha, f"PDB asset digest mismatch {name}")
                safe_copy(source, self.project / ".atomic-cache" / name)
        argv = [str(binary), "run", str(self.project)]
        if lane == "graphrag-serving":
            env.update({"SEMA_SERVE": "1", "SEMA_PORT": str(self.port)})
        else:
            argv += ["--", "--live", "--port", str(self.port)]
        require(os.name == "posix", "live producer requires owned POSIX process group")
        self.stdout = (work / "server.stdout").open("wb")
        self.stderr = (work / "server.stderr").open("wb")
        self.child = subprocess.Popen(argv, cwd=self.project, env=env, stdout=self.stdout, stderr=self.stderr, start_new_session=True)
        self.started = time.time()
        self.deadline = time.monotonic() + 300
        self.record = {"argv": argv, "cwd": str(self.project), "stdout": "server.stdout", "stderr": "server.stderr", "pid": self.child.pid, "port": self.port, "started": self.started}

    def request(self, name, path, body=None, raw=False):
        require(time.monotonic() < self.deadline, "live lane exceeded unchanged 300s bound")
        require(self.child.poll() is None, "owned HTTP server exited")
        data = None if body is None else (body if isinstance(body, bytes) else json.dumps(body).encode())
        request = urllib.request.Request(f"http://127.0.0.1:{self.port}" + path, data=data, headers={"Content-Type": "application/json"})
        try:
            response = urllib.request.urlopen(request, timeout=min(20, max(0.1, self.deadline - time.monotonic())))
        except urllib.error.HTTPError as error:
            response = error
        with response:
            payload = response.read(16 * 1024 * 1024 + 1)
            require(len(payload) <= 16 * 1024 * 1024, "oversized live response")
            row = {"name": name, "path": path, "method": request.get_method(), "request": None if data is None else data.decode(), "status": response.status, "response": name + ".response", "sha256": digest(payload)}
        (self.work / row["response"]).write_bytes(payload)
        self.rows.append(row)
        save(self.work / "http.json", self.rows)
        return row["status"], payload if raw else json.loads(payload)

    def ready(self, path):
        until = min(self.deadline, time.monotonic() + 120)
        while time.monotonic() < until:
            try:
                status, body = self.request("ready", path)
                require(status == 200, "readiness endpoint failed")
                return body
            except (urllib.error.URLError, ConnectionError, TimeoutError):
                time.sleep(0.1)
        raise Incomplete("owned server readiness deadline expired")

    def close(self):
        terminate(self.child)
        self.stdout.close()
        self.stderr.close()
        with socket.socket() as probe:
            probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            try:
                probe.bind(("127.0.0.1", self.port))
            except OSError as error:
                raise Incomplete("owned service port not released") from error
        self.record.update({"finished": time.time(), "exit_code": self.child.returncode, "port_rebind": self.port})
        save(self.work / "server.command.json", self.record)


def _live(lane, root, work, binary, settings):
    run = HTTPRun(lane, root, work, binary, settings)
    try:
        if lane == "graphrag-serving":
            run.ready("/search?q=graph")
            run.request("query", "/query?q=graph")
            run.request("search", "/search?q=graph")
            run.request("malformed", "/query")
        elif lane == "magna-live":
            run.ready("/api/sema/health")
            _, status = run.request("status", "/api/sema/status")
            step = {"generation": status["generation"], "sequence": status["sequence"] + 1, "state_version": status["state_version"], "dt_s": 0.05, "throttle": 0.4, "brake": 0.0, "steering": 0.0, "wind_mps": 0.0, "wind_yaw_deg": 0.0}
            run.request("bad-control", "/api/sema/step", {**step, "throttle": 2.0})
            run.request("step", "/api/sema/step", step)
            run.request("stale-step", "/api/sema/step", step)
            run.request("malformed", "/api/sema/step", b"{")
            run.request("reset", "/api/sema/reset", {})
            run.request("after-reset", "/api/sema/status")
        else:
            _biology_http(run)
    finally:
        run.close()
    return {"kind": "http", "requests": "http.json", "lifecycle": "server.command.json", "limitations": LIMITATIONS if lane.startswith("biology") else []}


def _biology_http(run):
    run.ready("/api/scene")
    control = lambda name, body: run.request(name, "/api/control", body)
    control("pause", {"action": "pause"})
    for name, body in [("bad-action", {"action": "bad"}), ("bad-rate", {"action": "rate", "level": "atomic", "rate": -1}), ("bad-focus", {"action": "focus", "level": "atomic", "entity": -1})]:
        control(name, body)
    run.request("malformed", "/api/control", b"{")
    for level in ("cell", "molecular", "atomic"):
        control("focus-" + level, {"action": "focus", "level": level})
    # Exercise cancellation during real preparation before reusing this session.
    control("cancel-preparation", {"action": "cancel_atomic"})
    control("refocus", {"action": "focus", "level": "atomic"})
    previous, last_progress = None, time.monotonic()
    serial = 0
    while True:
        serial += 1
        _, observed = run.request(f"prepare-{serial}", "/api/observe")
        atom = observed["levels"]["atomic"]
        require(atom["status"] not in {"failed", "stopped"}, f"real atomic preparation failed: {atom}")
        progress = (atom["generation"], atom.get("info", {}).get("preparation_phase"), atom.get("sample", {}).get("step"))
        if progress != previous:
            previous, last_progress = progress, time.monotonic()
        require(time.monotonic() - last_progress < 120, "atomic preparation made no progress for 120s")
        if atom.get("sample"):
            break
        time.sleep(0.1)
    run.request("topology", "/api/topology/atomic")
    run.request("held-before", "/api/observe")
    run.request("frame-before", "/api/frame", raw=True)
    control("resume", {"action": "resume"})
    time.sleep(1)
    control("pause-after-motion", {"action": "pause"})
    run.request("frame-after", "/api/frame", raw=True)
    run.request("held-after", "/api/observe")
    control("parent-return", {"action": "focus", "level": "molecular"})
    control("reuse", {"action": "focus", "level": "atomic"})
    run.request("reused", "/api/observe")
    control("cancel", {"action": "cancel_atomic"})
    run.request("cancelled", "/api/topology/atomic")
    control("stop", {"action": "stop"})
    run.request("stopped", "/api/observe")


def frame_records(raw):
    """Independent little-endian frame/header/channel decoder; native decoder also runs."""
    if raw[:4] == b"SEPM":
        require(len(raw) >= 16, "truncated bundle")
        version, _, count, length = struct.unpack_from("<HHII", raw, 4)
        require(version == 1 and length == len(raw), "bundle identity mismatch")
        offset, records = 16, []
        for _ in range(count):
            require(offset + 64 <= len(raw), "truncated bundled frame")
            size = struct.unpack_from("<I", raw, offset + 20)[0]
            require(size >= 64 and offset + size <= len(raw), "invalid frame length")
            records.extend(frame_records(raw[offset:offset + size]))
            offset += (size + 7) // 8 * 8
        require(offset == len(raw), "bundle trailing bytes")
        return records
    require(len(raw) >= 64 and raw[:4] == b"SEPF", "not a real SEPF frame")
    version, kind = struct.unpack_from("<HB", raw, 4)
    schema, frame_id, length, step, t, dt, count, channels, metas = struct.unpack_from("<QIIQddIHH", raw, 8)
    require(version == 1 and kind in (1, 2, 3) and length == len(raw) and math.isfinite(t) and t >= 0 and count > 0, "invalid frame header")
    offset = 64
    def text():
        nonlocal offset
        require(offset < len(raw), "truncated frame name")
        n = raw[offset]
        offset += 1
        value = raw[offset:offset+n].decode("utf-8")
        require(len(raw[offset:offset+n]) == n, "truncated name")
        offset += n
        return value
    meta = {}
    for _ in range(metas):
        name = text()
        require(name not in meta and offset + 8 <= len(raw), "duplicate/truncated metadata")
        meta[name] = struct.unpack_from("<d", raw, offset)[0]
        offset += 8
    content = {}
    for _ in range(channels):
        name, unit = text(), text()
        code, rank = struct.unpack_from("<BB", raw, offset)
        offset += 2
        require(code in (1, 2, 3, 4, 5), "invalid channel type")
        shape = struct.unpack_from("<" + "I" * rank, raw, offset)
        offset += rank * 4
        start, size = struct.unpack_from("<II", raw, offset)
        offset += 8
        require(size == math.prod(shape) * {1:1, 2:2, 3:4, 4:4, 5:8}[code] and start + size <= len(raw), "channel bounds mismatch")
        require(name not in content, "duplicate frame channel")
        data = raw[start:start+size]
        content[name] = {"sha256": digest(data), "shape": list(shape), "unit": unit, "values": list(struct.unpack("<" + {1:"B", 2:"H", 3:"I", 4:"f", 5:"d"}[code] * math.prod(shape), data))}
    return [{"kind": {1:"particles", 2:"network", 3:"field"}[kind], "stream_id": meta.get("stream_id"), "count": count, "t_s": t, "step": step, "frame_id": frame_id, "schema": schema, "meta": meta, "channels": content, "sha256": digest(raw)}]


def _calibration(root, work, binary, settings):
    project = project_copy("biology-calibration", root, work)
    env = environment(work)
    names = [("wave", ["--calibrate-wave", "30.0"], ["wave_g30.0.json"]), ("dose", ["--calibrate-dose"], ["dose_response.json"]), ("state", ["--calibrate-state"], ["fixed_point_state.json", "reference_state.json"])]
    outputs = {}
    for label, args, files in names:
        for name in files:
            path = project / "data/calibration" / name
            if path.exists():
                path.unlink()  # Only owned copy; historical bytes cannot become new evidence.
        record = command(work, label, [binary, "run", project, "--", *args], project, env)
        for name in files:
            path = project / "data/calibration" / name
            require(path.is_file(), f"calibration did not produce {name}")
            outputs[name] = {"path": str(path.relative_to(work)), "command": label + ".command.json"}
    return {"kind": "calibration", "outputs": outputs, "limitations": LIMITATIONS}


def _decode(root, work, binary, settings):
    project = project_copy("biology-decode", root, work)
    safe_copy(settings["frame"], work / "actual-frame.sepf")
    safe_copy(settings["frame_producer_evidence"], work / "frame-producer-evidence.json")
    env = environment(work)
    command(work, "decode", [binary, "run", project, "--", "--decode-file", work / "actual-frame.sepf"], project, env)
    (work / "malformed.sepf").write_bytes((work / "actual-frame.sepf").read_bytes()[:-1])
    command(work, "reject", [binary, "run", project, "--", "--decode-file", work / "malformed.sepf"], project, env, expected=1)
    return {"kind": "decode", "frame": "actual-frame.sepf", "producer": "frame-producer-evidence.json"}


def module(path, name):
    spec = importlib.util.spec_from_file_location(name, path)
    result = importlib.util.module_from_spec(spec)
    sys.modules[name] = result
    spec.loader.exec_module(result)
    return result


def _performance(lane, root, work, binary, settings):
    if lane == "runtime-tracing-v3-performance":
        safe_copy(settings["runtime_attempts"], work / "attempts")
        safe_copy(settings["legacy_v2_results"], work / "legacy-v2.json")
        safe_copy(settings["runtime_subjects"], work / "runtime-subjects")
        return {"kind": "runtime-performance", "attempts": "attempts", "legacy": "legacy-v2.json", "subjects": "runtime-subjects"}
    safe_copy(settings["scientific_bundles"], work / "scientific")
    return {"kind": "scientific-performance", "bundles": "scientific"}


def produce(lane, root: Path, work: Path, binary: Path, settings: dict) -> dict:
    checked_settings(lane, settings)
    root, work, binary = root.resolve(), work.resolve(), binary.resolve()
    require(work.is_dir() and not any(work.iterdir()), "lane work must be fresh, empty and owned")
    require(not work.is_relative_to(root), "lane work must be outside source tree")
    if lane == "quarks-upstream-oracle":
        proof = _quarks(root, work, binary, settings)
    elif lane == "lean-development":
        proof = _lean(root, work, binary, settings)
    elif lane in {"graphrag-serving", "magna-live", "biology-live-atomic"}:
        proof = _live(lane, root, work, binary, settings)
    elif lane == "biology-calibration":
        proof = _calibration(root, work, binary, settings)
    elif lane == "biology-decode":
        proof = _decode(root, work, binary, settings)
    else:
        proof = _performance(lane, root, work, binary, settings)
    # Retain exact artifact bytes, not a caller-supplied pass bit.
    proof["artifacts"] = {str(p.relative_to(work)): file_sha(p) for p in sorted(work.rglob("*")) if p.is_file()}
    validate(lane, root, work, binary, settings, proof)
    return proof


def _artifact(work, reference):
    path = work / reference
    require(not Path(reference).is_absolute() and ".." not in Path(reference).parts and path.resolve().is_relative_to(work.resolve()) and not path.is_symlink() and path.is_file(), f"unsafe/missing artifact {reference}")
    return path


def _command_check(work, label, argv=None, nonzero=False, *, cwd=None):
    record = load(_artifact(work, label + ".command.json"))
    require(record["timed_out"] is False and record["finished"] >= record["started"] and record["finished"] - record["started"] <= 311, f"incomplete command {label}")
    require(record["exit_code"] > 0 if nonzero else record["exit_code"] == 0, f"bad exit for {label}")
    if argv is not None:
        require(record["argv"] == [str(x) for x in argv], f"wrong argv for {label}")
    if cwd is not None:
        require(record["cwd"] == str(cwd), f"wrong cwd for {label}")
    return record


def _validate_quarks(root, work, settings, proof, recorded_work):
    require(proof["tests"] == QUARKS_TESTS and proof["replay_leaves"] == 133, "Quarks coverage mismatch")
    environment_record = _command_check(work, "quarks-environment", cwd=recorded_work)
    require(environment_record["argv"][:3] == [settings["quarks_python"], "-I", "-c"], "wrong Quarks environment interpreter")
    pins = {"pydantic": "2.13.0", "pydantic-settings": "2.14.0", "PyYAML": "6.0.3", "Jinja2": "3.1.6", "structlog": "25.5.0", "pydantic-ai-slim": "1.14.1"}
    require(output_json(work, "quarks-environment") == {"python": "3.14.7", "packages": pins}, "Quarks environment identity mismatch")
    _command_check(work, "oracle", [settings["quarks_python"], root / "examples/quarks-workflow-engine/oracle/quarks_upstream_oracle.py", "--quarks-root", settings["quarks_root"]], cwd=recorded_work)
    rows = [json.loads(line) for line in (work / "oracle.stdout").read_text().splitlines()]
    require([row["scenario"] for row in rows] == SCENARIOS, "five genuine upstream scenarios required")
    provenance = (work / "oracle.stderr").read_text()
    require(f'"sha":"{PIN}"' in provenance and '"engine":"quarks-upstream"' in provenance, "upstream engine identity missing")
    for index, test in enumerate(QUARKS_TESTS):
        _command_check(work, f"quarks-{index}", [settings["quarks_test_binary"], "--exact", test, "--nocapture", "--test-threads=1"], cwd=recorded_work)
        text = (work / f"quarks-{index}.stdout").read_text() + (work / f"quarks-{index}.stderr").read_text()
        require(f"test {test} ... ok" in text and "1 passed; 0 failed" in text and "SKIP" not in text, f"test not exercised: {test}")
    return {"upstream": PIN, "scenarios": SCENARIOS, "replayed_agent_leaves": 133, "strict_divergence": "separately exercised"}


def _validate_lean(work, binary, settings, proof, recorded_work):
    for label, args in [("development", ["run", recorded_work / "project", "--", "--profile", "development"]), ("hermetic", ["run", recorded_work / "project"]), ("gold", ["assure", recorded_work / "project", "--grade", "gold"])]:
        _command_check(work, label, [binary, *args], cwd=recorded_work / "project")
    observed = output_json(work, "development")
    require(observed == proof["development"] and observed["declarations_checked"] == 6 and observed["verified"] is False, "Lean six declaration evidence mismatch")
    accepted, rejected = observed["evidence"], observed["rejected"]
    require(accepted["schema"] == rejected["schema"] == "sema.lean-check/v4", "stale Lean evidence")
    require(accepted["status"] == "CheckedUntrusted" and accepted["kernel_checked"] is True and accepted["process_exit_clean"] is True and accepted["check_exit_code"] == accepted["version_exit_code"] == 0, "genuine clean Lean check missing")
    require(accepted["expected_version"] == "4.10.0" and accepted["version"].startswith("Lean (version 4.10.0,"), "wrong Lean version")
    require(accepted["provenance"] == "development-path-executable-not-production-trusted", "development trust profile mismatch")
    require(accepted["source_sha256"] == digest(LEAN_SOURCE.encode()) and accepted["source_bytes"] == len(LEAN_SOURCE.encode()), "six exact declarations changed")
    require(Path(accepted["kernel_path"]).resolve() == Path(settings["lean"]).resolve() and accepted["kernel_sha256"] == file_sha(settings["lean"]), "Lean kernel subject mismatch")
    require(rejected["status"] == "Unknown" and rejected["reason"] == "lean-rejected-source" and rejected["check_exit_code"] > 0 and rejected["kernel_checked"] is False and rejected["process_exit_clean"] is False, "false theorem not genuinely rejected")
    require(rejected["source_sha256"] == digest(FALSE_SOURCE.encode()) and rejected["kernel_sha256"] == accepted["kernel_sha256"] and rejected["kernel_path"] == accepted["kernel_path"], "false theorem kernel/source mismatch")
    require(all(value[field] is False for value in [accepted, rejected] for field in TRUST_FLAGS), "production trust flag asserted")
    hermetic = output_json(work, "hermetic")
    require(hermetic == proof["hermetic"] and hermetic["kernel_status"] == "not-invoked" and hermetic["verified"] is False and hermetic["holding"] == hermetic["concrete_cases"] == 31, "ordinary run is not hermetic")
    return {"status": "CheckedUntrusted", "declarations": 6, "false_theorem_rejected": True, "production_qualification": False}


def _http_rows(lane, work, binary, proof, recorded_work):
    rows = load(_artifact(work, proof["requests"]))
    names = [row["name"] for row in rows]
    require(len(names) == len(set(names)), "duplicate HTTP record")
    parsed = {}
    for row in rows:
        raw = _artifact(work, row["response"]).read_bytes()
        require(digest(raw) == row["sha256"], "HTTP body hash mismatch")
        parsed[row["name"]] = (row, raw if row["name"].startswith("frame-") else json.loads(raw))
    lifecycle = load(_artifact(work, proof["lifecycle"]))
    require(set(lifecycle) == {"argv", "cwd", "stdout", "stderr", "pid", "port", "started", "finished", "exit_code", "port_rebind"}, "unexpected HTTP lifecycle fields")
    require(type(lifecycle["pid"]) is int and lifecycle["pid"] > 0 and lifecycle["pid"] != 42523, "invalid or reserved server PID")
    port = lifecycle["port"]
    require(type(port) is int and 1 <= port <= 65535 and port != 8790 and type(lifecycle["port_rebind"]) is int and lifecycle["port_rebind"] == port, "invalid, reserved or unreleased server port")
    require(type(lifecycle["exit_code"]) is int, "server was not reaped")
    require(all(type(lifecycle[field]) in (int, float) and math.isfinite(lifecycle[field]) for field in ("started", "finished")), "invalid lifecycle timestamps")
    require(0 <= lifecycle["finished"] - lifecycle["started"] <= 311, "unbounded or backwards live session")
    argv = [str(binary), "run", str(recorded_work / "project")]
    if lane != "graphrag-serving":
        argv += ["--", "--live", "--port", str(port)]
    require(lifecycle["argv"] == argv and lifecycle["cwd"] == str(recorded_work / "project"), "HTTP lifecycle is not the source-bound owned command")
    for field in ("stdout", "stderr"):
        reference = "server." + field
        require(lifecycle[field] == reference and reference in proof["artifacts"], "missing actual server log binding")
        _artifact(work, reference)
    return parsed


def _expect(rows, name, status, path, method="GET"):
    require(name in rows, f"missing HTTP scenario {name}")
    row, body = rows[name]
    require(row["status"] == status and row["path"] == path and row["method"] == method, f"wrong HTTP protocol {name}")
    return body


def _validate_http(lane, work, binary, settings, proof, recorded_work):
    rows = _http_rows(lane, work, binary, proof, recorded_work)
    if lane == "graphrag-serving":
        require(set(rows) == {"ready", "query", "search", "malformed"}, "unexpected GraphRAG scenarios")
        query = _expect(rows, "query", 200, "/query?q=graph")
        search = _expect(rows, "search", 200, "/search?q=graph")
        require(query.get("answer") and query.get("sources") and search["query"] == "graph" and search["ids"], "empty GraphRAG success")
        require(_expect(rows, "malformed", 400, "/query")["error"] == "missing q parameter", "malformed GraphRAG query accepted")
        corpus = (work / "project/corpus.txt").read_text().splitlines()
        expected = [i for i, line in enumerate(line for line in corpus if line.strip()) if "graph" in line.lower()]
        require(search["ids"] == expected, "full-text response disagrees with actual admitted corpus")
        return {"query_sources": query["sources"], "search_ids": search["ids"], "owned_port_released": True}
    if lane == "magna-live":
        require(set(rows) == {"ready", "status", "bad-control", "step", "stale-step", "malformed", "reset", "after-reset"}, "unexpected Magna scenarios")
        before = _expect(rows, "status", 200, "/api/sema/status")
        require(before["schema"] == "sema.circuitframe-live-status/v1" and before["backend"] == "Sema" and before["update_hz"] == 20, "wrong Magna protocol")
        stepped = _expect(rows, "step", 200, "/api/sema/step", "POST")
        require(stepped["schema"] == "sema.circuitframe-dynamics-frame/v1", "wrong Magna dynamics schema")
        require(stepped["generation"] == before["generation"] and stepped["sequence"] == before["sequence"] + 1 and stepped["state_version"] == before["state_version"] + 1, "Magna step did not commit the expected state transition")
        before_time, after_time = before["state"]["time_s"], stepped["frame"]["state"]["time_s"]
        require(all(type(value) in (int, float) and math.isfinite(value) for value in (before_time, after_time)) and math.isclose(after_time - before_time, 0.05, rel_tol=0.0, abs_tol=1e-12), "Magna frame time did not advance by the fixed 0.05s step")
        for name, status, error in [("bad-control", 422, "StepInvalid"), ("stale-step", 409, "StateConflict"), ("malformed", 422, "StepInvalid")]:
            body = _expect(rows, name, status, "/api/sema/step", "POST")
            require(body["schema"] == "sema.circuitframe-error/v1" and body["error"] == error, "wrong Magna typed negative")
        _expect(rows, "reset", 200, "/api/sema/reset", "POST")
        after = _expect(rows, "after-reset", 200, "/api/sema/status")
        require(after["generation"] > before["generation"] and after["sequence"] == 0, "Magna reset did not invalidate generation")
        return {"backend": "Sema", "fixed_step_s": 0.05, "physical_validation": False, "owned_port_released": True}
    return _validate_biology(work, rows, settings, proof)


def _validate_biology(work, rows, settings, proof):
    expected = {"ready", "pause", "bad-action", "bad-rate", "bad-focus", "malformed", "focus-cell", "focus-molecular", "focus-atomic", "cancel-preparation", "refocus", "topology", "held-before", "frame-before", "resume", "pause-after-motion", "frame-after", "held-after", "parent-return", "reuse", "reused", "cancel", "cancelled", "stop", "stopped"}
    require(expected <= set(rows) and all(name in expected or re.fullmatch(r"prepare-[1-9][0-9]*", name) for name in rows), "missing/extra biology scenarios")
    for name in ("bad-action", "bad-rate", "bad-focus", "malformed"):
        body = _expect(rows, name, 400, "/api/control", "POST")
        require(isinstance(body, dict) and body, "empty biological typed error")
    for name in ("pause", "focus-cell", "focus-molecular", "focus-atomic", "cancel-preparation", "refocus", "resume", "pause-after-motion", "parent-return", "reuse", "cancel", "stop"):
        _expect(rows, name, 200, "/api/control", "POST")
    before = _expect(rows, "held-before", 200, "/api/observe")
    after = _expect(rows, "held-after", 200, "/api/observe")
    topology = _expect(rows, "topology", 200, "/api/topology/atomic")
    atomic = before["levels"]["atomic"]
    info = atomic["info"]
    require(info["backend"] == "OpenMM" and info["version"].startswith("8.5") and info["platform"] == Path(settings["md_platform_file"]).read_text().strip(), "unadmitted MD backend")
    for key, value in {"timestep_fs": 4.0, "hydrogen_mass_amu": 1.5, "force_field": ["amber14-all.xml", "amber14/tip3p.xml"], "electrostatics": "PME", "solvent": "explicit TIP3P"}.items():
        require(info[key] == value, f"atomic scientific parameters changed: {key}")
    admitted = load(settings["atomic_asset_manifest"])
    require(info["provenance"]["sha256"] in admitted.values(), "MD public asset not admitted")
    ancestry_fields = ("key", "entity", "species", "generation", "cell_entity", "window_generation", "window_entity")
    ancestry = {field: atomic["identity"][field] for field in ancestry_fields}
    require(topology["schema"] == "sema.atomic.topology/v1" and {field: topology["identity"][field] for field in ancestry_fields} == ancestry, "topology ancestry mismatch")
    require(atomic["generation"] > rows["focus-atomic"][1]["applied"]["generation"] if "generation" in rows["focus-atomic"][1].get("applied", {}) else atomic["generation"] >= 3, "preparation cancellation did not invalidate generation")
    for level in ("organism", "islet", "cell", "molecular"):
        first, second = before["levels"][level]["clock"], after["levels"][level]["clock"]
        require(first["t_s"] == second["t_s"] and first["steps"] == second["steps"] and first["requested_rate"] == second["requested_rate"] == 0, f"{level} clock advanced during MD")
    require(before["levels"]["islet"]["field_clock"]["t_s"] == after["levels"]["islet"]["field_clock"]["t_s"], "field clock advanced during MD")
    pairs = []
    for label in ("frame-before", "frame-after"):
        records = frame_records(_expect(rows, label, 200, "/api/frame"))
        atomic_frames = [record for record in records if record["stream_id"] == 1]
        require(len(atomic_frames) == 1, "atomic frame absent/duplicated")
        frame = atomic_frames[0]
        require(frame["kind"] == "particles" and frame["count"] == len(topology["atom_ids"]) == info["stream_atoms"], "atomic frame count mismatch")
        require(frame["channels"]["id"]["values"] == topology["atom_ids"] and frame["channels"]["species"]["values"] == topology["element_numbers"], "topology/frame atom identity mismatch")
        require(frame["meta"]["generation"] == atomic["generation"] and frame["meta"]["entity_id"] == atomic["identity"]["entity"], "stale frame generation/entity")
        pairs.append(frame)
    require(pairs[1]["t_s"] > pairs[0]["t_s"] and pairs[1]["step"] > pairs[0]["step"] and pairs[1]["channels"]["position"]["sha256"] != pairs[0]["channels"]["position"]["sha256"], "MD frames did not genuinely move")
    reused = _expect(rows, "reused", 200, "/api/observe")["levels"]["atomic"]
    require(reused["generation"] == atomic["generation"] and {field: reused["identity"][field] for field in ancestry_fields} == ancestry, "held parent return recreated MD context")
    require(_expect(rows, "cancelled", 200, "/api/topology/atomic")["status"] == "not materialised", "cancelled topology remains exposed")
    require(rows["stop"][1]["applied"]["status"] == "stopped", "MD worker stop/join did not finish")
    require(before["validation"]["historical_calibration"]["status"] == "stored historical measurements, not live proof" and before["validation"]["live_science_bands"]["status"] == "not measured in this session" and before["known_deviations"], "biological limitations relabelled")
    require(proof["limitations"] == LIMITATIONS, "scientific limitations removed")
    return {"backend": info, "frame_hashes": [frame["sha256"] for frame in pairs], "limitations": LIMITATIONS}


def _finite_values(value):
    if isinstance(value, dict):
        return all(_finite_values(item) for item in value.values())
    if isinstance(value, list):
        return all(_finite_values(item) for item in value)
    return not isinstance(value, float) or math.isfinite(value)


def _validate_calibration(work, binary, proof, recorded_work):
    expected = {"wave_g30.0.json", "dose_response.json", "fixed_point_state.json", "reference_state.json"}
    require(set(proof["outputs"]) == expected and proof["limitations"] == LIMITATIONS, "calibration mode/limitation mismatch")
    results = {}
    for name, binding in proof["outputs"].items():
        value = load(_artifact(work, binding["path"]))
        label = Path(binding["command"]).name.removesuffix(".command.json")
        args = {"wave": ["--calibrate-wave", "30.0"], "dose": ["--calibrate-dose"], "state": ["--calibrate-state"]}[label]
        cmd = _command_check(work, label, [binary, "run", recorded_work / "project", "--", *args], cwd=recorded_work / "project")
        require(_finite_values(value) and cmd["started"] - 1 <= value["date_epoch_s"] <= cmd["finished"] + 1, "historical/nonfinite calibration output")
        results[name] = value
    wave, dose = results["wave_g30.0.json"], results["dose_response.json"]
    require(wave["kind"] == "wave" and wave["g_mean_ps"] == 30 and wave["cells"] == 1200 and wave["seed"] == 2026 and wave["simulated_s"] == 900 and wave["after_s"] == 250 and wave["glucose_mm"] == 11.1, "wave protocol changed")
    require(40 <= wave["speed_um_s"] <= 150 and 0.8 <= wave["participation"] <= 1 and wave["network_wall_s"] > 0 and wave["spread_s"] > 0, "wave measured acceptance failed")
    require(math.isclose(wave["speed_um_s"], wave["distance_um"] / wave["spread_s"], rel_tol=1e-9), "wave speed not derived from measured propagation")
    levels = [2.0, 3.0, 5.0, 5.555555555555555, 8.0, 10.0, 11.1, 12.0, 16.7, 20.0, 25.0]
    require(dose["kind"] == "dose_response" and dose["glucose_mm"] == levels and len(dose["fusion_per_min"]) == len(levels), "dose levels changed")
    require(all(rate >= 0 for rate in dose["fusion_per_min"]) and max(dose["fusion_per_min"]) > 0 and 8 <= dose["ec50_mm"] <= 12, "dose response measured acceptance failed")
    for name in ["dose_response.json", "fixed_point_state.json", "reference_state.json"]:
        value = results[name]
        require(value["equilibrate_s"] == 18000 and value["average_s"] == 1800 and value["wall_s"] > 0, "calibration windows changed")
        if name != "dose_response.json":
            require(value["kind"] == name.removesuffix(".json") and value["xi_grid"] == [0.2 + 0.1 * k for k in range(24)] and len(value["states"]) == 24 and all(len(state) == 20 for state in value["states"]) and len(value["fusion_per_min"]) == 24, "state calibration coverage changed")
            require(math.isclose(value["glucose_mm"], 11.1 if name == "reference_state.json" else 100 / 18), "state glucose changed")
    ratio = dose["fusion_per_min"][levels.index(25.0)] / dose["fusion_per_min"][levels.index(20.0)]
    return {"measured_modes": sorted(results), "wave_speed_um_s": wave["speed_um_s"], "ec50_mm": dose["ec50_mm"], "saturation_25_over_20": {"value": ratio, "band": [0.0, 1.1], "pass": ratio <= 1.1, "scope": "known model deviation, not lane acceptance"}, "limitations": LIMITATIONS}


def _validate_decode(work, binary, proof, recorded_work):
    raw = _artifact(work, proof["frame"]).read_bytes()
    producer = load(_artifact(work, proof["producer"]))
    # Common receipt layer must validate this linked producer receipt recursively.
    require(producer.get("schema") == "sema.software-lane-evidence/v1" and producer.get("lane") == "biology-live-atomic", "actual owned producer receipt required; arbitrary frame files inadmissible")
    parent_artifacts = producer.get("proof", {}).get("artifacts", {})
    require(isinstance(parent_artifacts, dict) and digest(raw) in [parent_artifacts.get(name) for name in ("frame-before.response", "frame-after.response")], "frame digest absent from actual producer frame responses")
    _command_check(work, "decode", [binary, "run", recorded_work / "project", "--", "--decode-file", recorded_work / "actual-frame.sepf"], cwd=recorded_work / "project")
    _command_check(work, "reject", [binary, "run", recorded_work / "project", "--", "--decode-file", recorded_work / "malformed.sepf"], nonzero=True, cwd=recorded_work / "project")
    records = frame_records(raw)
    expected = [{key: frame[key] for key in ("kind", "stream_id", "count", "t_s")} for frame in records]
    require(output_json(work, "decode") == expected, "native frame decode differs from independently parsed actual frame")
    negative = (work / "reject.stderr").read_text() + (work / "reject.stdout").read_text()
    require(re.search(r"(?:ValueError|PhysicsError|FrameError)", negative) and "panic" not in negative.lower(), "malformed frame not rejected at typed boundary")
    return {"frame_sha256": digest(raw), "frames": expected, "required_parent_lane": "biology-live-atomic"}


def _validate_runtime(root, work, binary, settings, proof):
    directory = root / "benchmarks/runtime-tracing"
    sys.path.insert(0, str(directory))
    try:
        attempts = module(directory / "attempt_v3.py", "native_attempt_v3")
        consolidation = module(directory / "consolidate_v3.py", "native_consolidate_v3")
        policy_module = module(directory / "validate_policy_v3.py", "native_policy_v3")
        policy_path = directory / "performance-policy-v3.json"
        policy = policy_module.load_policy(policy_path)
        require(not policy_module.validate_policy(policy, directory / "gates.json", directory / "budgets.json"), "runtime policy invalid")
        qualification = attempts.qualification(work / proof["attempts"], file_sha(directory / "run-all-v3.sh"), file_sha(policy_path))
        require(qualification["status"] == "PASS" and qualification["distinct_cold_starts"] is True, "first two complete distinct runtime matrices not qualifying")
        subjects_root = work / proof["subjects"]
        subjects = load(subjects_root / "index.json")
        require(set(subjects) == {"schema", "attempts"} and subjects["schema"] == "sema.runtime-tracing-native-subjects/v1", "runtime native-subject adapter schema mismatch")
        require(set(subjects["attempts"]) == set(qualification["selected_first_complete_matrices"]), "runtime native subjects must cover exactly the two selected attempts")
        require(Path(settings["native_identity_module"]).resolve() == (root / "scripts/scientific_machine_evidence.py").resolve(), "runtime executor validator must be canonical source-bound module")
        native_identity = module(Path(settings["native_identity_module"]), "runtime_native_identity_helpers")
        legacy_path = _artifact(work, proof["legacy"])
        legacy, legacy_sha = consolidation._read_json(legacy_path, consolidation.MAX_LEGACY_BYTES)
        current = consolidation.lanelib.execution_snapshot()
        validated = []
        for child in sorted((work / proof["attempts"]).iterdir()):
            if not child.is_dir() or not (child / "attempt.json").is_file():
                continue
            record = load(child / "attempt.json")
            if record.get("attempt_id") not in qualification["selected_first_complete_matrices"]:
                continue
            # attempt_v3 publishes raw/results, preserving all attempts, never best-of-N.
            candidates = list(child.rglob("consolidated-v3.json"))
            require(len(candidates) == 1, "attempt must contain one complete result matrix")
            results = candidates[0].parent
            rows = {}
            for path in sorted(results.glob("lane-*.json")):
                row, _ = consolidation._read_json(path, consolidation.MAX_RECORD_BYTES)
                require(row["lane"] not in rows, "duplicate runtime lane")
                rows[row["lane"]] = row
            noise = rows.pop("noise_control", {})
            preflight, preflight_sha = consolidation._read_json(results / "host-preflight.json", consolidation.MAX_RECORD_BYTES)
            snapshot_issues = consolidation._current_snapshot_issues({**rows, "noise_control": noise}, current)
            _validate_runtime_subjects(work, proof["subjects"], binary, native_identity, subjects["attempts"][record["attempt_id"]], {**rows, "noise_control": noise})
            report = consolidation.consolidate(policy, file_sha(policy_path), rows, noise, legacy, legacy_sha, legacy_path, preflight, preflight_sha, snapshot_issues)
            require(report["v3_verdict"] == "PASS", "runtime matrix fails exact current consolidation")
            validated.append(record["attempt_id"])
        require(len(validated) == 2, "two selected matrices not revalidated")
        return {"qualification": qualification, "validated_attempts": validated}
    finally:
        sys.path.remove(str(directory))


def _validate_runtime_subjects(work, directory, binary, identity, binding, records):
    require(set(binding) == {"executor", "binaries"}, "unexpected runtime native-subject fields")
    artifact = lambda reference: _artifact(work, str(Path(directory) / reference))
    executor = load(artifact(binding["executor"]))
    identity._validate_executor(executor, identity.PLATFORMS["macos-arm64"])
    measured = {}
    for row in records.values():
        _scientific_executor_match(row, executor)
        hashes = row["evidence_snapshot"]["binary_sha256"]
        require(isinstance(hashes, dict) and hashes, "runtime measured binary manifest absent")
        require(hashes.get(row["toolchain"]["binary"]) == row["toolchain"]["binary_sha256"], "runtime toolchain subject differs from measured manifest")
        for path, sha in hashes.items():
            require(path not in measured or measured[path] == sha, "runtime binary identity changed across lanes")
            measured[path] = sha
    require(set(binding["binaries"]) == set(measured), "runtime archive bindings must cover every measured binary exactly")
    require(measured.get(str(binary)) == file_sha(binary), "supplied runtime subject was not measured")
    for path, sha in measured.items():
        subject = binding["binaries"][path]
        require(set(subject) == {"binary", "archive", "archive_member", "build_receipt"}, "unexpected runtime archive subject fields")
        artifact(subject["build_receipt"])  # Common layer validates source/build schema and retained work.
        payload = artifact(subject["binary"]).read_bytes()
        require(digest(payload) == sha, "runtime retained executable differs from measured binary")
        require(len(payload) >= 8 and payload[:4] == b"\xcf\xfa\xed\xfe" and struct.unpack_from("<I", payload, 4)[0] == 0x0100000C, "runtime subject is not genuine native arm64 Mach-O")
        _archive_member_matches(artifact(subject["archive"]), subject["archive_member"], payload)


def _validate_scientific(root, work, settings, proof):
    directory = root / "benchmarks/scientific-modular"
    require(Path(settings["native_identity_module"]).resolve() == (root / "scripts/scientific_machine_evidence.py").resolve(), "executor validator must be the canonical source-bound module")
    harness = module(directory / "benchmark.py", "native_scientific_benchmark")
    identity = module(Path(settings["native_identity_module"]), "native_correctness_identity_helpers")
    # The correctness module is used only to validate executor facts, not its
    # cases or result. Nine-phase timings are validated by the performance harness.
    manifest = load(directory / "qualifying-manifest.json")
    tree = harness.tree_identity()
    current = {"source_sha256": harness.files_digest(harness.SOURCE_FILES), "tree_sha256": tree["tree_sha256"], "commit_sha": tree["commit_sha"], "protocol_sha256": file_sha(directory / "protocol.json"), "test_sha256": harness.files_digest(harness.TEST_FILES), "manifest_sha256": file_sha(directory / "qualifying-manifest.json")}
    current["platforms"] = {}
    base = work / proof["bundles"]
    index = load(base / "index.json")
    require(set(index) == set(manifest["platforms"]), "exact three native scientific platforms required")
    bundles = []
    for platform, paths in index.items():
        require(set(paths) == {"shard", "report", "executor", "binary", "archive", "archive_member", "build_receipt", "command", "attempts"}, "scientific archive/native/attempt bindings required")
        get = lambda name: _artifact(work, str(Path(proof["bundles"]) / paths[name]))
        get("build_receipt")  # Common layer validates source/build schema and retained work.
        shard, report_raw = load(get("shard")), get("report").read_bytes()
        report = json.loads(report_raw)
        require(shard["platform"]["platform"] == platform, "scientific platform mixed")
        executor = load(get("executor"))
        identity._validate_executor(executor, identity.PLATFORMS[platform])
        require(file_sha(get("binary")) == shard["platform"]["binary_sha256"], "scientific binary subject mismatch")
        _archive_member_matches(get("archive"), paths["archive_member"], get("binary").read_bytes())
        command_record = load(get("command"))
        argv = command_record["argv"]
        require(command_record["exit_code"] == 0 and command_record["timed_out"] is False and "--warmups" not in argv and "--samples" not in argv and "--sema" in argv and "--rustc" in argv and "--cargo" in argv and "--json-out" in argv and "--report-out" in argv, "scientific diagnostic/incorrect command")
        require(command_record["finished"] > command_record["started"], "scientific execution times missing")
        attempts = load(get("attempts"))
        require(isinstance(attempts, list) and attempts, "all scientific attempts must be retained")
        for attempt in attempts:
            require(set(attempt) == {"command", "report"}, "unknown scientific attempt record")
            _artifact(work, str(Path(proof["bundles"]) / attempt["command"]))
            _artifact(work, str(Path(proof["bundles"]) / attempt["report"]))
        require({"command": paths["command"], "report": paths["report"]} in attempts, "selected scientific attempt not retained")
        # Report tool and machine facts must match the same independently observed
        # native executor, rather than relabelling reports by adding a new file.
        _scientific_executor_match(report, executor)
        require(report["toolchain"]["binary_sha256"] == file_sha(get("binary")), "performance report binary identity mismatch")
        require(argv[argv.index("--sema") + 1] == report["toolchain"]["binary"], "performance argv points to different binary")
        require(argv[argv.index("--rustc") + 1] == executor["tools"]["rustc"]["path"] and argv[argv.index("--cargo") + 1] == executor["tools"]["cargo"]["path"], "performance argv tools differ from executor")
        current["platforms"][platform] = shard["platform"]
        bundles.append((shard, report_raw))
    return harness.aggregate_shards(bundles, manifest, current)


def _archive_member_matches(archive, name, expected):
    import tarfile
    import zipfile
    require(not Path(name).is_absolute() and ".." not in Path(name).parts, "unsafe archive member")
    if zipfile.is_zipfile(archive):
        with zipfile.ZipFile(archive) as bundle:
            matches = [info for info in bundle.infolist() if info.filename == name]
            require(len(matches) == 1 and matches[0].file_size == len(expected), "archive member missing/duplicate/size mismatch")
            raw = bundle.read(matches[0])
    else:
        with tarfile.open(archive, "r:*") as bundle:
            matches = [member for member in bundle if member.name == name]
            require(len(matches) == 1 and matches[0].isfile() and matches[0].size == len(expected), "archive member unsafe/missing/size mismatch")
            raw = bundle.extractfile(matches[0]).read()
    require(raw == expected, "performance executable does not match genuine native archive")


def _scientific_executor_match(report, executor):
    # Field names are those emitted by existing lanelib, not new provider labels.
    machine, tools, host = report["machine"], report["toolchain"], executor["host"]
    require(machine["system"].lower() == host["system"] and machine["driver_architecture"].lower() == host["machine"] and machine["release"] == host["release"] and machine["version"] == host["version"], "scientific report host differs from native executor")
    require(tools["rustc"] == executor["tools"]["rustc"]["version_stdout"].strip() and tools["cargo"] == executor["tools"]["cargo"]["version_stdout"].splitlines()[0], "scientific report compiler differs from executor")


def validate(lane, root: Path, work: Path, binary: Path, settings: dict, proof: dict, *, recorded_work: Path | None = None) -> dict:
    checked_settings(lane, settings)
    root, work, binary = root.resolve(), work.resolve(), binary.resolve()
    # Artifact relocation never changes the historical command arguments/cwd.
    # Common receipt admission supplies this original, identity-bound work path.
    recorded_work = work if recorded_work is None else Path(recorded_work)
    require(recorded_work.is_absolute() and ".." not in recorded_work.parts, "recorded work must be an absolute canonical receipt path")
    keys = {
        "quarks-upstream-oracle": {"kind", "tests", "replay_leaves", "artifacts"},
        "lean-development": {"kind", "development", "hermetic", "artifacts"},
        "graphrag-serving": {"kind", "requests", "lifecycle", "limitations", "artifacts"},
        "magna-live": {"kind", "requests", "lifecycle", "limitations", "artifacts"},
        "biology-live-atomic": {"kind", "requests", "lifecycle", "limitations", "artifacts"},
        "biology-calibration": {"kind", "outputs", "limitations", "artifacts"},
        "biology-decode": {"kind", "frame", "producer", "artifacts"},
        "runtime-tracing-v3-performance": {"kind", "attempts", "legacy", "subjects", "artifacts"},
        "scientific-modular-performance": {"kind", "bundles", "artifacts"},
    }
    require(set(proof) == keys[lane], "extra/missing native proof records")
    kinds = {"quarks-upstream-oracle": "quarks", "lean-development": "lean", "graphrag-serving": "http", "magna-live": "http", "biology-live-atomic": "http", "biology-calibration": "calibration", "biology-decode": "decode", "runtime-tracing-v3-performance": "runtime-performance", "scientific-modular-performance": "scientific-performance"}
    require(proof["kind"] == kinds[lane], "wrong native proof kind")
    require(proof["artifacts"], "empty native proof")
    for reference, sha in proof["artifacts"].items():
        require(file_sha(_artifact(work, reference)) == sha, f"artifact changed: {reference}")
    if lane == "quarks-upstream-oracle":
        return _validate_quarks(root, work, settings, proof, recorded_work)
    if lane == "lean-development":
        return _validate_lean(work, binary, settings, proof, recorded_work)
    if lane in {"graphrag-serving", "magna-live", "biology-live-atomic"}:
        return _validate_http(lane, work, binary, settings, proof, recorded_work)
    if lane == "biology-calibration":
        return _validate_calibration(work, binary, proof, recorded_work)
    if lane == "biology-decode":
        return _validate_decode(work, binary, proof, recorded_work)
    if lane == "runtime-tracing-v3-performance":
        return _validate_runtime(root, work, binary, settings, proof)
    return _validate_scientific(root, work, settings, proof)
