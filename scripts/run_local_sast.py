#!/usr/bin/env python3
"""Pinned, offline four-language SAST; findings and incomplete coverage fail closed."""
from __future__ import annotations

import argparse
import configparser
from contextlib import contextmanager
import datetime as dt
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import platform
import signal
import subprocess
import sys
import sysconfig
import tarfile
import urllib.request
import zipfile

import validate_rust_vendor

LANGUAGES = ("rust", "javascript-typescript", "python", "actions")
EXTENSIONS = {".rs": "rust", ".js": "javascript-typescript", ".jsx": "javascript-typescript",
              ".mjs": "javascript-typescript", ".cjs": "javascript-typescript",
              ".ts": "javascript-typescript", ".tsx": "javascript-typescript",
              ".mts": "javascript-typescript", ".cts": "javascript-typescript",
              ".py": "python", ".pyi": "python"}
ALIASES = {".mjs": ".js", ".cjs": ".js", ".mts": ".ts", ".cts": ".ts", ".pyi": ".py"}
GENERATED_NAMES = {".git", "node_modules", "target", ".venv", "__pycache__", ".astro", ".sema", ".rvtmp"}
GENERATED_PATHS = {"docs-site/dist", "editors/vscode/dist", "grammar/tree-sitter-sema/build"}
SUBMODULES = {".harness", "examples/biological-computer", "examples/magna-ev-digital-twin", "flymatter"}
INPUTS = ("security/sast/tools.lock.json", "security/sast/local-rules.json",
          "security/sast/dispositions.json", "scripts/run_local_sast.py", ".gitmodules",
          "security/rust-vendor.json", "scripts/validate_rust_vendor.py", "security/sast/evidence.schema.json")
# Rust uses Semgrep CE because Opengrep 1.30.2's pinned tree-sitter-rust predates
# half-open range patterns and `unsafe extern` blocks; JS/TS and Python keep
# Opengrep's intra-file interprocedural taint mode required by upstream taint rules.
ENGINES = {"rust": "semgrep", "javascript-typescript": "opengrep", "python": "opengrep", "actions": "zizmor"}
# Semgrep's native binary selects its OCaml osemgrep CLI from the argv[0] basename.
EXECUTABLES = {"opengrep": "opengrep", "semgrep": "osemgrep", "zizmor": "zizmor"}
PRIMARY_URLS = ("https://github.com/", "https://codeload.github.com/", "https://files.pythonhosted.org/packages/")
MEMBER_BYTES_MAX = 512 * 1024 * 1024


class Incomplete(ValueError):
    pass


@contextmanager
def cancellation_signals():
    def interrupt(number, _frame):
        raise InterruptedError(f"source analysis cancelled by signal {number}")

    previous = {number: signal.signal(number, interrupt) for number in (signal.SIGINT, signal.SIGTERM)}
    try:
        yield
    finally:
        for number, handler in previous.items():
            signal.signal(number, handler)


def inventory_error(error):
    raise Incomplete(f"source inventory traversal failed: {error}") from error


