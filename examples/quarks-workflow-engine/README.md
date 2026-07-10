# Quarks-shaped workflow-engine safety slice

This is a bounded, deterministic behavioral model inspired by one Quarks
control-flow seam, not an entire Quarks rewrite or executable upstream-parity
oracle. It records Quarks commit
`6ec748e25c00d89a2a66ff4d6228a0cb333c32c1`, specifically:

- `app/application/runs/service.py`: `_maybe_macro_iterate`,
  `_earliest_loop_target`, and `_record_resume_checkpoint`;
- `tests/application/runs/test_macro_loop.py`: convergence, earliest-frontier,
  iteration-context, and loop-budget cases.

The slice models one fixed per-pass graph:

```text
generate -> review -> repair -> checkpoint
               ^                    |
               +--------------------+
```

The graph order, review script, repair action, event sequence, result, and loop
budget are deterministic. Under the deliberate Sema safety profile, unknown
review targets fail closed and exhausted budgets end in the explicit
`budget_exhausted` state. Pinned Quarks instead returns no redrive target and
continues toward packaging as a best-effort settle; checkpoint failures are also
best-effort there. Those differences are visible design choices, not parity.

The checkpoint records here are proof-friendly values, not durable workspace
snapshots. This example does not port Quarks persistence, sandbox rehydration,
model/harness execution, parallel scheduling, recovery, intervention, publishing,
or the full research graph. Those remain outside this bounded safety fixture.

`reference/oracle.py` is a standalone Python behavioral model. It depends only
on the Python standard library and carries the pinned Quarks revision as data;
it does not import or execute `RunService`. Upstream parity requires a pinned
adapter that exercises the actual 15-phase service, redrive frontier,
checkpoint/rehydration, and best-effort outcomes.
