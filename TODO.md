# TODO

## Post-split repair (2026-07-26)

The two showcases became their own repositories (`Xpitfire/sema-biological-computer`,
`Xpitfire/sema-magna-ev-digital-twin`, wired back as submodules under `examples/`).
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
