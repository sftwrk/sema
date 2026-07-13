"""Pinned real-AutoGen oracle for the bounded arithmetic-agent parity lane."""

from __future__ import annotations

import asyncio
import json
import sys
from dataclasses import dataclass
from enum import Enum
from importlib.metadata import PackageNotFoundError, version
from pathlib import Path
from typing import Any, Sequence

PIN = "0.7.5"
PACKAGES = ("autogen-agentchat", "autogen-core", "autogen-ext")
CASES = ((7, 3), (-7, 3), (7, -3), (-7, -3), (0, 5), (5, 0))
MAX_MESSAGES = 3
MAX_TURNS = 2


class OutcomeKind(str, Enum):
    SUCCESS = "ok"
    FAILURE = "error"


@dataclass(frozen=True)
class Outcome:
    kind: OutcomeKind
    value: int | None = None
    error: str | None = None

    def __post_init__(self) -> None:
        assert (self.kind is OutcomeKind.SUCCESS) == (self.value is not None)
        assert (self.kind is OutcomeKind.FAILURE) == (self.error is not None)


def fail(message: str) -> None:
    print(f"oracle error: {message}", file=sys.stderr)
    raise SystemExit(2)


try:
    VERSIONS = {package: version(package) for package in PACKAGES}
except PackageNotFoundError as error:
    fail(f"pinned AutoGen packages unavailable: {error}")
if set(VERSIONS.values()) != {PIN}:
    fail(f"pinned oracle mismatch: expected {PIN}, got {VERSIONS}")

from autogen_agentchat.agents import AssistantAgent  # noqa: E402
from autogen_agentchat.conditions import MaxMessageTermination, TextMentionTermination  # noqa: E402
from autogen_agentchat.teams import SelectorGroupChat  # noqa: E402
from autogen_ext.models.replay import ReplayChatCompletionClient  # noqa: E402

for module in (AssistantAgent, SelectorGroupChat, ReplayChatCompletionClient):
    module_path = Path(sys.modules[module.__module__].__file__ or "").resolve()
    if "site-packages" not in module_path.parts:
        fail(f"AutoGen import is not an installed upstream package: {module_path}")


def content(kind: str, outcome: Outcome) -> str:
    detail = outcome.value if outcome.kind is OutcomeKind.SUCCESS else outcome.error
    suffix = ":TERMINATE" if kind == "final" else ""
    return f"{kind}:{outcome.kind.value}:{detail}{suffix}"


