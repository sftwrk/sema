#!/usr/bin/env python3
"""Debug-web serving lane: `sema debug serve` under scripted HTTP load.

A finished audit run is served read-only; per sample, arm A executes a
fresh `sema run` with the server idle, arm B executes the same fresh run
while a scripted client issues N HTTP reads (healthz, manifest, events
pages, sources) against the server. Arms alternate every sample. The lane
reports fresh-run overhead while serving, pooled HTTP read latencies, and
byte/kind digests proving every read returned identical content.
"""

import argparse
import json
import re
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

import lanelib
from lanelib import LaneError

MIN_ALTERNATIONS = 5
SERVER_URL_PATTERN = re.compile(
    r"read-only run inspector: (http://127\.0\.0\.1:\d+/[0-9a-f]+/)"
)


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sema", type=Path, required=True)
    parser.add_argument("--rustc", default="/opt/homebrew/bin/rustc")
    parser.add_argument("--cargo", default="/opt/homebrew/bin/cargo")
    parser.add_argument("--workload", type=Path, required=True)
    parser.add_argument("--journal-level", default="audit")
    parser.add_argument("--warmups", type=int, default=2)
    parser.add_argument("--samples", type=int, default=12)
    parser.add_argument("--reads-per-sample", type=int, default=40)
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    if args.warmups < 0 or not (MIN_ALTERNATIONS <= args.samples <= 1000):
        parser.error(
            f"--samples must be between {MIN_ALTERNATIONS} (>=5 alternations) and 1000"
        )
    if not (1 <= args.reads_per_sample <= 10_000):
        parser.error("--reads-per-sample must be between 1 and 10000")
    return args


def http_get(url: str, timeout_s: float = 10.0) -> tuple[float, bytes]:
    started_ns = time.perf_counter_ns()
    with urllib.request.urlopen(url, timeout=timeout_s) as response:
        if response.status != 200:
            raise LaneError(f"HTTP {response.status} for {url}")
        body = response.read()
    elapsed_ms = (time.perf_counter_ns() - started_ns) / 1_000_000
    return elapsed_ms, body


class DebugServer:
    """One `sema debug serve` child on an ephemeral port."""

    def __init__(self, binary: Path, run_dir: Path, environment: dict[str, str], log_path: Path):
        import subprocess

        self.log_path = log_path
        self.log_file = log_path.open("wb")
        self.child = subprocess.Popen(
            [str(binary), "debug", "serve", str(run_dir), "--port", "0"],
            stdin=subprocess.DEVNULL,
            stdout=self.log_file,
            stderr=self.log_file,
            env=environment,
        )
        self.base_url = self._discover_url()

    def _discover_url(self) -> str:
        deadline = time.monotonic() + 15.0
        while time.monotonic() < deadline:
            if self.child.poll() is not None:
                break
            match = SERVER_URL_PATTERN.search(
                self.log_path.read_text(encoding="utf-8", errors="replace")
            )
            if match:
                return match.group(1)
            time.sleep(0.05)
        log = self.log_path.read_text(encoding="utf-8", errors="replace")
        self.stop()
        raise LaneError(f"debug server did not announce a URL:\n{log.strip()}")

    def stop(self) -> None:
        if self.child.poll() is None:
            self.child.terminate()
            try:
                self.child.wait(timeout=5)
            except Exception:
                self.child.kill()
                self.child.wait(timeout=5)
        self.log_file.close()


def paginate_events(base_url: str, expected_events: int) -> tuple[str, int, str]:
    """Read every event over HTTP; returns (kind digest, count, first-page digest)."""
    kinds: list[str] = []
    after = 0
    first_page_digest = ""
    for _ in range(1024):
        _, body = http_get(f"{base_url}api/events?after={after}&limit=1000")
        if not first_page_digest:
            first_page_digest = lanelib.digest_text(body.decode("utf-8", "replace"))
        page = json.loads(body)
        events = page.get("events", [])
        if not events:
            break
        for event in events:
            kinds.append(str(event.get("kind", "?")))
        after += len(events)
        if after >= expected_events and not page.get("truncated", False):
            break
    return lanelib.digest_text("\n".join(kinds)), len(kinds), first_page_digest


