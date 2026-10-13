---
title: "sdk-demo"
description: "Scripted sdk tools. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 45
---

> Scripted sdk tools. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **scripted-sdk-tools**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{"SEMA_DEBUG_SOURCE":"1","SEMA_STRICT":"1"}`.

## Source preview

Named real-context fragment: [`examples/sdk-demo/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/sdk-demo/src/main.sema), lines 1–80 of 93. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
# Canonical consumer: explicit scripted providers, no weather/model claim.
from sema_sdk.ai import ask, chat, complete, chat_stream, chat_batch, embed_text, similarity
import tools
import fs
import json

assure silver

@provides("generate")
def scripted_generate(prompt: str, max_tokens: int) -> str !{}:
    if prompt.contains("<tool_result>\nsynthetic sunny in Berlin\n</tool_result>"):
        return "synthetic sunny in Berlin"
    if prompt.contains("<tool_result>\nerror: unknown tool 'forbidden_weather'\n</tool_result>"):
        return "forbidden tool was not executed"
    if prompt.contains("<tool_result>\n"):
        return "unexpected tool result rejected"
    if prompt.contains("FORBIDDEN_TOOL_PROBE"):
        return '<tool_call>{"name":"forbidden_weather","arguments":{"city":"Berlin"}}</tool_call>'
    if prompt.contains("weather in Berlin"):
        return '<tool_call>{"name":"weather","arguments":{"city":"Berlin"}}</tool_call>'
    if prompt.contains("batch one"):
        return "scripted batch one"
    if prompt.contains("batch two"):
        return "scripted batch two"
    if prompt.contains("stream probe"):
        return "scripted stream"
    if prompt.contains("completion probe"):
        return "scripted completion"
    if prompt.contains("hello"):
        return "scripted hello"
    return "undeclared scripted input rejected"

@provides("embed")
def scripted_embed(text: str) -> list[f64] !{}:
    return [float(len(text)), 1.0]

def exercise() !{model.invoke, model.load, model.embed, proc.run, fs.read, ffi.call, fs.write}:
    mut actions: list[str] = []
    def weather(city: str) -> str !{}:
        sem "Synthetic demonstration data; never live weather"
        actions.append(city)
        return "synthetic sunny in " + city
    hello = chat("hello")
    completion = complete("completion probe", 32)
    streamed = "".join(chat_stream("stream probe", 32))
    batched = chat_batch(["batch one", "batch two"], 32)
    ensure hello == "scripted hello"
    ensure completion == "scripted completion"
    ensure streamed == "scripted stream"
    ensure batched == ["scripted batch one", "scripted batch two"]
    ensure embed_text("a") == [1.0, 1.0]
    ensure embed_text("abcd") == [4.0, 1.0]
    ensure embed_text("a") != embed_text("abcd")
    ensure abs(similarity("same", "same") - 1.0) < 0.000000001
    called = tools.run("weather in Berlin", [weather], max_steps=4)
    ensure called.get("status") == "final"
    ensure called.get("answer") == "synthetic sunny in Berlin"
    trace = called.get("trace")
    ensure len(trace) == 1
    ensure trace[0].get("tool") == "weather"
    ensure trace[0].get("arguments").get("city") == "Berlin"
    ensure trace[0].get("result") == "synthetic sunny in Berlin"
    ensure trace[0].get("truncated") == false
    ensure actions == ["Berlin"]
    ensure ask("weather in Berlin", [weather]) == "synthetic sunny in Berlin"
    ensure actions == ["Berlin", "Berlin"]
    mut strict_denied = false
    mut soft_denial = None
    expect denied_call = tools.run("FORBIDDEN_TOOL_PROBE", [weather], max_steps=4):
        soft_denial = denied_call
    except StrictDegrade:
        strict_denied = true
    # The callback has no filesystem authority: action proof is captured state.
    # Assertion errors cannot be swallowed by the tool-operation catch.
    ensure actions == ["Berlin", "Berlin"]
    if not strict_denied:
        ensure soft_denial.get("answer") == "forbidden tool was not executed"
        ensure soft_denial.get("trace")[0].get("tool") == "forbidden_weather"
        ensure soft_denial.get("trace")[0].get("result").contains("unknown tool")
    marker = "<tool_result>\n" + trace[0].get("result") + "\n</tool_result>"
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/sdk-demo) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
