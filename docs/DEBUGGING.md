# Debugging Sema

Debugging is a first-class concept in Sema — for humans *and* for models. Three
tools share one reflection engine (the same one behind `sema doc`), so an error
always carries the interfaces and intent, not just a line number.

## `trace` — the self-repair packet

When an error is caught (`except`) or reaches the top level, the runtime captures
it with its call frames. The `trace` keyword assembles a self-describing packet:

```sema
expect port = connect(raw):
    use(port)
except ContractViolation as e:
    t = trace(e)          # or bare `trace()` for the most recent error
    heal(t.markdown)      # hand the repair packet to a model
```

A `Trace` exposes:

| field | meaning |
|---|---|
| `.kind` / `.message` | the error type and message (with source location) |
| `.frames` | the call chain (innermost last) |
| `.interfaces` | the reflected signatures of the frames' functions |
| `.report` | a human-readable trace |
| `.markdown` | an LLM-ready repair packet: error + frames + reflected interfaces (with docstrings) + evidence + the repair task |

**An uncaught error prints the `.markdown` packet automatically**, so the stack
trace a user sees is already the context an agent needs to self-fix.

## `sema repl` — interactive console

```bash
sema repl [project]
```

Like `python -i`: expressions print their value, assignments and `def`s persist
across lines, and meta commands help you inspect:

- `:doc NAME` — reflect a function's signature + docstring
- `:trace` — the last error's repair packet
- `:help`, `:q`

Loading a project puts its whole API in scope for interactive debugging.

## `semad` — VS Code debugger (DAP)

`sema dap` is a Debug Adapter Protocol server. The VS Code extension contributes a
`sema` debug type; add a launch config (or use the generated default):

```json
{ "type": "sema", "request": "launch", "name": "Debug Sema project",
  "program": "${workspaceFolder}", "stopOnEntry": false }
```

You get line breakpoints, step over / in / out, the call stack with source
positions, a **Locals** scope per frame, `stopOnEntry`, and **evaluate** in the
selected frame — it admits a conservative side-effect-free subset (no calls,
mutation, attribute access, or semantic/effectful syntax) and then reuses the
real evaluator, so what you inspect is exactly what runs and inspection can
never mutate the program. Locals and evaluate results render as redacted type
summaries (`<redacted:int>`): the debugger reports structure, never payload
values. The debugger is re-entrant on the live interpreter (no separate debug
VM to drift), and costs nothing when no client is attached.

Breakpoints are honest about reachability. A breakpoint verifies only on a
statement line the per-statement stepping hook can reach — inside `def`,
`provide`, `agent`/`circuit`, method, and ordinary `operator` bodies. Blank,
comment, and non-statement lines, module top-level statements (they run at
load, before stepping starts), `assure`-only `test` bodies, declarative
`simulate` bodies, and foreign bridge bodies answer `verified:false` with the
reason instead of silently never firing. Unsupported client fields
(`condition`, `hitCondition`, `logMessage`) are rejected loudly the same way.
Stepping requests during a load-time pause error (`continue` or terminate);
after the program ends the adapter drains until the client disconnects.

The `breakpoint [when guard]` **statement** pauses an attached session at its
own line (DAP `stopped`, reason `breakpoint`). The guard must pass the same
side-effect-free allowlist as evaluate and is decided through the checked truth
boundary; an effectful or `semantics(...)` guard is a typed `DebugUnsupported`
error today. Without a debugger the statement is the documented no-op —
JavaScript `debugger;` semantics.

## `sema debug` — live and post-mortem run inspector

```bash
sema debug run <project> [--port 0]
sema debug serve <run-dir|project> [--latest] [--port 0]
sema debug replay <project> --against <run-dir>
sema debug anchor <run-dir|project> [--latest] --anchor-dir <outside-dir> --key-file <outside-key>
sema debug lifecycle <project> --anchor-dir <outside-dir> --key-file <outside-key> [--apply] [--orphan-grace-seconds N] [--recovery-grace-seconds N]
sema debug recover <project> <run-id> --key-file <outside-key>
```

`run` binds a fresh-token URL on `127.0.0.1` before module top-level execution;
`serve` opens an existing run read-only. Host, Origin, path, request, connection,
scan, page, and response bounds apply to every route. The browser uses raw
chained events for forensic detail and `GET /api/observations?after=N&limit=M`
for the first versioned topology slice. The raw journal cursor is the resume
position even when a page contains no typed observations.

