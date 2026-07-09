# Neurosymbolic patterns — collapsing SymbolicAI boilerplate into Sema

This note captures how patterns from the Python **SymbolicAI** framework and a
**deep-research agent** map onto Sema, which shortcomings that exposes
in the language, and the new constructs that close them. Every claim here is
backed by a runnable, tested port under
[`examples/neurosymbolic-port/`](../examples/neurosymbolic-port/), whose Sema
implementations are proven equivalent to faithful Python references
(`crates/sema-runtime/tests/equiv_neurosymbolic.rs`).

## Root cause of the boilerplate

SymbolicAI is a *library pretending to be a language*. Because Python has no
neurosymbolic constructs:

1. **Operations are objects.** Every idea is a `class X(Expression)` with
   `__init__` (config) + `forward` (body) + a ritual `sym = self._to_symbol(sym)`.
   `Extract`, `Translate`, `Choice`, `Any`, `Map`, … are each a class wrapping one
   `sym.method()` call.
2. **Cross-cutting concerns have no home.** `MetadataTracker` installs a global
   `sys.settrace`; `Stream` and `PrimitiveDisabler` walk `inspect.currentframe()`;
   `DynamicEngine` juggles a `ContextVar`. These are workarounds for *scoping* and
   *observability* the runtime should own.
3. **Values are inert.** Usage, confidence, and provenance aren't attributes of
   results, so they are threaded by hand as `(Output, RuntimeInfo)` tuples and
   rebuilt with URL→ID rewriting.

Sema was built to make all three the language's job.

## The catalog collapses to the language

Most of SymbolicAI's ~1,880-line `components.py` is *not application code* — it is
a catalog of operations that Sema has as verbs. It should not be ported; it should
be **deleted** and replaced with native constructs:

| SymbolicAI | Sema native |
|---|---|
| `Extract, Translate, Choice, Outline, Clean, Compose, Map, IncludeFilter, ExcludeFilter, Query, Style, Convert, Cluster, Embed, SimilarityClassification, InContextClassification` | `semantic.*` verbs + `~=` (§5.30, §5.1) |
| `Any, All, Lambda, Sequence, Parallel` | `any`/`all`, lambdas, `\|>` pipelines, `parallel` (§5.17) |
| `Try, SelfPrompt` | `supervise` / `heal` (§5.11) |
| `Function, PrepareData, ExpressionBuilder, JsonParser` | `simulate def … by model` + `sem` + `ensure`/`check semantics` + typed decode (§5.5, §5.22) |
| `Stream` (frame-inspection `TrackerTraceable`) | native streams + compaction (§5.25, §5.37) |
| `Trace, Log` | `trace` keyword (§5.48) + `log` (§5.27) |
| `PrimitiveDisabler` | `policy` forbidding `model.invoke` (§5.8) |
| `DynamicEngine` | `with models.x` scope / `@provides` (§5.6, §5.52) |

Example — an operation is a whole class in SymbolicAI, a verb in Sema:

```python
class Translate(Expression):
    def __init__(self, language="English", **kwargs):
        super().__init__(**kwargs); self.language = language
    def forward(self, sym, **kwargs):
        sym = self._to_symbol(sym)
        if sym.isinstanceof(f"{self.language} text"): return sym
        return sym.translate(language=self.language, **kwargs)
```
```sema
semantic.translate(text, to="English")
```

## The six patterns (things that don't just vanish)

This deep-research agent is real application logic. ~40% of it is ceremony a neurosymbolic
language should absorb. Each pattern below has a runnable port + equivalence test.

### ⑤ belief — first-class calibrated confidence  *(ported + equiv)*
The agent hand-rolls a ~120-line `BeliefTracker` (Beta-Bernoulli posterior). In
Sema it is a small struct with methods; the numerics are proven identical.
Sema already calibrates `~=` scores and attaches an *uncertainty field* to every
`simulate` result (§5.5) — the natural home for promoting `belief` to a built-in
that drops straight into a stop condition.

