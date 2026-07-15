# QuarksSlice — wave 1 lane report (W5: Quarks vertical slice executes pinned upstream)

## Result: GREEN — all acceptance items met

## Upstream provenance
- Checkout: `/Users/xpitfire/workspace/omegaXiv-v3/quarks` (read-only, unmodified)
- `git rev-parse HEAD` = `6ec748e25c00d89a2a66ff4d6228a0cb333c32c1` (2026-07-10, "Add Cortex app manifest")
- Oracle interpreter: Python **3.14.3** (`uv venv` from `/opt/homebrew/bin/python3.14` at `~/.cache/sema-quarks-oracle/venv`)
- Pinned oracle deps: pydantic==2.13.0, pydantic-settings==2.14.0, pyyaml==6.0.3, jinja2==3.1.6, structlog==25.5.0, pydantic-ai-slim==1.14.1; test tooling pytest==8.4.2, pytest-asyncio==1.3.0 (used only to diagnose upstream's own suite)
- Rust toolchain: cargo 1.92.0 (Homebrew), rustc 1.92.0 (ded5c06cf 2025-12-08), `CARGO_TARGET_DIR=/tmp/sema-target-quarks`

## Evidence (exact commands, explicit exit codes)
| command (from `sema/`, env `RUSTC=/opt/homebrew/bin/rustc RUSTDOC=/opt/homebrew/bin/rustdoc CARGO_TARGET_DIR=/tmp/sema-target-quarks`) | result |
|---|---|
| `cargo build -q` (workspace) | exit=0, 0 warnings |
| `cargo test -q -p sema-runtime --test quarks_workflow_parity` | exit=0, **4 passed / 0 failed / 0 ignored** (no skips; oracle executed pinned upstream twice inside the suite) |
| `/tmp/sema-target-quarks/debug/sema check examples/quarks-workflow-engine` | exit=0, "no problems found" |
| `SEMA_STRICT=1 /tmp/sema-target-quarks/debug/sema run examples/quarks-workflow-engine` | exit=0, completed |
| `/tmp/sema-target-quarks/debug/sema assure examples/quarks-workflow-engine` | exit=0, **PASS (silver)**, tests 5/5 |
| `~/.cache/sema-quarks-oracle/venv/bin/python3 examples/quarks-workflow-engine/oracle/quarks_upstream_oracle.py` | exit=0, 5 canonical JSON lines + provenance (sha pinned) |

Parity tests (all executing the pinned upstream oracle unless noted):
1. `default_profile_matches_the_executed_pinned_upstream_engine` — Sema lines 1–5 byte-equal oracle lines 1–5.
2. `snapshot_restart_rehydrates_without_duplicating_committed_phases` — segment split 7/8, checkpoint `7@derive_math_methodology` rehydrates segment 2, every phase executes exactly once; Sema line byte-equal.
3. `strict_profile_fails_closed_where_upstream_settles_best_effort` — Sema-only divergence profile.
4. `durable_checkpoint_fork_replays_the_whole_suite_without_reexecution` — final-checkpoint fork: the source has 133 `work.started`; the new run has 133 `work.memo_hit`, zero `work.started`, and byte-identical output.

Missing upstream/interpreter FAILS the test; only `SEMA_QUARKS_PARITY_ALLOW_MISSING_UPSTREAM=1` (never set in CI) downgrades to skip-with-cause.

## What landed
- `sema/examples/quarks-workflow-engine/src/main.sema` (405 LoC, rewritten): 15-phase frozen graph as data; graph-order scheduler; review-driven macro loop with transitive-downstream invalidation in completed order; iteration context (fix_plan/loop_reason/resume_target/prior sorted outputs); per-passed-phase checkpoints; in-model restart boundary where live workspace materials die and return ONLY via the recorded checkpoint (fail-closed `require` materials gate per phase); best-effort settle (default) vs `strict` fail-closed profile; canonical sorted-key compact JSON emitter; deterministic in-module `@provides("agent.execute")` mock; one durable `circuit run_suite()` wrapping 7 scenarios (133 agent leaves); 5 pure-core `test` blocks.
- `sema/examples/quarks-workflow-engine/oracle/quarks_upstream_oracle.py` (554 LoC, new): executes pinned `RunService` end-to-end per scenario via upstream's own hermetic seams (`tests.application.runs.conftest`, scripted `FakeHarnessGateway`, in-memory stores); recording subclass taps `_invalidate_from_frontier` / `_build_iteration_context` / `_maybe_macro_iterate` (observe-only, super() called); snapshot-capable fake registry + `QUARKS_RESUME_REHYDRATION=1`, restart analog = fresh RunService over same stores; verifies HEAD == pin; canonical JSON to stdout, provenance to stderr.
- `sema/crates/sema-runtime/tests/quarks_workflow_parity.rs` (246 LoC, rewritten): the 4 tests above; fail-closed on missing upstream.
- `sema/examples/quarks-workflow-engine/README.md` (rewritten): port scope, divergence-profile table, oracle recreation commands, gates.
- Deleted: `examples/quarks-workflow-engine/reference/oracle.py` (stale standalone toy model superseded by the executing oracle).

## Phase table (frozen research-default order; deps = graph.yaml projection)
| # | phase | # | phase | # | phase |
|---|---|---|---|---|---|
| 1 | user_input | 6 | user_presentation | 11 | insights_refinement |
| 2 | knowledge_acquisition | 7 | derive_math_methodology | 12 | writing_presentation |
| 3 | knowledge_distillation | 8 | experiment_design | 13 | revision |
| 4 | literature_review | 9 | validation_simulation | 14 | review_feedback |
| 5 | hypothesis_methodology | 10 | visualization_synthesis | 15 | packaging_release |

Scenario matrix (default profile = byte-equal to executed upstream): happy_path 15 execs; redrive_after_invalidation 25 execs, 1 invalidation (frontier `hypothesis_methodology`, kept 4 / dropped 9, context prior=14 sorted), loops 1/3; snapshot_restart_rehydrate 15 execs, 15 checkpoints, rehydrate `7@derive_math_methodology`@seg2, 0 duplicated committed phases; best_effort_budget_exhausted 25 execs, loops 1/1, settle best_effort/budget_exhausted, COMPLETES; best_effort_no_target 15 execs, settle best_effort/no_usable_target, COMPLETES. Strict profile (Sema-only): both fixtures -> `status=failed`, `settle=fail_closed/...`, review never committed, packaging never runs (24 / 14 execs).

## LoC comparison
| side | file(s) | LoC |
|---|---|---|
| upstream engine (driven slice) | `app/application/runs/service.py` + `scheduler.py` | 3,970 |
| Sema port | `src/main.sema` | 405 |
| oracle harness | `oracle/quarks_upstream_oracle.py` | 554 |
| parity gate | `tests/quarks_workflow_parity.rs` | 246 |

## Divergence profile list
1. `default` — upstream-matching best-effort settle (budget exhausted / no usable target ⇒ review committed, packaging runs, run COMPLETES). Byte-equal to executed upstream.
2. `strict` — named safety profile: same two conditions fail closed (`status=failed`, typed `settle.kind=fail_closed`, no review commit, no packaging). Tested in Rust + .sema tests; documented in README.

## Notable findings / honest gaps
- **Upstream's own `test_macro_loop.py` is stale-red at the pinned SHA** (`pytest tests/application/runs/test_macro_loop.py` ⇒ 1 failed: its iterate fixture omits the now-required `review_report` artifact + met expectation, so the review verdict is repairable, not passing). The oracle therefore scripts a contract-passing iterate body (base `passing_message_for("review_feedback")` + iterate payload). Engine semantics themselves match the docstrings.
- Oracle venv lives at `~/.cache/sema-quarks-oracle/venv` (outside repo); `QUARKS_ORACLE_PYTHON` / `QUARKS_UPSTREAM_DIR` override discovery. Recreation commands in README.
- The Sema-side snapshot/restart boundary is modeled inside the workflow state machine (workspace death + checkpoint rehydration + fail-closed materials gate); PROCESS-level durability is proven separately by forking the immutable terminal circuit from its final checkpoint (memo replay in a new run, 0 re-executions). Upstream's mid-run `max_phases=7` restart is exercised for real in the oracle (fresh RunService over the same stores).
- Not ported (declared non-goals): prompt rendering, contract validators/floors, quality scoring, publishing, parallel driver, control-plane verbs, real providers.
- Scratch artifacts (oracle goldens) under `sema/.sema/wave1-reports/` (gitignored). Nothing committed; upstream checkout untouched.
