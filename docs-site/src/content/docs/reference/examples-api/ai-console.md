---
title: "ai-console"
description: "Deterministic console. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 13
---

> Deterministic console. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **deterministic-console**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/ai-console/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/ai-console/src/main.sema), lines 1–80 of 100. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""
AI console — an end-to-end tour of Sema's native AI capabilities.

Exercises, in one deterministic program (no external models required):
- prompt templates + composition debugging (§5.14)
- native multimodal messages with a checked file attachment (§5.49)
- LLM token streaming and batched/distributed generation (§5.25, §5.50)
- reduced-precision numeric widths and operator overloading (§3.1)

Run it, then inspect `.sema/runs/<run-id>/journal.jsonl` to see every template render (with its
roles + token estimate + composition warnings) and model call recorded.
"""

import math

# ---- a typed vector with overloaded operators (§3.1) ---------------------

struct Vec3:
    x: f64
    y: f64
    z: f64

operator +(a: Vec3, b: Vec3) -> Vec3:
    return Vec3(x=a.x + b.x, y=a.y + b.y, z=a.z + b.z)

operator *(a: Vec3, k: f64) -> Vec3:
    return Vec3(x=a.x * k, y=a.y * k, z=a.z * k)

def magnitude(v: Vec3):
    return math.sqrt(v.x * v.x + v.y * v.y + v.z * v.z)

# ---- a prompt template (§5.14) -------------------------------------------

template assistant_system(domain: str) -> Prompt[str]:
    role system:
        text f"You are a precise assistant for {domain}."
        text "Cite evidence and refuse unsupported claims."
    role developer:
        text "Prefer concise answers."

test "vector operators and magnitude preserve numeric semantics":
    a = Vec3(x=1.0, y=2.0, z=2.0)
    b = Vec3(x=0.0, y=0.0, z=1.0)
    result = (a + b) * 2.0
    ensure [result.x, result.y, result.z] == [2.0, 4.0, 6.0]
    ensure magnitude(a) == 3.0

test "prompt composition exposes roles, attachment evidence, and clean diagnostics":
    system_prompt = assistant_system("logistics")
    user_prompt = message("user", ["Answer from the attachment.", attachment("facts.txt")])
    composed = compose([system_prompt, user_prompt])
    ensure composed.roles == ["system", "developer", "user"]
    ensure composed.valid and len(composed.warnings) == 0
    ensure composed.text.contains("the port closes at 18:00")
    ensure composed.text.contains("customs clearance takes 2 days")

test "explicit deterministic generation preserves batch cardinality and stream bounds":
    chunks = generate_stream("Summarize the logistics plan", 24)
    replies = generate_batch(["classify: urgent", "classify: routine", "classify: hold"], 16)
    ensure 0 < len(chunks) <= 24
    ensure len(replies) == 3
    ensure all(len(reply) > 0 for reply in replies)

def main() !{model.invoke, fs.read, observe.record}:
    # 1) Operators + reduced-precision widths.
    a = Vec3(x=1.0, y=2.0, z=2.0)
    b = Vec3(x=0.0, y=0.0, z=1.0)
    c = (a + b) * 2.0
    log.info("vectors", sum_scaled=[c.x, c.y, c.z], mag=magnitude(a))
    log.info("widths", f16=f16(0.1), bf16=bf16(0.1), f8=f8(1000.0), i8=i8(200), u8=u8(300))

    # 2) Prompt template + composition debugging.
    sys = assistant_system("logistics")
    log.info("prompt", roles=sys.roles, tokens=sys.tokens, valid=sys.valid)

    # 3) Checked multimodal attachment. Real image/audio inference is exercised
    # by examples/sdk-multimodal with its model-specific fixtures.
    msg = message("user", [
        "Given the attached context, answer the question.",
        attachment("facts.txt"),
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/ai-console) contains 1 admitted source files and 1 admitted data files. No source or data is silently treated as optional.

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
