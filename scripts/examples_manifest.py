#!/usr/bin/env python3
"""Exact release inventory, admitted isolation and complementary CLI/runtime evidence.

No environment or result is silently substituted. The runtime probe is the
compiled examples_run test binary; each consumer receives an independent root.
"""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import math
import os
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import tomllib
import wave
from pathlib import Path, PurePosixPath, PureWindowsPath

import software_lane_evidence as software

# Repository modules may supply rejection decoders, never generated cache files.
sys.dont_write_bytecode = True

SCHEMA = "sema.examples-manifest/v1"
PRUNED = {".git", ".sema", ".venv", "venv", "__pycache__", "node_modules", "target", "dist", ".atomic-cache", ".pytest_cache", ".mypy_cache", "results", "results-v3"}
BASE_ENV_KEYS = {"PATH", "HOME", "TMPDIR", "TMP", "TEMP", "SystemRoot", "SYSTEMROOT", "WINDIR", "LANG", "LC_ALL"}
MAX_DISCOVERY_ENTRIES = 100_000
MAX_DIRECTORY_DEPTH = 64
MAX_ADMITTED_FILE_BYTES = 64 * 1024 * 1024
MAX_BAND_NODES = 4096
DEFAULT_STAGE_TIMEOUT_SECONDS = 300
MAX_STAGE_TIMEOUT_SECONDS = 3600
EVIDENCE_SCHEMA = "sema.examples-gate-evidence/v2"
OPERATIONAL_LANES = frozenset({
    "lean-production", "robotics-hardware",
    "crisis-live-model-routing", "trial-regulatory-export",
})
ENVIRONMENT_LANES = frozenset({
    "quarks-upstream-oracle", "biology-live-atomic", "biology-decode",
})


def stage_timeout(profile, stage):
    return profile.get("timeouts_seconds", {}).get(stage, DEFAULT_STAGE_TIMEOUT_SECONDS)

class GateError(Exception):
    pass

def read_json(path):
    return json.loads(Path(path).read_text())

def relative(value):
    if not isinstance(value,str) or "\\" in value:
        raise GateError(f"inadmissible relative path: {value!r}")
    p = PurePosixPath(value)
    if value != p.as_posix() or p.is_absolute() or not p.parts or any(x in {"..", "."} or x in PRUNED for x in p.parts):
        raise GateError(f"inadmissible relative path: {value!r}")
    return p

def admitted_path(root, value, directory=False):
    """Reject symlinks in EVERY admitted ancestor before stat/copy/read."""
    parts = relative(value).parts
    base = Path(root).absolute()
    try:
        base_mode = base.lstat().st_mode
    except OSError as error:
        raise GateError(f"admission root is unavailable: {base}: {error}") from error
    if not stat.S_ISDIR(base_mode) or stat.S_ISLNK(base_mode):
        raise GateError(f"admission root is not a real directory: {base}")
    current = base
    for index, part in enumerate(parts):
        current = current / part
        try:
            mode = current.lstat().st_mode
        except OSError as error:
            raise GateError(f"stale/missing admitted file or ancestor: {current}: {error}") from error
        expected_directory = index < len(parts)-1 or directory
        if stat.S_ISLNK(mode) or (not stat.S_ISDIR(mode) if expected_directory else not stat.S_ISREG(mode)):
            raise GateError(f"inadmissible file/ancestor: {current}")
    if not current.resolve(strict=True).is_relative_to(base.resolve(strict=True)):
        raise GateError(f"admitted input escapes root: {current}")
    return current

def admitted_file(root,value):
    return admitted_path(root,value)


def admitted_bytes(root, value):
    """Read one bounded snapshot; hash exactly the bytes copied to the consumer."""
    source = admitted_file(root, value)
    with source.open("rb") as stream:
        content = stream.read(MAX_ADMITTED_FILE_BYTES + 1)
    if len(content) > MAX_ADMITTED_FILE_BYTES:
        raise GateError(f"admitted file exceeds byte bound: {source}")
    return content

def external_contract(record):
    if record.get("lane") != "external":
        raise GateError("external contract must use the classified external lane")
    prerequisites = record.get("prerequisites")
    lifecycle = record.get("lifecycle")
    if not isinstance(prerequisites,list) or not prerequisites or any(not isinstance(p,str) or not p.strip() for p in prerequisites):
        raise GateError("external lane requires genuine named prerequisites")
    if not isinstance(lifecycle,dict) or lifecycle.get("kind") not in {"finite","owned-process","human-approval","qualified-performance","managed-host"}:
        raise GateError("external lane requires a named lifecycle contract")
    acceptance = lifecycle.get("acceptance")
    if not isinstance(acceptance,list) or not acceptance or any(not isinstance(a,str) or not a.strip() for a in acceptance):
        raise GateError("external lifecycle has no actual acceptance obligations")

def files_under(root):
    """Prune BEFORE traversal: no caches/envs/history are opened or copied."""
    def unavailable(error):
        raise GateError(f"source discovery could not enumerate an admitted tree: {error}") from error

    if root.is_symlink():
        raise GateError(f"source root is a symlink: {root}")
    discovered = 0
    for directory, dirs, files in os.walk(root, followlinks=False, onerror=unavailable):
        dirs[:] = sorted(d for d in dirs if d not in PRUNED)
        discovered += len(dirs) + len(files)
        if discovered > MAX_DISCOVERY_ENTRIES or len(Path(directory).relative_to(root).parts) > MAX_DIRECTORY_DEPTH:
            raise GateError(f"discovery exceeds its entry or depth bound: {root}")
        for d in dirs:
            if (Path(directory) / d).is_symlink():
                raise GateError(f"source directory symlink: {Path(directory) / d}")
        for name in sorted(files):
            path = Path(directory) / name
            if path.is_symlink():
                raise GateError(f"source file symlink: {path}")
            yield path

def sema_sources(root,project):
    project_root = admitted_path(root,project,directory=True)
    found = set()
    for name in ["src","tests"]:
        path = project_root / name
        try:
            path.lstat()
        except FileNotFoundError:
            if name == "src":
                raise GateError("classified program/package has no src directory")
            continue
        directory = admitted_path(root,project + "/" + name,directory=True)
        found.update(p.relative_to(project_root).as_posix() for p in files_under(directory) if p.suffix == ".sema")
    return found

def inventory(root, manifest):
    if manifest.get("schema") != SCHEMA:
        raise GateError("unknown manifest schema")
    entries = manifest["entries"]
    projects, ids, sources = set(), set(), set()
    for row in entries:
        if row["id"] in ids or row["project"] in projects:
            raise GateError(f"duplicate entry: {row['id']} {row['project']}")
        ids.add(row["id"])
        projects.add(row["project"])
        project_path = relative(row["project"])
        # Root projects use the loader's directory-derived namespace; package
        # display metadata is not the installed-package namespace contract.
        if row["namespace"] != project_path.name.replace("-", "_"):
            raise GateError(f"project namespace does not match its admitted root: {row['id']}")
        if len(relative(row["id"]).parts) != 1:
            raise GateError("entry id must be one canonical evidence path segment")
        if row["kind"] not in {"example", "pilot", "benchmark-correctness", "benchmark-rejection"}:
            raise GateError(f"unclassified entry kind: {row['id']}")
        if row["grade"] not in {"silver", "gold", "bronze", None}:
            raise GateError(f"unknown assurance grade: {row['id']}")
        if row["kind"] in {"example", "pilot"} and row["grade"] not in {"silver", "gold"}:
            raise GateError(f"example grade must be silver/gold: {row['id']}")
        profile_ids = set()
        for profile in row["profiles"]:
            if profile["id"] in profile_ids:
                raise GateError(f"duplicate profile: {row['id']}:{profile['id']}")
            profile_ids.add(profile["id"])
            if len(relative(profile["id"]).parts) != 1:
                raise GateError("profile id must be one canonical evidence path segment")
            if profile["lane"] not in {"portable","managed-formal","external"}:
                raise GateError(f"unclassified profile lane: {profile['lane']}")
            if profile["lane"] == "external":
                external_contract(profile)
            if profile["lane"] == "managed-formal":
                external_contract({**profile, "lane": "external"})
                if profile.get("required_environment") != ["SEMA_LEAN_TEST_BINARY"]:
                    raise GateError("managed-formal requires an explicitly selected managed Lean executable")
            timeouts = profile.get("timeouts_seconds", {})
            if not isinstance(timeouts, dict) or not set(timeouts) <= {"run", "runtime", "assure"}:
                raise GateError("unknown corpus stage timeout")
            if any(type(value) is not int or not 1 <= value <= MAX_STAGE_TIMEOUT_SECONDS for value in timeouts.values()):
                raise GateError("corpus stage timeout must be a bounded positive integer")
            if timeouts and (not isinstance(profile.get("timeout_basis"), str) or not profile["timeout_basis"].strip()):
                raise GateError("stage timeout overrides require a measured workload basis")
            if profile["lane"] in {"portable","managed-formal"} and not profile["validators"]:
                raise GateError(f"empty portable validator: {row['id']}")
            if profile["expected"] not in {"success", "rejection"}:
                raise GateError(f"unknown expected outcome: {row['id']}")
            if profile.get("check_expected", "success") not in {"success", "rejection"}:
                raise GateError(f"unknown static-check outcome: {row['id']}")
            if profile.get("check_expected") == "rejection" and profile["expected"] != "rejection":
                raise GateError("a statically rejected example cannot claim runtime success")
            validate_cases(row,profile)
        admitted = row["source"] + row["metadata"] + row["data"]
        if len(admitted) != len(set(admitted)):
            raise GateError(f"duplicate admitted file: {row['id']}")
        if row["entry"] not in row["source"]:
            raise GateError(f"entry is not admitted source: {row['id']}")
        for name in admitted:
            admitted_file(root,row["project"] + "/" + name)
        sources.update(row["project"] + "/" + name for name in row["source"] if name.endswith(".sema"))
        discovered_sources = sema_sources(root,row["project"])
        declared_sources = {s for s in row["source"] if s.endswith(".sema")}
        if discovered_sources != declared_sources:
            raise GateError(f"source inventory mismatch {row['id']}: missing={sorted(discovered_sources-declared_sources)} stale={sorted(declared_sources-discovered_sources)}")
    for base in manifest["discovery_roots"]:
        admitted_path(root,base,directory=True)
    discovered = {p.parent.parent.relative_to(root).as_posix() for base in manifest["discovery_roots"] for p in files_under(root / base) if p.name == "main.sema" and p.parent.name == "src"}
    if discovered != projects:
        raise GateError(f"entry inventory mismatch: missing/unclassified={sorted(discovered-projects)} stale={sorted(projects-discovered)}")
    package_ids, package_projects, package_names = set(), set(), set()
    for package in manifest["packages"]:
        if package["id"] in package_ids or package["project"] in package_projects or package["namespace"] in package_names:
            raise GateError("duplicate canonical package id/project/namespace")
        package_ids.add(package["id"])
        package_projects.add(package["project"])
        package_names.add(package["namespace"])
        relative(package["id"])
        relative(package["project"])
        # Package namespaces are one ASCII identifier, not a path or dotted import.
        if not isinstance(package["namespace"],str) or not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*",package["namespace"]) or not isinstance(package["version"],str) or not package["version"]:
            raise GateError("invalid canonical package namespace/version")
        declared = package["source"] + package["metadata"]
        if len(declared) != len(set(declared)):
            raise GateError("duplicate canonical package source/metadata path")
        for name in package["source"] + package["metadata"]:
            admitted_file(root,package["project"] + "/" + name)
            if name.endswith(".sema"):
                sources.add(package["project"] + "/" + name)
        package_root = admitted_path(root,package["project"],directory=True)
        actual_sources = sema_sources(root,package["project"])
        if actual_sources != set(package["source"]):
            raise GateError("canonical package source inventory missing/stale/unclassified")
        package_metadata = tomllib.loads(admitted_file(package_root,"sema-pkg.toml").read_text())["package"]
        if package_metadata["name"] != package["namespace"] or package_metadata["version"] != package["version"]:
            raise GateError("canonical package metadata name/version mismatch")
    for row in entries:
        refs = row.get("packages",[])
        if len(refs) != len(set(refs)) or any(ref not in package_ids for ref in refs):
            raise GateError("duplicate/unknown canonical package reference")
    external_ids = set()
    for external in manifest["external_lanes"]:
        if external["id"] in external_ids:
            raise GateError("duplicate external lane id")
        external_ids.add(external["id"])
        external_contract(external)
    return sorted(sources)

