"""Upstream-executing oracle for the Quarks 15-phase RunService vertical slice.

This script EXECUTES the pinned Quarks checkout (it imports and drives the real
``app.application.runs.service.RunService``); it is not a behavioral re-model.
For each scenario it composes the same hermetic stack upstream's own test suite
uses (``tests.application.runs.conftest``: scripted fake harness gateway +
in-memory stores + frozen 15-phase research-default graph), drives the run
end-to-end, and emits ONE canonical JSON line per scenario on stdout:

    sorted keys, compact separators — byte-comparable with the Sema port.

Provenance (upstream SHA, interpreter, dependency pins) goes to stderr only.

Scenarios (the wave-1 acceptance matrix):
  happy_path                   AUTO run, every phase passes, no macro loop.
  redrive_after_invalidation   review iterates once (2 in-graph targets); the
                               engine invalidates back to the earliest target
                               and re-drives; the second review approves.
  snapshot_restart_rehydrate   resume rehydration ON; segment 1 executes 7
                               phases (max_phases budget) recording a workspace
                               checkpoint per passed phase; a NEW RunService
                               (process-restart analog) rehydrates from the
                               recorded checkpoint and completes without
                               re-executing any committed phase.
  best_effort_budget_exhausted review ALWAYS iterates with max_loops=1: the
                               second iterate finds the budget exhausted and
                               the engine settles best-effort (review is
                               committed, packaging runs, the run COMPLETES).
  best_effort_no_target        review iterates naming targets absent from the
                               graph: no usable frontier exists and the engine
                               settles best-effort immediately.

Pinned upstream revision (verified against ``git rev-parse HEAD``):
    6ec748e25c00d89a2a66ff4d6228a0cb333c32c1

Oracle toolchain (recorded 2026-07-10, see the lane report):
    python 3.14.3 (uv venv from /opt/homebrew/bin/python3.14), pydantic 2.13.0,
    pydantic-settings 2.14.0, pyyaml 6.0.3, jinja2 3.1.6, structlog 25.5.0,
    pydantic-ai-slim 1.14.1.
"""

from __future__ import annotations

import argparse
import asyncio
import json
import os
import subprocess
import sys
from typing import Any

PINNED_SHA = "6ec748e25c00d89a2a66ff4d6228a0cb333c32c1"
DEFAULT_QUARKS_ROOT = "/Users/xpitfire/workspace/omegaXiv-v3/quarks"

SCENARIOS = (
    "happy_path",
    "redrive_after_invalidation",
    "snapshot_restart_rehydrate",
    "best_effort_budget_exhausted",
    "best_effort_no_target",
)

# The review fixture: two concrete in-graph loop targets (earliest wins) and a
# two-step fix plan. Mirrored verbatim by the Sema port's scripted provider.
REVIEW_SUMMARY = "The manuscript needs another revision pass."
FIX_PLAN = (
    "Add an ablation over the core hyperparameters.",
    "Add the missing baseline comparison to the experiments.",
)
IN_GRAPH_TARGETS = ("hypothesis_methodology", "experiment_design")
UNKNOWN_TARGETS = ("unknown_alpha", "unknown_beta")
SEGMENT_ONE_BUDGET = 7


def canonical(obj: Any) -> str:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True)


def fail(message: str):
    print(f"oracle error: {message}", file=sys.stderr)
    raise SystemExit(2)


def verify_upstream(root: str) -> str:
    if not os.path.isdir(root):
        fail(f"pinned upstream checkout not found at {root!r}")
    try:
        sha = subprocess.run(
            ["git", "-C", root, "rev-parse", "HEAD"],
            capture_output=True,
            text=True,
            check=True,
        ).stdout.strip()
    except (OSError, subprocess.CalledProcessError) as exc:
        fail(f"cannot resolve upstream HEAD: {exc}")
    if sha != PINNED_SHA:
        fail(f"upstream HEAD {sha} != pinned {PINNED_SHA}")
    return sha


