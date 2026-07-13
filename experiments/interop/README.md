# Interop experiment — Python using a Sema module

A working proof of the Python→Sema bridge (INTEROP.md §0): a plain Python program
calls the Sema GraphRAG module as if it were a Python library, with the Sema
runtime spawned once (serve mode → index loaded once, reused) and cleaned up
automatically on exit.

## Run

```
cargo build --release -p sema-cli                       # build the sema binary
experiments/graphrag/python/.venv/bin/python3 \
    experiments/interop/python/demo.py
```

Expected: the same retrieval results as a native Sema run (`sources=[1, 5, 4]`
for the ANN query, `search("cosine") -> [3, 8]`, …), and no leftover `sema`
process afterwards.

## Files

- `python/sema_bridge.py` — reusable `SemaModule` client: spawn-on-construct,
  loopback transport, `atexit` + context-manager cleanup, host-chosen free port.
- `python/demo.py` — a Python program that uses it.

## Status

The Python bridge auto-selects the **in-process native extension** (a PyO3
CPython module embedding the runtime) when installed, falling back to the
subprocess/serve transport — both behind the same `SemaModule` surface.

## All three directions now work

| Direction | How | Build/run |
|---|---|---|
| Python → Sema (in-process) | PyO3 extension `import sema_lang_native` | `experiments/interop/build-native.sh`, then `python/demo.py` |
| Node/TS → Sema (in-process) | napi addon `require('./sema.node')` | `experiments/interop/build-node.sh` (runs `node/demo.mjs`) |
| Sema → Python | `python.call(module, func, args)` (subprocess v0) | any `sema run` with `import python` |

Embedded-CPython (zero-copy Sema→Python) is the next increment behind the same
`python.call` surface; the non-text multimodal model adapters plug into the
config registry the way `generate` already does (INTEROP §5.43).