def environment(profile):
    env = {key: value for key, value in os.environ.items() if key in BASE_ENV_KEYS}
    env.update(profile["env"])
    env.update(SEMA_STRICT="1", PYTHONDONTWRITEBYTECODE="1")
    for variable in profile.get("required_environment",[]):
        if variable not in env and variable in os.environ:
            env[variable] = os.environ[variable]
        if variable not in env or not env[variable]:
            raise GateError(f"managed prerequisite BLOCKED: configure {variable} explicitly")
        path = Path(env[variable])
        if not path.is_absolute() or not path.is_file() or not os.access(path,os.X_OK):
            raise GateError(f"managed prerequisite unusable: {variable}={path}")
        if variable == "SEMA_LEAN_TEST_BINARY":
            if path.name not in {"lean", "lean.exe"}:
                raise GateError("managed formal executable must retain the Lean command name")
            env["PATH"] = str(path.parent) + os.pathsep + env.get("PATH", "")
    return env

def isolate(root, manifest, row, destination, binary=None):
    private = destination / row["project"]
    if private.exists():
        raise GateError(f"isolation root already exists: {private}")
    admission = {"source_sha256":{}, "packages":[]}
    for name in row["source"] + row["metadata"] + row["data"]:
        content = admitted_bytes(root, row["project"] + "/" + name)
        target = private / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(content)
        retained = destination / "admitted-inputs" / name
        retained.parent.mkdir(parents=True, exist_ok=True)
        retained.write_bytes(content)
        admission["source_sha256"][name] = hashlib.sha256(content).hexdigest()
    for package_id in row.get("packages", []):
        package = next(p for p in manifest["packages"] if p["id"] == package_id)
        package_root = destination / package["project"]
        for name in package["source"] + package["metadata"]:
            target = package_root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            content = admitted_bytes(root, package["project"] + "/" + name)
            target.write_bytes(content)
            retained = destination / "admitted-packages" / package_id / name
            retained.parent.mkdir(parents=True, exist_ok=True)
            retained.write_bytes(content)
        if binary is None:
            raise GateError("SDK isolation requires the actual CLI for sema add local")
        execute([str(binary), "add", str(package_root.resolve())], private, environment({"env": {}}), destination / f"package-bootstrap-{package_id}.log")
        metadata = tomllib.loads(admitted_file(package_root,"sema-pkg.toml").read_text())["package"]
        if metadata["name"] != package["namespace"] or metadata["version"] != package["version"]:
            raise GateError("canonical SDK package metadata does not match admitted identity")
        installed = private / ".sema/packages" / package["namespace"]
        hashes = {}
        for name in package["source"] + package["metadata"]:
            expected = hashlib.sha256(admitted_file(package_root,name).read_bytes()).hexdigest()
            actual = hashlib.sha256(admitted_file(installed,name).read_bytes()).hexdigest()
            if actual != expected:
                raise GateError(f"installed SDK package bytes differ: {name}")
            hashes[name] = actual
        admission["packages"].append({"name":metadata["name"],"version":metadata["version"],"source_sha256":hashes})
    (destination / "admission.json").write_text(json.dumps(admission,sort_keys=True)+"\n")
    return private

def execute(command, cwd, env, log, allow_failure=False, timeout_seconds=DEFAULT_STAGE_TIMEOUT_SECONDS):
    log.parent.mkdir(parents=True, exist_ok=True)
    try:
        record = software.owned_command(
            log.parent, log.name, command, cwd, env,
            timeout_seconds=timeout_seconds, allow_failure=allow_failure,
        )
    except (software.Incomplete, OSError, subprocess.SubprocessError) as error:
        raise GateError(f"owned command failed: {command}; retained logs at {log.parent}: {error}") from error
    finally:
        stdout_path = log.with_name(log.name + ".stdout")
        stderr_path = log.with_name(log.name + ".stderr")
        if stdout_path.is_file() and stderr_path.is_file():
            log.write_text(stdout_path.read_text() + "\n--- stderr ---\n" + stderr_path.read_text())
        command_path = log.with_name(log.name + ".command.json")
        if command_path.is_file():
            execution = {
                "schema": "sema.examples-execution/v1",
                "command": software.load(command_path),
                "environment": {key: value for key, value in env.items() if key not in BASE_ENV_KEYS},
            }
            software.save_new(log.with_name(log.name + ".execution.json"), execution)
    return subprocess.CompletedProcess(
        command, record["exit_code"], stdout_path.read_text(), stderr_path.read_text(),
    )


def check_source(binary, project, env, log, expected="success"):
    """Keep intended negative programs distinct from clean positive consumers."""
    check = execute(
        [str(binary), "check", str(project)],
        project,
        env,
        log,
        allow_failure=expected == "rejection",
    )
    if expected == "rejection":
        if check.returncode != 1 or check.stdout.strip():
            raise GateError("negative program did not produce an ordinary static rejection")
        # Its owning run must still match the separately declared exact typed
        # runtime rejection; a parser crash or different failure cannot pass.
    elif check.stdout.strip() or check.stderr.strip() != "[sema] check: no problems found":
        raise GateError("positive consumer source emitted check diagnostics")
    return check

def pointer(value, path):
    if not path:
        return value
    for part in path.lstrip("/").split("/"):
        part = part.replace("~1", "/").replace("~0", "~")
        value = value[int(part)] if isinstance(value, list) else value[part]
    return value

