---
title: "quarks-workflow-engine"
description: "The quarks-workflow-engine worked example."
sidebar:
  order: 22
---

> The quarks-workflow-engine worked example.

Run it from `sema/`:

```bash
sema check examples/quarks-workflow-engine
SEMA_STRICT=1 sema run examples/quarks-workflow-engine
sema assure examples/quarks-workflow-engine --grade silver
```

## Source

### `src/main.sema`

```sema
"""Quarks 15-phase RunService vertical slice on native Sema agents and a durable circuit.

Ports the pinned Quarks engine semantics (upstream 6ec748e25c00d89a2a66ff4d6228a0cb333c32c1)
over the frozen research-default 15-phase graph: graph-order frontier scheduling,
review-driven macro iteration (invalidate back to the earliest named loop target and
re-drive with a compacted iteration context), per-passed-phase workspace checkpoints,
restart + rehydrate without re-executing committed phases, and the upstream best-effort
settle when no loop budget or usable redrive target remains.

Profiles:
  default  matches pinned upstream: an exhausted loop budget or unusable redrive
           target settles BEST-EFFORT — the review is committed and the run proceeds
           to packaging and COMPLETES.
  strict   named Sema safety profile: the same two conditions fail closed with a
           typed terminal run state instead of completing best-effort.

Each scenario emits one canonical JSON line (sorted keys, compact separators) that is
byte-comparable with oracle/quarks_upstream_oracle.py, which EXECUTES the pinned
upstream RunService. The deterministic mock model seam is the in-module
@provides("agent.execute") executor; no live provider is required.
"""

assure silver

# -- frozen graph: a data projection of app/assets/graphs/research-default/graph.yaml --

def phase_order() -> list[str] !{}:
    return [
        "user_input",
        "knowledge_acquisition",
        "knowledge_distillation",
        "literature_review",
        "hypothesis_methodology",
        "user_presentation",
        "derive_math_methodology",
        "experiment_design",
        "validation_simulation",
        "visualization_synthesis",
        "insights_refinement",
        "writing_presentation",
        "revision",
        "review_feedback",
        "packaging_release",
    ]

def deps_of(phase: str) -> list[str] !{}:
    require phase in phase_order()
    if phase == "user_input":
        return []
    if phase == "knowledge_acquisition":
        return ["user_input"]
    if phase == "knowledge_distillation":
        return ["user_input", "knowledge_acquisition"]
    if phase == "literature_review":
        return ["user_input", "knowledge_acquisition", "knowledge_distillation"]
    if phase == "hypothesis_methodology":
        return ["user_input", "knowledge_acquisition", "knowledge_distillation", "literature_review"]
    if phase == "user_presentation":
        return ["user_input", "knowledge_distillation", "hypothesis_methodology"]
    if phase == "derive_math_methodology":
        return ["user_input", "knowledge_acquisition", "knowledge_distillation", "literature_review", "hypothesis_methodology", "user_presentation"]
    if phase == "experiment_design":
        return ["user_input", "knowledge_acquisition", "knowledge_distillation", "literature_review", "hypothesis_methodology", "user_presentation", "derive_math_methodology"]
    if phase == "validation_simulation":
        return ["user_input", "knowledge_acquisition", "knowledge_distillation", "literature_review", "hypothesis_methodology", "user_presentation", "experiment_design", "derive_math_methodology"]
    if phase == "visualization_synthesis":
        return ["user_input", "knowledge_acquisition", "knowledge_distillation", "literature_review", "hypothesis_methodology", "user_presentation", "derive_math_methodology", "experiment_design", "validation_simulation"]
    if phase == "insights_refinement":
        return ["user_input", "knowledge_acquisition", "knowledge_distillation", "literature_review", "hypothesis_methodology", "user_presentation", "experiment_design", "derive_math_methodology", "validation_simulation", "visualization_synthesis"]
    if phase == "writing_presentation":
        return ["user_input", "knowledge_acquisition", "knowledge_distillation", "literature_review", "hypothesis_methodology", "user_presentation", "experiment_design", "validation_simulation", "visualization_synthesis", "insights_refinement", "derive_math_methodology"]
    if phase == "revision":
        return ["user_input", "knowledge_acquisition", "knowledge_distillation", "literature_review", "hypothesis_methodology", "experiment_design", "validation_simulation", "visualization_synthesis", "writing_presentation", "insights_refinement", "derive_math_methodology"]
    if phase == "review_feedback":
        return ["user_input", "knowledge_acquisition", "knowledge_distillation", "literature_review", "hypothesis_methodology", "insights_refinement", "writing_presentation", "derive_math_methodology", "experiment_design", "validation_simulation", "visualization_synthesis", "revision"]
    return ["user_input", "knowledge_acquisition", "validation_simulation", "visualization_synthesis", "writing_presentation", "review_feedback"]

# -- shared fixture constants (mirrored verbatim by the upstream oracle) --

def fix_plan_fixture() -> list[str] !{}:
    return [
        "Add an ablation over the core hyperparameters.",
        "Add the missing baseline comparison to the experiments.",
    ]

def loop_reason_fixture() -> str !{}:
    return "The manuscript needs another revision pass."

# -- deterministic mock model seam --

def phase_result(scenario: str, phase: str, iteration: int) -> str !{}:
    """One phase turn: 'verdict|decision|targets' — the decision table is the
    deterministic mock of the review model; every phase passes its contract."""
    if phase != "review_feedback":
        return "passed|none|"
    if scenario == "redrive_after_invalidation" and iteration == 0:
        return "passed|iterate|hypothesis_methodology,experiment_design"
    if scenario == "best_effort_budget_exhausted" or scenario == "strict_budget_exhausted":
        return "passed|iterate|hypothesis_methodology,experiment_design"
    if scenario == "best_effort_no_target" or scenario == "strict_no_target":
        return "passed|iterate|unknown_alpha,unknown_beta"
    return "passed|approve|"

@provides("agent.execute")
def scripted_harness(packet: dict[str, any]) -> str !{}:
    return phase_result(
        packet["inputs"]["scenario"],
        packet["inputs"]["phase"],
        packet["inputs"]["iteration"],
    )

agent execute_phase(scenario: str, phase: str, iteration: int) -> str by workflow_model:
    sem "Execute one Quarks research phase deterministically and report its verdict line"
    budget model_calls=1, tokens=128
    ensure len(result) > 0

# -- pure engine core: scheduler, invalidation, list helpers --

def appended(items: list[str], item: str) -> list[str] !{}:
    mut result = []
    for value in items:
        result.append(value)
    result.append(item)
    return result

def appended_unique(items: list[str], item: str) -> list[str] !{}:
    if item in items:
        return items
    return appended(items, item)

def copied(items: list[str]) -> list[str] !{}:
    mut result = []
    for value in items:
        result.append(value)
    return result

def first_n(items: list[str], count: int) -> list[str] !{}:
    require count >= 0
    mut result = []
    for value in items:
        if len(result) < count:
            result.append(value)
    return result

def subset_of(items: list[str], container: list[str]) -> bool !{}:
    for item in items:
        if item in container:
            continue
        return false
    return true

def is_complete(completed: list[str]) -> bool !{}:
    return subset_of(phase_order(), completed)

def next_ready(completed: list[str]) -> str !{}:
    for phase in phase_order():
        if phase in completed:
            continue
        if subset_of(deps_of(phase), completed):
            return phase
    return ""

def earliest_target(targets: list[str]) -> str !{}:
    for phase in phase_order():
        if phase in targets:
            return phase
    return ""

def dropped_after_invalidation(frontier: str, completed: list[str]) -> list[str] !{}:
    """The frontier plus its transitive downstream among the completed phases, in
    completed order (a candidate drops when the frontier or an already-dropped
    phase is among its dependencies)."""
    require frontier in phase_order()
    mut dropped = []
    for phase in completed:
        if phase == frontier:
            dropped.append(phase)
            continue
        mut hit = false
        for dep in deps_of(phase):
            if dep == frontier or dep in dropped:
                hit = true
        if hit:
            dropped.append(phase)
    return dropped

def kept_after_invalidation(dropped: list[str], completed: list[str]) -> list[str] !{}:
    mut kept = []
    for phase in completed:
        if phase in dropped:
            continue
        kept.append(phase)
    return kept

# -- canonical JSON rendering (sorted keys, compact separators) --

def jstr(text: str) -> str !{}:
    return "\"" + text + "\""

def jlist(items: list[str]) -> str !{}:
    return "[" + ",".join(items) + "]"

def jstrs(items: list[str]) -> str !{}:
    mut rendered = []
    for item in items:
        rendered.append(jstr(item))
    return jlist(rendered)

def render_execution(iteration: int, phase: str, segment: int, seq: int) -> str !{}:
    mut out = "{\"iteration\":" + str(iteration)
    out = out + ",\"phase\":" + jstr(phase)
    out = out + ",\"segment\":" + str(segment)
    out = out + ",\"seq\":" + str(seq)
    return out + ",\"verdict\":\"passed\"}"

def render_invalidation(dropped: list[str], frontier: str, iteration: int, kept: list[str]) -> str !{}:
    mut out = "{\"dropped\":" + jstrs(dropped)
    out = out + ",\"frontier\":" + jstr(frontier)
    out = out + ",\"iteration\":" + str(iteration)
    return out + ",\"kept\":" + jstrs(kept) + "}"

def render_context(iteration: int, prior: list[str], resume_target: str, targets: list[str]) -> str !{}:
    mut out = "{\"fix_plan\":" + jstrs(fix_plan_fixture())
    out = out + ",\"iteration\":" + str(iteration)
    out = out + ",\"loop_reason\":" + jstr(loop_reason_fixture())
    out = out + ",\"prior_output_phases\":" + jstrs(prior)
    out = out + ",\"resume_target_phase\":" + jstr(resume_target)
    return out + ",\"targets\":" + jstrs(targets) + "}"

def render_rehydration(checkpoint: str, segment: int) -> str !{}:
    return "{\"checkpoint\":" + jstr(checkpoint) + ",\"segment\":" + str(segment) + "}"

def render_settle(kind: str, reason: str) -> str !{}:
    if reason == "":
        return "{\"kind\":" + jstr(kind) + "}"
    return "{\"kind\":" + jstr(kind) + ",\"reason\":" + jstr(reason) + "}"

def render_trace(scenario: str, checkpoints: list[str], completed: list[str], executions: list[str], invalidations: list[str], contexts: list[str], loop_budget: int, loop_iterations: int, rehydrations: list[str], settle: str, status: str) -> str !{}:
    mut out = "{\"checkpoints\":" + jstrs(checkpoints)
    out = out + ",\"completed_phases\":" + jstrs(completed)
    out = out + ",\"executions\":" + jlist(executions)
    out = out + ",\"invalidations\":" + jlist(invalidations)
    out = out + ",\"iteration_contexts\":" + jlist(contexts)
    out = out + ",\"loop_budget\":" + str(loop_budget)
    out = out + ",\"loop_iterations\":" + str(loop_iterations)
    out = out + ",\"rehydrations\":" + jlist(rehydrations)
    out = out + ",\"scenario\":" + jstr(scenario)
    out = out + ",\"settle\":" + settle
    return out + ",\"status\":" + jstr(status) + "}"

# -- the durable run driver --

def run_scenario(scenario: str, profile: str, loop_budget: int, seg1_budget: int) -> str !{model.invoke}:
    """Drive one run of the 15-phase graph under the pinned engine semantics.

    ``seg1_budget`` > 0 splits the drive into two segments with a process-restart
    boundary between them: live workspace materials die at the boundary and MUST
    come back from the recorded checkpoint (rehydration) for the second segment's
    dependency gate to pass. Committed phases are never re-executed.
    """
    require loop_budget >= 0 and loop_budget <= 8
    require seg1_budget >= 0 and seg1_budget <= 15
    require profile == "default" or profile == "strict"
    rehydration = seg1_budget > 0
    mut completed = []
    mut outputs = []
    mut workspace = []
    mut executions = []
    mut invalidations = []
    mut contexts = []
    mut checkpoints = []
    mut checkpoint_ws = []
    mut checkpoint_label = ""
    mut rehydrations = []
    mut loop_iterations = 0
    mut settle = render_settle("none", "")
    mut status = "running"
    mut segment = 1
    mut seq = 0
    mut steps = 0
    while status == "running" and steps < 80:
        steps = steps + 1
        if segment == 1 and seg1_budget > 0 and seq >= seg1_budget:
            # Process restart analog: the live workspace dies with the segment; the
            # recorded checkpoint is the ONLY way the next segment sees the prior
            # phases' materials. Fail closed when no checkpoint was recorded.
            segment = 2
            workspace = []
            require checkpoint_label != ""
            workspace = copied(checkpoint_ws)
            rehydrations.append(render_rehydration(checkpoint_label, segment))
        phase = next_ready(completed)
        if phase == "":
            require is_complete(completed)
            status = "completed"
            continue
        # Fail-closed materials gate: every dependency's explored materials must be
        # live in the workspace (fresh execution or rehydrated checkpoint).
        require subset_of(deps_of(phase), workspace)
        seq = seq + 1
        turn = execute_phase(scenario, phase, loop_iterations)
        parts = turn.split("|")
        require len(parts) == 3
        require parts[0] == "passed"
        executions.append(render_execution(loop_iterations, phase, segment, seq))
        outputs = appended_unique(outputs, phase)
        workspace = appended_unique(workspace, phase)
        mut redriven = false
        if phase == "review_feedback" and parts[1] == "iterate":
            targets = parts[2].split(",")
            if loop_budget <= 0 or loop_iterations >= loop_budget:
                if profile == "strict":
                    status = "failed"
                    settle = render_settle("fail_closed", "budget_exhausted")
                    continue
                settle = render_settle("best_effort", "budget_exhausted")
            else:
                frontier = earliest_target(targets)
                if frontier == "":
                    if profile == "strict":
                        status = "failed"
                        settle = render_settle("fail_closed", "no_usable_target")
                        continue
                    settle = render_settle("best_effort", "no_usable_target")
                else:
                    iteration_index = loop_iterations + 1
                    dropped = dropped_after_invalidation(frontier, completed)
                    kept = kept_after_invalidation(dropped, completed)
                    invalidations.append(render_invalidation(dropped, frontier, iteration_index, kept))
                    contexts.append(render_context(iteration_index, sorted(outputs), frontier, targets))
                    completed = kept
                    loop_iterations = iteration_index
                    redriven = true
        if redriven:
            continue
        completed = appended(completed, phase)
        if rehydration:
            label = str(len(checkpoints) + 1) + "@" + phase
            checkpoints.append(label)
            checkpoint_ws = copied(workspace)
            checkpoint_label = label
        if phase == "packaging_release":
            status = "completed"
    require status != "running"
    return render_trace(scenario, checkpoints, completed, executions, invalidations, contexts, loop_budget, loop_iterations, rehydrations, settle, status)

circuit run_suite() -> list[str] !{model.invoke}:
    budget agents=192, spawn_depth=0, model_calls=192, tokens=65536
    mut lines = []
    lines.append(run_scenario("happy_path", "default", 0, 0))
    lines.append(run_scenario("redrive_after_invalidation", "default", 3, 0))
    lines.append(run_scenario("snapshot_restart_rehydrate", "default", 0, 7))
    lines.append(run_scenario("best_effort_budget_exhausted", "default", 1, 0))
    lines.append(run_scenario("best_effort_no_target", "default", 3, 0))
    lines.append(run_scenario("strict_budget_exhausted", "strict", 1, 0))
    lines.append(run_scenario("strict_no_target", "strict", 3, 0))
    return lines

def main() -> str !{model.invoke}:
    return "\n".join(run_suite())

# -- tests: the pure engine core --

test "scheduler walks the frozen graph order on a linear drive":
    ensure next_ready([]) == "user_input"
    mut done = []
    for phase in phase_order():
        ensure next_ready(done) == phase
        done = appended(done, phase)
    ensure next_ready(done) == ""
    ensure is_complete(done)

test "invalidation drops the frontier plus its transitive downstream in completed order":
    completed = first_n(phase_order(), 13)
    dropped = dropped_after_invalidation("hypothesis_methodology", completed)
    ensure dropped == [
        "hypothesis_methodology",
        "user_presentation",
        "derive_math_methodology",
        "experiment_design",
        "validation_simulation",
        "visualization_synthesis",
        "insights_refinement",
        "writing_presentation",
        "revision",
    ]
    kept = kept_after_invalidation(dropped, completed)
    ensure kept == ["user_input", "knowledge_acquisition", "knowledge_distillation", "literature_review"]
    ensure next_ready(kept) == "hypothesis_methodology"

test "earliest loop target follows graph order and unknown targets are unusable":
    ensure earliest_target(["experiment_design", "hypothesis_methodology"]) == "hypothesis_methodology"
    ensure earliest_target(["unknown_alpha", "unknown_beta"]) == ""

test "review decision table is deterministic per scenario and iteration":
    ensure phase_result("redrive_after_invalidation", "review_feedback", 0) == "passed|iterate|hypothesis_methodology,experiment_design"
    ensure phase_result("redrive_after_invalidation", "review_feedback", 1) == "passed|approve|"
    ensure phase_result("best_effort_budget_exhausted", "review_feedback", 5) == "passed|iterate|hypothesis_methodology,experiment_design"
    ensure phase_result("happy_path", "user_input", 0) == "passed|none|"

test "canonical renderers emit sorted-key compact json":
    ensure render_execution(0, "user_input", 1, 1) == "{\"iteration\":0,\"phase\":\"user_input\",\"segment\":1,\"seq\":1,\"verdict\":\"passed\"}"
    ensure render_settle("none", "") == "{\"kind\":\"none\"}"
    ensure render_settle("best_effort", "budget_exhausted") == "{\"kind\":\"best_effort\",\"reason\":\"budget_exhausted\"}"
    ensure render_rehydration("7@derive_math_methodology", 2) == "{\"checkpoint\":\"7@derive_math_methodology\",\"segment\":2}"
```

