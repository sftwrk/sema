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
HTTP_CLASSES = (
    "health",
    "manifest",
    "sources",
    "cold_first_page",
    "warm_event_pages",
)
READER_BARRIER_TIMEOUT_S = 10.0
SERVER_URL_PATTERN = re.compile(r"read-only run inspector: (http://127\.0\.0\.1:\d+/[0-9a-f]+/)")


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sema", type=Path, required=True)
    parser.add_argument("--rustc", default="/opt/homebrew/bin/rustc")
    parser.add_argument("--cargo", default="/opt/homebrew/bin/cargo")
    parser.add_argument("--workload", type=Path, required=True)
    parser.add_argument("--journal-level", default="audit")
    parser.add_argument("--warmups", type=int, default=3)
    parser.add_argument("--samples", type=int, default=60)
    parser.add_argument("--reads-per-sample", type=int, default=40)
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    if args.warmups < 0 or not (MIN_ALTERNATIONS <= args.samples <= 1000):
        parser.error(f"--samples must be between {MIN_ALTERNATIONS} (>=5 alternations) and 1000")
    if not (5 <= args.reads_per_sample <= 10_000):
        parser.error("--reads-per-sample must be between 5 and 10000")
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


def paginate_events(base_url: str, expected_events: int) -> tuple[str, int, str, float]:
    """Read every event and retain the genuinely first event-page latency."""
    kinds: list[str] = []
    after = 0
    first_page_digest = ""
    first_page_latency_ms = 0.0
    for _ in range(1024):
        elapsed_ms, body = http_get(f"{base_url}api/events?after={after}&limit=1000")
        if not first_page_digest:
            first_page_digest = lanelib.digest_text(body.decode("utf-8", "replace"))
            first_page_latency_ms = elapsed_ms
        page = json.loads(body)
        events = page.get("events", [])
        if not events:
            break
        for event in events:
            kinds.append(str(event.get("kind", "?")))
        after += len(events)
        if after >= expected_events and not page.get("truncated", False):
            break
    return (
        lanelib.digest_text("\n".join(kinds)),
        len(kinds),
        first_page_digest,
        first_page_latency_ms,
    )


def _scripted_reads(
    targets: list[tuple[str, str]],
    count: int,
    latencies: list[float],
    class_latencies: dict[str, list[float]],
    digests: dict[str, set[str]],
    reader_ready: threading.Event,
    first_read_completed: threading.Event,
    child_launch: threading.Event,
    timing: dict[str, int],
) -> None:
    timing["reader_ready_ns"] = time.perf_counter_ns()
    reader_ready.set()
    for index in range(count):
        class_name, url = targets[index % len(targets)]
        if index == 0:
            timing["load_started_ns"] = time.perf_counter_ns()
        elif index == 1:
            timing["overlap_read_started_ns"] = time.perf_counter_ns()
        elapsed_ms, body = http_get(url)
        latencies.append(elapsed_ms)
        class_latencies[class_name].append(elapsed_ms)
        digests.setdefault(url, set()).add(lanelib.digest_text(body.decode("utf-8", "replace")))
        if index == 0:
            timing["first_read_completed_ns"] = time.perf_counter_ns()
            first_read_completed.set()
            if not child_launch.wait(READER_BARRIER_TIMEOUT_S):
                raise LaneError("measured child did not reach its launch barrier")
        elif index == 1:
            timing["overlap_read_completed_ns"] = time.perf_counter_ns()
    timing["reader_finished_ns"] = time.perf_counter_ns()


