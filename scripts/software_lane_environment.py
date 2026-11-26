#!/usr/bin/env python3
"""Independent installed distribution payload admission against retained lock inputs.

Registry wheels must match a reviewed lock digest, not merely an installed RECORD.
Git packages must match the exact locked checkout and installed source/resource bytes.
No installer, resolver, network request or model code is invoked here.
"""
from __future__ import annotations

import ast
import configparser
import base64
import csv
import hashlib
import io
import json
from pathlib import Path, PurePosixPath
import os
import re
import stat
import tomllib
import zipfile

from software_lane_evidence import Incomplete, MAX_ENTRIES, absolute, capture, clean_env, exact, identity, inventory, load, need, nonsecret, sha

DISCOVER = r'''
import importlib.metadata as m,importlib.util,json,marshal,platform,site,sys,sysconfig
from pathlib import Path
# -I -S keeps receipt-selected startup code out of both sys.path and execution.
# Before Python 3.14 -S also suppresses venv prefix discovery, so derive the
# managed prefix from the explicitly admitted lexical executable, not sys.prefix.
prefix=Path(sys.argv[1]).absolute().parent.parent
cfg=prefix/'pyvenv.cfg'
if not cfg.is_file(): raise RuntimeError('explicit managed virtual environment required')
configuration={key.strip():value.strip() for key,value in (line.split('=',1) for line in cfg.read_text().splitlines() if '=' in line)}
if configuration.get('include-system-site-packages', '').strip().lower()!='false':
    raise RuntimeError('managed environment must exclude system site packages')
roots=sorted(set(site.getsitepackages([str(prefix)])))
rows=[]
for d in m.distributions(path=roots):
    files=d.files
    if files is None: raise RuntimeError('installed distribution has no RECORD: '+d.metadata['Name'])
    record=[str(d.locate_file(f)) for f in files if str(f).endswith('.dist-info/RECORD')]
    if len(record)!=1: raise RuntimeError('missing/ambiguous RECORD')
    rows.append({'name':d.metadata['Name'],'version':d.version,'record':record[0],'root':str(d.locate_file(''))})
checked=0
for root in roots:
    for p in Path(root).rglob('*.pyc'):
        checked+=1
        if checked>200000: raise RuntimeError('bytecode inventory exceeds bound')
        source=Path(importlib.util.source_from_cache(str(p)))
        raw=p.read_bytes()
        if raw[:4]!=importlib.util.MAGIC_NUMBER or not source.is_file(): raise RuntimeError('unverifiable installed bytecode')
        code=marshal.loads(raw[16:])
        optimize=2 if '.opt-2.' in p.name else 1 if '.opt-1.' in p.name else 0
        if code!=compile(source.read_bytes(),code.co_filename,'exec',optimize=optimize): raise RuntimeError('installed bytecode differs from source')
print(json.dumps({'python':platform.python_version(),'prefix':str(prefix),'base_prefix':sys.base_prefix,'platform':sysconfig.get_platform(),'packages':rows,'site_roots':roots},sort_keys=True))
'''


def normalized(name):
    return re.sub(r"[-_.]+", "-", name).lower()


def lock_packages(path):
    text = Path(path).read_text()
    if Path(path).suffix == ".lock" and "[[package]]" in text:
        lock = tomllib.loads(text)
        result = {}
        for row in lock["package"]:
            source = row["source"]
            if "virtual" in source:
                continue
            key = (normalized(row["name"]), row["version"])
            need(key not in result, "duplicate environment lock package")
            hashes = {entry["hash"].removeprefix("sha256:") for entry in row.get("wheels", [])}
            result[key] = {"hashes": hashes, "git": source.get("git")}
        return result
    result = {}
    for line in text.replace("\\\n", " ").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        line = line.split(" #", 1)[0]
        match = re.fullmatch(r"([A-Za-z0-9_.-]+)==([^\s;]+)((?:\s+--hash=sha256:[0-9a-f]{64})+)", line)
        need(match is not None, "Quarks lock must use exact full transitive name==version --hash=sha256:... requirements or uv.lock; markers/unhashed/direct installs need reviewed resolved lock")
        key = (normalized(match[1]), match[2])
        need(key not in result, "duplicate environment lock requirement")
        result[key] = {"hashes": set(re.findall(r"sha256:([0-9a-f]{64})", match[3])), "git": None}
    need(result, "empty environment lock")
    return result


