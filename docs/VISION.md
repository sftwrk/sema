# Sema — Vision

> **Status:** design-phase north star. Requirements baseline: [BRIEF.md](./BRIEF.md); amendments and phase gates: [OPEN-QUESTIONS.md](./OPEN-QUESTIONS.md).
> Every major claim below is grounded in the cited research corpus ([docs/research/](./research/)) or external primary sources.
> Where the brief's sketch conflicts with the evidence, the conflict is stated explicitly (§8) — per the founder's own instruction (BRIEF §8.4).

Sema is a proposed AI-native programming language: a language, compiler, and runtime in which the machinery that today makes LLM-driven software barely reliable — grammars, AST context, type checkers, validators, policies, monitors, repair loops — is native to the language rather than a post-hoc harness bolted around a stochastic model.

This document states the thesis and its evidence (§1), traces what is already proven and what breaks (§2), defines what Sema is (§3) and is not (§4), names the ten differentiators no existing system has (§5), identifies the users and killer applications (§6), sets success criteria (§7), surfaces where the brief conflicts with evidence (§8), and lists the honest preconditions under which this bet pays off (§9), followed by the decision record (§10) and open questions (§11).

---

## 1. The thesis

### 1.1 The reliability machinery is essential — the harness deltas prove it

The single most important empirical fact behind Sema: **the same model, differently harnessed, differs in task success by 2–7×** ([research/03 §2](./research/03-harness-archaeology.md)):

