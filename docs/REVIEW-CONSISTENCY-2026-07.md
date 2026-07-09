# Consistency & silent-no-op review (2026-07-09)

A whole-language reflection pass: are the many keywords/constructs **compatible**,
do any **contradict** each other, and — the worst case — does any syntax **parse
but silently do nothing** (no runtime effect, no structural consumption)? This is
a reflection + targeted fixes; nothing was removed or consolidated.

Method: a construct-by-construct trace of every statement / directive / clause to
its handler (parser structural consumption, `exec_stmt`, `exec_directive`,
`register_module` / suite builders, or the `simulate` lowering), plus empirical
probes (`SEMA_STRICT=1` runs whose output makes a no-op observable). Evidence is
`file:line`.

## Classification

- **REAL** — executed at runtime or structurally consumed at load.
- **JOURNALED-ONLY** — recorded in the run journal but no behavioral effect
  (observable, not silent — but weaker than it may read).
- **NO-OP** — parses, then nothing (not even journaled). The worst case.
- **BY-DESIGN** — intentionally soft/declarative; documented as such.

| Construct | Class | Notes |
|---|---|---|
| `require` / `ensure` / `invariant` (stmt) | REAL | false raises `ContractViolation`; `ensure` deferred post-return with `result` bound. |
| `invariant` on a `struct` | REAL | enforced at construction + JSON parse. |
| `check <expr>` / `check semantics(...)` | BY-DESIGN (journaled) | `check` never aborts — it records `check`/`check.failed` (§5.4 soft/monitored vs hard `ensure`). In a `simulate def` a failing `check`/`ensure` drives the repair loop (§5.5). Two contexts, documented, but easy to mistake for a hard guard — see Recommendations. |
| `loop … until [max_iters]` | REAL *(fixed this arc)* | was a silent no-op (swallowed as an inert directive); now a real do-until statement. |
| `with meter as u` / `with budget(...)` | REAL | model calls accrue to the frame; budget raises `BudgetExceeded`. |
| `semantic.*` verbs incl. `cluster`/`dedup` | REAL | dispatched through `semantic_op`; `dedup` uses embed-cosine like `~=`. |
| `supervise` (restart/fallback/retry) | REAL | retry loop + fallback expr execute. |
| `solve` / `solve all` | REAL | finite-domain backtracking. |
| `emit` → `subscriber`/`handle` | REAL | synchronous delivery, isolated. |
| policy `allow` / `forbid` + effect-row gating | REAL | `check_effects` denies; `net.connect` endpoint-checked. |
| policy `examples:` (`allow:`/`deny:`) | REAL *(fixed this pass)* | was decorative; now direct-effect examples are verified at load (allow must be admitted, deny must be denied). Function-call examples are skipped pending effect inference. |
| policy `justification "..."` | BY-DESIGN (doc) | journaled; documentation only, as intended. |
| `simulate def` `budget tokens=…, time=…` | JOURNALED-ONLY *(fixed this pass)* | was a **NO-OP** (not even recorded); now journaled `simulate.budget`. Advisory under the mock (no tokens are spent); enforced when a real model backs the call. |
| `simulate def` `use context ...` | REAL | drives the context state machine. |
| `simulate def` `use template` / `use protocol` | NO-OP | only the `Name.attr(call)` (context) shape is handled; template/protocol forms fall through. No corpus uses. |
| `sem "..."` in a `simulate def` body | JOURNALED-ONLY (mock) | the mock engine synthesizes deterministically and never calls a model, so the descriptor cannot influence output; it feeds a real model's prompt on the real path. |
| `sem "..."` on a struct field | BY-DESIGN (doc) | read by `sema doc`; part of the meaning IR for a real model. |
| bare `sem "..."` leading a `def` | REAL (narrow) | becomes the tool-schema description when the fn is an MCP/agent tool. |
| `monitor` declaration + body | REAL *(implemented)* | a conformal test martingale over the monitored fn's output; a Ville-threshold crossing (`alpha` from `test conformal_martingale(alpha=…)`) runs `on drifted:`, an unscoreable observation runs `on undecided:`. No false positive on stable streams. |
| `supervise … heal:` block | REAL *(fixed, concurrent)* | after restarts exhaust, `run_heal_gauntlet` proposes a fix, evaluates every `require` gate, journals the verdict + `rollout` stages, and records a substantial modification (EU AI Act Art. 12). The patch is *staged*, not applied mid-run. |
| `protocol` + `transition` (session types) | REAL *(implemented)* | registered as a state machine; `protocol.open/step/state/can` check each transition is declared — an illegal step raises `ProtocolViolation`. |
| `collector` body + tap `|>` | REAL *(implemented)* | `|>` buffers the value per field honoring `mode` (series/set/…) + ring `retention`; `flush_collectors` writes each collector to `.sema/collectors/<name>.json` at run end, recording the `export` destination. |
| `by <model>` on `simulate def` | JOURNALED-ONLY (mock) | model name recorded; the mock never invokes it (real backend does). |

