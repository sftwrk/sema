# 09 — The Verification Substrate: `testable`, Contracts, Semantic Validators, Completeness Checking

> Research input for Sema's verification design (BRIEF §3.4 `testable`, §3.10 contracts & completeness, §3.2 `semantics`, §7 guarantee map). Requirements source: [../BRIEF.md](../BRIEF.md).
> Date: 2026-07-07. Tags: **[verified]** = claim read directly from the cited source (page fetch or first-party excerpt); **[inference]** = my reasoning on top of verified material.

---

## 1. Framing: what `testable` actually has to be

The brief asks for compile-time autonomous verification: functions marked `testable` get synthesized, call-stack-aware, edge-case-seeking, coverage-driven tests **before the user writes any test**, incrementally re-run only on changed paths ([../BRIEF.md](../BRIEF.md) §3.4). No single existing technique delivers this; but the pieces exist and are individually mature:

- **Generation** of inputs/oracles: property-based testing, fuzzing, symbolic execution, LLM test synthesis.
- **Adequacy** measurement: coverage and (much stronger) mutation testing.
- **Affordability**: incremental build-system semantics (Bazel/Buck2) and query-level incrementality (Salsa).
- **Specification**: contracts (Eiffel → SPARK → Dafny → Racket blame) as the oracle language.
- **Statistical oracles**: LLM judges, NLI checkers, semantic entropy, small verifier models — needed because Sema programs contain generative (`simulate`) components whose correctness is not a boolean predicate.

The rest of this doc reviews each layer's state of the art with numbers, then proposes a layered architecture with a cost model and caching strategy (§7).

---

## 2. Automated test generation: state of the art

### 2.1 Property-based testing (PBT)

