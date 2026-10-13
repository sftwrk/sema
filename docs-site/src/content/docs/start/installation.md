---
title: Installation
description: Build the Sema reference implementation from source with Cargo, put the CLI on your PATH, verify it, and run your first example project.
---

Sema ships as a single self-contained runtime — the `sema` command — built from
its Rust reference implementation. This page builds it from source, which works
everywhere Rust does, and runs an example to confirm the toolchain is live.

:::note[This is a reference implementation]
Sema is a working **reference implementation** built from source: a
tree-walking interpreter (the reference semantics), an opt-in bytecode VM, a CLI,
an LSP, and — behind a feature flag — native model backends. The default build
has no machine-learning dependency and is fast and portable; the model backends
are a separate, larger build. What follows is the honest, works-today path.
:::

## Release downloads and licensing

For qualified prebuilt artifacts, use the [downloads page](/downloads/). It lists
only available, checksum-bound supported targets and requires an unchecked,
affirmative agreement to the versioned terms before enabling downloads. The
first-party native toolchain and SDK are proprietary; the VS Code extension is
MIT-licensed separately. Source access does not grant general redistribution
rights. Read the [component licenses](/legal/licenses/) before building or using
the software. Terms do not waive any technical release gate.

## Prerequisites

- **The Rust toolchain.** Install it from [rustup.rs](https://rustup.rs). Cargo
  (Rust's build tool) comes with it. That is the only hard requirement for the
  default build.
- **Optional, for the real model backends:** a working GPU/CPU compute stack.
  The `real-model` feature links the [candle](https://github.com/huggingface/candle)
  backend (Metal on macOS, CUDA or CPU elsewhere). Building it is heavier and, on
  some capability adapters download model weights on first use. Generation
  requires explicitly configured GGUF and tokenizer artifacts or a governed provider.

## Build from source

Clone the repository and build the release binary from the `sema/` directory:

Foreign shell commands — use the stated working directory and prerequisites; not a standalone Sema program.

```bash
git clone https://github.com/Xpitfire/sema
cd sema
cargo build --release
```

The CLI lands at `target/release/sema`. The default build is deliberately
ML-free. Pure programs need no model setup; the default deterministic hash
embedder supports embeddings, which still require `model.embed`. Generation,
`simulate`, and semantic judging require a configured backend/provider or an
**explicit** test-mode opt-in. A missing or failed backend is not an automatic
extractive fallback.

### Optional: the native model backends

To link the real local model backends (generation via GGUF, embeddings, and the
vision/speech capabilities), build with the feature flag:

Foreign shell commands — use the stated working directory and prerequisites; not a standalone Sema program.

```bash
cargo build --release --features real-model
```

:::caution[This downloads models]
The `real-model` build links model adapters; it does not make every backend
ready. Some adapters download weights, while generation needs admitted local
GGUF/tokenizer artifacts. Provision assets deliberately, outside locked-down
sandboxes. Pure first-program examples need no model; learning fixtures declare
their test mode rather than falling back silently.
:::

## Model setup before `simulate`

For the explicitly labelled learning fixtures, add this complete TOML section
to your project manifest. It enables deterministic test generation/schema-fill
and judging, **not** real-model quality or calibrated semantic evidence:

Named real-context configuration fragment — `intro-model-and-dedup`; TOML belongs in `sema.toml`, not a Sema source file.

```toml
[engine]
deterministic = true
```

The [introduction](/) additionally registers an input-sensitive extractive
provider; that provider is visible code, not a hidden fallback. Do not copy test
providers or deterministic mode into a production-model profile.

For real generation, build `real-model`, provision the actual files and configure
`[models] generate` (the GGUF path) together with `tokenizer` (its JSON path), or
configure an admitted `models.bundle`. The bundle and legacy path settings are
mutually exclusive. Remove deterministic test mode and any fixture provider;
otherwise you have not exercised the intended real backend. See the
[model artifact contract](https://github.com/Xpitfire/sema/blob/main/docs/PRODUCTION-READINESS.md)
and [providers](/guides/packaging/) for configuration and authority boundaries.
A model declaration names a binding; it does not itself install assets.

## Put `sema` on your PATH

The binary is standalone; put it somewhere on your `PATH` so you can invoke it as
`sema` from anywhere. For example, into a directory that is already on your PATH:

Foreign shell commands — use the stated working directory and prerequisites; not a standalone Sema program.

```bash
cp target/release/sema ~/.local/bin/sema      # or another PATH directory
```

Alternatively, run it in place with its full path (`./target/release/sema …`) or
via Cargo (`cargo run --release -p sema-cli -- …`). The rest of the docs assume
plain `sema`.

## Verify the install

Check the version and open the interactive console:

Foreign shell commands — use the stated working directory and prerequisites; not a standalone Sema program.

```bash
sema --version          # prints: sema <version>
sema repl               # interactive console — Ctrl-D or :quit to leave
```

`sema --version` confirms the binary is on your PATH and runnable. `sema repl`
drops you into an interactive session where you can evaluate expressions and
inspect definitions.

Running `sema` with no arguments prints the full command list:

Non-runnable sketch/signature or expected output — not standalone Sema source.

```
usage: sema <tokens|parse|check|lint|run|vm|circuit|debug|lean|infer|doc|assure|repl|dap|add|remove|list|lsp> <args>
```

## Run your first example

The repository ships a corpus of runnable example **projects** under
`examples/`. Each is a directory with a `src/` folder and (usually) a `sema.toml`
manifest. Run one from the repository root:

Foreign shell commands — use the stated working directory and prerequisites; not a standalone Sema program.

```bash
sema run examples/polymorphism
```

`polymorphism` is deterministic — it makes no model calls — so it produces the
same output every time and needs neither network nor the `real-model` build. It
exercises the trait/struct/enum system end to end. You can browse the other
projects after reading their explicit profile and external prerequisites:

Foreign shell commands — use the stated working directory and prerequisites; not a standalone Sema program.

```bash
sema run examples/research-agent      # a small agent pipeline on the stdlib
sema run examples/graphrag            # add SEMA_VM=1 to run on the bytecode VM
```

To statically check a project without executing it — the command you will run
after every edit — point `sema check` at the project directory:

Foreign shell commands — use the stated working directory and prerequisites; not a standalone Sema program.

```bash
sema check examples/polymorphism
```

If `sema run examples/polymorphism` prints its summary line and `sema check`
reports no diagnostics, your toolchain is working.

## Installing packages

Sema has a package manager for both ecosystems. `sema add` installs a PyPI
package into a project-local environment (`.sema/venv`, via `uv` with a pip
fallback), immediately usable from Sema; it also installs native Sema packages
from a local path or a `git+<url>` source:

Foreign shell commands — use the stated working directory and prerequisites; not a standalone Sema program.

```bash
sema add numpy                        # a PyPI package, usable natively from Sema
sema add ./greetings                  # a local native Sema package
sema list                             # what's installed
```

The standard library needs no installation — it ships embedded in the compiler
and imports everywhere as `from std.<module> import …`. See
[Project Layout](/start/project-layout/) for how manifests and dependencies fit
together.

## Next

- [Your First Program](/start/first-program/) — write, check, and run a project
  of your own in ten minutes.
- [Toolchain](/start/toolchain/) — a complete reference for every `sema` command.