def require(condition, message):
    if not condition:
        raise Incomplete(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def sha(path):
    return digest(path.read_bytes())


def encoded(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def load(path):
    return json.loads(path.read_text())


def save(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")


def relative_file(root, name):
    p = PurePosixPath(name)
    require(not p.is_absolute() and str(p) == name and ".." not in p.parts, f"unsafe artifact: {name}")
    path = root / name
    require(path.is_file() and not path.is_symlink() and path.resolve().is_relative_to(root.resolve()), f"missing/unsafe artifact: {name}")
    return path


def platform_key():
    machine = platform.machine()
    return platform.system() + "-" + {"aarch64": "arm64", "AMD64": "x86_64"}.get(machine, machine)


def read_lock(root):
    lock = load(root / INPUTS[0])
    require(lock.get("schema") == "sema.sast-lock/v1", "unsupported SAST lock")
    require(set(lock["tools"]) == set(EXECUTABLES) == set(ENGINES.values()), "tool inventory drift")
    for name, expected in lock["licenses"].items():
        require(sha(relative_file(root, name)) == expected, f"license bytes changed: {name}")
    require(sha(root / INPUTS[1]) == lock["local_rules"]["sha256"], "local rules changed without lock review")
    return lock


def input_identity(root, lock):
    return {name: sha(relative_file(root, name)) for name in sorted(set(INPUTS) | set(lock["licenses"]))}


def download(row, destination, asset_dir, allow_download):
    local = asset_dir / row["filename"] if asset_dir else None
    if local and local.is_file():
        data = local.read_bytes()
    else:
        require(allow_download, f"missing verified artifact {row['filename']}; setup needs --asset-dir or --allow-download")
        require(row["url"].startswith(PRIMARY_URLS), "non-primary artifact URL")
        with urllib.request.urlopen(row["url"], timeout=120) as response:
            data = response.read(256 * 1024 * 1024 + 1)
        require(len(data) <= 256 * 1024 * 1024, "artifact exceeds bounded size")
    require(digest(data) == row["sha256"], f"artifact SHA-256 mismatch: {row['filename']}")
    destination.write_bytes(data)


def member_bytes(archive, member):
    require(not PurePosixPath(member).is_absolute() and ".." not in PurePosixPath(member).parts, "unsafe archive member")
    matches = [m for m in archive.getmembers() if m.name == member]
    require(len(matches) == 1 and matches[0].isfile(), f"missing/duplicate/nonregular archive member {member}")
    return archive.extractfile(matches[0]).read()


def zip_member_bytes(archive, info):
    # Unix mode bits live in the high 16 external-attribute bits; 0 records no mode.
    mode = (info.external_attr >> 16) & 0o170000
    require(not info.is_dir() and mode in (0, 0o100000) and info.file_size <= MEMBER_BYTES_MAX, f"nonregular/oversized archive member {info.filename}")
    return archive.read(info)


def wheel_payload(archive, row):
    """Exact executable plus the complete bundled native-library set; no PATH or host fallback."""
    with zipfile.ZipFile(archive) as zf:
        infos = zf.infolist()
        names = [info.filename for info in infos]
        require(len(names) == len(set(names)), "duplicate wheel members")
        require(all(not PurePosixPath(n).is_absolute() and ".." not in PurePosixPath(n).parts for n in names), "unsafe archive member")
        by_name = dict(zip(names, infos))
        require(row["member"] in by_name, f"missing archive member {row['member']}")
        prefix = row["library_prefix"]
        bundled = {n[len(prefix):]: info for n, info in by_name.items() if n.startswith(prefix) and not info.is_dir()}
        require(set(bundled) == set(row["libraries"]) and all("/" not in n for n in bundled), "bundled native library inventory drift")
        return zip_member_bytes(zf, by_name[row["member"]]), {n: zip_member_bytes(zf, info) for n, info in bundled.items()}


def tool_identity(spec, row):
    identity = {"version": spec["version"], "binary_sha256": row["binary_sha256"], "asset_sha256": row["sha256"]}
    if "libraries" in row:
        identity["libraries"] = row["libraries"]
    return identity


def setup(root, tools, asset_dir, allow_download):
    lock = read_lock(root)
    key = platform_key()
    require(all(key in row["platforms"] for row in lock["tools"].values()), f"unsupported scanner host {key}")
    tools.mkdir(mode=0o700, parents=False, exist_ok=False)
    (tools / "bin").mkdir()
    (tools / "artifacts").mkdir()
    identities = {}
    for name, spec in lock["tools"].items():
        row = spec["platforms"][key]
        archive = tools / "artifacts" / row["filename"]
        download(row, archive, asset_dir, allow_download)
        libraries = {}
        if row["filename"].endswith(".whl"):
            data, libraries = wheel_payload(archive, row)
        elif "member" in row:
            with tarfile.open(archive) as tf:
                data = member_bytes(tf, row["member"])
        else:
            data = archive.read_bytes()
        require(digest(data) == row["binary_sha256"], f"binary digest mismatch: {name}")
        executable = tools / "bin" / EXECUTABLES[name]
        executable.write_bytes(data)
        executable.chmod(0o755)
        # The engine's first runtime search path is <executable dir>/libs on Darwin and Linux.
        for library, content in sorted(libraries.items()):
            require(digest(content) == row["libraries"][library], f"bundled library digest mismatch: {library}")
            target = tools / "bin" / "libs" / library
            target.parent.mkdir(exist_ok=True)
            target.write_bytes(content)
        identities[name] = tool_identity(spec, row)
        # Preserve complete upstream primary source/notice bytes beside private tools.
        # These archives are NOT approved for redistribution in Sema release artifacts.
        source_row = {"filename": name + "-source.tar.gz", "url": spec["source_url"], "sha256": spec["source_sha256"]}
        download(source_row, tools / "artifacts" / source_row["filename"], asset_dir, allow_download)
    pack = lock["rule_pack"]
    archive = tools / "artifacts" / "rules-source.tar.gz"
    download({**pack, "filename": "rules-source.tar.gz"}, archive, asset_dir, allow_download)
    with tarfile.open(archive) as tf:
        prefix = "semgrep-rules-" + pack["commit"] + "/"
        for name, row in pack["members"].items():
            data = member_bytes(tf, prefix + name)
            require(digest(data) == row["sha256"], f"rule digest mismatch: {name}")
            target = tools / "rules" / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
        license_data = member_bytes(tf, prefix + "LICENSE")
        require(digest(license_data) == lock["licenses"]["security/sast/licenses/trailofbits-LICENSE"], "rule pack license mismatch")
    (tools / "licenses").mkdir()
    for name in lock["licenses"]:
        (tools / "licenses" / Path(name).name).write_bytes((root / name).read_bytes())
    save(tools / "setup.json", {"schema": "sema.sast-setup/v1", "platform": key,
         "lock_sha256": sha(root / INPUTS[0]), "tools": identities, "rule_pack_sha256": pack["sha256"]})


def run(argv, cwd, work, label, timeout=1800, library_dir=None):
    """Own one process group, retain output even on error, never inherit credentials."""
    home = work / "home"
    home.mkdir(exist_ok=True)
    env = {"PATH": os.defpath, "HOME": str(home), "TMPDIR": str(home), "LANG": "C.UTF-8",
           "OPENGREP_ENABLE_VERSION_CHECK": "0", "SEMGREP_ENABLE_VERSION_CHECK": "0",
           "SEMGREP_SEND_METRICS": "off", "OPENGREP_SEND_METRICS": "off", "ZIZMOR_OFFLINE": "true"}
    if library_dir is not None:
        # glibc searches LD_LIBRARY_PATH before the wheel's leftover build-host RUNPATH.
        env["LD_LIBRARY_PATH"] = str(library_dir)
    stdout = work / "reports" / (label + ".json")
    stderr = work / "logs" / (label + ".log")
    stdout.parent.mkdir(exist_ok=True)
    stderr.parent.mkdir(exist_ok=True)
    timed_out = False
    with stdout.open("wb") as out, stderr.open("wb") as err:
        process = subprocess.Popen(argv, cwd=cwd, env=env, stdout=out, stderr=err, start_new_session=True)
        try:
            code = process.wait(timeout=timeout)
        except BaseException:
            timed_out = True
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
            raise
        finally:
            # Reap any scanner children left in our owned group, including on normal exit.
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
    return {"argv": [str(x) for x in argv], "cwd": str(cwd), "exit_code": code,
            "timed_out": timed_out, "stdout": stdout.relative_to(work).as_posix(),
            "stderr": stderr.relative_to(work).as_posix(), "stdout_sha256": sha(stdout), "stderr_sha256": sha(stderr)}


def git(root, *args):
    return subprocess.check_output(["git", "-C", str(root), *args], timeout=30)

def source_record(root, name):
    path = root / name
    language = EXTENSIONS.get(path.suffix.lower())
    if path.suffix.lower() in {".yml", ".yaml"} and (name.startswith(".github/workflows/") or path.name in {"action.yml", "action.yaml"}):
        language = "actions"
    if not language:
        return None
    relative_file(root, name)
    require(all(not parent.is_symlink() for parent in path.parents if parent != root and parent.is_relative_to(root)), f"symlink source ancestor: {name}")
    return {"path": name, "scan_path": name + ALIASES.get(path.suffix.lower(), ""), "language": language, "sha256": sha(path)}



def inventory(root):
    config = configparser.ConfigParser()
    config.read(root / ".gitmodules")
    require({config[s]["path"] for s in config.sections()} == SUBMODULES and len(config.sections()) == len(SUBMODULES), "submodule declaration drift")
    tracked, gitlinks, links = set(), {}, set()
    for record in git(root, "ls-files", "--stage", "-z").decode().split("\0"):
        if not record:
            continue
        metadata, name = record.split("\t", 1)
        mode, revision, stage = metadata.split()
        require(stage == "0", f"unmerged source: {name}")
        if mode == "160000":
            gitlinks[name] = revision
        else:
            tracked.add(name)
            if mode == "120000":
                links.add(name)
    require(set(gitlinks) == SUBMODULES, "submodule index boundary drift")
    sources, exclusions = [], []
    for directory, dirs, files in os.walk(root, followlinks=False, onerror=inventory_error):
        parent = Path(directory)
        for name in list(dirs):
            path = parent / name
            rel = path.relative_to(root).as_posix()
            if path.is_symlink():
                # The harness materializes its skills as committed links into its own gitlink (.agents/skills,
                # .claude/skills). Only such a committed link that resolves inside the source root is admitted,
                # and it is never traversed: its target is inventoried, or excluded, at its own path.
                require(rel in links and path.resolve().is_relative_to(root.resolve()), f"symlink directory not admitted: {rel}")
                dirs.remove(name)
                exclusions.append({"path": rel, "reason": f"committed link to {os.readlink(path)}; not traversed, its target is covered at its own path"})
                continue
            reason = None
            if rel in SUBMODULES:
                reason = "separate unconflicted gitlink at " + gitlinks[rel]
            elif rel == "vendor":
                reason = "third-party Rust source; independently validated by validate_rust_vendor.py"
            elif name in GENERATED_NAMES or rel in GENERATED_PATHS:
                reason = "dependency/cache/generated output; any tracked language sources are included explicitly"
            if reason:
                dirs.remove(name)
                exclusions.append({"path": rel, "reason": reason})
        for name in files:
            path = parent / name
            rel = path.relative_to(root).as_posix()
            record = source_record(root, rel)
            if record is not None:
                sources.append(record)
    # A generated-directory name is never authority to hide committed source.
    # Preserve tracked declarations such as .astro/types.d.ts without traversing
    # entire untracked dependency or build-output trees.
    for name in sorted(tracked):
        if name.startswith("vendor/"):
            continue
        if not any(parent.name in GENERATED_NAMES or parent.as_posix() in GENERATED_PATHS for parent in PurePosixPath(name).parents):
            continue
        path = root / name
        if not path.exists() and not path.is_symlink():
            continue
        record = source_record(root, name)
        if record is not None:
            sources.append(record)
    require(all(any(x["language"] == lang for x in sources) for lang in LANGUAGES), "missing mandatory language surface")
    require(len({s["scan_path"] for s in sources}) == len(sources), "source alias collision")
    return {"sources": sorted(sources, key=lambda x: x["path"]), "excluded": sorted(exclusions, key=lambda x: x["path"]), "gitlinks": gitlinks}


def scan_path(value, snapshot):
    p = Path(value)
    if p.is_absolute():
        try:
            return p.relative_to(snapshot).as_posix()
        except ValueError as exc:
            raise Incomplete("scanner reported outside snapshot") from exc
    return PurePosixPath(value).as_posix()


def finding(rule, row, line, message, severity, *, column=None, end_line=None, end_column=None):
    require(isinstance(rule, str) and rule and type(line) is int and line > 0 and isinstance(message, str) and message, "malformed finding")
    require(all(value is None or type(value) is int and value > 0 for value in (column, end_line, end_column)), "malformed finding location")
    require(end_line is None or end_line >= line, "reversed finding lines")
    require(end_column is None or end_line is not None, "finding end column lacks line")
    require(end_line != line or column is None or end_column is None or end_column >= column, "reversed finding columns")
    result = {"rule": rule, "language": row["language"], "path": row["path"], "source_sha256": row["sha256"], "line": line, "location": {"column": column, "end_line": end_line, "end_column": end_column}, "message": message, "severity": severity}
    result["fingerprint"] = digest(encoded(result))
    return result


def adapt_pattern_engine(report, expected, snapshot, ids, engine, version):
    """Opengrep/Semgrep CLI JSON: exact version, complete coverage, no errors or suppression."""
    label = engine.capitalize()
    require(isinstance(report, dict) and report.get("version") == version, f"invalid {label} identity/schema")
    require(report.get("errors") == [] and isinstance(report.get("results"), list), f"{label} errors or missing results")
    paths = report.get("paths", {})
    require(isinstance(paths.get("scanned"), list), f"{label} omitted scanned inventory")
    scanned = [scan_path(p, snapshot) for p in paths["scanned"]]
    require(len(scanned) == len(set(scanned)) and set(scanned) == set(expected), f"{label} incomplete/extra source coverage")
    if engine == "semgrep":
        # --verbose makes osemgrep emit its skipped/errored-target list; absence is not proof.
        require(paths.get("skipped") == [], "Semgrep omitted skipped inventory or skipped source")
    else:
        require(not paths.get("skipped"), f"{label} skipped source")
    findings = []
    for result in report["results"]:
        path = scan_path(result["path"], snapshot)
        require(path in expected and result["check_id"] in ids, f"unknown {label} finding path/rule")
        extra = result["extra"]
        require(not extra.get("is_ignored", False), f"suppressed {label} finding")
        require(extra["severity"] in {"INFO", "WARNING", "ERROR"}, "unknown finding severity")
        end = result.get("end", {})
        findings.append(finding(result["check_id"], expected[path], result["start"]["line"], extra["message"], extra["severity"], column=result["start"].get("col"), end_line=end.get("line"), end_column=end.get("col")))
    return findings


def adapt_zizmor(report, expected, snapshot, version):
    require(isinstance(report, dict) and report.get("version") == "2.1.0", "invalid zizmor SARIF schema")
    require(len(report.get("runs", [])) == 1, "zizmor missing/extra run")
    run_data = report["runs"][0]
    driver = run_data["tool"]["driver"]
    require(driver.get("name") == "zizmor" and driver.get("version") == version, "zizmor identity mismatch")
    require(run_data.get("invocations") == [{"executionSuccessful": True}], "zizmor did not finish")
    require(isinstance(run_data.get("results"), list), "zizmor missing results")
    # A file with no results gets a SARIF driver without `rules` (zizmor 1.30.1); results always need their rule.
    rules = driver.get("rules")
    require(isinstance(rules, list) or (rules is None and not run_data["results"]), "zizmor results without rules")
    ids = {r["id"] for r in rules or []}
    findings = []
    for result in run_data["results"]:
        require(not result.get("suppressions") and result["ruleId"] in ids and result["ruleId"].startswith("zizmor/"), "invalid/suppressed zizmor finding")
        loc = result["locations"][0]["physicalLocation"]
        path = scan_path(loc["artifactLocation"]["uri"], snapshot)
        require(path in expected, "zizmor finding outside commanded input")
        require(result["level"] in {"none", "note", "warning", "error"}, "unknown zizmor severity")
        region = loc["region"]
        findings.append(finding(result["ruleId"], expected[path], region["startLine"], result["message"]["text"], result["level"], column=region.get("startColumn"), end_line=region.get("endLine"), end_column=region.get("endColumn")))
    return findings


def dispositions(findings, document, today=None, language="all"):
    today = today or dt.date.today()
    require(document.get("schema") == "sema.sast-dispositions/v1" and isinstance(document.get("reviews"), list), "invalid disposition schema")
    indexed = {f["fingerprint"]: f for f in findings}
    require(len(indexed) == len(findings), "duplicate finding fingerprints")
    admitted, reviewed_keys = set(), set()
    for review in document["reviews"]:
        require(set(review) == {"fingerprint", "language", "status", "reviewer", "rationale", "reviewed", "expires"}, "invalid disposition fields")
        key = review["fingerprint"]
        require(review["language"] in LANGUAGES and key not in reviewed_keys, "unknown language/duplicate finding disposition")
        reviewed_keys.add(key)
        require(review["status"] == "false-positive" and len(review["reviewer"].strip()) >= 3 and len(review["rationale"].strip()) >= 30, "unreviewed or blanket finding disposition")
        start, end = dt.date.fromisoformat(review["reviewed"]), dt.date.fromisoformat(review["expires"])
        require(start <= today <= end and 0 <= (end - start).days <= 92, "expired/future/overlong finding disposition")
        if language != "all" and review["language"] != language:
            continue
        require(key in indexed and indexed[key]["language"] == review["language"], "stale/unknown finding disposition")
        admitted.add(key)
    return [{**f, "disposition": "reviewed-false-positive" if f["fingerprint"] in admitted else "untriaged"} for f in findings]


def selected_rules(lock, language):
    return {rid for row in lock["rule_pack"]["members"].values() if row["language"] == language for rid in row["ids"]} | set(lock["local_rules"]["ids"][language])


def check_tools(root, tools, lock):
    setup_data = load(tools / "setup.json")
    require(setup_data["schema"] == "sema.sast-setup/v1" and setup_data["platform"] == platform_key(), "scanner setup platform/schema mismatch")
    require(setup_data["lock_sha256"] == sha(root / INPUTS[0]), "scanner setup lock stale")
    require(set(setup_data) == {"schema", "platform", "lock_sha256", "tools", "rule_pack_sha256"}
            and set(setup_data["tools"]) == set(lock["tools"])
            and setup_data["rule_pack_sha256"] == lock["rule_pack"]["sha256"], "scanner setup schema/rule-pack drift")
    for name, spec in lock["tools"].items():
        row = spec["platforms"][platform_key()]
        require(sha(relative_file(tools, "bin/" + EXECUTABLES[name])) == row["binary_sha256"], f"scanner binary changed: {name}")
        require(setup_data["tools"][name] == tool_identity(spec, row), "scanner setup identity drift")
        require(sha(relative_file(tools, "artifacts/" + name + "-source.tar.gz")) == spec["source_sha256"], "upstream source/notice archive changed")
    libraries = {name: value for spec in lock["tools"].values() for name, value in spec["platforms"][platform_key()].get("libraries", {}).items()}
    present = {p.name for p in (tools / "bin" / "libs").iterdir()} if (tools / "bin" / "libs").is_dir() else set()
    require(present == set(libraries), "extra/missing bundled native libraries")
    for name, expected in libraries.items():
        require(sha(relative_file(tools, "bin/libs/" + name)) == expected, f"bundled native library changed: {name}")
    for name, row in lock["rule_pack"]["members"].items():
        require(sha(relative_file(tools, "rules/" + name)) == row["sha256"], f"rule bytes changed: {name}")
    actual_rules = {p.relative_to(tools / "rules").as_posix() for p in (tools / "rules").rglob("*") if p.is_file()}
    require(actual_rules == set(lock["rule_pack"]["members"]), "extra/missing upstream rule files")
    return setup_data


def scanner_argv(lang, names, root, tools):
    engine = ENGINES[lang]
    if engine == "zizmor":
        return [str(tools / "bin/zizmor"), "--offline", "--no-config", "--no-ignores", "--persona=pedantic", "--strict-collection", "--format=sarif", "--no-progress", "--", *names]
    rules = ["--config", str(tools / "rules" / {"rust": "rs", "javascript-typescript": "javascript", "python": "python"}[lang]), "--config", str(root / INPUTS[1])]
    if engine == "semgrep":
        # --experimental keeps scan in native osemgrep; Default maturity would exec PATH pysemgrep.
        return [str(tools / "bin/osemgrep"), "scan", "--experimental", "--oss-only", "--metrics=off", "--json", "--strict", "--verbose", "--disable-version-check", "--disable-nosem", "--no-git-ignore", "--x-ignore-semgrepignore-files", "--no-rewrite-rule-ids", "--max-target-bytes=0", "--jobs=2", "--timeout=30", *rules, "--", *names]
    return [str(tools / "bin/opengrep"), "scan", "--json", "--strict", "--disable-version-check", "--disable-nosem", "--no-git-ignore", "--x-ignore-semgrepignore-files", "--no-rewrite-rule-ids", "--max-target-bytes=0", "--taint-intrafile", "--jobs=2", "--timeout=30", *rules, "--", *names]


def scanner_library_dir(lang, tools):
    # Darwin's first LC_RPATH is already @executable_path/libs; only glibc needs an override.
    return tools / "bin" / "libs" if ENGINES[lang] == "semgrep" and platform.system() == "Linux" else None


def interpreter_library_dir():
    """The shared libpython directory a child of this interpreter needs, or None.

    run() scrubs the environment, LD_LIBRARY_PATH included. A shared build that finds libpython only through that
    variable (setup-python's tool cache on a self-hosted runner, installed under _work/_tool) then fails in the child
    with "libpython3.12.so.1.0: cannot open shared object file", so the child gets this interpreter's library back.
    sysconfig's LIBDIR is the build host's configure prefix (/opt/hostedtoolcache/... for setup-python's builds), not
    where a relocated tool cache put the library, so the running installation's own lib directory is tried first.
    """
    if platform.system() != "Linux" or not sysconfig.get_config_var("Py_ENABLE_SHARED"):
        return None
    library = sysconfig.get_config_var("INSTSONAME") or sysconfig.get_config_var("LDLIBRARY")
    for directory in (Path(sys.base_prefix) / "lib", Path(sysconfig.get_config_var("LIBDIR"))):
        if (directory / library).is_file():
            return directory
    # Neither: the loader finds it some other way (RUNPATH, ld.so.conf), or the child fails and its log says so.
    return None


def vendor_check(root, work):
    return run([sys.executable, str(root / "scripts/validate_rust_vendor.py")], root, work, "vendor", 120, library_dir=interpreter_library_dir())


def scan(root, tools, work, language):
    require(language in (*LANGUAGES, "all"), "unknown language")
    require(not work.is_relative_to(root) and not tools.is_relative_to(root), "scanner work/tools must be outside source tree")
    lock = read_lock(root)
    setup_data = check_tools(root, tools, lock)
    work.mkdir(mode=0o700, parents=False, exist_ok=False)
    receipt = {"schema": "sema.local-sast/v1", "status": "INCOMPLETE", "language": language,
               "inputs": input_identity(root, lock), "tools": setup_data, "commands": [], "analyses": [],
               "source_root": str(root), "tools_root": str(tools), "work_root": str(work)}
    save(work / "evidence.json", receipt)
    try:
        receipt["source"] = {"commit": git(root, "rev-parse", "HEAD").decode().strip(), "tree": git(root, "rev-parse", "HEAD^{tree}").decode().strip(), "qualification": "working-tree hashes, not a clean-commit attestation"}
        vendor = vendor_check(root, work)
        receipt["commands"].append(vendor)
        require(vendor["exit_code"] == 0, "vendor boundary validation failed")
        inv = inventory(root)
        save(work / "inventory.json", inv)
        snapshot = work / "snapshot"
        snapshot.mkdir()
        for row in inv["sources"]:
            source = snapshot / row["scan_path"]
            source.parent.mkdir(parents=True, exist_ok=True)
            source.write_bytes((root / row["path"]).read_bytes())
            require(sha(source) == row["sha256"], "source changed during snapshot")
        findings = []
        failures = []
        for lang in LANGUAGES if language == "all" else (language,):
            expected = {r["scan_path"]: r for r in inv["sources"] if r["language"] == lang}
            groups = [[name] for name in sorted(expected)] if lang == "actions" else [sorted(expected)]
            for index, names in enumerate(groups):
                label = f"{lang}-{index}"
                argv = scanner_argv(lang, names, root, tools)
                command = run(argv, snapshot, work, label, library_dir=scanner_library_dir(lang, tools))
                command["tool"] = ENGINES[lang]
                command["binary_sha256"] = setup_data["tools"][command["tool"]]["binary_sha256"]
                receipt["commands"].append(command)
                analysis = {"language": lang, "targets": names, "command_index": len(receipt["commands"]) - 1}
                receipt["analyses"].append(analysis)
                try:
                    require(command["exit_code"] == 0, f"scanner failed: {label}")
                    report = load(work / command["stdout"])
                    subset = {n: expected[n] for n in names}
                    if lang == "actions":
                        findings.extend(adapt_zizmor(report, subset, snapshot, lock["tools"]["zizmor"]["version"]))
                    else:
                        findings.extend(adapt_pattern_engine(report, subset, snapshot, selected_rules(lock, lang), ENGINES[lang], lock["tools"][ENGINES[lang]]["version"]))
                except (Incomplete, KeyError, TypeError, ValueError) as exc:
                    failures.append(f"{label}: {exc}")
        require(inventory(root) == inv and input_identity(root, lock) == receipt["inputs"], "source/config changed during analysis")
        save(work / "findings.json", findings)
        require(not failures, "; ".join(failures))
        # Each mandatory lane rejects stale reviews in its own scope; all-mode checks all.
        triaged = dispositions(findings, load(root / INPUTS[2]), language=language)
        save(work / "findings.json", triaged)
        receipt["status"] = "FINDINGS" if any(f["disposition"] == "untriaged" for f in triaged) else "SOFTWARE_SAST_PASS"
    except (Incomplete, OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as exc:
        receipt["error"] = str(exc)
        print(f"local SAST: {exc}; evidence={work / 'evidence.json'}", file=sys.stderr)
    receipt["artifacts"] = {p.relative_to(work).as_posix(): sha(p) for p in sorted(work.rglob("*")) if p.is_file() and p.name != "evidence.json" and not p.is_relative_to(work / "home")}
    save(work / "evidence.json", receipt)
    return 0 if receipt["status"] == "SOFTWARE_SAST_PASS" else 1


def validate(root, work):
    lock = read_lock(root)
    # The excluded source must still match the authenticated vendor manifest;
    # old successful command logs cannot authorize later vendor mutations.
    validate_rust_vendor.load_vendor(root)
    receipt = load(relative_file(work, "evidence.json"))
    require(set(receipt) == {"schema", "status", "language", "inputs", "tools", "commands", "analyses",
                            "source_root", "tools_root", "work_root", "source", "artifacts"}, "unknown/missing SAST evidence fields")
    require(receipt.get("schema") == "sema.local-sast/v1" and receipt.get("language") in (*LANGUAGES, "all"), "invalid SAST evidence schema/language")
    require(receipt.get("status") in {"SOFTWARE_SAST_PASS", "FINDINGS"}, "incomplete SAST evidence")
    require(receipt["inputs"] == input_identity(root, lock), "stale SAST input identity")
    require(set(receipt["source"]) == {"commit", "tree", "qualification"}
            and receipt["source"]["qualification"] == "working-tree hashes, not a clean-commit attestation", "source identity schema drift")
    command_fields = {"argv", "cwd", "exit_code", "timed_out", "stdout", "stderr", "stdout_sha256", "stderr_sha256"}
    for index, command in enumerate(receipt["commands"]):
        require(set(command) == command_fields | ({"tool", "binary_sha256"} if index else set()), "unknown/missing command fields")
    require(receipt["source"]["commit"] == git(root, "rev-parse", "HEAD").decode().strip()
            and receipt["source"]["tree"] == git(root, "rev-parse", "HEAD^{tree}").decode().strip(), "stale SAST commit/tree")
    inv = inventory(root)
    require(load(relative_file(work, "inventory.json")) == inv, "stale/incomplete SAST source inventory")
    for name, expected_hash in receipt["artifacts"].items():
        require(sha(relative_file(work, name)) == expected_hash, f"SAST artifact changed: {name}")
    required_artifacts = {"inventory.json", "findings.json"} | {"snapshot/" + row["scan_path"] for row in inv["sources"]}
    for row in inv["sources"]:
        require(sha(relative_file(work, "snapshot/" + row["scan_path"])) == row["sha256"], "SAST snapshot differs from subject")
    selected = LANGUAGES if receipt["language"] == "all" else (receipt["language"],)
    expected_coverage = {(r["language"], r["scan_path"]) for r in inv["sources"] if r["language"] in selected}
    seen, used_commands, findings = set(), set(), []
    tools = receipt["tools"]
    require(set(tools) == {"schema", "platform", "lock_sha256", "tools", "rule_pack_sha256"}
            and set(tools["tools"]) == set(lock["tools"])
            and tools["rule_pack_sha256"] == lock["rule_pack"]["sha256"], "unknown tools/rule-pack evidence")
    require(tools["schema"] == "sema.sast-setup/v1" and tools["lock_sha256"] == sha(root / INPUTS[0]), "tool lock evidence stale")
    require(all(tools["platform"] in spec["platforms"] for spec in lock["tools"].values()), "unknown tool platform")
    for name, spec in lock["tools"].items():
        require(tools["tools"][name] == tool_identity(spec, spec["platforms"][tools["platform"]]), "tool evidence identity mismatch")
    for analysis in receipt["analyses"]:
        require(set(analysis) == {"language", "targets", "command_index"}, "unknown/missing analysis fields")
        lang = analysis["language"]
        require(lang in selected and analysis["targets"], "unknown/empty analysis")
        index = analysis["command_index"]
        require(type(index) is int and index > 0 and index not in used_commands, "duplicate analysis command")
        used_commands.add(index)
        command = receipt["commands"][index]
        require(command["exit_code"] == 0 and command["timed_out"] is False, "unsuccessful scanner command")
        require(command["argv"] == scanner_argv(lang, analysis["targets"], Path(receipt["source_root"]), Path(receipt["tools_root"])), "scanner invocation drift")
        require(command["cwd"] == str(Path(receipt["work_root"]) / "snapshot"), "scanner input root drift")
        tool = ENGINES[lang]
        require(command["tool"] == tool and command["binary_sha256"] == tools["tools"][tool]["binary_sha256"], "wrong scanner command identity")
        for field in ("stdout", "stderr"):
            name = command[field]
            required_artifacts.add(name)
            require(sha(relative_file(work, name)) == command[field + "_sha256"], "scanner log/report changed")
        target_map = {}
        for name in analysis["targets"]:
            key = (lang, name)
            require(key in expected_coverage and key not in seen, "duplicate/unknown analysis target")
            seen.add(key)
            target_map[name] = next(r for r in inv["sources"] if r["scan_path"] == name)
        report = load(work / command["stdout"])
        original_snapshot = Path(command["cwd"])
        if lang == "actions":
            require(len(target_map) == 1, "Actions coverage requires one explicit parsed input per command")
            findings.extend(adapt_zizmor(report, target_map, original_snapshot, lock["tools"][tool]["version"]))
        else:
            findings.extend(adapt_pattern_engine(report, target_map, original_snapshot, selected_rules(lock, lang), tool, lock["tools"][tool]["version"]))
    require(seen == expected_coverage, "missing mandatory SAST coverage")
    require(used_commands == set(range(1, len(receipt["commands"]))), "unbound/extra command records")
    vendor = receipt["commands"][0]
    require(vendor["exit_code"] == 0 and vendor["timed_out"] is False, "vendor boundary not validated")
    require(len(vendor["argv"]) == 2 and vendor["argv"][1] == str(Path(receipt["source_root"]) / "scripts/validate_rust_vendor.py")
            and vendor["cwd"] == receipt["source_root"], "wrong vendor boundary validator")
    for field in ("stdout", "stderr"):
        required_artifacts.add(vendor[field])
        require(sha(relative_file(work, vendor[field])) == vendor[field + "_sha256"], "vendor log changed")
    require(required_artifacts == set(receipt["artifacts"]), "missing/extra artifact bindings")
    triaged = dispositions(findings, load(root / INPUTS[2]), language=receipt["language"])
    require(load(work / "findings.json") == triaged, "finding report/disposition mismatch")
    require(not any(f["disposition"] == "untriaged" for f in triaged), "untriaged SAST findings block")
    require(receipt["status"] == "SOFTWARE_SAST_PASS", "status does not match validated findings")
    return {"languages": list(selected), "source_files": len(seen), "findings": len(findings), "status": "SOFTWARE_SAST_PASS"}


@cancellation_signals()
def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("setup", "scan", "validate"):
        command = commands.add_parser(name)
        command.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
        if name != "validate":
            command.add_argument("--tools-dir", type=Path, required=True)
        if name != "setup":
            command.add_argument("--work", type=Path, required=True)
        if name == "setup":
            command.add_argument("--asset-dir", type=Path)
            command.add_argument("--allow-download", action="store_true")
        if name == "scan":
            command.add_argument("--language", choices=(*LANGUAGES, "all"), default="all")
    args = parser.parse_args()
    try:
        root = args.root.resolve(strict=True)
        if args.command == "setup":
            setup(root, args.tools_dir.resolve(), args.asset_dir.resolve() if args.asset_dir else None, args.allow_download)
            return 0
        if args.command == "scan":
            return scan(root, args.tools_dir.resolve(strict=True), args.work.resolve(), args.language)
        print(json.dumps(validate(root, args.work.resolve(strict=True)), sort_keys=True))
        return 0
    except (Incomplete, OSError, ValueError, KeyError, TypeError, IndexError, subprocess.SubprocessError) as exc:
        print(f"local SAST: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
