# Neurosymbolic port — SymbolicAI + deep-research agent → Sema, with equivalence tests

This directory ports patterns from the Python SymbolicAI framework and a
deep-research agent to Sema, and **proves the ports are equivalent**
to the originals on their deterministic cores.

## Why these patterns

SymbolicAI is a library pretending to be a language: every idea is a
`class X(Expression)` with `__init__` + `forward`, and cross-cutting concerns
(usage, confidence, provenance) are smuggled in via `sys.settrace`, frame
inspection, and hand-threaded `(result, usage)` tuples. Sema makes those the
language's job. The six patterns identified in the design note
([`docs/DESIGN-NEUROSYMBOLIC-PATTERNS.md`](../../docs/DESIGN-NEUROSYMBOLIC-PATTERNS.md)):

| # | Pattern | Replaces | Status |
|---|---------|----------|--------|
| ⑤ | `belief` | hand-rolled `BeliefTracker` (~120 lines) | **ported + equiv** (`belief/`) |
| ⑥ | provenance | `_build_url_to_id_mapping` + `_rewrite_text_with_global_ids` | **ported + equiv** (`provenance/`) |
| ① | usage | `MetadataTracker` (~470 lines) + `RuntimeInfo` | **core ported + equiv** (`usage/`) |
| ② | budget | deep-loop `budget_consumed` arithmetic | **core ported + equiv** (`budget/`) |
| ③ | `memoize` decorator | `SearchUtils.cache_or_load` pickle memoization | **ported + equiv** (`cache/`) |
| ④ | `loop_until` combinator | the ~300-line `_run_deep` while loop | **ported + equiv** (`loop/`) |

③ and ④ turned out **better as library forms than as new syntax**: caching is a
`memoize` decorator over the `memory` store (users can write TTL/namespaced
variants as ordinary decorators), and the agentic loop is a reusable
`loop_until(init, max_iters, step, done)` combinator with immutable state
threading. No parser changes; fully inspectable and debuggable. Optional
`loop … until <cond>` surface sugar can desugar to the combinator later.

Two more, from the **writing** stage (`writing/components.py`):

| # | Pattern | Replaces | Status |
|---|---------|----------|--------|
| ⑦ | typed document IR + deterministic render | `assemble_basic_answer`/`_assemble_report` markdown assembly + `re.sub` repair | **ported + equiv** (`document/`) |
| ①② | ambient `with meter` / `with budget` scopes | `(result, usage)` tuples + `total_usage +=` + `MetadataTracker` | **shipped + behavioral test** (`meter/`) |
| ⑧ | `semantic.cluster` / `dedup` verbs | `_purify_facts` embed→HDBSCAN→LLM-merge (~120 lines) | **shipped + equiv** (`dedup/`, `purify/`) |

The ambient `with meter as u:` / `with budget(...) as b:` scopes are runtime
constructs (§3.6): every model call in the block accrues to `u`
(`u.total_calls`/`u.total_tokens`/`u.cost`), and `budget` raises `BudgetExceeded`
on overspend — no usage tuples, no `sys.settrace`. `meter/` is a Sema behavioral
test (the accumulation math itself is proven equivalent in `usage/`).

## Now driven by the Sema standard library

These ports no longer *define* the components — they `import` them from the
`std` package written in Sema and shipped with the compiler (`crates/sema-runtime/assets/stdlib/sema/*.sema`,
see LANGUAGE §5.46). So the equivalence tests prove the **stdlib itself** matches
the reference Python. A worked application built on the same stdlib —
provenance + semantic dedup + a belief-driven `loop_until` + ambient metering +
typed-document rendering — is in [`examples/research-agent`](../research-agent),
and it compiles and runs (`sema run examples/research-agent`).

Cross-run caching (`std.cache.memoize_disk`) persists results under `.sema/cache/`
so a second process reuses them; covered by `disk_cache_persists_across_runs`.

## How equivalence is proven

For each pattern:

1. `reference/<name>_ref.py` — a faithful, **stdlib-only** transcription of the
   original Python (source cited in each file's docstring). This is the "old
   version."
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
