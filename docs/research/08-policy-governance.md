# 08 — Native Policy, Capabilities & Governance: the `policy` keyword and the governed package manager

> Research input for [Sema](../BRIEF.md) §3.5 (`policy` — native governance), §3.3 (`simulate`), §3.8 (self-healing), §5/§6 (interop/toolchain).
> Date: 2026-07-07. Method: web literature (2024–2026 prioritized) + reading Cortex's governed-runtime source as local prior art. Claims are tagged **[verified]** (source read) or **[inference]** (reasoning from verified material).

---

## 1. The core thesis: confinement must be a *construction*, not a *check*

The BRIEF demands: *"A prompt-injected `simulate` function under a 'no code execution' policy can emit text but nothing it produces can ever run."* There are exactly two known ways to get that property:

1. **Checks** — intercept dangerous actions at runtime and consult a policy (Cortex hooks, seccomp filters, agent guardrails). Checks are denylist-shaped, racy, and bypassable by any path the interceptor didn't anticipate.
2. **Constructions** — make the dangerous action *inexpressible* from the confined code's position: it holds no reference/handle/capability through which execution could occur, and the type system or runtime object graph makes such a reference unobtainable. Then "nothing it produces can ever run" is a theorem about reachability, not a filter's opinion.

Forty years of object-capability (ocap) research says construction is achievable and practical; 2025–2026 LLM-security research (CaMeL, FIDES, Progent) says it is exactly what agentic systems need. Sema's `policy` should be the first place both lines merge *inside a language*, rather than in a harness around one.

---

## 2. Object-capability prior art: what to steal

### 2.1 E and Miller's "Robust Composition" — authority = reachability

**[verified]** Mark Miller's dissertation *Robust Composition* (Johns Hopkins, 2006) defines the object-capability model: authority is conveyed **exclusively through object references**; a program can only affect the world through references it has been explicitly granted; the Principle of Least Authority (POLA) falls out for free ([Robust Composition](https://papers.agoric.com/assets/pdf/papers/robust-composition.pdf), [semanticscholar record](https://www.semanticscholar.org/paper/6b34783b5adca29cebdba77ebb5b124a38734639), [awesome-ocap survey](https://github.com/dckc/awesome-ocap)). The E language and CapDesk are the reference embodiments. Swasey et al. later gave machine-checked, compositional verification of the classic ocap patterns (sealer/unsealer, caretaker, membrane) in Iris/Coq ([OCPL, OOPSLA 2017](https://dl.acm.org/doi/10.1145/3133913)) — evidence that ocap discipline supports *formal* confinement proofs, which Sema's guarantee map (BRIEF §7) needs.

