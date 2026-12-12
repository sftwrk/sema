# TODO

## Release repair and production publication (2026-10-13)

Owner request: analyse the open review/release work, fix it, package, push and
publish to Cortex production. Prior-good production identity: sema-docs 0.1.2,
commit c615fadadff2 (deployed 2026-08-10) on cortex-worker-1.

### Pending

- [ ] Deploy sema-docs: main is pushed (7176f0c + pin fix 9569d2c), but Cortex
      job dep_mv6yrjws_5a458269 failed on cortex-worker-1 before building:
      `could not lock config file .git/config: Permission denied` in the runner
      workspace. Production remains on 0.1.2 (c615fad), healthy. Fix runner
      workspace ownership (owner-approved host change), then redeploy.
- [ ] Final verification chain after the bio runtime-deadline change was red:
      the release bio `run` stage hit its 960 s deadline (earlier runs: ~470-580 s)
      and `native_registry` `net.patch` failed with EAGAIN (os error 35) while
      the host was loaded; scientific gate and corpus need an idle rerun. Docs
      build/site PASS; snippets need that fresh corpus evidence.
- [ ] Implement D36 `reflect(T)`/`reflect(f)` (`TypeInfo`/`CallableInfo`,
      LANGUAGE §5.23): specified but never bound; snippet fixture
      `guides-reflection-template` stays a failing runnable acceptance case.
- [ ] `language-generated-scorer` / `syntax-generated-scorer`: fences must also
      declare the path-scoped `model.load("models/scorer.gguf")` row, and the
      admitted TinyLlama bundle cannot generate the required Sema scorer within
      its 2048-token context; needs a capable admitted model (INCOMPLETE).
- [ ] `sema check` does not flag missing decorator/wrapper effect rows
      (`@memoize` needs `memory.read, memory.write`, §5.53); only run denies.
- [ ] finops-ledger: supervised `persist_batch` and offline batch records share
      `state/batches/` with different schemas; give supervised records a path.
- [ ] candle 0.11 pulls gemm 0.19, whose gemm-common f16 inline asm needs the
      `fullfp16` target feature: on aarch64 Linux (not a release target) the
      workspace builds only with `RUSTFLAGS="-C target-feature=+fp16"`.
      x86_64 Linux, macOS arm64 and Windows x64 build as before (2026-12-08).
- [ ] security/native-notices (THIRD-PARTY-NOTICES.txt, provenance.json) predates
      the 2026-12-08 advisory batch: it still lists gemm 0.17/0.18, tokenizers
      0.20.4, rusqlite 0.32.1, zip 1.1.4 (and rustls 0.23.41, already behind
      before the batch). No gate compares it to Cargo.lock and its generator
      is not in this repository; regenerate it for the current graph before
      the next tagged release ships it in the archives.
