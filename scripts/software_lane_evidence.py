#!/usr/bin/env python3
"""Owned software-lane execution and independent source/build-bound validation.

Receipts are local, unsigned evidence, not remote attestations or operational approval.
Only the canonical build producer can originate build command evidence; validation
replays identity/content checks, never executes caller-provided command records.
"""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path, PurePosixPath, PureWindowsPath
import platform
import re
import shutil
import signal
import stat
import subprocess
import sys
import time
import zipfile
RUNNER_SHA256 = hashlib.sha256(Path(__file__).read_bytes()).hexdigest()

SCHEMA = "sema.software-lane-evidence/v1"
BUILD_SCHEMA = "sema.software-build/v1"
NATIVE = frozenset({"quarks-upstream-oracle", "lean-development", "graphrag-serving", "magna-live", "biology-live-atomic", "biology-calibration", "biology-decode", "runtime-tracing-v3-performance", "scientific-modular-performance"})
SDK = frozenset({"python-host-sdk", "node-host-sdk", "pilot-showcase", "real-sdk", "library-model"})
LANES = NATIVE | SDK
KINDS = frozenset({"cli", "examples_run", "quarks_workflow_parity", "python-wheel", "node-addon"})
PLATFORMS = frozenset({"macos-arm64", "linux-x86_64", "windows-x86_64"})
MAX_JSON = 64 * 1024 * 1024
MAX_ENTRIES = 200000
SECRET_NAMES = {"token", "stored_tokens", "credentials", "credentials.json", ".env", "id_rsa", "id_ed25519", ".netrc", ".npmrc", ".pypirc"}
RECEIPT_KEYS = {"schema", "lane", "source", "binary", "build", "settings", "prerequisites", "inputs", "environments", "work", "proof", "artifacts", "observations", "validator"}
BUILD_KEYS = {"schema", "kind", "source", "tools", "features", "target_dir", "cargo_home", "work", "commands", "cargo_artifacts", "subjects", "payloads", "artifacts", "environment", "dependencies", "tool_payloads", "source_root", "host", "native_environment", "native_inputs", "retained", "work_directory"}
BUILD_KEYS.add("producer")


class Incomplete(RuntimeError):
    """Invalid evidence or a missing explicit prerequisite; never qualification."""


def need(condition, message):
    if not condition:
        raise Incomplete(message)


def exact(value, keys, label):
    need(type(value) is dict and set(value) == set(keys), f"{label}: unknown/missing fields")


def equal(actual, expected, label):
    need(type(actual) is type(expected), f"{label}: type differs")
    if isinstance(actual, dict):
        need(actual.keys() == expected.keys(), f"{label}: keys differ")
        for key in actual:
            equal(actual[key], expected[key], f"{label}.{key}")
    elif isinstance(actual, list):
        need(len(actual) == len(expected), f"{label}: length differs")
        for a, b in zip(actual, expected):
            equal(a, b, label)
    else:
        need(actual == expected, f"{label}: value differs")


def bounded(value, depth=0, counter=None):
    counter = [0] if counter is None else counter
    counter[0] += 1
    need(depth <= 64 and counter[0] <= 2000000, "JSON exceeds structural bound")
    if type(value) is dict:
        for key, item in value.items():
            need(type(key) is str and len(key) <= 16384, "invalid JSON key")
            bounded(item, depth + 1, counter)
    elif type(value) is list:
        for item in value:
            bounded(item, depth + 1, counter)
    elif type(value) is float:
        need(math.isfinite(value), "nonfinite JSON number")
    else:
        need(value is None or type(value) in (str, int, bool), "unsupported JSON value")
        if type(value) is str:
            need(len(value) <= MAX_JSON, "oversized JSON string")


def loads(raw):
    need(len(raw) <= MAX_JSON, "JSON exceeds byte bound")
    def pairs(items):
        result = {}
        for key, value in items:
            need(key not in result, f"duplicate JSON key: {key}")
            result[key] = value
        return result
    def bad(value):
        raise Incomplete(f"nonfinite JSON number: {value}")
    try:
        result = json.loads(raw, object_pairs_hook=pairs, parse_constant=bad)
        bounded(result)
        return result
    except (ValueError, RecursionError) as error:
        raise Incomplete(f"invalid bounded JSON: {error}") from error


def load(path):
    path = Path(path)
    need(path.stat().st_size <= MAX_JSON, f"oversized JSON: {path}")
    return loads(path.read_bytes())


def canonical(value):
    bounded(value)
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False, allow_nan=False).encode()


