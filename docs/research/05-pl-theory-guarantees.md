# 05 — PL-Theory Foundations & Achievable Guarantees for a Language with Model Oracles

> Research input for [Sema](../BRIEF.md) §7 (theory requirements): formal class, decidability
> boundaries, and a draft **guarantee map** for the construct catalog (types, contracts, `policy`,
> `semantics()`, `simulate`, `testable`, `monitor`).
> Method: web survey of 2024–2026 literature plus canonical PL theory; every non-obvious claim
> cited. `[verified]` = I read the source (page/abstract/PDF); `[inference]` = my reasoning on top.
> Date: 2026-07-07.

---

## 1. Formal framing: what kind of machine is a Sema program?

### 1.1 Three semantic layers, three different formal classes

It is a category error to ask for *one* formal class for Sema. There are three layers, and each
gets a different, well-understood answer:

1. **Surface language** (syntax): a grammar and a decidable static semantics.
2. **Deterministic core** (the classical fragment): an ordinary Turing-complete language.
3. **Oracle-extended semantics** (programs containing `simulate`, `semantics()`, `~=`, model
   values): a *probabilistic* language whose programs denote distributions, with model calls as
   queries to stochastic oracles.

[inference] Almost all confusion in "is an LLM-language super-Turing?" discussions comes from
collapsing these layers. Sema's spec should keep them explicitly separated, because the
guarantees available at each layer differ in kind (decidable / undecidable-but-classical /
statistical).

### 1.2 The oracle-Turing-machine framing — what it buys and what it does not

