# LangGraph orchestrator-worker parity fixture

Deterministic orchestrator-worker program expressed twice:

- `src/main.sema` — native Sema agents + durable circuits (fan-out via
  `parallel`, bounded budgets, content-keyed leaf memos, durable resume).
- `reference/oracle.py` — a **pinned oracle that imports and executes
  LangGraph** (`langgraph==1.2.9`, `langchain-core==1.4.9`; transitively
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
| approval interrupt / resume | `interrupt()` payload, `Command(resume=...)` | typed pending outcome, durable resume with the decision as typed input |
| replay | invoke from historical checkpoint, all workers cache-hit | `sema circuit resume`, all leaves memo-hit (0 model calls) |
| fork / selective invalidation | `update_state(as_node="plan")` fork, one cache miss | edit one planned section, resume re-executes exactly that leaf |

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

`SCENARIO` in `src/main.sema` selects one lane per process (`matrix00`
default; `fanout01|fanout03|fanout16|fanout64`, `retry000`,
`approve0`/`approve1`). All spellings are 8 bytes so the parity test can swap
lanes and resume durable runs without moving source spans. `main()` prints one
canonical JSON line per scenario; `sema circuit resume` additionally echoes
the run result, so resumed lanes show the line twice on stdout.

## Known debt (classified per W5)

- **runtime** — no durable typed interrupt/resume value (`Signal[T]`): a
  circuit cannot park in `awaiting_signal` on a typed approval request and be
  resumed with the decision injected. The fixture models approval as a typed
  circuit input plus durable resume (all worker leaves reused); the pending
  phase completes with a typed `awaiting_approval` outcome instead of parking.
- **runtime** — replay/fork require a new process per resume
  (`resume_circuit_project`), and the resume run id binds the first circuit
  started in that process; LangGraph forks/replays in-process from any
  historical checkpoint config.
- **stdlib** — retry orchestration is hand-written (`spawn`/`join()` +
  `match` on the typed failure); a bounded `retry(...)` pattern in
  `std.agents` would remove the boilerplate that LangGraph's node
  `RetryPolicy` covers declaratively.
- **runtime (observability)** — `work.started` journal events do not record
  the leaf input identity, so section attribution goes through durable memo
  values; a serialized-input digest field would make event parity direct.
- **tooling** — `sema circuit resume` echoes the main result while
  `sema run` does not; a printing `main()` therefore duplicates output on
  resumed lanes.