A repeatable browser E2E gate (`cd debug-ui && npm run test:e2e`) drives the
served UI in a real system Chrome/Chromium through pinned `playwright-core`
(no browser download at install): it executes a two-stage isolated fan-out
fixture, attaches through the printed inspector URL, and verifies graph
topology and per-node artifact digests against the run journal, timeline
spans, statistics, source navigation, bounded observation pagination, sealed
terminal-lifecycle presentation, and the fail-closed typed-pane freeze on a
chain-valid copy with one tampered observation. Without a system browser the
gate reports an explicit skipped-with-cause status instead of a fake pass.

`sema.observation/v1` currently covers an outer circuit and isolated parallel
agent fan-out/merge: declared circuit/fork/agent/merge nodes, typed edges and
statuses, paired monotonic spans, agent-budget usage, optional immutable
source/AST links, and explicit `none`/SHA-256-digest/redacted payload policy.
Executed circuit `require` statements also emit declared gate nodes, ownership
edges, strict `passed`/`failed`/`error` outcomes, and terminal statuses. They
never serialize predicate text, evaluated values, or raw errors; source capture
links the immutable expression instead. Explicit per-circuit occurrences keep
repeated gate and fan-out/agent nodes unique within a main stream. A resume
starts a separate main stream and retains the same deterministic node IDs.
Completed isolated fan-out members additionally emit typed `artifact` records:
the stored circuit artifact's content SHA-256 binds the completed agent node
through the record digest and a matching `sha256_digest` payload policy, and
the graph shows the digest beside the completed node. SHA-256 is also the
durable artifact filename and circuit-event identity, so digest computation is
store integrity rather than debugger-only overhead. Memo hits verify the exact
artifact bytes and emit the same typed record; legacy FNV-64 filenames are
migrated only after their bytes exactly match the memo, while missing or
mismatched legacy data fails closed. Producers publish `complete` status before
the artifact and store each bounded completion/artifact/span batch as one
chained event behind one live barrier.
Fan-out members also declare their real work dependencies: each member's
producer batch is one chained event carrying its node declaration, fork/merge
membership edges, one `dependency` edge per dependency the circuit's WorkTree
actually grafted for that member (the prior completion frontier), and its
initial status and span start — atomically, so no partial member topology can
publish. Dependency edges reference only declared typed nodes; work grafted
outside the fan-out producer slice (serially executed leaves) is not yet
declared, so its dependencies remain unprojected rather than invented. The
viewer draws dependency edges dashed. A member batch that would exceed the
256-record producer ceiling fails closed as a typed error rather than
publishing a valid prefix of its topology.
The viewer rejects artifact records that reference undeclared or non-complete
nodes or whose payload does not match the typed digest. Each fully assembled
run/cursor/cap/topology/span/artifact candidate is validated before accepted
observation state is replaced, so a malformed page cannot poison later polling.
Current six-record decision batches occupy one chained event. For compatibility
with earlier single-record journals, the client still retains only an exact
canonical prefix beginning at its decision node, outside accepted graph state,
with a hard five-record bound.
That tail counts against the global cap and advances the raw cursor when more
transport data exists or the lifecycle remains unsealed, including live EOF.
After sealing, the next read must complete it; malformed continuations, a
sealed empty read, and terminal incomplete pages fail closed.
Lifecycle refresh precedes observation refresh, and terminal labels remain
deferred until the current-lifecycle page has no further raw records and no
pending typed tail.
Ordinary circuit `if`/`match` decisions reserve their occurrence ID and span
start before predicate, scrutinee, or guard evaluation, then atomically publish
one circuit-owned node/edge/closed-span/terminal-status/outcome batch. The
viewer requires exactly that topology, consistent circuit and source identity,
and the `none` payload policy on all six records.
`while`/`for` loops inside circuits publish the same six-record decision batch,
but exactly one per loop-statement entry — never one per iteration, so a hot
loop cannot flood the journal. The closed outcome grammar appends the number of
iterations the guard genuinely admitted before the terminal disposition
(`while.exit:2`, `for.return:2`, `while.error:3`; zero is a real outcome: the
guard never admitted). Error dispositions close the decision node `failed` with
the same fixed generic reason, and the tree-walking interpreter and the
bytecode VM emit identical batches.
`supervise` scopes inside circuits are observed as a circuit-owned `task` node
titled `supervise scope` plus one occurrence-scoped `task` node per attempt
(`supervise attempt`, with its attempt ordinal in the declaration), each opened
atomically with its ownership edge, span start, and `running` status before any
supervised work runs. Scope closure atomically publishes a `restarts` budget
record (used/limit) with the attempts' and the scope's terminal statuses. The
scope closes with its honest outcome: exhausted attempts close it `failed`
(fixed generic reason, never the raw error) even when a `fallback` recovers the
enclosing statement; journal-off runs emit nothing.
An event larger than the 256 KiB producer body cap is durably replaced by a raw
`journal.gap` record and projected as exactly one typed `gap` observation
carrying an honest lower bound: `lost_records` counts only events the journal
proved it replaced. The projection is built outside the failing write path and
enqueued through the normal producer cursor on the next observation write (or
at run end), the append path stays healthy, and the run still fails loudly at
`check`/`finish`. Quota exhaustion is terminal and stays raw-only: no later
write could carry a typed record, so none is invented.
Isolated fan-out children carry an explicit cross-process join identity: the
parent declares each member node atomically before spawning, and the child run
stamps `parent_run_id`/`parent_circuit_id`/`parent_node_id` on every
observation event it writes while its manifest declares the same triple
(partial linkage is never invented — root runs and children spawned without a
declared node carry none). The debug server refuses to serve observation pages
whose event stamps and manifest linkage disagree in either direction, and
exposes the validated triple as `parent_linkage` on every observations page.
The viewer locks that linkage on first sight, fails closed if it drifts across
pages or contradicts the manifest's parent run, renders the parent join node in
the run-hierarchy panel, and surfaces restart-budget closures and typed gap
records (with their lost-records lower bound) in the facts panels.
The computation graph and span timeline never invent edges from adjacent event
kinds; selecting a linked node or span opens its validated immutable source.
Raw failure detail is never placed in status metadata; retained detail uses a
SHA-256 digest policy, while decision errors carry only a fixed generic reason.
The circuit-private state and event store apply the same
generic-reason-plus-digest rule, and their run/journal/memo/artifact
directories are owner-only on Unix. Fan-out budgets, uncached input JSON, and
memo decoding are preflighted before topology publication; memo hits perform
no transport encoding and uncached transport retention is capped at 32 MiB.
Once published, every
node and started span is closed on semantic failure. The viewer rejects
duplicate edges, dangling references, self-cycles, parent cycles, and combined
edge/parent cycles. Raw-journal checkpoints retain the last typed cursor, so a
resumed page must continue the exact observation sequence without rescanning
from byte zero.