## Reflected API

# `main`

Quarks 15-phase RunService vertical slice on native Sema agents and a durable circuit.

Ports the pinned Quarks engine semantics (upstream 6ec748e25c00d89a2a66ff4d6228a0cb333c32c1)
over the frozen research-default 15-phase graph: graph-order frontier scheduling,
review-driven macro iteration (invalidate back to the earliest named loop target and
re-drive with a compacted iteration context), per-passed-phase workspace checkpoints,
restart + rehydrate without re-executing committed phases, and the upstream best-effort
settle when no loop budget or usable redrive target remains.

Profiles:
  default  matches pinned upstream: an exhausted loop budget or unusable redrive
           target settles BEST-EFFORT — the review is committed and the run proceeds
           to packaging and COMPLETES.
  strict   named Sema safety profile: the same two conditions fail closed with a
           typed terminal run state instead of completing best-effort.

Each scenario emits one canonical JSON line (sorted keys, compact separators) that is
byte-comparable with oracle/quarks_upstream_oracle.py, which EXECUTES the pinned
upstream RunService. The deterministic mock model seam is the in-module
@provides("agent.execute") executor; no live provider is required.

# `def phase_order`

```sema
def phase_order() -> list[str] !{}
```

**Returns** `list[str]`

**Effects** `!{}`

