#!/usr/bin/env python3
"""DAP-attached run lane: `sema dap` driven by a scripted framed client.

Arm A runs the project directly (`sema run`); arm B executes the same
project to completion under a live DAP session (initialize -> launch ->
configurationDone -> output/exited/terminated -> disconnect), with the
statement-level debug hook and framed stdio transport active but no
breakpoints set. Samples alternate order every round. Result identity:
the direct arm's stdout must equal the DAP arm's reassembled
stdout-category output events, and both arms must exit 0 with the
workload's in-source `require` checksum intact.
"""

import argparse
import json
import math
import sys
import tempfile
import time
from pathlib import Path

import lanelib
from lanelib import LaneError

MIN_ALTERNATIONS = 5
DAP_FRAME_LIMIT = 4 * 1024 * 1024
DAP_SESSION_FRAME_LIMIT = 4096
DAP_TRANSCRIPT_LIMIT = 16 * 1024 * 1024
DAP_HEADER_LINE_LIMIT = 8 * 1024
DAP_HEADER_COUNT_LIMIT = 64
DAP_HEADER_BYTES_LIMIT = 16 * 1024


def paired_wall_metrics(left_ms: list[float], right_ms: list[float]) -> dict[str, object]:
    if (
        not left_ms
        or len(left_ms) != len(right_ms)
        or any(not math.isfinite(value) or value <= 0 for value in left_ms + right_ms)
    ):
        raise LaneError("paired wall timings must be non-empty, aligned, and positive")
    paired_pct = [
        (right / left - 1.0) * 100.0 for left, right in zip(left_ms, right_ms, strict=True)
    ]
    paired_deltas_ms = [right - left for left, right in zip(left_ms, right_ms, strict=True)]
    ratios = lanelib.distribution(paired_pct)
    deltas = lanelib.distribution(paired_deltas_ms)
    return {
        "median_ratio": 1.0 + ratios["median_ms"] / 100.0,
        "median_overhead_pct": ratios["median_ms"],
        "p95_ratio": 1.0 + ratios["p95_ms"] / 100.0,
        "p95_overhead_pct": ratios["p95_ms"],
        "paired_samples_pct": paired_pct,
        "paired_samples_delta_ms": paired_deltas_ms,
        "median_signed_delta_ms": deltas["median_ms"],
        "p95_signed_delta_ms": deltas["p95_ms"],
        "protocol": lanelib.PAIRED_RATIO_PROTOCOL,
        "protocol_note": "per-pair attached/direct ratios and signed wall deltas",
    }


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sema", type=Path, required=True)
    parser.add_argument("--rustc", default="/opt/homebrew/bin/rustc")
    parser.add_argument("--cargo", default="/opt/homebrew/bin/cargo")
    parser.add_argument("--workload", type=Path, required=True)
    parser.add_argument("--journal-level", default="standard")
    parser.add_argument("--warmups", type=int, default=3)
    parser.add_argument("--samples", type=int, default=60)
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    if args.warmups < 0 or not (MIN_ALTERNATIONS <= args.samples <= 1000):
        parser.error(f"--samples must be between {MIN_ALTERNATIONS} (>=5 alternations) and 1000")
    return args