def installed_files(record, prefix):
    record, prefix = Path(record), Path(prefix).resolve()
    base = record.parent.parent
    rows = list(csv.reader(io.StringIO(record.read_text())))
    need(0 < len(rows) <= MAX_ENTRIES, "empty/excessive installed RECORD")
    result = {}
    for row in rows:
        need(len(row) == 3, "malformed installed RECORD row")
        name, encoded, size = row
        need(name not in result and not PurePosixPath(name).is_absolute(), "duplicate/absolute installed RECORD path")
        path = base / name
        # Public certificate bundles are admitted only by subsequent exact locked
        # wheel/source comparison; external asset caches do not get this exception.
        nonsecret(path, public_source=True)
        resolved = path.resolve(strict=True)
        need(resolved.is_relative_to(prefix) and resolved.is_file(), "installed package payload escapes managed environment")
        need(not path.is_symlink(), "installed package payload symlink refused")
        digest = sha(resolved)
        if encoded:
            need(encoded.startswith("sha256="), "installed RECORD must use SHA256")
            expected = base64.urlsafe_b64encode(bytes.fromhex(digest)).decode().rstrip("=")
            need(encoded[7:] == expected and size == str(resolved.stat().st_size), "installed RECORD payload hash/size mismatch")
        else:
            need(resolved == record.resolve() or name.endswith(".pyc"), "unhashed installed payload refused")
        result[name] = {"path": str(resolved), "sha256": digest, "bytes": resolved.stat().st_size}
    return result


def wheel_distribution(archive):
    infos = archive.infolist()
    need(len(infos) <= MAX_ENTRIES and len({item.filename for item in infos}) == len(infos), "duplicate/excessive environment wheel records")
    metadata = []
    for info in infos:
        name = PurePosixPath(info.filename)
        need(not name.is_absolute() and ".." not in name.parts and not stat.S_ISLNK(info.external_attr >> 16), "unsafe environment wheel entry")
        need(info.file_size <= 2 * 1024**3, "environment wheel member exceeds bound")
        if info.filename.endswith(".dist-info/METADATA"):
            metadata.append(info.filename)
    need(len(metadata) == 1, "environment wheel metadata missing/ambiguous")
    text = archive.read(metadata[0]).decode()
    names, versions = re.findall(r"^Name: (.+)$", text, re.M), re.findall(r"^Version: (.+)$", text, re.M)
    need(len(names) == len(versions) == 1, "environment wheel package identity missing")
    return normalized(names[0]), versions[0]


def launcher_matches(text, name, entry_points):
    config = configparser.ConfigParser(interpolation=None)
    config.read_string(entry_points)
    need(config.has_option("console_scripts", name), "installed launcher absent from locked wheel entry points")
    target = config.get("console_scripts", name).split("[", 1)[0].strip()
    match = re.fullmatch(r"([A-Za-z_][A-Za-z0-9_.]*):([A-Za-z_][A-Za-z0-9_.]*)", target)
    need(match is not None, "invalid locked wheel console entry point")
    module, function = match.groups()
    imported = function.split(".")[0]
    body = f"import sys\nfrom {module} import {imported}\nif __name__ == '__main__':\n"
    endings = [
        f"    sys.exit({function}())\n",
        f"    sys.argv[0] = sys.argv[0].removesuffix('-script.pyw').removesuffix('.exe')\n    sys.exit({function}())\n",
        f"    if sys.argv[0].endswith('-script.py'):\n        sys.argv[0] = sys.argv[0][:-10]\n    elif sys.argv[0].endswith('.exe'):\n        sys.argv[0] = sys.argv[0][:-4]\n    sys.exit({function}())\n",
    ]
    candidates = [body + ending for ending in endings]
    candidates.append("import re\n" + body + f"    sys.argv[0] = re.sub(r'(-script\\.pyw|\\.exe)?$', '', sys.argv[0])\n    sys.exit({function}())\n")
    need(text.startswith("#!") and len(text) < 16384, "invalid installed launcher")
    tree = ast.dump(ast.parse(text), include_attributes=False)
    need(any(tree == ast.dump(ast.parse(candidate), include_attributes=False) for candidate in candidates), "installed launcher differs from locked entry-point template")