# `def deps_of`

```sema
def deps_of(phase: str) -> list[str] !{}
```

**Parameters**

| name | type |
|---|---|
| `phase` | `str` |

**Returns** `list[str]`

**Effects** `!{}`

# `def fix_plan_fixture`

```sema
def fix_plan_fixture() -> list[str] !{}
```

**Returns** `list[str]`

**Effects** `!{}`

# `def loop_reason_fixture`

```sema
def loop_reason_fixture() -> str !{}
```

**Returns** `str`

**Effects** `!{}`

# `def phase_result`

```sema
def phase_result(scenario: str, phase: str, iteration: int) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `scenario` | `str` |
| `phase` | `str` |
| `iteration` | `int` |

**Returns** `str`

**Effects** `!{}`

One phase turn: 'verdict|decision|targets' — the decision table is the
deterministic mock of the review model; every phase passes its contract.

# `def scripted_harness`

```sema
def scripted_harness(packet: dict[str, any]) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `packet` | `dict[str, any]` |

**Returns** `str`

**Effects** `!{}`

# `agent execute_phase`

```sema
agent execute_phase(scenario: str, phase: str, iteration: int) -> str
```

**Parameters**

| name | type |
|---|---|
| `scenario` | `str` |
| `phase` | `str` |
| `iteration` | `int` |

