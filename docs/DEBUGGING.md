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
positions, a **Locals** scope per frame, and **evaluate** in the selected frame —
which reuses the real evaluator, so what you inspect is exactly what runs. The
debugger is re-entrant on the live interpreter (no separate debug VM to drift),
and costs nothing when no client is attached.
