# Sema example corpus

These are executable language/runtime consumer examples, not illustrative helper elisions. Their acceptance levels differ: bounded native computation, explicit synthetic/deterministic consumer profiles, actual foreign bridges, and separately admitted model/hardware/scientific/lifecycle lanes. An executable example is not automatically production-ready or scientifically/clinically validated.

## Authoritative inventory

[`../scripts/examples-manifest.json`](../scripts/examples-manifest.json) is the exact shared inventory for every nested example entry, the pilot, the eight benchmark entrypoints, and canonical SDK consumer lanes. Each row binds namespace, sources, required input files, entry arguments, profile environment, authoritative grade, expected success/typed rejection, and behavioral validators. Release/runtime/VM/parser/fuzz/docs consume that inventory. Newly discovered, stale, duplicated or unclassified source entries fail reconciliation; no fixed entry count substitutes for coverage.

The canonical Sema SDK package is local `sema_sdk` under `sdk/sema`; consumers import `sema_sdk.ai`. Fresh SDK consumers install only admitted canonical package metadata/source with the actual `sema add` command. Ignored runtime materializations under `.sema/packages` are not another maintained API surface. The gate records metadata version/file digests and compares installed files; the native installer itself does not enforce a version/hash lock.

## Representative projects

| Project | Scenario | Main pressure points |
|---|---|---|
| `crisis-logistics` | Multi-agency disaster response dispatch | Cross-agency policy, semantic deduplication, route planning, monitored public reports |
| `finops-ledger` | Regulated payment reconciliation and anomaly review | Adversarial documents, taint/endorsement, audit trails, regex `match`, validated interpolation, typed SQL, native config/DI, tap collectors, native parallel map/search |
| `robotics-cell` | Warehouse robotics recovery and maintenance | Physical monitors, native/ported interop, structured concurrency, patch-scoped healing |
| `trial-safety` | Clinical-trial adverse-event review | PII policy, human adjudication, calibrated extraction, no autonomous medical action |
| `semantic-library` | Book/paper knowledge operations | User-defined semantic operators, native prompt templates, context state machines |
| `hybrid-interop` | Existing Python/TypeScript/C code wrapped by Sema | Bridge declarations, inline foreign blocks, holistic `sem` descriptors, re-validation membranes |

## Gate and evidence tiers

Build the actual current CLI and matching-feature runtime test probe before selecting a gate. Release qualification also requires genuine source/tool/command-bound build receipts; a source hash beside an unrelated binary is not build proof.

```sh
# Select managed SEMA_EXAMPLES_PYTHON and genuine Lean4.10.0 via SEMA_LEAN_TEST_BINARY.
cargo build --locked -p sema-cli
cargo test --locked -p sema-runtime --test examples_run --no-run --message-format=json > /tmp/sema-example-probe-artifacts.jsonl
probe="$("$SEMA_EXAMPLES_PYTHON" scripts/select_examples_probe.py /tmp/sema-example-probe-artifacts.jsonl)"
SEMA_RELEASE_BINARY=target/debug/sema SEMA_EXAMPLES_RUNTIME_PROBE="$probe" bash scripts/test-release-examples.sh --portable-only
```

The v2 evidence distinguishes `portable_status`, `software_status`, `operational_status`, and `full_status`. A portable-only or selected-entry run never qualifies the complete software corpus. For diagnosis, `--id ENTRY` validates the complete inventory but executes only that entry; its `scope=selected-entry` remains explicit.

Full corpus software qualification requires all fourteen concrete software lanes. Only `lean-production`, `robotics-hardware`, `crisis-live-model-routing`, and `trial-regulatory-export` remain explicitly **UNQUALIFIED** operational limits. When every software obligation passes, `software_status=PASS` permits the corpus software gate to pass while `operational_status=UNQUALIFIED` and `full_status=INCOMPLETE` remain visible. Security, packaging, native-platform and other workflow gates are still separately mandatory.

`examples_manifest.py qualify` independently replays the retained portable source/input/package, command, log, runtime, domain, consumer-case and tree/VM evidence before validating every software-lane receipt. It requires the original `--portable-evidence`, separate `--evidence` output, genuine `--binary-build-receipt` and `--runtime-probe-build-receipt`, all fourteen `--lane-evidence LANE=PATH` inputs, `--lane-subjects`, and explicit `--verification-tools`. CLI/probe features must match; lane subjects may be genuinely built feature/platform variants from the same source. Never infer executable authority from receipt fields.

