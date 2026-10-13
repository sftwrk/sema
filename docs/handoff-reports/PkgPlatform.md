# PkgPlatform — package lifecycle + docs-site + VS Code gates (W7)

This is retained historical evidence, not the current documentation-site gate.
The Pagefind search implementation below has been retired because its browser
WASM includes a GPL-3.0-only constituent. The MiniSearch replacement requires new
source-bound asset/license and browser evidence; these old build results do not
qualify the replacement or approve Pagefind redistribution.

Lane: Toolchain/release engineer. Date: 2026-07-10. Host: macOS 26.1 (Darwin 25.1.0), arm64.
Toolchain (pinned): cargo 1.92.0 (Homebrew), rustc 1.92.0 (ded5c06cf 2025-12-08), rustdoc 1.92.0, node v25.2.1, npm 11.6.2.
All cargo commands: `RUSTC=/opt/homebrew/bin/rustc RUSTDOC=/opt/homebrew/bin/rustdoc CARGO_TARGET_DIR=/tmp/sema-target-pkgplatform /opt/homebrew/bin/cargo …` from `sema/`.

## Evidence (exit codes captured unpiped)

| Gate | Command | Exit | Result |
|---|---|---|---|
| CLI debug build | `cargo build -q -p sema-cli` | 0 | 0 warnings |
| CLI release build | `cargo build -q --release -p sema-cli` | 0 | binary staged to `sema/target/release/sema` (v0.1.0) for docs generator |
| Package lifecycle suite | `cargo test -q -p sema-cli --test pkg_lifecycle` | 0 | **7/7 passed** (3.16s) |
| docs-site deps | `npm ci` (sema/docs-site) | 0 | 381 packages |
| docs-site build | `npm run build` (generate + astro) | 0 | 98 pages; generator used the **fresh** release CLI: language-spec 9 §, grammar 1, stdlib-api 11 modules, examples-api 19 examples, skill file — no SKIPPED sections |
| Pagefind | (inside astro build) | — | **native arm64 success**: 98 HTML files indexed in 0.91s, no wasm/binary fallback errors |
| vscode deps | `npm ci` (sema/editors/vscode) | 0 | 14 packages |
| vscode compile | `npm run compile` | 0 | tsc --noEmit clean; esbuild bundle `dist/extension.js` 770.3 KB |
| vscode package | `npx @vscode/vsce package` | 0 | `sema-language-0.2.0.vsix`, 128 files, 281.4 KB (288,152 B on disk). No publish attempted. |

## Lifecycle test — `crates/sema-cli/tests/pkg_lifecycle.rs` (new)

Drives the real `sema` binary (`CARGO_BIN_EXE_sema`) per invocation with explicit exit-code asserts:

1. `full_lifecycle_add_run_upgrade_rollback_remove_stale_import_fails` — init project → `sema add <local path>` (exit 0, dir + single `sema:greetpkg` manifest line) → `sema run .` uses the import (stdout `v1: Hi, Sema`; journal parsed from the `journal at <path>` stderr line contains `"kind":"run.start"`, `"kind":"run.end"`, `"outcome":"ok"`) → upgrade v2 (new behavior, no manifest dup) → rollback by re-adding v1 (old behavior restored) → `sema list` shows `sema:greetpkg` → `sema remove greetpkg` (exit 0, dir + manifest entry gone) → stale import fails **loud**: exit 1, `run failed` + `unresolved import … greetpkg`.
2. `corrupt_manifests_fail_closed` — missing `name` (exit 1, "missing name"), empty name (exit 1, "invalid package name"), invalid-UTF-8 manifest (exit 1, "unreadable sema-pkg.toml"); nothing installed.
3. `path_escape_names_fail_closed` — `../evil`, `..`, `a/b`, `a\b`, `.hidden`, absolute path: all exit 1 "invalid package name"; canary dir outside `.sema/packages` intact (the absolute-name case would previously have hit `Path::join` base replacement + `remove_dir_all`).
4. `oversized_install_is_bounded_and_preserves_previous_version` — 8 KiB payload vs `SEMA_PKG_MAX_BYTES=512` → exit 1 "install budget"; **no `.stage-*` residue and the previously installed v1 still runs** (failed upgrade is non-destructive).
5. `cyclic_package_imports_added_via_cli_stay_bounded_and_deterministic` — two mutually importing packages installed via one `sema add`; two runs, exit 0, identical output `11` (each module executes once; matches loader contract).
6. `removing_unknown_packages_and_bad_usage_fail_loud` — unknown remove: exit 1 "not installed"; `sema remove`/`sema add` with no args: exit 2 usage.
7. `symlinked_package_content_is_rejected_at_install` (unix) — package src containing a symlink to an outside secret: exit 1 "symlink … forbidden", nothing installed.