- QuickCheck (Claessen & Hughes, ICFP 2000) established the paradigm: random inputs + user-written properties + shrinking ([paper](https://www.cs.tufts.edu/~nr/cs257/archive/john-hughes/quick.pdf)). Hypothesis modernized it for Python with integrated shrinking via choice-sequence internals ([JOSS paper](https://joss.theoj.org/papers/10.21105/joss.01891.pdf), [docs](https://hypothesis.readthedocs.io/)).
- **[verified]** The first large empirical evaluation of PBT in practice (Goldstein et al., OOPSLA 2025, [ACM](https://dl.acm.org/doi/10.1145/3764068), [PDF](https://cseweb.ucsd.edu/~mcoblenz/assets/pdf/OOPSLA_2025_PBT.pdf)) studied 426 Python projects using Hypothesis, formalized **12 categories of properties** checkable by intraprocedural static analysis, and ran mutation testing (mutmut) on 40 projects: **each property-based test kills on average ~50× as many mutants as the average unit test**. This is the strongest quantitative evidence that properties are a far denser verification currency than example tests.
- **[verified]** An earlier practice study (Goldstein et al., ICSE 2024, [PDF](https://harrisongoldste.in/papers/icse24-pbt-in-practice.pdf)) found the main adoption blockers are *writing generators and properties*, not running them — exactly the part an LLM stage can synthesize.
- **[verified]** Hypothesis ships a **Ghostwriter** ([docs](https://hypothesis.readthedocs.io/en/latest/ghostwriter.html), [source](https://hypothesis.readthedocs.io/en/latest/_modules/hypothesis/extra/ghostwriter.html)) that writes property tests automatically from type signatures and recognized algebraic patterns (roundtrip, idempotence, commutativity, binary-operation laws). It is template/introspection-based — deterministic, no LLM — a direct precedent for a *toolchain-deterministic* first tier of `testable`.

**[inference]** PBT's ~50× mutant-kill density means Sema's `testable` should synthesize *properties + generators*, not example tests, as its primary artifact. Example tests are the fallback, not the goal.

### 2.2 Coverage-guided fuzzing

- **[verified]** AFL++ ([GitHub](https://github.com/AFLplusplus/AFLplusplus), [WOOT'20 paper](https://www.usenix.org/system/files/woot20-paper-fioraldi.pdf)) and libFuzzer ([docs](https://llvm.org/docs/LibFuzzer.html)) are the confirmed state-of-the-art greybox fuzzers; Google's [FuzzBench](https://github.com/google/fuzzbench) is the standard comparison harness. Core loop: coverage instrumentation → corpus of interesting inputs → mutate → keep inputs that reach new edges.
- **[verified]** OSS-Fuzz has been running this continuously for open source since 2016; harness writing (the "fuzz driver") remained the manual bottleneck until **OSS-Fuzz-gen** ([GitHub](https://github.com/google/oss-fuzz-gen), [blog](https://blog.oss-fuzz.com/posts/introducing-llm-based-harness-synthesis-for-unfuzzed-projects/)) used LLMs to synthesize drivers: valid targets for 160+ C/C++ projects, line-coverage increases up to ~30% over human-written harnesses (e.g. +31% on TinyXML2), with an LLM repair loop driven by compiler errors and coverage feedback.
- **[verified]** **Fuzz4All** (ICSE 2024, [arXiv:2308.04748](https://arxiv.org/abs/2308.04748)) uses an LLM as the *mutation engine itself* for structured-language inputs (C, C++, Go, SMT2, Java, Python): average **+36.8% coverage** over language-specific fuzzers, **98 bugs found** (64 confirmed new) in GCC, Clang, Z3, CVC5, OpenJDK, Qiskit.

**[inference]** The proven pattern is *LLM proposes, coverage decides*: generative components sit inside a deterministic feedback loop whose accept/reject signal (new edges) is objective. This is the template for every LLM stage in Sema's compiler.

### 2.3 Symbolic / concolic execution

- **[verified]** KLEE (OSDI 2008, [paper](https://llvm.org/pubs/2008-12-OSDI-KLEE.html)) achieved >90% average line coverage on all 89 GNU coreutils, beating the developers' hand-written suites, purely automatically. Ceiling: path explosion, environment modeling, solver cost — symbolic execution is superb on small, self-contained, branch-dense code and degrades on large stateful systems.
- **[verified]** **CrossHair** ([GitHub how-it-works](https://github.com/pschanely/CrossHair/blob/main/doc/source/how_does_it_work.rst), [contracts docs](https://crosshair.readthedocs.io/en/latest/contracts.html)) is the modern Python instantiation: it *executes* your function with symbolic proxy values (a `SymbolicInt` wraps a Z3 expression) and attempts to falsify pre/postconditions written as contracts. Limitations documented by the authors: side effects are dangerous (mitigated by `sys.addaudithook` guards, imperfect), symbolic values are forced concrete at opaque external-function boundaries, and printing/reflection collapses symbolism.
- **[verified]** LLM+concolic hybrids are appearing (e.g. Cottontail, [arXiv:2504.17542](https://arxiv.org/pdf/2504.17542), LLM-driven concolic execution for structured inputs), consistent with the "LLM proposes, solver checks" pattern.

**[inference]** For Sema, concolic checking is the *counterexample engine for contracts*: because Sema controls its own interpreter/IR (unlike CrossHair, which fights CPython), symbolic proxies can be a first-class evaluation mode of the runtime, with `simulate`/model calls treated as uninterpreted functions bounded by their output contracts. That sidesteps CrossHair's biggest weakness (opaque boundaries) by making the boundary's contract the summary.

### 2.4 Mutation testing — the adequacy oracle

- **[verified]** Just et al. (FSE 2014, [PDF](https://homes.cs.washington.edu/~rjust/publ/mutants_real_faults_fse_2014.pdf), [ACM](https://dl.acm.org/doi/10.1145/2635868.2635929)): using 357 real faults from Defects4J, **73% of real faults are coupled to common mutants** — test suites that kill mutants detect real faults at significantly higher rates, independent of coverage. This is the empirical license to use mutation score as a completeness proxy.
- **[verified]** Google runs mutation testing at scale with a **diff-based, probabilistic, one-mutant-per-covered-line** design to keep cost sane (Petrović & Ivanković, [ICSE-SEIP 2018](https://research.google.com/pubs/archive/46584.pdf); "Practical Mutation Testing at Scale", [IEEE TSE 2022](https://www.computer.org/csdl/journal/ts/2022/10/09524503/1wpqGmxSESI)); a longitudinal study found lasting positive effects on developer testing practice ([ICSE 2021](https://homes.cs.washington.edu/~rjust/publ/mutation_testing_practices_icse_2021.pdf)).
- **[verified]** EvalPlus (NeurIPS 2023, [arXiv:2305.01210](https://arxiv.org/abs/2305.01210), [GitHub](https://github.com/evalplus/evalplus)) is the negative result that motivates all of this: extending HumanEval's tests 80× dropped measured pass@1 by up to ~19-23% across models (GPT-4: −13.1%). **Weak test suites systematically overreport LLM-code correctness.** A `testable` keyword backed by weak tests would be worse than useless — it would launder wrong code as verified.

**[inference]** Mutation score, not line coverage, must be the internal adequacy metric that gates whether `testable` reports green. Google's diff-based sampling shows how to keep it affordable; Sema's compiler owns the IR, so mutant generation is a trivial IR pass.

### 2.5 LLM test generation — real-world acceptance numbers

- **[verified]** **TestGen-LLM** (Meta, [arXiv:2402.09171](https://arxiv.org/abs/2402.09171)): "Assured LLM-based Software Engineering" — every generated test must pass deterministic filters (builds, passes repeatedly ×5, measurably increases coverage) before a human sees it. Results on Instagram/Facebook: **75% of test cases built, 57% passed reliably, 25% increased coverage**; in deployment it improved 11.5% of targeted classes and **73% of its recommendations were accepted by engineers** into production.
- **[verified]** **ACH** (Meta, FSE 2025, [arXiv:2501.12862](https://arxiv.org/html/2501.12862v1), [blog](https://engineering.fb.com/2025/02/05/security/revolutionizing-software-testing-llm-powered-bug-catchers-meta-ach/), [follow-up](https://engineering.fb.com/2025/09/30/security/llms-are-the-key-to-mutation-testing-and-better-compliance/)) inverts the pipeline: engineers describe a *concern class* in plain text (e.g. privacy leaks); an LLM generates **targeted mutants** embodying that concern, then generates **tests guaranteed to kill those mutants** (the kill is checked by execution, so the guarantee is deterministic). Applied to 10,795 Kotlin classes across 7 platforms: 9,095 mutants, 571 hardening tests, **73% accepted by privacy engineers, 36% judged privacy-relevant**; an LLM equivalent-mutant detector reached precision 0.79 / recall 0.47 raw, **0.95 / 0.96 with simple pre-processing**.

**[inference]** Two robust lessons: (a) acceptance rates near 3/4 are achievable *only* when every LLM artifact is post-hoc validated by execution before surfacing; (b) natural-language concern → mutants → killing tests is precisely the compilation path for Sema's `semantics("...")` predicates into deterministic regression tests. ACH is arguably the closest existing system to `testable` + `semantics` combined.

---

## 3. Incremental verification: what makes compile-time `testable` affordable

Compile-time test synthesis + fuzzing + mutation is unaffordable if run from scratch per build. The machinery that fixes this exists in two flavors:

### 3.1 Build-graph level (Bazel / Buck2)

- **[verified]** Bazel caches **test results as build artifacts**: a test re-runs only when its action key (transitive input digests, cmdline, environment) changes; results are shared org-wide via remote cache ([Bazel remote caching docs](https://bazel.build/remote/cache-remote), [ACM Queue on Bazel remote caching](https://queue.acm.org/detail.cfm?id=3287302)). Known sharp edge: cached failures can mask fixes if inputs aren't fully tracked ([bazel#11057](https://github.com/bazelbuild/bazel/issues/11057)) — hermeticity is a prerequisite, not an optimization.
- **[verified]** **Target determination** computes the affected subgraph between two commits so CI builds/tests only that: [bazel-contrib/target-determinator](https://github.com/bazel-contrib/target-determinator) (with cquery-result caching across commits) and [facebookincubator/buck2-change-detector](https://github.com/facebookincubator/buck2-change-detector) (dump target graph before/after, diff, `buck2 test $AFFECTED`).

### 3.2 Query level (Salsa / rust-analyzer)

- **[verified]** Salsa ([GitHub](https://github.com/salsa-rs/salsa), [book](https://salsa-rs.github.io/salsa/overview.html)) structures computation as memoized queries with tracked dependencies; its **red-green algorithm** ([reference](https://salsa-rs.github.io/salsa/reference/algorithm.html)) re-validates a memo by first checking whether any *dependency's value* actually changed (not merely was re-executed) — early cutoff means an edit that doesn't change a function's type signature never invalidates downstream type checks. **Durability** tags (e.g. crates.io deps = high, workspace = low) let whole swaths of memos be revalidated in O(1) ([rust-analyzer on durable incrementality](https://rust-analyzer.github.io/blog/2023/07/24/durable-incrementality.html)); rustc's query system uses the same red-green scheme ([rustc dev guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation.html)).

**[inference]** For Sema, verification results are *query memos*, not CI artifacts: `verify(fn, contract_set, verifier_version)` is a Salsa-style query whose inputs are the function's **semantic hash** (post-parse, comment/whitespace-insensitive IR digest), the transitive contract environment of its callees, and the toolchain/verifier version. Early cutoff then gives BRIEF §3.4's "unchanged paths are not re-tested" for free: editing a callee's body without changing its *contract* does not invalidate callers' verification memos — only the callee's own. This is the single most important architectural decision in this doc (see §7.3).

---

## 4. Contracts at compile time and runtime — and why blame is load-bearing

### 4.1 The static end: Eiffel → SPARK → Dafny

- Eiffel's Design by Contract (Meyer, 1986–92) introduced pre/post/invariant as language constructs with runtime monitoring and blame-by-position: precondition failure = caller's fault, postcondition = callee's ([Eiffel DbC docs](https://www.eiffel.org/doc/eiffel/ET-_Design_by_Contract_%28tm%29%2C_Assertions_and_Exceptions)).
- **[verified]** SPARK (Ada subset + provers) defines **graded assurance levels** — Stone / Bronze / Silver / Gold / Platinum — where Silver (proof of absence of runtime errors) is the recommended default for critical code and Gold adds key functional properties ([SPARK User's Guide §8](https://docs.adacore.com/spark2014-docs/html/ug/en/usage_scenarios.html), [AdaCore adoption guidance](https://www.adacore.com/uploads/books/pdf/ePDF-ImplementationGuidanceSPARK.pdf)). Industrial reality check: NVIDIA uses Ada/SPARK for the most critical ISO-26262 components of Drive OS and co-published a reference process ([AdaCore/NVIDIA announcement](https://www.adacore.com/press/ada-and-spark-enter-the-automotive-iso-26262-market-with-nvidia), [process](https://nvidia.github.io/spark-process/)). The graded-levels idea — *verification as a dial, not a switch* — is directly reusable.
- **[verified]** Dafny at AWS: Cedar and the new authorization engine were built via "verification-guided development"; the engine serving ~1B authorization requests/sec was deployed in 2024 without incident with a 3× performance win, and the Dafny model is ~1/6 the size of production code ([ICSE 2025 paper](https://assets.amazon.science/bb/40/22ac44f84f6d8eb625ac9666a00f/formally-verified-cloud-scale-authorization.pdf), [CACM systems-correctness practices](https://cacm.acm.org/practice/systems-correctness-practices-at-amazon-web-services/)). The documented UX pain is **proof brittleness**: inconsequential edits break previously-passing SMT proofs; AWS defined a restricted mode ("Dafny64") to reduce solver resource variance. **[inference]** Auto-active SMT verification is viable for a small verified core (Sema's runtime, policy engine, scheduler) but is the wrong default UX for user-level `testable` — brittle proofs would make the compiler feel haunted.

### 4.2 The dynamic end: higher-order contracts and blame

- **[verified]** Findler & Felleisen (ICFP 2002, [PDF](https://www2.ccs.neu.edu/racket/pubs/icfp2002-ff.pdf)) solved contract checking for higher-order values: a function contract wraps the value in a monitor that checks the argument with *reversed* blame labels and the result with original labels — obligations flow with values. Dimoulas et al. (POPL 2011, ["Correct Blame for Contracts"](https://www2.ccs.neu.edu/racket/pubs/popl11-dfff.pdf)) gave the criterion (complete monitoring) under which blame provably lands on the actual violator, no scapegoating; extensions cover intersection/union contracts ([Williams et al., OOPSLA 2018](https://jgbm.github.io/pubs/williams-oopsla18-blame.pdf)). Racket's contract system is the production embodiment ([Racket contracts guide](https://docs.racket-lang.org/guide/contracts.html)).
- **[verified]** Contracts also power *static* checking of untyped code: higher-order symbolic execution *via* contracts (Tobin-Hochstadt & Van Horn, OOPSLA 2012, [PDF](https://www2.ccs.neu.edu/racket/pubs/oopsla12-thvh.pdf)) uses contracts as symbolic summaries of unknown code — exactly the role `simulate` interfaces must play in Sema's analyzer.

**[inference — why blame is critical for Sema.** A Sema call chain interleaves deterministic functions, `simulate` blocks, and model-mediated validators. When a contract fails three frames downstream of a generative call, the runtime must answer: *did the model produce out-of-contract output (positive blame on the `simulate` party), did deterministic code corrupt it (blame the transformer), or was the input already bad (negative blame on the caller)?* Without principled blame, self-healing (BRIEF §3.8) repairs the wrong component — e.g. "fixing" correct deterministic code to tolerate garbage the model should never have emitted. Findler-Felleisen monitors give this for free if every boundary (function calls, `simulate` outputs, FFI edges to Python/TS) is a contract boundary with party labels. Blame labels are also precisely the routing key for the self-healing planner: blame → which component to regenerate/repair → which verification memos to invalidate.]

---

## 5. Semantic validation: the statistical oracle layer

Sema's `semantics("...")` guards and `simulate` contracts need oracles that are inherently statistical. Evidence on what each family delivers:

### 5.1 LLM-as-judge: usable but not as a lone authority

- **[verified]** The 2025-2026 meta-evaluation literature converges on: judges show high *reliability* (self-consistency) without *validity* — systematic position bias, self-/family-preference, style-over-substance effects; verdicts can flip when candidate order flips ("Reliability without Validity", [arXiv:2606.19544](https://arxiv.org/html/2606.19544); bias study across 21 judges / ~541k judgments — which, notably, measures verbosity bias as small (<0.011), so verbosity effects rest on the earlier LLM-as-judge literature ([arXiv:2306.05685](https://arxiv.org/abs/2306.05685)); survey material at [emergentmind topic page](https://www.emergentmind.com/topics/llm-as-a-judge-evaluation)). Mitigations with measured effect: order randomization/swap-and-vote, ensembles, meta-judges ([arXiv:2504.17087](https://arxiv.org/pdf/2504.17087)).
- **[inference]** Consequence: a single raw judge call must never be the semantics of a language construct. `semantics(...)` needs a *protocol* (symmetrized, ensembled or verifier-model-backed, calibrated to a threshold with a stated FPR) — the construct's spec should define the protocol, not the model.

### 5.2 NLI-style checkers and small verifier models (the on-device path)

- **[verified]** **MiniCheck** (EMNLP 2024, [arXiv:2404.10774](https://arxiv.org/abs/2404.10774)): a 770M-parameter grounding/fact-checking model matching GPT-4-level accuracy on the LLM-AggreFact benchmark at ~400× lower cost, trained on GPT-4-synthesized challenge data. Existence proof that *sub-1B specialized verifiers reach frontier-judge accuracy on scoped checking tasks* — the exact regime Sema needs (BRIEF: quantized, always-resident models).
- **[verified]** Process/generative reward models: step-level verification beats outcome-only supervision; GenRM frames verification as generation ("Yes/No" token likelihood, optionally with CoT) and trains from synthetic critiques (Generative Verifiers, ICLR 2025, [OpenReview](https://openreview.net/pdf?id=Ccwp4tFEtE); GenPRM, [arXiv:2504.00891](https://arxiv.org/abs/2504.00891); PRM survey, [arXiv:2510.08049](https://arxiv.org/pdf/2510.08049)).
- **[inference]** Sema's model runtime should treat "verifier" as a first-class model *role*: small, distilled per check-class (groundedness, policy compliance, format/semantic-trait conformance), swappable, with the check-class's calibration data shipped alongside the model — mirroring how MiniCheck was distilled from a frontier teacher.

### 5.3 Uncertainty as a native signal

- **[verified]** **Semantic entropy** (Farquhar et al., *Nature* 2024, [OATML summary](https://oatml.cs.ox.ac.uk/blog/2024/06/19/detecting_hallucinations_2024.html)): sample k generations, cluster by bidirectional entailment, compute entropy over meaning-clusters; detects confabulations with AUROC substantially above likelihood baselines. Cost: 5-10× generation. **Semantic entropy probes** ([arXiv:2406.15927](https://arxiv.org/abs/2406.15927)) predict SE from a single generation's hidden states (AUROC ~0.7-0.95 by layer/task, near-zero overhead); cheaper samplers exist ([arXiv:2504.03579](https://arxiv.org/abs/2504.03579), same AUROC at ~53% of samples).
- **[verified]** **Self-consistency** (Wang et al., ICLR 2023, [arXiv:2203.11171](https://arxiv.org/abs/2203.11171)): sample diverse reasoning paths, majority-vote the answer; +17.9% absolute on GSM8K — the canonical accuracy-for-compute knob when outputs are discrete/comparable.
- **[inference]** Because Sema owns the inference runtime (unlike harnesses calling opaque APIs), hidden-state probes are actually implementable: every `simulate` output can carry a near-free uncertainty score; SE-with-sampling and self-consistency become *escalation modes* the scheduler turns on when the probe is uncertain or the policy demands it. Uncertainty should be a field on generative values, like the embedding (BRIEF §3.1).

---

## 6. Completeness checking (anti-laziness): prior art

The brief's complaint — stubs, mocks, `not implemented`, half-executed plans reported green — decomposes into three provably different problems:

1. **Syntactic incompleteness** — statically decidable. Prior art: **typed holes**. GHC's `_` holes ([GHC user guide](https://downloads.haskell.org/ghc/latest/docs/users_guide/exts/typed_holes.html)) and Idris/Agda interactive holes make "unfinished" a *first-class, compiler-tracked state* rather than a runtime lie; Rust's `todo!()`/`unimplemented!()` ([std docs](https://doc.rust-lang.org/std/macro.todo.html)) type-check but panic, and are trivially greppable/lintable. **[inference]** Sema should invert the LLM failure mode: make the honest hole (`hole` / `todo` expression) *cheaper for a generator to emit than a fake implementation*, then make release compilation reject reachable holes. Completeness = "no holes + no trivially-degenerate bodies", checked by the compiler over its own IR (constant-return bodies, parameter-ignoring bodies, catch-and-swallow, mock objects escaping test scope — all decidable AST/dataflow properties).
2. **Semantic incompleteness** — body exists but does nothing meaningful. Not statically decidable in general (equivalent to program equivalence), but *bounded* by adequacy tooling: **[verified]** mutation testing detects tests that assert nothing (a stub-quality test kills ~no mutants — the EvalPlus result in §2.4 is this phenomenon at benchmark scale, [arXiv:2305.01210](https://arxiv.org/abs/2305.01210)); **[verified]** LLM-specific studies confirm placeholder/unfinished core-module code is a distinct, common failure category in repo-level generation (RealBench, [arXiv:2604.22659](https://arxiv.org/pdf/2604.22659)) and that deterministic AST-vs-knowledge-base validation catches a large class of hallucinated APIs/identifiers ([arXiv:2601.19106](https://arxiv.org/html/2601.19106v1)). **[inference]** The strongest available completeness oracle is *mutation score against synthesized properties*: a stubbed function cannot kill mutants of the spec-relevant behavior, so `testable`'s green light doubles as the completeness certificate.
3. **Plan incompleteness** — an agent reports a multi-step task done when steps were skipped. No language-level prior art; harnesses (Cortex/Synapse lineage) do it with explicit plan artifacts + per-step verification gates. **[inference]** In Sema this becomes checkable because plans are values: a `plan` whose steps carry postcondition contracts is complete iff every step's postcondition memo is green — "reported done" is replaced by "verification memos exist and are current."

**[verified]** Nothing in the surveyed literature offers a language construct for anti-laziness; the closest are typed holes (tracking) and mutation adequacy (detection). Sema would be first to combine them as a compiler guarantee. That is a real gap, not reinvention.

---

## 7. Proposal: Sema's layered verification architecture

### 7.1 The four layers

**L0 — Deterministic (compile-time, always on).** Types; contract well-formedness; capability/policy checking (§3.5); syntactic completeness (holes, degenerate-body lints); AST-vs-knowledge-base identifier/API validation for generated code (per [arXiv:2601.19106](https://arxiv.org/html/2601.19106v1)). Verdicts: proofs/refutations. Cost: milliseconds, fully cacheable, zero false green.

**L1 — Deterministic-adversarial (the `testable` engine).** Per `testable` function, in escalating budget order:
1. *Ghostwritten properties* (deterministic templates from signature + contract algebra, Hypothesis-Ghostwriter-style §2.1) + LLM-proposed properties/generators, **all filtered TestGen-LLM-style** (build, pass ×N, increase coverage) before admission (§2.5).
2. *Concolic contract falsification* on the Sema IR (CrossHair-style, `simulate`/FFI as contract-summarized uninterpreted functions, §2.3).
3. *Coverage-guided fuzzing* of contract-annotated entry points for a budgeted number of executions (§2.2).
4. *Mutation adequacy*: diff-based, sampled mutants (Google-style §2.4); the suite must clear a mutation-score threshold or `testable` reports **amber (inadequate)**, never green. ACH-style concern-driven mutants compile `semantics("...")` concerns into targeted mutants + killing tests (§2.5).
Verdicts: counterexample (red, with blame), adequate-no-counterexample (green + mutation score), inadequate (amber). All statistical only in *completeness*, never in *soundness*: a red is always a real, replayable failure.

**L2 — Statistical (semantic oracles, compile-time sampling + runtime monitoring).** For `semantics(...)` and `simulate` contracts: calibrated small verifier models (MiniCheck-class, §5.2) as the default on-device judge; hidden-state uncertainty probes on every generation (§5.3); escalation ladder probe → self-consistency k-vote → semantic-entropy clustering → ensemble judge, chosen by policy and uncertainty. Verdicts are (score, threshold, calibration-set id, FPR/FNR estimate) — the guarantee map (BRIEF §7) requires reporting them as statistical, never as proofs. Compile-time role: sample the generative component n times against its contract to estimate pass-rate + capture the output distribution baseline for `monitor` (§3.6); runtime role: same validators on live traffic, drift = distributional distance from the compiled baseline.

**L3 — Adversarial-generative (background, budget-gated).** An attacker loop: LLM red-teams contracts and `semantics` predicates (prompt-injection into `simulate` inputs, boundary abuse, Fuzz4All-style structured-input generation §2.2), attempts to produce inputs that make L2 verdicts flip or L1 contracts fail. Every adversarial find is *distilled downward*: a successful attack becomes a permanent L1 regression test (deterministic replay) — the ACH pattern of converting concerns into killed mutants. L3 never blocks builds; it feeds L1.

**Blame spine (cross-cutting).** Every layer's failure carries Findler-Felleisen party labels (§4.2): boundaries = function calls, `simulate` outputs, FFI edges, policy domains. Blame routes (a) the error message, (b) the self-healing target, (c) cache invalidation (only the blamed party's memos are dirtied).

### 7.2 Cost model

| Layer | When | Marginal cost | Cacheability | False green risk |
|---|---|---|---|---|
| L0 | every build | ms/function | total (pure function of IR) | none |
| L1.1 properties | on contract/body change | ~100ms-1s/function (N examples) | total (seeded, hermetic) | low, bounded by adequacy |
| L1.2 concolic | on contract/body change | 1-30s/function, capped | total | low (path-bounded) |
| L1.3 fuzz | budgeted, async | CPU-seconds→minutes, configurable | corpus is the cache | low |
| L1.4 mutation | on suite change | ~1 mutant/line sampled × suite runtime | per (mutant, suite) pair | measures it, doesn't add it |
| L2 verifier model | per generative contract | one small-model forward pass (~ms-10ms on-device) | verdict-cacheable per (input-hash, model, threshold) | calibrated FPR/FNR, reported |
| L2 escalation | on uncertainty/policy | k× generation (k=3-10) | per input-hash | reduced, still statistical |
| L3 | idle/CI cycles | unbounded, budget-gated | findings distill to L1 (permanent) | n/a (only adds reds) |

**[inference]** Design rule from the numbers: *depth per dollar rises as you go down the stack only when guided*. Blind fuzzing is cheap per execution but weak per insight; a single ACH-style targeted mutant + killing test costs one LLM call plus a suite run and yields a permanent deterministic guarantee. So the budget allocator should prefer converting L2/L3 statistical findings into L1 deterministic artifacts over spending more raw L1 cycles — the system should *accrete determinism over time*.

### 7.3 Caching strategy

1. **Verification-as-query.** Every verdict is a Salsa-style memo `verify_L{n}(fn_semhash, contract_env_hash, verifier_version, budget_class) → Verdict` with red-green revalidation and early cutoff (§3.2). Contract signatures act as *firewalls*: a body edit that preserves the callee's contract does not invalidate callers' memos — this is what makes BRIEF §3.4's "unchanged paths not re-tested" precise. **[inference]** Corollary: contracts must be part of the public type of a function, because they are the cache key of the entire verification economy.
2. **Semantic hashing, not file hashing.** Key on the post-parse IR digest (α-renamed, comment/format-insensitive) so refactors don't stampede the cache; the AST-as-public-artifact requirement (BRIEF §6) supplies this.
3. **Durability tiers** (Salsa durabilities, §3.2): stdlib/deps = high; project contracts = medium; bodies under active edit = low. Model-version bumps are a *durability event*, not a full flush: only L2 memos keyed on that model dirty.
4. **Content-addressed corpus + counterexample store.** Fuzz corpora, shrunk counterexamples, killed-mutant records, and adversarial finds are CAS artifacts shared Bazel-remote-cache-style across machines/CI ([Bazel remote cache](https://bazel.build/remote/cache-remote)); hermetic execution is mandatory to avoid the cached-wrong-verdict trap ([bazel#11057](https://github.com/bazelbuild/bazel/issues/11057)). Counterexamples never expire — they are permanent regression obligations.
5. **Statistical verdicts carry provenance, not permanence.** L2 memos store (model id, calibration set, threshold, sample count) and are revalidated on any of those changing; policy can force re-sampling intervals for drift-sensitive checks (`monitor` integration).
6. **Target determination at the graph level** for CI ([target-determinator](https://github.com/bazel-contrib/target-determinator), [buck2-change-detector](https://github.com/facebookincubator/buck2-change-detector)) composes with query-level cutoff locally: coarse diff → affected verification targets → fine-grained memo revalidation inside each.

---

## Implications for Sema

1. **`testable` = properties + adequacy, not "AI writes unit tests".** Primary synthesized artifact: contracts-derived properties and generators (50× mutant-kill density vs unit tests, [OOPSLA 2025](https://dl.acm.org/doi/10.1145/3764068)); green requires a mutation-score threshold, because weak suites demonstrably launder wrong LLM code ([EvalPlus](https://arxiv.org/abs/2305.01210)). Three-state verdict (red/amber/green) — "amber: inadequate evidence" is a first-class compiler output.
2. **Every LLM stage is filter-wrapped.** Adopt Meta's Assured-LLMSE discipline as a compiler invariant: no LLM-produced test/property/mutant/repair enters the build unless it passes deterministic execution filters (builds, passes ×N, kills its mutant / adds coverage). This is what made 73% human acceptance possible ([TestGen-LLM](https://arxiv.org/abs/2402.09171), [ACH](https://arxiv.org/html/2501.12862v1)).
3. **`semantics("...")` compiles to tests, not just runtime checks.** The ACH pipeline (NL concern → targeted mutants → killing tests) is the compilation semantics for semantic predicates over deterministic code; the runtime-judge path is reserved for genuinely generative outputs.
4. **Contracts are cache keys — put them in the type.** The whole incremental-verification economy (Salsa red-green + early cutoff) works iff contracts are part of a function's public signature, firewalling body edits from caller re-verification. This also resolves the affordability requirement of BRIEF §3.4 by construction.
5. **Blame is a language feature.** Findler-Felleisen/Dimoulas-correct blame labels on every boundary (calls, `simulate` outputs, FFI) are what let self-healing repair the *right* party and let the cache invalidate only the blamed party's memos. Mixed deterministic/generative chains without principled blame will mis-heal.
6. **Ship graded assurance levels, SPARK-style.** `assure(bronze|silver|gold)` per module: bronze = L0+L1.1, silver = +concolic+mutation threshold, gold = +SMT proof of selected properties (Dafny-class, reserved for the runtime core given proof brittleness at AWS). Verification as a dial matches real industrial adoption paths ([SPARK levels](https://docs.adacore.com/spark2014-docs/html/ug/en/usage_scenarios.html), [NVIDIA](https://www.adacore.com/press/ada-and-spark-enter-the-automotive-iso-26262-market-with-nvidia)).
7. **On-device verifier models are a distinct model role.** MiniCheck proves a 770M specialized checker can match a frontier judge at ~400× lower cost ([arXiv:2404.10774](https://arxiv.org/abs/2404.10774)); Sema's runtime should maintain a stable of small calibrated verifiers per check-class, with escalation (probe → k-vote → semantic entropy → ensemble) as scheduler policy. Raw single-judge calls are banned as construct semantics (judge bias evidence, [arXiv:2606.19544](https://arxiv.org/html/2606.19544)).
8. **Uncertainty is a field on generative values.** Owning the inference runtime makes hidden-state semantic-entropy probes (~free, AUROC 0.7-0.95, [arXiv:2406.15927](https://arxiv.org/abs/2406.15927)) implementable as a standard attribute of every `simulate` output, feeding `monitor`, policies, and escalation.
9. **Make honesty cheaper than faking: typed holes + degenerate-body lints + reachable-hole rejection in release builds.** Completeness checking = decidable syntactic layer (holes, constant/ignoring bodies, escaping mocks) + mutation adequacy as the semantic layer; plan completeness = per-step postcondition memos. No prior language does this; it is Sema's clearest greenfield.
10. **The system should accrete determinism.** Budget allocation should favor distilling statistical/adversarial findings (L2/L3) into permanent deterministic artifacts (L1 counterexamples, killed mutants, regression properties) — over time a Sema codebase's verification substrate hardens monotonically, which is the language-level answer to "probabilistic under the hood, deterministic at the boundary" (BRIEF §7).

## Sources

- Goldstein et al., *An Empirical Evaluation of Property-Based Testing in Python*, OOPSLA 2025 — https://dl.acm.org/doi/10.1145/3764068 ([PDF](https://cseweb.ucsd.edu/~mcoblenz/assets/pdf/OOPSLA_2025_PBT.pdf))
- Goldstein et al., *Property-Based Testing in Practice*, ICSE 2024 — https://harrisongoldste.in/papers/icse24-pbt-in-practice.pdf
- Claessen & Hughes, *QuickCheck*, ICFP 2000 — https://www.cs.tufts.edu/~nr/cs257/archive/john-hughes/quick.pdf
- MacIver et al., *Hypothesis*, JOSS — https://joss.theoj.org/papers/10.21105/joss.01891.pdf ; Ghostwriter docs — https://hypothesis.readthedocs.io/en/latest/ghostwriter.html
- Fioraldi et al., *AFL++*, WOOT 2020 — https://www.usenix.org/system/files/woot20-paper-fioraldi.pdf ; https://github.com/AFLplusplus/AFLplusplus ; libFuzzer — https://llvm.org/docs/LibFuzzer.html ; FuzzBench — https://github.com/google/fuzzbench
- Xia et al., *Fuzz4All*, ICSE 2024 — https://arxiv.org/abs/2308.04748
- Google OSS-Fuzz-gen — https://github.com/google/oss-fuzz-gen ; OSS-Fuzz blog — https://blog.oss-fuzz.com/posts/introducing-llm-based-harness-synthesis-for-unfuzzed-projects/
- Cadar et al., *KLEE*, OSDI 2008 — https://llvm.org/pubs/2008-12-OSDI-KLEE.html
- CrossHair — https://github.com/pschanely/CrossHair/blob/main/doc/source/how_does_it_work.rst ; https://crosshair.readthedocs.io/en/latest/contracts.html
- Cottontail, LLM-driven concolic execution — https://arxiv.org/pdf/2504.17542
- Just et al., *Are Mutants a Valid Substitute for Real Faults?*, FSE 2014 — https://homes.cs.washington.edu/~rjust/publ/mutants_real_faults_fse_2014.pdf
- Petrović & Ivanković, *State of Mutation Testing at Google*, ICSE-SEIP 2018 — https://research.google.com/pubs/archive/46584.pdf ; *Practical Mutation Testing at Scale*, IEEE TSE 2022 — https://www.computer.org/csdl/journal/ts/2022/10/09524503/1wpqGmxSESI ; *Does mutation testing improve testing practices?*, ICSE 2021 — https://homes.cs.washington.edu/~rjust/publ/mutation_testing_practices_icse_2021.pdf
- Liu et al., *EvalPlus / Is Your Code Generated by ChatGPT Really Correct?*, NeurIPS 2023 — https://arxiv.org/abs/2305.01210 ; https://github.com/evalplus/evalplus
- Alshahwan et al., *Automated Unit Test Improvement using LLMs at Meta (TestGen-LLM)* — https://arxiv.org/abs/2402.09171
- Foster et al., *Mutation-Guided LLM-based Test Generation at Meta (ACH)*, FSE 2025 — https://arxiv.org/html/2501.12862v1 ; Meta blog — https://engineering.fb.com/2025/02/05/security/revolutionizing-software-testing-llm-powered-bug-catchers-meta-ach/ ; follow-up — https://engineering.fb.com/2025/09/30/security/llms-are-the-key-to-mutation-testing-and-better-compliance/
- Bazel remote caching — https://bazel.build/remote/cache-remote ; cached-failure issue — https://github.com/bazelbuild/bazel/issues/11057 ; ACM Queue, *Using Remote Cache Service for Bazel* — https://queue.acm.org/detail.cfm?id=3287302
- bazel-contrib/target-determinator — https://github.com/bazel-contrib/target-determinator ; facebookincubator/buck2-change-detector — https://github.com/facebookincubator/buck2-change-detector
- Salsa book (overview, red-green) — https://salsa-rs.github.io/salsa/overview.html ; https://salsa-rs.github.io/salsa/reference/algorithm.html ; rust-analyzer, *Durable Incrementality* — https://rust-analyzer.github.io/blog/2023/07/24/durable-incrementality.html ; rustc query system — https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation.html
- Eiffel Design by Contract — https://www.eiffel.org/doc/eiffel/ET-_Design_by_Contract_%28tm%29%2C_Assertions_and_Exceptions
- SPARK User's Guide, assurance levels — https://docs.adacore.com/spark2014-docs/html/ug/en/usage_scenarios.html ; AdaCore/Thales adoption guidance — https://www.adacore.com/uploads/books/pdf/ePDF-ImplementationGuidanceSPARK.pdf ; AdaCore/NVIDIA ISO-26262 — https://www.adacore.com/press/ada-and-spark-enter-the-automotive-iso-26262-market-with-nvidia ; https://nvidia.github.io/spark-process/
- Chakarov et al., *Formally Verified Cloud-Scale Authorization*, ICSE 2025 — https://assets.amazon.science/bb/40/22ac44f84f6d8eb625ac9666a00f/formally-verified-cloud-scale-authorization.pdf ; CACM, *Systems Correctness Practices at AWS* — https://cacm.acm.org/practice/systems-correctness-practices-at-amazon-web-services/
- Findler & Felleisen, *Contracts for Higher-Order Functions*, ICFP 2002 — https://www2.ccs.neu.edu/racket/pubs/icfp2002-ff.pdf ; Dimoulas et al., *Correct Blame for Contracts*, POPL 2011 — https://www2.ccs.neu.edu/racket/pubs/popl11-dfff.pdf ; Williams et al., *The Root Cause of Blame*, OOPSLA 2018 — https://jgbm.github.io/pubs/williams-oopsla18-blame.pdf ; Racket contracts — https://docs.racket-lang.org/guide/contracts.html
- Tobin-Hochstadt & Van Horn, *Higher-Order Symbolic Execution via Contracts*, OOPSLA 2012 — https://www2.ccs.neu.edu/racket/pubs/oopsla12-thvh.pdf
- *Reliability without Validity: LLM-as-a-Judge Agreement, Consistency, Bias* — https://arxiv.org/html/2606.19544 ; Zheng et al., *Judging LLM-as-a-Judge with MT-Bench and Chatbot Arena* (verbosity/position bias) — https://arxiv.org/abs/2306.05685 ; meta-judge framework — https://arxiv.org/pdf/2504.17087 ; topic survey — https://www.emergentmind.com/topics/llm-as-a-judge-evaluation
- Tang et al., *MiniCheck*, EMNLP 2024 — https://arxiv.org/abs/2404.10774
- Farquhar et al., *Detecting hallucinations in LLMs using semantic entropy*, Nature 2024 — https://oatml.cs.ox.ac.uk/blog/2024/06/19/detecting_hallucinations_2024.html ; Semantic Entropy Probes — https://arxiv.org/abs/2406.15927 ; budgeted SE — https://arxiv.org/abs/2504.03579
- Wang et al., *Self-Consistency Improves Chain of Thought Reasoning*, ICLR 2023 — https://arxiv.org/abs/2203.11171
- *Generative Verifiers (GenRM)*, ICLR 2025 — https://openreview.net/pdf?id=Ccwp4tFEtE ; GenPRM — https://arxiv.org/abs/2504.00891 ; PRM survey — https://arxiv.org/pdf/2510.08049
- GHC typed holes — https://downloads.haskell.org/ghc/latest/docs/users_guide/exts/typed_holes.html ; Rust `todo!` — https://doc.rust-lang.org/std/macro.todo.html
- *Detecting and Correcting Hallucinations in LLM-Generated Code via Deterministic AST Analysis* — https://arxiv.org/html/2601.19106v1 ; RealBench — https://arxiv.org/pdf/2604.22659