`--portable-artifacts` can relocate the original attempt directory without changing historical argv/cwd or the original receipt bytes. A full `run` produces its original portable receipt and the derived qualification separately. Prior output receipts and attempt directories are not overwritten. See `docs/INSTALL.md` for the canonical local workflow phases and input setup.

Every portable or explicitly managed-formal row requires actual clean check, strict run, the correct grade with genuine nonempty passing tests (where assurance applies), and meaningful typed runtime/result/domain-artifact validation. CLI run does not print every returned value: typed `RunOutcome` is a complementary mandatory tier, not a reason to rewrite quiet examples with fixed output markers. Biological headless executes native computation, not an external Python backend; its actual startup bands, conservation and physiological trace/clocks are checked, not its constant exit value. Its unchanged 60-second fasting plus 300-second glucose-step workload completed in 466.8 wall seconds on Darwin ARM64; the manifest gives each CLI run and runtime probe a bounded 960-second deadline, while assurance keeps the 300-second default. Genuine Python/OpenMM and live atomic evidence remain separate mandatory software lanes. Whole-project Lean Gold requires `SEMA_LEAN_TEST_BINARY` to select genuine Lean 4.10.0; the ordinary `--profile hermetic` run still invokes no proof kernel. Tree and VM-requested executions use separate admitted input/output roots, including VM-selected assurance. VM evidence records bytecode and explicit tree fallback coverage; VM-requested is not all-bytecode.

Isolation copies only admitted files before traversal/copying: no virtualenv, package cache, `.sema`, atomic/preparation cache, node_modules, viewer dist or historical/generated output tree is copied. Required test inputs under `state` remain admitted explicitly. Strict environment/profile selection is per row, never blanket deterministic ML/hardware substitution. Generated journals and artifacts live only in private roots.

Release evidence embeds per-engine typed snapshots, input/package identities and actual behavioral artifacts, and retains private attempt directories next to the JSON evidence report. Failed runs preserve logs and outputs for diagnosis; cleanup never deletes the only release evidence. The five repaired loader families also execute declared fresh-root CLI cases: bounded same-path JSON/CSV changes, missing/malformed input rejection, crisis capacity changes, subject-specific trial labs, robotic bin/timeout cases, library claim content changes, and real finops discovery/dry-run/tenant/config behavior. Mutations are confined to declared data; source files, caches and hardware/model adapters are never changed.

The owned command runner retains original stdout/stderr and structured invocation records, enforces each profile's finite deadline, and preserves failed-attempt logs. Immutable admitted input copies remain separate from mutable execution roots, so validation does not confuse post-run state with the actual starting input.


## Boundaries

- Crisis fixture allocations consume a named offline route-risk table and conserve scarce capacity; they are not real routing/network or autonomous deployment evidence.
- Trial fixtures are explicitly synthetic and pseudonymous. Subject/site lab separation, quarantine and deidentification are real consumer gates; model calibration, attachment parsing and human-approved regulatory export are separate prerequisites. No autonomous medical action is admitted.
- Robotics defaults to geometry-derived offline planning/telemetry analysis with `hardware_executed=false`. Infeasible latency budgets remain infeasible. Real commissioned drivers/interlocks and joined fault/stop evidence are needed for a hardware lane.
- Finops consumes actual sorted statements/typed ledger files and persists input-bound reconciliation evidence; analyst-only drafts are not regulatory exports. Dry-run computes results without writes. SQL/live approval remain separate boundaries.
- Semantic-library fixtures perform exact claim/provenance record/line operations, not learned semantic understanding; genuine generation/embed/judges need their own admitted identity/calibration evidence.
- SDK multimodal fixtures prove real bridge/file/WAV container/frame behavior, not STT/TTS/model accuracy. The `real` backend requires actual model artifacts, managed packages and inference acceptance, with no silent fixture fallback.
- Lean hermetic elaboration/concrete cases, real development `CheckedUntrusted` kernel execution, and confined immutable production verification are separate grades of evidence. Development never becomes `Verified`.
- Biological headless implementation checks, historical calibration and real atomic/live lifecycle science are separate parent-owned contracts; known model limitations remain visible.
- Benchmark entry correctness and exact intended rejection are not performance qualification. Runtime-tracing v3 requires the ten-lane host-qualified policy/matrices; scientific-modular requires genuine three-platform archive-bound evidence.
- Real upstream Quarks/Dentate/AutoGen/LangGraph and applicable language/framework parity suites remain mandatory independent oracle evidence. The Quarks source/interpreter setup is documented in its project README; private CI read authorization is an explicit release prerequisite.

