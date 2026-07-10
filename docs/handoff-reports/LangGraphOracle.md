# Lane report — LangGraphOracle (W5: pinned LangGraph parity)

## What landed

Replaced the standalone Python behavioral model with a **pinned oracle that
imports and executes LangGraph**, extended the Sema fixture to the full W5
scenario matrix, and rewrote the parity gate to compare canonical state,
canonical worker event sequences, and counters — with **no oracle skip path**.

## Files touched (owned lane)

| file | change |
|---|---|
| `sema/examples/langgraph-orchestrator-worker/reference/oracle.py` | rewritten: real `StateGraph` — reducer state (`Annotated[list, operator.add]`), `Send` dispatch, `InMemorySaver`, per-node `CachePolicy`, `RetryPolicy` worker failing once (rollback asserted over `get_state_history`), typed `interrupt()`/`Command(resume=...)`, replay + `update_state(as_node="plan")` fork; emits canonical JSON (final state, ordered events, counters, normalized framework records t0../c0.., versions); exits nonzero if the pin is absent |
| `sema/examples/langgraph-orchestrator-worker/src/main.sema` | extended: `SCENARIO` selector (8-byte spellings, span-stable swaps), fan-out circuit (1/3/16/64 via `parallel`), retry circuit (`spawn`/`join()` `Result` + `match`, budgeted agents=4/model_calls=4), approval circuit (typed pending outcome + resume-with-decision), canonical JSON output incl. `interrupt` payload; 3 in-file tests |
| `sema/examples/langgraph-orchestrator-worker/sema.toml` | `scheduler.max_agent_parallel = 64` |
| `sema/examples/langgraph-orchestrator-worker/README.md` | rewritten: parity table, run instructions, W5 debt classification |
| `sema/crates/sema-runtime/tests/langgraph_parity.rs` | rewritten gate: executes oracle (env `SEMA_LANGGRAPH_PYTHON` → repo venv `../../../.venv/bin/python3` → `python3`; **panics if none executes the pin** — no skip), asserts `executes_langgraph=true` + `langgraph==1.2.9` + `langchain-core==1.4.9`, then runs 8 Sema lanes and compares per scenario: canonical `final`, `counters`, and journal-derived event sequences through one shared encoder (`parse_json`→`encode_json`) |

Scratch (untracked, gitignored): `sema/.sema/wave1-reports/{probe_*.py,oracle-out.json,scratch-*}`.

## Pinned versions (installed via `pip install <pkg>==<ver>` into `cortex/.venv`)

| package | version |
|---|---|
| langgraph | **1.2.9** |
| langchain-core | **1.4.9** |
| langgraph-checkpoint (transitive) | 4.1.1 |
| langgraph-prebuilt (transitive) | 1.1.0 |
| langgraph-sdk (transitive) | 0.4.2 |
| python (venv) | 3.12.12 |

Side effect: pip downgraded `websockets` 16.0 → 15.0.1 (langgraph-sdk constraint).
`pip check` exit=1 — **pre-existing** `semgrep 1.166.0 requires click~=8.1.8, click is 8.4.1`
(unrelated to this install; no langgraph-family conflicts reported).

## Scenario matrix (all compared oracle↔Sema)

| scenario | LangGraph mechanism | Sema mechanism | compared |
|---|---|---|---|
| fanout 1/3/16/64 | `Send` fan-out, reducer merge | `parallel` comprehension, ordered merge | final, counters, events |
| retry_rollback | node `RetryPolicy`; failed write never checkpointed (history-scan asserted) | `ensure` contract failure → `Err` via `spawn`/`join()`; failed leaf commits no memo (asserted) | final, counters, events (failed att1 → executed att2) |
| approval request/resume | `interrupt()` payload; `Command(resume={approved,note})`; 0 worker re-runs | typed `awaiting_approval` outcome; durable resume with decision input; 3 memo hits, 0 calls | final, counters, events, interrupt payload |
| replay | invoke from post-plan checkpoint; all workers node-cache hits | `resume_circuit_project`; all leaves memo-hit, calls=0 | final (==fresh), counters, events |
| fork_selective | `update_state(as_node="plan")` fork; 1 cache miss | span-stable `Methods:`→`Results:` edit + resume; exactly 1 leaf re-executes | final, counters, events |

Canonical vocabulary: worker outcomes `executed | failed | reused` sorted by
(section, attempt); `reused` covers LangGraph node-cache/checkpoint reuse and
Sema memo hits. Counters: `executed/reused/failed/model_calls` with
`model_calls = executed + failed` (verified equal on both sides for every
scenario, e.g. retry = 3+1=4). Oracle framework records keep the upstream
truth: node, task ordinals t0.., checkpoint ordinals c0.., full normalized
writes, interrupt counts; timestamps dropped, result records re-ordered by
(step, task ordinal).

