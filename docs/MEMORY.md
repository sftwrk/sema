# Memory model, safety, and scalability

Honest analysis of Sema's runtime memory behaviour — what is guaranteed, what is
measured, and the one reclamation gap and its mitigation. Sema's promise is
*fast, correct, and safe*; this document backs the "safe/scalable" half with
evidence.

## What Rust already guarantees

The runtime is pure safe Rust (no `unsafe` in the interpreter). That rules out,
by construction, the memory-safety failure classes that plague C/C++ backends:

- **No use-after-free / dangling pointers** — the borrow checker + `Rc` refcounts.
- **No buffer overflows / OOB** — bounds-checked indexing; `Vec`/`String` growth.
- **No uninitialised reads, no data races** — the type system.
- **Deterministic, prompt reclamation** — values are `Rc`-counted and dropped the
  moment the last reference goes away (no stop-the-world GC pauses, no floating
  garbage waiting for a collector).

So "memory safety" is not a runtime concern the way it is for a hand-written C
VM. The remaining questions are *reclamation of cycles*, *bounded growth*, and
*bounded stack* — analysed below.

## Bounded stack (recursion)

Every Sema call increments an interpreter depth counter and hard-caps at 200,
returning a catchable `RuntimeError("call depth limit exceeded")` rather than
overflowing the native stack. The env chain is walked iteratively, and the
semantic self-repair loop is bounded (`MAX_REPAIR = 3`). **Measured:** an
infinitely-recursive function exits with code 1 and the depth error — never a
SIGSEGV.

## Bounded growth — measured

Long-lived interpreter state is either loaded once (modules, structs, operators,
monitors — static after load) or balanced (the policy stack is push/truncate per
call; the pipeline stack is push/pop per `with pipeline`; the DI cache is keyed
by type, so bounded by the program's type count). The run **journal streams to
`<project>/.sema/runs/<run-id>/journal.jsonl`** as it goes — it is never
accumulated in memory. The authoritative path is returned as
`RunOutcome.journal_path`; each directory also contains `manifest.json`.

Empirical (Apple M3 Max, release build):

| Workload | Result |
|---|---|
| 200,000 iterations each allocating a transient list + dict + struct | **peak RSS 12.7 MB, flat** |
| `http.serve` under 800 sequential requests | **RSS flat at 4 MB, 0 MB growth** |
| Unbounded recursion | graceful error, exit 1, **no crash** |

The flat RSS confirms there is **no unbounded in-memory growth** for ordinary
(acyclic) programs or for the long-running server: every request's working set
is reclaimed as soon as the request returns.

## The one gap: reference cycles

`Rc` does not collect cycles. A value can only participate in a cycle through the
interior-mutable containers — `list`, `dict`, and `struct` fields — or a
recursive closure that captures its own binding:

```sema
xs = []
xs.append(xs)            # xs holds an Rc to itself  → not reclaimed until exit
f = lambda: f()          # the closure's captured frame holds the closure
```

Such a structure is still **memory-safe** (no corruption, no crash) — it simply
is not freed until the process exits. Severity is low in practice:

- **Short-lived `sema run` programs** (the common case) reclaim everything when
  the process exits; the OS frees the whole heap regardless of cycles.
- **Long-running `http.serve`** stays flat as long as request handlers don't
  *retain* cyclic garbage across requests (the GraphRAG handler does not — hence
  the 0 MB growth above). A handler that deliberately builds and leaks cycles per
  request would grow; that is a code smell, not a silent runtime failure.

**Mitigation / roadmap (tier-1):** either a lightweight cycle detector for the
three container types (trial-deletion / mark-and-sweep over the `Rc<RefCell>`
graph, run opportunistically), or switching the hot containers to an
arena/generational allocator. Not required for correctness or for the current
workloads; scoped as a future hardening step. Journals are no longer shared or
truncated per process: every interpreter writes an exclusive run file. Event
bodies are capped at 256 KiB and the file at 512 MiB with terminal space
reserved; overflow is represented by `journal.gap` and makes the run fail
loudly. An in-memory SHA-256 of the exact appended bytes is verified by re-read
at check/finalization, including same-length mutation, and audit records carry a
per-record SHA-256 chain. Ordinary records batch in a bounded 64 KiB buffer;
lifecycle, decision, and error records flush immediately, while check/end flush
and sync the remainder. Rotation/retention and an external immutable/signing
anchor for durable post-process authenticity remain operational release gates.

## Scalability posture

- **Per-run memory is proportional to live data**, not to program length or run
  time (deterministic drop, streamed journal).
- **Per-run journal disk is bounded**; loss is explicit rather than a silent
  truncation. Aggregate retention across run directories still needs the
  production cleanup/package policy.
- **The server is flat** under sustained load — suitable for a long-lived
  service, and it composes with `serve` mode for model reuse (load once, serve
  many) so inference memory is amortised rather than re-paid per call.
- **No GC pause jitter** — reclamation is inline with execution, giving
  predictable latency (relevant for the embedded/robotics targets in VISION).