def clear_quarks_env() -> None:
    for key in [k for k in os.environ if k.startswith("QUARKS_")]:
        del os.environ[key]


def read_loop_iterations(run) -> int:
    value = run.result_payload.get("_loop_iterations", 0)
    return value if isinstance(value, int) else 0


def read_completed(run) -> list[str]:
    value = run.result_payload.get("_completed_phases")
    return [str(item) for item in value] if isinstance(value, list) else []


class TraceRecorder:
    """Accumulates the canonical engine trace for one scenario.

    Owns every cross-restart counter (checkpoint ordinals, execution sequence,
    segment index) so a process-restart analog — a fresh RunService + registry
    over the same durable stores — keeps minting monotonic canonical ids.
    """

    def __init__(self, scenario: str, loop_budget: int) -> None:
        self.scenario = scenario
        self.loop_budget = loop_budget
        self.segment = 1
        self.executions: list[dict[str, Any]] = []
        self.invalidations: list[dict[str, Any]] = []
        self.iteration_contexts: list[dict[str, Any]] = []
        self.checkpoints: list[str] = []
        self.checkpoint_by_snapshot: dict[str, str] = {}
        self.rehydrations: list[dict[str, Any]] = []
        self.settle: dict[str, str] = {"kind": "none"}

    def record_execution(self, phase: str, iteration: int, verdict: str) -> None:
        self.executions.append(
            {
                "iteration": iteration,
                "phase": phase,
                "segment": self.segment,
                "seq": len(self.executions) + 1,
                "verdict": verdict,
            }
        )

    def record_checkpoint(self, last_passed: str) -> str:
        """Mint the next canonical checkpoint boundary; returns its snapshot id."""
        ordinal = len(self.checkpoints) + 1
        snapshot_id = f"ckpt-{ordinal}"
        self.checkpoints.append(f"{ordinal}@{last_passed}")
        self.checkpoint_by_snapshot[snapshot_id] = f"{ordinal}@{last_passed}"
        return snapshot_id

    def record_rehydration(self, snapshot_id: str) -> None:
        checkpoint = self.checkpoint_by_snapshot.get(snapshot_id, snapshot_id)
        self.rehydrations.append({"checkpoint": checkpoint, "segment": self.segment})

    def trace(self, status: str, loop_iterations: int, completed: list[str]) -> dict[str, Any]:
        return {
            "checkpoints": self.checkpoints,
            "completed_phases": completed,
            "executions": self.executions,
            "invalidations": self.invalidations,
            "iteration_contexts": self.iteration_contexts,
            "loop_budget": self.loop_budget,
            "loop_iterations": loop_iterations,
            "rehydrations": self.rehydrations,
            "scenario": self.scenario,
            "settle": self.settle,
            "status": status,
        }


class RecordingStepRuntime:
    """Wraps the pinned PhaseStepRuntime; records each execution (phase,
    iteration, segment, verdict) without altering behavior."""

    def __init__(self, recorder: TraceRecorder, inner) -> None:
        self._recorder = recorder
        self._inner = inner

    async def execute(self, node, run, **kwargs):
        result = await self._inner.execute(node, run, **kwargs)
        self._recorder.record_execution(
            str(node.node_id),
            read_loop_iterations(run),
            result.phase_result.verdict.status.value,
        )
        return result