## Evidence (exact commands, explicit exit codes)

Toolchain: `cargo 1.92.0 (Homebrew)`, `rustc 1.92.0 (ded5c06cf 2025-12-08) (Homebrew)`;
env `RUSTC=/opt/homebrew/bin/rustc RUSTDOC=/opt/homebrew/bin/rustdoc CARGO_TARGET_DIR=/tmp/sema-target-langgraph`.

| command | exit | result |
|---|---|---|
| `/Users/xpitfire/workspace/cortex/.venv/bin/pip install langgraph==1.2.9 langchain-core==1.4.9` | 0 | versions above |
| `.venv/bin/python3 sema/examples/langgraph-orchestrator-worker/reference/oracle.py` | 0 | 51,633-byte canonical JSON; internal asserts (retry rollback history scan, replay-cache-only, fork-single-miss, interrupt shape) all hold |
| `.venv/bin/pip check` | 1 | pre-existing semgrep/click pin only |
| `cargo build -q` (workspace, in `sema/`) | 0 | 0 warnings |
| `cargo test -q -p sema-runtime --test langgraph_parity` | 0 | 1 passed (2.82s), oracle EXECUTED (no skip path exists in test or oracle) |
| `cargo build -q --release -p sema-cli` | 0 | pinned CLI |
| `/tmp/sema-target-langgraph/release/sema check <example>` | 0 | no problems |
| `SEMA_STRICT=1 /tmp/sema-target-langgraph/release/sema run .` | 0 | matrix mode: 6 canonical JSON lines |
| `/tmp/sema-target-langgraph/release/sema assure . --grade silver` | 0 | PASS — tests 3/3, properties 0/0 |

Interim iteration used Main's verified baseline binary (`/tmp/sema-target-main/release/sema`)
while sibling lanes (EqBigInt/Z3Smt, then SciRegistry/DbgSource) had the shared
tree mid-cutover; all final acceptance evidence above is from this lane's own
pinned build after DbgSource broadcast green.

## LoC / wall-time

| side | LoC | full-process median (5 runs) | notes |
|---|---|---|---|
| Sema fixture (`src/main.sema`) | 171 | 1,807.6 ms (`SEMA_STRICT=1 sema run`, matrix: 4 fan-outs + retry + approval-request, fresh `.sema/runs` each) | includes 91 isolated worker sessions + durable journals/memos |
| LangGraph oracle (`reference/oracle.py`) | 535 | 1,288.4 ms (all 9 scenarios incl. replay/fork/resume) | in-process, in-memory saver/cache |
| oracle per-scenario (ms) | — | fanout_1 3.2 / fanout_3 3.0 / fanout_16 5.4 / fanout_64 12.1 / retry 2.3 / approval 2.2+0.7 / replay 1.2 / fork 1.2 | from oracle `wall_ms` fields |

Sema expresses the same matrix in ~32% of the oracle's LoC while adding
durable on-disk runs; wall time is ~1.4× the oracle's (process-isolated worker
sessions + journal I/O vs. in-memory threads).

## Debt classification (W5)

| gap | class |
|---|---|
| No durable typed interrupt/resume value (`Signal[T]`): circuits cannot park in `awaiting_signal` on a typed approval request and resume with the decision injected; fixture models approval as typed input + durable resume (status constant exists, nothing sets it) | **runtime** |
| Replay/fork require one process per resume; `RESUME_RUN_ID` binds the first circuit started in the process (single resumable root per process), vs LangGraph in-process fork/replay from any checkpoint config | **runtime** |
| Retry orchestration is hand-written (`spawn`/`join()` + `match`); a bounded `retry(...)` pattern in `std.agents` would match LangGraph's declarative node `RetryPolicy` | **stdlib** |
| `work.started` journal events omit leaf input identity; section attribution goes through durable memo values (test reads `memos/<key>.json`) — a serialized-input digest field would make event parity direct | **runtime (observability)** |
| `sema circuit resume` echoes the main result while `sema run` does not → printing `main()` duplicates stdout on resumed lanes | **tooling** |
| No new-syntax need found: `parallel`/`spawn`/`join`/`match`/budgets/memos covered the whole matrix (consistent with W5's "no graph DSL" stance) | **none (language)** |

## Honest gaps

- Parity events for plan/join phases are structural markers (both sides know
  N and phase order); worker-level events are the real journal/registry-derived
  content. Sema has no plan/join journal events to derive them from (see
  observability debt).
- The failed-attempt section index in the Sema event derivation is the
  fixture's designated flaky section (deterministic by construction), not
  journal-recovered — the failed leaf has no memo to attribute through.
- Sema per-scenario wall times not separately instrumented (only full-process
  medians); oracle per-scenario numbers come from its `wall_ms` fields.
- W5 items beyond this lane (AutoGen, typed tool agent, research/report,
  Quarks, OS simulator) are other lanes' scope.