This is a bounded production slice, not the complete RT-17 ABI. Value-level
dependencies beyond grafted work edges, dependency projection for serially
executed leaves, non-`require` gates, a merged cross-process view (child runs
are join-keyed but still served one run at a time), external time anchoring,
controlled performance, and platform qualification remain release work.

### Authenticated run anchors and bounded retention

The operational lifecycle is explicit and Unix-only. Create the anchor directory
and HMAC key outside the project with owner-only permissions; the key must contain
32–1024 bytes after its optional trailing newline is removed. For example:

```bash
umask 077
mkdir -p /srv/sema-journal-anchors
openssl rand -hex 32 > /srv/sema-journal.key
chmod 700 /srv/sema-journal-anchors
chmod 600 /srv/sema-journal.key

sema debug anchor ./project --latest \
  --anchor-dir /srv/sema-journal-anchors \
  --key-file /srv/sema-journal.key
sema debug lifecycle ./project \
  --anchor-dir /srv/sema-journal-anchors \
  --key-file /srv/sema-journal.key
```

`anchor` revalidates the exact sealed manifest, journal, and completion before
publishing a deterministic create-only `sema.journal-anchor/v1` record. Repeating
the command is idempotent only when the existing authenticated payload is exact;
tampering or an identity collision fails. The anchor records the manifest's
retention interval (180 days by default), but does not delete local evidence.

`lifecycle` is a preview unless `--apply` is present. Expired anchored runs and
unanchored runs older than the orphan grace (default one day) move atomically
from `.sema/runs/` to `.sema/run-quarantine/` with an authenticated record.
A locked `.writer.lock` retains an active run regardless of age. Quarantined
runs remain recoverable for the recovery grace (default seven days); only then
does an applied lifecycle pass purge them. `recover` authenticates the record
before restoring the run. A store lock serializes lifecycle and recovery
commands, and crash-left `.recovering.json` records are resumed fail-closed.

Keys, anchor directories, and records reject symlinks and group/other access.
Run counts, authenticated-record bytes, tree entries, tree depth, and all grace
arithmetic are bounded. Purge is descriptor-relative, no-follow, same-device,
and identity-checked; a changed directory or concurrent unlisted entry aborts
rather than widening deletion.

This is symmetric HMAC authentication, not an asymmetric signature,
non-repudiation, trusted time, remote witness, or WORM storage. The key holder
can produce valid records. Production deployment still needs governed key
custody/rotation, an immutable or independently witnessed anchor store, a
scheduled operator policy, and qualification on every supported platform.