class RecordingRunSandbox:
    """Snapshot-capable run-sandbox registry (mirrors upstream's own test fake).

    ``checkpoint`` reads the just-committed phase off the durable run store and
    records the canonical ``N@<last-passed-phase>`` boundary on the recorder
    (restart-stable ordinals); ``acquire`` records rehydration when the engine
    hands it a recorded resume snapshot.
    """

    def __init__(self, recorder: TraceRecorder, run_store) -> None:
        from app.ports.sandbox import SandboxCommandResult

        self._recorder = recorder
        self._run_store = run_store
        self._live: dict[str, object] = {}

        class _FakeSandbox:
            @property
            def workspace_root(self) -> str:
                return "workspaces/fake"

            async def exec(self, command):  # pragma: no cover - never invoked
                return SandboxCommandResult(exit_code=0)

            async def snapshot(self) -> str | None:
                return "snap-fake"

        self._sandbox_type = _FakeSandbox

    async def acquire(
        self, run_id, *, template_venue=None, resume_snapshot=None, force_rehydrate=False
    ):
        key = str(run_id)
        if resume_snapshot is not None:
            self._recorder.record_rehydration(resume_snapshot.snapshot_id)
        sandbox = self._live.get(key)
        if sandbox is None:
            sandbox = self._sandbox_type()
            self._live[key] = sandbox
        return sandbox

    async def checkpoint(self, run_id):
        from app.domain.ids import SandboxId
        from app.ports.sandbox import SandboxSnapshot

        run = await self._run_store.get(run_id)
        completed = read_completed(run) if run is not None else []
        last_passed = completed[-1] if completed else "?"
        snapshot_id = self._recorder.record_checkpoint(last_passed)
        return SandboxSnapshot(snapshot_id=snapshot_id, sandbox_id=SandboxId(str(run_id)))

    async def materialize(self, run_id):
        return None

    async def release(self, run_id):
        self._live.pop(str(run_id), None)
        return None


def build_stores(*, max_loops: int) -> dict:
    """The durable half of the composition (survives the restart analog)."""
    from app.adapters.harnesses.fake import FakeHarnessGateway
    from app.adapters.stores.in_memory.memory_stores import (
        InMemoryArtifactMetadataStore,
        InMemoryCostStore,
        InMemoryEventStore,
        InMemoryGraphStore,
        InMemoryPhaseRunStore,
        InMemoryPhaseStepStore,
        InMemoryReviewReportStore,
        InMemoryRunStore,
    )
    from app.adapters.stores.in_memory.transactions import InMemoryTransactionManager
    from app.application.adaptation.service import AdaptationService
    from app.application.artifacts.service import ArtifactBus
    from app.application.contracts.validator import ContractValidator
    from app.application.graphs.service import GraphTemplateService
    from app.application.phases.runtime import PhaseRuntime
    from app.application.phases.step_runtime import PhaseStepRuntime
    from app.application.phases.turn_parser import TurnResultParser
    from app.application.prompts.service import PromptService
    from tests.application.runs.conftest import (
        _REGISTRY,
        _SPECS,
        FakeClock,
        FakeIdGenerator,
        InMemoryBlobStore,
    )

    clock = FakeClock()
    ids = FakeIdGenerator()
    gateway = FakeHarnessGateway()
    phase_run_store = InMemoryPhaseRunStore()
    artifact_store = InMemoryArtifactMetadataStore()
    event_store = InMemoryEventStore()
    cost_store = InMemoryCostStore()
    phase_runtime = PhaseRuntime(
        gateway,
        PromptService(_REGISTRY, ids, clock=clock),
        ContractValidator(_REGISTRY, _SPECS),
        TurnResultParser(),
        _REGISTRY,
        phase_run_store=phase_run_store,
        artifact_store=artifact_store,
        event_store=event_store,
        cost_store=cost_store,
        clock=clock,
        id_generator=ids,
    )
    step_runtime = PhaseStepRuntime(
        phase_runtime,
        _REGISTRY,
        step_store=InMemoryPhaseStepStore(),
        event_store=event_store,
        clock=clock,
        id_generator=ids,
    )
    return {
        "clock": clock,
        "ids": ids,
        "gateway": gateway,
        "run_store": InMemoryRunStore(),
        "graph_store": InMemoryGraphStore(),
        "phase_run_store": phase_run_store,
        "transactions": InMemoryTransactionManager(),
        "review_report_store": InMemoryReviewReportStore(),
        "step_runtime": step_runtime,
        "artifact_bus": ArtifactBus(
            metadata_store=artifact_store,
            blob_store=InMemoryBlobStore(),
            clock=clock,
            id_generator=ids,
        ),
        "adaptation": AdaptationService(
            GraphTemplateService(_REGISTRY), profiles={"base": {"max_loops": max_loops}}
        ),
    }