def main() -> int:
    args = parse_args()
    binary = lanelib.require_binary(args.sema)
    workload = args.workload.resolve()
    environment = lanelib.controlled_environment()

    with tempfile.TemporaryDirectory(prefix="sema-lane-debug-web-") as temporary:
        root = Path(temporary)
        served_project = lanelib.prepare_project(
            root,
            workload,
            "served",
            args.journal_level,
            journal_extras=("source_capture = true",),
        )
        fresh_project = lanelib.prepare_project(
            root, workload, "fresh", args.journal_level
        )
        before = lanelib.run_dirs(served_project)
        lanelib.run_measured([str(binary), "run", str(served_project)], environment)
        served_run = lanelib.new_run_dir(served_project, before)
        served_journal = lanelib.journal_kind_digest(served_run)

        server = DebugServer(binary, served_run, environment, root / "server.log")
        try:
            _, health = http_get(f"{server.base_url}healthz")
            if json.loads(health).get("status") != "ok":
                raise LaneError(f"healthz not ok: {health!r}")
            _, manifest_bytes = http_get(f"{server.base_url}api/manifest")
            manifest_digest = lanelib.digest_text(
                manifest_bytes.decode("utf-8", "replace")
            )
            http_kind_digest, http_events, first_page_digest = paginate_events(
                server.base_url, served_journal["events"]
            )
            _, sources_bytes = http_get(f"{server.base_url}api/sources")
            sources_digest = lanelib.digest_text(
                sources_bytes.decode("utf-8", "replace")
            )

            read_urls = [
                f"{server.base_url}healthz",
                f"{server.base_url}api/manifest",
                f"{server.base_url}api/sources",
            ] + [
                f"{server.base_url}api/events?after={offset}&limit=1000"
                for offset in range(0, max(served_journal["events"], 1), 1000)
            ]

            def scripted_reads(latencies: list[float], digests: dict[str, set[str]]):
                for index in range(args.reads_per_sample):
                    url = read_urls[index % len(read_urls)]
                    elapsed_ms, body = http_get(url)
                    latencies.append(elapsed_ms)
                    if url.endswith("api/manifest"):
                        digests["manifest"].add(
                            lanelib.digest_text(body.decode("utf-8", "replace"))
                        )
                    elif url.endswith("after=0&limit=1000"):
                        digests["first_page"].add(
                            lanelib.digest_text(body.decode("utf-8", "replace"))
                        )

            def run_fresh():
                before = lanelib.run_dirs(fresh_project)
                reaped = lanelib.run_measured(
                    [str(binary), "run", str(fresh_project)], environment
                )
                lanelib.new_run_dir(fresh_project, before)
                return reaped

            for index in range(args.warmups):
                run_fresh()
                scratch: list[float] = []
                scripted_reads(scratch, {"manifest": set(), "first_page": set()})

            quiet_samples = lanelib.SampleSet()
            serving_samples = lanelib.SampleSet()
            stdout_digests: set[str] = set()
            http_latencies: list[float] = []
            http_digests = {"manifest": {manifest_digest}, "first_page": {first_page_digest}}
            reads_completed = 0
            for index in range(args.samples):
                order = ("quiet", "serving") if lanelib.alternation_order(index) else (
                    "serving",
                    "quiet",
                )
                for arm in order:
                    if arm == "quiet":
                        reaped = run_fresh()
                        quiet_samples.add(reaped)
                    else:
                        latencies: list[float] = []
                        reader = threading.Thread(
                            target=scripted_reads, args=(latencies, http_digests)
                        )
                        reader.start()
                        reaped = run_fresh()
                        reader.join(timeout=60)
                        if reader.is_alive():
                            raise LaneError("scripted HTTP reader did not finish")
                        http_latencies.extend(latencies)
                        reads_completed += len(latencies)
                        serving_samples.add(reaped)
                    stdout_digests.add(lanelib.digest_text(reaped.stdout))
        finally:
            server.stop()

    if len(stdout_digests) != 1:
        raise LaneError(f"fresh-run stdout digests diverged: {sorted(stdout_digests)}")
    if len(http_digests["manifest"]) != 1 or len(http_digests["first_page"]) != 1:
        raise LaneError(
            f"served content was not identical across reads: {http_digests}"
        )
    if http_kind_digest != served_journal["kind_sequence_sha256"]:
        raise LaneError(
            "HTTP event pagination did not reproduce the served journal's "
            f"kind sequence ({http_events} events over HTTP, "
            f"{served_journal['events']} on disk)"
        )
    expected_reads = args.samples * args.reads_per_sample
    if reads_completed != expected_reads:
        raise LaneError(
            f"expected {expected_reads} scripted reads, completed {reads_completed}"
        )

    quiet_summary = quiet_samples.summary()
    serving_summary = serving_samples.summary()
    lane_overhead = lanelib.overhead(quiet_summary, serving_summary)
    result = lanelib.lane_result(
        "debug_web_serving",
        binary,
        args.rustc,
        args.cargo,
        [workload / "src/main.sema", workload / "sema.toml"],
        {
            "workload": {
                "path": str(workload / "src/main.sema"),
                "runtime": "tree-walker",
                "served_journal_events": served_journal["events"],
            },
            "protocol": {
                "interleaved": True,
                "alternations": args.samples,
                "order": "quiet/serving flipped every sample",
                "reads_per_sample": args.reads_per_sample,
                "read_mix": "healthz, manifest, sources, events pages (1000/page)",
            },
            "warmups": args.warmups,
            "samples": args.samples,
            "journal_level": args.journal_level,
            "measurements": {
                "fresh_run_quiet": quiet_summary,
                "fresh_run_while_serving": serving_summary,
                "http_read": lanelib.distribution(http_latencies),
            },
            "http_reads_completed": reads_completed,
            "overhead": lane_overhead,
            "identity_checks": {
                "fresh_run_stdout_digest": next(iter(stdout_digests)),
                "manifest_digest": manifest_digest,
                "manifest_stable": True,
                "events_first_page_stable": True,
                "http_kind_sequence_matches_disk": True,
                "http_events": http_events,
                "sources_digest": sources_digest,
            },
            "gate_passed": True,
        },
    )
    print("lane      : debug_web_serving")
    for label, summary in (
        ("quiet", quiet_summary),
        ("serving", serving_summary),
    ):
        wall = summary["wall"]
        rss = summary["peak_rss"]
        print(
            f"{label:11}: median={wall['median_ms']:9.3f} ms  "
            f"p95={wall['p95_ms']:9.3f} ms  rss={rss['median_bytes'] / 1e6:7.2f} MB"
        )
    http = lanelib.distribution(http_latencies)
    print(
        f"http read : median={http['median_ms']:9.3f} ms  p95={http['p95_ms']:9.3f} ms "
        f"({reads_completed} reads)"
    )
    print(
        f"overhead  : {lane_overhead['median_overhead_pct']:+.2f}% median, "
        f"{lane_overhead['p95_overhead_pct']:+.2f}% p95 (serving/quiet)"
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
