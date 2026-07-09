---
title: Supervise & Heal
description: Governed self-healing in Sema — supervise scopes with restart budgets and fallbacks, and heal as the last rung behind a deterministic acceptance gauntlet.
---

`supervise` is Sema's structural recovery construct, and `heal` is its most powerful —
and most tightly governed — rung. Where an ordinary program crashes or silently
retries forever, a supervised scope follows a *fixed triage ladder*: clean-state
restart, then a contract-declared fallback, then — only if authorized — synthesized
repair that must pass the **same gate as a human commit** before it exists.

The design lesson, borrowed from Erlang, is that recovery policy is *structural*, not
a flag: supervision trees with blast-radius scoping and restart-intensity budgets.
And the LLM lesson is that intrinsic self-repair without external grounded feedback
often costs more than resampling and can degrade results — so healing is deliberately
the *last* option, gated hard.

## Why healing is a supervision-scope property

A program-wide "self-heal" mode is the wrong shape: it has no blast radius, no
restart budget, and no acceptance criterion. Sema makes healing a property of a
`supervise` scope with a fixed triage ladder and a deterministic acceptance
gauntlet. Recovery escalates only as far as it must, everything is journaled, and no
step is ever silent.

## Syntax

```sema
supervise ingest_workers:
    restart limit=3, window="30s"                # Armstrong first: clean-state retry
    fallback cached_summaries                    # contract-declared degraded mode
    heal budget=2, window="1h", scope=patch:     # synthesis is the LAST rung
        require passes(pre_patch_assure)         # frozen pre-patch obligations
        require passes(new_obligations)          # regenerated tests only add duties
        require replay(failing_trace)            # the crash must be reproduced fixed
        require monitors.conforming_after_burnin
        rollout shadow -> canary -> full
```

The supervised body follows these clauses in the same block. The verified
`finops-ledger` corpus wraps a whole reconciliation batch this way:

```sema
@LedgerOps
def run_reconciliation_batch(statement_path: str, ledger_path: str) -> LedgerRunSummary !{...}:
    supervise ledger_batch:
        restart limit=2, window="60s"
        fallback last_reconciliation_summary()
        heal budget=1, window="8h", scope=patch:
            require passes(pre_patch_assure)
            require passes(new_obligations)
            require replay(failing_trace)
            require monitors.conforming_after_burnin
            rollout shadow -> canary -> full
        statement = parse_statement_file(statement_path)
        expect ledger = import_ledger_snapshot(ledger_path):
            decisions = reconcile_statement(statement.lines, ledger)
            ...
        except ContractViolation as violation:
            alert("ledger snapshot failed its typed boundary", evidence=violation)
            return last_reconciliation_summary()
```

## The triage ladder

Recovery is *language semantics*, not application code, and it always escalates in
this fixed order:

1. **Clean-state restart** — `restart limit=N, window="…"`. Armstrong's first
   principle: most faults are transient, so retry from a clean state within the
   restart-intensity budget. Exhausting the budget escalates to the next rung.
2. **Contract-declared fallback** — `fallback <expr>`. A *declared degraded mode*: a
   known-good value or safe action. The `robotics-cell` cell falls back to
   `safe_stop()`; the ledger falls back to `last_reconciliation_summary()`. This is a
   graceful, contract-visible degradation, not an ad-hoc catch.
3. **Synthesized repair** — `heal`. The last rung, and off unless you opt in.

```sema
supervise robot_cell:
    restart limit=1, window="30s"
    fallback safe_stop()
    heal budget=1, window="12h", scope=patch:
        require passes(pre_patch_assure)
        require passes(new_obligations)
        require replay(failing_trace)
        require monitors.conforming_after_burnin
        rollout shadow -> canary -> full
```

## `heal`: repair behind a deterministic gauntlet

`heal` is legal **only inside `supervise`**. When the ladder reaches it, the healer
generates a repair candidate for the *blamed region and nothing else* and puts it
through the same gate a human commit would face — atomically, or it never existed.

### The gate clauses

Each `require` in the `heal` block is a **heal-clause builtin** (not a user
function), and the pass condition is evaluated against a *frozen* oracle:

- `require passes(pre_patch_assure)` — the pre-patch obligation set, **frozen before
  synthesis begins**. Post-heal baseline recapture is never part of the pass
  condition, so a healer cannot "fix" the test by moving the goalposts.
- `require passes(new_obligations)` — regenerated verification may only *add* duties,
  never remove them.
- `require replay(failing_trace)` — the original crash must be reproduced and shown
  fixed.
- `require monitors.conforming_after_burnin` — the site's [monitors](/governance/monitor/)
  must report `conforming` after burn-in.
- `rollout shadow -> canary -> full` — staged deployment of an accepted patch.

Repair candidates are generated with type-constrained decoding, so they are
well-typed by construction, and then must pass parse + type + contract + regenerated
verification + replayed failing trace.

### `heal` has zero endorsement power

This is the safety keystone. The healer runs under the site's [policy
envelope](/governance/policy/) with a **patch-scoped `code.patch` capability and zero
endorsement power** — a prompt-injection-driven heal is an *escalation-proof dead
end*. A healer cannot endorse untrusted data to `trusted`
([trust labels](/governance/provenance/)), cannot widen its own patch scope (that is a
distinguished human-approved transaction), and cannot add new functionality: `heal`
repairs the blamed region only. The brief's "software that grows" is served instead
through **descriptor-space regeneration** at [`simulate`](/neurosymbolic/simulate/)
sites — revising descriptors, budgets, and protocols grows behavior with *no*
code-write authority.

## Dynamic semantics: never silent

Context for the healer is assembled by a *deterministic, LLM-free, budgeted* query
over the semantic knowledge graph — stack trace + AST + descriptors + blame labels +
recent trace — so the healer holds real semantic context, not copy-pasted strings.
Patches are **versioned overlays in the code graph, never in-place file mutation**,
and every step lands in an append-only healing ledger with PROV-grade provenance.

Every outcome is a typed value:

```
HEALED | MITIGATED | REJECTED | ROLLED_BACK | ESCALATED | ABORTED
```

Healing is *never silent*: budget exhaustion escalates to humans (mandatory), and
every attempt — successful or not — is journaled.

## Failure modes

- **Restart budget exhausted** → escalate to the fallback rung.
- **Heal budget exhausted** → `ESCALATED` to humans, mandatory.
- **A repair candidate fails any gate clause** → `REJECTED`, atomically; the patch
  never existed.
- **Healer/workload compute contention** → the healer yields (resource governor).
- **Repair shifting the distribution its own monitors watch** → an acknowledged open
  metatheory question, watched rather than silently trusted.

## How it's checked

- `sema check <project>` validates that `heal` appears only inside `supervise` and
  that gate clauses use the heal-clause builtins.
- `sema assure <project> --grade gold` is the tier these examples target — the gauntlet and
  the frozen obligation set are verification-native.
- The healing ledger records every attempt with provenance, so an accepted patch is
  auditable and replayable.

## See also

- [Monitors & Drift](/governance/monitor/) — `monitors.conforming_after_burnin` and
  `degrade` as the model-swap alternative to a code patch.
- [Policies](/governance/policy/) — the patch-scoped envelope and `policy.change` as
  the only widening door.
- [Provenance & Trust](/governance/provenance/) — why zero endorsement power makes a
  hijacked heal a dead end.
- [Simulate](/neurosymbolic/simulate/) — descriptor-space regeneration, the sanctioned
  "growing software" path.