def build_run_service(recorder: TraceRecorder, context: dict, *, rehydrate: bool):
    """Instantiate a recording SUBCLASS of the pinned upstream RunService.

    Every override calls the pinned implementation and only observes: this stays
    an execution of the upstream engine, with taps at the invalidation,
    iteration-context, and best-effort settle seams.
    """
    from app.application.runs.service import RunService

    run_sandbox = RecordingRunSandbox(recorder, context["run_store"]) if rehydrate else None
    step_runtime = RecordingStepRuntime(recorder, context["step_runtime"])

    class RecordingRunService(RunService):
        def _invalidate_from_frontier(self, run, scheduler, completed, frontier):  # type: ignore[override]
            kept = super()._invalidate_from_frontier(run, scheduler, completed, frontier)
            completed_now = [str(item) for item in completed]
            recorder.invalidations.append(
                {
                    "dropped": [p for p in completed_now if p not in kept],
                    "frontier": frontier,
                    "iteration": read_loop_iterations(run) + 1,
                    "kept": kept,
                }
            )
            return kept

        async def _build_iteration_context(  # type: ignore[override]
            self, run, output, targets, frontier, iteration_index
        ):
            dumped = await super()._build_iteration_context(
                run, output, targets, frontier, iteration_index
            )
            recorder.iteration_contexts.append(
                {
                    "fix_plan": list(dumped.get("fix_plan") or []),
                    "iteration": iteration_index,
                    "loop_reason": str(dumped.get("loop_reason") or ""),
                    "prior_output_phases": sorted((dumped.get("prior_outputs") or {}).keys()),
                    "resume_target_phase": str(dumped.get("resume_target_phase") or ""),
                    "targets": list(dumped.get("loop_targets") or []),
                }
            )
            return dumped

        async def _maybe_macro_iterate(self, run, scheduler, node, completed, output):  # type: ignore[override]
            redriven = await super()._maybe_macro_iterate(run, scheduler, node, completed, output)
            if redriven is None:
                budget = run.policies.stop.max_loops or 0
                iterations = read_loop_iterations(run)
                if budget <= 0 or iterations >= budget:
                    reason = "budget_exhausted"
                else:
                    reason = "no_usable_target"
                recorder.settle = {"kind": "best_effort", "reason": reason}
            return redriven

    return RecordingRunService(
        context["adaptation"],
        step_runtime,
        run_store=context["run_store"],
        graph_store=context["graph_store"],
        phase_run_store=context["phase_run_store"],
        transactions=context["transactions"],
        clock=context["clock"],
        id_generator=context["ids"],
        artifact_bus=context["artifact_bus"],
        review_report_store=context["review_report_store"],
        run_sandbox=run_sandbox,
    )


def review_message(decision_targets: tuple[str, ...] | None) -> str:
    """A contract-passing review_feedback body (iterate when targets are given).

    Starts from the SAME contract-passing base upstream's own conftest builds
    (checklist + required review_report artifact + met semantic expectations)
    and patches only the decision payload — the frozen validation spec at the
    pinned SHA requires those layers even for an iterate review.
    """
    from tests.application.runs.conftest import passing_message_for

    base = passing_message_for("review_feedback")
    if decision_targets is None:
        return base
    body = json.loads(base)
    body["payload"] = dict(body.get("payload") or {})
    body["payload"].update(
        {
            "decision": "iterate",
            "review_summary": REVIEW_SUMMARY,
            "major_weaknesses": [
                "The methodology lacks an ablation over the core hyperparameters.",
                "The experiments omit a baseline comparison.",
            ],
            "issues": [
                "Missing ablation study.",
                "Missing baseline comparison.",
            ],
            "loop_targets": list(decision_targets),
            "fix_plan": list(FIX_PLAN),
        }
    )
    return json.dumps(body)