### ⑥ provenance — citations that travel with the value  *(core ported + equiv)*
The agent manages global citation ids with `_build_url_to_id_mapping` +
`_rewrite_text_with_global_ids` (reverse-position splicing). The port proves the
logic in a few Sema functions. **Proposed:** since Sema already records *segment
provenance* on interpolated strings and template slots (§5.13/§5.14), extend it so
a `Fact` carries its `Source` and sources dedup by URL automatically — then the
id-rewriting bookkeeping disappears entirely.

### ① usage — ambient metering  *(shipped: core equiv + ambient scope)*
`MetadataTracker` (~470 lines of per-provider token parsing behind a `sys.settrace`
hook) + `RuntimeInfo` exist to accumulate usage; callers thread `(result, usage)`
tuples and `total += usage`. The `usage/` port proves the accumulation + cost
model; the **ambient `with meter as u` scope** (§3.6) now makes it automatic —
every model call in the block accrues to `u` (`u.total_calls`, `u.prompt_tokens`,
`u.total_tokens`, `u.cost`), no tuples, no global trace hook. Verified by
`meter_and_budget_scopes`.

```sema
with meter as u:
    analysis = breakdown(query, profiles)     # value only, no usage tuple
    facts    = extract(state, analysis)
log.info("run", tokens=u.total_tokens, cost=u.cost, calls=u.total_calls)
```

### ② budget — a hard-capping scope  *(shipped: core equiv + budget scope)*
The deep loop recomputes `budget_consumed = min(1, max(iter_ratio, time_ratio))`
by hand (proven in `budget/`). The **`with budget(tokens=N, calls=M) as b` scope**
(§3.6) now hard-caps aggregate spend: a model call that pushes past the cap raises
`BudgetExceeded` rather than overspending. Meters/budgets nest; each call
attributes to all enclosing frames.

### ③ cache — memoization as a decorator  *(ported + equiv)*
`SearchUtils.cache_or_load(cache_dir / f"deep_facts_iter[{i}]_result[{idx}].pkl", …)`
is hand-rolled memoization with stringly-built paths on every step. It turned out
**better as a library form than a language modifier**: user-defined decorators
(§5.53) + the `memory` store (§3.6) make a `memoize` decorator that applies to any
function, keyed on callee + args. No new syntax; users write TTL/namespaced/
disk-backed variants as ordinary decorators. Proven equivalent (same results, same
number of body executions).

```sema
def memoize(fn, args) -> any !{}:
    key = str(fn) + ":" + str(args)
    if memory.has(key): return memory.get(key)
    result = call(fn, args); memory.set(key, result); return result
```

*(A content-addressed `cache` modifier persisting under `.sema/cache` — reusing
the §3.4 verification cache — plus durable loop resumption remains a worthwhile
future addition for cross-run persistence; the decorator covers within-run reuse.)*

### ④ the agent loop as a combinator  *(ported + equiv)*
The breakdown→query→search→extract→decide→stop shape is ~300 lines of manual
scaffolding. Expressed in Sema as a reusable **`loop_until(init, max_iters, step,
done)` combinator** with immutable state threading, composed with the belief type
(⑤). `step`/`done` are pure lambdas over an immutable `LoopState` — Sema forbids a
lambda mutating captured state, which is what makes the loop body parallel-safe and
easy to reason about. Proven equivalent to the `_run_deep` termination logic
(including the IEEE-754 threshold edge case, which the equivalence test pinned
down — both stop at iteration 4, not 3).

```sema
step = lambda s: LoopState(i=s.i+1, facts=s.facts+facts_per[s.i], belief=s.belief.bumped(decisions[s.i]))
done = lambda s: s.belief.confidence() >= threshold
r = loop_until(LoopState(i=0, facts=0, belief=Belief(alpha=1.0, beta=1.0)), len(decisions), step, done)
```

