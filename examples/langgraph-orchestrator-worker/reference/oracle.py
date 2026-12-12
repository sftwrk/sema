"""Pinned LangGraph parity oracle for the Sema orchestrator-worker example.

This oracle IMPORTS AND EXECUTES the pinned upstream runtime — it is not a
behavioral model. It builds a real `StateGraph` with reducer-backed state
(`Annotated[list, operator.add]`), dynamic worker dispatch via `Send`,
`InMemorySaver` checkpoint persistence, node-level caching, a worker that
fails once and succeeds on retry (`RetryPolicy`) with the failed write rolled
back, a typed approval `interrupt()` + `Command(resume=...)` flow, replay from
a historical checkpoint, and fork-with-modified-plan downstream re-execution
(`get_state_history` + `update_state`).

Pinned versions (installed with `pip install <pkg>==<ver>` into the repo venv):
    langgraph==1.2.14
    langchain-core==1.4.9
    (transitive: langgraph-checkpoint==4.1.1, langgraph-prebuilt==1.1.0,
     langgraph-sdk==0.4.2)

Deterministic fixture: workers are pure functions of their `Send` payload; no
network, no LLM, no timers (retry interval 0, jitter off). Canonical JSON goes
to stdout: per scenario the final state, ordered canonical events, counters,
and normalized framework step records (task ids -> t0.., checkpoint ids ->
c0.., timestamps dropped).

A run that cannot import the pinned upstream MUST fail (exit nonzero); there
is deliberately no skip path in this oracle.
"""

from __future__ import annotations

import json
import operator
import platform
import sys
import time
from importlib.metadata import version
from typing import Annotated, Any, TypedDict

from langchain_core.runnables import RunnableConfig
from langgraph.cache.memory import InMemoryCache
from langgraph.checkpoint.memory import InMemorySaver
from langgraph.graph import END, START, StateGraph
from langgraph.types import CachePolicy, Command, RetryPolicy, Send, interrupt

PINNED = {"langgraph": "1.2.14", "langchain-core": "1.4.9"}
TOPIC = "Reliable agent workflows"
APPROVAL_NOTE = "ship it"
FLAKY_INDEX = 1  # the second planned section fails exactly once in retry runs


def plan_sections(topic: str, count: int) -> list[str]:
    """Mirror of the Sema `plan_sections` planner, byte for byte."""
    if count == 3:
        return ["Context: " + topic, "Methods: " + topic, "Risks: " + topic]
    return ["Part " + str(index) + ": " + topic for index in range(count)]


def draft(section: str) -> str:
    """Mirror of the Sema scripted executor transform."""
    return "drafted:" + section


class FlakyWorker(Exception):
    """Typed first-attempt failure for the retry scenario."""


class ReportState(TypedDict, total=False):
    topic: str
    count: int
    fail_once: bool
    require_approval: bool
    plan: list[str]
    sections: Annotated[list[dict[str, Any]], operator.add]
    approval: Any


class Registry:
    """Observes actual worker-function executions (the model seam)."""

    def __init__(self) -> None:
        self.attempts: dict[int, int] = {}
        self.executed: list[dict[str, int]] = []
        self.failed: list[dict[str, int]] = []

    def record(self, index: int, fail_once: bool) -> None:
        attempt = self.attempts.get(index, 0) + 1
        self.attempts[index] = attempt
        if fail_once and index == FLAKY_INDEX and attempt == 1:
            self.failed.append({"section": index, "attempt": attempt})
            raise FlakyWorker(f"section {index} failed on attempt {attempt}")
        self.executed.append({"section": index, "attempt": attempt})


REGISTRY = Registry()


def plan_node(state: ReportState) -> dict[str, Any]:
    return {"plan": plan_sections(state["topic"], state["count"])}


def dispatch(state: ReportState) -> list[Send]:
    return [
        Send(
            "worker",
            {"section": section, "index": index, "fail_once": state["fail_once"]},
        )
        for index, section in enumerate(state["plan"])
    ]


def worker_node(payload: dict[str, Any]) -> dict[str, Any]:
    REGISTRY.record(payload["index"], payload["fail_once"])
    return {
        "sections": [{"index": payload["index"], "text": draft(payload["section"])}]
    }


def join_node(state: ReportState) -> dict[str, Any]:
    if len(state["sections"]) != len(state["plan"]):
        raise AssertionError("join reached with incomplete sections")
    return {}


def gate_node(state: ReportState) -> dict[str, Any]:
    if not state.get("require_approval", False):
        return {}
    decision = interrupt(
        {"summary": "approve " + str(len(state["sections"])) + " sections"}
    )
    return {"approval": decision}


