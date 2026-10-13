---
title: "agent-software"
description: "Deterministic consumer. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 12
---

> Deterministic consumer. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **scripted-software-consumer**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/agent-software/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/agent-software/src/main.sema), lines 1–80 of 124. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Explicit synthetic explorer/engineer/hardener consumer, not a deployed patch.

verified is the supplied synthetic protocol verdict, never a build/test result.
The hardener preserves it verbatim; an executable guard rejects false rather
than allowing an equality postcondition to repair it into approval.
"""
assure silver
model explorer_model = model("explorer-model")
model engineer_model = model("engineer-model")
model reviewer_model = model("reviewer-model")

struct ChangeRequest:
    goal: str

struct PatchArtifact:
    summary: str
    verified: bool

def inspect(query: str) -> str !{}:
    ensure result == "project evidence for " + query
    return "project evidence for " + query

@provides("agent.execute")
def software_fixture(packet: dict[str, any]) -> any !{}:
    name = packet["agent"]
    ensure name == "explorer" or name == "engineer" or name == "hardener"
    if name == "explorer":
        request = packet["inputs"]["request"]
        ensure len(request.goal) > 0
        return inspect(request.goal)
    if name == "engineer":
        evidence = packet["inputs"]["evidence"]
        ensure evidence.startswith("project evidence for ") and len(evidence) > len("project evidence for ")
        return PatchArtifact(summary="Synthetic reviewed proposal: " + evidence, verified=true)
    return packet["inputs"]["patch"]

agent explorer(request: ChangeRequest) -> str by explorer_model:
    sem "Inspect explicit read-only synthetic consumer context"
    use tools [inspect]
    budget model_calls=2, tokens=512

agent engineer(evidence: str) -> PatchArtifact by engineer_model:
    sem "Produce a synthetic proposal bound to supplied context; no file modification claim"
    budget model_calls=2, tokens=1024

agent hardener(patch: PatchArtifact) -> PatchArtifact by reviewer_model:
    sem "Synthetic consumer review retains the supplied verification gate"
    budget model_calls=2, tokens=768

def engineer_patch(evidence: str) -> PatchArtifact !{model.invoke}:
    require evidence.startswith("project evidence for ") and len(evidence) > len("project evidence for ")
    proposal = engineer(evidence)
    ensure proposal.summary == "Synthetic reviewed proposal: " + evidence
    ensure proposal.verified
    return proposal

def harden_patch(patch: PatchArtifact) -> PatchArtifact !{model.invoke}:
    reviewed = hardener(patch)
    # Statement-position bare boolean: no model postcondition repair applies.
    ensure reviewed.verified
    ensure reviewed == patch
    return reviewed

circuit deliver(request: ChangeRequest) -> PatchArtifact !{agent.spawn, model.invoke}:
    budget agent_calls=4, spawn_depth=1, model_calls=8, tokens=6000
    require len(request.goal) > 0
    evidence = explorer(request)
    ensure evidence == inspect(request.goal)
    implementation = spawn engineer_patch(evidence)
    patch = implementation.join()?
    return harden_patch(patch)

def main() -> PatchArtifact !{agent.spawn, model.invoke, observe.record}:
    proposal = deliver(ChangeRequest(goal="add bounded retry handling"))
    print(proposal.summary)
    return proposal

test "owned pipeline carries actual request-derived evidence into the proposal":
    first = deliver(ChangeRequest(goal="alpha"))
    changed = deliver(ChangeRequest(goal="beta"))
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/agent-software) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
