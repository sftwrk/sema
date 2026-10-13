---
title: "langgraph-orchestrator-worker"
description: "Scripted orchestrator matrix. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 24
---

> Scripted orchestrator matrix. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

Read the maintained [project README and prerequisites](https://github.com/Xpitfire/sema/blob/main/examples/langgraph-orchestrator-worker/README.md) before running.

## Profiles and prerequisites

- **scripted-orchestrator-matrix**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/langgraph-orchestrator-worker/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/langgraph-orchestrator-worker/src/main.sema), lines 1–80 of 174. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""LangGraph-parity orchestrator-worker flow over durable native Sema circuits.

The pinned reference (`reference/oracle.py`, langgraph==1.2.9 +
langchain-core==1.4.9) EXECUTES LangGraph: reducer-backed state, dynamic
`Send` worker dispatch, checkpointer persistence, node caching, one retried
worker whose failed write rolls back, a typed approval interrupt/resume, and
replay/fork time travel. This fixture expresses the same scenario matrix with
native agents and circuits; `sema-runtime`'s `langgraph_parity` test compares
canonical final state, canonical worker event sequences, and counters.

`scenario.txt` selects one lane per process. The fixture changes input data,
never pads or edits source to preserve byte offsets:

- `matrix00` (default): fan-out at 1/3/16/64 workers, retry-with-rollback,
  and the approval-request phase — one canonical JSON line each.
- `fanout01|fanout03|fanout16|fanout64`, `retry000`: single lanes. Forking the
  completed `fanout03` run from its final checkpoint is the replay lane (all
  worker leaves reused, zero model calls); changing `middle-section.txt` from
  `Methods` to `Results` before another fork is the selective-input lane
  (exactly one pure leaf re-executes). Semantic source edits reject reentry.
- `approve0`/`approve1`: approval request, then a final-checkpoint fork with
  the decision as typed input (all leaves reused). Sema has no durable typed
  interrupt value yet; the runtime gap is classified in the example README.
"""

assure silver

model scripted_model = model("scripted-model")

TOPIC = "Reliable agent workflows"
SCENARIO = fs.read("scenario.txt").strip()
MIDDLE_SECTION = fs.read("middle-section.txt").strip()

def plan_sections(topic: str, count: int):
    if count == 3:
        return ["Context: " + topic, MIDDLE_SECTION + ": " + topic, "Risks: " + topic]
    mut sections = []
    for index in range(count):
        sections.append("Part " + str(index) + ": " + topic)
    return sections

@provides("agent.execute")
def scripted_executor(packet: dict[str, any]) -> str !{}:
    section = packet["inputs"]["section"]
    if packet["agent"] == "flaky_writer" and packet["inputs"]["attempt"] == 0 and section.startswith("Methods"):
        return ""
    return "drafted:" + section

agent section_writer(section: str) -> str by scripted_model:
    sem "Write exactly the assigned report section without reordering it"
    budget model_calls=1, tokens=64
    ensure len(result) > 0

agent flaky_writer(section: str, attempt: int) -> str by scripted_model:
    sem "Write the assigned section; the flaky section fails its first attempt"
    budget model_calls=1, tokens=64
    ensure len(result) > 0

circuit write_report(topic: str, count: int) -> list[str] !{model.invoke}:
    budget agent_calls=64, model_calls=64, tokens=16384
    sections = plan_sections(topic, count)
    return parallel [section_writer(section) for section in sections]

circuit write_report_retry(topic: str) -> dict[str, any] !{model.invoke, agent.spawn}:
    budget agent_calls=4, spawn_depth=1, model_calls=4, tokens=1024
    sections = plan_sections(topic, 3)
    mut report = []
    mut failed = 0
    for section in sections:
        outcome = (spawn flaky_writer(section, 0)).join()
        match outcome:
            case Ok(text):
                report.append(text)
            case Err(_):
                failed = failed + 1
                report.append(flaky_writer(section, 1))
    return {"report": report, "failed": failed}

circuit approved_report(topic: str, approved: bool, note: str) -> dict[str, any] !{model.invoke}:
    budget agent_calls=3, model_calls=3, tokens=1024
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/langgraph-orchestrator-worker) contains 1 admitted source files and 2 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `main`
- `native-agent`
- `native-binary`
- `native-clock`
- `native-code`
- `native-config`
- `native-crypto`
- `native-csv`
- `native-db`
- `native-env`
- `native-event`
- `native-fs`
- `native-http`
- `native-io`
- `native-json`
- `native-log`
- `native-mcp`
- `native-memory`
- `native-net`
- `native-observe`
- `native-package`
- `native-path`
- `native-physics`
- `native-proc`
- `native-protocol`
- `native-receiver-bytes`
- `native-receiver-code`
- `native-receiver-dict`
- `native-receiver-list`
- `native-receiver-model`
- `native-receiver-physics-field`
- `native-receiver-physics-group`
- `native-receiver-physics-network`
- `native-receiver-physics-particles`
- `native-receiver-quantity`
- `native-receiver-signal`
- `native-receiver-str`
- `native-receiver-structtype`
- `native-receiver-task`
- `native-receiver-tensor`
- `native-semantic`
- `native-simulation`
- `native-skills`
- `native-sql`
- `native-stream`
- `native-toml`
- `native-tools`
- `native-truth`
- `native-ui`
- `native-yaml`
