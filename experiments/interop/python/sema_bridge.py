"""Seamless Python -> Sema bridge (INTEROP.md, v0 transport = serve mode).

A Python program uses a Sema module as if it were a Python library:

    from sema_bridge import SemaModule
    rag = SemaModule("examples/graphrag")     # spawns the Sema runtime once
    print(rag.query("approximate nearest neighbor graph"))
    print(rag.search("cosine"))

Under the hood this launches the Sema project in `serve` mode as a subprocess
(so its index/model is loaded exactly once and reused across calls — no
reload-per-call), talks to it over the local HTTP endpoint Sema exposes, and
tears the process down automatically on interpreter exit (atexit) or when used
as a context manager. The Python caller never has to know Sema exists beyond
this one import — that is the point.

This is the working v0 (a subprocess + local socket, like any polyglot
microservice). The native, zero-copy path (a CPython extension via PyO3 that
embeds the Sema runtime in-process) is designed in INTEROP.md and is the next
step; the *call site* here (`rag.query(...)`) is intended to be identical either
way, so switching transports won't change user code.
"""

from __future__ import annotations

import atexit
import json
import os
import socket
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

# Repo root = three levels up from this file (experiments/interop/python).
_REPO = Path(__file__).resolve().parents[3]
_SEMA_BIN = _REPO / "target" / "release" / "sema"


def _free_port() -> int:
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


class SemaModule:
    """A handle to a Sema project, using the fastest available transport.

    Prefers the **in-process** native extension (`import sema_lang_native`, INTEROP.md §4.1) —
    no subprocess, no socket. Falls back transparently to the **serve-mode**
    subprocess bridge if the native extension isn't installed. Either way the
    surface (`.query`, `.search`) is identical, so callers never change.
    """

    def __init__(self, project: str, *, sema_bin: Path | None = None, ready_timeout: float = 30.0, prefer: str = "native"):
        self.project = str((_REPO / project) if not os.path.isabs(project) else project)
        self._native = None
        self._proc = None
        if prefer == "native":
            try:
                import sema_lang_native as _sema_native  # the PyO3 extension
                self._native = _sema_native.SemaProject(self.project)
                self.transport = "in-process"
                return
            except Exception:
                self._native = None  # fall back to serve mode
        self._start_serve(sema_bin, ready_timeout)
        self.transport = "serve"

    def _start_serve(self, sema_bin, ready_timeout):
        self.bin = str(sema_bin or _SEMA_BIN)
        if not os.path.exists(self.bin):
            raise RuntimeError(
                f"sema binary not found at {self.bin}. Build it first:\n"
                f"  cargo build --release -p sema-cli"
            )
        self.port = _free_port()
        env = dict(os.environ, SEMA_SERVE="1", SEMA_PORT=str(self.port))
        # Sema writes its serve log to stderr; keep it out of the caller's way.
        self._proc = subprocess.Popen(
            [self.bin, "run", self.project],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        atexit.register(self.close)
        self._await_ready(ready_timeout)

    def _base(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def _await_ready(self, timeout: float) -> None:
        deadline = time.time() + timeout
        while time.time() < deadline:
            if self._proc.poll() is not None:
                raise RuntimeError("Sema serve process exited before becoming ready")
            try:
                urllib.request.urlopen(self._base() + "/query?q=ping", timeout=0.5).read()
                return
            except Exception:
                time.sleep(0.05)
        raise TimeoutError(f"Sema module {self.project} did not become ready in {timeout}s")

    def _get(self, path: str, q: str) -> dict:
        url = f"{self._base()}{path}?q={urllib.parse.quote(q)}"
        with urllib.request.urlopen(url, timeout=10) as r:
            return json.loads(r.read().decode())

    # --- the Sema module's exported surface, as plain Python methods ---
    def query(self, question: str) -> dict:
        if self._native is not None:
            return json.loads(self._native.call("api_query", question))
        return self._get("/query", question)

    def search(self, term: str) -> dict:
        if self._native is not None:
            return json.loads(self._native.call("api_search", term))
        return self._get("/search", term)

    def close(self) -> None:
        p = getattr(self, "_proc", None)
        if p is not None and p.poll() is None:
            p.terminate()
            try:
                p.wait(timeout=5)
            except subprocess.TimeoutExpired:
                p.kill()
        self._proc = None

    def __enter__(self) -> "SemaModule":
        return self

    def __exit__(self, *exc) -> None:
        self.close()


import urllib.parse  # noqa: E402  (kept next to its use for clarity)
