#!/usr/bin/env python3
import json
import os
import signal
import subprocess
import tempfile
import threading
import time
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

MAX_BODY_BYTES = 65_536
MAX_SOURCE_BYTES = 32_768
MAX_OUTPUT_CHARS = 65_536
# UTF-8 needs at most 4 bytes per character; reading stops here per stream.
MAX_CAPTURED_BYTES = 4 * MAX_OUTPUT_CHARS
RUN_TIMEOUT_SECONDS = 3
RUN_SLOTS = threading.BoundedSemaphore(4)
SEMA_BIN = os.environ.get("SEMA_BIN", "/usr/local/bin/sema")
POLICY_PATH = os.environ.get("SEMA_RUNNER_POLICY", "/etc/sema/playground-policy.json")


def bounded(text: str) -> str:
    return text if len(text) <= MAX_OUTPUT_CHARS else f"{text[:MAX_OUTPUT_CHARS]}\n… output truncated"


def kill_group(process: subprocess.Popen[bytes]) -> None:
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass


def capture(process: subprocess.Popen[bytes], stream, sink: bytearray, overflow: threading.Event) -> None:
    # Untrusted programs choose how much they print: never buffer past the cap.
    # Overflow ends the whole run instead of draining an unbounded pipe.
    while chunk := stream.read1(65_536):
        room = MAX_CAPTURED_BYTES - len(sink)
        sink += chunk[:room]
        if len(chunk) > room:
            overflow.set()
            kill_group(process)
            return


def invoke(args: list[str], root: Path) -> subprocess.CompletedProcess[str]:
    env = {
        "HOME": "/tmp",
        "LANG": "C.UTF-8",
        "NO_COLOR": "1",
        "PATH": "/usr/local/bin:/usr/bin:/bin",
        "SEMA_POLICY_SNAPSHOT": POLICY_PATH,
        "SEMA_POSTURE": "sema-playground",
        "SEMA_STRICT": "1",
        "TMPDIR": "/tmp",
    }
    process = subprocess.Popen(
        [SEMA_BIN, *args],
        cwd=root,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        start_new_session=True,
    )
    overflow = threading.Event()
    captured = (bytearray(), bytearray())
    readers = [
        threading.Thread(target=capture, args=(process, stream, sink, overflow), daemon=True)
        for stream, sink in zip((process.stdout, process.stderr), captured)
    ]
    for reader in readers:
        reader.start()
    try:
        process.wait(timeout=RUN_TIMEOUT_SECONDS)
    except subprocess.TimeoutExpired:
        kill_group(process)
        process.wait()
        raise
    finally:
        # Descendants in the run's group can keep the pipes open after the
        # main process exits; end them so the readers reach EOF promptly.
        kill_group(process)
        for reader in readers:
            reader.join(timeout=1)
        process.stdout.close()
        process.stderr.close()
    stdout, stderr = (sink.decode("utf-8", errors="replace") for sink in captured)
    if overflow.is_set():
        stderr = f"{stderr}\n… output exceeded {MAX_CAPTURED_BYTES} bytes; run stopped"
    return subprocess.CompletedProcess(process.args, process.returncode, stdout, stderr)


def execute(source: str) -> tuple[HTTPStatus, dict[str, object]]:
    started = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="sema-playground-") as tmp:
        root = Path(tmp)
        (root / "src").mkdir()
        (root / "src/main.sema").write_text(source, encoding="utf-8")
        # The sealed sandbox has no model backend. Opt into Sema's hermetic
        # deterministic engine EXPLICITLY (the runtime never falls back to it
        # silently), so model-backed examples run reproducibly offline.
        (root / "sema.toml").write_text(
            '[project]\nname = "playground"\nversion = "0.0.0"\n\n[engine]\ndeterministic = true\n',
            encoding="utf-8",
        )
        try:
            checked = invoke(["check", str(root)], root)
            if checked.returncode or checked.stdout.strip() or checked.stderr.strip() != "[sema] check: no problems found":
                output = checked.stderr or checked.stdout or "Sema check failed."
                return HTTPStatus.UNPROCESSABLE_ENTITY, {"status": "error", "output": bounded(output.replace(str(root), "playground"))}
            ran = invoke(["run", str(root)], root)
        except subprocess.TimeoutExpired:
            return HTTPStatus.REQUEST_TIMEOUT, {"status": "timeout", "output": "Execution exceeded the 3 second limit."}
        output = ran.stdout if ran.returncode == 0 else ran.stderr or ran.stdout
        output = output or "(completed with no output)"
        duration_ms = round((time.monotonic() - started) * 1000)
        return (
            HTTPStatus.OK if ran.returncode == 0 else HTTPStatus.UNPROCESSABLE_ENTITY,
            {"status": "ok" if ran.returncode == 0 else "error", "output": bounded(output.replace(str(root), "playground")), "durationMs": duration_ms},
        )


class Handler(BaseHTTPRequestHandler):
    server_version = "CortexSemaPlayground/1"

    def send_json(self, status: HTTPStatus, payload: dict[str, object]) -> None:
        body = json.dumps(payload, ensure_ascii=False, separators=(",", ":")).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self) -> None:
        if self.path == "/healthz":
            self.send_json(HTTPStatus.OK, {"status": "ok"})
            return
        self.send_json(HTTPStatus.NOT_FOUND, {"status": "error", "error": "not found"})

    def do_POST(self) -> None:
        if self.path != "/run":
            self.send_json(HTTPStatus.NOT_FOUND, {"status": "error", "error": "not found"})
            return
        if self.headers.get_content_type() != "application/json":
            self.send_json(HTTPStatus.UNSUPPORTED_MEDIA_TYPE, {"status": "error", "error": "application/json required"})
            return
        try:
            length = int(self.headers.get("Content-Length", ""))
        except ValueError:
            length = 0
        if length < 1 or length > MAX_BODY_BYTES:
            self.send_json(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, {"status": "error", "error": "request too large"})
            return
        try:
            payload = json.loads(self.rfile.read(length))
        except (json.JSONDecodeError, UnicodeDecodeError):
            self.send_json(HTTPStatus.BAD_REQUEST, {"status": "error", "error": "invalid JSON"})
            return
        source = payload.get("source") if isinstance(payload, dict) else None
        if not isinstance(source, str) or not source.strip():
            self.send_json(HTTPStatus.BAD_REQUEST, {"status": "error", "error": "source must be a non-empty string"})
            return
        if len(source.encode()) > MAX_SOURCE_BYTES:
            self.send_json(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, {"status": "error", "error": "source too large"})
            return
        if not RUN_SLOTS.acquire(blocking=False):
            self.send_json(HTTPStatus.TOO_MANY_REQUESTS, {"status": "busy", "error": "runner is busy; retry shortly"})
            return
        try:
            status, result = execute(source)
            self.send_json(status, result)
        finally:
            RUN_SLOTS.release()

    def log_message(self, format: str, *args: object) -> None:
        print(f"[playground] {self.command} {self.path}", flush=True)


def main() -> None:
    server = ThreadingHTTPServer(("0.0.0.0", 8080), Handler)
    server.daemon_threads = True
    print("[playground] listening on :8080", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