*(Shipped: a `loop … until <cond> [max_iters N]:` **surface statement** (§5.29) for
the imperative, state-mutating form — the body runs, then the condition is checked
(do-until), bounded by `max_iters`. The value-returning functional form stays the
`loop_until` combinator. `examples/research-agent` uses the surface syntax.)*

## From the writing stage (`writing/components.py`)

Two more patterns surfaced analyzing the report-writing executor.

### ⑦ typed document IR + deterministic render  *(ported + equiv)*
`assemble_basic_answer` builds markdown by appending to a `parts` list and then
`re.sub`-repairing the LLM's freeform markdown (nested lists, stray `•` bullets,
blank lines around `---`); `_inject_tables` does positional string surgery to place
tables. The smell: **the document is a string**, so structure is reconstructed with
regex and index math. The fix: the model fills a **typed** document (sections,
paragraphs, tables, citations) and rendering to markdown/HTML/LaTeX is a pure,
deterministic function — no regex repair, and table/citation placement is
structural, not positional. The `document/` port renders a `Report` exactly like
`_assemble_report` (including `87.0%` formatting), proven by `equiv_document`.

### ⑧ semantic clustering / dedup  *(shipped: verbs + deterministic-core equiv)*
`_purify_facts` embeds facts, clusters them (HDBSCAN), LLM-merges each cluster, and
rebuilds a citation map — ~120 lines. Now:
- **Native `semantic.cluster(items, threshold)` / `semantic.dedup(items, threshold)`**
  (§5.30): single-linkage over the same calibrated cosine `~=` uses, first-seen
  order preserved. `cluster` returns groups; `dedup` keeps one representative per
  group (`unique` stays exact-match). The embed→cluster→merge pipeline collapses to
  one verb; the clustering backend is pluggable behind the same call. Tested
  behaviorally in `dedup/` (identical text groups, distinct stays separate).
- The **deterministic merge core** of purify — citation union (order-preserving
  dedup) + sequential renumber, the part that must be correct regardless of
  clustering/LLM backend — is ported in `purify/` and proven identical to
  `purify_ref.py` over a fixed clustering (`equiv_purify`). The clustering itself
  (HDBSCAN vs cosine-threshold) and the LLM merge decision are the non-deterministic
  backends, explicitly out of scope for exact equivalence.

## Equivalence methodology

Two independent implementations of each deterministic core must agree:

- **Python reference** (`reference/*_ref.py`): faithful, stdlib-only transcription
  of the original (source cited per file). Emits `key=value` golden vectors.
- **Sema port** (`<pattern>/src/main.sema`): its `main()` emits the same vector.
- **Test** (`equiv_neurosymbolic.rs`): runs the Sema port, compares to the
  committed golden (numbers within `1e-6`, strings exactly), in `cargo test` with
  no Python/network.

Only deterministic cores are compared — the numerics, control flow, and string
rewriting that *must* be identical. LLM verbs are non-deterministic in both
systems and are governed by contracts (`ensure`/`check semantics`), not by
output equivalence.

## Status

**Shipped + tested** (`equiv_neurosymbolic.rs`, 10 tests):
⑤ belief, ⑥ provenance, ① usage (core equiv **+ ambient `with meter`**),
② budget (core equiv **+ `with budget` cap scope**), ③ `memoize`, ④ `loop_until`,
⑦ typed-document render, ⑧ `semantic.cluster`/`dedup` verbs + purify merge-core
equiv. ③/④ are library forms (decorator + combinator); ①/② ambient forms and
⑧'s verbs are runtime constructs.

Also shipped: cross-run `memoize_disk` (§std.cache), the `loop … until` surface
statement (§5.29), and multi-line `sem`/`text`/`justification` via triple-quoted
strings. Every pattern surfaced from analyzing SymbolicAI + the agent's search and
writing stages now has a runnable, equivalence- or behavior-tested Sema
counterpart — driven by the Sema standard library.
