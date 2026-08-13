# Sema — Formal Foundations & the Guarantee Map

> Design doc (theory). Requirements: [BRIEF.md §7](./BRIEF.md) — formal class, decidability
> boundaries, guarantee map, "probabilistic under the hood, deterministic at the boundary."
> Primary research inputs: [05-pl-theory-guarantees](./research/05-pl-theory-guarantees.md),
> [09-verification-testing](./research/09-verification-testing.md),
> [04-ai-native-languages](./research/04-ai-native-languages.md); cross-references to the rest of
> the corpus where noted. Status: decided design; surface syntax decided in LANGUAGE.md.
> Code examples are illustrative and follow LANGUAGE.md surface syntax.

---

## 1. Formal class — the founder's question, answered directly

**Q: What is Sema's formal class — Turing completeness, oracle-machine framing, grammar class?**

**A: Sema is exactly Turing-equivalent, and we will never claim otherwise.** A frozen model with
pinned weights, pinned tokenizer, and a seeded sampler is a total computable function
`prompt × seed → tokens`. Consulting a *computable* oracle adds zero computational power: Sema
with models decides exactly the recursively enumerable sets Sema without models decides, and
probabilistic sampling from computable distributions changes nothing (BPP-style arguments lift).
The oracle-machine framing ([LLM-Oracle Machines, arXiv:2406.12213](https://arxiv.org/abs/2406.12213);
analysis in [research/05 §1.2](./research/05-pl-theory-guarantees.md)) is valuable not for power
but for **structure**: it gives Sema a query boundary at which trust, cost, latency, versioning,
and substitutability are accounted — model swaps, mocks, cached replays, and verified re-runs are
*the same program under a different oracle*.

The honest formal statement has **three layers**, each with a different, well-understood class.
Collapsing them is where all "is an LLM-language super-Turing?" confusion comes from
([research/05 §1.1](./research/05-pl-theory-guarantees.md)):

| Layer | Formal class | Decidable? |
|---|---|---|
| **Surface syntax** | PEG reference grammar (deterministic by construction — ordered choice), with a published machine-readable CFG export (EBNF/GBNF) for constrained decoding (§1.1) | Yes — linear-time parsing (packrat) |
| **Static semantics** | Types, effect rows, capture sets, SMT-decidable refinements (QF-EUFLIA fragment) | Yes — by construction |
| **Dynamic semantics, classical core** | Ordinary Turing-complete | No (Rice applies to all extensional properties) |
| **Dynamic semantics, oracle-extended fragment** | Programs denote **sub-probability kernels** over countable value spaces (discrete Giry monad) | Sampling decidable; distribution properties statistical |

### 1.1 Grammar class decision

The **normative reference grammar is a PEG with soft-keyword machinery for construct growth**
(this aligns with [LANGUAGE D1](./LANGUAGE.md) and [TOOLCHAIN §1.1/D8](./TOOLCHAIN.md); per
[research/12](./research/12-syntax-dx.md)) — deterministic by construction via ordered choice,
so every accepted program has exactly one parse. Because grammar-constrained decoding is defined
over context-free grammars, not PEGs
([Flexible & Efficient GCD, ICML 2025](https://openreview.net/forum?id=L6CYAzpO1k)), the
toolchain additionally publishes a **machine-readable CFG export (EBNF/GBNF)** whose language
must **overapproximate** the PEG's. The guarantee is therefore split honestly in two:
GCD makes emitted tokens valid *with respect to the exported CFG* at generation time, and
**syntactic validity of generated Sema is decided by the reference PEG parser as a mandatory
deterministic post-check** — a rejected emission is a typed generation failure, never silently
accepted (this split is now canonical in LANGUAGE §6). PEG ≠ CFG in general (ordered choice; some PEGs have no equivalent CFG), so the
PEG↔export correspondence is not assumed: CI checks agreement of the reference parser, the
tree-sitter grammar, and the CFG export over the shared conformance corpus, with hand-sync as
the accepted maintenance mode ([TOOLCHAIN §6](./TOOLCHAIN.md), which is authoritative on grammar
artifact maintenance; single-sourced co-generation is an open toolchain question, not a current
commitment). This remains a guarantee-map entry — the brief's "harness moves into the language"
thesis applied to the grammar itself — but the D cell it funds is
"masked emission + deterministic parse validation," not "GCD alone."
Two evidence-forced caveats become normative rules (§6.3):
whole-output token masking distorts the model's distribution
([Grammar-Aligned Decoding, NeurIPS 2024](https://arxiv.org/abs/2405.21047)) and reduces
reasoning expressivity ([CRANE, ICML 2025](https://arxiv.org/abs/2502.09061)), so Sema's
generation mode is **two-phase: free reasoning, then constrained emission**.

**Rejected alternatives.** (a) *Claiming super-Turing/oracle-class power* — false for computable
oracles, and marketing on it would be dishonest. (b) *Context-sensitive surface grammar* (e.g.
significant whitespace resolved semantically) — indentation is handled by the standard
lexer-level INDENT/DEDENT tokenization (as in Python), keeping the token-level grammar exportable
as a CFG so GCD masks stay tight. (c) *Ambiguous GLR grammar for flexibility* — kills the
deterministic-parse guarantee that generated-code validity rests on. (d) *Claiming GCD alone as
the validity guarantee* — voided by the PEG/CFG formalism gap; validity is always re-decided by
the reference parser.

### 1.2 Serial decode length is a semantic resource

Fixed-depth transformers without intermediate decoding sit in TC⁰-like classes and cannot even
simulate finite automata; *t* decoded tokens simulate *t* Turing-machine steps
([Merrill & Sabharwal, ICLR 2024](https://openreview.net/pdf?id=CDmerQ37Zs)); a finite
transformer plus unbounded prompting loop is Turing-complete
([arXiv:2411.01992](https://arxiv.org/pdf/2411.01992)). **Design consequence:** a `simulate`
call's token budget is a *semantic* parameter of the oracle query — the runtime treats decode
budgets the way classical runtimes treat stack depth, and the guarantee map's retry-cost
estimates (§3.1 rule 2) are stated relative to a granted budget. Budget exhaustion is a typed
error, not a silent truncation.

---

## 2. Semantics of the probabilistic constructs

### 2.1 Denotational semantics: sub-probability kernels, and why this is (mostly) solved

An LLM oracle emits, at each step, a finitely supported categorical distribution over tokens;
whole generations live on the *countable* set of finite token strings. So a Sema model call
denotes a sub-probability kernel `Prompt → Dist(Token*)` (sub-probability because decode budgets
and unbounded loops permit non-termination), and program composition is Kleisli composition in
the **discrete Giry monad**. The heavy machinery of the modern PPL semantics program
(quasi-Borel spaces, s-finite kernels — [Staton et al., LICS 2016](https://arxiv.org/abs/1601.04943);
[Heunen et al., LICS 2017](https://arxiv.org/abs/1701.02547)) is needed only in two flagged
places: **(a)** continuous embedding scores, if Sema ever *conditions* on or soft-reweights by
cosine similarity (s-finite kernels are the right foundation there), and **(b)** models as
first-class values inside data structures (the quasi-Borel use case). Everything else is
countable discrete probability. Verdict from [research/05 §2.1](./research/05-pl-theory-guarantees.md):
adopt "programs denote sub-probability kernels," cite the lineage, move on.

### 2.2 Two semantics per generative construct, with an adequacy obligation

Every generative construct has **both**:

1. a **distributional semantics** — the kernel it denotes; this is what `monitor` captures,
   what default-on verification (`assure`) samples, and what contracts-as-conditioning refine; and
2. an **operational semantics** — one sample under a pinned oracle and seed; this is what runs.

The spec must state the adequacy relation between them (operational runs are samples from the
denoted kernel), exactly as the Church/Gen/Pyro lineage does
([Gen, PLDI 2019](https://dl.acm.org/doi/10.1145/3314221.3314642);
[Pyro, JMLR 2019](https://arxiv.org/abs/1810.09538)). Three transfers are adopted wholesale
([research/05 §2.2](./research/05-pl-theory-guarantees.md)):

- **Traces are the native runtime object.** Every oracle query, its prompt, sampled answer, seed,
  and score is reified in an addressable execution trace (Gen's decisive abstraction). Replaying
  a trace against pinned oracles = deterministic reproduction; replacing the sampler = mocking;
  scoring a trace = the likelihood `monitor` consumes. The trace store is the semantic runtime
  memory's L2 layer ([research/11](./research/11-semantic-memory.md)).
- **Conditioning = contract enforcement.** `simulate f(...) -> T where C` denotes the posterior
  `P(output | C)`. Sound implementation ladder: SMC steering (provably targets the conditioned
  distribution, [arXiv:2306.03081](https://arxiv.org/abs/2306.03081)) ≻ rejection sampling
  (naive but unbiased) ≻ token masking (biased; forbidden where the distribution is part of the
  contract, §6.3).
- **Effect handlers are the single interception mechanism.** Random choice, model calls, policy,
  mocking, tracing, caching, batching — one mechanism (§2.4).

### 2.3 `semantics()` denotes a pinned judge, not a truth predicate — the load-bearing axiom

Here the brief's sketch ([BRIEF §3.2](./BRIEF.md)) conflicts with the evidence, and we say so
explicitly. The brief reads as if `semantics("no jailbreak content")` evaluates a property of the
world. It cannot, for three stacked reasons ([research/05 §1.4](./research/05-pl-theory-guarantees.md)):
Rice's theorem (extensional program properties undecidable), hallucination inevitability (a
computable LM must disagree with some computable ground truth —
[arXiv:2401.11817](https://arxiv.org/abs/2401.11817); calibration itself forces hallucination —
[Kalai & Vempala, STOC 2024](https://arxiv.org/abs/2311.14648)), and — worse than undecidable —
**ill-posedness**: most NL predicates pick out no unique ground-truth relation at all.

**The evidence-backed alternative, adopted as an axiom:**

> **Axiom J.** `semantics(p)` denotes a **pinned judge** `J = (model hash, prompt template,
> threshold τ, seed policy, calibration-set id, α)`. Relative to J, evaluation is total,
> deterministic-given-seed, and reproducible — trivially decidable. The scientific question
> "does J agree with human intent?" is a *separate, statistical* question, answered by conformal
> calibration (§4) and guarded by `monitor`. **Judge identity is part of the static type;
> changing the judge is a semver-major change to program semantics.**

LANGUAGE §3.3 now mirrors this axiom canonically: `JudgeId` carries the (model hash,
prompt/template hash, decode + seed policy, metric + tier) tuple, and the decision site's
static type carries `(calibration id, τ, α)`.

This also settles the unresolved fuzzy-boolean problem of library implementations
([research/04 §5](./research/04-ai-native-languages.md): booleans as fuzzy word-matches; a graded
value is not a `bool` — [Zadeh 1965](https://doi.org/10.1016/S0019-9958%2865%2990241-X)):
**no implicit coercion of graded truth to `bool` exists in Sema.** Every branch on a semantic
score is a declared decision site naming `(J, τ, α)` or inheriting a module-level declared
default — never a hidden cast.

```sema
# surface per LANGUAGE §5.6 (model bindings) and §5.2 (`semantics` guards)
model no_pii = model("minicheck-770m", rev="sha256:ab12…",
                     role=verifier, calibration="pii-cal-v3")

def ingest(msg: str):
    if semantics("contains no personal identifiers", msg, judge=no_pii, alpha=0.05):
        store(msg)
    else:
        # SemanticsViolation is a typed, catchable value; the failing msg is
        # typed as rejected and cannot flow into store() (§5.3)
        quarantine(msg)
```

### 2.4 Effects and handlers: the semantic spine

`model.invoke`, `model.embed`, `fs.read`, `net.connect`, `proc.spawn`, `code.gen`,
`code.exec`, `db.read`, `db.write`, and `db.schema` are **algebraic effect operations**
([Plotkin & Power 2003](https://doi.org/10.1023/A:1023064908962); handlers per [Plotkin & Pretnar](https://arxiv.org/abs/1312.1399); row-typed as in
[Koka, POPL 2017](https://dl.acm.org/doi/10.1145/3009837.3009872)); `policy` is a handler stack
fixed at a scope boundary, with reachability tracked by Scala-3-style capture checking
([Capturing Types, TOPLAS 2023](https://se.cs.uni-tuebingen.de/publications/boruch2023capturing.pdf)).
One mechanism discharges five requirements ([research/05 §3.3](./research/05-pl-theory-guarantees.md)):

1. **Capability confinement is a type-level theorem.** Code reached from a policed scope cannot
   perform `code.exec` because no `code.exec` handler is in scope and no `code.exec` capability is capturable —
   the brief's "prompt-injected `simulate` output can emit text but nothing it produces can ever
   run" ([BRIEF §3.5](./BRIEF.md)) holds **by construction, statically checkable**, upgrading
   Cortex-style runtime interception ([research/03](./research/03-harness-archaeology.md)) to a
   reachability proof (details in the governance doc; ocap grounding in
   [research/08](./research/08-policy-governance.md)).
2. **Determinism modes are handlers**: record (journal every oracle answer), replay (answer from
   journal — how `ported` translation and verification synthesis become toolchain-deterministic),
   mock, batch (the scheduler collects `model.invoke` operations under delimited continuations).
3. **"Model-free" is a checkable property**: a function typed with effect row `⟨pure⟩` provably
   performs no oracle queries — the deterministic core is a type-enforced sublanguage, not a
   convention.
4. **Session types govern multi-turn protocols**: in plan→critique→revise→verify circuits,
   message *content* is stochastic but message *structure* is not; typing each conversation
   against a multiparty session type ([Honda 1993](https://doi.org/10.1007/3-540-57208-2_35); [Honda et al., POPL 2008](https://doi.org/10.1145/1328438.1328472), journal version [JACM 2016](https://dl.acm.org/doi/10.1145/2827695))
   makes protocol fidelity, progress, and deadlock freedom deterministic compile-time facts,
   subsuming MCP-style tool schemas as degenerate two-party sessions.
5. **Blame boundaries fall out of handler scopes** (§6.4).

**Rejected alternative:** monad-transformer stacks or ad-hoc middleware/interceptor chains
([Liang et al. 1995](https://doi.org/10.1145/199448.199528); library-era interceptor pipelines) — neither yields
static confinement, and Pyro's Poutines already prove handlers cover every interception need
in a shipped probabilistic system.

### 2.5 Graded truth in control flow: threshold-at-decision, not semiring propagation

`~=` and `semantics()` produce graded evidence — **`Sim`** values carrying `(score, judge id,
provenance)`; where evidence travels with its subject the spec writes the pair `(T, Sim)`
(LANGUAGE §3.3; previously written `Scored[T]`, canonicalized as `(T, Sim)`). Two published
options existed for how scores flow: propagate them through the
program algebraically (provenance semirings, [Green et al. 2007](https://doi.org/10.1145/1265530.1265535); as in Scallop,
[PLDI 2023](https://arxiv.org/abs/2304.04812), the most principled published semantics per
[research/04 §2.5](./research/04-ai-native-languages.md)), or force an explicit decision at every
boolean coercion site.

**Decision: threshold-at-decision.** Scores are first-class data and may be inspected, combined,
and logged, but they enter *control flow* only through a declared decision site `(J, τ, α)`.
Rationale: (a) Sema's quantified guarantees are **conformal**, and conformal certificates are
defined at decision points on calibration distributions (§4.1) — a semiring-propagated composite
score has no calibration semantics, so propagating it would manufacture uncalibrated numbers that
*look* principled; (b) embedding similarity is not transitive, so algebraic laws the semiring
presupposes fail for our score sources (§6.2); (c) auditability — every place statistics touches
control flow is greppable. Semiring propagation is retained as a **research track** for the
analytics/query fragment where LOTUS-style relational plans make it meaningful.

**Rejected alternatives:** implicit fuzzy booleans (the library-era failure mode); global
semiring propagation (uncalibratable, laws violated); per-callsite ad-hoc thresholds with no
declared α (unauditable — exactly the "vibes" the brief exists to kill).

---

## 3. THE GUARANTEE MAP

This is the centerpiece. Levels form a lattice (§5.1):

- **D — deterministic**: exact, decidable or runtime-checked by total deterministic code;
  compiler/runtime may rely on it unconditionally.
- **S(α) — statistical, quantified**: finite-sample error bound with a *declared* α, valid under
  a *stated, monitored* assumption (exchangeability with a named calibration set).
- **B — best-effort**: no bound; must be visibly labeled in types, diagnostics, and tooling.
  Best-effort is legal; *silent* best-effort is a compile error.

The three map levels project onto the five-point obligation lattice of §5.1 (canonical with
[LANGUAGE §3.7](./LANGUAGE.md)): D = {`proved`, `checked`}, S = {`statistical(α)`},
B = {`best_effort`}; the fifth point, `unchecked` (a visible typed hole), appears only in the
completeness row and is never a legal release-build status.

| Construct class | Deterministic (D) | Statistical S(α) | Best-effort (B) | Theory footing |
|---|---|---|---|---|
| **Surface syntax / parsing** | Unambiguous PEG membership, linear-time; syntactic validity of *generated* Sema via CFG-export-masked decoding **plus mandatory reference-parser validation** (§1.1) | — | — | [GCD ICML'25](https://openreview.net/forum?id=L6CYAzpO1k); [research/05 §1.3](./research/05-pl-theory-guarantees.md) |
| **Types, effect rows, capture sets** | Type soundness (progress+preservation); "performs no model calls / no `code.exec`" as effect-row facts; session-typed protocol fidelity & deadlock freedom | — | — | [Koka](https://dl.acm.org/doi/10.1145/3009837.3009872); [capture calculus](https://se.cs.uni-tuebingen.de/publications/boruch2023capturing.pdf); [MPST](https://dl.acm.org/doi/10.1145/2827695) |
| **Refinement contracts (shape/range)** | SMT-decidable refinements at compile time; residual runtime checks with blame (gradual) | — | — | [Liquid types, ICFP'14](https://dl.acm.org/doi/10.1145/2628136.2628161); [Gradual C0, POPL'24](https://dl.acm.org/doi/10.1145/3632927) |
| **Semantic contracts / traits on data** | Total, reproducible evaluation under pinned judge J (Axiom J) | Judge-vs-intent agreement: conformal threshold ⇒ false-accept ≤ α under exchangeability | Intent match beyond the calibration distribution | §2.3; [CRC](https://arxiv.org/abs/2208.02814) |
| **`policy` / capabilities** | Confinement of everything downstream: unforgeable capabilities + handler scoping + capture checking — a policed `simulate` output **cannot** execute, statically | — | Policy *content* judged semantically (e.g. "no PII") inherits the `semantics()` row | §2.4; [research/08](./research/08-policy-governance.md) |
| **`semantics()` predicates** | Determinism-given-seed; reproducibility; typed `SemanticsViolation` control flow; ACH-compilation to permanent killed-mutant tests over deterministic code | Calibrated error via conformal / Learn-then-Test on named calibration set; uncertainty gating via semantic-entropy probes | Cold (uncalibrated) predicates; adversarial off-distribution inputs | §2.3, §4.1–4.2; [ACH, FSE'25](https://arxiv.org/html/2501.12862v1) |
| **`~=` semantic equality** | Reflexivity/symmetry by construction; exact-equality fast path; pinned embedder ⇒ reproducible scores; tier-funnel evaluation legal at stated confidence | Threshold τ by conformal risk control ⇒ mis-match rate ≤ α on calibration distribution | Transitivity (provably unavailable, §6.2); cross-domain comparisons | [CRC](https://arxiv.org/abs/2208.02814); [research/11](./research/11-semantic-memory.md) funnel |
| **`simulate` (generative interfaces)** | Output *structure* via constrained decoding (owned engine) or schema-aligned parse+validate (foreign engine); session-typed protocol; capability confinement; results passing a **sound** verifier inherit D (from the verifier alone); termination via the typed retry budget (exhaustion ⇒ typed failure) | Contract satisfaction as posterior conditioning (SMC — sound sampling from the conditioned distribution); conformal output filters; abstention/back-off at coverage 1−α; retry-cost estimate E[retries] ≤ 4/δ with per-site δ from journal statistics (§3.1 rule 2) | Semantic *quality* beyond declared contracts | §2.2, §4.3; [4/δ bound](https://arxiv.org/abs/2512.02080); [Apple FM precedent](https://developer.apple.com/documentation/FoundationModels/generating-swift-data-structures-with-guided-generation); [BAML SAP](https://boundaryml.com/blog/schema-aligned-parsing) |
| **Verification (default-on `assure`)** | Suite determinism via record/replay; every red is a real, replayable counterexample; incremental soundness via contract-keyed query memos; mutation-score *measurement* | Pass-rate bounds on the tested distribution (binomial/Hoeffding); green gated on mutation adequacy (proxy for real-fault detection at 73% coupling) | "No bugs remain" (Rice); oracle correctness for NL-specified behavior | [research/09 §2, §7](./research/09-verification-testing.md); [Just et al., FSE'14](https://homes.cs.washington.edu/~rjust/publ/mutants_real_faults_fse_2014.pdf); [EvalPlus](https://arxiv.org/abs/2305.01210) |
| **`monitor` (distribution tracking)** | Alarm/act semantics; O(1) sketch updates; reference profile as versioned artifact | **Anytime-valid** drift detection: false-alarm probability over an *unbounded* horizon ≤ α (conformal e-processes, Ville's inequality); changepoint localization | Root-cause attribution; "drift is harmful" without labels (partial: harmful-shift filters) | [Ramdas et al.](https://arxiv.org/abs/2210.01948); [research/10](./research/10-self-healing-drift.md); [research/05 §4.3](./research/05-pl-theory-guarantees.md) |
| **Completeness (anti-laziness)** | No reachable holes/`todo` in release; degenerate-body lints (constant return, ignored params, swallowed errors); all obligations discharged **or explicitly visible** in the gradual lattice; plan steps = postcondition memos | Behavioral completeness bounded by mutation adequacy on tested distribution | Extensional "implements full intent" (Rice) | [research/09 §6](./research/09-verification-testing.md); [typed holes](https://downloads.haskell.org/ghc/latest/docs/users_guide/exts/typed_holes.html) |
| **Self-healing (`heal`)** | Governance of the *act*: policy-confined repair capability, full trace, typed audit record; a patch activates only after re-passing every D gate the original code faced; typed repair budget guarantees termination (exhaustion ⇒ escalation) | Repair success rate measurable; expected repair cost estimable per site (4/δ-class cost model, §3.1 rule 2) | Repair *quality* beyond re-verified properties | §5.2; [research/10](./research/10-self-healing-drift.md) gauntlet |
| **`ported` (translation) / `native` (binding)** | Toolchain determinism via record/replay (pinned oracle + cached trace in lockfile); type-constrained decoding ⇒ generated code well-typed by construction; equivalence w.r.t. a sound checker where one exists (differential tests, translation validation) | Semantic-equivalence confidence on tested behaviors | Full behavioral equivalence (undecidable) | [Type-constrained decoding, PLDI'25](https://arxiv.org/abs/2504.09246); [research/07](./research/07-interop.md) |

**Reading of the map — the design thesis in one sentence:** *every construct has a nonempty D
column.* No Sema construct is purely statistical; each wraps its stochastic interior in at least
one deterministic shell (structure, protocol, capability, reproducibility), adds a quantified
statistical layer wherever a calibration distribution exists, and labels the best-effort residue
instead of implying it away. The gap matrix in
[research/04 §5](./research/04-ai-native-languages.md) confirms no surveyed system fills more
than one row of this table; the table *is* the product.

### 3.1 Coupling rules that make the map load-bearing (not decorative)

1. **Monitor-or-decay.** A `statistical(α)` obligation is valid only under exchangeability with
   its calibration set — an assumption about the *future*. Language rule: every S(α) cell
   **requires an active anytime-valid `monitor` on its input stream; if the monitor alarms or is
   absent, the obligation decays to B at the type level** and downstream code typed against S(α)
   gets a diagnostic. `monitor` is infrastructure guarding every other statistical construct, not
   a feature ([research/05 §4.3](./research/05-pl-theory-guarantees.md)).
2. **Verifier inheritance (typing rule).** The guarantee level of a generative result equals the
   strongest **sound** check applied to it: total deterministic contract ⇒ D; SMT-discharged
   refinement ⇒ D (modulo solver); conformal filter ⇒ S(α); LLM-judge-only ⇒ B. There is **no
   laundering a statistical judge into a deterministic guarantee by iteration** (§6.5).
   Termination of verifier-gated retry is guaranteed **only by the typed budget** — exhaustion
   is a typed failure (`SimulationFailed`/escalation), never a hang. The classical bound
   E[retries] ≤ 4/δ under per-attempt success probability ≥ δ
   ([arXiv:2512.02080](https://arxiv.org/abs/2512.02080)) is adopted as a **cost model, not a
   guarantee**: δ is site-specific, unmeasured a priori, drifts, and can be arbitrarily near
   zero (sound-but-incomplete verifier × hard contract × weak model) — an expectation
   parameterized by an unknown near-zero δ bounds nothing. The runtime therefore *estimates* δ
   per site from journal statistics, monitors it like any other S-class quantity, and surfaces
   low-δ sites in `sema top` and amber verdicts; D-ness of accepted results comes from the
   sound verifier alone.
3. **Two-tier verdict doctrine** (from harness evidence,
   [research/03](./research/03-harness-archaeology.md)): D verdicts may block silently; S(α) and
   B verdicts must *escalate* (raise typed violation, log, feed monitor) and may never silently
   block or silently pass.
4. **Accretion of determinism.** The verification budget allocator prefers converting S/B
   findings into permanent D artifacts (replayable counterexamples, killed mutants, regression
   properties) over re-spending statistical cycles — a Sema codebase's guarantee profile hardens
   monotonically ([research/09 §7.2](./research/09-verification-testing.md)).

---

## 4. Statistical machinery: what S(α) concretely means

### 4.1 Conformal calibration for thresholds and judges

Split conformal prediction gives finite-sample, distribution-free coverage under one assumption —
exchangeability of calibration and deployment data
([Angelopoulos & Bates](https://arxiv.org/abs/2107.07511)). Sema standardizes on:

- **Conformal risk control / Learn-then-Test** ([arXiv:2208.02814](https://arxiv.org/abs/2208.02814),
  [arXiv:2110.01052](https://arxiv.org/abs/2110.01052)) to select `~=` thresholds τ and judge
  thresholds with a certificate "false-accept ≤ α on this calibration distribution" — this is
  the answer to the open question of where τ comes from
  ([Vovk et al. 2005](https://doi.org/10.1007/b106715); [Papadopoulos et al. 2002](https://doi.org/10.1007/3-540-36755-1_29)).
- **Conformal factuality-style back-off** ([Mohri & Hashimoto, ICML 2024](https://proceedings.mlr.press/v235/mohri24a.html))
  as the semantics of `simulate` abstention: trade specificity for correctness ≥ 1−α.
- A **calibration certificate** as a first-class compiled artifact:
  `Cert = (judge J, calib-set id+hash, τ, α, n, assumption=exchangeability, monitor-id)`.
  Certificates version into the build; cache keys include them
  ([research/09 §7.3](./research/09-verification-testing.md)).

Marginal coverage can miscalibrate per-prompt; prompt-conditional refinements
([arXiv:2604.13991](https://arxiv.org/html/2604.13991v1)) are tracked but not required for v1
(open question Q5).

**Calibration-set provenance — the honesty clause.** Every S(α) certificate stands on a named,
labeled calibration set *exchangeable with the deployment stream*. That assumption is exactly
the one conformal prediction cannot relax, and a generic calibration set shipped with the
prelude cannot be exchangeable with an arbitrary user domain. Normative consequences:

- **`best_effort` is the honest default for stock judges.** A judge without a calibration set
  whose documented domain covers the deployment stream types as `best_effort` — the flagship
  S(α) annotations are *earned, not ambient*. Doc examples elsewhere in the corpus that show
  S(α) via a "calibrated default judge" are to be read under this clause — now stated
  canonically in LANGUAGE §3.3 (default-judge honesty).
- **S(α) is reached through a `sema calibrate` workflow** (spec owed to TOOLCHAIN): minimum
  calibration-set size n per requested α, a labeling protocol producing the set's id+hash, and
  domain-shift diagnostics run against the site's deployment monitor before the certificate is
  issued. The authoring burden is real and deliberately visible — it is the price of the bound.
- **The prelude ships calibration sets only for narrow, well-scoped predicates** (e.g. PII
  detection, SQL-DDL classification) with documented domain applicability; nothing broader.

Governance of who ships and maintains these sets remains open (Q8), but the typing default
above does not wait for it.

### 4.2 Uncertainty as a field, judges as protocols

- Every generative value carries an optional **uncertainty field** (semantic-entropy probe read
  from hidden states at near-zero cost — AUROC 0.7–0.95,
  [arXiv:2406.15927](https://arxiv.org/abs/2406.15927); full semantic entropy,
  [Farquhar et al., Nature 2024](https://www.nature.com/articles/s41586-024-07421-0), as the
  escalation tier). `try/with semantics(...)` may branch on it; it is the principled self-healing
  and escalation trigger, feasible on-device where k-sample entropy is not.
- **A single raw LLM-judge call is banned as construct semantics.** Judges exhibit reliability
  without validity — position/verbosity/self-preference biases, order-flip verdicts
  ([arXiv:2606.19544](https://arxiv.org/html/2606.19544)). `semantics()` therefore specifies a
  *protocol*: calibrated small verifier (MiniCheck-class, GPT-4-level checking at ~400× lower
  cost, [arXiv:2404.10774](https://arxiv.org/abs/2404.10774)) → self-consistency k-vote →
  symmetrized/ensembled judge, escalation chosen by uncertainty and policy
  ([research/09 §5](./research/09-verification-testing.md)).

### 4.3 `monitor`: anytime-valid, or it is theater

Fixed-sample tests re-applied to a stream false-alarm with probability → 1. `monitor`'s runtime
half is therefore a **conformal test martingale / e-process**: by Ville's inequality, if the
compiled-in reference distribution still holds, the probability the monitor *ever* falsely alarms
over an unbounded horizon is ≤ α ([Ramdas et al.](https://arxiv.org/abs/2210.01948);
[research/05 §4.3](./research/05-pl-theory-guarantees.md)). The compile-time half is estimation:
the verify engine's sampling harness captures a reference profile as a compiled prior (mergeable sketches, O(1) updates —
[research/10](./research/10-self-healing-drift.md), [research/11](./research/11-semantic-memory.md))
as a versioned artifact. Production burn-in promotes that prior into the armed runtime null;
before burn-in, a mismatch is a deployment-warning signal, not a `heal`/`degrade` trigger.
Verdicts are three-valued `{conforming, drifted, undecided}` (LTL3
honesty, [research/10](./research/10-self-healing-drift.md)); `undecided` is first-class, and the
default drift action is warn/degrade — `heal` is reserved for `simulate`-style sites whose
descriptors are the patchable surface.

**Rejected alternative:** sliding-window KS/PSI tests with per-window p-values (the ML-ops
default, e.g. Evidently) — no false-alarm control over time, hence no honest language-level
guarantee; they may exist as diagnostics, never as the construct's semantics.

---

## 5. Soundness definitions usable in the compiler

### 5.1 The obligation lattice — gradual verification extended with a statistical point

Sema's unifying metatheory is **gradual verification** (gradual typing originates with
[Siek & Taha 2006](https://jsiek.github.io/home/siek06gradual.pdf))
([Bader/Aldrich/Tanter, VMCAI 2018](http://www.cs.cmu.edu/~aldrich/papers/vmcai2018-gradual-verification.pdf);
sound & practical in [Gradual C0, POPL 2024](https://dl.acm.org/doi/10.1145/3632927)), extended
with new lattice points. The lattice below is **canonical and shared verbatim with
[LANGUAGE §3.7](./LANGUAGE.md)**; every assertion/obligation has a status:

```
proved  ⊐  checked  ⊐  statistical(α)  ⊐  best_effort  ⊐  unchecked
```

- `proved` — discharged statically (types, effects, capture sets, SMT refinements).
- `checked` — discharged by a total deterministic runtime check inserted by the compiler.
- `statistical(α)` — discharged by a calibrated statistical check carrying a certificate (§4.1)
  and a live monitor (coupling rule 1); `statistical(α) ⊓ statistical(α′)` on independent checks
  composes by union bound unless a joint calibration exists.
- `best_effort` — evaluated but unbounded: visible, labeled, unenforced.
- `unchecked` — a visible typed hole; nothing was evaluated. Distinct from `best_effort` so the
  completeness row (§3) can require "no reachable `unchecked` in release" without conflating
  holes with unbounded-but-evaluated checks. `unchecked` plays the role of gradual
  verification's imprecise `?` formula.

(Map projection: D = {`proved`, `checked`}, S = {`statistical(α)`}, B = {`best_effort`};
`unchecked` is below B and never legal in a release build. Earlier drafts of this doc used
`advisory` for the B point; `best_effort` is the single canonical name.)

**Boundary insertion & blame:** when a value flows from a weaker region into a stronger one, the
compiler must insert the strongest available check to bridge the gap — a runtime deterministic
check into `checked`, a conformal check into `statistical(α)` — and the inserted check carries a
blame label naming the generative call at fault (Findler–Felleisen monitors;
correct-blame criterion of [Dimoulas et al., POPL 2011](https://www2.ccs.neu.edu/racket/pubs/popl11-dfff.pdf)).
No published metatheory has the `statistical(α)` point; the soundness and blame theorems for it
are **Sema's publishable PL contribution and a committed workstream** (Open question Q1).

### 5.2 What a "semantic type error" means, formally

> **Definition (semantic type error).** Let `ℓ(e)` be the inferred obligation status of
> expression `e` for property φ, and let a context hole require `ℓ_req` for φ. It is a
> **semantic type error** iff `ℓ(e) ⊏ ℓ_req` and no compiler-insertable coercion exists that
> soundly discharges the gap — i.e. φ has no total deterministic runtime check (to reach
> `checked`) and no declared judge-with-certificate (to reach `statistical(α)`).

Concrete instances the compiler rejects at compile time:

- an **uncalibrated** `semantics(p)` (no `(J, τ, α)` and no module default) used to guard a
  region typed `statistical(α)` or stronger — it types as `best_effort` and cannot guard;
- a `simulate` output flowing into a `code.exec`/`proc.spawn`/SQL sink without passing a check that
  endorses it — the value is typed unexecutable data (capability/taint construction, §2.4;
  [research/08](./research/08-policy-governance.md));
- branching on a raw similarity score with no decision site (`(J, τ, α)`) in scope (§2.5);
- a `statistical(α)` obligation whose declared monitor is absent or alarmed (monitor-or-decay),
  used where `statistical(α)` is required;
- a reachable typed hole or degenerate body in a release build (completeness row).

And the runtime counterpart:

> **Definition (SemanticsViolation).** When a `checked` or `statistical(α)` obligation fails at
> runtime, the offending value is re-typed into a failure summand (`T | SemanticsViolation` —
> a sum, not an exception convention), carrying `(property, judge/check id, score vs τ, blame
> label, trace ref, counterexample)`. Failed values cannot flow into non-handling code — the
> contract *blocks*, inverting the advisory decorator-style contract that records failure but runs
> anyway ([research/04 §5](./research/04-ai-native-languages.md)); the enforced original is
> [Meyer 1992](https://doi.org/10.1109/2.161279), blame per [Findler & Felleisen 2002](https://doi.org/10.1145/583852.581484).

LANGUAGE §5.2/§5.20 now state this re-typing canonically: the failure summand is what the
generalized `expect`/`except` construct scrutinizes, with blame- and trust-preserving
propagation.

Diagnostics for both are structured, machine-consumable data (failing span, expected obligation,
evidence, suggested-fix schema) — simultaneously the LSP payload, the self-healing input, and the
LLM-consumable spec surface ([research/03](./research/03-harness-archaeology.md),
[research/12](./research/12-syntax-dx.md)).

### 5.3 Verifier soundness, formally, and what `assure` verdicts may claim

A verifier V for property φ is **sound** iff V-accepts ⇒ φ; **complete** iff φ ⇒ V-accepts. The
generate-and-verify pattern inherits its guarantee entirely from the verifier: with sound V, an
accepted generative output satisfies φ *deterministically regardless of model error rate*;
incompleteness costs retries, never soundness ([research/05 §4.4](./research/05-pl-theory-guarantees.md)).

For default-on verification (`assure`, LANGUAGE §5.7), honesty is enforced by construction
([research/09](./research/09-verification-testing.md)):

- **Red is always real**: every failure is a replayable, deterministic counterexample (record/
  replay execution) — reds are permanent regression obligations that never expire.
- **Green requires adequacy, not coverage.** Here the brief's "coverage-driven" (§3.4) conflicts
  with evidence: weak-but-covering suites systematically launder wrong LLM code (EvalPlus:
  HumanEval+'s 80× more tests reduce measured pass@k by up to 19.3–28.9%, relative,
  [arXiv:2305.01210](https://arxiv.org/abs/2305.01210)). Green therefore gates on **mutation
  score** (mutants couple to 73% of real faults,
  [Just et al., FSE 2014](https://homes.cs.washington.edu/~rjust/publ/mutants_real_faults_fse_2014.pdf)),
  affordable via Google-style sampled diff-based mutants; primary synthesized artifact is
  **properties + generators** (~50× mutant-kill density vs unit tests,
  [OOPSLA 2025](https://dl.acm.org/doi/10.1145/3764068)).
- **Amber is first-class**: "inadequate evidence" is a legal compiler verdict; there is no path
  from weak evidence to green.
- **Every LLM-produced verification artifact is filter-wrapped** (Assured-LLMSE invariant:
  builds, passes ×N, kills its mutant / adds coverage — the discipline behind Meta's 73%
  acceptance, [TestGen-LLM](https://arxiv.org/abs/2402.09171), [ACH](https://arxiv.org/html/2501.12862v1)).
- PAC-style claims are confined to exactly two places: pass-rate bounds on the *tested input
  distribution* (binomial/Hoeffding), and Learn-then-Test certificates for selected
  thresholds/configs. Nothing is ever claimed about untested regions (Rice).

```sema
# surface per LANGUAGE §5.7 (verification default-on; module `assure` grade or @assure)
@assure(silver)
def parse_duration(s: str) -> Duration:
    require len(s) > 0
    ensure result.seconds >= 0
    # compiler synthesizes properties+generators; green iff mutation score
    # >= module threshold; verdict ∈ {red(counterexample), amber, green(score)}
    ...
```

### 5.4 Semantic-hash cache soundness (why incremental verification is sound, not just fast)

Every verdict is a Salsa-style query memo `verify(fn_semhash, contract_env_hash,
verifier_version, budget_class) → Verdict` with red-green revalidation and early cutoff
([research/09 §3.2, §7.3](./research/09-verification-testing.md)). Soundness condition:
**contracts are part of a function's public type**, so they act as cache firewalls — a body edit
preserving the callee's contract provably cannot change any caller's verification obligations,
which is the precise content of the brief's "unchanged paths are not re-tested" (§3.4).
Statistical memos carry provenance `(model id, calibration set, τ, n)` and dirty on any component
change; model-version bumps are durability events, not full flushes.

---

## 6. The determinism envelope

How "probabilistic under the hood, deterministic at the boundary" is actually achieved — five
mechanisms, each with a stated scope.

### 6.1 Pinning: the oracle as a total function

`model_id = (weights hash, tokenizer hash, runtime config, sampler, seed policy)` — AION's
artifact discipline ([research/02](./research/02-aion-os.md)), no floating "latest" refs, ever.
Under a pinned model_id and seed, every oracle query is a total computable function; program
runs are exactly reproducible **provided the answering oracle is the pinned one** — which the
scheduler can violate (§6.2, tier substitution). This is the foundation everything else stands
on.

### 6.2 What pinning does NOT buy (stated to prevent overclaiming)

- Pinning makes evaluation *reproducible*, not *correct*: agreement with intent stays S(α)/B.
- `~=` under a pinned embedder is reproducible and reflexive/symmetric by construction, but
  **transitivity is provably unavailable** (similarity is not an equivalence relation): `~=` can
  never be typed as `Eq`, never key a hash map, never drive dedup without an explicit tolerance
  design. The type system enforces this (`~=` lives on the `Semantic` trait — LANGUAGE §3.9 — which
  states no transitivity laws and is disjoint from `Eq`).
- Determinism across *model upgrades* does not exist; upgrades are semver-major semantic changes
  surfaced by the toolchain (Axiom J).
- **Scheduler tier substitution is a semantic event, not an ops detail.** RUNTIME's degradation
  ladder ([RUNTIME §4.2](./RUNTIME.md): Tier-M `~=` degrades to Tier-S under load) and the
  RT-8 evaluation funnel change *which judge answers* — and Axiom J puts judge identity,
  including embedder tier, in the static type with per-tier calibration certificates (RT-7).
  A provenance note is not enough. Normative rule: at a **calibrated decision site**, either
  (a) the site pins its tier, in which case degradation surfaces as the typed
  `BudgetExceeded`/queue path and substitution never happens, or (b) the obligation **decays,
  via the monitor-or-decay machinery (§3.1), to the answering tier's certificate — or to
  `best_effort` if none exists** — and the substitution is journaled as a typed event. The
  funnel's "answer from any tier meeting the requested confidence" is legal only where the
  per-tier certificates make that confidence claim well-defined. Consequently the §6.1
  reproducibility claim holds only when the answering tier is pinned, or journaled and replayed
  (§6.3 regime 2 replays the journaled tier, never re-runs the ladder).

### 6.3 Two determinism regimes

1. **Toolchain regime (compile time).** All LLM-assisted compiler stages (`ported` translation,
   verification synthesis, descriptor optimization) run under **record/replay handlers**: first
   execution journals every oracle answer content-addressed into the lockfile; every subsequent
   build replays. Builds are bit-reproducible; CI never queries a model unless an input hash
   changed. DSPy-style optimization of descriptors/demos/thresholds is allowed *inside* this
   regime — it emits deterministic versioned artifacts
   ([research/04 §6.5](./research/04-ai-native-languages.md)).
2. **Runtime regime (deployment).** Fresh sampling under pinned model_id + journaled seeds; the
   hash-chained execution journal makes any production run replayable after the fact — the
   journal records the *answering* oracle identity including tier, and replay answers from the
   journal rather than re-running the scheduler's degradation ladder, so load-dependent tier
   substitution (§6.2) never breaks replay (the
   forensic substrate for healing and `monitor`,
   [research/02](./research/02-aion-os.md), [research/10](./research/10-self-healing-drift.md)).
   Constrained emission is **two-phase** (reason freely, emit constrained — CRANE), and where a
   construct's *distribution* is part of its contract (`monitor`ed functions, `simulate ... where`),
   sampling must be distribution-preserving (grammar-aligned or SMC-conditioned), because biased
   masking would make the compiled reference profile a lie
   ([GAD, NeurIPS 2024](https://arxiv.org/abs/2405.21047); §2.2).

### 6.4 Verification gates and blame: the boundary itself

The boundary of the envelope is a **gate**: values exit generative regions only through the
strongest applicable check (verifier-inheritance rule §3.1), atomically — an artifact that fails
its gate *never existed* as far as downstream code is concerned (the SWE-agent lint-gate
generalization, [research/03](./research/03-harness-archaeology.md)). Every gate carries a blame
label; correct blame (complete monitoring, [Dimoulas et al.](https://www2.ccs.neu.edu/racket/pubs/popl11-dfff.pdf))
routes three things: the diagnostic, the self-healing target (repair the blamed party, not the
innocent transformer downstream), and cache invalidation (only the blamed party's memos dirty).
Self-healing itself lives inside the envelope: a patch is a candidate typed value that must
re-pass every D gate the original code faced, plus the replayed failing trace, before canary
activation — the model proposes, the deterministic gauntlet disposes; LLM self-assessment is
banned from the acceptance path (intrinsic self-repair evidence:
[arXiv:2306.09896](https://arxiv.org/abs/2306.09896), [arXiv:2310.01798](https://arxiv.org/abs/2310.01798);
loop design in [research/10](./research/10-self-healing-drift.md)).

### 6.5 The no-laundering theorem (informal statement, normative force)

> No composition of unsound checks yields a sound check: iterating an LLM judge, majority-voting
> it, or retrying against it produces at best a *different* statistical verdict, never a
> deterministic one. Upgrades across the lattice happen **only** through sound verifiers
> (types, total checks, SMT, executed tests) or calibrated conformal procedures (to S(α), with
> certificate).

This single sentence is the type-system's enforcement target and the cultural line the language
draws against the harness era's "retry until green."

---

## 7. Impossibility results and their design consequences

| # | Result | Consequence baked into the design |
|---|---|---|
| 1 | **Rice's theorem** — nontrivial extensional properties undecidable | `assure` never claims "no bugs remain"; completeness checking claims syntactic + adequacy-bounded layers only; `ported` never claims full behavioral equivalence |
| 2 | **Hallucination inevitability** ([arXiv:2401.11817](https://arxiv.org/abs/2401.11817); [STOC 2024](https://arxiv.org/abs/2311.14648); [No-Free-Lunch](https://arxiv.org/abs/2410.19217)) | No LLM judge is a decision procedure. Guarantees come from *restricting the class* — pinned judges, calibration sets, conformal thresholds, sound verifiers. NFL's positive half (finite-VC restriction restores learnability) is exactly why contracts and pinned judges work |
| 3 | **Ill-posedness of NL predicates** — no unique ground-truth relation exists | Axiom J: `semantics()` denotes a pinned judge; judge identity is in the type; "decidability" is recovered relative to J, agreement-with-intent moves to S(α) |
| 4 | **Similarity is not an equivalence** | `~=` lives on the `Semantic` trait (LANGUAGE §3.9), not `Eq`; no transitivity, no hashing, no implicit dedup (§6.2) |
| 5 | **Constrained decoding distorts distributions & reasoning** ([GAD](https://arxiv.org/abs/2405.21047); [CRANE](https://arxiv.org/abs/2502.09061)) | Two-phase generation is normative; distribution-preserving sampling mandatory wherever the distribution is part of the contract |
| 6 | **Judges: reliability without validity** ([arXiv:2606.19544](https://arxiv.org/html/2606.19544)) | Raw single-judge calls banned as construct semantics; protocols (calibrated verifier → k-vote → ensemble) only |
| 7 | **Weak tests launder wrong code** ([EvalPlus](https://arxiv.org/abs/2305.01210)) | `assure` green gates on mutation adequacy; amber verdict exists; coverage is a diagnostic, never a gate |
| 8 | **Fixed-sample tests on streams always false-alarm** | `monitor` is anytime-valid (e-process) or it is not a guarantee; window-based p-value drift tests demoted to diagnostics |
| 9 | **Exchangeability breaks under feedback** — self-healing shifts the distribution its own monitors watch | Monitor-or-decay rule; healing events are changepoints that trigger recalibration; the metatheory here is genuinely open (Q2) |
| 10 | **Fixed-depth transformers are TC⁰-limited; power scales with serial decode** ([ICLR 2024](https://openreview.net/pdf?id=CDmerQ37Zs)) | Token budgets are semantic parameters; budget exhaustion is a typed error; reliability claims are stated relative to granted budgets |
| 11 | **No super-Turing power from computable oracles** | The spec states Turing-equivalence up front; Sema's value claim is guarantee *structure*, not machine class |

Where the brief conflicts with these results, the resolution is recorded above: §3.2's implied
truth-predicates → Axiom J (result 3); §3.4's "coverage-driven" → mutation adequacy (result 7);
§3.6's drift guarantee is *achievable* but only in the anytime-valid formulation (result 8).

---

## 8. Decision record

| # | Decision | Rationale / evidence | Rejected alternatives |
|---|---|---|---|
| T1 | Three-layer formal class; state exact Turing-equivalence; never claim oracle super-power | Computable-oracle deflation ([research/05 §1.2](./research/05-pl-theory-guarantees.md)) | Marketing on "beyond-Turing"; single collapsed formal class |
| T2 | PEG reference grammar (normative, per LANGUAGE D1/TOOLCHAIN D8) + published machine-readable CFG export (EBNF/GBNF) for decode masks; corpus-CI agreement check; generated output re-validated by the reference parser; two-phase constrained generation | GCD is defined over CFGs ([ICML'25](https://openreview.net/forum?id=L6CYAzpO1k)); PEG ≠ CFG in general, so masks constrain and the parser decides; CRANE/GAD caveats; now canonical in LANGUAGE §6 | GLR/ambiguous grammar; whole-output token masking; treating GCD masks alone as the validity guarantee |
| T3 | **Axiom J**: `semantics()` = pinned judge `(model hash, prompt, τ, seed policy, calib id, α)`; judge identity in the static type; judge change = semver-major | Ill-posedness + hallucination inevitability (§1.4 of [research/05](./research/05-pl-theory-guarantees.md)) | NL predicates as truth-valued; runtime-configurable judges outside the type |
| T4 | Denotational semantics: sub-probability kernels in the discrete Giry monad; dual (distributional + operational) semantics with adequacy; traces first-class | PPL lineage solved this ([Staton](https://arxiv.org/abs/1601.04943), [Gen](https://dl.acm.org/doi/10.1145/3314221.3314642)) | Inventing bespoke semantics; quasi-Borel machinery everywhere (only needed at two flagged points) |
| T5 | Gradual verification extended with `statistical(α)`: canonical lattice `proved ⊐ checked ⊐ statistical(α) ⊐ best_effort ⊐ unchecked` (shared with LANGUAGE §3.7), blame-sound boundary insertion | Only published frame for mixed obligations ([Gradual C0](https://dl.acm.org/doi/10.1145/3632927)); the statistical point is Sema's PL contribution | Full dependent types (hostile to generated/partial code); pure dynamic contracts; two disconnected systems (static + ML-ops) |
| T6 | Effects-and-handlers spine: model/exec/fs/net as effect operations; `policy` = handler stack + capture checking; record/replay/mock/batch as handlers; session types for multi-turn protocols | One mechanism ⊨ five brief requirements ([research/05 §3.3–3.4](./research/05-pl-theory-guarantees.md)); Pyro proves it in production | Middleware/interceptor chains (the library-era failure); monad transformer stacks; dynamic-only policy brokering |
| T7 | Verifier-inheritance typing rule + no-laundering norm; typed retry budgets guarantee termination; E[retries] ≤ 4/δ demoted to a per-site cost model with journal-estimated, monitored δ | [research/05 §4.4](./research/05-pl-theory-guarantees.md); [4/δ](https://arxiv.org/abs/2512.02080) | Treating judge-approved outputs as verified; unbounded retry loops (DSPy `Assert` deprecation, [research/04 §2.3](./research/04-ai-native-languages.md)); presenting 4/δ with unknown δ as a termination guarantee |
| T8 | Graded truth: threshold-at-decision with first-class `Sim` evidence (`(T, Sim)` pairing); declared `(J, τ, α)` at every boolean coercion; semiring propagation deferred to a research track | Conformal certificates live at decision points; similarity laws fail; auditability | Implicit fuzzy bool (the library-era anti-pattern); Scallop-style global semiring propagation for v1 |
| T9 | S(α) via conformal risk control / Learn-then-Test with first-class calibration certificates; uncertainty probes as an optional field on generative values | Finite-sample distribution-free bounds ([CRC](https://arxiv.org/abs/2208.02814)); on-device probes ([arXiv:2406.15927](https://arxiv.org/abs/2406.15927)) | Softmax-confidence heuristics; uncalibrated thresholds; cloud-scale ensembles as the default |
| T10 | `monitor` = compile-time sketch profile + runtime conformal e-process; three-valued verdicts; **monitor-or-decay** coupling rule | Only anytime-valid tests give unbounded-horizon false-alarm ≤ α ([Ramdas](https://arxiv.org/abs/2210.01948)); LOTUS shows gold-relative bounds work in practice ([research/04 §2.4](./research/04-ai-native-languages.md)) | Windowed p-value drift tests as semantics; monitors as optional observability |
| T11 | Default-on verification (`assure`; the brief's `testable` retired — LANGUAGE D6): properties+generators primary, mutation-adequacy-gated green, three-valued verdict, Assured-LLMSE filter invariant, contracts-in-the-type as cache firewalls | 50× mutant-kill density ([OOPSLA'25](https://dl.acm.org/doi/10.1145/3764068)); EvalPlus laundering; Salsa red-green ([research/09](./research/09-verification-testing.md)) | Coverage-gated green (brief's sketch — overridden by evidence); LLM-written unit tests as primary artifact |
| T12 | Semantic type error + `SemanticsViolation` as a blocking sum type with blame; structured machine-consumable diagnostics | Contract-that-never-blocks failure mode ([research/04 §5](./research/04-ai-native-languages.md)); enforced contracts as originated ([Meyer 1992](https://doi.org/10.1109/2.161279); [Findler & Felleisen 2002](https://doi.org/10.1145/583852.581484)); correct blame ([POPL'11](https://www2.ccs.neu.edu/racket/pubs/popl11-dfff.pdf)) | Advisory contracts; string exceptions; blame-free checks |
| T13 | Determinism envelope: pinned model_ids, dual regime (record/replay toolchain; seeded+journaled runtime), atomic gates, governed healing gauntlet | AION artifact discipline ([research/02](./research/02-aion-os.md)); self-repair evidence ([research/10](./research/10-self-healing-drift.md)) | On-the-fly compile-time codegen; floating model refs; heal-in-place without gates |

---

## 9. Open questions

- **Q1 — Metatheory of `statistical(α)` in the gradual lattice.** No published soundness/blame
  theorems exist for a gradual-verification lattice with a statistical point. Committed
  workstream; candidate base: Gradual C0 semantics + conformal risk control. Includes the
  composition rule for chained S(α) obligations (union bound vs joint calibration).
- **Q2 — Conformal validity under feedback loops.** Self-healing and adaptive behavior shift the
  deployment distribution that calibration certificates and monitors assume; 2026 literature
  (drift attribution between system and judge,
  [arXiv:2606.15474](https://arxiv.org/pdf/2606.15474)) is nascent. Interim rule: healing events
  are declared changepoints forcing recalibration; a real theory is needed.
- **Q3 — Nonconformity scores for `monitor` over structured/generative outputs.** Which score
  over embedding space (and which embedding model, versioned how) is right for compile-time
  distribution capture is an open design choice, not settled science; interacts with the
  reference-free trajectory-evaluation problem.
- **Q4 — Reasoning cost of constrained emission with 2026 models.** How much of the
  CRANE/format-restriction degradation persists under two-phase emission needs a fresh in-house
  benchmark before LANGUAGE.md freezes `simulate`'s default emission mode.
- **Q5 — Prompt-conditional coverage on-device.** Marginal conformal coverage can miscalibrate
  per-prompt; whether conditional variants are affordable at on-device calibration budgets is
  unresolved.
- **Q6 — Effect-operation vocabulary.** The LMPL/SPLASH 2025 "Programming LLMs with Algebraic
  Effects" paper could not be extracted ([research/05 §3.3](./research/05-pl-theory-guarantees.md));
  read it before freezing the effect operation set.
- **Q7 — Mutation-gate thresholds.** The concrete mutation-score threshold and mutant-sampling
  policy per assurance grade (bronze/silver/gold) needs empirical tuning against compile-latency
  budgets ([research/09](./research/09-verification-testing.md) open item).
- **Q8 — Calibration governance.** Who ships calibration sets and FPR/FNR estimates for
  on-device verifier models, and how they version into cache keys without stampedes — shared
  with the toolchain and governance docs. (The typing default is already fixed by §4.1's
  honesty clause: no domain-applicable set ⇒ `best_effort`.)
