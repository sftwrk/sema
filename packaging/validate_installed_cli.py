#!/usr/bin/env python3
"""Verify that one packaged Sema CLI is self-contained after isolated install."""

from __future__ import annotations

import argparse
import ctypes
import hashlib
import os
import re
import signal
import shutil
import stat
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path
from threading import Event, Lock, Thread
from typing import NoReturn
from ctypes import wintypes


MAX_BINARY_BYTES = 512 * 1024 * 1024
MAX_OUTPUT_BYTES = 1024 * 1024
MAX_SMOKE_JOURNAL_BYTES = 8 * 1024 * 1024
TIMEOUT_SECONDS = 30
# Match one complete lowercase SHA-256 digest and nothing else.
SHA256 = re.compile(r"[0-9a-f]{64}\Z")
SOURCE = """from std.collections import dedup_ints, join_ints

def main() -> None !{observe.record}:
    print(join_ints(dedup_ints([3, 1, 3]), ","))
"""
WINDOWS_GATE_WRAPPER = """import os, subprocess, sys, time
gate = sys.argv[1]
deadline = time.monotonic() + 10
while not os.path.exists(gate):
    if time.monotonic() >= deadline:
        raise SystemExit(125)
    time.sleep(0.001)
os.unlink(gate)
raise SystemExit(subprocess.call(sys.argv[2:]))
"""


class WindowsJobBasicLimits(ctypes.Structure):
    _fields_ = [
        ("per_process_time", ctypes.c_int64),
        ("per_job_time", ctypes.c_int64),
        ("flags", ctypes.c_uint32),
        ("working_set_min", ctypes.c_size_t),
        ("working_set_max", ctypes.c_size_t),
        ("active_processes", ctypes.c_uint32),
        ("affinity", ctypes.c_size_t),
        ("priority", ctypes.c_uint32),
        ("scheduling", ctypes.c_uint32),
    ]


class WindowsJobIoCounters(ctypes.Structure):
    _fields_ = [
        ("read_operations", ctypes.c_uint64),
        ("write_operations", ctypes.c_uint64),
        ("other_operations", ctypes.c_uint64),
        ("read_bytes", ctypes.c_uint64),
        ("write_bytes", ctypes.c_uint64),
        ("other_bytes", ctypes.c_uint64),
    ]


class WindowsJobLimits(ctypes.Structure):
    _fields_ = [
        ("basic", WindowsJobBasicLimits),
        ("io", WindowsJobIoCounters),
        ("process_memory", ctypes.c_size_t),
        ("job_memory", ctypes.c_size_t),
        ("peak_process_memory", ctypes.c_size_t),
        ("peak_job_memory", ctypes.c_size_t),
    ]


class WindowsJob:
    def __init__(self, process: subprocess.Popen[bytes]) -> None:
        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel32.CreateJobObjectW.argtypes = [ctypes.c_void_p, wintypes.LPCWSTR]
        kernel32.CreateJobObjectW.restype = wintypes.HANDLE
        kernel32.SetInformationJobObject.argtypes = [
            wintypes.HANDLE,
            ctypes.c_int,
            ctypes.c_void_p,
            ctypes.c_uint32,
        ]
        kernel32.SetInformationJobObject.restype = wintypes.BOOL
        kernel32.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
        kernel32.AssignProcessToJobObject.restype = wintypes.BOOL
        kernel32.TerminateJobObject.argtypes = [wintypes.HANDLE, ctypes.c_uint32]
        kernel32.TerminateJobObject.restype = wintypes.BOOL
        kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
        kernel32.CloseHandle.restype = wintypes.BOOL
        handle = kernel32.CreateJobObjectW(None, None)
        if not handle:
            self._abort(process, f"cannot create Windows Job Object: {ctypes.get_last_error()}")
        limits = WindowsJobLimits()
        limits.basic.flags = 0x2000
        if not kernel32.SetInformationJobObject(
            handle, 9, ctypes.byref(limits), ctypes.sizeof(limits)
        ):
            error = ctypes.get_last_error()
            kernel32.CloseHandle(handle)
            self._abort(process, f"cannot configure Windows Job Object: {error}")
        if not kernel32.AssignProcessToJobObject(handle, int(process._handle)):
            error = ctypes.get_last_error()
            kernel32.CloseHandle(handle)
            self._abort(process, f"cannot assign packaged CLI to Windows Job Object: {error}")
        self._kernel32 = kernel32
        self._handle = handle
        self._lock = Lock()

    @staticmethod
    def _abort(process: subprocess.Popen[bytes], message: str) -> NoReturn:
        process.kill()
        process.wait()
        for stream in (process.stdout, process.stderr):
            if stream is not None:
                stream.close()
        fail(message)

    def terminate(self) -> None:
        with self._lock:
            if self._handle is None:
                return
            handle, self._handle = self._handle, None
        self._kernel32.TerminateJobObject(handle, 1)
        self._kernel32.CloseHandle(handle)