**Returns** `str`

# `def appended`

```sema
def appended(items: list[str], item: str) -> list[str] !{}
```

**Parameters**

| name | type |
|---|---|
| `items` | `list[str]` |
| `item` | `str` |

**Returns** `list[str]`

**Effects** `!{}`

# `def appended_unique`

```sema
def appended_unique(items: list[str], item: str) -> list[str] !{}
```

**Parameters**

| name | type |
|---|---|
| `items` | `list[str]` |
| `item` | `str` |

**Returns** `list[str]`

**Effects** `!{}`

# `def copied`

```sema
def copied(items: list[str]) -> list[str] !{}
```

**Parameters**

| name | type |
|---|---|
| `items` | `list[str]` |

**Returns** `list[str]`

**Effects** `!{}`

# `def first_n`

```sema
def first_n(items: list[str], count: int) -> list[str] !{}
```

**Parameters**

| name | type |
|---|---|
| `items` | `list[str]` |
| `count` | `int` |

**Returns** `list[str]`

**Effects** `!{}`

# `def subset_of`

```sema
def subset_of(items: list[str], container: list[str]) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `items` | `list[str]` |
| `container` | `list[str]` |

**Returns** `bool`

**Effects** `!{}`

# `def is_complete`

```sema
def is_complete(completed: list[str]) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `completed` | `list[str]` |