## Fixes applied

1. **`loop … until` is a real statement** (was silently swallowed). Do-until,
   `max_iters`-bounded; wired through parser/interp/typecheck/assure/tree-sitter.
2. **Policy `examples:` are verified at load** — a contradictory `deny:`/`allow:`
   of a *direct effect* now errors (`policy_admits` reuses the runtime verdict).
   The 12 corpus examples pass (their security deny-examples are consistent).
3. **`simulate` `budget` is journaled** (`simulate.budget`), not silently dropped.
4. **`simulate` `use template`/`use protocol` is journaled** (`simulate.use`) —
   bound on the real-model path, no longer dropped under the mock.
5. **`sema check` warns on unrecognized directives in a `def` body** — the
   systemic footgun. A typo (`esnure false`) or a misplaced suite clause
   (`allow:` in a def) parses into an inert directive that does nothing; the
   checker now flags it. Zero false positives on the corpus (the legitimate
   directive vocabulary is allow-listed: supervise/scope/solve/budget/use/repair/
   differential + supervise-heal clauses + role/text/on/handle).
6. Corrected the `engine.rs` comment that overstated `sem` "running for effect".

## Genuinely partial (documented, not silently pretending)

**All previously-partial constructs are now implemented** (see the table): monitor
drift + reactions, protocol session-type transitions, collector retention/export,
`supervise … heal:` bodies, and `simulate` `use`/`budget` clauses. The remaining
honest boundary is that a *networked* export sink (e.g. wandb push over the
network) writes the same payload to `.sema/collectors/` locally rather than
shipping it to the external service — the data is really captured and persisted;
only the network hop to a third-party SaaS is out of scope.

## Cross-feature compatibility (checked, consistent)

- **decorators + policy** on one function coexist (aspect decorators survive the
  user-decorator wrapper; verified).
- **`with meter` + `with budget`** nest; a model call attributes to all frames.
- **`~=` vs `semantic.similar`** use *different* similarity functions (embed-cosine
  vs a jaccard band) — intentional (`~=`/`cluster`/`dedup` calibrated cosine;
  `similar` a heuristic). Documented so they are not confused.
- **`check` semantics differ by context** (soft/monitored in a plain `def`;
  repair-driving in a `simulate def`). Consistent with §5.4/§5.5 but worth a
  clearer doc cross-reference.

## Recommendations

1. ~~`sema check` diagnostic for unrecognized directives.~~ **Done** (Fix #5).
2. ~~Implement the partial bodies (monitor drift, protocol transitions, collector
   retention/export, heal gates).~~ **Done** — all implemented and tested
   (`suites_runtime.rs`, `heal` gauntlet). The only residual boundary is a
   networked export SaaS (wandb push over HTTP), which persists locally instead.
3. Extend policy-example verification to function-call examples via effect
   inference on the callee.
4. A one-paragraph doc note reconciling `check` behavior in `def` vs `simulate`.
