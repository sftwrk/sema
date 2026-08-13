# Neurosymbolic patterns — collapsing framework boilerplate into Sema

This note captures how the boilerplate patterns that accumulate in Python
neurosymbolic and agentic codebases map onto Sema, which shortcomings that exposes
in the language, and the new constructs that close them. Every claim here is
backed by a runnable, tested corpus under
[`examples/neurosymbolic-port/`](../examples/neurosymbolic-port/), whose Sema
implementations are proven equivalent to Python reference implementations of the
same patterns (`crates/sema-runtime/tests/equiv_neurosymbolic.rs`).

## Root cause of the boilerplate

A neurosymbolic framework hosted in Python becomes a *library pretending to be a
language*. Because Python has no neurosymbolic constructs:

1. **Operations are objects.** Every idea becomes a class with `__init__` (config)
   + `forward` (body) + a ritual coercion of the argument into the framework's
   wrapper type. Extract, translate, choose, any, map, … each end up a whole class
   wrapping a single method call.
2. **Cross-cutting concerns have no home.** A heavyweight framework usage tracker
   installs a global `sys.settrace`; chunked-map and capability-toggling helpers
   walk `inspect.currentframe()`; dynamic backend selection juggles a `ContextVar`.
   These are workarounds for *scoping* and *observability* the runtime should own.
3. **Values are inert.** Usage, confidence, and provenance aren't attributes of
   results, so they are threaded by hand as `(output, usage record)` tuples and
   rebuilt with URL→ID rewriting.

Sema was built to make all three the language's job.

## The catalog collapses to the language

Most of a mature framework's component catalog is *not application code* — it is
a catalog of operations that Sema has as verbs. It should not be reimplemented; it
should be **deleted** and replaced with native constructs:

| Framework boilerplate pattern | Sema native |
|---|---|
| One class per semantic operation: extract, translate, choose, outline, clean, compose, map, include/exclude filter, query, style, convert, cluster, embed, similarity and in-context classification | `semantic.*` verbs + `~=` (§5.30, §5.1) |
| Boolean aggregation, lambda wrappers, sequential and process-pool composition classes | `any`/`all`, lambdas, `\|>` pipelines, `parallel` (§5.17) |
| Retry-wrapper and self-prompting classes | `supervise` / `heal` (§5.11) |
| Ad-hoc prompt-defined callables, data preparation, expression builders, JSON parsers | `simulate def … by model` + `sem` + `ensure`/`check semantics` + typed decode (§5.5, §5.22) |
| Context-window-aware chunked map built on frame inspection | native streams + compaction (§5.25, §5.37) |
| Tracing and logging wrapper classes | `trace` keyword (§5.48) + `log` (§5.27) |
| A class that disables model-backed primitives | `policy` forbidding `model.invoke` (§5.8) |
| A context manager that swaps the active engine | `with models.x` scope / `@provides` (§5.6, §5.52) |

Example — an operation that costs a whole class in a framework is a verb in Sema.
In the framework form, a translate operation is a class whose constructor stores
the target language, whose body coerces its argument into the wrapper type, checks
whether the text is already in that language, and otherwise delegates to a single
method call. In Sema that is one line:

```sema
semantic.translate(text, to="English")
```

## The six patterns (things that don't just vanish)

A conventional Python research pipeline is real application logic. ~40% of it is ceremony a neurosymbolic
language should absorb. Each pattern below has a runnable port + equivalence test.

### ⑤ belief — first-class calibrated confidence  *(ported + equiv)*
The pipeline hand-rolls a Beta-Bernoulli confidence tracker. In
Sema it is a small struct with methods; the numerics are proven identical.
Sema already calibrates `~=` scores and attaches an *uncertainty field* to every
`simulate` result (§5.5) — the natural home for promoting `belief` to a built-in
that drops straight into a stop condition.

### ⑥ provenance — citations that travel with the value  *(core ported + equiv)*
The pipeline manages global citation ids with hand-rolled citation-id allocation
and marker rewriting (reverse-position splicing). The port proves the
logic in a few Sema functions. **Proposed:** since Sema already records *segment
provenance* on interpolated strings and template slots (§5.13/§5.14), extend it so
a `Fact` carries its `Source` and sources dedup by URL automatically — then the
id-rewriting bookkeeping disappears entirely.

### ① usage — ambient metering  *(shipped: core equiv + ambient scope)*
A heavyweight framework usage tracker (per-provider token parsing behind a
`sys.settrace` hook) plus an accumulating usage record exist to accumulate usage;
callers thread `(result, usage)` tuples and `total += usage`. The `usage/` port
proves the accumulation + cost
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
The search loop recomputes `budget_consumed = min(1, max(iter_ratio, time_ratio))`
by hand (proven in `budget/`). The **`with budget(tokens=N, calls=M) as b` scope**
(§3.6) now hard-caps aggregate spend: a model call that pushes past the cap raises
`BudgetExceeded` rather than overspending. Meters/budgets nest; each call
attributes to all enclosing frames.

### ③ cache — memoization as a decorator  *(ported + equiv)*
A hand-rolled pickle memoization helper, keyed on stringly-built cache paths
rebuilt at every step, is the usual form. It turned out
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
easy to reason about. Proven equivalent to the termination logic of a long
hand-rolled agentic search loop (including the IEEE-754 threshold edge case,
which the equivalence test pinned down — both stop at iteration 4, not 3).

```sema
step = lambda s: LoopState(i=s.i+1, facts=s.facts+facts_per[s.i], belief=s.belief.bumped(decisions[s.i]))
done = lambda s: s.belief.confidence() >= threshold
r = loop_until(LoopState(i=0, facts=0, belief=Belief(alpha=1.0, beta=1.0)), len(decisions), step, done)
```

*(Shipped: a `loop … until <cond> [max_iters N]:` **surface statement** (§5.29) for
the imperative, state-mutating form — the body runs, then the condition is checked
(do-until), bounded by `max_iters`. The value-returning functional form stays the
`loop_until` combinator. `examples/research-agent` uses the surface syntax.)*

## From the compose stage

Two more patterns surfaced analyzing the report-composing stage.

### ⑦ typed document IR + deterministic render  *(ported + equiv)*
Hand-rolled markdown report assembly builds output by appending to a `parts` list
and then `re.sub`-repairing the LLM's freeform markdown (nested lists, stray `•`
bullets, blank lines around `---`); table insertion does positional surgery to place
tables. The smell: **the document is a string**, so structure is reconstructed with
regex and index math. The fix: the model fills a **typed** document (sections,
paragraphs, tables, citations) and rendering to markdown/HTML/LaTeX is a pure,
deterministic function — no regex repair, and table/citation placement is
structural, not positional. The `document/` port renders a `Report` exactly like the
hand-rolled assembly it replaces (including `87.0%` formatting), proven by `equiv_document`.

### ⑧ semantic clustering / dedup  *(shipped: verbs + deterministic-core equiv)*
A hand-rolled embed-cluster-merge dedup routine embeds facts, clusters them
(HDBSCAN), LLM-merges each cluster, and rebuilds a citation map. Now:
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

- **Python reference** (`reference/*_ref.py`): a stdlib-only implementation of the
  hand-rolled pattern, written to be read. Emits `key=value` golden vectors.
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
strings. Every pattern surfaced from analyzing framework boilerplate and the
retrieve and compose stages of a conventional Python research pipeline now has a
runnable, equivalence- or behavior-tested Sema
counterpart — driven by the Sema standard library.