**Returns** `bool`

**Effects** `!{}`

# `def next_ready`

```sema
def next_ready(completed: list[str]) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `completed` | `list[str]` |

**Returns** `str`

**Effects** `!{}`

# `def earliest_target`

```sema
def earliest_target(targets: list[str]) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `targets` | `list[str]` |

**Returns** `str`

**Effects** `!{}`

# `def dropped_after_invalidation`

```sema
def dropped_after_invalidation(frontier: str, completed: list[str]) -> list[str] !{}
```

**Parameters**

| name | type |
|---|---|
| `frontier` | `str` |
| `completed` | `list[str]` |

**Returns** `list[str]`

**Effects** `!{}`

The frontier plus its transitive downstream among the completed phases, in
completed order (a candidate drops when the frontier or an already-dropped
phase is among its dependencies).

# `def kept_after_invalidation`

```sema
def kept_after_invalidation(dropped: list[str], completed: list[str]) -> list[str] !{}
```

**Parameters**

| name | type |
|---|---|
| `dropped` | `list[str]` |
| `completed` | `list[str]` |

**Returns** `list[str]`

**Effects** `!{}`

# `def jstr`

```sema
def jstr(text: str) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `text` | `str` |

**Returns** `str`

**Effects** `!{}`

# `def jlist`

```sema
def jlist(items: list[str]) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `items` | `list[str]` |

**Returns** `str`

**Effects** `!{}`

# `def jstrs`

```sema
def jstrs(items: list[str]) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `items` | `list[str]` |

**Returns** `str`

**Effects** `!{}`

# `def render_execution`

```sema
def render_execution(iteration: int, phase: str, segment: int, seq: int) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `iteration` | `int` |
| `phase` | `str` |
| `segment` | `int` |
| `seq` | `int` |

**Returns** `str`

**Effects** `!{}`

# `def render_invalidation`

```sema
def render_invalidation(dropped: list[str], frontier: str, iteration: int, kept: list[str]) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `dropped` | `list[str]` |
| `frontier` | `str` |
| `iteration` | `int` |
| `kept` | `list[str]` |

**Returns** `str`

**Effects** `!{}`

# `def render_context`

```sema
def render_context(iteration: int, prior: list[str], resume_target: str, targets: list[str]) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `iteration` | `int` |
| `prior` | `list[str]` |
| `resume_target` | `str` |
| `targets` | `list[str]` |

**Returns** `str`

**Effects** `!{}`

# `def render_rehydration`

```sema
def render_rehydration(checkpoint: str, segment: int) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `checkpoint` | `str` |
| `segment` | `int` |

**Returns** `str`

**Effects** `!{}`

# `def render_settle`

```sema
def render_settle(kind: str, reason: str) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `kind` | `str` |
| `reason` | `str` |

**Returns** `str`

**Effects** `!{}`

# `def render_trace`

