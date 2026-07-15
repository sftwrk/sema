# Quarks workflow engine — executable-upstream parity slice

This example ports the pinned Quarks 15-phase `RunService` vertical slice to
native Sema agents and one durable circuit, and proves parity by EXECUTING the
pinned upstream engine, not by re-modeling it.

Pinned upstream: `/Users/xpitfire/workspace/omegaXiv-v3/quarks` at commit
`6ec748e25c00d89a2a66ff4d6228a0cb333c32c1` (override with
`QUARKS_UPSTREAM_DIR`). The checkout is treated as immutable.

## What is ported

The frozen `research-default` graph (15 phases, dense dependency DAG from
`app/assets/graphs/research-default/graph.yaml`) driven with the pinned engine
semantics of `app/application/runs/service.py`:

- graph-order frontier scheduling (`RunScheduler.next_ready`);
- the review-driven macro loop (B1): a contract-passing `review_feedback`
  output whose `decision` is `iterate` invalidates the completed set back to
  the earliest named loop target (frontier + transitive downstream, in
  completed order — `_invalidate_from_frontier`) and re-drives, stamping the
  compacted iteration context (`fix_plan`, `loop_targets`, `loop_reason`,
  `resume_target_phase`, prior output phases — `_build_iteration_context`);
- resume rehydration: a workspace checkpoint after every passed phase
  (`_record_resume_checkpoint`), and a restart that rolls the fresh workspace
  forward from the recorded checkpoint (`acquire(resume_snapshot=…)`) so no
  committed phase re-executes;
- the upstream best-effort settle (`_maybe_macro_iterate -> None`): an
  exhausted loop budget or an iterate naming no in-graph target commits the
  review and lets the run proceed to packaging and COMPLETE.

## Divergence profiles

| profile   | budget exhausted            | no usable redrive target      |
|-----------|-----------------------------|-------------------------------|
| `default` | best-effort settle, run COMPLETES (matches pinned upstream) | best-effort settle, run COMPLETES (matches pinned upstream) |
| `strict`  | fail closed: `status=failed`, `settle={fail_closed, budget_exhausted}`, review never committed, packaging never runs | fail closed: `status=failed`, `settle={fail_closed, no_usable_target}` |

The strict rows are the ONLY intentional divergence and exist as an explicitly
named Sema safety profile; the default profile is byte-identical to the
executed upstream on every scenario.

## Canonical trace

`main()` emits one canonical JSON line per scenario (sorted keys, compact
separators): executions (seq/phase/iteration/segment/verdict), invalidations
(frontier/kept/dropped), iteration contexts, checkpoint boundaries
(`N@phase`), rehydrations, loop budget/iterations, settle state, final status.

Scenario order: `happy_path`, `redrive_after_invalidation`,
`snapshot_restart_rehydrate`, `best_effort_budget_exhausted`,
`best_effort_no_target`, then strict-profile `strict_budget_exhausted`,
`strict_no_target`.

## The oracle actually runs upstream

`oracle/quarks_upstream_oracle.py` imports the pinned checkout and drives the
real `RunService` through upstream's own hermetic seams
(`tests.application.runs.conftest`: scripted `FakeHarnessGateway`, in-memory
stores, frozen validation specs), with recording taps subclassed over the
invalidation/iteration-context/settle methods and a snapshot-capable fake
sandbox registry (`QUARKS_RESUME_REHYDRATION=1`) for the snapshot scenario.
It verifies `git rev-parse HEAD` against the pin and emits provenance
(engine SHA, interpreter, dependency pins) on stderr.

Oracle interpreter: a Python >= 3.14 venv with pinned
`pydantic==2.13.0 pydantic-settings==2.14.0 pyyaml==6.0.3 jinja2==3.1.6
structlog==25.5.0 pydantic-ai-slim==1.14.1` (see the header of the oracle
script). Default location `~/.cache/sema-quarks-oracle/venv/bin/python3`,
override with `QUARKS_ORACLE_PYTHON`. Recreate it with:

```sh
uv venv --python /opt/homebrew/bin/python3.14 ~/.cache/sema-quarks-oracle/venv
uv pip install --python ~/.cache/sema-quarks-oracle/venv/bin/python3 \
  pydantic==2.13.0 pydantic-settings==2.14.0 pyyaml==6.0.3 jinja2==3.1.6 \
  structlog==25.5.0 pydantic-ai-slim==1.14.1
```

## Durability is native

The whole scenario suite runs inside one durable circuit (`run_suite`); every
phase execution is an agent leaf with a content-keyed memo. The parity test
forks the immutable completed run from its final checkpoint: every committed
phase execution replays as `work.memo_hit` in a new durable run —
byte-identical output, zero re-executed leaves. The in-model restart boundary
additionally proves the
engine-level semantics: live workspace materials die at the restart and come
back ONLY from the recorded checkpoint, gated by a fail-closed dependency
materials check before every phase execution.

## Gates

- `cargo test -q -p sema-runtime --test quarks_workflow_parity` — executes the
  pinned upstream oracle and compares canonical JSON byte-for-byte. A missing
  upstream checkout or oracle interpreter FAILS the test; the only skip path is
  the explicit `SEMA_QUARKS_PARITY_ALLOW_MISSING_UPSTREAM=1` developer
  override (never set in CI; a skip is a wave failure).
- `sema check`, `SEMA_STRICT=1 sema run`, `sema assure` (silver) on this
  project — the deterministic mock provider is in-module
  (`@provides("agent.execute")`), so no live model or network is required.

## Non-goals

Porting all of Quarks (prompt rendering, contract validators, floors, quality
scoring, publishing, parallel drivers, control-plane verbs) and real
provider/LLM behavior — the model seam is mocked deterministically on both
sides of the parity comparison.
