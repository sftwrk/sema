# Sema Toolchain — Compiler Pipeline, Verification Engine, and Developer Tooling

> **Status:** target architecture and historical design record. The current Rust reference implementation has a tree-walking interpreter, opt-in bytecode VM, checker, assurance engine, LSP, DAP, package manager, and bridge APIs; stages below remain normative targets only where the implementation ledgers say `planned` or `partial`.
> **Requirements:** [./BRIEF.md](./BRIEF.md) §3.4 (`testable`), §3.6 (`monitor`), §6 (toolchain), §7 (guarantee map).
> **Primary research inputs:** [./research/09-verification-testing.md](./research/09-verification-testing.md),
> [./research/11-semantic-memory.md](./research/11-semantic-memory.md),
> [./research/12-syntax-dx.md](./research/12-syntax-dx.md),
> [./research/03-harness-archaeology.md](./research/03-harness-archaeology.md).
> **Sibling docs:** LANGUAGE.md (syntax/keywords), RUNTIME.md (execution substrate), GOVERNANCE.md (policy/package manager), THEORY.md (guarantee map). Cross-references are forward references where those docs are being authored in parallel.

Code examples follow **canonical LANGUAGE.md syntax** except where foreign-language or manifest fragments are shown.

---

## 0. The three ruling principles

Every decision below descends from three evidence-backed commitments:

**P1 — One incremental query engine under everything.** The compiler, the LSP server, the verify engine (§3), and the Semantic Memory Graph (SMG, BRIEF §3.9) are a single Salsa-style red-green query database with different fact kinds — not four systems. rust-analyzer proves the architecture ([architecture.md](https://github.com/rust-lang/rust-analyzer/blob/master/docs/book/src/contributing/architecture.md), [Salsa red-green](https://salsa-rs.github.io/salsa/reference/algorithm.html)); research doc 11 shows it cannot be retrofitted ([11 §2.1](./research/11-semantic-memory.md)). The batch compiler is a *client* of the IDE-grade incremental core, never the other way around ([12 §8](./research/12-syntax-dx.md)).

**P2 — Deterministic posture; every LLM-assisted stage is cache-pinned and filter-wrapped.** LLM stages exist (test synthesis, `ported` translation, semantic-concern compilation) but their outputs enter the build only through content-addressed caches and deterministic execution filters — Meta's Assured-LLMSE discipline, the only pattern with production acceptance numbers (TestGen-LLM 73% engineer acceptance, [arXiv:2402.09171](https://arxiv.org/abs/2402.09171); ACH, [arXiv:2501.12862](https://arxiv.org/html/2501.12862v1)). A build never blocks on model availability; a cold cache is an *authoring event*, not a build step (§2.3).

**P3 — Speed is existential, and diagnostics are an API.** uv flipped a 30-year-old ecosystem on speed alone ([12 §5.2](./research/12-syntax-dx.md)); a slow verify loop kills the language. Budget: **< 100 ms no-op incremental check** on a warm database. And because the dominant consumers of Sema diagnostics are the self-healing runtime and LLM agents — the repair-loop bandwidth *is* the error message ([03 §5](./research/03-harness-archaeology.md)) — every diagnostic ships as structured JSON with machine-applicable fixes from v0.1 (rustc precedent, [RFC 1644](https://rust-lang.github.io/rfcs/1644-default-and-expanded-rustc-errors.html), [rustc diagnostics guide](https://rustc-dev-guide.rust-lang.org/diagnostics.html)).

---

## 1. Compiler pipeline

The pipeline is presented as stages for legibility, but per P1 it is implemented as memoized queries over one revision-stamped database; "stage N" means "the query stratum demanded by stage N+1."

| # | Stage | Class | Output artifact (public?) |
|---|-------|-------|---------------------------|
| 1 | Lex + parse (PEG; incremental, error-tolerant) | **D** | Lossless syntax tree (public) |
| 2 | AST lowering + stable symbol assignment | **D** | AST + SCIP-style symbol IDs (public, ABI) |
| 3 | Semantic graph construction (SMG L0/L1) | **D** | SMG unit subgraphs (public, queryable) |
| 4 | Name resolution, type + effect + contract well-formedness | **D** | Typed IR, diagnostics |
| 5 | Policy / capability check + completeness check | **D** | Capability manifest; hole/degenerate-body report |
| 6 | verification synthesis + execution (the verify engine, §3; surface: `assure`) | **D + LLM-cached** | Verdicts (red/amber/green), test artifacts, counterexample store |
| 7 | Distribution capture for `monitor` sites | **S (seeded)** | `DistBaseline` sketches embedded in the binary |
| 8 | `ported` translation / `native` binding resolution | **LLM-cached** or **D** (bind path) | Translated Sema units in lockfile, `TRANSLATED_FROM` provenance |
| 9 | Codegen: Cranelift tier (dev/JIT/repair) or LLVM tier (release) | **D** | Object code; see [./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) |
| 10 | Link + artifact sealing | **D** | Binary with embedded grammar version, symbol table, baselines, calibration refs |

Class legend — **D**: bit-reproducible deterministic. **LLM-cached**: LLM-assisted with the determinism contract of §2.3 (reproducible replay from content-addressed cache). **S (seeded)**: statistical sampling under pinned seeds/models; reproducible in the record-replay sense, and its outputs are *labeled* statistical in the guarantee map (BRIEF §7).

### 1.1 Stage 1–2: parsing and the AST as a public artifact

- **Grammar:** Pythonic indentation surface, PEG reference grammar with **soft-keyword machinery from day one** (CPython [PEP 617](https://peps.python.org/pep-0617/)/[PEP 622](https://peps.python.org/pep-0622/) precedent), plus a manifest `edition` field (Rust [editions](https://doc.rust-lang.org/edition-guide/editions/)) so the self-growing language (BRIEF §3.8) can add keywords forever without breakage ([12 §2.1](./research/12-syntax-dx.md)).
- **Trees are lossless and error-tolerant** (rowan pattern): whitespace/comments preserved, APIs return `(T, list[Error])`, analysis continues on broken code — mandatory because self-healing must reason about broken programs and `simulate`/`ported` output arrives malformed more often than human code ([11 §1.4](./research/11-semantic-memory.md), [12 §4.1](./research/12-syntax-dx.md)).
- **Incremental at keystroke latency** (tree-sitter-grade structural sharing). The stated invariant, extended from rust-analyzer: *typing inside a function body never invalidates global derived data — including embeddings and synthesized tests* ([12 Implications #5](./research/12-syntax-dx.md)).
- **AST is public** (BRIEF §6): stable serialization (versioned binary + JSON projection), a documented node schema, and a read API in the `sema` crate/wheel/npm package. External tools (formatters, codemod engines, agents) consume the same trees the compiler uses — no shadow parsers, which is how ecosystems drift (the OpenCode LSP-sync complaint, [03 §3.5](./research/03-harness-archaeology.md)).
- **Symbol identity is content-derived, human-readable, and part of the language ABI** (SCIP pattern, [11 §1.3](./research/11-semantic-memory.md)): traces recorded against binary N join the graph of binary N+1; Python/TS interop callers appear under the same scheme.

### 1.2 Stage 3: the semantic graph is a compiler output, not a side index

SMG construction follows research doc 11's schema wholesale: one node identity space, layered edge overlays (CPG shape, [Joern](https://docs.joern.io/)), **file/unit-incremental subgraphs with lazy cross-unit saturation** (stack-graphs invariant, [arXiv:2211.01224](https://arxiv.org/abs/2211.01224)), Glean-posture rebuildability (the graph is always a regenerable cache; deleting it is never data loss). No compiler pass writes edges outside its unit's subgraph except as partial paths. Embeddings are Adapton-style dirty-lazy — an edit dirties them; nothing recomputes until a semantic operator, test run, or healing episode demands them ([11 §2.2](./research/11-semantic-memory.md)).

### 1.3 Stage 4–5: deterministic gates

Types, effect rows, contract well-formedness, capability/policy conformance, and completeness checking are all decidable and always-on (L0 of §3). Two toolchain-specific points:

- **Contracts live in the public signature** because they are the cache keys of the entire incremental-verification economy (§3.4). This is a *toolchain* requirement imposed on LANGUAGE.md: a contract attached only to a body would destroy early cutoff ([09 §3.2, Implication #4](./research/09-verification-testing.md)).
- **Completeness checking** (BRIEF §3.10) is a compiler stage: typed holes are first-class and cheap to emit (the `todo` expression, LANGUAGE §5.7; GHC/[Rust `todo!`](https://doc.rust-lang.org/std/macro.todo.html) lineage); release builds reject reachable holes; degenerate-body lints (constant returns, parameter-ignoring bodies, catch-and-swallow, mocks escaping test scope) are decidable AST/dataflow checks ([09 §6](./research/09-verification-testing.md)). The *semantic* half of completeness is delegated to mutation adequacy in stage 6.

### 1.4 Stage 7: distribution capture

For every `monitor`-annotated site (surface keyword pending LANGUAGE.md — doc 12 flags the concurrency-vocabulary collision and recommends renaming; the toolchain is agnostic and calls this the **distribution-capture stage**): the verify engine's synthesized-input harness drives the function under pinned seeds/models and folds outputs into **sketches, never raw samples** — t-digest / count–min / centroid-over-embeddings — stored as versioned `DistBaseline` priors in SMG L1 and embedded in the release artifact ([11 §6.1, Implication #11](./research/11-semantic-memory.md)). Runtime burn-in and drift detection against the armed production null are RUNTIME.md's concern; the toolchain contract is: priors are (a) content-addressed, (b) versioned with the embedding-model hash that produced them, (c) diffable (`sema diff --distributions`, the "distribution-aware test reports" of BRIEF §6). No surveyed harness has any precedent here ([03 §6 row 20](./research/03-harness-archaeology.md)) — this stage is genuinely novel surface and carries a dedicated open question (§9).

### 1.5 Stage 8: `native` (bind) / `ported` (translate) — the fork is a toolchain decision tree

Binding (C ABI, mature implementations) is deterministic stage-4 work. Translation (LLM-assisted porting) runs under §2.3's determinism contract, gated by differential testing against the source implementation plus a synthesized verification suite (§3); on verification failure the toolchain **falls back to binding** rather than shipping an unverified translation ([./research/07-interop.md](./research/07-interop.md) decision tree). Every verified Python→Sema translation is retained as an aligned training pair for the LLM-fluency corpus (§8.3) — the toolchain is its own MultiPL-T pipeline ([arXiv:2308.09895](https://arxiv.org/abs/2308.09895)).

### 1.6 Stage 9: tiered codegen

Cranelift-class fast tier for dev builds, JIT, and — critically — **self-healing repair loops**, whose latency is bounded by compile speed; LLVM AOT for release/embedded (see [./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) for the numbers). The toolchain consequence: the repair loop and the incremental check share the same query database and the same fast backend, so a healing episode is an ordinary incremental recompile of a candidate overlay, not a special pipeline.

---

## 2. Determinism, caching, and reproducibility contract

### 2.1 Classification rule

A stage is **deterministic (D)** iff its output is a pure function of (input content hashes, toolchain version). D stages are bit-reproducible and remotely cacheable with no caveats. Everything else must satisfy §2.3.

### 2.2 What is LLM-assisted, exactly

Three stages, no more:

1. **Property/generator proposal** inside the verify engine (L1.1 of §3) — LLM-proposed properties and generators beyond the deterministic Ghostwriter tier.
2. **Semantic-concern compilation**: `semantics("...")` predicates over deterministic code compile ACH-style into targeted mutants + killing tests ([09 §2.5](./research/09-verification-testing.md)).
3. **`ported` translation** (§1.5).

Deliberately *not* LLM-assisted: parsing, type/effect/policy checking, SMG maintenance (the hot-path contract of [11 §6.3](./research/11-semantic-memory.md) bans generative calls for graph maintenance), codegen, and the runtime evaluation of `semantics` over generative outputs (that is a runtime verifier-model protocol, spec'd in RUNTIME.md/THEORY.md, not a compiler stage).

### 2.3 The determinism contract for LLM-assisted stages

Every LLM-assisted stage must satisfy all six clauses:

1. **Pinned oracles.** Model identity = content hash of weights + runtime config; recorded per artifact. No floating "latest" — ever (mirrors the model-artifact discipline in [./research/02-aion-os.md](./research/02-aion-os.md)).
2. **Content-addressed cache.** Cache key = `(semantic_hash(fn), contract_env_hash, prompt_template_version, model_hash, grammar_version, decode_params)`. Semantic hash is the α-renamed, comment/format-insensitive IR digest — refactors must not stampede the cache ([09 §7.3](./research/09-verification-testing.md)).
3. **Replay-first builds.** `sema build` consumes cached artifacts only; it never calls a model. Cache misses fail the build with a diagnostic naming the missing artifact. `sema synth` (an explicit authoring command, like `cargo update`) performs generation, filters, and cache admission. CI therefore reproduces any build from the CAS cache with zero model access, on machines with no GPU.
4. **Filter-wrapped admission.** No generated artifact enters the cache unless it passes its deterministic execution filter: tests must build, pass ×N under pinned seeds, and kill their target mutant or measurably add coverage; translations must pass differential tests. This is the load-bearing ingredient of every production result ([09 §2.5](./research/09-verification-testing.md)).
5. **Committed provenance.** Cache manifests (artifact hash, model hash, prompt version, filter results) are lockfile-adjacent (`sema.lock` section) and diff-reviewable. Upgrading the synthesis model is a visible, reviewable diff of regenerated artifacts — never a silent behavior change.
6. **Hermetic execution.** Filter runs are sandboxed and hermetic; the Bazel cached-wrong-verdict trap ([bazel#11057](https://github.com/bazelbuild/bazel/issues/11057)) is a spec-level prohibition. Generated test code runs under a compiler-owned `policy` envelope (no net, no fs outside the test sandbox) — the toolchain eats its own governance dog food.

**Conflict with the brief, resolved in the brief's favor with a sharpening.** BRIEF §6 asks for "optional LLM-assisted stages… deterministic, cached, reproducible behavior as the default posture." The evidence adds a constraint the brief doesn't state: reproducibility of LLM output via seeding alone is *not* dependable across inference engines/batching, so the contract above makes the **cache, not the model, the source of determinism**. Seeds are recorded for forensics, but replay never re-infers.

---

## 3. The verify engine (BRIEF's `testable`, now `assure`)

### 3.1 Default-on: where we overrule the brief

BRIEF §3.4 sketches `testable` as an opt-in marker. The evidence says opt-in is the wrong default: weak or absent suites demonstrably launder wrong LLM-generated code as correct (EvalPlus: 80× stronger tests drop measured pass@1 by up to ~23 points, [arXiv:2305.01210](https://arxiv.org/abs/2305.01210)), and Sema's raison d'être is that generated code flows into builds constantly. **Decision:** verification synthesis is **default-on for every function**, graded by per-module assurance level (SPARK-style bronze/silver/gold, [SPARK levels](https://docs.adacore.com/spark2014-docs/html/ug/en/usage_scenarios.html)). LANGUAGE.md has since decided the surface ([LANGUAGE §5.7/D6](./LANGUAGE.md)): the opt-in `testable` keyword is **retired**, replaced by module-level `assure bronze|silver|gold` grades, `@assure(...)` per-function escalation (raise assurance, declare coverage targets), and `@no_verify("justification")` as the explicit, greppable, release-build-rejected audited opt-out ([12 §2.3](./research/12-syntax-dx.md), [09 Implications #1/#6](./research/09-verification-testing.md)). The engine semantics below are keyword-agnostic and hold under any surface rename. **Open item owned by LANGUAGE.md:** per-function *adversarial input-class pinning* (see the §3.5 example) is engine capability with no home yet in the decided `assure` surface — the illustrative `adversarial=[...]` argument below is a proposed extension, not decided syntax.

### 3.2 Layered architecture (adopted from research doc 09 §7, normative here)

- **L0 — deterministic, always on:** types, effects, policy, contract well-formedness, holes, degenerate-body lints, AST-vs-SMG identifier validation for generated code.
- **L1 — deterministic-adversarial (the core):**
  1. **Ghostwritten properties** — deterministic templates from signatures + contract algebra ([Hypothesis Ghostwriter](https://hypothesis.readthedocs.io/en/latest/ghostwriter.html) precedent), zero LLM.
  2. **LLM-proposed properties/generators**, admitted only through §2.3 clause 4. Properties, not example tests, are the primary artifact: ~50× mutant-kill density ([OOPSLA 2025](https://dl.acm.org/doi/10.1145/3764068)).
  2b. **Authored `test` declarations** (LANGUAGE §5.7/D34) — the human-written evidence leg: run under pinned seeds + record-replay handlers, charged against the same mutation-adequacy gate (a mutant-blind test is a degenerate-body lint), and fed by L3: `sema assure --materialize` writes a red verdict's shrunk counterexample back as a permanent `test` declaration.
  3. **Concolic contract falsification** on Sema IR, with `simulate`/FFI calls as contract-summarized uninterpreted functions ([CrossHair](https://github.com/pschanely/CrossHair) pattern, fixed by owning the IR).
  4. **Budgeted coverage-guided fuzzing** of contract-annotated entry points; the corpus is the cache.
  5. **Mutation adequacy gate:** diff-based sampled mutants (Google's ~1-mutant-per-covered-line discipline, [ICSE-SEIP 2018](https://research.google.com/pubs/archive/46584.pdf)); mutants couple to 73% of real faults ([FSE 2014](https://homes.cs.washington.edu/~rjust/publ/mutants_real_faults_fse_2014.pdf)).
- **L2 — statistical:** calibrated small verifier models (MiniCheck-class, [arXiv:2404.10774](https://arxiv.org/abs/2404.10774)) sample `simulate` outputs against semantic contracts at compile time (estimating pass-rate, feeding stage-7 baselines); verdicts carry `(score, threshold, calibration_set_id, FPR/FNR)` and are typed *statistical*, never proofs.
- **L3 — adversarial-generative, background:** red-teams contracts and `semantics` predicates on idle/CI cycles; never blocks builds; **every find is distilled into a permanent L1 regression** (replayable counterexample or killed mutant). The system accretes determinism over time — the toolchain-level realization of "probabilistic under the hood, deterministic at the boundary" (BRIEF §7).

### 3.3 Verdicts: three states, no lying

`green` requires: no counterexample **and** mutation score ≥ the assurance level's threshold. Below threshold → **`amber` ("inadequate evidence")**, a first-class compiler output distinct from both pass and fail. A red is always a real, replayable failure with a shrunk counterexample and a blame label. Blame (Findler-Felleisen party labels on every call/`simulate`/FFI boundary, [ICFP 2002](https://www2.ccs.neu.edu/racket/pubs/icfp2002-ff.pdf), [POPL 2011](https://www2.ccs.neu.edu/racket/pubs/popl11-dfff.pdf)) routes three things: the error message, the self-healing target, and cache invalidation scope ([09 §4.2](./research/09-verification-testing.md)).

### 3.4 Incrementality: verification-as-query

Every verdict is a memo:

```
verify_L{n}(fn_semantic_hash, contract_env_hash, verifier_version, budget_class) -> Verdict
```

with Salsa red-green revalidation, early cutoff, and backdating. Consequences, all normative:

- **Contracts are cache firewalls.** Editing a callee's body without changing its contract never invalidates callers' verification memos — this *is* BRIEF §3.4's "unchanged paths are not re-tested," made precise ([09 §3.2](./research/09-verification-testing.md)).
- **Durability tiers:** stdlib/locked deps = high; project contracts = medium; bodies under edit = low. A verifier-model bump is a durability event dirtying only L2 memos keyed on that model — not a cache flush.
- **Counterexamples never expire.** The counterexample/killed-mutant store is a content-addressed, append-only regression obligation set, shared across machines and CI (Bazel remote-cache pattern, [docs](https://bazel.build/remote/cache-remote)).

### 3.5 CI story

Two-level composition ([09 §7.3.6](./research/09-verification-testing.md)): coarse **target determination** from the commit diff ([target-determinator](https://github.com/bazel-contrib/target-determinator), [buck2-change-detector](https://github.com/facebookincubator/buck2-change-detector)) selects affected modules; inside each, the query engine revalidates memos against the shared remote CAS. CI runs `sema verify --frozen` (replay-only per §2.3.3); a PR's verification delta renders as: memos revalidated / re-run / newly amber / newly red, plus the mutation-score movement — the review unit is *verification state change*, not test-log diffs. L3 adversarial cycles run on a scheduled lane and file their finds as new L1 obligations in ordinary PRs.

Illustrative surface (grades per [LANGUAGE §5.7](./LANGUAGE.md); the `adversarial=[...]` argument is a proposed extension pending LANGUAGE.md, per §3.1):

```python
# illustrative; assure surface decided in LANGUAGE §5.7, adversarial pinning still pending there
@assure(silver, adversarial=["unicode", "injection"])
def parse_migration(src: str) -> Migration:
    require len(src) > 0
    ensure result.statements != []
    semantics("output describes a valid SQL migration")  # compiles ACH-style:
    ...                                                  # targeted mutants + killing tests

# sema verify → parse_migration: GREEN (mutation 0.87 ≥ 0.80 silver; 14 properties,
#   2 ghostwritten + 12 admitted via filters; 0 counterexamples; L2 pass-rate 0.98 ± CI)
```

---

## 4. Public APIs: AST, semantic graph, refactoring

The SMG *is* the dependency/refactoring API (BRIEF §6 "AST as public first-class artifact; dependency graphs, stack-trace linkage, native refactoring support"). One API surface, four consumer classes (LSP, healer, CLI, external agents):

- **`sema.ast`** — lossless tree read/write; mutations only through **transactional edits**: an edit either passes parse+type+contract gates atomically or is rejected with structured diagnostics ("Your changes have NOT been applied" as an API contract). This generalizes the SWE-agent lint gate — the single highest-value enforcement mechanism found in any harness (+3.0 pp from a syntax gate alone; 51.7% of trajectories contain failed edits that compound, [arXiv:2405.15793](https://arxiv.org/abs/2405.15793); [03 §3.4, Implication #4](./research/03-harness-archaeology.md)) — to *all* mutation, human, agent, or healer.
- **`sema.graph`** — typed queries over SMG: def/ref, call/data-dep closure, "everything downstream of this policy node," contract environments, `TRANSLATED_FROM`/PROV provenance chains, trace joins by symbol ID.
- **`sema.refactor`** — rename/extract/inline/signature-change built on the above, plus **semantic diff** (BRIEF §6): diffs computed on semantic hashes + contract deltas + distribution-baseline deltas, so "reformatted" ≠ "changed" and "contract narrowed" is a headline, not a hunk.
- **`sema.context`** — **context assembly as a language-level primitive**: budgeted personalized-PageRank from seed nodes (a failing frame, a diagnostic, a task description) over the typed graph, returning a token-budgeted, deterministic, LLM-free context pack ([11 Implication #10](./research/11-semantic-memory.md)). This is "Aider's repomap, but true" ([03 §3.3/Implication #5](./research/03-harness-archaeology.md)): compiler ground truth replaces identifier-string heuristics. It deletes the largest chunk of every surveyed harness and is the standard input to `simulate` calls, healing episodes, and external agents alike.

All four are exposed identically in-process (Rust), via the C ABI, and through the interop shells (Python wheel / npm package), and drivable from the CLI (`sema query`, `sema refactor`, `sema context`).

---

## 5. LSP server

### Shipped static project intelligence

`sema-lsp index <project-or-workspace>` and `sema lsp index <project-or-workspace>`
emit the same `sema.project-graph/v1` snapshot consumed by the stdio LSP
(`sema-lsp`, `sema-lsp --stdio`, or `sema lsp --stdio`). Workspace discovery
finds bounded `sema.toml` projects; nested projects retain separate identities.
Project/test discovery, installed-package reachability, import spelling and
source confinement reuse the runtime loader's **non-executing** catalog.
`sema check` consumes that catalog too, including installed imports. Analysis
reads the manifest without loading model artifacts or runtime credentials and
never constructs an interpreter, evaluates source, invokes providers, or runs
an external process.

Standard methods include definitions, references, type definitions,
implementations, document highlights, workspace symbols, call hierarchy,
signature help, resolved hover/completion and conservative prepare/rename.
Native, unit and budget completion/hover remain backed by their existing
compiler registries. File URIs round-trip percent encoding; positions are
UTF-16. F-string references, including decoded escapes and nested
interpolations, use source maps retained by the canonical lexer/parser rather
than guessed offsets or string matching.

`sema/projectGraph` accepts `{rootUri?}` or `{textDocument:{uri}}`, with
`refresh:true` explicitly rescanning the selected catalog. `sema/source`
accepts `{uri}` and returns `{text,languageId:"sema"}`. Embedded/native URIs
carry a project-context query key: navigation inside their read-only content
cannot accidentally select another project's imports. Module and symbol IDs
are opaque SHA-256 identities; consumers use the explicit URI/range fields.
`sema lsp source <root> <uri>` and `sema-lsp source <root> <uri>` expose the
same catalog-owned source to coding tools, including unused installed files
without parsing them. Reflected native signatures are API text, not invented
executable implementations.

The graph contains projects, modules, symbols, import/call/reference/type/
containment/implementation edges, unresolved occurrences, compiler diagnostics,
declared resources and a generation. Effect facts come from the compiler's
inference summary, distinguishing known rows from unknown demand. Available
but unreferenced installed/stdlib/native modules carry `indexed:false`;
native declarations are indexed when referenced while their full module
catalog and reflected source remain discoverable. Import resources have a
filesystem `path` only when it is an actual admitted physical source.

Open/change buffers are overlays; close restores disk, and save/watched
create/change/delete events invalidate affected snapshots. Unchanged source
ASTs/tokens and UTF-16 line maps are cached. Document navigation analyzes its
owning project lazily rather than rebuilding every discovered workspace
project; workspace-wide graph/symbol queries explicitly cover all roots.
Invalid overlays discard semantic edges and publish errors instead of retaining
last-good references. `complete:false`, diagnostics and `limitations` expose
failed discovery/parse/import prerequisites. The index CLI preserves its JSON
but exits unsuccessfully for an incomplete snapshot or any error diagnostic;
`complete:true` describes coverage, not clean compilation. Open buffers share
the loader's 1,024-module/8-MiB aggregate ceilings. Exceeding the aggregate
buffer ceiling emits an error log notification and stops the server, rather
than serving stale navigation.

This is a bounded static view, not a claim of whole-program dynamic dispatch
or the future Salsa/verification database described below. Unknown calls do
not acquire invented targets. Rename refuses external definitions, public
exports with unknown consumers, import/member rewrites, ambiguous writes,
collisions and unmapped occurrences; accepted edits are versioned for open
buffers and never written by the indexer. Required declared file sources can
be missing-source errors; optional sources are not hard errors, literal file
inputs are only analysis-time warnings, and dynamic/external resources are
not fetched or asserted available.

### Core source guidance

The runtime's pure lint registry is shared by `sema lint`, graph
`lintDiagnostics`/`lintRules`, LSP diagnostics and coding-tool adapters.
Documentation, structural complexity, repeated discriminants, possible
observer patterns, loop reconstruction and broad authority are guidance with
stable codes and explanations—not a second type checker or measured speedup
claim. Unused-binding advice consumes the same lexical binding/use identities,
and only complete, mapped scopes qualify. Dynamic RUN rules are explicitly
not evaluated by source analysis; `sema run --guidance` consumes real execution
coverage only after an explicitly requested run.

`[lint]` selects/enables rules, thresholds and enforcement. Default guidance
does not make existing programs invalid. `enforce=true` promotes selected
warnings in both project and single-file `sema check`; heuristic Advice is
never promoted. Invalid enclosing settings remain errors. Explicit `sema lint`
runs selected rules even when automatic guidance is disabled. Omitted CLI
selection/ignore overrides preserve project settings; an explicitly empty
override clears that list. The LSP setting `sema.lint.enabled=false` hides
nonfatal guidance only: project-enforced errors remain visible.

Only FMT001 trailing-layout-whitespace fixes are offered. LSP quick fixes use
the current source hash and document version, reject stale diagnostics, and
never write files themselves. CLI `--fix` validates every workspace project's
settings/admission before any write, proves token equivalence, then reanalyzes
the actual resulting files. It does not generate documentation or rewrite
enums, observer patterns, effects or aliases.

CLI publication on supported macOS/Linux filesystems uses descriptor-confined
exclusive capture and no-replace publication, not an unchecked overwrite
after a preflight read. Concurrent replacement files are never overwritten;
the old inode remains in an owner-only `.sema/lint-recovery/` directory so
late writes through an editor's old descriptor survive. Reports expose
`recoveryFiles`; retain/reconcile those originals rather than blindly rolling
them back over newer source. macOS preserves file security/extended metadata;
Linux sources requiring unsupported extended metadata and platforms lacking
the required atomic operations fail with `FixUnsupported` instead of using an
unsafe fallback. Publication is per-file, not a whole-workspace transaction.

### Target architecture

- **Same binary, same database** as the compiler (P1); the LSP layer is the only protocol-aware module (rust-analyzer layering). No separate "language server project."
- **Capabilities v1:** diagnostics (with machine-applicable fixes, §7), completion, hover (types + contracts + descriptors + assurance state), goto-def/refs (SMG-backed), semantic tokens, code actions bridging to `sema.refactor`.
- **Sema-specific hover/lens payloads:** verification state per function (green/amber/red + mutation score), contract obligations at call sites, policy envelope in scope, distribution-baseline freshness at monitored sites. The IDE renders the guarantee map *in situ*.
- **Locality invariant (stated, tested):** typing in a body never invalidates global derived data — extended to embeddings, synthesized tests, and baselines. Amber/stale verification states render immediately; re-verification is demand-driven and cancellable (Salsa unwinding).
- **Semantic tokens as governance UI:** distinct token modifiers for *governed* (under a `policy` envelope), *generated* (`simulate`/`ported`-produced, from provenance), and *healed* (active repair overlay) regions — auditability-by-color, the `unsafe`-greppability culture made visual ([12 §4.3](./research/12-syntax-dx.md)).

---

## 6. Grammar artifacts and editors

- **PEG reference grammar + tree-sitter GLR grammar, co-maintained**, CI-checked against one shared conformance corpus (every doctested spec snippet, §8, plus fuzz-derived samples). LANGUAGE §6 now states this co-maintenance + CI drift check. Single-sourcing the two has no strong precedent ([12 open question](./research/12-syntax-dx.md)); we accept hand-sync with corpus CI as the guard and revisit post-0.1.
- The grammar is **triple-purpose by design**: compiler parser; editor support everywhere tree-sitter runs (Neovim, Helix, Zed, Emacs, GitHub); and the **constrained-decoding artifact** (GBNF/llguidance export) so on-device models can only emit syntactically valid Sema ([grammar prompting, arXiv:2305.19234](https://arxiv.org/abs/2305.19234); llguidance ~50 μs/token masks, [repo](https://github.com/guidance-ai/llguidance)). Constraint applies to the emission phase only — free reasoning first — per the format-restriction degradation evidence ([arXiv:2408.02442](https://arxiv.org/abs/2408.02442), [03 §4](./research/03-harness-archaeology.md)).
- The same export machinery produces the **per-type wire-schema artifacts** of LANGUAGE §5.22 (JSON Schema + decoding grammar per decode-target struct, derived from fields, refinements, and `sem` descriptors) — public, cached, diffable build products like the meaning IR, regenerated by the stage-4 query stratum and sealed into the artifact set.
- **VS Code extension shipping order** ([12 §4.3](./research/12-syntax-dx.md)): (1) TextMate grammar day one; (2) LSP client; (3) semantic tokens incl. governance modifiers — a standard-legend v1 shipped 2026-07-13 (declaration names, parameters, effect-row capabilities, decorators, and — since D-3 — quantity literals as `number`; UTF-16 positions; strings deliberately left to the grammar's finer escape/interpolation scopes), governance modifiers still pending; (4) DAP adapter (§6.1). Other editors get tree-sitter + LSP for near-free. Hovering a `budget` clause key shows the budget vocabulary's own `BudgetKey::hover` text (LANGUAGE §5.54 Budgets).

### 6.1 Debugging: DAP v1, semantic stepping v2

- **v1:** standard DAP adapter (frames, breakpoints, stepping) as a standalone stdio executable ([DAP](https://microsoft.github.io/debug-adapter-protocol/)) — editor-independent.
- **The recording substrate comes first:** the runtime natively records the semantic event stream — model calls (prompt, seed, model hash, output), contract checks, policy decisions, distribution samples — because it owns the scheduler (Replay.io position, not rr's; [12 §4.4](./research/12-syntax-dx.md)). Model calls are the dominant nondeterminism source; recording them makes replay of a stochastic program deterministic and cheap (replay reads cached outputs, never re-infers). One substrate, four consumers: debugger, healer, drift windows, RLVR export.
- **v2 semantic stepping** (BRIEF §6 "step through meanings/contracts, not just frames"): DAP stepping granularity = contract boundary / `semantics` guard / model call / policy decision, each step carrying its recorded evidence (inputs, verdict, score vs threshold, blame label). Time-travel over the event log; **distribution inspectors** render a monitored site's compiled baseline vs the live window (sketch → histogram/centroid projections), with drift verdicts `{conforming, drifted, undecided}` shown three-valued, honestly.
- Breakpoint vocabulary grows accordingly: *break on contract violation*, *break on statistical verdict below θ*, *break on drift alarm*, *break on blame assigned to `simulate` site X*.
- **Language surface (LANGUAGE §5.26/D40):** `breakpoint` anchors are markers in debug info, not effects; attaching is the governed act. The session CLI is `sema debug`: `replay --to <anchor|span|stage>` (post-mortem time travel — breakpoints set *after* the run), `break --stage <label> [--when <pred>]` (pipeline stage breakpoints, no code edits), `why <digest>` (drop-provenance lineage for stream/pipeline elements, RUNTIME §6.3/§6.4). The paused state is the typed, prompt-ready `DebugSnapshot` — the same value DAP clients, the healer, and LLM handoff consume, with trust-aware redaction. Semantic breakpoints (`breakpoint when semantics(...)`) run their judge on the session's budget. State edits fork a debug-tainted journal branch that the verify engine and RLVR exporter refuse.

---

## 7. Error-message design system

Synthesis of Elm's prose empathy ([compiler-errors-for-humans](https://elm-lang.org/news/compiler-errors-for-humans)), Rust's structured machinery ([RFC 1644](https://rust-lang.github.io/rfcs/1644-default-and-expanded-rustc-errors.html), `--error-format=json` + machine-applicable suggestions, [#[diagnostic]](https://rust-lang.github.io/rfcs/3368-diagnostic-attribute-namespace.html)), and one Sema addition the precedents lack: **statistical evidence fields**.

Normative rules:

1. **Every diagnostic is structured data first**, rendered to prose second: code (`SEMA-Exxxx`), spans with labeled annotations, expected-vs-found, ≥1 concrete suggestion (machine-applicable where sound), SMG neighborhood refs (symbol IDs the consumer can expand via `sema.context`).
2. **Statistical verdicts must print their evidence**: predicate text, verifier model + version hash, score vs threshold, calibration-set id, FPR/FNR estimate, counterexample excerpt. A statistical check presenting itself as certain is a guarantee-map violation (BRIEF §7) — lint-enforced on the compiler's own diagnostic emitters.
3. **Two-tier verdict typing is visible in the diagnostic:** `Deterministic` verdicts may hard-block; `statistical(α)` verdicts escalate (warn / prompt / monitor) and say so — never silent-block, never silent-pass ([03 Implication #7](./research/03-harness-archaeology.md), Cortex hook-safety doctrine).
4. **Denials carry justification + sanctioned alternative** (Codex execpolicy pattern, [03 §3.2](./research/03-harness-archaeology.md)): a policy denial names the policy, its justification text, and what *would* be allowed.
5. **Every error code has a doctested `--explain` page** in the spec repo; the pages double as the LLM few-shot corpus (§8). Elm's "translation time" is the target metric; readability is a measurable property ([CHI 2021](https://dl.acm.org/doi/10.1145/3411764.3445696)).

Illustrative rendering:

```
error[SEMA-E0412]: SemanticsViolation — statistical verdict below threshold
  --> migrations.sema:41:12  (simulate site: gen_migration; blame: simulate@gen_migration)
   |
41 |     stmt = gen_migration(schema_delta)
   |            ^^^^^^^^^^^^^ output failed predicate "output describes a valid SQL migration"
   |
   = evidence: verifier=sql-check-770m@sha256:ab12…, score 0.31 < θ 0.85
               calibration=sqlmig-v3 (FPR 0.02 / FNR 0.05), verdict class: statistical(α)
   = excerpt: "DROP TABLE users -- rollback later" flagged as destructive DDL without guard
   = suggestion (machine-applicable): tighten contract `ensure no_destructive_ddl(result)`
   = escalation: routed to prompt (policy MigrationSafety); not silently blocked
   = explain: sema explain E0412
```

Drift alarms render as **distribution-aware test reports** (BRIEF §6): compiled baseline summary vs observed window, divergence metric and its α, top drifted categories, and the three-valued verdict.

---

## 8. Docs-as-spec and the launch harness kit

Sema launches with zero training data; this is survivable and engineerable (MTOB, [arXiv:2309.16575](https://arxiv.org/abs/2309.16575); grammar prompting; MultiPL-T — [12 §6](./research/12-syntax-dx.md)). The strategy is **one artifact set, many projections**, regenerated in CI so "docs are the gold standard and the generator source" (BRIEF §6) stays mechanically true:

### 8.1 Spec-as-data
The language spec is markdown with embedded, executable, **CI-doctested** examples (Rust doctest culture). Every construct page carries the enumerable one-liner: *what it compiles to, what it guarantees, at what verdict class* — `unsafe`'s five-superpowers enumerability as a documentation standard ([12 §2.2](./research/12-syntax-dx.md)). The spec repo is the single source; the conformance corpus for both grammars (§6) is extracted from it.

### 8.2 Generated projections
- `llms.txt` + `llms-full.txt` ([llmstxt.org](https://llmstxt.org/));
- a **Sema Agent Skill** (SKILL.md with progressive disclosure: cheatsheet → per-construct deep dives → error-code recipes) — the stronger channel for procedural "how to write Sema" knowledge ([Agent Skills](https://www.anthropic.com/news/skills));
- the `--explain` error-code pages (§7.5);
- the **Python↔Sema aligned few-shot corpus** — side-by-side pairs, the highest-value format for truly-unseen languages ([arXiv:2403.16512](https://arxiv.org/abs/2403.16512));
- the PEG/GBNF grammar as a prompt artifact and decode mask (§6).

### 8.3 The language ships with its own harness kit
The insight from harness archaeology is that every team currently rebuilds the same kit around their agent ([03 §6 mapping table](./research/03-harness-archaeology.md)). Sema ships it in the box, compiler-served:

- **Skill + docs projections** (§8.2) installed by `sema init` into the project (`.sema/agent/` with SKILL.md, llms.txt, grammar);
- **machine-consumable diagnostics** (§7) as the repair-loop feedback channel — no output-parsing shims;
- **transactional edit API** (§4) as the only mutation path — the lint gate agents otherwise reimplement;
- **`sema.context`** as the repo-map replacement;
- **per-symbol lazy docs**: the compiler serves versioned semantic docs for any symbol from the SMG (`sema doc <symbol> --for-llm`), replacing CLAUDE.md-style always-resident prose whose adherence degrades past ~200 lines ([03 §3.1](./research/03-harness-archaeology.md)).

### 8.4 Fluency is a tracked number
A MultiPL-E-style translated benchmark suite for Sema, run per model in CI from day one; the `ported` pipeline's verified translations continuously grow the fine-tuning corpus (§1.5). "Can LLMs write Sema" is a dashboard metric, not a vibe ([12 §6 strategy](./research/12-syntax-dx.md)).

---

## 9. CLI and performance budgets

One binary, cargo-shaped: `sema init | check | build | run | verify | synth | fmt | doc | query | context | refactor | diff | explain | doctor | calibrate | top | policy | spec | add | publish` (package-manager subcommands governed per GOVERNANCE.md — content-addressed registry, no install scripts, capability manifests; [12 §5.3](./research/12-syntax-dx.md)). The load-bearing commands the rest of the doc set references:

- `sema init` — project scaffold; installs the agent/docs projections into `.sema/` (§8.3).
- `sema circuit run|resume|list|show|cancel` — run administration for the
  local durable owner; `resume` replays content-keyed leaves and fails closed on
  cancelled or reconciliation-required runs. `show` is the designated low-level
  JSON endpoint for the versioned projection in RUNTIME §6.7; its current summary
  will evolve rather than adding a second visualization CLI.
- The planned human integration extends existing `cortex agent watch` and the
  Cortex Control task view: when an agent task carries a circuit run id they
  render the same fork/merge/decision/gate projection inline. OMP integration is
  a thin hook adapter that displays Cortex's task label/counts and opens the same
  view; it neither forks OMP nor duplicates circuit scheduling.
- `sema doctor` — judge/monitor/footprint diagnostics: derived-monitor coverage, calibration freshness, per-site budget charges (LANGUAGE D15; THEORY §3.1).
- `sema calibrate` — builds or refreshes named calibration sets (labeling protocol, minimum n per requested α, domain-shift diagnostics) behind every S(α) certificate (THEORY §4.1).
- `sema top` — live runtime observability: model residency, lane/queue occupancy, per-site δ estimates (RUNTIME.md; THEORY §3.1).
- `sema policy check` — static policy analysis: capability reachability, envelope conflicts, compile-verified policy examples (GOVERNANCE.md).
- `sema spec check` — grammar/example fixture checking: doctests the spec corpus and checks PEG / tree-sitter / CFG-export agreement (§6, §8.1).

| Operation | Budget | Rationale |
|---|---|---|
| No-op incremental `check` (warm db) | < 100 ms | uv lesson: speed is the wedge ([12 §5.2](./research/12-syntax-dx.md)) |
| Keystroke → diagnostics (LSP) | < 150 ms p95 | rust-analyzer-class expectation |
| `verify` incremental, body edit, contract preserved | seconds (only own memos re-run) | contract-firewall guarantee (§3.4) |
| `verify --frozen` in CI, warm CAS | minutes, no model access | replay-only contract (§2.3) |
| `synth` cold (authoring event) | unbounded, budget-gated, resumable | explicitly not a build step |
| Repair-loop candidate recompile | < 1 s (Cranelift tier) | bounds healing latency (§1.6) |

Budgets are CI-enforced regression tests on the toolchain itself.

**Human output styling.** On an interactive terminal the CLI's human-facing
surfaces (usage, the `repl` splash, and the `check`/`run`/`assure` summary
lines) wear the Cortex Control palette: truecolor accents, ✓/⚠/✗ verdict
glyphs, a box-drawn `assure` summary, and the Cortex gizmo — the green pixel
mascot ported from the first-party `cortex code` splash — as the identity mark.
Styling is strictly presentation and strictly gated: it engages only when the
exact target stream is a TTY, `NO_COLOR`/`SEMA_NO_COLOR` disable it
unconditionally, and piped or redirected output (everything machine-consumed:
journals, JSON, replay digests, diagnostics) remains byte-identical to the
unstyled CLI — a fixture-tested invariant (`human_output_bytes.rs`).

---

## 10. Decision record

| # | Decision | Rationale | Rejected alternatives |
|---|---|---|---|
| D1 | One Salsa-style query engine serving compiler, LSP, verify engine, and SMG | Cannot be retrofitted; makes §3.4 incrementality and §3.9 "always current" default behavior ([11 §2.1](./research/11-semantic-memory.md), [12 §4.1](./research/12-syntax-dx.md)) | Pass-pipeline compiler + separate LSP/index (drift, duplicated parsing — the OpenCode failure mode) |
| D2 | LLM-assisted stages are replay-first: cache is the source of determinism; `sema synth` is a distinct authoring command; builds never call models | Seed-reproducibility across engines is unreliable; CI must build GPU-free; provenance must be reviewable ([09 §2.5](./research/09-verification-testing.md), §2.3 above) | On-the-fly seeded generation at build time (BRIEF §6's letter, tightened); "best-effort cache with silent regeneration" (invisible behavior changes) |
| D3 | Verification synthesis default-on with graded assurance; `testable` retired for `assure` grades + `@assure(...)` escalation (LANGUAGE §5.7/D6), `@no_verify` opt-out audited | Weak suites launder wrong LLM code ([EvalPlus](https://arxiv.org/abs/2305.01210)); opt-in verification contradicts the thesis | Brief's opt-in `testable` keyword (explicitly overruled on evidence, as the founder requested); mandatory gold-level everywhere (proof brittleness, AWS/Dafny evidence [09 §4.1](./research/09-verification-testing.md)) |
| D4 | Mutation adequacy gates green; three-state verdicts (red/amber/green) | Mutants couple to real faults ([FSE 2014](https://homes.cs.washington.edu/~rjust/publ/mutants_real_faults_fse_2014.pdf)); line coverage overreports | Coverage-gated green; boolean pass/fail (hides inadequate evidence) |
| D5 | Contracts in the public signature = verification cache keys | Early cutoff / contract firewall is the entire affordability story ([09 §3.2](./research/09-verification-testing.md)) | Body-attached contracts; file-hash cache keys (refactor stampedes) |
| D6 | All mutation — human, agent, healer — via one transactional gated edit API | SWE-agent gate evidence; error cascades compound ([03 §3.4](./research/03-harness-archaeology.md)) | Direct file writes + post-hoc lint (the harness status quo Sema exists to replace) |
| D7 | Blame labels on every boundary as toolchain routing (message, healing target, invalidation scope) | Mixed deterministic/generative chains mis-heal without principled blame ([09 §4.2](./research/09-verification-testing.md)) | Heuristic fault localization from stack traces only |
| D8 | PEG + soft keywords + manifest editions from 0.1; co-maintained tree-sitter grammar; grammar exported as decode mask | Keyword-evolution playbook ([12 §2.1](./research/12-syntax-dx.md)); triple-purpose grammar economics | Hard-reserving all future keywords; braces syntax; single-sourced grammar generation (no precedent — revisit) |
| D9 | Diagnostics = structured JSON + machine-applicable fixes + statistical evidence fields, from v0.1 | Repair-loop bandwidth is the error message; healer and LLMs are first-class consumers ([03 §5](./research/03-harness-archaeology.md)) | Human-prose-first with JSON later (retrofits badly; Rust took years) |
| D10 | Semantic event log (model calls, contract checks, policy decisions) is the shared substrate for DAP semantic stepping, healing, and drift windows | One recording substrate, four consumers ([12 §4.4](./research/12-syntax-dx.md)) | rr-style syscall-level record (wrong layer; Sema owns the scheduler); separate logs per feature |
| D11 | Distribution capture emits versioned sketches (t-digest/CMS/centroid), never raw samples, embedded in artifacts | O(1) runtime checks, embeddable budgets ([11 Implication #11](./research/11-semantic-memory.md)) | Raw-sample baselines (unbounded memory; privacy hazards) |
| D12 | Docs-as-spec single source with CI-generated projections (llms.txt, Agent Skill, few-shot corpus, --explain, grammar); tracked fluency benchmark | MTOB/grammar-prompting/MultiPL-T evidence ([12 §6](./research/12-syntax-dx.md)) | Hand-maintained parallel docs (drift is certain); relying on pretraining exposure post-launch |
| D13 | L3 adversarial findings distill into permanent L1 artifacts; budget allocator prefers determinism accretion | Cost model: one targeted mutant + killing test = permanent guarantee ([09 §7.2](./research/09-verification-testing.md)) | Perpetual re-spend on statistical checking of the same properties |

## 11. Open questions

1. **Mutation-score thresholds per assurance level** and the sampling policy compatible with the <100 ms check / seconds-scale verify budgets — needs prototype calibration (Google's ~1/covered-line is a datacenter number, not a laptop one) ([09 open](./research/09-verification-testing.md)).
2. **Semantic-hash normalization spec** — exactly which IR normalizations (α-renaming, effect-annotation ordering, descriptor whitespace) keep refactors from stampeding the cache while catching real semantic change.
3. **Calibration governance for L2 verifiers**: who ships calibration sets and FPR/FNR estimates for on-device verifier models, and how model bumps version into cache keys without flushing (durability-event design sketched in §3.4 needs a concrete artifact format).
4. **Distribution-capture sample size and profile composition** across incremental compiles for high-cardinality generative outputs — no prior art anywhere in the coding-tool stack ([03 §6 row 20](./research/03-harness-archaeology.md)); joint research track with RUNTIME.md's drift detection.
5. **Concolic scalability on Sema IR** with contract-summarized `simulate` calls — path explosion behavior on typical circuit code needs a prototype before L1.3 budgets are fixed.
6. **Grammar single-sourcing**: can the PEG reference and tree-sitter grammar be generated from one definition, or is corpus-CI hand-sync permanent? Revisit at 0.2 with real grammar churn data.
7. **Surface-keyword outcomes owned by LANGUAGE.md** that this doc must track: the `monitor` rename (concurrency collision), the `testable`→`assure` retirement (D3 — decided in LANGUAGE §5.7/D6; per-function adversarial-class pinning, §3.1/§3.5, still needs a home in that surface), and the `native`/`ported` bind/ported keyword split (decided in LANGUAGE §5.10/D9) — the toolchain stages are named functionally here so they survive any rename.
8. **On-device authoring**: `sema synth` assumes a capable synthesis model; what is the minimum viable on-device synthesis tier for the robotics/embedded profile, and does the CAS cache sync story (dev machine → device) suffice instead?