def sha(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def save_new(path, value):
    data = canonical(value) + b"\n"
    need(len(data) <= MAX_JSON, "receipt exceeds bounded JSON size; no success receipt written")
    with Path(path).open("xb") as stream:
        stream.write(data)


def nonsecret(path, *, public_source=False, public_within=None):
    # A published package (public_within: its root in the offline Cargo cache) is public source; its module
    # directories (winnow's src/token, windows-sys's Security/Credentials) are not credentials, so only the
    # path up to that root is checked against credential names.
    checked = Path(path).parts
    if public_within is not None:
        need(Path(path).is_relative_to(public_within), f"input outside its published package: {path}")
        checked = Path(public_within).parts
    need(not any(part.lower() in SECRET_NAMES for part in checked) and (public_source or Path(path).suffix.lower() not in {".pem", ".key"}), f"credential-like input refused: {path}")


def absolute(path):
    path = Path(path)
    need(path.is_absolute() and ".." not in path.parts, f"explicit absolute path required: {path}")
    return path


def no_links(path):
    path = absolute(path)
    # macOS's OS-owned aliases are not caller-controlled evidence symlinks.
    aliases = {"/tmp": "/private/tmp", "/var": "/private/var", "/etc": "/private/etc"} if sys.platform == "darwin" else {}
    for part in (path, *path.parents):
        need(not getattr(part, "is_junction", lambda: False)(), f"junction path refused: {path}")
        if part.is_symlink():
            need(aliases.get(str(part)) == str(part.resolve()), f"symlink path refused: {path}")
    return path.resolve(strict=False)


def identity(path, *, allow_link=False, confined=None, public_source=False, public_within=None):
    path = absolute(path)
    nonsecret(path, public_source=public_source, public_within=public_within)
    if not allow_link:
        no_links(path)
    resolved = path.resolve(strict=True)
    if confined is not None:
        need(resolved.is_relative_to(Path(confined).resolve()), f"input escapes admitted root: {path}")
    need(resolved.is_file(), f"regular input missing: {path}")
    need(resolved.stat().st_size <= 128 * 1024**3, f"input exceeds file size bound: {path}")
    links = [{"path": str(part), "target": os.readlink(part)} for part in reversed((path, *path.parents)) if part.is_symlink()]
    return {"path": str(path), "resolved": str(resolved), "links": links, "bytes": resolved.stat().st_size, "sha256": sha(resolved)}


def relative_file(work, name):
    need(type(name) is str and name != "", "empty artifact path")
    relative = PurePosixPath(name)
    need(not relative.is_absolute() and ".." not in relative.parts and relative.as_posix() == name, f"unsafe artifact path: {name}")
    path = no_links(Path(work) / name)
    need(path.is_file() and path.resolve().is_relative_to(Path(work).resolve()), f"missing/confined artifact: {name}")
    return path


def inventory(work, excluded=()):
    work = no_links(Path(work))
    result, pending, count = [], [(work, 0)], 0
    while pending:
        directory, depth = pending.pop()
        need(depth <= 64, "artifact depth exceeds bound")
        for path in sorted(directory.iterdir()):
            count += 1
            need(count <= MAX_ENTRIES, "artifact count exceeds bound")
            relative = path.relative_to(work).as_posix()
            if relative.split("/")[0] in excluded:
                continue
            need(not path.is_symlink() and not getattr(path, "is_junction", lambda: False)(), f"symlink/junction artifact refused: {relative}")
            mode = path.stat().st_mode
            if stat.S_ISDIR(mode):
                pending.append((path, depth + 1))
            else:
                need(stat.S_ISREG(mode), f"nonregular artifact: {relative}")
                need(path.stat().st_size <= 128 * 1024**3, f"artifact exceeds file size bound: {relative}")
                result.append({"path": relative, "bytes": path.stat().st_size, "sha256": sha(path)})
    return sorted(result, key=lambda item: item["path"])


def fresh(root, work, receipt):
    root, work, receipt = no_links(root), no_links(work), no_links(receipt)
    need(root.is_dir() and work.is_dir() and not any(work.iterdir()), "work must be an existing fresh empty owned directory")
    need(not work.is_relative_to(root) and not root.is_relative_to(work), "work must be outside source")
    need(not receipt.is_relative_to(work) and not receipt.is_relative_to(root), "receipt must be outside work and source")
    need(not receipt.exists(), "refusing to replace prior evidence")
    return root, work, receipt


def clean_env():
    result = {"PATH": "/usr/bin:/bin", "LC_ALL": "C"}
    if os.name == "nt":
        system = os.environ.get("SystemRoot")
        need(system and Path(system).is_absolute(), "native Windows SystemRoot missing")
        result.update({"SystemRoot": system, "WINDIR": system, "PATH": str(Path(system) / "System32")})
    return result


def capture(argv, cwd, *, env=None):
    result = subprocess.run([str(item) for item in argv], cwd=cwd, env=env if env is not None else clean_env(), stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=120)
    need(result.returncode == 0, f"identity command failed: {argv[0]}: {result.stderr.decode(errors='replace')[:1000]}")
    need(len(result.stdout) <= MAX_JSON, "identity output exceeds bound")
    return result.stdout


def source_identity(root, tools):
    root = no_links(root)
    need(sha(root / "scripts/software_lane_evidence.py") == RUNNER_SHA256, "executing common runner differs from supplied source; restart from finalized source")
    for helper in ("software_lane_environment.py", "software_lane_windows.py"):
        need(sha(root / "scripts" / helper) == sha(Path(__file__).with_name(helper)), f"executing helper differs from supplied source: {helper}")
    git = tools["git"]
    def git_output(*args, directory=root):
        return capture([git, "-C", directory, *args], root)
    records, gitlinks = [], []
    def collect(directory, prefix="", depth=0):
        need(depth <= 8, "gitlink recursion exceeds bound")
        entries = git_output("ls-files", "--stage", "-z", directory=directory).split(b"\0")
        for entry in entries:
            if not entry:
                continue
            header, raw_name = entry.split(b"\t", 1)
            mode, object_id, stage = header.decode().split()
            name = raw_name.decode("utf-8")
            need(stage == "0", "unresolved index stage")
            path = directory / name
            label = prefix + name
            if mode == "160000":
                head = git_output("rev-parse", "HEAD", directory=path).decode().strip()
                tree = git_output("rev-parse", "HEAD^{tree}", directory=path).decode().strip()
                gitlinks.append({"path": label, "index": object_id, "commit": head, "tree": tree})
                collect(path, label + "/", depth + 1)
            elif mode == "120000":
                # A committed link (the harness materializes skills as links into its gitlink) is a git blob holding
                # its target path: bind those bytes, never the target, and admit only targets inside the source root.
                need(path.is_symlink(), f"tracked link is not a link: {label}")
                need(path.resolve().is_relative_to(root.resolve()), f"tracked link escapes the source root: {label}")
                target = os.readlink(path).encode("utf-8")
                records.append({"path": label, "mode": mode, "sha256": hashlib.sha256(target).hexdigest(), "bytes": len(target)})
            else:
                need(path.exists(), f"tracked source missing: {label}")
                item = identity(path, public_source=True)
                records.append({"path": label, "mode": mode, "sha256": item["sha256"], "bytes": item["bytes"]})
            need(len(records) <= MAX_ENTRIES, "source inventory exceeds bound")
    collect(root)
    # These producer/validator inputs must bind even before git add.
    for path in sorted(path for path in (root / "scripts").iterdir() if path.is_file()):
        label = path.relative_to(root).as_posix()
        if not any(row["path"] == label for row in records):
            item = identity(path)
            records.append({"path": label, "mode": "100644", "sha256": item["sha256"], "bytes": item["bytes"]})
    module = root / "docs-site/scripts/compiler-identity.mjs"
    node_code = "import {pathToFileURL} from 'node:url'; const m=await import(pathToFileURL(process.argv[1])); console.log(m.compilerDigest(process.argv[2]));"
    compiler = capture([tools["node"], "--input-type=module", "-e", node_code, module, root], root).decode().strip()
    need(re.fullmatch(r"[0-9a-f]{64}", compiler) is not None, "invalid canonical compiler digest")
    manifest_path = root / "scripts/examples-manifest.json"
    manifest = load(manifest_path)
    return {"commit": git_output("rev-parse", "HEAD").decode().strip(), "tree": git_output("rev-parse", "HEAD^{tree}").decode().strip(), "gitlinks": sorted(gitlinks, key=lambda row: row["path"]), "files": sorted(records, key=lambda row: row["path"]), "compiler_sha256": compiler, "compiler_identity_module": {"path": "docs-site/scripts/compiler-identity.mjs", "bytes": module.stat().st_size, "sha256": sha(module)}, "manifest_sha256": sha(manifest_path), "manifest_canonical_sha256": hashlib.sha256(canonical(manifest)).hexdigest()}


def module(root, sdk):
    path = root / "scripts" / ("software_lane_sdk.py" if sdk else "software_lane_native.py")
    need(path.is_file(), f"install concrete lane module first: {path}")
    spec = importlib.util.spec_from_file_location("_sema_lane_sdk" if sdk else "_sema_lane_native", path)
    result = importlib.util.module_from_spec(spec)
    previous = sys.dont_write_bytecode
    try:
        sys.dont_write_bytecode = True
        spec.loader.exec_module(result)
    finally:
        sys.dont_write_bytecode = previous
    return result


def admitted_settings(settings):
    need(type(settings) is dict, "settings must be an object")
    for key, value in settings.items():
        need(type(key) is str and type(value) is str, "settings are named explicit paths only")
        nonsecret(absolute(value))
    return settings


def input_identity(lane, root, settings, producer):
    admitted_settings(settings)
    if lane in SDK:
        rows = producer.input_files(lane, root, settings)
    else:
        required = producer.required_inputs(lane, root, settings)
        rows = [{"path": str(root / name), "role": "source", "required": True} for name in required["source_files"]]
        rows += [{"path": name, "role": "external", "required": True} for name in required["external_files"]]
    if lane == "lean-development":
        kernel = Path(settings["lean"]).resolve(strict=True).parent.parent / "lib/lean"
        need(kernel.is_dir(), "supply genuine Lean distribution with its immutable lib/lean kernel/library payload, not an elan shim")
        rows += [{"path": str(kernel / item["path"]), "role": "managed-tool-payload", "required": True} for item in inventory(kernel)]
    result = []
    for row in rows:
        exact(row, {"path", "role", "required"}, "required input")
        need(row["required"] is True, "optional evidence input refused")
        confined = None
        if row["role"] == "offline-model-asset":
            matches = [Path(settings[key]) for key in ("hf_home", "easyocr_home", "model_config_root") if key in settings and Path(row["path"]).is_relative_to(Path(settings[key]))]
            need(len(matches) == 1, "asset has no unique admitted root")
            confined = matches[0]
        tool = row["path"] in [settings[key] for key in ("python", "quarks_python", "biology_python", "node", "lean", "ffmpeg", "chromium") if key in settings]
        result.append({"role": row["role"], "identity": identity(row["path"], allow_link=tool or confined is not None, confined=confined)})
    result.sort(key=lambda row: (row["identity"]["path"], row["role"]))
    need(len(result) <= MAX_ENTRIES and len({(row["identity"]["path"], row["role"]) for row in result}) == len(result), "duplicate/excessive input records")
    return result


def prerequisites_for(lane, prerequisites):
    prerequisites = {"builds": {}, "environments": {}} if prerequisites is None else prerequisites
    exact(prerequisites, {"builds", "environments"}, "prerequisites")
    required_builds = {"quarks_test_binary"} if lane == "quarks-upstream-oracle" else set()
    exact(prerequisites["builds"], required_builds, "compiled prerequisites")
    exact(prerequisites["environments"], {"quarks_python"} if lane == "quarks-upstream-oracle" else {"biology_python"} if lane == "biology-live-atomic" else set(), "environment prerequisites")
    for path in prerequisites["builds"].values():
        nonsecret(absolute(path))
    return prerequisites


def verification_identity(tools, lane):
    exact(tools, {"node", "git"} | ({"python"} if "python" in tools else set()), "caller-admitted verification tools")
    if lane in {"quarks-upstream-oracle", "biology-live-atomic", "biology-decode"}:
        need("python" in tools, "explicit caller-admitted managed verification Python required")
    result = {"tools": {name: identity(path, allow_link=True) for name, path in tools.items()}}
    result["python"] = identity(Path(sys.executable).absolute(), allow_link=True)
    result["packages"] = {}
    if lane == "real-sdk":
        import importlib.metadata
        package = importlib.metadata.distribution("Pillow")
        need(package.files is not None, "validator Pillow payload inventory missing")
        result["packages"]["Pillow"] = {"version": package.version, "files": [identity(Path(package.locate_file(path)).absolute(), allow_link=True) for path in sorted(package.files) if not str(path).endswith(".pyc")]}
    return result


def environment_identities(lane, root, settings, prerequisites, verification_tools):
    if not prerequisites["environments"]:
        return {}
    path = root / "scripts/software_lane_environment.py"
    spec = importlib.util.spec_from_file_location("_sema_lane_environment", path)
    helper = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(helper)
    result = {}
    for name, config in prerequisites["environments"].items():
        need(settings[name] == verification_tools.get("python"), "receipt-selected interpreter lacks exact lexical caller authorization")
        need(config.get("git") == verification_tools["git"], "receipt-selected Git lacks caller authorization")
        if name == "biology_python":
            need(Path(config["lock"]).resolve() == root / "examples/biological-computer/uv.lock", "biology must use canonical uv.lock")
        result[name] = helper.validate_environment(Path(settings[name]), config)
    return result


def scientific_build_binding(platform_name, bundle, paths, build):
    expected = {"macos-arm64": ("Darwin", "arm64"), "linux-x86_64": ("Linux", "x86_64"), "windows-x86_64": ("Windows", "amd64")}[platform_name]
    equal((build["host"]["system"], build["host"]["machine"]), expected, "scientific native build host")
    executor = load(relative_file(bundle, paths["executor"]))
    for name in ("cargo", "rustc"):
        need(executor["tools"][name]["binary_sha256"] == build["tools"][name]["sha256"] and executor["tools"][name]["path"] == build["tools"][name]["path"], "scientific executor differs from actual build compiler tools")
    path_type = PureWindowsPath if expected[0] == "Windows" else PurePosixPath
    source_root = path_type(build["source_root"])
    attempts = load(relative_file(bundle, paths["attempts"]))
    need(type(attempts) is list and attempts, "complete scientific attempt inventory required")
    selected = {"command": paths["command"], "report": paths["report"]}
    need(selected in attempts, "scientific selected command absent from retained attempts")
    seen, previous = set(), None
    for attempt in attempts:
        exact(attempt, {"command", "report"}, "scientific attempt")
        need(attempt["command"] not in seen, "duplicate scientific attempt command")
        seen.add(attempt["command"])
        command = load(relative_file(bundle, attempt["command"]))
        exact(command, {"argv", "cwd", "pid", "started", "finished", "exit_code", "timed_out", "stdout", "stderr"}, "owned scientific command")
        argv = command["argv"]
        need(type(argv) is list and len(argv) == 14, "scientific command must be canonical isolated Python benchmark invocation")
        equal(argv[:4], [build["producer"]["path"], "-I", "-B", str(source_root / "benchmarks/scientific-modular/benchmark.py")], "source-bound native benchmark producer")
        equal(argv[4::2], ["--sema", "--rustc", "--cargo", "--json-out", "--report-out"], "scientific qualifying option inventory")
        equal(argv[5:10:2], [build["subjects"][0]["path"], build["tools"]["rustc"]["path"], build["tools"]["cargo"]["path"]], "scientific source-bound subjects/tools")
        need(path_type(argv[11]).is_absolute() and path_type(argv[13]).is_absolute(), "scientific output paths must be actual absolute paths")
        need(path_type(argv[13]).name == PurePosixPath(attempt["report"]).name, "scientific retained report differs from owned command output")
        equal(command["cwd"], str(source_root), "scientific actual command cwd")
        need(type(command["pid"]) is int and command["pid"] > 0 and command["pid"] != 42523, "scientific command is not owned")
        need(type(command["started"]) in (int, float) and type(command["finished"]) in (int, float) and command["finished"] >= command["started"], "scientific attempt chronology invalid")
        need(previous is None or command["started"] >= previous, "scientific attempts out of chronological order")
        previous = command["finished"]
        need(type(command["timed_out"]) is bool and (command["exit_code"] is None or type(command["exit_code"]) is int), "invalid scientific command result")
        for stream in ("stdout", "stderr"):
            relative_file(bundle, command[stream])
        relative_file(bundle, attempt["report"])
        if attempt == selected:
            need(command["exit_code"] == 0 and command["timed_out"] is False, "incomplete selected scientific attempt")
            need(path_type(argv[11]).name == PurePosixPath(paths["shard"]).name, "selected scientific shard differs from command")


def build_bindings(root, binary, build_receipt, settings, prerequisites, verification_tools):
    bindings = {"cli": (Path(build_receipt), binary, "cli")}
    runtime_contexts = {}
    if "native_build_receipt" in settings:
        bindings["native_wheel"] = (Path(settings["native_build_receipt"]), Path(settings["native_wheel"]), "python-wheel")
    if "addon_build_receipt" in settings:
        bindings["addon"] = (Path(settings["addon_build_receipt"]), Path(settings["addon"]), "node-addon")
    if "quarks_test_binary" in prerequisites["builds"]:
        bindings["quarks_test_binary"] = (Path(prerequisites["builds"]["quarks_test_binary"]), Path(settings["quarks_test_binary"]), "quarks_workflow_parity")
    if "scientific_bundles" in settings:
        bundle = no_links(Path(settings["scientific_bundles"]))
        index = load(bundle / "index.json")
        exact(index, PLATFORMS, "native scientific platform collection")
        for platform in sorted(PLATFORMS):
            subject = relative_file(bundle, index[platform]["binary"])
            bindings[platform] = (relative_file(bundle, index[platform]["build_receipt"]), subject, "cli")
    if "runtime_subjects" in settings:
        runtime_bundle = no_links(Path(settings["runtime_subjects"]))
        runtime_index = load(runtime_bundle / "index.json")
        exact(runtime_index, {"schema", "attempts"}, "runtime native subject index")
        need(runtime_index["schema"] == "sema.runtime-tracing-native-subjects/v1" and type(runtime_index["attempts"]) is dict and len(runtime_index["attempts"]) == 2, "first two native runtime attempt subjects required")
        for attempt_id, attempt in sorted(runtime_index["attempts"].items()):
            exact(attempt, {"executor", "binaries"}, "runtime native subject attempt")
            executor = load(relative_file(runtime_bundle, attempt["executor"]))
            need(type(attempt["binaries"]) is dict and attempt["binaries"], "runtime measured binary inventory missing")
            for actual_path, entry in sorted(attempt["binaries"].items()):
                exact(entry, {"binary", "archive", "archive_member", "build_receipt"}, "runtime native compiled subject")
                name = "runtime/" + attempt_id + "/" + hashlib.sha256(actual_path.encode()).hexdigest()
                bindings[name] = (relative_file(runtime_bundle, entry["build_receipt"]), relative_file(runtime_bundle, entry["binary"]), "cli")
                runtime_contexts[name] = (actual_path, executor)
    result = {}
    for name, (receipt, subject, kind) in bindings.items():
        validated = validate_build(receipt, root, subject=subject, kind=kind, verification_tools=verification_tools)
        if name in PLATFORMS:
            scientific_build_binding(name, bundle, index[name], validated)
        if name in runtime_contexts:
            actual_path, executor = runtime_contexts[name]
            need(validated["host"]["system"] == "Darwin" and validated["host"]["machine"] == "arm64", "runtime measurement build is not native Darwin-arm64")
            equal(validated["subjects"][0]["path"], actual_path, "actual measured runtime build subject")
            for tool in ("rustc", "cargo"):
                need(executor["tools"][tool]["path"] == validated["tools"][tool]["path"] and executor["tools"][tool]["binary_sha256"] == validated["tools"][tool]["sha256"], "runtime native executor differs from actual build tools")
        result[name] = {"receipt": identity(receipt), "subject": identity(subject), "kind": kind, "source": validated["source"]}
    return result


def parent_identity(lane, root, binary, settings, source, builds, stack, verification_tools):
    if lane != "biology-decode":
        return
    parent_path = Path(settings["frame_producer_evidence"])
    parent = load(parent_path)
    need(parent.get("lane") == "biology-live-atomic", "decode parent is not live atomic evidence")
    validate(parent_path, root, binary, _stack=stack, verification_tools=verification_tools)
    equal(parent["source"], source, "biological parent source")
    equal(parent["binary"], identity(binary), "biological parent binary")
    equal(parent["build"]["cli"], builds["cli"], "biological parent actual build")
    frame = Path(settings["frame"])
    expected = {"frame-before.response", "frame-after.response"}
    need(frame.name in expected, "decode requires an actual named retained atomic frame")
    need(frame.resolve() == (Path(parent["work"]) / frame.name).resolve(), "frame is not the parent's retained artifact")
    need(parent["proof"]["artifacts"].get(frame.name) == sha(frame), "frame not bound by genuine parent proof")


def linked_parent_artifacts(lane, work, settings, proof):
    if lane == "biology-decode":
        need(sha(relative_file(work, proof["producer"])) == sha(settings["frame_producer_evidence"]), "copied biological parent differs from recursively validated actual receipt")
        need(sha(relative_file(work, proof["frame"])) == sha(settings["frame"]), "decoded frame differs from actual retained parent frame")


def linked_performance_artifacts(work, settings, proof):
    # Concrete native validators consume these retained copies, not settings'
    # originals. Bind the entire tree, including receipts and failing attempts.
    for setting, field in (("scientific_bundles", "bundles"), ("runtime_subjects", "subjects")):
        if setting not in settings:
            continue
        name = proof[field]
        need(type(name) is str and name and not PurePosixPath(name).is_absolute() and ".." not in PurePosixPath(name).parts and PurePosixPath(name).as_posix() == name, "unsafe retained performance tree")
        retained = no_links(work / name)
        equal(inventory(retained), inventory(no_links(Path(settings[setting]))), "retained performance tree differs from admitted original")


def produce(lane, root: Path, work: Path, binary: Path, settings: dict, build_receipt: Path, receipt: Path, prerequisites=None, *, verification_tools):
    need(lane in LANES, f"unknown software lane: {lane}")
    root, work, receipt = fresh(absolute(root), absolute(work), absolute(receipt))
    binary = no_links(absolute(binary))
    settings = admitted_settings(settings)
    prerequisites = prerequisites_for(lane, prerequisites)
    validator = verification_identity(verification_tools, lane)
    attempt = receipt.with_name(receipt.name + ".attempt.json")
    save_new(attempt, {"schema": "sema.software-lane-attempt/v1", "lane": lane, "work": str(work), "started": time.time(), "pid": os.getpid()})
    try:
        build_data = load(build_receipt)
        need(build_data.get("schema") == BUILD_SCHEMA, "canonical software build receipt required")
        source = source_identity(root, verification_tools)
        producer = module(root, lane in SDK)
        inputs = input_identity(lane, root, settings, producer)
        environments = environment_identities(lane, root, settings, prerequisites, verification_tools)
        builds = build_bindings(root, binary, build_receipt, settings, prerequisites, verification_tools)
        parent_identity(lane, root, binary, settings, source, builds, {str(receipt)}, verification_tools)
        proof = producer.produce(lane, root, work, binary, settings)
        linked_parent_artifacts(lane, work, settings, proof)
        linked_performance_artifacts(work, settings, proof)
        observations = producer.validate(lane, root, work, binary, settings, proof)
        equal(source_identity(root, verification_tools), source, "source changed during lane execution")
        equal(input_identity(lane, root, settings, producer), inputs, "inputs changed during lane execution")
        equal(environment_identities(lane, root, settings, prerequisites, verification_tools), environments, "environment changed during lane execution")
        equal(build_bindings(root, binary, build_receipt, settings, prerequisites, verification_tools), builds, "build changed during lane execution")
        equal(verification_identity(verification_tools, lane), validator, "validator changed during lane execution")
        data = {"schema": SCHEMA, "lane": lane, "source": source, "binary": identity(binary), "build": builds, "settings": settings, "prerequisites": prerequisites, "inputs": inputs, "environments": environments, "work": str(work), "proof": proof, "artifacts": inventory(work, ("home", "tmp") if lane in SDK else ()), "observations": observations, "validator": validator}
        save_new(receipt, data)
        return data
    except Exception as error:
        save_new(receipt.with_name(receipt.name + ".failure.json"), {"schema": "sema.software-lane-failure/v1", "lane": lane, "work": str(work), "finished": time.time(), "error": str(error)})
        raise


def validate(receipt: Path, root: Path, binary: Path, work: Path | None = None, *, verification_tools, _stack=None):
    receipt, root, binary = no_links(absolute(receipt)), no_links(absolute(root)), no_links(absolute(binary))
    stack = set() if _stack is None else set(_stack)
    need(str(receipt) not in stack and len(stack) < 8, "cyclic/excessively nested parent evidence")
    stack.add(str(receipt))
    need(receipt.stat().st_size <= MAX_JSON, "oversized software receipt")
    raw_receipt = receipt.read_bytes()
    data = loads(raw_receipt)
    receipt_sha = hashlib.sha256(raw_receipt).hexdigest()
    exact(data, RECEIPT_KEYS, "software receipt")
    need(data["schema"] == SCHEMA and data["lane"] in LANES, "unknown software receipt schema/lane")
    lane = data["lane"]
    equal(data["validator"], verification_identity(verification_tools, lane), "independent validator identity")
    recorded = no_links(absolute(data["work"]))
    work = recorded if work is None else no_links(absolute(work))
    need(work.is_dir() and not work.is_relative_to(root) and not receipt.is_relative_to(work), "invalid work/receipt placement")
    equal(data["binary"], identity(binary), "compiled CLI subject")
    settings = admitted_settings(data["settings"])
    prerequisites = prerequisites_for(lane, data["prerequisites"])
    build_path = Path(data["build"]["cli"]["receipt"]["path"])
    build = load(build_path)
    need(build.get("schema") == BUILD_SCHEMA, "canonical source/tool/command build receipt required")
    source = source_identity(root, verification_tools)
    equal(data["source"], source, "source identity")
    builds = build_bindings(root, binary, build_path, settings, prerequisites, verification_tools)
    equal(data["build"], builds, "compiled subjects/builds")
    producer = module(root, lane in SDK)
    equal(data["inputs"], input_identity(lane, root, settings, producer), "required input identity")
    equal(data["environments"], environment_identities(lane, root, settings, prerequisites, verification_tools), "installed environment identity")
    equal(data["artifacts"], inventory(work, ("home", "tmp") if lane in SDK else ()), "exact artifact inventory")
    parent_identity(lane, root, binary, settings, source, builds, stack, verification_tools)
    linked_parent_artifacts(lane, work, settings, data["proof"])
    linked_performance_artifacts(work, settings, data["proof"])
    kwargs = {"recorded_work": recorded} if work != recorded else {}
    observations = producer.validate(lane, root, work, binary, settings, data["proof"], **kwargs)
    equal(data["observations"], observations, "independent lane observations")
    equal(source_identity(root, verification_tools), source, "source changed during independent validation")
    equal(input_identity(lane, root, settings, producer), data["inputs"], "inputs changed during independent validation")
    equal(identity(binary), data["binary"], "compiled subject changed during independent validation")
    need(sha(receipt) == receipt_sha, "receipt changed during independent validation")
    return {"schema": SCHEMA, "lane": lane, "source": source, "binary": identity(binary), "receipt_sha256": receipt_sha, "observations": observations}


def owned_command(work, label, argv, cwd, env, *, timeout_seconds=3600, allow_failure=False):
    need(os.name in {"posix", "nt"}, "unsupported native process platform")
    need(type(timeout_seconds) in (int, float) and math.isfinite(timeout_seconds) and 1 <= timeout_seconds <= 3600, "owned command timeout must be finite within 1..3600 seconds")
    need(type(allow_failure) is bool, "owned command allow_failure must be boolean")
    need(type(label) is str and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]*", label), "unsafe owned command label")
    started, timed_out, interrupted = time.time(), False, None
    out, err = work / (label + ".stdout"), work / (label + ".stderr")
    if os.name == "nt":
        path = Path(__file__).with_name("software_lane_windows.py")
        spec = importlib.util.spec_from_file_location("_sema_owned_windows", path)
        owner = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(owner)
        outcome = {}
        try:
            with out.open("xb") as stdout, err.open("xb") as stderr:
                owner.run(argv, cwd, env, stdout, stderr, timeout_seconds, outcome=outcome)
        except BaseException as error:
            interrupted = error
        if not outcome:
            if interrupted is not None:
                raise interrupted
            raise Incomplete("native Windows owner returned no process outcome")
        record = {"argv": [str(item) for item in argv], "cwd": str(cwd), "started": started, "finished": time.time(), "stdout": out.name, "stderr": err.name, **outcome}
        save_new(work / (label + ".command.json"), record)
        if interrupted is not None:
            raise interrupted
        need(out.stat().st_size + err.stat().st_size <= MAX_JSON, f"{label}: owned output exceeds bound")
        need((allow_failure or outcome["exit_code"] == 0) and outcome["timed_out"] is False, f"{label} failed; retained native Windows logs")
        return record
    with out.open("xb") as stdout, err.open("xb") as stderr:
        child = subprocess.Popen([str(item) for item in argv], cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=stdout, stderr=stderr, close_fds=True, start_new_session=True)
        try:
            deadline = time.monotonic() + timeout_seconds
            while child.poll() is None:
                need(out.stat().st_size + err.stat().st_size <= MAX_JSON, f"{label}: owned output exceeds bound")
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise subprocess.TimeoutExpired(argv, timeout_seconds)
                try:
                    child.wait(timeout=min(0.25, remaining))
                except subprocess.TimeoutExpired:
                    continue
        except subprocess.TimeoutExpired:
            timed_out = True
        except BaseException as error:
            interrupted = error
        finally:
            try:
                os.killpg(child.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(child.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                child.wait(timeout=5)
            try:
                os.killpg(child.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
    record = {"argv": [str(item) for item in argv], "cwd": str(cwd), "pid": child.pid, "started": started, "finished": time.time(), "exit_code": child.returncode, "timed_out": timed_out, "stdout": out.name, "stderr": err.name}
    save_new(work / (label + ".command.json"), record)
    if interrupted is not None:
        raise interrupted
    need(out.stat().st_size + err.stat().st_size <= MAX_JSON, f"{label}: owned output exceeds bound")
    need(not timed_out and (allow_failure or child.returncode == 0), f"{label} failed; retained owned command/logs in {work}")
    return record


BUILD_TOOL_DISCOVERY = "import importlib.metadata as m,json,platform; d=m.distribution('maturin'); print(json.dumps({'version':d.version,'python':platform.python_version(),'files':sorted(str(d.locate_file(p).resolve()) for p in d.files if not str(p).endswith('.pyc'))}))"


def build_tool_payloads(work, kind):
    if kind != "python-wheel":
        return {}
    data = load(relative_file(work, "build-tool.stdout"))
    exact(data, {"version", "python", "files"}, "native wheel build tool")
    need(data["version"] == "1.14.1" and data["python"] == "3.12.12" and type(data["files"]) is list and 0 < len(data["files"]) <= MAX_ENTRIES, "preinstall CPython3.12.12 and pinned maturin1.14.1 with complete distribution payload")
    need(data["files"] == sorted(set(data["files"])), "duplicate build tool payload")
    return {"maturin": {"version": data["version"], "files": [identity(path) for path in data["files"]]}}


def dependency_identity(work, root, cargo_home):
    metadata = load(relative_file(work, "metadata.stdout"))
    need(type(metadata) is dict and type(metadata.get("packages")) is list and metadata.get("version") == 1, "actual complete Cargo metadata required")
    result, seen = [], set()
    for package in metadata["packages"]:
        need(package["id"] not in seen, "duplicate resolved Cargo package")
        seen.add(package["id"])
        manifest = Path(package["manifest_path"]).resolve(strict=True)
        if manifest.is_relative_to(root):
            continue
        need(manifest.is_relative_to(cargo_home) or manifest.is_relative_to(work / "cargo-home"), "external Cargo dependency outside explicit offline cache")
        result.append({"id": package["id"], "manifest": identity(manifest), "files": inventory(manifest.parent, (".git", "target", "__pycache__"))})
    return sorted(result, key=lambda row: row["id"])


def dependency_metadata_binding(metadata, dependencies, root, paths):
    need(type(metadata) is dict and metadata.get("version") == 1 and type(metadata.get("packages")) is list, "invalid actual Cargo metadata")
    expected, seen = {}, set()
    for package in metadata["packages"]:
        need(type(package) is dict and type(package.get("id")) is str and type(package.get("manifest_path")) is str, "invalid Cargo package identity")
        need(package["id"] not in seen, "duplicate resolved Cargo package")
        seen.add(package["id"])
        manifest = paths(package["manifest_path"])
        need(manifest.is_absolute() and ".." not in manifest.parts, "invalid Cargo dependency manifest path")
        if not manifest.is_relative_to(root):
            expected[package["id"]] = str(manifest)
    equal([row["id"] for row in dependencies], sorted(expected), "complete resolved external dependency inventory")
    for row in dependencies:
        equal(row["manifest"]["path"], expected[row["id"]], "dependency manifest differs from actual Cargo metadata path")


def build_plan(kind, root, work, tools, features, system=None):
    need(kind in KINDS, "unknown canonical build kind")
    system = platform.system() if system is None else system
    need(type(features) is list and features == sorted(set(features)) and all(type(item) is str and re.fullmatch(r"[A-Za-z0-9_-]+(?:/[A-Za-z0-9_-]+)?", item) for item in features), "features must be a sorted unique Cargo feature list")
    command = "test" if kind in {"examples_run", "quarks_workflow_parity"} else "rustc" if kind == "python-wheel" else "build"
    args = [tools["cargo"], command, "--locked", "--offline", "--release", "--message-format=json"]
    if kind == "cli":
        args += ["--manifest-path", str(root / "Cargo.toml"), "-p", "sema-cli", "--bin", "sema"]
    elif kind in {"examples_run", "quarks_workflow_parity"}:
        args += ["--manifest-path", str(root / "Cargo.toml"), "-p", "sema-runtime", "--test", kind, "--no-run"]
    else:
        args += ["--manifest-path", str(root / "crates" / ("sema-py" if kind == "python-wheel" else "sema-node") / "Cargo.toml"), "--lib"]
    if features:
        args += ["--features", ",".join(features)]
    if kind == "python-wheel":
        args += ["--crate-type", "cdylib"]
        if system == "Darwin":
            # Match pinned maturin1.14.1 src/compile.rs configure_macos_pyo3_linker_args.
            args += ["--", "-C", "link-args=-Wl,-install_name,@rpath/sema_lang_native.cpython-312-darwin.so"]
    metadata = [tools["cargo"], "metadata", "--locked", "--offline", "--format-version", "1", "--manifest-path", args[args.index("--manifest-path") + 1]]
    if features:
        metadata += ["--features", ",".join(features)]
    plan = [("rustc", [tools["rustc"], "-vV"]), ("metadata", metadata), ("cargo", args)]
    if kind == "python-wheel":
        plan.insert(1, ("build-tool", [tools["python"], "-I", "-B", "-c", BUILD_TOOL_DISCOVERY]))
    if kind == "python-wheel":
        args = [tools["python"], "-I", "-m", "maturin", "build", "--locked", "--offline", "--release", "--manifest-path", str(root / "crates/sema-py/Cargo.toml"), "--interpreter", tools["python"], "--out", str(work / "wheels")]
        if features:
            args += ["--features", ",".join(features)]
        plan.append(("wheel", args))
    return plan


def cargo_subject(kind, rows, root):
    target = {"cli": "sema", "examples_run": "examples_run", "quarks_workflow_parity": "quarks_workflow_parity", "python-wheel": "sema_lang_native", "node-addon": "sema_node"}[kind]
    candidates = [row for row in rows if row.get("reason") == "compiler-artifact" and row.get("target", {}).get("name") == target]
    need(len(candidates) == 1, "exact Cargo compiler-artifact subject missing/ambiguous")
    row = candidates[0]
    need(row.get("fresh") is False, "freshness laundering: target must be genuinely rebuilt in an empty isolated target directory")
    need(row["profile"]["opt_level"] == "3" and row["profile"]["debug_assertions"] is False, "nonrelease compiled subject")
    crate = "sema-cli" if kind == "cli" else "sema-runtime" if kind in {"examples_run", "quarks_workflow_parity"} else "sema-py" if kind == "python-wheel" else "sema-node"
    relative = "src/main.rs" if kind == "cli" else f"tests/{kind}.rs" if kind in {"examples_run", "quarks_workflow_parity"} else "src/lib.rs"
    equal(row["target"]["src_path"], str(root / "crates" / crate / relative), "actual Cargo target source")
    equal(row["manifest_path"], str(root / "crates" / crate / "Cargo.toml"), "actual Cargo package manifest")
    if kind in {"cli", "examples_run", "quarks_workflow_parity"}:
        need(bool(row.get("executable")), "Cargo did not emit executable identity")
        need(row["profile"]["test"] is (kind != "cli"), "wrong Cargo test/build profile")
        return row, type(root)(row["executable"])
    filenames = [type(root)(name) for name in row["filenames"] if PurePosixPath(name).suffix in {".so", ".dylib", ".dll"}]
    need(len(filenames) == 1 and "cdylib" in row["target"]["crate_types"], "Cargo did not emit one native cdylib")
    return row, filenames[0]


def cargo_rows(work):
    rows = [loads(line) for line in relative_file(work, "cargo.stdout").read_bytes().splitlines() if line.strip()]
    need(rows and rows[-1].get("reason") == "build-finished" and rows[-1].get("success") is True, "Cargo build-finished evidence missing")
    return rows


def wheel_payload(path):
    with zipfile.ZipFile(path) as archive:
        infos = archive.infolist()
        need(len(infos) <= MAX_ENTRIES and len({info.filename for info in infos}) == len(infos), "duplicate/excessive wheel members")
        result = []
        for info in infos:
            name = PurePosixPath(info.filename)
            need(not name.is_absolute() and ".." not in name.parts and not stat.S_ISLNK(info.external_attr >> 16), "unsafe wheel member")
            if info.is_dir():
                continue
            need(info.file_size <= 2 * 1024**3, "oversized wheel member")
            with archive.open(info) as stream:
                digest = hashlib.file_digest(stream, "sha256").hexdigest()
            result.append({"path": info.filename, "bytes": info.file_size, "sha256": digest})
        return sorted(result, key=lambda row: row["path"])


def tool_identities(tools, kind):
    exact(tools, {"node", "git", "cargo", "rustc", "cc", "ar"} | ({"python"} if kind == "python-wheel" else set()) | ({"linker", "rc", "mt"} if os.name == "nt" else set()), "build tools")
    result = {}
    for key, path in tools.items():
        item = identity(path, allow_link=True)
        need(os.access(path, os.X_OK), f"nonexecutable build tool: {key}")
        result[key] = item
    return result


def build_environment(work, tools, target_dir, host_output, native_environment, system):
    # The entire environment is reconstructed from the canonical recipe.
    windows = system == "Windows"
    paths = PureWindowsPath if windows else PurePosixPath
    separator = ";" if windows else ":"
    exact(native_environment, {"INCLUDE", "LIB", "SystemRoot"} if windows else set(), "explicit native build environment")
    matches = re.findall(r"^host: ([A-Za-z0-9_-]+)$", host_output, re.M)
    need(len(matches) == 1, "actual Rust compiler host identity missing")
    names = ["cargo", "rustc", "cc", "ar"] + (["linker", "rc", "mt"] if windows else []) + (["python"] if "python" in tools else [])
    system_paths = [str(paths(native_environment["SystemRoot"]) / "System32")] if windows else ["/usr/bin", "/bin"]
    env = {"PATH": separator.join(dict.fromkeys([str(paths(tools[key]).parent) for key in names] + system_paths)), "HOME": str(work / "home"), "CARGO_HOME": str(work / "cargo-home"), "CARGO_TARGET_DIR": str(target_dir), "RUSTC": tools["rustc"], "CC": tools["cc"], "AR": tools["ar"], "CARGO_NET_OFFLINE": "true", "CARGO_TERM_COLOR": "never", "LC_ALL": "C", "PYTHONDONTWRITEBYTECODE": "1", "PYTHONNOUSERSITE": "1"}
    env["CARGO_TARGET_" + matches[0].replace("-", "_").upper() + "_LINKER"] = tools["linker"] if windows else tools["cc"]
    if windows:
        env.update(native_environment)
        env.update({"WINDIR": native_environment["SystemRoot"], "USERPROFILE": str(work / "home"), "TEMP": str(work / "tmp"), "TMP": str(work / "tmp"), "RC": tools["rc"], "MT": tools["mt"]})
    if "python" in tools:
        env["PYO3_PYTHON"] = tools["python"]
        env["PYO3_BUILD_EXTENSION_MODULE"] = "1"
        env["PYTHON_SYS_EXECUTABLE"] = tools["python"]
        if system == "Darwin":
            env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(["-C", "link-arg=-undefined", "-C", "link-arg=dynamic_lookup"])
            env["MACOSX_DEPLOYMENT_TARGET"] = "11.0"
    return env


def native_host(host_output):
    system, machine = platform.system(), platform.machine().lower()
    expected = {("Darwin", "arm64"): "aarch64-apple-darwin", ("Linux", "x86_64"): "x86_64-unknown-linux-gnu", ("Windows", "amd64"): "x86_64-pc-windows-msvc"}
    need((system, machine) in expected, "build requires a supported genuine native host")
    triple = expected[(system, machine)]
    need(f"host: {triple}" in host_output.splitlines(), "Rust toolchain host is not the native release platform")
    if system == "Darwin":
        import ctypes
        libc = ctypes.CDLL(None, use_errno=True)
        value, size = ctypes.c_int(), ctypes.c_size_t(ctypes.sizeof(ctypes.c_int))
        rc = libc.sysctlbyname(b"sysctl.proc_translated", ctypes.byref(value), ctypes.byref(size), None, 0)
        need(rc != 0 or value.value == 0, "Rosetta cannot originate native build evidence")
    elif system == "Windows":
        import ctypes
        from ctypes import wintypes
        need(not hasattr(ctypes.WinDLL("ntdll"), "wine_get_version"), "Wine cannot originate native build evidence")
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel.GetCurrentProcess.restype = wintypes.HANDLE
        kernel.IsWow64Process2.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.USHORT), ctypes.POINTER(wintypes.USHORT)]
        process_machine, native_machine = wintypes.USHORT(), wintypes.USHORT()
        need(kernel.IsWow64Process2(kernel.GetCurrentProcess(), ctypes.byref(process_machine), ctypes.byref(native_machine)) and process_machine.value == 0 and native_machine.value == 0x8664, "Windows process must execute natively on AMD64")
    return {"system": system, "machine": machine, "release": platform.release(), "version": platform.version(), "rustc_host": triple}


def native_input_identity(native_environment):
    result = {}
    for name in ("INCLUDE", "LIB"):
        if name in native_environment:
            paths = native_environment[name].split(";")
            need(paths and all(paths) and len(set(paths)) == len(paths), "empty/duplicate native SDK input directory")
            result[name] = [{"root": str(no_links(absolute(path))), "files": inventory(no_links(absolute(path)))} for path in paths]
    return result


def retain(work, records, path, public_within=None):
    item = identity(path, allow_link=True, public_source=True, public_within=public_within)
    name = "retained/" + item["sha256"]
    destination = work / name
    destination.parent.mkdir(exist_ok=True)
    if not destination.exists():
        shutil.copyfile(path, destination)
    need(sha(destination) == item["sha256"], "input changed while retaining actual build bytes")
    records[str(path)] = {"bytes": item["bytes"], "sha256": item["sha256"], "artifact": name}


def validate_identity_row(item, paths, label):
    exact(item, {"path", "resolved", "links", "bytes", "sha256"}, label)
    for field in ("path", "resolved"):
        value = item[field]
        need(type(value) is str and value and "\0" not in value and len(value) <= 16384, f"{label}: invalid {field}")
        parsed = paths(value)
        need(parsed.is_absolute() and ".." not in parsed.parts, f"{label}: nonabsolute/escaping {field}")
    need(type(item["bytes"]) is int and 0 <= item["bytes"] <= 128 * 1024**3, f"{label}: invalid typed retained byte count")
    need(type(item["sha256"]) is str and re.fullmatch(r"[0-9a-f]{64}", item["sha256"]), f"{label}: invalid SHA256")
    need(type(item["links"]) is list and len(item["links"]) <= 64, f"{label}: invalid links inventory")
    origin, previous_depth, seen = paths(item["path"]), -1, set()
    for link in item["links"]:
        exact(link, {"path", "target"}, f"{label} symlink")
        need(type(link["path"]) is str and link["path"] and "\0" not in link["path"] and len(link["path"]) <= 16384, f"{label}: invalid symlink path")
        lexical = paths(link["path"])
        need(lexical.is_absolute() and ".." not in lexical.parts and (lexical == origin or lexical in origin.parents), f"{label}: symlink outside lexical ancestry")
        need(lexical not in seen and len(lexical.parts) > previous_depth, f"{label}: duplicate/out-of-order symlink")
        need(type(link["target"]) is str and link["target"] and "\0" not in link["target"] and len(link["target"]) <= 16384, f"{label}: invalid symlink target")
        seen.add(lexical)
        previous_depth = len(lexical.parts)
    return item


def retained_origins(tools, dependencies, tool_payloads, native_inputs, subjects, paths):
    result = {}
    def add(path, item, public_within=None):
        need(type(item["bytes"]) is int and 0 <= item["bytes"] <= 128 * 1024**3, "invalid typed retained byte count")
        need(type(item["sha256"]) is str and re.fullmatch(r"[0-9a-f]{64}", item["sha256"]), "invalid retained SHA256")
        parsed = paths(str(path))
        # Inside a published dependency only the path to its package root is checked (see nonsecret).
        checked = parsed.parts if public_within is None else paths(str(public_within)).parts
        need(parsed.is_absolute() and ".." not in parsed.parts and not any(part.lower() in SECRET_NAMES for part in checked), "invalid/private retained input origin")
        value = {"bytes": item["bytes"], "sha256": item["sha256"], "artifact": "retained/" + item["sha256"]}
        if str(path) in result:
            equal(result[str(path)], value, "conflicting retained input identity")
        result[str(path)] = value
    for item in [*tools.values(), *subjects]:
        validate_identity_row(item, paths, "compiled/tool identity")
        add(item["path"], item)
    for dependency in dependencies:
        exact(dependency, {"id", "manifest", "files"}, "external dependency input")
        validate_identity_row(dependency["manifest"], paths, "external dependency manifest identity")
        base = paths(dependency["manifest"]["path"]).parent
        add(dependency["manifest"]["path"], dependency["manifest"])
        for item in dependency["files"]:
            exact(item, {"path", "bytes", "sha256"}, "external dependency file")
            name = PurePosixPath(item["path"])
            need(not name.is_absolute() and ".." not in name.parts, "dependency path escape")
            add(base.joinpath(*name.parts), item, public_within=base)
    for payload in tool_payloads.values():
        exact(payload, {"version", "files"}, "packaging tool payload")
        need(type(payload["version"]) is str and payload["version"], "invalid packaging tool version")
        need(type(payload["files"]) is list and 0 < len(payload["files"]) <= MAX_ENTRIES, "invalid packaging tool file inventory")
        for item in payload["files"]:
            validate_identity_row(item, paths, "packaging tool file identity")
            add(item["path"], item)
    for groups in native_inputs.values():
        for group in groups:
            exact(group, {"root", "files"}, "native SDK directory")
            for item in group["files"]:
                exact(item, {"path", "bytes", "sha256"}, "native SDK file")
                name = PurePosixPath(item["path"])
                need(not name.is_absolute() and ".." not in name.parts, "native SDK path escape")
                add(paths(group["root"]).joinpath(*name.parts), item)
    need(len(result) <= MAX_ENTRIES, "retained build inputs exceed bound")
    return result


def validate_retained(work, retained, expected):
    equal(retained, expected, "exact source/tool/subject retained input inventory")
    for origin, item in retained.items():
        need(type(origin) is str and origin, "invalid retained origin")
        path = relative_file(work, item["artifact"])
        need(path.stat().st_size == item["bytes"] and sha(path) == item["sha256"], f"retained build input changed: {origin}")


def build(kind, root: Path, work: Path, receipt: Path, tools: dict, target_dir: Path, cargo_home: Path, features=None, native_environment=None):
    root, work, receipt = fresh(absolute(root), absolute(work), absolute(receipt))
    need(work.parent == receipt.parent, "build receipt and work directory must be siblings for portable native import")
    target_dir, cargo_home = no_links(absolute(target_dir)), no_links(absolute(cargo_home))
    need(target_dir.is_dir() and not any(target_dir.iterdir()) and not target_dir.is_relative_to(root) and not target_dir.is_relative_to(work), "explicit isolated empty target directory outside work/source required")
    need(cargo_home.is_dir(), "explicit preprovisioned offline Cargo cache required")
    features = [] if features is None else features
    identities = tool_identities(tools, kind)
    source = source_identity(root, tools)
    plan = build_plan(kind, root, work, tools, features)
    host_output = capture([tools["rustc"], "-vV"], work).decode()
    host = native_host(host_output)
    native_environment = {} if native_environment is None else native_environment
    env = build_environment(work, tools, target_dir, host_output, native_environment, host["system"])
    for parent in (work, *work.parents):
        need(not any((parent / ".cargo" / name).exists() for name in ("config", "config.toml")), "ambient ancestor Cargo configuration refused")
    native_inputs = native_input_identity(native_environment)
    for directory in ("home", "cargo-home", "tmp"):
        (work / directory).mkdir()
    for cache in ("registry", "git"):
        path = cargo_home / cache
        if path.exists():
            if os.name == "nt":
                # No developer-mode/admin symlink privilege is required.
                shutil.copytree(path, work / "cargo-home" / cache)
            else:
                (work / "cargo-home" / cache).symlink_to(path, target_is_directory=True)
    save_new(receipt.with_name(receipt.name + ".attempt.json"), {"schema": "sema.software-build-attempt/v1", "kind": kind, "work": str(work), "target_dir": str(target_dir), "started": time.time(), "source": source, "tools": identities})
    producer = identity(Path(sys.executable).absolute(), allow_link=True)
    try:
        commands = []
        retained = {}
        for origin in retained_origins({**identities, "producer": producer}, [], {}, native_inputs, [], Path):
            retain(work, retained, Path(origin))
        dependencies, tool_payloads = None, {}
        for label, argv in plan:
            commands.append(owned_command(work, label, argv, work, env))
            if label == "build-tool":
                tool_payloads = build_tool_payloads(work, kind)
                for origin in retained_origins({}, [], tool_payloads, {}, [], Path):
                    retain(work, retained, Path(origin))
            elif label == "metadata":
                dependencies = dependency_identity(work, root, cargo_home)
                packages = [Path(row["manifest"]["path"]).parent for row in dependencies]
                for origin in retained_origins({}, dependencies, {}, {}, [], Path):
                    package = next((base for base in packages if Path(origin).is_relative_to(base)), None)
                    retain(work, retained, Path(origin), public_within=package)
            elif label == "cargo":
                _, initial_compiled = cargo_subject(kind, cargo_rows(work), root)
                retain(work, retained, initial_compiled)
        rows = cargo_rows(work)
        cargo, compiled = cargo_subject(kind, rows, root)
        need(compiled.is_relative_to(target_dir), "Cargo subject escaped isolated target")
        need(sha(compiled) == retained[str(compiled)]["sha256"], "packaging changed the original Cargo compiler-artifact payload")
        subjects = [identity(compiled)]
        payloads = []
        if kind == "python-wheel":
            wheels = sorted((work / "wheels").glob("*.whl"))
            need(len(wheels) == 1, "maturin must produce one actual wheel")
            payloads = wheel_payload(wheels[0])
            native = [row for row in payloads if row["path"].endswith((".so", ".pyd"))]
            need(len(native) == 1 and native[0]["sha256"] == sha(compiled), "wheel native payload differs from Cargo-built cdylib")
            subjects.append(identity(wheels[0]))
        elif kind == "node-addon":
            addon = work / "sema.node"
            shutil.copyfile(compiled, addon)
            subjects.append(identity(addon))
        equal(source_identity(root, tools), source, "source changed during actual build")
        equal(tool_identities(tools, kind), identities, "build tool changed during actual build")
        equal(dependency_identity(work, root, cargo_home), dependencies, "dependency source changed during actual build")
        equal(build_tool_payloads(work, kind), tool_payloads, "packaging tool payload changed during actual build")
        equal(native_input_identity(native_environment), native_inputs, "native SDK changed during build")
        for item in subjects:
            retain(work, retained, Path(item["path"]))
        origins = retained_origins({**identities, "producer": producer}, dependencies, tool_payloads, native_inputs, subjects, Path)
        validate_retained(work, retained, origins)
        for origin, item in retained.items():
            need(sha(origin) == item["sha256"], f"actual build input changed: {origin}")
        data = {"schema": BUILD_SCHEMA, "kind": kind, "source": source, "tools": identities, "features": features, "target_dir": str(target_dir), "cargo_home": str(cargo_home), "work": str(work), "commands": commands, "cargo_artifacts": [cargo], "subjects": subjects, "payloads": payloads, "artifacts": inventory(work, ("home", "cargo-home", "tmp")), "environment": env, "dependencies": dependencies, "tool_payloads": tool_payloads, "source_root": str(root), "host": host, "native_environment": native_environment, "native_inputs": native_inputs, "retained": retained, "work_directory": work.name}
        data["producer"] = producer
        save_new(receipt, data)
        return data
    except Exception as error:
        save_new(receipt.with_name(receipt.name + ".failure.json"), {"schema": "sema.software-build-failure/v1", "kind": kind, "work": str(work), "finished": time.time(), "error": str(error)})
        raise


def addon_subject_binding(work, recorded, compiled_artifact, subject):
    addon = relative_file(work, "sema.node")
    digest, size = sha(addon), addon.stat().st_size
    need(digest == sha(compiled_artifact) and size == compiled_artifact.stat().st_size, "switched addon/Cargo payload")
    equal(subject["path"], str(recorded / "sema.node"), "actual addon output path")
    need(subject["sha256"] == digest and subject["bytes"] == size, "addon subject differs from actual retained Cargo payload")


def validate_build(receipt: Path, root: Path, subject: Path | None = None, kind: str | None = None, work: Path | None = None, *, verification_tools):
    receipt, root = no_links(absolute(receipt)), no_links(absolute(root))
    verification_identity(verification_tools, None)
    data = load(receipt)
    exact(data, BUILD_KEYS, "software build receipt")
    need(data["schema"] == BUILD_SCHEMA and data["kind"] in KINDS, "canonical software build schema/kind required")
    need(kind is None or data["kind"] == kind, "wrong compiled subject build kind")
    kind = data["kind"]
    exact(data["host"], {"system", "machine", "release", "version", "rustc_host"}, "native build host")
    platforms = {("Darwin", "arm64"): ("aarch64-apple-darwin", "macos-arm64"), ("Linux", "x86_64"): ("x86_64-unknown-linux-gnu", "linux-x86_64"), ("Windows", "amd64"): ("x86_64-pc-windows-msvc", "windows-x86_64")}
    native = platforms.get((data["host"]["system"], data["host"]["machine"]))
    need(native is not None and data["host"]["rustc_host"] == native[0], "unsupported/cross-built native platform identity")
    windows = data["host"]["system"] == "Windows"
    paths = PureWindowsPath if windows else PurePosixPath
    recorded, recorded_root, target = paths(data["work"]), paths(data["source_root"]), paths(data["target_dir"])
    need(all(path.is_absolute() and ".." not in path.parts for path in (recorded, recorded_root, target)), "invalid actual native build paths")
    directory = data["work_directory"]
    need(type(directory) is str and directory not in {"", ".", ".."} and "/" not in directory and "\\" not in directory and directory == recorded.name, "invalid portable build artifact directory")
    work = no_links(receipt.parent / directory) if work is None else no_links(absolute(work))
    need(work.is_dir() and not work.is_relative_to(root) and not receipt.is_relative_to(work), "build receipt/work placement invalid")
    tools = {key: row["path"] for key, row in data["tools"].items()}
    exact(tools, {"node", "git", "cargo", "rustc", "cc", "ar"} | ({"python"} if kind == "python-wheel" else set()) | ({"linker", "rc", "mt"} if windows else set()), "actual native build tools")
    equal(data["source"], source_identity(root, verification_tools), "actual build source identity")
    host_output = relative_file(work, "rustc.stdout").read_text()
    need(f"host: {native[0]}" in host_output.splitlines(), "retained compiler version contradicts native execution host")
    equal(data["environment"], build_environment(recorded, tools, target, host_output, data["native_environment"], data["host"]["system"]), "hermetic native build environment")
    plan = build_plan(kind, recorded_root, recorded, tools, data["features"], system=data["host"]["system"])
    need(len(data["commands"]) == len(plan), "missing/extra build command")
    previous = None
    for command, (label, argv) in zip(data["commands"], plan):
        exact(command, {"argv", "cwd", "pid", "started", "finished", "exit_code", "timed_out", "stdout", "stderr"}, "build command")
        equal(command, load(relative_file(work, label + ".command.json")), "retained actual command")
        equal(command["argv"], argv, "canonical build argv")
        equal(command["cwd"], str(recorded), "canonical build cwd")
        need(type(command["pid"]) is int and command["pid"] > 0 and command["pid"] != 42523, "invalid owned build pid")
        need(type(command["started"]) in (int, float) and type(command["finished"]) in (int, float) and 0 <= command["finished"] - command["started"] <= 3610, "invalid build chronology")
        need(previous is None or command["started"] >= previous, "build commands not in actual chronological order")
        previous = command["finished"]
        need(command["exit_code"] == 0 and type(command["exit_code"]) is int and command["timed_out"] is False, "failed/incomplete build")
        equal([command["stdout"], command["stderr"]], [label + ".stdout", label + ".stderr"], "build log references")
        need(sum(relative_file(work, command[key]).stat().st_size for key in ("stdout", "stderr")) <= MAX_JSON, "build log exceeds output bound")
    equal(data["artifacts"], inventory(work, ("home", "cargo-home", "tmp")), "exact retained build artifact inventory")
    metadata = load(relative_file(work, "metadata.stdout"))
    dependency_metadata_binding(metadata, data["dependencies"], recorded_root, paths)
    if kind == "python-wheel":
        discovery = load(relative_file(work, "build-tool.stdout"))
        exact(discovery, {"version", "python", "files"}, "actual maturin discovery")
        need(discovery["version"] == "1.14.1" and discovery["python"] == "3.12.12", "unqualified Python/maturin build tool")
        need(type(discovery["files"]) is list and 0 < len(discovery["files"]) <= MAX_ENTRIES and all(type(path) is str for path in discovery["files"]), "invalid actual maturin file inventory")
        need(discovery["files"] == sorted(set(discovery["files"])), "duplicate/out-of-order actual maturin file inventory")
        exact(data["tool_payloads"], {"maturin"}, "wheel packaging tools")
        equal(data["tool_payloads"]["maturin"]["version"], discovery["version"], "actual maturin payload version")
        equal(discovery["files"], [row["path"] for row in data["tool_payloads"]["maturin"]["files"]], "actual maturin installed payload inventory")
    else:
        equal(data["tool_payloads"], {}, "unexpected packaging tools")
    exact(data["native_inputs"], {"INCLUDE", "LIB"} if windows else set(), "native SDK inputs")
    for name, groups in data["native_inputs"].items():
        equal([str(paths(group["root"])) for group in groups], [str(paths(value)) for value in data["native_environment"][name].split(";")], "native SDK include/link directory inventory")
    expected_retained = retained_origins({**data["tools"], "producer": data["producer"]}, data["dependencies"], data["tool_payloads"], data["native_inputs"], data["subjects"], paths)
    validate_retained(work, data["retained"], expected_retained)
    cargo, compiled = cargo_subject(kind, cargo_rows(work), recorded_root)
    equal(data["cargo_artifacts"], [cargo], "Cargo compiler artifact identity")
    need(compiled.is_relative_to(target), "compiled subject escaped target")
    need(len(data["subjects"]) == (2 if kind in {"python-wheel", "node-addon"} else 1), "compiled subject inventory differs")
    equal(data["subjects"][0]["path"], str(compiled), "Cargo compiled subject path")
    compiled_artifact = relative_file(work, data["retained"][str(compiled)]["artifact"])
    # Reuse the existing thin native PE/ELF/Mach-O decoder, never a filename test.
    previous_path = list(sys.path)
    try:
        sys.path.insert(0, str(root / "scripts"))
        spec = importlib.util.spec_from_file_location("_sema_build_native_format", root / "scripts/scientific_machine_evidence.py")
        native_module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(native_module)
        native_module._default_binary_probe(compiled_artifact, native_module.PLATFORMS[native[1]])
    finally:
        sys.path[:] = previous_path
    payloads = []
    if kind == "python-wheel":
        wheels = sorted((work / "wheels").glob("*.whl"))
        need(len(wheels) == 1, "one retained wheel required")
        payloads = wheel_payload(wheels[0])
        extension = [row for row in payloads if row["path"].endswith((".so", ".pyd"))]
        need(len(extension) == 1 and extension[0]["sha256"] == sha(compiled_artifact), "switched wheel/native Cargo payload")
        equal(data["subjects"][1]["path"], str(recorded / "wheels" / wheels[0].name), "actual wheel output path")
        need(sha(wheels[0]) == data["subjects"][1]["sha256"], "wheel differs from actual retained built subject")
    elif kind == "node-addon":
        addon_subject_binding(work, recorded, compiled_artifact, data["subjects"][1])
    equal(data["payloads"], payloads, "wheel payload inventory")
    if subject is not None:
        actual, expected = identity(subject), data["subjects"][-1]
        need(actual["sha256"] == expected["sha256"] and actual["bytes"] == expected["bytes"], "supplied executable/package was not produced by this build")
    # On the originating host, also reject changed live inputs. Relocated native
    # collections instead retain their exact pre-build bytes under artifact paths.
    if data["host"]["system"] == platform.system() and str(recorded) == str(work):
        equal(data["tools"], tool_identities(tools, kind), "live build tool identity")
        equal(data["dependencies"], dependency_identity(work, root, Path(data["cargo_home"])), "live dependency inputs")
        equal(data["tool_payloads"], build_tool_payloads(work, kind), "live packaging tool inputs")
        equal(data["native_inputs"], native_input_identity(data["native_environment"]), "live native SDK inputs")
    return data


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("produce", "validate", "build", "validate-build"):
        child = commands.add_parser(name)
        child.add_argument("--root", required=True, type=Path)
        child.add_argument("--receipt", required=True, type=Path)
        child.add_argument("--work", required=name in {"produce", "build"}, type=Path)
        if name != "build":
            child.add_argument("--verification-tools", required=True, type=Path)
        if name in {"produce", "validate"}:
            child.add_argument("--binary", required=True, type=Path)
        if name == "produce":
            child.add_argument("--lane", choices=sorted(LANES), required=True)
            child.add_argument("--settings", required=True, type=Path)
            child.add_argument("--build-receipt", required=True, type=Path)
            child.add_argument("--prerequisites", type=Path)
        if name == "build":
            child.add_argument("--kind", choices=sorted(KINDS), required=True)
            child.add_argument("--tools", required=True, type=Path)
            child.add_argument("--target-dir", required=True, type=Path)
            child.add_argument("--cargo-home", required=True, type=Path)
            child.add_argument("--features", default="")
            child.add_argument("--native-environment", type=Path)
        if name == "validate-build":
            child.add_argument("--subject", type=Path)
            child.add_argument("--kind", choices=sorted(KINDS))
    args = parser.parse_args(argv)
    try:
        if args.command == "produce":
            result = produce(args.lane, args.root, args.work, args.binary, load(args.settings), args.build_receipt, args.receipt, load(args.prerequisites) if args.prerequisites else None, verification_tools=load(args.verification_tools))
        elif args.command == "validate":
            result = validate(args.receipt, args.root, args.binary, args.work, verification_tools=load(args.verification_tools))
        elif args.command == "build":
            result = build(args.kind, args.root, args.work, args.receipt, load(args.tools), args.target_dir, args.cargo_home, sorted(args.features.split(",")) if args.features else [], load(args.native_environment) if args.native_environment else None)
        else:
            result = validate_build(args.receipt, args.root, args.subject, args.kind, args.work, verification_tools=load(args.verification_tools))
        print(canonical(result).decode())
        return 0
    except (RuntimeError, OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print(f"INCOMPLETE: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
