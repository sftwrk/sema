---
title: Supervise & Heal
description: Governed self-healing in Sema — supervise scopes with enforced restart and heal budgets, an acceptance gauntlet over real predicates, staged/live/persistent patch application, and a journal record for every step.
---

`supervise` is Sema's structural recovery construct, and `heal` is its most powerful —
and most tightly governed — rung. Where an ordinary program crashes or silently
retries forever, a supervised scope follows a *fixed triage ladder*: clean-state
restart, then — only if you opted in — a synthesized repair that must pass an
acceptance gauntlet, and finally a contract-declared fallback on exhaustion.

The design lesson, borrowed from Erlang, is that recovery policy is *structural*, not
a flag: supervision scopes with blast-radius scoping and restart budgets. And the
LLM lesson is that intrinsic self-repair without external grounded feedback often
costs more than resampling and can degrade results — so healing is deliberately the
*last* option, budgeted and gated.

## Why healing is a supervision-scope property

A program-wide "self-heal" mode is the wrong shape: it has no blast radius, no
restart budget, and no acceptance criterion. Sema makes healing a property of a
`supervise` scope with a fixed triage ladder and a journaled acceptance gauntlet.
Recovery escalates only as far as it must, everything is journaled, and no step is
ever silent.

## Syntax

**Non-runnable sketch.** Supervision-shape sketch, not runnable: cached_summaries, batch_work, smoke_suite_passes and regression_detected must be real application functions, not no-op gates. The complete bounded recovery program follows below.

```text
def run_batch() -> str:
    supervise ingest_workers:                # a block inside a function body
        restart limit=3, window=60s          # Armstrong first: clean-state retry
        fallback cached_summaries()          # contract-declared degraded mode
        heal attempts=2, window=1h:          # synthesis is the LAST rung
            require smoke_suite_passes()     # gates are ordinary boolean expressions
            require not regression_detected()
            rollout shadow -> canary -> full # stages recorded in the journal
        return batch_work()                  # the supervised body follows the clauses
```

The config clauses come first, as *direct* lines of the `supervise:` block that
holds the work they protect. The vocabulary is closed, and `sema check` rejects
(and load refuses) anything else:

- **`restart`** takes only `limit=N` and `window=D`; **`heal`** takes only
  `attempts=N` and `window=D` (duration literals, not strings) — the windows are
  enforced sliding windows. `heal scope=` and `heal budget=` are rejected, as are
  kwargs on the `supervise` line itself (`supervise s restart=2:` → write
  `restart limit=2` inside).
- A `heal:` block holds only `require <gate>` lines and `rollout a -> b`.
  `restart`/`fallback`/`heal` nested under an `if` (never read), `rollout` outside
  `heal:`, and `lane`/`enter` (unknown statements) are errors.

## Execution order

What actually happens at runtime, with the journal record written at every edge:

**Non-runnable sketch.** Non-runnable architecture diagram; arrows describe control flow, not executable source.

```mermaid
flowchart TD
    E["supervise &lt;scope&gt;: entered"] -->|"journal: supervise.enter"| A["run the body (attempt n)"]
    A -->|"no failure"| OK["scope completes normally"]
    A -->|"journal: supervise.failure"| R{"restart limit\nleft?"}
    R -->|"yes — journal: decision restart"| A
    R -->|"exhausted"| H{"heal declared and\nattempts &lt; budget?"}
    H -->|"yes"| G["heal gauntlet:\nmodel proposes a minimal patch"]
    G --> Q{"all require gates hold?\n(each gate journaled:\ndecision heal.gate)"}
    Q -->|"accepted — journal: modification heal.patch\nstages journaled: decision heal.rollout"| M{"apply mode"}
    M -->|"live / persistent — hot-swap;\njournal: decision heal (retry)"| A
    M -->|"staged (default) — recorded\nfor external application"| F
    Q -->|"any gate fails — patch rejected"| F{"fallback\ndeclared?"}
    H -->|"no — budget spent\nor no heal clause"| F
    F -->|"yes — journal: decision fallback\n(value evaluated, then returned)"| C["callable returns fallback;\ncaller may continue"]
    F -->|"no"| X["failure re-raised\nto the caller"]
```