class DapClient:
    """Blocking framed DAP client over a child's stdio."""

    def __init__(self, stdin, stdout):
        self.stdin = stdin
        self.stdout = stdout
        self.seq = 0
        self.frames = 0
        self.transcript_bytes = 0

    def send(self, command: str, arguments: dict | None = None) -> int:
        self.seq += 1
        message = {"seq": self.seq, "type": "request", "command": command}
        if arguments is not None:
            message["arguments"] = arguments
        payload = json.dumps(message).encode()
        self.stdin.write(b"Content-Length: %d\r\n\r\n" % len(payload) + payload)
        self.stdin.flush()
        return self.seq

    def read_frame(self) -> dict | None:
        length = None
        header_count = 0
        header_bytes = 0
        while True:
            line = self.stdout.readline(DAP_HEADER_LINE_LIMIT + 1)
            if not line:
                if header_count == 0:
                    return None
                raise LaneError("truncated DAP headers")
            if len(line) > DAP_HEADER_LINE_LIMIT or not line.endswith(b"\n"):
                raise LaneError("invalid or oversized DAP header line")
            header_count += 1
            header_bytes += len(line)
            if header_count > DAP_HEADER_COUNT_LIMIT:
                raise LaneError(f"DAP headers exceed {DAP_HEADER_COUNT_LIMIT} lines")
            if header_bytes > DAP_HEADER_BYTES_LIMIT:
                raise LaneError(f"DAP headers exceed {DAP_HEADER_BYTES_LIMIT} bytes")
            line = line.rstrip(b"\r\n")
            if not line:
                break
            name, separator, value = line.partition(b":")
            if not separator:
                raise LaneError("malformed DAP header")
            if name.lower() == b"content-length":
                if length is not None:
                    raise LaneError("duplicate DAP Content-Length")
                value = value.strip()
                if not value or not value.isdigit():
                    raise LaneError("invalid DAP Content-Length")
                length = int(value)
        if length is None or not (0 < length <= DAP_FRAME_LIMIT):
            raise LaneError(f"invalid DAP frame length: {length!r}")
        if self.frames >= DAP_SESSION_FRAME_LIMIT:
            raise LaneError(f"DAP session exceeds {DAP_SESSION_FRAME_LIMIT} frames")
        if self.transcript_bytes + length > DAP_TRANSCRIPT_LIMIT:
            raise LaneError(f"DAP transcript exceeds {DAP_TRANSCRIPT_LIMIT} bytes")
        payload = self.stdout.read(length)
        if len(payload) != length:
            raise LaneError("truncated DAP frame")
        self.frames += 1
        self.transcript_bytes += length
        return json.loads(payload)


def _terminate_and_reap(child) -> None:
    """Best-effort failure cleanup without a Popen poll or second wait4."""
    import os
    import signal

    try:
        os.kill(child.pid, signal.SIGKILL)
    except OSError:
        pass
    try:
        child.returncode, _ = lanelib._wait4_reap(child.pid)
    except BaseException:
        child.returncode = -signal.SIGKILL