def build_graph():
    builder = StateGraph(ReportState)
    builder.add_node("plan", plan_node)
    builder.add_node(
        "worker",
        worker_node,
        retry_policy=RetryPolicy(
            max_attempts=3,
            retry_on=FlakyWorker,
            initial_interval=0.0,
            backoff_factor=1.0,
            jitter=False,
        ),
        cache_policy=CachePolicy(ttl=None),
    )
    builder.add_node("join", join_node, defer=True)
    builder.add_node("gate", gate_node)
    builder.add_edge(START, "plan")
    builder.add_conditional_edges("plan", dispatch, ["worker"])
    builder.add_edge("worker", "join")
    builder.add_edge("join", "gate")
    builder.add_edge("gate", END)
    return builder.compile(checkpointer=InMemorySaver(), cache=InMemoryCache())


def canonical_final(values: ReportState) -> dict[str, Any]:
    sections = sorted(values.get("sections", []), key=lambda entry: entry["index"])
    approval = values.get("approval")
    return {
        "topic": values["topic"],
        "plan": values.get("plan", []),
        "sections": [entry["text"] for entry in sections],
        "approval": approval,
    }


def canonical_events(
    plan_count: int,
    executed: list[dict[str, int]],
    failed: list[dict[str, int]],
    reused_sections: list[int],
    approval: str | None = None,
    approval_summary: str | None = None,
) -> list[dict[str, Any]]:
    events: list[dict[str, Any]] = [{"phase": "plan", "count": plan_count}]
    worker_events = [
        {"phase": "worker", "section": entry["section"], "outcome": "failed",
         "attempt": entry["attempt"]}
        for entry in failed
    ]
    worker_events += [
        {"phase": "worker", "section": entry["section"], "outcome": "executed",
         "attempt": entry["attempt"]}
        for entry in executed
    ]
    worker_events += [
        # "reused": a worker result reused without re-execution — via the node
        # cache (replay/fork) or the checkpoint (resume). Sema's memo hits map
        # to the same canonical outcome.
        {"phase": "worker", "section": index, "outcome": "reused", "attempt": 0}
        for index in reused_sections
    ]
    worker_events.sort(key=lambda event: (event["section"], event["attempt"]))
    events += worker_events
    events.append({"phase": "join", "count": plan_count})
    if approval is not None:
        entry: dict[str, Any] = {"phase": "approval", "action": approval}
        if approval_summary is not None:
            entry["summary"] = approval_summary
        events.append(entry)
    return events


def normalize_writes(value: Any) -> Any:
    """Stable write payloads: section lists sorted by index, dicts by key."""
    if isinstance(value, dict):
        return {key: normalize_writes(value[key]) for key in sorted(value)}
    if isinstance(value, list):
        if value and all(
            isinstance(entry, dict) and "index" in entry for entry in value
        ):
            value = sorted(value, key=lambda entry: entry["index"])
        return [normalize_writes(entry) for entry in value]
    return value


def normalize_debug_events(events: list[dict[str, Any]]) -> dict[str, Any]:
    """Framework step records: node, task id, writes, checkpoint ordinals.

    Task ordinals follow schedule order (deterministic `Send` order); result
    records are re-ordered by (step, task ordinal) because completion order of
    concurrent workers is not part of the contract. Timestamps are dropped.
    """
    task_ids: dict[str, str] = {}
    checkpoint_ids: dict[str, str] = {}
    records: list[dict[str, Any]] = []
    counts: dict[str, int] = {}

    def task_ordinal(raw: str) -> str:
        return task_ids.setdefault(raw, f"t{len(task_ids)}")

    def checkpoint_ordinal(raw: str) -> str:
        return checkpoint_ids.setdefault(raw, f"c{len(checkpoint_ids)}")

    for event in events:
        kind = event["type"]
        counts[kind] = counts.get(kind, 0) + 1
        payload = event.get("payload", {})
        if kind == "checkpoint":
            config = payload.get("config") or {}
            raw = (config.get("configurable") or {}).get("checkpoint_id", "")
            pending: dict[str, int] = {}
            for node in payload.get("next") or []:
                pending[node] = pending.get(node, 0) + 1
            records.append(
                {
                    "type": "checkpoint",
                    "step": event.get("step"),
                    "checkpoint": checkpoint_ordinal(raw) if raw else None,
                    "next": pending,
                }
            )
        elif kind == "task":
            records.append(
                {
                    "type": "task",
                    "step": event.get("step"),
                    "task": task_ordinal(payload["id"]),
                    "node": payload.get("name"),
                }
            )
        elif kind == "task_result":
            record = {
                "type": "task_result",
                "step": event.get("step"),
                "task": task_ordinal(payload["id"]),
                "node": payload.get("name"),
                "writes": normalize_writes(payload.get("result") or {}),
                "interrupts": len(payload.get("interrupts") or []),
            }
            if payload.get("error") is not None:
                record["error"] = str(payload["error"])
            records.append(record)

    rank = {"task": 0, "task_result": 1, "checkpoint": 2}
    records.sort(
        key=lambda record: (
            record["step"],
            rank[record["type"]],
            int(record.get("task", "t0")[1:]) if "task" in record else -1,
        )
    )
    return {"counts": counts, "records": records}


