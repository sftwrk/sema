---
title: Packaging & Providers
description: Install packages with sema add, ship native Sema packages, configure sema.toml, wire typed config + DI, and override any model backend with @provides.
---

A language is only as usable as its ecosystem and its defaults. Sema ships a
package manager that speaks *both* ecosystems, native Sema packages, a declarative
config layer, first-class dependency injection, and a seam to override any model
backend — all so a project works out of the box and then bends to whatever you
need.

This guide walks the packaging and configuration surface, with the DI example
drawn from the [`finops-ledger`](/reference/examples-api/finops-ledger/) project.
See also [Project Layout](/start/project-layout/) for where these files live.

## Installing packages

`sema add` handles PyPI and native Sema packages with one command:

**Foreign/configuration example — not standalone Sema.** Shell command example, not standalone Sema; substitute project/run identifiers and satisfy the stated prerequisites before running.

```bash
sema add numpy          # install a PyPI package into .sema/venv (via uv; pip fallback)
sema list               # discovery
sema remove numpy
```

For PyPI, `sema add` creates a project-local environment (`.sema/venv`), installs
with **uv** (the fast pip) or pip, records the package in `.sema/packages.txt`,
and points `sema.toml [python] bin` at the env — so the package is immediately
usable from Sema via `python.import(...)` (see
[Python Interop](/guides/python-interop/)), classes and methods included. The
generic adaptation layer avoids per-package bindings, but compatibility across
native extensions, ABIs, worker protocols, and platforms is not universal.

:::note
The runtime currently installs from source. A maturin `sema-lang` wheel has
local build/install evidence, but the PyPI project is not published; the pip/uv
install commands remain a planned release channel.
:::

## Native Sema packages

A native Sema package is a directory with a `sema-pkg.toml` (`[package] name = …`)
plus `src/*.sema`. Install it from a local path or a git URL:

**Foreign/configuration example — not standalone Sema.** Shell command example, not standalone Sema; substitute project/run identifiers and satisfy the stated prerequisites before running.

```bash
sema add ./greetings                 # a local Sema package
sema add git+https://example.com/greetings.git
```

The loader resolves imports from installed packages, so their modules are used
like any other — `from greetings.greet import hello`. Installed packages live in
`.sema/packages/<name>/` (gitignored, reproducible), and a **project module
overrides a package module of the same name**.

### The standard library is written in Sema

The `std` package ships embedded in the compiler — its source lives in
`crates/sema-runtime/assets/stdlib/sema/*.sema` — and is available to every project with no installation:

**Named real-context fragment — not standalone.** Compose with the complete [`guides-packaging-stdlib-imports`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json) source, configuration and inputs.

```sema
from std.belief import Belief
from std.cache import memoize
from std.document import Report, render
from std.agent_loop import loop_until
```

Because these neurosymbolic components are expressed in Sema, not hardcoded in
Rust, their parameters and logic are changeable in the language, and a user module
of the same stem shadows the stdlib one.

## The config layer: `sema.toml`

An optional `sema.toml` at the project root overrides defaults without touching
code, and every value is readable from a program via `config.get` /
`config.model` / `config.temperature`. Embedding-driven ops (`~=`) run on a
built-in engine even unconfigured — the hash embedder. Semantic and generative
ops use a real local GGUF model when the `real-model` backend is linked and
configured; without a backend they fail with a typed error unless
`[engine] deterministic = true` opts into the hermetic deterministic engine.

**Foreign/configuration example — not standalone Sema.** TOML configuration fragment, not executable Sema; merge into the named project configuration.

```toml
[engine]
seed = 12345
temperature = 0.7

[stream]           # long-stream compaction defaults
window = 1000
budget = 4000

[models]           # which model backs each capability — swap in your own
embed    = "my-custom-embedder"
vision   = "siglip2-base"
generate = "models/qwen3-0.6b.Q4_K_M.gguf"

[journal]          # audit-trail preset; default "standard"
level = "audit"            # off | minimal | standard | audit
retention_days = 186
```

Missing file means defaults; present keys override. Unconfigured embeddings use
the deterministic hash embedder (`model.embed` still applies). Generation and
semantic judging need a real provider/model or explicit deterministic test mode;
there is no implicit mock fallback. This is the single place to change model-specific traits,
register custom models, and adjust compaction behaviour — flexible when you need
it, invisible when you don't.

## Typed config and dependency injection

For real applications, configuration is *typed program data*, not a bag of strings.
Sema has `args` (a typed CLI), `config` (a validated config tree with ordered
sources), and a lexical dependency container. `finops-ledger` wires all three:

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/finops-ledger/src/config.sema`](https://github.com/Xpitfire/sema/blob/main/examples/finops-ledger/src/config.sema#L5-L26); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
args LedgerCli:
    config: str = option("--config", default="config/ledger.yaml")
    tenant: str = option("--tenant", default="demo-tenant")
    dry_run: bool = flag("--dry-run")
    overrides: list[ConfigPatch] = option("--set")

config LedgerConfig:
    source yaml LedgerCli.config
    source env prefix "FINOPS_"
    source cli LedgerCli.overrides
    tenant: str = LedgerCli.tenant sem "Tenant bound to the persisted run"
    dry_run: bool = LedgerCli.dry_run
    paths:
        inbound_dir: str = "inbound/statements"
        ledger_snapshot: str = "state/ledger/current.json"
        regulatory_out: str = "out/regulatory"
    models:
        anomaly_writer:
            temperature: f32 = 0.1 where 0.0 <= value <= 2.0
            top_p: f32 = 0.9 where 0.0 < value <= 1.0
            max_tokens: int = 2048 where value > 0
    require tenant == LedgerCli.tenant
```