def _overlap_evidence(
    timing: dict[str, int], child_started_ns: int, child_finished_ns: int, reads: int
) -> dict[str, object]:
    required = (
        "reader_ready_ns",
        "load_started_ns",
        "first_read_completed_ns",
        "overlap_read_started_ns",
        "overlap_read_completed_ns",
        "reader_finished_ns",
    )
    if any(name not in timing for name in required):
        raise LaneError("scripted HTTP reader timing evidence is incomplete")
    ready = timing["reader_ready_ns"]
    started = timing["load_started_ns"]
    first_completed = timing["first_read_completed_ns"]
    overlap_started = timing["overlap_read_started_ns"]
    overlap_completed = timing["overlap_read_completed_ns"]
    finished = timing["reader_finished_ns"]
    if not (
        ready
        <= started
        <= first_completed
        <= child_started_ns
        <= overlap_started
        <= overlap_completed
        <= finished
    ):
        raise LaneError("scripted HTTP load did not begin before and overlap the child")
    overlap_ns = min(child_finished_ns, overlap_completed) - overlap_started
    if overlap_ns <= 0:
        raise LaneError("scripted HTTP load has no measured child overlap")
    return {
        "reader_ready_before_child": True,
        "load_started_before_child": True,
        "first_read_measured_before_child": True,
        "reader_active_at_child_start": True,
        "measured_read_started_during_child": True,
        "first_read_lead_ms": (child_started_ns - first_completed) / 1_000_000,
        "overlap_ms": overlap_ns / 1_000_000,
        "reads_completed": reads,
    }


def _paired_delta_summary(quiet_ms: list[float], serving_ms: list[float]) -> dict[str, object]:
    if not quiet_ms or len(quiet_ms) != len(serving_ms):
        raise LaneError("paired quiet/serving wall samples are incomplete")
    return {
        "definition": "fresh_run_while_serving - fresh_run_quiet",
        **lanelib.distribution(
            [right - left for left, right in zip(quiet_ms, serving_ms, strict=True)]
        ),
    }