def counters(executed: int, reused: int, failed: int) -> dict[str, int]:
    return {
        "executed": executed,
        "reused": reused,
        "failed": failed,
        "model_calls": executed + failed,
    }


def reset_registry() -> tuple[list[dict[str, int]], list[dict[str, int]]]:
    executed, failed = REGISTRY.executed[:], REGISTRY.failed[:]
    REGISTRY.attempts.clear()
    REGISTRY.executed.clear()
    REGISTRY.failed.clear()
    return executed, failed


def stream_run(
    graph,
    payload: Any,
    config: RunnableConfig,
    read_config: RunnableConfig | None = None,
) -> tuple[list[dict[str, Any]], ReportState]:
    events = list(graph.stream(payload, config, stream_mode="debug"))
    return events, graph.get_state(read_config or config).values


def run_fanout(
    graph, count: int, thread: str
) -> tuple[dict[str, Any], RunnableConfig]:
    config: RunnableConfig = {"configurable": {"thread_id": thread}}
    started = time.perf_counter()
    events, values = stream_run(
        graph,
        {
            "topic": TOPIC,
            "count": count,
            "fail_once": False,
            "require_approval": False,
            "sections": [],
            "approval": None,
        },
        config,
    )
    wall_ms = (time.perf_counter() - started) * 1000.0
    executed, failed = reset_registry()
    assert not failed, "fan-out workers must not fail"
    assert len(executed) == count, "every worker executes exactly once"
    scenario = {
        "final": canonical_final(values),
        "events": canonical_events(count, executed, failed, []),
        "counters": counters(len(executed), 0, len(failed)),
        "framework": normalize_debug_events(events),
        "wall_ms": round(wall_ms, 3),
    }
    return scenario, config


def run_retry(graph) -> dict[str, Any]:
    config: RunnableConfig = {"configurable": {"thread_id": "retry_rollback"}}
    started = time.perf_counter()
    events, values = stream_run(
        graph,
        {
            "topic": TOPIC,
            "count": 3,
            "fail_once": True,
            "require_approval": False,
            "sections": [],
            "approval": None,
        },
        config,
    )
    wall_ms = (time.perf_counter() - started) * 1000.0
    executed, failed = reset_registry()
    assert len(failed) == 1 and failed[0] == {
        "section": FLAKY_INDEX,
        "attempt": 1,
    }, "flaky worker fails exactly once"
    assert {"section": FLAKY_INDEX, "attempt": 2} in executed, "retry succeeded"
    # Rollback evidence at the persistence layer: no checkpoint ever holds a
    # write from the failed attempt (exactly one entry per section, ever).
    for snapshot in graph.get_state_history(config):
        sections = snapshot.values.get("sections", [])
        indexes = [entry["index"] for entry in sections]
        assert len(indexes) == len(set(indexes)), "failed write leaked"
    return {
        "final": canonical_final(values),
        "events": canonical_events(3, executed, failed, []),
        "counters": counters(len(executed), 0, len(failed)),
        "framework": normalize_debug_events(events),
        "wall_ms": round(wall_ms, 3),
    }