def fail(message: str) -> NoReturn:
    raise SystemExit(f"packaged CLI smoke: {message}")


def digest(path: Path) -> str:
    info = path.lstat()
    if stat.S_ISLNK(info.st_mode) or not stat.S_ISREG(info.st_mode):
        fail(f"binary must be a regular non-symlink file: {path}")
    if not 0 < info.st_size <= MAX_BINARY_BYTES:
        fail(f"binary size must be in 1..={MAX_BINARY_BYTES} bytes")
    value = hashlib.sha256()
    with path.open("rb") as handle:
        opened = os.fstat(handle.fileno())
        if (opened.st_dev, opened.st_ino, opened.st_size) != (
            info.st_dev,
            info.st_ino,
            info.st_size,
        ):
            fail("binary changed while being opened")
        while chunk := handle.read(1024 * 1024):
            value.update(chunk)
    return value.hexdigest()


def environment(root: Path, binary_dir: Path) -> dict[str, str]:
    home = root / "home"
    temporary = root / "tmp"
    for directory in (home, temporary):
        directory.mkdir()
    env = {
        "HOME": str(home),
        "USERPROFILE": str(home),
        "XDG_CACHE_HOME": str(home / "cache"),
        "XDG_CONFIG_HOME": str(home / "config"),
        "XDG_DATA_HOME": str(home / "data"),
        "PATH": str(binary_dir),
        "TEMP": str(temporary),
        "TMP": str(temporary),
        "TMPDIR": str(temporary),
    }
    for key in ("COMSPEC", "PATHEXT", "SYSTEMDRIVE", "SYSTEMROOT", "WINDIR"):
        if value := os.environ.get(key):
            env[key] = value
    return env


def terminate_process_tree(
    process: subprocess.Popen[bytes], windows_job: WindowsJob | None
) -> None:
    if os.name == "nt":
        assert windows_job is not None
        windows_job.terminate()
    else:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except OSError:
            pass
    if process.poll() is None:
        try:
            process.kill()
        except OSError:
            pass


def gated_windows_command(command: list[str], cwd: Path) -> tuple[list[str], Path | None]:
    if os.name != "nt":
        return command, None
    descriptor, name = tempfile.mkstemp(prefix=".sema-cli-gate-", dir=cwd)
    os.close(descriptor)
    gate = Path(name)
    gate.unlink()
    return [sys.executable, "-c", WINDOWS_GATE_WRAPPER, str(gate), *command], gate


