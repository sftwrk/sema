# Neurosymbolic patterns in Sema, with equivalence tests

This directory demonstrates that each `std.*` module reproduces the behaviour of
the hand-rolled Python pattern it replaces, **proven by golden-vector
equivalence** on their deterministic cores.

## Why these patterns

A neurosymbolic framework hosted in Python becomes a library pretending to be a
language: every idea is a class with `__init__` + `forward`, and cross-cutting
concerns (usage, confidence, provenance) are smuggled in via `sys.settrace`, frame
inspection, and hand-threaded `(result, usage)` tuples. Sema makes those the
language's job. The six patterns identified in the design note
([`docs/DESIGN-NEUROSYMBOLIC-PATTERNS.md`](../../docs/DESIGN-NEUROSYMBOLIC-PATTERNS.md)):

| # | Pattern | Replaces | Status |
|---|---------|----------|--------|
| ⑤ | `belief` | a hand-rolled Beta-Bernoulli confidence tracker | **ported + equiv** (`belief/`) |
| ⑥ | provenance | hand-rolled citation-id allocation and marker rewriting | **ported + equiv** (`provenance/`) |
| ① | usage | a heavyweight framework usage tracker + an accumulating usage record | **core ported + equiv** (`usage/`) |
| ② | budget | hand-rolled `budget_consumed` ratio arithmetic | **core ported + equiv** (`budget/`) |
| ③ | `memoize` decorator | a hand-rolled pickle memoization helper | **ported + equiv** (`cache/`) |
| ④ | `loop_until` combinator | a long hand-rolled agentic search loop | **ported + equiv** (`loop/`) |

③ and ④ turned out **better as library forms than as new syntax**: caching is a
`memoize` decorator over the `memory` store (users can write TTL/namespaced
variants as ordinary decorators), and the agentic loop is a reusable
`loop_until(init, max_iters, step, done)` combinator with immutable state
threading. No parser changes; fully inspectable and debuggable. Optional
`loop … until <cond>` surface sugar can desugar to the combinator later.

Two more, from the **compose** stage:

| # | Pattern | Replaces | Status |
|---|---------|----------|--------|
| ⑦ | typed document IR + deterministic render | hand-rolled markdown report assembly with regex repair | **ported + equiv** (`document/`) |
| ①② | ambient `with meter` / `with budget` scopes | `(result, usage)` tuples + `total_usage +=` + a heavyweight framework usage tracker | **shipped + behavioral test** (`meter/`) |
| ⑧ | `semantic.cluster` / `dedup` verbs | a hand-rolled embed-cluster-merge dedup routine (embed→HDBSCAN→LLM-merge) | **shipped + equiv** (`dedup/`, `purify/`) |

The ambient `with meter as u:` / `with budget(...) as b:` scopes are runtime
constructs (§3.6): every model call in the block accrues to `u`
(`u.total_calls`/`u.total_tokens`/`u.cost`), and `budget` raises `BudgetExceeded`
on overspend — no usage tuples, no `sys.settrace`. `meter/` is a Sema behavioral
test (the accumulation math itself is proven equivalent in `usage/`).

## Now driven by the Sema standard library

These ports no longer *define* the components — they `import` them from the
`std` package written in Sema and shipped with the compiler (`crates/sema-runtime/assets/stdlib/sema/*.sema`,
see LANGUAGE §5.46). So the equivalence tests prove the **stdlib itself** matches
the Python reference. A worked application built on the same stdlib —
provenance + semantic dedup + a belief-driven `loop_until` + ambient metering +
typed-document rendering — is in [`examples/research-agent`](../research-agent),
and it compiles and runs (`sema run examples/research-agent`).

Cross-run caching (`std.cache.memoize_disk`) persists results under `.sema/cache/`
so a second process reuses them; covered by `disk_cache_persists_across_runs`.

## How equivalence is proven

For each pattern:

1. `reference/<name>_ref.py` — a **stdlib-only** Python reference for the
   hand-rolled pattern, written to be read.
2. `reference/golden/<name>.txt` — `key=value` vectors emitted by the reference,
   regenerated with `reference/regen_golden.sh` (uses the repo `.venv`).
3. `<name>/src/main.sema` — the Sema port; its `main()` returns the same vector.
4. `crates/sema-runtime/tests/equiv_neurosymbolic.rs` — runs the Sema port and
   asserts its output matches the golden (numeric fields within `1e-6`, strings
   exactly). This runs in `cargo test` with **no Python or network** needed.

Only the **deterministic** cores are compared — the numerics, control flow, and
string rewriting that must be identical. The LLM verbs themselves are
non-deterministic in both systems (that is what makes them models), so exact
output equivalence there is neither expected nor tested; those are covered by
contracts (`ensure` / `check semantics`) instead.

Regenerate goldens after editing a reference:

```
examples/neurosymbolic-port/reference/regen_golden.sh
```