def run_approval(graph) -> tuple[dict[str, Any], dict[str, Any]]:
    config: RunnableConfig = {"configurable": {"thread_id": "approval"}}
    started = time.perf_counter()
    request_events, _ = stream_run(
        graph,
        {
            "topic": TOPIC,
            "count": 3,
            "fail_once": False,
            "require_approval": True,
            "sections": [],
            "approval": None,
        },
        config,
    )
    request_ms = (time.perf_counter() - started) * 1000.0
    executed, failed = reset_registry()
    interrupted = [
        event
        for event in request_events
        if event["type"] == "task_result" and event["payload"].get("interrupts")
    ]
    assert len(interrupted) == 1, "exactly one approval interrupt"
    assert interrupted[0]["payload"]["name"] == "gate"
    payload = interrupted[0]["payload"]["interrupts"][0]["value"]
    snapshot = graph.get_state(config)
    assert snapshot.next == ("gate",), "run is parked on the approval gate"
    pending = canonical_final(snapshot.values)
    pending["approval"] = "pending"
    request = {
        "final": pending,
        "events": canonical_events(
            3, executed, failed, [], "requested", payload["summary"]
        ),
        "counters": counters(len(executed), 0, len(failed)),
        "interrupt_payload": payload,
        "framework": normalize_debug_events(request_events),
        "wall_ms": round(request_ms, 3),
    }

    started = time.perf_counter()
    resume_events, values = stream_run(
        graph, Command(resume={"approved": True, "note": APPROVAL_NOTE}), config
    )
    resume_ms = (time.perf_counter() - started) * 1000.0
    executed, failed = reset_registry()
    assert not executed and not failed, "resume re-runs no workers"
    assert values["approval"] == {"approved": True, "note": APPROVAL_NOTE}
    resume = {
        "final": canonical_final(values),
        "events": canonical_events(
            3, [], [], [0, 1, 2], "resumed", payload["summary"]
        ),
        "counters": counters(0, 3, 0),
        "framework": normalize_debug_events(resume_events),
        "wall_ms": round(resume_ms, 3),
    }
    return request, resume


def post_plan_checkpoint(graph, config: RunnableConfig):
    """Oldest checkpoint whose pending tasks are exactly the worker fan-out."""
    snapshots = [
        snapshot
        for snapshot in graph.get_state_history(config)
        if snapshot.next and all(node == "worker" for node in snapshot.next)
    ]
    assert snapshots, "history contains the post-plan checkpoint"
    return snapshots[-1]


def run_replay(graph, config: RunnableConfig, base: dict[str, Any]) -> dict[str, Any]:
    snapshot = post_plan_checkpoint(graph, config)
    started = time.perf_counter()
    events, values = stream_run(graph, None, snapshot.config, config)
    wall_ms = (time.perf_counter() - started) * 1000.0
    executed, failed = reset_registry()
    assert not executed and not failed, "replay is served from the node cache"
    assert canonical_final(values) == base["final"], "replay reproduces the run"
    return {
        "final": canonical_final(values),
        "events": canonical_events(3, [], [], [0, 1, 2]),
        "counters": counters(0, 3, 0),
        "framework": normalize_debug_events(events),
        "wall_ms": round(wall_ms, 3),
    }


def run_fork(graph, config: RunnableConfig) -> dict[str, Any]:
    snapshot = post_plan_checkpoint(graph, config)
    modified = list(snapshot.values["plan"])
    modified[FLAKY_INDEX] = "Results: " + TOPIC
    forked = graph.update_state(
        snapshot.config, {"plan": modified, "sections": []}, as_node="plan"
    )
    started = time.perf_counter()
    events, values = stream_run(graph, None, forked, config)
    wall_ms = (time.perf_counter() - started) * 1000.0
    executed, failed = reset_registry()
    assert not failed, "fork re-execution does not fail"
    assert [entry["section"] for entry in executed] == [FLAKY_INDEX], (
        "only the modified section re-executes; unchanged workers hit the cache"
    )
    return {
        "final": canonical_final(values),
        "events": canonical_events(3, executed, failed, [0, 2]),
        "counters": counters(len(executed), 2, len(failed)),
        "framework": normalize_debug_events(events),
        "wall_ms": round(wall_ms, 3),
    }


def main() -> None:
    installed = {name: version(name) for name in PINNED}
    if installed != PINNED:
        raise SystemExit(f"pinned oracle mismatch: {installed} != {PINNED}")

    scenarios: dict[str, Any] = {}
    for count in (1, 3, 16, 64):
        graph = build_graph()
        scenario, config = run_fanout(graph, count, f"fanout_{count}")
        scenarios[f"fanout_{count}"] = scenario
        if count == 3:
            base_graph, base_config = graph, config

    scenarios["retry_rollback"] = run_retry(build_graph())
    request, resume = run_approval(build_graph())
    scenarios["approval_request"] = request
    scenarios["approval_resume"] = resume
    scenarios["replay"] = run_replay(
        base_graph, base_config, scenarios["fanout_3"]
    )
    scenarios["fork_selective"] = run_fork(base_graph, base_config)

    print(
        json.dumps(
            {
                "oracle": {
                    "framework": "langgraph",
                    "executes_langgraph": True,
                    "langgraph": installed["langgraph"],
                    "langchain_core": installed["langchain-core"],
                    "langgraph_checkpoint": version("langgraph-checkpoint"),
                    "python": platform.python_version(),
                },
                "scenarios": scenarios,
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    sys.exit(main())
