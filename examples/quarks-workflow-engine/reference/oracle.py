"""Standalone behavioral model for the bounded Sema Quarks-shaped slice.

It records a pinned revision as provenance but does not import or execute the
Quarks service. Its fail-closed terminal states deliberately differ from the
upstream best-effort settle behavior.
"""

import argparse
from dataclasses import dataclass, replace

QUARKS_REVISION = "6ec748e25c00d89a2a66ff4d6228a0cb333c32c1"
GRAPH_ORDER = ("generate", "review", "repair", "checkpoint")


@dataclass(frozen=True)
class Review:
    decision: str
    targets: tuple[str, ...]
    fix_plan: tuple[str, ...]


@dataclass(frozen=True)
class Workflow:
    phase: str
    draft: str
    revision: int
    iterations: int
    max_loops: int
    repair_target: str
    fix_plan: tuple[str, ...]
    checkpoints: tuple[str, ...]
    events: tuple[str, ...]


def event(events: tuple[str, ...], text: str) -> tuple[str, ...]:
    return (*events, f"{len(events) + 1}|{text}")


def earliest_target(targets: tuple[str, ...]) -> str:
    return next((node for node in GRAPH_ORDER if node in targets), "")


def review(revision: int, invalid_target: bool) -> Review:
    if revision >= 2:
        return Review("approve", (), ())
    targets = ("ghost",) if invalid_target else ("checkpoint", "repair")
    return Review("iterate", targets, ("add evidence",))


def step(flow: Workflow, invalid_target: bool) -> Workflow:
    if flow.phase == "generate":
        return replace(
            flow,
            phase="review",
            draft="draft:v0",
            events=event(flow.events, "generate|draft:v0"),
        )
    if flow.phase == "review":
        verdict = review(flow.revision, invalid_target)
        if verdict.decision == "approve":
            return replace(
                flow,
                phase="approved",
                events=event(flow.events, f"review|approve|v{flow.revision}"),
            )
        target = earliest_target(verdict.targets)
        if not target:
            return replace(
                flow,
                phase="failed",
                events=event(flow.events, "review|invalid_target|ghost"),
            )
        if flow.iterations >= flow.max_loops:
            return replace(
                flow,
                phase="budget_exhausted",
                events=event(
                    flow.events, f"review|budget_exhausted|v{flow.revision}"
                ),
            )
        return replace(
            flow,
            phase=target,
            repair_target=target,
            fix_plan=verdict.fix_plan,
            events=event(flow.events, f"review|iterate|frontier={target}"),
        )
    if flow.phase == "repair":
        revision = flow.revision + 1
        return replace(
            flow,
            phase="checkpoint",
            draft=f"draft:v{revision}",
            revision=revision,
            iterations=flow.iterations + 1,
            events=event(flow.events, f"repair|draft:v{revision}|fix=add evidence"),
        )
    if flow.phase == "checkpoint":
        checkpoint = f"cp{flow.iterations}@v{flow.revision}"
        return replace(
            flow,
            phase="review",
            checkpoints=(*flow.checkpoints, checkpoint),
            events=event(flow.events, f"checkpoint|{checkpoint}"),
        )
    return flow


def terminal(flow: Workflow) -> bool:
    return flow.phase in {"approved", "budget_exhausted", "failed"}


def run_workflow(max_loops: int, invalid_target: bool = False) -> Workflow:
    if not 0 <= max_loops <= 8:
        raise ValueError("max_loops must be in 0..8")
    flow = Workflow("generate", "", 0, 0, max_loops, "", (), (), ())
    for _ in range(3 * max_loops + 2):
        flow = step(flow, invalid_target)
        if terminal(flow):
            return flow
    raise AssertionError("bounded workflow did not reach a terminal state")


def render(flow: Workflow) -> str:
    checkpoints = ",".join(flow.checkpoints) or "none"
    return "\n".join(
        (
            *flow.events,
            f"status={flow.phase}",
            f"loops={flow.iterations}/{flow.max_loops}",
            f"checkpoints={checkpoints}",
        )
    )


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--max-loops", type=int, default=2)
    parser.add_argument("--invalid-target", action="store_true")
    args = parser.parse_args()
    assert QUARKS_REVISION == "6ec748e25c00d89a2a66ff4d6228a0cb333c32c1"
    print(render(run_workflow(args.max_loops, args.invalid_target)))


if __name__ == "__main__":
    main()