## pkg.rs defects found by the test and fixed (small, scoped; `crates/sema-cli/src/pkg.rs`)

| Defect | Fix |
|---|---|
| `sema add` created `.sema` with default 0755; the runtime journal fails closed on non-0700 `.sema` → **add-then-run failed on every fresh project** | `create_private_dir_all` (DirBuilder mode 0o700 per component) used for `.sema` / `.sema/packages`, mirroring journal `secure_directory` |
| `sema remove` could not remove native packages: demanded `.sema/venv`, never deleted `.sema/packages/<name>`, and could not match the `sema:<name>` manifest line | remove now routes native vs Python; native removal deletes the install dir + `sema:<name>` manifest entry with no venv requirement; unknown packages fail loud (exit 1) |
| Manifest `name` flowed unvalidated into `Path::join` + `remove_dir_all` — `name = "/abs"` or `"../x"` escapes (join with an absolute path replaces the base) | `validate_pkg_name`: 1–100 chars of `[A-Za-z0-9_-]`, single path component, validated before any FS op (also applied in `remove`) |
| Unbounded install copy (no byte/entry/depth limits; devices/sockets copyable; symlinks dereferenced → could smuggle outside content into the install) | `copy_dir_bounded`: 64 MiB default byte budget (`SEMA_PKG_MAX_BYTES` override), 4096 entries, depth 32; symlinks rejected (never dereferenced, matching loader posture); non-file/dir entries are typed errors |
| Upgrade did `remove_dir_all(dest)` **before** copying — a failed upgrade destroyed the working install | stage + backup-rename swap: bounded copy into `.sema/packages/.stage-<name>`; then dest → `.old-<name>`, stage → dest, drop backup — all same-directory renames. Copy failure keeps the previous version untouched (test-proven); a failed final rename restores it from the backup |
| Unreadable (e.g. non-UTF-8) manifest reported as "no sema-pkg.toml" | distinct "unreadable sema-pkg.toml in …: <io error>" |

No changes to `main.rs` (pkg dispatch arms untouched; DbgSource lane owns it).

## Supported-platform statement (for Main to integrate — central docs not edited)

| Platform | cargo build/tests | pkg lifecycle (add/upgrade/rollback/remove) | docs-site (Astro + Pagefind) | VS Code ext (compile + vsce) | Status |
|---|---|---|---|---|---|
| macOS arm64 (26.1, Homebrew rust 1.92.0) | verified | verified | verified (Pagefind native ok) | verified | **Supported (verified in this lane)** |
| macOS x86_64 | untested | untested | untested | untested | Untested |
| Linux x86_64/arm64 | untested | untested | untested | untested | Untested (docs-site Dockerfile exists but was not exercised here) |
| Windows | untested | untested | untested | untested | Untested; `create_private_dir_all`/journal privacy checks are unix-gated no-ops — needs its own review |

## Observations for Main (not fixed; out of scope or not mine)

- `sema/editors/vscode/crates/sema-math/` is a committed stray copy of a crate; excluded from the vsix by `.vscodeignore` (`crates/**`) so packaging is unaffected, but it should probably be deleted from git.
- vsce warnings (non-fatal): missing `repository` field in package.json; no LICENSE file at the extension root. Also the vsix double-ships `vscode-languageclient` (un-ignored in `.vscodeignore`) although `dist/extension.js` already bundles it — ~630 KB avoidable.
- `sema/target/{debug,release}/sema` binaries pre-existed (other processes build there). The docs gate above used my freshly built release binary (copied over `sema/target/release/sema`); generated reference diffs under `docs-site/src/content/docs/reference/**` reflect sibling lanes' in-flight example/spec changes and are left uncommitted per constraints.
- Mid-lane, workspace builds were transiently broken by in-flight sibling edits (sema-math E0599/E0425, sema-runtime solver.rs/debug_web.rs); coordinated via irc (EqBigInt, DbgSource) and re-verified green after their fixes.
- Registry/hosted-index (`sema add <name>` without path/git) remains unimplemented per §5.46 — spec already states this honestly; git+ source path exists but was not exercised here (offline determinism).