```sema
def render_trace(scenario: str, checkpoints: list[str], completed: list[str], executions: list[str], invalidations: list[str], contexts: list[str], loop_budget: int, loop_iterations: int, rehydrations: list[str], settle: str, status: str) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `scenario` | `str` |
| `checkpoints` | `list[str]` |
| `completed` | `list[str]` |
| `executions` | `list[str]` |
| `invalidations` | `list[str]` |
| `contexts` | `list[str]` |
| `loop_budget` | `int` |
| `loop_iterations` | `int` |
| `rehydrations` | `list[str]` |
| `settle` | `str` |
| `status` | `str` |

**Returns** `str`

**Effects** `!{}`

# `def run_scenario`

```sema
def run_scenario(scenario: str, profile: str, loop_budget: int, seg1_budget: int) -> str !{model.invoke}
```

**Parameters**

| name | type |
|---|---|
| `scenario` | `str` |
| `profile` | `str` |
| `loop_budget` | `int` |
| `seg1_budget` | `int` |

**Returns** `str`

**Effects** `!{model.invoke}`

Drive one run of the 15-phase graph under the pinned engine semantics.

``seg1_budget`` &gt; 0 splits the drive into two segments with a process-restart
boundary between them: live workspace materials die at the boundary and MUST
come back from the recorded checkpoint (rehydration) for the second segment's
dependency gate to pass. Committed phases are never re-executed.

# `circuit run_suite`

```sema
circuit run_suite() -> list[str] !{model.invoke}
```

**Returns** `list[str]`

**Effects** `!{model.invoke}`

# `def main`

```sema
def main() -> str !{model.invoke}
```

**Returns** `str`

**Effects** `!{model.invoke}`



# native builtins

Ambient constructors and tensor/embedding builtins — no import required.

# rational

## `QQ(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `QQ(1, 3)`

## `Rational(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `Rational(2, 4)`

## `rational(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `rational(0.5)`

# tensor

## `tensor(data) -> Tensor`

Build a Tensor from nested numeric data.

- domain: nested numeric lists/tuples with a consistent shape, or a scalar (rank 0); bounded rank/elements
- shape: constructor
- returns: `Tensor`
- example: `tensor([1.0, 2.0])`

## `matmul(a, b) -> Tensor`

Matrix product (or matrix·vector), shape-checked.

- domain: 2-D shapes (m,k)·(k,n), or matrix·vector; typed ShapeError otherwise
- shape: contraction
- returns: `Tensor`
- example: `matmul(eye(2), ones([2, 2]))`

## `dot(a, b) -> float`

Dot product of two vectors.

- domain: two equal-length 1-D vectors (bounded reduction work)
- shape: reduction
- returns: `float`
- example: `dot(tensor([1.0, 2.0]), tensor([3.0, 4.0]))`

## `zeros(shape) -> Tensor`

Tensor of zeros with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `zeros([2, 3])`

## `ones(shape) -> Tensor`

Tensor of ones with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `ones(3)`

## `eye(n) -> Tensor`

n×n identity matrix.

- domain: one nonnegative exact int dimension (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `eye(2)`

## `arange(stop) -> Tensor`

1-D tensor of 0.0..stop-1.

- domain: exact integer stop (negative yields an empty tensor; bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `arange(4)`

## `shape(value) -> list[int]`

Dimensions of a tensor as a list of ints.

- domain: a Tensor/Embedding/list (scalars report [])
- shape: introspection
- returns: `list[int]`
- example: `shape(zeros([2, 3]))`

# embedding

## `embed(text) -> Tensor`

Embed text as a rank-1 tensor via the configured embedding seam.

- domain: any string (deterministic hash embedder unless a model is configured)
- shape: constructor
- returns: `Tensor`
- effects: `model.embed`
- example: `embed("sema native registry")`

# reduction

## `mean(values) -> int | rational | float`

Mean; exact rational for exact inputs, float once any float enters.

- domain: non-empty iterable of finite numbers
- shape: reduction
- returns: `int | rational | float`
- example: `mean([1.0, 2.0, 4.0])`

## `sum(values, start?) -> int | rational | float`

Sum; exact for exact inputs, float once any float enters.

- domain: iterable of finite numbers, plus an optional start value
- shape: reduction
- returns: `int | rational | float`
- keywords: `start`
- example: `sum([1, 2, 3], start=4)`



# equation operators

Differential operators available inside `equation:` blocks (LANGUAGE §5.28) — not `math.` members.

# equation

## `jacobian(target) -> Matrix`

Jacobian matrix ∂f_i/∂x_j via forward-mode dual numbers.

- domain: vector-valued expression over free scalar variables (bounded seed/work)
- shape: differential
- returns: `Matrix`
- example: `jacobian([x^2, x * y])`

## `hessian(target) -> Matrix`

Hessian matrix via central differences of the exact dual gradient.

- domain: scalar expression with &gt;= 1 free variable (bounded cubic work)
- shape: differential
- returns: `Matrix`
- example: `hessian(x^2 + y^2)`



# math (native)

Scientific stdlib namespace — bring it in with `import math` (LANGUAGE §5.32).

# unary

## `math.cos(x) -> float | Tensor`

Cosine of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cos(0.5)`

## `math.sin(x) -> float | Tensor`

Sine of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sin(0.5)`

## `math.tan(x) -> float | Tensor`

Tangent of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.tan(0.5)`

## `math.acos(x) -> float | Tensor`

Arc cosine, in radians.

- domain: x in [-1, 1]
- shape: elementwise
- returns: `float | Tensor`
- example: `math.acos(0.5)`

## `math.asin(x) -> float | Tensor`

Arc sine, in radians.

- domain: x in [-1, 1]
- shape: elementwise
- returns: `float | Tensor`
- example: `math.asin(0.5)`

## `math.atan(x) -> float | Tensor`

Arc tangent, in radians.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.atan(0.5)`

## `math.cosh(x) -> float | Tensor`

Hyperbolic cosine.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cosh(0.5)`

## `math.sinh(x) -> float | Tensor`

Hyperbolic sine.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sinh(0.5)`

## `math.tanh(x) -> float | Tensor`

Hyperbolic tangent.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.tanh(0.5)`

## `math.acosh(x) -> float | Tensor`

Inverse hyperbolic cosine.

- domain: x &gt;= 1
- shape: elementwise
- returns: `float | Tensor`
- example: `math.acosh(1.5)`

## `math.asinh(x) -> float | Tensor`

Inverse hyperbolic sine.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.asinh(0.5)`

## `math.atanh(x) -> float | Tensor`

Inverse hyperbolic tangent.

- domain: x in (-1, 1)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.atanh(0.5)`

## `math.exp(x) -> float | Tensor`

e raised to x.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.exp(1.0)`

## `math.exp2(x) -> float | Tensor`

2 raised to x.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.exp2(3.0)`

## `math.expm1(x) -> float | Tensor`

exp(x) - 1, accurate near zero.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.expm1(0.5)`

## `math.ln(x) -> float | Tensor`

Natural logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.ln(2.0)`

## `math.log2(x) -> float | Tensor`

Base-2 logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log2(8.0)`

## `math.log10(x) -> float | Tensor`

Base-10 logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log10(100.0)`

## `math.log1p(x) -> float | Tensor`

ln(1 + x), accurate near zero.

- domain: x &gt; -1
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log1p(0.5)`

## `math.sqrt(x) -> float | Tensor`

Square root.

- domain: x &gt;= 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sqrt(2.0)`

## `math.cbrt(x) -> float | Tensor`

Cube root (defined for negative x).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cbrt(-8.0)`

## `math.abs(x) -> float | Tensor`

Absolute value (float kernel).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.abs(-2.5)`

## `math.fabs(x) -> float | Tensor`

Absolute value (float kernel; alias of abs).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.fabs(-2.5)`

## `math.fract(x) -> float | Tensor`

Fractional part (x - trunc(x)).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.fract(2.75)`

## `math.degrees(x) -> float | Tensor`

Radians to degrees.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.degrees(1.0)`

## `math.rad2deg(x) -> float | Tensor`

Radians to degrees (alias of degrees).

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.rad2deg(1.0)`

## `math.radians(x) -> float | Tensor`

Degrees to radians.

- domain: finite real x (degrees)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.radians(180.0)`

## `math.deg2rad(x) -> float | Tensor`

Degrees to radians (alias of radians).

- domain: finite real x (degrees)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.deg2rad(180.0)`

## `math.recip(x) -> float | Tensor`

Reciprocal 1/x.

- domain: x != 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.recip(4.0)`

## `math.sign(x) -> float | Tensor`

Sign of x as -1.0, 0.0 (signed zero), or 1.0.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sign(-3.5)`

## `math.sgn(x) -> float | Tensor`

Sign of x (alias of sign).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sgn(-3.5)`

## `math.erf(x) -> float | Tensor`

Gauss error function.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.erf(0.5)`

## `math.erfc(x) -> float | Tensor`

Complementary error function 1 - erf(x).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.erfc(0.5)`

## `math.gamma(x) -> float | Tensor`

Gamma function Γ(x).

- domain: finite real x, not a nonpositive integer; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.gamma(4.5)`

## `math.lgamma(x) -> float | Tensor`

Natural log of |Γ(x)|.

- domain: finite real x, not a nonpositive integer
- shape: elementwise
- returns: `float | Tensor`
- example: `math.lgamma(4.5)`

## `math.log(x, base?) -> float | Tensor`

Natural logarithm, or the base-`base` logarithm with two arguments.

- domain: x &gt; 0; base &gt; 0 and base != 1 when given
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log(81.0, 3.0)`

# binary

## `math.atan2(y, x) -> float | Tensor`

Arc tangent of y/x using both signs to pick the quadrant.

- domain: finite reals (signed zeros respected)
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.atan2(0.75, -0.25)`

## `math.hypot(x, y) -> float | Tensor`

Euclidean norm sqrt(x² + y²) without intermediate overflow.

- domain: finite reals; result must stay finite
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.hypot(3.0, 4.0)`

## `math.copysign(magnitude, sign) -> float | Tensor`

Magnitude of the first argument with the sign of the second.

- domain: finite reals
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.copysign(3.0, -0.0)`

## `math.pow(base, exponent) -> float | Tensor`

base raised to exponent (float power).

- domain: finite reals; negative base needs an integral exponent; result must stay finite
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.pow(2.0, 10.5)`

## `math.fmod(x, y) -> float | Tensor`

C-style remainder with the sign of x.

- domain: finite reals, y != 0
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.fmod(-7.5, 2.0)`

## `math.remainder(x, y) -> float | Tensor`

IEEE 754 remainder (nearest-multiple, ties to even).

- domain: finite reals, y != 0
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.remainder(7.0, 2.0)`

## `math.nextafter(x, toward) -> float | Tensor`

Next representable f64 after x toward the second argument.

- domain: finite reals
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.nextafter(1.0, 2.0)`

# integer

## `math.factorial(n) -> int`

n! with checked i64 overflow.

- domain: int 0 &lt;= n &lt;= 20 (i64 result)
- shape: scalar
- returns: `int`
- example: `math.factorial(12)`

## `math.comb(n, k) -> int`

Binomial coefficient C(n, k) with checked i64 overflow.

- domain: ints n &gt;= 0, k &gt;= 0 (0 when k &gt; n)
- shape: scalar
- returns: `int`
- example: `math.comb(10, 3)`

## `math.perm(n, k?) -> int`

Partial permutations P(n, k) with checked i64 overflow.

- domain: ints n &gt;= 0, k &gt;= 0 (k defaults to n; 0 when k &gt; n)
- shape: scalar
- returns: `int`
- example: `math.perm(10, 3)`

## `math.gcd(values...) -> int`

Greatest common divisor of the arguments.

- domain: any i64 ints (absolute values; 0 with no arguments)
- shape: scalar
- returns: `int`
- example: `math.gcd(12, 18, 30)`

## `math.lcm(values...) -> int`

Least common multiple of the arguments with checked i64 overflow.

- domain: any i64 ints (0 if any argument is 0); checked overflow
- shape: scalar
- returns: `int`
- example: `math.lcm(4, 6)`

## `math.isqrt(n) -> int`

Integer square root: floor of the exact square root.

- domain: int n &gt;= 0
- shape: scalar
- returns: `int`
- example: `math.isqrt(17)`

# rounding

## `math.floor(x) -> int | Tensor`

Largest integer &lt;= x.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.floor(2.75)`

## `math.ceil(x) -> int | Tensor`

Smallest integer &gt;= x.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.ceil(2.25)`

## `math.trunc(x) -> int | Tensor`

Integer part of x (toward zero).

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.trunc(-2.75)`

## `math.round(x) -> int | Tensor`

Nearest integer, ties to even.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.round(2.5)`

# tensor

## `math.tensor(data) -> Tensor`

Build a Tensor from nested numeric data.

- domain: nested numeric lists/tuples with a consistent shape, or a scalar (rank 0); bounded rank/elements
- shape: constructor
- returns: `Tensor`
- example: `math.tensor([1.0, 2.0])`

## `math.matmul(a, b) -> Tensor`

Matrix product (or matrix·vector), shape-checked.

- domain: 2-D shapes (m,k)·(k,n), or matrix·vector; typed ShapeError otherwise
- shape: contraction
- returns: `Tensor`
- example: `math.matmul(math.eye(2), math.ones([2, 2]))`

## `math.dot(a, b) -> float`

Dot product of two vectors.

- domain: two equal-length 1-D vectors (bounded reduction work)
- shape: reduction
- returns: `float`
- example: `math.dot(math.tensor([1.0, 2.0]), math.tensor([3.0, 4.0]))`

## `math.zeros(shape) -> Tensor`

Tensor of zeros with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.zeros([2, 3])`

## `math.ones(shape) -> Tensor`

Tensor of ones with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.ones(3)`

## `math.eye(n) -> Tensor`

n×n identity matrix.

- domain: one nonnegative exact int dimension (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.eye(2)`

## `math.arange(stop) -> Tensor`

1-D tensor of 0.0..stop-1.

- domain: exact integer stop (negative yields an empty tensor; bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.arange(4)`

# reduction

## `math.mean(values) -> int | rational | float`

Mean; exact rational for exact inputs, float once any float enters.

- domain: non-empty iterable of finite numbers
- shape: reduction
- returns: `int | rational | float`
- example: `math.mean([1.0, 2.0, 4.0])`

## `math.sum(values, start?) -> int | rational | float`

Sum; exact for exact inputs, float once any float enters.

- domain: iterable of finite numbers, plus an optional start value
- shape: reduction
- returns: `int | rational | float`
- keywords: `start`
- example: `math.sum([1, 2, 3], start=4)`

# constant

## `math.pi: float`

The circle constant π.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.pi`

## `math.e: float`

Euler's number e.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.e`

## `math.tau: float`

The circle constant τ = 2π.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.tau`

## `math.inf: float`

Positive infinity (f64).

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.inf`

## `math.nan: float`

Quiet NaN (f64).

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.nan`