def run(command: list[str], cwd: Path, env: dict[str, str], label: str) -> tuple[str, str]:
    isolation = (
        {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP}
        if os.name == "nt"
        else {"start_new_session": True}
    )
    effective_command, gate = gated_windows_command(command, cwd)
    try:
        process = subprocess.Popen(
            effective_command,
            cwd=cwd,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            **isolation,
        )
    except OSError as error:
        fail(f"{label} could not execute: {error}")
    windows_job = WindowsJob(process) if os.name == "nt" else None
    if gate is not None:
        try:
            descriptor = os.open(gate, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
            os.close(descriptor)
        except OSError as error:
            terminate_process_tree(process, windows_job)
            process.wait()
            fail(f"{label} could not signal the Windows process gate: {error}")
    streams = (process.stdout, process.stderr)
    assert all(stream is not None for stream in streams)
    chunks = (bytearray(), bytearray())
    overflow = Event()
    lock = Lock()

    def drain(index: int) -> None:
        stream = streams[index]
        assert stream is not None
        while block := stream.read(64 * 1024):
            with lock:
                remaining = MAX_OUTPUT_BYTES - len(chunks[0]) - len(chunks[1])
                chunks[index].extend(block[:remaining])
                if len(block) > remaining:
                    overflow.set()
            if overflow.is_set():
                terminate_process_tree(process, windows_job)
                return

    readers = [Thread(target=drain, args=(index,), daemon=True) for index in range(2)]
    for reader in readers:
        reader.start()
    timed_out = False
    try:
        returncode = process.wait(timeout=TIMEOUT_SECONDS)
    except subprocess.TimeoutExpired:
        timed_out = True
        terminate_process_tree(process, windows_job)
        try:
            returncode = process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            returncode = process.returncode
    terminate_process_tree(process, windows_job)
    if gate is not None:
        gate.unlink(missing_ok=True)
    for reader in readers:
        reader.join(timeout=6)
    if any(reader.is_alive() for reader in readers):
        terminate_process_tree(process, windows_job)
        for stream in streams:
            assert stream is not None
            stream.close()
        for reader in readers:
            reader.join(timeout=1)
        fail(f"{label} left inherited output streams open")
    for stream in streams:
        assert stream is not None
        stream.close()
    if timed_out:
        fail(f"{label} exceeded {TIMEOUT_SECONDS} seconds")
    if overflow.is_set():
        fail(f"{label} output exceeded {MAX_OUTPUT_BYTES} bytes")
    stdout, stderr = bytes(chunks[0]), bytes(chunks[1])
    if returncode != 0:
        output = stdout + stderr
        fail(f"{label} exited {returncode}: {output.decode(errors='replace')[-2000:]}")
    try:
        return stdout.decode("utf-8"), stderr.decode("utf-8")
    except UnicodeDecodeError as error:
        fail(f"{label} output is not UTF-8: {error}")


def workspace_version(root: Path) -> str:
    try:
        value = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    except (OSError, tomllib.TOMLDecodeError, KeyError, TypeError) as error:
        fail(f"cannot read workspace version: {error}")
    if not isinstance(value, str) or not value:
        fail("workspace version must be a nonempty string")
    return value


def validate(root: Path, binary: Path, expected_sha256: str) -> None:
    if not SHA256.fullmatch(expected_sha256):
        fail("expected SHA-256 must be 64 lowercase hexadecimal digits")
    root, binary = root.resolve(), binary.absolute()
    if digest(binary) != expected_sha256:
        fail("packaged binary SHA-256 does not match archive metadata")
    with tempfile.TemporaryDirectory(prefix="sema-install-smoke-") as temporary:
        isolated = Path(temporary)
        binary_dir = isolated / "prefix" / "bin"
        binary_dir.mkdir(parents=True)
        installed = binary_dir / binary.name
        shutil.copyfile(binary, installed)
        installed.chmod(0o755)
        if digest(installed) != expected_sha256:
            fail("installed binary differs from the packaged binary")
        project = isolated / "project"
        (project / "src").mkdir(parents=True)
        (project / "src" / "main.sema").write_text(SOURCE, encoding="utf-8")
        env = environment(isolated, binary_dir)
        version = run([str(installed), "--version"], project, env, "version")
        if version != (f"sema {workspace_version(root)}\n", ""):
            fail(f"unexpected version output: {version!r}")
        checked = run([str(installed), "check", str(project)], project, env, "check")
        if checked != ("", "[sema] check: no problems found\n"):
            fail(f"check was not warning-free: {checked!r}")
        env["SEMA_STRICT"] = "1"
        output = run([str(installed), "run", str(project)], project, env, "strict run")
        prefix = "\n[sema] project completed; journal at "
        if output[0] != "3,1\n" or not output[1].startswith(prefix) or not output[1].endswith("\n"):
            fail(f"strict run returned unexpected output: {output!r}")
        journal_text = output[1].removeprefix(prefix).removesuffix("\n")
        if "\n" in journal_text:
            fail(f"strict run returned unexpected completion output: {output[1]!r}")
        journal = Path(journal_text)
        journal_root = (project / ".sema" / "runs").resolve()
        try:
            info = journal.lstat()
        except OSError as error:
            fail(f"strict run journal is unavailable: {error}")
        if (
            not journal.is_absolute()
            or stat.S_ISLNK(info.st_mode)
            or not stat.S_ISREG(info.st_mode)
            or not 0 < info.st_size <= MAX_SMOKE_JOURNAL_BYTES
            or not journal.resolve().is_relative_to(journal_root)
        ):
            fail("strict run did not publish a bounded project-local journal")
        replay = run(
            [str(installed), "debug", "replay", str(project), "--against", str(journal.parent)],
            project,
            env,
            "journal replay",
        )
        if replay[0] != "3,1\n" or not replay[1].endswith(
            "[sema] replay digests MATCH\n"
        ):
            fail(f"journal replay returned unexpected output: {replay!r}")
        if set(binary_dir.iterdir()) != {installed}:
            fail("runtime materialized undeclared resources beside the installed binary")
    print("packaged CLI smoke: checksum/install/version/check/strict-run/replay/stdlib passed")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--expected-sha256", required=True)
    args = parser.parse_args()
    validate(args.root, args.binary, args.expected_sha256)


if __name__ == "__main__":
    main()
