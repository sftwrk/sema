# Sema Example Projects

These examples are design artifacts, not runnable programs. They show what
large Sema projects should feel like once the language surface, compiler, and
runtime exist.

Modules, imports, and `pub` visibility are canonical language surface
(LANGUAGE.md §5.18); the import lines follow that design. Undeclared helper
functions are illustrative elisions, not reachable `todo` holes. Examples may
use the full current construct set, including events
(`event`/`emit`/`subscriber`), typed failures (`?`, `expect`/`except`), scoped
resources (`with`), and traits. Treat these files as pressure tests for syntax,
readability, effects, policy, monitors, healing, interop, and package layout.

## Projects

| Project | Scenario | Main pressure points |
|---|---|---|
| `crisis-logistics` | Multi-agency disaster response dispatch | Cross-agency policy, semantic deduplication, route planning, monitored public reports |
| `finops-ledger` | Regulated payment reconciliation and anomaly review | Adversarial documents, taint/endorsement, audit trails, regex `match`, validated interpolation, typed SQL, native config/DI, tap collectors, native parallel map/search |
| `robotics-cell` | Warehouse robotics recovery and maintenance | Physical monitors, native/ported interop, structured concurrency, patch-scoped healing |
| `trial-safety` | Clinical-trial adverse-event review | PII policy, human adjudication, calibrated extraction, no autonomous medical action |
| `semantic-library` | Book/paper knowledge operations | User-defined semantic operators, native prompt templates, context state machines |
| `hybrid-interop` | Existing Python/TypeScript/C code wrapped by Sema | Bridge declarations, inline foreign blocks, holistic `sem` descriptors, re-validation membranes |

## Conventions

- Source files use `.sema` and Pythonic indentation.
- Imports and `pub` visibility follow the canonical module semantics of
  LANGUAGE.md §5.18.
- `simulate def` bodies describe generated behavior; they are not executable
  prompt templates.
- Policy examples use canonical effects such as `model.invoke`, `model.embed`,
  `net.connect`, `proc.spawn`, `code.exec`, `code.patch`, `observe.record`,
  `observe.export`, and `ffi.call`.
  Grouped `allow:`, `forbid cap:`, and `examples:` blocks are compact sugar for
  repeated one-line policy rules.
- `args`, `config`, `container`, `component`, `provide`, and `inject` examples
  are native wiring constructs, not a library-level service locator.
- `collector` declarations and `|>` tap expressions are native instrumentation
  constructs that return the original value unchanged.
- `parallel`, `par`, `worker`, and `=>` examples are native structured
  concurrency constructs, not thread-pool library calls.
- `operator` and `simulate operator` examples are typed declarations with
  contracts and effects, not runtime monkey-patching.
- Inline field-level `sem` descriptors are used where boundary validation needs
  human-readable meaning in diagnostics and repair context.
- Struct/function/operator/bridge-level `sem` descriptors are used when the
  whole value or call boundary needs semantic context, not only individual
  fields.
- `bridge` examples keep foreign code in normal `.py`, `.ts`, and `.c`/`.h`
  files by default; inline `begin`/`end` blocks are small adapter glue.
- `f"..."`, `re"..."`, `sql"..."`, `match`, and `validate` examples are
  native syntax pressure tests, not library helper calls.
- `template` and `context` examples model prompt construction as typed,
  role-aware, stateful language values rather than framework string builders.
- Monitors treat `baseline from assure` as a compiled prior; comments call out
  burn-in where runtime actions would require it.
- `heal` blocks are supervision-scoped and patch-only, matching the current
  review-gate ruling.
