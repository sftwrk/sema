# Self-Healing Runtime + Distribution Monitoring — research for Sema's `heal` mode and `monitor` keyword

> Research doc for [Sema brief](../BRIEF.md) §3.6 (`monitor`), §3.8 (self-healing), §3.9 (semantic runtime memory).
> Date: 2026-07-07. Tags: **[verified]** = source read (page/paper/code); **[inference]** = author's reasoning on top of sources.

---

## 1. Scope and thesis

The brief asks for two constructs no mainstream language has:

1. **`monitor`** — a function annotation that captures the function's output distribution at compile/test time and detects drift from that distribution at runtime (§3.6).
2. **Self-healing** (`heal` mode) — an opt-in runtime mode where an error triggers governed, visible, auditable auto-repair using the stack trace *plus* semantic context already held by the runtime (§3.8).

The central finding of this survey: every ingredient exists and is separately battle-tested — Erlang supervision (30 years in telecom), MAPE-K loops (20 years of SEAMS literature), deployed program repair (Meta's SapFix/Getafix, MIT's ClearView), runtime-verification monitor synthesis (JavaMOP, NASA Copilot), production drift detection (TFDV at petabyte scale, Evidently/whylogs), and deterministic record-replay (rr). **What does not exist is their composition under language semantics** — and the LLM-era literature contains sharp negative results (§4.4) that dictate *how* the composition must be governed: LLM self-repair without external signal is unreliable, so the deterministic skeleton (monitors, contracts, tests, replay) must be the authority and the model only a patch *proposer*.

---

## 2. The supervision precedent: Erlang/OTP — the only mainstream self-healing runtime

### 2.1 What OTP actually guarantees [verified]

