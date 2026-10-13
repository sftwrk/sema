# sema-lang wheel candidate

This directory is the maturin scaffold for a future `sema-lang` wheel containing
the `sema` command. The project is not currently published on PyPI, so the
following is the intended post-publication interface, not an available install
command today:

The candidate is proprietary and marked `LicenseRef-Proprietary`; no permission
to redistribute or publish it is granted by this scaffold.

The official PyPI JSON endpoint returned 404 for `sema-lang` on 2026-07-11.
That point-in-time result does not reserve the name. Release remains blocked
until the owner reserves it and configures a Trusted Publisher.

```bash
pip install sema-lang        # or: uv tool install sema-lang
sema run myproject
sema add numpy==2.4.6        # exact PyPI version, usable from Sema natively
```

This wheel ships the fast, portable runtime (no ML stack). For the GPU model
backend (candle/Metal), install the `real-model` variant or build from source:
`cargo build --release -p sema-cli --features real-model`.

## Publishing (maintainers)

```bash
maturin build -m packaging/pypi/pyproject.toml --release   # build the wheel
maturin publish -m packaging/pypi/pyproject.toml --no-sdist # or: twine upload target/wheels/*
```

Build source distributions only via `bash packaging/pypi/validate_packages.sh`.
It builds each Rust-backed sdist from a temporary copy staged in the sdist's own
layout, which carries the vendored `[patch.crates-io]` trees from
`security/rust-vendor.json`. It then extracts the sdist, requires
`cargo metadata --offline --locked` to resolve every vendored crate to its
in-sdist path with `paste` absent, and rebuilds the wheel from the extracted
sources. A plain `maturin sdist` or `maturin publish` from this directory omits
`vendor/`, so its sdist is not self-contained.

Publishing requires PyPI credentials. No generated cargo-dist release workflow
is currently committed, and no per-platform wheel lifecycle has been exercised;
build, clean-install, smoke, publish, and digest-verified fetch remain gates.