- **Devin:** 13.86% on SWE-bench vs 1.96% for the best unassisted LLM — and **23% when given the target tests** ([Cognition technical report](https://cognition.com/blog/swe-bench-technical-report)). Verifiers are worth more than tools.
- **SWE-agent:** the agent-computer interface adds +10.7pp (64% relative) over a shell-only agent with the same model. Removing just the **lint gate on edits** costs 3.0pp; 51.7% of GPT-4 trajectories contain at least one failed edit, and unchecked bad writes compound ([arXiv:2405.15793](https://arxiv.org/abs/2405.15793), ablation Table 3 extracted in [research/03 §3.4](./research/03-harness-archaeology.md)).
- **AlphaCodium:** 19% → 44% pass@5 on CodeContests purely from a test-based multi-stage flow — the harness synthesizes its own verifier before generating solutions ([arXiv:2401.08500](https://arxiv.org/abs/2401.08500)).
- **OpenAI's own product:** prompt-only JSON-schema conformance peaked at 93% even for gpt-4o; constrained decoding takes it to 100% ([Structured Outputs announcement](https://openai.com/index/introducing-structured-outputs-in-the-api/)). The frontier lab concedes that training does not deliver reliability; masking the sampler does.
- **Anthropic's** 33% → 49% SWE-bench Verified jump combined a new model with deliberately **error-proofed tool interfaces** — the post attributes the gain primarily to the upgraded model, with tool design as an explicit enabler ("One way we improved performance was to error-proof our tools") ([Anthropic engineering](https://www.anthropic.com/research/swe-bench-sonnet)).

Anthropic's phrasing is the thesis in one sentence: *"much more attention should go into designing tool interfaces for models, in the same way that a large amount of attention goes into designing tool interfaces for humans."* That is an argument for an agent-computer interface. Sema's argument is that the ultimate agent-computer interface is a **language** — one whose compiler and runtime *are* the interface.

### 1.2 …and it is in the wrong place

The counter-evidence sharpens rather than refutes the thesis ([research/03 §2.1](./research/03-harness-archaeology.md)):

- **mini-swe-agent** — ~100 lines of Python, bash as the only tool — scores >74% on SWE-bench Verified with 2025-era models. The SWE-agent authors built it themselves to show the model, not the scaffold, now dominates raw resolve rate.
- **Agentless** — a fixed three-phase pipeline — beat contemporaneous autonomous agents at $0.70/issue ([arXiv:2407.01489](https://arxiv.org/abs/2407.01489)).

Harness value has therefore **bifurcated**:

- The **opaque context-shaping** layer (ad hoc prompt scaffolds, elaborate multi-tool ACIs, browsing UIs, repo-context plumbing) *depreciates* as models improve. Models are absorbing it.
- The **enforcement** layer (sandboxes, permission gates, lint/test gates, grammars, patch validation, provenance) does **not** depreciate, because it is about *trust and verification*, not capability: a model that is right 99% of the time still cannot prove it, and prompt injection means intent cannot be trusted regardless of competence. Codex still runs every command inside a deny-default kernel sandbox; Claude Code's docs still route hard requirements to hooks, not instructions.

And today the enforcement layer lives *outside program semantics*, built from string matches and shell scripts:

- Claude Code's doctrine, verbatim: CLAUDE.md is *"context, not enforced configuration — to block an action regardless of what Claude decides, use a PreToolUse hook"*; settings rules are *"enforced by the client regardless of what Claude decides"* ([memory docs](https://code.claude.com/docs/en/memory)). The vendor's own docs concede natural-language rules are unreliable.
- During this project's research, a Cortex governance hook blocked a harmless `python3` invocation on a **string match** — sound, but blind to what the call actually did ([research/03 §3.6](./research/03-harness-archaeology.md)). Every surveyed gate keys on spellings (`Bash(rm *)`, prefix rules, tool-name regexes) because, sitting outside the language, it cannot see dataflow. A language can key policies on **typed effects** — `fs.write`, `net.connect`, `proc.spawn`, `code.exec`, `code.gen`, `db.read`. That precision is structurally unavailable to any harness.

The strongest single piece of evidence is the founder's own AION prototype: of ~44k lines of Rust, **~36k lines are an agent harness and TUI wrapped around 1.6k lines of OS primitives** — plans, postcondition contracts, semantic validators cached by content hash, patch preimage rollback, impact analysis, per-project trust levels ([research/02 §4, §6](./research/02-aion-os.md)). The reliability machinery accreted in the harness *because the language gave it no home*. That gravitational pull is the failure mode Sema exists to end — and it predicts that the same machinery will re-accrete around Sema's own tooling unless `policy`, gating contracts, and the execution journal land in the first milestone, before any agentic tooling exists to absorb them ([research/02 §7.9](./research/02-aion-os.md)).

### 1.3 The post-hoc, LLM-centric stack cannot reach the edge

Today's architecture — a stochastic core with deterministic scaffolding attached from outside, per cloud round-trip — works when compute is cloud-scale and latency is negotiable. It structurally fails for the brief's forcing function (BRIEF §1): **embedded systems, robotics, and real-time dynamical systems**, where:

- prediction is valid only to a finite horizon, so generated models must be *revised on device* as the environment shifts;
- cloud round-trips are impossible, or violate control-loop deadlines — AION budgets the entire perception→action loop at <100 ms and hot-tier semantic recall at <10–20 ms ([research/02 §1.2](./research/02-aion-os.md));
- a Python-hosted reliability stack cannot even express confinement: authority inside a host library is ambient — any dependency can spawn a shell, `exec` generated text, or import arbitrary code, because confinement requires unforgeable authority granted by the runtime, not a convention inside it ([Dennis & Van Horn 1966](https://doi.org/10.1145/365230.365252); [Saltzer & Schroeder 1975](https://doi.org/10.1109/PROC.1975.9939));
- a library cannot make validation non-bypassable: a decorator-style contract never blocks execution — the wrapped call runs anyway and only a success flag is recorded ([research/04 §5](./research/04-ai-native-languages.md)) — the inversion of contracts as originally specified ([Meyer 1992](https://doi.org/10.1109/2.161279); blame per [Findler & Felleisen 2002](https://doi.org/10.1145/583852.581484)).

Meanwhile LLMs remain **lazy and incomplete** — stubs, mocks, `NotImplemented` bodies, half-executed plans reported green (BRIEF §2.3). No surveyed language or DSL has any completeness construct ([research/04 §5](./research/04-ai-native-languages.md)); the closest artifact found anywhere is a prose "verification gate" rule in Cortex's harness — a completeness contract expressed as markdown *because the language cannot express it* ([research/03 §3.6](./research/03-harness-archaeology.md)).

**Therefore:** the next generation of software needs the enforcement half of the harness moved into syntax, compiler, and runtime — semantics, verification, governance, monitoring, events, and self-healing as first-class constructs with defined semantics and, wherever possible, guarantees. Probabilistic under the hood, as deterministic as possible at the boundary (BRIEF §7).

---

## 2. The evidence: three ceilings, one conclusion

Sema is not a port of any predecessor. It is the conclusion drawn from three ceilings that are documented, measurable, and hit repeatedly today: the library ceiling, the harness ceiling, and the substrate-without-a-language ceiling ([research/02](./research/02-aion-os.md), [research/03](./research/03-harness-archaeology.md)).

### 2.1 The library ceiling

Python library implementations have carried this programming model: embedding-carrying values with overloaded operators behind a strict/semantic mode flag, decorator verb catalogs that turn prompts into call signatures, data contracts over LLM I/O with corrective-prompt remedy, formal-engine escape hatches (Z3, SymPy, Lean4, WolframAlpha), and reference-based trajectory scoring built from kernel two-sample testing ([Gretton et al. 2012](https://www.jmlr.org/papers/v13/gretton12a.html)) and Fréchet-distance generative evaluation ([Heusel et al. 2017](https://arxiv.org/abs/1706.08500)), with baseline normalization layered on top.

They stop at the same wall, and the wall is the host, not the idea — no surveyed system scores on enforcement, static checking, or confinement ([research/04 §5](./research/04-ai-native-languages.md)). In the library implementations themselves: nothing is enforceable (contracts advise, never gate); no compile-time checking exists (return types are runtime-asserted strings, booleans are fuzzy word-matches); a dynamically assembled value surface defeats every static tool and serialization; global mutable prompt context cross-contaminates concurrent circuits; the GIL serializes circuit branches; capability confinement is impossible; and self-healing is string-mediated, ephemeral, never persisted to source. Those implementations are the standing evidence that these constructs *cannot* be made enforceable, checkable, confinable, or optimizable from inside a host library — which is precisely why Sema designs them as language semantics with typed effects, gating contracts, static confinement, and compiler-visible semantic operations.

### 2.2 The harness ceiling: Cortex + Synapse (2024–)

Cortex proved that governance works when it is deterministic and layered — verification gates, two-tier enforcement (block high-confidence, warn heuristic), signed policy snapshots with anti-rollback, CWE scanning of code at write time, plan→validate→execute→verify loops (Synapse) — and simultaneously demonstrated the ceiling: it is all tool-name and string matching wrapped *around* agents, imprecise by construction, maintained as prose-plus-shell that every project must re-import and that drifts between copies ([research/03 §3.6](./research/03-harness-archaeology.md)). Cortex is the live local existence proof that the enforcement layer is worth building — and that a harness is the wrong place to keep it.

### 2.3 The substrate-without-a-language ceiling: AION (2025–)

The [AION position paper + Rust POC](./research/02-aion-os.md) defined the *substrate* Sema targets:

- models as versioned, content-hashed, **signed** artifacts with lockfile-pinned revisions, replay-gated admission, mandatory rollback, and load-time SLOs — never a floating "latest" ([research/02 §3](./research/02-aion-os.md));
- an append-only, hash-chained event log as the execution spine, carrying principal, capability scope, model IDs, and seeds — replay determinism as the definition of correctness;
- "models propose, the TCB authorizes": `verb:resource[:qualifier]` capability manifests, attenuation-only delegation, typed denials, precedence-ordered policy stacks, prompt injection reframed as *a denied request with an audit trail*;
- filters-before-ANN semantic memory — authorization by construction, actually implemented and tested in the POC;
- contracts as measured probabilistic program logic: empirical `P_succ` over stored traces under controlled randomness, VERTEX-normalized trajectory scores gating every system update;
- a Semantic Operator ISA where every operator returns `result + confidence + provenance + cost`.

Its POC's drift into a 36k-line harness (§1.2) is the third ceiling: the machinery has no home in the language, so it accretes outside it.

### 2.4 Sema: the missing layer

AION defines Context Apps as "typed, capability-scoped semantic pipelines" with contracts, provenance, replay, and budgets — **but gives them no language**, only Rust traits and JSON manifests ([research/02 §7.1](./research/02-aion-os.md)). Sema is that language. A Sema module compiles to a Context App: the capability manifest is emitted from `policy` declarations, contracts from types and `semantics` declarations, trace instrumentation from the compiler. Because Sema's semantic intrinsics lower to the operator ISA, the same compiled program runs on plain Linux today and on an AION-class (or hardware-accelerated) substrate later without recompiling user code ([research/02 §7.2](./research/02-aion-os.md)).

The three ceilings, and what Sema does about them:

| Ceiling | Where it is hit | Why it cannot be raised there |
|---|---|---|
| Library | semantic constructs as Python libraries | advisory by construction: no gating, no static checking, no confinement, no IR-level optimization |
| Harness | Cortex / Synapse governance around agents (gates, tiers, signed policy, verify loops) | string-matching, harness-attached, per-project drift |
| Substrate without a language | AION contracts (event log, capabilities, model lifecycle, operator ISA) | machinery re-accretes as harness code for lack of a language |
| **Sema's answer** | the language itself: native, enforced, compiled | removes all three ceilings by construction — the open bet (§9) |

---

## 3. What Sema is

1. **A general-purpose, compiled language** with Python-style indentation syntax — explicitly *not* a Python superset. Mojo's public retreat from superset claims and Codon's documented list of Python features static compilation must drop define the position: Pythonic familiarity, a published divergence list, no compatibility promise ([research digest/12](./research/12-syntax-dx.md)).
2. **A language whose type system knows about models.** Generative calls, embeddings, semantic predicates, and their confidence/provenance/cost are typed values. Policies key on typed effects. Contract state is a type state. The deterministic/statistical split is visible in every signature — the guarantee map (BRIEF §7) is a language feature, not documentation.
3. **The home for the durable half of the harness.** Confinement, gates, verifiers, grammars, provenance, drift monitors, budgeted repair loops — the enforcement layer that no model improvement obsoletes ([research/03 §7.1](./research/03-harness-archaeology.md)).
4. **An on-device-first runtime that owns its inference engines:** quantized resident models, a batching scheduler with RAM/VRAM budgets, constrained decoding as the default output path. Owning the engine is what lets Sema keep the token-level semantics LMQL had to abandon when cloud APIs hid the logits ([research/04 §2.1](./research/04-ai-native-languages.md)).
5. **The bridge language between the Python (ML) and TypeScript (web) ecosystems** (BRIEF §5): importable from both like a native extension, embedding both, so adopters are potentiated rather than stranded.
6. **AION's Context-App language** — a concrete deployment story beyond "general-purpose language #4001" ([research/02 §7.1](./research/02-aion-os.md)).

### 3.1 The shape of a Sema program

Illustrative; canonical syntax per [LANGUAGE.md](./LANGUAGE.md) — a typed generative function under the full ladder:

```sema
policy no_exec:
    forbid cap:
        code.exec, proc.spawn
    examples:
        deny:
            run(generated_sql)
        allow:
            render(generated_sql.text)

with policy(no_exec):

    simulate def draft_migration(change: SchemaChange) -> Migration by models.writer:
        sem "A reversible SQL migration implementing the requested change."
        check semantics("no destructive statement without a guard")
        ensure valid_sql(result.up) and valid_sql(result.down)

    # draft_migration's output is:
    #  - grammar-valid by construction (constrained emission on the resident model)
    #  - a typed *candidate* until `ensure` gates pass — a failed value cannot
    #    flow into non-handling code
    #  - unexecutable data under no_exec: even a prompt-injected model can
    #    emit text, but nothing it produces can run
    #  - covered by synthesized tests (verification is default-on — `assure`
    #    grades) and a compiled output-distribution profile watched for drift
    #    at runtime
```

Each behavior in the comment block is a differentiator with a citation in §5, not an aspiration.

---

## 4. What Sema is NOT

Grounded in the survey's failure catalog ([research/04 §6.9](./research/04-ai-native-languages.md)):

1. **Not an LLM-at-the-center architecture.** Universalis/Automind's LLM-as-VM is the anti-Sema — maximally statistical core — and its reliance on step-level pre/postconditions concedes our thesis: contracts are what make stochastic execution usable ([research/04 §2.5](./research/04-ai-native-languages.md)). In Sema, models are governed components; the deterministic core is the language (BRIEF §9).
2. **Not a prompt-engineering or orchestration framework.** No prompt markup language (POML solves presentation; absorb as stdlib templating), no LangChain-style orchestration surface. Context shaping is compiler-managed metadata, not language surface — models are absorbing it (§1.2).
3. **Not a query DSL bolted onto a host.** LMQL — 4.2k stars, dormant since ~2024 — shows the query-language form factor lost: separate files and a foreign decoder loop never beat "stay in Python" without a runtime of one's own ([research/04 §2.1](./research/04-ai-native-languages.md)).
4. **Not a Python superset, and not a reimplementation of CPython or V8.** The superset promise is unkeepable (Mojo's retreat) and the C-extension reimplementation wall is real (GraalPy, HPy). Sema embeds the real engines and treats interop as codegen from one internal IR ([research digest/07](./research/07-interop.md), [digest/12](./research/12-syntax-dx.md)).
5. **Not cloud-first.** Remote engines exist, but as a policy-gated capability class, never the default (BRIEF §9; AION's C2 constraint, [research/02 §1.2](./research/02-aion-os.md)).
6. **Not "AI features as libraries."** Everything Sema does that a Python library could imitate, Python *will* absorb — the CoffeeScript/ES6 lesson ([research digest/12](./research/12-syntax-dx.md)). Sema's surface is deliberately restricted to what requires the compiler and runtime: confinement by type, compile-time synthesis, IR-level semantic operators, scheduler co-design.
7. **Not an implementation project this phase** (BRIEF §8): research and design only.

---

## 5. The ten differentiators

Each differentiator is grounded against the feature-gap matrix in [research/04 §5](./research/04-ai-native-languages.md), which scored eleven systems (LMQL, Guidance, SGLang, AICI, BAML, Jac/MTP, DSPy, Mellea, LOTUS/DocETL, Apple Foundation Models, Scallop/Vieira) against Sema's requirements. The field converged hard on exactly one cell — *typed generative interfaces with structural guarantees* — and left the rest empty. No system combines compile-time meaning extraction (MTP, Apple) with statistical guarantees (LOTUS) with a governed native runtime (AICI's sketch). **That intersection is Sema.**

### D1. Embeddings-native values and graded semantic equality (`~=`) as an operator

- **Prior art:** none in any surveyed language. The closest precedent is not a programming language at all — it is pgvector's SQL distance operators ([research/04 §5](./research/04-ai-native-languages.md)). No surveyed language scores on this row ([research/04 §5](./research/04-ai-native-languages.md)); library implementations pay library cost — per-pair distance calls, no batching, no interning. The embedding-similarity substrate itself is settled prior art ([Mikolov et al. 2013](https://arxiv.org/abs/1301.3781); [Reimers & Gurevych 2019](https://doi.org/10.18653/v1/D19-1410)).
- **Sema:** every value carries a lazily cached embedding; arbitrary objects compare via canonical flattening (BRIEF §3.1). `~=` is a compiler-visible IR operation — hoistable out of loops, batchable across cold misses, pre-embeddable for literals — optimizations no library can perform, and a core argument for a language rather than a framework ([research digest/06](./research/06-runtime-substrate.md)). Dual dispatch (syntactic first, semantic only in semantic view) is promoted from a runtime flag to a static view type. Graded truth is honest: no hidden fuzzy-bool casts; thresholds are declared, calibrated program elements ([Zadeh 1965](https://doi.org/10.1016/S0019-9958%2865%2990241-X) — a graded value is not a `bool`).

### D2. `semantics(...)` — natural-language predicates as typed, measured guards

- **Prior art:** partial everywhere, native nowhere — Mellea's NL Requirements with verify-and-retry, LOTUS's data-only predicates, BAML's Jinja asserts ([research/04 §5](./research/04-ai-native-languages.md)).
- **Sema:** a predicate denotes a *pinned judge* — model hash + prompt + threshold + calibration set — so evaluation is total and reproducible; judge-vs-intent agreement is a separate, measured statistical quantity ([research digest/05](./research/05-pl-theory-guarantees.md)). AION supplies the meaning: empirical `P_succ` over stored traces under controlled randomness, estimated at compile time via default-on `assure` verification synthesis and monitored at runtime, with the delta as the drift alarm ([research/02 §7.6](./research/02-aion-os.md)). Violations raise a typed, catchable `SemanticsViolation` — and, inverting advisory library contracts, a value failing its guard is *typed as failed* and cannot flow into non-handling code — contracts restored to their enforced meaning ([Meyer 1992](https://doi.org/10.1109/2.161279); blame per [Findler & Felleisen 2002](https://doi.org/10.1145/583852.581484)).

### D3. `simulate` — the full guarantee ladder in one construct

- **Prior art:** the one crowded cell. MTP's `by llm()` + `sem` descriptors bound by a compiler pass (published, user-studied: 3.2× task speed, 45% fewer LOC — [arXiv:2405.08965](https://arxiv.org/abs/2405.08965)); BAML's typed functions with schema-aligned parsing and graded `@check`/`@assert` contracts, verified in its Rust engine ([research/04 §2.2](./research/04-ai-native-languages.md)). **Both stop at the structured-output boundary.**
- **Sema:** adopt MTP's design nearly wholesale, then continue up the ladder the incumbents stop at: free-reasoning phase → grammar-masked emission (hard syntactic guarantee at ~50 μs/token, constraining only the answer span per the reasoning-degradation evidence in [arXiv:2408.02442](https://arxiv.org/abs/2408.02442)) → contract gates → **candidate type-state** until validators pass (Agentless's patch-validation phase, as a type — [research/03 §6 row 19](./research/03-harness-archaeology.md)) → default-on `assure` behavioral checks → `monitor` distribution watch. Two-layer output enforcement chosen by the compiler: hard constrained decoding on Sema's own engines (the default), BAML-style scored coercion surfaced into the contract system for unowned models ([research/04 §6.2](./research/04-ai-native-languages.md)).

### D4. Default-on autonomous verification at compile time (`assure` grades)

- **Prior art:** no incumbent in any surveyed system ([research/04 §5](./research/04-ai-native-languages.md)); the effect exists only as external harness flows (AlphaCodium's AI-test stage; Devin's near-doubling when handed tests, [research/03 §2, §5](./research/03-harness-archaeology.md)).
- **Sema:** synthesized, call-stack-aware, edge-case-seeking tests as the *default state of every function* (opt-out via `@no_verify`, not opt-in — see §8.6), incremental via semantic-hash caching — AION's `(question, file_hashes)` invalidation trick generalized to the whole verification economy ([research/02 §6.5](./research/02-aion-os.md)) — and gated on adequacy so weak suites cannot launder wrong generated code (EvalPlus's 80×-stronger tests drop pass@1 by up to ~23%; mutation adequacy is the honest gate — [research digest/09](./research/09-verification-testing.md)). Verdicts are three-valued: red / amber ("inadequate evidence") / green; amber is a first-class compiler output.

### D5. `policy` — capability confinement of everything downstream, including generated artifacts

- **Prior art:** AICI sandboxes *controllers*; nobody confines what generated artifacts may do downstream; package governance is absent everywhere ([research/04 §4](./research/04-ai-native-languages.md)). Every shipped harness gate string-matches ([research/03 §7.2](./research/03-harness-archaeology.md)).
- **Sema:** adopt AION's semantics wholesale — `verb:resource[:qualifier]` capabilities, attenuation-only delegation, typed denials, precedence-ordered policy stack — and enforce statically what AION can only broker dynamically: a `simulate` result is *typed unexecutable data* unless policy grants execution, so a prompt-injected function can emit text but nothing it produces can ever run ([research/02 §7.4](./research/02-aion-os.md); BRIEF §3.5). From Codex execpolicy, the most language-like artifact found in any harness: policy declarations carry embedded allow/deny examples validated at compile time — "think of them as unit tests" — plus mandatory justification surfaced in every denial ([research/03 §7.3](./research/03-harness-archaeology.md)). Meta-policy: code running under a policy cannot modify that policy; Codex keeps `.git/.agents/.codex` read-only even in its most permissive mode ([research/03 §7.8](./research/03-harness-archaeology.md)). Kernel sandboxes remain the backstop below the language.

### D6. `monitor` — compiled output distributions with runtime drift detection

- **Prior art:** genuinely zero. Absent from all eleven surveyed languages/DSLs *and* from all twenty harness mechanisms cataloged — the only row with no precedent anywhere in the coding-agent stack ([research/04 §5](./research/04-ai-native-languages.md); [research/03 §6 row 20](./research/03-harness-archaeology.md)). Drift detection today lives entirely outside languages, in MLOps tooling ([Evidently](https://github.com/evidentlyai/evidently), [NannyML](https://github.com/NannyML/nannyml)).
- **Sema:** the prior-art machinery exists; only the *lifecycle* is missing. VERTEX contributes the kernels — MMD/Fréchet distribution comparison ([Gretton et al. 2012](https://www.jmlr.org/papers/v13/gretton12a.html); [Heusel et al. 2017](https://arxiv.org/abs/1706.08500)) — with its random-baseline normalization and per-stage channel decomposition layered on top; LOTUS contributes the guarantee shape — every statistical construct defined against a gold semantics with quantified (target, δ) bounds ([research/04 §6.4](./research/04-ai-native-languages.md)). `monitor` compiles the harness into the artifact: capture the reference distribution at compile/test time, ship it versioned in the binary, compare at runtime, alarm as a typed event. Strongest originality claim; symmetrically, largest design risk — no borrowed design exists (§9.5).

### D7. Governed self-healing — repair-only, under a gauntlet (growth = descriptor-space regeneration + human-approved widening, LANGUAGE D14)

- **Prior art:** partial everywhere, always as single-value parse-retry — BAML's SAP coercion, Instructor's validation-driven retries, MTP's `OutputConversionError` ([research/04 §5](./research/04-ai-native-languages.md)). The published retry-analyze-correct loop is that loop in miniature: string-mediated, no AST or call-graph access, repairs never persisted ([Chen et al. 2024](https://arxiv.org/abs/2304.05128); [Madaan et al. 2023](https://arxiv.org/abs/2303.17651)). DSPy *deprecated* its runtime `Assert` as unworkable — library-level retry does not work ([research/04 §6.5](./research/04-ai-native-languages.md)).
- **Sema:** the runtime already holds what a human copy-pastes into a chat today — stack trace + AST + call graph + descriptors + data — because the knowledge graph (D8) and the event journal are always current. Repair is candidate generation feeding the *same* transactional gate as human commits: the SWE-agent lint-gate discipline generalized — a repair that does not pass parse+type+contract+test gates *never existed*, so error cascades cannot start ([research/03 §7.4](./research/03-harness-archaeology.md)). Healing is never silent, budget-limited with mandatory escalation, provenance-logged, and runs under the failure site's own policy envelope with zero endorsement power — making prompt-injection-driven healing an escalation-proof dead end ([research digest/10](./research/10-self-healing-drift.md), [digest/08](./research/08-policy-governance.md)).

### D8. Semantic runtime memory — the knowledge graph as ground truth, not heuristic

- **Prior art:** absent as a language feature everywhere (Jaseci's graph runtime is for *data*, not code semantics). The best existing approximation is Aider's repomap: tree-sitter def/ref tags → personalized PageRank with heuristic edge weights (chat-file ×50, mentioned identifiers ×10) → binary search to a token budget — a deterministic relevance engine rebuilt *outside* the language, with identifier-string heuristics standing in for real semantics ([research/03 §3.3](./research/03-harness-archaeology.md)).
- **Sema:** "Aider's repomap, but true" ([research/03 §7.5](./research/03-harness-archaeology.md)): an incremental, always-current graph of AST + resolved references + real call graph + embeddings + provenance, maintained by the compiler and runtime as ground truth (BRIEF §3.9). Context assembly for any `simulate`, heal, or external agent becomes a deterministic, budgeted graph query — deleting the single largest chunk of every harness surveyed. Post-hoc introspection of the symbols a run produced is the seed; Sema rebuilds it as a compact native structure instead of host-language object trees.

### D9. Models as pinned native values under a co-designed scheduler

- **Prior art:** only serving engines (SGLang) and Apple's closed, Swift-only, structs-only framework score in the on-device rows ([research/04 §5](./research/04-ai-native-languages.md)). A process-wide engine registry plus self-hosted llama.cpp/vLLM servers is the prototype — synchronous, HTTP side-cars, batching opt-in ([research/04 §5](./research/04-ai-native-languages.md)).
- **Sema:** AION's full artifact discipline as language semantics — `model_id = {backend_id, artifact_id, runtime_config}`, content-addressed signed weights, lockfile-pinned revisions, replay-gated admission, mandatory rollback, warmup SLOs; **no floating "latest" model refs in a Sema build, ever** ([research/02 §5 R-A, §7.5](./research/02-aion-os.md)). And SGLang's co-design lesson made honest by ownership: parallel branches and shared meaning-IR prefixes map onto KV-cache reuse and batch scheduling for the published 5–6× wins ([research/04 §6.7](./research/04-ai-native-languages.md)). Batching is the default scheduler path, not an opt-in subclass.

### D10. A governed package manager — for code *and* models

- **Prior art:** absent everywhere ([research/04 §4](./research/04-ai-native-languages.md)). The negative existence proof is stark: npm's Shai-Hulud worm (700+ packages, 2025) rooted in install-time script execution with ambient authority ([research digest/12](./research/12-syntax-dx.md)).
- **Sema:** packages carry capability manifests enforced by the loader — exact for pure Sema code via effect types — with content-addressing, provenance by default, and zero install scripts; capability-diff, not code-diff, is the upgrade review unit ([research digest/08](./research/08-policy-governance.md)). Model weights are packages under exactly the D9 discipline, closing the loop AION's spec drew ([research/02 §7.5](./research/02-aion-os.md)).

---

## 6. Target users and killer applications

Adoption empirics say intrinsic language features are secondary; interop, existing code, familiarity, and a killer application dominate ([Meyerovich & Rabkin, OOPSLA 2013](https://dl.acm.org/doi/10.1145/2509136.2509515), via [research digest/12](./research/12-syntax-dx.md)). And Python will absorb every Sema feature a library can imitate. So the killer apps are chosen to sit on compiler/runtime-bound capabilities that cannot be absorbed.

### 6.1 On-device adaptive systems: robotics and dynamical systems (the forcing function)

The user: robotics and embedded engineers building systems that must **synthesize and evolve code at runtime** — on the hardware, off-grid, under control-loop deadlines (BRIEF §1). The workload: differential equations and control models generated from live sensor/actuator context, valid only to a finite horizon, revised as the environment shifts — *verified at generation*, because there is no human in the loop and no cloud to phone.

The killer scenario end to end (illustrative; canonical syntax per [LANGUAGE.md](./LANGUAGE.md)):

```sema
# A mobile robot's terrain-interaction model. Prediction is valid to a
# finite horizon; the terrain changes; the model must be re-derived on
# device — verified at generation, never trusted on faith.

policy edge_autonomy:
    allow model.invoke(models.dynamics)        # the on-device engine only; net egress denied
    allow code.exec("dynamics_sandbox")        # generated code runs only in the sandbox
    forbid cap:
        fs.write                 # proposals cannot touch the codebase
    examples:
        deny:
            proc.spawn("curl")   # compile-time-checked example
        allow:
            model.invoke(models.dynamics)

with policy(edge_autonomy):

    simulate def terrain_model(window: SensorWindow) -> OdeSystem by models.dynamics:
        sem """Ordinary differential equations relating commanded wheel
             torque to realized acceleration on the current terrain."""
        check semantics("physically plausible: dissipative, bounded gains")
        ensure stable_under(window.operating_envelope)

    def predict(state: State, dt: Millis) -> State:
        return integrate(terrain_model.current, state, dt)

    def drive(state: State, dt: Millis) -> State:
        supervise terrain_estimation:
            restart limit=3, window=10min
            heal attempts=3, window=10min:
                # regenerate the ODEs from live sensor context — descriptor-space
                # regeneration at the `simulate` site; the candidate must pass
                # replayed traces + contracts + regenerated verification + a
                # monitor recheck before canary rollout — or it never existed
                require passes(pre_patch_assure)
                require passes(new_obligations)
                require replay(failing_trace)
                require monitors.conforming_after_burnin
                rollout shadow -> canary -> full
            return predict(state, dt)

monitor prediction_drift on predict:
    # runtime drift against the stream's own history => typed three-valued
    # verdict, never a silent wrong answer
    capture result
    test conformal_martingale(alpha=0.01)
    on drifted: alert("terrain model drifting")   # prelude event; healing above
```

Every step of this loop exists today only as disconnected, cloud-era machinery, and none of it survives the trip to an embedded target. In Sema it is one program: generation under grammar+type constraints on a resident quantized model, contracts as gates, drift as a typed language event, repair as a governed transaction with provenance in the journal. This is the workload no incumbent language, DSL, or harness can express (§5) — and it is deliberately the *hardest* target, so that server-side workloads inherit the discipline for free rather than the reverse.

### 6.2 "Your agent harness as a language"

The user: every team maintaining a Claude-Code/Codex/Cortex-class governance harness — hooks, gates, policies, verification rules, context assembly — as shell scripts and prose around a model. The twenty-row mapping table in [research/03 §6](./research/03-harness-archaeology.md) is the migration guide: 19 of 20 harness mechanisms have direct Sema-native equivalents with strictly better precision (typed effects instead of string matches, checkable declarations instead of prose conventions, graph queries instead of repomap heuristics). The pitch is subtraction: delete the harness, keep the guarantees, gain the two no harness can give — static confinement of generated artifacts (D5) and drift monitoring (D6).

### 6.3 The Python↔TypeScript bridge team

The user: teams shipping ML in Python and product in TypeScript, gluing the two with JSON over HTTP. Sema is importable from both sides like a fast native extension (BRIEF §5), with zero-copy interchange for tensors and records, and its typed generative functions deliberately resemble the BAML/DSPy-style clients those developers already use ([research/04 §6.9](./research/04-ai-native-languages.md)). Following the uv playbook — conquer the toolchain from inside the incumbent ecosystem — pip/npm packages exposing Sema's runtime value (semantic equality on the tiered embedder, the resident-model scheduler, journaled replay, structured diagnostics — runtime-bound values only; contracts and `policy` are deliberately excluded from the library wedge as advisory-by-construction, per [INTEROP §10.1](./INTEROP.md) and §1.3 above) ship *before* anyone is asked to write a `.sema` file ([research digest/07](./research/07-interop.md)). This is the go-to-market wedge, not the moat.

### 6.4 The AION substrate (later)

Sema modules compile to Context Apps (§2.4). When an AION-class substrate exists, Sema programs are its native application layer; because intrinsics lower to the Semantic Operator ISA with the mandatory `(result, confidence, provenance, cost)` quadruple, hardware acceleration (STE-class) is a substrate upgrade, not a language change ([research/02 §7.2](./research/02-aion-os.md)).

---

## 7. Success criteria

Phase-level criteria live in the roadmap doc; these are the vision-level tests. Each is falsifiable:

1. **The subtraction test.** A Cortex/Codex-class agent workflow rewritten in Sema deletes ≥80% of its harness code (hooks, gates, context assembly, repair loops) with equal or better task success — measured with the harness-delta methodology of [research/03 §2](./research/03-harness-archaeology.md) on a SWE-bench-style suite.
2. **The confinement theorem.** "A prompt-injected `simulate` under a no-exec policy can never cause execution" holds as a type-level property with a machine-checked argument, not a test suite — and an AgentDojo-style evaluation confirms no utility collapse (the CaMeL precedent: provable security at a bounded utility cost — 77% vs 84% undefended, [research digest/08](./research/08-policy-governance.md)).
3. **The edge demo.** The §6.1 loop — synthesize dynamics, verify at generation, detect drift, heal under budget — runs on a single embedded-class device with no network, inside declared latency budgets with measured P95s, AION-style ([research/02 §1.2](./research/02-aion-os.md)).
4. **The guarantee map is real.** Every construct has a nonempty deterministic column ([research digest/05](./research/05-pl-theory-guarantees.md)); every statistical construct carries a measured, versioned quantity (`P_succ`, calibration set, α) rather than a vibe; default-on verification never reports green on inadequate evidence ([research digest/09](./research/09-verification-testing.md)).
5. **LLM fluency at launch.** Despite zero training data, current models write correct Sema from the doctested spec plus grammar-constrained decoding, at a tracked MultiPL-E-style pass rate. The engineered path exists — MTOB, grammar prompting, MultiPL-T-style corpus translation ([research digest/12](./research/12-syntax-dx.md)); the target number is selected per Open Question 7 ([OPEN-QUESTIONS OQ-09](./OPEN-QUESTIONS.md)).
6. **Interop is not a tax.** Sema-from-Python and Sema-from-TS feel like installing a fast native library (the uv/orjson experience); using Python/TS libraries from Sema feels native ([research digest/07](./research/07-interop.md)).
7. **The drift-warning test (meta).** At each roadmap milestone, the fraction of reliability machinery living in Sema-external tooling around Sema itself is measured and must shrink — the AION line-count pathology (§1.2) turned into a tracked metric.

---

## 8. Where the brief's sketch conflicts with the evidence

The founder asked for these to be surfaced (BRIEF §8.4). Each is a proposed amendment, already adopted in this document's framing; final rulings belong to the respective design docs.

1. **"Hundreds to thousands of quantized, always-resident models" (BRIEF §3.11) does not survive the arithmetic.** ~200 × 1B-Q4 models ≈ 140 GB of weights ([research digest/06](./research/06-runtime-substrate.md)). Evidence-backed reframing: a few shared resident base models + thousands of LoRA-class adapters with unified paging, plus mmap-tiered weights under AION's residency classes (always-resident / pageable / lazy, [research/02 §5 R-A](./research/02-aion-os.md)). The *programming model* — thousands of named model values — is preserved; the physics is honest.
2. **Contracts must gate, not advise.** The brief inherits the library-era contract design; the evidence says invert it. A decorator-style contract whose wrapped call runs anyway is the documented failure ([research/04 §5](./research/04-ai-native-languages.md)), and it inverts contracts as originally specified ([Meyer 1992](https://doi.org/10.1109/2.161279); blame per [Findler & Felleisen 2002](https://doi.org/10.1145/583852.581484)); DSPy deprecated its runtime `Assert` as unworkable ([research/04 §6.5](./research/04-ai-native-languages.md)). A failed contract yields a typed failed value that cannot flow onward; the LLM remedy loop survives — it demonstrably works as corrective prompting — but as governed, budgeted, accounted runtime behavior.
3. **Semantic booleans must not be booleans.** BRIEF §3.2's `if semantics("…")` hides a distributional readout behind a hard branch — the fuzzy word-match `bool` of library implementations is the named anti-pattern ([Zadeh 1965](https://doi.org/10.1016/S0019-9958%2865%2990241-X) — a graded value is not a `bool`). Amendment: graded verdicts from pinned judges with declared thresholds; branching on one is legal, but the threshold and calibration are part of the program, and uncalibrated predicates type as best-effort ([research digest/05](./research/05-pl-theory-guarantees.md)).
4. **Do not natively host opaque context-shaping scaffolds.** The brief's harness inventory (§2.1) mixes depreciating machinery (ad hoc prompt scaffolds, repo-context plumbing, browsing UIs) with durable machinery (grammars, gates, policies, provenance). mini-swe-agent proves models absorb the former ([research/03 §2.1](./research/03-harness-archaeology.md)). Sema's language surface commits to the enforcement half: typed `template` and `context` declarations are native only when they carry roles, placeholders, validators, budgets, provenance, and state transitions that the compiler/runtime can check.
5. **`monitor` keeps its name; the rename advice was heard and overruled (LANGUAGE D8).** The keyword collides with textbook concurrency vocabulary (Hoare/Java monitors) ([research digest/12](./research/12-syntax-dx.md)) — but Sema has no Hoare-monitor construct, so there is no intra-language collision, and "model monitoring" is the dominant reading for the target audience. Decision: keep `monitor`, document the collision in the spec's disambiguation note, and revisit the name only at keyword user testing (LANGUAGE Q1). It remains the one construct with zero prior art to borrow ([research/03 §7.10](./research/03-harness-archaeology.md)); budget dedicated design work rather than treating it as an engineering line item.
6. **The brief's `testable` keyword is retired: verification is default-on (LANGUAGE D6).** An unverified function is the exception worth marking, not the verified one ([research digest/12](./research/12-syntax-dx.md)); depth is dialed with `assure bronze/silver/gold`, and the only opt-out is an explicit, greppable, release-build-rejected `@no_verify`. This also matches the completeness-checking posture of BRIEF §3.10 (silent stubs cannot pass as green).
7. **`native` is two constructs, not one.** Binding mature C/C++/ecosystem code and LLM-assisted translation have opposite risk profiles. The decision tree — bind ecosystems (never translate NumPy-class code), translate only self-contained algorithmic code under a deterministic cached pipeline gated by differential testing, fall back to binding on verification failure — must be compiled into the toolchain, or translation recreates exactly the LLM-laziness failure Sema exists to kill ([research digest/07](./research/07-interop.md)).
8. **Constrained decoding is not free.** Format restriction degrades reasoning ([arXiv:2408.02442](https://arxiv.org/abs/2408.02442)); `simulate` therefore specifies two-phase generation — unconstrained scratchpad, grammar-constrained emission — as construct semantics, not an implementation detail ([research/03 §4](./research/03-harness-archaeology.md)).

---

## 9. Honest preconditions for the bet

The vision fails cheaply if any of these is false. Each is tracked as an explicit risk:

1. **The enforcement/context-shaping bifurcation holds.** If future models make *verification* obsolete the way they made scaffolding obsolete, Sema's moat shrinks to performance and interop. Current evidence says trust does not scale with capability — prompt injection is intent-independent, and Codex still kernel-sandboxes everything ([research/03 §2.1](./research/03-harness-archaeology.md)) — but this is the load-bearing assumption of the whole program.
2. **On-device small models are good enough for the verifier and embedding roles.** `~=`, `semantics`, and `monitor` lean on resident small models: static embedders within ~8% of transformer retrieval quality at ~500× CPU speed, MiniCheck-class verifiers matching GPT-4 fact-checking at ~1/400 the cost ([research digest/06](./research/06-runtime-substrate.md), [digest/09](./research/09-verification-testing.md)). If calibration of these small judges proves unstable across domains, the statistical half of the guarantee map degrades to best-effort.
3. **LLM fluency without training data is engineerable.** The MTOB / grammar-prompting / MultiPL-T pipeline is plausible but unproven for a full language with novel semantics ([research digest/12](./research/12-syntax-dx.md)); MTP's 3.2× productivity result came from Python-superset ergonomics and may not transfer to a standalone language ([research/04, open questions](./research/04-ai-native-languages.md)). If models cannot write Sema at launch, adoption stalls regardless of merit.
4. **The killer app must be un-absorbable.** If Sema's demo workloads can be imitated by Python libraries plus a harness, Python wins by default (the CoffeeScript lesson). Hence the deliberate choice of §6.1: static capability confinement, compile-time synthesis, IR-level semantic operators, and scheduler co-design are compiler/runtime-bound by construction.
5. **`monitor` and the statistical guarantee map require novel research, not just engineering.** No published metatheory exists for a gradual-verification lattice with a statistical point; conformal guarantees under self-healing feedback loops (repair shifts the distribution its own monitors watch) are open 2026 research ([research digest/05](./research/05-pl-theory-guarantees.md)). Sema carries a genuine research program; the vision must not promise these as solved.
6. **The whitespace stays open long enough.** BAML is evolving daily from DSL toward a general-purpose language ([research/04 §2.2](./research/04-ai-native-languages.md)); Apple has already shipped compile-time schema extraction + on-device constrained decoding at OS scale, closed ([research/04 §2.1](./research/04-ai-native-languages.md)). The window in which "the intersection is empty" (§5) remains empty is not indefinite; the competitive picture must be re-checked before design freeze.
7. **A first milestone that resists harness gravity.** AION's POC proves the machinery re-accretes as harness code within a single project's lifetime ([research/02 §7.9](./research/02-aion-os.md)). The roadmap must land `policy`, gating contracts, and the execution journal *before* any Sema agent tooling exists. This is a sequencing precondition, not a preference.

---

## 10. Decision record

| # | Decision | Rationale | Rejected alternatives |
|---|---|---|---|
| V1 | Sema is a standalone compiled language, not a framework/DSL in a host | Library-level enforcement is bypassable by construction — library contracts advise, never gate ([research/04 §5](./research/04-ai-native-languages.md)), unlike enforced contracts as originated ([Meyer 1992](https://doi.org/10.1109/2.161279); [Findler & Felleisen 2002](https://doi.org/10.1145/583852.581484)); DSL form factors died (LMQL) or stopped at the structured-output boundary (BAML, MTP) ([research/04 §1](./research/04-ai-native-languages.md)) | Python framework v2 (that experiment has already been run at library level); BAML-style DSL (schema boundary ceiling); Python superset (Mojo's public retreat) |
| V2 | Native surface = enforcement-bearing context only; opaque scaffolding remains compiler/runtime metadata | Harness value bifurcated: enforcement is durable, scaffolding depreciates — mini-swe-agent/Agentless vs Devin/SWE-agent ([research/03 §2.1](./research/03-harness-archaeology.md)). Role-scoped `template` and stateful `context` declarations are native because their placeholders, validators, token budgets, provenance, and transition diffs are enforceable program semantics | Absorbing whole harnesses incl. arbitrary prompt scaffolds (obsoleted by model progress); enforcement-as-optional-lint (recreates the advisory gap the vendors themselves document) |
| V3 | Policies key on typed effects, carry compile-time-verified examples and justifications; kernel sandbox stays as backstop | Every surveyed gate is a respellable string match ([research/03 §7.2](./research/03-harness-archaeology.md)); Codex execpolicy's tested rules are the best precedent ([research/03 §7.3](./research/03-harness-archaeology.md)) | String/tool-name matching (imprecise, one-token dodgeable); pure OS sandboxing (no dataflow visibility); prose rules (officially advisory per vendor docs) |
| V4 | Adopt AION's substrate contracts wholesale: event-log execution semantics, capability grammar, model artifact discipline, Semantic Operator ISA as lowering target | Specified, partly code-proven, and gives Sema a deployment story as the Context-App language ([research/02 §5, §7](./research/02-aion-os.md)) | Inventing new policy/log/model-lifecycle semantics (no evidence advantage, loses substrate compatibility); forking the AION POC codebase (only ~3–4k lines are reusable; the value is specification-by-example) |
| V5 | Generative outputs are typed candidates gated by contracts; failed values cannot flow onward | Inversion of advisory library contracts ([research/04 §5](./research/04-ai-native-languages.md)) back to enforced contracts with blame ([Meyer 1992](https://doi.org/10.1109/2.161279); [Findler & Felleisen 2002](https://doi.org/10.1145/583852.581484)); DSPy's Assert deprecation ([research/04 §6.5](./research/04-ai-native-languages.md)); Agentless's validation phase as the winning shape ([research/03 §6 row 19](./research/03-harness-archaeology.md)) | Advisory contracts (proven failure); exceptions-only (loses BAML's validated graded check/assert split) |
| V6 | Statistical constructs get measured semantics: pinned judges, gold-semantics (target, δ) bounds, compiled reference distributions | The only quantified-guarantee formalism in the field (LOTUS cascades, verified in code) + AION's `P_succ` + VERTEX kernels compose into a defined meaning ([research/04 §6.4](./research/04-ai-native-languages.md), [research/02 §7.6](./research/02-aion-os.md), MMD/Fréchet kernels per [Gretton et al. 2012](https://www.jmlr.org/papers/v13/gretton12a.html); [Heusel et al. 2017](https://arxiv.org/abs/1706.08500)) | Unpinned "LLM judge" predicates (ill-posed, irreproducible); hard fuzzy-bool casts (the library-era anti-pattern) |
| V7 | On-device-first runtime owning its inference engines; constrained decoding as the default output path | LMQL and AICI died when the language did not own the engine; Apple proves the on-device compile-time path ships at OS scale with better accuracy *and* speed ([research/04 §2.1](./research/04-ai-native-languages.md)) | Cloud-API-first (loses logits, latency, confinement); engine-agnostic-only (forfeits scheduler co-design and SGLang's 5–6×) |
| V8 | Killer app = on-device governed adaptive systems (robotics/dynamical); interop = wedge, not moat | Python absorbs everything library-imitable (adoption empirics via [research digest/12](./research/12-syntax-dx.md)); the §6.1 workload is compiler/runtime-bound by construction | Web services first (fully servable by Python + harness today); "better LangChain" (explicit non-goal, §4.2) |
| V9 | Amend the brief per §8: model-residency arithmetic, gating contracts, graded truth, default-on verification (`testable` retired), `monitor` kept with the collision documented, native split, two-phase decoding | Direct evidence conflicts, itemized with sources in §8; the founder explicitly requested evidence-backed amendments (BRIEF §8.4) | Verbatim adherence to the brief's sketch |
| V10 | Sequencing rule: `policy` + gating contracts + execution journal land in milestone one, before any Sema agent tooling | AION's POC demonstrates harness gravity within one project lifetime ([research/02 §7.9](./research/02-aion-os.md)); §7.7 makes it a tracked metric | Tooling-first roadmap (predictably re-accretes the machinery outside the language); governance-later (never ships, per every surveyed ecosystem) |

## 11. Open questions

Owned by the follow-on design docs; listed here because they gate the vision, not just the design:

1. **`monitor`'s quantitative design** — which drift statistics are cheap enough to capture at compile time and check on-device, and what the alarm semantics guarantee. Zero prior art in the coding-agent stack ([research/03 §7.10](./research/03-harness-archaeology.md)); also its final name ([research digest/12](./research/12-syntax-dx.md)).
2. **Graded truth in control flow** — threshold-at-branch vs provenance-semiring propagation (Scallop) as the formal semantics for `~=`/`semantics` scores ([research/04 §6.3](./research/04-ai-native-languages.md)); ties to the unwritten metatheory for a statistical gradual-verification point ([research digest/05](./research/05-pl-theory-guarantees.md)).
3. **Reference distributions without hand-authored ground truth** — how compile-time synthesis obtains expected trajectories for user code; the reference-free trajectory-evaluation problem.
4. **Effect precision at the FFI boundary** — Sema's types cannot see inside Python/TS calls; is the kernel sandbox the only backstop there, and which subset of information-flow tracking pays for itself ([research/03, open questions](./research/03-harness-archaeology.md))?
5. **Embedding-model governance** — which models/kernels are standardized for `~=`/`monitor`, how they are versioned into compiled artifacts, and who watches the monitor's own embedder for drift — the monitor-on-the-monitor problem ([research/04, open questions](./research/04-ai-native-languages.md)).
6. **Keyword budget** — how much of a large library verb catalog becomes keywords vs stdlib; the brief's seven constructs are reserved, the minimal set is not settled.
7. **Launch fluency target** — SELECTED ([OPEN-QUESTIONS OQ-09](./OPEN-QUESTIONS.md)): the Phase-1 entry target is 99% parse-valid under grammar-constrained emission, ≥70% pass@1 on deterministic tutorial tasks, and ≥80% pass@5 after compiler-guided repair, with the benchmark model basket refreshed at each phase gate ([research digest/12](./research/12-syntax-dx.md)).
8. **Dual enforcement on AION** — when Sema's static confinement and AION's dynamic broker are both active, does the compiler emit manifests and trust the broker, or double-enforce ([research/02, open questions](./research/02-aion-os.md))?
9. **Does Sema need interaction/UI constructs at all,** or is GenUI strictly substrate territory ([research/02, open questions](./research/02-aion-os.md))? Current position: substrate territory; revisit if the Context-App story demands it.