def answer(lhs: int, rhs: int) -> Outcome:
    if rhs == 0:
        return Outcome(OutcomeKind.FAILURE, error="ZeroDivisionError")
    return Outcome(OutcomeKind.SUCCESS, value=lhs // rhs)


def selector(messages: Sequence[Any]) -> str:
    source = messages[-1].source
    if source == "user":
        return "solver"
    if source == "solver":
        return "verifier"
    fail(f"scripted selector reached unexpected source {source!r}")


def build_team(
    lhs: int, rhs: int, *, midpoint: bool = False
) -> tuple[SelectorGroupChat, list[ReplayChatCompletionClient]]:
    outcome = answer(lhs, rhs)
    clients = [
        ReplayChatCompletionClient([content("candidate", outcome)]),
        ReplayChatCompletionClient([content("final", outcome)]),
        ReplayChatCompletionClient(["solver"]),
    ]
    agents = [
        AssistantAgent("solver", clients[0], description="Compute exact Python floor division."),
        AssistantAgent("verifier", clients[1], description="Verify the typed arithmetic outcome."),
    ]
    termination = (
        MaxMessageTermination(max_messages=2)
        if midpoint
        else TextMentionTermination("TERMINATE")
        | MaxMessageTermination(max_messages=MAX_MESSAGES)
    )
    team = SelectorGroupChat(
        agents,
        model_client=clients[2],
        selector_func=selector,
        termination_condition=termination,
        max_turns=MAX_TURNS,
    )
    return team, clients


def event(message: Any, ordinal: int) -> dict[str, Any]:
    return {
        "ordinal": ordinal,
        "source": message.source,
        "kind": type(message).__name__,
        "content": str(message.content),
    }


def events(messages: Sequence[Any], start: int = 0) -> list[dict[str, Any]]:
    return [event(message, start + index) for index, message in enumerate(messages)]


def stop_kind(reason: str | None) -> str:
    text = reason or ""
    if "TERMINATE" in text:
        return "text_mention"
    if "Maximum number of messages" in text:
        return "max_messages"
    fail(f"unexpected AutoGen stop reason: {reason!r}")


def final_result(outcome: Outcome) -> dict[str, Any]:
    return {"status": outcome.kind.value, "value": outcome.value, "error": outcome.error}


def client_calls(clients: Sequence[ReplayChatCompletionClient]) -> int:
    return sum(len(client.create_calls) for client in clients)


def run_view(
    messages: Sequence[Any], stop_reason: str | None, result: dict[str, Any], model_calls: int
) -> dict[str, Any]:
    view = {
        "events": events(messages),
        "final": result,
        "stop_reason": stop_kind(stop_reason),
        "message_count": len(messages),
        "model_calls": model_calls,
    }
    assert view["message_count"] <= MAX_MESSAGES
    return view


async def run_case(lhs: int, rhs: int) -> dict[str, Any]:
    result = final_result(answer(lhs, rhs))
    task = f"floor_div {lhs} {rhs}"

    full_team, full_clients = build_team(lhs, rhs)
    full_task = await full_team.run(task=task)
    full = run_view(full_task.messages, full_task.stop_reason, result, client_calls(full_clients))
    assert full["stop_reason"] == "text_mention"
    assert full["model_calls"] == 2

    midpoint_team, midpoint_clients = build_team(lhs, rhs, midpoint=True)
    midpoint_task = await midpoint_team.run(task=task)
    midpoint_stop = stop_kind(midpoint_task.stop_reason)
    assert midpoint_stop == "max_messages"
    assert len(midpoint_task.messages) == 2
    saved = json.loads(json.dumps(await midpoint_team.save_state()))

    resumed_team, resumed_clients = build_team(lhs, rhs)
    await resumed_team.load_state(saved)
    resumed_task = await resumed_team.run()
    combined = [*midpoint_task.messages, *resumed_task.messages]
    resumed_calls = client_calls(midpoint_clients) + client_calls(resumed_clients)
    resumed = run_view(combined, resumed_task.stop_reason, result, resumed_calls)

    await full_team.reset()
    for client in full_clients:
        client.reset()
    calls_before_reset = client_calls(full_clients)
    reset_task = await full_team.run(task=task)
    reset_calls = client_calls(full_clients) - calls_before_reset
    reset = run_view(reset_task.messages, reset_task.stop_reason, result, reset_calls)

    save_load_equal = full == resumed
    reset_equal = full == reset
    assert [item["source"] for item in full["events"]] == ["user", "solver", "verifier"]
    prior = {(message.source, str(message.content)) for message in midpoint_task.messages}
    duplicate_count = sum(
        (message.source, str(message.content)) in prior for message in resumed_task.messages
    )
    assert save_load_equal and reset_equal and duplicate_count == 0
    return {
        "id": f"{lhs}//{rhs}",
        "input": {"lhs": lhs, "rhs": rhs},
        "uninterrupted": full,
        "resumed": resumed,
        "reset": reset,
        "midpoint_stop_reason": midpoint_stop,
        "midpoint_message_count": len(midpoint_task.messages),
        "resume_duplicate_count": duplicate_count,
        "save_load_equal": save_load_equal,
        "reset_equal": reset_equal,
    }


async def main() -> None:
    cases = [await run_case(lhs, rhs) for lhs, rhs in CASES]
    print(
        json.dumps(
            {
                "schema": "autogen-arithmetic-parity/v1",
                "executes_autogen": True,
                "versions": VERSIONS,
                "cases": cases,
            },
            ensure_ascii=True,
            separators=(",", ":"),
        )
    )


if __name__ == "__main__":
    asyncio.run(main())
