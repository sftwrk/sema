# sema (PyPI)

`pip install sema-lang` installs the `sema` command — the runtime for the
[Sema](https://github.com/Xpitfire/sema) language, the first general-purpose
neurosymbolic programming language.

```bash
pip install sema-lang        # or: uv tool install sema-lang
sema run myproject
sema add numpy               # add a PyPI package, usable from Sema natively
```

This wheel ships the fast, portable runtime (no ML stack). For the GPU model
backend (candle/Metal), install the `real-model` variant or build from source:
`cargo build --release -p sema-cli --features real-model`.

## Publishing (maintainers)

```bash
maturin build -m packaging/pypi/pyproject.toml --release   # build the wheel
maturin publish -m packaging/pypi/pyproject.toml           # or: twine upload target/wheels/*
```

Requires PyPI credentials; CI (cargo-dist + maturin) builds per-platform wheels.
