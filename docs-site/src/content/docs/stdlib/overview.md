---
title: std.overview
description: How the Sema standard library works — written in Sema, embedded in the compiler, imported via from std.<module> import ….
sidebar:
  order: 1
---

The Sema standard library is a small set of neurosymbolic building blocks —
calibrated confidence, memoization, structured reports, agentic loops, usage
accounting, provenance, and collection helpers. What makes it unusual is what it
is *made of*: **the standard library is written in Sema.** Every module you see
here has a `.sema` source file that you can read, and the logic in it — a Beta
prior, a token price, a render layout — is expressed in the language, not buried
in the runtime.

## How it works

Each module lives in `crates/sema-runtime/assets/stdlib/sema/<module>.sema` and ships **embedded in the
compiler** (injected via `crates/sema-runtime/src/stdlib.rs`). There is nothing
to install. Any project can bring a module in with an explicit import:

**Import fragment — these are public imports, composed with the real `stdlib-imports` context fixture; this block alone has no entry point.**

```sema
from std.belief import Belief, prior
from std.cache import memoize
from std.document import Report, render
from std.agent_loop import loop_until
```

Sema draws a clean line between two kinds of dependency (spec §5.35). **Effect
capabilities** — `fs`, `net`, `model`, `memory`, … — are authorized by the
`!{...}` effect row on a function and stay ambient. **Standard-library modules**
are APIs you call, so they must be named in an explicit `import`, exactly as in
Python. Using a `std` module without importing it is a `NameError` with an
actionable hint, never a silent fallback.

:::note[The stdlib is a native Sema package]
The `std` package is a *native Sema package* (spec §5.46) — a directory of
`src/*.sema` — that happens to ship inside the compiler rather than in
`.sema/packages/`. Because its components are expressed in Sema, their parameters
and logic are changeable in the language, and **a user module of the same stem
shadows the stdlib one**. If you define your own `belief` module in your project,
your version wins.
:::

## Why it exists

Each module replaces code that AI applications otherwise hand-roll again and
again — a bespoke confidence tracker, a pickle-path cache, regex repair of
freeform model markdown, a 300-line while loop, `(result, usage)` tuple
threading, citation-id bookkeeping. Standardizing these as small, inspectable,
readable Sema components makes the neurosymbolic parts of a program legible and
reusable instead of copy-pasted.

## 22 embedded modules, seven narrative guides

| Module | What it gives you | Narrative | Generated API |
|---|---|---|---|
| `belief` | Beta-Bernoulli calibrated confidence | [std.belief](/stdlib/belief/) | [API](/reference/stdlib-api/belief/) |
| `cache` | Memoization decorators (in-run + on-disk) | [std.cache](/stdlib/cache/) | [API](/reference/stdlib-api/cache/) |
| `collections` | Small pure list/string helpers | [std.collections](/stdlib/collections/) | [API](/reference/stdlib-api/collections/) |
| `document` | Typed report IR + deterministic render | [std.document](/stdlib/document/) | [API](/reference/stdlib-api/document/) |
| `agent_loop` | The agentic loop as a combinator | [std.agent_loop](/stdlib/agent_loop/) | [API](/reference/stdlib-api/agent_loop/) |
| `usage` | Model usage accounting + pricing | [std.usage](/stdlib/usage/) | [API](/reference/stdlib-api/usage/) |
| `provenance` | Citation-id mapping + rewrite | [std.provenance](/stdlib/provenance/) | [API](/reference/stdlib-api/provenance/) |

## Narrative pages vs. the API reference

The seven modules in the table have narrative guides. The embedded inventory is
**22 native Sema modules**: `adaptive_dynamics`, `agent_loop`, `agents`, `algebra`,
`belief`, `binary`, `cache`, `circuits`, `collections`, `completion`, `crypto`,
`document`, `epistemic`, `files`, `inference`, `json`, `provenance`, `toml`, `units`,
`usage`, `web`, and `world_model`. These are Sema source modules, not a count of
native Rust namespaces such as `physics` or `tensor`.

Narrative pages motivate selected APIs. Generated API pages are emitted by
`sema doc` from the embedded sources and cover all 22 modules in a complete site
generation. Consult the generated page for signatures and effect rows, and the
source for visibility: a reflected private helper is not a public import. A
generated page is a source snapshot, not an independent guarantee against drift.

:::note[Evidence has a boundary]
`examples/neurosymbolic-port/` contains ten port patterns. The harness
`crates/sema-runtime/tests/equiv_neurosymbolic.rs` compares deterministic outputs
against committed Python-reference goldens (numeric fields within `1e-6`, other
fields exactly) and has separate behavioral checks for embedding deduplication
and metering. This is bounded fixture evidence, not proof for every input, all
22 modules, live model behavior, or scientific validity. No fresh execution result
is asserted by this inventory.
:::
