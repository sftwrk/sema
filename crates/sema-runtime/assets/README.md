# Embedded runtime asset copies

The files below this directory are byte-for-byte packaging copies of the
canonical repository assets in `debug-ui/` and `stdlib/sema/`. They are kept
crate-local so Cargo and Maturin source distributions remain self-contained.

Run `python3 packaging/pypi/sync_runtime_assets.py --check` to detect drift or
`python3 packaging/pypi/sync_runtime_assets.py --sync` to refresh all 14 bounded
copies. Do not edit the copies directly.

The copies retain the source repository's proprietary `UNLICENSED` status. No
additional redistribution or publication permission is granted.