- `args` declares the CLI as typed data; the compiler generates parsing, help
  text, defaults, and completion.
- `config` declares a typed tree with ordered sources — defaults are lowest
  precedence, then file sources, then env and CLI at declared paths. Each leaf has
  a type, a `sem` descriptor, and validation (`where …`); a value that fails
  validation never enters the graph.

The container binds components (the only lifetime is `singleton`) and injects them:

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/finops-ledger/src/config.sema`](https://github.com/Xpitfire/sema/blob/main/examples/finops-ledger/src/config.sema#L44-L59); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
pub component LedgerRuntime:
    lifetime singleton
    inject:
        cfg: LedgerConfig
        writer: Model named "anomaly_writer"
    def statement_files(self) -> list[str] !{fs.read}:
        return discover_statement_files(self.cfg.paths.inbound_dir)

provide configured_anomaly_writer(cfg: LedgerConfig) -> Model lifetime singleton:
    return anomaly_writer.with(cfg.models.anomaly_writer)

pub container LedgerApp:
    args LedgerCli
    config LedgerConfig
    bind Model named "anomaly_writer" = configured_anomaly_writer(LedgerConfig)
    bind LedgerRuntime lifetime singleton
```

The decorated entry point injects the runtime and uses its actual statement-file
discovery. The named `finops-ledger` context includes `discover_statement_files`,
`run_inputs`, ledger data and the configuration sources; these excerpts are not
independent applications:

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/finops-ledger/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/finops-ledger/src/main.sema#L27-L31); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
@LedgerApp
@LedgerOps
pub def main() -> LedgerRunRecord !{fs.read, fs.write, ffi.call}:
    runtime = inject LedgerRuntime
    return run_inputs(runtime.statement_files(), runtime.cfg.paths.ledger_snapshot, runtime.cfg.tenant, runtime.cfg.dry_run)
```

`container` is a lexical dependency graph, not a global service locator: every
`inject` must resolve to exactly one binding by `(type, qualifier)`, ambiguity is
a compile error unless disambiguated with `named "…"`, and a missing provider is a
compile error for a static entrypoint. Model configuration flows through the same
machinery — `writer.with(cfg.model)` turns sampling knobs into validated program
data instead of a long parameter list.

:::tip
Lifetime capture is checked: a `singleton` cannot depend on run-scoped state
unless it receives an explicit factory. This is what keeps a long-lived model
client from accidentally pinning per-request data.
:::

## Custom capability providers

Every model capability — `generate`, `embed`, `transcribe`, `caption`, `ocr`,
`vqa`, and the SQL `db` backend — is a **seam** the runtime resolves in a fixed
precedence: (1) a user-registered Sema provider, (2) the native candle backend,
(3) the built-in default. A provider is any Sema function tagged
`@provides("<cap>")` with the capability's signature — so you can wrap *anything*
without reimplementing a model in Rust:

**Non-runnable sketch.** Adapter sketch, not runnable: supply the actual sentence_transformers_helper module and its admitted Python environment; also import/configure http, endpoints, and the tesseract adapter. Python calls require ffi.call; installing an adapter does not grant authority.

```text
import python

@provides("embed")                                  # override the embedder
def my_embed(text: str) -> list[f64] !{ffi.call}:
    return python.call("sentence_transformers_helper", "encode", [text])

@provides("generate")                               # override text generation
def my_llm(prompt: str, max_tokens: int) -> str !{net.connect}:
    return http.post(endpoints.llm, prompt).text

@provides("ocr")                                    # override OCR
def my_ocr(path: str) -> str !{ffi.call}:
    return tesseract.read(path)
```

Registration is by decorator, scanned at load time, so it is visible to
`sema check` and reflection. Expected signatures include `embed(text) -> list[f64]`,
`generate(prompt, max_tokens) -> str`, `ocr(image) -> str`, and the SQL backend
`db(op, sql, params) -> any`. The override is transparent to callers — `~=` and
`semantic.*` route through your custom `embed`, tool calling through your custom
`generate`, every `db.*` call through your backend.

:::caution[Two safety properties]
A provider that **calls its own capability** falls through to the next backend (a
re-entrancy guard, so a wrapper like `generate(...) -> "wrap[" + generate(...) +
"]"` works without recursing). A provider that **fails** degrades loudly to the
default backend (journaled + stderr) — never a silent break.
:::

## Run and verify

From the `sema/` directory:

**Foreign/configuration example — not standalone Sema.** Shell command example, not standalone Sema; substitute project/run identifiers and satisfy the stated prerequisites before running.

```bash
sema add ./greetings          # install a native package
sema check examples/finops-ledger
SEMA_STRICT=1 sema run examples/finops-ledger
sema assure examples/finops-ledger --grade gold
```

`sema check` sees `@provides` registrations (they are reflected and type-checked)
and flags a misconfigured provider signature before it ever runs.

## Variations

- **Wrap a remote API as `generate`.** A `@provides("generate")` with
  `!{net.connect}` routes all agent turns through your endpoint.
- **Per-tenant config.** Drive `config` from `--tenant` + an env prefix so one
  build serves many tenants — the `finops-ledger` shape.
- **Swap a model without a redeploy.** Change `[models] <cap>` in `sema.toml`; no
  code changes, and the language surface stays identical.

## See also

- [finops-ledger example (generated)](/reference/examples-api/finops-ledger/)
- [Project Layout](/start/project-layout/) · [The Toolchain](/start/toolchain/)
- [Python Interop](/guides/python-interop/) · [simulate & Models](/neurosymbolic/simulate/)
