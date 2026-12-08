# LangGraph orchestrator-worker parity fixture

Deterministic orchestrator-worker program expressed twice:

- `src/main.sema` — native Sema agents + durable circuits (fan-out via
  `parallel`, bounded budgets, content-keyed leaf memos, checkpoint forks).
- `reference/oracle.py` — a **pinned oracle that imports and executes
  LangGraph** (`langgraph==1.2.14`, `langchain-core==1.4.9`; transitively
  `langgraph-checkpoint==4.1.1`): reducer-backed state
  (`Annotated[list, operator.add]`), dynamic worker dispatch via `Send`,
  `InMemorySaver` checkpointing, per-node `CachePolicy`, a `RetryPolicy`
  worker that fails once with its failed write rolled back, a typed approval
  `interrupt()` + `Command(resume=...)` flow, and replay/fork time travel via
  `get_state_history` + `update_state`.

`crates/sema-runtime/tests/langgraph_parity.rs` executes both sides and
compares canonical final state, canonical worker event sequences
(`executed | failed | reused`, sorted by section/attempt), and counters for:

| scenario | LangGraph mechanism | Sema mechanism |
|---|---|---|
| fan-out 1 / 3 / 16 / 64 | `Send` dispatch, reducer merge | `parallel` comprehension, ordered merge |
| retry with rollback | node `RetryPolicy`, failed write never checkpointed | typed `ensure` failure via `spawn`/`join()` `Result`, failed leaf commits no memo |
| approval interrupt / resume | `interrupt()` payload, `Command(resume=...)` | typed pending outcome, final-checkpoint fork with the decision as typed input |
| replay | invoke from historical checkpoint, all workers cache-hit | fork the immutable terminal run from its final checkpoint; all leaves memo-hit (0 model calls) |
| fork / selective invalidation | `update_state(as_node="plan")` fork, one cache miss | edit one planned section, then checkpoint-fork; exactly that leaf re-executes |

The oracle has **no skip path**: if the pinned upstream cannot be imported the
parity test fails. Point `SEMA_LANGGRAPH_PYTHON` at an interpreter with the
pinned packages, or rely on the repo venv (`<repo>/.venv/bin/python3`).

## Running

```sh
sema check examples/langgraph-orchestrator-worker
SEMA_STRICT=1 sema run examples/langgraph-orchestrator-worker   # matrix mode
sema assure examples/langgraph-orchestrator-worker --grade silver
cargo test -q -p sema-runtime --test langgraph_parity
```

`scenario.txt` selects one lane per process (`matrix00` by default;
`fanout01|fanout03|fanout16|fanout64`, `retry000`, `approve0`/`approve1`).
`middle-section.txt` controls the planner's middle section (`Methods` by default).
The parity fixture changes these runtime inputs, not source byte offsets. Pure
leaves with changed inputs recompute; semantic source edits reject durable
reentry before effects. `main()` prints one canonical JSON line per scenario.

## Known debt (classified per W5)

- **runtime** — no durable typed interrupt/resume value (`Signal[T]`): a
  circuit cannot park in `awaiting_signal` on a typed approval request and be
  resumed with the decision injected. The fixture models approval as a typed
  pending outcome followed by a final-checkpoint fork with the decision as
  typed input (all worker leaves reused).
- **runtime** — replay/fork creates a new durable run from an explicit
  completed checkpoint; LangGraph can replay or fork in-process from any
  historical checkpoint config.
- **stdlib** — retry orchestration is hand-written (`spawn`/`join()` +
  `match` on the typed failure); a bounded `retry(...)` pattern in
  `std.agents` would remove the boilerplate that LangGraph's node
  `RetryPolicy` covers declaratively.
- **runtime (observability)** — `work.started` journal events do not record
  the leaf input identity, so section attribution goes through durable memo
  values; a serialized-input digest field would make event parity direct.
