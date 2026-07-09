# 04 — AI-Native / LLM-Integrated Programming Languages & DSLs: State of the Art

> Research input for [Sema](../BRIEF.md). Date: 2026-07-07. Method: papers + official docs + **shallow clones of seven codebases** (BAML, DSPy, LMQL, Jaseci/Jac, Guidance, LOTUS, AICI) read at source level. Claims are tagged **[verified]** (I read the source/code) or **[inference]** (my synthesis). Adoption numbers are GitHub API star counts / last-push dates retrieved 2026-07-07.

## 1. Executive summary

- **[verified]** No shipping language today makes *semantics, verification, governance, monitoring, and self-healing* native. What exists is five partially-overlapping families: (1) **constrained-decoding query/grammar languages** (LMQL, Guidance, SGLang frontend, AICI, llguidance, Apple's `@Generable`), (2) **typed LLM-function DSLs** (BAML, Jac/byLLM "MTP", Wolfram `LLMFunction`, Mellea, Instructor/Marvin/Mirascope), (3) **programming-not-prompting optimizer frameworks** (DSPy, "oracular programming"), (4) **semantic operators in data systems** (LOTUS, DocETL, Palimpzest), and (5) **neurosymbolic / LLM-as-VM designs** (Scallop/Vieira, NLEP, Universalis/Automind).
- **[verified]** The two systems closest to Sema's "language, not library" stance are **Jac (Meaning-Typed Programming, the `by llm()` operator + `sem` declarations as compiler constructs)** and **BAML (a Rust-compiled DSL of typed LLM functions with schema-aligned parsing and `@check`/`@assert` contracts)**. Both are cloud-LLM-centric and stop at the structured-output boundary.
- **[verified]** The strongest *statistical guarantee* formalism comes from the data-systems family: LOTUS's cascades give **probabilistic precision/recall bounds relative to a gold algorithm** — the only place in the survey where "semantic operation" comes with a quantified accuracy contract.
- **[verified]** The only compiler-integrated, **on-device** guided generation shipping at scale is Apple's Foundation Models framework (`@Generable`/`@Guide` Swift macros + constrained decoding, iOS 26/macOS 26) — closed, single-model, structs-only.
- **[inference]** Sema's six differentiators — embeddings-native equality, `semantics` guards, drift `monitor`, `policy` capability confinement of generated artifacts, compile-time `testable` synthesis, self-healing runtime — have **no incumbent**. Every surveyed system leaves all six on the table (gap matrix in §5).

---

## 2. Family-by-family deep dives

### 2.1 Constrained-decoding query & grammar languages

#### LMQL — prompting as a query language (PLDI'23)
- **[verified]** [LMQL](https://arxiv.org/abs/2212.06094) ([eth-sri/lmql](https://github.com/eth-sri/lmql)) embeds "holes" in prompts inside a Python-superset query language: a decoder clause (`argmax`, `sample`, beam), a prompt with typed template variables, a `from` model clause, and a **`where` constraint clause** (length, regex, token sets, stopping conditions, type constraints). Constraints are compiled via *eager partial evaluation* into per-step token masks, so invalid continuations are never sampled; the paper reports **26–85% cost savings** vs. post-hoc filtering.
- **[verified]** Repo structure confirms the design (`src/lmql/ops` constraint operators, `src/lmql/runtime/dclib` decoding library). Adoption signal: **4,198 stars but effectively dormant — last push 2025-05-22, and that was a README edit**; substantive development stalled ~2024.
- **[inference]** Lesson: the *query-language* form factor lost. Token-mask enforcement requires logit access that commercial APIs removed, and the standalone-language ergonomics (separate files, own decoder loop) never beat "stay in Python". Constrained decoding survived by migrating *into inference engines* (llguidance, SGLang, vLLM structured outputs). Sema controls its own on-device runtime, so it can keep what LMQL had to abandon.

#### Guidance + llguidance — grammars as composable host-language functions
- **[verified]** [guidance-ai/guidance](https://github.com/guidance-ai/guidance) (21,589 stars, last push 2026-05-21) expresses generation as composable Python functions (`gen()`, `select()`, regex/CFG constraints, `guidance.json` for schemas) that build a grammar object; enforcement is token-masking plus **token healing** (re-aligning the tokenizer boundary at the prompt/generation seam). Verified in repo: `guidance/_grammar.py`, `guidance/_parser.py`, `guidance/library/_gen.py`.
- **[verified]** Its Rust engine [llguidance](https://github.com/guidance-ai/llguidance) is described by Microsoft as "an actively maintained evolution and specialization of AICI" and is the constrained-decoding backend recommended in the [AICI README](https://github.com/microsoft/aici); it computes full token masks fast enough for per-token CPU-side enforcement while the GPU generates.
- **[inference]** Grammar-constrained decoding is now commodity infrastructure. The differentiating question moved up-stack: *what* to constrain toward (types, contracts, policies), not *how* to mask tokens.

#### SGLang — co-design of frontend primitives and inference runtime
- **[verified]** [SGLang](https://arxiv.org/abs/2312.07104) ([sgl-project/sglang](https://github.com/sgl-project/sglang), 29,994 stars, pushed 2026-07-07) pairs frontend primitives for generation and parallelism (`gen`, `select`, `fork`/`join`) with runtime innovations: **RadixAttention** (automatic KV-cache reuse across program calls sharing prefixes) and **compressed finite-state machines** for faster structured decoding; up to **6.4× throughput** vs. prior systems.
- **[inference]** SGLang's durable insight for Sema: *language constructs and inference scheduling should be co-designed*. A `fork` in the program is a cache-sharing opportunity in the runtime. Ironically SGLang's frontend language is now an afterthought — the project's adoption is as a serving engine. A language that owns its runtime (Sema) can keep the co-design honest.

#### Microsoft AICI — prompts as sandboxed Wasm controllers
- **[verified]** [microsoft/aici](https://github.com/microsoft/aici) (2,077 stars, **frozen since 2025-01-22**) lets "Controllers" — WebAssembly modules running CPU-side during GPU decoding — constrain and redirect generation in real time: constrained decoding, dynamic prompt editing, coordinating parallel generations. Controllers are **sandboxed: no filesystem, network, or other resources** ([Microsoft Research blog](https://www.microsoft.com/en-us/research/blog/ai-controller-interface-generative-ai-with-a-lightweight-llm-integrated-vm/)). Repo layout verified: `aici_abi` (controller ABI), `pyctrl`/`jsctrl` (interpreted controllers), `llguidance_ctrl`, `toktrie`.
- **[inference]** AICI is the closest precedent for *governed generation-time compute*: untrusted logic co-resident with the model, capability-confined by construction. It failed as a product (superseded by the narrower llguidance) but the architecture — Wasm sandbox + token-level ABI — is exactly the substrate Sema's `policy`-confined `simulate` needs. See also Microsoft's 2025 [Wassette](https://opensource.microsoft.com/blog/2025/08/06/introducing-wassette-webassembly-based-tools-for-ai-agents/) (Wasm-sandboxed agent tools) — the capability-confinement-via-Wasm pattern is recurring.

#### Apple Foundation Models — `@Generable`: compiler macros + on-device constrained decoding
- **[verified]** Apple's [Foundation Models framework](https://developer.apple.com/documentation/FoundationModels/generating-swift-data-structures-with-guided-generation) (WWDC25, iOS 26/macOS 26) applies the **`@Generable` macro to Swift structs/enums, generating a schema at compile time**; `@Guide` attaches natural-language property descriptions and value constraints. Output is produced by **constrained decoding on the on-device model**, guaranteeing structural correctness, and Apple states guided generation *improves accuracy and enables inference speedups* ([WWDC25 session](https://developer.apple.com/videos/play/wwdc2025/301/)).
- **[inference]** This is the existence proof for Sema's core bet: compile-time semantic schema extraction + on-device constrained generation is shippable at OS scale, with *better* quality and latency than prompt-and-parse. Apple stops at structs; Sema generalizes the pattern to contracts, policies, and distribution monitors.

### 2.2 Typed LLM-function DSLs

#### BAML — a compiled DSL of typed LLM functions + Schema-Aligned Parsing
- **[verified]** [BAML](https://github.com/BoundaryML/baml) (8,523 stars, pushed 2026-07-07 — daily commits) is a standalone DSL: every prompt is a **function with typed parameters and a typed return value** in `.baml` files; a Rust compiler generates typed clients for Python/TypeScript/Ruby/REST ([docs](https://docs.boundaryml.com/home)).
- **[verified — code]** The reliability core is **Schema-Aligned Parsing (SAP)**: instead of demanding valid JSON, the [`jsonish`](https://github.com/BoundaryML/baml/tree/canary/engine/baml-lib/jsonish) crate parses *whatever the model emitted* and coerces it toward the declared type. The engine (`engine/baml-lib/jsonish/src/lib.rs`) threads a `TypeCoercer` with **`DeserializerConditions`/`Flag`s and a scoring system (`deserializer/score.rs`)** — each repair (markdown-fence extraction, trailing-comma fix, string→enum coercion) is recorded as a flag and scored, and the best-scoring interpretation wins. SAP is argued to beat constrained decoding and function-calling APIs on flexibility grounds in [their blog](https://boundaryml.com/blog/schema-aligned-parsing).
- **[verified — code]** BAML has **native contracts on types**: `engine/baml-lib/baml-types/src/constraint.rs` defines `@check` (non-fatal; result carried as `ResponseCheck` metadata alongside the value) vs `@assert` (fatal) constraints as Jinja expressions attached to fields/types, validated post-parse.
- **[verified]** BAML is deliberately growing from DSL toward general language — "statically typed like Rust, flexible like TypeScript, parallel like Go", explicit agent control flow ([AI agents need a new syntax](https://boundaryml.com/blog/ai-agents-need-new-syntax)); recent commits add expression-language features (e.g. `break`/`continue` in match arms, 2026-07-06).
- **[inference]** BAML validates three Sema choices: a real compiler, types-as-prompt-contract, and *graded* validation (check vs assert). Its gap: no embeddings, no semantic predicates, no policies, no monitoring, no self-repair beyond parse coercion — reliability ends at the schema boundary.

#### Jac / Jaseci + byLLM — Meaning-Typed Programming (`by llm()`)
- **[verified]** [MTP](https://arxiv.org/abs/2405.08965) (OOPSLA/ACM 2025) introduces: the **`by` operator** (any function/method with a signature but no body can be delegated: `def translate_to(language: str, phrase: str) -> str by llm();`), **MT-IR** (a meaning-based IR constructed *in a compiler pass* that collects names, types, docstrings for prompt synthesis), and **MT-Runtime** (automated LLM invocation, output→type conversion, retry on failure). User study: **3.2× faster task completion, 45% fewer LOC** vs. LoTA-bench frameworks; robust to 50% degraded identifier naming.
- **[verified — code]** In the [jaseci repo](https://github.com/jaseci-labs/jaseci), byLLM is now implemented *in Jac itself* (`jac/jaclang/byllm/*.jac`): `mtir.jac` defines `obj MTIR { has caller, args, call_params, ir_info }` producing an `MTRuntime` with message history, tool list (including MCP tools — `mcp.jac`), response schema (`get_typed_output_schema`), streaming state, and conversation write-back; `model_cache.jac`, `parallel.jac`, and `telemetry.jac` exist as runtime services. Typed-output failure raises `OutputConversionError` (`exceptions.jac`).
- **[verified — code]** Jac has a **`sem` declaration as a first-class compiler construct**: semantic descriptor strings attachable to any symbol (`sem Person.ssn = "Last four digits of the Social Security Number";`), represented as `SemDef` AST nodes and bound to symbols by a dedicated compiler pass (`compiler/passes/main/sem_def_match_pass.jac`). Docs: [byLLM reference](https://docs.jaseci.org/reference/plugins/byllm/).
- **[verified]** Adoption is modest: 553 stars (monorepo), academic origin (U. Michigan [Jaseci research group](https://jaseci.engin.umich.edu/projects/)).
- **[inference]** MTP is the closest published relative of Sema's `simulate`: *code as the prompt, types as the contract, compiler pass extracts meaning*. Its `sem` keyword is precisely Sema's "descriptors" — worth adopting nearly as-is. What MTP lacks: semantic values (no embeddings), no contracts beyond type coercion, no governance, no drift awareness, no verification of *behavior* (only of parse-ability).

#### Wolfram LLMFunction, Instructor, Marvin, Mirascope, Mellea (honorable mentions)
- **[verified]** [Wolfram `LLMFunction`](https://reference.wolfram.com/language/ref/LLMFunction.html) — prompt templates with a typed **interpreter form** (`"City"`, `"Color"`); the schema is injected into the prompt and the response validated through Wolfram's `Interpreter` machinery. Symbolic-language integration, no open runtime.
- **[verified]** [Instructor](https://github.com/567-labs/instructor) (13,409 stars) — `response_model=` Pydantic schemas; failed validations are fed back to the model for **validation-error-driven retries**. The mainstream minimal pattern.
- **[verified]** [Marvin](https://github.com/PrefectHQ/marvin) (6,175 stars) — decorator-style "AI functions" (`@marvin.fn`), classification/extraction utilities; [Mirascope](https://github.com/Mirascope/mirascope) (1,513 stars) — provider-agnostic typed call decorators.
- **[verified]** [IBM Mellea](https://github.com/generative-computing/mellea) (2025; 486 stars, active) — "generative programs": `@generative` typed functions, **natural-language `Requirement`s attached to calls with automatic validate-and-retry**, pluggable *sampling strategies* (rejection sampling, majority vote), and **requirement-checking via activated LoRAs** on Granite models ([IBM Research blog](https://research.ibm.com/blog/generative-computing-mellea)) — i.e., specialized small verifiers, aligned with Sema's on-device verifier-model stance.
- **[verified]** [Guardrails AI](https://github.com/guardrails-ai/guardrails) (7,102 stars) — validator library + RAIL spec; validators (including ML-based ones) wrap outputs with fix/reask/filter policies. Harness-level, exactly the post-hoc layer Sema wants to internalize.

### 2.3 Programming-not-prompting: DSPy and oracular programming

- **[verified — code]** [DSPy](https://github.com/stanfordnlp/dspy) (35,879 stars, pushed 2026-07-05 — the adoption leader of this survey) structures LLM software as **Signatures** (declarative typed I/O specs — `"question -> answer: int"` — implemented as a Pydantic metaclass, `dspy/signatures/signature.py`), **Modules** (`Predict`, `ChainOfThought`, `ReAct`, `CodeAct`, `ProgramOfThought`, `Parallel`, `BestOfN`, `Refine`, and a 2025-vintage `RLM` module implementing [Recursive Language Models](https://arxiv.org/abs/2512.24601) — long contexts explored via a sandboxed Python REPL rather than stuffed into the window), and **Optimizers** (`dspy/teleprompt/`: `BootstrapFewShot`, `MIPROv2`, `SIMBA`, `GRPO`, `BootstrapFinetune`, and [GEPA](https://arxiv.org/abs/2507.19457) reflective prompt evolution) that *compile* a program against a metric by learning demos/instructions/weights.
- **[verified — code]** DSPy's old runtime constraint system (`dspy.Assert`) is **deprecated**: `docs/learn/programming/7-assertions.md` opens with "Assertions are deprecated and NOT supported. Please use the `dspy.Refine` module instead." Constraint enforcement collapsed into sample-and-rerank (`BestOfN`) and feedback-loop retry (`Refine`, `predict/refine.py`).
- **[verified]** [Oracular programming](https://arxiv.org/abs/2502.05310) (2025) proposes a cleaner formal decomposition: a **strategy** (nondeterministic program with choice points), a **policy** (how LLM oracles navigate the induced search tree), and **demonstrations** (examples pinned to choice points), each in a dedicated language, with modular composition and cross-component consistency as explicit PL design goals.
- **[inference]** DSPy's core lesson for Sema: descriptors, few-shot demos, and instructions should be **learnable compile-time parameters**, not source-frozen strings — "compilation" can include an optimization loop against metrics, producing cached, reproducible artifacts (this matches Sema's "LLM-assisted but toolchain-deterministic" posture, [BRIEF §3.7/§6](../BRIEF.md)). DSPy's deprecation of `Assert` is also a warning: runtime assertion-retry without language support proved brittle; Sema should make violation→repair a *language-level*, typed, observable transition (`SemanticsViolation`), not a library exception hack.

### 2.4 Semantic operators in data systems

- **[verified]** [LOTUS / semantic operators](https://arxiv.org/abs/2407.11418) ([lotus-data/lotus](https://github.com/lotus-data/lotus), 1,644 stars, active): declarative operators over DataFrames — verified in `lotus/sem_ops/`: `sem_filter`, `sem_join`, `sem_topk`, `sem_agg`, `sem_map`, `sem_extract`, `sem_search`, `sem_sim_join`, `sem_cluster_by`, `sem_dedup`, `sem_partition_by`, `sem_index` — each parameterized by a natural-language predicate (`langex`). Each operator's expected behavior is defined by a **gold algorithm**, and optimizations must provide **accuracy guarantees relative to it**.
- **[verified — code]** The guarantee machinery is real: `sem_ops/cascade_utils.py` implements **importance sampling over proxy scores, LLM-logprob calibration, and learned dual thresholds with Hoeffding-style upper/lower confidence bounds (`UB`/`LB` with user δ) targeting precision/recall** — cheap proxy handles confident pairs, oracle LLM handles the uncertain band. Reported: up to 1,000× speedups at guaranteed accuracy. Caching exists at operator level (`@operator_cache`).
- **[verified]** [DocETL](https://arxiv.org/abs/2410.12189) (VLDB'25; [ucbepic/docetl](https://github.com/ucbepic/docetl), 3,877 stars): declarative YAML pipelines with LLM operators (`map`, `filter`, `reduce`, plus novel `resolve` for entity resolution and `gather` for chunk-context maintenance) and an **agentic optimizer applying rewrite directives** — an agent rewrites your pipeline into a more accurate decomposition and evaluates the rewrite.
- **[verified]** [Palimpzest](https://arxiv.org/abs/2405.14696) (MIT CIDR'25): declarative "semantic analytics" compiled by a **cost/quality/latency plan optimizer** across model choices and prompting strategies; up to 90.3× speedup at 9.1× lower cost within 83.5% of GPT-4 baseline quality.
- **[inference]** This family owns the *guarantee* story Sema needs. The pattern to steal: **every statistical construct is defined against a gold semantics, and optimized implementations must hold quantified (target, δ) bounds against it**. That is exactly the shape of Sema's `monitor` (distribution captured at compile time = gold; runtime drift = bound violation) and of graded `semantics` predicates (proxy = embedding threshold; oracle = verifier model; cascade with declared precision/recall).

### 2.5 Neurosymbolic and LLM-as-VM designs

- **[verified]** [Scallop](https://arxiv.org/abs/2304.04812) (PLDI'23) — Datalog-based neurosymbolic language with **differentiable reasoning via provenance semirings** (probabilities propagate through relational programs with principled semantics). [Vieira](https://arxiv.org/abs/2412.14515) (AAAI'24) extends Scallop with **foundation models as stateless relational plugins** (GPT, CLIP, SAM as predicates), composing logic programs with neural calls under a probabilistic relational paradigm.
- **[verified]** [NLEP](https://arxiv.org/abs/2309.10814) (MIT, 2023) — a prompting strategy, not a language: the LLM emits a **complete Python program embedding structured natural-language knowledge**, executed by an interpreter; intermediate steps become post-hoc verifiable.
- **[verified]** Erik Meijer's **Universalis/Automind** ([ACM Queue 2024](https://queue.acm.org/detail.cfm?id=3676287), [2025 follow-up](https://queue.acm.org/detail.cfm?id=3746223)) — a small language (Leibniz homage) with variable binding, conditionals, and query comprehensions **executed by an LLM as the virtual machine**, with pre/post-condition "guardrails" checked around steps.
- **[inference]** Two portable ideas: (a) Scallop's provenance semirings are the most principled answer in the survey to "how does graded/semantic truth flow through control flow" — a candidate formal semantics for Sema's `~=` similarity values and `semantics` scores, rather than ad-hoc thresholding at each branch; (b) Universalis's LLM-as-VM is the *anti-Sema* (maximally statistical core) and its reliance on step-level pre/postconditions concedes Sema's thesis: contracts are what make stochastic execution usable.

### 2.6 Adjacent: prompt markup and type-safe code generation

- **[verified]** [Microsoft POML](https://github.com/microsoft/poml) (Aug 2025; 4,862 stars; [arXiv:2508.13948](https://arxiv.org/abs/2508.13948)) — XML-ish prompt markup (`<role>`, `<task>`, `<example>`, `<document>`, `<table>`) with CSS-like styling separating content from formatting. Addresses prompt *presentation*, orthogonal to semantics/verification.
- **[verified]** [Type-Constrained Code Generation with Language Models](https://arxiv.org/abs/2504.09246) (ETH, PLDI'25) — prefix automata + search over inhabitable types make LLM code generation **provably well-typed** during decoding (formalized on a simply-typed core, extended to TypeScript); compilation errors more than halved, functional correctness up across synthesis/translation/repair.
- **[verified]** Position paper [arXiv:2507.09135](https://arxiv.org/abs/2507.09135) (SIGPLAN LMPL workshop 2025) argues for exactly Sema's direction: structured program representations, formal correctness guarantees, and robust verification integrated with LLM generation. See also [A Probabilistic Framework for LLM-Enabled Software](https://arxiv.org/abs/2501.06370) (treating LLM components as probabilistic subprograms to be analyzed/improved as such).
- **[inference]** The PLDI'25 result matters for `simulate` and `native`: type-constrained decoding is how Sema's compiler can make *generated Sema code* well-typed **by construction** at generation time, on-device, since Sema owns the decoder.

---

## 3. Construct catalog — what this generation of systems invented

| Construct | Origin(s) | What it is |
|---|---|---|
| Template holes + decode constraints (`where`) | LMQL | Typed variables inside prompts; constraints compiled to token masks |
| Grammar composition, `select`, token healing | Guidance | CFG/regex-constrained generation as host-language combinators |
| `fork`/`join` + prefix-cache co-design | SGLang | Program parallelism mapped to KV-cache reuse (RadixAttention) |
| Generation-time sandboxed controllers | AICI | Wasm programs steering decoding, capability-confined |
| Typed LLM function (signature = contract) | BAML, MTP/Jac, Mellea, Instructor | Body-less typed function delegated to a model |
| `by <model>` delegation operator | Jac/MTP | Language operator marking model-implemented semantics |
| `sem` descriptor declarations | Jac/MTP | NL meaning attached to symbols, resolved by a compiler pass |
| Meaning IR (MT-IR) | MTP | Compile-time extraction of names/types/docstrings into a prompt IR |
| Schema-Aligned Parsing | BAML | Tolerant, scored coercion of malformed output to declared types |
| `@check`/`@assert` graded output contracts | BAML | Non-fatal vs fatal constraints carried as value metadata |
| Validation-error-driven retry | Instructor, Mellea, MT-Runtime | Failed parse/requirement fed back for regeneration |
| Signatures + optimizers ("compiling" programs) | DSPy | Demos/instructions/weights as learnable parameters vs a metric |
| Strategy/policy/demonstration decomposition | Oracular programming | Choice-point nondeterminism navigated by LLM oracles |
| Semantic relational operators (`sem_join` …) | LOTUS, DocETL, Palimpzest | NL-parameterized filters/joins/aggregations over data |
| Model cascades with statistical guarantees | LOTUS | Proxy + oracle with learned thresholds meeting (precision/recall, δ) |
| Agentic pipeline rewriting | DocETL | Optimizer agents rewrite declarative pipelines for accuracy |
| Compile-time schema macros + on-device constrained decoding | Apple `@Generable`/`@Guide` | OS-shipped guided generation guaranteeing structure |
| Provenance-semiring graded truth | Scallop/Vieira | Principled probability flow through relational programs |
| Type-constrained decoding (well-typedness by construction) | ETH PLDI'25 | Prefix automata pruning ill-typed tokens during codegen |
| LLM-as-VM with step contracts | Universalis/Automind | Programs interpreted by the model under pre/postconditions |

---

## 4. Guarantees actually given (and their limits)

- **Structural**: grammar/type conformance of *one output value* — guaranteed hard by constrained decoding (Guidance/llguidance, SGLang FSM, Apple), guaranteed soft by SAP/coercion+retry (BAML, Instructor, MTP). **[verified]** across the respective docs/code above.
- **Type-theoretic**: well-typedness of generated *code* — PLDI'25 type-constrained decoding, sound but for a TS subset. **[verified]**
- **Statistical**: precision/recall of a semantic operator vs. a gold algorithm at confidence δ — LOTUS cascades only. **[verified — code]**
- **Behavioral/semantic**: "the function does what the descriptor means" — **no system gives any guarantee**. MTP measures dev-productivity, not correctness; DSPy optimizes a metric on a dev set with no bound at deployment; Mellea/Guardrails check requirements per-call with LLM/LoRA verifiers (themselves unbounded). **[inference from the survey]**
- **Temporal**: nothing tracks output distributions over time. Drift detection lives entirely outside languages, in ML-observability tooling (e.g. [Evidently](https://github.com/evidentlyai/evidently), [NannyML](https://github.com/NannyML/nannyml)). **[verified that no surveyed language has it; tools linked]**
- **Security/governance**: AICI sandboxes *controllers*; nobody confines *what generated artifacts may do downstream*. Package-manager governance: absent everywhere. **[inference from the survey]**

---

## 5. Gap matrix vs. Sema requirements

Legend: ● native construct · ◐ partial/library-level · ○ absent. Rows are [BRIEF §3–§5](../BRIEF.md) requirements.

| Sema requirement | LMQL | Guidance | SGLang | AICI | BAML | Jac/MTP | DSPy | Mellea | LOTUS/DocETL | Apple FM | Scallop/Vieira |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Embeddings-native values + `~=` semantic equality | ○ | ○ | ○ | ○ | ○ | ○ | ○ | ○ | ◐ (`sem_sim_join`, `sem_index` on columns) | ○ | ○ |
| `semantics(...)` NL predicates as typed guards | ◐ (`where`, syntactic only) | ◐ (grammar only) | ○ | ◐ (controller logic) | ◐ (`@assert` jinja, not NL) | ○ | ◐ (deprecated Assert → Refine) | ● -ish (NL Requirements + verify/retry) | ● (langex predicates, data-only) | ○ | ◐ (logic predicates) |
| `simulate` typed generative interfaces | ◐ | ◐ | ◐ | ○ | ● | ● (`by llm()`) | ● (Signatures) | ● (`@generative`) | ○ | ● (structs only) | ◐ (FM plugins) |
| Compile-time semantic checking (meaning extracted by compiler) | ○ | ○ | ○ | ○ | ◐ (static type/prompt checks) | ● (MT-IR pass, `sem` binding) | ○ (runtime metaclass) | ○ | ○ | ● (macro schema) | ○ |
| `testable` — autonomous compile-time test synthesis | ○ | ○ | ○ | ○ | ◐ (editor test runner, human-authored) | ○ | ◐ (metric-driven optimization ≠ tests) | ◐ (sampling strategies) | ○ | ○ | ○ |
| `policy` — capability confinement of generated artifacts | ○ | ○ | ○ | ◐ (Wasm sandbox for controllers) | ○ | ○ | ◐ (RLM sandboxed REPL) | ○ | ○ | ◐ (OS app sandbox) | ○ |
| `monitor` — compiled distribution + runtime drift alarm | ○ | ○ | ○ | ○ | ○ | ○ | ○ | ○ | ◐ (per-query statistical bounds, no temporal dim) | ○ | ○ |
| Self-healing with stack+semantic context | ○ | ○ | ○ | ○ | ◐ (SAP repair of values) | ◐ (retry on `OutputConversionError`) | ◐ (`Refine` feedback loops) | ◐ (validate-and-repair per call) | ◐ (agentic pipeline rewrite, offline) | ○ | ○ |
| Semantic runtime memory (code+calls+embeddings graph) | ○ | ○ | ○ | ○ | ○ | ◐ (Jaseci graph runtime for *data*, not code semantics) | ○ | ○ | ○ | ○ | ◐ (relational store) |
| On-device / quantized model runtime | ◐ (llama.cpp backend) | ◐ (local backends) | ● (serving engine) | ● (llama.cpp co-resident) | ○ (cloud clients) | ◐ (via LiteLLM→local) | ◐ | ◐ (Granite local/aLoRA) | ○ | ● | ◐ |
| Native performance (compiled, no GIL) | ○ (Python) | ◐ (Rust core, Py front) | ◐ (Python + CUDA kernels) | ● (Rust/Wasm) | ● (Rust engine) | ○ (Python-hosted) | ○ (Python) | ○ (Python) | ○ (pandas) | ● | ● (Rust) |
| Py+TS both-ways interop | ◐ | ◐ | ◐ | ◐ | ● (codegen for both) | ◐ (Python superset) | ◐ | ◐ | ◐ | ○ (Swift only) | ◐ (Py bindings) |

**[inference] Reading of the matrix**: the field has converged hard on one cell — *typed generative interfaces with structural guarantees* — and left five Sema pillars essentially empty: semantic equality as an operator (closest precedent is not a programming language at all but [pgvector's `<=>` distance operators in SQL](https://github.com/pgvector/pgvector)), drift monitoring, policy confinement of generated artifacts, autonomous test synthesis, and self-healing beyond single-value retry. No system combines compile-time meaning extraction (MTP, Apple) with statistical guarantees (LOTUS) with a governed native runtime (AICI's sketch) — that intersection is Sema.

---

## 6. Implications for Sema

1. **Adopt the `by`-operator + `sem`-descriptor design from MTP nearly wholesale** for `simulate` — it is published, user-studied (3.2× productivity, [arXiv:2405.08965](https://arxiv.org/abs/2405.08965)), and its compiler architecture (a `SemDef`-binding pass + a meaning IR) is proven in a real compiler [verified in jaseci code]. Sema's improvements: make the meaning IR a *public, cached, diffable artifact* (BRIEF §6 determinism), and extend descriptors from prompt-fodder to *checkable contracts*.
2. **Two-layer output enforcement, chosen by the compiler**: constrained decoding (grammar/type masks) when Sema's own on-device engine serves the call — hard structural guarantee, faster inference (Apple's evidence) — and BAML-style SAP with **scored coercion flags surfaced into the contract system** when output comes from an unowned model. Sema's advantage: because on-device is the default ([BRIEF §9](../BRIEF.md)), the hard path is the common path; LMQL's token-mask semantics died only because cloud APIs hid logits.
3. **Split contracts into `check` (graded, carried as metadata) vs `assert` (fatal, typed exception)** exactly as BAML does [verified in constraint.rs]; wire `check` results and `~=` similarity scores into one graded-truth substrate. For the formal semantics of graded truth flowing through control flow, evaluate **provenance semirings** (Scallop) before inventing ad-hoc threshold rules.
4. **Steal LOTUS's guarantee formalism for every statistical construct**: define each `semantics` predicate and `monitor` against a *gold semantics* (oracle verifier / compile-time captured distribution), then let the runtime use **calibrated proxy→oracle cascades (embedding threshold → small verifier → large verifier) with user-declared (target, δ)** [verified in cascade_utils.py]. This turns "semantic if" from vibes into a construct with a quantified contract — and it is exactly the machinery `monitor` needs, plus a temporal dimension nobody has built.
5. **Treat descriptors/demos/thresholds as learnable compile-time parameters** (DSPy's lesson): `sema build --optimize` may run GEPA/MIPRO-style optimization against `testable` suites, but emits deterministic, versioned artifacts. Note DSPy's cautionary tale: runtime `Assert`-with-retry was deprecated as unworkable [verified in dspy docs]; violation→repair must be a first-class, observable runtime transition, not exception-handler magic.
6. **Build `policy` on the AICI/Wassette precedent**: generated code and `simulate`-derived values execute inside capability-scoped sandboxes (Wasm is the pragmatic substrate); taint-label everything a generative construct produces so "no code execution downstream of this simulate" is enforceable by the runtime, not by prompt. Nobody sells this today; it is Sema's clearest differentiation and directly extends the Cortex governance lineage.
7. **Co-design constructs with the scheduler** (SGLang's lesson): language-level `fork`/parallel branches, shared prompt prefixes from the meaning IR, and cascade stages should map onto KV-cache reuse and batch scheduling in Sema's resource manager (BRIEF §4). RadixAttention shows the payoff is 5–6×.
8. **Use type-constrained decoding for `native` and self-healing codegen**: when Sema generates Sema (ports, repairs, extensions), decode under the type system's prefix automaton ([PLDI'25](https://arxiv.org/abs/2504.09246)) so generated patches are well-typed by construction; combine with `testable` synthesis before splice-in. This converts self-healing from "retry and hope" into staged, verified admission.
9. **Don't build**: a prompt markup language (POML solves presentation; absorb as stdlib templating), an LLM-as-VM mode (Universalis shows the costs), or a LangChain-style orchestration library surface. Do interop with the winners: DSPy/BAML-style typed clients are what Python/TS callers already expect — Sema's FFI should look familiar to both.
10. **Positioning**: the survey's whitespace sentence — every incumbent stops at "one structurally-valid value per call"; Sema's claim is the *lifecycle*: meaning checked at compile time, behavior bounded statistically at runtime, capabilities confined by policy, distributions monitored over time, failures repaired under governance. Cite the LMPL position paper ([arXiv:2507.09135](https://arxiv.org/abs/2507.09135)) as independent validation that PL-integration is the recognized open problem.

## Sources

- LMQL — Prompting Is Programming (PLDI'23): https://arxiv.org/abs/2212.06094 · repo: https://github.com/eth-sri/lmql
- Guidance: https://github.com/guidance-ai/guidance · llguidance: https://github.com/guidance-ai/llguidance
- SGLang (NeurIPS'24): https://arxiv.org/abs/2312.07104 · repo: https://github.com/sgl-project/sglang
- Microsoft AICI: https://github.com/microsoft/aici · MSR blog: https://www.microsoft.com/en-us/research/blog/ai-controller-interface-generative-ai-with-a-lightweight-llm-integrated-vm/ · Wassette: https://opensource.microsoft.com/blog/2025/08/06/introducing-wassette-webassembly-based-tools-for-ai-agents/
- BAML: https://github.com/BoundaryML/baml · docs: https://docs.boundaryml.com/home · SAP blog: https://boundaryml.com/blog/schema-aligned-parsing · syntax blog: https://boundaryml.com/blog/ai-agents-need-new-syntax
- MTP / byLLM (Jac): https://arxiv.org/abs/2405.08965 · https://dl.acm.org/doi/10.1145/3763092 · repo: https://github.com/jaseci-labs/jaseci · docs: https://docs.jaseci.org/reference/plugins/byllm/ · site: https://www.jaseci.org/ · group: https://jaseci.engin.umich.edu/projects/
- DSPy: https://github.com/stanfordnlp/dspy · GEPA: https://arxiv.org/abs/2507.19457 · Recursive Language Models: https://arxiv.org/abs/2512.24601
- Oracular Programming: https://arxiv.org/abs/2502.05310
- Mellea (IBM): https://github.com/generative-computing/mellea · https://research.ibm.com/blog/generative-computing-mellea
- Instructor: https://github.com/567-labs/instructor · Marvin: https://github.com/PrefectHQ/marvin · Mirascope: https://github.com/Mirascope/mirascope · Guardrails: https://github.com/guardrails-ai/guardrails
- Wolfram LLMFunction: https://reference.wolfram.com/language/ref/LLMFunction.html
- LOTUS semantic operators: https://arxiv.org/abs/2407.11418 · repo: https://github.com/lotus-data/lotus
- DocETL (VLDB'25): https://arxiv.org/abs/2410.12189 · repo: https://github.com/ucbepic/docetl · DocWrangler: https://arxiv.org/abs/2504.14764
- Palimpzest: https://arxiv.org/abs/2405.14696 · https://dsg.csail.mit.edu/projects/palimpzest/
- Scallop (PLDI'23): https://arxiv.org/abs/2304.04812 · Vieira (AAAI'24): https://arxiv.org/abs/2412.14515
- NLEP: https://arxiv.org/abs/2309.10814
- Universalis/Automind (ACM Queue): https://queue.acm.org/detail.cfm?id=3676287 · https://queue.acm.org/detail.cfm?id=3746223
- Apple Foundation Models guided generation: https://developer.apple.com/documentation/FoundationModels/generating-swift-data-structures-with-guided-generation · WWDC25: https://developer.apple.com/videos/play/wwdc2025/301/
- POML: https://arxiv.org/abs/2508.13948 · https://github.com/microsoft/poml
- Type-Constrained Code Generation (PLDI'25): https://arxiv.org/abs/2504.09246 · https://github.com/eth-sri/type-constrained-code-generation
- PL techniques for LLM semantic gaps (LMPL'25 position): https://arxiv.org/abs/2507.09135 · Probabilistic framework for LLM-enabled software: https://arxiv.org/abs/2501.06370
- pgvector similarity operators (precedent): https://github.com/pgvector/pgvector
- Drift-monitoring tooling (external to languages): https://github.com/evidentlyai/evidently · https://github.com/NannyML/nannyml
