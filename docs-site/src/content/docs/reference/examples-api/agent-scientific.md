---
title: "agent-scientific"
description: "Scripted scientific consumer. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 11
---

> Scripted scientific consumer. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **scripted-scientific-consumer**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/agent-scientific/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/agent-scientific/src/main.sema), lines 1–80 of 212. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Bounded scientific-agent orchestration under an explicit synthetic provider.

This finite deterministic consumer profile admits two concrete arithmetic
claims and named observations. A mismatch triggers an envelope-admitted proof
auditor and guarded revision; an agreeing observation takes the unchanged
branch. Input-sensitive @provides("agent.execute") outputs are synthetic
protocol fixtures, not ML inference, experiment validation or proof accuracy.
The verifier checks exact admitted fixture provenance. Its false outcome is
a hard failure, never rewritten into approval. Real model/scientific validity
requires separate configured producers and evidence not supplied here.
"""

from std.agents import AgentSpec, AgentEnvelope, Budget

assure silver

model monitor_model = model("monitor-model")
model writer_model = model("writer-model")
model verifier_model = model("verifier-model")
model proof_model = model("proof-model")

struct ExperimentState:
    theorem: str
    observation: str

struct ScientificIssue:
    failed: bool
    detail: str

struct ProofFinding:
    correction: str
    sound: bool

struct Paper:
    title: str
    body: str

struct Verification:
    passed: bool

agent monitor(state: ExperimentState) -> ScientificIssue by monitor_model:
    sem "Detect theorem/experiment mismatch and request intervention only on failure"
    budget model_calls=1, tokens=512

agent writer(finding: ProofFinding) -> Paper by writer_model:
    sem "Revise the paper from the proof finding and preserve the correction provenance"
    budget model_calls=2, tokens=1024

agent verifier(paper: Paper) -> Verification by verifier_model:
    sem "Apply deterministic verification first; never overrule a failed hard gate"
    budget model_calls=1, tokens=512

# Finite adapter admission is exercised by authored tests. These executable
# gates are not impossible all-string signature properties over fixture names.
def write_paper(finding: ProofFinding) -> Paper !{model.invoke}:
    require finding.sound
    draft = writer(finding)
    ensure len(draft.body) >= 1
    return draft

def verify_paper(paper: Paper) -> Verification !{model.invoke}:
    verification = verifier(paper)
    # A statement-position bare boolean guard cannot synthesize approval.
    ensure verification.passed
    return verification


def fixture_detail(theorem: str, observation: str) -> str !{}:
    ensure result == "Synthetic mismatch: " + theorem + "; " + observation
    return "Synthetic mismatch: " + theorem + "; " + observation


def fixture_correction(detail: str) -> str !{}:
    ensure result == "Synthetic correction: " + detail
    return "Synthetic correction: " + detail


@provides("agent.execute")
def scientific_fixture(packet: dict[str, any]) -> any !{}:
    """Finite declared adapter; unknown agents/inputs fail without fallback."""
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/agent-scientific) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