def check_wheel(archive_path, installed):
    with zipfile.ZipFile(archive_path) as archive:
        wheel_distribution(archive)
        entries = [info.filename for info in archive.infolist() if info.filename.endswith(".dist-info/entry_points.txt")]
        need(len(entries) <= 1, "ambiguous wheel entry points")
        entry_points = archive.read(entries[0]).decode() if entries else ""
        admitted = set()
        for info in archive.infolist():
            name = info.filename
            if info.is_dir() or name.endswith(".dist-info/RECORD"):
                continue
            if ".data/" in name:
                # Purelib/platlib relocation is standardized; entry-point script
                # generation is checked through installed RECORD, not wheel bytes.
                _, scheme, name = name.split("/", 2)
                need(scheme in {"purelib", "platlib"}, "environment wheel uses unsupported external data/script scheme")
            need(name in installed, f"locked wheel payload missing from installation: {name}")
            with archive.open(info) as stream:
                expected = hashlib.file_digest(stream, "sha256").hexdigest()
            need(installed[name]["sha256"] == expected and installed[name]["bytes"] == info.file_size, f"installed bytes differ from locked wheel: {name}")
            admitted.add(name)
        for name in installed:
            if name in admitted or name.endswith(".pyc"):
                continue
            if ".dist-info/" in name:
                need(name.rsplit("/", 1)[-1] in {"RECORD", "INSTALLER", "REQUESTED", "direct_url.json", "uv_cache.json"}, f"unadmitted installed metadata: {name}")
            else:
                # Console scripts generated by the installer must be plain Python
                # launchers, never arbitrary executable replacements.
                need(name.startswith("../") and Path(installed[name]["path"]).parent.name in {"bin", "Scripts"}, f"extra installed package payload: {name}")
                text = Path(installed[name]["path"]).read_text()
                launcher_matches(text, Path(name).name, entry_points)


