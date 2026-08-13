# 12 — Surface Syntax, Developer Experience & Toolchain Evidence

> Research input for the Sema design phase (see [../BRIEF.md](../BRIEF.md), esp. §3 keyword constructs, §6 toolchain, §5 interop).
> Date: 2026-07-07. Tags: **[verified]** = source read directly (fetched page/doc); **[verified-search]** = confirmed via multiple independent search results but primary page not fully read; **[inference]** = author reasoning.

---

## 1. Surface syntax family: what the evidence says

### 1.1 The Python-indentation camp (Mojo, Codon, Nim)

**Mojo** is the most instructive recent datapoint because it targets exactly Sema's founder base (Python-first AI engineers) with a new systems language:

- Mojo launched (2023) marketed as a *superset* of Python; by 2024–2025 the team walked that back — the goal is now "syntax familiar to Python users" plus interop, **not** inherent compatibility with all of Python ([Mojo superset forum thread](https://forum.modular.com/t/mojo-as-a-python-superset/2490), [Mojo FAQ](https://mojolang.org/docs/faq/)). **[verified]** The FAQ states the strategy plainly: *"We chose to build on Pythonic syntax because it's simple, familiar, and we believe it's a really nice language"* and *"we don't see any need to innovate in language syntax or community."*
- Repeated community requests for optional braces were **rejected** as cutting against the goal of being "a member of the Python family" ([modular#438](https://github.com/modularml/mojo/issues/438), [discussion #258](https://github.com/modular/modular/discussions/258)). **[verified-search]** A stated practical benefit: the parser can skip function/struct bodies using indentation alone to find block ends — useful for lazy/parallel parsing.
- **[inference]** Mojo's superset→"Pythonic but distinct" retreat is the single most important precedent for Sema: *superset* promises are a trap (you inherit every dynamic wart of CPython), but *Pythonic surface + first-class CPython interop* keeps the audience without the compatibility tax.

**Codon** (MIT/Exaloop) tried the "compile actual Python" route and documents the cost: static typing forbids runtime monkey-patching, heterogeneous collections, metaclasses, dynamic member addition; some numerics use C semantics; stdlib coverage is partial — "if you know Python, you already know 99% of Codon," but existing scripts often don't compile ([Codon repo](https://github.com/exaloop/codon), [Codon docs](https://docs.exaloop.io/language/overview/), [USENIX ;login: article](https://www.usenix.org/publications/loginonline/codon-python-compiler)). **[verified-search]** Codon's escape hatch — `from python import` to call real CPython — is exactly the interop shape Sema's BRIEF §5 asks for.

**Nim** proves a well-engineered indentation language with metaprogramming and native compilation can still stay niche for ~15 years ([Nim manual](https://nim-lang.org/docs/manual.html)). **[inference]** Syntax quality did not drive adoption; ecosystem/interop/killer-app did not materialize (see §7). Syntax choice is necessary-not-sufficient.

### 1.2 The braces camp (Rust/Go/TS) and parsing economics

- Braces-family arguments are mostly toolability: explicit delimiters simplify error recovery, code generation, and copy-paste robustness. But **tree-sitter demonstrates indentation languages parse incrementally and recover from errors fine in practice** — tree-sitter-python is among the most-used grammars, powering GitHub and Zed ([tree-sitter](https://tree-sitter.github.io/tree-sitter/), [Zed's syntax-aware editing post](https://zed.dev/blog/syntax-aware-editing)). **[verified-search]**
- Python itself removed its biggest new-syntax bottleneck by moving to a **PEG parser with backtracking and infinite lookahead** ([PEP 617](https://peps.python.org/pep-0617/)), which is what made **soft keywords** (`match`, `case`, `type`) possible without breaking any existing identifier ([PEP 622](https://peps.python.org/pep-0622/), [PEP 635](https://peps.python.org/pep-0635/)). **[verified-search]**

### 1.3 Who writes Sema: humans *and* LLMs

- The founder base (the ML ecosystem, BRIEF §1/§5) is Python-first; Meyerovich & Rabkin's OOPSLA 2013 study of 200k+ SourceForge projects and 13k-developer surveys found **intrinsic language features are secondary; familiarity, existing code, libraries and colleagues dominate adoption** ([Empirical Analysis of Programming Language Adoption](https://lmeyerov.github.io/projects/socioplt/papers/oopsla2013.pdf), [ACM](https://dl.acm.org/doi/10.1145/2509136.2509515)). **[verified-search]**
- LLMs-as-authors: code LLMs are heavily trained on Python; low-resource-PL research shows models transfer best to languages **syntactically close to a high-resource anchor** and improve dramatically with translated fine-tuning data (MultiPL-T boosted Racket/OCaml/Lua by translating Python training data — [arXiv:2308.09895](https://arxiv.org/abs/2308.09895), [PACMPL/OOPSLA 2024](https://dl.acm.org/doi/10.1145/3689735)). **[verified-search]** A Pythonic Sema maximizes zero-shot prior transfer and makes Python→Sema synthetic-corpus translation (the MultiPL-T recipe) nearly mechanical.

### 1.4 Recommendation

**[inference — recommended direction]** Pythonic indentation syntax, **explicitly not a Python superset**:

1. Python-style blocks (`:` + indent), `def`, `class`, decorators, keyword arguments — unchanged where Sema has nothing to add.
2. Diverge deliberately where Sema's semantics require it (declared typed contracts, `var`/`let` distinction if ownership demands it, no dynamic monkey-patching) — the Codon list of "dynamic features that break static compilation" is a ready-made divergence spec.
3. Grammar written as **PEG with soft keywords** (CPython precedent) so every Sema-specific construct parses without reserving identifiers, plus a **tree-sitter GLR grammar** maintained in lockstep as the editor-facing artifact (§5.2).
4. Never promise "your Python runs unmodified." Promise "your Python *imports* unmodified" (BRIEF §5) — the promise Mojo eventually landed on after burning credibility on the stronger one.

---

## 2. Introducing novel keywords without alienating users

Sema proposes ~7 novel constructs (`semantics`, `simulate`, `testable`, `policy`, `monitor`, `native`, `heal`). History of keyword introduction:

### 2.1 The async/await rollout playbook

- **C# 5 (2012)**: `await` is a *contextual keyword*, activated only inside methods marked `async`; `async` on the signature is what disambiguates, so pre-existing identifiers named `await` never broke ([Async/await history](https://en.wikipedia.org/wiki/Async/await), [Pluralsight guide](https://www.pluralsight.com/resources/blog/guides/csharp-async-await-keywords-getting-started)). **[verified-search]**
- **Python 3.5 (2015)**: PEP 492 shipped `async`/`await` as *soft* keywords with a documented hard-keyword deadline (3.7) and `DeprecationWarning` in between — an explicit two-release migration window ([PEP 492](https://peps.python.org/pep-0492/)). The transition was described later as having "caused hardships," which is why `match` was made a *permanent* soft keyword ([PEP 622](https://peps.python.org/pep-0622/)). **[verified-search]**
- **Rust 2018**: `async`/`await` became keywords **gated on the edition**; old code stays on edition 2015, `cargo fix` auto-migrates, and `r#async` raw identifiers preserve access to the old name ([Edition Guide](https://doc.rust-lang.org/edition-guide/editions/), [RFC 2394](https://rust-lang.github.io/rfcs/2394-async_await.html)). **[verified-search]** Editions are the strongest known mechanism for evolving keywords in a living language.

**[inference]** Sema is greenfield, so it can reserve its keywords day one — but it should still adopt (a) soft keywords via PEG for anything added *after* 1.0, and (b) a Rust-style **edition mechanism declared in the manifest from the first release**, because BRIEF §3.8's "software that grows" implies the language itself will grow.

### 2.2 `unsafe` and `ctl`: keywords as governance markers

- Rust's `unsafe` shows a keyword can be a **social contract**: a block-scoped marker that switches on five extra capabilities, is greppable/auditable, and created a culture of minimizing and documenting its use ([Rust Book ch. 20.1](https://doc.rust-lang.org/book/ch20-01-unsafe-rust.html)). **[verified-search]**
- Koka structures its effect vocabulary by *strength*: `fun` (tail-resumptive) < `ctl` (full control) < `final ctl` (never resumes), and recommends always using the weakest operation that suffices ([Koka book](https://koka-lang.github.io/koka/doc/book.html)). **[verified-search]** Effects are declared in types, so "what can this function do" is visible at the signature.

**[inference]** Both precedents argue Sema's governance keywords should be (a) block/annotation-scoped and greppable, (b) graded by strength where possible (e.g., `simulate` variants that can/cannot cause side effects), (c) reflected in function *types/signatures* Koka-style so policies compose statically, not just dynamically.

### 2.3 Keyword catalog ergonomics review

**[inference]** — assessment of the BRIEF §3 catalog against precedent:

| Keyword | Grammatical role | Precedent | Verdict / risk |
|---|---|---|---|
| `semantics("...")` | expression (predicate) + `with semantics` block guard | `assert`, Koka effect types, Eiffel contracts | **Good.** Noun-as-guard is odd; consider verb form `holds("...")`/`ensure` for the expression position and keep `semantics` for declarations. Must be soft-keyword-safe: "semantics" is a plausible variable name in NLP code. |
| `simulate` | definition modifier (`simulate def` / `simulate interface`) | C# `partial`, Rust `async fn`, `extern` | **Good** as a `def` modifier. Risk: "simulate" implies physics/simulation to robotics users — Sema's actual target domain. Alternatives: `generate`, `oracle`, `model def`. Keep `simulate` only if docs define it early and hard. |
| `testable` | definition modifier | Rust `#[test]`, D `unittest`, `#[diagnostic]` namespace ([RFC 3368](https://rust-lang.github.io/rfcs/3368-diagnostic-attribute-namespace.html)) | **Weak as keyword.** Adjectives read as capabilities-you-request, but §3.4 semantics is "compiler synthesizes tests" — arguably should be *default-on* with `@no_synth_tests` opt-out. If opt-in, decorator `@testable(coverage=…)` beats a keyword. |
| `policy` | declaration + attachment (decorator) | Java annotations, Rust attribute macros, Cedar/OPA external policy langs | **Good** as declaration keyword (`policy NoExec: deny exec, spawn`) + decorator attachment (`@NoExec`). Precedent says keep policy *language* small and declarative; capability semantics live in runtime (see research doc on governance). |
| `monitor` | definition modifier | no direct PL precedent (closest: contracts + ML drift monitors) | **Name collision risk**: `monitor` is a classic concurrency term (Java/Hoare monitors). Since Sema is concurrency-heavy (BRIEF §4), consider `observed def` / `tracked` / `distribution`. If kept, docs must disambiguate immediately. |
| `native` | definition/module modifier | Java `native`, C# `extern`, CPython C-extensions | **Excellent** — Java's `native` is 30 years of exactly this meaning (implemented outside the language). Extending it to "translated into Sema by the toolchain" is a stretch; consider `native` (C-ABI bind) vs `ported`/`absorb` (LLM-assisted translation) as two distinct words, since §3.7 distinguishes the two paths. |
| `heal` / self-healing mode | runtime mode + block opt-in | no precedent; nearest: Erlang supervisors ("let it crash" + restart strategies) | **Good name, wrong default if global.** Erlang's lesson: recovery policy is *structural* (supervision trees), not a flag. `heal:` as a scoped block/context (`with heal(policy=...)`) + supervisor-like declarations scales better than a program-wide mode. |

**[inference]** General rules extracted from the precedents: (1) modifiers before `def` (`simulate def`, like `async def`) inherit Python muscle memory; (2) every new keyword should be introducible as a *soft* keyword under a PEG grammar; (3) each keyword needs a one-line "what it compiles to / what it guarantees" definition in the spec — Rust's `unsafe` works because its five superpowers are enumerable; `semantics` must be equally enumerable about what is checked, by what model, at what confidence.

---

## 3. Error messages that teach

### 3.1 Elm: the benchmark

Elm's "Compiler Errors for Humans" (0.15.1, 2015) and "Compilers as Assistants" (0.16) set the standard: show the user's actual code with the error region marked, say what was *expected vs found* in plain language, include a concrete hint in **every** message, and link to prose explanations of the concept ([elm-lang.org/news/compiler-errors-for-humans](https://elm-lang.org/news/compiler-errors-for-humans), [compilers-as-assistants](https://elm-lang.org/news/compilers-as-assistants)). **[verified-search]** Czaplicki framed the goal as minimizing the user's "translation time" from message to fix.

### 3.2 Rust: errors as structured data

- [RFC 1644](https://rust-lang.github.io/rfcs/1644-default-and-expanded-rustc-errors.html) redesigned rustc errors around the user's code: labeled spans on the source, primary/secondary annotations, `--explain` for extended prose. **[verified-search]**
- rustc's diagnostics are **machine-readable**: `--error-format=json` carries structured *suggestions* precise enough for `rustfix`/`cargo fix` to apply automatically ([rustc dev guide: diagnostics](https://rustc-dev-guide.rust-lang.org/diagnostics.html)). **[verified-search]**
- Library authors can shape compiler errors via `#[diagnostic::on_unimplemented]` ([RFC 3368](https://rust-lang.github.io/rfcs/3368-diagnostic-attribute-namespace.html)) — errors are an extensibility surface. **[verified-search]**
- HCI research backs this up: readability of error messages is a measurable, improvable property, and novices benefit most from messages that state the problem, locate it, and propose a fix ([Denny et al., CHI 2021](https://dl.acm.org/doi/10.1145/3411764.3445696)). **[verified-search]**

### 3.3 What *semantic* error messages must add (Sema-specific)

**[inference]** Sema's novel failures are statistical, so its diagnostics must carry **evidence**, not just spans:

- A `SemanticsViolation` should render like a rustc error *plus*: the predicate text, the verifier model + version, the score vs threshold, the offending excerpt(s), and a counterexample-style explanation ("this output contains X, which violates 'no SQL DDL'"). Confidence must be printed — a statistical check that presents itself as certain is a lie the BRIEF (§7 guarantee map) forbids.
- `monitor` drift alarms should read like a test report: compiled distribution summary vs observed window, divergence metric, top drifted categories — the "distribution-aware test reports" of BRIEF §6.
- Every diagnostic emitted as **JSON with machine-applicable suggestions from day one** (rustc precedent). This is doubly important for Sema because the primary consumer of many diagnostics will be the self-healing runtime (§3.8) and LLM agents — the error format *is* part of the LLM interface.
- Every error code gets an `--explain` page in the spec repo; those pages double as LLM few-shot corpus (§6).

---

## 4. Language tooling anatomy

### 4.1 LSP + rust-analyzer as the architecture reference

LSP's core economics: it turns the M editors × N languages problem into M + N by standardizing one JSON-RPC protocol ([microsoft.github.io/language-server-protocol](https://microsoft.github.io/language-server-protocol/)). **[verified-search]**

rust-analyzer's architecture doc ([architecture.md](https://github.com/rust-lang/rust-analyzer/blob/master/docs/book/src/contributing/architecture.md)) — **[verified]** (fetched):

- **Salsa incremental query database**: all derived facts (name resolution, macro expansion, type inference) are memoized queries over inputs; edits bump a revision counter, stale computations are *cancelled* via unwinding, and only affected queries recompute ([salsa overview](https://salsa-rs.github.io/salsa/overview.html)).
- **Lossless syntax trees** (rowan): full-fidelity trees keeping whitespace/comments; many APIs return `(T, Vec<Error>)` instead of `Result` — **analysis continues on broken code**, the normal state of an editor buffer.
- **Stated invariant**: "typing inside a function body never invalidates global derived data" — locality of incremental damage is a design rule, not an accident.
- Strict layering: VFS → syntax → HIR ("the brain") → `ide` (editor-vocabulary POD types) → LSP server as the only protocol-aware layer.

**[inference]** For Sema these are not optional patterns: BRIEF §3.9's "always current" semantic runtime memory (AST + call graph + embeddings + provenance) *is* a salsa-style incremental database with extra fact kinds. Sema should build **one query engine shared by compiler, LSP, and runtime knowledge graph** — the query-based compiler is the mechanism that makes `testable` incrementality (§3.4 "unchanged paths are not re-tested") and cheap context assembly for self-healing fall out of the same design. Embedding recomputation becomes just another memoized query invalidated by content hash.

### 4.2 tree-sitter

tree-sitter provides: GLR parsing of a `grammar.js`-authored CFG, **incremental** reparsing (Wagner & Graham's algorithm), and built-in error recovery producing usable trees for arbitrarily broken input; grammars compile to dependency-free C ([tree-sitter docs](https://tree-sitter.github.io/tree-sitter/), [Wagner & Graham lineage per tree-sitter docs](https://tree-sitter.github.io/tree-sitter/#underlying-research), [Zed blog](https://zed.dev/blog/syntax-aware-editing)). **[verified-search]** Indentation languages need an external scanner for INDENT/DEDENT tokens (as tree-sitter-python does). A tree-sitter grammar instantly buys highlighting/structural editing in Neovim, Helix, Zed, Emacs, and GitHub — most of the editor long tail for the price of one artifact.

### 4.3 VS Code extension anatomy

Layers, in shipping order ([Syntax Highlight Guide](https://code.visualstudio.com/api/language-extensions/syntax-highlight-guide), [Semantic Highlight Guide](https://code.visualstudio.com/api/language-extensions/semantic-highlight-guide), [Debugger Extension guide](https://code.visualstudio.com/api/extension-guides/debugger-extension)) **[verified-search]**:

1. **TextMate grammar** (regex, single-file) — day-one highlighting with zero server.
2. **LSP client** wiring to the Sema language server.
3. **Semantic tokens** from the LSP server enrich TextMate scopes with project-aware knowledge (VS Code falls back to TextMate scopes when a theme lacks semantic rules). For Sema, semantic tokens are unusually valuable: they can style *governed* code differently (e.g., everything downstream of a `policy` annotation, `simulate`-generated regions, code under `heal`).
4. **DAP debug adapter**: a standalone executable speaking the Debug Adapter Protocol over stdio — editor-independent by design, reusable in every DAP client ([DAP site](https://microsoft.github.io/debug-adapter-protocol/)).

### 4.4 Time-travel debugging precedent → semantic debugging

- **rr** records a process tree's kernel inputs + nondeterminism at ≤1.2× slowdown, replays with instruction-level determinism, and gives gdb reverse-execution — "debugging is tracing effects to their causes; easier if the debugger executes backwards" ([rr-project.org](https://rr-project.org/), [ACM Queue: To Catch a Failure](https://queue.acm.org/detail.cfm?id=3391621)). **[verified-search]**
- **Replay.io** records at the *runtime* level (browser/Node), then reconstructs any program state on demand by re-executing in a virtualized environment — "turns a program's entire execution into a first-class object" ([Replay blog](https://blog.replay.io/how-to-debug-an-effectively-deterministic-time-travel-debugger-(seriously...how!))). **[verified-search]**

**[inference]** Sema's runtime is the Replay.io position, not the rr position: it owns the interpreter/scheduler, so it can log the *semantic* event stream natively — model calls (prompt, seed, model hash, output), contract checks, policy decisions, distribution samples. Model calls are the dominant nondeterminism source; recording them makes replay of a "stochastic" program **deterministic and cheap** (replay reads cached model outputs instead of re-inferring). BRIEF §6's "semantic debugging (step through meanings/contracts, not just frames)" then becomes: DAP stepping granularity = contract boundary / semantic guard / model call, with the recorded evidence attached to each step. This same log is the self-healing runtime's input (§3.8) — one recording substrate, three consumers (debugger, healer, drift monitor).

---

## 5. Package manager + ecosystem bootstrap

### 5.1 cargo: the design that gets copied

Cargo bundles build + dependency resolution + lockfiles + test runner + doc generation + publishing behind one manifest; it is a major reason Rust tops "most admired" charts — Rust again the most-admired language (72%) in the 2025 Stack Overflow survey, and Cargo itself the most-admired dev tool at 71% ([SO Survey 2025](https://survey.stackoverflow.co/2025/technology), [Cargo Book](https://doc.rust-lang.org/cargo/)). **[verified-search]** Key wins to copy: lockfile-by-default reproducibility, semver-aware resolution, `cargo fix` migration automation, integrated `cargo doc`/`cargo test` making docs and tests cultural defaults, and **editions in the manifest**.

### 5.2 uv: speed as an adoption weapon

uv (Astral, Rust) replaced pip/virtualenv/pip-tools/pipx/pyenv in one binary at 10–100× pip's speed and conquered a 30-year-old entrenched ecosystem in ~18 months on performance + drop-in compatibility ([astral.sh/blog/uv](https://astral.sh/blog/uv), [uv docs](https://docs.astral.sh/uv/)). **[verified-search]** **[inference]** Lesson: DX performance is not polish, it is a *wedge*. A `sema` CLI that resolves, builds, and runs in sub-second times is an adoption feature co-equal with language semantics; conversely a slow `testable` compile loop (LLM-synthesized tests!) could kill the language — hence aggressive caching/incrementality is existential, not nice-to-have.

### 5.3 npm: the failure catalog

- **left-pad (2016)**: unpublishing an 11-line package broke the ecosystem — registry-mutability and micro-dependency risks ([npm blog: kik, left-pad, and npm](https://blog.npmjs.org/post/141577284765/kik-left-pad-and-npm)). **[verified-search]**
- **event-stream (2018), colors/node-ipc (2022)**: maintainer handoff and protestware — trust is per-version, not per-package.
- **Shai-Hulud (Sept 2025) and Shai-Hulud 2.0 (Nov 2025)**: a self-replicating *worm* — lifecycle scripts steal npm/GitHub credentials, republish trojaned versions of the victim's own packages; 700+ packages, ~27k malicious repos, ~14k secrets across 487 orgs within hours ([Unit 42](https://unit42.paloaltonetworks.com/npm-supply-chain-attack/), [Microsoft Security Blog](https://www.microsoft.com/en-us/security/blog/2025/12/09/shai-hulud-2-0-guidance-for-detecting-investigating-and-defending-against-the-supply-chain-attack/), [Wiz](https://www.wiz.io/blog/shai-hulud-2-0-ongoing-supply-chain-attack)). **[verified-search]** The recurring root cause: **install-time script execution with ambient authority**.

**[inference]** This is direct evidence for BRIEF §3.5's governance-native package manager, and it defines the requirements: (1) **no ambient install scripts** — installation is pure data movement; any build step runs capability-confined under the same `policy` machinery as user code; (2) immutable, content-addressed registry (left-pad impossible); (3) per-package declared capability manifests ("this package needs: net(api.foo.com)") enforced by the runtime, so a compromised transitive dep that suddenly wants `exec` fails *loudly at resolution time*. No mainstream package manager does (3); it is a differentiator only a language with native capability confinement can offer.

---

## 6. Docs-as-spec: making LLMs fluent in Sema at launch

Sema launches with zero training data. Evidence that this is survivable:

- **MTOB** (Kalamang, [arXiv:2309.16575](https://arxiv.org/abs/2309.16575)): LLMs learn to translate a language with *no web presence* from one grammar book in context, approaching human-learner quality (44.7/45.8 chrF vs human 51.6/57.0). **[verified-search]** Existence proof: a well-written reference document substitutes for pretraining exposure.
- **Grammar prompting** ([NeurIPS 2023, arXiv:2305.19234](https://arxiv.org/abs/2305.19234)): giving the model a BNF grammar in context and constraining decoding with an Earley parser makes LLMs competitive on unseen DSLs. **[verified-search]** Sema will ship a machine-readable grammar anyway (tree-sitter/PEG) — the same artifact belongs in the prompt and in constrained decoding.
- **MultiPL-T** ([arXiv:2308.09895](https://arxiv.org/abs/2308.09895)): translating high-resource (Python) training data via an LLM + generated tests + filtering produces effective fine-tuning corpora for low-resource languages, far more efficiently than more pretraining. **[verified-search]** Sema's `native`/porting toolchain (§3.7) *is* a MultiPL-T pipeline pointed at itself: every verified Python→Sema translation is a training pair.
- **In-context learning for extremely low-resource languages** works best zero-shot-with-alignment when the language is truly unseen ([arXiv:2508.19089](https://arxiv.org/abs/2508.19089), [NAACL 2024 arXiv:2403.16512](https://arxiv.org/abs/2403.16512)) — i.e., side-by-side Python↔Sema aligned examples are the highest-value doc format. **[verified-search]**
- **Distribution channels**: `llms.txt` ([llmstxt.org](https://llmstxt.org/), proposed by Jeremy Howard 2024) has real but contested adoption — used by Anthropic, Stripe, Cursor, Mintlify, while Google publicly declined support ([adoption state](https://llms-txt.io/blog/is-llms-txt-dead)). **[verified-search]** Anthropic's **Agent Skills** (`SKILL.md` folders with progressive disclosure, loaded on demand by Claude Code and the API) are a stronger channel for *procedural* knowledge like "how to write Sema" ([anthropic.com/news/skills](https://www.anthropic.com/news/skills), [skills docs](https://code.claude.com/docs/en/skills)). **[verified-search]**

**[inference — strategy]** The BRIEF §6 requirement "docs are the gold standard and the generator source" should be operationalized as one artifact set, many projections:

1. **Spec-as-data**: language spec authored in markdown with embedded, executable, tested examples (every snippet CI-verified — Rust's doctest culture). The spec repo is the single source.
2. Projections generated from it: `llms.txt` + `llms-full.txt`; a Sema **Agent Skill** (SKILL.md: cheatsheet → per-construct deep dives via progressive disclosure); the `--explain` error-code pages; the few-shot alignment corpus (Python↔Sema pairs).
3. **Grammar in the loop**: ship the PEG/BNF grammar as a prompt artifact and a constrained-decoding grammar (llama.cpp GBNF / Outlines-style) so on-device models (BRIEF §3.11) can only emit syntactically valid Sema.
4. **Compiler as verifier-in-the-loop**: Sema's own contracts/`testable` machinery scores generated code, closing the MultiPL-T filter loop natively.
5. **Benchmark from day one**: a MultiPL-E-style translated eval suite for Sema, tracked per model, so "can LLMs write Sema" is a measured number, not a vibe.

---

## 7. Adoption and the language graveyard

- **Empirics** (Meyerovich & Rabkin, [OOPSLA 2013](https://dl.acm.org/doi/10.1145/2509136.2509515) + [Socio-PLT](https://lmeyerov.github.io/projects/socioplt/paper0413.pdf)): adoption follows a power law; intrinsic features are secondary; open-source libraries, existing code, and familiarity dominate; developers value expressivity over correctness *stated* preferences. Languages spread niche-first, and interop with incumbent ecosystems is the top lever. **[verified-search]**
- **Corporate endorsement works**: Kotlin's new-user graph has two spikes — Google I/O 2017 (first-class Android) and 2019 (Android-preferred); jobs 4× within a quarter ([TechCrunch 2017](https://techcrunch.com/2017/05/17/google-makes-kotlin-a-first-class-language-for-writing-android-apps/), [Android Developers Blog](https://android-developers.googleblog.com/2022/08/celebrating-5-years-of-kotlin-on-android.html)). **[verified-search]**
- **Killer app works**: Rails is *the* canonical killer app — it, not Ruby's semantics, produced GitHub/Shopify/Airbnb-era adoption ([Ruby on Rails: Ruby's Killer App](https://link.springer.com/chapter/10.1007/978-1-4302-0364-3_13)). **[verified-search]**
- **Graveyard patterns [inference]**: CoffeeScript died when ES6 absorbed its features — a *thin-delta* language is annexed by its host ([Wikipedia: CoffeeScript](https://en.wikipedia.org/wiki/CoffeeScript)); Nim shows quality-without-wedge stalls; Mojo shows over-promising compatibility costs trust. Deaths correlate with: delta too small (absorbable), interop too weak (isolated), no killer workload, single-vendor risk.
- **[inference] Sema's absorbability test**: Python *will* absorb shallow versions of Sema's ideas as libraries (DSPy, Instructor and Guardrails are the shallow library versions already shipping — [04 §2.2–§2.3](./04-ai-native-languages.md)). What Python cannot absorb: capability confinement of arbitrary downstream code (needs the runtime), compile-time test synthesis with incremental caching (needs the compiler), no-GIL parallel model scheduling with resident quantized models (needs the runtime), distribution capture at compile time (needs the toolchain). **The killer app must sit squarely on those four**: the most credible candidate given BRIEF §1's forcing function is an *on-device autonomous agent/robotics runtime* — "verified-at-generation code on hardware where the cloud harness cannot follow." Secondary wedge: "the governed agent harness as a language" for teams currently duct-taping Cortex-style harnesses around Claude/GPT — a population that measurably exists and is in pain.

---

## 8. Toolchain milestone list (recommended order)

**[inference]**, sequenced by dependency and adoption leverage:

| # | Milestone | Rationale / precedent |
|---|---|---|
| 1 | **PEG reference grammar + tree-sitter grammar**, co-maintained, CI-checked against the same corpus | Grammar is triple-purpose: parser, editor support everywhere tree-sitter runs, LLM constrained-decoding artifact (§6.3) |
| 2 | **Salsa-style query-based front end** (lossless trees, `(T, Vec<Error>)` resilience) | rust-analyzer lesson: build the IDE-grade incremental core *first*; batch compiler is a client of it, not vice versa |
| 3 | **`sema` CLI**: fmt, check, run, lock-file deps — uv-class speed budget (<100ms no-op check) | uv/cargo evidence: tool speed is the wedge; one binary, no ceremony |
| 4 | **LSP server** on the query engine: diagnostics (JSON + machine-applicable fixes), completion, goto-def, semantic tokens | M+N economics; semantic tokens style governed/generated/healed regions distinctly |
| 5 | **VS Code extension**: TextMate grammar (day 1) → LSP client → semantic tokens | Shipping order per VS Code guides; TextMate alone gives a "real language" first impression |
| 6 | **Error-code registry + `--explain` pages** wired into spec repo | Elm/Rust evidence; pages double as LLM corpus |
| 7 | **DAP adapter v1** (frames/breakpoints) → **v2 semantic stepping** over the recorded model-call/contract event log | DAP standalone-executable design; Replay.io-style runtime-level recording (§4.4) |
| 8 | **Governed package manager**: content-addressed immutable registry, no install scripts, capability manifests | npm failure catalog (§5.3); the differentiator only Sema can ship |
| 9 | **Docs-as-spec pipeline**: doctested spec → llms.txt / Agent Skill / few-shot corpus / eval benchmark, regenerated in CI | §6 strategy; keeps "docs are the generator source" true mechanically |
| 10 | **Edition mechanism** live in the manifest from 0.1 | Rust editions: the escape hatch for future keyword/semantics evolution, cheap now, impossible to retrofit gracefully |

---

## Implications for Sema

1. **Pythonic indentation, explicitly not a superset.** Adopt Mojo's *landing* position (familiar syntax + real CPython interop), never its *launch* position (superset). Publish a short "differences from Python" page on day one, seeded from Codon's static-compilation divergence list — honesty here is an adoption asset.
2. **PEG grammar + soft keywords + editions.** Reserve the seven constructs now, but build the CPython-style PEG/soft-keyword machinery and a cargo-style edition field immediately, because a self-growing language (§3.8 BRIEF) will need to add keywords for the rest of its life.
3. **Rename two keywords.** `monitor` collides with 50 years of concurrency vocabulary in a concurrency-first language; `testable` describes a compiler default better expressed as opt-out. Keep `semantics`, `policy`, `native` (strong precedent), keep `simulate` only with hard early documentation; split `native` (C-ABI bind) from LLM-assisted porting (`ported`/`absorb`).
4. **Keywords are governance markers**: block-scoped, greppable, graded by strength (Koka `fun`/`ctl`/`final ctl` pattern), and surfaced in function signatures/types so policies compose statically — `unsafe`'s auditability is the cultural model.
5. **One incremental query engine under everything.** Compiler, LSP, `testable` incremental re-testing, and the §3.9 semantic knowledge graph are the same salsa-style database with different fact kinds. Do not build them separately. rust-analyzer's invariant ("typing in a body never invalidates global data") should be a stated Sema invariant extended to embeddings and synthesized tests.
6. **Diagnostics are an API with evidence.** Elm prose + rustc structured JSON + confidence/score/model-version fields for statistical checks. The self-healing runtime and LLM agents are first-class consumers, so machine-applicable fixes ship in v1, and every error code has a doctested `--explain` page that feeds the LLM corpus.
7. **Record model calls natively; get time-travel + healing + drift for free.** The runtime owns the scheduler, so a Replay.io-grade semantic event log (model call inputs/outputs/seeds, contract outcomes, policy decisions) is cheap; it powers deterministic replay of stochastic programs, DAP semantic stepping, `monitor` drift windows, and the healer's context — one substrate, four features.
8. **Package manager: capabilities or it didn't ship.** No install-time code execution, immutable content-addressed registry, per-package capability manifests enforced by the runtime. Shai-Hulud is the pitch slide.
9. **Speed is strategy.** uv proved DX performance alone flips entrenched ecosystems. Budget it like a feature: sub-100ms incremental check, cached `testable` synthesis, warm resident models for semantic checks.
10. **LLM fluency is an engineered launch deliverable**: doctested spec → grammar-in-prompt + constrained decoding → Python↔Sema aligned few-shot corpus → MultiPL-T-style synthetic training data from the porting toolchain → a tracked "can models write Sema" benchmark. MTOB says this works; grammar prompting says ship the grammar to the model.
11. **Pick the wedge Python can't absorb.** Position the killer app on runtime/compiler-bound capabilities (confinement, compile-time test synthesis, parallel resident-model scheduling, distribution capture): on-device governed agents/robotics first, "your agent harness as a language" second. A features-only delta gets CoffeeScript'd by Python libraries within two years.

## Sources

- Mojo FAQ — https://mojolang.org/docs/faq/
- Mojo as a Python superset (Modular forum) — https://forum.modular.com/t/mojo-as-a-python-superset/2490
- Mojo braces feature request (rejected) — https://github.com/modularml/mojo/issues/438
- Codon repo / docs / USENIX article — https://github.com/exaloop/codon , https://docs.exaloop.io/language/overview/ , https://www.usenix.org/publications/loginonline/codon-python-compiler
- Nim manual — https://nim-lang.org/docs/manual.html
- PEP 617 (PEG parser) — https://peps.python.org/pep-0617/
- PEP 622 / 635 (match, soft keywords) — https://peps.python.org/pep-0622/ , https://peps.python.org/pep-0635/
- PEP 492 (async/await) — https://peps.python.org/pep-0492/
- Async/await history — https://en.wikipedia.org/wiki/Async/await
- Rust Edition Guide — https://doc.rust-lang.org/edition-guide/editions/
- Rust RFC 2394 (async/await) — https://rust-lang.github.io/rfcs/2394-async_await.html
- Rust Book: Unsafe Rust — https://doc.rust-lang.org/book/ch20-01-unsafe-rust.html
- Koka book (effects, ctl) — https://koka-lang.github.io/koka/doc/book.html
- Elm: Compiler Errors for Humans / Compilers as Assistants — https://elm-lang.org/news/compiler-errors-for-humans , https://elm-lang.org/news/compilers-as-assistants
- Rust RFC 1644 (error format) — https://rust-lang.github.io/rfcs/1644-default-and-expanded-rustc-errors.html
- Rust RFC 3368 (#[diagnostic]) — https://rust-lang.github.io/rfcs/3368-diagnostic-attribute-namespace.html
- rustc dev guide: diagnostics — https://rustc-dev-guide.rust-lang.org/diagnostics.html
- Denny et al., CHI 2021 (error-message readability) — https://dl.acm.org/doi/10.1145/3411764.3445696
- Language Server Protocol — https://microsoft.github.io/language-server-protocol/
- rust-analyzer architecture — https://github.com/rust-lang/rust-analyzer/blob/master/docs/book/src/contributing/architecture.md
- Salsa — https://salsa-rs.github.io/salsa/overview.html
- tree-sitter — https://tree-sitter.github.io/tree-sitter/
- Zed: syntax-aware editing — https://zed.dev/blog/syntax-aware-editing
- VS Code syntax/semantic-highlight/debugger guides — https://code.visualstudio.com/api/language-extensions/syntax-highlight-guide , https://code.visualstudio.com/api/language-extensions/semantic-highlight-guide , https://code.visualstudio.com/api/extension-guides/debugger-extension
- Debug Adapter Protocol — https://microsoft.github.io/debug-adapter-protocol/
- rr — https://rr-project.org/ ; ACM Queue record/replay — https://queue.acm.org/detail.cfm?id=3391621
- Replay.io engineering blog — https://blog.replay.io/how-to-debug-an-effectively-deterministic-time-travel-debugger-(seriously...how!)
- Cargo Book — https://doc.rust-lang.org/cargo/
- Stack Overflow Developer Survey 2025 — https://survey.stackoverflow.co/2025/technology
- uv — https://astral.sh/blog/uv , https://docs.astral.sh/uv/
- npm left-pad postmortem — https://blog.npmjs.org/post/141577284765/kik-left-pad-and-npm
- Shai-Hulud analyses — https://unit42.paloaltonetworks.com/npm-supply-chain-attack/ , https://www.microsoft.com/en-us/security/blog/2025/12/09/shai-hulud-2-0-guidance-for-detecting-investigating-and-defending-against-the-supply-chain-attack/ , https://www.wiz.io/blog/shai-hulud-2-0-ongoing-supply-chain-attack
- MTOB (Kalamang) — https://arxiv.org/abs/2309.16575
- Grammar Prompting for DSL Generation — https://arxiv.org/abs/2305.19234
- MultiPL-T knowledge transfer — https://arxiv.org/abs/2308.09895 , https://dl.acm.org/doi/10.1145/3689735
- LRPL code-gen survey — https://dl.acm.org/doi/10.1145/3770084
- Low-resource ICL — https://arxiv.org/abs/2403.16512 , https://arxiv.org/abs/2508.19089
- llms.txt — https://llmstxt.org/ , adoption state https://llms-txt.io/blog/is-llms-txt-dead
- Anthropic Agent Skills — https://www.anthropic.com/news/skills , https://code.claude.com/docs/en/skills
- Meyerovich & Rabkin — https://dl.acm.org/doi/10.1145/2509136.2509515 , https://lmeyerov.github.io/projects/socioplt/paper0413.pdf
- Kotlin/Google I/O 2017 — https://techcrunch.com/2017/05/17/google-makes-kotlin-a-first-class-language-for-writing-android-apps/ , https://android-developers.googleblog.com/2022/08/celebrating-5-years-of-kotlin-on-android.html
- Rails as killer app — https://link.springer.com/chapter/10.1007/978-1-4302-0364-3_13
- CoffeeScript — https://en.wikipedia.org/wiki/CoffeeScript