def run_dap_session(binary: Path, project: Path, environment: dict[str, str]):
    """One complete scripted DAP session; whole-process wall + rusage.

    A session-wide watchdog SIGKILLs the child on deadline, so a stalled
    server surfaces as EOF/LaneError instead of hanging the frame loop.
    """
    import os
    import signal
    import subprocess
    import threading

    with tempfile.TemporaryFile() as err_file:
        started_ns = time.perf_counter_ns()
        child = subprocess.Popen(
            [str(binary), "dap"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=err_file,
            env=environment,
        )
        timed_out = threading.Event()

        def _kill() -> None:
            timed_out.set()
            try:
                os.kill(child.pid, signal.SIGKILL)
            except OSError:
                pass

        watchdog = threading.Timer(lanelib.COMMAND_TIMEOUT_S, _kill)
        watchdog.daemon = True
        watchdog.start()
        transcript = {
            "responses": {},
            "events": [],
            "stdout_output": [],
            "exit_code": None,
        }
        reaped = False
        try:
            client = DapClient(child.stdin, child.stdout)
            client.send("initialize", {"adapterID": "sema", "clientID": "perf-lane"})
            client.send("launch", {"program": str(project)})
            saw_initialized = False
            terminated = False
            disconnect_sent = False
            while True:
                frame = client.read_frame()
                if frame is None:
                    if timed_out.is_set():
                        raise LaneError(
                            f"DAP session exceeded {lanelib.COMMAND_TIMEOUT_S:.0f}s "
                            f"and was killed: {project}"
                        )
                    if not terminated:
                        raise LaneError("DAP stream ended before terminated event")
                    break
                kind = frame.get("type")
                if kind == "response":
                    command = frame.get("command", "?")
                    transcript["responses"][command] = bool(frame.get("success"))
                    if not frame.get("success"):
                        raise LaneError(f"DAP request failed: {command}: {frame}")
                    if command == "disconnect":
                        break
                elif kind == "event":
                    name = frame.get("event", "?")
                    transcript["events"].append(name)
                    body = frame.get("body") or {}
                    if name == "initialized" and not saw_initialized:
                        saw_initialized = True
                        client.send("configurationDone")
                    elif name == "output" and body.get("category") == "stdout":
                        transcript["stdout_output"].append(body.get("output", ""))
                    elif name == "exited":
                        transcript["exit_code"] = body.get("exitCode")
                    elif name == "terminated":
                        terminated = True
                        if not disconnect_sent:
                            client.send("disconnect")
                            disconnect_sent = True
            child.stdin.close()
            # The session watchdog already covers this blocking reap. Starting
            # a second timer here gives only the DAP arm an extra measured
            # scheduling tail.
            returncode, rusage = lanelib._wait4_reap(child.pid)
            child.returncode = returncode
            reaped = True
            if timed_out.is_set():
                raise LaneError(f"DAP session exceeded {lanelib.COMMAND_TIMEOUT_S:.0f}s: {project}")
        except BaseException:
            if not reaped:
                _terminate_and_reap(child)
            raise
        finally:
            watchdog.cancel()
        elapsed_ms = (time.perf_counter_ns() - started_ns) / 1_000_000
        err_file.seek(0)
        stderr = err_file.read().decode("utf-8", "replace")
    result = lanelib.ReapedProcess(elapsed_ms, returncode, "", stderr, rusage)
    if returncode != 0:
        raise LaneError(f"sema dap exited {returncode}: {stderr.strip()}")
    if transcript["exit_code"] != 0:
        raise LaneError(f"debuggee exit code {transcript['exit_code']}: {stderr.strip()}")
    return result, "".join(transcript["stdout_output"]), transcript


def main() -> int:
    args = parse_args()
    binary = lanelib.require_binary(args.sema)
    workload = args.workload.resolve()
    environment = lanelib.controlled_environment()

    with tempfile.TemporaryDirectory(prefix="sema-lane-dap-") as temporary:
        root = Path(temporary)
        project = lanelib.prepare_project(root, workload, "program", args.journal_level)

        def run_direct():
            before = lanelib.run_dirs(project)
            reaped = lanelib.run_measured([str(binary), "run", str(project)], environment)
            return reaped, lanelib.new_run_dir(project, before)

        def run_attached():
            before = lanelib.run_dirs(project)
            reaped, stdout_text, transcript = run_dap_session(binary, project, environment)
            # The adapter's teardown emits one `program exited\n` stdout event
            # (transport chrome, not program output); drop exactly that suffix
            # so the digest compares program output only.
            suffix = "program exited\n"
            if stdout_text.endswith(suffix):
                stdout_text = stdout_text[: -len(suffix)]
            return reaped, stdout_text, transcript, lanelib.new_run_dir(project, before)

        for index in range(args.warmups):
            if lanelib.alternation_order(index):
                run_direct()
                run_attached()
            else:
                run_attached()
                run_direct()

        direct_samples = lanelib.SampleSet()
        attached_samples = lanelib.SampleSet()
        direct_stdout: set[str] = set()
        attached_stdout: set[str] = set()
        event_sequences: set[str] = set()
        artifact_pairs: list[dict[str, object]] = []
        for index in range(args.samples):
            order = (
                ("direct", "attached")
                if lanelib.alternation_order(index)
                else (
                    "attached",
                    "direct",
                )
            )
            pair: dict[str, object] = {"index": index}
            pair_stdout: dict[str, str] = {}
            for arm in order:
                if arm == "direct":
                    reaped, run_dir = run_direct()
                    direct_samples.add(reaped)
                    pair_stdout["direct"] = lanelib.digest_text(reaped.stdout)
                    direct_stdout.add(pair_stdout["direct"])
                    pair["direct"] = lanelib.artifact_identity(run_dir)
                else:
                    reaped, stdout_text, transcript, run_dir = run_attached()
                    attached_samples.add(reaped)
                    pair_stdout["attached"] = lanelib.digest_text(stdout_text)
                    attached_stdout.add(pair_stdout["attached"])
                    event_sequence = "|".join(transcript["events"])
                    event_sequences.add(event_sequence)
                    pair["dap_event_sequence"] = event_sequence
                    pair["attached"] = lanelib.artifact_identity(run_dir)
            if pair_stdout["direct"] != pair_stdout["attached"]:
                raise LaneError(f"pair {index} direct/DAP stdout digests differ")
            if pair["direct"]["kind_sequence_sha256"] != pair["attached"]["kind_sequence_sha256"]:
                raise LaneError(f"pair {index} direct/DAP journal kinds differ")
            if pair["direct"]["events"] != pair["attached"]["events"]:
                raise LaneError(f"pair {index} direct/DAP journal event counts differ")
            artifact_pairs.append(pair)

        journal_digests = {arm: artifact_pairs[-1][arm] for arm in ("direct", "attached")}

    if len(direct_stdout) != 1 or len(attached_stdout) != 1:
        raise LaneError(
            f"unstable stdout: direct={sorted(direct_stdout)} attached={sorted(attached_stdout)}"
        )
    stdout_match = direct_stdout == attached_stdout
    if not stdout_match:
        raise LaneError(
            "result identity violated: DAP stdout-category output differs from "
            "the direct run's stdout"
        )
    if len(event_sequences) != 1:
        raise LaneError(f"DAP event sequence changed across pairs: {event_sequences}")
    journal_sequences = {
        pair[arm]["kind_sequence_sha256"]
        for pair in artifact_pairs
        for arm in ("direct", "attached")
    }
    if len(journal_sequences) != 1:
        raise LaneError("journal kind sequence changed across DAP measured pairs")
    journal_artifact_identities = {
        lanelib.artifact_semantic_identity(pair[arm])
        for pair in artifact_pairs
        for arm in ("direct", "attached")
    }
    if len(journal_artifact_identities) != 1:
        raise LaneError("journal event/op identity changed across DAP measured pairs")

    direct_summary = direct_samples.summary()
    attached_summary = attached_samples.summary()
    lane_overhead = lanelib.overhead(direct_summary, attached_summary)
    lane_overhead.update(
        paired_wall_metrics(
            direct_summary["wall"]["samples_ms"],
            attached_summary["wall"]["samples_ms"],
        )
    )
    protocol = lanelib.protocol_config(
        "dap_attached",
        lanelib.PAIRED_RATIO_PROTOCOL,
        "tree-walker-dap",
        args.warmups,
        args.samples,
        {
            "artifact_validation": "every measured pair",
            "breakpoints": 0,
            "dap_script": ("initialize, launch, configurationDone, drain events, disconnect"),
            "interleaving": "direct/attached flipped every sample",
            "journal_level": args.journal_level,
        },
    )
    result = lanelib.lane_result(
        "dap_attached",
        binary,
        args.rustc,
        args.cargo,
        [workload / "src/main.sema", workload / "sema.toml"],
        {
            "workload": {
                "path": str(workload / "src/main.sema"),
                "runtime": "tree-walker (DAP forces the reference interpreter)",
            },
            "protocol": {
                "interleaved": True,
                "alternations": args.samples,
                "order": "direct/attached flipped every sample",
                "dap_script": "initialize, launch, configurationDone, drain events, disconnect",
                "breakpoints": 0,
            },
            "protocol_config": protocol,
            "warmups": args.warmups,
            "samples": args.samples,
            "journal_level": args.journal_level,
            "measurements": {
                "direct_run": direct_summary,
                "dap_attached": attached_summary,
            },
            "overhead": lane_overhead,
            "identity_checks": {
                "stdout_digest": next(iter(direct_stdout)),
                "stdout_match": stdout_match,
                "dap_event_sequences": sorted(event_sequences),
                "journal_kinds": {
                    name: digest["kind_sequence_sha256"] for name, digest in journal_digests.items()
                },
                "journal_events": {
                    name: digest["events"] for name, digest in journal_digests.items()
                },
                "journal_kind_match": (
                    journal_digests["direct"]["kind_sequence_sha256"]
                    == journal_digests["attached"]["kind_sequence_sha256"]
                ),
                "journal_artifact_semantic_sha256": next(iter(journal_artifact_identities)),
                "artifact_pairs": artifact_pairs,
                "artifact_pairs_sha256": lanelib.digest_json(artifact_pairs),
                "artifact_pairs_validated": len(artifact_pairs),
            },
            "gate_passed": True,
        },
    )
    print("lane      : dap_attached")
    for label, summary in (("direct_run", direct_summary), ("dap_attached", attached_summary)):
        wall = summary["wall"]
        rss = summary["peak_rss"]
        print(
            f"{label:11}: median={wall['median_ms']:9.3f} ms  "
            f"p95={wall['p95_ms']:9.3f} ms  rss={rss['median_bytes'] / 1e6:7.2f} MB"
        )
    print(
        f"overhead  : {lane_overhead['median_overhead_pct']:+.2f}% median, "
        f"{lane_overhead['p95_overhead_pct']:+.2f}% p95 "
        f"({lane_overhead['median_ratio']:.3f}x attached/direct)"
    )
    if args.json_out:
        lanelib.write_json(args.json_out, result)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except LaneError as error:
        print(f"lane failed: {error}", file=sys.stderr)
        raise SystemExit(1)
    except KeyboardInterrupt:
        raise SystemExit(130) from None