[verified] Xie et al., *LLM-Oracle Machines* ([arXiv:2406.12213](https://arxiv.org/abs/2406.12213)),
formalize LLM-augmented computation as an extension of oracle Turing machines: queries are
`(task; specifications)` tuples answered by a *cluster* of LLMs, with four machine variants —
**basic** (adaptive/non-adaptive; no correctness guarantee — this is today's agent loop),
**augmented** (queries carry a ground-truth text `T`; compliance with `T` is intended but not
guaranteed), **fault-avoidance** (compliance with ground truth is *verified* by the machine), and
**ε-fault** (correctness with probability ≥ 1−ε, under the assumption that at least one LLM in
the cluster answers correctly per query). The paper offers the framing and reliability taxonomy
but proves no complexity-class results.

[inference] The crucial — and deflationary — observation for Sema's spec: **an LLM is itself a
computable (stochastic) function.** A frozen model with pinned weights, pinned tokenizer, and a
seeded sampler is a total computable function `prompt × seed → tokens`. Consulting a *computable*
oracle adds **zero computational power**: Sema-with-models decides exactly the r.e. sets that
Sema-without-models decides; probabilistic sampling doesn't change this either (BPP-style
arguments lift: randomness with computable distributions adds no computability power). The
oracle framing is therefore **not** about power. What it buys is:

- a **query interface** — a clean boundary at which trust, cost, latency, and versioning are
  accounted (number/size of oracle queries as a first-class complexity measure, exactly as in
  relativized complexity theory);
- a **trust boundary** — everything below the query is deterministic and auditable; everything
  answered by the oracle carries an explicit reliability annotation (basic → ε-fault, in the
  taxonomy above);
- **substitutability** — the semantics is parametric in the oracle, so model swaps, mocks,
  cached replays, and verified re-runs are all *the same program under a different oracle*.

[verified] Two adjacent 2024 results sharpen the picture of what the underlying model can do.
Merrill & Sabharwal, *The Expressive Power of Transformers with Chain of Thought* (ICLR 2024,
[OpenReview](https://openreview.net/pdf?id=CDmerQ37Zs)): fixed-depth transformers without
intermediate decoding are limited to (log-space-uniform) TC⁰-like classes and cannot even
simulate finite automata, but **t intermediate decoding steps simulate t Turing machine steps**
— polynomially many decoded tokens reach P-complete problems; expressivity scales with *serial
decode length*, not parameters. Qiu et al., *Ask, and it shall be given: On the Turing
completeness of prompting* ([arXiv:2411.01992](https://arxiv.org/pdf/2411.01992)) show a single
finite transformer plus an unbounded prompting/decoding loop is Turing-complete. Delétang et
al., *Neural Networks and the Chomsky Hierarchy* (ICLR 2023,
[arXiv:2207.02098](https://arxiv.org/abs/2207.02098)) place fixed transformers *below*
context-free on length-generalizing formal-language tasks empirically.

[inference] Consequence for Sema: **serial compute is the resource that matters at the oracle.**
The runtime should treat decode-length budgets the way classical runtimes treat stack depth: a
`simulate` call's reliability and expressive class both scale with the token budget the
scheduler grants it. This lines up with the founder's spiral/dentate thesis that reasoning =
serial compute, and it belongs in the spec as a *semantic* parameter of oracle queries, not an
ops detail.

### 1.3 Grammar class of the surface language

[verified] Grammar-constrained decoding (GCD) can *provably* restrict LLM output to a
context-free grammar by masking tokens, with the main engineering problem being
tokenizer/grammar alignment (Flexible and Efficient GCD, ICML 2025,
[OpenReview](https://openreview.net/forum?id=L6CYAzpO1k)); extensions handle left/right
quotienting of context-*sensitive* grammars for fill-in-the-middle
([arXiv:2402.17988](https://arxiv.org/abs/2402.17988)). Two caveats are now well documented:
(a) naive token masking **distorts the model's distribution** — Grammar-Aligned Decoding
(Park et al., NeurIPS 2024, [arXiv:2405.21047](https://arxiv.org/abs/2405.21047)) reweights
sampling to recover the grammar-conditioned distribution; (b) constraining every emitted token
**reduces effective reasoning expressivity** because the constrained language leaves no room for
intermediate reasoning tokens — CRANE (ICML 2025,
[arXiv:2502.09061](https://arxiv.org/abs/2502.09061)) proves a constant-layer constrained LLM
loses expressivity unless the grammar is augmented to permit reasoning segments, and alternates
free reasoning with constrained emission.

[inference] Design consequences:
- Sema's surface grammar should be **deterministic context-free (LR(1)/LALR), published as
  machine-readable EBNF**, so that (i) parsing is linear-time and decidable, (ii) GCD engines
  can enforce *syntactic* well-formedness of generated Sema at generation time — the BRIEF's
  "harness moves into the language" thesis applied to the grammar itself.
- The *static* semantics (name resolution, type checking) is deliberately kept decidable
  (§4); the *dynamic* semantics of the classical core is ordinary Turing-complete, so Rice's
  theorem applies to all extensional properties — nothing new there.
- Per CRANE, the toolchain's generation mode should be **two-phase** (free reasoning →
  constrained emission), not whole-output GCD; and per Grammar-Aligned Decoding, any construct
  whose *distribution* matters (`monitor`, `simulate` with distribution contracts) must use
  distribution-preserving constrained sampling, or the compiled distribution is not the model's.

### 1.4 Decidability of natural-language predicates — the real boundary

Three stacked negative results bound what `semantics("…")` can ever mean:

1. **Classical**: Rice's theorem — every non-trivial *extensional* property of programs is
   undecidable; program equivalence, "this function is fully implemented w.r.t. intent",
   "this output describes a valid SQL migration *for all inputs*" are all in this class.
   (Canonical; any computability text.)
2. **Model-side inevitability**: [verified] Xu, Jain & Kankanhalli, *Hallucination is
   Inevitable* ([arXiv:2401.11817](https://arxiv.org/abs/2401.11817)) prove via
   diagonalization that any computable LM must disagree with some computable ground-truth
   function — an LLM judge cannot be a decision procedure for arbitrary formal ground truths.
   [verified] Kalai & Vempala, *Calibrated Language Models Must Hallucinate* (STOC 2024,
   [arXiv:2311.14648](https://arxiv.org/abs/2311.14648)) show calibration itself forces
   nonzero hallucination on facts appearing once in training. [verified] The *No Free Lunch*
   result ([arXiv:2410.19217](https://arxiv.org/abs/2410.19217)) shows non-hallucinating
   learning from data alone is statistically impossible, but becomes possible when the fact
   set is restricted to a **finite-VC concept class** — i.e., inductive bias / an external
   validator restores learnability.
3. **Ill-posedness**: [inference] worse than undecidable — for most NL predicates there is
   *no unique ground-truth relation at all*; "no jailbreak content" does not pick out a
   well-defined subset of strings. "Decidability" only becomes meaningful after Sema **fixes a
   judge** J = (model, weights hash, prompt template, threshold, seed policy). Relative to a
   pinned J, `semantics(...)` is a **total, deterministic-given-seed, reproducible** predicate
   — trivially decidable. The scientific question moves: it is no longer "is the predicate
   decidable?" but "**how well does J agree with human intent?**" — which is a *statistical*
   question with distribution-free answers (§5).

[inference] This is the load-bearing conceptual move for Sema's spec, and it mirrors the No
Free Lunch result: guarantees come from *restricting the class* (pinned judge, calibration set,
conformal threshold), never from the model alone. It should be stated as a design axiom:
**`semantics()` denotes a pinned judge, not a truth predicate.** Versioning the judge is
versioning the program's semantics.

---

## 2. Probabilistic semantics: what transfers from PPL theory when the distribution is an LLM

### 2.1 Measure-theoretic foundations — mostly *easier* than the PPL literature

[verified] The hard problems that forced the modern PPL semantics program — Staton et al.,
*Semantics for probabilistic programming: higher-order functions, continuous distributions, and
soft constraints* (LICS 2016, [arXiv:1601.04943](https://arxiv.org/abs/1601.04943));
quasi-Borel spaces as a cartesian-closed home for higher-order probability (Heunen, Kammar,
Staton, Yang, LICS 2017, [arXiv:1701.02547](https://arxiv.org/abs/1701.02547)); s-finite
kernels for commutative sequencing ([arXiv:1810.01837](https://arxiv.org/pdf/1810.01837)) —
arise from **continuous** distributions plus higher-order functions (the category of measurable
spaces is not cartesian closed).

[inference] An LLM oracle is, at each step, a **finitely supported categorical distribution over
tokens**; whole generations live on the *countable* set of finite token strings. Discrete
countable probability needs none of the quasi-Borel machinery: a Sema model call is a
sub-probability kernel `Prompt → Dist(Token*)` (sub-probability because of decode budgets /
non-termination of unbounded loops), and program composition is Kleisli composition in the
(discrete) Giry monad. Two places the heavy theory *does* re-enter, and the spec should flag
them: (a) **embeddings** — `~=` maps values into ℝᵈ; if Sema ever conditions on continuous
similarity scores or does soft reweighting by cosine, s-finite-kernel semantics is the right
foundation; (b) **higher-order model values** — models as first-class values passed to and
returned from functions put kernels inside data, which is exactly the quasi-Borel-space use
case. Conclusion: **denotational semantics for Sema's generative fragment is a solved problem**;
cite the lineage, adopt "programs denote sub-probability kernels," and move on.

### 2.2 The Church/Gen/Pyro lineage — what transfers

- [verified] **Church** (Goodman et al., UAI 2008,
  [arXiv:1206.3255](https://arxiv.org/abs/1206.3255)): programs-as-distributions; universal
  language + generic inference.
- [verified] **Gen** (Cusumano-Towner et al., PLDI 2019,
  [DOI 10.1145/3314221.3314642](https://dl.acm.org/doi/10.1145/3314221.3314642)): the
  decisive abstraction is the **trace** — a program execution reified as a first-class,
  addressable record of every random choice, with a generative-function interface (simulate /
  generate / update / regenerate) enabling *programmable* inference.
- [verified] **Pyro** (Bingham et al., JMLR 2019,
  [arXiv:1810.09538](https://arxiv.org/abs/1810.09538)): effect-handler-based implementation
  of conditioning/interception (Poutines) — random choices are effects; handlers implement
  condition, replay, trace, mask.
- [verified] **LLaMPPL / SMC steering** (Lew, Zhi-Xuan, Grand, Mansinghka,
  [arXiv:2306.03081](https://arxiv.org/abs/2306.03081); repo
  [genlm/llamppl](https://github.com/probcomp/hfppl)): treats the LLM as the prior in a
  probabilistic program and enforces syntactic+semantic constraints as *posterior inference*
  via sequential Monte Carlo — beam-search-cost steering that provably targets the conditioned
  distribution. Extended 2025: syntactic+semantic SMC control
  ([arXiv:2504.13139](https://arxiv.org/abs/2504.13139)) and Self-Steering LMs
  ([arXiv:2504.07081](https://arxiv.org/abs/2504.07081)), where a model *writes* the
  probabilistic program that steers another model.

[inference] What transfers to Sema, concretely:
1. **Traces as the native runtime object.** Gen's trace = Sema's execution record in the
   semantic runtime memory (BRIEF §3.9): every oracle query, its prompt, its sampled answer,
   its score. Replaying a trace against pinned oracles = deterministic reproduction; replacing
   the sampler = mocking; scoring a trace = the likelihood the `monitor` construct needs.
2. **Conditioning = constraint enforcement.** `simulate ... where contract C` is posterior
   inference `P(output | C)`; SMC steering is the state-of-the-art *sound* implementation
   (rejection sampling is the naive one; token masking is the biased one, per §1.3).
3. **Handlers as the interception mechanism.** Pyro's Poutines are the existence proof that
   *all* of Sema's interception needs — policy, mocking, tracing, conditioning, caching —
   are one mechanism: effect handlers over the model-call effect (§4.5).
4. **Two semantics, one program.** Each generative construct has a *distributional* semantics
   (the kernel — used by `monitor` and `testable` reasoning) and an *operational* semantics
   (one sample under a seed/oracle — what runs). The spec must define both and their
   adequacy relation; the PPL literature above is precisely the template.

### 2.3 Nearest existing language designs

[verified] **LMQL** (Beurer-Kellner, Fischer, Vechev, PLDI 2023,
[arXiv:2212.06094](https://arxiv.org/abs/2212.06094)) gives LLM interaction a query-language
semantics with `where` constraints compiled to decoding masks — evidence that constraint
declarations can drive generation, but no probabilistic guarantee layer. [verified] **MTP /
Jac's `by` operator** (Dilgren et al., OOPSLA 2025,
[arXiv:2405.08965](https://arxiv.org/abs/2405.08965),
[DOI 10.1145/3763092](https://dl.acm.org/doi/10.1145/3763092)) is the closest published
relative of `simulate`: an untyped-in-guarantees but *typed-in-interface* "implementation by
model" operator, with a meaning-typed IR extracted from code semantics (names, types,
docstrings) that auto-builds prompts, plus a runtime for retry/coercion; user study: 3.2×
faster, 45% less code; robust to 50% identifier degradation. [inference] MTP validates
`simulate`'s ergonomics and its "descriptors condition the distribution" mechanism, but has no
contracts-as-conditioning, no calibration, no policy confinement — exactly the guarantee layers
Sema adds. Study MTP's MT-IR for the semantic-runtime-memory design; do not copy its lack of a
verification story.

---

## 3. Type-system machinery to import

### 3.1 Refinement types, dependent types, verification languages, contracts

- [verified] **Liquid/refinement types** — Liquid Haskell (Vazou et al., ICFP 2014,
  [DOI 10.1145/2628136.2628161](https://dl.acm.org/doi/10.1145/2628136.2628161)): refinements
  from a decidable SMT logic (QF-EUFLIA) keep checking **decidable and automatic**. This is
  the right shape for Sema's value-range/shape contracts on generative *outputs*: the check is
  a total function over the produced value, so it applies to oracle outputs unchanged.
- [verified] **F\*** (Swamy et al., POPL 2016,
  [DOI 10.1145/2837614.2837655](https://dl.acm.org/doi/10.1145/2837614.2837655)): dependent
  types + *effect-indexed* monads + SMT — the proof that verification and effect tracking
  compose in one type system.
- [verified] **Dafny** (Leino, LPAR 2010,
  [Springer](https://link.springer.com/chapter/10.1007/978-3-642-17511-4_20)) is now the
  standard *target* for LLM-verified codegen: Clover reduces correctness to
  code/docstring/annotation consistency checking with verifier feedback
  ([Sun et al. 2024](https://theory.stanford.edu/~barrett/pubs/SSP+24.pdf)); a 2025 line
  (DafnyPro, [arXiv:2601.05385](https://arxiv.org/html/2601.05385); Dafny as
  verification-aware IL, [arXiv:2501.06283](https://arxiv.org/abs/2501.06283)) treats
  Dafny as the intermediate language LLMs generate *into* so the SMT verifier, not the model,
  carries the guarantee.
- [verified] **Design by contract** — Eiffel (Meyer, *Applying "Design by Contract"*, IEEE
  Computer 1992, [DOI 10.1109/2.161279](https://ieeexplore.ieee.org/document/161279)):
  pre/postconditions/invariants with blame — the runtime-check fallback for everything the
  static layer can't discharge.
- **Idris** (Brady 2013, [docs](https://www.idris-lang.org/)) — full dependent types;
  [inference] import the *idea* of first-class specifications, not the checking burden; Sema's
  users are generating code with models, and elaboration-heavy type theories are hostile to
  partial/generated programs.

### 3.2 Gradual typing → **gradual verification**: the master pattern

[verified] Gradual typing (Siek & Taha 2006,
[paper](https://www.cs.ubc.ca/~rxg/rd/gradual.pdf); Abstracting Gradual Typing, Garcia, Clark &
Tanter, POPL 2016, [DOI 10.1145/2837614.2837670](https://dl.acm.org/doi/10.1145/2837614.2837670))
gives the calculus for mixing checked and unchecked regions with **blame** at the boundary.
**Gradual verification** lifts this from types to program logics: Bader, Aldrich & Tanter
(VMCAI 2018, [PDF](http://www.cs.cmu.edu/~aldrich/papers/vmcai2018-gradual-verification.pdf))
let every assertion be complete, partial, or omitted; static proof where possible, dynamic
checks where not, derived via abstract interpretation; extended to recursive heap structures
(OOPSLA 2020, [DOI 10.1145/3428296](https://dl.acm.org/doi/10.1145/3428296)) and made sound
and practical in **Gradual C0** with symbolic execution and a pay-as-you-go cost model
(POPL 2024, [DOI 10.1145/3632927](https://dl.acm.org/doi/10.1145/3632927)).

[inference] This is *the* theoretical frame for Sema's central promise ("probabilistic under the
hood, deterministic at the boundary"). Extend the gradual lattice by one point: an assertion's
status is **proved | dynamically checked | statistically checked(α) | unchecked**, ordered by
strength. The gradual-verification metatheory (consistency with the unknown, blame soundness)
tells you exactly what the compiler owes at each boundary: when a value flows from a
`statistically checked(α)` region into a `proved` region, the compiler must insert a *runtime
deterministic check* or a *conformal test with declared α* — and blame tracking names the
generative call at fault. No other published framework covers mixed static/dynamic/statistical
obligation discharge; Sema would be extending gradual verification, and should say so.

### 3.3 Algebraic effects & handlers: the natural semantics for model calls, capabilities, policy

[verified] Foundations: Plotkin & Pretnar, *Handling Algebraic Effects* (LMCS 2013,
[arXiv:1312.1399](https://arxiv.org/abs/1312.1399)); languages: Eff (Bauer & Pretnar 2015,
[arXiv:1203.1539](https://arxiv.org/abs/1203.1539)), Koka with row-typed effects (Leijen, POPL
2017, [DOI 10.1145/3009837.3009872](https://dl.acm.org/doi/10.1145/3009837.3009872)), OCaml 5
retrofitted handlers (PLDI 2021,
[DOI 10.1145/3453483.3454039](https://dl.acm.org/doi/10.1145/3453483.3454039)), Effekt
(lexical handlers + lightweight polymorphism,
[effekt-lang.org](https://effekt-lang.org/)). [verified] 2024–2025 theory unifies effects and
capabilities: Modal Effect Types ([arXiv:2407.11816](https://arxiv.org/abs/2407.11816)) and
*Rows and Capabilities as Modal Effects* ([arXiv:2507.10301](https://arxiv.org/abs/2507.10301));
Scala 3's **capture calculus** tracks which capabilities a value can reach *in its type*
(Boruch-Gruszecki, Odersky et al., TOPLAS 2023,
[PDF](https://se.cs.uni-tuebingen.de/publications/boruch2023capturing.pdf); experimental
[capture checking](https://docs.scala-lang.org/scala3/reference/experimental/cc.html); scaled to
generic collections in System Capless, OOPSLA 2025,
[PDF](https://bracevac.org/assets/pdf/oopsla25full.pdf)). [verified] Direct precedent:
*Programming Large Language Models with Algebraic Effects* (LMPL/SPLASH 2025,
[PDF](http://shangyit.me/_assets/files/lmpl2025-paper11.pdf)) — I could not extract the PDF body;
existence and venue verified via the workshop listing, treat details as unread. Pyro's
handler-based interception (§2.2) is the working-system evidence.

[inference] The design writes itself, and it is the strongest single import in this document:
- `model_call : Prompt → Completion` is an **effect operation**; `embed`, `fs_read`,
  `net_fetch`, `spawn`, `codegen`, `exec` likewise.
- **`policy` = a handler stack fixed at a scope boundary.** Capability confinement of
  "everything downstream" (BRIEF §3.5) is precisely dynamic scoping of handlers: code reached
  from a policed scope *cannot* perform `exec` because no `exec` handler is in scope — the
  prompt-injected `simulate` output can produce text but nothing runnable, **by construction,
  statically checkable** via effect rows or capture sets. This turns policy from runtime
  interception (Cortex-style harness) into a *type-level* guarantee.
- **Determinism modes are handlers**: record (log every oracle answer into the trace), replay
  (answer from trace — this is how `native` translation and `testable` synthesis become
  toolchain-deterministic per BRIEF §3.7), mock, batch (the scheduler is a handler that
  collects `model_call` operations and batches them — non-blocking model calls for free via
  delimited continuations).
- Effect rows make **"model-free" a checkable property**: a function typed
  `⟨pure⟩` or `⟨exn⟩` provably performs no oracle queries — the deterministic core is a
  *type-enforced sublanguage*, not a convention.

### 3.4 Session types for multi-step generative protocols

[verified] Multiparty session types (Honda, Yoshida & Carbone, POPL 2008 / JACM 2016,
[DOI 10.1145/2827695](https://dl.acm.org/doi/10.1145/2827695)) guarantee communication safety,
session fidelity, and deadlock freedom for typed protocols. 2025 work applies MPST to *agent*
interaction protocols ([Frontiers in CS 2025](https://www.frontiersin.org/journals/computer-science/articles/10.3389/fcomp.2025.1659785/full)),
against the backdrop of untyped ad-hoc agent protocols (MCP/A2A/ACP survey,
[arXiv:2505.02279](https://arxiv.org/abs/2505.02279)).

[inference] The split that makes session types valuable here: in a multi-turn generative
protocol (plan → critique → revise → verify; or tool-use dialogues), **message *content* is
stochastic but message *structure* is not**. Typing each `simulate` conversation and each
agent/tool interaction against a session type makes protocol fidelity, progress, and
deadlock-freedom *deterministic compile-time guarantees* even though every payload is sampled.
This is the correct typing discipline for Sema's long-horizon "computational circuits"
(SymbolicAI lineage) and subsumes MCP-style tool schemas as degenerate two-party sessions.

---

## 4. Statistical guarantees: what "checked" can mean for stochastic constructs

### 4.1 Conformal prediction — finite-sample, distribution-free, model-agnostic

[verified] Split conformal prediction gives **finite-sample marginal coverage**
P(error ≤ α) under one assumption: **exchangeability** of calibration and test data
(Angelopoulos & Bates, *Gentle Introduction*,
[arXiv:2107.07511](https://arxiv.org/abs/2107.07511)). Applied to LLMs 2024–2026:
- **Conformal factuality** (Mohri & Hashimoto, ICML 2024,
  [PMLR v235](https://proceedings.mlr.press/v235/mohri24a.html)): back off (remove/weaken
  sub-claims) until the retained output is correct with probability ≥ 1−α — high-probability
  correctness by *trading specificity*.
- **ConU** ([arXiv:2407.00499](https://arxiv.org/abs/2407.00499)): correctness-coverage
  guarantees via self-consistency nonconformity scores in open-ended generation.
- **Conformal risk control / Learn-then-Test** (Angelopoulos et al.,
  [arXiv:2208.02814](https://arxiv.org/abs/2208.02814),
  [arXiv:2110.01052](https://arxiv.org/abs/2110.01052)): control *any* bounded monotone risk
  (and via LTT, arbitrary risks by multiple testing) when selecting a threshold/hyperparameter
  — exactly the machinery for choosing the `~=` similarity threshold τ or a `semantics()`
  judge threshold with a certificate "false-accept rate ≤ α on this distribution."
- **Prompt Risk Control** (Zollo et al., ICLR 2024,
  [arXiv:2311.13628](https://arxiv.org/abs/2311.13628)): the same discipline applied to
  choosing prompts/configs with bounds on tail losses.
- 2026 refinements add **prompt-conditional** calibration (adaptive conformal factuality,
  [arXiv:2604.13991](https://arxiv.org/html/2604.13991v1)) and internal-representation scores
  ([arXiv:2604.16217](https://arxiv.org/pdf/2604.16217)) — marginal coverage alone can badly
  miscalibrate per-prompt.

[inference] For Sema this means: `semantics()`, `~=`-in-control-flow, and `simulate`
post-filters can each carry a **declared, auditable error budget α**, valid under an explicit
exchangeability assumption tied to a named calibration dataset. The certificate is honest only
while the deployment distribution matches calibration — which is precisely what `monitor`
guards (§4.3). This coupling (`semantics(α)` ⇄ `monitor`) should be a *language-level* rule:
statistically-checked constructs **require** an active monitor on their input distribution, or
they degrade to best-effort in the guarantee map.

### 4.2 Semantic uncertainty as a native primitive

[verified] Semantic entropy (Kuhn, Gal & Farquhar, ICLR 2023,
[arXiv:2302.09664](https://arxiv.org/abs/2302.09664); Farquhar et al., **Nature 630:625–630,
2024**, [DOI 10.1038/s41586-024-07421-0](https://www.nature.com/articles/s41586-024-07421-0)):
sample k completions, cluster by bidirectional entailment (meaning-equivalence), compute entropy
over clusters — detects confabulations without ground truth. Semantic entropy **probes** read it
from hidden states of a single generation at near-zero cost
([arXiv:2406.15927](https://arxiv.org/abs/2406.15927)); cheaper estimators via Bayesian
estimation ([arXiv:2504.03579](https://arxiv.org/abs/2504.03579)).

[inference] Note the recursion: semantic-equivalence clustering is itself model-judged — the
uncertainty estimator depends on a judge, so it belongs in the same "pinned judge + calibrated
threshold" regime as `semantics()`. Design consequence: Sema values returned by generative
constructs should carry an optional **uncertainty field** (semantic entropy or probe score)
populated by the runtime, and `try/with semantics(...)` should be able to branch on it
("escalate to bigger model / to human / to verifier when entropy > θ") — this is the principled
version of self-healing triggers, and on-device probes (single forward pass) fit the embedded
north star where k-sample entropy does not.

### 4.3 `monitor`: drift detection with anytime-valid guarantees

[verified] The correct statistical frame for "watch a deployed distribution forever" is
**e-processes / test martingales with Ville's inequality**: any fixed-sample test repeated on a
stream eventually false-alarms; anytime-valid sequential tests control false-alarm probability
over an *unbounded* horizon (Ramdas et al., *Game-Theoretic Statistics and Safe Anytime-Valid
Inference*, Statistical Science 2023, [arXiv:2210.01948](https://arxiv.org/abs/2210.01948)).
Conformal test martingales detect exchangeability violations distribution-free
([arXiv:2602.13848](https://arxiv.org/html/2602.13848)); PITMonitor gives anytime-valid
calibration monitoring with changepoint estimation
([arXiv:2603.13156](https://arxiv.org/pdf/2603.13156)); "harmful-shift" filters separate
performance-degrading from benign drift
([arXiv:2602.02229](https://arxiv.org/html/2602.02229)); 2026 work even *attributes* drift
between the system and the LLM judge in evaluation pipelines
([arXiv:2606.15474](https://arxiv.org/pdf/2606.15474)).

[inference] So `monitor` is not best-effort: it can promise, deterministically, "if the
compiled-in distribution still holds, the probability this monitor *ever* falsely alarms is
≤ α" — a real, finite-sample, distribution-free guarantee. The compile-time half (BRIEF §3.6,
capture the distribution at test time) is an estimation problem (embedding-space reference
sample + nonconformity score); the runtime half is a conformal e-process against that
reference. And because §4.1's certificates assume exchangeability, **`monitor` is the construct
that guards every other statistical construct's assumptions** — it is infrastructure, not a
feature.

### 4.4 Verifier soundness/completeness — converting statistical into deterministic

[inference, standard terminology] A verifier V for property φ is **sound** if V-accept ⇒ φ,
**complete** if φ ⇒ V-accept. The generate-and-verify pattern's guarantee comes *entirely* from
the verifier: with a sound V (type checker, SMT, test oracle, parser), an LLM's acceptance-passed
output satisfies φ *deterministically*, whatever the model's error rate; incompleteness costs
only retries/expressiveness, never soundness. With an unsound "verifier" (an LLM judge), the
composite guarantee is statistical at best (§4.1) — there is no laundering a statistical judge
into a deterministic guarantee by iteration.
- [verified] Cost of incompleteness is quantifiable: modeling the codegen→compile→invariant→SMT
  loop as a sequential absorbing Markov chain with per-stage success probability ≥ δ gives
  almost-sure termination and **E[iterations] ≤ 4/δ**
  ([arXiv:2512.02080](https://arxiv.org/abs/2512.02080), 90k-trial validation).
- [verified] Clover/Dafny lines (§3.1) are the working instances: model proposes, verifier
  disposes; guarantee inherited from Dafny/Z3, not GPT.
- [verified] The oracle-machine taxonomy's fault-avoidance variant (§1.2) is the same insight
  stated abstractly: verification against ground truth is what upgrades reliability class.

[inference] Sema should make this a **typing rule**: the result of `simulate` has guarantee
level = (guarantee level of the strongest sound check applied to it). Contracts checked by
total deterministic code ⇒ deterministic; SMT-discharged refinements ⇒ deterministic modulo
solver soundness; conformal filters ⇒ statistical(α); LLM-judge-only ⇒ best-effort. This single
rule generates most of the guarantee map.

### 4.5 PAC-style bounds — where they apply

[inference] Classical PAC bounds apply to Sema in exactly two places, and the spec should not
overclaim beyond them: (1) `testable` — coverage/pass statistics on n synthesized tests give
standard binomial/Hoeffding bounds on the *tested input distribution* (property-based-testing
guarantees; nothing about untested regions — Rice again); (2) threshold/config selection —
Learn-then-Test *is* the PAC-style tool, giving (α, δ)-risk certificates for the selected
configuration [verified, [arXiv:2110.01052](https://arxiv.org/abs/2110.01052)]. The No Free
Lunch result (§1.4) bounds ambition: without restricting the fact/property class, no amount of
data yields non-hallucinating behavior — Sema's contracts and pinned judges *are* the class
restriction.

---

## 5. THE GUARANTEE MAP (draft)

Legend — **D**: deterministic/decidable (compile-time or runtime, exact); **S(α)**: statistical
with quantifiable finite-sample error under stated assumptions; **B**: best-effort (no bound;
must be visibly labeled). Each cell names its theory footing (§ refs above).

| Construct class | Deterministically enforceable (D) | Statistical, quantifiable (S(α)) | Best-effort (B) | Footing |
|---|---|---|---|---|
| **Surface syntax & parsing** | Membership in LR(1) grammar; syntactic validity of *generated* Sema via GCD | — | — | §1.3 CFG/GCD ([ICML'25](https://openreview.net/forum?id=L6CYAzpO1k)) |
| **Core types & effect rows** | Type soundness; "this function performs no model calls / no `exec`" via effect rows & capture sets | — | — | §3.3 Koka/capture calculus |
| **Refinement contracts (value shape/range)** | SMT-decidable refinements at compile time; residual checks at runtime with blame (gradual) | — | — | §3.1–3.2 Liquid types, gradual verification |
| **Semantic contracts (NL traits on data)** | Total, reproducible evaluation under a *pinned judge* (decidable relative to J) | Judge-agreement w/ intent: conformal threshold ⇒ false-accept ≤ α under exchangeability | Open-ended intent match beyond calibration distribution | §1.4, §4.1 |
| **`policy` / capabilities** | Capability confinement of downstream code: unforgeable capabilities + handler scoping + capture checking — a policed `simulate` output **cannot** execute, statically | — | Policy *content* judged semantically (e.g. "no PII") falls to the semantics() row | §3.3; [Capturing Types](https://se.cs.uni-tuebingen.de/publications/boruch2023capturing.pdf) |
| **`semantics()` predicates** | Determinism-given-seed; reproducibility; typed `SemanticsViolation` control flow | Calibrated error rate via conformal/LTT on named calibration set; uncertainty gating via semantic-entropy probes | Zero-calibration ("cold") predicates; adversarial inputs off-distribution | §1.4, §4.1–4.2 |
| **Semantic equality `~=`** | Symmetry/reflexivity by construction; exact-equality fast path; pinned embedding model ⇒ reproducible scores | Threshold τ by conformal risk control ⇒ mis-match rate ≤ α on calibration distribution | Transitivity (fails in general — similarity is not an equivalence); cross-domain comparisons | §4.1; [CRC](https://arxiv.org/abs/2208.02814) |
| **`simulate` (generative interfaces)** | Output *structure* (schema/types) via constrained decoding or parse-validate; session-typed protocol fidelity; capability confinement; sound-verifier-checked outputs (inherit D) with E[iter] ≤ 4/δ | Contract satisfaction as posterior conditioning (SMC) — sound sampling from conditioned dist.; conformal filters on outputs; abstention/back-off with coverage 1−α | Semantic *quality* of output beyond declared contracts | §1.3, §2.2, §3.4, §4.4 |
| **`testable` (synthesized tests)** | Determinism/reproducibility of the suite (record/replay handlers); incremental re-test soundness via effect-tracked dependency graph; coverage *measurement* | Pass-rate bounds on tested distribution (binomial/Hoeffding); adversarial-input discovery is search, its *findings* are D counterexamples | "No bugs remain" (Rice); test-oracle correctness for NL specs | §4.5, §3.3 |
| **`monitor` (distribution tracking)** | Alarm semantics, logging, response actions | Anytime-valid drift detection: false-alarm prob. over unbounded horizon ≤ α (conformal e-processes); changepoint localization | Root-cause attribution of drift; "the drift is harmful" without labeled feedback (partial: harmful-shift filters) | §4.3 |
| **Completeness checking (no stubs)** | Syntactic: no `todo`/`unimplemented`/empty bodies; all declared effects handled; all contract obligations *discharged or explicitly waived* (gradual lattice makes "unchecked" visible) | Behavioral completeness vs. spec: testable + contracts ⇒ bounded on tested dist. | Extensional "implements the full intent" (Rice) | §1.4, §3.2 |
| **Self-healing** | Governance of the *act*: policy-confined repair, full trace, typed audit record; repaired code re-passes all D checks before activation | Repair success rate measurable; verifier-gated repair inherits 4/δ-style termination-in-expectation | Repair *quality* beyond re-verified properties | §4.4, §3.3 |
| **`native` (translation)** | Toolchain determinism via record/replay (pinned oracle + cached trace); equivalence w.r.t. a sound checker (tests, differential testing, or translation validation) where available | Semantic-equivalence confidence on tested behaviors | Full behavioral equivalence of translation (undecidable) | §1.4, §2.2, §3.3 |

[inference] Reading of the map: **every construct has a nonempty D column.** That is the design
thesis in one sentence — no Sema construct is *purely* statistical; each one wraps its stochastic
interior in at least one deterministic shell (structure, protocol, capability, reproducibility),
plus a quantified statistical layer wherever a calibration distribution exists, with best-effort
residue explicitly labeled rather than silently implied.

---

## 6. Implications for Sema

1. **State the deflationary theorem up front.** Sema + computable model oracles is exactly
   Turing-equivalent; no super-Turing claims, ever. The spec's §"formal class" should say:
   decidable LR(1) surface syntax; decidable static semantics (types, effects, capture sets,
   SMT-refinements); Turing-complete deterministic core; oracle-extended fragment denotes
   sub-probability kernels over countable string/value spaces (§1.2, §2.1). This is honest and
   it is *enough* — the value is in guarantee structure, not machine class.
2. **`semantics()` denotes a pinned judge — make judge identity part of the type.** A semantic
   predicate's static type should carry (judge hash, calibration-set id, α). Changing the judge
   is a semver-major change to program semantics. Uncalibrated predicates compile, but type as
   best-effort and cannot guard `proved` regions (§1.4, §4.1).
3. **Adopt gradual verification as the unifying metatheory, extended with a statistical point.**
   Obligation statuses `proved | checked | statistical(α) | unchecked` with
   blame-sound boundary insertion (§3.2). This is also a publishable PL contribution — nobody
   has the statistical point in the lattice yet.
4. **Effects-and-handlers is the runtime's spine.** `model_call`/`embed`/`exec`/`fs`/`net` as
   effect operations; `policy` as handler stacks + capture-checked capabilities (static
   confinement, BRIEF §3.5 satisfied *by type system*); record/replay handlers give the
   deterministic-toolchain posture (BRIEF §3.7, §6) and Gen-style traces for the semantic
   runtime memory; the batching scheduler is a handler (§3.3, §2.2). One mechanism, five
   requirements.
5. **Two-phase generation, distribution-honest.** Never whole-output token masking for
   constructs with distributional semantics: free reasoning → constrained emission (CRANE), and
   grammar-*aligned* or SMC-conditioned sampling when the distribution is part of the contract
   (`monitor`, `simulate where`) (§1.3, §2.2).
6. **Session-type multi-step generative protocols.** Every multi-turn `simulate` and every
   agent/tool interaction gets a session type; protocol fidelity and deadlock freedom become
   compile-time facts independent of payload stochasticity (§3.4). This should subsume the
   MCP-tool-schema layer.
7. **Pair every statistical certificate with a monitor.** Language rule: `statistical(α)`
   obligations require an active exchangeability monitor on their input stream, else they
   decay to best-effort at the type level. `monitor` is anytime-valid (e-process) so this is a
   real guarantee, not vibes (§4.1, §4.3).
8. **Verifier-inheritance typing rule.** Guarantee level of a generative result = strongest
   *sound* check applied to it; budget retries with the 4/δ-style expected-iteration model;
   surface both in tooling ("this value is Dafny-verified / conformal(0.05) / unlabeled")
   (§4.4).
9. **Ship uncertainty as a field, not a paper.** Generative values carry optional semantic-
   entropy-probe scores; `try/with semantics` can branch on them; on-device probes fit the
   embedded target (§4.2).
10. **What to research next** (gaps found): (a) no published metatheory for the
    statistical point in a gradual-verification lattice — Sema must build it (candidate base:
    Gradual C0 + conformal risk control); (b) conformal guarantees under *feedback loops*
    (self-healing changes the distribution its own monitors watch) — nascent literature only
    (§4.3 drift attribution); (c) distribution capture for `monitor` on structured outputs
    (what nonconformity score over embedding space is right) is an open design choice, not
    settled science.

---

## Sources

- Xie et al., *LLM-Oracle Machines* — https://arxiv.org/abs/2406.12213
- Merrill & Sabharwal, *The Expressive Power of Transformers with Chain of Thought*, ICLR 2024 — https://openreview.net/pdf?id=CDmerQ37Zs
- Qiu et al., *On the Turing Completeness of Prompting* — https://arxiv.org/pdf/2411.01992
- Delétang et al., *Neural Networks and the Chomsky Hierarchy*, ICLR 2023 — https://arxiv.org/abs/2207.02098
- *Flexible and Efficient Grammar-Constrained Decoding*, ICML 2025 — https://openreview.net/forum?id=L6CYAzpO1k
- Melcer et al., *Constrained Decoding for FIM via Quotienting Context-Sensitive Grammars* — https://arxiv.org/abs/2402.17988
- Park et al., *Grammar-Aligned Decoding*, NeurIPS 2024 — https://arxiv.org/abs/2405.21047
- Banerjee et al., *CRANE: Reasoning with Constrained LLM Generation* — https://arxiv.org/abs/2502.09061
- Xu, Jain & Kankanhalli, *Hallucination is Inevitable* — https://arxiv.org/abs/2401.11817
- Kalai & Vempala, *Calibrated Language Models Must Hallucinate*, STOC 2024 — https://arxiv.org/abs/2311.14648
- *No Free Lunch: Fundamental Limits of Learning Non-Hallucinating Generative Models* — https://arxiv.org/abs/2410.19217
- Staton et al., *Semantics for Probabilistic Programming*, LICS 2016 — https://arxiv.org/abs/1601.04943
- Heunen, Kammar, Staton & Yang, *A Convenient Category for Higher-Order Probability Theory* (quasi-Borel spaces), LICS 2017 — https://arxiv.org/abs/1701.02547
- *On S-Finite Measures and Kernels* — https://arxiv.org/pdf/1810.01837
- Goodman et al., *Church*, UAI 2008 — https://arxiv.org/abs/1206.3255
- Cusumano-Towner et al., *Gen*, PLDI 2019 — https://dl.acm.org/doi/10.1145/3314221.3314642
- Bingham et al., *Pyro*, JMLR 2019 — https://arxiv.org/abs/1810.09538
- Lew et al., *Sequential Monte Carlo Steering of LLMs using Probabilistic Programs* — https://arxiv.org/abs/2306.03081 ; repo https://github.com/probcomp/hfppl
- Loula et al., *Syntactic and Semantic Control of LLMs via Sequential Monte Carlo* — https://arxiv.org/abs/2504.13139
- *Self-Steering Language Models* — https://arxiv.org/abs/2504.07081
- Beurer-Kellner, Fischer & Vechev, *Prompting Is Programming (LMQL)*, PLDI 2023 — https://arxiv.org/abs/2212.06094
- Dilgren et al., *MTP: A Meaning-Typed Language Abstraction*, OOPSLA 2025 — https://arxiv.org/abs/2405.08965 ; https://dl.acm.org/doi/10.1145/3763092
- Vazou et al., *Refinement Types for Haskell*, ICFP 2014 — https://dl.acm.org/doi/10.1145/2628136.2628161
- Swamy et al., *Dependent Types and Multi-Monadic Effects in F\**, POPL 2016 — https://dl.acm.org/doi/10.1145/2837614.2837655
- Leino, *Dafny*, LPAR 2010 — https://link.springer.com/chapter/10.1007/978-3-642-17511-4_20
- Sun et al., *Clover: Closed-Loop Verifiable Code Generation* — https://theory.stanford.edu/~barrett/pubs/SSP+24.pdf
- *DafnyPro: LLM-Assisted Automated Verification for Dafny Programs* — https://arxiv.org/html/2601.05385
- *Dafny as Verification-Aware Intermediate Language for Code Generation* — https://arxiv.org/abs/2501.06283
- Meyer, *Applying "Design by Contract"*, IEEE Computer 1992 — https://ieeexplore.ieee.org/document/161279
- Siek & Taha, *Gradual Typing for Functional Languages*, 2006 — https://www.cs.ubc.ca/~rxg/rd/gradual.pdf
- Garcia, Clark & Tanter, *Abstracting Gradual Typing*, POPL 2016 — https://dl.acm.org/doi/10.1145/2837614.2837670
- Bader, Aldrich & Tanter, *Gradual Program Verification*, VMCAI 2018 — http://www.cs.cmu.edu/~aldrich/papers/vmcai2018-gradual-verification.pdf
- Wise et al., *Gradual Verification of Recursive Heap Data Structures*, OOPSLA 2020 — https://dl.acm.org/doi/10.1145/3428296
- *Sound Gradual Verification with Symbolic Execution* (Gradual C0), POPL 2024 — https://dl.acm.org/doi/10.1145/3632927
- Plotkin & Pretnar, *Handling Algebraic Effects* — https://arxiv.org/abs/1312.1399
- Bauer & Pretnar, *Programming with Algebraic Effects and Handlers* (Eff) — https://arxiv.org/abs/1203.1539
- Leijen, *Type-Directed Compilation of Row-Typed Algebraic Effects* (Koka), POPL 2017 — https://dl.acm.org/doi/10.1145/3009837.3009872
- Sivaramakrishnan et al., *Retrofitting Effect Handlers onto OCaml*, PLDI 2021 — https://dl.acm.org/doi/10.1145/3453483.3454039
- *Modal Effect Types* — https://arxiv.org/abs/2407.11816
- *Rows and Capabilities as Modal Effects* — https://arxiv.org/abs/2507.10301
- Boruch-Gruszecki, Odersky et al., *Capturing Types*, TOPLAS 2023 — https://se.cs.uni-tuebingen.de/publications/boruch2023capturing.pdf
- Scala 3 capture checking docs — https://docs.scala-lang.org/scala3/reference/experimental/cc.html
- *System Capless / Ergonomic Capture Tracking*, OOPSLA 2025 — https://bracevac.org/assets/pdf/oopsla25full.pdf
- Yit et al., *Programming Large Language Models with Algebraic Effects*, LMPL/SPLASH 2025 — http://shangyit.me/_assets/files/lmpl2025-paper11.pdf
- Honda, Yoshida & Carbone, *Multiparty Asynchronous Session Types*, JACM 2016 — https://dl.acm.org/doi/10.1145/2827695
- *Correct Implementation of Agent Interaction Protocols* (MPST for agents), Frontiers CS 2025 — https://www.frontiersin.org/journals/computer-science/articles/10.3389/fcomp.2025.1659785/full
- *A Survey of Agent Interoperability Protocols (MCP/ACP/A2A/ANP)* — https://arxiv.org/abs/2505.02279
- Angelopoulos & Bates, *A Gentle Introduction to Conformal Prediction* — https://arxiv.org/abs/2107.07511
- Mohri & Hashimoto, *Language Models with Conformal Factuality Guarantees*, ICML 2024 — https://proceedings.mlr.press/v235/mohri24a.html
- *ConU: Conformal Uncertainty in LLMs with Correctness Coverage Guarantees* — https://arxiv.org/abs/2407.00499
- Angelopoulos et al., *Conformal Risk Control* — https://arxiv.org/abs/2208.02814
- Angelopoulos et al., *Learn then Test* — https://arxiv.org/abs/2110.01052
- Zollo et al., *Prompt Risk Control*, ICLR 2024 — https://arxiv.org/abs/2311.13628
- *Adaptive Conformal Prediction for Improving Factuality of LLM Generations* — https://arxiv.org/html/2604.13991v1
- *Robust Conformal Prediction for LLMs via Internal Representations* — https://arxiv.org/pdf/2604.16217
- Kuhn, Gal & Farquhar, *Semantic Uncertainty*, ICLR 2023 — https://arxiv.org/abs/2302.09664
- Farquhar et al., *Detecting Hallucinations in LLMs Using Semantic Entropy*, Nature 630:625–630 (2024) — https://www.nature.com/articles/s41586-024-07421-0
- *Semantic Entropy Probes* — https://arxiv.org/abs/2406.15927
- *Hallucination Detection on a Budget: Efficient Bayesian Estimation of Semantic Entropy* — https://arxiv.org/abs/2504.03579
- Ramdas et al., *Game-Theoretic Statistics and Safe Anytime-Valid Inference* — https://arxiv.org/abs/2210.01948
- *Testing for Distribution Shifts with Conditional Conformal Test Martingales* — https://arxiv.org/html/2602.13848
- *PITMonitor: Anytime-Valid Calibration Monitoring* — https://arxiv.org/pdf/2603.13156
- *Prediction-Powered Risk Monitoring for Harmful Distribution Shifts* — https://arxiv.org/html/2602.02229
- *Who Drifted: the System or the Judge? Anytime-Valid Attribution in LLM Evaluation Pipelines* — https://arxiv.org/pdf/2606.15474
- *The 4/δ Bound: Designing Predictable LLM-Verifier Systems* — https://arxiv.org/abs/2512.02080