def check_git(source, locked, installed, git):
    source = absolute(source)
    revision = locked.rsplit("#", 1)[-1]
    need(re.fullmatch(r"[0-9a-f]{40}", revision) is not None, "git environment package must pin an immutable commit")
    # Plumbing reads immutable objects only: no index/stat shortcuts, checkout
    # filters, textconv, fsmonitor hooks, replacement refs or lazy network fetch.
    env = clean_env()
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull, GIT_NO_REPLACE_OBJECTS="1", GIT_NO_LAZY_FETCH="1", GIT_ALLOW_PROTOCOL="")
    command = [git, "--no-replace-objects", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=" + os.devnull, "-c", "protocol.allow=never", "-C", source]
    head = capture([*command, "rev-parse", "--verify", "HEAD"], source, env=env).decode().strip()
    need(head == revision, "git package checkout differs from environment lock")
    def object_bytes(kind, oid):
        raw = capture([*command, "cat-file", kind, oid], source, env=env)
        # The checkout owns its object database too. Verify the object name,
        # rather than trusting a loose/alternate object filed under a false ID.
        digest = hashlib.sha1()
        digest.update(f"{kind} {len(raw)}\0".encode("ascii"))
        digest.update(raw)
        need(digest.hexdigest() == oid, "git package object differs from pinned object ID")
        return raw

    commit = object_bytes("commit", revision)
    tree_line = commit.split(b"\n", 1)[0]
    need(re.fullmatch(rb"tree [0-9a-f]{40}", tree_line) is not None, "git environment lock does not identify a canonical commit")
    sources, pending, count = {}, [("", tree_line[5:].decode("ascii"), 0)], 0
    while pending:
        parent, tree_oid, depth = pending.pop()
        need(depth <= 64, "git package tree depth exceeds bound")
        tree = object_bytes("tree", tree_oid)
        offset, names = 0, set()
        while offset < len(tree):
            end = tree.find(b"\0", offset)
            need(end >= offset and end + 21 <= len(tree), "invalid git package tree object")
            mode, raw_name = tree[offset:end].split(b" ", 1)
            name = raw_name.decode("utf-8")
            need(name not in {"", ".", ".."} and "/" not in name and "\\" not in name and name not in names, "unsafe/duplicate git package tree path")
            names.add(name)
            name = parent + name
            oid = tree[end + 1:end + 21].hex()
            offset = end + 21
            count += 1
            need(count <= MAX_ENTRIES, "git package tree count exceeds bound")
            if mode == b"40000":
                pending.append((name + "/", oid, depth + 1))
                continue
            need(mode in {b"100644", b"100755"}, "unsupported git package tree entry")
            blob = object_bytes("blob", oid)
            item = identity(source / name)
            need(item["sha256"] == hashlib.sha256(blob).hexdigest() and item["bytes"] == len(blob), f"git package bytes differ from pinned commit blob: {name}")
            sources[name] = item
    need(sources, "empty git package tree")
    direct = [row for name, row in installed.items() if name.endswith(".dist-info/direct_url.json")]
    need(len(direct) == 1, "git installation requires retained direct_url origin")
    origin = json.loads(Path(direct[0]["path"]).read_text())
    need(origin.get("vcs_info", {}).get("commit_id") == revision and origin.get("vcs_info", {}).get("vcs") == "git", "installed git origin differs from lock")
    for name, row in installed.items():
        if ".dist-info/" in name or name.endswith(".pyc") or name.startswith("../"):
            continue
        matches = [item for path, item in sources.items() if path == name or path.endswith("/" + name)]
        need(len(matches) == 1 and matches[0]["sha256"] == row["sha256"] and matches[0]["bytes"] == row["bytes"], f"installed git package payload differs from exact source: {name}")
    return {"commit": revision, "files": sources}


def validate_environment(python: Path, config: dict):
    exact(config, {"lock", "archives", "git_sources", "git"} | ({"bootstrap_manifest"} if "bootstrap_manifest" in config else set()), "managed environment configuration")
    need(type(config["git_sources"]) is dict, "git_sources must map locked package names to exact checkouts")
    lock = identity(config["lock"])
    git = identity(config["git"], allow_link=True)
    archives = absolute(config["archives"])
    need(archives.is_dir() and not archives.is_symlink(), "retained locked wheel directory required")
    locked = lock_packages(config["lock"])
    observed = json.loads(capture([python, "-I", "-B", "-S", "-c", DISCOVER, python], archives))
    if Path(config["lock"]).suffix == ".lock" and "[[package]]" in Path(config["lock"]).read_text():
        required_python = tomllib.loads(Path(config["lock"]).read_text()).get("requires-python", "")
        if re.fullmatch(r"==[0-9]+\.[0-9]+\.\*", required_python):
            need(observed["python"].startswith(required_python[2:-1]), "managed Python differs from lock interpreter requirement")
    wheel_map = {}
    archive_inventory = []
    for path in sorted(archives.iterdir()):
        need(path.is_file() and path.suffix == ".whl" and not path.is_symlink(), "archive directory must contain only actual retained wheels")
        item = identity(path)
        with zipfile.ZipFile(path) as archive:
            key = wheel_distribution(archive)
        need(key not in wheel_map, "multiple environment wheels for one package/platform")
        wheel_map[key] = (path, item)
        archive_inventory.append(item)
    packages, seen, used_wheels, used_git = [], set(), set(), set()
    for package in observed["packages"]:
        exact(package, {"name", "version", "record", "root"}, "installed distribution")
        key = (normalized(package["name"]), package["version"])
        need(key not in seen and key in locked, f"installed distribution missing from reviewed full environment lock: {key}")
        seen.add(key)
        files = installed_files(package["record"], observed["prefix"])
        entry = locked[key]
        source = None
        if entry["git"]:
            need(key[0] in config["git_sources"], f"supply exact locked git checkout for {key[0]}")
            source = check_git(config["git_sources"][key[0]], entry["git"], files, config["git"])
            used_git.add(key[0])
        else:
            need(key in wheel_map and wheel_map[key][1]["sha256"] in entry["hashes"], f"missing genuine locked wheel archive: {key}")
            check_wheel(wheel_map[key][0], files)
            used_wheels.add(key)
        packages.append({"name": key[0], "version": key[1], "record": identity(package["record"]), "files": files, "git_source": source})
    need(used_wheels == set(wheel_map) and used_git == set(config["git_sources"]), "unused/extra environment archive or git source")
    need(seen, "managed environment contains no locked distributions")
    prefix = Path(observed["prefix"]).resolve()
    need(prefix != Path(observed["base_prefix"]).resolve(), "explicit managed virtual environment required")
    configuration = identity(prefix / "pyvenv.cfg")
    lock_text = Path(config["lock"]).read_text()
    if "[[package]]" not in lock_text:
        need(seen == set(locked), "full transitive requirements lock has missing installed packages")
    else:
        virtual = [package for package in tomllib.loads(lock_text)["package"] if "virtual" in package["source"]]
        required = {normalized(dependency["name"]) for package in virtual for dependency in package.get("dependencies", [])}
        need(required <= {name for name, _ in seen}, "canonical environment runtime dependency missing")
    bootstrap = load(config["bootstrap_manifest"]) if "bootstrap_manifest" in config else {}
    need(type(bootstrap) is dict and set(bootstrap) <= {"_virtualenv.py", "_virtualenv.pth"} and all(type(value) is str and re.fullmatch(r"[0-9a-f]{64}", value) for value in bootstrap.values()), "bootstrap admission must contain reviewed uv installer payload hashes only")
    admitted = {row["path"] for package in packages for row in package["files"].values()}
    site_files, used_bootstrap = {}, set()
    for directory in observed["site_roots"]:
        root = Path(directory).resolve()
        need(root.is_relative_to(Path(observed["prefix"]).resolve()), "package root escapes managed environment")
        if not root.exists():
            continue
        # On Windows site also admits the venv prefix itself. Its structural
        # directories/configuration are not installed packages; all other prefix
        # payloads (including .pth/startup modules) still require admission.
        excluded = ("Lib", "Scripts", "Include", "pyvenv.cfg", ".gitignore") if root == prefix else ()
        records = inventory(root, excluded)
        for row in records:
            path = root / row["path"]
            if str(path) in admitted or path.suffix == ".pyc":
                continue
            need(row["path"] in bootstrap and row["sha256"] == bootstrap[row["path"]], f"unrecorded installed environment payload: {row['path']}; provide reviewed bootstrap_manifest only for genuine uv bootstrap files")
            used_bootstrap.add(row["path"])
        site_files[str(root)] = records
    need(used_bootstrap == set(bootstrap), "unused bootstrap admission")
    return {"python": identity(python, allow_link=True), "configuration": configuration, "version": observed["python"], "prefix": observed["prefix"], "base_prefix": observed["base_prefix"], "platform": observed["platform"], "lock": lock, "git": git, "archives": archive_inventory, "packages": sorted(packages, key=lambda row: row["name"]), "site_files": site_files, "bootstrap_manifest": identity(config["bootstrap_manifest"]) if "bootstrap_manifest" in config else None}