<img class="diagram diagram-light" src="/diagrams/supervise-flow-light.svg" alt="Supervise execution order: entering the scope journals supervise.enter; each body failure journals supervise.failure; while restart limit remains, decision restart re-runs the body; on exhaustion, if heal is declared and gauntlet attempts remain under budget, the model proposes a minimal patch and every require gate is journaled as decision heal.gate; an accepted patch is journaled as modification heal.patch with rollout stages as decision heal.rollout, and in live mode hot-swaps and re-runs the body; otherwise the declared fallback is evaluated, journaled as decision fallback whose value returns from the enclosing callable; its caller may continue — or the failure is re-raised when no fallback exists." />
<img class="diagram diagram-dark" src="/diagrams/supervise-flow-dark.svg" alt="Supervise execution order: entering the scope journals supervise.enter; each body failure journals supervise.failure; while restart limit remains, decision restart re-runs the body; on exhaustion, if heal is declared and gauntlet attempts remain under budget, the model proposes a minimal patch and every require gate is journaled as decision heal.gate; an accepted patch is journaled as modification heal.patch with rollout stages as decision heal.rollout, and in live mode hot-swaps and re-runs the body; otherwise the declared fallback is evaluated, journaled as decision fallback whose value returns from the enclosing callable; its caller may continue — or the failure is re-raised when no fallback exists." />

Two consequences worth reading twice:

- **Fallback returns from the enclosing callable.** `fallback <expr>` is
  evaluated once and journaled; its value is the callable's recovery result.
  Code after the `supervise` block in that callable does not run on this path.
  A caller may continue after receiving the fallback value.
- **The body re-runs from the top on every restart** — clean-state retry means
  the whole supervised body, not the failing statement.

## Clause table: enforced vs recorded

| Clause | Semantics | Status |
| --- | --- | --- |
| `restart limit=N` | At most N clean re-runs of the body per scope entry; each one journals `decision: restart` | **Enforced** |
| `restart window=60s` | Sliding restart-intensity window: only restarts within the window count toward `limit` | **Enforced** |
| `fallback <expr>` | On exhaustion: evaluated once, journaled (`decision: fallback`), returned from the enclosing callable | **Enforced** |
| `heal attempts=N:` | At most N gauntlet attempts per scope entry. Non-positive or non-integer counts are a typed error — fail-closed, never a silent default | **Enforced** |
| `heal window=1h` | Sliding heal-rate window: only attempts within the window count toward `attempts` | **Enforced** |
| `rollout a -> b -> c` (inside `heal:`) | Deployment stages of an accepted patch, journaled as `decision: heal.rollout` per stage | Journal-recorded (observed) only |

## The heal gauntlet

When restarts are exhausted and the gauntlet budget (`heal attempts=N`) has attempts
left, the runtime:

1. **Proposes a patch.** The failure (error, location, source context) is packed
   into a prompt and the configured model is asked for a *minimal* fix, capped at
   128 output tokens. The call and the proposal are journaled
   (`decision: model.invoke`, `decision: heal.suggestion`). With no generation
   model configured, invocation fails typed unless `[engine] deterministic = true`
   explicitly selects the test engine. Its fixture proposal is not a real repair;
   the same gates still decide whether it is admitted.
2. **Evaluates every gate.** Each `require` in the `heal:` block is an ordinary
   boolean expression evaluated in the enclosing scope. Every gate lands in the
   journal as `decision: heal.gate` with its source text and `pass`/`fail`
   result. A gate that raises is a failed gate — fail-closed.
3. **Accepts or rejects atomically.** Any failed gate rejects the candidate
   (`decision: heal` with `verdict: rejected`) and the ladder falls through to
   `fallback`. If every gate holds, the patch is journaled as a substantial
   modification (`modification: heal.patch`, status `staged` or `applied`), and
   each `rollout` stage is journaled as `decision: heal.rollout`.
4. **Applies per the configured mode** — see the next section. A hot-swapped
   patch (`live` or `persistent` mode) re-runs the body (journaled as
   `decision: heal` with `attempt`/`of` counters against the budget); a
   `staged` one is recorded for external application and the scope recovers via
   `fallback`.

A hot-swapped patch that fails again re-enters the ladder and may trigger another
gauntlet run — until `attempts=N` is spent, after which the scope falls through to
`fallback` (or re-raises).

