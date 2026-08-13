# Sema Governance — `policy`, Capabilities, and the Governed Ecosystem

> Design doc for [BRIEF §3.5](./BRIEF.md) (`policy` — native governance), with binding
> consequences for §3.3 (`simulate`), §3.8 (self-healing), §3.9 (semantic runtime memory),
> §5 (interop), and §6 (toolchain).
> Primary research inputs: [08 — policy & governance](./research/08-policy-governance.md),
> [03 — harness archaeology](./research/03-harness-archaeology.md),
> [02 — AION OS](./research/02-aion-os.md).
> Status: design phase, no implementation. Code samples use **canonical syntax per
> LANGUAGE.md** (the grammar of record is LANGUAGE.md §6).

---

## 1. Posture: confinement is a construction, not a check

Every governance system surveyed in the research corpus falls into one of two shapes
([08 §1](./research/08-policy-governance.md)):

1. **Checks** — intercept dangerous actions and consult a policy (Claude Code hooks, Cortex's
   `danger.py`, seccomp filters, agent guardrails). Denylist-shaped, racy, bypassable by any
   path the interceptor didn't anticipate. Cortex's own source comments concede its
   string-matching layers are "a denylist and cannot be complete against a determined
   adversary" ([08 §8](./research/08-policy-governance.md)); during the research phase a Cortex
   hook blocked a harmless `python3` PDF extraction on a string match — sound but blind
   ([03 §3.6](./research/03-harness-archaeology.md)).