- [x] (2026-12-08, sema#11: all four lanes PASS locally. The 244 rust
      `panic-in-function-returning-result` findings are fixed in code, not
      dispositioned: test setup panics moved into non-Result helpers such as
      tests/common `write_project`, production invariants made structural or
      propagated as each function's own error. The 5 reviewed rust findings were
      re-keyed after their files changed; their code is unchanged.)
      Local SAST lane (CodeQL replacement) was not yet green: rust had 244
      untriaged `panic-in-function-returning-result` (unwrap/expect in Result fns,
      132 in tests). (2026-12-08: actions PASS after the zizmor fixes in sema#11:
      job names, permission comments, concurrency, `$/` self-repository calls,
      npm unpacked from its sha512-verified registry tarball; on self-hosted runners every lane had failed first on
      the vendor child's missing libpython, now fixed.)
      javascript-typescript and python PASS. The 8 security-relevant findings
      (4 zeroed POD structs, 1 test shell, tar extract, 2 cargo-dist templates)
      are reviewed false positives in security/sast/dispositions.json.
- [x] (2026-12-08, owner go "sema: löse ja": re-pinned to the served
      6ee2b2c9745e (2026-07-10, last commit of the orphan's day); the oracle's
      five scenario lines are byte-identical at every served commit from
      2026-07-10 08:40 to 2026-07-11 08:00, so the pinned engine semantics did
      not move; the parity suite re-verifies it in CI.) Quarks parity pin 6ec748e (QUARKS_SHA) exists only as an orphaned local
      commit in ~/workspace/omegaXiv-v3; github.com/flnzba/omegaXiv-v3 does not
      serve it, so the canonical `workflow_gate.py verify` cannot bootstrap the
      Quarks oracle in a fresh checkout. Owner decision: publish a ref for that
      commit upstream or re-pin to a served commit and re-verify parity.
- [x] (2026-12-08: read-only deploy keys on sftwrk/dentate and sftwrk/omegaXiv-v3,
      secrets SEMA_ORACLE_KEY_DENTATE/_QUARKS, read only by
      scripts/ci-oracle-sources.sh right before the verify phase, which fetches
      exactly the gate's pinned commits; validate_workflow_structure.py enforces
      it.) Dentate oracle in CI: `workflow_gate.py oracles()` now clones the pinned
      Dentate (2084188) and binds DENTATE_M6_ROOT, verified from a fresh clone
      on a developer-authenticated host. github.com/sftwrk/dentate is private
      and the release workflow supplies no cross-repository read credential
      (GITHUB_TOKEN is SEMA-scoped), so hosted CI cannot fetch it yet. Needs an
      explicit least-privilege read credential (owner decision).

### Completed

- [x] (2026-12-08, sema#11) Security gate advisories: candle 0.11.1 (zip 9.9,
      paste→pastey for gemm 0.19 ×7, pulp 0.22.3, tokenizers 0.23.2 re-vendored,
      0.17/0.18/0.20 vendors dropped; Metal kernels compiled on macOS only),
      rusqlite 0.43 (libsqlite3-sys 0.40; authorizer errors surface as DbError),
      rustls 0.23.48, rustls-webpki 0.103.17, url 2.5.9, serde_json 1.0.157,
      rustix 1.1.6 in all three Cargo locks; astro 7.4.14, undici 8.14.1, zod
      4.6.7, hono 4.13.24 and five intelligence npm fixes; pillow 13.0.0,
      setuptools 84.1.0, langgraph 1.2.14 (parity re-verified), certifi/filelock/
      opentelemetry-api refreshes. License ledgers updated by exact upsert.
- [x] Template heads: Rust parser now requires `(params) -> Prompt[T]` like the
      EBNF/tree-sitter grammars (LANGUAGE §5.14); trial-safety templates typed;
      regression test `templates_declare_parameters_and_prompt_result_type`.
- [x] Stale contracts after the earlier session: CLI usage pins (`lint`), SDK
      effect rows in loader_confinement, three conformance anchors, 146 rustfmt
      files, Quarks oracle (pydantic-ai-slim 1.107.7 importable, OSV-clean).
- [x] Security: rustls 0.23.45 (3 locks), brace-expansion 2.1.7, sdk/python
      accelerate/aiohttp/anyio/datasets/fsspec/multidict/urllib3 bumps; OSV and
      cargo-deny clean; license inventories refreshed by technical review.
      Drifted security surfaces reviewed (native/unsafe, runtime boundaries,
      CI/scripts/site); fixed playground unbounded output buffering (DoS) and the
      MCP compiler spawn cwd (Windows planted binary).
- [x] sema-physics: network sweeps keep ≥64 cells per partition; the
      biological-computer silver assurance fell from 1710 s to 304 s.
- [x] Corpus repairs: sdk-multimodal return type, robotics-cell (policy-correct
      publication test, pure admission/settlement decisions), finops-ledger gold
      mutation tests, pilot exact invalid-action expectation, bio assure deadline.
- [x] Docs: cross-section LANGUAGE anchors rewritten by the generator; site link
      validation PASS (157 pages, 33,607 links).
- [x] PyPI sdists are self-contained: packaging stages each sdist with the
      vendored paste->pastey patch trees and verifies the extracted sdist's
      locked Cargo graph (vendored path sources, `paste` absent); a repo-level
      `.cargo/config.toml` was rejected because extracted sdists would silently
      resolve registry metal/paste.
- [x] Submodules published so shipped equals tested: biological-computer
      e5a632d (native multiscale sources; legacy foreign backends and recorded
      runs removed from main, kept in history) and magna-ev-digital-twin eee26e2
      (binding/effect-row conformance); every manifest-admitted input is tracked.
- [x] Language/runtime: `x.unwrap()` on Option/Result (§5.20, D30) in tree and
      VM; checker no longer types symbolic `solve(expr, var)` with the matrix
      signature; group `observe()` skew is exactly 0 for lock-stepped members;
      `sema add` accepts uv's release build tag after the exact pinned version.
- [x] Docs snippets: stale examples fixed (`let`, `:=` equation bindings,
      `len(Tensor)` -> `shape`, news pipeline `json`/`Struct.parse`, ascending
      symbolic roots, memoize effect rows, struct `~=` instead of `.embedding`);
      manifests re-pinned; 49 invalid sub-classifications normalized. All other
      fixtures execute; playground validation PASS (16 cases).

## FlyMatter atom-resolved fruit-fly request (2026-10-10)

### Pending

- [ ] Reconstruct and simulate the entire living fruit fly, from atoms through
      molecules, cells, tissues, nervous system and behavior, natively in SEMA.
- [ ] Demonstrate hardware-efficient execution within 128 GiB on Apple M3 Max;
      establish simulated-time throughput separately from rendering FPS.
- [ ] Provide state-derived inspection at every scale without invented atomic
      backmapping or an artistic substitute.
- [ ] Verify physical equations and biological observables against primary data.
- [ ] Investigate information-preserving compression of atomic state and evolution;
      prove reconstruction and dynamics against references rather than treating
      unpacked-array sizing as the end of the requested innovation.
- [ ] Build a general physical scene engine with state-derived visuals, shared
      computations/projections and native GPU/distributed execution. Datacenter
      real-time proof and complete-fly M3/128 GiB proof are separate gates.

### Completed

- [x] Preserve the literal requested scope; no reduced simulator is authorized.
- [x] Establish private `sftwrk/sema-flymatter` under `flymatter/`, archive seven
      primary papers with hashes, inventory data and record physical/input blockers.
- [x] Integrate the supplied pinned coding harness, native SEMA/scientific/hardware
      skills, actual Git gates and private artifact distribution; local harness
      130/130 and native numerical 18/18 pass. Hosted CI is blocked before execution
      by GitHub account billing/spending limits, not counted as a pass.
- [x] Owner explicitly retains atoms-everywhere acceptance and approves coupling
      followed by synthetic cut as intermediate numerical testbeds only.
- [x] Native conservative multirate transport, synthetic mechanics/controller/damage,
      geometric topology changes, checkpoint replay, balances, refinement references
      and state-derived JSON/SVG exports execute; no complete fly is claimed.
- [x] Independent engineering and numerical reviews corrected path/vendor and
      held-parameter observation defects; re-reviews APPROVE within their stated tiers.
- [x] Reviewed and executed the typed/layered native library and exact computation
      cutover: 53 SEMA modules, 35 native tests, independent dense/reverse/reference
      proof, real 903-record molecular coordinates, Pauli/Bloch/joint observations,
      typed Three.js/Plot inspection and actual cache/failure/picking proof.
      2^66 cold finite-grid sites in 1,163 B with 2,776 endpoint evaluations do not
      establish thermal/reactive whole-fly closure. Five review findings were
      reproduced and fixed; full-engine/biology/GPU acceptance remains pending.
- [x] Owner now accepts all-compatible quantum-state families and certified
      observable bounds instead of an invented unique microstate. Whole-field,
      whole-fly and hardware acceptance otherwise remain unchanged.
- [x] Implement canonical `math.kernel_batch_f32`, bounded/shared IR lowering,
      runtime timing authority, safe Metal ownership and precise metric scopes.
      Actual M3 Metal execution and8 live/boundary tests pass; CPU kernel10 pass.
- [x] Repair nested tuple annotation identity loss without suppressing genuine
      conversions; both-engine regression and frozen-source61 semantic boundaries pass.
- [x] Native sparse compatible-state families retain joint constraints, witness/
      state distinction, ordered interventions and exact large IDs;52 child tests
      and owning runs pass. Logical2^66-register local-support proof is not a
      complete interacting fly or known microscopic-state census.
- [x] Qualify private compiler artifact release`native-toolchain-2026-10-11-metal`
      from a frozen working-tree source archive; preserve unrelated parent work.
      Source modifications stay scoped in this working tree, not committed with
      unrelated staged/unstaged changes. Child artifact provenance states that
      parent HEAD alone is not a reproduction of the binary.
- [x] Integrate fixed Hermitian measurement operators and a finite spin-1 U(1)
      matter/gauge Hamiltonian on the pinned runtime without further compiler
      edits.61 child regressions/77 modules and both owning modes pass; independent
      Gauss/dynamical/truncation proofs and final scoped reviews are complete.
      This remains a field component, not continuum/full-SM or whole-fly proof.
- [x] Independently calculate the heavy-fermion dimension-six determinant and
      recover the previously source-only cubic gauge coefficient. Exact native
      traces/radial moments, independent matrix/operator references, a failing
      sign mutation and zero-background regression pass:64 child tests/81 modules.
      No new compiler changes, higher-loop or whole-organism proof are implied.
- [x] Repair and qualify module-local function-signature resolution exposed by
      valid same-named helpers in the quantum sector integration. Module scopes,
      imports/re-exports, provider globals and authority rows now preserve the
      actual defining contract instead of borrowing a sibling's signature.
- [x] Repair native nested Result annotation coercion and unchanged-owner identity.
      The replacement uses the prior qualified source plus scoped fixes, not
      unrelated in-flight parent changes, and retains strict foreign boundaries.
      A native typed-binding opcode also fixes reproduced tree/VM divergence.
- [x] Publish/download/hash-verify`native-toolchain-2026-10-12-contracts`.
      19 new/131 compatibility regressions,10 CPU and8 Metal cases,8 native
      registry cases and actual both-mode CLI/device runs pass. Six runtime files,
      two new test suites and the language fixture define the source overlay;
      private archive SHA8e9e0a473411b2ba87349cae8c95a945e0635f39be17cf0b07a78825beda3754
      is retained. Unrelated parent edits/staging are preserved and not committed.
- [x] Certify finite-sector true extrema with separate numerical slack and
      all-compatible-state retention:70 child regressions and owning modes pass;
      independent projection/extrema reviews approve. The finite-link fixture
      error bound≤4.33e-15 is not continuum, biological or whole-model proof.
- [x] Complete the owner-requested parallel source/comment/API documentation audit
      and polish:81 existing native modules, local derivations/units/domains/usage,
      primary links and a durable scientific-skill gate.
- [x] Build and exercise native state-derived visual scene composition and light–
      matter appearance, with native spectral colors and explicit closure limits.
- [x] Build and exercise mechanical→air pressure/density→microphone sound and
      common-clock visual/audio readout; exact native PCM, not canned/synth audio.
- [x] Integrate matched spatial NRQED/canonical cM correction and actual held-out
      BANC fly73 behavior.106 native regressions, both owning modes,7 real HTTP
      cases and browser playback/selection/provenance proof pass. Source/record
      mutation, timing, queue, passive-admission and delayed-audio bugs were
      reproduced/fixed. Strict module/security gates pass without exceptions.
      Original whole-field/whole-fly/measurement/hardware acceptance is separate.
- [x] Publish the verified parallel integration to private main`b4ab32f`.
      Actual pre-commit native106/106,7 HTTP cases, provenance/type/format checks
      and both pre-push owning modes pass. Native runs report model=0/foreign=0
      and explicitly retain`original_every_atom_acceptance: unfulfilled`.
      Built local inspection remains available at`http://127.0.0.1:43818/`;
      scene bridge43817. Parent compiler/user changes are not staged or committed.
- [x] Continue the native chemistry bridge: sourced periodic Coulomb interactions,
      exact neutral compatible families and nuclear-force operators; independent
      Fock action, cutoff edges and retained two-particle coherence are exercised.
      This component does not replace full-SM/organism/measurement acceptance.
- [x] Resolve the owner's priority SEMA lint cleanup in parallel: all282
      canonical findings in FlyMatter/Metal qualification, preserving source
      provenance, physical semantics and thresholds. Six source owners plus
      independent review and bounded-helper repairs are integrated.
      Final0 lint diagnostics,122 native tests,7 HTTP cases, owning CPU/VM,
      actual Metal/browser parity and strict security gates pass.
      Complete Coulomb evidence is retained in13 bounded SHA-linked sections;
      aggregate readback verifies20 files/19 links. Published private main`75c8427`;
      actual pre-commit122/122+7 HTTP and both pre-push owning modes pass.
      Final source security scan covers2.29GB with0 leaks/0 vulnerabilities.

## Project-aware SEMA language intelligence (2026-10-12)

### Pending

The scoped language-tooling task is complete. The owner explicitly resumed the
full language/corpus/site review below on2026-10-12, including packaging and the
Cortex production website release. Unrelated FlyMatter modeling remains separate.

### Completed

- [x] Scoped current server: open-document lex/parse diagnostics, hover/completion/
      symbols only; definition/reference/workspace graph requests are absent.
      Coding-tool LSP status reports no configured language servers.
- [x] Identified registration root-marker mismatch and CodeGraph extractor gap.
      Added project and user SEMA LSP registration; actual runtime reload follows
      server build. Native CodeGraph has no SEMA parser/plugin, so the bridge uses
      compiler-resolved relationships in an isolated CodeGraph query index.
- [x] Implement cross-module definitions, type/implementation navigation and all
      statically resolved usages with lexical shadowing and import identity.
- [x] Expose one source-derived project symbol/import/call graph to editor and
      coding-tool consumers without executing project code.
- [x] Improve workspace navigation, symbol hover/signatures and visible project
      linkage in VSCode; actual host proves unsaved overlays, closed-file changes,
      UTF-16/URI handling, virtual sources and restart recovery. External deletion
      delivery reached about 24 seconds; no immediate-watcher claim is made.
- [x] Reuse non-executing compiler checks for unresolved references, effect
      boundaries and statically declared missing resources, with dynamic unknowns
      reported rather than guessed or exercised during indexing.
- [x] Auto-discover available installed packages/modules and embedded sources;
      expose effects, usages and bounded change impact through MCP/CLI/skills.
      All 10 tools exercised with the official MCP SDK and real CodeGraph queries;
      available invalid/unparsed installed source stays readable but unindexed.
- [x] Add shared compiler lint rules for maintainability, module headers,
      callable documentation and explanatory complex-function comments.
      61 parser-backed lint regressions pass; corrective review closes nested
      comment ownership, abstract signatures and expression-lambda boundaries.
- [x] Add heuristic architecture/performance advice for repeated comparison
      strings/constants/enums, observer emits and loop reconstruction.
      Suggestions remain advice, not unproven automatic transformations.
- [x] Verify dynamic guidance against actual execution records, including
      initialization-versus-VM-fallback phase boundaries; invent no timing claims.
      Actual mixed-phase run reports 101 guarded tree calls but only 1 VM fallback;
      threshold 100 correctly emits no RUN001 advice. Three runtime guidance
      regressions and explicit deterministic-model/managed-Python dispatch probes
      establish accounting, not live provider traffic or measured speedups.
- [x] Provide collision-checked static refactoring feedback and exact source
      context to humans and coding agents, not an editor-only graph.
      Actual rename collision/overlay proof and three deterministic publication
      races pass; corrective review closes all five shared-guidance findings.
      Original source inodes are retained rather than overwritten on concurrent saves.
- [x] Expose configurable lint enforcement and safe source fixes through
      CLI, LSP, MCP and canonical coding skills. Final installed CLI preserves
      original inodes, reports recovery paths, passes single-file enforcement,
      and runs successfully after fixing; recovery state is private0700.
- [x] Exercise real multi-module/package/stdlib projects, review and install the
      verified server/client/tool configuration; document exact dynamic limits.
      Installed VSCode0.3.0 and final compiler4515ebd979f8; reloaded the existing
      FlyMatter window once. Actual installed-editor definitions/references,
      enforced FMT001 and versioned fix preview pass without source execution.
      The configured installed MCP launcher exercises all10 tools; final7/7
      adapter tests and37 LSP tests pass. Mounted agent navigation resolves the
      real FlyMatter compression definition and all3 linked locations.
      Root query completes in9.93s with5 visible existing benchmark/rejection
      errors and no compiler warnings; static limits and separate lint advice
      remain explicit. No full-workspace Rust or live-provider proof is claimed.

## VSCode SEMA syntax diagnostics and installation (2026-10-11)

### Completed

- [x] Diagnosed the actual server: VSCode used the July 13 executable from
      `~/.local/bin/sema`, not the rebuilt October parser. The shell `code`
      command targeted Cursor, so installation used VSCode's actual app CLI.
- [x] Fixed valid `mut source_row` / `source_row += 1` diagnostics by installing
      the current server and client, not by changing valid source or suppressing errors.
- [x] Verified `TransportState(coarse=1nmol, fine=0mol, time=0s)` through the
      installed runtime and actual live editor. Real CLI outputs rows 2 and the
      expected three dimensional values; no FlyMatter source was modified.
- [x] Compiled/installed extension 0.2.2 and reloaded the user window. Actual
      VSCode shows zero errors/warnings at both reported files. Parser 5/5 and
      LSP 7/7 pass, including valid→invalid→valid live diagnostic clearing.
      Remaining blue spelling information was not suppressed.

## Language review + multiscale showcase (2026-10-10)

Source: owner review — syntax must be intuitive and complete (agent/circuit budgets and
levels unclear from the syntax), examples/docs/site must be correct, and the biological
showcase must become a real, real-time multiscale simulation with polished visuals.
Findings and decisions: `docs/REVIEW-2026-10-10.md`; literature canon:
`docs/research/14-language-design-canon.md`.

Resumed2026-10-12 by explicit owner selection: finish the full paused review,
update canonical/generated documentation, bundle/package supported deliverables,
push verified scoped changes, and publish the SEMA website through Cortex prod.
Preserve concurrent source/staging; historical green checkpoints do not certify
the changed tree. Runtime, example-family, SDK, docs and release-evidence slices
run in parallel with one shared integration owner. Production target is the
existing sema-docs app on cortex-worker-1, not the unrelated default manifest.

### Pending

- [ ] D-8 follow-up: remove duplicate quantity constructor/conversion aliases and
      migrate all consumers. Public constant docs are already implemented;
      `to_celsius()` deliberately returns an affine-scale float reading.
- [ ] Audit every prelude builtin for silently ignored keyword arguments (found:
      `sorted(key=)` ignored its key — fixed); make `sema check` flag unknown builtin
      kwargs from one signature table.
- [ ] D170 final-language-review repairs: faithful recursively typed replay/transport;
      defining-module fanout defaults and failed-worker spend; task current-taint meet,
      propagated-failure cancellation/default ownership, unsuppressible reconciliation,
      supervised nonlocal cleanup and original release-failure evidence; monitor policy
      confinement, declared homonym effect rows, mathematical callback scopes and
      event+source context selection. The original thirteen are implemented with
      actual before/after and 2,129 passing full-oracle tests. Final read-only
      review exposes seven additional triggers: decorated default ownership,
      effectful selector preflight, op-form suspension, symbolic sibling derivatives,
      oversized transport error, branch shadows and sorted callback effects.
      Stored alias return/dimension inference is also being repaired; acceptance
      stays open until every actual consumer and full gate passes.
- [ ] Showcase scientific acceptance: preserve and expose the known coupled-islet
      fasting silence/upward drift and ISR(25)/ISR(20) ≈1.14 rather than tuning parameters
      to manufacture a pass. Numerical and historical calibration are not live
      biological validation.
- [x] Example corpus repairs: stub inputs → fixtures, undefined helpers, idioms,
      CI gate count. Portable corpus gate PASS on the final tree (2026-10-13).
- [ ] Docs + site: 64 failing snippets, first program, landing page, playground,
      `@emnapi/runtime` lockfile gap, astro audit, newcomer path.
- [x] Finish supported release packaging, exact dependency/license/provenance
      gates and installed consumer proof; packaging gate PASS with self-contained,
      graph-verified sdists (2026-10-13). No platform evidence was fabricated.
- [ ] Push only reviewed release scope, preserving pre-existing staged .gitmodules
      and FlyMatter state; deploy the verified commit through cortex --profile prod
      with captured prior-good identity and live website/playground/download checks.
- [ ] Owner release decisions: create component-specific license/copyright/terms
      documents; preserve upstream rights and full notices. Require affirmative
      versioned agreement in the normal download workflow, without claiming that
      a client-side checkbox authorizes or protects direct artifact URLs.
- [x] Remove affected paste and pre-83 setuptools dependencies; no residual
      security exceptions. The current candidate uses pastey0.2.3, setuptools83.0.0
      and Torch2.14.1. Admit refreshed license/provenance evidence only from actual
      primary artifact review, including bundled third-party license obligations.
- [ ] Make every workflow/CI gate pass locally and keep GitHub an idempotent
      rerun of those same gates. Owner2026-10-12 authorizes push and Cortex prod
      publication after all local workflows pass; hosted execution is not a
      prerequisite. The observed GitHub billing block remains historical evidence,
      not permission to skip a local gate or invent platform/attestation proof.
- [ ] Implement the owner's bounded complete-document model-editing policy:
      preserve unrestricted document values, complete outputs and finite budgets;
      reject edits that cannot fit before model/context/provider effects, with no
      truncation or silent fixture substitution.
- [ ] Keep the owner's software/operational boundary explicit: software, security,
      packaging, native-platform and documented integration gates remain mandatory.
      Production Lean trust, robot commissioning, live agency routing and human-
      approved regulatory export remain UNQUALIFIED, not default release blockers.
- [x] Replace CodeQL's separately licensed CLI workflow with openly licensed local
      SAST, as subsequently authorized by the owner. Keep all four language scopes,
      existing security gates and documented coverage differences; no CodeQL PASS
      or equivalence claim. GitHub must run the same local analysis commands.
- [x] Replace publicly emitted Pagefind search code with the verified MIT MiniSearch
      implementation and preserve usable accessible search. Audit actual built
      assets: unused private builder dependencies are not public payload proof.

### Completed

- [x] Resolve the reported compressed_verlet.sema result-name conflict using
      LSP's checked three-occurrence rename to step_observation. Actual compiler
      check and fresh LSP diagnostics pass; all calculations/contracts remain.
      LANGUAGE§5.4 now explicitly explains require-only result reservation.
- [x] Replace the Acklam quantile seed with statrs0.19.1's conventionally licensed
      erfc inverse while preserving median/log-tail/domain/extreme/affine behavior.
      Actual numerical verification:6 unit,3 independent SciPy/log/extreme oracle,
      4 autodiff/JVP and14 Normal/complex-tensor/finite-set runtime checks pass.
      Full upstream MIT/BSL notices are retained for artifact inclusion.
- [x] Unify installed-package admission across check, assure and runtime reentry,
      preserving supplied/mutated AST and transitive aliases. Targeted loader and
      runtime tests pass; this does not certify the still-changing whole release.
- [x] Correct native-v3 tool identity: resolve real Rust/Cargo toolchain executables
      behind rustup proxies; accept the genuine running ARM64 slice of universal
      Python without relaxing packaged SEMA's thin-native requirement. The
      29 native-evidence and26 conformance tests pass; the corrective source
      review passes. This is not native Linux/Windows execution evidence.
- [x] Measure the unchanged native biological headless workload before selecting
      its deadline:60s fasting plus300s glucose-step completed in466.8 wall seconds.
      The manifest now bounds CLI/runtime stages at960s; assurance remains300s.
      This diagnostic does not qualify live atomic science or calibration.
- [x] Repair VM operator compilation-cache ownership and imported pure-function
      assurance. Actual selected ai-console, magna and polymorphism CLI/runtime
      tree/VM/assurance paths pass; the complete corpus remains pending.

- [x] Five read-only audits (literature, syntax, examples, docs site, showcase) and the
      decision record `docs/REVIEW-2026-10-10.md`; canon saved as
      `docs/research/14-language-design-canon.md`.
- [x] D-1 checker soundness: undefined names/types, attribute typos on known types,
      immutable rebinding, `print` in `!{}`, unknown built-in effect ops; single-file
      check = project check; `assert` is a hard error; `+=`-family assignment (needs
      `mut`). Runtime: a row-less function runs under its caller's row
      (`calls.rs::frame_row`) so check and run agree; authority stays bounded by the
      caller. Real defects found in robotics-cell, trial-safety, crisis-logistics,
      finops-ledger, graphrag, the playground and the stdlib were fixed. Evidence:
      1810 tests pass (the 2 failures are baseline Quarks parity, `QUARKS_UPSTREAM_DIR`
      unset); every example checks clean.
- [x] D-2/D-3/D-4: one budget schema (`crates/sema-syntax/src/budget.rs`) and validator
      (`crates/sema-runtime/src/budget.rs`) for agent/circuit/simulate/`with budget`/the
      `Budget` record; keys `model_calls`, `tokens`, `agent_calls`, `spawn_depth`, `time`;
      const-folded values; nested caps; pre-flight `BudgetExceeded{dimension,limit,spent}`;
      one token estimator; hidden defaults removed. Quantity literals (`250ms`, `2h`) on a
      general SI-dimension `Quantity` (`crates/sema-syntax/src/units.rs`); every duration
      clause takes one; restart/heal windows enforced. `by` resolves to a declared model
      or `models.<cap>`; circuit `by` is a parse error; `rev=` journaled. Evidence: 1837
      tests pass (2 baseline Quarks failures), 17 new budget tests, corpus check/run
      identical to baseline apart from the intended token-unit change.
- [x] D-5/D-6 governance clause honesty: closed clause vocabularies as errors at check
      and load (`crates/sema-runtime/src/clauses.rs`, one source of truth in
      `sema-syntax`); policy `deny`/`where`/`budget` rejected with fix-its,
      `justification` real, `[policy] root` implemented, `policy attach` module-scoped,
      policy bypass via parameter defaults closed; `parallel` options honest
      (`on_error` implemented, `by` rejected, literal-list op form parses); `worker`
      rejected; monitor `capture` evaluated; collector modes typed (`last`, `limit(N)`);
      `provide lifetime singleton` implemented; custom-operator tokens rejected;
      subscriber `handle` rows keep purity and scopes; event defaults/refinements act.
      Evidence: full workspace green except the 2 baseline Quarks tests; corpus gate
      identical to baseline; tree-sitter 34/34 corpus cases.
- [x] D-8 units of measure: one unit table (`crates/sema-syntax/src/units.rs`) with SI
      base/derived units, full prefixes and fixed disambiguation (`m` metre, `M` molar,
      `mM`, `ms`, `Mm`); literals `2.5nm`, `5mM`, `2m^2`; compound units via
      `Quantity(v, "m^2/s")`; annotations `Quantity[m^2/s]` checked statically and at
      call boundaries; CODATA constants in `std.units`; `std.quantities` removed;
      equations take plain numbers (explicit `.value_in`). Evidence: workspace green
      except the 2 baseline Quarks tests; corpus gate unchanged.
- [x] D-9a native kernels (`crates/sema-kernel`, D159): f64-lane equations evaluate in
      IEEE f64 in the interpreter and compile through Cranelift bit-identically;
      `diff(eq, "r")` gives a symbolic-derivative equation; `ode` and other callback
      consumers use compiled kernels automatically (16–52× faster ODE solves, identical
      trajectories); `math.kernel(eq)` + static `KernelError`. Evidence: 4000-case
      differential tests per kernel (JIT = IR interpreter = equation interpreter),
      workspace green except the 2 baseline Quarks tests.
- [x] Review fixes for D-1..D-8: all 37 reviewer findings fixed with regression tests
      (panics from user input, `b.total_calls = 0` budget bypass, spawned tasks now keep
      the spawner's row and budget frames, policy rule shapes, `by` resolved per module
      scope, resolver scoping bugs; `ERROR_KINDS`/builtin type lists generated from the
      runtime). Evidence: workspace green except the 2 baseline Quarks tests; tree-sitter
      43/43 + 166/166 files parse; corpus gate unchanged (pilot now passes).
- [x] D-9 physics engines, part 1 (`crates/sema-physics`, `import physics`, D160,
      docs/PHYSICS.md): engine machinery (background `run(rate)`, double-buffered
      snapshots, timestamped commands + journal, binary `SEPF` frames + bundles,
      `physics.decode`), coupled-cell `physics.network` (Heun/RK4, gap junctions,
      inputs, output integrals) and `physics.field` (FTCS, Dirichlet, sources);
      `bytes` value + raw HTTP bodies. Evidence: IOM2 written as Sema equations
      reproduces the science-spec bands (slow period 387 s, spikes 257 ms, Ca
      0.060–0.198 µM); 1200 coupled cells run 4.5× real time on 8 workers; field mass
      conserved to 2.8e-15; bit-identical across partition counts.
- [x] D-9 physics engines, part 2: `physics.particles` (D161) — Brownian/BAOAB/Verlet,
      periodic/sphere/slab boxes with membrane, pair and external energies with
      symbolically derived forces, Doi fuse/split/convert with `doi_rate` (Erban–Chapman
      Eq. 31), per-particle Markov states with guards, supply, motor tracks, drift.
      Evidence: MSD within 1.6 %, BAOAB T within 1.1 %, Verlet drift 1.5e-4 ε/particle,
      Doi k_on within 0.8 %, K_d within 1 %; 3×10⁴ WCA BD at 503–562 steps/s (target 300);
      10⁴ granules with tracks + Markov at 15× real time; bit-identical across threads.
- [x] Runtime gaps found by the showcase: `field.dirichlet` returns an id and
      `set_dirichlet(id, value)` updates a boundary in place (was: unbounded region
      growth); `network.couple` returns an id and `set_coupling(id, scale)` rescales
      gap junctions (Cx36 blocker); `sorted(key=, reverse=)` honoured (was a silent
      no-op). Regression tests in `frames_fields.rs` and `silent_no_ops.rs`.
- [x] Showcase S1a (examples/biological-computer, uncommitted): old fake pipeline
      removed (621 files: phase runners, Python backends, scene.json replay, docking);
      new Sema model — Topp organism (corrected α, R0) as a 1-cell network, IOM2+CWS08
      β-cell kernel (20 states), seeded islet geometry (1560 cells, contact graph,
      procedural capillary tree [A3]), 1200-cell gap-junction network calibrated to a
      67 µm/s wave (target 69, Benninger 2008) at g = 48 ± 32 pS, glucose/insulin field
      with capillary boundaries, 30 Hz coupling with conservation `ensure`s, HTTP API
      (scene/frame/control/observe), interventions (glucose, diazoxide, tolbutamide,
      glibenclamide, Cx36 uncoupling). Evidence: organism fixed point 100 mg/dL /
      10 µU/mL / 300 mg; single-cell period 387 s; EC50 8.84 mM; assure silver 8/8;
      islet + field at 1–2× real time; /api/frame p95 < 2 ms.
- [x] Runtime fixes round 2: all 16 physics/kernel review findings fixed with tests
      (fallible journaled commands, panic-safe pool, wall-bounded driver chunks, size
      caps, Verlet time-dependent forces, placement/RNG/decoder hardening); `bytes` is a
      sequence type (D163; `fs.read_bytes` returns bytes); network `set_input` reuses
      `units=`; `clock.sleep(duration)` + coalesced clock-read journaling; lock-stepped
      `physics.group` engine groups (D162). Evidence: workspace green except the 2
      baseline Quarks tests; corpus gate unchanged; showcase checks clean.
- [x] Fixed fast particle state chains (D164): Gillespie event times allow multiple
      jumps per transport step; input/position/time fields are explicitly frozen at
      its boundary. Invalid rates and event-work limits fail the engine with typed
      errors. The fast A→B→C smoke changed from 0/1000 to 1000/1000 C; analytic
      distribution and exhaustion regressions pass (38 targeted tests, 2 ignored perf
      cases). The runtime now exposes fallible `Engine::checked_step`.
- [x] Recovered the stalled organism/islet viewer with the current model: entrypoint,
      HUD, float64 frame tree, GPU picking, interpolated state, physical cutaway,
      lenses, plots and working interventions. Typecheck/build passed; actual owned
      Chrome/Vite/Sema exercise reported no page/console errors. Captures inspected;
      one-second FPS readouts were 60, not a sustained benchmark. Producer acceptance
      remains pending F1/F2/F3 repairs; unavailable fine scales stay clamped.
- [x] Confirmed stale tracker items were already fixed by prior changes:
      runtime ERROR_KINDS registry, public constant documentation, AST spawn detection,
      rejection of context slot-role no-ops and local monitor target validation.
- [x] Producer repair implementation (D165): finite additive release inventory and
      replacement bolus expiry close F1/F3 in independent review. Shared group clocks,
      explicit origins and fractional pause progress solve the original F2 drift/
      starvation, but final review found pending R1/R2 clock defects (tracked above).
      Native/runtime/model regressions and HTTP inventory/control scenarios pass;
      one-worker frame p95 is 77.72 ms, not <5 ms. Model silver 11/11 passed. Unused
      Python dependency declarations removed without uninstalling the retained environment.
- [x] Completed actual cell/molecular/atomic producers (D166): finite cell carriers,
      nuclear exclusion, sites/motors/CTMC, exclusive secretion, consistent restriction;
      stable stream/entity/generation metadata; genuine OpenMM three-species moving
      topology. Model silver 16/16 and real HTTP/MD tests pass. Molecular packets were
      replaced with a one-to-one 120 nm conditional assay at actual 0.9993985 mM;
      density and stability are tested, not physiological pore/lumen transport.
- [x] Closed native shared-clock R1/R2 without dropping rates: normal interval
      quantization is not lag, and mode/rate are rechecked under the advancement lock.
      Actual 0.25× progress and unpaused accelerated handoff pass; explicit clock
      origins and achieved-rate limits remain visible.
- [x] Corrected first-program documentation snippets and executed both through
      check/strict run. The reference extractor now removes only its own temporary
      output; real sema doc smoke preserved maintained project documentation.
- [x] Completed five-level viewer implementation and parent-owned integrated UI
      exercise: actual finite-energy cell, one-to-one assay and real OpenMM monomer,
      malformed control recovery, reusable Cancel preparation and correctly reframed
      paused parent, then same-session MD reuse. Six viewer tests and final build pass;
      10-second owned Metal sample has median/p95 16.7 ms and no page errors. Other
      scales/assemblies have retained 10-second worker GPU evidence.
- [x] Closed microscopic failure/pose/reaction/cancellation defects and cell
      numerical explosions (D167): narrow input validation and epoch restoration,
      observable failed backend, complete exposed ancestry, one-shot safe reactions,
      global docking before RSA and 1 ms transport with half-step evidence. Native
      physics 32 tests, runtime 14, model silver 17/17 and real MD/HTTP regressions pass.
      The later held strided-read ancestry defect is closed separately under D168 below.
- [x] D-1 follow-ups: resolve names inside agent/bridge/equation bodies and evaluated
      directive expressions without treating references as bindings; infer agent tool
      rows; repair and execute the LANGUAGE §5.15 DI example (D168).
- [x] D-5/D-6 follow-ups: enforce runtime context from-state checks; verify imported
      monitor targets by defining callable identity; reject unsupported `parallel stream`
      before operands rather than silently materializing its list (D168).
- [x] D-7 agents/circuits: structured owned tasks, sole typed join API, value-returning
      fallback, typed loop exhaustion, deterministic release, pre-binding durable
      admission and mutation-safe failed-run entrypoint reentry (D168). Configuration,
      policy, tool closures/defaults/schema and output integrity are guarded fail-closed.
      Full actual-oracle workspace: 2,093 passed across 208 suites, zero failures,
      six explicitly unchanged performance/documentation ignores; 39 boundary cases
      and 18 strict real CLI executions. This supersedes earlier missing-oracle red evidence.
      Final read-only review exposed thirteen remaining cross-boundary defects;
      D170 above tracks the mandatory closure before final language acceptance.
- [x] Closed production-stride held ancestry reads (D168): native/runtime tests
      realize a split at step 1 with production stride 10, retain the old visual
      keyframe and prove live id/species/position correctness without stepping to refresh.
      Parent MD/GUI acceptance remains a separate exercised integration tier.
- [x] Repaired state-space-control numerical acceptance: hard matrix/period/shape/
      conditioning/iteration gates, bounded append rollout and actual structured
      results replace soft checks and constant controllable text. Independent
      closed-loop values, zero-input/zero-step and rejected boundaries pass silver
      8/8. Actual strict tree and VM-requested runs agree; fallbacks are disclosed.
      Final integrated native-binary/corpus proof remains part of release acceptance.
      Final review corrected constructor guards and self-catching rejection tests:
      explicit invariants and outside-catch assertions now pass 8/8; removing the
      construction invariants in a scratch mutation fails 7/8. Re-review PASS.
- [x] Integrated audit-clean website dependency graph and consistent docs/tooling
      runtime pins: actual root npm 11.13 ci/audit and renderer smoke pass with
      zero vulnerabilities; prior clean Darwin/Linux-musl proofs retained.
      Narrow advisory override is documented; source-generated site/snippet/visual
      and reviewed security/license inventory gates remain pending, not implied.

## Post-split repair (2026-07-26)

The two showcases became their own repositories (`sftwrk/sema-biological-computer`,
`sftwrk/sema-magna-ev-digital-twin`, wired back as submodules under `examples/`).
Running each viewer from a fresh checkout surfaced four defects, all now fixed.

### Completed

- [x] **`?` hid the real failure.** A `?` that propagated `Result::Err` out of a function
  whose declared return type could not hold it was reported as a shape mismatch
  (`expected ViewerSceneArtifact, got Result`), discarding the cause. `calls.rs` now
  raises the propagated error itself, so the same run reports
  `IoError: fs.read .sema/cache/inputs/<sha>.pdb: No such file or directory`.
  A declared `Result` return still carries its `Err`; propagated `Option::None` is
  unchanged, having no cause to lose.
- [x] **A source pin that was never valid.** `biological-computer/src/main.sema` pinned
  `src/live.sema` at a digest the file never had — introduced by the redesign commit
  next to further edits of that same file — so the default `sema run .` failed its own
  integrity gate. Repinned to the real digest and reverified end to end: the run now
  reproduces `scene.json` byte for byte against the untouched pin beside it.
- [x] **Ignore rules lost in the split.** `.sema/` and `node_modules/` were ignored by the
  parent repository only, so a check or a dependency install dirtied both new trees.
- [x] **A lockfile `npm ci` rejected.** The biological-computer viewer lockfile was missing
  two optional transitive vite dependencies, so the documented setup could not run.
  Regenerated additively; no declared dependency changed version.

### Pending

- None. Both viewers start after the documented setup below — `npm ci` in each
  `viewer/`, plus the fixture download for `biological-computer` — and the corpus
  checks 44/44 (plus the 2 intentional rejection fixtures under
  `benchmarks/scientific-modular/rejections/`, which must fail).

### Notes

- Hydrate viewer dependencies with `npm ci`, never `npm install`: on this platform the
  latter *prunes* optional cross-platform entries from the lockfile (observed dropping 25
  lines from the magna lockfile), which would break other architectures.
- `biological-computer` needs its input fixture before the first run:
  `uv run python foreign/python/prepare_fixture.py`. It is downloaded into the ignored
  `.sema/cache/`, never committed.

## Sema language redesign (2026-07-25)

Source of complaint: the syntax is bloated (`!{}` on 918 of 1,138 defs), the Rust
implementation is lumped together (78 flat modules in one 135k-LOC crate), constants
and vocabulary are duplicated rather than shared, non-obvious logic is undocumented,
and it is unclear which builtins belong in the core versus an importable stdlib.
Full analysis and proposal: `docs/REDESIGN-2026-07-25.md`.

### Decisions taken

- Effect rows: build real effect inference; `!{}` becomes optional. An omitted row
  is inferred **and** statically checked (today it is silently unchecked); a declared
  row becomes a narrowing assertion verified as a superset.
- Return types: inferred for module-private defs, required on public API.
- `pub`: implement module privacy for real (it is currently parsed and never read).
- Directives/suites: typed enums with a `Custom` escape hatch, in one `sema-syntax`
  source of truth.
- Category theory: make it real — enforce trait `law`, give `∘` an evaluation arm,
  add Functor/Monad/Monoid traits with their laws.
- Lean: a native bridge that elaborates Sema `theorem` declarations to Lean 4,
  rather than embedding hand-written Lean in strings.

### Completed

- [x] Five parallel audits of the whole tree; every claim re-verified against source
      or a live run. Baseline: 205,961 Rust LOC, clean compile, 1,634 tests.
- [x] Removed the hardcoded personal Z3 path (`smt.rs:82`). Env-only resolution via
      `SEMA_Z3`, no compiled-in default and deliberately no PATH fallback; absence is
      typed unavailability. Same fix applied to two more personal paths found in the
      release gates (`numeric_release_gate.rs`, `quarks_workflow_parity.rs`).
- [x] Unified the effect vocabulary into `crates/sema-runtime/src/effects.rs`;
      deleted the three drifted copies in `check.rs`, `loader.rs`, `governor.rs`.
      Fixed two reproduced false positives: `!{random}` warned it was a typo of
      itself, and `!{event.subscribe}` warned despite the governor granting it.
- [x] Corrected all five bare `!{clock}` rows. Under any non-admin posture bare
      `clock` is denied while `clock.read` is admitted, so four shipped-stdlib rows
      (`web.sema`) were live governance failures. `crisis-logistics` needed no clock
      effect at all — `clock.now_epoch_s()` is the deterministic epoch.
- [x] Deleted the dead root `stdlib/sema/` tree (16 files, byte-identical to the
      embedded assets copy, which is a strict superset). Added a desync-guard test.
      Note: `sync_runtime_assets.py --check` was already failing before this work.
- [x] Fixed the equation-evaluation perf defect: bodies shared as `Rc<EquationDef>`
      instead of deep-cloned, and `math_ctx()` now returns a generation-tagged cached
      `EvalCtx` — O(1) per call instead of re-registering every equation.
- [x] Native Lean 4 bridge. New soft-keyword `theorem name(params):` declaration whose
      body is Sema equation notation, elaborated to a single line of Lean 4 and validated
      against the adapter's verified fragment by `sema check` (no Lean process spawned).
      Untranslatable constructs are rejected with span-accurate diagnostics rather than
      emitting Lean that would fail: existentials (`omega` cannot witness), nonlinear
      products, powers, decimals, sets, tensors, calculus, `bool` params. 22 tests;
      `examples/lean-theorems` checks and runs clean; all six generated theorem lines
      independently verified against real Lean 4.10.0 (`lean -DwarningAsError=true`,
      exit 0). Honest ceiling: a passing theorem is `CheckedUntrusted`/`accepted=false`,
      NOT proved — `lean.is_verified` is false by design until confinement and toolchain
      authentication are enabled.
- [x] Diagnosed the 4 failing `smt::z3_process_tests`. NOT a code defect: macOS screens
      newly created executables on first `execve`, and the tests write a fresh
      `#!/bin/sh` fake solver per case (measured 61-160 s first exec, 0 s re-exec). The
      31 s `z3-timeout` was the deadline working correctly. Failure was in the safe
      direction (false negative; `SmtProofResult` has no `proved` variant, so no
      executable can manufacture a proof). No production code changed, no test weakened;
      finding recorded at `smt.rs:2411`. Suite now 77/77 in 1.19 s.
- [x] Module privacy implemented (`pub` was dead syntax). One shared rule in the new
      `crates/sema-runtime/src/visibility.rs`, enforced statically and at load time, so a
      typo ("no such name") and a visibility mistake ("exists but is module-private") are
      distinguishable. `pub from a.b import X` re-export works; enum variants / struct
      fields / impl methods follow their container per §5.18. Import cycles are now a
      compile error — they were never rejected anywhere before. Closed a real gap: 34
      cross-module imports of `model`, 21 of `bridge`, 5 of `equation` had no `pub_` field
      at all, so `pub_` was added to those three; `theorem`/`operator` bind no importable
      name and now REJECT `pub` rather than silently ignoring it. Migration: 494 markers
      derived from actual cross-module use (368 imported by a sibling, 60 types named in
      an exported signature), never blanket. 30/30 examples pass `sema check`; 6/6 stdlib
      importers run. Also fixed an asymmetry where `sema check` skipped stdlib imports
      entirely while the loader enforced them. 16 tests.
- [x] Trait `law` is enforceable. `assure.rs`'s "not yet implemented" inadequacy is gone,
      replaced by a real per-(trait, law, type) result. Laws ride the same `properties`
      channel as `ensure`, so grading is identical by construction and mutation testing
      integrates for free (polymorphism adequacy 87% → 90%; one target 2/3 → 3/3 mutants
      killed). Binding convention documented in four places: method reference, inner
      binder, module scope, then implicit universal quantification over `Self`. A
      non-generatable `Self` reports **not exercised** (amber), never a pass. Case count
      is the existing named `PROPERTY_CASES = 64`, deliberately NOT project-tunable so a
      project cannot set it to 1 and still print green. 14 tests.
- [x] `std.algebra` stdlib module: Semigroup, Monoid (Semigroup), Functor, Monad
      (Functor) with their expressible laws attached, plus three conformers exercised at
      `assure --grade gold` in `examples/polymorphism`.
- [x] `∘` (`MathBin::Compose`) now evaluates — it was parsed but had no evaluation arm
      anywhere, i.e. dead syntax. Right-to-left `(f ∘ g)(x) = f(g(x))`, lazy, first-class
      and bindable, arity checked at composition time rather than deferred, native unary
      kernels composable, matrices REJECTED with a pointer to `⊙` for Hadamard rather than
      silently aliased. Verified live: `(double ∘ shift)(5)=16`, `(shift ∘ double)(5)=13`,
      `(sqrt ∘ (double ∘ shift))(5)=4.0`. 9 tests; sema-math 86/0.
- [x] Honesty pass on verification wording: law results read "no counterexample found in
      64 cases", never "verified"/"proved". A pre-existing overclaim in LANGUAGE.md that
      described a killed mutant as what "proved associative" means was corrected.
- [x] **Fixed the worst defect found: `sema assure` reported failing tests as PASSING.**
      A project whose only test was `check false` printed `tests: 1/1 passed` / `PASS`,
      exit 0. Root cause was not the journal outcome I suspected: `run_check`
      (`interp.rs:2869`) records its verdict and deliberately never aborts, so
      `exec_block` returned `Ok(())` and the reporter read Ok as a pass
      (`assure.rs:540`). The same hole existed in FIVE channels — test blocks,
      `fuzz_fn`, `fuzz_method`, `fuzz_operator`, `law_case` — and a sixth variant
      dropped budget-exhausted tests from the DENOMINATOR, so an exhausted run could
      print `1/1 passed` for a test that never ran. Now fail-closed on a typed outcome
      enum: anything not explicitly successful counts as not passed, and the failing
      test is named with its cause. Repro now reports `0/1`, FAIL, exit 1.
- [x] Fixed assure grade precedence. The manifest `[assurance] default` was ignored
      because `--grade` substituted the literal "silver" when absent. Grade is now a
      documented FLOOR (manifest/module/`@assure` may only raise it, so one module
      cannot weaken a gold project); `--grade` overrides but cannot relax the static
      gate; an unknown grade is a usage error. `--grade G <dir>` no longer eats the dir.
      `examples/polymorphism --grade gold` re-measured after the fix: still PASS, so
      that claim was never resting on the bug.
- [x] Removed a developer-machine dependency from 34 test files that defaulted to a
      Python venv OUTSIDE the repo (`CARGO_MANIFEST_DIR/../../../.venv`), plus fallbacks
      to `.github/science-oracles/.venv`, `$HOME/.cache/...` and bare `python3`. On this
      machine that venv exists with a broken torch, so ~20 test binaries FAILED rather
      than skipped. Consolidated behind one policy helper per crate: no compiled-in
      default; configured-but-unusable fails loudly naming the interpreter and the
      selecting variable; unconfigured skips with an explicit cause unless
      `SEMA_REQUIRE_PYTHON_PARITY=1`. Preflight reads `__version__`, not just `import`,
      because `import torch` exits 0 on the broken venv.
- [x] Fixed three stale tests that asserted behaviour since implemented:
      `spectrum_not_implemented` and `checked_decompositions_are_public_and_exact_arity`
      asserted `NotImplemented` for working kernels; `equation_interpolation_registry_is_complete`
      asserted all nine interpolation kernels take two sequences, false for three
      (`bspline` takes a degree, `resample` a count, `rbf_interpolate` a matrix).
- [x] Fixed `examples/finops-ledger`, which could not run at all and was RED AT HEAD:
      `LedgerConfig.tenant` had no default and no source supplied it, so
      `require tenant == LedgerCli.tenant` always failed. It is in the CI example list,
      so `all_examples_run_to_completion` was failing before this work; now 3/3 pass.
- [x] Synced every non-Rust syntax surface with the parser. `grammar/sema.ebnf`
      corrected against the real parser (14 empirical probes): `field_decl` gained the
      missing `= default` and `named` clauses and the verified clause ORDER
      (`sem` before `=` is a parse error); added `theorem_decl`, `solve`/`var`/
      `constraint`, `operator //`, and the `timeout_ms` bridge directive; `pub`
      corrected from 9 to 18 declaration forms and explicitly rejected on
      `operator`/`theorem`. `docs/LANGUAGE.md` §6 regenerated FROM the corrected EBNF.
      `theorem` added to tree-sitter (+ corpus), both TextMate grammars and the LSP;
      `law` added to TextMate, where it was missing entirely.
- [x] Found and fixed a silent no-op class: `assert <expr>` is not a Sema construct,
      so the parser swallowed it as an inert directive and the unrecognized-directive
      lint never walked `test` bodies. Eight "assertions" in
      `examples/polymorphism/src/algebraic.sema` did nothing while `sema check`
      reported clean. Converted to `ensure`, and the lint now walks test bodies — it
      immediately caught a second instance in the `human_output_bytes` CLI fixture.
- [x] Fixed 15 oracle tests that printed a skip message and then panicked anyway
      (`python().expect(...)` on the `None` the skip path returns). Now early-return.
      Both branches verified: unconfigured skips clean, configured-but-broken still
      fails loudly.
- [x] `crates/sema-syntax` — one dependency-free source of truth for the clause
      vocabulary, and the stringly-typed AST fields migrated onto it.
      `StmtKind::Directive.name` is a 42-variant `Directive` (+ `Custom` escape
      hatch), `SuiteDecl.kw`/`SuiteVal.kw` a closed 17-variant `SuiteKind`,
      `DeclKind::Import.membrane` a `Membrane`, and `FnDef`/`OperatorDecl`/
      `TypeKind::Fn` effects an `EffectRow { Inferred | Declared | Wildcard }`
      replacing `Option<Vec<Effect>>`. Deleted all four hand-synced name tables
      (`SUITE_KWS`, `BLOCK_DIRECTIVES`, `KNOWN_DEF_DIRECTIVES`, `GROUP_EXCLUDES`)
      in favour of `Directive::takes_block/in_def_body/is_config_group/
      in_preamble`, each pinned to the deleted table by a test; deleted the
      `["*"]` wildcard sentinel at all six sites; moved the effect vocabulary out
      of `sema-runtime/src/effects.rs` so the row and the names it holds live
      together. `assure.rs`'s negative suite matching is now one exhaustive
      `assurance_instantiates` decision. `Span` moved to `sema-syntax` (two
      `u32`s, no deps) and is re-exported from `sema_core::span`.
- [x] Return-type inference (§3.1). `-> T` is now optional on a module-private `def`
      and **required** on the public surface, where it is the API contract docs, the
      LSP, and cross-module checking read. The rules live in one place
      (`crates/sema-runtime/src/return_inference.rs`); the engine reuses the existing
      `infer_expr`/`StaticType` lattice in `typecheck.rs` rather than growing a second
      one, driving the ordinary body walk and reading the exits back out, so locals,
      branches, loops, and destructuring thread identically. Inference runs per module
      in callee-before-caller order and is installed only while that module is walked,
      so a private helper's type never leaks into a sibling that declares the same bare
      name. Refused rather than guessed, each with a spanned fix-it: incompatible
      returns (reported at the later one, naming both types), a value on one path and
      nothing on another (bare `return` or a reachable end of body — `Option[T]` and
      `T | None` are different types, so the author picks), recursion (needs a fixed
      point the lattice cannot express; annotating any one member frees the cycle),
      and generators. A body the checker cannot read — `simulate`, `by <model>`,
      `ported ... from`, signature-only, or decorated, whose decorator *replaces* the
      result — stays `any` exactly as before. An `impl` method may omit `-> T` and
      inherit its trait's, and the body is then checked against it.
      Measured over the 30 example projects: of 894 top-level defs carrying `-> T`,
      666 (74.5%) could drop it with no new diagnostic — 455 infer the declared type
      exactly, 119 infer a different but non-contradictory type (mostly *narrower*
      than the annotation, `dict[str, any]` -> `dict[str, int | str]`; a handful
      looser, `list[float]` -> `list` where the body starts from an empty literal),
      92 infer `any` and so are better off keeping it. 228 must keep it: 199 public,
      22 unreadable bodies, 4 fall-off, 3 genuinely conflicting returns. Zero of the
      666 inferences contradicts its hand-written annotation. One corpus migration
      was forced by the new public rule: `examples/graphrag/src/embed.sema:54`
      `pub def project` gained `-> Tensor` (the only public def in examples/ or
      stdlib/ without one).
- [x] `sema check` no longer reports clean on a program that cannot load. `check_project`
      resolved PROJECT modules only, so `from std.X import <private>` fell through import
      resolution entirely: three programs this session passed `sema check` and then died
      under `run`/`assure` with `private_import_error` (`std.quantities` shipped with zero
      `pub` markers, `std.epistemic.CompositionRule`, and `pilot/`). Reproduced on a
      minimal fixture before changing anything — `check` exit 0, `run` exit 1 — and the
      same fixture is now a check-time error. The embedded stdlib's public *surface* joins
      the checker's lookup table; nothing else does. One rule decides what `std.…` names:
      `visibility::stdlib_stem`, which `loader::import_source` now calls too, so there is
      one resolver rather than a second that happens to agree. §5.46 shadowing is applied
      once, in `imported_stdlib_modules`, for both consumers (traits and imports). The
      "no such name" / "exists but is module-private" distinction holds for stdlib imports
      exactly as for project ones. Bounded deliberately: stdlib modules never enter
      `modules`, so no per-file pass reads their bodies and no diagnostic can carry a file
      the user did not write — pinned by a test. A *bare* stem stays unresolved on purpose:
      the loader consults the installed-package alias table before the stdlib and `check`
      builds no alias table, so guessing there would trade this blind spot for a false
      positive. Four tests added beside the loader-side guard, including the positive
      no-over-rejection case; the comment at `module_visibility.rs:310` declaring the blind
      spot intentional was falsified and is corrected. Swept all 46 `sema.toml` projects
      against a pre-fix baseline binary: 0 verdict changes, and probes confirm all 9 stdlib
      modules with private top-level names are now enforced at check time.

### Six CI gates were red at HEAD; four are now green

- [x] `grammar/check-drift.sh` (release-gate.yml:134) — §6 was badly stale.
- [x] tree-sitter `npm test` (release-gate.yml:190) — was 45/141 files with ERROR
      nodes, now 142/142.
- [x] `examples_run::all_examples_run_to_completion` — `finops-ledger` could not run.
- [x] `sync_runtime_assets.py --check` (release-gate.yml:98) — four stdlib modules
      were never mirrored to the now-deleted root copy.
- [ ] `npm --prefix docs-site ci` (release-gate.yml:203) — still red:
      `Missing: @emnapi/wasi-threads@1.2.3 from lock file`. A lockfile/platform
      problem, untouched by this work.
- [ ] `quarks_workflow_parity` — was green only on the author's machine (upstream
      checkout defaulted to `/Users/xpitfire/workspace/omegaXiv-v3/quarks`, which CI
      does not have and never configures). Now honestly configuration-required:
      4/4 with `QUARKS_UPSTREAM_DIR` set, fail-closed otherwise. CI still cannot run
      it. Left fail-closed rather than weakened to a skip.

### Build performance — investigated; the compiler was never the problem

- [x] The 15-35 minute builds seen mid-session were CONTENTION from up to eight
      agents sharing one `target/` lock, not slow compilation. Measured clean on an
      M3 Max with nothing else running: `cargo test --workspace --all-targets
      --no-run` from a COLD target dir is **34 s**; the full suite is **5 m 14 s**.
- [x] The real pathology was disk. `cargo clean` removed **1,467,780 files /
      410 GiB** against a 6.9 GB working set — 51 stale `libsema_runtime-*.rlib`
      generations, 910k object files, 38 GB of incremental cache. Cargo never GCs
      old generations and hundreds of rebuilds had piled up to 89% disk full.
- [x] Set `[profile.dev] debug = "line-tables-only"`. Measured across three full
      builds: `true` 35 s / 7.7 GB / 27 MB per test binary; `line-tables-only`
      32 s / 6.9 GB / 26 MB; `0` 34 s / 5.8 GB / 23 MB. Line tables keep file/line
      in panic backtraces, which is all the suite needs.
- [ ] Remaining structural cost: 168 integration-test files link **178 separate
      binaries**, each statically embedding the whole runtime (~26 MB, 4.5 GB of the
      6.9 GB working set) and dominating link time. Consolidating them into a handful
      of binaries with `mod` submodules is the standard remedy and the next real win.
- [ ] `cargo clippy` is not clean: a deny-by-default `clippy::never_loop` at
      `crates/sema-runtime/src/tools.rs:62` plus ~95 pre-existing warnings. Must be
      cleared before a clippy gate can be added to CI.

### Completed — final wave

- [x] Effect inference landed (`crates/sema-runtime/src/effect_infer.rs`), seeded from the
      single `effect_demand::required_effects` API exactly as required. Omitted rows are
      now inferred AND checked; previously they were silently unchecked. Tarjan SCC over
      the call graph with `Unknown` tainting its whole component; a declared row became a
      narrowing assertion verified as `declared ⊇ inferred`. Two call forms the checker
      previously policed nothing for (namespaced builtins, method calls) now route
      through it, and a homonym unsoundness was closed — the flat name-keyed registry
      would let one module's `!{}` answer a call to a different definition.
- [x] Corpus migrated: **564 of 954** empty `!{}` removed (59.1%; 80.4% → 32.9% of
      callables) and **736 of 1174** `-> T` (62.7%; 99.8% → 37.2%). Non-empty rows
      untouched at 221. Compiler-driven per-def delete → check → restore-what-the-
      diagnostic-names loop, converging in ≤2 rounds over 67 units. The 390 rows that
      RESISTED are the honest map of where capability boundaries live: 214 `pub`, 7
      signature-only trait/bridge members, 9 public-surface, 133 `Unknown`, rest
      non-empty inferred.
- [x] `pilot/` and `benchmarks/` migrated (57 + fixture fixes) — session regressions from
      enforcing privacy, missed because my original migration scope named only
      `examples/` and the stdlib.
- [x] Under-exported stdlib modules fixed after a 21-module survey: `epistemic` 3→24/30,
      `adaptive_dynamics` 16→20/22, `web` 9→18/22, `quantities` 0→28/30, plus
      `sdk/sema/ai.sema` 0→16/16 (whose effect rows were also WRONG — missing `ffi.call`
      on 7 defs and `proc.run` on `voice_reply`, verified against its vendored copies).
- [x] `sema check` now resolves `std.*` imports, closing a blind spot where a program
      importing a private stdlib name checked clean and died at load. Deleted a duplicate
      resolver rather than adding one.
- [x] `sema check` and `sema assure --grade` can no longer disagree — both now consume one
      shared `infer()` pipeline. Two doc comments that falsely promised this were corrected.
- [x] Tensor reductions were mistyped on the free-function/`math.` path: **all nine plus
      `math.sum`/`math.mean`, 44 of 72 cells**, with `argmin`/`argmax` wrong in element
      type as well as shape. Both paths now share one rule.
- [x] Comparison/set/logic/membership operators were **entirely unchecked** — a `_ => false`
      fallthrough in `check_binary_operands` silently accepted every operator outside the
      arithmetic and bitwise families. `BinOp` now maps exhaustively onto an `OperandRule`.
      124 cells measured; zero corpus fallout.
- [x] Test isolation: 89 of 109 test files shared fixture roots under `CARGO_TARGET_TMPDIR`
      and deleted each other's data under parallel runs. All now mint
      `target/tmp/<label>/<pid>-<serial>`.

### Pending

- [ ] Return-type inference follow-ups (the pass itself is done, above):
      - `pub def project(v, proj_t, ...)` in `examples/graphrag` has two **untyped
        parameters** on an exported function. Out of scope for the return-type work,
        but it asks the same question the return rule just answered: should the public
        surface require parameter annotations too? Owner decision.
      - `DeclKind::Provide` is on the public surface (`visibility::surface`) but is not
        in the type registry and its body is never walked, so no return-type rule
        reaches it. Registering it is the prerequisite.
      - An `impl` method that *declares* a return type is still not reconciled against
        its trait's. `check.rs` reads trait returns only for law validation; impl-vs-
        trait signature compatibility is a conformance rule that does not exist yet.
      - `sema check <single-file>` reports only the two syntactic return-type rules
        (public, generator); the rest need the whole-project type checker, which
        single-file mode does not run at all.
- [ ] `std.web` is imported by zero examples — the module is entirely unexercised.
- [ ] Migrate corpus/examples/docs; update grammar, tree-sitter, LSP keyword lists.
- [ ] `DeclKind::Assure.grade` is still a `String`, deliberately: it is the one
      unvalidated-at-parse-time field, so `sema check` can report
      `invalid assurance grade "platinum"` as a spanned diagnostic instead of the
      parse aborting. Typing it needs either that behaviour change or an
      `Invalid(String)` variant, and there are still TWO `Grade` enums —
      `assure.rs` (public, `Ord` strength order, `parse_flag`) and `check.rs`
      (private, `requires_explicit_rows`) — whose duplication is the real fix.
      An `Invalid` arm would break the `Ord` that lets a scope raise the floor.

## Biological computer — nested multiscale zoom + molecular design (2026-07-25)

Source of complaint: zooming from tissue to atoms showed two different scale
levels blending into one another instead of one level being contained in the
next, and there was no way to introduce an engineered substance and watch it act
on the tissue.

### Completed

- [x] Diagnosed the viewer live on ports 8790 / 4177 and reproduced the defect:
      `registerGroup` added all four scale groups as siblings of the scene, and
      `hierarchicalVisibility` cross-faded them (measured `data-lod-weights`
      `0.000,0.000,0.741,0.874` at FOV 141 µm — two levels drawn at once).
      `molecularSemanticMagnification` additionally blew molecules up ×256.
- [x] `viewer/src/main.ts` — replaced the crossfade with a real containment
      chain: `world → tissue → cell-frame → cellular → organelle-frame →
      molecular → constituent-frame → source structure → atom-frame → atomic`.
      Each frame carries the parent instance's own position, orientation and
      physical size, so a child occupies exactly the volume of the parent it
      replaces. Deleted `hierarchicalVisibility`, `scaleAnchor`,
      `updateLineageFrames`, `molecularSemanticMagnification`, the dead
      `canonicalRoot` and the legacy decoded-insulin `state.molecular` path.
- [x] Focused parents are suppressed instance-wise (`suppressInstance`, read back
      through `readInstanceMatrix`) and replaced by the child assembly plus an
      envelope built from the parent's own geometry, so nothing pops.
- [x] Physical sizing everywhere: organelle glyphs are scaled from
      `physical_objects.profiles[*].radius_nm`, the cell membrane from the
      selected tissue cell's radius, constituents from the bound structure's
      `radius_nm`. Per-object LOD fades and culls on each object's own apparent
      size. A profile no larger than its bound structure collapses to that single
      molecule instead of an assembly.
- [x] Sampling is declared, not faked: `data-constituent-sampling` reports drawn
      versus random-close-packing estimate, and species tracers report drawn
      versus the molecule count implied by concentration and cell volume.
- [x] `src/design.sema` — bounded natural-language molecular design. NeRF
      backbone/side-chain construction from standard internal coordinates for
      peptides and helices, 14 real fragment templates with literature bond
      lengths for small molecules, bounded steepest-descent relaxation with a
      2.6 Å heavy-atom floor. Emits the same structure payload the viewer already
      renders, as `engineered_unvalidated` / `designed_de_novo`.
- [x] `src/binding.sema` — rigid-ligand docking: buriedness pocket detection,
      deterministic golden-spiral pose enumeration, 6-DOF coordinate-descent
      refinement, LJ 12-6 + distance-dependent-dielectric Coulomb + Gaussian
      hydrophobic scoring over a bucketed pocket shell. Publishes its scoring
      function and its empirical score→ΔG calibration; mass-action occupancy and
      a bounded mechanism table feed physiology.
- [x] `src/live.sema`, `src/api.sema`, `src/programming.sema` — `POST /design`,
      `/dock`, `/introduce`; `species` and `design_generation` on `/status`;
      `design` and `binding` blocks on `/capabilities`; species effects applied
      to a per-step copy of the physiology parameters, never to stored state.
- [x] Viewer molecular-design console: NL input, build, dock, introduce, live
      species list with Kd and occupancy, engineered ligand rendered brass-tinted
      beside the target then moved into the docked pose.
- [x] Verification: `sema check` and non-`--live` `sema run` exit 0; viewer
      `npm run build` exit 0; scene regenerated (sha256 `644bf091…`) and the
      digest rotated through `main.sema:70`/`:412`, `phase10.toml:52`,
      `runs/phase10/render-evidence.json`, `runs/phase10/visual-regression-replay.json`
      and the `scene.json.sha256` sidecar. Browser sweep 1 mm → 50 pm:
      `data-focus-error` ≤ 5.8e-11 world units, 90-120 FPS, containment constant.
      Drug-discovery loop in the UI: `design molecule benzene+sulfonylurea as
      sulfa-2 targeting insulin` → 13 atoms; dock 128 poses → Kd 8.475 µM,
      ΔG −30.12 kJ/mol; introduce 25 µM as a secretion agonist → occupancy
      74.68%, insulin 9.92 → 18.24 µU/mL, glucose 5.47 → 4.22 mM.
      `design peptide ACDEFG as probe-1 targeting insulin` → 42 atoms, Kd
      1.077 µM, occupancy 94.89%, both species live at once.

### Round 2 — owner review of the nested zoom (2026-07-25)

Five defects raised against the containment rework; all reproduced and fixed.

- [x] **Some zooms had no molecular or atomic view.** Root cause: the descent floor
      and the LOD gates were still keyed to the old absolute slider bands
      (`scaleForSlider` 30/300/500, `molecularDetailForSlider` 75/180,
      `ATOM_FOCUS_START`/`SUBATOMIC_START`), which no longer correspond to
      anything now that geometry is physically nested. Every gate is now driven by
      apparent size (`computeLod`), and `boundFovToFocus` refuses to zoom past the
      deepest thing actually modelled, with a message naming what to select next.
- [x] **A stretched assembly filled extended structures.** A plasma membrane
      (`radius_nm` 10000) was stretching a 192-lipid patch across the whole cell,
      so its "constituents" were 416 nm blobs and zooming in hit an empty interior.
      Constituent size now comes from `FORM_CONSTITUENT_RADIUS_NM` (real repeating
      units: lipid 0.45 nm, nucleosome 5.5 nm, actin monomer 2.7 nm, …) and the
      assembly is a patch at that scale anchored where the structure was clicked,
      not a copy inflated to the parent. A membrane now resolves to a real bilayer.
- [x] **Cellular and molecular content overlapped.** The shell and the interior were
      gated by one predicate. They are now independent: the envelope follows the
      parent's coverage, the constituents follow their own, and `contextRoot`
      opacity is forced to 0 when its constituents are not readable.
- [x] **Atoms drew twice.** The atomic group carried a `neighborhoodRoot` that
      re-drew the same procedural constituents the molecular group already showed,
      overlapping them. Deleted it along with `createAtomicLayers`,
      `bondedNeighborhood`, `updateAtomicMeshes` and `currentBondTopology`; the
      atomic group is now only the subatomic model, and the parent structure fades
      to 8% as its constituents appear so they are not walled off by neighbours.
- [x] **Ribbon and surface were unreachable.** `setDetail` was driven by the slider,
      so detail was already 1 by the time a molecule became visible. It now follows
      constituent coverage: surface → ribbon → atoms across 32 nm → 3 nm, and the
      explicit RIBBON/SURFACE modes are no longer overridden except in the
      subatomic phase.
- [x] **Selection jumped.** Changing focus re-anchored the world instantly. The
      residual is now absorbed into `state.focusGlide` and damped out
      (measured 6.98 → 0.024 world units over ~0.8 s).
- [x] **Sub-pixel objects were unpickable.** True-to-scale receptors (8 nm) and
      proteins (2.5 nm) cannot be ray-hit at cellular framing. Rather than inflate
      them, `nearestScreenCandidate` falls back to the nearest instance centre
      within 30 px, and picking now searches the resolved level plus the level
      nested inside it. Verified over a 135-click grid at 15.8 µm: 54 receptor,
      55 membrane, 6 granule, 4 mitochondrion, 2 nucleus selections. Cytosolic
      proteins did not surface in that sample because membrane-bound receptors sit
      nearer the camera and win the nearest-centre contest; they are reachable once
      the camera is inside the membrane shell.
- [x] Re-verified after the rework: sweep 1 mm → 50 pm is gapless
      (TISSUE → CELLULAR at 25 µm → MOLECULAR at 16 nm → ATOMIC → SUBATOMIC),
      `data-focus-error` ≤ 2.9e-9 world units, 73-120 FPS; drug-discovery loop
      still green (13-atom design, Kd 7.56 µM, occupancy 74.68%, insulin
      9.76 → 18.23 µU/mL); `sema check`, `sema run`, viewer `npm run build` exit 0.

### Pending

- [ ] The docking score is an empirical rank, not a measured affinity. It needs
      regression against a public binding set before any Kd is quoted as such.
- [ ] `POST /dock` is serial and blocks the 10 Hz feed (11 s at 128 poses for a
      13-atom ligand, 32 s for a 42-atom peptide). The viewer pauses its step
      loop and shows a status line; a background job queue would be better.
- [ ] Subatomic geometry stays `derived_illustrative`: Bohr shells and a
      nucleon radius that is ~10^4 too large relative to the electron cloud.
- [ ] Designed species act on physiology through a declared mechanism table.
      The occupancy is computed, the mechanism is asserted by the designer.

## Magna EV digital twin — wind tunnel, circuits, assembly (2026-07-24)

Source of complaint: the `examples/magna-ev-digital-twin` demo had no realistic
wind-tunnel physics, no real PCB/circuit design, and no model of how the car parts
physically work together.

### Round 5 — the contact-patch chord (2026-07-25)

- [x] **Road cutting a straight chord across the rear tyre.** Not a sixth
      penetration bug — the geometry was already correct and the guard honestly
      read 0.000 mm. It was a **transparency and depth-write sort**. The exterior
      tyre was drawn at 0.34 opacity with `depthWrite: false`, so it wrote no
      depth and was composited over whatever the opaque pass had left behind it.
      Behind the rear tyre that backdrop switches from the CAD tyre carcass
      (opaque, depth-writing) to the `motionRoad` plane (also opaque), and at a
      3.6 deg camera the road's own silhouette is a dead-straight horizontal line
      at exactly road height — which is what printed through the rubber.

      Ruled out numerically and by ablation rather than by guessing: depth
      precision at the contact patch is 9.3 um against clearances of 1.0-3.1 mm,
      i.e. 100-330x the resolution, so tangency cannot produce it; and hiding the
      contact-shadow decal left the chord completely unchanged.

      Fix: rubber and rims are unconditionally opaque and depth-writing in every
      mode — the ghosting exists to see the driveline through the *shell*, and a
      tyre is not the shell — and the contact shadow moved to `renderOrder -1` so
      bodywork depth-rejects it structurally rather than by 0.5 mm of clearance.
      No seating bias and no floor epsilon: the wheel stays planted at zero, so
      "the tyre is on the ground" remains literally true in the scene graph and in
      the telemetry.

      Verified in every mode, and the guard now distinguishes the cases instead of
      reporting a blanket zero: Form / Motion / Flow `planted` at 0.000 mm,
      Structure / Circuit `no-surface` (those modes draw no floor),
      Build `assembly-staged`.

### Round 4 — contact everywhere, and weight in the physics (2026-07-25)

- [x] **Tyres still cutting the surface.** Five separate causes, all found and closed.
      (1) Flow was excluded from the measured closure outright — the guard read
      `tunnel-static` and never ran. (2) The tunnel's own grid floor sat at
      `contactPlaneZ + 0.001` with its metre accent a further millimetre inside,
      so the surface Flow draws was being drawn *through* the rubber — that was
      the wind-tunnel sink. (3) Motion's contact shadow sat 5 mm above the plane
      and sliced the bottom off every tyre. (4) The closure ran BEFORE the wheels
      were re-spun, so it planted the previous frame's wheel angle and each frame
      drew a random sample from the 4.95 mm tyre facet band — which is exactly why
      telemetry read 0.000 while the owner could see the problem. (5) The CAD
      tyres were never measured at all and rested 0.372 mm deeper than the
      exterior set. Every floor now derives from one constant with a positive
      clearance below it, the guard measures whichever wheel set is genuinely
      rendered (13,118 vertices, up from 800) and plants the deepest tyre per
      corner. Verified `planted` in every mode including Flow, aero numbers
      unchanged (Cd 0.230, drag 270.0 N).
- [x] **Weight and components in the physics.** New `src/hardware.sema` declares
      the real engineering parameters of the components the vehicle already lists
      and derives every limit `physics.sema` used to hardcode. Each spec is
      anchored to a `part_id` and refuses to build unless the id resolves, the
      instance count matches and the derived mass agrees within 3 % — all eight
      rows land inside 0.5 %. Braking now runs the real chain (pedal → line
      pressure → clamp force → corner torque → wheel force, against the live
      friction circle) and reports which side binds, per axle, with disc
      temperature and fade.

      Findings reported rather than tuned away: brake force **14.5 → 27.4 kN**
      (+89 %) because 14.5 kN sat *below* the kerb tyre limit, so every stop in
      the old model was caliper-limited; pack resistance **0.048 → 0.087 Ω**
      (+81 %) because 0.048 is a 400 V figure and 92 kWh at 800 V is 216s2p;
      regen power **180 → 133 kW** (−26 %) because the pack would accept 184 kW
      but the two stators only generate 133 — the recovery limit is the drive
      units, not the cells.

      Measured, kerb 2108.2 kg: 0–100 km/h **4.35 s**, binding motor-torque then
      inverter-power; 100–0 km/h **37.93 m** at **1.037 g**, tyre-grip limited,
      discs 73/41 °C. At +300 kg: 0–100 **4.95 s** (+13.8 % against mass +14.2 %,
      i.e. exactly a = F/m) and the stop becomes **brake-torque limited at the
      rear** — the weight now changes what binds, which is the thing that was
      asked for.
- [x] `/step` p50 **37.0 ms**, p95 41.0, max 44.5, against the 50 ms budget.
      `assure --grade silver` 64/64 → **80/80**.

### Round 3 — owner review of the model itself (2026-07-25)

Three defects raised, all three delivered.

- [x] **Car sunk into the ground.** Pose was applied to the group containing the
      wheels and pivoted about the group origin 70.5 mm under the road, so 1.15
      deg of cruise pitch drove the nose ~46 mm through the surface, and the road
      plane was placed once from pre-rig bounds. Pose now pivots about the contact
      plane at the measured wheelbase and track centre, corner cancellation uses
      the full rotated lever, and a per-corner measured closure lands each tyre on
      the plane. Worst penetration is **0.000 mm** at rest, cruise, hard
      acceleration, braking and both suspension stops; the uncorrected pose error
      at cruise is 0.005 mm, so the closure is a guard rather than a crutch.
      `data-contact-penetration-mm` and `data-contact-guard` publish it, and the
      guard was proven to fire by zeroing the correction.
- [x] **Poor model, wrinkled lines, nothing moves.** The builder was welding every
      vertex to a 9.28 mm grid — the artefact was the algorithm. Replaced with an
      exact weld plus quadric-error decimation (`MeshoptSimplifier`, already
      vendored in the three addons, no new dependency) and true smoothing groups
      at a 35 deg crease. Shell error **9.28 mm -> 0.20 mm** at hero, 0.50 mm at
      medium, 1.50 mm at compact; the targets were set by A/B against an
      undecimated reference under clearcoat, not guessed. The body was also cut
      into six openable closures along the real panel gaps — four doors, hood,
      hatch — with hinge axes derived from each cut region, a rail control and
      per-mode persistence. Partition is exact: 230,565 closure + 1,368,025 shell
      = 1,598,590 welded triangles.
- [x] **Assembly parts displaced and unconvincing.** Seats rebuilt from an H-point
      with rails, pan frame, scooped cushion, bolsters, recliner discs, raked
      backrest and head restraints on exposed posts (60 -> 118 features, 40 box
      prisms -> 0). Cabin rebuilt with a sectioned instrument panel, console on a
      new floor tunnel, pedal box, parcel shelf and a real steering wheel
      (14 -> 62 features). The surface the cabin stands on was missing entirely and
      is now modelled, with three new declared mating faces. Single-primitive
      features 27.9 % -> 15.8 %; a fifth validator (seat package) and a
      face-to-face proof on all 56 declared mates were added. 861 -> 1005 features,
      all five validators at zero.
- [x] **Wheels.** The licensed STL's tyres are 252 facets and cannot be improved by
      decimation. Real CAD tyres and rims now carry each corner: bead heel and toe,
      section bulge, shoulder radius, tread band with three grooves and thirty
      blocks, drop-centre barrel, ten spokes, lugs, centre cap, vented disc and
      caliper. The licensed body's arch only accepts a 305 mm tyre against the
      declared 0.3695 m rolling radius, so the tyre is built to the source envelope,
      rolls at the visual radius while the drivetrain runs on the solved radius, and
      the 21 % gap is published as a provenance chip rather than hidden.
- [x] **Mechanical LOD capped at medium.** Both trees at hero is 2.19 M triangles
      and 50 MB; it crashed a tab and measured 2 fps once, and no clean positive
      measurement exists. Medium is 812,344 triangles seen through a ghosted body,
      where hero's extra half-million is not resolvable. The tier is excluded
      outright, not deprioritised, so it cannot return as a fallback.

### Round 2 — owner review of the running demo (2026-07-25)

Wind tunnel accepted. Four defects raised, all four delivered.

- [x] **Screen real estate.** `.workspace` is now real grid tracks
      (`minmax(0,1fr) var(--dock-w) var(--inspector-w)`) instead of absolute
      overlays, so nothing covers the canvas and collapsing a panel gives the
      stage the pixels. Measured at 1920: Structure and Circuit render a
      1400x744 canvas beside a 520 px dock with **0 px overlap**; focus mode
      takes the canvas to 1920x1006 and restores exactly. Independent toggles
      for inspector / dock / causal rail / mode rail, draggable splitters,
      per-mode `localStorage` persistence, and document shortcuts
      (`f` focus, `e` `w` `r` panels, `1`-`8` modes, `?` help). The five
      hard-coded `right:396/402/348px` offsets are gone.
- [x] **Motion.** Auto-starts on entry; running gear shown; body depth-write
      fixed so the driveline reads through the shell; a scrolling carriageway
      and contact shadow give a speed reference; wheel radius corrected to
      0.3695 m; rotors driven from `state.motor_rpm`; half-shafts bound and
      turning. Each corner is posed from the solved double-wishbone closure
      (travel, camber, toe, damper length) with lateral load transfer, so the
      body dives, squats and leans on its outside wheels.
- [x] **Build is a sequence.** Continuous playhead with transport and speed
      control; parts travel in from authored approach vectors over each
      operation's `cycle_time_s`; the step map is derived from
      `consumed_part_ids` instead of a hand-maintained literal; the two
      non-geometric operations got a scanning-test and a paint sweep.
      Geometry fixed at source and regenerated: 861 features, four validators
      (wheel envelope, body containment over 848 features, 544 solid-boolean
      interference checks, mounting support) all at zero violations. The robot
      stands on the floor 1.78 m off the sill with a 2.15 m reach that actually
      covers what it places, and is gated to the operations that name it.
- [x] **Sema tab.** Plain-language explanation, five-state lifecycle stepper,
      live residual sparkline against the 2.5 % trip line, both surrogates with
      their fit windows and held-out errors, and a six-condition selection gate
      ticked pass/fail. A bounded scripted regime sweep drives apparent-wind
      sideslip to 25 deg; verified end to end — residual peaked at 5.96 %
      (score 4.96 / 1.50), gate reached 6/6, lifecycle reached ACTIVATED and
      `aero-rom-calm-v1` was superseded at sweep step 12.
- [x] **Runaway twin (found during verification).** Auto-start with no driver
      accelerated the vehicle to 277 km/h, which disabled the regime-shift
      demonstration because it sits outside the candidate's declared 55 m/s
      envelope. Added a bounded PI cruise governor engaged only on auto-start
      and handed back the instant a drive slider is touched. Measured: settles
      to 100.7 km/h in ~14 s and holds it over 823 frames with no drift.
- [x] **Single-owner twin.** Two viewers stepping one backend produced
      `StateConflict` and a frozen-looking scene. Tabs now elect one driver over
      `BroadcastChannel` and followers render its frames read-only; a 409 from
      outside that group resyncs instead of stopping, and says so.

### Completed

- [x] Diagnosed the demo end to end (runtime, Sema modules, viewer, assets) and
      reproduced it live on ports 8794 / 4174.
- [x] `src/aero.sema` — 240-panel constant-strength source solve with an image
      ground plane, two exact freestream modes, Stratford separation walks and a
      calibrated base-pressure closure. Cd 0.230 at 0°, 0.286 at 20°, 0.334 at 45°.
- [x] `src/pcb.sema` — 4 boards, 64 components, 260 pins, 84 pin-level nets,
      176 traces, 230 vias; DC modified nodal analysis, IPC-2221 sizing,
      IEC 60664-1 creepage, generated KiCad netlists, 1 planted violation.
- [x] `src/assembly.sema` — 196 ports, 94 mates, 119 joints, 7 load paths,
      8-node coolant network, mass/CoG/inertia summed from part placements.
- [x] `src/physics.sema` — `wind_mps` + `wind_yaw_deg` controls, panel-solved
      aero loads, assembly-derived inertia, coupled thermal network,
      grip-bounded yaw rate; removed the drag scaling that zeroed drag on a
      stationary car and the two dead Navier-Stokes residual stubs.
- [x] `src/live.sema` — `/api/sema/aero/basis`, `/tunnel`, `/pcb`, `/assembly`;
      start-up caching; extended `/step` contract.
- [x] `src/vehicle.sema` — quantified conventional-harness versus
      CircuitFrame-conductor comparison over the same nine vehicle nets.
- [x] Viewer — full-bleed wind-tunnel mode with turntable yaw dial, 0-60 m/s
      wind slider, smoke streaklines and puffs advected through the solved
      field, fixed-scale surface-Cp overlay, provenance-tagged data panel;
      PCB layout, net graph and assembly/joint views; legacy fake flow deleted.
- [x] Verification: `sema check`, `sema run`, `assure --grade silver` 56/56,
      viewer `tsc --noEmit`, 11/11 flow-field tests, browser smoke test of all
      eight modes, 200-step 20 Hz soak at 28.6 ms median latency.

### Sema language — assessed, no core change made

The demo needed dense `solve`, tensor products and `equation`-scoped linear
algebra for the panel method and the nodal analysis; all of it already exists
and is used. Two limits were hit and worked around inside the example rather
than by changing the runtime:

- `crates/sema-math/src/linalg.rs:5` caps dense linear-algebra work at
  `10_000_000`, i.e. `n <= 170` for `solve`. The panel solver decomposes the
  240-panel system into two exact mirror-symmetric 120x120 blocks, which is
  both faster and enforces zero-yaw symmetry by construction, so raising a
  shared resource ceiling was not justified by this work.
- `equation`-only availability means the scientific kernels are unreachable
  from plain `def` bodies; every solve is wrapped in a one-line `equation`.
  That is the documented design, not a defect.

No dimensional-analysis work was done. `crates/sema-runtime/assets/stdlib/sema/quantities.sema` still
defines only six units and explicitly excludes equation inference, so unit-safe
aerodynamics would need that library extended first; it is not on the critical
path for this demo and would widen the release-gate surface.

### Pending

- [ ] Correlate the panel-method closure against published wind-tunnel or CFD
      data for this vehicle class; the base-pressure and wheel increments are
      calibrated to one point (Cd 0.23 at 0°) and are otherwise uncorrelated.
- [ ] Transient and EMC analysis for the four boards; only DC nodal analysis is
      implemented today.
- [ ] Stress, modal, fatigue and crash solves; only static load-path equilibrium
      and joint mobility are checked.
- [ ] Unresolved observation, not reproduced: an agent reported two cases under
      `sema assure` where a caller's local or loop variable appeared to be
      clobbered by a callee that shared the identifier (`lines`, `board`).
      Renaming fixed both. Minimal repros in the REPL did not reproduce it, and
      the shipped code has no remaining collisions. Needs a proper bisect
      (test-block vs def caller, struct-typed argument, assure vs run) before
      any runtime change.