:::caution[Target spec, not today's builtins]
The language spec (§5.11) sketches a vocabulary of gate *builtins* —
`passes(pre_patch_assure)`, `passes(new_obligations)`, `replay(failing_trace)`,
`monitors.conforming_after_burnin`. **None of these exist yet.** A `require`
gate is a plain expression: if you write the spec's builtins today, each gate
raises `NameError`, lands in the journal as `result: "error"` with the message,
and the candidate is rejected — deterministically, but for the wrong reason.
Write predicates
that exist: call your own smoke checks, inspect real state, compare real
values. The builtin gauntlet vocabulary is target spec and will be documented
when it is enforced.
:::

## Applying a patch: `staged`, `live`, `persistent`

Patch *acceptance* (the gauntlet) and patch *application* are separate switches.
Application is governed by `[heal] apply` in `sema.toml`, overridable by the
`SEMA_HEAL_LIVE` environment variable:

| Mode | `[heal] apply` | `SEMA_HEAL_LIVE` | What an accepted patch does |
| --- | --- | --- | --- |
| **staged** (default) | `"staged"` | `0`, `false`, `off`, `staged` | Recorded in the journal only (`modification: heal.patch`, status `staged`). Running code is never rewritten; applying the patch stays an external, human path. |
| **live** | `"live"` | `1`, `true`, `live`, `in-process`, `ephemeral` | Erlang-style in-process hot swap: the patched function body replaces the running one and the supervised body re-runs. Ephemeral — gone at process exit. |
| **persistent** | `"persistent"` | `persistent`, `persist`, `durable` | Live, plus the patch is committed to a hash-chained durable ledger, replayed at load, and managed via `code.patches()` / `code.revert()`. |

Both switches parse **fail-closed**: any other value is a typed error at startup
(`SEMA_HEAL_LIVE must be staged|live|persistent (or 0|1)`), never a silent
default. Unknown values never grant self-modification authority.

## Debugging a supervise block

The debugger is honest about what can and cannot fire inside `supervise`:

- **Breakpoints in the supervised body fire on every attempt.** The statement
  hook runs per statement per attempt, so a breakpoint in the body pauses on
  the first run *and* on each restart — you can watch the state the retry sees.
- **Breakpoints on config-clause lines never fire — and now say so.** Lines
  holding `restart`, `fallback`, and everything inside a `heal:`
  body are configuration consumed when the scope is set up; the heal gates are
  evaluated by the gauntlet, outside the statement hook. A breakpoint set there
  verifies as `false` with an honest reason instead of silently never
  triggering.
- **The fallback expression is hookless, but the functions it calls are not.**
  You cannot break on the `fallback cached_summaries()` line itself; set the
  breakpoint inside `cached_summaries` and it pauses normally when the ladder
  reaches the fallback rung.
- **Live patches are journal-only sources.** A hot-swapped body is not
  registered into the debugger's source map, so stepping through a live-patched
  function is line-misaligned relative to the file on disk, and debug snapshots
  record `none_at_publication` for its source. For post-mortem patch debugging
  use **persistent** mode: ledger patches are immutably captured as
  `patch:<id>` snapshot origins, so the source the process actually ran is the
  source you step through.

## Worked example: failure → restart → heal rejected → fallback

A complete program, run under the deterministic engine
(`[engine] deterministic = true`) with the default `staged` apply mode. The body
always fails; the restart budget is spent; the gauntlet proposes a patch, one gate
rejects it; the fallback returns to the caller:

**Complete executable project — [`governance-supervise-3`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture. Explicit `[engine] deterministic = true` is test mode, not real model inference.

```sema
def parse_batch(path: str) -> int !{}:
    ensure 1 == 2                    # the batch always fails: drives the ladder
    return 0

def run_batch() -> int !{model.invoke, observe.record}:
    supervise ingest:
        restart limit=1
        fallback 0
        heal attempts=1:
            require 1 == 1           # first gate holds ...
            require 1 == 2           # ... second gate rejects the candidate
            rollout shadow -> canary -> full
        return parse_batch("statements.csv")

def main() -> None !{model.invoke, observe.record}:
    recovered = run_batch()
    ensure recovered == 0
    print("recovered; caller continues after fallback")
```

The acceptance criterion is the caller's recovery line after receiving 0.
The following schematic journal records illustrate the expected ladder (sequence
numbers, paths and proposal text are not a captured run or golden output). The corrected current
example returns from `run_batch` on fallback and prints in its caller:

**Foreign/configuration example — not standalone Sema.** Illustrative output data, not executable Sema or a fresh verification record.

```json
{"seq": 2,  "kind": "supervise.enter",   "scope": "ingest"}
{"seq": 3,  "kind": "supervise.failure", "scope": "ingest", "attempt": "0", "error": "ContractViolation: ensure failed in parse_batch(): 1 == 2 [main.sema:2:12]"}
{"seq": 4,  "kind": "decision", "decision": "restart",   "scope": "ingest", "attempt": "1", "of": "1"}
{"seq": 5,  "kind": "supervise.failure", "scope": "ingest", "attempt": "1", "error": "ContractViolation: ensure failed in parse_batch(): 1 == 2 [main.sema:2:12]"}
{"seq": 6,  "kind": "decision", "decision": "heal",      "scope": "ingest", "verdict": "attempt", "attempt": "1", "budget": "1", "window": ""}
{"seq": 7,  "kind": "decision", "decision": "model.invoke", "verdict": "ok", "model": "builtin-mock", "backend": "deterministic-mock", "max_tokens": "128", "prompt_preview": "A supervised Sema scope failed. Propose the minimal fix. ## Error **ContractViolation** — ensure…"}
{"seq": 8,  "kind": "decision", "decision": "heal.suggestion", "scope": "ingest", "patch_preview": "(configure [models] generate for a heal suggestion)"}
{"seq": 9,  "kind": "decision", "decision": "heal.gate", "scope": "ingest", "gate": "1 == 1", "result": "pass"}
{"seq": 10, "kind": "decision", "decision": "heal.gate", "scope": "ingest", "gate": "1 == 2", "result": "fail"}
{"seq": 11, "kind": "decision", "decision": "heal",      "scope": "ingest", "verdict": "rejected", "reason": "a required acceptance gate did not hold"}
{"seq": 12, "kind": "decision", "decision": "fallback",  "scope": "ingest", "value": "0"}
{"seq": 13, "kind": "print",    "text": "recovered; caller continues after fallback"}
```

Read the ladder off the records: one failure per attempt (`supervise.failure`),
one `decision: restart` while the limit lasts, the gauntlet's model call and
suggestion, one `decision: heal.gate` per gate with its verbatim source text, the
atomic rejection, and the journaled fallback value returned to the caller. Note what is
*absent*: no `modification: heal.patch` and no `decision: heal.rollout` — a
rejected candidate stages nothing and rolls out nothing.

## Journal records

| Record | When | Fields to know |
| --- | --- | --- |
| `supervise.enter` | Scope entered | `scope` |
| `supervise.failure` | A body attempt failed | `scope`, `attempt`, `error` |
| `decision: restart` | Clean re-run while `limit` lasts | `attempt`, `of` (the limit) |
| `decision: heal` (`verdict: attempt`) | Gauntlet begins | `attempt`, `budget`, recorded `window` |
| `decision: model.invoke` | The patch-proposal model call | `backend`, `max_tokens` (128), `prompt_preview` |
| `decision: heal.suggestion` | The proposed patch | `patch_preview` |
| `decision: heal.gate` | Each `require` gate | `gate` (source text), `result: pass\|fail\|error`, `error` (the raised message, if any) |
| `modification: heal.patch` | All gates held | `status: staged\|applied`, the patch |
| `decision: heal.rollout` | Each rollout stage of an accepted patch | `stage` |
| `decision: heal` (`verdict: applied`) | Hot-swapped patch re-runs the body | `attempt`, `of` (the heal budget) |
| `decision: heal` (`verdict: rejected`) | A gate failed | `reason` |
| `decision: fallback` | Fallback evaluated once; enclosing callable returns | `value` (journaled, then returned) |

## How it's checked

- `sema check` validates that `restart`/`fallback`/`heal` appear only as direct
  lines of a `supervise:` block, that `heal:` holds only `require`/`rollout`, and
  rejects every unimplemented spelling (`heal scope=`, `heal budget=`, kwargs on the
  `supervise` line, `rollout` outside `heal:`, `lane`, `enter`). Windows are
  duration literals (`window=60s`), never strings.
- `heal attempts=` is validated at runtime, fail-closed: a non-positive or
  non-integer budget raises a typed `HealConfigError` that even the scope's own
  `fallback` does not swallow — never a silently clamped value.
- Every attempt — restart, gate verdict, acceptance, rejection, rollout stage,
  fallback — is a journal record in the hash-chained run journal, so a healing
  episode is auditable and replayable after the fact.

## See also

- [Monitors & Drift](/governance/monitor/) — drift verdicts and `degrade` as the
  model-swap alternative to a code patch.
- [Policies](/governance/policy/) — the policy envelope healing runs under.
- [Provenance & Trust](/governance/provenance/) — trust labels and why untrusted
  data cannot be endorsed by a healer.
- [Reflection & Staged Code](/guides/reflection/) — `code.patches()`,
  `code.revert()`, and the staged-code path that patch application shares.