**[verified]** Monte (an E descendant) enforces the module-boundary version: *"object capability languages, such as Monte, only allow the import of IO-providing functions at the entry point of a module"* ([Utilizing Object Capabilities to Improve Web Application Security](https://www.acigjournal.com/Utilizing-Object-Capabilities-to-Improve-Web-Application-Security,184282,0,2.html)). No ambient `import fs` deep inside a dependency — IO arrives as an argument or not at all.

**Key ocap invariants** (the "three Cs") **[verified from the survey literature above]**:
- **No ambient authority** — no global mutable namespace that grants effects.
- **Unforgeability** — references cannot be minted from integers/strings.
- **Connectivity only by introduction** — you get a capability only from someone who already has it (parenthood, endowment, introduction).

**[inference]** For Sema this means the *language-level* preconditions are: memory safety, no reflection-based capability forgery, no ambient globals for OS effects, and a loader that gives modules zero authority by default. Any one missing hole (e.g. Python-style `object.__subclasses__()` escapes) voids the construction — which is precisely why this cannot be retrofitted onto Python and must be native.

### 2.2 Pony — capabilities *in the type system*, as deny properties

**[verified]** Pony's reference capabilities (`iso`, `val`, `ref`, `box`, `trn`, `tag`) are typed **deny properties**: each capability states which aliases *cannot exist* (e.g. `iso` denies all other readers/writers; `val` denies all writers; `tag` denies read *and* write, leaving only identity/send). The compiler proves data-race freedom statically ([Deny Capabilities for Safe, Fast Actors](https://www.ponylang.io/media/papers/fast-cheap.pdf), [Pony tutorial](https://tutorial.ponylang.io/reference-capabilities/reference-capabilities.html), [capability matrix](https://tutorial.ponylang.io/reference-capabilities/capability-matrix.html)). Defaults minimize annotation burden (`ref` for classes, `val` for primitives, `tag` for actors) **[verified]** ([Steed, A Principled Design of Capabilities in Pony](https://www.imperial.ac.uk/media/imperial-college/faculty-of-engineering/computing/public/GeorgeSteed.pdf)).

**[inference]** Lesson: express policies as *deny* algebra. "What downstream code cannot do" composes monotonically (intersection of rights), whereas allow-lists compose ambiguously. Sema's `policy` composition rule should be **most-restrictive-wins meet** over a rights lattice — the same rule Cortex chose empirically (§8).

### 2.3 Austral — capabilities as *linear values*

**[verified]** Austral implements capabilities as linear types: *"they are destroyed by being consumed, they are surrendered by simply passing the value to a function, they are non-duplicable since linear types cannot be duplicated"*; capabilities *"cannot be acquired out of thin air: they must be passed by the client"*. The hierarchy roots at a built-in `RootCapability` handed only to `main`, from which e.g. `EnvCap` is `acquire()`d and later `release()`d; the linearity checker is ~600 lines of OCaml ([Austral capability tutorial](https://austral-lang.org/tutorial/capability-based-security), [spec](https://austral-lang.org/spec/spec.html), [Introducing Austral](https://borretti.me/article/introducing-austral), [linear checker](https://borretti.me/article/how-australs-linear-type-checker-works)). Explicit motivation: constraining third-party dependencies → supply-chain resistance **[verified]** ([GitHub](https://github.com/austral/austral)).

**[inference]** Linearity gives Sema two extras ocap alone doesn't: (a) **revocation by consumption** — a capability used up in a `simulate` call cannot be replayed by a hallucinated retry; (b) **static auditability** — `grep` the signatures: any function whose type lacks `NetCap` provably never touches the network. That is the compile-time face of the BRIEF's guarantee map.

### 2.4 WASI Preview 2 / Component Model — the runtime substrate that already exists

**[verified]** WASI's design principles: *"WASI has no ambient authorities: no global namespaces at runtime and no global functions at link time"*; resource **handles** *"are unforgeable, meaning there's no way for an instance to acquire access to a handle other than to have another instance explicitly pass one to it"*; plus refusable **link-time capabilities** for functions that need no per-resource handle ([WASI DesignPrinciples.md](https://github.com/WebAssembly/WASI/blob/main/docs/DesignPrinciples.md)). WASI 0.2 rebuilt the syscall surface (filesystem, sockets, clocks, random) around typed WIT resources instead of POSIX fds ([WASI repo](https://github.com/webassembly/WASI), [security roadmap overview](https://www.systemshardening.com/articles/wasm/wasip3-security-roadmap/)).

**[inference]** Consequence for Sema: an ocap-shaped **component boundary already exists as a deployable artifact format**. Sema should be able to *compile a policy scope to a Wasm component whose imports are exactly the granted capabilities* — turning a language-level policy into a memory-isolated, link-time-enforced sandbox for untrusted/`native`-absorbed/generated code, portable across OSes. This is the strongest available enforcement for **generated code execution** (BRIEF §3.5's hardest case).

### 2.5 Capsicum — capability mode for UNIX processes

**[verified]** FreeBSD Capsicum: `cap_enter()` puts a process in capability mode (no global namespaces — no `open()` by path, no PID-addressed ops); file descriptors become capabilities refined by `cap_rights_limit()` (fine-grained rights like `CAP_READ`, `CAP_BIND`; see `rights(4)`); the Casper daemon proxies services the sandbox legitimately needs (e.g. DNS) ([Watson et al., USENIX Security 2010](https://www.usenix.org/legacy/event/sec10/tech/full_papers/Watson.pdf), [CACM retrospective](https://cacm.acm.org/research/a-taste-of-capsicum/), [Capsicum update 2019](https://freebsdfoundation.org/wp-content/uploads/2019/11/Capsicum-Update-2019.pdf)). Compiled into FreeBSD ≥10 by default; used by tcpdump, dhclient, etc. **[verified]**.

**[inference]** Capsicum's architectural lesson is the **broker pattern**: the confined party holds handles, a trusted broker performs pathful/ambient operations after policy evaluation. Sema's runtime should be that broker for its own confined scopes — the in-process equivalent of Casper.

---

## 3. OS enforcement: what a language runtime can actually pin down

A language-level construction stops *Sema code*. Native extensions, C-ABI libraries, and subprocesses execute outside the language's semantics, so the runtime must also drop OS-level rights. What each layer really gives you:

| Layer | Grain | Unprivileged? | Verified notes |
|---|---|---|---|
| **seccomp-bpf** | syscall numbers + scalar args | yes | Cannot dereference user pointers → no path-based policy; syscall-entry arg checks are TOCTOU-racy ([Linux seccomp docs](https://www.kernel.org/doc/html/latest/userspace-api/seccomp_filter.html), [Datadog eBPF hardening lessons](https://www.datadoghq.com/blog/engineering/ebpf-workload-protection-lessons/)) |
| **Landlock** | filesystem rights per path hierarchy; TCP bind/connect ports; since ABI 6 (Linux 6.12) **IPC scoping**: `LANDLOCK_SCOPE_SIGNAL`, `LANDLOCK_SCOPE_ABSTRACT_UNIX_SOCKET`, with pathname-UNIX-socket scoping in progress | **yes — a process sandboxes itself**; stackable, rules only ever tighten | [landlock(7)](https://man7.org/linux/man-pages/man7/landlock.7.html), [kernel docs](https://docs.kernel.org/userspace-api/landlock.html), [LWN pathname-socket scoping](https://lwn.net/Articles/1052264/), [Phoronix ABI 6](https://www.phoronix.com/news/Landlock-Scoping-Unix-Sockets) |
| **eBPF LSM (BPF-LSM)** | arbitrary policy at `security_*` hooks, kernel-resident state → **no user-pointer TOCTOU** (hooks run after copy-in) | needs CAP_BPF/root to load | [Tetragon hook docs](https://tetragon.io/docs/concepts/tracing-policy/hooks/), [Datadog lessons](https://www.datadoghq.com/blog/engineering/ebpf-workload-protection-lessons/) |
| **macOS** | Seatbelt/`sandbox-exec` profiles: deprecated-but-load-bearing (Chromium, Apple's own daemons use it; no documented CLI replacement — App Sandbox requires signing/entitlements and targets GUI apps) | partially | [HackTricks macOS sandbox](https://hacktricks.wiki/en/macos-hardening/macos-security-and-privilege-escalation/macos-security-protections/macos-sandbox/index.html), [Apple containerization issue #737](https://github.com/apple/containerization/issues/737), [Rowe, Sandboxing on macOS](https://bdash.net.nz/posts/sandboxing-on-macos/) |

**The Deno cautionary tale [verified]:** Deno is deny-by-default with scoped `--allow-read=./data`, `--allow-net=:8000`, etc. — but `--allow-run` subprocesses *"run as separate programs with their own permissions, not the restricted set you granted the Deno process"*, and `--allow-run=deno` lets a script relaunch itself `--allow-all`, escaping entirely ([Deno security docs](https://docs.deno.com/runtime/fundamentals/security/)). Node's permission model inherits the same gap. **[inference]** Moral: a runtime-flag permission model that does not *propagate into child processes via OS primitives* is theater at the subprocess boundary. Sema must wrap every `spawn` in an OS sandbox derived from the *spawning scope's* policy (Landlock self-restriction before exec on Linux; Seatbelt profile on macOS), and `spawn` itself must be a capability.

**[inference] Sema enforcement stack (defense in depth, weakest-to-strongest per threat):**
- **L0 — type/ocap construction** (compile time): capability-typed effects; untrusted scopes simply lack references. Stops all pure-Sema code, including generated Sema code, with zero runtime cost.
- **L1 — runtime capability objects** (the broker): unforgeable handles checked at the runtime's own syscall shims; policy meet evaluated once at scope entry, cached.
- **L2 — in-process OS self-sandbox**: Landlock ruleset + seccomp filter applied to policy-restricted worker threads/processes; on macOS, Seatbelt profiles. Needed because C-ABI/`native` code ignores L0/L1.
- **L3 — subprocess & component isolation**: generated code and low-trust packages execute in Wasm components (WASI p2 imports = granted capabilities) or forked, Landlocked processes. This is where "nothing it produces can ever execute" is enforced against even native escape.
- **L4 — fleet/host policy** (optional, ops): eBPF-LSM/Tetragon-class enforcement outside the runtime, for when the runtime itself is the adversary.

---

## 4. Information-flow control: LLM output is tainted *by type*

**[verified]** Jif extends Java with the **Decentralized Label Model**: every value's type carries a label `{owner: reader1, reader2}`; flows are checked mostly statically, policies are owned by principals rather than one central authority ([Jif homepage](https://www.cs.cornell.edu/jif/), [DLM docs](https://www.cs.cornell.edu/jif/doc/jif-3.3.0/dlm.html)). FlowCaml does the analogous thing for OCaml with full label inference ([Flow Caml manual](https://www.researchgate.net/publication/278627311_The_Flow_Caml_System_Documentation_and_user's_manual); survey: [Zdancewic, Language-based Information-flow Security](https://www.cs.uoregon.edu/research/summerschool/summer03/lectures/flow.pdf)).

Historical friction **[inference from the same literature]**: label annotation burden and label creep killed adoption for general software. But Sema's problem is narrower and label-inference-friendly: there are only a handful of *sources* (model outputs, network reads, file reads, FFI returns) and *sinks* (exec, spawn, network write, FFI call, `simulate` tool dispatch), and the runtime already plans to track provenance in its knowledge graph (BRIEF §3.9).

**2025–2026 revival for agents [verified]:**
- **FIDES** (Microsoft, [arXiv:2505.23643](https://arxiv.org/abs/2505.23643)) — an agent planner with dynamic taint-tracking over **a product lattice of confidentiality × integrity × type information**, deterministic policy enforcement, and primitives for selectively *hiding* information (quarantined extraction) to preserve utility; achieves "explicit secrecy" guarantees.
- **NeuroTaint** ([arXiv:2604.23374](https://arxiv.org/abs/2604.23374)) reframes taint propagation for LLM-internal flows and reports better source→sink detection than FIDES **[verified abstract-level]**.
- **MVAR** ([mvar-security/mvar](https://github.com/mvar-security/mvar)) — an OSS "deterministic prompt-injection defense via dual-lattice IFC with cryptographic provenance," explicitly built on FIDES/Jif/FlowCaml lineage; enforcement at execution sinks **[verified README claims only]**.

**[inference] Design consequence:** Sema strings should be `Text<τ>` where `τ` is an integrity label from a small lattice (`trusted ⊑ … ⊑ untrusted`), assigned **by construction at the source**: every `simulate`/model call returns `untrusted`-labeled values; label propagates through concatenation, formatting, flattening, and embedding operations automatically (the flattening semantics of BRIEF §3.1 make propagation total). Sinks (`exec`, `spawn`, `sql`, tool dispatch, `native` FFI) demand `trusted`. The only downgrade paths are explicit, logged **endorse** operations: schema-validated parses (contracts, §3.10), semantic verifier passes (§3.2), or human approval. This is Jif's machinery with agent-era sources/sinks — and unlike Jif, the annotation burden is near zero because sources and sinks are language constructs, not user annotations.

---

## 5. Prompt-injection containment by design: CaMeL and successors

- **Dual-LLM pattern [verified]**: Willison's 2023 pattern (privileged LLM plans, quarantined LLM sees untrusted data, only symbolic variables cross) had a real flaw: the quarantined side could still corrupt *values* that the privileged side then acts on ([Willison on CaMeL](https://simonwillison.net/2025/Apr/11/camel/)).
- **CaMeL** (Google DeepMind, [arXiv:2503.18813](https://arxiv.org/abs/2503.18813), *Defeating Prompt Injections by Design*) **[verified]**: the Privileged LLM compiles the trusted user query into **code in a restricted Python DSL**; a **custom interpreter** executes it, tracking data provenance and attaching **capabilities (metadata) to every value**; security policies are checked *before each tool call* over the arguments' capabilities; the Quarantined LLM parses untrusted data with no tool access. Untrusted data *"can never impact the program flow"* because control flow was fixed by the trusted plan. Result: 77% of AgentDojo tasks solved **with provable security** vs 84% undefended. Willison's caveats **[verified]**: policy-authoring burden ("AWS IAM"-like complexity risk) and approval fatigue remain the weak points.
- **Progent** ([arXiv:2504.11703](https://arxiv.org/abs/2504.11703)) **[verified]**: a JSON-Schema DSL for per-tool-call privilege policies with fallbacks, LLM-assisted policy generation, dynamic updates; AgentDojo attack success 41.2% → 2.2%.
- **FIDES** (§4) closes the residual *data-value corruption* channel with IFC labels rather than only per-call capabilities.

**[inference] The punchline for Sema:** CaMeL is a **language impersonating a harness** — a planner emitting programs in a capability-tracking interpreted DSL. Sema removes the impersonation: the "trusted plan" is ordinary Sema code written by the developer (or verified generated code); `simulate` *is* the quarantined LLM; value capabilities/taint labels are native types; the "custom interpreter enforcing policy at tool boundaries" is just the Sema runtime. Every CaMeL component has a named home in the BRIEF: control-flow integrity → ordinary compiled code; provenance graph → semantic runtime memory (§3.9); tool-call policy → `policy` (§3.5); quarantined parsing → `simulate` + contracts (§3.3/§3.10). The paper's measured cost (utility drop, policy burden) argues for Sema shipping a **standard-library policy prelude** (sane defaults per capability class) rather than making every user write IAM.

---

## 6. Policy-as-code semantics: what the `policy` expression language should be

- **Cedar** (AWS, [arXiv:2403.04651](https://arxiv.org/abs/2403.04651), [OOPSLA'24](https://dl.acm.org/doi/10.1145/3649835)) **[verified]**: an authorization DSL designed to be *expressive, fast, safe, analyzable*; implemented in Rust; **modeled in Lean 4 with machine-checked proofs** of key properties (e.g. forbid-overrides-permit, sound slicing) via verification-guided development ([How we built Cedar](https://www.amazon.science/publications/how-we-built-cedar-a-verification-guided-approach), [AWS Lean blog](https://aws.amazon.com/blogs/opensource/lean-into-verified-software-development/)); policies are **reducible to SMT** with a sound+complete symbolic compiler, so "no policy ever permits X" is automatically provable ([Cedar Analysis](https://aws.amazon.com/blogs/opensource/introducing-cedar-analysis-open-source-tools-for-verifying-authorization-policies/)). Deliberately **not Turing-complete**; no loops/recursion; total, terminating evaluation.
- **OPA/Rego** ([docs](https://www.openpolicyagent.org/docs/latest/policy-language/)) **[verified — docs]**: Datalog-derived, more expressive, hugely deployed for infra admission control; but general Rego is not decidably analyzable the way Cedar is **[inference from Cedar's own comparison, arXiv:2403.04651]**.
- **Progent** (§5) shows the agent-specific shape: per-tool constraints + fallback actions + runtime policy updates.

**[inference] Choice for Sema:** the *evaluation semantics* of `policy` should be Cedar-shaped — a total, terminating, non-Turing-complete condition language over (principal = scope/package identity, action = capability, resource = handle/path/host, context = labels, budgets) with `forbid` strictly overriding `permit`, so the compiler can (a) evaluate policies at compile time when arguments are static, and (b) discharge guarantee-map obligations by SMT ("under policy P, no reachable call has capability net.send with label untrusted"). Rego-style general logic belongs in the package manager's CI gates, not in the hot path.

---

## 7. Governed package manager: supply-chain evidence base

- **cargo-vet** ([how it works](https://mozilla.github.io/cargo-vet/how-it-works.html)) **[verified]**: audits as in-tree `audits.toml` records against named criteria (`safe-to-deploy`, `safe-to-run`); **delta audits** ("compute the smallest relevant diff" between an audited and a new version); an `exemptions` bootstrap list; **non-transitive imports** of other organizations' audit files (Google publishes theirs ([Google OSS blog](https://opensource.googleblog.com/2023/05/open-sourcing-our-rust-crate-audits.html))); no central infrastructure to compromise. Trust is *"independent of that party's trust choices"* — deliberately non-transitive ([FAQ](https://mozilla.github.io/cargo-vet/faq.html)).
- **cargo-audit / osv-scanner** — CVE/advisory matching against lockfiles; necessary but reactive ([RustSec](https://rustsec.org/), [OSV](https://google.github.io/osv-scanner/)).
- **Socket.dev** ([FAQ](https://docs.socket.dev/docs/faq), [intro](https://socket.dev/blog/introducing-socket)) **[verified]**: static **capability detection** per package — network (`fetch`, `net`, `dns`, `http`), filesystem, shell, `eval`, env access — and alerts on *capability diffs between versions* and on **new install scripts** ("rare and highly suspicious").
- **Capslock** (Google, [repo](https://github.com/google/capslock), [deps.dev integration](https://blog.deps.dev/capslock/)) **[verified]**: transitive call-graph analysis of Go packages to privileged stdlib operations → a machine-readable capability manifest per dependency; explicitly framed as least-privilege for imports; caveats acknowledge reflection/unsafe/cgo as escape hatches ([caveats.md](https://github.com/google/capslock/blob/main/docs/caveats.md)).
- **npm provenance + trusted publishing** ([npm provenance docs](https://docs.npmjs.com/generating-provenance-statements/), [GA announcement](https://blog.sigstore.dev/npm-provenance-ga/), [trusted publishers](https://docs.npmjs.com/trusted-publishers/)) **[verified]**: Sigstore-signed SLSA build provenance linking the artifact to source repo + CI workflow via OIDC identity, recorded in a public transparency log; trusted publishing (2025) removes long-lived tokens entirely and emits provenance by default.
- **[inference] Synthesis:** every ingredient of a *governed* package manager exists, but in four disconnected tools bolted around registries. None of them can **enforce** at runtime what they **detect** statically — Capslock/Socket can tell you a package can open sockets; they cannot stop it. A language whose packages *declare* capabilities in the manifest, whose loader *grants* only declared capabilities, and whose registry *verifies* declarations against Capslock-style transitive analysis closes the loop: capability declaration becomes load-bearing, not advisory.

---

## 8. Local prior art: Cortex's governed runtime (read from source)

**[verified — code read]** Cortex's `cortex code` bridge is a production harness-level ancestor of `policy`; files: [`policy_bridge.py`](../../../src/cortex_cli/code/policy_bridge.py), [`danger.py`](../../../src/cortex_cli/code/danger.py), [`claude_govern.py`](../../../src/cortex_cli/code/claude_govern.py). Mechanics worth inheriting:

1. **Layered `decide()` composition, most-restrictive-wins**: (1) a structural **danger floor** that denies irreversible/exfiltration actions *"no matter what policy says"*; (2) tamper guards (the governed agent cannot write its own governance overlay or rebind kill-switch env vars like `CORTEX_CLAUDE_GOVERNANCE`); (3) workspace write-root enforcement incl. shell-redirect targets; (4) the capability/package policy core; (5) posture (`plan/safe/off`).
2. **Fail-closed on staleness**: decisions evaluate against a **signed, versioned `PolicySnapshot`** (Ed25519 over exact payload bytes, TOFU-pinned key); expired snapshot ⇒ everything downgrades to approval; a persisted **monotonic version floor** defeats snapshot rollback replay.
3. **Normalized structural matching**: `danger.py` tokenizes pipelines and strips wrappers (`sudo`, `env`, `python -m pip`, absolute paths) so denylists match by basename — with an explicit comment admitting *"it is still a denylist and cannot be complete against a determined adversary… the per-session OS sandbox is the structural backstop."*
4. **Ungoverned-sibling gate**: spawning another agent binary (`claude`, `codex`) is itself a gated capability, because the child would start outside the hook overlay — Cortex's empirical rediscovery of the Deno `--allow-run` hole (§3).
5. **Write-then-run taint**: before executing a workspace script, the bridge re-scans the script's *current contents* through the danger classifier — a poor-man's dynamic taint check.
6. **Append-only JSONL audit** of every decision; approval gates with FIFO single-focus resolution; headless default approver = deny.

**[inference] Lessons for Sema:** Cortex proves the *decision architecture* (floor ≺ tamper ≺ scope ≺ policy ≺ posture; fail-closed; signed snapshots; audit-everything) and simultaneously demonstrates the ceiling of harness-level enforcement: every guard in `danger.py` is a regex/tokenizer arms race that the file itself calls incomplete. Sema should keep the architecture and replace the string-matching layers with type/ocap construction (L0/L1) and OS primitives (L2/L3) — the "structural backstop" Cortex's comments wish for.

---

## 9. Proposal: semantics of the `policy` construct

### 9.1 Model

- A **capability** is an unforgeable runtime value of built-in type `Cap<R>` (e.g. `Cap<fs.Read>`, `Cap<net.Connect>`, `Cap<proc.Spawn>`, `Cap<code.Exec>`, `Cap<model.Invoke>`), optionally attenuated (`cap.narrow(path: "./data")`). Capabilities appear in function **effect signatures**; a function whose signature lacks `Cap<code.Exec>` cannot execute code, checked at compile time (Austral/Pony lineage, §2.2–2.3).
- A **policy** is a named, first-class, *declarative* value in a Cedar-shaped total language (§6): `permit`/`forbid` rules over (scope, capability, resource, context-labels, budgets). `forbid` overrides `permit`; composition of nested policies is **lattice meet** (intersection of authority) — a child scope can only shrink.
- Every dynamic scope carries an **authority set** = (capabilities reachable) ∩ (policy meet of all enclosing `policy` attachments). The runtime broker (L1) consults it at every effect shim; the compiler erases checks it can discharge statically.

### 9.2 Attachment points

```sema
policy NoExec {                          // named declaration
  forbid cap: code.Exec
  forbid cap: proc.Spawn
  forbid cap: net.* where label(data) == untrusted
  budget model.tokens <= 200_000
}

@policy(NoExec)                          // 1. function/decl attachment
simulate fn summarize(doc: Text) -> Summary { ... }

with policy(NoExec) { ... }              // 2. block scope

module vendor.parser under policy(ThirdParty)   // 3. module/import attachment

[package.policy]                          // 4. manifest attachment (see §10)
capabilities = ["fs.read:./assets"]
```

**Transitivity rule [inference, from ocap connectivity]:** policies are **fully transitive over the dynamic extent**: every call, closure, spawned task, `simulate` invocation, and value *created* inside a scope inherits the scope's authority meet. Crossing into a callee never widens authority. There are exactly two widening constructs, both visible and audited: (a) **broker calls** — invoking a capability-bearing closure that was *passed in* from a wider scope (the ocap "introduction"; the closure's own authority was fixed at its creation site, CaMeL-style value capabilities make this safe); (b) `endorse`/`approve` label downgrades (§4). Notably this is where Sema must be stricter than lexical closure capture: a closure created under `NoExec` is *permanently* `NoExec`-bounded even if invoked from `main`.

### 9.3 The construction, end to end

Under `@policy(NoExec)`, a prompt-injected `simulate`:
1. holds no `Cap<code.Exec>`/`Cap<proc.Spawn>` — generated calls to `exec` are **compile-time type errors** in generated Sema and **missing broker handles** at runtime (L0/L1);
2. returns values labeled `untrusted` — any flow into an exec/spawn/SQL/tool sink anywhere in the program is an IFC type error unless explicitly endorsed through a contract/verifier (L0, §4) — this is what makes "nothing it *produces* can ever execute" hold even *outside* the scope;
3. if the scope calls `native`/C-ABI code, that code runs on a Landlock/seccomp/Seatbelt-restricted worker or in a WASI-p2 component whose imports are the authority set (L2/L3);
4. every denial, endorsement, and budget consumption is an event in the append-only audit log and the semantic runtime memory (§3.9), so `monitor` can alarm on authority-pressure drift (repeated denials = injection attempt signature) **[inference]**.

### 9.4 Interaction with `simulate`, self-healing, `testable`

- **`simulate`** is always implicitly quarantined (CaMeL's Quarantined LLM): tool access only through capabilities in its declared signature; outputs contract-checked (BRIEF §3.10) *then still labeled* — validation endorses **structure**, a semantic verifier or human endorses **intent** **[inference from FIDES's type×integrity product lattice]**.
- **Self-healing (§3.8)** is a governed act: the repair engine runs under a distinguished `policy(SelfHeal)` that grants `code.Patch` for the failing region only, requires the synthesized fix to pass `testable` + contracts, and forbids the repair context (which contains runtime data = possibly untrusted) from widening any policy or emitting endorsements. A prompt-injected exception message must not be able to social-engineer the healer into granting itself capabilities — the healer's authority is fixed *before* it reads the crash **[inference; this is CaMeL's control-flow-fixed-before-data rule applied to repair]**.
- **`testable`/compile-time verification**: because policies are Cedar-shaped and total, the compiler ships an SMT-backed `sema policy check` proving invariants ("no build of this program can write outside ./out"), and synthesized tests include **policy adversarial cases** (attempts to reach forbidden sinks from tainted sources) **[inference; feasibility = Cedar Analysis, §6]**.

---

## 10. Proposal: the governed package manager

**[inference, synthesizing §7 + Cortex's packagePolicy [verified]** (mode approval-first, allow/deny lists, trusted publishers/registries, `allowInstallScripts`, `requirePinnedVersions`, URL/git/local-source toggles — see `builtin_default_policies()` in [`policy_bridge.py`](../../../src/cortex_cli/code/policy_bridge.py))**:**

1. **Capability manifests are mandatory and load-bearing.** Every package declares `capabilities = [...]` in its manifest. The loader grants nothing else (Monte's entry-point-only IO, §2.1). A package with an empty manifest is pure computation and is *safe by construction* — the common case, free to install.
2. **Registry-side verification.** On publish, the registry runs Capslock-style transitive effect analysis (§7) against the declaration; Sema's own effect types make this exact rather than heuristic for pure-Sema code; `native`/FFI portions force a declared `ffi` capability and downgrade the package's trust tier.
3. **Provenance by default.** Sigstore-style keyless signing + transparency log + trusted publishing (npm 2025 model, §7); unsigned or provenance-less packages install only under explicit policy exception.
4. **Audit sharing, cargo-vet-shaped.** In-tree `audits/` records against criteria (`safe-to-deploy`, `capability-honest`), delta audits between versions, **non-transitive** imports of other organizations' audit sets.
5. **Diffs gate upgrades.** A version bump that *widens* declared capabilities or adds an install hook (Socket's highest-signal alert, §7) is a hard gate requiring re-audit/approval — capability-diff, not code-diff, is the review unit.
6. **Install-time = policy-evaluation-time.** `sema add` is itself a governed action evaluated by the same Cedar-shaped engine (Cortex's `package.install` capability [verified]): org policy can pin registries, forbid git/URL sources, require pinned versions, route unknown packages to approval.
7. **No install scripts.** Packages get no arbitrary code execution at install; build steps are declared, sandboxed (L3), and capability-scoped.

---

## Implications for Sema

1. **`policy` is two fused mechanisms, and both are needed.** (a) Capability/effect types (Pony/Austral/WASI lineage) make forbidden actions *unrepresentable* in Sema code; (b) a Cedar-shaped declarative layer decides *which* capabilities a scope gets and is statically analyzable by SMT. Checks-only designs (Cortex today, OPA sidecars, agent guardrails) are the ceiling Sema exists to break through; Cortex's own source comments concede the denylist arms race.
2. **Taint labels on LLM-derived data are non-negotiable and nearly free.** Sources and sinks are language constructs, so Jif's fatal annotation burden doesn't apply. `Text<untrusted>` flowing into an exec sink must be a *type error*; endorsement only via contracts/verifiers/approval. This—not the capability layer alone—is what makes the BRIEF's "nothing it produces can ever run" hold globally (CaMeL controls flow; FIDES shows values need labels too).
3. **Adopt CaMeL's split as language semantics**: fixed control flow from trusted code; `simulate` as the always-quarantined evaluator; per-value provenance capabilities; policy checks at every tool/effect boundary. Sema deletes CaMeL's interpreter by *being* it.
4. **The runtime must self-sandbox at the OS layer for everything the type system can't see** (C-ABI, subprocesses): Landlock+seccomp on Linux (Landlock is unprivileged and tighten-only — ideal), Seatbelt on macOS despite deprecation, WASI-p2 components as the portable strong cell for generated and low-trust code. A `spawn` that doesn't propagate policy into the child via OS primitives is the Deno hole; Cortex's ungoverned-sibling gate is the same bug found in the wild.
5. **Policy language must be total and analyzable, not Turing-complete.** Follow Cedar: forbid-overrides-permit, meet-only composition, Lean-style verified core semantics eventually. This feeds the BRIEF §7 guarantee map: policy conformance lands firmly on the *deterministic/verifiable* side.
6. **Ship a standard policy prelude.** CaMeL's and Willison's most credible criticism is IAM-grade authoring burden and approval fatigue. Defaults per capability class, capability-diff-only prompts, and budgets beat per-call questions.
7. **The package manager is the same policy engine at install time.** Mandatory capability manifests + registry-verified effect analysis + sigstore provenance + cargo-vet-style non-transitive shared audits + capability-diff upgrade gates. Sema can be the first ecosystem where "this dependency cannot touch the network" is a load-time guarantee, not a Socket.dev dashboard row.
8. **Keep Cortex's decision architecture as the runtime's spine**: layered most-restrictive-wins `decide()`, fail-closed on stale/unsigned policy, monotonic anti-rollback versioning, tamper-protected governance state (policy store outside every write-root; kill-switch env vars unsettable from governed code), and an append-only audit stream feeding `monitor` and the semantic runtime memory.
9. **Self-healing must be born governed**: fixed authority before reading the crash, patch-scoped `code.Patch` capability, mandatory re-verification, no endorsement power. Otherwise the self-healer is the best prompt-injection target in the language.

## Sources

- Miller, *Robust Composition* (2006) — https://papers.agoric.com/assets/pdf/papers/robust-composition.pdf
- Swasey et al., *Robust and Compositional Verification of Object Capability Patterns* — https://dl.acm.org/doi/10.1145/3133913
- awesome-ocap survey — https://github.com/dckc/awesome-ocap
- Monte / ocap web security — https://www.acigjournal.com/Utilizing-Object-Capabilities-to-Improve-Web-Application-Security,184282,0,2.html
- Clebsch et al., *Deny Capabilities for Safe, Fast Actors* — https://www.ponylang.io/media/papers/fast-cheap.pdf
- Pony tutorial, reference capabilities — https://tutorial.ponylang.io/reference-capabilities/reference-capabilities.html
- Austral capability-based security — https://austral-lang.org/tutorial/capability-based-security
- Austral spec / repo — https://austral-lang.org/spec/spec.html / https://github.com/austral/austral
- WASI Design Principles — https://github.com/WebAssembly/WASI/blob/main/docs/DesignPrinciples.md
- Watson et al., *Capsicum: Practical Capabilities for UNIX* — https://www.usenix.org/legacy/event/sec10/tech/full_papers/Watson.pdf
- Landlock — https://man7.org/linux/man-pages/man7/landlock.7.html / https://docs.kernel.org/userspace-api/landlock.html / https://lwn.net/Articles/1052264/
- seccomp — https://www.kernel.org/doc/html/latest/userspace-api/seccomp_filter.html
- Datadog, eBPF workload-protection lessons (TOCTOU/LSM hooks) — https://www.datadoghq.com/blog/engineering/ebpf-workload-protection-lessons/
- Tetragon hooks — https://tetragon.io/docs/concepts/tracing-policy/hooks/
- macOS sandbox status — https://github.com/apple/containerization/issues/737 / https://bdash.net.nz/posts/sandboxing-on-macos/ / https://hacktricks.wiki/en/macos-hardening/macos-security-and-privilege-escalation/macos-security-protections/macos-sandbox/index.html
- Deno security model — https://docs.deno.com/runtime/fundamentals/security/
- Jif / DLM — https://www.cs.cornell.edu/jif/ / https://www.cs.cornell.edu/jif/doc/jif-3.3.0/dlm.html
- Flow Caml manual — https://www.researchgate.net/publication/278627311_The_Flow_Caml_System_Documentation_and_user's_manual
- Zdancewic, *Language-based Information-flow Security* — https://www.cs.uoregon.edu/research/summerschool/summer03/lectures/flow.pdf
- Debenedetti et al., *Defeating Prompt Injections by Design* (CaMeL) — https://arxiv.org/abs/2503.18813
- Willison on CaMeL / dual-LLM — https://simonwillison.net/2025/Apr/11/camel/
- FIDES, *Securing AI Agents with Information-Flow Control* — https://arxiv.org/abs/2505.23643
- NeuroTaint, *Ghost in the Agent* — https://arxiv.org/abs/2604.23374
- MVAR runtime — https://github.com/mvar-security/mvar
- Progent — https://arxiv.org/abs/2504.11703
- Cedar — https://arxiv.org/abs/2403.04651 / https://www.amazon.science/publications/how-we-built-cedar-a-verification-guided-approach / https://aws.amazon.com/blogs/opensource/introducing-cedar-analysis-open-source-tools-for-verifying-authorization-policies/
- OPA/Rego — https://www.openpolicyagent.org/docs/latest/policy-language/
- cargo-vet — https://mozilla.github.io/cargo-vet/how-it-works.html / https://mozilla.github.io/cargo-vet/faq.html
- Google crate audits — https://opensource.googleblog.com/2023/05/open-sourcing-our-rust-crate-audits.html
- Socket.dev capability detection — https://docs.socket.dev/docs/faq / https://socket.dev/blog/introducing-socket
- Capslock — https://github.com/google/capslock / https://blog.deps.dev/capslock/
- npm provenance / trusted publishing — https://docs.npmjs.com/generating-provenance-statements/ / https://docs.npmjs.com/trusted-publishers/ / https://blog.sigstore.dev/npm-provenance-ga/
- Cortex governed runtime (local, verified by code read) — ../../../src/cortex_cli/code/policy_bridge.py, ../../../src/cortex_cli/code/danger.py, ../../../src/cortex_cli/code/claude_govern.py, ../../../.agents/rules/security-hardening.md