From the official supervisor documentation ([Erlang/OTP Supervision Principles](https://www.erlang.org/doc/system/sup_princ.html)):

- **Restart strategies**: `one_for_one` (restart only the crashed child), `one_for_all` (terminate and restart all siblings), `rest_for_one` (restart the crashed child and everything started after it), `simple_one_for_one` (dynamic homogeneous children).
- **Child restart types**: `permanent` (always restart), `transient` (restart only on abnormal exit), `temporary` (never restart).
- **Restart intensity**: if more than `intensity` restarts occur within `period` seconds (defaults 1 restart / 5 s), the supervisor terminates all children *and itself*, escalating the failure to its parent supervisor. This bounds repair loops and turns "cannot heal locally" into a structured escalation, not an infinite retry.

The philosophy behind this — "let it crash" — is Joe Armstrong's thesis argument that transient faults are best handled by killing the failing process and restarting from a known-good state rather than by defensive in-line error handling ([Armstrong, *Making reliable distributed systems in the presence of software errors*, 2003](https://erlang.org/download/armstrong_thesis_2003.pdf)). The pattern generalizes to "crash-only software" (components that only have a crash path, so recovery is the *normal* startup path) — [Candea & Fox, HotOS 2003](https://www.usenix.org/legacy/events/hotos03/tech/full_papers/candea/candea.pdf) — and microreboots of fine-grained components. Practical guidance on tree design is in [Adopting Erlang: Supervision Trees](https://adoptingerlang.org/docs/development/supervision_trees/) [verified via search summaries].

### 2.2 What transfers when the repair action is *code synthesis*, not restart [inference]

OTP's healing action is trivially safe: restart re-executes *the same verified code* from a clean state. Sema's healing action synthesizes *new code*. Four OTP mechanisms transfer directly; one does not:

| OTP mechanism | Transfers to synthesis-based healing? |
|---|---|
| **Hierarchical scoping** (supervision tree = blast-radius map) | Yes. Healing scope should follow the call/ownership hierarchy: heal the function; if that fails N times, escalate to the enclosing module/circuit; ultimately to a human. The supervision tree becomes a **healing tree**. |
| **Restart intensity (rate limiting + escalation)** | Yes, and it is the single most important transfer: a **repair budget** (max K synthesis attempts per T window per site) with mandatory escalation on exhaustion. This is precisely what naive LLM "retry until green" loops lack (§4.5). |
| **Restart-type taxonomy** (permanent/transient/temporary) | Yes → per-site healing policy: `heal(always)`, `heal(transient-errors-only)`, `heal(never)` — the brief's opt-in keyword maps onto OTP's child-spec vocabulary. |
| **Clean-state restart as the *first* action** | Yes. Restart/retry-with-clean-state is cheaper and better-understood than synthesis; Sema's loop should attempt OTP-style recovery (retry, reset, fallback value from contract) *before* invoking a model. Synthesis is the escalation of last resort below "page a human". |
| **Semantic transparency of the repair** | **No.** A restart provably preserves program semantics; a synthesized patch does not. This is the gap the verification gauntlet (§7) must fill: contracts + regenerated tests + replay-of-failing-trace stand in for the guarantee that OTP gets for free. |

**Key design consequence**: Erlang shows self-healing is only trusted because its *failure semantics are boring and total* — every outcome (restarted, escalated, gave up) is a defined state. Sema's heal mode needs the same totality (§7.4).

---

## 3. Autonomic computing: MAPE-K and the self-adaptive-systems literature

- **MAPE-K** — Monitor, Analyze, Plan, Execute over a shared Knowledge base — is IBM's reference architecture for autonomic ("self-configuring, self-healing, self-optimizing, self-protecting") systems, introduced with the autonomic computing vision ([Kephart & Chess, *The Vision of Autonomic Computing*, IEEE Computer 2003](https://ieeexplore.ieee.org/document/1160055)) [verified via search summaries].
- **Rainbow** ([Garlan et al., IEEE Computer 2004](https://ieeexplore.ieee.org/document/1350726)) established *architecture-based* self-adaptation: probes feed an architecture model; constraint violations on the model trigger strategy selection; effectors act on the running system. The insight that adaptation logic should operate on an explicit, queryable **model of the system**, not raw telemetry, maps one-to-one onto Sema's semantic runtime memory (brief §3.9): AST + call graph + embeddings + provenance *is* Rainbow's architecture model, kept current by the runtime instead of by external probes. [inference on verified sources]
- The field's venue is SEAMS ([SEAMS 2024 proceedings](https://dl.acm.org/doi/proceedings/10.1145/3643915)); a 2022 line of work evaluates self-healing systems by injecting chaos-engineering faults and measuring recovery ([arXiv:2208.13227](https://arxiv.org/abs/2208.13227)) — directly reusable as the *testing methodology for Sema's own runtime* (brief §8.3: "how the runtime itself is tested"). [verified abstracts]
- **TinyAC** ([arXiv:2509.19350](https://arxiv.org/abs/2509.19350)) brings autonomic-computing loops to resource-constrained devices — evidence that MAPE-K structure survives on embedded targets, Sema's forcing function. [verified abstract]

**Mapping MAPE-K to language constructs** [inference]: Monitor = `monitor` + contracts + RV monitors (§5); Analyze = drift tests + verdict logic (§6); Plan = repair-strategy selection (restart → fallback → synthesis); Execute = staged patch application (§7.3); Knowledge = the semantic runtime memory. The literature's recurring failure mode — the K is an afterthought bolted onto logging — is exactly what brief §3.9 forbids. The novelty Sema adds is that MAPE-K becomes *compiler-checkable*: the compiler can prove every `heal`-annotated region has a monitor, a policy, a budget, and an escalation target, i.e., the loop is total by construction.

---

## 4. Automated program repair: what is actually proven to work

### 4.1 GenProg era: search-based repair [verified abstracts]

[GenProg](https://squareslab.github.io/genprog-code/) ([Le Goues et al., IEEE TSE 2012](https://ieeexplore.ieee.org/document/6035728)) repaired real C bugs via genetic search over statement-level edits, using the **test suite as the fitness oracle**. Its enduring lessons: (a) plausible ≠ correct — patches that pass tests frequently overfit the suite (the "patch overfitting" problem that dominated the following decade of APR research); (b) fault localization quality bounds repair quality. Both lessons carry unchanged into the LLM era.

### 4.2 Deployed evidence: ClearView, Getafix, SapFix [verified abstracts + engineering blogs]

- **ClearView** ([Perkins et al., SOSP 2009](https://people.csail.mit.edu/rinard/paper/sosp09.pdf)) is the closest existing thing to Sema's heal mode and is 17 years old: it (1) learns **invariants from normal executions** (via [Daikon](https://plse.cs.washington.edu/daikon/)), (2) detects failures at runtime, (3) correlates failures with invariant violations, (4) generates candidate binary patches that re-establish the invariant, and (5) **evaluates patches on subsequent executions, ranking and discarding harmful ones**. In a DARPA Red-Team exercise it auto-patched 7/10 exploits, and its patch-evaluation stage successfully rejected the deliberately induced bad patches. ClearView proves the architecture: *learned-normal-behavior monitors as trigger + candidate repair + staged empirical evaluation with rollback*. Daikon's test-time invariant capture is also the direct precursor of the `monitor` keyword's compile-time distribution capture (§6.4).
- **Getafix** ([Meta, OOPSLA 2019, arXiv:1902.06111](https://arxiv.org/abs/1902.06111); [engineering blog](https://engineering.fb.com/2018/11/06/developer-tools/getafix-how-facebook-tools-learn-to-fix-bugs-automatically/)) learns fix patterns from historical human fixes and offers patches for Infer-detected bugs; deployed at Meta scale with human approval as the gate.
- **SapFix** ([Meta, ICSE-SEIP 2019](https://dl.acm.org/doi/10.1109/ICSE-SEIP.2019.00039); [blog](https://engineering.fb.com/2018/09/13/developer-tools/finding-and-fixing-software-bugs-automatically-with-sapfix-and-sapienz/)) is "the first deployment of automated end-to-end fault fixing, from test case design through to deployed repairs in production code", used on six systems of tens of millions of LOC. Pipeline: Sapienz (automated testing) finds the crash → SapFix generates patches (templated + mutation) → automatic re-test → **human reviewer approves** → land.
- **Repairnator** ([Monperrus et al., ACM Ubiquity 2019](https://ubiquity.acm.org/article.cfm?id=3349589); [repo](https://github.com/eclipse-repairnator/repairnator)) auto-repaired CI build failures and got patches merged by unsuspecting humans (under the pseudonym "Luc Esape") — evidence machine patches can pass human review, and an ethics cautionary tale: Sema patches must be **labeled as machine-generated by construction** ([provenance discussion](https://medium.com/@martin.monperrus/human-competitive-patches-in-automatic-program-repair-with-repairnator-359042e00f6a)).

**The deployment pattern is unanimous** [inference]: every production APR system keeps a *deterministic detector* as trigger (Sapienz crash, Infer report, CI failure, invariant violation), a *bounded generator*, an *automatic verification stage*, and a *gate* (human review or empirical staging) before the patch affects users. None lets the generator self-assess.

### 4.3 LLM-era repair [verified abstracts]

- **ChatRepair** ([Xia & Zhang, arXiv:2304.00385](https://arxiv.org/abs/2304.00385)) established conversational repair: feed test failure output back into the model iteratively; fixed 162/337 Defects4J bugs for ~$0.42 each. **RepairAgent** ([arXiv:2403.17134](https://arxiv.org/abs/2403.17134), ICSE 2025) gives the LLM tools for autonomous localize/fix/validate cycles. The [TOSEM 2026 systematic review of LLM4APR](https://github.com/iSEngLab/AwesomeLLM4APR) catalogs 100+ papers.
- **SWE-bench** ([arXiv:2310.06770](https://arxiv.org/abs/2310.06770)) and [SWE-bench Verified](https://openai.com/index/introducing-swe-bench-verified/) made whole-repo issue-fixing measurable; frontier agents resolved roughly 65–80%+ of Verified by 2025-2026 (e.g. [tracker](https://benchlm.ai/benchmarks/sweVerified)), though 2026 analyses question what the benchmark measures for APR specifically ([What's in a Benchmark?, arXiv:2602.04449](https://arxiv.org/abs/2602.04449)).
- **Agentless** ([arXiv:2407.01489](https://arxiv.org/abs/2407.01489)) showed a fixed two-phase pipeline — hierarchical localization (file → class/function → edit location), then diff-format patch sampling + filtering — beat contemporary autonomous agents at lower cost. **Design signal for Sema**: the healing loop should be a *fixed, deterministic pipeline* that calls models at defined points, not an open-ended agent — which also matches the brief's on-device latency budget and "toolchain-deterministic" posture (§3.7).

### 4.4 The critical results: when self-repair helps vs. hurts [verified abstracts]

These three papers are the load-bearing negative evidence and must shape `heal` semantics:

1. **"Is Self-Repair a Silver Bullet for Code Generation?"** ([Olausson et al., ICLR 2024, arXiv:2306.09896](https://arxiv.org/abs/2306.09896)): across GPT-3.5/GPT-4/CodeLlama on HumanEval/APPS, when the *cost of the repair attempts* is counted, self-repair gains are "often modest, vary a lot between subsets, and sometimes not present at all" — sampling more independent solutions is frequently better. The bottleneck is the model's **ability to generate accurate feedback on its own code**: replacing self-feedback with stronger-model or human feedback yields substantially larger gains.
2. **"Large Language Models Cannot Self-Correct Reasoning Yet"** ([Huang et al., ICLR 2024, arXiv:2310.01798](https://arxiv.org/abs/2310.01798)): *intrinsic* self-correction (no external feedback) fails to improve and sometimes **degrades** performance.
3. **Self-Correction Bench** ([arXiv:2507.02778](https://arxiv.org/abs/2507.02778)) characterizes a systematic "self-correction blind spot" — models correct errors in others' output far better than identical errors in their own.

Conversely, self-repair demonstrably works when feedback is **external and grounded**: failing tests (ChatRepair, SapFix), compiler/verifier errors, invariant violations (ClearView), execution traces. [inference] The rule for Sema: **the model never judges its own patch**. Every bit of "feedback" in the heal loop must originate from deterministic instruments — contracts, regenerated tests, RV monitors, replayed traces, drift statistics. A patch's fitness is decided by the gauntlet; the model only proposes.

### 4.5 Runtime exception-healing in the wild — code-level review [verified: code read]

Shallow-cloned and read [matebenyovszky/healing-agent](https://github.com/matebenyovszky/healing-agent) (`healing_agent/healing_agent.py`, `exception_handler.py`): a Python decorator wraps the function; on exception it captures rich context — function source extracted via AST from the file, signature, argument values/types, traceback, local variables — asks an LLM for a hint and a fixed function body, backs up the file, **rewrites the source file on disk**, and re-runs. [biobootloader/wolverine](https://github.com/biobootloader/wolverine) (5k+ stars) does the same at script granularity.

This is exactly the brief's "no human copy-pastes stack traces" UX, and its gaps define Sema's value-add [inference]:
- context capture is *stringly* (`str(v)` on arguments) and file-scraping — Sema's runtime already holds the typed AST, call graph, and embeddings (§3.9);
- **no verification** beyond "did it stop throwing" — no tests, contracts, or semantic checks; a patch that swallows the exception counts as healed;
- **unbounded** retry, no budget, no escalation;
- the patch **mutates the source file in place** with no policy gate, no staged rollout, no audit trail beyond a backup file;
- healing is invisible to callers — precisely the "silent" behavior brief §3.8 forbids.

---

## 5. Runtime verification: the deterministic skeleton that decides WHEN healing may trigger

### 5.1 Verdict semantics [verified abstracts]

Classic LTL is defined on infinite traces; RV must judge *finite prefixes*. The canonical answer is **LTL₃** ([Bauer, Leucker, Schallhart, *Runtime Verification for LTL and TLTL*, ACM TOSEM 2011](https://dl.acm.org/doi/10.1145/2000799.2000800)): a three-valued verdict — `⊤` (every extension satisfies), `⊥` (every extension violates), `?` (inconclusive) — with a construction that compiles the formula into a **minimal deterministic monitor automaton** delivering verdicts as early as possible. Refinements: RV-LTL's four-valued semantics ("presumably true/false") ([Bauer et al., J. Logic & Computation 2010](https://academic.oup.com/logcom/article-abstract/20/3/651/1016387)) and robust rLTL monitoring ([Mascle et al., 2022](https://www.ncbi.nlm.nih.gov/pmc/articles/PMC9794548/)). Monitorability (which properties *can* yield a definite verdict on finite traces) is strictly larger than safety∪co-safety but not universal — some properties are compile-time-rejectable as unmonitorable.

### 5.2 Monitor synthesis frameworks [verified abstracts]

- **JavaMOP / MOP** ([overview](https://www.researchgate.net/publication/226953747_An_overview_of_the_MOP_runtime_verification_framework); [RV-Monitor](https://runtimeverification.com/monitor)): specifications in pluggable formalisms (ERE, FSM, LTL, CFG…) are compiled into efficient inline monitors; crucially, MOP specs attach **user-defined handlers to verdicts** — `@violation { ...recovery code... }`. MOP scaled to monitoring 182 hand-written + 17 mined specs over 200 open-source projects. MOP's `violation → handler` is the exact syntactic precedent for Sema's `monitor → heal` coupling.
- **NASA Copilot** ([GitHub](https://github.com/Copilot-Language/copilot); [NASA tutorial, 2024](https://link.springer.com/chapter/10.1007/978-3-031-71177-0_27)): stream-based monitor DSL compiling to **constant-time, constant-memory hard-real-time C99**, used on NASA UAV experiments. Proof that monitor overhead can be made compatible with Sema's embedded/robotics forcing function.
- Bounded-time **MTL** monitors that can be **reprogrammed at runtime without recompilation** ([arXiv:2603.19851](https://arxiv.org/pdf/2603.19851), 2026) matter for Sema because healing may need to *install new monitors* around a fresh patch without restarting the process. [verified abstract]

### 5.3 Role in the healing loop [inference]

RV gives the loop its **deterministic trigger discipline**: healing may only be initiated by a definite verdict from a deterministic instrument — thrown error + contract violation, LTL₃ `⊥`, drift alarm past a calibrated threshold — never by an LLM's opinion that "something looks wrong". The three-valued lesson also applies to Sema's *statistical* monitors: a drift monitor's honest output is `{conforming, drifted, undecided}` with `undecided` explicitly representable (not coerced to OK), mirroring LTL₃'s `?`.

---

## 6. Drift detection: the statistics behind `monitor`

### 6.1 Two-sample tests and their production behavior [verified docs/blogs]

Standard per-feature detectors ([Evidently's data-drift guide](https://www.evidentlyai.com/ml-in-production/data-drift)): **Kolmogorov–Smirnov** for numeric, **chi-square** for categorical, **PSI** (Population Stability Index, credit-scoring lineage; >0.1 moderate / >0.2 significant rule of thumb), Jensen–Shannon divergence, Wasserstein distance. A key operational finding from Evidently: on large samples, p-value tests (KS) become *hyper-sensitive* — statistically significant but practically meaningless drift — so production practice shifts to effect-size metrics (PSI, Wasserstein, JS) with tuned thresholds. For multivariate/embedding spaces: **MMD** — kernel two-sample test ([Gretton et al., JMLR 2012](https://jmlr.org/papers/v13/gretton12a.html)) — plus Evidently's comparison of five embedding-drift detectors (euclidean/cosine centroid distance, MMD, **domain classifier**, share-of-drifted-components) which recommends the domain classifier (train a classifier to distinguish reference from current; ROC-AUC ≈ drift score) as the most interpretable default ([Evidently blog](https://www.evidentlyai.com/blog/embedding-drift-detection)).

**"Failing Loudly"** ([Rabanser et al., NeurIPS 2019, arXiv:1810.11953](https://arxiv.org/abs/1810.11953)) is the empirical anchor: the best practical shift detector was **dimensionality reduction (e.g., the model's own softmax/embedding) + univariate two-sample tests**, and aggregate tests can be combined with "domain-discriminating" examples to characterize *what* shifted. [verified abstract]

### 6.2 Calibrated, anytime-valid alarms [verified abstracts]

Fixed-threshold tests applied repeatedly over a stream produce uncontrolled false-alarm rates. The principled fix is **conformal test martingales / exchangeability martingales** (Vovk): grow a wealth process that is a martingale under the i.i.d./exchangeability null; alarm when it exceeds a Ville threshold `1/α`, giving **anytime-valid false-alarm control** regardless of how long you monitor ([Inductive Conformal Martingales for Change-Point Detection, arXiv:1706.03415](https://arxiv.org/abs/1706.03415); [Retrain or not retrain, arXiv:2102.10439](https://arxiv.org/abs/2102.10439)). Recent extensions monitor *risk violations* directly under unknown shift ([arXiv:2506.16416](https://arxiv.org/abs/2506.16416)) and adapt safety classifiers online with conformal guarantees ([arXiv:2606.11949](https://arxiv.org/html/2606.11949v1)); online MMD-style concept-drift detection continues to advance ([MCD-DD, KDD 2024](https://dl.acm.org/doi/10.1145/3637528.3672016)). **This is the correct default semantics for `monitor` alarms** [inference]: a language-level guarantee ("false alarm rate ≤ α under no-drift") is only honest with anytime-valid machinery; naive repeated KS tests cannot deliver it.

### 6.3 Tooling patterns [verified docs/repos]

- [Evidently](https://github.com/evidentlyai/evidently) — reference-vs-current report/test-suite model; drift as *tests with thresholds*, including text/embedding drift.
- [whylogs](https://github.com/whylabs/whylogs) — **mergeable statistical profiles** (sketches: KLL quantiles, HLL cardinality, frequent items) logged per batch; profiles are tiny, mergeable across processes/time windows, and *comparable against a stored reference profile*. This is the right storage substrate for compile-time-captured distributions on-device. 
- [alibi-detect](https://github.com/SeldonIO/alibi-detect) — MMD/LSDD/classifier drift detectors incl. learned kernels for deep representations.
- [NannyML](https://github.com/NannyML/nannyml) — **label-free performance estimation** (CBPE/DLE): estimates the deployed model's performance degradation from prediction confidence when ground truth is unavailable — the realistic condition for a deployed `simulate` function.

### 6.4 Prior art for *compile-time distribution capture* — the `monitor` keyword's lineage [verified]

The brief's idea — record the output distribution at build/test time, compare at runtime — has two direct precursors:

1. **TFX Data Validation** ([Breck/Polyzotis et al., MLSys 2019](https://proceedings.mlsys.org/paper_files/paper/2019/hash/928f1160e52192e3e0017fb63ab65391-Abstract.html); [docs](https://www.tensorflow.org/tfx/data_validation/get_started)): a **schema + statistics captured from training data** is versioned as an artifact; serving-time statistics are validated against it (training/serving **skew** and **drift** detection with per-feature comparators and thresholds), emitting typed `Anomalies`. Deployed at Google over 700+ ML pipelines, petabytes/day. TFDV is the `monitor` keyword implemented as a pipeline component instead of a language construct; [Great Expectations](https://github.com/great-expectations/great_expectations) and Amazon Deequ are the same pattern as data contracts.
2. **Daikon** ([Ernst et al.](https://plse.cs.washington.edu/daikon/)): dynamic detection of *likely invariants* from test executions — the degenerate (boolean) form of distribution capture — and, via ClearView (§4.2), already proven as both **failure detector and repair-validity oracle** at runtime.

[inference] `monitor` = Daikon/TFDV unified and moved into the compiler: `testable`'s synthesized test corpus (brief §3.4) doubles as the sampling harness that produces the reference profile, which is compiled into the binary as a versioned artifact.

---

## 7. Substrate: record-replay, provenance, and the governed healing loop design

### 7.1 Record-replay and provenance [verified docs/abstracts]

- **rr** ([rr-project.org](https://rr-project.org/); [Engineering Record and Replay for Deployability, arXiv:1705.05937](https://arxiv.org/abs/1705.05937)) records nondeterministic inputs (syscalls, signals, scheduling) with low overhead on stock hardware and replays executions deterministically. For Sema the lesson is architectural: **nondeterminism must be intercepted at a narrow boundary**. Sema has exactly such a boundary by construction — model calls, `simulate` outputs, semantic-predicate evaluations, I/O — so recording (call site, model+quantization version, seed, inputs, outputs) makes any failing execution *replayable by the healer and re-runnable against a candidate patch* far more cheaply than whole-process rr. Deterministic-simulation testing vendors (e.g. [Antithesis](https://antithesis.com/)) commercialize the same principle.
- **OpenTelemetry** ([docs](https://opentelemetry.io/docs/)) standardizes traces/metrics/logs with cross-service context propagation — Sema's healing events should be emitted as OTel spans so healing is observable in standard infrastructure rather than a proprietary log.
- **Event sourcing** ([Fowler](https://martinfowler.com/eaaDev/EventSourcing.html)) — state as an append-only log of events, enabling reconstruction and retroactive audit; AION's event log (brief §1) applies this at OS level. An append-only **healing ledger** (trigger, context snapshot, candidate patches, gauntlet results, decision, rollout, rollback) makes healing auditable and reversible.
- **Staged rollout**: canarying — expose the change to a small, controlled fraction of traffic with predefined success metrics and automatic rollback ([Google SRE Workbook, Canarying Releases](https://sre.google/workbook/canarying-releases/)) — is the deployment-side analog of ClearView's patch-evaluation stage and SapFix's human gate.

### 7.2 The governed self-healing loop (proposed design) [inference, grounded in §§2–6]

A MAPE-K instance whose every stage is a *deterministic* mechanism, with models confined to the Plan/synthesis stage:

```
        ┌────────────────────────────── Knowledge: semantic runtime memory ─────────────────────────────┐
        │   AST + call graph + contracts + descriptors + embeddings + monitor profiles + healing ledger │
        └────────────────────────────────────────────────────────────────────────────────────────────────┘
 (1) TRIGGER            (2) TRIAGE             (3) CONTEXT           (4) SYNTHESIS        (5) GAUNTLET          (6) ROLLOUT
 deterministic only:    cheap ladder first:    assembly from K:      model proposes       deterministic         staged + audited:
 • uncaught error +       a. retry/restart       failing frame,      N candidate          judges only:          shadow → canary →
   contract violation       (OTP transfer)       callers/callees,    patches under        • replay failing        full, each gated
 • LTL₃/MTL ⊥ verdict     b. contract fallback   semantics strings,  `policy` capability    trace (must pass)     by monitors;
 • monitor drift alarm      value                relevant contracts, confinement;         • contracts hold        one-step
   (martingale > 1/α)     c. only then:          recorded failing    diff-format,         • testable regen        rollback via
 • policy denial            synthesis            trace, ledger       bounded tokens         + targeted new tests  ledger
                                                 history of site                          • monitor profile
                                                                                            recheck (no new drift)
                                                                                          • policy static check
      └────────────── repair budget: ≤ K attempts / T window / site; on exhaustion → ESCALATE (OTP intensity) ──────────────┘
```

Stage notes:

- **(1) Trigger** — §5.3: only definite verdicts from deterministic instruments; never model opinion. Drift alarms use anytime-valid thresholds (§6.2).
- **(2) Triage** — the OTP transfer (§2.2): clean-state retry and contract-declared fallbacks are attempted before any synthesis; many transient faults need no new code (Armstrong's core observation).
- **(3) Context assembly** — the Agentless lesson (§4.3): hierarchical, deterministic localization over the semantic memory (file → function → edit span), not agentic exploration. The healing-agent code review (§4.5) shows what to capture (source, signature, arguments, trace) — but from the runtime's typed graph, not by re-parsing files.
- **(4) Synthesis** — runs *under the site's `policy`* (brief §3.5): a heal action can never exceed the capabilities of the code it repairs; patch proposals for a "no network" region cannot introduce network calls (statically checkable). On-device small models first; escalation to larger models is itself a policy decision.
- **(5) Gauntlet** — the §4.4 rule operationalized: fitness = replay-of-failing-trace passes ∧ all contracts hold ∧ regenerated `testable` suite passes ∧ no *new* monitor drift ∧ policy/type/completeness checks pass. Candidate ranking may use models; *acceptance may not*. Patch overfitting (§4.1) is mitigated exactly as ClearView/SRE do: acceptance in the gauntlet only grants **canary status**, not trust.
- **(6) Rollout** — patches apply as versioned overlays (new function version in the code graph), never in-place file mutation (§4.5 anti-pattern): shadow (run patched code on mirrored inputs, compare), canary (fraction of calls), full — each stage watched by the very monitors from §6, with automatic one-step rollback. Every stage writes to the append-only ledger with machine-generated-provenance labels (Repairnator's ethics lesson).

### 7.3 Explicit failure/abort semantics [inference]

Erlang's totality requirement (§2.2): every heal attempt terminates in exactly one defined outcome, each a first-class, observable event:

- `HEALED(version, evidence)` — patch at full rollout; original error additionally re-reported as required by brief §3.8 ("never silent").
- `MITIGATED(fallback)` — triage succeeded without synthesis (retry/fallback); no code change.
- `REJECTED(stage, reason)` — all candidates failed the gauntlet; error propagates as if heal mode were off, plus ledger entry.
- `ROLLED_BACK(version, monitor_evidence)` — canary/full-stage regression; automatic revert; site's repair budget debited double.
- `ESCALATED(scope)` — budget exhausted or unmonitorable site; failure surfaces to the enclosing healing scope / human, OTP-style.
- `ABORTED(policy)` — policy or resource governor (brief §4) denied synthesis/rollout; identical observable behavior to `REJECTED`.

Callers can `catch` a typed `HealEvent` stream; nothing about healing is ambient or invisible.

### 7.4 `monitor` construct semantics (proposed) [inference, grounded in §6]

```sema
monitor(profile = auto,            // captured stats: per-field type-appropriate sketches
        on = output,               // output | input | latency | field-path
        test = psi(0.2) | mmd | domain_classifier,   // effect-size default, not p-value
        alarm = martingale(alpha = 0.01),             // anytime-valid; §6.2
        window = 1000 calls,
        action = warn | throw DriftViolation | heal | degrade(fallback))
fn japanese_name_gen(seed: Ctx) -> Name { ... }
```

1. **Capture (compile/test time)**: the compiler drives the `testable` harness to sample the function; outputs flatten via the canonical embedding path (brief §3.1); the reference is stored as a mergeable sketch profile (whylogs-style, §6.3) + embedding reference set, versioned with the binary like a TFDV schema (§6.4). Compile-time *diff of profiles across builds* = distribution-aware regression testing (brief §6 "distribution-aware test reports").
2. **Check (runtime)**: streaming profile per window; effect-size test vs. reference feeding a conformal martingale; verdict ∈ `{conforming, drifted, undecided}` (§5.3), with `undecided` mandatory below minimum sample size.
3. **Act**: verdict is an event in the RV skeleton; `action=heal` makes drift a §7.2 trigger — but note the honest limitation: drift usually signals *world change*, not code defect, so the default drift action should be `warn`/`degrade`, with `heal` reserved for functions whose descriptors (the `simulate` prompt/contract) are themselves the patchable surface.
4. **Guarantee map entry** (brief §7): what is *deterministic* is the alarm calibration (false-alarm ≤ α under exchangeability) and the capture/compare machinery; what remains *statistical* is detection power and the meaning of the embedding geometry. `monitor` converts unbounded statistical behavior into a bounded, typed event — it does not make the distribution itself verified.

---

## 8. Implications for Sema

1. **Heal is a supervision tree, not a decorator.** Adopt OTP wholesale as the control skeleton: healing scopes follow the call/ownership hierarchy; per-site heal policies mirror permanent/transient/temporary; a restart-intensity-style **repair budget with mandatory escalation** is non-negotiable language semantics, not a library default ([Erlang sup_princ](https://www.erlang.org/doc/system/sup_princ.html)).
2. **Cheap recovery before synthesis.** The triage ladder (retry/clean-state → contract fallback → synthesis) should be fixed language semantics. Most transient faults need Armstrong, not GPT.
3. **The model proposes; the gauntlet disposes.** Encode §4.4 as a hard rule: no model-generated artifact becomes executable without passing deterministic verification (replayed failing trace + contracts + regenerated tests + monitors + policy). LLM self-assessment is banned from the acceptance path ([Olausson 2024](https://arxiv.org/abs/2306.09896), [Huang 2024](https://arxiv.org/abs/2310.01798)).
4. **Healing pipeline, not healing agent.** A fixed Agentless-style localize→propose→filter pipeline over the semantic memory is cheaper, more reproducible, and empirically competitive ([arXiv:2407.01489](https://arxiv.org/abs/2407.01489)) — and it is the only shape that fits on-device latency/compute budgets.
5. **ClearView is the proof of concept to beat** ([SOSP 2009](https://people.csail.mit.edu/rinard/paper/sosp09.pdf)): learned-normal monitors + candidate patches + staged empirical evaluation with automatic discard worked on stripped binaries in 2009. Sema holds typed AST, contracts, and semantics strings — it should clear this bar decisively.
6. **`monitor` = Daikon∪TFDV as a keyword.** Reference profiles are versioned compile artifacts produced by the `testable` harness; runtime comparison uses effect-size tests wrapped in conformal martingales so the language can state an honest guarantee: *false-alarm rate ≤ α; alarms are typed events; `undecided` is a first-class verdict*. Default thresholds (PSI 0.2 etc.) ship as overridable profile presets, not magic numbers.
7. **Three-valued honesty everywhere.** LTL₃'s `{⊤, ⊥, ?}` shape should be the verdict type for *all* Sema monitors, logical and statistical; coercing `?`/`undecided` to "OK" is the lie that makes today's monitoring untrustworthy ([Bauer et al. 2011](https://dl.acm.org/doi/10.1145/2000799.2000800)).
8. **Monitors must cost O(1).** NASA Copilot proves constant-time/constant-memory monitors compatible with hard real-time ([Copilot](https://github.com/Copilot-Language/copilot)); sketch-based profiles (whylogs-style) give the same property for distribution monitors. This is what makes `monitor` viable on the robotics targets that motivate the language.
9. **Record the narrow boundary.** Mandate recording of all nondeterministic boundary events (model calls, `simulate` I/O, semantic-predicate evaluations) with model/version/seed — rr's lesson at language granularity — so every failure is replayable and every candidate patch testable against the *actual* failing execution.
10. **Patches are versioned overlays with a ledger.** Never in-place source mutation (the wolverine/healing-agent anti-pattern, §4.5): patch = new function version in the code graph, rolled out shadow→canary→full under monitor watch with one-step rollback, every step in an append-only, OTel-exported healing ledger with machine-generated provenance labels. "Software that grows" must mean *versioned, audited growth*.
11. **Healing runs under policy.** A heal action inherits the capability envelope of the site it repairs (brief §3.5); synthesis, patch content, and rollout are all policy-gated, making prompt-injection-driven "healing" into an escalation-proof dead end.
12. **Test the healer with chaos.** Sema's runtime test suite should inject faults and drifts and assert the loop's outcome distribution (heal/reject/escalate rates, time-to-recover), following chaos-engineering-based evaluation of self-healing systems ([arXiv:2208.13227](https://arxiv.org/abs/2208.13227)).
13. **Beyond-the-brief proposal (per brief §8.4):** add label-free *performance-drift* estimation (NannyML-style CBPE) as a `monitor` mode for `simulate` functions — drift in outcome quality, not just output distribution — since ground truth is rarely available at the deployed edge ([NannyML](https://github.com/NannyML/nannyml)).

## Sources

- Erlang/OTP Supervision Principles — https://www.erlang.org/doc/system/sup_princ.html
- Armstrong, *Making reliable distributed systems in the presence of software errors* (2003) — https://erlang.org/download/armstrong_thesis_2003.pdf
- Adopting Erlang: Supervision Trees — https://adoptingerlang.org/docs/development/supervision_trees/
- Candea & Fox, *Crash-Only Software* (HotOS 2003) — https://www.usenix.org/legacy/events/hotos03/tech/full_papers/candea/candea.pdf
- Perkins et al., *Automatically Patching Errors in Deployed Software* (ClearView, SOSP 2009) — https://people.csail.mit.edu/rinard/paper/sosp09.pdf
- Daikon invariant detector — https://plse.cs.washington.edu/daikon/
- Kephart & Chess, *The Vision of Autonomic Computing* (IEEE Computer 2003) — https://ieeexplore.ieee.org/document/1160055
- Garlan et al., *Rainbow: Architecture-Based Self-Adaptation* (IEEE Computer 2004) — https://ieeexplore.ieee.org/document/1350726
- SEAMS 2024 proceedings — https://dl.acm.org/doi/proceedings/10.1145/3643915
- *On Evaluating Self-Adaptive and Self-Healing Systems using Chaos Engineering* — https://arxiv.org/abs/2208.13227
- *TinyAC: Autonomic Computing for Resource-Constrained Systems* — https://arxiv.org/abs/2509.19350
- Le Goues et al., *GenProg* (IEEE TSE 2012) — https://ieeexplore.ieee.org/document/6035728 ; project — https://squareslab.github.io/genprog-code/
- Getafix (OOPSLA 2019) — https://arxiv.org/abs/1902.06111 ; Meta blog — https://engineering.fb.com/2018/11/06/developer-tools/getafix-how-facebook-tools-learn-to-fix-bugs-automatically/
- SapFix (ICSE-SEIP 2019) — https://dl.acm.org/doi/10.1109/ICSE-SEIP.2019.00039 ; Meta blog — https://engineering.fb.com/2018/09/13/developer-tools/finding-and-fixing-software-bugs-automatically-with-sapfix-and-sapienz/
- Repairnator (ACM Ubiquity 2019) — https://ubiquity.acm.org/article.cfm?id=3349589 ; repo — https://github.com/eclipse-repairnator/repairnator ; Monperrus, human-competitive patches — https://medium.com/@martin.monperrus/human-competitive-patches-in-automatic-program-repair-with-repairnator-359042e00f6a
- Xia & Zhang, *ChatRepair* — https://arxiv.org/abs/2304.00385
- Bouzenia et al., *RepairAgent* (ICSE 2025) — https://arxiv.org/abs/2403.17134
- Xia et al., *Agentless* — https://arxiv.org/abs/2407.01489
- Jimenez et al., *SWE-bench* — https://arxiv.org/abs/2310.06770 ; SWE-bench Verified — https://openai.com/index/introducing-swe-bench-verified/ ; score tracker — https://benchlm.ai/benchmarks/sweVerified
- *What's in a Benchmark? The Case of SWE-Bench in APR* — https://arxiv.org/abs/2602.04449
- Olausson et al., *Is Self-Repair a Silver Bullet for Code Generation?* (ICLR 2024) — https://arxiv.org/abs/2306.09896
- Huang et al., *Large Language Models Cannot Self-Correct Reasoning Yet* (ICLR 2024) — https://arxiv.org/abs/2310.01798
- *Self-Correction Bench* — https://arxiv.org/abs/2507.02778
- AwesomeLLM4APR (TOSEM 2026 systematic review) — https://github.com/iSEngLab/AwesomeLLM4APR
- healing-agent (code read) — https://github.com/matebenyovszky/healing-agent ; wolverine — https://github.com/biobootloader/wolverine
- Bauer, Leucker, Schallhart, *Runtime Verification for LTL and TLTL* (TOSEM 2011) — https://dl.acm.org/doi/10.1145/2000799.2000800
- Bauer et al., *Comparing LTL Semantics for Runtime Verification* — https://academic.oup.com/logcom/article-abstract/20/3/651/1016387
- *An overview of the MOP runtime verification framework* — https://www.researchgate.net/publication/226953747_An_overview_of_the_MOP_runtime_verification_framework ; RV-Monitor — https://runtimeverification.com/monitor
- Copilot (NASA RV EDSL) — https://github.com/Copilot-Language/copilot ; tutorial (2024) — https://link.springer.com/chapter/10.1007/978-3-031-71177-0_27
- *Dynamically Reprogrammable Runtime Monitors for Bounded-time MTL* — https://arxiv.org/pdf/2603.19851
- Mascle et al., *From LTL to rLTL monitoring* — https://www.ncbi.nlm.nih.gov/pmc/articles/PMC9794548/
- Evidently: data drift — https://www.evidentlyai.com/ml-in-production/data-drift ; embedding drift methods — https://www.evidentlyai.com/blog/embedding-drift-detection ; repo — https://github.com/evidentlyai/evidently
- Gretton et al., *A Kernel Two-Sample Test* (JMLR 2012) — https://jmlr.org/papers/v13/gretton12a.html
- Rabanser et al., *Failing Loudly* (NeurIPS 2019) — https://arxiv.org/abs/1810.11953
- *Inductive Conformal Martingales for Change-Point Detection* — https://arxiv.org/abs/1706.03415 ; Vovk et al., *Retrain or not retrain* — https://arxiv.org/abs/2102.10439
- *On Continuous Monitoring of Risk Violations under Unknown Shift* — https://arxiv.org/abs/2506.16416 ; *Online Shift Detection and Conformal Adaptation for Deployed Safety Classifiers* — https://arxiv.org/html/2606.11949v1
- *Online Drift Detection with Maximum Concept Discrepancy* (KDD 2024) — https://dl.acm.org/doi/10.1145/3637528.3672016
- whylogs — https://github.com/whylabs/whylogs ; alibi-detect — https://github.com/SeldonIO/alibi-detect ; NannyML — https://github.com/NannyML/nannyml
- Breck/Polyzotis et al., *Data Validation for Machine Learning* (MLSys 2019) — https://proceedings.mlsys.org/paper_files/paper/2019/hash/928f1160e52192e3e0017fb63ab65391-Abstract.html ; TFDV docs — https://www.tensorflow.org/tfx/data_validation/get_started
- Great Expectations — https://github.com/great-expectations/great_expectations
- rr — https://rr-project.org/ ; *Engineering Record and Replay for Deployability* — https://arxiv.org/abs/1705.05937
- OpenTelemetry — https://opentelemetry.io/docs/ ; Antithesis — https://antithesis.com/
- Fowler, *Event Sourcing* — https://martinfowler.com/eaaDev/EventSourcing.html
- Google SRE Workbook, *Canarying Releases* — https://sre.google/workbook/canarying-releases/