2. **Constructions** — make the dangerous action *inexpressible* from the confined code's
   position. Object-capability discipline ([Miller, Robust Composition](https://papers.agoric.com/assets/pdf/papers/robust-composition.pdf))
   turns "nothing it produces can ever run" into a reachability theorem.

**Decision G-1: Sema governance is construction-first.** The `policy` construct is not a hook
system. It is (a) a capability/effect type discipline that makes forbidden effects
unrepresentable in confined code, fused with (b) a total, non-Turing-complete declarative
policy language that decides which capabilities a scope receives, plus (c) layered runtime/OS
enforcement for everything the type system cannot see (FFI, subprocesses, native code).
Interception-style hooks exist only as the runtime broker (L1 below) and the OS backstop
(L2–L3), never as the primary semantics.

**Where this contradicts the brief.** BRIEF §3.5 describes `policy` as "annotations
(decorator-like) that *hook natively into the execution cycle*". The evidence says
hook-shaped enforcement is the ceiling Sema exists to break through: every surveyed gate keys
on command strings or tool names and is respellable around
([03 §7.2](./research/03-harness-archaeology.md)); Deno's runtime-flag model leaks entirely at
the subprocess boundary ([Deno security docs](https://docs.deno.com/runtime/fundamentals/security/));
Cortex rediscovered the same hole independently (ungoverned-sibling gate,
[08 §8](./research/08-policy-governance.md)). We keep the decorator *surface* the brief asks
for, but its *semantics* is capability subtraction in the type system, not lifecycle
interception. The founder asked for evidence-backed corrections; this is the largest one in
this document.

*Rejected alternatives:* pure runtime policy engine (OPA-sidecar style — not analyzable, hot-path
cost, check-shaped); pure static effects with no runtime broker (cannot govern dynamic
resources, budgets, or FFI); retrofitting ocap onto a Python-hosted library (voided
by a single reflection escape, see [08 §2.1](./research/08-policy-governance.md)).

---

## 2. Threat model

### 2.1 Assets

- **A1** Host integrity: filesystem, network egress, process tree, installed toolchain.
- **A2** The program's own governance state: policy declarations, capability grants, audit log,
  lockfiles, model pins.
- **A3** Data confidentiality: user data readable by the program must not exfiltrate through
  model calls, network, or side channels the language mediates.
- **A4** Behavioral integrity: what runs is what was verified — no unverified generated code,
  no silently drifted models, no laundered self-healing patches.

### 2.2 Adversaries, in scope

| ID | Adversary | Canonical vector | Primary defense layer |
|---|---|---|---|
| T1 | **Prompt injection** into any model-mediated input (documents, web content, tool output, error messages) | Injected instructions steer a `simulate` body or the self-healer | Taint types + quarantine-by-construction (§6), fixed authority before data read (§7) |
| T2 | **Malicious/compromised dependency** | Package exfiltrates, runs install scripts, widens capabilities across versions | Load-bearing capability manifests + registry verification + capability-diff gates (§8) |
| T3 | **Malicious generated code** — `simulate` output, `ported` translation, self-healing patch | Generated artifact reaches an exec/spawn/SQL sink | Candidate type-state + generator-envelope inheritance (§7), Wasm-component cell (§5 L3) |
| T4 | **Confused-deputy Sema code** — honest code tricked into wielding its authority for tainted data | Tainted string flows into a trusted sink | IFC label lattice, endorsement as the only upward move (§6) |
| T5 | **Governance tampering from below** — governed code editing its own policy, rolling back snapshots, unsetting kill switches | Self-healer "fixes" the policy that blocked it | Meta-policy immutability (§4.5), signed snapshots + monotonic version floor (§11) |
| T6 | **Foreign code** (C-ABI, Python/TS interop) that ignores Sema's type system | Native extension opens sockets the effect signature never declared — or, sharing the address space, tampers with runtime memory directly | Process/Wasm isolation L3 (deterministic); OS self-sandbox L2 as best-effort in-process backstop (§5) |
| T7 | **Model supply chain** — poisoned or floating model weights changing program semantics | "latest" model ref swaps behavior post-audit | AION artifact discipline: pinned, hashed, replay-gated model packages (§9) |

**T6 corollary — memory tampering from within the process (T5-from-below).** Landlock and
seccomp restrict *syscalls*; hostile native code loaded into the Sema process needs no syscall
to violate A2/A3 — it can directly read or overwrite the capability broker's state, taint
labels, journal buffers before fsync, and the in-memory policy snapshot. In-process L2
confinement is therefore **best-effort by construction**, and the sanctioned L2 execution unit
for policy-restricted FFI is a separate worker *process*, never a worker thread. Deterministic
confinement of foreign code exists only across a process or Wasm-component boundary (L3;
INTEROP §4.2's `python.isolated` — INTEROP documents `python.inline` as "best-effort
confinement, process-level blast radius", and this document makes the same claim).

### 2.3 Explicit non-goals

- **NG1 — A hostile runtime/kernel.** If the Sema runtime binary, the OS kernel, or the
  hardware is compromised, all bets are off. Fleet-level eBPF-LSM enforcement (L4) is an ops
  option for this case, outside the language's guarantee map
  ([08 §3](./research/08-policy-governance.md)).
- **NG2 — Model alignment.** Sema does not make models honest or capable; it makes their
  dishonesty and incompetence *non-load-bearing*. "Models propose, the TCB authorizes"
  ([AION §Trust Boundaries](./research/02-aion-os.md)) — a jailbroken model under `NoExec`
  produces contained text, not actions.
- **NG3 — Covert channels & side channels.** Timing, cache, and token-count channels through
  model calls are acknowledged and unmitigated in v1. IFC here is integrity-first;
  confidentiality labels exist (§6) but carry weaker claims.
- **NG4 — Semantic correctness of policy intent.** Sema proves a program conforms to its
  declared policy (SMT-checkable, §3.2); it cannot prove the declared policy matches what the
  author *meant*. Mitigation is the verified-examples requirement (§4.4) and the standard
  prelude (§10), not a guarantee.
- **NG5 — Denial of service by the workload itself.** Budgets bound model/compute spend per
  scope; global fairness is the resource manager's problem (RUNTIME.md), not `policy`'s.
- **NG6 — Humans approving bad things.** Approval fatigue is a UX battle (capability-diff
  prompts, budgets — §8, §10), not a soundness property.

---

## 3. The `policy` construct: two fused mechanisms

### 3.1 Capabilities: unforgeable, typed, deny-composed

A **capability** is an unforgeable runtime value of built-in type `Cap[R]` for a resource
class `R` drawn from a closed, language-defined effect vocabulary — capabilities as unforgeable
authority originate with [Dennis & Van Horn 1966](https://doi.org/10.1145/365230.365252), least privilege with
[Saltzer & Schroeder 1975](https://doi.org/10.1109/PROC.1975.9939):

```
model.invoke  model.embed   model.load
fs.read       fs.write      net.connect     net.listen
proc.spawn    code.gen      code.exec       code.patch
db.read       db.write      db.schema
clock         random        ffi.call        memory.query   memory.retain
env.read      config.reload config.watch    observe.record observe.export
event.emit    event.subscribe
policy.change package.install  ui.render    human.approve
```

**Normative note (mirror, not master).** The one canonical effect vocabulary for the whole
doc set is **LANGUAGE.md §3.6**; this section restates it verbatim for governance analysis
and must track it exactly. Because policies key on typed effects — the entire
anti-string-matching thesis of §1 — an ambiguous effect name is a soundness gap, not a style
issue. Earlier drafts used shorthand vocabularies (`model, embed, fs.read, fs.write, net,
spawn, exec, codegen, clock, rand`) and theory aliases (`model_call, embed, fs_read,
net_fetch, spawn, codegen, exec`). Those aliases — the legacy bare-`model` alias included —
are compile errors before Phase 1 freeze; this table defines the migration mapping:

| Legacy name (LANGUAGE / THEORY) | Canonical effect | Note |
|---|---|---|
| `model`, `model_call` | `model.invoke` | LLM/judge/verifier inference |
| `embed` | `model.embed` | embedding computation; the `~=` operator's effect |
| `fs_read` | `fs.read` | |
| `net`, `net_fetch` | `net.connect` | `net.listen` is a distinct, stronger grant |
| `spawn` | `proc.spawn` | |
| `exec` | `code.exec` | |
| `codegen` | `code.gen` | producing an executable artifact (`simulate` emission, `ported` translation, healing — `native` is bind-only, LANGUAGE D9). `code.patch` is its attenuated form: mutation scoped to an existing code-graph region (§7.3) |
| `rand` | `random` | |
| `clock` | `clock` | unchanged |

Effects with no legacy alias (`db.read`, `db.write`, `db.schema`, `memory.query`,
`memory.retain`, `ffi.call`, `env.read`, `config.reload`, `config.watch`,
`observe.record`, `observe.export`, `ui.render`, `package.install`, `policy.change`,
`event.emit`, `event.subscribe`, `human.approve`) are equally canonical; `policy.change`
in particular is load-bearing for the meta-policy (§4.5, G-12), `human.approve` is the
audited human-approval effect that endorsement to `trusted` requires (§6.2; LANGUAGE §3.5),
and `event.emit`/`event.subscribe` belong to the event system (LANGUAGE §5.19 — policies
confine emission per event type).

Rules, inherited from forty years of ocap practice
([E/Miller](https://papers.agoric.com/assets/pdf/papers/robust-composition.pdf),
[Pony deny capabilities](https://www.ponylang.io/media/papers/fast-cheap.pdf),
[Austral linear capabilities](https://austral-lang.org/tutorial/capability-based-security),
[WASI unforgeable handles](https://github.com/WebAssembly/WASI/blob/main/docs/DesignPrinciples.md);
synthesis in [08 §2](./research/08-policy-governance.md)):

- **No ambient authority.** There is no global `open()`, `spawn()`, or `http.get()` in Sema.
  Effectful stdlib functions take a capability parameter (possibly implicit via the scope's
  authority set, but always *typed* in the signature's effect row). A module imports zero
  authority; IO arrives as an argument or not at all (Monte's entry-point rule).
- **Unforgeability.** Capabilities cannot be minted from strings/integers; no reflection API
  can conjure one. This is a language-design invariant (LANGUAGE.md must not add reflection
  escapes) — the reason this cannot be a Python library.
- **Attenuation.** `cap.narrow(path="./data")`, `cap.narrow(hosts=["api.example.com"])` produce
  strictly weaker capabilities. Delegation is attenuation-only — AION's "no silent authority
  increase" invariant adopted verbatim ([02 §2.4](./research/02-aion-os.md)).
- **Deny algebra.** Following Pony, policy semantics is expressed as what downstream code
  *cannot* do; composition of nested scopes is **lattice meet** (intersection of authority).
  A child scope can only shrink. Allow-lists compose ambiguously; deny properties compose
  monotonically ([08 §2.2](./research/08-policy-governance.md)).
- **Linearity where it pays.** Capabilities passed into a `simulate` call or a healing attempt
  are consumed-per-use (Austral lineage): a hallucinated retry cannot replay a spent grant.
  General capabilities are affine, not linear, to avoid Austral's ergonomic tax; linearity is
  opt-in per grant (`grant once:`).

A function's effect signature is its greppable audit surface: any function whose type lacks
`Cap[net.connect]` provably never touches the network — the compile-time face of the
guarantee map (BRIEF §7).

### 3.2 The declarative layer: Cedar-shaped, total, analyzable

A `policy` is a named, first-class declarative value in a **total, terminating,
non-Turing-complete** condition language over
`(principal = scope/package identity, action = capability, resource = handle/path/host,
context = taint labels + budgets)`. Design is Cedar-shaped
([arXiv:2403.04651](https://arxiv.org/abs/2403.04651)): `forbid` strictly overrides `permit`;
no loops or recursion; every policy question is decidable; the whole policy set is reducible
to SMT so `sema policy check` can *prove* fleet-level invariants ("no build of this program
can write outside `./out`") the way [Cedar Analysis](https://aws.amazon.com/blogs/opensource/introducing-cedar-analysis-open-source-tools-for-verifying-authorization-policies/)
does. This places policy conformance on the **deterministic** side of the guarantee map.

```sema
# canonical syntax per LANGUAGE.md §5.8
policy NoExec:
    forbid cap:
        code.exec, proc.spawn
        net.connect where label(data) is untrusted
    budget tokens <= 200_000            # canonical dimension (LANGUAGE §5.5: tokens/time/deadline/model_calls/vram/kv)
    examples:
        deny:
            code.exec(generated_script)     # verified at compile time
            proc.spawn("sh", ["-c", cmd])
        allow:
            log.write("summary complete")
    justification "Document summarization must never execute derived content."
```

*Rejected alternatives:* **OPA/Rego** (Turing-complete-ish Datalog: powerful, not decidably
analyzable, wrong for the hot path — relegated to registry CI gates, §8);
**Starlark** (Codex execpolicy's host language: we adopt its verified-examples idea, §4.4, but
its general evaluation defeats SMT analysis);
**capabilities-only with no declarative layer** (grant plumbing becomes the program;
CaMeL/Willison's IAM-burden critique bites — [08 §5](./research/08-policy-governance.md)).

### 3.3 The decision spine: Cortex's `decide()`, typed

Every effect the broker evaluates flows through a layered, most-restrictive-wins pipeline,
adopted from Cortex's production `policy_bridge.decide()`
([08 §8](./research/08-policy-governance.md)) with the string-matching layers replaced by
typed structure:

1. **Danger floor** — a small, language-shipped, non-overridable forbid set (irreversible
   destruction, credential exfiltration patterns *as typed effects*, e.g.
   `fs.write` to the audit log path). No user policy can permit past it.
2. **Tamper guard** — meta-policy (§4.5): governed code cannot reach `policy.change`,
   the policy store, or governance kill-switch state.
3. **Scope meet** — the intersection of all enclosing `policy` attachments.
4. **Policy core** — Cedar-shaped evaluation over (principal, action, resource, context).
5. **Posture** — process-level mode (`enforce` / `plan` / `audit`), fail-closed: a stale,
   unsigned, or version-rolled-back policy snapshot downgrades every verdict to
   deny-or-approve (§11).

Verdicts are **typed** and carry the two-tier doctrine from
[03 §7.7](./research/03-harness-archaeology.md): `Deterministic(allow|deny)` verdicts may act
silently; `statistical(α)` verdicts (e.g. a semantic verifier's opinion feeding a
`where` clause) must escalate — prompt, log, or route to `monitor` — and may never silently
block or silently pass. Every denial carries the policy's `justification` text and, where
declarable, the sanctioned alternative — the Cortex hook UX made mandatory, per Codex
execpolicy's `justification` precedent
([execpolicy README](https://github.com/openai/codex), [03 §3.2](./research/03-harness-archaeology.md)).

---

## 4. Attachment points and transitivity

### 4.1 Attachment points

```sema
# canonical syntax per LANGUAGE.md §5.8

@policy(NoExec)                          # 1. declaration attachment
simulate def summarize(doc: str) -> Summary by writer:
    sem "Summarize the document; descriptors condition the generation"

def main():
    with policy(NoExec):                 # 2. block scope
        s = summarize(untrusted_doc)

policy attach ThirdParty                 # 3. module-level attachment line (LANGUAGE §5.8)

# 4. package manifest attachment (sema.toml [policy] root)
[policy]
root = ['fs.read("assets/**")']

# 5. process root: `sema run --policy prod.sema-policy` — outermost meet operand,
#    the deploy-time equivalent of AION's system>org>user>task precedence stack
```

The five attachment points meet into one authority set per dynamic scope:
`authority(scope) = capabilities-reachable ∩ ⨅ enclosing-policy-grants`, evaluated once at
scope entry and cached; the compiler erases broker checks it discharges statically.

Precedence is AION's stack ([02 §2.2](./research/02-aion-os.md)): system/danger-floor ≻
process ≻ package ≻ module ≻ block/decl — higher layers constrain lower, never the reverse,
which is precisely what prevents prompt injection from "becoming policy."

### 4.2 Transitivity: nothing downstream escapes

Policies are **fully transitive over the dynamic extent**. Every one of the following
inherits the scope's authority meet, and crossing into it never widens authority:

- **Calls** — callees run under the caller's meet ∩ their own attachments.
- **Closures** — authority is pinned at *creation site*. A closure created under `NoExec` is
  permanently `NoExec`-bounded even when invoked from `main`. This is stricter than lexical
  capture and is required: otherwise a confined `simulate` could return a thunk that detonates
  in a wider scope ([08 §9.2](./research/08-policy-governance.md)).
- **Threads/tasks** — spawned tasks capture the spawning scope's authority set as their root.
- **Subprocesses** — `proc.spawn` is itself a capability, and the runtime derives an OS sandbox
  (Landlock ruleset / Seatbelt profile, §5) from the *spawning scope's* meet and applies it
  before `code.exec`. A `proc.spawn` that does not propagate policy into the child via OS primitives is
  the Deno `--allow-run` hole ([Deno docs](https://docs.deno.com/runtime/fundamentals/security/)),
  which Cortex rediscovered as its ungoverned-sibling gate
  ([08 §8](./research/08-policy-governance.md)). Sema closes it by construction.
- **Generated code** — anything produced by `simulate`, `ported` translation, or the
  self-healer executes under the *generator's* envelope at generation time, never the
  invoker's at call time (§7).

### 4.3 Widening: exactly two doors, both audited

1. **Ocap introduction** — invoking a capability-bearing closure that was *passed in* from a
   wider scope. The closure's authority was fixed at its creation site by code that legitimately
   held it; the confined scope merely holds a reference it was explicitly given. This is
   Miller's "connectivity only by introduction," and it is what makes least-authority
   programming ergonomic rather than hermetic.
2. **Endorsement** — explicit, logged `endorse` operations that raise trust labels (§6)
   under a named justification: contracts / sound verifiers (→ `validated`) or the audited
   human-approval effect `human.approve` (→ `trusted` — the only door that far, LANGUAGE
   §3.5). Endorsement never grants capabilities; it only changes data labels.

Everything else — including exceptions, panics, and healing contexts — preserves the meet.

### 4.4 Policies are tested program objects

Adopting Codex execpolicy's best idea ([03 §3.2, §7.3](./research/03-harness-archaeology.md)):
every `policy` declaration **must** carry `example allow` / `example deny` cases, which the
compiler evaluates at compile time against the declaration; a policy whose examples fail does
not build. Policies are typed values: they can be unit-tested, diffed, and — because the
language is total — exhaustively analyzed. `justification` is mandatory and surfaced verbatim in
every denial (T5 note: `justification` strings shown to models are content, not authority).

### 4.5 Meta-policy: governance is immutable from below

Code running under a policy cannot modify that policy, the policy store, the audit log, or
governance environment state — Codex keeps `.git/.agents/.codex` read-only even in its most
permissive mode; Cortex tamper-guards its overlay and kill-switch env vars
([03 §3.2](./research/03-harness-archaeology.md), [08 §8](./research/08-policy-governance.md)).
In Sema this is structural: `policy.change` is a capability that the danger floor denies to
every governed scope; policy change is a distinguished transaction requiring authority from
*outside* the governed extent (deploy-time key, human approval). The self-healer may
**propose** a policy change as a diff artifact; it can never apply one.

---

## 5. Enforcement stack: L0–L4

Defense in depth, each layer covering what the one above cannot see
([08 §3](./research/08-policy-governance.md)):

| Layer | Mechanism | Governs | Cost | Guarantee class |
|---|---|---|---|---|
| **L0** | Capability/effect types + taint types (compile time) | All pure-Sema code, including generated Sema | zero runtime | deterministic (type soundness) |
| **L1** | Runtime capability broker: unforgeable handles checked at the runtime's effect shims; scope-entry meet, cached | Dynamic resources, budgets, attenuation, approval flows | ~one lattice check per effect | deterministic (broker is in the TCB) |
| **L2** | OS self-sandbox: [Landlock](https://docs.kernel.org/userspace-api/landlock.html) rulesets (unprivileged, tighten-only, IPC scoping since ABI 6) + seccomp-bpf on Linux; Seatbelt profiles on macOS (deprecated-but-load-bearing) | C-ABI / `native`-bound / FFI code in policy-restricted worker **processes** (worker threads are not a sanctioned unit — see notes) | sandbox setup per worker | **best-effort** (syscall surface only; cannot stop in-process memory tampering — §2.2 T6 corollary); further degraded on macOS (see below) |
| **L3** | Strong cells for low-trust code: WASI 0.3 **Wasm components whose imports *are* the granted capabilities**, or forked Landlocked processes | Generated foreign code, low-trust packages, `ported` translation candidates | instantiation + call overhead | deterministic (link-time capability enforcement) |
| **L4** | Fleet/host: eBPF-LSM (Tetragon-class), outside the runtime | The runtime itself as adversary (NG1) | ops-owned | outside the language guarantee map |

Notes:

- **L2 exists because of T6**: foreign code ignores L0/L1 entirely. seccomp cannot see
  pointed-to args (TOCTOU); Landlock is the standout because a process can sandbox *itself*
  without privilege and rules only tighten — the exact shape `proc.spawn` propagation needs.
- **L2 is best-effort, and its unit is a process.** Syscall filters do not confine what never
  makes a syscall: hostile native code in the Sema runtime's address space can directly
  corrupt broker state, taint labels, pre-fsync journal buffers, and the policy snapshot
  (§2.2 T6 corollary). L2 therefore hardens *worker processes* the runtime forks for
  policy-restricted FFI; running such code on a worker thread inside the main runtime process
  is unsupported. Deterministic confinement of foreign code is exclusively an L3 property
  (process or Wasm-component boundary) — matching INTEROP §4.2's `python.inline`
  ("best-effort confinement, process-level blast radius") vs `python.isolated` split.
- **macOS is the weak platform.** Seatbelt is deprecated with no headless replacement
  ([08 §3](./research/08-policy-governance.md)); on developer Macs, L3 Wasm components are the
  only strong cell, and the compiler's platform matrix must say so honestly in `sema policy
  check` output (a guarantee that silently varies by OS is a defect).
- **Deterministic replay note:** L1's broker doubles as the record/replay interposition point —
  every effect it mediates is an event (§11), which is what makes governed programs replayable
  and self-healing forensics possible.

*Rejected alternatives:* seccomp-only sandboxing (no path semantics, TOCTOU); relying on PEP-734
sub-interpreters or thread isolation for interop confinement (explicitly not a security
boundary — [07 digest](./research/07-interop.md)); kernel-module/LSM as a requirement
(privilege requirement kills the unprivileged-dev-machine story; it stays optional at L4).

---

## 6. Taint: LLM-derived data is `untrusted` by type

### 6.1 The lattice

Every value carries an integrity label from a small product lattice (information-flow lattices
originate with [Denning 1976](https://doi.org/10.1145/360051.360056)), FIDES-style
(confidentiality × integrity × type-provenance,
[arXiv:2505.23643](https://arxiv.org/abs/2505.23643)); for v1 the load-bearing axis is
integrity, ordered by trust (`untrusted` is bottom):

```
untrusted  <  validated  <  trusted
```

LANGUAGE.md §3.5 is the normative authority for this lattice and its endorsement doors;
this section — together with §3.1's `Cap[R]`, `cap.narrow`, and `grant once:` — is the
operational specification it points to.

- **Sources** assign labels by construction: every `simulate`/model call, network read, file
  read outside the package, FFI return, and subprocess output is `untrusted`. There is no
  annotation burden because sources are language constructs — this is why Jif/FlowCaml's
  adoption killer does not apply ([08 §4](./research/08-policy-governance.md)).
- **Propagation** is total through concatenation, formatting, flattening (BRIEF §3.1 makes
  flattening canonical for every type, so propagation has no gaps), embedding, and collection
  operations. Propagation takes the **meet**: a value computed from mixed inputs carries the
  *least* trusted label among them, so taint is sticky and no combination of operations can
  launder a label upward.
- **Sinks** demand labels: `code.exec`, `proc.spawn`, SQL identifier/fragment interpolation,
  tool dispatch, `ported` splice-in, `ffi.call`, policy-relevant configuration, and `endorse`
  itself all require `trusted` (or, per sink class, at least `validated`). SQL value holes are
  bound parameters and may carry untrusted data because they do not alter the query AST.

### 6.2 Endorsement is graded, not binary

A passing data contract (BRIEF §3.10) endorses **structure**, lifting `untrusted → validated`:
the value parses, types, and satisfies range/shape constraints. It does *not* endorse
**intent**. Sinks are classed accordingly:

- `validated` suffices for: structured storage, display, further model calls, memory writes.
- `trusted` is required for: `code.exec`, `proc.spawn`, `policy.change`, capability-bearing
  tool dispatch. Contracts and *sound* verifiers endorse to `validated` only; the sole door
  to `trusted` is the audited human-approval effect `human.approve` (LANGUAGE §3.5). A
  *statistical* verifier (calibrated judge, `semantics()` pass) can never endorse above
  `validated` — no error bound converts a statistical verdict into `trusted`. Values
  originating in trusted code are born `trusted` by label inheritance at creation (a source
  rule, §6.1 — not an endorsement). Every endorsement is an explicit, logged `endorse` with
  a named endorser.

This two-step ladder is FIDES's product-lattice lesson: CaMeL controls flow, but values can
still be corrupted; control-flow integrity alone is insufficient
([08 §5](./research/08-policy-governance.md)).

### 6.3 CaMeL, deleted by absorption

CaMeL ([arXiv:2503.18813](https://arxiv.org/abs/2503.18813)) achieved provable
prompt-injection security by building a restricted DSL + custom capability-tracking
interpreter around Python — "a language impersonating a harness." Sema removes the
impersonation; every CaMeL component has a native home:

| CaMeL component | Sema construct |
|---|---|
| Privileged LLM's trusted plan (restricted DSL) | Ordinary compiled Sema code — control flow is fixed by the developer/verified code before untrusted data arrives |
| Quarantined LLM | `simulate` — always quarantined by construction (§7.1) |
| Per-value capability metadata in a custom interpreter | Native taint labels + provenance in the semantic runtime memory (BRIEF §3.9) |
| Policy check before each tool call | L1 broker at every typed effect |
| Its measured costs: IAM-authoring burden, approval fatigue | Standard policy prelude + capability-diff prompts (§10) |

The end-to-end construction for the brief's flagship sentence — *"a prompt-injected `simulate`
under 'no code execution' can emit text but nothing it produces can ever run"* — is:

1. The `simulate` scope holds no `Cap[code.exec]`/`Cap[proc.spawn]`: generated calls to exec
   are compile-time type errors in generated Sema and missing broker handles at runtime
   (L0/L1).
2. Its outputs are `Text[untrusted]`: flowing into an exec/spawn/SQL sink **anywhere in the
   program, at any later time,** is a type error unless explicitly endorsed — this is what
   makes the property *global*, not scope-local.
3. If the scope reaches foreign code, that code runs in an L3 cell — a forked Landlocked
   process or a Wasm component whose imports are the authority set; in-process
   Landlock/Seatbelt is only the best-effort L2 backstop (§5).
4. Every denial, endorsement, and budget consumption is an audit event; repeated denials are
   an injection-attempt signature that `monitor` can alarm on (§11).

A denied injection is therefore AION's definition of success: "a denied request with an audit
trail rather than a silent privilege escalation" ([02 §2.4](./research/02-aion-os.md)).

---

## 7. Interaction with `simulate`, self-healing, `ported`, and verification synthesis

### 7.1 `simulate`: born quarantined

- Tool access only through capabilities in its declared signature — the declaration *is* the
  quarantine boundary. No ambient escalation exists to social-engineer.
- Outputs are grammar-constrained, contract-checked, and *still labeled*: a structurally
  valid output is a **candidate** (Agentless patch-validation as a type state,
  [03 §6 row 19](./research/03-harness-archaeology.md)) at `validated`, never `trusted`.
- Capabilities passed into a `simulate` invocation are consumed per use (§3.1): a
  model-hallucinated retry cannot replay a grant.

### 7.2 Generated code inherits the generator's envelope — nothing escapes

**Decision G-7:** any executable artifact produced by a generative construct carries, as part
of its identity in the code graph, the **authority meet of the scope that generated it**, and
can never execute under a wider one. Concretely:

- A `simulate`-emitted Sema snippet compiles (if at all) into an L3 cell or a typed closure
  whose pinned authority is the generator's meet — even when a wider scope later invokes it
  (§4.2 closure rule).
- A `ported` module (`native` binds, `ported` translates — LANGUAGE D9) executes under the
  translating toolchain stage's declared envelope, and its artifact is content-addressed in
  the lockfile; re-translation is a capability-bearing toolchain act, not a runtime act.
- Generated *foreign* code (Python/TS from interop paths) executes only as Wasm components
  where WIT imports = capabilities ([07 digest](./research/07-interop.md)) — the portable
  strong cell.

Invoker-time widening ("run this generated thing, but with my authority") is expressible only
by a human-approved endorsement that re-homes the artifact through the full verification
gauntlet — equivalent to committing third-party code.

### 7.3 Self-healing: born governed

The self-healer is the language's most attractive injection target: it reads crash contexts
(which contain runtime data = possibly attacker-controlled text) and emits code. Rules, from
[08 §9.4](./research/08-policy-governance.md) and CaMeL's control-flow-before-data principle:

1. **Authority fixed before reading the crash.** The healer runs under a distinguished
   `policy(SelfHeal)` computed from the failing site's envelope *before* any crash data is
   loaded. An exception message cannot negotiate for capabilities.
2. **Patch-scoped grant.** `Cap[code.patch]` is narrowed to the failing region's graph
   neighborhood; healing is never a general write capability.
3. **Zero endorsement power.** The healer cannot `endorse` anything, including its own output.
4. **Same gate as human commits.** A patch that does not pass parse + type + contract +
   regenerated verification obligations + policy checks *never existed* — the SWE-agent lint-gate
   transactional-write semantics generalized to all mutation
   ([03 §7.4](./research/03-harness-archaeology.md)); acceptance grants candidate/canary
   status, not trust.
5. **Repair budgets** (≤K attempts / T window / site) with mandatory escalation — restart-
   intensity semantics, per [10 digest](./research/10-self-healing-drift.md).
6. **Everything logged** with PROV-grade provenance (§11); a repair without a complete
   provenance chain is itself a policy violation the runtime rejects.

### 7.4 Verification synthesis and the policy adversary

Because policies are total and analyzable, the compiler does two things no harness can:
(a) `sema policy check` discharges invariants by SMT ("no reachable call has
`net.connect` with label `untrusted`"); (b) verification synthesis — the default-on `assure`
obligations that replaced the brief's opt-in `testable` keyword (retired, LANGUAGE §5.7/D6) —
includes **policy adversarial cases**: attempts to route tainted sources into forbidden
sinks, generated from the policy declaration itself, so every build exercises its own
confinement ([08 §9.4](./research/08-policy-governance.md)).

---

## 8. The governed package manager

All ingredients exist today, in four disconnected advisory tools; none can enforce at runtime
what they detect statically ([08 §7](./research/08-policy-governance.md)). Sema closes the
loop by making capability declarations **load-bearing**: the loader grants exactly what the
manifest declares, nothing else.

**Decision G-9 — the seven rules:**

1. **Mandatory capability manifests.** Every package declares `capabilities = [...]` in
   `sema.toml`. Empty manifest ⇒ pure computation ⇒ safe by construction, frictionless to
   install — the common case is free.
2. **Registry-side verification.** On publish, the registry recomputes the transitive
   capability footprint ([Capslock](https://github.com/google/capslock)-style, but *exact* for
   pure Sema because effects are in the types; FFI portions force a declared `ffi` capability
   and a lower trust tier) and rejects manifests that under-declare.
3. **Provenance by default.** Sigstore-keyless signing + transparency log + trusted publishing
   (the [npm 2025 model](https://docs.npmjs.com/trusted-publishers/)); provenance-less
   packages install only under explicit policy exception.
4. **Shared audits, non-transitive.** In-tree `audits/` records against named criteria
   (`safe-to-deploy`, `capability-honest`) with delta audits between versions and
   [cargo-vet](https://mozilla.github.io/cargo-vet/how-it-works.html)-style **non-transitive**
   imports of other organizations' audit sets — trust choices never propagate silently.
5. **Capability-diff is the upgrade review unit.** A version bump that widens capabilities or
   adds a build step is a hard gate requiring re-audit/approval
   ([Socket.dev](https://docs.socket.dev/docs/faq)'s highest-signal alert, promoted from
   dashboard row to enforcement).
6. **`sema add` is itself governed** by the same Cedar-shaped engine (Cortex's
   `package.install` capability as prior art): org policy pins registries, forbids git/URL
   sources, requires pinned versions, routes unknown packages to approval.
7. **No install scripts, ever.** The npm Shai-Hulud worm rooted in install-time code execution
   with ambient authority ([12 digest](./research/12-syntax-dx.md)); Sema build steps are
   declared, sandboxed (L3), and capability-scoped.

*Rejected alternatives:* advisory-only scanning (Socket/Capslock status quo — detection without
enforcement); transitive web-of-trust audits (defeats cargo-vet's deliberate independence);
central-authority code review (doesn't scale, single point of compromise).

## 9. Models are packages under the same regime

Model weights are the highest-leverage supply-chain artifact in an AI-native language (T7).
Adopt AION's artifact discipline wholesale ([02 §3, R-A](./research/02-aion-os.md)):

- `model_id = {backend_id, artifact_id, runtime_config}`; content-addressed, signed weights;
  lockfile-pinned revisions. **No floating "latest" model refs in a Sema build, ever** — a
  model swap is a semantics change (it changes `~=`, `semantics()`, and every `simulate`).
- Admission gate: pull-pinned → convert/quantize offline → replay + latency benchmark against
  stored traces → promote, keeping the prior artifact for mandatory rollback.
- `model.load` is a capability; which models a scope may invoke is policy
  (`forbid cap model.invoke where model.tier == remote` is the local-first posture as one line).
- Judge/verifier identity is part of the *type* of `semantics()`/`~=` sites
  ([05 digest](./research/05-pl-theory-guarantees.md)): bumping a judge model is a
  semver-major event surfaced by the package manager, not a silent runtime upgrade.

---

## 10. Cortex-native embedding: the harness becomes the stdlib

Cortex is the local existence proof that this governance layer works operationally — and the
proof that harness-level is the wrong altitude ([08 §8](./research/08-policy-governance.md),
[03 §3.6](./research/03-harness-archaeology.md)). Sema absorbs it as the standard library's
`governance` prelude:

| Cortex mechanism (harness, today) | Sema home (native, target) |
|---|---|
| `policy_bridge.decide()` layered most-restrictive-wins | §3.3 decision spine, typed verdicts |
| `danger.py` string/tokenizer denylists | Danger floor over **typed effects**; string matching deleted |
| Signed `PolicySnapshot`, Ed25519, monotonic version floor, fail-closed staleness | §11 policy-snapshot discipline, unchanged in architecture |
| Write-root enforcement incl. shell-redirect targets | `Cap[fs.write].narrow(path=...)` attenuation |
| Ungoverned-sibling gate (`claude`, `codex` spawn) | `proc.spawn` capability + OS-propagated child sandbox (§4.2) |
| Write-then-run taint rescan of scripts | Native taint labels — the "poor-man's dynamic taint check" becomes the type system |
| Package policy (trusted publishers, pinned versions, `allowInstallScripts`) | §8 rules 3/6/7 |
| Approval gates, FIFO single-focus, headless-default-deny | L1 broker approval effect handler (`human.approve`); `statistical(α)` verdicts escalate |
| Append-only JSONL decision audit | §11 event journal (superset) |
| `.agents/rules` prose policies ("context, not enforced") | Checkable declarations: contracts, policies, `semantics` predicates — prose only where meaning is genuinely informal |

The **standard policy prelude** ships opinionated defaults per capability class (workspace
write-roots, no-egress-by-default, model-tier locality, budget defaults) so that a bare
`sema run` is already governed at Cortex-posture level. This is the direct answer to the
CaMeL/Willison IAM-burden critique: users tune a prelude; they do not author IAM from
scratch ([08 §5](./research/08-policy-governance.md)). Deployment note: a Sema module's
emitted capability manifest *is* an AION Context-App manifest ([02 §7.1](./research/02-aion-os.md))
— the same declarations govern on plain Linux today and on the AION substrate later.

---

## 11. Audit and the event log

Governance without an audit spine is unfalsifiable. Requirements (donors: AION's event log,
[02 §2.1](./research/02-aion-os.md); Cortex's JSONL audit; PROV-DM per
[11 digest](./research/11-semantic-memory.md)):

1. **Append-only, hash-chained, content-addressed.** Events carry
   `(timestamp, principal/scope-id, capability scope, kind, model_id + seed where relevant,
   payload CID, integrity hash chained to prev)` — AION's schema, verified tamper-evident in
   375 lines of Rust, adopted as journal v0.
2. **What must be an event:** every broker decision (allow/deny/approve + justification),
   every endorsement (label raise + endorser), every budget consumption/exhaustion, every
   policy-snapshot load and version-floor update, every model invocation (pinned id + seed),
   every healing attempt and its gauntlet outcome, every `sema add`/upgrade decision.
3. **Typed denials.** "Capability denied", "requires confirmation", "budget exceeded",
   "egress blocked" are distinct typed errors (AION R-G) — catchable, testable, and legible to
   models in the self-healing loop.
4. **Signed policy snapshots, fail-closed.** Policy state is a signed, versioned snapshot with
   a persisted monotonic version floor (anti-rollback); stale/unsigned ⇒ deny-or-approve
   posture — Cortex's discipline, kept verbatim.
5. **The journal is load-bearing, not observability garnish.** Replay determinism defines
   correctness for `assure` verification; `monitor` computes drift over the journal;
   denial-rate spikes are the injection alarm; the trace→RLVR exporter consumes it
   ([02 §6](./research/02-aion-os.md)). Operational reactions to these signals ("page someone
   on a denial spike") are ordinary subscribers to the prelude events `PolicyDenied` and
   `Alert` (LANGUAGE §5.19), not runtime hooks. The journal format is a public artifact like
   the AST (BRIEF §6).
6. **The audit log is outside every write-root** and its path is danger-floor-denied to all
   governed scopes (§3.3, T5).
7. **Retention is itself policy-governed** (e.g. a no-PII policy constrains what the trace
   folder may persist) — governance applies to the governance data.

### 11.1 Agent delegation is authority intersection, never inheritance-by-copy

For every dynamic child, effective authority is the meet

`sealed root ∩ circuit policy ∩ parent policy ∩ child envelope ∩ spawn-site grant`.

`Agent.build(spec, under=envelope)` validates data only: fixed I/O names, role
instruction, model allowlist, tool subset, completion policy, captured policy
meet, and sub-budget. It returns at most `validated`. Every selected function
tool comes from the delegated pool and its declared effects are unioned into the
agent's reflected row; there is no ambient parent toolset and no fresh child
budget. All child charges accrue to enclosing budgets.

`agent.spawn` maps to Cortex capability `sema.effect.agent.spawn`. The
`sema-sandbox` posture denies it; `sema-agent` allows it only inside the SEMA
runtime's explicit agent/depth bounds and sealed root. Cancelling an owned child
needs no additional grant. General staged code is admitted only as fully typed,
explicit-effect `Code[T]` at trust `validated`; wildcard rows fail admission.
Generated executable `Code[Agent[I,O]]` additionally requires an explicit
`AgentEnvelope`, is pinned to `agent-sandbox`, requires both `code.exec` and
`agent.spawn`, and may not widen its model, tools, I/O, policies, or budget.

Parallel static agents are isolated only when their derived row is
read-only/disjoint and no additional local policy scope would be lost at the
session boundary. Serialized values and usage counters are the only cross-thread
data. Unknown/mutating rows and dynamic agents serialize under the owner.

---

## 12. Guarantee-map slice (governance rows)

| Property | Class | Mechanism |
|---|---|---|
| Pure-Sema code under `policy P` cannot perform effect E forbidden by P | **Deterministic** | L0 type soundness + L1 broker |
| "No build of this program can ever X" | **Deterministic** | SMT over total policy language (§3.2) |
| Untrusted-labeled data never reaches a trusted sink unendorsed | **Deterministic** | IFC typing (§6) |
| Generated artifact never executes outside generator's envelope | **Deterministic** | §7.2 pinning + L3 cells |
| Foreign/FFI code confined to declared envelope | **Deterministic iff isolated in an L3 cell (separate process or Wasm component); best-effort in-process (L2 syscall backstop — weaker still on macOS)** | L2/L3, §2.2 T6 corollary |
| Endorsement decisions by semantic verifiers are correct (to `validated`, never `trusted` — §6.2) | **statistical(α)** | verifier calibration, escalation-only verdicts (§3.3) |
| Declared policy matches author intent | **Best-effort** | verified examples (§4.4), prelude defaults — explicitly NG4 |

---

## 13. Where the brief conflicts with evidence — summary

1. **"Decorator-like annotations that hook into the execution cycle" (BRIEF §3.5).**
   Hook/interception semantics is empirically the failure mode (string-match gates, Deno
   subprocess hole, Cortex's self-confessed denylist arms race). Decision: keep the decorator
   surface, replace the semantics with capability construction + typed effects; hooks survive
   only as the L1 broker and OS backstops. (§1)
2. **"Capability confinement of everything downstream" needs more than capabilities.**
   CaMeL's residual value-corruption channel (FIDES) shows control-flow confinement alone is
   insufficient; the brief's flagship guarantee requires the taint lattice of §6 *in addition
   to* capabilities. The brief's sentence is achievable, but only by the pair.
3. **"Secured features by default" in the package manager is under-specified relative to the
   threat.** Advisory scanning (the current ecosystem norm) does not survive T2; the
   evidence-backed version is load-bearing manifests + no install scripts + capability-diff
   gates (§8) — stronger and more specific than the brief's wording.

---

## Decision record

| # | Decision | Rationale | Rejected alternatives |
|---|---|---|---|
| G-1 | Confinement by construction: ocap + effect types primary; hooks only as broker/backstop | Checks are a demonstrated arms race (Cortex, Deno); constructions give reachability theorems ([08 §1](./research/08-policy-governance.md)) | Runtime-hook policy engine; Python-hosted retrofit |
| G-2 | Deny-algebra composition: nested scopes meet (intersect) authority; `forbid` overrides `permit` | Deny properties compose monotonically (Pony); matches Cortex's empirical most-restrictive-wins | Allow-list composition; last-writer-wins |
| G-3 | Cedar-shaped total, non-Turing-complete policy language, SMT-analyzable | Puts policy conformance on the deterministic side of the guarantee map ([Cedar](https://arxiv.org/abs/2403.04651)) | OPA/Rego; Starlark; capabilities-only |
| G-4 | Policies require compile-time-verified `example allow/deny` cases + mandatory `justification` | Policies are themselves buggy; execpolicy's load-time-validated examples are the proven fix ([03 §3.2](./research/03-harness-archaeology.md)) | Untested policy declarations |
| G-5 | Full dynamic-extent transitivity; closures pin authority at creation; `proc.spawn` propagates policy into children via OS primitives | The Deno `--allow-run` hole and Cortex's sibling gate are the same bug found twice ([08 §3](./research/08-policy-governance.md)) | Lexical-only scoping; flag-inherited children |
| G-6 | Taint lattice `untrusted < validated < trusted` on all values, meet-propagated; sources/sinks are language constructs; endorsement graded (contracts/sound verifiers endorse structure → `validated`; only `human.approve` endorses intent → `trusted`) | CaMeL+FIDES: flow control alone leaks through values; Jif's annotation burden vanishes when sources/sinks are constructs ([08 §4–5](./research/08-policy-governance.md)) | Binary taint; scope-local-only quarantine; no IFC; statistical-verifier endorsement to `trusted` |
| G-7 | Generated code (simulate/ported/heal) permanently inherits the generator's authority meet; foreign generated code runs only in Wasm-component cells | BRIEF §3.5's flagship guarantee must be global and survive invoker-time laundering ([08 §9.3](./research/08-policy-governance.md), [07](./research/07-interop.md)) | Invoker-authority execution; trust-on-verification-pass |
| G-8 | Self-healer: authority fixed pre-crash-read, patch-scoped `code.patch`, zero endorsement power, same gates as human commits, hard budgets | Otherwise the healer is the best injection target in the language ([08 §9.4](./research/08-policy-governance.md); SWE-agent gate evidence [03 §3.4](./research/03-harness-archaeology.md)) | Healer as privileged subsystem; "stopped throwing" as acceptance |
| G-9 | Package manager: mandatory load-bearing capability manifests, registry-verified, Sigstore provenance, cargo-vet non-transitive audits, capability-diff upgrade gates, governed `sema add`, no install scripts | Every ingredient proven separately; none enforced anywhere; Sema's effect types make verification exact ([08 §7](./research/08-policy-governance.md)) | Advisory scanning; transitive trust; central review |
| G-10 | Models are packages: pinned/hashed/replay-gated, `model.invoke` policy-gated, judge identity in the type, no floating refs | Model swap = semantics change; AION's artifact discipline is fully specified prior art ([02 §3](./research/02-aion-os.md)) | Runtime "latest" resolution; models outside the package manager |
| G-11 | Enforcement stack L0–L4 with honest guarantee downgrades: L2 is best-effort in-process (worker processes, never threads); deterministic FFI confinement only at L3; macOS further degraded | Type system can't see FFI (T6); syscall filters can't stop in-address-space tampering (§2.2 T6 corollary); Landlock unprivileged+tighten-only fits; Seatbelt gap is real ([08 §3](./research/08-policy-governance.md)) | Single-layer enforcement; pretending platform parity; claiming in-process confinement is deterministic |
| G-12 | Meta-policy: `policy.change` danger-floor-denied to governed code; signed snapshots, monotonic anti-rollback, fail-closed staleness; audit log outside all write-roots | Codex `.codex` read-only precedent + Cortex snapshot discipline ([03 §7.8](./research/03-harness-archaeology.md), [08 §8](./research/08-policy-governance.md)) | Self-modifiable governance; fail-open on staleness |
| G-13 | Typed two-tier verdicts: `Deterministic` may act silently; `statistical(α)` must escalate | Cortex hook-safety + Claude Code `ask` are the same discovery; operationalizes BRIEF §7 ([03 §7.7](./research/03-harness-archaeology.md)) | Uniform verdicts; silent statistical blocking |
| G-14 | Ship a standard policy prelude; capability-diff (not per-call) prompts; budgets over questions | CaMeL/Willison IAM-burden + approval fatigue are the main utility risks ([08 §5](./research/08-policy-governance.md)) | Bare-metal policy authoring for every user |
| G-15 | Dynamic agents are admitted only under an explicit envelope; authority is the sealed-root/circuit/parent/envelope/spawn-site meet; all child spend rolls upward | Preserves monotonic confinement through recursive decomposition and makes generated roles data, not capability minting | ambient parent tools; fresh child budgets; model-authored authority |

---

## Open questions

1. **Closure authority-pinning cost.** Carrying authority sets on closure values interacts
   with the parallel-by-default runtime and escape analysis; needs a design + microbenchmark
   pass with the RUNTIME.md owners before v0.1 freezes value layout
   ([08 open questions](./research/08-policy-governance.md)).
2. **Endorsement lattice calibration.** Which sink classes accept `validated` vs demand
   `trusted`? (The verifier half is settled: LANGUAGE §3.5 rules that no statistical
   verifier endorses above `validated`, so intent-endorsement is `human.approve`-only.)
   What must a verifier certify to endorse to `validated` depends on the
   verifier-calibration governance being designed in VERIFICATION.md
   ([09 digest](./research/09-verification-testing.md)).
3. **macOS strong cell.** If Seatbelt loses viability before Apple ships a replacement, is
   Wasm-component-only L3 acceptable as the *default* execution mode for FFI on macOS dev
   machines, and what is the performance tax?
4. **SMT decidability under taint + budgets.** Cedar's decidability results cover its own term
   language; policies referencing taint labels and consumable budgets may need a restricted
   fragment or bounded analysis — theory workstream with PL-THEORY.md.
5. **Registry economics.** Who runs transitive capability verification and the transparency
   log for a zero-incumbent ecosystem — can it bootstrap on crates.io-style infrastructure
   plus Sigstore's public good, or does it need bespoke funding?
6. **Effect-typed policy precision at the FFI boundary.** Inside Python/TS calls Sema's types
   see nothing; is per-worker L2 sandboxing plus declared coarse capabilities the permanent
   answer, or can interop bindings carry finer effect annotations generated from binding IR
   ([03 open questions](./research/03-harness-archaeology.md))?
7. **Double enforcement on AION.** When a Sema-emitted Context-App manifest runs under AION's
   dynamic broker, do we enforce twice (cost) or compiler-emits-and-trusts-broker
   (TCB question)? Undesigned on both sides ([02 open questions](./research/02-aion-os.md)).
8. **Approval-fatigue empirics.** The prelude's default budgets and capability-diff prompting
   need user-study-grade validation before we can claim the CaMeL utility gap is closed.
