# DbgSource — immutable source capture + deterministic replay (§W1)

Continuation lane: verified and completed the aborted DbgSource work. No commits made.

## Landed by the aborted lane (verified in-tree, from git diff of owned files)

- `sema-runtime/src/replay.rs` (new, 261 ln): order-preserving replay digests over journal
  events with wall-time/chain/run-identity fields excluded; `RunEvidenceDigest`
  (digest, event_count, source_set_digest) and baseline-vs-re-execution comparison.
- `sema-runtime/src/debug_snapshot.rs` (+118): schema `sema.source-snapshot/v2`, per-entry
  origin lineage (`file` | `stdlib` | `patch:<id>`), borrowed `SourceSnapshotRequest`
  (zero clones on the capture-off path), execution-provenance encoding, bounds
  (1,024 sources / 1 MiB source / 8 MiB total / 15,000 decls), content-derived
  `source-<sha256>` identities under domain `sema.source-id/v1`.
- `sema-runtime/src/journal.rs` (+75): verify-only permission helpers, pending→publish
  flow carrying the snapshot pin into the manifest.
- `sema-runtime/src/loader.rs` (+134, capture flow): opt-in only via `[journal]
  source_capture = true` or `SEMA_DEBUG_SOURCE=1` (`Debugger => true` implicit path
  removed); children (`RunContext::is_child`) and `build_from_modules` hard-disabled;
  effective-code capture after stdlib injection + persistent patch replay, patch
  overlays as `<module>@<id>` entries; capture-scoped preflight failure publishes
  loud `load.error` evidence without sources.
- `sema-runtime/src/debug_web.rs` (+467): server split, preconnect-400 hardening,
  `scan_events`, source index/content endpoints validating pins.
- `sema-cli/src/main.rs` (+160): `sema debug serve|run|replay`; replay exits 0 match /
  1 divergence / 2 usage-or-validation.
- lib API: `run_evidence_digest`, `replay_project_against`, `latest_debug_run`.
- `tests/run_store.rs` (+2): fan-out project opts in; root captures, all 3 child
  sessions assert no `source_snapshot` and no `sources/`.
- `tests/debug_source_capture.rs`: 8 tests written before cutoff.
- `debug-ui/`: NOT touched by the lane (git status clean there); its existing suite
  already validates v2 source index pins, identities, spans, and immutable-id rendering.

## Finished by this continuation

- `tests/debug_source_capture.rs` (now 518 ln, 10 tests):
  - Hardened capture-off parity to true byte-parity: same-root A/B (no config vs
    explicit `source_capture = false`), byte equality after masking only run-scoped
    volatile fields (`run_id`, `started_at`, `time`, `ts`, `prev`, `hash`), plus
    zero-capture-work evidence (no `source`/`capture` vocabulary anywhere in
    journal/manifest, artifact tree exactly {journal.jsonl, manifest.json}).
  - New `opt_in_capture_pins_applied_patch_overlays_with_recomputable_identities`:
    persistent hotpatch run → ledger replay run pins `file` + `stdlib` + `patch:p0001-*`
    origins, overlay label `main@p0001-*`, patched body captured, content digest and
    source id recomputed from pinned bytes for every entry, manifest `patch_ids`
    provenance, validated read accepts the run.
  - New `child_sessions_never_capture_even_when_the_parent_opts_in`: isolated
    `parallel [agent(x) ...]` fan-out inside the named target; parent captures, both
    child run stores have no snapshot/sources (run-id comparison, symlink-safe).
  - Factored `assert_recomputable` (shared identity recompute) and poison-tolerant
    `env_lock()` guard (no lock-result unwraps; `parking_lot` is not in the
    workspace dependency tree, so no new dependency was introduced).

## Test evidence (exit codes)

| Suite | Result | Exit |
|---|---|---|
| `cargo test -q -p sema-runtime --test debug_source_capture` | 10 passed / 0 failed | 0 |
| `cargo test -q -p sema-runtime --test run_store --test trace_packet --test journal_audit --test prompt_debug` | 13 passed (8+2+2+1) / 0 failed | 0 |
| `debug-ui`: `npm test` (tsc build + node --test), unmasked subprocess exit | 9 passed / 0 failed | 0 |
| `cargo build -q` (workspace, pinned toolchain) | no output → 0 warnings | 0 |

CLI smoke (scratch project, capture on): `sema debug replay <proj> --against <baseline>`
→ exit 0 "replay digests MATCH" (same event count + source-set digest); after a
source edit → exit 1 "replay digests DIVERGE" with differing source-set digests.

## Honest gaps / out of scope

- Governed attach (authenticated live attach to a foreign process) — not implemented.
- Time-travel forks (branching a replay mid-run) — not implemented; replay is
  whole-run digest comparison only.
- No canonical AST serialization exists in sema-core, so provenance pins sources,
  never AST digests (explicit `availability` reasons in the manifest).
- Replay CLI verified manually (exit codes above); no automated CLI-level test for
  `sema debug replay` — runtime API paths are covered by the test target.
- `capture_artifacts_keep_their_creation_time_private_modes` is `#[cfg(unix)]`.
