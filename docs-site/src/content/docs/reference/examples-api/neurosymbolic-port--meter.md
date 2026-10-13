---
title: "neurosymbolic-port--meter"
description: "Meter. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 33
---

> Meter. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-neurosymbolic-vector**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/neurosymbolic-port/meter/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/neurosymbolic-port/meter/src/main.sema), lines 1–42 of 42. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Neurosymbolic port ① (ambient) + ② (scope) — usage meter & budget as scopes.

Agent codebases typically thread `(result, usage)` tuples through every call and
sum `total_usage += usage`, backed by a heavyweight framework usage tracker built
on runtime tracing hacks. In Sema, `with meter as u:` makes usage ambient — every
model call in the block accrues to `u` (`u.total_calls`, `u.prompt_tokens`,
`u.total_tokens`, `u.cost`), and `with budget(...)` hard-caps spend, raising
`BudgetExceeded` when a call would overspend. No tuples, no global trace hook.

This is a Sema behavioral test (the accumulation *math* was already proven
equivalent to an accumulating usage record in `usage/`); here we prove the scope
wiring: calls are attributed to the enclosing meter, and the budget cap fires.
Token counts use the one unit every meter and budget shares (LANGUAGE §5.54):
ceil(UTF-8 bytes / 4) in the deterministic backend, the model's tokenizer when
a real model is loaded.
"""

# Over-spend a call budget: the second call is refused before it runs.
def over_budget() !{model.invoke}:
    with budget(model_calls=1) as b:
        generate("a b", 8)
        generate("c d", 8)     # pre-flight: 1 spent of model_calls=1 -> BudgetExceeded

def main() !{model.invoke}:
    mut calls = 0
    mut prompt = 0
    with meter as u:
        generate("alpha beta gamma", 16)   # 16 bytes -> 4 tokens
        generate("one two", 16)            # 7 bytes -> 2 tokens
        calls = u.total_calls
        prompt = u.prompt_tokens

    mut raised = 0
    expect over_budget():
        raised = 0
    except BudgetExceeded as e:
        raised = 1

    return "calls=" + str(calls) + "\nprompt_tokens=" + str(prompt) + "\nbudget_raised=" + str(raised)

test "ambient usage is attributed and budget overflow is typed":
    ensure main() == "calls=2\nprompt_tokens=6\nbudget_raised=1"
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/neurosymbolic-port/meter) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