def _http_class_summaries(
    values: dict[str, list[float]],
) -> dict[str, dict[str, object]]:
    if set(values) != set(HTTP_CLASSES) or any(not samples for samples in values.values()):
        raise LaneError("one or more HTTP latency classes have no retained samples")
    return {name: lanelib.distribution(samples) for name, samples in values.items()}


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
        fresh_project = lanelib.prepare_project(root, workload, "fresh", args.journal_level)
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
            manifest_digest = lanelib.digest_text(manifest_bytes.decode("utf-8", "replace"))
            (
                http_kind_digest,
                http_events,
                first_page_digest,
                cold_first_page_ms,
            ) = paginate_events(server.base_url, served_journal["events"])
            _, sources_bytes = http_get(f"{server.base_url}api/sources")
            sources_digest = lanelib.digest_text(sources_bytes.decode("utf-8", "replace"))

            read_targets = [
                ("health", f"{server.base_url}healthz"),
                ("manifest", f"{server.base_url}api/manifest"),
                ("sources", f"{server.base_url}api/sources"),
            ] + [
                (
                    "cold_first_page" if offset == 0 else "warm_event_pages",
                    f"{server.base_url}api/events?after={offset}&limit=1000",
                )
                for offset in range(0, max(served_journal["events"], 1), 1000)
            ]

            def run_fresh():
                before = lanelib.run_dirs(fresh_project)
                reaped = lanelib.run_measured([str(binary), "run", str(fresh_project)], environment)
                run_dir = lanelib.new_run_dir(fresh_project, before)
                return reaped, lanelib.artifact_identity(run_dir)

            def run_serving(digests: dict[str, set[str]]):
                latencies: list[float] = []
                class_latencies = {name: [] for name in HTTP_CLASSES}
                failures: list[BaseException] = []
                reader_ready = threading.Event()
                first_read_completed = threading.Event()
                child_launch = threading.Event()
                timing: dict[str, int] = {}

                def read_worker():
                    try:
                        _scripted_reads(
                            read_targets,
                            args.reads_per_sample,
                            latencies,
                            class_latencies,
                            digests,
                            reader_ready,
                            first_read_completed,
                            child_launch,
                            timing,
                        )
                    except BaseException as error:
                        failures.append(error)
                    finally:
                        first_read_completed.set()

                reader = threading.Thread(target=read_worker)
                reader.start()
                if not reader_ready.wait(READER_BARRIER_TIMEOUT_S):
                    raise LaneError("scripted HTTP reader did not become ready")
                if not first_read_completed.wait(READER_BARRIER_TIMEOUT_S):
                    raise LaneError("scripted HTTP reader did not complete its first read")
                if failures:
                    reader.join(timeout=READER_BARRIER_TIMEOUT_S)
                    raise LaneError(f"scripted HTTP reader failed: {failures[0]}")
                child_started_ns = time.perf_counter_ns()
                child_launch.set()
                reaped, artifact = run_fresh()
                child_finished_ns = time.perf_counter_ns()
                reader.join(timeout=60)
                if reader.is_alive():
                    raise LaneError("scripted HTTP reader did not finish")
                if failures:
                    raise LaneError(f"scripted HTTP reader failed: {failures[0]}")
                if len(latencies) != args.reads_per_sample:
                    raise LaneError(
                        f"scripted HTTP reader completed {len(latencies)} of "
                        f"{args.reads_per_sample} reads"
                    )
                overlap = _overlap_evidence(
                    timing,
                    child_started_ns,
                    child_finished_ns,
                    len(latencies),
                )
                return reaped, artifact, latencies, class_latencies, overlap

            for index in range(args.warmups):
                order = (
                    ("quiet", "serving")
                    if lanelib.alternation_order(index)
                    else (
                        "serving",
                        "quiet",
                    )
                )
                for arm in order:
                    if arm == "quiet":
                        run_fresh()
                    else:
                        run_serving({})

            quiet_samples = lanelib.SampleSet()
            serving_samples = lanelib.SampleSet()
            stdout_digests: set[str] = set()
            http_latencies: list[float] = []
            http_class_latencies = {
                name: ([cold_first_page_ms] if name == "cold_first_page" else [])
                for name in HTTP_CLASSES
            }
            http_digests = {
                f"{server.base_url}healthz": {
                    lanelib.digest_text(health.decode("utf-8", "replace"))
                },
                f"{server.base_url}api/manifest": {manifest_digest},
                f"{server.base_url}api/sources": {sources_digest},
                f"{server.base_url}api/events?after=0&limit=1000": {first_page_digest},
            }
            reads_completed = 0
            artifact_pairs: list[dict[str, object]] = []
            paired_wall_deltas_ms: list[float] = []
            overlap_pairs: list[dict[str, object]] = []
            for index in range(args.samples):
                order = (
                    ("quiet", "serving")
                    if lanelib.alternation_order(index)
                    else (
                        "serving",
                        "quiet",
                    )
                )
                pair: dict[str, object] = {"index": index}
                pair_stdout: dict[str, str] = {}
                pair_wall_ms: dict[str, float] = {}
                for arm in order:
                    if arm == "quiet":
                        reaped, artifact = run_fresh()
                        quiet_samples.add(reaped)
                    else:
                        reaped, artifact, latencies, classes, overlap = run_serving(http_digests)
                        http_latencies.extend(latencies)
                        for name, values in classes.items():
                            http_class_latencies[name].extend(values)
                        reads_completed += len(latencies)
                        overlap_pairs.append({"index": index, **overlap})
                        serving_samples.add(reaped)
                    pair_wall_ms[arm] = reaped.elapsed_ms
                    pair_stdout[arm] = lanelib.digest_text(reaped.stdout)
                    stdout_digests.add(pair_stdout[arm])
                    pair[arm] = artifact
                if pair_stdout["quiet"] != pair_stdout["serving"]:
                    raise LaneError(f"pair {index} quiet/serving stdout digests differ")
                if pair["quiet"]["kind_sequence_sha256"] != pair["serving"]["kind_sequence_sha256"]:
                    raise LaneError(f"pair {index} fresh-run journal kinds differ")
                if pair["quiet"]["events"] != pair["serving"]["events"]:
                    raise LaneError(f"pair {index} fresh-run journal counts differ")
                paired_wall_deltas_ms.append(pair_wall_ms["serving"] - pair_wall_ms["quiet"])
                artifact_pairs.append(pair)
        finally:
            server.stop()

    if len(stdout_digests) != 1:
        raise LaneError(f"fresh-run stdout digests diverged: {sorted(stdout_digests)}")
    unstable_urls = {
        url: sorted(digests) for url, digests in http_digests.items() if len(digests) != 1
    }
    if unstable_urls:
        raise LaneError(f"served content was not identical across reads: {unstable_urls}")
    journal_sequences = {
        pair[arm]["kind_sequence_sha256"] for pair in artifact_pairs for arm in ("quiet", "serving")
    }
    if len(journal_sequences) != 1:
        raise LaneError("fresh-run journal kinds changed across debug-web pairs")
    journal_artifact_identities = {
        lanelib.artifact_semantic_identity(pair[arm])
        for pair in artifact_pairs
        for arm in ("quiet", "serving")
    }
    if len(journal_artifact_identities) != 1:
        raise LaneError("fresh-run event/op identity changed across debug-web pairs")
    if http_kind_digest != served_journal["kind_sequence_sha256"]:
        raise LaneError(
            "HTTP event pagination did not reproduce the served journal's "
            f"kind sequence ({http_events} events over HTTP, "
            f"{served_journal['events']} on disk)"
        )
    expected_reads = args.samples * args.reads_per_sample
    if reads_completed != expected_reads:
        raise LaneError(f"expected {expected_reads} scripted reads, completed {reads_completed}")
    if sum(map(len, http_class_latencies.values())) != expected_reads + 1:
        raise LaneError("classified HTTP latency count is inconsistent")
    if len(overlap_pairs) != args.samples:
        raise LaneError("reader/child overlap evidence is incomplete")

    quiet_summary = quiet_samples.summary()
    serving_summary = serving_samples.summary()
    lane_overhead = lanelib.overhead(quiet_summary, serving_summary)
    paired_wall_delta = _paired_delta_summary(quiet_samples.wall_ms, serving_samples.wall_ms)
    if paired_wall_delta["samples_ms"] != paired_wall_deltas_ms:
        raise LaneError("paired wall-delta ordering is inconsistent")
    lane_overhead.update(
        {
            "paired_samples_delta_ms": paired_wall_deltas_ms,
            "median_signed_delta_ms": paired_wall_delta["median_ms"],
            "p95_signed_delta_ms": paired_wall_delta["p95_ms"],
        }
    )
    http_class_summaries = _http_class_summaries(http_class_latencies)
    protocol = lanelib.protocol_config(
        "debug_web_serving",
        lanelib.MARGINAL_QUANTILE_PROTOCOL,
        "tree-walker+debug-http",
        args.warmups,
        args.samples,
        {
            "artifact_validation": "every measured pair and every HTTP URL",
            "interleaving": "quiet/serving flipped every sample",
            "journal_level": args.journal_level,
            "read_mix": "healthz, manifest, sources, events pages (1000/page)",
            "reads_per_sample": args.reads_per_sample,
            "served_journal_events": served_journal["events"],
            "http_latency_classes": list(HTTP_CLASSES),
            "reader_barrier": "first measured HTTP read completes before child launch",
            "overlap_validation": "a retained HTTP read starts after child launch and before child completion",
            "cold_first_page_samples": "one first page immediately after server start plus each measured after=0 page",
        },
    )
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
            "protocol_config": protocol,
            "warmups": args.warmups,
            "samples": args.samples,
            "journal_level": args.journal_level,
            "measurements": {
                "fresh_run_quiet": quiet_summary,
                "fresh_run_while_serving": serving_summary,
                "http_read": lanelib.distribution(http_latencies),
                "http_read_classes": http_class_summaries,
                "paired_wall_delta": paired_wall_delta,
            },
            "http_reads_completed": reads_completed,
            "http_class_sample_counts": {
                name: len(values) for name, values in http_class_latencies.items()
            },
            "reader_child_overlap": {
                "definition": "measured HTTP load begins before and remains active after child launch",
                "pairs": overlap_pairs,
                "pairs_validated": len(overlap_pairs),
                "pairs_sha256": lanelib.digest_json(overlap_pairs),
            },
            "overhead": lane_overhead,
            "identity_checks": {
                "fresh_run_stdout_digest": next(iter(stdout_digests)),
                "manifest_digest": manifest_digest,
                "manifest_stable": True,
                "events_first_page_stable": True,
                "http_kind_sequence_matches_disk": True,
                "http_events": http_events,
                "sources_digest": sources_digest,
                "journal_artifact_semantic_sha256": next(iter(journal_artifact_identities)),
                "http_url_digests": {
                    url: next(iter(digests)) for url, digests in sorted(http_digests.items())
                },
                "artifact_pairs": artifact_pairs,
                "artifact_pairs_sha256": lanelib.digest_json(artifact_pairs),
                "artifact_pairs_validated": len(artifact_pairs),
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
        f"paired Δ  : median={paired_wall_delta['median_ms']:+9.3f} ms  "
        f"p95={paired_wall_delta['p95_ms']:+9.3f} ms (serving-quiet)"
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
