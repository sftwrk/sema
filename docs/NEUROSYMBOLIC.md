# Sema is neurosymbolic by construction

> **A general-purpose programming language where statistical (neural) inference
> and formal (symbolic) reasoning are designed as native peers** — not a logic DSL
> with neural predicates bolted on, and not an ordinary language with a model
> called through a library, but one language in which "ask a model" and "prove a
> property" are equally first-class.

## The claim, stated honestly

Neurosymbolic AI — combining learned, statistical inference with explicit,
symbolic reasoning — is an established field, and there are already neurosymbolic
*languages*. We are careful not to overclaim:

- **Scallop** ([PLDI 2023](https://www.cis.upenn.edu/~mhnaik/papers/pldi23.pdf))
  is "a language for neurosymbolic programming": a Datalog-based, declarative
  logic language with differentiable reasoning over provenance semirings, where
  neural networks supply probabilistic facts.
- **DeepProbLog** ([Manhaeve et al.](https://www.sciencedirect.com/science/article/pii/S0004370221000552))
  is "the first framework to integrate general-purpose neural networks and
  expressive probabilistic-logical modeling," via *neural predicates* in a
  probabilistic-logic program.
- **NeurASP**, **LTN** (Logic Tensor Networks), and others sit in the same family.

What they share: they are **symbolic (logic-programming) hosts** — Datalog, ASP,
ProbLog — into which neural computation is injected as predicates/facts, aimed at
*reasoning tasks*. They are not the language you write a web server, a robot
controller, or a data pipeline in.

**Sema's distinct position:** it is a *general-purpose, imperative/functional*
programming language — you write ordinary programs in it — in which **neural
inference is a first-class native construct woven through the whole surface**,
sitting *beside* an equally native body of **formal machinery**. Neither is the
host and neither is the guest. That combination — general-purpose host, neural
and symbolic as co-native — is Sema's intended differentiator. We have not
completed an exhaustive priority search and do not use novelty as release
evidence. The honest one-liner is: **"a general-purpose neurosymbolic
programming language with neural and formal constructs designed as native
peers."**

## The two halves, both native

**Statistical / neural (the "neuro"):**
- `~=` semantic equality returning a calibrated `Sim`, and the whole `~` operator
  family (§5.30) — semantic ordering, membership, combine, logic gates — with a
  coercion protocol so a value picks its own vector/text representation.
- `simulate def` generative functions; models as pinned first-class values;
  `semantic.*` verbs; the long-stream fold with compaction (§5.37); native tool
  calling driven by a model (§5.41); the model/config registry (§5.38/§5.43).

**Formal / symbolic (the "symbolic"):**
- An **effect system** (`!{…}` rows) — every model call, IO, and side effect is
  typed and governed.
- **Contracts** (`require`/`ensure`/`invariant`/`check`) checked at runtime, and
  a decode-repair ladder that closes the validation loop.
- **Grammar-constrained generation** — the same EBNF that defines the language
  drives constrained decoding, so generated code/JSON is syntactically valid by
  construction.
- A **computer-algebra system** (§5.31) — `simplify`/`expand`/`diff`/`factor`/
  `solve` over symbolic expressions — and native tensors with dimension safety
  (§5.32).
- **Policies** (capability restriction, Cedar-shaped decisions) and **schemas**
  (typed candidates that can't flow on contract failure).

The thesis: the machinery that today makes LLM software barely reliable —
grammars, type checkers, validators, policies, repair loops — belongs *inside the
language* next to the statistical inference it governs, not in a harness around a
stochastic model. That is precisely a neurosymbolic architecture, made the
substrate of a general-purpose language rather than the subject of a logic DSL.

## Where the guarantees come from (directions, not yet theorems)

Because the symbolic half is real, Sema can offer guarantees *about* the
statistical half — a research program, sketched here, not yet proved:

1. **Effect soundness** — a well-typed program cannot perform an effect (a model
   call, a write, a network access) absent from its `!{…}` row: no hidden model
   calls, no ungoverned side effects. (Standard effect-system metatheory;
   directly mechanizable.)
2. **Syntactic validity by construction** — output constrained by the grammar is
   in the language of that grammar; the parser accepts every generated artifact.
   (Property of the constrained decoder ⇄ grammar.)
3. **Contract-bounded outputs** — a generative value that fails its `ensure`/
   schema cannot propagate; either repair succeeds within the bounded ladder or a
   typed error is raised. So *any value that flows has passed its contract* —
   turning a stochastic output into one with a checked postcondition.
4. **Graceful-degradation totality** (§5.40) — stream/tool operations are total:
   they return a value or a typed error, never a crash; every degradation is
   recorded. (Provable by the crash-proof-by-construction + `catch_unwind`
   design.)
5. **Calibrated similarity, not boolean bluffing** — `~=` yields a graded `Sim`
   with `statistical(α)` acceptance regions rather than a laundered bool, so
   decisions carry their confidence into the type system.

The longer arc (deliberately future): differentiable/provenance-tracked semantics
for the `~` operators in the spirit of Scallop's provenance semirings, so that
gradients and confidences flow through symbolic combinators; and mechanized
proofs of (1)–(4) against the operational semantics. These are the "directions of
proofs and guarantees" — documented now, to be earned later.

## Why it matters

A general-purpose neurosymbolic language means you don't choose between "flexible
but unreliable" (call a model from Python) and "reliable but narrow" (a logic
DSL). You write normal software, reach for a model with one operator, and the
language's formal machinery governs, verifies, and repairs it — statistical power
with symbolic guarantees, in the same program. That is the ground Sema is built
on.

**Sources:** [Scallop (PLDI 2023)](https://www.cis.upenn.edu/~mhnaik/papers/pldi23.pdf),
[DeepProbLog](https://www.sciencedirect.com/science/article/pii/S0004370221000552),
[Neuro-symbolic frameworks survey](https://arxiv.org/html/2509.07122v1).
