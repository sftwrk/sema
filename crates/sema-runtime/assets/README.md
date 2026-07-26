# Embedded runtime assets

Two kinds of asset live here, and they are maintained differently.

`debug-ui/` holds byte-for-byte packaging copies of the canonical repository
bundle in `debug-ui/`. They are kept crate-local so Cargo and Maturin source
distributions remain self-contained. Do not edit these copies directly — edit
the repository copy and re-sync.

`stdlib/sema/` is **canonical, not a copy**. It is the Sema standard library,
and `../src/stdlib.rs` embeds it with `include_str!`, so this is the only tree
that ships. Edit these modules in place. A repo-root `stdlib/sema/` duplicate
used to exist; it silently drifted (it never gained the crypto, files, json and
toml modules) and was removed. Register any new module in `STDLIB` in
`../src/stdlib.rs` — a test there fails if the two disagree.

Run `python3 packaging/pypi/sync_runtime_assets.py --check` to verify both the
per-asset and aggregate byte budgets and detect `debug-ui/` drift, or
`--sync` to refresh the mirrored `debug-ui/` copies.

These files retain the source repository's proprietary `UNLICENSED` status. No
additional redistribution or publication permission is granted.
