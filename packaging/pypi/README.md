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
maturin publish -m packaging/pypi/pyproject.toml           # or: twine upload target/wheels/*
```

Publishing requires PyPI credentials. No generated cargo-dist release workflow
is currently committed, and no per-platform wheel lifecycle has been exercised;
build, clean-install, smoke, publish, and digest-verified fetch remain gates.