def assert_value(value, rule):
    actual = pointer(value, rule.get("path", ""))
    op, expected = rule["op"], rule.get("value")
    if op == "eq":
        ok = type(actual) is type(expected) and actual == expected or isinstance(actual, (int,float)) and not isinstance(actual,bool) and isinstance(expected,(int,float)) and not isinstance(expected,bool) and actual == expected
    elif op == "approx":
        ok = isinstance(actual, (int,float)) and not isinstance(actual,bool) and math.isfinite(actual) and math.isclose(actual, expected, rel_tol=rule.get("rtol",0), abs_tol=rule["atol"])
    elif op == "length":
        ok = len(actual) == expected
    elif op == "nonempty":
        ok = actual is not None and len(actual) > 0
    elif op == "contains":
        ok = expected in actual
    elif op == "keys":
        ok = isinstance(actual, dict) and set(expected) <= actual.keys()
    elif op == "all-finite":
        ok = isinstance(actual,list) and bool(actual) and all(isinstance(v,(int,float)) and not isinstance(v,bool) and math.isfinite(v) for v in actual)
    elif op == "lt":
        ok = isinstance(actual,(int,float)) and math.isfinite(actual) and actual < expected
    elif op == "gt":
        ok = isinstance(actual,(int,float)) and math.isfinite(actual) and actual > expected
    elif op == "varies":
        ok = isinstance(actual,list) and len(actual)>1 and all(isinstance(v,(int,float)) and not isinstance(v,bool) and math.isfinite(v) for v in actual) and max(actual)-min(actual)>rule.get("atol",0)
    elif op == "band-records":
        bands = []
        pending = [actual]
        visited = 0
        while pending:
            item = pending.pop()
            visited += 1
            if visited > MAX_BAND_NODES or len(pending) > MAX_BAND_NODES:
                raise GateError("numerical band report exceeds its traversal bound")
            if isinstance(item, dict):
                if {"value", "band", "pass"} <= item.keys():
                    bands.append(item)
                else:
                    pending.extend(item.values())
        ok = bool(bands) and all(type(b["pass"]) is bool and b["pass"] and math.isfinite(b["value"]) and len(b["band"])==2 and b["band"][0]<=b["value"]<=b["band"][1] for b in bands)
    elif op == "biology-conservation":
        q = 1.6e-18
        fields = ["field_relative_residual_glucose","field_relative_residual_insulin","restriction_gap_mol","released_insulin_mol","release_ledger_gap_mol","pending_insulin_mol","field_pending_insulin_mol","uncredited_insulin_mol","actual_cumulative_fusions","released_expected_mol","credited_fusions","isr_integral_mol"]
        ok = isinstance(actual,dict) and all(k in actual and isinstance(actual[k],(int,float)) and not isinstance(actual[k],bool) and math.isfinite(actual[k]) for k in fields)
        if ok:
            expected_release = q * actual["credited_fusions"]
            tolerance = 1e-9 * max(expected_release,q)
            ok = actual["field_relative_residual_glucose"]<=1e-9 and actual["field_relative_residual_insulin"]<=1e-9 and abs(actual["released_expected_mol"]-expected_release)<=tolerance and abs(actual["isr_integral_mol"]-expected_release)<=tolerance and abs(actual["released_insulin_mol"]+actual["pending_insulin_mol"]-expected_release)<=tolerance and abs(actual["field_pending_insulin_mol"]-actual["pending_insulin_mol"])<=tolerance and abs(actual["released_insulin_mol"]+actual["field_pending_insulin_mol"]+actual["uncredited_insulin_mol"]-q*actual["actual_cumulative_fusions"])<=1e-9*max(q*actual["actual_cumulative_fusions"],q)
    else:
        raise GateError(f"unknown validator operation: {op}")
    if not ok:
        raise GateError(f"validator failed: {rule}; actual={actual!r}")