def script_review(gateway, run_id: str, turns: list[str], repeat_last: bool) -> None:
    from app.adapters.harnesses.fake import ScriptedTurn, TurnScript

    gateway.register_script(
        f"{run_id}:review_feedback:execute",
        TurnScript(
            turns=tuple(ScriptedTurn(message=message) for message in turns),
            repeat_last=repeat_last,
        ),
    )


async def drive_scenario(scenario: str) -> dict[str, Any]:
    from app.application.runs.service import CreateRunRequest
    from app.domain.ids import RunId
    from app.domain.runs.policies import AutonomyMode
    from tests.application.runs.conftest import script_full_run

    clear_quarks_env()
    max_loops = {
        "happy_path": 0,
        "redrive_after_invalidation": 3,
        "snapshot_restart_rehydrate": 0,
        "best_effort_budget_exhausted": 1,
        "best_effort_no_target": 3,
    }[scenario]
    recorder = TraceRecorder(scenario, max_loops)
    rehydrate = scenario == "snapshot_restart_rehydrate"
    if rehydrate:
        os.environ["QUARKS_RESUME_REHYDRATION"] = "1"

    context = build_stores(max_loops=max_loops)
    run_service = build_run_service(recorder, context, rehydrate=rehydrate)
    gateway = context["gateway"]

    run_id = f"run-{scenario.replace('_', '-')}"
    created = await run_service.create_run(
        CreateRunRequest(
            request_text=f"{scenario} study", run_id=run_id, autonomy=AutonomyMode.AUTO
        )
    )
    assert str(created.run_id) == run_id
    script_full_run(gateway, run_id)
    if scenario == "redrive_after_invalidation":
        script_review(
            gateway,
            run_id,
            [review_message(IN_GRAPH_TARGETS), review_message(None)],
            repeat_last=True,
        )
    elif scenario == "best_effort_budget_exhausted":
        script_review(gateway, run_id, [review_message(IN_GRAPH_TARGETS)], repeat_last=True)
    elif scenario == "best_effort_no_target":
        script_review(gateway, run_id, [review_message(UNKNOWN_TARGETS)], repeat_last=True)

    if rehydrate:
        run = await run_service.run_to_completion(RunId(run_id), max_phases=SEGMENT_ONE_BUDGET)
        if run.status.value != "running":
            fail(f"segment 1 should stay running, got {run.status.value}")
        # Process-restart analog: a FRESH RunService + FRESH registry over the SAME
        # durable stores. The recorded checkpoint pointer must drive rehydration.
        recorder.segment = 2
        restarted = build_run_service(recorder, context, rehydrate=True)
        run = await restarted.run_to_completion(RunId(run_id))
    else:
        run = await run_service.run_to_completion(RunId(run_id))

    return recorder.trace(run.status.value, read_loop_iterations(run), read_completed(run))


def emit_provenance(sha: str) -> None:
    import importlib.metadata as md

    pins = {
        name: md.version(name)
        for name in (
            "pydantic",
            "pydantic-settings",
            "pyyaml",
            "jinja2",
            "structlog",
            "pydantic-ai-slim",
        )
    }
    print(
        canonical(
            {
                "engine": "quarks-upstream",
                "pins": pins,
                "python": sys.version.split()[0],
                "sha": sha,
            }
        ),
        file=sys.stderr,
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--quarks-root",
        default=os.environ.get("QUARKS_UPSTREAM_DIR", DEFAULT_QUARKS_ROOT),
    )
    parser.add_argument("--scenario", default="all", choices=("all", *SCENARIOS))
    args = parser.parse_args()

    sha = verify_upstream(args.quarks_root)
    sys.path.insert(0, args.quarks_root)
    emit_provenance(sha)

    names = SCENARIOS if args.scenario == "all" else (args.scenario,)
    for name in names:
        trace = asyncio.run(drive_scenario(name))
        print(canonical(trace))


if __name__ == "__main__":
    main()
