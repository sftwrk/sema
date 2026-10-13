---
title: "agent-research"
description: "Deterministic consumer. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 10
---

> Deterministic consumer. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **scripted-research-consumer**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/agent-research/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/agent-research/src/main.sema), lines 1–80 of 100. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Explicit synthetic durable research fan-out/fan-in consumer profile.

The local provider requires nonempty questions and attributable source records.
It preserves actual question order, not live research truth or source quality.
Executable result guards and authored positive/negative tests cover this admitted
domain; unrestricted strings are not falsely promised as valid fixture inputs.
"""
assure silver
model research_model = model("research-model")
model writer_model = model("writer-model")

def search(query: str) -> str !{}:
    ensure result == "source:" + query
    return "source:" + query

@provides("agent.execute")
def research_fixture(packet: dict[str, any]) -> any !{}:
    name = packet["agent"]
    ensure name == "researcher" or name == "writer"
    if name == "researcher":
        question = packet["inputs"]["question"]
        ensure len(question) > 0
        return search(question)
    evidence = packet["inputs"]["evidence"]
    ensure len(evidence) > 0
    ensure all(item.startswith("source:") and len(item) > len("source:") for item in evidence)
    return "Synthetic synthesis: " + " | ".join(evidence)

agent researcher(question: str) -> str by research_model:
    sem "Synthetic local fixture attribution, not live research accuracy"
    use tools [search]
    budget model_calls=2, tokens=512

agent writer(evidence: list[str]) -> str by writer_model:
    sem "Synthetic fixture synthesis retaining exact supplied provenance"
    budget model_calls=1, tokens=512

def research_question(question: str) -> str !{model.invoke}:
    require len(question) > 0
    evidence = researcher(question)
    ensure evidence == search(question)
    return evidence

def write_synthesis(evidence: list[str]) -> str !{model.invoke}:
    require len(evidence) > 0
    require all(item.startswith("source:") and len(item) > len("source:") for item in evidence)
    synthesis = writer(evidence)
    ensure synthesis == "Synthetic synthesis: " + " | ".join(evidence)
    return synthesis

circuit synthesize(questions: list[str]) -> str !{model.invoke}:
    budget agent_calls=8, model_calls=16, tokens=8000
    require len(questions) > 0
    require all(len(question) > 0 for question in questions)
    evidence = parallel [research_question(question) for question in questions]
    return write_synthesis(evidence)

def main() -> str !{model.invoke, observe.record}:
    synthesis = synthesize(["energy storage", "grid reliability", "source quality"])
    print(synthesis)
    return synthesis

test "fixture research retains real supplied question order and evidence":
    first = synthesize(["alpha", "beta"])
    changed = synthesize(["beta", "alpha"])
    ensure first == "Synthetic synthesis: source:alpha | source:beta"
    ensure changed == "Synthetic synthesis: source:beta | source:alpha"
    ensure first != changed
    ensure synthesize(["alpha", "alpha"]) == "Synthetic synthesis: source:alpha | source:alpha"

test "empty questions reject at the executable boundary":
    mut empty_rejected = false
    expect ignored = synthesize([""]):
        pass
    except ContractViolation as error:
        empty_rejected = true
    ensure empty_rejected
    mut list_rejected = false
    expect ignored = synthesize([]):
        pass
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/agent-research) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