def validate(row, profile, project, snapshot, stdout):
    meaningful = False
    observed = []
    for validator in profile["validators"]:
        source = validator["source"]
        if source == "result":
            value = snapshot["result"]
            if value is None:
                raise GateError(f"None main_result cannot validate {row['id']}")
        elif source == "call":
            value = snapshot["calls"][validator["name"]]
            if value is None:
                raise GateError("None callable value cannot establish meaningful acceptance")
        elif source == "stdout-biology":
            trace = []
            for line in stdout.splitlines():
                # Capture one native physiology trace row with its five measured quantities.
                match = re.fullmatch(r"  t=([0-9]+) s ISR=([0-9.eE+-]+) amol/s mean c=([0-9.eE+-]+) uM plasma G=([0-9.eE+-]+) mM I=([0-9.eE+-]+) pM",line)
                if match:
                    t,isr,calcium,glucose,insulin = map(float,match.groups())
                    trace.append({"t_s":t,"isr_amol_s":isr,"calcium_um":calcium,"glucose_mm":glucose,"insulin_pm":insulin})
            summaries = [line for line in stdout.splitlines() if line.startswith("closed loop: ")]
            if len(summaries)!=1:
                raise GateError("missing actual native headless summary")
            # Capture the single native simulated-time, wall-time and coupling summary.
            match = re.fullmatch(r"closed loop: ([0-9]+) s simulated synchronously in ([0-9.eE+-]+) s wall; coupling: (.*)",summaries[0])
            if not match:
                raise GateError("malformed actual native headless summary")
            seconds,wall,coupling = match.groups()
            snapshot.setdefault("diagnostics",{})["headless"] = {"wall_seconds":float(wall),"coupling":json.loads(coupling)}
            value = {"simulated_seconds":int(seconds),"trace":trace,"times":[r["t_s"] for r in trace],
                "isr":[r["isr_amol_s"] for r in trace],"calcium":[r["calcium_um"] for r in trace],
                "glucose":[r["glucose_mm"] for r in trace],"insulin":[r["insulin_pm"] for r in trace]}
        elif source == "input-digest":
            expected = hashlib.sha256((project / validator["file"]).read_bytes()).hexdigest()
            actual = pointer(snapshot["result"], validator["path"])
            if actual != expected:
                raise GateError("returned provenance digest is not the actual admitted input")
            observed.append(actual)
            meaningful = True
            continue
        elif source == "artifact-equals-result":
            file = validator.get("file")
            if file is None:
                file = validator["prefix"] + pointer(snapshot["result"],validator["file_from_result"]) + validator["suffix"]
            value = read_json(project / file)
            if value != pointer(snapshot["result"],validator["path"]):
                raise GateError("persisted artifact differs from the actual returned domain record")
            observed.append(value)
            meaningful = True
            continue
        elif source == "result-equals-input":
            value = pointer(snapshot["result"],validator["path"])
            if value != read_json(project / validator["file"]):
                raise GateError("returned baseline differs from actual admitted input")
            observed.append(value)
            meaningful = True
            continue
        elif source == "artifact-equals-artifact":
            value = read_json(project / validator["file"])
            if value != pointer(read_json(project / validator["other"]),validator["path"]):
                raise GateError("output artifact does not equal accepted domain evidence")
            observed.append(value)
            meaningful = True
            continue
        elif source == "artifacts-absent":
            if any((project / file).exists() for file in validator["files"]):
                raise GateError("forbidden/unaccepted domain output exists")
            observed.append(validator["files"])
            continue
        elif source == "result-json":
            value = json.loads(snapshot["result"])
        elif source == "result-json-lines":
            value = [json.loads(line) for line in snapshot["result"].splitlines() if line]
        elif source == "stdout-fields":
            lines = [line for line in stdout.splitlines() if line.startswith(validator["prefix"])]
            if len(lines) != 1:
                raise GateError("expected one actual numerical output line")
            value = {}
            for token in lines[0].split():
                if "=" not in token:
                    continue
                key, raw = token.split("=",1)
                try:
                    value[key] = json.loads(raw)
                except ValueError:
                    value[key] = raw
        elif source == "stdout-json":
            lines = [line[len(validator["prefix"]):] for line in stdout.splitlines() if line.startswith(validator["prefix"])]
            if len(lines) != 1:
                raise GateError(f"expected one JSON output {validator['prefix']!r} for {row['id']}")
            value = json.loads(lines[0])
        elif source == "artifact-json":
            value = read_json(project / validator["file"])
        elif source == "artifact-equals-input":
            value = read_json(project / validator["file"])
            expected = read_json(project / validator["input"])
            if value != expected:
                raise GateError(f"artifact differs from actual input: {row['id']}")
            observed.append(value)
            meaningful = True
            continue
        elif source == "wav":
            with wave.open(str(project / validator["file"]), "rb") as wav:
                value = {"channels":wav.getnchannels(),"width":wav.getsampwidth(),"rate":wav.getframerate(),"frames":wav.getnframes()}
                frames = wav.readframes(wav.getnframes())
            if validator.get("alternating"):
                pair = struct.pack("<hh", *validator["alternating"])
                if frames != pair * (value["frames"] // 2):
                    raise GateError("fixture WAV samples differ from admitted alternating signal")
        elif source == "stdout":
            value = stdout
        else:
            raise GateError(f"unknown validator source: {source}")
        if not validator["assertions"]:
            raise GateError(f"empty behavioral assertions: {row['id']}")
        for assertion in validator["assertions"]:
            assert_value(value, assertion)
        if source != "stdout" and any(a["op"]!="nonempty" for a in validator["assertions"]):
            meaningful = True
        if source == "stdout":
            # Actual matched domain lines, not static assertion specs and not
            # the Rust harness's nondeterministic elapsed-time footer.
            lines = [line for line in stdout.splitlines() if any(a.get("value","") in line for a in validator["assertions"] if a["op"]=="contains")]
            if not lines:
                raise GateError("stdout assertions produced no actual domain evidence")
            observed.append(list(dict.fromkeys(lines)))
        else:
            observed.append(value)
    if not meaningful:
        raise GateError(f"no meaningful result/artifact evidence: {row['id']}")
    return observed

def check_runtime_snapshot(row, project, snapshot, engine, journal_path):
    if snapshot["project"] != row["namespace"] or snapshot["vm_requested"] is not (engine == "vm"):
        raise GateError(f"runtime identity/engine mismatch: {row['id']}")
    if not row.get("packages"):
        return
    if journal_path is None:
        raise GateError("SDK release consumer requires actual source-identity journal evidence")
    run_dir = journal_path.parent
    run_manifest = software.load(run_dir / "manifest.json")
    pin = run_manifest["source_snapshot"]
    index_bytes = software.relative_file(run_dir, pin["path"]).read_bytes()
    if hashlib.sha256(index_bytes).hexdigest() != pin["sha256"]:
        raise GateError("runtime source snapshot digest does not match its manifest pin")
    source_index = software.loads(index_bytes)
    sdk_sources = [source for source in source_index["sources"] if source["module_id"] == "sema_sdk.ai"]
    if not sdk_sources:
        raise GateError("runtime did not bind the actual canonical sema_sdk.ai module")
    expected = software.sha(project / ".sema/packages/sema_sdk/src/ai.sema")
    if any(source["sha256"] != expected for source in sdk_sources):
        raise GateError("runtime canonical SDK source identity differs from installed admitted bytes")


def probe(runtime_probe, binary, root, row, profile, engine, evidence):
    env = environment(profile)
    env["SEMA_VM"] = "1" if engine == "vm" else "0"
    env.update(SEMA_EXAMPLE_ID=row["id"], SEMA_EXAMPLE_PROFILE=profile["id"], SEMA_EXAMPLE_CASE=profile.get("case_id",""), SEMA_EXAMPLE_PROJECT=str(root), SEMA_EXAMPLE_VM="1" if engine == "vm" else "0", SEMA_EXAMPLE_RESULT=str(evidence))
    process = execute([str(runtime_probe), "--ignored", "--exact", "manifest_probe", "--nocapture"], root, env, evidence.with_suffix(".log"), timeout_seconds=stage_timeout(profile, "runtime"))
    snapshot = read_json(evidence)
    journal = snapshot.get("journal_path")
    check_runtime_snapshot(row, root, snapshot, engine, Path(journal) if journal is not None else None)
    snapshot["behavioral_evidence"] = validate(row, profile, root, snapshot, process.stdout)
    return snapshot

def assert_assure(text, grade):
    # Match only the CLI's final passed/total authored-test summary.
    found = re.search(r"^  tests: (\d+)/(\d+) passed$", text, re.M)
    if not found or int(found[2]) == 0 or found[1] != found[2]:
        raise GateError("assurance requires nonempty genuine passing tests")
    # Reject zero-case property evidence, without matching 10, 100, or 1000 cases.
    zero_cases = re.search(r"^\s+.*:\s+0 cases\b",text,re.M)
    if f"[sema assure] PASS ({grade})" not in text or "[sema assure] INCOMPLETE (" in text or zero_cases:
        raise GateError("assurance did not provide complete required-grade evidence")

def validate_cases(row,profile):
    ids = set()
    for case in profile.get("cases",[]):
        if case["id"] in ids or len(relative(case["id"]).parts)!=1:
            raise GateError("duplicate/noncanonical consumer case id")
        ids.add(case["id"])
        if case["expected"] not in {"success","rejection"}:
            raise GateError("unclassified consumer case outcome")
        added = case.get("added_data",[])
        if len(added)!=len(set(added)) or any(name in row["data"] for name in added):
            raise GateError("duplicate consumer case data admission")
        for name in added:
            relative(name)
        allowed = set(row["data"]) | set(added)
        for mutation in case["mutations"]:
            if mutation["kind"] not in {"json-set","json-replace","json-append","csv-set","write-text","remove","rename","copy"}:
                raise GateError("unknown bounded consumer mutation")
            names = [mutation["file"]] + ([mutation["to"]] if mutation["kind"]=="rename" else []) + ([mutation["from"]] if mutation["kind"]=="copy" else [])
            for name in names:
                parts = relative(name).parts
                if name not in allowed or parts[0] in {"src","tests"} or PurePosixPath(name).suffix not in {".json",".csv",".yaml",".yml",".txt"}:
                    raise GateError("consumer case may mutate declared input data only, never source/cache/state outputs")
        if case["expected"]=="success" and not case["validators"]:
            raise GateError("consumer success has no actual behavior validators")
        # Typed runtime error kinds are plain ASCII identifiers, not patterns.
        if case["expected"]=="rejection" and not re.fullmatch(r"[A-Za-z][A-Za-z0-9_]*",case["error_kind"]):
            raise GateError("consumer rejection requires an exact typed error")
        for comparison in case.get("compare",[]):
            if comparison["relation"] not in {"different","equal"} or not isinstance(comparison["path"],str):
                raise GateError("unknown consumer comparison relation/path")

def writable_case_path(project,name):
    parts = relative(name).parts
    parent = Path(project)
    for part in parts[:-1]:
        parent = parent / part
        if not parent.exists() and not parent.is_symlink():
            parent.mkdir()
        mode = parent.lstat().st_mode
        if stat.S_ISLNK(mode) or not stat.S_ISDIR(mode):
            raise GateError("consumer mutation parent is not an admitted owned directory")
    target = parent / parts[-1]
    if target.exists() or target.is_symlink():
        admitted_file(project,name)
    return target

def apply_case(project,row,case):
    validate_cases(row,{"cases":[case]})
    allowed = sorted(set(row["data"]) | set(case.get("added_data",[])))
    def identities():
        return {name:hashlib.sha256(admitted_file(project,name).read_bytes()).hexdigest() if (project/name).exists() or (project/name).is_symlink() else None for name in allowed}
    before = identities()
    for mutation in case["mutations"]:
        kind,name = mutation["kind"],mutation["file"]
        target = writable_case_path(project,name)
        if kind in {"json-set","json-replace","json-append"}:
            data = read_json(admitted_file(project,name))
            if kind=="json-replace":
                data = mutation["value"]
            elif kind=="json-append":
                selected = pointer(data,mutation["path"])
                if not isinstance(selected,list):
                    raise GateError("consumer append target is not the declared JSON array")
                selected.append(mutation["value"])
            else:
                path = mutation["path"]
                parent_path,separator,last = path.rpartition("/")
                if not separator:
                    raise GateError("consumer set requires a JSON pointer")
                selected = pointer(data,parent_path)
                last = last.replace("~1","/").replace("~0","~")
                if isinstance(selected,list):
                    index = int(last)
                    if index<0 or index>=len(selected):
                        raise GateError("consumer set cannot create an undeclared array element")
                    selected[index]=mutation["value"]
                else:
                    if last not in selected:
                        raise GateError("consumer set cannot create an undeclared JSON field")
                    selected[last]=mutation["value"]
            target.write_text(json.dumps(data,indent=2)+"\n")
        elif kind=="csv-set":
            lines = admitted_file(project,name).read_text().splitlines()
            columns = lines[0].split(",")
            rows = [line.split(",") for line in lines[1:]]
            selected = [cells for cells in rows if cells[0]==mutation["line_id"]]
            if len(selected)!=1 or any(c in str(mutation["value"]) for c in ',\n\r"'):
                raise GateError("consumer mutation does not identify one supported CSV field")
            selected[0][columns.index(mutation["column"])]=str(mutation["value"])
            target.write_text(lines[0]+"\n"+"\n".join(",".join(cells) for cells in rows)+"\n")
        elif kind=="write-text":
            target.write_text(mutation["value"])
        elif kind=="remove":
            admitted_file(project,name).unlink()
        elif kind=="rename":
            destination = writable_case_path(project,mutation["to"])
            if destination.exists():
                raise GateError("consumer rename target already exists")
            admitted_file(project,name).rename(destination)
        elif kind=="copy":
            shutil.copyfile(admitted_file(project,mutation["from"]),target)
    record = {"case":case["id"],"mutations":case["mutations"],"before_sha256":before,"after_sha256":identities()}
    (project/"consumer-mutation.json").write_text(json.dumps(record,indent=2)+"\n")
    return record

def parse_cli_error(root,output):
    if any(token in output.lower() for token in ["panicked at","panic:","stack backtrace"]):
        raise GateError("consumer rejection panicked instead of returning a typed failure")
    if "[sema] uncaught error — self-repair packet:" in output:
        spec=importlib.util.spec_from_file_location("modular_benchmark",root/"benchmarks/scientific-modular/benchmark.py")
        module=importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module.parse_structured_error(output)
    # Decode the one typed load-admission diagnostic, distinct from runtime packets.
    matches = re.findall(r"^\[sema\] run failed: ([A-Za-z][A-Za-z0-9_]*): (.*)$",output,re.M)
    if len(matches)!=1:
        raise GateError("consumer rejection lacks actual typed CLI admission evidence")
    kind,message=matches[0]
    return {"kind":kind,"stage":"load-admission","message":message}

def run_cases(root,manifest,row,profile,binary,runtime_probe,row_work,baselines,engines):
    results=[]
    for case in profile.get("cases",[]):
        case_profile={**profile,"case_id":case["id"],"args":case.get("args",profile["args"]),"validators":case["validators"]}
        actuals=[]
        engine_records={}
        for engine in engines:
            arm=row_work/"cases"/case["id"]/engine
            project=isolate(root,manifest,row,arm/"cli",binary)
            mutation=apply_case(project,row,case)
            env=environment(case_profile)
            env["SEMA_VM"]="1" if engine=="vm" else "0"
            check_source(binary, project, env, arm / "check.log")
            command=[str(binary),"run",str(project)]+(["--vm"] if engine=="vm" else [])+["--"]+case_profile["args"]
            run_result=execute(command,project,env,arm/"run.log",allow_failure=case["expected"]=="rejection",timeout_seconds=stage_timeout(case_profile, "run"))
            engine_records[engine]={"mutation":mutation,"cli_admission":read_json(arm/"cli/admission.json"),"cli_project":str(project),"logs":{"check":str(arm/"check.log"),"run":str(arm/"run.log")}}
            if case["expected"]=="rejection":
                if not run_result.returncode:
                    raise GateError("invalid consumer input unexpectedly succeeded")
                error=parse_cli_error(root,run_result.stdout+run_result.stderr)
                if error["kind"]!=case["error_kind"]:
                    raise GateError(f"consumer typed error mismatch: {error}")
                if any((project/path).exists() for path in case["absent"]):
                    raise GateError("rejected consumer input created an accepted batch/output")
                engine_records[engine]["typed_rejection"]=error
                actuals.append(error["kind"])
            else:
                probe_root=isolate(root,manifest,row,arm/"runtime",binary)
                probe_mutation=apply_case(probe_root,row,case)
                snapshot=probe(runtime_probe,binary,probe_root,row,case_profile,engine,arm/"snapshot.json")
                # Validate actual CLI outputs as well as the fresh typed probe;
                # dry-run must leave BOTH roots without artifacts.
                cli_evidence=validate(row,case_profile,project,snapshot,run_result.stdout)
                for compare in case.get("compare",[]):
                    before=pointer(baselines[engine]["result"],compare["path"])
                    after=pointer(snapshot["result"],compare["path"])
                    if compare["relation"]=="different" and before==after:
                        raise GateError("same-path admitted data mutation did not change actual domain output")
                    if compare["relation"]=="equal" and before!=after:
                        raise GateError("consumer mutation changed a protected domain value")
                engine_records[engine].update(snapshot=snapshot,cli_behavioral_evidence=cli_evidence,runtime_mutation=probe_mutation,runtime_admission=read_json(arm/"runtime/admission.json"),runtime_project=str(probe_root))
                actuals.append((snapshot["result"],snapshot["behavioral_evidence"]))
            (arm/"case-evidence.json").write_text(json.dumps(engine_records[engine],indent=2)+"\n")
        if len(actuals)==2 and actuals[0]!=actuals[1]:
            raise GateError("consumer case tree/VM result/artifact divergence")
        results.append({"id":case["id"],"status":"PASS","expected":case["expected"],"engines":engine_records})
        (row_work/"consumer-cases.json").write_text(json.dumps(results,indent=2)+"\n")
    return results

def run(root, manifest, binary, runtime_probe, work, runtime_only=False, parity=False, entry_id=None):
    inventory(root, manifest)
    work = work.resolve()
    if work.exists() and any(work.iterdir()):
        raise GateError("corpus execution requires a fresh owned attempt; prior evidence is never replaced")
    selected_rows = manifest["entries"]
    if entry_id is not None:
        selected_rows = [row for row in selected_rows if row["id"] == entry_id]
        if not selected_rows:
            raise GateError(f"unknown corpus entry: {entry_id}")
    results=[]
    work.mkdir(parents=True,exist_ok=True)
    identity = {"manifest_sha256":hashlib.sha256(json.dumps(manifest,sort_keys=True).encode()).hexdigest(),
        "binary_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),
        "runtime_probe_sha256":hashlib.sha256(runtime_probe.read_bytes()).hexdigest(),
        "binary_path":str(binary.resolve()),
        "runtime_probe_path":str(runtime_probe.resolve()),
        "runtime_only":runtime_only,
        "paired":parity or not runtime_only,
        "artifact_directory":str(work.resolve()),
        "scope":"selected-entry" if entry_id is not None else "full-manifest",
        "selected_entry":entry_id}
    def checkpoint():
        (work / "partial-report.json").write_text(json.dumps({"identity":identity,"results":results},indent=2)+"\n")
    checkpoint()
    for row in selected_rows:
        for profile in row["profiles"]:
            if profile["lane"] == "external":
                results.append({"entry":row["id"],"profile":profile["id"],"status":"UNEXERCISED","prerequisites":profile["prerequisites"]})
                checkpoint()
                continue
            row_work = work / row["id"] / profile["id"]
            snapshots=[]
            consumer_cases=[]
            engine_records = {}
            for engine in (["tree","vm"] if parity or not runtime_only else ["tree"]):
                arm = row_work / engine
                project = isolate(root, manifest, row, arm, binary)
                engine_records[engine] = {"project":str(project),"admission":read_json(arm/"admission.json"),"logs":{}}
                env = environment(profile)
                env["SEMA_VM"] = "1" if engine == "vm" else "0"
                if not runtime_only or profile["expected"] == "rejection":
                    check_source(binary, project, env, arm / "check.log", profile.get("check_expected", "success"))
                    engine_records[engine]["logs"]["check"] = str(arm/"check.log")
                    engine_records[engine]["check_outcome"] = profile.get("check_expected", "success")
                    command = [str(binary),"run",str(project)] + (["--vm"] if engine=="vm" else []) + ["--"] + profile["args"]
                    if profile["expected"] == "rejection":
                        process=execute(command,project,env,arm/"run.log",allow_failure=True,timeout_seconds=stage_timeout(profile, "run"))
                        spec=importlib.util.spec_from_file_location("modular_benchmark", root/"benchmarks/scientific-modular/benchmark.py")
                        module=importlib.util.module_from_spec(spec)
                        spec.loader.exec_module(module)
                        actual=module.parse_structured_error(process.stdout+process.stderr)
                        expected=read_json(root/"benchmarks/scientific-modular/qualifying-manifest.json")["rejections"][row["rejection"]]
                        if not process.returncode or not module.rejection_matches(actual, expected):
                            raise GateError(f"typed rejection mismatch: {row['id']} {actual}")
                        snapshots.append(actual)
                        engine_records[engine]["typed_rejection"] = actual
                        engine_records[engine]["logs"]["run"] = str(arm/"run.log")
                        continue
                    cli_result = execute(command,project,env,arm/"run.log",timeout_seconds=stage_timeout(profile, "run"))
                    engine_records[engine]["logs"]["run"] = str(arm/"run.log")
                # Probe has its OWN root: running twice must not reuse mutable outputs.
                probe_project=isolate(root,manifest,row,arm/"runtime",binary)
                if profile["expected"] == "rejection":
                    # Runtime probe is success-only; rejection stage/kind belongs
                    # to the real CLI self-repair harness, never an assure pass.
                    continue
                snapshots.append(probe(runtime_probe,binary,probe_project,row,profile,engine,arm/"snapshot.json"))
                engine_records[engine]["snapshot"] = snapshots[-1]
                if not runtime_only:
                    engine_records[engine]["cli_behavioral_evidence"] = validate(row, profile, project, snapshots[-1], cli_result.stdout)
                engine_records[engine]["runtime_admission"] = read_json(arm/"runtime/admission.json")
                engine_records[engine]["runtime_project"] = str(probe_project)
                engine_records[engine]["logs"]["runtime"] = str((arm/"snapshot.json").with_suffix(".log"))
                if not runtime_only and profile["assure"]:
                    assure_project=isolate(root,manifest,row,arm/"assure",binary)
                    assure=execute([str(binary),"assure",str(assure_project),"--grade",row["grade"]],assure_project,env,arm/"assure.log",timeout_seconds=stage_timeout(profile, "assure"))
                    assert_assure(assure.stdout,row["grade"])
                    engine_records[engine]["assurance_admission"] = read_json(arm/"assure/admission.json")
                    engine_records[engine]["assurance_project"] = str(assure_project)
                    engine_records[engine]["logs"]["assurance"] = str(arm/"assure.log")
            if profile.get("cases"):
                baselines={engine:record["snapshot"] for engine,record in engine_records.items()}
                consumer_cases=run_cases(root,manifest,row,profile,binary,runtime_probe,row_work,baselines,list(engine_records))
                checkpoint()
            if (parity or not runtime_only) and snapshots:
                if len(snapshots) != 2:
                    raise GateError(f"missing paired engine evidence: {row['id']}")
                if "result" in snapshots[0]:
                    compared = [(s["result"], s["calls"], s["behavioral_evidence"]) for s in snapshots]
                else:
                    compared = [(snapshot["kind"], snapshot["stage"]) for snapshot in snapshots]
                if compared[0] != compared[1]:
                    raise GateError(f"tree/VM meaningful result/artifact divergence: {row['id']}")
            results.append({"entry":row["id"],"profile":profile["id"],"status":"PASS","engines":engine_records,"consumer_cases":consumer_cases,"tiers":["runtime-typed"] if runtime_only else ["strict-check","strict-cli-run","runtime-typed","required-assurance" if profile["assure"] else "benchmark-correctness"]})
            checkpoint()
    results.extend({
        "entry": row["id"],
        "status": "UNQUALIFIED" if row["id"] in OPERATIONAL_LANES else "UNEXERCISED",
        "prerequisites": row["prerequisites"], "validator": row["validator"],
    } for row in manifest["external_lanes"])
    return {
        "schema": EVIDENCE_SCHEMA, "identity": identity,
        "portable_status": "PASS", "software_status": "INCOMPLETE",
        "operational_status": "UNQUALIFIED", "full_status": "INCOMPLETE",
        "results": results, "artifacts": software.inventory(work),
    }

def verification_authorities(path):
    document = software.load(path)
    software.exact(document, {"schema", "defaults", "lanes"}, "verification authority")
    if document["schema"] != "sema.software-verification-tools/v1":
        raise GateError("unknown verifier authority schema")
    software.exact(document["defaults"], {"node", "git"}, "default verifier tools")
    software.exact(document["lanes"], ENVIRONMENT_LANES, "managed verifier lanes")
    for lane, tools in document["lanes"].items():
        software.exact(tools, {"python"}, f"verifier tools for {lane}")
    for tools in [document["defaults"], *document["lanes"].values()]:
        for value in tools.values():
            if not isinstance(value, str) or not Path(value).is_absolute() or not Path(value).is_file() or not os.access(value, os.X_OK):
                raise GateError("verification authority requires explicit usable absolute executables")
    return document


def lane_receipts(values, manifest):
    expected = {row["id"] for row in manifest["external_lanes"]} - OPERATIONAL_LANES
    if expected != software.LANES:
        raise GateError("canonical manifest does not name the complete software lane registry")
    if not OPERATIONAL_LANES <= {row["id"] for row in manifest["external_lanes"]}:
        raise GateError("operational qualification limits are missing")
    selected = {}
    for value in values:
        lane, separator, name = value.partition("=")
        if not separator or lane not in expected or lane in selected or not Path(name).is_absolute():
            raise GateError("lane evidence requires each exact software LANE=ABSOLUTE_RECEIPT once")
        selected[lane] = Path(name)
    if set(selected) != expected:
        raise GateError(f"software qualification INCOMPLETE: missing lanes {sorted(expected - set(selected))}")
    return selected


def lane_subjects(path):
    document = software.load(path)
    software.exact(document, software.LANES, "caller-selected lane subjects")
    subjects = {}
    for lane, value in document.items():
        if not isinstance(value, str) or not Path(value).is_absolute() or not Path(value).is_file():
            raise GateError("each software lane requires an explicit actual compiled subject")
        subjects[lane] = Path(value)
    return subjects


def recorded_path(value):
    if not isinstance(value, str):
        raise GateError("recorded paths must be strings")
    path = PureWindowsPath(value) if PureWindowsPath(value).is_absolute() else PurePosixPath(value)
    if not path.is_absolute() or ".." in path.parts:
        raise GateError("recorded artifact path is not absolute and confined")
    return path


class PortableReplay:
    """Replay retained domain evidence without rerunning programs or rewriting history."""

    def __init__(self, root, manifest, report, work, binary, runtime_probe):
        self.root, self.manifest, self.report = root, manifest, report
        self.work = work.resolve(strict=True)
        self.identity = report["identity"]
        self.original = recorded_path(self.identity["artifact_directory"])
        self.commands = set()
        self.projects = set()
        if report["schema"] != EVIDENCE_SCHEMA or report["portable_status"] != "PASS":
            raise GateError("portable evidence is incomplete or uses a retired schema")
        if self.identity["scope"] != "full-manifest" or self.identity["selected_entry"] is not None:
            raise GateError("selected-entry evidence cannot qualify the full corpus")
        if self.identity["runtime_only"] is not False or self.identity["paired"] is not True:
            raise GateError("qualification requires complete independent CLI, tree and VM execution")
        expected_manifest = hashlib.sha256(json.dumps(manifest, sort_keys=True).encode()).hexdigest()
        if self.identity["manifest_sha256"] != expected_manifest:
            raise GateError("portable contract differs from the canonical manifest")
        if self.identity["binary_sha256"] != software.sha(binary) or self.identity["runtime_probe_sha256"] != software.sha(runtime_probe):
            raise GateError("portable evidence used different compiled subjects")
        software.equal(software.inventory(self.work), report["artifacts"], "retained portable artifact inventory")

    def path(self, original, *, file=True):
        original = recorded_path(str(original))
        try:
            relative = original.relative_to(self.original)
        except ValueError as error:
            raise GateError("portable artifact escapes its original owned attempt") from error
        path = self.work.joinpath(*relative.parts)
        if file:
            return software.relative_file(self.work, PurePosixPath(*relative.parts).as_posix())
        if not path.is_dir() or path.is_symlink() or not path.resolve().is_relative_to(self.work):
            raise GateError("portable project is absent or escapes retained work")
        return path

    def command(self, log, argv, cwd, profile, engine=None, stage="run", rejection=False, extra_env=None):
        original_log = recorded_path(str(log))
        file = self.path(original_log)
        envelope = software.load(file.with_name(file.name + ".execution.json"))
        software.exact(envelope, {"schema", "command", "environment"}, "portable execution")
        if envelope["schema"] != "sema.examples-execution/v1":
            raise GateError("portable execution lacks an actual command receipt")
        command = software.load(file.with_name(file.name + ".command.json"))
        software.exact(command, {"argv", "cwd", "pid", "started", "finished", "exit_code", "timed_out", "stdout", "stderr"}, "owned corpus command")
        software.equal(command, envelope["command"], "unchanged portable command history")
        software.equal(command["argv"], [str(value) for value in argv], "actual corpus invocation")
        if command["cwd"] != str(cwd) or command["timed_out"] is not False:
            raise GateError("portable command has wrong ownership root or did not finish")
        if type(command["pid"]) is not int or command["pid"] <= 0 or command["pid"] == 42523:
            raise GateError("portable command lacks a valid owned process identity")
        if any(type(command[key]) not in (int, float) or not math.isfinite(command[key]) for key in ("started", "finished")):
            raise GateError("portable command timestamps are malformed")
        duration = command["finished"] - command["started"]
        if duration < 0 or duration > stage_timeout(profile, stage) + 10:
            raise GateError("portable command exceeded its declared stage deadline")
        code = command["exit_code"]
        if type(code) is not int or (code <= 0 if rejection else code != 0):
            raise GateError("portable command exit does not prove its declared outcome")
        expected_env = {**profile["env"], "SEMA_STRICT": "1", "PYTHONDONTWRITEBYTECODE": "1"}
        if engine is not None:
            expected_env["SEMA_VM"] = "1" if engine == "vm" else "0"
        if extra_env is not None:
            expected_env.update(extra_env)
        actual_env = envelope["environment"]
        required = set(profile.get("required_environment", []))
        if set(actual_env) != set(expected_env) | required:
            raise GateError("portable execution environment has missing or extra authority")
        for key, value in expected_env.items():
            if actual_env[key] != value:
                raise GateError(f"portable execution environment drift: {key}")
        for key in required:
            recorded_path(actual_env[key])
        if command["stdout"] != file.name + ".stdout" or command["stderr"] != file.name + ".stderr":
            raise GateError("portable command output path mismatch")
        stdout = software.relative_file(file.parent, command["stdout"]).read_text()
        stderr = software.relative_file(file.parent, command["stderr"]).read_text()
        if file.read_text() != stdout + "\n--- stderr ---\n" + stderr:
            raise GateError("portable combined log differs from original streams")
        if str(original_log) in self.commands:
            raise GateError("portable tiers reused one command instead of independent execution")
        self.commands.add(str(original_log))
        return subprocess.CompletedProcess(argv, code, stdout, stderr)

    def admission(self, row, original_project, supplied):
        original_project = recorded_path(str(original_project))
        project = self.path(original_project, file=False)
        if str(original_project) in self.projects:
            raise GateError("portable consumers reused an execution root")
        self.projects.add(str(original_project))
        relative_project = PurePosixPath(row["project"])
        if tuple(original_project.parts[-len(relative_project.parts):]) != relative_project.parts:
            raise GateError("portable namespace root differs from its admitted project")
        base = original_project
        for _ in relative_project.parts:
            base = base.parent
        admission_file = self.path(base / "admission.json")
        software.equal(software.load(admission_file), supplied, "embedded admission receipt")
        names = row["source"] + row["metadata"] + row["data"]
        expected = {name: hashlib.sha256(admitted_bytes(self.root, row["project"] + "/" + name)).hexdigest() for name in names}
        software.exact(supplied, {"source_sha256", "packages"}, "source admission")
        software.equal(supplied["source_sha256"], expected, "current admitted input bytes")
        for name in names:
            if software.sha(self.path(base / "admitted-inputs" / name)) != expected[name]:
                raise GateError("immutable pre-execution input differs from admission")
        for name in row["source"] + row["metadata"]:
            if software.sha(admitted_file(project, name)) != expected[name]:
                raise GateError("consumer changed its admitted program or configuration")
        packages = []
        for package_id in row.get("packages", []):
            package = next(item for item in self.manifest["packages"] if item["id"] == package_id)
            hashes = {}
            for name in package["source"] + package["metadata"]:
                digest = hashlib.sha256(admitted_bytes(self.root, package["project"] + "/" + name)).hexdigest()
                if software.sha(self.path(base / "admitted-packages" / package_id / name)) != digest:
                    raise GateError("retained canonical package input differs")
                if software.sha(admitted_file(project / ".sema/packages" / package["namespace"], name)) != digest:
                    raise GateError("installed package differs from canonical source")
                hashes[name] = digest
            packages.append({"name": package["namespace"], "version": package["version"], "source_sha256": hashes})
            self.command(base / f"package-bootstrap-{package_id}.log", [self.identity["binary_path"], "add", str(base / package["project"])], original_project, {"env": {}}, stage="run")
        software.equal(supplied["packages"], packages, "installed package admission")
        return project, base

    def check(self, row, profile, engine, original_project, log, expected="success"):
        result = self.command(log, [self.identity["binary_path"], "check", str(original_project)], original_project, profile, engine, stage="check", rejection=expected == "rejection")
        if expected == "rejection":
            if result.returncode != 1 or result.stdout.strip():
                raise GateError("static rejection is not an ordinary checker rejection")
        elif result.stdout.strip() or result.stderr.strip() != "[sema] check: no problems found":
            raise GateError("positive retained check emitted diagnostics")

    def runtime(self, row, profile, engine, original_project, supplied, log):
        original_snapshot = recorded_path(str(log)).with_suffix(".json")
        extra = {
            "SEMA_EXAMPLE_ID": row["id"], "SEMA_EXAMPLE_PROFILE": profile["id"],
            "SEMA_EXAMPLE_CASE": profile.get("case_id", ""), "SEMA_EXAMPLE_PROJECT": str(original_project),
            "SEMA_EXAMPLE_VM": "1" if engine == "vm" else "0", "SEMA_EXAMPLE_RESULT": str(original_snapshot),
        }
        result = self.command(log, [self.identity["runtime_probe_path"], "--ignored", "--exact", "manifest_probe", "--nocapture"], original_project, profile, engine, stage="runtime", extra_env=extra)
        raw = software.load(self.path(original_snapshot))
        software.equal({key: value for key, value in supplied.items() if key != "behavioral_evidence"}, raw, "actual runtime snapshot")
        project = self.path(original_project, file=False)
        journal = self.path(raw["journal_path"]) if row.get("packages") and raw.get("journal_path") is not None else None
        check_runtime_snapshot(row, project, raw, engine, journal)
        observed = validate(row, profile, project, raw, result.stdout)
        software.equal(supplied["behavioral_evidence"], observed, "runtime domain observations")
        return raw

    def mutation(self, row, case, supplied):
        with tempfile.TemporaryDirectory(prefix="sema-case-replay-") as temporary:
            project = Path(temporary)
            for name in row["data"]:
                target = project / name
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(admitted_bytes(self.root, row["project"] + "/" + name))
            expected = apply_case(project, row, case)
        software.equal(supplied, expected, "declared input mutation replay")

    def cases(self, row, profile, record, baselines):
        expected_cases = profile.get("cases", [])
        supplied = record["consumer_cases"]
        if [case["id"] for case in supplied] != [case["id"] for case in expected_cases]:
            raise GateError("consumer case inventory is missing, reordered or duplicated")
        for case, item in zip(expected_cases, supplied):
            if item["status"] != "PASS" or item["expected"] != case["expected"] or set(item["engines"]) != {"tree", "vm"}:
                raise GateError("consumer case lacks complete paired execution")
            selected = {**profile, "case_id": case["id"], "args": case.get("args", profile["args"]), "validators": case["validators"]}
            compared = []
            for engine, arm in item["engines"].items():
                project, _ = self.admission(row, arm["cli_project"], arm["cli_admission"])
                self.mutation(row, case, arm["mutation"])
                software.equal(software.load(admitted_file(project, "consumer-mutation.json")), arm["mutation"], "actual CLI mutation receipt")
                self.check(row, selected, engine, arm["cli_project"], arm["logs"]["check"])
                argv = [self.identity["binary_path"], "run", arm["cli_project"]] + (["--vm"] if engine == "vm" else []) + ["--"] + selected["args"]
                result = self.command(arm["logs"]["run"], argv, arm["cli_project"], selected, engine, rejection=case["expected"] == "rejection")
                if case["expected"] == "rejection":
                    error = parse_cli_error(self.root, result.stdout + result.stderr)
                    if error["kind"] != case["error_kind"] or any((project / name).exists() for name in case["absent"]):
                        raise GateError("rejected consumer case differs or created accepted output")
                    software.equal(arm["typed_rejection"], error, "actual consumer rejection")
                    compared.append(error["kind"])
                else:
                    runtime_project, _ = self.admission(row, arm["runtime_project"], arm["runtime_admission"])
                    self.mutation(row, case, arm["runtime_mutation"])
                    software.equal(software.load(admitted_file(runtime_project, "consumer-mutation.json")), arm["runtime_mutation"], "actual runtime mutation receipt")
                    runtime_log = recorded_path(arm["logs"]["run"]).parent / "snapshot.log"
                    snapshot = self.runtime(row, selected, engine, arm["runtime_project"], arm["snapshot"], runtime_log)
                    observed = validate(row, selected, project, snapshot, result.stdout)
                    software.equal(arm["cli_behavioral_evidence"], observed, "CLI consumer domain evidence")
                    for relation in case.get("compare", []):
                        before = pointer(baselines[engine]["result"], relation["path"])
                        after = pointer(snapshot["result"], relation["path"])
                        same = type(before) is type(after) and before == after
                        if same != (relation["relation"] == "equal"):
                            raise GateError("consumer mutation did not preserve its declared causal relation")
                    compared.append((snapshot["result"], arm["snapshot"]["behavioral_evidence"]))
            software.equal(compared[0], compared[1], "consumer tree/VM domain parity")

    def replay(self):
        expected_profiles = [(row["id"], profile["id"]) for row in self.manifest["entries"] for profile in row["profiles"] if profile["lane"] != "external"]
        records = [record for record in self.report["results"] if "profile" in record]
        if [(record["entry"], record["profile"]) for record in records] != expected_profiles:
            raise GateError("portable profile inventory is incomplete, reordered or duplicated")
        for record in records:
            row = next(entry for entry in self.manifest["entries"] if entry["id"] == record["entry"])
            profile = next(profile for profile in row["profiles"] if profile["id"] == record["profile"])
            tiers = ["strict-check", "strict-cli-run", "runtime-typed", "required-assurance" if profile["assure"] else "benchmark-correctness"]
            if record["status"] != "PASS" or record["tiers"] != tiers or set(record["engines"]) != {"tree", "vm"}:
                raise GateError("portable profile lacks its mandatory execution tiers")
            baselines = {}
            compared = []
            for engine, arm in record["engines"].items():
                project, _ = self.admission(row, arm["project"], arm["admission"])
                self.check(row, profile, engine, arm["project"], arm["logs"]["check"], profile.get("check_expected", "success"))
                argv = [self.identity["binary_path"], "run", arm["project"]] + (["--vm"] if engine == "vm" else []) + ["--"] + profile["args"]
                result = self.command(arm["logs"]["run"], argv, arm["project"], profile, engine, rejection=profile["expected"] == "rejection")
                if profile["expected"] == "rejection":
                    error = parse_cli_error(self.root, result.stdout + result.stderr)
                    expected = read_json(self.root / "benchmarks/scientific-modular/qualifying-manifest.json")["rejections"][row["rejection"]]
                    if error["kind"] != expected["kind"] or error["stage"] != expected["stage"]:
                        raise GateError("benchmark typed rejection differs from canonical kind/stage")
                    software.equal(arm["typed_rejection"], error, "actual benchmark rejection")
                    compared.append((error["kind"], error["stage"]))
                    continue
                self.admission(row, arm["runtime_project"], arm["runtime_admission"])
                snapshot = self.runtime(row, profile, engine, arm["runtime_project"], arm["snapshot"], arm["logs"]["runtime"])
                baselines[engine] = snapshot
                software.equal(arm["cli_behavioral_evidence"], validate(row, profile, project, snapshot, result.stdout), "CLI domain observations")
                if profile["assure"]:
                    self.admission(row, arm["assurance_project"], arm["assurance_admission"])
                    assurance = self.command(arm["logs"]["assurance"], [self.identity["binary_path"], "assure", arm["assurance_project"], "--grade", row["grade"]], arm["assurance_project"], profile, engine, stage="assure")
                    assert_assure(assurance.stdout, row["grade"])
                compared.append((snapshot["result"], snapshot["calls"], arm["snapshot"]["behavioral_evidence"]))
            software.equal(compared[0], compared[1], "portable tree/VM result and call parity")
            self.cases(row, profile, record, baselines)
        external = [record for record in self.report["results"] if "profile" not in record]
        if [row["entry"] for row in external] != [row["id"] for row in self.manifest["external_lanes"]]:
            raise GateError("external qualification contract inventory differs")
        recorded_commands = {str(self.original.joinpath(*PurePosixPath(row["path"]).parts))[:-len(".command.json")] for row in self.report["artifacts"] if row["path"].endswith(".log.command.json")}
        if recorded_commands != self.commands:
            raise GateError("portable evidence has omitted or unbound command history")
        software.equal(software.inventory(self.work), self.report["artifacts"], "portable artifacts changed during replay")
        return {"profiles": len(records), "consumer_cases": sum(len(record["consumer_cases"]) for record in records), "engines": ["tree", "vm"]}


def qualify(root, manifest, binary, runtime_probe, portable_path, portable_work, receipts, subjects, authorities, binary_build, runtime_build):
    inventory(root, manifest)
    software.equal(manifest, software.load(root / "scripts/examples-manifest.json"), "canonical qualification contract")
    build_hashes = {"binary": software.sha(binary_build), "runtime_probe": software.sha(runtime_build)}
    if set(receipts) != software.LANES or set(subjects) != software.LANES:
        raise GateError("software qualification requires every lane and its actual compiled subject")
    portable_hash = software.sha(portable_path)
    portable = software.load(portable_path)
    software.exact(portable, {"schema", "identity", "portable_status", "software_status", "operational_status", "full_status", "results", "artifacts"}, "original portable evidence")
    if (portable["software_status"], portable["operational_status"], portable["full_status"]) != ("INCOMPLETE", "UNQUALIFIED", "INCOMPLETE"):
        raise GateError("qualify requires original portable evidence, not rewritten qualification output")
    defaults = authorities["defaults"]
    cli_build = software.validate_build(binary_build, root, binary, "cli", verification_tools=defaults)
    probe_build = software.validate_build(runtime_build, root, runtime_probe, "examples_run", verification_tools=defaults)
    software.equal(cli_build["source"], probe_build["source"], "compiler/probe build source identity")
    software.equal(cli_build["features"], probe_build["features"], "portable CLI/probe feature identity")
    actual_work = portable_work if portable_work is not None else Path(portable["identity"]["artifact_directory"])
    replay = PortableReplay(root, manifest, portable, actual_work, binary, runtime_probe).replay()
    qualified = {}
    for lane in sorted(receipts):
        tools = {**defaults, **authorities["lanes"].get(lane, {})}
        result = software.validate(receipts[lane], root, subjects[lane], verification_tools=tools)
        if result["schema"] != software.SCHEMA or result["lane"] != lane:
            raise GateError("software receipt was substituted for a different lane")
        software.equal(result["source"], cli_build["source"], f"current source for {lane}")
        qualified[lane] = {"receipt": str(receipts[lane]), "receipt_sha256": result["receipt_sha256"], "subject": result["binary"], "observations": result["observations"]}
    if set(qualified) != software.LANES or software.sha(portable_path) != portable_hash:
        raise GateError("software receipt set incomplete or original portable bytes changed")
    if build_hashes != {"binary": software.sha(binary_build), "runtime_probe": software.sha(runtime_build)}:
        raise GateError("compiled build receipt changed during qualification")
    result = {**portable, "software_status": "PASS", "operational_status": "UNQUALIFIED", "full_status": "INCOMPLETE"}
    result["results"] = [dict(row) for row in portable["results"]]
    for row in result["results"]:
        if "profile" not in row:
            row["status"] = "UNQUALIFIED" if row["entry"] in OPERATIONAL_LANES else "PASS"
    result["qualification"] = {
        "portable": {"path": str(portable_path), "sha256": portable_hash, "artifacts": str(actual_work.resolve()), "observations": replay},
        "builds": {"binary": {"path": str(binary_build), "sha256": build_hashes["binary"]}, "runtime_probe": {"path": str(runtime_build), "sha256": build_hashes["runtime_probe"]}},
        "source": cli_build["source"], "software_lanes": qualified,
        "operational_limits": sorted(OPERATIONAL_LANES),
    }
    return result


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command",choices=["inventory","isolate","run","runtime","qualify"])
    parser.add_argument("--root",type=Path,default=Path(__file__).resolve().parents[1])
    parser.add_argument("--manifest",type=Path)
    parser.add_argument("--binary",type=Path)
    parser.add_argument("--runtime-probe",type=Path)
    parser.add_argument("--work",type=Path)
    parser.add_argument("--evidence",type=Path)
    parser.add_argument("--parity",action="store_true")
    parser.add_argument("--portable-only",action="store_true",help="Explicit implementation subset; software INCOMPLETE and operational UNQUALIFIED remain visible")
    parser.add_argument("--id",help="Isolate or exercise one admitted entry; selected runs cannot qualify the full corpus")
    parser.add_argument("--portable-evidence",type=Path,help="Original portable receipt: input for qualify, separate output for a full run")
    parser.add_argument("--portable-artifacts",type=Path,help="Relocated original portable attempt directory")
    parser.add_argument("--lane-evidence",action="append",default=[],metavar="LANE=PATH")
    parser.add_argument("--lane-subjects",type=Path,help="Exact fourteen-lane map of caller-selected compiled subjects")
    parser.add_argument("--verification-tools",type=Path,help="Explicit default and lane-specific verifier authority")
    parser.add_argument("--binary-build-receipt",type=Path)
    parser.add_argument("--runtime-probe-build-receipt",type=Path)
    args=parser.parse_args()
    if args.id is not None and args.command in {"inventory", "qualify"}:
        parser.error("--id is only supported for isolate, run, and runtime")
    root=args.root.resolve()
    manifest=read_json(args.manifest or root/"scripts/examples-manifest.json")
    sources=inventory(root,manifest)
    if args.evidence is not None and args.evidence.exists():
        raise GateError("refusing to replace prior corpus evidence; select a fresh output")
    if args.command=="inventory":
        print(json.dumps({"sources":sources,"entries":[r["id"] for r in manifest["entries"]]},sort_keys=True))
        return
    if args.command == "isolate":
        if args.id is None or args.work is None:
            parser.error("isolate requires --id and a fresh --work root")
        row = next((row for row in manifest["entries"] if row["id"] == args.id),None)
        if row is None:
            raise GateError("cannot isolate an unclassified entry")
        project = isolate(root,manifest,row,args.work.resolve(),args.binary.resolve() if args.binary else None)
        print(json.dumps({"project":str(project)}))
        return
    if args.binary is None or args.runtime_probe is None:
        parser.error("run/runtime/qualify require actual --binary and --runtime-probe")
    for path in [args.binary,args.runtime_probe]:
        if not path.is_file() or (args.command != "qualify" and not os.access(path,os.X_OK)):
            raise GateError(f"actual executable missing: {path}")
    full = args.command == "qualify" or args.command == "run" and not args.portable_only
    if full:
        if args.id is not None or any(value is None for value in (
            args.evidence, args.portable_evidence, args.lane_subjects, args.verification_tools,
            args.binary_build_receipt, args.runtime_probe_build_receipt,
        )):
            parser.error("full software qualification requires separate --portable-evidence/--evidence, all lane receipts/subjects, verifier authority and both genuine build receipts; use --portable-only for implementation evidence")
        if args.evidence.resolve() == args.portable_evidence.resolve():
            parser.error("qualification cannot overwrite its original portable evidence")
        selected_receipts = lane_receipts(args.lane_evidence, manifest)
        selected_subjects = lane_subjects(args.lane_subjects)
        authorities = verification_authorities(args.verification_tools)
        authority_hashes = {
            "verification_tools": software.sha(args.verification_tools),
            "lane_subjects": software.sha(args.lane_subjects),
        }

    def qualify_selected(work):
        result = qualify(
            root, manifest, args.binary.resolve(), args.runtime_probe.resolve(),
            args.portable_evidence.resolve(), work, selected_receipts, selected_subjects,
            authorities, args.binary_build_receipt.resolve(), args.runtime_probe_build_receipt.resolve(),
        )
        actual = {"verification_tools": software.sha(args.verification_tools), "lane_subjects": software.sha(args.lane_subjects)}
        if actual != authority_hashes:
            raise GateError("caller-selected qualification authority changed during validation")
        result["qualification"]["caller_inputs"] = {
            "verification_tools": {"path": str(args.verification_tools.resolve()), "sha256": actual["verification_tools"]},
            "lane_subjects": {"path": str(args.lane_subjects.resolve()), "sha256": actual["lane_subjects"]},
        }
        return result

    if args.command == "qualify":
        evidence = qualify_selected(args.portable_artifacts)
        args.evidence.parent.mkdir(parents=True, exist_ok=True)
        software.save_new(args.evidence, evidence)
        print(json.dumps({"schema": EVIDENCE_SCHEMA, "software_status": evidence["software_status"], "operational_status": evidence["operational_status"], "full_status": evidence["full_status"], "evidence": str(args.evidence.resolve())}, sort_keys=True))
        return
    def perform(work):
        work = work.resolve()
        if args.evidence is not None and args.evidence.resolve().is_relative_to(work):
            raise GateError("the corpus receipt must remain outside its immutable artifact inventory")
        if work.exists() and any(work.iterdir()):
            raise GateError("refusing to alter a prior corpus attempt")
        work.mkdir(parents=True,exist_ok=True)
        try:
            evidence=run(root,manifest,args.binary.resolve(),args.runtime_probe.resolve(),work,args.command=="runtime",args.parity,args.id)
        except (GateError,software.Incomplete,KeyError,TypeError,ValueError,OSError,subprocess.SubprocessError) as error:
            failure = {"schema":EVIDENCE_SCHEMA,"portable_status":"FAIL","software_status":"FAIL","operational_status":"UNQUALIFIED","full_status":"FAIL",
                "error":str(error),"artifact_directory":str(work.resolve()),
                "partial":read_json(work/"partial-report.json") if (work/"partial-report.json").is_file() else None}
            if args.evidence:
                args.evidence.parent.mkdir(parents=True,exist_ok=True)
                software.save_new(args.evidence, failure)
            software.save_new(work/"failure.json", failure)
            raise
        if full:
            if args.portable_evidence.resolve().is_relative_to(work):
                raise GateError("original portable receipt must remain outside retained artifacts")
            args.portable_evidence.parent.mkdir(parents=True, exist_ok=True)
            software.save_new(args.portable_evidence, evidence)
            evidence = qualify_selected(work)
        if args.evidence:
            args.evidence.parent.mkdir(parents=True,exist_ok=True)
            software.save_new(args.evidence, evidence)
        print(json.dumps(evidence,sort_keys=True))
        if full and evidence["software_status"] != "PASS":
            raise GateError("software qualification INCOMPLETE; operational limits never substitute for missing software evidence")
    if args.work:
        perform(args.work)
    elif args.command == "run" or args.evidence:
        if args.evidence is None:
            parser.error("release run requires --evidence or explicit retained --work")
        archive = args.evidence.resolve().parent / (args.evidence.stem + "-artifacts")
        archive.mkdir(parents=True,exist_ok=True)
        # Retained private attempt directory: no cleanup of failure logs,
        # returned snapshots, admitted identities or actual output artifacts.
        perform(Path(tempfile.mkdtemp(prefix="attempt-",dir=archive)))
    else:
        with tempfile.TemporaryDirectory(prefix="sema-examples-") as tmp:
            perform(Path(tmp))

if __name__=="__main__":
    try:
        main()
    except (GateError,software.Incomplete,KeyError,TypeError,ValueError,OSError,subprocess.SubprocessError) as error:
        print(f"examples gate: FAIL: {error}",file=sys.stderr)
        raise SystemExit(1)