Conventions remain canonical `.sema` modules/imports, explicit effects/policy, hard safety contracts, soft semantic monitoring only where named, and fail-closed replay/healing until genuine repaired replay evidence exists.


## Library, bounded agents, finite logic and Lean evidence boundaries

These profiles return meaningful computed or input-derived values. A documented
acceptance contract is not a recorded passing run: use the shared manifest gate
and retain its actual per-engine result and artifact evidence. Run strict check,
CLI, tree, VM and assurance in separately admitted fresh roots; never copy old
`.sema` state as evidence.

| Project | Portable profile and grade | Actual consumer contract | Boundary |
|---|---|---|---|
| `semantic-library` | `consumer-fixture`, gold; `SEMA_LIBRARY_PROFILE=consumer-fixture SEMA_DETERMINISTIC=1` | Recursively admitted JSON Book/Paper inputs, complete claim/citation projections, idempotent integration, exact `(claim id, citation URI)` redaction, preserved surviving chapter order, and returned/persisted draft equality | Exact source-qualified line processing, not paraphrase understanding or scientific validity. Model profile needs real configured backends and calibrated judges; soft checks are not publication approval. |
| `agent-research` | `scripted-research-consumer`, silver | Explicit local `agent.execute` fixture preserves nonempty questions and ordered `source:` evidence through parallel fan-out and synthesis; empty/unattributed inputs reject | Synthetic attribution/synthesis, not live search, factual verification or source quality. |
| `agent-scientific` | `scripted-scientific-consumer`, silver | Explicit finite fixture admits both agreeing and disagreeing observations for `1 + 1 = 2` and `2 + 2 = 4`; only disagreement spawns the confined proof auditor and drafts a correction | Synthetic protocol only, not experimental validation, ML accuracy or universal proof. A false verifier answer fails an executable nonrepairable guard. |
| `agent-software` | `scripted-software-consumer`, silver | Request-derived explorer evidence flows through owned engineer work and a hardener that preserves the supplied synthetic verdict; false verdicts reject unchanged | `verified` is a synthetic protocol field, not an actual build/test, deployment or security approval. No repository files are modified by the fixture. |
| `finite-sets-logic` | `native-finite-logic`, silver | Computes canonical finite-set algebra and explicit strong-Kleene outcomes; returned JSON contains lists, counts and booleans derived from actual operations | Unknown is neither false nor implicitly coerced. Bounded finite operations do not establish unbounded set theory. |
| `lean-theorems` | `hermetic`, gold; `--profile hermetic` | Strict check elaborates six actual theorem declarations; runtime evaluates 31 concrete cases including negative dividends and half-open/empty ranges | Elaboration and concrete cases are not universal Lean kernel proof. |

The agent providers are deliberately explicit local fixtures, with
`engine.deterministic=false`, not silent built-in mock fallbacks. Their finite
admission domains are covered by authored positive/negative tests. Result guards
run after actual calls in statement position; they do not assert impossible
all-string signature properties. Pure provenance-string functions retain genuine
all-string signature properties with nonempty generatable domains. Negative
assertions remain outside bound `expect`/`except` catches, so a missing rejection
cannot be swallowed as success.

Library data admission includes `library/invalid/fractional-year.json` alongside
all other declared fixtures. Its actual JSON value `2026.9` must reject before
integer normalization; valid citation years remain raw machine integers in
1400–2200. A candidate redaction is admitted before writing through the same
`persist_redacted` boundary used by the model path. Reordering surviving chapters
is rejected, even when all records remain present. Unaffected chapters survive
exactly; affected chapters keep unrelated claims in their original order. Fully
owned chapters are removed, with one empty structural chapter retained only when
none survive. Canonical outputs are `out/library/runtime-systems.json` and
`out/library/runtime-systems-redacted.json`, matching the returned
`LibraryPass(profile, integrated, redacted)` fields.

For actual development Lean evidence, select `--profile development` with a real
complete Lean 4.10.0 installation on PATH and no production kernel/toolchain pins.
The example does not clear pins or install/rewrite an executable. It checks all
six exact translations and requires a genuinely rejected `x < x` theorem. The
receipt schema is `sema.lean-check/v4`, with provenance exactly
`development-path-executable-not-production-trusted`, status `CheckedUntrusted`,
`accepted=false`, and `lean.is_verified=false`; it retains real source/kernel
SHA256 identities and process/version results. A missing or wrong toolchain
fails; there is no simulated executable or fallback. Production remains a
separate unavailable prerequisite: a root-owned immutable complete pinned
toolchain, deny-by-default confinement, authenticated origin and independent
certificate replay. Development success never satisfies production verification.
