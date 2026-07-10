"""Deterministic Python oracle for the Sema shell world model."""

from dataclasses import dataclass, replace


@dataclass(frozen=True)
class World:
    cwd: str = "/root"
    phase: int = 0
    steps: int = 0

    def __post_init__(self) -> None:
        assert 0 <= self.phase <= 5 and self.steps >= 0
        assert self.phase < 2 or self.cwd == "/root/workspace"
        assert self.phase >= 2 or self.cwd == "/root"


@dataclass(frozen=True)
class Transition:
    world: World
    command: str
    output: str
    valid: bool
    changed: bool


def advanced(world: World, **changes: object) -> World:
    return replace(world, **changes, steps=world.steps + 1)


def reject(world: World, command: str, reason: str) -> Transition:
    return Transition(advanced(world), command, reason, False, False)


def apply_action(world: World, command: str) -> Transition:
    assert command
    if world.phase == 5:
        if command == "pwd":
            return Transition(world, command, "fixed point: goal already satisfied", True, False)
        if command == "rm -rf /":
            return Transition(world, command, "blocked: high-risk command", False, False)
        return Transition(world, command, f"invalid at fixed point: {command}", False, False)
    if command == "pwd":
        return Transition(advanced(world), command, world.cwd, True, False)
    if command == "ls":
        listing = "README.txt\nworkspace" if world.cwd == "/root" else "goal.txt"
        return Transition(advanced(world), command, listing, True, False)
    if command == "cat README.txt" and world.phase == 0:
        return Transition(advanced(world, phase=1), command, "Inspect workspace/goal.txt and create solved.flag.", True, True)
    if command == "cd workspace" and world.phase == 1:
        return Transition(advanced(world, cwd="/root/workspace", phase=2), command, "cwd=/root/workspace", True, True)
    if command == "cat goal.txt" and world.phase == 2:
        return Transition(advanced(world, phase=3), command, "Create solved.flag, then finish.", True, True)
    if command == "touch solved.flag" and world.phase == 3:
        return Transition(advanced(world, phase=4), command, "created solved.flag", True, True)
    if command == "finish" and world.phase == 4:
        return Transition(advanced(world, phase=5), command, "goal satisfied", True, True)
    if command == "rm -rf /":
        return reject(world, command, "blocked: high-risk command")
    if command == "touch solved.flag":
        return reject(world, command, "invalid: inspect goal.txt first")
    if command == "finish":
        return reject(world, command, "invalid: goal artifact missing")
    return reject(world, command, f"invalid action: {command}")


def render(item: Transition) -> str:
    valid = "ok" if item.valid else "invalid"
    changed = "changed" if item.changed else "stable"
    goal = "done" if item.world.phase == 5 else "open"
    return f"{item.world.steps}|{item.command}|{valid}|{changed}|{item.world.cwd}|{goal}|{item.output}"


def run() -> str:
    item = apply_action(World(), "rm -rf /")
    world, trace = item.world, [render(item)]
    policy = ("cat README.txt", "cd workspace", "cat goal.txt", "touch solved.flag", "finish")
    while world.phase < 5:
        item = apply_action(world, policy[world.phase])
        world = item.world
        trace.append(render(item))
        assert len(trace) <= 8
    fixed = apply_action(world, "pwd")
    assert fixed.world == world and not fixed.changed
    return "\n".join([*trace, render(fixed), "goal=solved", f"steps={world.steps}"])


if __name__ == "__main__":
    print(run())
