#!/usr/bin/env python3.12
"""In-container gate runner for the Sema Linux container diagnostic.

Runs INSIDE the ephemeral ubuntu:22.04 diagnostic container (never on the
host, never on a hosted runner). Executes the ordered gate list against a
container-local copy of the read-only mounted source snapshot, records one
honest result row per gate, and emits a machine-readable fragment that the
host driver wraps into a `sema.linux-container-diagnostic/v1` report.

Fail-closed rules:
- every assertion decodes bytes (ELF e_machine, uname, rustc -vV) instead of
  trusting labels;
- a gate whose prerequisite did not PASS is recorded as SKIP `cascade: ...`,
  never silently green;
- the global time bound marks remaining gates SKIP `time-bound: ...` and the
  fragment `partial` — partial evidence is labeled, never discarded;
- the fragment is rewritten atomically after every gate so even a killed
  container leaves a truthful partial record.

Exit codes: 0 all gates PASS; 1 at least one gate FAIL; 3 no FAIL but the
time bound interrupted the run (partial).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import signal
import stat
import subprocess
import sys
import tarfile
import time
from datetime import datetime, timezone
from pathlib import Path, PurePosixPath

sys.path.insert(0, str(Path(__file__).resolve().parent))
from lanes import (
    APPLICATIONS,
    CHECKSUM_LINE_PATTERN,
    ELF_MACHINE_NAMES,
    EXAMPLES,
    FRAGMENT_SCHEMA,
    LANES,
    MAX_ARCHIVE_BYTES,
    MAX_BINARY_BYTES,
    MAX_README_BYTES,
    OS_PRETTY_SUBSTRING,
    PYTHON_PREFIX,
    RUSTC_SEMVER,
)

CHECKSUM_LINE = re.compile(CHECKSUM_LINE_PATTERN)
DETAIL_LIMIT = 700


class GateFail(Exception):
    """A gate reached a verdict: FAIL, with the subprocess exit code if any."""

    def __init__(self, detail: str, exit_code: int | None = None):
        super().__init__(detail)
        self.detail = detail
        self.exit_code = exit_code


class TimeBound(Exception):
    """The global time bound (or SIGTERM) interrupted the run."""

    def __init__(self, cause: str):
        super().__init__(cause)
        self.cause = cause


def utc_now() -> str:
    return (
        datetime.now(timezone.utc)
        .isoformat(timespec="seconds")
        .replace("+00:00", "Z")
    )


def sha256_file(path: Path, ceiling: int) -> tuple[str, int]:
    before = path.lstat()
    if not stat.S_ISREG(before.st_mode) or not 0 < before.st_size <= ceiling:
        raise GateFail(
            f"{path.name}: must be a bounded regular non-symlink file "
            f"(size {before.st_size}, ceiling {ceiling})"
        )
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while chunk := handle.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest(), before.st_size


def decode_elf_header(prefix: bytes, label: str) -> dict:
    if len(prefix) < 20 or prefix[:4] != b"\x7fELF":
        raise GateFail(f"{label}: not an ELF file (bad magic)")
    ei_class, ei_data = prefix[4], prefix[5]
    if ei_class != 2:
        raise GateFail(f"{label}: EI_CLASS {ei_class} != 2 (ELF64 required)")
    if ei_data != 1:
        raise GateFail(f"{label}: EI_DATA {ei_data} != 1 (little-endian required)")
    machine_value = int.from_bytes(prefix[18:20], "little")
    return {
        "class": ei_class,
        "data": ei_data,
        "machine_value": machine_value,
        "machine_name": ELF_MACHINE_NAMES.get(machine_value, f"EM_{machine_value}"),
    }


class Runner:
    def __init__(
        self,
        lane_name: str,
        src: Path,
        work: Path,
        out: Path,
        time_bound: int,
    ):
        self.lane_name = lane_name
        self.lane = LANES[lane_name]
        self.src = src
        self.work = work
        self.out = out
        self.time_bound = time_bound
        self.deadline = time.monotonic() + time_bound
        self.started_at = utc_now()
        self.stop_cause: str | None = None
        self.deadline_hit = False
        self.deadline_cause: str | None = None
        self.gates: list[dict] = []
        self.results: dict[str, str] = {}
        self.binaries: list[dict] = []
        self.archives: list[dict] = []
        self.checksum_ledger: dict | None = None
        self.toolchain: dict | None = None
        self.logs = out / "logs"
        self.logs.mkdir(parents=True, exist_ok=True)
        self.artifacts = out / "artifacts"
        self.artifacts.mkdir(parents=True, exist_ok=True)

    # -- process execution ---------------------------------------------------

    def remaining(self) -> float:
        return self.deadline - time.monotonic()

    def base_env(self, offline: bool = True) -> dict:
        env = dict(os.environ)
        env["CARGO_TARGET_DIR"] = str(self.work / "target")
        env["CARGO_HOME"] = os.environ.get("CARGO_HOME", "/cargo-home")
        env["RUSTFLAGS"] = "-Dwarnings"
        env["CARGO_TERM_COLOR"] = "never"
        if offline:
            env["CARGO_NET_OFFLINE"] = "true"
        return env

    def exec_logged(
        self,
        gate_id: str,
        argv: list[str],
        *,
        cwd: Path,
        ceiling: float,
        env: dict | None = None,
    ) -> tuple[int, str]:
        """Run argv, streaming output to the gate log. Returns (rc, log tail).

        Raises TimeBound when the global deadline or SIGTERM interrupts;
        raises GateFail when the per-gate ceiling (tighter than the global
        deadline) expires.
        """
        budget = min(ceiling, self.remaining())
        if budget < 5:
            raise TimeBound("global deadline reached before gate start")
        gate_limited = ceiling <= self.remaining()
        log_path = self.logs / f"{gate_id}.log"
        with log_path.open("ab") as log:
            log.write(f"$ {' '.join(argv)}\n".encode())
            log.flush()
            proc = subprocess.Popen(
                argv,
                cwd=cwd,
                env=env or self.base_env(),
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
            start = time.monotonic()
            while True:
                rc = proc.poll()
                if rc is not None:
                    break
                if self.stop_cause is not None:
                    self._kill(proc)
                    raise TimeBound(self.stop_cause)
                if time.monotonic() - start > budget:
                    self._kill(proc)
                    if gate_limited:
                        raise GateFail(
                            f"gate ceiling of {int(ceiling)}s exceeded", None
                        )
                    raise TimeBound("global deadline reached mid-gate")
                time.sleep(0.25)
        return rc, self.log_tail(gate_id)

    @staticmethod
    def _kill(proc: subprocess.Popen) -> None:
        try:
            os.killpg(proc.pid, signal.SIGTERM)
        except ProcessLookupError:
            return
        for _ in range(40):
            if proc.poll() is not None:
                return
            time.sleep(0.25)
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        proc.wait()

    def log_tail(self, gate_id: str, limit: int = DETAIL_LIMIT) -> str:
        log_path = self.logs / f"{gate_id}.log"
        if not log_path.exists():
            return ""
        data = log_path.read_bytes()
        return data[-limit:].decode("utf-8", errors="replace")

    def log_text(self, gate_id: str) -> str:
        log_path = self.logs / f"{gate_id}.log"
        if not log_path.exists():
            return ""
        return log_path.read_text(encoding="utf-8", errors="replace")

    # -- gate bookkeeping ----------------------------------------------------

    def gate(
        self,
        gate_id: str,
        description: str,
        command: str,
        prereqs: tuple[str, ...],
        fn,
    ) -> None:
        record = {
            "id": gate_id,
            "description": description,
            "command": command,
            "status": "SKIP",
            "exit_code": None,
            "duration_seconds": 0.0,
            "detail": "",
        }
        blocked = [p for p in prereqs if self.results.get(p) != "PASS"]
        if blocked:
            record["detail"] = f"cascade: prerequisite {blocked[0]} did not PASS"
            self._commit(record)
            return
        if self.deadline_hit or self.stop_cause is not None:
            record["detail"] = (
                f"time-bound: {self.deadline_cause or self.stop_cause}"
            )
            self._commit(record)
            return
        if self.remaining() < 5:
            self.deadline_hit = True
            self.deadline_cause = "global deadline reached"
            record["detail"] = "time-bound: global deadline reached"
            self._commit(record)
            return
        start = time.monotonic()
        try:
            detail = fn()
            record["status"] = "PASS"
            record["exit_code"] = 0
            record["detail"] = (detail or "")[:DETAIL_LIMIT]
        except GateFail as failure:
            record["status"] = "FAIL"
            record["exit_code"] = failure.exit_code
            record["detail"] = failure.detail[:DETAIL_LIMIT]
        except TimeBound as bound:
            self.deadline_hit = True
            self.deadline_cause = bound.cause
            record["status"] = "SKIP"
            record["exit_code"] = None
            record["detail"] = f"time-bound: gate interrupted ({bound.cause})"
        record["duration_seconds"] = round(time.monotonic() - start, 3)
        self._commit(record)

    def _commit(self, record: dict) -> None:
        self.gates.append(record)
        self.results[record["id"]] = record["status"]
        with (self.out / "gates.jsonl").open("a", encoding="utf-8") as stream:
            stream.write(json.dumps(record, sort_keys=True) + "\n")
        self.write_fragment(final=False)

    # -- fragment ------------------------------------------------------------

    def status(self) -> tuple[str, str | None]:
        if self.deadline_hit or self.stop_cause is not None:
            return "partial", (
                f"time bound interrupted the run: "
                f"{self.deadline_cause or self.stop_cause}"
            )
        return "complete", None

    def write_fragment(self, final: bool) -> None:
        status, cause = self.status()
        fragment = {
            "fragment_schema": FRAGMENT_SCHEMA,
            "lane": self.lane_name,
            "started_at": self.started_at,
            "finished_at": utc_now() if final else None,
            "time_bound_seconds": self.time_bound,
            "deadline_hit": self.deadline_hit or self.stop_cause is not None,
            "status": status,
            "status_cause": cause,
            "toolchain": self.toolchain,
            "gates": self.gates,
            "binaries": self.binaries,
            "archives": self.archives,
            "checksum_ledger": self.checksum_ledger,
        }
        tmp = self.out / "container-report.json.tmp"
        tmp.write_text(json.dumps(fragment, indent=2, sort_keys=True) + "\n")
        os.replace(tmp, self.out / "container-report.json")

    # -- individual gates ----------------------------------------------------

    def gate_workspace_copy(self) -> str:
        self.work.mkdir(parents=True, exist_ok=True)
        rc, tail = self.exec_logged(
            "workspace_copy",
            ["cp", "-a", f"{self.src}/.", str(self.work)],
            cwd=Path("/"),
            ceiling=900,
        )
        if rc != 0:
            raise GateFail(f"cp -a failed: {tail}", rc)
        for required in ("Cargo.toml", "Cargo.lock", "scripts/install.sh"):
            if not (self.work / required).is_file():
                raise GateFail(f"copied workspace is missing {required}")
        lock_sha, lock_size = sha256_file(
            self.work / "Cargo.lock", MAX_README_BYTES
        )
        return f"workspace copied; Cargo.lock sha256={lock_sha} ({lock_size} B)"

    def gate_toolchain_identity(self) -> str:
        outputs = {}
        for key, argv in (
            ("rustup", ["rustup", "--version"]),
            ("rustc_verbose", ["rustc", "-vV"]),
            ("cargo", ["cargo", "--version"]),
            ("python", ["python3.12", "--version"]),
            ("uname_machine", ["uname", "-m"]),
        ):
            rc, _ = self.exec_logged(
                "toolchain_identity", argv, cwd=self.work, ceiling=120
            )
            if rc != 0:
                raise GateFail(f"{' '.join(argv)} exited {rc}", rc)
        text = self.log_text("toolchain_identity")
        lines = [
            line
            for line in text.splitlines()
            if line and not line.startswith("$ ")
        ]
        outputs["rustup"] = next((entry for entry in lines if entry.startswith("rustup ")), "")
        outputs["cargo"] = next((entry for entry in lines if entry.startswith("cargo ")), "")
        outputs["rustc"] = next((entry for entry in lines if entry.startswith("rustc ")), "")
        outputs["python"] = next((entry for entry in lines if entry.startswith("Python ")), "")
        release = next((entry.split(": ", 1)[1] for entry in lines if entry.startswith("release: ")), "")
        host_triple = next((entry.split(": ", 1)[1] for entry in lines if entry.startswith("host: ")), "")
        uname_machine = lines[-1].strip() if lines else ""
        os_release = Path("/etc/os-release").read_text(encoding="utf-8")
        pretty = next(
                    (
                        entry.split("=", 1)[1].strip().strip('"')
                        for entry in os_release.splitlines()
                        if entry.startswith("PRETTY_NAME=")
                    ),
                    "",
                )
        problems = []
        if release != RUSTC_SEMVER:
            problems.append(f"rustc release {release!r} != {RUSTC_SEMVER!r}")
        if host_triple != self.lane["triple"]:
            problems.append(
                f"rustc host {host_triple!r} != {self.lane['triple']!r}"
            )
        if not outputs["cargo"].startswith(f"cargo {RUSTC_SEMVER}"):
            problems.append(f"cargo version drifted: {outputs['cargo']!r}")
        if not outputs["python"].startswith(PYTHON_PREFIX):
            problems.append(f"python version drifted: {outputs['python']!r}")
        if uname_machine != self.lane["uname_machine"]:
            problems.append(
                f"uname -m {uname_machine!r} != {self.lane['uname_machine']!r}"
            )
        if OS_PRETTY_SUBSTRING not in pretty:
            problems.append(f"os-release drifted: {pretty!r}")
        if problems:
            raise GateFail("; ".join(problems))
        self.toolchain = {
            "rustup": outputs["rustup"],
            "rustc": outputs["rustc"],
            "cargo": outputs["cargo"],
            "python": outputs["python"],
            "rustc_semver": release,
            "host_triple": host_triple,
            "container_uname_machine": uname_machine,
            "os_pretty_name": pretty,
        }
        return (
            f"{outputs['rustc']}; host {host_triple}; {outputs['python']}; "
            f"uname -m {uname_machine}; {pretty}"
        )

    def gate_release_build(self) -> str:
        rc, tail = self.exec_logged(
            "release_build_zero_warnings",
            [
                "cargo",
                "build",
                "-q",
                "--release",
                "--locked",
                "--offline",
                "-p",
                "sema-cli",
                "-p",
                "sema-lsp",
            ],
            cwd=self.work,
            ceiling=3600,
        )
        if rc != 0:
            raise GateFail(f"cargo build exited {rc}: {tail}", rc)
        warnings = len(
            re.findall(r"(?m)^warning", self.log_text("release_build_zero_warnings"))
        )
        if warnings:
            raise GateFail(
                f"{warnings} warning line(s) in the release build "
                "(0 required; RUSTFLAGS=-Dwarnings was active)"
            )
        for _, binary in APPLICATIONS:
            if not (self.work / "target/release" / binary).is_file():
                raise GateFail(f"release binary missing: {binary}")
        return "exit 0 with RUSTFLAGS=-Dwarnings; 0 warning lines; sema + sema-lsp built"

    def gate_elf(self, binary: str) -> str:
        path = self.work / "target/release" / binary
        digest, size = sha256_file(path, MAX_BINARY_BYTES)
        with path.open("rb") as handle:
            prefix = handle.read(64)
        elf = decode_elf_header(prefix, binary)
        expected = self.lane["elf_machine_value"]
        if elf["machine_value"] != expected:
            raise GateFail(
                f"{binary}: decoded e_machine {elf['machine_value']} "
                f"({elf['machine_name']}) != required {expected} "
                f"({self.lane['elf_machine_name']})"
            )
        self.binaries.append(
            {
                "name": binary,
                "sha256": digest,
                "size_bytes": size,
                "elf": elf,
                "asserted_machine": True,
            }
        )
        return (
            f"{binary}: ELF64 LE e_machine={elf['machine_value']} "
            f"{elf['machine_name']} asserted; sha256={digest}; {size} B"
        )

    def gate_smoke(self, gate_id: str, target_args: list[str]) -> str:
        argv = [
            "cargo",
            "test",
            "-q",
            "--locked",
            "--offline",
            "-p",
            "sema-runtime",
            *target_args,
        ]
        rc, tail = self.exec_logged(gate_id, argv, cwd=self.work, ceiling=2700)
        if rc != 0:
            raise GateFail(f"cargo test exited {rc}: {tail}", rc)
        passed = sum(
            int(count)
            for count in re.findall(
                r"test result: ok\. (\d+) passed", self.log_text(gate_id)
            )
        )
        if passed < 1:
            raise GateFail(
                "filter matched zero tests (exit 0 alone is not evidence)"
            )
        return f"{passed} test(s) passed"

    def gate_example(self, gate_id: str, argv: list[str], strict: bool) -> str:
        env = self.base_env()
        if strict:
            env["SEMA_STRICT"] = "1"
        rc, tail = self.exec_logged(
            gate_id, argv, cwd=self.work, ceiling=600, env=env
        )
        if rc != 0:
            raise GateFail(f"{' '.join(argv[1:])} exited {rc}: {tail}", rc)
        return tail.splitlines()[-1] if tail.splitlines() else "exit 0"

    def gate_package(self, package: str, binary: str) -> str:
        triple = self.lane["triple"]
        root = f"{package}-{triple}"
        name = f"{root}.tar.xz"
        archive_path = self.artifacts / name
        readme = self.work / "README.md"
        readme_sha, readme_size = sha256_file(readme, MAX_README_BYTES)
        binary_path = self.work / "target/release" / binary
        _, binary_size = sha256_file(binary_path, MAX_BINARY_BYTES)
        if archive_path.exists():
            archive_path.unlink()
        with tarfile.open(
            archive_path, "w:xz", format=tarfile.USTAR_FORMAT
        ) as bundle:
            directory = tarfile.TarInfo(root)
            directory.type = tarfile.DIRTYPE
            directory.mode = 0o755
            directory.mtime = 0
            bundle.addfile(directory)
            readme_info = tarfile.TarInfo(f"{root}/README.md")
            readme_info.size = readme_size
            readme_info.mode = 0o644
            readme_info.mtime = 0
            with readme.open("rb") as stream:
                bundle.addfile(readme_info, stream)
            binary_info = tarfile.TarInfo(f"{root}/{binary}")
            binary_info.size = binary_size
            binary_info.mode = 0o755
            binary_info.mtime = 0
            with binary_path.open("rb") as stream:
                bundle.addfile(binary_info, stream)
        digest, size, members = self.verify_archive(archive_path, root, binary)
        self.archives.append(
            {
                "name": name,
                "sha256": digest,
                "size_bytes": size,
                "members": members,
                "member_check": "PASS",
            }
        )
        return (
            f"{name}: member-bound check PASS "
            f"(members exactly {members}); sha256={digest}; {size} B; "
            f"README sha256={readme_sha}"
        )

    def verify_archive(
        self, path: Path, root: str, binary: str
    ) -> tuple[str, int, list[str]]:
        """Mirror of the macOS release archive rules from
        scripts/validate_non_rust_licenses.py:_validate_archive, with the ELF
        e_machine assertion bound to this diagnostic lane."""
        digest, size = sha256_file(path, MAX_ARCHIVE_BYTES)
        expected = {root, f"{root}/README.md", f"{root}/{binary}"}
        with tarfile.open(path, "r:xz") as bundle:
            members = bundle.getmembers()
            names = [member.name.rstrip("/") for member in members]
            if len(names) != len(set(names)) or set(names) != expected:
                raise GateFail(
                    f"{path.name}: member inventory drifted: {sorted(names)}"
                )
            for member, name in zip(members, names, strict=True):
                safe = PurePosixPath(name)
                if (
                    safe.is_absolute()
                    or ".." in safe.parts
                    or member.issym()
                    or member.islnk()
                ):
                    raise GateFail(f"{path.name}: unsafe member {name!r}")
                if name == root:
                    if not member.isdir():
                        raise GateFail(f"{path.name}: root is not a directory")
                    continue
                if not member.isfile():
                    raise GateFail(
                        f"{path.name}: payload {name!r} is not a regular file"
                    )
                ceiling = (
                    MAX_README_BYTES
                    if name.endswith("/README.md")
                    else MAX_BINARY_BYTES
                )
                if not 0 < member.size <= ceiling:
                    raise GateFail(
                        f"{path.name}: member {name!r} size {member.size} "
                        f"outside (0, {ceiling}]"
                    )
                extracted = bundle.extractfile(member)
                if extracted is None:
                    raise GateFail(f"{path.name}: member {name!r} unreadable")
                prefix = extracted.read(4096)
                consumed = len(prefix)
                while chunk := extracted.read(1024 * 1024):
                    consumed += len(chunk)
                if consumed != member.size:
                    raise GateFail(
                        f"{path.name}: member {name!r} truncated mid-stream"
                    )
                if name.endswith("/README.md"):
                    try:
                        text = prefix.decode("utf-8")
                    except UnicodeDecodeError as error:
                        raise GateFail(
                            f"{path.name}: README is not UTF-8"
                        ) from error
                    if "\0" in text or not text.strip():
                        raise GateFail(
                            f"{path.name}: README empty or contains NUL"
                        )
                else:
                    elf = decode_elf_header(prefix, f"{path.name}:{name}")
                    if elf["machine_value"] != self.lane["elf_machine_value"]:
                        raise GateFail(
                            f"{path.name}: archived binary e_machine "
                            f"{elf['machine_value']} != lane requirement "
                            f"{self.lane['elf_machine_value']}"
                        )
        ordered = [root, f"{root}/README.md", f"{root}/{binary}"]
        return digest, size, ordered

    def gate_checksum_ledger(self) -> str:
        names = sorted(archive["name"] for archive in self.archives)
        recomputed = {}
        for name in names:
            digest, _ = sha256_file(self.artifacts / name, MAX_ARCHIVE_BYTES)
            recomputed[name] = digest
        memory = {a["name"]: a["sha256"] for a in self.archives}
        if recomputed != memory:
            raise GateFail(
                "archive digests changed between packaging and ledger emission"
            )
        for name in names:
            (self.artifacts / f"{name}.sha256").write_text(
                f"{recomputed[name]}  {name}\n", encoding="utf-8"
            )
        ledger_path = self.artifacts / "sha256.sum"
        ledger_path.write_text(
            "".join(f"{recomputed[name]}  {name}\n" for name in names),
            encoding="utf-8",
        )
        for file_name, expected_entries in [
            *[
                (f"{name}.sha256", {name: recomputed[name]})
                for name in names
            ],
            ("sha256.sum", recomputed),
        ]:
            lines = (
                (self.artifacts / file_name)
                .read_text(encoding="utf-8")
                .splitlines()
            )
            parsed = {}
            for line in lines:
                match = CHECKSUM_LINE.fullmatch(line)
                if match is None or match.group(2) in parsed:
                    raise GateFail(
                        f"{file_name}: malformed or duplicated ledger line"
                    )
                parsed[match.group(2)] = match.group(1)
            if parsed != expected_entries:
                raise GateFail(f"{file_name}: ledger does not bind exactly")
        ledger_sha, _ = sha256_file(ledger_path, MAX_README_BYTES)
        self.checksum_ledger = {
            "file": "sha256.sum",
            "sha256": ledger_sha,
            "entries": recomputed,
        }
        return (
            f"sha256.sum + per-archive ledgers bind {len(names)} archive(s) "
            f"exactly; ledger sha256={ledger_sha}"
        )

    # -- installer lifecycle -------------------------------------------------

    def installer_prefix(self) -> Path:
        return self.work / "install-prefix"

    def _assert_runs(self, gate_id: str, binary: Path) -> None:
        rc, tail = self.exec_logged(
            gate_id, [str(binary), "--version"], cwd=self.work, ceiling=120
        )
        if rc != 0:
            raise GateFail(f"{binary} --version exited {rc}: {tail}", rc)

    def _assert_no_residue(self, prefix: Path) -> None:
        residue = [
            entry.name
            for entry in prefix.iterdir()
            if entry.name.startswith((".sema-install.", ".sema-rollback."))
        ]
        if residue:
            raise GateFail(f"installer residue left behind: {residue}")

    def gate_installer_install(self) -> str:
        prefix = self.installer_prefix()
        rc, tail = self.exec_logged(
            "installer_install",
            [
                "bash",
                "scripts/install.sh",
                "--offline",
                "--prefix",
                str(prefix),
            ],
            cwd=self.work,
            ceiling=900,
        )
        if rc != 0:
            raise GateFail(f"install.sh exited {rc}: {tail}", rc)
        dest = prefix / "sema"
        if not dest.is_file() or not os.access(dest, os.X_OK):
            raise GateFail("installed sema binary missing or not executable")
        if (prefix / "sema.previous").exists():
            raise GateFail("fresh install must not create sema.previous")
        self._assert_runs("installer_install", dest)
        self._assert_no_residue(prefix)
        digest, size = sha256_file(dest, MAX_BINARY_BYTES)
        return f"fresh install OK; sema sha256={digest}; {size} B; no residue"

    def gate_installer_replace(self) -> str:
        prefix = self.installer_prefix()
        rc, tail = self.exec_logged(
            "installer_replace",
            [
                "bash",
                "scripts/install.sh",
                "--offline",
                "--prefix",
                str(prefix),
            ],
            cwd=self.work,
            ceiling=900,
        )
        if rc != 0:
            raise GateFail(f"install.sh exited {rc}: {tail}", rc)
        dest, previous = prefix / "sema", prefix / "sema.previous"
        if not dest.is_file() or not previous.is_file():
            raise GateFail(
                "replace must keep the new binary and preserve sema.previous"
            )
        self._assert_runs("installer_replace", dest)
        self._assert_runs("installer_replace", previous)
        self._assert_no_residue(prefix)
        return "replace OK; sema + sema.previous both present and runnable"

    def gate_installer_rollback(self) -> str:
        prefix = self.installer_prefix()
        rc, tail = self.exec_logged(
            "installer_rollback",
            ["bash", "scripts/install.sh", "--rollback", "--prefix", str(prefix)],
            cwd=self.work,
            ceiling=300,
        )
        if rc != 0:
            raise GateFail(f"install.sh --rollback exited {rc}: {tail}", rc)
        dest, previous = prefix / "sema", prefix / "sema.previous"
        if not dest.is_file() or not previous.is_file():
            raise GateFail(
                "rollback must restore sema and swap the replaced binary "
                "into sema.previous"
            )
        self._assert_runs("installer_rollback", dest)
        self._assert_no_residue(prefix)
        return "rollback OK; previous binary restored, swap retained, no residue"

    def gate_installer_acceptance(self) -> str:
        env = self.base_env()
        env["SEMA_INSTALL_TEST_BINARY"] = "target/release/sema"
        tmp = self.work / "tmp"
        tmp.mkdir(exist_ok=True)
        env["TMPDIR"] = str(tmp)
        rc, tail = self.exec_logged(
            "installer_acceptance_suite",
            ["bash", "scripts/test_install.sh"],
            cwd=self.work,
            ceiling=600,
            env=env,
        )
        if rc != 0:
            raise GateFail(f"test_install.sh exited {rc}: {tail}", rc)
        if "rollback/cleanup/argument gates passed" not in self.log_text(
            "installer_acceptance_suite"
        ):
            raise GateFail("acceptance suite did not report its pass line")
        return "transactional installer acceptance suite passed"

    # -- orchestration ---------------------------------------------------------

    def run_all(self) -> int:
        sema = str(self.work / "target/release/sema")
        self.gate(
            "workspace_copy",
            "Copy the read-only source snapshot to a writable container workspace",
            f"cp -a {self.src}/. {self.work}",
            (),
            self.gate_workspace_copy,
        )
        self.gate(
            "toolchain_identity",
            "Assert pinned rustc 1.92.0, CPython 3.12, Ubuntu 22.04, and the lane CPU by decoded values",
            "rustup --version; rustc -vV; cargo --version; python3.12 --version; uname -m",
            ("workspace_copy",),
            self.gate_toolchain_identity,
        )
        self.gate(
            "release_build_zero_warnings",
            "Locked offline release build of sema-cli + sema-lsp with zero warnings",
            "cargo build -q --release --locked --offline -p sema-cli -p sema-lsp",
            ("toolchain_identity",),
            self.gate_release_build,
        )
        for package, binary in APPLICATIONS:
            self.gate(
                f"elf_machine_{binary.replace('-', '_')}",
                f"Decode the {binary} ELF header and assert the lane e_machine",
                f"decode ELF e_machine of target/release/{binary}",
                ("release_build_zero_warnings",),
                lambda binary=binary: self.gate_elf(binary),
            )
        for gate_id, target in (
            ("smoke_lib_observation", ["--lib", "observation"]),
            ("smoke_lib_journal", ["--lib", "journal"]),
            ("smoke_test_agent_circuit", ["--test", "agent_circuit"]),
        ):
            self.gate(
                gate_id,
                f"Focused sema-runtime smoke tests ({' '.join(target)})",
                "cargo test -q --locked --offline -p sema-runtime "
                + " ".join(target),
                ("toolchain_identity",),
                lambda gate_id=gate_id, target=target: self.gate_smoke(
                    gate_id, target
                ),
            )
        for directory, slug in EXAMPLES:
            example = f"examples/{directory}"
            self.gate(
                f"example_check_{slug}",
                f"sema check on {example}",
                f"sema check {example}",
                ("elf_machine_sema",),
                lambda example=example, slug=slug: self.gate_example(
                    f"example_check_{slug}", [sema, "check", example], False
                ),
            )
            self.gate(
                f"example_strict_run_{slug}",
                f"SEMA_STRICT=1 sema run on {example}",
                f"SEMA_STRICT=1 sema run {example}",
                (f"example_check_{slug}",),
                lambda example=example, slug=slug: self.gate_example(
                    f"example_strict_run_{slug}", [sema, "run", example], True
                ),
            )
            self.gate(
                f"example_assure_silver_{slug}",
                f"sema assure --grade silver on {example}",
                f"sema assure {example} --grade silver",
                (f"example_check_{slug}",),
                lambda example=example, slug=slug: self.gate_example(
                    f"example_assure_silver_{slug}",
                    [sema, "assure", example, "--grade", "silver"],
                    False,
                ),
            )
        for package, binary in APPLICATIONS:
            self.gate(
                f"package_archive_{package.replace('-', '_')}",
                f"Build {package}-{self.lane['triple']}.tar.xz and enforce the "
                "member-bound archive rules",
                f"tar.xz packaging + member-bound verification for {package}",
                (f"elf_machine_{binary.replace('-', '_')}",),
                lambda package=package, binary=binary: self.gate_package(
                    package, binary
                ),
            )
        self.gate(
            "checksum_ledger",
            "Emit per-archive .sha256 files and the unified sha256.sum ledger, "
            "then re-verify exact binding",
            "emit + reparse sha256 ledgers over the diagnostic archives",
            ("package_archive_sema_cli", "package_archive_sema_lsp"),
            self.gate_checksum_ledger,
        )
        self.gate(
            "installer_install",
            "Fresh install through scripts/install.sh into an empty prefix",
            "bash scripts/install.sh --offline --prefix /work/install-prefix",
            ("elf_machine_sema",),
            self.gate_installer_install,
        )
        self.gate(
            "installer_replace",
            "Replace the installed binary and preserve sema.previous",
            "bash scripts/install.sh --offline --prefix /work/install-prefix",
            ("installer_install",),
            self.gate_installer_replace,
        )
        self.gate(
            "installer_rollback",
            "Roll back to the preserved binary through the installer",
            "bash scripts/install.sh --rollback --prefix /work/install-prefix",
            ("installer_replace",),
            self.gate_installer_rollback,
        )
        self.gate(
            "installer_acceptance_suite",
            "Transactional installer acceptance suite (scripts/test_install.sh)",
            "SEMA_INSTALL_TEST_BINARY=target/release/sema bash scripts/test_install.sh",
            ("release_build_zero_warnings",),
            self.gate_installer_acceptance,
        )
        self.write_fragment(final=True)
        self.print_table()
        failed = any(g["status"] == "FAIL" for g in self.gates)
        if failed:
            return 1
        if self.deadline_hit or self.stop_cause is not None:
            return 3
        return 0

    def print_table(self) -> None:
        print(f"\n== {self.lane_name} gate results ==")
        for gate in self.gates:
            exit_code = gate["exit_code"]
            print(
                f"{gate['id']:<34} {gate['status']:<4} "
                f"exit={'-' if exit_code is None else exit_code:<4} "
                f"{gate['duration_seconds']:>8.1f}s  "
                f"{gate['detail'][:80]}"
            )


def run_fetch(src: Path, out: Path) -> int:
    """Networked prefetch step: populate the shared cargo registry cache from
    the locked manifest. Recorded as a first-class gate so the offline gates
    container never hides how its dependencies arrived."""
    out.mkdir(parents=True, exist_ok=True)
    (out / "logs").mkdir(exist_ok=True)
    env = dict(os.environ)
    env["CARGO_HOME"] = os.environ.get("CARGO_HOME", "/cargo-home")
    env["CARGO_TARGET_DIR"] = "/tmp/sema-fetch-target"
    env["CARGO_TERM_COLOR"] = "never"
    argv = [
        "cargo",
        "fetch",
        "--locked",
        "--manifest-path",
        str(src / "Cargo.toml"),
    ]
    record = {
        "id": "cargo_fetch_locked",
        "description": (
            "Networked cargo fetch --locked into the shared registry cache "
            "(the only network use after image build; gate containers run "
            "with --network none)"
        ),
        "command": " ".join(argv),
        "status": "FAIL",
        "exit_code": None,
        "duration_seconds": 0.0,
        "detail": "",
    }
    start = time.monotonic()
    log_path = out / "logs" / "cargo_fetch_locked.log"
    with log_path.open("ab") as log:
        log.write(f"$ {' '.join(argv)}\n".encode())
        proc = subprocess.run(
            argv, env=env, stdout=log, stderr=subprocess.STDOUT, cwd="/"
        )
    record["duration_seconds"] = round(time.monotonic() - start, 3)
    record["exit_code"] = proc.returncode
    tail = log_path.read_bytes()[-DETAIL_LIMIT:].decode(
        "utf-8", errors="replace"
    )
    if proc.returncode == 0:
        record["status"] = "PASS"
        record["detail"] = "locked dependency graph fetched into /cargo-home"
    else:
        record["detail"] = f"cargo fetch exited {proc.returncode}: {tail}"
    (out / "fetch-gate.json").write_text(
        json.dumps({"fetch_gate": record}, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    print(f"cargo_fetch_locked: {record['status']} ({record['detail'][:120]})")
    return 0 if record["status"] == "PASS" else 1


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fetch-only", action="store_true")
    args = parser.parse_args()
    lane_name = os.environ.get("SEMA_DIAG_LANE", "native-arm64")
    if lane_name not in LANES:
        print(f"unknown lane {lane_name!r}", file=sys.stderr)
        return 2
    src = Path(os.environ.get("SEMA_DIAG_SRC", "/src"))
    work = Path(os.environ.get("SEMA_DIAG_WORK", "/work"))
    out = Path(os.environ.get("SEMA_DIAG_OUT", "/out"))
    if not (src / "Cargo.lock").is_file():
        print(f"source snapshot missing at {src}", file=sys.stderr)
        return 2
    if args.fetch_only:
        return run_fetch(src, out)
    time_bound = int(os.environ.get("SEMA_DIAG_TIME_BOUND", "5400"))
    out.mkdir(parents=True, exist_ok=True)
    # A reused /out mount must never mix attempts: stale fragments, per-gate
    # logs, artifacts, and the incremental journal are removed up front so
    # every file in /out is from THIS run.
    for stale in (
        out / "gates.jsonl",
        out / "container-report.json",
        out / "container-report.json.tmp",
        *(sorted((out / "logs").glob("*.log")) if (out / "logs").is_dir() else []),
        *(sorted((out / "artifacts").glob("*")) if (out / "artifacts").is_dir() else []),
    ):
        if stale.is_file():
            stale.unlink()
    runner = Runner(lane_name, src, work, out, time_bound)

    def on_term(signum, _frame):
        runner.stop_cause = f"signal {signal.Signals(signum).name} received"

    signal.signal(signal.SIGTERM, on_term)
    signal.signal(signal.SIGINT, on_term)
    return runner.run_all()


if __name__ == "__main__":
    sys.exit(main())
