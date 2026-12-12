# Sema Implementation Status

> Live milestone tracker for the Phase-1 build program (user directive
> 2026-07-07: compiler/interpreter + runnable examples + grammar pipeline +
> editor tooling, end-to-end, all examples functional). Update this file after
> every milestone step — it is the durable thread across work sessions.

## 2026-12-09 Linux GCC C source qualification

- `c.abi` source bridges now compile on Linux with a native GCC driver. Before any
  query runs, the driver must be root-owned and unwritable; discovery then asks it
  only side-effect-free questions (`-dumpmachine`, `-dumpspecs`, `-print-*`).
  Preparation approval binds the driver (with its built-in specs), the PATH-resolved
  assembler and linker, the whole `cc1`/`collect2`/LTO and install directories, and
  the startfiles and libraries a shared link resolves outside them. Every search
  directory must stay root-immutable, with no dangling link on the way.
- Before and after each compiler run the recorded files are re-hashed and the
  assembler/linker PATH resolution re-checked. Discovery is not repeated, so a
  root-level install that adds an earlier file on a search path mid-session is not
  detected. Compiler children now run in their private scratch directory, so ld
  never opens bare linker-script members from the project.
- Refused: Clang on Linux, sysroot or cross GCC, `real-ld`/`collect-ld` indirection,
  internal programs, the LTO plugin, or a specs file outside the bound directories,
  and startfiles the driver cannot locate. Shared libraries of the toolchain programs
  and the C runtime `libc.so` names stay in the host-loader TCB.
- `hybrid-interop` (portable lane) therefore runs its real C bridge on Linux, which
  the release gate's Linux corpus run requires.
- Verification (aarch64 Ubuntu 24.04, GCC 13.3): 15 `cabi` units, 9 of them new
  (identity binding, post-approval change detection, root-immutable driver, link
  inputs and search directories, a refusal per closure escape through substituted
  driver answers, nested toolchain trees, working directory); 14 `c_abi`
  integration tests now enabled on Linux; the manifest gate for `hybrid-interop`
  in tree and VM-parity mode. Each new guard was broken once and its test went
  red. In an Ubuntu 22.04 container (GCC 11.4, `cc1` inside the install
  directory, the layout of the release gate's hosted `ubuntu-22.04` image) the 15
  `cabi` units and 14 `c_abi` tests also pass; that run was aarch64, so x86_64 is
  exercised first by the release-gate runs.

## 2026-10-12 Shared language intelligence and compiler lint

- One bounded, non-executing source catalog/index now serves project-aware
  definitions/usages/types/implementations, call hierarchy, signatures/hover,
  compiler diagnostics, resource classification and conservative rename.
  It discovers project/test/installed/embedded/native APIs and preserves lexical,
  physical-module and project-qualified virtual-source identity.
- Native VSCode0.3.0 adds Project Links, truthful readiness/restart handling,
  virtual sources, ordered source/resource refresh and compiler lint/actions.
  MCP/CLI query the actual CodeGraph1.4.1 APIs using request-owned databases;
  upstream still has no native SEMA extractor. All10 MCP tools are read-only.
- Shared17-rule registry covers structural documentation, complexity, unused
  bindings, design/performance advice, token-equivalent whitespace fixes and
  explicit runtime guidance. Single-file/project checks share enforcement.
  Workspace preflight rejects invalid fix configurations before any source write.
  Exclusive descriptor-relative publication retains original inodes and reports
  recovery paths, including late editor-FD writes; recovery state is private0700.
- Actual mixed-phase execution reports101 guarded tree calls but1 VM fallback,
  correctly producing no RUN001 at threshold100. Model/foreign dispatch accounting
  is not provider-request, latency, cost or proven-speedup evidence.
- Verification:82 core and185 scoped runtime regressions, including61 lint and3
  runtime-guidance cases;3 publication races and105 affected runtime cases rerun
  after storage corrections. Final37 LSP and7 real compiler/CodeGraph/MCP tests pass.
  Corrective lint/integration reviews close their reported findings.
- Installed compiler SHA256
  `4515ebd979f855791c2d96c5b0e3b4aaf14a4aaa1691bbdd9ae08010ea2bf340`
  and VSCode0.3.0. Actual installed-editor navigation, enforced lint and quick-fix
  preview pass; configured installed MCP invokes all10 tools; mounted agent LSP
  resolves the real FlyMatter compression definition and3 cross-module locations.
  The existing FlyMatter window was reloaded once without editing its source.
- Final whole-root query9.93s reports complete admitted module coverage,5 visible
  existing benchmark/rejection errors and0 compiler warnings. Synthetic `__head`
  markers in two examples remain explicit unmapped limits; dynamic/generated/
  foreign references are not exhaustive. External watcher delivery reached24s.
  CLI publication was exercised on macOS, not Linux; unsupported platforms fail
  typed and retain versioned LSP editing. No full-workspace Rust/live-provider
  proof or completion of paused broader language/corpus/site work is claimed.
- Harness gate:15pass,1 optional eval-dependency skip, no materializer drift.
  Remaining external-tool warnings: Rust dependency `block0.1.6` future
  incompatibility, VSCode CLI `url.parse()` deprecation and isolated VSCode's
  built-in agent-host shutdown warning. No project failure was hidden.

## 2026-10-11 Native schema and safety integration checkpoint (D169/D170)

- Shared native schema/quantity cutover and thirteen initial safety repairs have
  actual caller/CLI/artifact/spend evidence. Full mandatory real-oracle workspace
  passed 2,129 tests / 205 suites, zero failures; six ignored entries are classified.
- Parent independently reproduced repaired failed-default/propagated-owner
  cancellation and nested-type reconciliation on fresh source-only roots.
  Ordinary constructor refinements, faithful CSR/quantity/error transport and
  causal inherited-descriptor lock release are implemented and tested.
- This is not final approval: final read-only review found seven additional
  decorated/selector/suspension/derivative/error-size/shadow/callback triggers;
  stored callable return/dimension inference also needs closure. Sole native
  owner is repairing them; example editor paused source changes meanwhile.

## 2026-10-11 Scientific evidence validator test closure

- Removed five copied inventory/status/count snapshot tests instead of re-pinning
  obsolete alias and science-upgrade totals. Validator schema, evidence integrity,
  missing-gap/shipping admission and malformed-input behavior remain tested.
- Actual managed Python run validates 33 families / 529 operations / 719 spelling
  rows; all 24 retained behavioral validator tests pass. Inventory validity is not
  scientific shipping, three-platform or experimental qualification evidence.

## 2026-10-11 Website dependency and supported-runtime cutover

- Fresh generated lock fixes missing optional runtime and vulnerable old graph:
  Astro 7.3.8 / Starlight 0.42.6 / Shiki 4.5.0. Narrow Expressive Code nested-parser
  override admits patched selector-parser 7.1.6; removal condition is documented.
- Actual integrated root npm 11.13 ci/audit reports zero vulnerabilities and
  real code/nested-CSS rendering passes. Clean Darwin arm64 and Linux x64/musl
  candidate installs/imports were exercised, not inferred.
- Docs Docker and tooling CI use observed Node 24.21.0 / npm 11.13; scientific
  hybrid-interop Node 22.14 stays unchanged. No production deployment occurred.
  Full generation/build/browser/snippet/playground and reviewed provenance/license
  inventories remain separate unfinished acceptance.

## 2026-10-11 VSCode external-server syntax deployment repair

- Actual VSCode still ran a July 13 `~/.local/bin/sema`; source parser support
  for augmented assignment and dimensional literals was already implemented.
  Updated that executable and installed sema-project.sema-language 0.2.2 using
  the real VSCode app CLI rather than the shell's Cursor alias; reloaded live UI.
- User's unchanged `+=` and `1nmol`/`0mol`/`0s` files now show zero red errors
  or warnings. A real installed-CLI smoke asserts counts/conversions and prints
  rows 2 / 1 nmol / 0 mol / 0 s.
- Parser 5/5 and current LSP 7/7 pass; added real-stdio live edit/diagnostic
  transition coverage. Client compile succeeds. Documentation distinguishes
  updating a VSIX from updating its external server. Packaging's existing
  missing-license-text and Code's deprecation warnings were classified, not hidden.
  This does not certify unrelated pending D169/D170 runtime/release work.

## 2026-10-11 Executable control example hard numerical contracts

- State-space-control now rejects invalid matrix/vector/period/conditioning and
  iteration boundaries and returns actual trajectory/one-step/output/determinant.
  Bounded append accumulation removes repeated whole-trajectory copying.
- Independent closed-loop reference and meaningful numerical/boundary tests
  turn the previously observed silver INCOMPLETE (0 tests) into silver 8/8.
  Actual strict tree and VM-requested source-only isolated executions agree;
  one bytecode call plus 44 declared interpreter fallbacks are not full VM proof.
- README documents model units, conditioning threshold, commands and evidence
  limits. Final corpus verification after D169/D170 remains required.
- Final review rejected the initial self-catching negative assertions and missing
  ordinary-constructor refinements. Explicit example invariants plus outside-catch
  assertions close those issues: clean check/tree/VM-requested and 8/8 pass; an
  invariant-removal scratch mutation fails the construction rejection test (7/8).
  Re-review PASS. The general normative constructor-refinement root fix belongs
  to the native/runtime editor, not an assumed workaround.

## 2026-10-11 Durable language and scoped semantics closure (D168)

- Replay v3 admits before defaults/coercion/injection; durable mutation uncertainty
  survives failure/retry/rollback. Configuration, authority, selected lexical tools,
  schemas and pinned output integrity reject incompatible or unverifiable reuse.
  Failed resume re-enters the entrypoint; it is not program-counter restoration.
- Owned tasks drain on success, cancel pending work on owner failure, preserve
  captured authority and expose typed causes through the sole `join` API.
  Real resource release covers all exits; recovery fallback returns once and
  finite loop exhaustion is typed.
- Agent/bridge/math/imported-tool resolution, context formals/source state and
  qualified imported monitor identities are implemented and exercised. Unsupported
  parallel streaming rejects before inputs. Complete published DI/math/resource
  examples run; no affine or lazy-stream capability is falsely advertised.
- Held particle channels now read authoritative native state independent of
  visual stride; actual non-keyframe reaction regressions cover ancestry.
- Default and real-model builds pass. Full actual pinned-oracle workspace:
  2,093 passed in 208 suites, zero failures, six unchanged performance/doc ignores.
  All 40 requested projects check clean; 39 boundary cases and 18 strict CLI
  executions include real mutation/resume append delta one and honest VM fallbacks.
  Grammar/inventories pass, tree-sitter 43 fixtures and 142 files, VSCode compiles.
  Native general argument and quantity-alias closure is the next separate slice.
- Final read-only review requests changes on thirteen cross-boundary paths.
  D170 tracks recursively typed replay, imported/default mutation admission and
  failed-worker accounting, task taint/propagation/default/control cleanup, monitor
  policy confinement, declared rows, mathematical callbacks and context dispatch.
  The observations above are exercised implementation evidence, not final approval.

## 2026-10-11 Producer failure, placement and cancellation closure (D167)

- Rejected controls validate before freezing; exceptional application/read paths
  restore epochs and preserve typed causes. Failed MD is observable and inactive,
  not a poisoned healthy bundle or a substituted trajectory.
- Cached transforms and full ancestry/species/worker-generation gates are repaired.
  Final review's held strided-read defect is closed by D168's authoritative idle
  channel boundary and realised production-stride reaction regressions.
- Nonoverlap reaction trials reject atomically without resampling; realized
  interacting stress and reverse-convention limits are documented. Global cell
  anchors precede RSA; 1/.5 ms equal-duration probes reject the former energy explosions
  without changing physical rates/radii/diffusion/epsilon.
- Reusable `cancel_atomic` invalidates the generation and returns to paused assay;
  terminal stop still joins. Native/runtime/model and real MD/recovery tests pass.
- Parent-owned GPU browser exercised corrected finite-energy cell/assay/MD, a
  malformed control returning 400 while time progressed, UI cancellation and same-
  session real MD reuse. A 10-second Metal rAF sample recorded 600 intervals, median/
  p95 16.7 ms; no page errors. Explicit approximations remain, not clinical validation.

## 2026-10-10 Real microscopic producers and consistent assay density (D166)

- Cell refinement uses finite 10,000 granule carriers, actual selected coarse
  state, native nuclear surface exclusion, 600 sites, motors and event-time state
  chains. Coarse/fine secretion ownership and restriction are tested explicitly.
- Molecular dynamics are a one-to-one 120 nm neutral conditional assay at nominal
  1 mM equivalents and 10% crowders, not a weighted or resolved pore/lumen model.
  Actual count/volume is 0.9993985 mM; 1040 ROI equivalents plus explicit outside
  inventories sum to 963543. A measured explosive 0.1 ns WCA trajectory was rejected;
  0.01/0.005 ns transport comparison and actual HTTP density/containment pass.
- Managed real OpenMM monomer/dimer/hexamer preparation and moving topology-matched
  protein streams run with ff14SB/TIP3P, explicit solvent and OpenCL. Short temperature
  samples and approximately 1140–1580 steps/s are runtime evidence, not equilibrium,
  NVE, PMF, hydrodynamic-radius or biological validation.
- Stream/entity/generation selectors, low-rate clock quantization and standalone
  handoff fixes have native/runtime regressions. Producer silver is 16/16 and actual
  API/three-species MD tests pass; fine-scale viewer integration is a separate gate.

## 2026-10-10 Conservative showcase coupling and finite source inventories (D165)

- `field.add_source_amount` keeps additive finite inventory on existing sources,
  delivers it once and exposes pending amount. Showcase conservation now independently
  reconciles actual delivery plus pending inventory with credited fusion counts.
- The coupled model uses one `physics.group`, reports explicit focus-clock origins,
  and retains fractional driver progress during frequent paused observation epochs.
  Bolus expiry is model-time-gated in the RHS, so an older reset cannot cancel a
  replacement bolus.
- Observed verification: 27 native physics tests, 11 runtime boundary tests, model
  silver 11/11, strict 360-second full-model run and actual HTTP controls/request gaps.
  One-worker overload achieved approximately 0.93–0.95× at 2× requested; frame p95
  77.72 ms. Inventory/expiry bugs are closed; final shared-clock review still requires
  low-rate quantization and stale standalone-handoff fixes. This is not live biological
  calibration or a <5 ms claim.

## 2026-10-10 Event-time particle state chains (D164)

- Replaced the one-jump-per-step Markov approximation with Gillespie waiting times:
  multiple transitions per transport step, timestamped events, fixed particle/step
  random streams, reusable rate scratch storage, and explicit frozen-boundary semantics.
- Negative/non-finite rates and bounded-work exhaustion reach Sema as typed failures
  through `Engine::checked_step`, including synchronous, grouped and background drivers.
- Evidence: the fast A→B→C probe (1000/s, 10 ms) changes from zero C particles to
  1000/1000 C particles; permanent analytic-distribution and work-exhaustion regressions
  pass. Targeted suites: frames/fields 12, particles 13 (2 performance cases ignored),
  physics review regressions 13; debug CLI builds and the probe executes successfully.

## 2026-10-10 `bytes` as a full sequence value (D163)

- `crates/sema-runtime/src/byteseq.rs` (new): `from_value` (bytes / list / tuple of ints, range- and type-checked with the element index; `str` refused with the `.encode()` hint), `check_encoding` (UTF-8 only, positional or `encoding=`), `decode_utf8` (offset-naming `ValueError`), `render` (`bytes([..])` ≤ 32 bytes, else `bytes<N bytes>`).
- Runtime: `bytes()` builtin (`prelude.rs`); `b[i]`/slices/`in`/iteration in the shared `interp.rs` paths (`eval_index`, `eval_slice`, `binary_values`, `vm_iter`, `iter_value`) so the VM matches; `list(b)`; empty bytes falsy; `str.encode`/`bytes.decode` (`calls.rs`); `bytes` annotations enforced at the call boundary (`calls.rs`, `interop.rs`); `crypto.sha256(bytes)`; `json.dumps(bytes)` → `JsonError` (`JsonEncodeError::ByteSequence`).
- `fs.read_bytes` returns `bytes` (was `list[int]` capped at 1 MiB; now the confined-read bound); `fs.write_bytes` takes `bytes | list[int]` and refuses `str` (was any `str`, `DTypeError` on bad lists); `std.files.write_bytes` / `std.crypto.sha256_bytes` take `bytes | list[int]`.
- Checker: `StaticType::Bytes` (`sema-core`); `bytes` annotations, `bytes(...)`/`s.encode()` → `bytes`, index/iteration → `int`, `list(b)` → `list[int]`, `b.decode()` → `str`, `bytes + bytes`, `int in bytes`, unknown `bytes` methods reported.
- Tests: `crates/sema-runtime/tests/bytes_sequence.rs` (8, interpreter + VM parity), `tests/native_ops.rs` `fs_binary_csv_touch_and_recursive_directory_ops_are_real` asserts the `bytes` result. Docs: LANGUAGE.md §3.1 "Bytes", docs-site `language/types.md`, effects catalog fs rows, stdlib-api `files`/`crypto`.

## 2026-10-10 Physics review fixes, engine groups, `clock.sleep` (D162)

- Review findings (all 16): `Command::apply` is fallible (`engine::Apply`), failures are journaled (`JournalEntry::error`, `failed_commands`, `COMMAND` event `b = 1`) — no `.expect()` in command closures; `set_dirichlet`/`set_source`/`set_coupling` landing before a timed create is a `ValueError` at the call (`physics.rs` `create_id`/`check_set`); particle keyframes refresh on mutation and always carry the live meta; `Pool::run` catches partition panics, completes the barrier and re-raises on the caller; zero-state networks rejected; driver chunks are wall-bounded sub-chunks (start at 1 step, ≤ 2× growth); size caps `MAX_STATE_VALUES` 2²⁷ / `MAX_PARTICLES` 2²⁴ with `check_size`; inertial post-drift forces at `t_{n+1}`; `place(temperature)` must be finite ≥ 0; radius-0 placement checks overlap; `kernel_check` skips module receivers and resolves equations per module; queued `place`/`add` validated at the call (`ParticlesMeta::check_place`); periodic placement regions test the unwrapped candidate; RNG streams `indexed(purpose, index)`; `Grid::new` checked cell product; frame encode/decode checked shape products. A stepping panic marks a runner `"failed"`.
- `crates/sema-physics/src/group.rs`: `Group` (one driver, sync intervals of `dt_sync`, `Member` trait over `Runner`s, member status `"grouped"`); runtime `physics.group(members, dt_sync=)` with `step/advance/run/pause/stop/status/observe/members`.
- Network `set_input`/`set_state` reuse `units={}`/`state_units` for Quantities. `clock.sleep(duration)` (effect `clock.sleep`, benign); consecutive `clock.read` effects are journaled once. `http.serve` reports the bound address after flushing stdout (it already listened before the line; the showcase's own `print` precedes the bind).
- Tests: `crates/sema-physics/tests/review_fixes.rs` (13) + `particles.rs` `rng_streams_are_disjoint`; `crates/sema-runtime/tests/physics_module.rs` (+6); `crates/sema-cli/tests/clock_and_serve.rs` (2).

## 2026-10-10 `import physics`: B1 particles (D-9 Part B → D161)

- `crates/sema-physics/src/particles.rs`: SoA particle engine (positions, velocities for inertial dynamics, forces, unwrapped displacement, species u16, state u8, stable ids u32, motor state); periodic/sphere/slab boxes (reflecting or `U(h)` energy walls); Brownian Euler–Maruyama, Langevin BAOAB, NVE Verlet; cell list rebuilt every step (edge `max(range, (V/N)^{1/3})`); pair energies with symbolic `dU/dr` (engine-supplied `r`, `radius_a/b`, `charge_a/b`; cutoff or `"contact"`, energy shift), externals with symbolic gradients, drift kernels; Doi fuse/split/convert with random-priority conflict resolution and uniform-ball fission placement; `doi_lambda`/`doi_k_on` (Erban–Chapman Eq. 31); Markov chains (constant or kernel rates of position/membrane gap/time/inputs, membrane and site guards, immobile states), zero-order supply; motor tracks; RSA/lattice/explicit placement, add/remove; keyframe stride; particle events 256–264; observables incl. energies, temperature, momentum, MSD, counts, conservation residuals. SplitMix64 streams keyed by (seed, id, step, purpose) → bit-identical for any thread count.
- `engine.rs`: `Engine::take_events` (engine-emitted events drained every ≤256 steps and after commands), `Runner::command` returns whether it applied, `Runner::command_now` (fallible synchronous journaled command).
- Runtime: `crates/sema-runtime/src/physics/particles.rs` (`physics.particles`, `periodic`/`sphere`/`slab`, `brownian`/`langevin`/`verlet`, `doi_rate`/`doi_k_on`, 18 handle methods); `kernel_check` consumers `physics.sphere`/`physics.slab` (`wall=`) and method consumers `.pair`/`.external`/`.drift` (a callee starting with `.` matches that method on any receiver).
- Tests: `crates/sema-physics/tests/particles.rs` (11 + 2 ignored perf), `crates/sema-runtime/tests/physics_particles.rs` + fixture `tests/fixtures/particles`. Measured (M3 Max, release): WCA BD φ = 0.2 — 907 steps/s at 2×10⁴, 503–562 at 3×10⁴ (target ≥ 300); 10⁴ granules + 100 tracks + Markov at dt = 10 ms: 1527 steps/s.

## 2026-10-10 `import physics`: B2 networks + B3 fields (D-9 Part B → D160)

- New crate `crates/sema-physics`: `engine.rs` (`Runner`: step/advance, background `run(rate)` driver, pause/stop, double-buffered publish, queued commands with `at=` and a journal, events), `frame.rs` (binary frame v1 + `SEPM` bundle + reference decoders), `network.rs` (B2: Heun/RK4, per-cell params, CSR gap-junction coupling, output kernels + integrals), `field.rs` (B3: flux-form FTCS, stability error, Dirichlet, sources, sample/slice/downsampled export, conservation ledger), `pool.rs` (persistent lock-step worker pool, `SEMA_PHYSICS_THREADS`).
- Runtime: `Value::Bytes` (`len`, `+`, `==`) and `Value::Physics` handles; `physics.rs` boundary (Quantity dimension checks, kernel compile via `equation_kernel`, typed errors `PhysicsError`/`StabilityError`); `physics.network` kernel consumer in `kernel_check.rs`; `http.serve` sends `bytes` bodies verbatim; `std.web.raw`. Dev profile builds `sema-physics` at opt-level 3.
- Tests: `crates/sema-physics/tests/{iom2,islet,frames_fields}.rs` (IOM2 + CWS08 in `tests/fixtures/iom2.sema` vs science-spec §4.6; islet synchrony; ignored 1200-cell wave/perf), `crates/sema-runtime/tests/physics_module.rs` + fixture project `tests/fixtures/physics`. Measured: period 387.4 s, mean ISI 257 ms, Ca 0.060–0.198 µM; 1200 cells 4.5× real time (8 workers), wave 235 µm/s at g = 30 ± 20 pS (spec 40–150, calibration open); FTCS mass 2.8×10⁻¹⁵.
- Open: B1 particles; fitting g to the 69 µm/s wave on the contact-graph geometry.

## 2026-10-10 D-1..D-8 review fixes (37 findings; D148–D158 amended in place)

- Panics removed: quantity `min/max` mixed operands (typed error), dimension exponents bounded ±64 (`units::MAX_EXPONENT`, ResourceLimit; checked display), budget folder checked `neg`/`div_euclid`/`rem_euclid`, bodiless `solve` (ClauseError, no debug_assert).
- Budgets: enforced spend in private counters (writing a live `Usage` field is a TypeError); `spawn` captures the spawner's effect row + budget frames; budgets/`by` validated on impl/trait methods and nested defs; budget names must be immutable module constants (shadowing/mut/imports refused at check, load, run); `by X` resolves in module scope (imports, `models.<cap>` = built-in or `[models]` key) at check, load and run, static agents journal model identity; silver cap demands keyed by resolved callee; `Budget(...)` rejects unknown/retired fields; deterministic fill clamped/refused under a token cap; one token counter.
- Clauses: policy rows = effect paths (+ string scopes), only `except=`; supervise/restart/fallback/heal/scope/solve shapes closed; `use template` renders into the simulate prompt, `use context/tools` shapes checked; monitor/subscriber `on` targets resolved; monitor capture collisions are static errors; REPL snippets + live patches run the clause/budget passes; vocabularies derived from `Directive::ALL`.
- Resolver: `ERROR_KINDS` (errors.rs) / `BUILTIN_TYPES` (builtin_types.rs) registries with source-scan drift tests; expect handler state excludes the body exit; `solve all:` binds `solutions`; `service … at endpoints.*` symbolic; single-file impl on imported struct; qualified `x is m.T`; decorator args (symbolic `@assure/@inject/@provides` excepted), nested-def rebinding, equation `:=`; nested loops polynomial; `pub X +=` / `pub mut` / declaration-binding collisions rejected.
- Units: exact CODATA R/F/ħ, sr lm lx Bq Gy Sv kat, quantity `==` across dimensions is a DimensionError, `sorted` on quantities, `duration`/multi-arg math DimensionError, `sema doc` renders `pub` bindings. tree-sitter `pub_binding` (+ stdlib in parse-examples); docs snippets, RUNTIME.md worker block, pilot/ migrated.


## 2026-10-10 Native equation kernels (D-9 Part A → D159)

- f64 lane (`sema-math/src/native.rs`, `eval.rs`): all-`f64`/`Vec[f64]` signatures evaluate IEEE (nearest-f64 literals, IEEE `/`, unchecked scientific/atan2/hypot/min/max/floor/ceil/round/trunc); shared fn pointers (`F64_POW` …); `KernelProvider` seam; `ode`/`dae` direct native path, `orbit`/`Fix`/`nonlinear_program` via `apply_callback`; integral-f64 `max_steps`; `MathError::KernelError`.
- `diff(eq, "x")` (`sema-math/src/derive.rs`): AST→`Sym`→`Sym::diff`→equation.
- New crate `crates/sema-kernel`: fragment checker/lowering (`lower.rs`, typed `KernelError` with construct + span), IR (`ir.rs`, hash-consed DAG, semantic SHA-256), Cranelift JIT (`jit.rs`, trampolines call the interpreter's fn pointers), IR interpreter (`interp.rs`), API `Kernel`/`ScalarFn`/`RhsFn`/`derive`/`check`/`NativeKernels`.
- Runtime: equation calls dispatch to cached kernels (`math_bridge.rs`), derived equations cross as `Value::Equation`, `math.kernel(eq)` (registry row), `sema check` kernel-consumer hook (`kernel_check.rs`, `register_kernel_consumer`).
- Tests: `crates/sema-kernel/tests/kernels.rs` (9 + ignored bench). Measured: LJ 23 ns, Debye–Hückel 4 ns, HH 7 ns, 20-state RHS 320 ns per call (69–452× vs interpreted); `ode` 16× insulin RHS, 50× 20-state, 52× stiff 20-state.

## 2026-10-10 Units of measure (D-8 → D154–D158)

- D154 unit table (`sema-syntax/src/units.rs`): SI base + derived units, `L M Da eV cal bar min h day angstrom/Å atm`, the 2022 SI prefixes (`u`/`µ`/`μ` micro), exact-symbol-first then unique prefix+unit disambiguation (exhaustive prefix × unit test; `m`/`M`/`mM`/`Mm`/`ms`/`mS`/`min`/`mol`/`cd`/`Pa`/`h` pinned), unit-expression parser (`* · space / ^int ()`), readable dimension names, CODATA 2018 `CONSTANTS`. Lexer literals `2.5nm 310K 5mM 1.2kDa 30pS 1e-10m 2m^2 1s^-1 3µM 1.5Å`; `degC` rejected with the `celsius()` fix-it.
- D155 runtime (`domains.rs` `QuantityVal` = SI value + display unit): dimension-checked `+ - <`, integral rational powers, `math.sqrt`, quantity `sum/mean/min/max`, transcendental functions need plain numbers, dimensionless collapse (also for constructors), `.to(u)` returns a quantity (`.value_in(u)` the float), `.unit`, `.to_celsius()`; coherent SI display (`J/(K*mol)`, `m^2/s`, rates `1/s`); JSON codec `{value, unit}` lossless.
- D156 `Quantity[<unit expr>]` annotations (parser + resolve), static dimension inference/errors in `typecheck.rs` (`StaticType::Quantity(Option<Dims>)`, cross-module typed imports via `check.rs`), runtime `DimensionError` at parameter/return/struct-field boundaries (`interop::coerce_quantity`, `construct.rs`).
- D157 equations take plain numbers: quantity args / block variables are `DimensionError` with the `.value_in(u)` fix-it (`math_bridge.rs`).
- D158 `pub NAME = expr` module bindings (parser, `visibility::ModuleSurface.bindings`, loader pass 3 in import order); `std.units` (constants, `kT`, `celsius`) replaces the deleted `std.quantities` (pilot migrated); `physical_constant` reads the one constant table (names `c_light`, `k_B`, …).
- Tests: `sema-syntax` units (12), `sema-core` lexer, `sema-runtime/tests/units_runtime.rs` (9), `units_static.rs` (14), `sema-lsp/tests/units_hover.rs`, tree-sitter `test/corpus/units.txt`. Docs: LANGUAGE §5.55/§5.18/§6/§8, SYNTAX §28a, SCIENTIFIC-COMPUTING units row, docs-site `/language/quantities/` + cheat sheet. Bio example (pinned digests) intentionally untouched.

## 2026-10-10 Clause honesty follow-up + honest `parallel` (D-5/D-6 → D152 follow-up, D153)

- D152 follow-up (`sema-runtime/src/clauses.rs`, check errors + load `ClauseError`): subscriber `handle e !{row}:` keeps `!{}` and scoped entries; keyword-argument effect scopes (`fs.write(path="x")`) are parse errors; `emit` fills event field defaults and checks field `where` refinements (`ContractViolation`); module/decorator policies pushed before parameter binding (defaults, `@inject`, user-decorated callables); `ported def … from` bodies validated; `role`/`text` template-only; `on`/`handle` rejected in executable bodies; `validate e:` bodies walked; monitor capture resolves bare struct-field names at any depth with the `MonitorError` collision rule; directive lines in `struct`/`enum`/`impl` bodies rejected (`trait` reads only `law`); `solve:` holds only `var`/`constraint`, `heal:` only `require`/`rollout`; `supervise`-line kwargs rejected; context `slot … role <r>` rejected.
- D153 `parallel`: sequential in input order; real concurrency only for `parallel [agent(x) for x in xs]` (`[scheduler] max_agent_parallel`); `ordered`/`unordered`/`stable`, `limit n`, `chunk n` satisfied by construction (positive ints); `on_error fail_fast|collect|skip`; `by <profile>` parse error; `worker` suites rejected.
- Regression tests: `crates/sema-runtime/tests/clause_honesty.rs`. Docs: LANGUAGE §3.6 (directive errors + overloaded words `on`/`test`/`budget`), §5.3/5.5/5.8/5.9/5.11/5.14–5.17/5.19/5.51, §8 D152 row; SYNTAX.md examples + grammar excerpt.

## 2026-10-10 Budgets, quantity literals, `by` resolution (D-2/D-3/D-4 → D149–D151)

- D149 quantity literals: `sema-syntax/src/units.rs` is the one unit table (lexer suffixes, `Quantity(...)`, conversion, display; sema-math reads it); lexer `Tok::Quantity`/`Lit::Quantity` (`250ms` ≡ `Quantity(250, "ms")`), dimension-checked arithmetic (`DimensionError`), dimensionless collapse, `.to()/.value_in()`, canonical printing, `Quantity`/`duration` annotations; dead `Value::Duration` removed. Duration clauses: `budget time=`, service `time=` (was `deadline=`), `restart`/`heal` `window=` (now enforced sliding windows), bridge `timeout 5s` (was `timeout_ms`).
- D150 budgets: schema `sema-syntax/src/budget.rs`, validator + accounting `sema-runtime/src/budget.rs` (check + load), frames charge/pre-flight model calls (clamped `max_tokens`), agent calls, spawns, and `time` (effect ops); `BudgetExceeded{dimension, limit, spent}` at the call site; nested circuits enforce every key; durable runs persist `budget_spent`; isolated parallel fan-out reserves per-member shares; one token unit (`count_tokens`: real tokenizer under `real-model`, else ceil(bytes/4)); `std.agents.Budget` replaces `AgentSpec.model_calls/tokens` and `AgentEnvelope.max_*`; `heal attempts=`; silver gate by AST/call-graph consumption (`budget::consumption`), no `text.contains("spawn ")`. Hidden defaults removed (circuit agents=1/spawn_depth=0, 8-step agent loop, simulate 512 → own `tokens`).
- D151 `by`: check resolves to a declared `model` or `models.<cap>` (with suggestion); runtime `ModelBindingError`; model identity kwargs kept on `ModelVal.identity` and journaled; `by` before/after the effect row; circuit `by` is a parse error.
- Regression tests: `crates/sema-runtime/tests/budgets.rs` (19). Corpus, stdlib, docs-site pages + playground, SYNTAX.md, grammar/tree-sitter/VS Code/LSP migrated.

## 2026-10-10 Checker soundness D-1 (D148) — IN PROGRESS (checker + syntax landed; corpus migration and full-suite reconciliation running)

- `crates/sema-runtime/src/resolve.rs`: static name resolution in `sema check` — undefined names, unknown annotation types, immutable rebinding (runtime `Env::bind` rule, flow-sensitive incl. loop back edges), all with spans and "did you mean"; `typecheck.rs`: attribute typos on receivers of known struct/enum type; declared types shadow same-named native builtins.
- `print` demands `observe.record` (check + run, one table in `effect_demand.rs`); omitted rows run bounded by the caller's row (`calls.rs::frame_row`) instead of as `!{}`.
- Unknown op on a built-in effect namespace is an error with suggestion; single-file `check` runs the project pipeline; `assert` is a parse error; augmented assignment `+= -= *= /= //= %=` (EBNF, tree-sitter, VS Code, LANGUAGE §3.8/§6).
- Regression tests: `check::tests` (11 new), `tests/silent_no_ops.rs`, `sema-core/tests/assignment_syntax.rs`, `sema-cli/tests/assert_rejected.rs`.

## 2026-07-13 Production-readiness slices (D83–D147 + observation-v1) — IN PROGRESS (bounded Unix journal lifecycle green; performance/platform/signing gates open)
- NATIVE INFERENCE REQUEST PRIMITIVES (2026-08-14): `std.inference` now supplies Sema-written `SamplingOptions`, `GenerationLimits`, `InferenceTask`, bounded validators, deterministic sampling defaults, task rendering, outer-fence normalization, and required-fragment checks. The standalone `sema-infer` runtime imports the module and uses it for coding, deterministic-simulation, and grounded-writing workflows instead of duplicating those policies in Rust. The assurance loader now preserves the runtime's unique-stem aliases for nested physical module IDs; the regression, all 15 assurance-engine tests, and all 23 loader-confinement tests pass. Embedded registry tests pass 4/4, stdlib visibility tests pass 16/16, and the consumer passes `sema check`, silver assurance (11/11 tests + two 64-case agent properties), and a strict three-workflow real-model run. Grammar drift and the 721-row scientific ledger are clean. The full workspace test run reached the environment-gated Quarks parity binary and failed its two upstream-required cases because `QUARKS_UPSTREAM_DIR` is unset; the pre-existing general conformance ledger also has a stale `service.checker` anchor.
- EXTERNAL AUTHENTICATED JOURNAL ANCHOR + RECOVERABLE RETENTION (D147, bounded Unix MVP, 2026-07-13): `sema debug anchor` revalidates a sealed terminal run and publishes one deterministic create-only HMAC-SHA-256 record into an owner-only operator directory outside the project; existing records are accepted only after exact schema, payload, key-id, and MAC verification. `sema debug lifecycle` is dry-run by default and serializes `--apply`/recovery under a store lock. Active `.writer.lock` leases retain live runs; expired anchored runs and aged unanchored orphans move atomically into an authenticated two-stage quarantine; `recover` verifies before restore; purge waits for the bounded recovery grace. Key/record/run/tree/depth/time/arithmetic bounds fail closed. Purge preflights the full bounded snapshot, then opens/unlinks descriptor-relative with no-follow semantics, rejects cross-device or changed `(device,inode)` directories, removes leaf symlinks without following them, and aborts on concurrent unlisted entries. Six focused lifecycle/security tests pass; runtime and CLI checks, real anchor/idempotence/preview smoke, formatting, and the parent security audit (0 critical, 1 established trust-model warning, 1 informational finding) are green. This does not claim asymmetric signing, trusted time, non-repudiation, WORM storage, automatic scheduling, qualified key custody, Windows semantics, or multi-platform release evidence.
- PINNED BROAD EXTERNAL CAS PRODUCER (D146, partial/non-shipping, 2026-07-13): `import cas` now exposes 19 registry-backed operations across simplification, expansion/collection/factorization/cancellation, differentiation/integration/limits/series, solving/substitution, rational decomposition, Fourier/Laplace transforms, and finite symbolic sums/products through one warm pinned CPython 3.12.12 / SymPy 1.14.0 worker. A deliberately small non-evaluating AST grammar rejects Python execution forms, attributes, subscripts, arbitrary names, malformed input, oversized literals/trees, and unsupported syntax before SymPy construction. `proc.run` authorization precedes worker startup; request/response/stderr/deadline/process-group-RSS/session-call ceilings fail typed. Immutable `CasResult` values carry canonical/output/LaTeX/free-symbol data, producer/version/input digest, and `verified = false`; they have no implicit truth and cannot be mutated or promoted into Lean/SMT proof evidence. Runtime/static/reflected-doc/LSP surfaces share the registry; tree and VM success/error parity, worker persistence and timeout/RSS boundaries, static arity/type/effect failures, docs, and completion gates are green. This is useful broad symbolic-production breadth, not the broad-CAS production profile: domain/assumption fidelity, independent result contracts/certificates, operation-exclusive comparators/benchmarks, and supported-platform evidence remain open.
- PUBLIC BOUNDED SMT DECISION ADAPTER (D145, partial/non-shipping, 2026-07-13): `import smt` now exposes registry-backed `smt.solve(claim, logic)` and `smt.check` for complete equation-expression claims in exact bounded QF_LIA/QF_LRA. Both calls require `proc.run`; claim/logic validation and configured-path derivation precede the resource gate, and solver resolution/process work follow it. Exact rational counterexample replay may return typed `Disproved`; external `unsat` remains digest-bound `UnverifiedUnsat`, with `accepted = verified = false` and no fabricated proof reference/object; unavailable/failed solvers remain typed `Unknown`. Runtime dispatch, static arity/type/effect checks, reflected docs, and LSP completion share the native registry. The public tree/VM integration passes 2/2 across both member spellings, the pinned Z3 producer/checker gate passes 12/12, registry dispatch 7/7, focused parser/checker/docs/LSP checks 1/1 each, and the scientific ledger validates 33 families / 528 operations / 716 spelling rows. Proof objects/cores, nonlinear and quantified theories, independent unsat replay, benchmarks, and platform qualification remain open.
- NATIVE REGISTRY/CHECKER PARITY AND SUPPORTED MEMO FORK REPLAY (2026-07-13): registry consistency now permits legitimate zero-argument functions while keeping constants non-callable, and `einsum` metadata names all three bounded positional slots. Static `QQ`/`Rational`/`rational` checking now requires both two-argument operands to be integer-compatible, matching the interpreter instead of accepting floats. Parallel memo replay coverage uses the supported checkpoint-fork path from the last completed checkpoint, proves zero transport-input re-encoding, and preserves the fail-closed terminal-run resume prohibition. Native-registry 22/22, typechecker 35/35, and full runtime-library 410/410 tests pass.
- STATEMENT-ROLE SQL AUTHORITY AND STATIC/RUNTIME SCOPE PARITY (D144, partial production-readiness, 2026-07-13): database authorization now derives `db.write` targets and `db.read` sources from the SQL statement instead of trusting `db.query`/`db.exec`; providers receive the statement only after these role-specific resource checks. Known unresolved reads or DDL keep their real role, unclassifiable statements require both, and scoped resources fail closed. Static parent→child filesystem effects now use the runtime segment matcher, so `fs.read("**")` consistently admits root `"."` without admitting adjacent prefixes. Four focused scope/role checks, strict allow/deny smokes, 21 resource integrations, and 13 native compatibility checks are green.
- RESOURCE-BOUND FILESYSTEM AND DATABASE POLICIES (D143, partial production-readiness, 2026-07-13): every project-file operation now passes a normalized, symlink-resolved project-relative resource through the existing scoped effect/policy checker before I/O. Exact segments plus whole-segment `*`/`**` implement the documented `data/**` grants without adjacent-prefix matches; `fs.*`, `path.exists`, `io`, and file-backed CSV/JSON/YAML routes share the gate. Copy requires source `fs.read` plus destination `fs.write`; move/rename check both write names before mutation. Database scopes now denote exact physical table identifiers. A conservative bounded tokenizer derives direct/FROM/JOIN resources before built-in SQLite or `@provides("db")`; ambiguous SQL stays available unscoped but fails closed under any scoped row/allow/forbid. The finops example now names `ledger_entries` instead of an unenforced logical alias. Scope/SQL unit checks pass 2/2, all resource-scope integration checks pass 21/21, and native fs/SQLite/provider compatibility passes 13/13. Uniform OS worker confinement and external journal anchoring remain open.
- RESULT-AWARE `expect` CHECKING AND BOUNDED DICTIONARY ASSURANCE (2026-07-13): the static checker now binds `expect value = result_expr:` to the `Result` success payload, matching the existing interpreter instead of leaking `Result[T, E]` into the success arm. Silver/Gold property generation now supports bounded generic dictionaries over runtime-hashable generated key domains, fails unsupported key domains amber before execution, and constructively satisfies direct parameter-membership preconditions such as `key in values` without weakening runtime `require` checks. The focused checker regression passes 1/1 and dictionary/unsupported-domain assurance regressions pass 2/2. Finops now adds exact control-kernel, fail-closed supervision, and entrypoint-preflight mutation oracles; clean check, strict run, 14/14 tests, 7/7 properties, and Gold mutation adequacy at 59/67 (88%) pass.
- BOUNDED PURE TABLE CONSTRAINTS (D142, partial, 2026-07-13): equation-only `csp(domains, relations, max_solutions)`, `solve_constraints(...)`, and `sat(domains, relations)` now solve explicit finite exact-integer domains against pure extensional `[variable_indices, allowed_tuples]` relations. No arbitrary Sema callback or effect executes in the search loop. Preflight caps 12 variables, 256 values per domain, 256 relations, 100,000 allowed tuples, 1,000,000 assignments, 20,000,000 relation cells, and 4,096 exact output models; model ceilings fail typed rather than returning prefixes. Domains and relation tables canonicalize deterministically, model enumeration is complete and lexicographic, and a false `sat` verdict follows exhaustive bounded enumeration. Four kernel tests and two tree/VM parity/error tests pass; metadata-driven checking, registry completeness, reflected docs, LSP completion, strict example execution, and 21/21 Silver example assurance are green. The fail-closed scientific ledger validates at 33 families, 527 operation rows, and 715 spelling rows (377 partial, 338 planned), with 311 operations represented in the proposed profile. The three promoted rows remain partial/non-shipping: symbolic predicates, general SAT/SMT theories, models/cores/proof certificates, incremental/optimized solving, independent comparison, operation-exclusive benchmarks, and platform qualification remain open.
- BOUNDED FINITE CATEGORIES AND SIMPLY TYPED LAMBDA CALCULUS (D141, partial, 2026-07-13): equation-only `category_validate`, `category_compose`, `category_hom`, `category_isomorphisms`, `functor_validate`, and `natural_transformation_validate` exhaustively check explicit finite composition tables, endpoint/identity/associativity laws, functor preservation, component typing, and naturality for at most 64 objects and 128 morphisms. Tagged de Bruijn STLC values cover Unit/Bool/Nat, functions, products, sums, inference/checking, and closed capture-avoiding normalization/definitional equality under depth/node/context/reduction/output ceilings. Ill-typed and open public normalization fails typed rather than reducing syntactically. Kernel tests pass 4/4; tree/VM result, false-law, typed-error, and arity parity pass 3/3; registry/checker/reflected-doc/LSP coverage is green. The fail-closed scientific ledger now validates at 33 families, 527 operation rows, and 715 spelling rows (362 partial, 353 planned). The 10 canonical rows remain partial/non-shipping: general/universal/higher categories, monads, polymorphism/recursion/dependent types, proof terms/certificates, independent mechanized comparison, operation-exclusive benchmarks, and platform qualification remain open.
- BOUNDED DISCRETE MATHEMATICS AND GRAPH ALGORITHMS (D140, partial, 2026-07-13): equation-only `finite_difference`, `recurrence`, `combinations`, `permutations`, `integer_partitions`, `stirling_numbers`, `mobius_inversion`, `shortest_path`, `connected_components`, `max_flow`, `matching`, `coloring`, `graph_laplacian`, and callback-backed `orbit` now execute through bounded exact-integer or dense-real kernels. Exact enumeration and recurrence work use explicit output/bit/work ceilings; graph routes validate dimensions, symmetry, loops, weights, vertices, reachability, and residual work; coloring makes no minimum-color claim. Tree/VM result re-entry and typed-failure parity pass 3/3; registry completeness, metadata-driven checking, reflected docs, and LSP completion gates pass; 36 focused kernel cases pass; and one pinned NumPy 2.4.6/SciPy 1.17.1 oracle checks 32 independent outcomes with zero divergence. At the D140 landing point, the fail-closed scientific ledger validated 32 families, 517 operation rows, and 705 spelling rows (352 partial, 353 planned); the 14 promoted canonical spellings remain non-shipping while operation-exclusive benchmarks and platform evidence are open.
- BOUNDED GEOMETRY, SPHERE MANIFOLDS, AND SIMPLICIAL TOPOLOGY (D139, partial, 2026-07-13): equation-only `distance`/`d`, `angle`, sampled round-sphere `geodesic`, affine `coordinate_transform`, callback-backed `field.gradient`/`divergence`/`div`/`curl`/`laplacian`, planar `convex_hull`/`conv`, bounded-rank `affine_hull`, round-sphere project/tangent/exp/log/distance, and exact finite simplicial `betti_numbers`/`euler_characteristic`/`simplicial_topology` now execute through bounded kernels. The implementation preflights dimensions, points, simplices, closure, callback evaluation, finiteness, and work; rejects degenerate/non-manifold inputs typed; preserves tree/VM value re-entry; and reports no proof claim. Kernel tests pass 6/6, runtime parity/error tests pass 3/3, registry/checker/reflected-doc/LSP tests are green, and a pinned NumPy 2.4.6/SciPy 1.17.1 comparator passes 32 deterministic cases / 1,277 scalar outcomes with zero divergence. At the D139 landing point, the scientific ledger validated 32 required families, 472 canonical required operations, and 704 spelling rows (338 partial, 366 planned, zero shipping); D140 above records the current denominator. General differential geometry, symbolic/manifold topology, arbitrary complexes, optimization/integration, wider domains, benchmarks, and multi-platform qualification remain open.
- BOUNDED DIFFERENTIAL EQUATIONS (D138, partial, 2026-07-13): generic equation-only `ode(...)` now selects either adaptive Dormand–Prince `"rk45"` or implicit `"backward_euler"`; residual-form `dae(...)` provides a bounded index-1 backward-Euler slice; and `poisson`, `heat_equation`, and `wave_equation` provide uniform-grid dense-real one-dimensional Dirichlet kernels using centered differences, Crank–Nicolson, and CFL-gated leapfrog. All paths preflight finite inputs plus dimension/point/step/work ceilings, fail typed on callback/domain/resource/nonlinear/linear/CFL errors, and return `Approx` residual/method/work evidence without a proof claim. Five focused kernel checks pass; tree/VM success, result re-entry, conservative method evidence, and typed failure parity pass 3/3; registry/checker/reflected-doc/LSP coverage is green; and a pinned NumPy 2.4.6/SciPy 1.17.1 comparator passes 80 deterministic cases / 768 scalar outcomes with zero divergence. Check, strict run, and Silver assurance pass. At the D138 landing point, scientific conformance validated at 508 operations / 696 spellings (314 partial, 382 planned); D139 above records the current ledger. The four promoted DAE/PDE spelling rows plus the newly supported `ode` method remain partial/non-shipping and out of the proposed release profile pending general stiffness switching, DAE index reduction, arbitrary meshes/boundaries and higher dimensions, events/sensitivities, sparse/wider domains, qualification, benchmarks, and platforms.

- BOUNDED MATHEMATICAL PROGRAMMING (D137, partial, 2026-07-13): equation-only `quadratic_program`/`qp`, `nonlinear_program`/`nlp`, and `mixed_integer_program`/`mip` now share a typed `OptimizationResult` with status, incumbent, objective, primal/optimality residuals, bound, absolute/relative gap, iterations, nodes, method, and proof scope. Dense-real SPD QP uses deterministic active-set enumeration and emits `Optimal`/`global-convex` only after feasibility and KKT checks; finite-box NLP uses projected finite-difference descent and emits only `LocallyOptimal`/`local-first-order`; bounded standard-form MILP uses deterministic LP branch-and-bound and emits `Optimal` only after tree exhaustion, otherwise explicit node-limit/infeasible/unbounded classifications. Dimension, evaluation, active-set, simplex-cell, and branch-node ceilings preflight all routes; callback failures and nonfinite or unsupported domains fail typed. Tree/VM success, result-field re-entry, limit/classification, and typed-failure parity passes 3/3; registry examples/completeness, checker, reflected docs, and LSP completion are green; four kernel tests pass; a pinned NumPy 2.4.6/SciPy 1.17.1 comparator passes 64 deterministic cases and 640 outcomes with zero divergence. The ledger promotes only these six spellings to `partial`/non-shipping; arbitrary bounds/equalities, sparse/wider domains, stronger algorithms/certificates, modeling APIs, benchmarks, platforms, and production qualification remain open.

- BOUNDED STATISTICAL INFERENCE (D136, partial, 2026-07-13): equation-only `linear_regression`, `pearson_test`, average-tie `spearman_test`, one-sample/Welch-independent/paired t tests, Pearson chi-square goodness-of-fit, one-way ANOVA, continuity/tie-corrected asymptotic Mann-Whitney U, and one-sample Normal KS now share deterministic finite-real kernels. Ordinary inputs cap at 1,000,000 observations, sort-based procedures at 100,000; compensated moments, bounded incomplete-beta/gamma fractions, and the bounded KS series reject degeneracy, nonfinite arithmetic, invalid domains, shape mismatches, and exhausted work typed. Results re-enter ordinary code as indexable tensors. Tree/VM success, indexing, arity preflight, and typed-failure parity passes 3/3; registry/checker/reflected-doc/LSP tests pass; four kernel tests pass; and a pinned NumPy 2.4.6/SciPy 1.17.1 comparator passes 128 deterministic cases and 3,840 scalar outcomes with zero divergence. The schema-v1 ledger validates at 30 families / 508 operations / 695 spellings; the slice remains `partial`/non-shipping pending broad regression/test objects and semantics, exact small-sample rank distributions, uncertainty/confidence APIs, tensor/batch/axis/missing-data support, benchmarks, platform qualification, and production evidence.


- BOUNDED DISTRIBUTION SAMPLING + INFERENCE (D135, partial, 2026-07-13): equation-only Normal, Bernoulli, Uniform, Exponential, and Poisson surfaces now expose explicit-seed replayable sampling, analytic moments, bounded MLE fits, compensated log-likelihoods, and the applicable PMF/PDF/CDF/strict-interior PPF operations. SplitMix64 is local and versioned; Normal uses Box-Muller and Poisson a preflighted bounded Knuth loop. Counts/flat samples cap at 1,000,000, Poisson rates at 64, discrete observations stay exact, all parameters/results are finite, and invalid support/domain/resource cases fail typed. Tree/VM success/re-entry/typed-failure parity passes 3/3; registry/checker/reflected-doc/LSP coverage is green; four kernel tests pass; a pinned NumPy 2.4.6/SciPy 1.17.1 comparator passes 64 deterministic cases and 3,008 non-sampling scalar outcomes with zero divergence. The schema-v1 ledger validates at 30 families / 498 operations / 685 spellings (294 partial, 391 planned). No shipping promotion: distribution objects/defaults, tensor/batch/symbolic/AD/reparameterized sampling, broader families, uncertainty/tests/regression, statistical qualification, benchmarks, and platforms remain open.

- BOUNDED FINITE TRANSFORMS (D133, partial, 2026-07-13): equation `dft`/`DFT`, radix-2-or-checked-direct `fft`/`FFT`, normalized `ifft`/`IFFT`, full conjugating `autocorrelation`, periodic-Hann complete-frame `stft`/`STFT`, orthonormal multilevel Haar `wavelet`, real-input analytic `hilbert_transform`, and finite rank-2 `radon_transform` now share explicit shape, finiteness, allocation, point/work/angle bounds. Real/complex outputs re-enter runtime code as indexable tensors; registry metadata drives arity/domain checking, reflected docs, and LSP completion; tree/VM success and typed-failure parity passes 3/3. Five kernel tests pass, and a pinned NumPy 2.4.6/SciPy 1.17.1 comparator passes 128 deterministic cases and 32,123 scalar outcomes across DFT/FFT/IFFT/autocorrelation/STFT/Haar/Hilbert with zero divergences. Radon has mass/shape invariants and tree/VM evidence but deliberately no external-oracle claim. The scientific ledger validates at 30 families / 466 operations / 653 spellings (262 partial, 391 planned); axis/convention variants, sparse/device/symbolic/AD/unit semantics, inverse wavelets, Laplace/Z transforms, a qualified Radon comparator, benchmarks, and platforms remain open.
- BOUNDED SCIENTIFIC CALCULUS + CERTIFIED REWRITE (D132, partial, 2026-07-13): the exact equation surface now covers affine-elementary antiderivatives (`exp`/`sin`/`cos`/`sinh`/`cosh`/`ln`/`sqrt`/reciprocal), continuous finite-point substitution limits, order-12 derivative-generated `series`/`taylor`, the public `partial` alias, and bounded inclusive `symbolic.sum`/`symbolic.product` folds. Every route preserves source definedness, exact-scalar/expansion/work ceilings, arity-before-evaluation, and typed unsupported/resource outcomes. `rewrite(lhs, rhs)` now produces a bounded `ZZ` polynomial identity certificate and returns `Proved` only after the independent checker replays the original claim. Tree/VM acceptance is 7/7, registry examples are 7/7, and the scientific conformance validator is green at 30 families / 466 operations / 653 spelling rows (250 partial, 403 planned). The ledger remains non-shipping: broad CAS, external oracle/comparator replay for the new forms, benchmarks, and platform qualification remain open.
- BOUNDED MULTIVARIATE POLYNOMIAL CAS (D131, partial, 2026-07-14): equation `normalize`, `collect`, multivariate-coefficient `resultant`, reduced lexicographic `groebner`, `normal_form`, and definedness-reporting `assumptions` now share one exact `QQ` polynomial ring. The implementation rejects approximate/transcendental coefficients typed and preflights 8 variables, degree 64, 4,096 terms, 16 generators, 32 basis elements, 2,048 Buchberger pairs, 32,768 reduction steps, and dimension-12 Sylvester resultants. Resultants use a division-free subset determinant over polynomial coefficients; Gröbner outputs are monic/reduced under explicit caller variable order. Tree/VM parity and typed failures pass 6/6 in `equation_calculus`; registry examples/checker/docs/LSP metadata pass 7/7; schema-v1 scientific conformance is valid at 466 operations / 653 spellings. The row remains non-shipping partial: alternate monomial orders, modular/subresultant algorithms, proof certificates, broad implication-aware assumption contexts, external SymPy replay, performance qualification, and platform evidence remain open.
- CERTIFIED TOTALITY ON THE EXACT FRAGMENT (D129, 2026-07-13): user-directed follow-through on the Koka effect-theory review — Sema's `!{}` is the `pure` analogue (no capability ops; divergence and typed errors remain), and the missing `total` tier is now a checked claim. NO new keyword (user design call, confirmed against the modifier-zoo/editor-ripple cost): `ensure total` in the signature preamble joins `ensure semantics(...)` as the second INTERPRETED contract clause, claiming "terminates and yields a value of the return type on every input satisfying the `require` clauses" (`require` = domain refinement). New `crates/sema-runtime/src/totality.rs` (~900 lines + 23 unit tests): exact-typed signatures (BigInt `int`/`bool`/`str`/exact collections/recursively-exact structs+enums; floats excluded — non-finite results raise typed errors per §Numerics), explicit `!{}` row, `while` rejected, `loop until` needs `max_iters`, positive finiteness proof for `for`/comprehension iterables (literals, `range`, exact-collection params, finite-local fixpoint, total-callee collection returns), self/mutual recursion rejected (call-graph DFS), callees restricted to sibling claiming defs + module equations verified transitively against the exact math fragment (Σ/Π over finite binders, polynomial arithmetic, nonzero-literal division with exponent-safe mantissa checks; CAS constructs rejected — nonconvergence is a typed outcome) + curated builtin whitelist (len/abs/range/sum/bool/str/repr, 2-arg min/max) + fact-monotone method whitelist (append/get(k,default)/keys/values/items). Partial-primitive discharge against preamble `require` facts by NORMALIZED AST EQUALITY over never-assigned names (aliasing/mutation-sound; advisory-hardened): `//`/`%` nonzero, `**`/shifts nonnegative, sequence indexing `i >= 0` + `i < len(xs)` (negative literals via `len >= k`), dict reads `k in d`, dict WRITES total only for typed-key agreement (literal or K-typed param into `dict[K,_]`); `/` rejected even on ints (exact-rational→f64 rounding can raise). Fail-closed end to end: `sema check` (both paths) and module REGISTRATION verify identically (unprovable claim = load error; E2E-proven parity), Interp carries a module-name-keyed verified set (NOT Rc pointers — ABA-safe), a claim executing from an unverified path (REPL/patch/bridge) is a typed ContractViolation, live patches may not claim totality AND invalidate the whole module's verified status on install (a sibling's proof may depend on the patched body — E2E test), simulate/template/context/validate-position claims are hard errors, body-position claims and `total`-named bindings (params, locals, module-scope defs/imports/structs/enums/models/suites/equations) are loud check errors. `sema doc` renders the **Total** badge only after RE-RUNNING the verifier (verified vs "claimed — verification FAILS" — never intent as proof; both badges probed). Docs: LANGUAGE §3.6 "Certified totality" subsection, §5.4 "Interpreted clauses", D129 four-column row; skill updated (3 copies synced). Gates at this checkpoint: lib exit 0 (387 tests incl. 23 totality), totality_e2e 5/5 + live_patch green, dap_protocol 11/11, grammar drift in sync (no syntax change — the design's payoff), conformance + scientific validators OK. Target spec (documented, not implemented): recursion termination measures, exact QQ division under facts, float totality via interval analysis, Lean-certified escape hatches.
- EFFECT-VOCABULARY + SUPERVISE HONESTY WAVE (D127/D128, 2026-07-13): user-reported design review of effect rows and supervise/heal, ground-truthed by two audits and closed. EFFECTS (D127): rows were ALREADY open vocabulary by design (prelude.rs doc comment; `!{mysql.query}` is checker-contained at call sites, runtime-denied uncontained, policy-deniable by path — empirically proven) but undocumented and typo-unsafe: LANGUAGE §3.6 gained the 'Custom capabilities' subsection (wrapper-module pattern, policy linkage, honest laundering note: labels ≠ OS confinement — scoped instances + governance postures carry confinement), the docs-site effects catalog was rewritten as the COMPLETE canonical table (union of prelude namespaced_effect/effect_op_known + native_registry rows + check_effect_op callsites + governor capability map + canonicalization rules + enforcement column), `agent` joined loader::is_effect_path (policy examples over agent.spawn now verify), and `sema check` gained the effect-row typo lint (unknown ns one edit from a built-in warns, e.g. fss.read; unknown op on a built-in ns warns, e.g. fs.raed; distinct custom names stay clean). SUPERVISE (D128): audit truth table showed lane/enter INERT vocabulary (tree-sitter/checker/LSP-invented; absent from §6 grammar), restart window= / heal window=/scope= recorded-only, heal budget hardcoded to 1, rollout observed-only, spec 'gate builtins' (passes/replay/pre_patch_assure/failing_trace/new_obligations/monitors.conforming_after_burnin) pure fiction (NameError -> self-rejecting example), fallback value journaled+DISCARDED, and DAP verifying breakpoints on config-clause/heal-body lines that can never fire. Fixes: `heal budget=N` ENFORCED (lazy-resolved at first gauntlet attempt — kwargs are exprs, the happy path must not evaluate them; fail-closed typed HealConfigError; decision:heal verdict:attempt carries attempt/budget, verdict:applied carries attempt/of; tests/live_patch.rs 6/6 incl. budget=2 double-gauntlet + budget=0 fail-closed); lane/enter de-whitelisted (loud unrecognized-directive warnings in def bodies; lane stays legal in worker profiles, suite bodies unwalked; also removed from tree-sitter supervise rule + corpus + highlights and the LSP keyword list — enter had NO spec basis anywhere); rollout-outside-heal targeted warning (context-aware lint recursion); restart window= / heal window=/scope= 'recorded, not yet enforced' warnings (window journal-echo switched to SOURCE TEXT — recorded-only kwargs must not evaluate or swallow); single-file `sema check` now runs the directive lint too; DAP executable_lines excludes supervise config clauses + heal subtrees (verified-but-dead breakpoints eliminated; walker unit test); exec_supervise doc-comment corrected (staged-only 'never rewrites'); LANGUAGE §5.11 truth pass (runnable flagship example with REAL user-predicate gates, builtins re-labeled target-spec, ladder order restart->heal->fallback, discarded-fallback semantics) + D127/D128 rows; four shipped supervision.sema examples now use real, legible gates (NameError path eliminated; window=/scope= stripped; strict runs green); docs-site governance/supervise.md overhauled with execution-order + circuit-durability diagrams (mermaid source fences + committed static SVGs, light/dark, NO new dependency — mermaid npm install was governance-denied and deliberately avoided), enforced-vs-recorded clause table, real pasted journal, debugger-coupling truth; quick/declarations + cheat-sheet updated; skill updated (all three copies synced). Gates: check::tests 31/31 (incl. inert-vocabulary, recorded-not-enforced, typo-lint tests), dap unit 23/23, live_patch 6/6, sema-lsp suites green, tree-sitter 86/86 (fixture de-invented), grammar drift in sync, docs 113 pages, examples 19/26 check-clean + strict-runs green. CONCURRENT-LANE reds recorded, not mine: typecheck rewrite fails its own rational_constructor test, flags 7 examples with new false positives (Option auto-wrap returns, expect-bind Result unwrap vs calls.rs:2864 runtime, tensor-vs-list), and moved 2 conformance anchors (function.checker/floor.checker markers) — that lane owns the sync.
- QUICK-REFERENCE DOCS SECTION + SOLVE-LINT FIX (2026-07-13, deployed `f887749`): three new hand-authored pages under `/quick/` — Cheat Sheet (one-page anatomy/toolchain/types/strings/effects/neurosymbolic; 6 snippets check+strict-run proven), Declarations & Keywords (every top-level form, modifier, body clause, and suite directive contrasted; 10 fences + 39 table cells verified verbatim in a mirror project; honest deviations documented: `mut def` does not parse, `infix` custom-symbol call sites do not lex, bridge `symbol` is c.abi-only, supervise `enter` is vocabulary-only), and Architecture & Best Practices (corpus-grounded: layout/decomposition/naming/effect discipline/contracts/governance/agents-circuits/prompts/DI/anti-patterns; duplicate-stem and tests/-discovery loader behavior verified empirically; stdlib `!{*}` exception named honestly). Sidebar gained a Quick Reference group; the docs-site public install skill was refreshed with the project-structure guidance (mirrored to cortex `.agents`/`.claude`). Checker fix found en route: the unrecognized-directive lint recursed into `solve:` bodies without whitelisting `var`/`constraint`, false-flagging solver syntax the runtime executes (tests/solver.rs) — whitelisted + lint regression test. Clean-lane gates (worktree at pushed main + this diff only, isolating the concurrent typecheck churn): sema-runtime lib 360/360, docs build 113 pages; live verification: all three pages + served skill 200 with content probes, sidebar link present. NOTE (concurrent lane): the working tree's in-flight typecheck rewrite currently flags shipped corpus (`sema check examples/crisis-logistics` return-union error at dispatch.sema:60) — owned by that lane, not committed here.
- PLAYGROUND UX HOTFIX WAVE (2026-07-13, deployed `0119803`): three live-site bugs reported and fixed same-day. (1) Model-backed examples failed `SimulationUnavailable` because the runner's scratch project carried NO `sema.toml` — it now writes the explicit `[engine] deterministic = true` opt-in (the contract-correct hermetic posture the playground footer already promised); all 13 examples proven through the EXACT runner pipeline locally (governed `sema-playground` posture + policy snapshot) and again through the LIVE `/api/playground/run` endpoint, 13/13 ok. (2) Editor horizontal scroll didn't move the visible code: `syncScroll` wrote `scrollTop/scrollLeft` onto the inner highlight `<code>` (non-scrollable — assignments silently ignored) instead of its `<pre>` pane; fixed via `highlight.closest('pre')`, plus `wrap="off"` on the textarea and explicit `overflow:auto` so long lines always produce real horizontal overflow; proven in a headless browser (textarea scrollLeft 500 → pane scrollLeft 500, was 0). (3) First-load 404 on a hashed bundle after deploys: HTML was served with NO Cache-Control (heuristic browser caching of pages referencing content-hashed `/_astro/` assets) — nginx `location /` now sends `expires -1` → `Cache-Control: no-cache` (chosen over `add_header`, which would cancel the inherited security headers); config validated via `nginx -t` in the exact built image. Also: examples reordered to learning order (hello first, groups Language core → Neurosymbolic → Governance → Featured; block reorder verified byte-identical per-source by re-extraction) and two host-only deploy breaks fixed en route (runner image `rust:1.86`→`1.92` for pinned txm 0.1.4; docs image pins npm 11 because node:22's npm 10 rejects the npm-11-authored lock's exact @emnapi graph). Live verification: HTML `Cache-Control: no-cache`, first page example `hello`, 13/13 live runner executions incl. the D126 strings example and raw-regex typed captures.
- LSP SEMANTIC TOKENS V1 + DOCS-SITE/PLAYGROUND STRING REFRESH (2026-07-13): `sema-lsp` now advertises and answers `textDocument/semanticTokens/full` — a layout-aware single pass over the REAL lexer token stream emitting a standard LSP legend (function/struct/enum/interface/type/parameter/namespace/decorator) for declaration names (`def`/`provide`/`agent`/`circuit`/`equation`, `struct`/`enum`/`trait`, `impl` targets, suite names like `policy Gate`), signature parameters (incl. `*args`/`**kwargs`, generic brackets skipped), effect-row capability segments (`!{fs.read, …}`), and `@decorators`; soft-keyword forms bind only at line start, mirroring the parser's statement-position rule. Strings, keywords, and numbers are DELIBERATELY not emitted so the TextMate grammar's finer escape/interpolation/format-spec scopes are never flattened by a semantic override. Positions/lengths are UTF-16 code units (Sema sources carry Unicode math; a unit test pins a non-BMP/multi-byte column + length case), encoded as relative quintuples. Gates: new scripted-session integration test (legend advertised, decl/param/namespace/decorator tokens at exact positions, and an explicit no-token-inside-f-string assertion) + UTF-16 unit test + native_completion — `cargo test -p sema-lsp` green, unpiped exit 0. TOOLCHAIN.md shipping step 3 updated honestly (standard-legend v1 shipped; governance modifiers pending). The vscode-languageclient v9 client auto-negotiates the capability — no extension change; the 0.2.0 vsix was installed into the local editor (verified `sema-project.sema-language@0.2.0`) and `scripts/install.sh --offline` refreshed `~/.local/bin/sema` so the extension's default `sema.lsp.path` resolves to a binary with strings+semantic tokens. Docs-site: `language/pattern-matching.md` gained the D126 '## String literals' section (all snippets proven via scratch check/strict-run) and its regex examples use raw `\d` classes; the playground's regex example now exercises raw `\d+` typed captures and a new 13th example 'Strings & templates' (quotes, `\u00e9`/`\n` escapes, `r'\d+'`, `rf` raw template, `{price:>8.2f}`, `{{literal}}`, `re` match — pure, sandbox-safe, strict-run proven with output pinned); all 13 playground examples pass check + strict run; Shiki tokenization of the new forms verified (escape/raw/format-spec/interpolation scopes fire); `npm run generate` + `npm run build` exit 0 (110 pages; a pre-existing npm optional-dep gap `@rolldown/binding-darwin-arm64` was repaired node_modules-locally without touching manifests). DEPLOY: the live site (`sema.cortex.a2olabs.com`) builds from `sftwrk/sema@main` via `.cortex/sema-docs.app.yml` (docs + governed playground runner); origin/main is at `a7b09e2` (2 commits + the working wave behind local), so publication is gated on the repo owner's push — deploy dry-run validated, `cortex deploy --manifest .cortex/sema-docs.app.yml` to run after the push lands.
- STRING-LITERAL PARITY SLICE (D126, 2026-07-13): Python-oriented strings across the whole surface. Lexer (`sema-core/src/lexer.rs`): single and double quotes are interchangeable, including `'''…'''` triple form; ordinary single-line bodies add `\'` `\a` `\b` `\f` `\v`, `\xHH`/`\uXXXX`/`\UXXXXXXXX` (exact digit counts, Unicode-scalar-validated, surrogates rejected), and `\<newline>` line continuation — unknown escapes stay loud lex errors (`\N{name}`/octal rejected by design); new raw `r"…"` and raw-template `rf"…"`/`fr"…"` prefixes keep backslashes literal with Python's delimiter rule (backslash keeps both chars and does not terminate, so a raw string cannot end in a lone backslash); `re"…"` regex literals are now RAW — `re"^\d+$"` was previously a hard lex error ("unknown escape '\d'"), making class escapes unusable — and typed captures over raw patterns are proven in a strict-run match; prefixes stay lowercase-and-adjacent-only (uppercase lexes as ident+string, a documented divergence from Python's case-insensitive prefixes); triple-quoted bodies stay ALWAYS raw (docstrings/prompts/LaTeX keep backslashes; intentional divergence). `Tok::FStr` now carries a raw flag; `split_fstring` applies the Sema `\{`/`\}` literal-brace extension only to non-raw f-strings while `rf`/`fr` follow Python's raw-f rule (backslash literal, `{expr}` live, `{{`/`}}` literal braces); the existing `{expr:spec}` format mini-language (`[[fill]align][0][width][.precision][type]`, types f/e/d/x/X/o/b/%/s) is now documented in §5.13. Gates: new `sema-core/tests/strings.rs` 10/10 (quote parity, escape set, loud bad escapes, raw rules, rf/fr splitting incl. format specs, raw regex tokens, triple rawness, sql quote parity, prefix adjacency/case); full sema-core suite green; scratch-project E2E check+SEMA_STRICT=1 run exercising every form incl. a `re"^REF (?P<num:int>\d+)$"` match; examples 26/26 check+strict (zero corpus regression — corpus scan had confirmed 0 uses of backslash-in-re/sql or single-quote strings). LANGUAGE.md: §5.13 gained the implemented literal contract, §6 EBNF gained the STRING/prefix/escape lexical rules and `template_expr` gained rf/fr, D126 logged; grammar/sema.ebnf regenerated from §6 (drift in sync). Tree-sitter: scanner.c gained FLAG_SQUOTE + full prefix set with serialization-compatible flag bytes and lexer-mirrored raw/triple backslash semantics; grammar.js gained an `interpolation` `format_specifier` node (`{x:>8.2f}` parses; no new conflicts); highlights.scm captures interpolation holes (@string.special), embedded identifiers (@variable), braces (@punctuation.special), and format specs; new corpus/strings.sema proven against the real binary; npm test 86/86 (escape sequences are deliberately NOT separate nodes — recorded in-file, not faked). TextMate (+ byte-identical docs-site Shiki copy): single-quote variants everywhere, r/rf/fr raw scopes with NO escape scoping in raw or ANY triple body (honest to the lexer), the exact lexer escape set as constant.character.escape with other `\.` as invalid.illegal (mirrors the loud lex error), `{expr[:spec]}` holes as meta.embedded with format-spec + punctuation scopes and curated expression includes, `{{`/`}}` escapes, and sql bodies now embed `source.sql` when a SQL grammar is registered (Shiki-verified scope summary); conformance validator, extension compile, 0.2.0 vsix repackage, and the docs-site reference regenerate are green. NOTE (concurrent lane, not this slice): `lean::tests::toolchain_manifest_rejects_aliases_unsafe_modes_depth_and_size` failed on macOS in this session because its fixture writes a raw 0xff,0xfe filename that APFS rejects with EILSEQ before the assertion — the in-flight Lean manifest work owns that test; the other 357 runtime lib units pass.
- LEAN SAME-LINE COMMAND-SMUGGLING REPAIR (2026-07-13): independent adversarial review found that Lean 4.10 accepts `theorem seed : True := True.intro example : True := True.intro` as two commands while the fragment scanner only classified the physical line's first command. Because `example` declarations are not persisted as replay roots, this contradicted the named-theorem-only fragment contract. The comment/string-masked identifier gate now forbids the `example` keyword anywhere in code while preserving it inside literals/comments; unit, pre-launch confined-runner, and public tree/VM regressions cover the exact same-line exploit. Scoped rustfmt and checks are clean; Lean runtime 31/31, public adapter 6/6, and governance 39/39 pass. The root-owned immutable-toolchain qualification remains one explicit operator-only self-skip, and the public runner remains disabled.
- FULL INTERACTIVE DEBUGGER + EDITOR-SURFACE AUDIT (2026-07-13): the DAP contract is now honest and end-to-end tested. Breakpoints verify only on statement lines the stepping hook can reach — a new pure AST walker (`dap.rs::executable_lines`) classifies function/`provide`/`agent`/`circuit`/method/ordinary-`operator` body statements as debuggable, module top-level statements as load-time (unverifiable with an explicit reason), and blank/comment/`test`-body/`simulate`-body/bridge lines as inert; unparseable sources answer `source does not parse`. Client `condition`/`hitCondition`/`logMessage` fields are rejected loudly per breakpoint (`verified:false` + reason) instead of installing lying unconditional breakpoints; stepping during a load-time bootstrap pause errors instead of silently resuming wholesale. The `breakpoint [when guard]` STATEMENT is now real under an attached session (was a silent `Ok(())` even under DAP): it pauses with reason `breakpoint` at its own line, the guard must pass the same side-effect-free allowlist as debug `evaluate` (effectful/`semantics(...)` guards are typed `DebugUnsupported` — the session-budgeted semantic breakpoint stays target spec) and is decided through the checked truth boundary; without a debugger it is the documented no-op. The dap_protocol gate grew from 7 safety/framing tests to 11: a full interactive loop (verified breakpoint hit → `stackTrace`/`scopes`/`variables` (redacted) → pure `evaluate` → `stepIn`/`next`/`stepOut` at exact lines → `continue` → clean exit), `stopOnEntry` before the first statement, unverified-with-reason breakpoints, guarded `breakpoint` statement (false guard = no stop), bootstrap-step rejection, and the post-terminate drain exercised via explicit client `disconnect`; the flaky 2s `wait` liveness budget became a 30s deadline (root cause of the pre-existing `closed_protocol_stdout` parallel-load failure — the test passes in isolation and the assertion is eventual exit, not latency). Unit gates: `executable_lines` classification + loud `breakpoint_specs` rejection; sema-runtime lib 353/353, dap_protocol 11/11, examples 26/26 check + strict run, validators + grammar drift green. Editor surfaces synced to the parser ground truth: TextMate gained `is`/`is not`, a correctly-scoped `policy attach`, math `min/max/sup/inf/jacobian/hessian`/`subject to`, parallel `any/all`, supervise `enter`, and dropped stale `exists_unique`; tree-sitter `highlights.scm` gained `trait`/`loop`/`until`/`max_iters`/`is`/`jacobian`/`hessian` captures and a fix for a pre-existing impossible `(type_parameters (identifier))` pattern that had prevented the ENTIRE query file from loading; grammar.js gained `solve:`/`solve all:` (var/constraint clauses, §5.51) and supervise `enter` clause rules with zero new conflicts, a new `corpus/directives.sema` fixture proven against the real parser, npm test 85/85. LSP completion KEYWORDS extended with the missing hard/soft words (and/or/not/lambda/equation/allow/forbid/solve/…; semantic tokens remain the documented TOOLCHAIN step-3 roadmap item, not faked). The VS Code extension README was rewritten (it claimed highlight-only pending `lsp --stdio`, which ships; now documents F5 debugging, stopOnEntry, purity-gated evaluate), `npm run compile` clean, and the 0.2.0 vsix repackaged with the corrected grammar. DEBUGGING.md + LANGUAGE §5.26/§5.48 now state the evaluate purity gate, redacted summaries, breakpoint-verification semantics, and the live-under-DAP `breakpoint` statement. OPEN: `sema.lsp.path` doubles as the debug-adapter path (no dedicated setting); `a is not B` can parse as `a is (not B)` in tree-sitter (upstream-style precedence quirk, no ERROR nodes); semantic breakpoints, conditional breakpoints, `attach`, and time travel remain target spec.
- POLICY-EXAMPLE CHECK PARITY + DOCUMENTATION/SKILL AUDIT (2026-07-13): `sema check` now verifies every policy's `examples:` statically — `check.rs::policy_examples` reuses the loader's pure `parse_policy`/`verify_policy_examples` (made `pub(crate)`), runs in both `check_file` and `check_project`, and reports the identical `policy … example claims …` message `run` fails with at load, closing the gap where a self-contradictory policy passed check but could never load (two focused checker tests; `cargo test -p sema-runtime --lib` 349/349 unpiped exit 0). The finops-ledger `LedgerOps` allow-example `db.read(sql"…")` → `db.read("ledger")` — the scope-aware load verifier correctly rejected the sql-string claim against the policy's declared `db.read("ledger")` scope; examples now 26/26 `check` + `SEMA_STRICT=1 run`. LANGUAGE.md: restored the missing §5.34 (`http.serve(port, handler, host?)`, effect `net.listen`, D75/D81 body + handler contract — both D-rows previously dangled on a nonexistent header), documented the `latex` module in §5.35 (implemented + registry-reflected but absent from every docs/*.md), §5.8 now states examples are verified by `sema check` AND at load, and the stale D56 "mocks exist when unconfigured" prose now states the D74 typed-failure contract; every new spec snippet proven in a scratch project (`sema check` + strict run, latex render exact). Docs-site: nine hand-authored pages purged of pre-contract "deterministic mock fallback" and stale CLI-usage claims (usage string now includes `circuit|debug`; command tables gained both), reference mirror regenerated. The harness skill `.agents/skills/sema-language/SKILL.md` was rewritten for the current surface (circuit/debug subcommands, `infer` = GGUF generation not type inference, no-silent-mock contract, fail-closed `SEMA_*` env inventory, equations/scientific ledger pointer, all 11 stdlib modules, ledger validators in the compiler workflow) and mirrored to `.claude` + the docs-site public install copy. Conformance `actual.smt` anchor synced to the renamed smt test; both ledger validators exit 0; grammar drift in sync; dev build 0 warnings. OPEN (recorded, not silently blessed): policy allow/forbid *scopes* are runtime-enforced only for `net.connect` endpoints, skill-loading `fs.read`, staged `code.exec`, and `ffi.call` — a scoped `db.*`/ordinary-`fs.*` allow is load/check-verified but runtime-inert (path-only admit via `deny_reason`); whether to enforce those scopes or statically flag them as unenforced needs a language-owner decision (D-log candidate).
- NO SILENT MOCK FALLBACK (model-backed ops fail loud or take an explicit deterministic opt-in): the runtime no longer substitutes a deterministic engine for an absent real backend. `generate`/`generate_stream`/`generate_batch`/`chat`, agent tool-loops (`tools.run`), `code.gen`, healing suggestions, `simulate def`, and semantic judging (`semantics`/`check`/`expect`, honoring `judge=`) return typed loud errors — `ModelUnavailable`/`SimulationUnavailable`/`SemanticJudgeUnavailable` — when no `@provides` provider and no configured real model exist; multimodal audio/image compose raises `SttError`/`VisionError` rather than a labelled placeholder. The judge previously fabricated a ≥threshold verdict and silently discarded the `judge=` model; it now honors an `@provides("judge")` provider, else the explicit opt-in, else fails loud. The built-in deterministic engine (renamed `MockEngine`→`DeterministicEngine`, `mock_completion`→`deterministic_completion`, output `(deterministic) Acknowledged`) runs ONLY under `[engine] deterministic = true` (or `SEMA_DETERMINISTIC=1`) and NEVER as recovery for a configured-but-failed real/provider path (those return a typed error before the opt-in branch). `semantic.similar`/`cluster`/`dedup`, `.embedding`, and `stream.search` route through the real `embed_seam` (provider/model, else the grounded built-in hash embedder); the fabricated `sim_score` band is deleted. Grounded ops (`~=`, `embed`, jaccard affinity, extractive `stream.fold` compaction, `builtin-hash-embed`, `builtin-extractive`) keep working with no opt-in. Dead `permissive`/`extern_stub`/`__stub__` machinery removed (undefined callees were already loud NameErrors). A gap found in passing was fixed: the `assure` `Gen::Embedding` generator was a fixed 4-element placeholder and `len()` rejected `Value::Embedding` — now a real bounded width-64 generator with `Value::Embedding` added to `len`/`seq_len`/`vm_len`. Verified green via `cargo test -p sema-runtime` (full suite, all binaries incl. heavy gates) at a consistent tree snapshot; a subsequent behaviour-neutral `needless_return` cleanup is unverified only because a concurrent external `assure.rs` edit transiently does not compile (unrelated to this change). `sema run` fails loud unconfigured and succeeds under the opt-in; examples 35/35 check+run clean (14 declare the opt-in, 21 grounded/provider-covered); LANGUAGE/REAL-MODEL-VALIDATION/INSTALL/SDK docs and this ledger rewritten to the fail-loud contract; grammar in sync.
- LATEX CONSOLE RENDERING (native `latex` module, partial): pinned `txm "=0.1.4"` (exact-version Cargo pin; MIT OR Apache-2.0; empty default features pulling only logos 0.16.1, thiserror 2.0.18, unicode-width; the gate-identical pinned cargo-deny 0.19.4 licenses check exits 0) backs `latex.render(source)` — LaTeX math to multi-line Unicode with a 4,096-byte input / 64 KiB output `ResourceLimit` and typed `LatexError` carrying the renderer's message — and `latex.of(value)` — bounded LaTeX serialization of exact ints, rationals (`\frac{p}{q}`), finite floats, complex, numeric lists/tuples/rank-1/2 tensors (pmatrix, so `render∘of` composes), and equation values lowered through the real engine with a genuine Sym-AST walker; every unsupported kind fails typed, including a typed hint at today's str-exiting CAS boundary. Pure `!{}`; registered across registry/checker/prelude dispatch (tree+VM one path)/reflected docs/LSP; conformance row `module.latex` with honest gaps; scientific-domains example extended and Silver 18/18. Focused gates: lib latex 8, latex_module 6/6, native_registry 15 + 7/7, typecheck 4, doc_native (6 pages), native_completion, examples_run 3/3; a strict-run demo renders `E = mc^2`, a bounded sum with a stacked fraction, and a radical in-console with exit 0. Inline styling/color, wider LaTeX command coverage, a Sym-preserving equation exit, benchmarks, and platforms remain open.
- SEMA CLI STYLING (Cortex gizmo port, human surfaces only): new `sema-cli` `style.rs` (exact Cortex Control palette, truecolor paint, one `styled(stream)` gate with precedence `NO_COLOR`/`SEMA_NO_COLOR` > `SEMA_FORCE_STYLE=1` > per-stream `IsTerminal`) and `mascot.rs` (verbatim 10-row pixel-grid green gizmo, 5-row block font with new S/M/A glyphs, SEMA wordmark, splash and usage headers) style the bare/`--help` usage, the REPL startup splash, and the check/run/assure human summary lines. Byte-stability is proven two ways: pre-change string fixtures assert the unstyled printers byte-identical, and a 10-test piped-binary E2E suite asserts exact bytes plus zero ESC leakage for usage/check/run/assure/repl; all pre-existing sema-cli suites pass unmodified (77 total) with zero new dependencies. Live verification: under this harness's exported `NO_COLOR=1` even forced styling correctly stays plain, and with `NO_COLOR` unset the real binary renders the gizmo usage header with the full palette. A follow-up gives the face glyph-differentiated pupils/mouth (`▓▓`/`▄▄`) so it reads on NO_COLOR terminals and SGR-stripped logs, and embeds two statically pre-rendered pinned-txm equation flourishes — `E = mc²` beside the usage header and the sigma-sum exponential identity block in the REPL splash — as constants, so the help path can never invoke the renderer. A second iteration upgrades the eyes to full glyph legibility (light-shade `░░` sclerae around solid `██` pupils — a readable 3x2 eye in pure monochrome) and merges the splash into ONE combined banner: the gizmo sits beside the wordmark, tagline, sigma-sum equation, and version in a single canvas whose lines are right-padded to uniform width so per-line centring cannot shear the columns; a layout test pins the mouth row sharing a line with the equation numerator and the uniform-pad invariant; the splash sigma is additionally hand-completed with its `╲`/`╱` body strokes (txm's compact form folds both into one `❯` vertex; the runtime renderer keeps upstream's glyphs verbatim) with the provenance comment updated and a closed-sigma test; sema-cli 78/78. Mascot credit and gating documented in TOOLCHAIN.md §9.
- W1 PRODUCER COMPLETION (sixth-through-ninth bounded RT-17 producer families): ordinary `while`/`for` loop decisions under durable circuits emit occurrence-scoped terminal outcomes in tree and VM; supervise/heal retries emit restart-attempt records with a `restarts` budget resource and redaction-safe outcomes through granted minimal hooks in `exec_supervise`; real `journal.gap` events now produce exactly one typed `Gap` record with an honest proven lower-bound `lost_records` before the next producer batch; and isolated child sessions stamp a parent run/circuit/member-node linkage triple on every observation event with a manifest-validated join rule, giving cross-process identity correlation without a merger UI. The viewer validates the new page linkage field with a first-sight lock and drift fail-closed, renders join nodes, restart budgets, and typed-gap facts, and rejects unknown grammar. Focused gates: observation/journal/debug_web libs, agent_circuit 35/35, journal_audit 10/10, no-journal 6/6, UI 18/18 unit plus 3/3 e2e in system Chrome, assets byte-synced at 98,809 B. A cancelled first lane's half-landed `parent_linkage` field would have fail-closed every observations page; the completion lane locked the contract instead and fixed two half-written integration tests.
- ADVERTISED RELEASE PROFILE v0.1 (PROPOSED, review_required): `impl/advertised-profile-v0.1.json` was conservatively regenerated from the live ledgers and now enumerates all 59 language rows (2 implemented, 57 partial) plus 381/718 scientific spellings covering 315/530 operations across 33/33 families. The fail-closed validator reports 438/440 in-profile rows blocked (scientific gaps: runtime/tests 376, VM/checker/docs/LSP 379, oracle/comparator/benchmark/platform 381). Every planned scientific row remains explicitly excluded; every partial row is included without any shipping promotion. Geometry/topology and discrete/category moved from planned to partial only after bounded tree/VM integrations and pinned-oracle anchors landed. The proposal remains unapproved with zero reviewers, and any ledger/profile drift fails closed until it is regenerated and reviewed.
- NON-RUST LICENSE/EVIDENCE DEBT 24 -> 0 (machine gate): collector `--fetch-missing` downloads only exact lockfile URLs with SHA-256 verified before extraction (https-only, 512 MiB streamed ceiling, fatal on mismatch), upgrading the 23 locally-absent rows including both torch 2.12.1+cpu and maturin locks; sentencepiece 0.2.1 is approved by owner `security` on `primary-sdist-license-fetch-verified` evidence (all 8 locked wheels proven license-less; the locked sdist's Apache-2.0 bytes hash-bound with lock==PyPI digest corroboration) carrying an explicit `required-if-redistributed` notice. Full audit: 598 rows, review_debt=0, blockers=0; collector idempotence proven byte-identical; validator grammar additions each carry negative tests (16/16 + 15/15). Residual drift: `security/license-policy.toml` prose still names MPL/LGPL and sentencepiece as pending legal review while the machine ledger approves them — prose/machine reconciliation and the Acklam legal sign-off remain human items.
- LINUX CONTAINER DIAGNOSTIC LANE (de-risk evidence, NOT the hosted platform gate): `packaging/linux-diagnostic/` builds a clean-copy locked source in ephemeral Ubuntu 22.04 containers on the native linux/arm64 daemon — 25/25 gates: 0-warning `-Dwarnings` build, 99 smoke tests, three Silver assurances, decoded-and-asserted EM_AARCH64 binaries, member-bounded tar.xz archives with checksum ledgers, full installer install/replace/rollback, and byte-identical binary SHAs re-derived in a fresh container; a Rosetta cpu-emulated amd64 pass completes 24/24 with EM_X86_64 decoded and emulation provenance in-band. Both `sema.linux-container-diagnostic/v1` reports carry `hosted_runner_evidence:false` and a validator that rejects any runner-identity key or label/ELF mismatch (10 negative cases). The lane surfaced and routed a genuine Linux-only `-Dwarnings` defect invisible to macOS gates (apple-cfg-scoped journal.rs items). Hosted native macos-arm64/linux-x86_64/windows-x86_64 matrix evidence remains absent and required.
- DENSE-REAL SVD SOLVERS (D125, partial): equation `pinv`/`pseudoinverse`, `lstsq`/`least_squares`, and `cond`/`condition_number` derive from D121's reduced SVD and share its NumPy-relative singular cutoff plus a stricter preflighted work budget. Pseudoinverse returns the bounded Moore-Penrose inverse, least squares returns the minimum-norm `(solution, residual_norm, numerical_rank, singular_values)` tuple for one finite vector right-hand side and verifies the normal equations under a log-scaled evaluation of the full backward-error denominator, and rank-deficient spectral condition numbers return positive infinity. One pinned CPython 3.12.12/NumPy 2.4.6 process executes 1,000 rectangular, scaled, ill-conditioned, repeated, zero, and rank-deficient cases with zero divergences and checks all four Moore-Penrose conditions under relative condition-aware norms. Independent review reproduced and repaired a valid `1e200` least-squares false rejection, the incomplete two-condition oracle, its loose absolute floor, and late RHS validation. Public tree/VM boundaries pass 9/9, registry/checker/reflected-doc/LSP coverage is green, and the worked project passes clean check, strict run, and Silver assurance 3/3. Multiple right-hand sides, alternate condition norms, wider domains, controlled benchmarks, and platforms remain open; all six ledger rows stay partial/non-shipping.
- FIRST-CLASS CSR + DENSE-COMPLEX LINALG (D124/D130, partial): dense finite real/complex `matmul`/`matvec`/`solve` retain exact finite-real promotion and the pinned 1,060-case SciPy/NumPy gate. Immutable canonical CPU-f64 CSR now survives runtime/equation/VM/JSON boundaries and supports inspectable fields, CSR×dense/CSR×CSR products, transpose, pivoted sparse LU/solve without densification, normal-equation least squares, and bounded dominant-eigen iteration with residual/convergence evidence. Sparse kernel and runtime suites pass 13/13 each; registry/checker/docs/LSP routes and the 18/18 Silver scientific example are green. The extended routes have focused evidence only: alternate formats/domains, fill-reducing orderings, external differential gates, batching/devices, benchmarks, and platforms remain open.
- NEWTON INTERPOLATION VERTICAL (D123, partial): equation `interpolate`/`polynomial_interpolate` land exact-QQ Newton divided differences under the 16,384-bit ceiling plus a strict finite-real f64 lane with a 64-point preflighted ceiling; arity is rejected before evaluation and Domain/Shape/Resource/NonFinite/DType failures are typed. Tree/VM parity, registry/checker/reflected-doc/LSP rows, and one pinned SymPy 1.14.0/NumPy 2.4.6/SciPy 1.17.1 subprocess pass 1,040 seeded interpolation+number-theory cases (1,940 exact and 3,118 bounded checks) with zero divergence alongside the D122 prime corpus; the current scientific ledger holds 234 partial / 417 planned rows with validator 29/29 and no shipping promotion, and the scientific-domains example passes check/strict/Silver 18/18. Wider domains and modes, benchmarks, and platforms remain open.
- LEAN RUNNER PROTOTYPE (PUBLIC-DISABLED): exact Lean 4.10.0 PATH checks remain development-only `CheckedUntrusted`; validated pins return `Unavailable` before execution on every platform. Startup selection is I/O-free; named-theorem source validation and exact source/pin/policy discovery approval precede resolution/hashing, resolved-identity execution approval precedes process work, and producer-selected status strings cannot promote provenance. The private macOS prototype tests direct Seatbelt identity, network/write denials, bounded exact stdin → `/dev/fd/0` source transport, digest-pinned executable metadata, output/wall bounds, and corruption rejection for a 32-field certificate v2. This closes the source-path race, but allow-default read/process/IPC authority, incomplete OS quotas and toolchain/checker/auditor closure identity, metadata-only replay, absent transitive axiom audit, unsigned evidence, and missing platforms still disqualify it. `example` is rejected because Lean 4.10 does not persist it as a proof root. `AuthenticatedConfined` and `Verified` remain unreachable; same-kernel `lean4checker --fresh` alone would not justify implementation-independent verification. Thirty-one Lean tests are declared (30 exercised locally; the operator-provisioned immutable-toolchain test explicitly self-skipped), while lean_adapter 6/6, governance 39/39, and process-limits 12/12 pass; `docs/LEAN-CONFINED-RUNNER.md` is the qualification contract.
- DEBUGGER BROWSER E2E + DEPENDENCY-EDGE PRODUCER (fifth bounded RT-17 producer slice): a repeatable localhost gate (`npm run test:e2e`, pinned playwright-core 1.61.1, dev-only, system Chrome, no bundled browser) passes 3/3 against a real served circuit run — terminal seal presentation, an 11-node/27-edge typed graph whose per-node artifact SHA-256s match the run journal, dashed dependency edges, timeline spans, statistics equal to the sealed event count, source navigation, past-one-page observation pagination with exactly-once cursors, and a tampered chain-valid run copy freezing typed panes sticky fail-closed while raw events keep rendering; screenshots stay in ignored runtime state and no token persists. Browserless hosts produce an explicit skip-with-cause for local development only; release evidence requires an executed-Chrome run. Ordinary `dependency` edges now project real `WorkTree.graft` structure through one atomic chained batch per fan-out member (node, fork/merge membership, dependency edges, status, span start) with occurrence-scoped resume-stable IDs, over-256-record batches failing closed unpublished, digest-only payloads, and journal-off zero cost. Observation 13/13, journal 41/41, debug_web 41/41, agent_circuit 30/30, UI 16/16 unit plus 3/3 e2e.
- NON-RUST LICENSE/EVIDENCE DEBT 102 -> 0: the full 598-row ledger now has zero review debt and zero blockers. Locked Python artifacts are authenticated from exact wheel or sdist evidence with reviewer/expiry metadata; SentencePiece 0.2.1 uses a distinct exact-release `primary-sdist-license-fetch-verified` path bound to the official PyPI release digest, while redistribution of its notice-free wheel remains fail-closed. Offline evidence regenerates byte-identically (`c147ccce…`), focused validator/collector tests pass 31/31, Ruff is green, and the parent security audit reports 0 critical / 1 warning / 1 informational. Independent review approved the current release/debugger/journal/install surfaces, the source inventory is exact, and the complete local release-security gate now passes all three Cargo graphs, all 11 locks, cargo-deny, OSV, and the non-Rust ledger.
- BOUNDED PRIME INDEXING + COUNTING (D122, partial): equation `prime_nth`/`prime` provide one-based exact indices through 100,000 and `prime_count`/`primepi` provide inclusive counts through 2,000,000. One preflighted deterministic sieve uses a proven nth-prime bound and fallible flag allocation; arity is rejected before evaluation and exact dtype/domain/profile/resource failures remain typed. A pinned SymPy 1.14 process passes 128 seeded/boundary prime pairs inside the expanded 1,152-input / 4,864-check number-theory corpus; focused kernel, tree/VM alias/error, registry/checker, reflected-doc, LSP, and Silver-example lanes are green. Modular/symbolic/tensor domains, larger algorithms, controlled benchmarks, and platforms remain open, so all four ledger rows stay partial/non-shipping.
- CIRCUIT IF/MATCH DECISION OBSERVATION V1 (fourth bounded RT-17 producer slice): every executed ordinary `if` or `match` statement under a durable circuit reserves one occurrence-scoped decision ID and span start before predicate/scrutinee/guard evaluation, then emits one ownership edge, terminal status, closed span, and a canonical outcome without retaining predicates, guards, values, or raw errors. Each bounded producer batch is now one chained journal event with ordered typed cursors independent of raw sequence; truncated writes cannot expose a valid topology prefix, and immediate sink failure returns `ObservationError`. The backend expands batches and preserves exact +1 cursor continuity across sparse checkpoints and a following singleton. The UI retains bounded legacy prefixes, rejects malformed transitions, and withholds terminal presentation until raw pagination is exhausted with no pending tail. Parallel memo hits perform zero transport encodes; uncached fan-out transport retention is capped at 32 MiB and cap failure cleans every prepared leaf. Focused agent_circuit 30/30, debug-ui 16/16, real-Chrome E2E 3/3, server batch/singleton, sink-failure, memo-zero-encode, transport-cap, and byte-identical embedded-asset gates are green. Ordinary dependencies, decision kinds beyond `if`/`match`, non-`require` gates, gaps/retries, cross-process correlation, controlled performance, and platforms remain open.
- TYPED ARTIFACT OBSERVATION (third bounded RT-17 producer slice): completed isolated fan-out members now emit exact-schema `sema.observation/v1` `artifact` records binding the stored circuit artifact's content SHA-256 to the completed agent node with a coupled `sha256_digest`/`sha256` payload; the serialized in-circuit agent path adopts the checked digest-returning `complete_leaf` contract without emitting topology. Journal-off still constructs and emits no typed observations; SHA-256 is the required durable artifact-store identity at every journal level. Missing, mismatched, and store-write failure paths fail closed without publishing an artifact, while byte-identical legacy FNV-64 artifacts migrate safely on resume. The TypeScript viewer validates the entire candidate page before state replacement, accepts artifacts only for completed declared nodes, and shows digests beside completed graph nodes. Focused runtime/UI gates and the real-Chrome E2E pass. Dependency/gap/retry producers, decision kinds beyond `if`/`match`, cross-process correlation, controlled performance, and platforms remain open.
- TYPED DEBUG OBSERVATION V1 (first bounded RT-17 slice): the authoritative main run journal now carries exact-schema, SHA-256-chained `sema.observation/v1` records with stable run/circuit/node identity, an independent producer-order cursor, typed node/edge/status/span/decision/gate/budget/artifact/gap shapes, optional canonical source/AST pairs, and explicit none/digest/redacted payload policy. One real outer-circuit isolated-agent parallel path emits circuit/fork/agent/merge nodes, ownership/fan-out/merge edges, statuses, paired monotonic spans, and agent-budget usage. `/api/observations` reuses token/origin/integrity and bounded raw-journal pagination; sparse checkpoints retain typed-cursor predecessors and reject forged cross-page skips. Fan-out setup preflights budgets/input/memos before publication and closes all published nodes/spans on semantic failure or injected OS worker-spawn refusal. Circuit-private errors retain only generic text plus SHA-256 under owner-only Unix directories; no-journal denies before `.sema` creation, and journal-off gates observation construction. The TypeScript UI renders declared computation topology and paired spans, rejects duplicate/dangling/orphan/self/cyclic topology, and navigates validated immutable source. Focused runtime, UI 16/16, real-Chrome E2E 3/3, and asset-synchronization gates are green. Independent final rereview reports no P0/P1/P2 in this bounded surface. Ordinary dependencies, decision kinds beyond `if`/`match`, non-`require` gates, gap/retry producers, cross-process correlation, controlled performance, and platforms remain open.
- CIRCUIT REQUIRE-GATE OBSERVATION V1 (second bounded RT-17 producer): each executed `require` under a durable circuit emits a declared gate node, ownership edge, strict `passed`/`failed`/`error` outcome, terminal status, and optional canonical expression link without predicate/value/raw-error payloads. Gate records pre-serialize into one bounded chained event with ordered typed cursors and one live barrier. Separate bounded gate and fan-out occurrence counters make repeated nodes unique within one main stream; resume begins a separate stream with stable deterministic IDs, while memo/work identity is unchanged. Ordinary dependencies, decision kinds beyond `if`/`match`, non-`require` gates, gaps/retries, cross-process correlation, controlled performance, and platforms remain open.
- CURRENT RUNTIME-TRACE STATUS: the fifth complete v2 matrix (`888abffa…`, 2026-07-12T06:33:20Z) remains immutable `FAIL` evidence. Active v3 (`sha256:d60c66a…`) retains every attempt under `.sema/raw-v3/<attempt>/results`, binds an `attempt.json` to policy/runner/snapshot/artifacts/exit/status/cold-start identity, and qualifies only the chronological first two complete matrices—never best-of-N. The reviewed producer hash is `e97bf5bf…` and runner hash `7afbb508…`; 114 harness tests pass with one expected filesystem skip, and policy validation/Ruff/shell/Python checks are green. Seven historical attempt directories are truthfully four logs-only plus three empty. Qualification remains `PENDING` at 0/2 complete matrices: both recorded preflights are `INVALID`, and the current host is Automatic power mode with load/core above the 0.10 ceiling, so timing lanes correctly did not run. Two complete quiescent High-Power native-arm64 cold-start matrices remain mandatory. Dependency vulnerabilities, the 598-row license ledger, and the full local release-security gate are green; performance qualification remains independent and red.
- REDUCED DENSE-REAL SVD + SCALE-RELATIVE RANK (D121, partial): equation `svd(A)` returns reduced `(U, s, Vt)` for finite nonempty rank-2 dense-real matrices through a bounded scale-normalized one-sided Jacobi kernel, with descending nonnegative singular values, deterministic sign normalization, output/work preflight, and epsilon/dimension-scaled reconstruction plus two-sided orthogonality self-checks. Equation `rank(A)` now uses the same singular values and NumPy-relative `s_max * max(m,n) * epsilon` threshold, fixing the prior absolute-`1e-10` bug that classified `[[1e-12]]` as rank zero. One pinned CPython 3.12.12/NumPy 2.4.6 process passes 1,000 rectangular/scaled/repeated/rank-deficient cases with zero SVD/rank divergences under a tighter epsilon/dimension plus relative singular-value accuracy bound. Independent review also repaired conservative checking of computed/negative/rational matrix cells and made the D103/D121 dense-linear-algebra family consistently reject empty matrices through kernels and both engines. Focused kernel, tree/VM, registry/checker/docs/LSP, scientific-example, and final locked/offline workspace/all-target gates are green. D125 supplies the bounded pseudoinverse, least-squares, and condition-number derivatives; full/batched SVD, wider right-hand sides and norms, complex/sparse/device/symbolic/AD domains, benchmarks, and platforms remain open.
- D121 PERFORMANCE DIAGNOSTIC: the release-mode `svd_microbench` completed 15,000 checked decompositions over fixed 4x4/8x8/16x16 matrices in 492.574 ms, averaging 32,838.261 ns/decomposition with a retained checksum. This is a non-qualifying mixed-size local diagnostic; the operation ledger correctly leaves benchmark/platform evidence empty until controlled-host per-size latency/RSS/dispatch and hosted packaged-binary gates exist.
- EQUATION ROUNDING (D120, partial): public `floor`/`ceil`/`round`/`trunc`/`fract` now share exact-arity registry/checker/docs/LSP metadata and bounded execution over exact `QQ`, finite f64, symbolic values, recursive numeric list/tuple containers, same-evaluation `Approx` evidence, and rank-1/rank-2 dense-real tensors. Half-even ties, signed-zero `fract`, pre-evaluation arity, exact-width/depth/work bounds, checked symbolic substitution, return annotations, indexed nonfinite errors, rank-zero rejection, visible evidence transform provenance, and conservative AD failures are pinned. CPython 3.12.12 passes 640 exact/raw-bit outcomes and NumPy 2.4.6 passes 20,865 tensor lanes bit-for-bit; focused tree/VM, registry/checker/docs/LSP, full locked/offline workspace/all-target, and strict/Silver example gates are green. Unicode floor/ceiling, ndigits, decimal/interval/dual/complex/sparse/device/higher-rank support, authenticated Approx re-entry, benchmarks, and platforms remain open.
- DIRECT NORMAL LOG-QUANTILE (D119, partial): equation `normal_logppf(log_p, loc, scale)` adds exact-arity scalar inverse-log-CDF evaluation for finite `log_p < 0`, finite `loc`, and finite `scale > 0`. Near-zero inputs reflect through `-expm1(log_p)`; representable lower probabilities reuse D118; underflowed lower tails use an overflow-safe Mills seed and correction plus at most two residual-improving refinements with a direct Mills derivative. Fused affine scaling returns a finite result or fails typed. The pinned SciPy 1.17.1/NumPy 2.4.6 oracle adds 1,024 `ndtri_exp` cases, with three independently inverted mpmath 1.3.0 intermediate-tail anchors where SciPy loses accuracy, for 8,198 Normal outcomes total; focused tree/VM, registry/checker/docs/LSP, adversarial, and Silver-example lanes are green. Distribution objects/defaults, sampling/RNG, moments/fitting/inference, tensor/batch/symbolic/AD domains, benchmarks, and platforms remain open.
- D119 PERFORMANCE DIAGNOSTIC: the release-mode `normal_logppf_microbench` completed 2,000,000 mixed near-zero/central/underflow/intermediate/extreme-tail calls at 114.274 ns/call on the local macOS-arm64 host with a retained checksum. This is a non-qualifying local diagnostic; the conformance row correctly keeps benchmark/platform evidence empty until controlled-host and hosted packaged-binary gates exist.
- NATIVE EVIDENCE ARCHITECTURE HARDENING: the W2 50,000-case gate now queries and normalizes the live CPython machine architecture and rejects it unless it matches the compiled Sema test binary. This exposed a local `/opt/homebrew/bin/cargo` invocation that selected `/usr/local/bin/rustc` from `PATH`, producing x86_64 Sema under an arm64 Python oracle and a one-ULP `pow` false divergence. The native arm64 rerun is 50,000/50,000 green in both engines. The modular scientific qualifier now decodes and validates the actual CPU type in Mach-O, ELF, and PE headers; its previous magic-only check had falsely accepted an x86_64 Mach-O as `local-macos-arm64`. The final-source 30-sample arm64 `QUALIFYING_PASS` and its raw report retain their own exact binary/source/tree/report identities; source documentation deliberately does not duplicate those self-invalidating tree hashes. Seven adversarial harness tests, the isolated native workspace/all-target suite, and the exact cargo-dist security gate are green.
- RUNTIME-TRACE TAIL REPAIR: the async journal batches mixed static and owned non-live events, stores compact bounded owned-body indices, and keeps producer occurrence timestamps, exact public order/record bodies/SHA-256 chains, live barriers, sticky sink failures, same-length mutation readback, durable seals, and an 8 MiB pipeline-wide owned-body ceiling. One admitted `observe.record` boundary expands to the same independently sequenced/hashed path and operation records with one occurrence timestamp; adjacent identical timestamps are now run-length encoded only inside the existing 256-logical-boundary cap and expand through the same public encoder with cached exact timestamp ASCII. On Apple, a one-shot background `fsync` moves a 3 MiB prefix to the drive cache while execution continues; finalization transfers its owned join token into the authoritative verifier, which joins it before journal `fsync` -> retained-descriptor identity -> bounded digest readback while the main branch only stages/ordinarily flushes hidden completion bytes. After successful readback, the staged completion receives `F_FULLFSYNC`; only then may atomic rename and directory `F_FULLFSYNC` proceed. Exactly-once join/Drop and failed-commit full-sync fallbacks remain. Cleanup failures compound and successful temp removal is directory-synced. Replay reuses bounded line/hash scratch and parses top-level events directly into ordered maps without dropping nested codec, artifact, chain, lifecycle, node-link, seal, or TOCTOU checks. Passive DAP statement hooks use one bounded atomic pending-control signal instead of an empty channel poll while preserving EOF/error/pause/disconnect semantics. Manifest reads are no-follow and identity-checked; Windows uses volume/file IDs but still lacks owner-only ACL verification and has weaker, explicitly unqualified namespace durability. Focused journal 37/37, audit 9/9, debugger 36/36, replay 2/2, DAP runtime 19/19 and protocol 7/7, abrupt-process 1/1, and no-journal 5/5 gates are green; Apple overlap/spawn-fallback and exact timestamp/chain/quota/cap adversarials pass. Final independent review found no remaining P0/P1/P2 after repairing premature completion full-sync ordering and the repeat bound. The third complete matrix (`f6adee4d…`) remains retained `FAIL` at 4/5 fixed gates despite 14/14 budgets: event-standard p95 is +7.97% against strict `<5%`. A new complete exact-source matrix remains mandatory; `benchmarks/runtime-tracing/results/summary.md` is the sole suite authority.
- BOUNDED NORMAL INVERSE CDF (D118, partial): equation `normal_ppf(p, loc, scale)` adds exact-arity scalar Normal inverse-CDF evaluation for finite `0 < p < 1`, finite `loc`, and finite `scale > 0`. A local near-median inverse series or bounded Acklam rational seed feeds at most two residual-improving direct-log-tail refinements; fused affine scaling returns a finite result or fails typed, and endpoint probabilities never become infinities. The shared pinned SciPy 1.17.1/NumPy 2.4.6 oracle checks 1,024 PPF cases alongside the six evaluator functions; focused tree/VM, registry/checker/docs/LSP, adversarial, and Silver-example lanes are green. Distribution objects/defaults, sampling/RNG, moments/fitting/inference, tensor/batch/symbolic/AD domains, benchmarks, and platforms remain open.
- STABLE NORMAL LOG TAILS (D117, partial): equation `normal_logcdf`/`normal_logsf` extend the exact-arity finite-real Normal surface with direct stable log-CDF/log-survival evaluation for explicit `loc` and `scale > 0`; neither is implemented as `ln(cdf)` or `ln(sf)`, and unrepresentable negative log tails fail typed. The shared pinned SciPy 1.17.1/NumPy 2.4.6 oracle now checks all six scalar operations across 1,024 triples / 6,144 ordinary outcomes plus six stable-overflow references; focused tree/VM, registry/checker/docs/LSP, adversarial, and Silver-example lanes are green. Distribution objects/defaults, sampling/RNG, moments/fitting/inference, tensor/batch/symbolic/AD domains, benchmarks, and platforms remain open.
- SCALAR NORMAL EVALUATION (D116, partial): equation `normal_pdf`/`normal_logpdf`/`normal_cdf`/`normal_sf` expose pure exact-arity finite-real Normal evaluation with explicit `loc` and `scale > 0`. Standardization avoids false subtraction overflow; log-density is direct; density underflow to +0 and CDF/SF saturation are defined; survival uses its own erfc tail rather than `1-cdf`; unrepresentable results fail typed. A kernel oracle matches 1,024 pinned SciPy 1.17.1/NumPy 2.4.6 triples across 4,096 ordinary outcomes plus four stable-overflow references; focused tree/VM, registry/checker/docs/LSP, adversarial, and Silver-example lanes are green. Distribution objects/defaults, sampling/RNG, moments/fitting/inference, tensor/batch/symbolic/AD domains, benchmarks, and platforms remain open.
- FULL RANK-1 CROSS-CORRELATION (D115, partial): equation `cross_correlation`/`correlate` implement deterministic finite-real full cross-correlation in ascending lag order for non-empty lists, tuples, and rank-1 vectors. The shared direct kernel caps output at 1,000,000 elements and work at 10,000,000 multiply-adds, uses compensated coefficients, and rejects nonfinite/overflow outcomes typed. A kernel oracle matches 512 pinned NumPy 2.4.6 pairs / 32,552 coefficients under coefficient-wise forward-error bounds; focused tree/VM, registry/checker/docs/LSP, resource, Tensor-index, and Silver-example lanes are green. Unicode `⋆`, modes/axes/batches, normalization, complex conjugation, symbolic/sparse/device domains, FFT algorithms, calibrated performance, and platforms remain open.
- FULL RANK-1 CONVOLUTION (D114, partial): equation `convolution`/`convolve` now expose deterministic finite-real full linear convolution over non-empty lists, tuples, and rank-1 vectors. Output is capped at 1,000,000 elements, direct work at 10,000,000 multiply-adds, and each coefficient uses compensated accumulation with typed nonfinite/overflow rejection. A kernel oracle matches 512 pinned NumPy 2.4.6 pairs / 32,768 scalar outcomes under coefficient-wise forward-error bounds; a focused smoke corpus crosses tree/VM, registry/checker/docs/LSP, and the Silver scientific-domains example. The integration repair adds dtype-preserving first-axis Tensor indexing with negative-index normalization, correct zero-tail shapes, checked shape/storage arithmetic, and a typed 100,000-element copy ceiling in both engines. Unicode `∗`, modes/axes, complex/symbolic/sparse/device convolution, FFT-based algorithms, calibrated performance, and platforms remain open.
- FINITE-REAL STATISTICS (D113, partial): 17 equation spellings expose bounded empirical expectation/mean, population variance/std/covariance/correlation, and strict-simplex entropy/cross-entropy/KL/JS in nats. Empty, nonfinite, oversized, mismatched, zero-variance, invalid-simplex, and infinite-support cases fail typed before indexing; a kernel oracle matches 960 pinned NumPy 2.4.6/SciPy 1.17.1 outcomes. A focused smoke corpus crosses tree/VM, registry/checker/docs/LSP, and the Silver scientific-domains example; release-gate wiring includes the advertised resource boundary. Axes, weights, missing data, sample estimators, distributions, inference/regression, tensors/devices, benchmarks, and platforms remain open.
- PRIME NAVIGATION + DIVISOR COUNT (D112, partial): equation `next_prime`, `prev_prime`, and `divisor_count` reuse the exact bounded $2^{32}-1$ number-theory profile with strict navigation, 1,024-candidate search ceilings, typed lower/upper boundary outcomes, and factor-derived counts. Tree/VM, registry/checker/docs/LSP, the Silver scientific-domains example, and one pinned SymPy 1.14 process over 1,024 inputs / 4,608 exact outcomes are green. Nth/counting primes, larger algorithms, symbolic/tensor domains, benchmarks, and platforms remain open.
- FINITE SETS / THREE-VALUED LOGIC (D110, partial): explicit immutable `FiniteSet` and reason-carrying `Truth` now cover bounded construction, algebra, membership/subset relations, derived/indexed operations, and quantifiers without unknown→false or scalar/list→set coercions. Element/power/family/retained/comparison-work caps fail typed; empty indexed intersection is `UnknownUniverse`; equation and ordinary mixed equal numeric representatives fail rather than drift. Focused runtime 5/5, pinned Python/SymPy/PyTorch parity, grammar 78/78 + drift, and the checked/strict/Silver 3/3 `examples/finite-sets-logic` project are green. Unicode `¬` and spread/comprehension remain tree-fallback syntax; tensor/symbolic/infinite sets, tagged JSON interchange, complement/partition/quotient/supremum/infimum, benchmarks, and platforms remain open.
- DENSE-REAL LP (D111, partial): equation calls `linear_program(c, A, b[, max_iterations])` and `lp` solve the explicit max/`<=`/nonnegative-variable standard form using a bounded two-phase tableau simplex, Bland entering, and a stable leaving tie-break. The structured result distinguishes Optimal/Infeasible/Unbounded/IterationLimit/NumericalFailure and carries optional incumbent/objective/residual plus iterations/method without NaN or fabricated optima. Finite dense-real shape/dtype checks and 64-variable/128-constraint/32,768-cell/100,000-pivot caps fail typed. Core and adversarial cases, tree/VM public dispatch, registry metadata, and the required SciPy 1.17.1 / NumPy 2.4.6 gate pass 500 seeded classifications (420 optimal, 40 infeasible, 40 unbounded) with objective/residual checks. Modeling, minimization, arbitrary bounds/equalities, exact and wider domains, certificates/sensitivity, sparse/tensor/interior-point/adapters, benchmarks, and platforms remain open; the ledger stays partial/non-shipping.
- CONTRACT: added `docs/PRODUCTION-READINESS.md`, an honest no-ship release contract covering a machine-readable conformance inventory, one non-racing observation ABI + TypeScript UI, Python/SymPy/PyTorch/SciPy/Z3 differential lanes, exact/proved/approx/statistical evidence separation, theorem-kernel boundary, agent/simulation ports, and correctness/performance/security gates. `ROADMAP.md` and `IMPLEMENTATION-PLAN.md` now identify their historical design/build roles.
- CONFORMANCE BASELINE: added schema-v1 `impl/conformance.json` plus `docs/CONFORMANCE.md` and a fail-closed validator. Fifty-eight feature-family rows map lexer/parser/AST/runtime/checker/EBNF/tree-sitter/TextMate/LSP/tests/release evidence; validation and 10 focused negative/positive tests pass. The intentionally conservative snapshot is 1 implemented/shipping, 55 partial, and 2 planned rows. It rejects malformed schemas, catalog/row drift, stale or unused anchors, incomplete shipped layers, missing gaps, inert/generic-`Undefined` shipping behavior, and missing tests/evidence. W0 remains open because adding a new normative feature to the explicit catalog is still review-enforced and every incomplete row remains a stop-ship.
- ARITHMETIC: `//` is a real multiplicative operator across the lexer, ordinary + equation AST/parser, tree-walker, VM fallback, tensors, equation evaluator, EBNFs, TextMate, and tests. One quotient/remainder law gives Python negative-operand behavior everywhere, defines `i64::MIN % -1 == 0`, and retains the quotient/remainder identity; ordinary and equation integer arithmetic use bounded arbitrary-precision promotion, while genuinely fixed-width APIs retain explicit overflow. Tensor divide/mod/floor-divide reject zero divisors.
- PUBLIC ARBITRARY INTEGERS (W2 GREEN): `int`/`Int`/`ZZ` uses a canonical `i64` fast path with automatic bounded BigInt promotion through ordinary arithmetic, signed floor/mod, powers, shifts/bitwise operations, equality/order/membership/sort/sum/abs, and equal-numeric hashing in the tree-walker and VM. Integer true division forms an exact `BigRational` before finite-f64 rounding; zero-negative, non-real, and non-finite powers fail with typed errors. Limits are 4,300 source digits, 16,384 runtime bits, and the derived 4,933 wire digits, so every admitted value round-trips. Tagged JSON and Python/JavaScript preserve BigInts (including `2 ** 16000`); C `i64` and SQLite integer crossings reject out-of-range values. Equation BigInt/exact-decimal arithmetic, exact `QQ`, `divmod`, the required 50,000-case Python differential gate, and 100k-key canonical-identity evidence are green. Wider scientific-domain completeness remains under W3-W4.
- NUMERICAL TRUTH: `MathValue::Approx` now remains a runtime `Approx` struct with value/residual/converged/method/iterations rather than being stripped to a bare value. Non-finite JSON and foreign values use explicit tags instead of `null`. Adaptive Simpson is evaluation/depth bounded; multi-scale limits reject oscillatory false convergence; fixed-point rejects non-finite iterates; discrete objectives compare integers exactly; and continuous optimization uses finite stationarity/settling/feasibility checks plus a conservative full-Hessian/Gershgorin curvature test through dimension 16. Residuals remain numerical diagnostics, not formal error/KKT certificates.
- SCIENTIFIC ORDINARY-MATH SLICES: unary dispatch adds `sinh`/`cosh`/`asinh`/`acosh`/`atanh`, stable exp/log variants, `cbrt`, `trunc`/`fract`, angle/reciprocal, and libm erf/gamma families with shape-preserving scalar/Tensor/Embedding behavior and indexed domain errors. Binary dispatch adds `atan2`/`hypot`/`copysign`/`pow`/`fmod`/IEEE `remainder`/`nextafter`/`log(x,base)` with D99 NumPy trailing-axis broadcast, keyword/arity rejection, and typed Shape/Resource/Domain/DivisionByZero failures. The shared bounded odometer matches 240 seeded NumPy 2.4.6 add/subtract/multiply cases exactly and has tree/VM evidence for ordinary and `math` paths. Checked-i64 `factorial`/`comb`/`perm`/`gcd`/`lcm`/`isqrt` fail loudly on overflow; scalar floor/ceil/trunc/ties-even round return checked ints while tensor forms stay f64. Python scalar/tensor scientific coverage is 12/12.
- DENSE-F64 REDUCTIONS (D100–D101): `sum`, `mean`, `prod`, `min`, `max`, `argmin`, and `argmax` accept signed `axis` and boolean `keepdims`, preserve deterministic row-major outer×axis×inner order, normalize negative axes, and return shaped tensors for axis reductions. Sum/product use empty identities; the other reductions reject empty slices; all reject nonfinite inputs, and sum/product detect overflow. Arg reductions choose the first tie and return scalar `int` for reduce-all. Exact ordinary iterable sum/mean/min/max semantics remain unchanged, while tensor-only prod/arg reject lists. The gate matches 360 seeded NumPy 2.4.6 cases across ranks/axes/keepdims/ties/empties and covers every spelling in tree+VM; bool/sparse/device/dtype/performance/platform lanes remain open.
- BOOLEAN TENSORS (D102 + audit repair): tensors carry explicit `f64` or byte-backed canonical `bool` storage. Uniform/empty bool construction, matching `dtype=`, numeric/bool ordered comparisons, f64/bool `where`, structural Tensor equality, and signed-axis/`keepdims` `any`/`all` are public. Every implicit Tensor truth context now raises `DTypeError` with explicit `any`/`all` guidance, closing a contract-bypass bug; numeric and foreign boundaries reject bool tensors, invalid embed-provider output is journaled, reduction output shapes are preflighted, and empty broadcasts cannot overflow strides. The strengthened gate matches 360 pinned NumPy 2.4.6 cases; 5/5 tree/VM regressions and 162/162 runtime-lib tests pass. Integer/sparse/device dtypes, tensor linalg, performance, and platforms remain open.
- DENSE COMPLEX TENSORS (D107–D108 + D124 contractions): `TensorData::Complex` stores bounded finite `Complex64` elements without paired-real list conventions. Uniform/empty `dtype="complex"` construction, shape-preserving complex↔finite-real promotion for `+ - * /`, unary negation/`abs`, checked elementwise `sqrt`/`exp`/`log`/`ln`/`sin`/`cos`/`tan`, deterministic signed-axis/`keepdims` `sum`/`mean`/`prod`, boolean-mask `where`, and equation `matmul`/`matvec`/`solve` share bounded shape/work laws. Empty mean, complex order, floor/mod/power, mixed-dtype selection, unsupported complex decompositions, and unaware JSON/foreign crossings fail explicitly. The elementwise/reduction gates match 241 NumPy/PyTorch cases and D124 adds 360 NumPy complex linalg cases with tree/VM parity. Index/reshape, wider functions, ordered reductions, inverse/QR/eigh/SVD/AD, sparse-complex/device, benchmarks, and platforms remain open.
- DENSE LINALG (D103): shared bounded dense-real kernels and equation calls now expose `det`, `solve`, `inv`, Householder `qr`, and symmetric-only `eigh`; general eigen APIs remain typed unsupported. Independent input/output/work preflights, scale-stable finite norms, typed singular/ill-conditioned/nonsymmetric/nonfinite/resource errors, and residual/orthogonality/triangularity/eigen checks survive tree/VM and registry/checker/docs/LSP boundaries. One pinned NumPy 2.4.6 subprocess passes 1,000 conditioned `n=1..16`, κ₂≤10⁶ matrices plus 200 QR, 200 symmetric eigen, and 100 singular cases with zero divergences in 0.77 s; extreme-scale/allocation adversarials, 4/4 runtime, registry 7/7, and full `sema-math` are green. General/tensor/batched/complex/sparse/device linalg, calibrated performance, and platforms remain open.
- CONDITIONAL CAS + EXTERNAL VOLUME GATES (D104+): exact symbolic powers reduce perfect rational roots while propagating domain/resource failures. Equation `cancel`, `integrate`, exact finite-point rational `limit`, and order-12 rational `series` preserve source obligations. Required one-process gates pass: SymPy 1.14.0 over 11,000 calculus/algebra cases plus 1,024 bounded number-theory inputs / 4,608 exact outcomes; PyTorch 2.12.1 over 900 derivative candidates plus 256 public JVP cases; SciPy 1.17.1 over 250 integrals and 60 public-callback RK45 systems; all zero divergence. General/multivariate/transcendental CAS, Laurent/Big-O series, wider number theory/interpolation, stiff/implicit ODE, DAE/PDE, general Lean, benchmarks, and platforms remain open.
- SUPERVISION GATE HARDENING: healing acceptance predicates use the checked truth boundary. A false predicate records `fail`; a typed evaluation failure records `result=error` plus its cause, rejects the proposed patch, and may reach only the supervisor's declared fallback. Non-error control flow still propagates. Journal audit 8/8 and the complete runtime package pass, preventing both silent gate laundering and recovery aborts.
- SCIENTIFIC EQUATION/AD/ODE/NUMBER-THEORY SLICE: canonical equation metadata covers scientific unary calls plus `jvp`, bounded exact `limit`/`series`, generic parameterized `ode(..., method)`, and exact `is_prime`/`factorint`/`next_prime`/`prev_prime`/`totient`/`divisors`/`divisor_count`/`mobius` through $2^{32}-1$, `prime_nth`/`prime` through index 100,000, `prime_count`/`primepi` through 2,000,000, plus 16,384-bit bounded `mod_inverse` and generalized non-coprime CRT, shared by tree-walker, VM, checker, reflected docs, and LSP. Public JVP matches 256 PyTorch cases, the `"rk45"` ODE method matches 60 SciPy systems, and one SymPy process checks 1,152 number-theory inputs / 4,864 exact outcomes with zero divergence. Reverse/batched/matrix AD, ordinary/wider ODE methods, larger prime algorithms, gcdex certificates, symbolic/tensor/Diophantine APIs, benchmarks/platforms, and broad CAS remain open.
- PUBLIC COMPLEX + APPROXIMATE DOMAIN FOUNDATIONS (D94): finite `complex` is now a public runtime value with zero/one/two-argument construction, mixed-real checked `+ - * /`, unary negation, magnitude and component/conjugate/argument attributes, branch-aware `math.sqrt/exp/log/ln/sin/cos/tan`, structural annotation enforcement, deterministic tagged JSON, and explicit rejection at unaware foreign/protocol boundaries. The native registry drives constructor checking/docs/LSP. The focused gate passes 320 seeded Python `cmath` oracle cases with tree/VM bit parity, signed-zero branch cuts, typed failures, annotations, codecs, and boundary rejection; D107 adds only the bounded dense complex-tensor slice. Scalar/tensor powers, string parsing, broader functions, symbolic complex algebra/AD, performance, and multi-platform evidence remain open.
- PUBLIC CERTIFIED INTERVAL (D95): finite closed `interval` is now a public runtime value with point/two-bound construction, mixed-real outward-rounded arithmetic, exact-i32 powers, negation/absolute value, scalar/subinterval membership, bound/midpoint/width attributes, certified sqrt/exp/log/ln, structural annotations, strict tagged JSON/session transport, native registry metadata, and explicit rejection at unaware boundaries. The focused gate encloses all 1,216 seeded Python results and requires exact tree/VM endpoint parity; typed reversed-bound, zero-denominator, domain, exponent, cross-domain, and unsupported-function failures pass. Empty/unbounded/disconnected/ball intervals, trig, tensor/symbolic dispatch, benchmarks, and multi-platform evidence remain open.
- PUBLIC QUATERNION (D96): finite `quaternion` is now a public runtime value with zero-to-four-component construction, same-domain Hamilton `+ - * /`, negation, norm/conjugate/inverse/normalization attributes, `rotate`, shortest normalized `slerp`, structural annotations, strict tagged JSON, boundary rejection, and native registry metadata. The focused gate matches 320 seeded SymPy 1.14.0 algebra/rotation cases with exact tree/VM bits and covers typed zero-division, zero-orientation, vector-shape, interpolation-range, mixed-scalar, unsupported-math, annotation, and codec failures. Scalar multiplication, powers, axis-angle construction, tensors/symbolics/AD, benchmarks, and multi-platform evidence remain open.
- PUBLIC MODULAR INTEGERS (D97): exact bounded `modint(value, modulus)` is now a public canonical residue class for moduli through `2^63`, with same-modulus arithmetic/division, signed-i64 powers, extended-Euclid inverse, negation, attributes, annotations, canonical string-valued tagged JSON, boundary rejection, and registry metadata. The focused gate matches 320 seeded Python exact cases with tree/VM parity and covers maximum modulus, canonical reduction, modulus mismatch, non-units, zero division, invalid moduli/types, and codecs. General finite fields, polynomial rings, CRT integration, tensors/symbolics, benchmarks, and platforms remain open.
- PUBLIC DECIMAL CONTEXT (D98): exact-input `decimal` is now a public context-carrying domain with precision `1..=4933`, half-even/half-up rounding, strict same-context arithmetic/division, resource-bounded integer powers, negation/abs, context attributes, annotations, canonical tagged JSON, boundary rejection, and registry metadata. The focused gate matches 240 seeded Python `decimal` cases exactly across precisions 7/28/50 and both modes in tree+VM, plus signed ties, context mismatch, float rejection, zero division, invalid syntax/context, and codecs. Trailing-zero significance, traps/status flags, ordering/conversions, sqrt/elementary functions, tensors/symbolics, benchmarks, and platforms remain open.
- SCIENTIFIC COMPLETENESS (OPEN): `docs/SCIENTIFIC-COMPUTING.md` remains the release-blocking matrix. The fail-closed ledger records 33 required families, 483 canonical required operations, 530 total operation rows, and 718 spellings: 381 partial, 337 planned, zero shipping; its validator passes 29/29. Focused bounded slices now cover arithmetic, CAS/calculus, dense and sparse linear algebra, distributions/statistical inference, transforms, optimization, differential equations, Euclidean/sphere geometry, simplicial topology, discrete algorithms, finite constraints/categories, and simply typed lambda calculus. The proposed profile includes 315/530 operations across every family; planned spellings, per-row operation-exclusive evidence, performance, and supported platforms remain open.
- EXACT SYMBOLIC SLICE: `Sym` separates arbitrary-precision `Exact(BigRational)` from `Approx(f64)`. Bounded exact polynomials support expansion, substitution, differentiation, rational factorization, solve, conditional cancellation/integration, finite-point rational limits, and order-12 Taylor series while preserving source conditions; unsupported forms return typed unknown/not-implemented outcomes. General assumptions, elementary/multivariate integration, transcendental/algebraic/complex/path limits, Laurent/Big-O series, complex/interval symbolic domains, and wider factorization remain open.
- PROOF BOUNDARY: bounded exact integer-polynomial identity and public Bézout producers are accepted only after independent Rust replay. Z3 QF_LIA/QF_LRA negation-`unsat` is now explicit `UnverifiedUnsat` with integrity-bound `SmtSolverEvidence`; a fake solver returning `unsat` for `1 = 2` cannot construct a proved outcome. Solver authentication, proof-object checking, full resource/process-tree confinement, and platforms remain open. Exact-version `lean.check` is development-only: PATH success is `CheckedUntrusted`, valid explicit pins return `Unavailable` before execution until a governed confined runner binds source bytes/processes. `lean.is_verified` remains false; independent replay/axiom audit, trusted Windows provenance, imports, tactics/types, and broad nonlinear/quantified support remain open.
- ASSURANCE ERROR BOUNDARY: authored `test` blocks pass only on normal completion; every discovered `ensure` property is reported; unsupported generated domains become explicit zero-case failures; and typed runtime errors or escaped control flow are counterexamples. Eight focused assurance tests pass. Equation-AST proof evidence, shrinking, and amber/unknown classification remain open.
- OBSERVATION SPINE: each interpreter owns `.sema/runs/<run-id>/{manifest.json,journal.jsonl,completion.json}` with parent/track identity, manifest-bound journal level, bounded events, typed gaps, explicit close/sync, SHA-256 final readback, and a per-record chain. `completion.json` is privately and atomically published only after verified finalization and pins exact manifest/journal bytes and digests, event count, and final chain hash. Standard/audit status, outcome, level, and finish time must match immutable manifest plus terminal records; minimal/off seals expose no invented outcome and are explicitly non-replayable. Finalization takes the writer handle, rejected late writes become sticky typed errors, and a failed post-rename directory sync removes the uncommitted seal and syncs that rollback. Replay/lifecycle scans and sealed event projection use the retained descriptor; a page is collected directly from its one exact full verified scan, with no second projection read for an external writer to swap and restore. Replay-digest v2 canonicalizes nested dictionary keys with typed-map-v2 encoding so string/integer/boolean domains cannot collide, while the completion root and nested pins reject unknown fields. Unix and Windows use stable file identities, Windows reparse points fail closed, and unsupported identity targets reject inspection. `--latest` sorts descending and checks the completion claim before artifact filtering: the newest claim either validates all bound files or fails, while corruption older than a newer valid run is irrelevant. SIGKILL/abort leaves an unsealed prefix that direct inspection labels partial, `--latest` excludes, and replay rejects before execution; append/truncate/same-length rechaining, completion relabeling, schema extension, and post-open mutation fail closed. The real abrupt-process regression, 25 journal units, 36 debugger units, 13 source/replay integration tests, run-store lanes, and debugger UI 10/10 pass; compile-time no-journal remains elided. DAP framed control starts before load and passes protocol 7/7; unsupported `attach` fails without program load, effects, or run creation instead of aliasing `launch`. `sema debug serve` is loopback/token/Host/Origin/path confined. Source-snapshot v4 and execution-provenance v4 pin a domain-separated digest of the `sema-core` parser/AST-index source, top-level declarations, and a bounded preorder index of statements, ordinary expressions, equation items, and symbolic math expressions. Stable IDs bind source, parent, ordinal, kind, UTF-8 span, and exact bytes and are independently recomputed by Rust and TypeScript. Captured `check`, `check.failed`, and `semantics` producers emit paired canonical source/expression IDs only for unique staged-code matches; capture-off bytes remain unchanged, ambiguous and mutable-healing spans never guess, replay and event projection enforce the same validity, and the synchronized TypeScript bundle navigates/highlights those immutable expressions. General producer correlation, automatic orphan retention, genuine governed attach, external signing, and broader time travel remain open.
- RUNTIME BOUNDARIES: installed modules are parsed/executed only when transitively import-reachable; source/module/directory breadth and depth are bounded. Lexer token/source ceilings and a shared parser recursion guard reject pathological nesting. Aggregate mutation rejects direct and indirect cycles while shared DAGs remain valid. Diagnostic display (64 KiB/depth 128/10,000 nodes), semantic flattening (1 MiB/depth 128/100,000 nodes), and JSON interchange (8 MiB/depth 128/100,000 members/1 MiB strings) are separate APIs with typed failures. Exact long strings and bounded BigInts no longer collapse in streams, f-strings, joins/sorting, semantics, model metering, tools, JSON, bridges, or filesystem writes. Python and JavaScript workers enforce the JSON limits on input and output, pre-count serialized bytes, and cannot launder limit/cycle failures into opaque foreign handles. Typed dictionary keys, canonical numeric key identity/hash, structural ordinary-function annotations, and Tensor/list boundary coercion now have focused runtime evidence. Exact public `QQ` codecs, domain-specific effect limits, and hostile-code isolation beyond the resource-bounded worker process remain open.
- RUNTIME TYPE/TENSOR BOUNDARY SLICE (D92): ordinary function, decorator, and external bridge annotations now enforce supported structural types (`dict[K,V]`, `list[T]`, tuple, `Option`, structs/enums, `Tensor`, exact rational aliases) instead of silently accepting mismatches. Erased generics (`T`, `list[T]`) remain runtime-erased rather than becoming false foreign-codec errors. Coercion is identity-preserving for mutable list/dict/struct parameters when no representation changes, fixing the GraphRAG `add_unique(out: list[int])` regression; tensors can cross public `list[f64]` contracts and `Tensor` annotations accept existing tensors or numeric lists. Focused tests cover typed-dict rejection, QQ diagnostics, Tensor/list conversion, list-of-struct sort/take, mutable argument identity, and external Tensor JSON.
- INTEROP: real Python/JavaScript/C bridge adapters execute through the declared membrane; unsupported or unavailable adapters fail typed, and plain ports without an admitted translation fail `PortedError`. No foreign result is synthesized. JavaScript executes the exact dependency-free load snapshot in a code-generation-disabled `vm.SourceTextModule`; static/dynamic imports, re-exports, async results, and host-realm escape attempts fail typed. The C bridge no longer trusts a persistent cache: ABI trampolines are declaration-derived and limited to documented homogeneous scalar/vector shapes; unsupported/mixed/defaulted/variadic signatures fail before `unsafe`. Discovery approval precedes toolchain I/O; preparation binds the direct macOS CLT compiler/linker/SDK/resource manifest; execution binds exact translation/artifact hashes; compiler children are environment-cleared and bounded. Private Unix artifacts are unlinked after load and reused only in the interpreter; signed Unix prebuilt dependencies retain the host-loader TCB. Governed/DAP C rejects before discovery, Linux source and all Windows C fail closed. The declaration still remains the ABI authority, and isolated governed execution, same-UID/process defense, transitive dependency binding, controlled performance, and hosted platform evidence remain open.
- AGENTIC PARITY: `examples/langgraph-orchestrator-worker` executes pinned LangGraph 1.2.14/langchain-core 1.4.9 and matches fanout 1/3/16/64, retry rollback, interrupt/resume, replay/fork, checkpointing, canonical events, and selective invalidation. The Quarks oracle executes pinned upstream `RunService` through snapshot/restart/rehydrate with zero duplicate work while preserving the stricter Sema profile as an explicit divergence. Nested circuits started by simultaneous isolated agents now use time + PID + process-local nonce identities, closing a deterministic shared-store `state.tmp` rename race found by the full workspace gate; agent-circuit 35/35 passes. Durable typed signals, in-process fork/replay, real providers, and calibrated performance remain open.
- REAL-MODEL BOUNDARY: explicit text, streaming, batch, embedding, vision/caption, VQA, OCR, STT, tools, healing, and simulation configurations propagate typed load/inference/resource failures instead of ever substituting a deterministic engine; an unconfigured capability fails loud (`ModelUnavailable`/`SimulationUnavailable`/`SemanticJudgeUnavailable`, and `SttError`/`VisionError` for multimodal compose), and the built-in deterministic engine runs only under the explicit `[engine] deterministic = true` (or `SEMA_DETERMINISTIC=1`) opt-in, never as a fallback for a configured-but-failed backend; a selected provider is definitive. Model decisions journal the exact provider or full manifest identity. Project artifacts and multimodal inputs are bounded retained descriptors/private snapshots; production native selection performs no HF download/cache write, and non-generation repository IDs fail typed. Remote HTTP(S) batches are effect/policy authorized, bounded, strict-schema, atomic, preflighted and account every attempt. The manifest-bound offline TinyLlama E2E matches two deterministic CLI runs against strict runtime output and typed negative probes. Empty Metal enumeration falls back to CPU before Candle's panic-prone constructor, while ordinary hosts retain Metal. Independent final reviews report no remaining P0/P1 in this bounded surface. Clean-machine platforms, complete license/provenance, non-generation bundles, CPU/device breadth, performance, and redistribution remain open.
- COMPILE-TIME NO-JOURNAL: `no-journal` builds use zero-sized `Journal`/`RunContext`, skip run ids, nonce/digest/path/buffer/writer/source-snapshot construction, return `None` journal paths, and truthfully expose `JOURNAL_AVAILABLE=false` through direct or dependency feature activation. Debug/replay, persistent patch/revert, and isolated agent fan-out fail before journal-dependent work or effectful input evaluation. Focused runtime 5/5, CLI feature truth, default patch ledger 14/14, no-journal+real-model check, and independent P0/P1/P2 review pass. The retained pre-current-repair same-source release comparison passed its strict `<1%` gates at -8.70% median / -7.79% p95 on native arm64; a current-source full-matrix rerun and other platforms remain open.
- SIMULATION PARITY: `examples/os-simulator-world-model` remains the small fail-closed convergence fixture. The second bounded workload, `examples/dentate-os-simulator`, now materializes all 96 pinned M6 episodes (four scenarios × eight seeds × solve/recovery/negative) and exactly matches one real Dentate oracle invocation in tree and VM, including entropy, VFS digests, commands, outputs, cumulative diffs, checker/reward/turn/frame order, logical clock, and 20 risk probes. Tree is 212.61 ms, VM 143.63 ms, oracle ~2.05 s; focused runtime 2/2 plus native check/strict-run/Silver assurance 2/2 pass. The entropy/digest tables are explicitly pinned fixtures; this is not yet a general interactive simulator or world-model contract.
- MANIFEST-BOUND NATIVE TEXT MODEL (partial): `packaging/models/manifest-v1.json` binds the proven TinyLlama GGUF/tokenizer to full upstream revisions, exact sizes/SHA-256, reviewed license/serialization, and immutable provenance. Installer and runtime enforce one strict bounded v1 schema and the complete 64-hex manifest digest names generation, cache, and journal identity. Generated config points only to `manifest.json`; artifact hashing/snapshot/allocation is deferred until authorized selection. Unix namespace mutation is descriptor-relative from an identity-checked no-follow root and deterministic root/parent substitution tests fail closed; Windows refuses before mutation. GGUF preflight mirrors Candle's metadata, alignment, quantization geometry, extent, raw-byte, and dequantized-allocation boundaries before model construction. Generation, embedding, simulation, tools, healing, code generation, and batch seams require `model.load` without `net.connect`; providers remain definitive and invalid provider return types fail typed. Fourteen installer, 18 model-loader, 7 provider, 3+3 bundle-config, and 15 real-model-config tests plus default/real-model all-target checks and the manifest-bound offline E2E pass. This remains non-shipping: Windows handle/reparse-point/ACL/durability parity, non-generation bundles, BLIP-large/Moondream tokenizer provenance, Python confinement, TTS fallback removal, crash recovery/cache retention, clean-machine evidence, performance, redistribution, and platforms remain open.
- PERFORMANCE BASELINE: the recorder keeps its bounded mixed FIFO batches, exact chain bytes, live barriers, and deterministic join/error propagation. Compact static/dynamic batch entries, adjacent-equal timestamp runs, fixed observe/model bodies, a one-copy semantic-operation encoder, checkpoint/completion overlap, direct top-level replay maps, and the DAP pending-control fast path preserve exact artifacts while reducing CPU and blocking time. Replay validation still enforces the exact protocol and seal/file/chain/identity checks. The v2 harness binds the exact nine-lane manifest, binary/toolchain/source/protocol/workload identity, host health, executable harness digest, raw pairs, recomputed metrics, and expected event/kind/effect/output records. Every lane requires exact 60/3 retained sampling; immutable digest-pinned budgets preserve all 14 maxima, and 42 adversarial tests pass. The first matrix (`df78b964…`) passed 5/5 fixed gates but only 12/14 budgets; the second (`9211cf72…`) passed 5/5 but only 11/14. The third complete repaired-source matrix (`f6adee4d…`, 2026-07-12T04:14:47Z) passes all 14 budgets and 4/5 fixed gates, with only event-standard p95 red at +7.97% against `<5%`. Every failure remains evidence. The current v3 consolidation is `FAIL` with preflight `INVALID` and 0/2 comparable controlled matrices; a fresh 2026-07-13 host preflight was also invalid because automatic power mode was active, load/core was 0.288 against the 0.10 ceiling, and sandboxed host probes were unavailable. No timing lane from that run is qualifying. A repeatable current-artifact overall PASS, controlled-host repeatability, and platforms remain stop-ships.
- SECURITY HARDENING: the danger floor protects protected roots and ancestors (including `.sema` and project root) for native writes; governed subprocesses fail closed without a supported sandbox launcher, while ungoverned development execution remains explicitly journaled best-effort. The parent Cortex audit is green at 0 critical, 1 warning, and 1 informational finding. Cargo-deny passes all three Rust graphs, OSV covers 11 locks, and the full 598-row non-Rust ledger has zero review debt and zero blockers; exact wheel/sdist evidence is reviewer/expiry/hash bound, and the exact cargo-dist redistribution surface remains separately enforced. Independent review approved every current sensitive source hash. The release workflow includes checksum/archive/architecture checks, a process-tree-bounded installed-CLI validator with sealed-journal replay, Unix transactional installer tests, and wired Windows PowerShell 5.1/7 lifecycle tests. Hosted execution of those jobs, signing/notarization/Authenticode, governed native-worker isolation, external trace anchoring, and unsupported-platform guarantees remain stop-ships.
- ALGORITHM PROVENANCE: `docs/THIRD-PARTY-PROVENANCE.md` now records the original archived Acklam source, its reported broad permission, two independent corroborating sources, the exact coefficient-only use, and Sema-owned surrounding logic. This closes the missing technical record, not the authorized proprietary-redistribution legal decision; public release remains blocked until that sign-off exists.
- DOCS-SITE SECURITY: upgraded Astro 5→7 and Starlight 0.36→0.41, migrated the sidebar to the current schema, and closed the known high-severity dependency finding. `npm audit` reports zero findings, and the native-arm64 production build including Pagefind passes. This is current dependency/build evidence for one target, not completion of package install/upgrade/rollback, browser, or multi-platform release gates.
- PACKAGE/INSTALL TRUTH: the package-manager lifecycle passes 9/9, including exact hash-locked PyPI state, native add/upgrade/remove/rollback, and `.sema`/`.sema/packages` symlink-root rejection. The three proprietary candidates (`sema-lang`, `sema-lang-sdk`, `sema-lang-native`) pass local sdist safe-extraction/rebuild parity and isolated CPython 3.12.12 smoke tests on macOS arm64; none is reserved or published, and the native extension is CPython-3.12-only and GIL-bound. The source installer/cargo-dist native-arm64 archive, checksum, install, replacement, and rollback evidence remains green. Owner reservation, Trusted Publisher, publish/fetch-by-digest, hosted/tag CI, signing/notarization, PowerShell, Linux/Windows, and Intel-macOS evidence remain open.
- VERIFIED SO FAR: the fresh locked native-arm64 workspace/all-target suite is green with 310 runtime units and every scientific, proof, agentic, simulator, package, debugger, and interoperability target passing. The strict scientific release gate passes under one exact CPython 3.12.12 arm64 oracle environment with PyTorch 2.12.1, NumPy 2.4.6, SciPy 1.17.1, and SymPy 1.14.0; its bounded AD, CAS, JVP, linear algebra, LP, statistics, number-theory, interpolation, sparse/complex, SVD, equation-boundary, and scientific-example lanes report zero oracle divergence or green typed-failure assertions. The current isolated release artifact (`800de46ab70e…`) passes all 35 packaged example projects. All three current-source Python candidates pass fresh sdist safe extraction, direct/rebuilt wheel semantic parity, isolated CPython 3.12.12 installation, and console/import smoke tests on macOS arm64. Grammar/Tree-sitter 83/83, debugger UI 18/18 plus real-Chrome 3/3, runtime assets 14/14, and the 110-page docs build are green on current source. The local source installer, packaged validator 4/4, real strict-run/replay smoke, all three locked Cargo graphs, cargo-deny, all 11 OSV scans, and the 598-row zero-debt/zero-blocker license gate pass. Prior performance, VS Code, and TinyLlama runtime evidence remains bounded to its recorded source/target; the current performance preflight is invalid and qualifies 0/2 matrices. General scientific/CAS breadth, governed-native-worker and Lean isolation, external anchoring, hosted registry, general simulation APIs, controlled performance, package legal/signing, and multi-platform evidence still block shipping.


## 2026-07-10 Native @inject dependency injection + config source aliasing (D82) — DONE (search 33/33; full cargo suite 64 green)
- Context: sema-search review follow-up. Even with dynamic dotted config, `cfg: SearchConfig` still threaded through every `run_*`/`write*` signature + call. The user wanted Spring-style managed-singleton injection at the signature via a native `@inject` decorator (callers omit the dep), plus `source ... as <alias>` sub-namespacing to avoid multi-config root collisions. Decision D82.
- @INJECT (parser `inject_args` + decorator.rs `inject_targets` + calls.rs `inject_trailing` + typecheck): `@inject(name: Type, ...)` (named) or `@inject(Type, ...)` (shorthand, trailing by position) on a `def` fills those params from `suite_instance` (the cached managed singleton) at call time — supplied as a keyword arg BY PARAMETER NAME (robust for positional + keyword callers); an explicit arg overrides; injected params must be TRAILING (loud `sema check` + runtime error otherwise); the checker marks injected params optional so `run_deep("q")` type-checks. Native (lowercase) decorator resolved by the runtime, distinct from user `def` decorators (D70). Injection resolves under the config/DI boundary → the decorated fn need not gain fs.read/env.read.
- SOURCE ALIAS (parser directive `as` + calls.rs source loop): `source <kind> ... as <alias>` nests the overlay under `<alias>` (`cfg.<alias>...`), for any source kind. EBNF/`sema.ebnf` + LANGUAGE §6 updated (`config_source ... [ "as" IDENT ]`).
- APP: search dropped ALL `cfg` threading — `@inject(cfg: SearchConfig)` on run_basic/fast/deep, search_one, run_search, run_workflow, write/write_full/write_basic/write_section, serve_api; call sites simplified (`run_workflow(query, smode, wmode)`, `serve_api()`, internally `run_deep(query)`); grep confirms zero `cfg` pass-through remains in search/src.
- GATE: `cargo build --release` green; full `cargo test -q` 64 suites, 0 failed; `grammar/check-drift.sh` in sync; a standalone @inject example verified positional/keyword/shorthand + aliased `cfg.app.*` + the non-trailing negative check; search `sema check` clean + `SEARCH_FIXTURES=1 assure` 33/33 + `run` full report. FOLLOW-UP: tree-sitter parser regeneration (`tree-sitter generate`; CLI unavailable here) for the `@inject(name: Type)` decorator-arg + `source ... as` highlighting — grammar.js kept at its committed state so the generated artifacts (parser.c/grammar.json/node-types.json) stay consistent; the hand-parser + EBNF sketch + prose are authoritative.

## 2026-07-10 sema-search config review: dynamic config + physical subfolders/tests + bind host + C-bridge arm64 — DONE (search 33/33; full cargo suite 64 green)
- Context: continued sema-search review. The user wanted config to be SCHEMALESS — point at a YAML/JSON and get dotted access + editor IntelliSense WITHOUT a hand-written typed schema (explicitly NOT compile-time typed) — plus logical `src/` subfolders + a dedicated `tests/`. Decisions D79–D81.
- ① DYNAMIC CONFIG (D79, calls.rs `build_config_group` + `dict_to_record`): a `config` declaring only `source` directives injects the merged overlay AS a nested `Value::Struct` inferred from the files (scalars keep YAML-inferred types; nested maps recurse; lists element-wise); no unknown-key guard / no coercion. Typed configs (declared fields) unchanged. The search app dropped its ~50-line schema; all default VALUES now live in `config/default.yaml` (single source of defaults), with the demo profile + `SEARCH_CFG_` env still layering on top.
- ② LSP INTELLISENSE (D79, sema-lsp/lib.rs): `cfg.<path>` completes fields by project-scanning for the `config` decl + its `source` file and walking a narrow in-LSP YAML/JSON key scanner (no sema-runtime dep); head var resolved via param type, sole-config fallback restricted to config-ish names so unrelated `x.` chains get nothing. VERIFIED over a scripted LSP session: `cfg.`→top-level keys, `cfg.modes.`→[deep,fast], `cfg.search.`→section keys, `response.`→none.
- ③ RECURSIVE MODULES + tests/ (D80, loader.rs): `src/` walked recursively (physical grouping, stems globally unique, dup = loud error); `tests/` loaded for check/assure only (not run). One shared `discover_project_modules`; deterministic stem-sorted order (an early miss dropped the sort → reordered modules → broke a provider-order-sensitive test until restored). search/src regrouped into model/reasoning/retrieval/generation/orchestration/report/server; the e2e test moved to tests/. Imports resolve by last segment, so they were rewritten to the folder-qualified `from search.<sub>.<stem>` form (self-documenting; resolves to the unique stem).
- ④ BIND HOST (D81, prelude.rs `http.serve` + std.web `serve_on`) + C-BRIDGE ARM64 (cabi.rs): `http.serve(port, handler, host?)` takes an explicit host (no hidden env read); the container sets `cfg.server.host=0.0.0.0` via the config env source. Also fixed a pre-existing C-bridge bug — `cabi.rs` passed clang `-arch aarch64` (Rust's arch name) where macOS clang wants `arm64` — mapped it, restoring the hybrid-interop example.
- GATE: `cargo build --release` green; full `cargo test -q` 64 suites, 0 failed; `grammar/check-drift.sh` in sync (runtime + LSP only — NO new syntax; `config`/`source`/`inject`/`http.serve` all pre-existed, tree-sitter/VS-Code untouched); search `sema check` clean + `SEARCH_FIXTURES=1 assure` 33/33 + `run` full HRV report; typed-config regression clean (finops-ledger, semantic-library check clean).

## 2026-07-10 Official Native Agents & Durable Circuits guide — DONE
- SITE: published a first-class narrative guide at `/guides/agents-and-circuits/` covering typed declarations, canonical `parallel` fan-out/fan-in, owned tasks, branches and gates, bounded dynamic specialists, monotonic authority, durable resume, and the standard role/pattern libraries.
- DISCOVERY: added the guide to the official sidebar and landing page, linked all three worked projects from the example tour, and distinguished native multi-agent orchestration from the lower-level single-agent loop guide.
- VISUALIZATION: documented how ordinary Sema derives fork, merge, decision, loop, task, and gate topology. The text explicitly marks the Cortex/OMP viewer as planned and preserves the no-extra-CLI/no-second-scheduler decision.
- GATE: `npm run build` regenerated the language, grammar, stdlib, and example reference and built 94 pages including the new route; `grammar/check-drift.sh` is clean; Tree-sitter parses 75/75 examples plus 5/5 corpus files. The existing arm64 Pagefind warning remains non-fatal.


## 2026-07-10 One contextual `parallel` surface + circuit observation ABI — DONE (syntax shipped; viewer ABI frozen)
- SURFACE: removed the redundant `par` form from AST/parser/LSP/Tree-sitter/TextMate/grammar/stdlib/examples/generated docs. `parallel [expr for ...]` is the ordered comprehension spelling and lowers to the existing structured parallel-comprehension IR; explicit `parallel xs map/filter/find/any/all/reduce` and `parallel stream` remain unchanged. `par` is once again an ordinary identifier, covered by a parser regression.
- RUNTIME: the optimized `parallel [agent(x) for x in xs]` path still dispatches static read-only/disjoint agents through isolated child sessions and conservatively serializes unsafe work. The AST/runtime name is now `ParallelComprehension`; no compatibility alias or silent fallback remains.
- OBSERVABILITY DESIGN: RT-17/OQ-48 freeze one redaction-safe circuit observation ABI with work/dependency identity, derived titles, fork/merge membership, selected decision arms, gate state, budgets, artifacts, timing, stalls, and resumable event cursors. No display keywords or new CLI: the planned UI extends `cortex agent watch` and Cortex Control; OMP is only a thin hook/view adapter over the same data and never owns scheduling.
- COHERENCE FIX: `sema assure` now matches §5.15 and the static checker by exempting DI `provide` factories from silver effect-row requirements because their grammar has no row slot; regression coverage added.
- GATE: debug/release builds, full cargo suite, focused parser/agent/assure tests, grammar drift, Tree-sitter 80/80, VS Code compile, docs generation/build, and check + strict run + silver assurance for all five affected projects are green. The docs build retains its pre-existing non-fatal arm64 Pagefind/EBNF-highlighter warnings.


## 2026-07-10 Native agents + durable circuits (§5.54) — DONE (full workspace green, 0 warn)
- LANGUAGE: added only the soft keywords `agent` and `circuit`, with structured AST nodes, function-shaped typed I/O, derived agent effects, `use tools`, agent/circuit budgets, contracts, LSP/reflection/docs, Tree-sitter, and VS Code parity. Silver assurance requires agent `model_calls` and bounded dynamic-circuit `agents`/`spawn_depth`.
- RUNTIME: agents own the bounded model/tool loop; `spawn` returns owned `Task` handles; read-only `parallel` work runs in isolated child SEMA sessions with serialized packets and enclosing-budget charges. Recursive `WorkTree` scheduling provides ready frontiers, child grafting, depth/count/stall bounds, parent-after-descendant completion, cancellation propagation, and no orphan tasks.
- DURABILITY: circuit runs persist atomic state, segmented JSONL journals, content-keyed leaf memos, and content-addressed artifacts under `.sema/runs`; stable leaf identity supports conservative semantic invalidation, read retry, completed-leaf replay, and `NeedsReconciliation` for ambiguous writes. Added `sema circuit run|resume|list|show|cancel`.
- DELEGATION: `Agent.build` validates fixed typed envelopes, model/tool/policy/budget ceilings, and child pools. General staged `Code[T]` admission is live; `Code[Agent[I,O]]` requires an explicit envelope and execution requires exact `code.exec("agent-sandbox")` plus `agent.spawn`. Cortex maps the latter narrowly to `sema.effect.agent.spawn`.
- LIBRARY/PROOF: shipped universal roles, coding presets, circuit/completion combinators, and research, software-delivery, and failed-theorem scientific examples. Gate: workspace build + real-model build, full cargo suite, 22 focused agent/staging tests, 80/80 Tree-sitter corpus/examples, grammar drift, VS Code compile, Cortex Python 32/32 + control-plane 6/6 policy tests, and all three examples check + strict-run + silver assure. Also made macOS C bridge caches target the running interpreter architecture so the full example gate is cross-architecture safe.


## 2026-07-10 Native config `source`s made LIVE + std-only YAML (§5.15) — DONE (62 suites, 0 warn)
- Context: driven by the sema-search config review — the `config` construct resolved to a typed, dotted-access, injectable value but its `source yaml/json/toml/env/cli` directives were INERT ("tier-0, defaults only"), so a program saw only declared defaults and the app hand-rolled string dot-path readers (`walk("modes.deep.max_iters")`) over `json.decode`. Made the sources real (decision D78), same "flagship surface was inert" pass as D74–D77.
- ① NEW std-only YAML value parser (crates/sema-runtime/src/yaml.rs) mirroring json.rs: block mappings/sequences (incl. sequence-of-mappings), flow `[...]`/`{...}` (JSON-compatible), scalars with type inference (int/float/bool/null/quoted/plain), `|`/`>` block scalars, `#` comments, single leading `---`. Errors LOUDLY (never silent-partial) on anchors `&`/aliases `*`/tags `!`/merge `<<`/multi-doc/tab-indent. 8 unit tests. Exposed `yaml.decode`/`yaml.loads` (string) + `yaml.parse`/`yaml.read` (file, fs.read-gated, loud on unreadable) native ops.
- ② config `source` directives now load+overlay (calls.rs `build_config_group` rewritten + new `load_source`): file (yaml/json) read+parsed; `env prefix "P"` (suffix `__`→nested dotted path); `cli` (`path=value` list); precedence defaults < file < env < cli, deep-merged onto the declared tree. Overlay scalars type-coerced to the declared field type (`coerce`, lossless widenings only); an incompatible type OR an unknown *file* key → loud `ConfigValidationError`; a missing required file → `ConfigError` unless `optional`; `where`/`require` validated on the FINAL overlaid values.
- ③ config-source reads run under a synthetic one-effect boundary frame (`gate_config_effect`) so `fs.read`/`env.read` are attributed to the config declaration, not the injecting caller (§5.15 "config reads belong at config boundaries"); policy+governance still apply (finops LedgerOps gained `env.read` for its `source env`). Path/prefix exprs eval under the caller row — no effect smuggling.
- VERIFIED: e2e Sema program (yaml+comments overlay + int→float coerce + nested dotted access + env override top-level & nested `__` + unknown-key + type-mismatch all correct); finops-ledger (config+inject+policy) runs to completion; `sema check`/run clean. GATE: `cargo build -q` (workspace+release) 0 warnings; full `cargo test -q` 62 suites green; `./grammar/check-drift.sh` in sync (runtime-only — config/args/container/inject keywords + grammar pre-existed; `yaml` is a namespace not a keyword; tree-sitter/LSP/VS-Code untouched).

## 2026-07-09 `simulate def` schema hints made structural (nested / list returns) + list-field coercion — DONE (full suite green, 0 warn)
- Context: continued sema-search pressure test on the REAL path (live DuckDuckGo + gpt-5.5 via `codex exec`/`cortex ask`). The full research-report path exposed three genuine runtime gaps in the `simulate def` generation seam; all fixed for real (decision D77).
- ① `simulate def -> list[T]` emitted only "Respond with JSON of type list" — no element schema — so the model guessed field names and `list[Fact]` extraction validated to facts=0; a plain `-> Struct` and nested structs likewise got no field guidance below the top level. FIX (engine.rs `render_simulate_prompt` + new `type_schema`): the return-schema hint is built structurally from `def.ret` — a struct expands to `{"field": type, …}`, a `list[T]` to `[<T schema>]`, recursively — so e.g. a `TableSet` renders `{"tables": [{…, "rows": [{"id": int, "cells": [str], "fact_ids": [int]}], …}]}` and real gpt-5.5 fills the exact nested shape (VERIFIED: facts 0→35; table rows populate).
- ② The recursion first used a fixed depth cap (>=4) that TRUNCATED legitimately-nested schemas (TableSet→tables→Table→rows→Row hit the cap → bare `[Row]` → model omitted `cells` → empty table rows). FIX: replaced the depth cap with CYCLE detection — a `seen` path set stops only on a genuinely self-referential struct, plus a len-16 backstop — so nested schemas expand fully while staying finite.
- ③ `coerce_to_type` for a `list[T]` field returned a non-array JSON value unchanged (scalar/object), so a real model returning e.g. `fact_ids: 3` produced a non-iterable and crashed a downstream `for` (`TypeError — fn is not iterable`). FIX (interop.rs): a list field ALWAYS decodes to a list — a non-array value becomes an empty list (no fabricated typed contents). `type_arg` exposed `pub(crate)` for the schema builder.
- GATE: `cargo build -q` (workspace + release) 0 warnings; full `cargo test -q` green; `./grammar/check-drift.sh` in sync (runtime-only — no grammar/AST/keyword change, tree-sitter/LSP/VS-Code untouched).

## 2026-07-09 `simulate def` runs through the generation seam + `http.serve` full request/response (§5.5, §5.34) — DONE (full suite green, 0 warn)
- Context: driven by the sema-search app (a from-scratch Sema research-agent build), which pressure-tested two flagship surfaces and found them inert. Both fixed for real; decisions D74 (simulate) + D75 (http.serve).
- **HISTORICAL, SUPERSEDED by the current NO SILENT MOCK FALLBACK contract above:** ① `simulate def` was a PURE MOCK schema-fill (engine.rs `build_base_result`) that ignored `@provides("generate")` AND the real GGUF model — so the flagship neurosymbolic construct could be neither model-backed nor tested with a fixture provider. The first repair routed a configured backend through `simulate_generate` but still retained an implicit no-backend schema-fill. That intermediate behavior is no longer live: schema-fill now requires explicit deterministic-engine opt-in, while absent/failed real or provider backends fail typed (`SimulationUnavailable`/`SimulationFailed`).
- ② `http.serve` (§5.34) parsed only the GET request line — no body, no headers, hardcoded `200 OK application/json` — so a POST JSON API with `X-API-Key` auth + validation was impossible. FIX (prelude.rs `read_request` + serve arm): read the full request across packets (headers to CRLF-CRLF, then Content-Length body), expose `{method, path, query, body, headers}` (headers lowercased); the handler returns EITHER a `str` (→ 200 JSON) OR a dict `{status?, content_type?, headers?, body?}` for full control (auth 401s, 400/422, CORS, base64-in-JSON PDF). Backward compatible. VERIFIED end-to-end with curl: missing key → 401 Unauthorized; valid key + POST body → 200 + echoed body + custom `X-Test` header.
- ③ Capability providers (`@provides`) were effect-checked against the immediate CALLER's row, so a `@provides("generate")` needing `env.read`/`model.invoke` (and the documented `@provides("embed") !{proc.run}`) was `Denied` when dispatched from a narrower context. FIX (calls.rs `call_provider_fn` + capability.rs): the runtime pushes the provider's OWN declared row as the active frame before the call, so caller-containment passes while the provider's `check_effects` + per-op checks still enforce/journal its row (D76). Providers are capability implementations the runtime invokes; their effects are legitimately broader than a caller's. VERIFIED: the sema-search fixture `@provides("generate")` (env.read + model.invoke) now runs; the agentic search loop produces facts=16/states=2/confidence=0.7 end-to-end.
- ④ Stdlib: added `dense_renumber(used_ids) -> dict` to `std.provenance` (stdlib/sema/provenance.sema), completing the citation lifecycle build_url_to_id (local→global) → rewrite → dense_renumber (global→dense 1..N) — replaces hand-rolled source renumbering. sema-search's renderer consumes it directly. Additive; provenance example + full suite still green.
- GATE: `cargo build -q` (workspace + `--features` release) 0 warnings; full `cargo test -q` green; `./grammar/check-drift.sh` in sync (no grammar change — both are runtime-only). No new keywords/AST, so tree-sitter/LSP/VS-Code untouched.

## 2026-07-09 REAL declarative-bridge execution: Python + TypeScript + C (§5.10) — DONE (264 tests, 0 warn)
- User: validate hybrid-interop bridges.sema truly loads/runs real TS/Python/C — then "make it real" (option 1). Prior state (native.rs tier-0): `bridge`-exposed defs were SYNTHESIZED to the return type (or a few hardcoded Rust kernels); the .py/.ts/.c files were never loaded. Proven by a tamper test (throwing sentinels → byte-identical Sema output) + the missing .a archive.
- **HISTORICAL, SUPERSEDED by fail-closed native dispatch:** NEW crate::interop (interop.rs) made `call_bridge` intercept the old kernel/synthesize fallback and added bridge-aware JSON marshalling/coercion. The intermediate toolchain-absent behavior journaled `bridge.unavailable` and degraded outside `SEMA_STRICT`; current dispatch instead returns a typed bridge error in every mode, and plain ports without an admitted translation return `PortedError`. Foreign throws remain propagated and no foreign return is synthesized.
- PYTHON (interop.rs + pybridge.rs): `python.inline` (file `from "…py"`) + `python.isolated` (inline `begin python`, dedented) run in the persistent worker via new `defmodule`/`modcall` ops; module source loaded once (bridge_loaded set).
- TYPESCRIPT/JS (jsbridge.rs): persistent Node worker (JSON-lines, `node --input-type=module -e`) dynamic-imports the `.ts` (Node ≥23 native type-strip) via canonical abs path and calls the export. `node.bin`/$SEMA_NODE configurable.
- **HISTORICAL, SUPERSEDED by the private-unlinked C boundary above:** the first C ABI slice compiled sibling `.c` files into a persistent `.sema/native` path and rebuilt on mtime. The live implementation no longer trusts that cache: it loads a verified private unique artifact, immediately unlinks it, keeps only an interpreter-local handle, derives supported trampolines from the declaration, and rejects in-process C under governance and DAP pending an isolated worker.
- Example bridges.sema C bridge now `from "…c"` (drops the fake .a + placeholder sha256). sema.toml note flipped illustrative→executable. native.rs header corrected.
- VERIFIED: `SEMA_STRICT=1 sema run examples/hybrid-interop` completes (all 3 real; journal bridge.call lang=python/js/c + bridge.compile). Triple tamper (py token→4242, ts score→0.33, c cosine→0.777f) → Sema reflects each (c_distance=0.7770000100135803, the f32-precision tell). tests/interop_bridges.rs (4, toolchain-gated skip). cargo test 264/0, cargo build 0 warn, grammar drift green.

## 2026-07-09 Implemented the 3 remaining partial constructs: monitor drift + protocol + collector — DONE (59 suites, 0 warn)
- User: implement all 3 marked-partial features for real, tested. New module crates/sema-runtime/src/suites_rt.rs (+ Interp fields monitor_state/collectors/protocols; SuiteInfo now #[derive(Clone)]).
- ⑨ MONITOR drift (§5.9): conformal TEST MARTINGALE. run_monitors(fn, result) after call_fn returns Ok(v); scalarize(v) (bool→0/1,int/float,str→len,list→mean; else undecided). Power martingale M *= ε·p^(ε−1), ε=0.5; p = RANDOMIZED conformal p-value = (#{s>x}+U·#{s==x})/n over stream history, U=deterministic hash_unit (RNG banned) → p~Uniform under null so stable stream doesn't decay/false-alarm; surprising x→p≈0→M explodes. WARMUP=5. threshold=1/alpha (alpha from `test conformal_martingale(alpha=)`). Cross → on drifted: block runs; unscoreable → on undecided:. NOTE first cut used mid-rank p=0.5 → constant stream decayed M (masked drift); fixed with randomized p. VERIFIED: 25 zeros→shift to 100 drifts; constant/noisy-stable no false positive.
- ⑩ PROTOCOL session types (§5.12): register_protocol builds state machine from `transition` directives (from=args[0], to=`to` kwargs, payload type dropped — fine for state check; first from = initial). protocol namespace ops: open(name)→Session struct{protocol,state}, step(s,to)→checked (illegal → ProtocolViolation), state(s), can(s,to). VERIFIED legal path + illegal rejected.
- ⑪ COLLECTOR retention/export (§5.16): register_collector parses fields (mode + retention cap from source-line text since not in FieldDecl AST) + export directive. record_tap → collect_tap buffers per field: mode set=dedup else append; ring cap keeps last N. flush_collectors (run_project_impl before run_end) writes .sema/collectors/<name>.json with values+mode+dest. VERIFIED ring(3)=[3,4,5], set=[a,b], export file written. Networked wandb push = local write + dest recorded (honest boundary).
- tests/suites_runtime.rs (4). 59 suites, 0 warn, examples pass. §5.9/5.12/5.16 + REVIEW-CONSISTENCY updated (all partials→REAL). RECONCILED + committed together with concurrent durable-patch-ledger work.

## 2026-07-09 Durable patch ledger + 3-way heal-apply config — self-heal patches survive restarts — DONE (237 tests, 0 warn)
- User: implement the durable patch ledger so live self-heal patches PERSIST across restarts + make it configurable (allow persistence | in-process only | not at all) so tests aren't perturbed by a stray ledger.
- 3-WAY CONFIG (config.rs): `HealApply` enum Staged(default)|Live|Persistent, `[heal] apply = "staged"|"live"|"persistent"`. `Staged`=no live patch; `Live`=in-process hot-swap EPHEMERAL (no ledger, restart=base); `Persistent`=live + durable ledger + replay. Replaced the old `live_patch: bool`. Env `SEMA_HEAL_LIVE=1|live|persistent` overrides. interp: heal_mode()/live_patch_enabled()/persist_enabled().
- LEDGER (new ledger.rs, versioned-overlay §5.11): `.sema/patches/ledger.jsonl` (append-only, HASH-CHAINED index, one metadata record per patch/revert) + `<id>.sema` per patch source. `persist_patch` (writes source + chained index record + journals modification patch.persisted), `replay_patches` (at load, install active patches = those after last revert marker, in order → base+overlay; gated persist_enabled), `revert_patches` (append revert marker = durable clear; next load runs base), `active_patch_ids`. Cross-restart hash chain continued from last line.
- WIRING: install_patch_source now returns Vec<String> (names, for ledger); new `apply_live_patch(module,source,reason)` = install + persist(if persistent). code.hotpatch→apply_live_patch (journals mode); heal-live→apply_live_patch. New ops code.revert()/code.patches(). loader Pass 2d: replay_patches() before top-level run. journal fnv1a/now_epoch/run_id → pub(crate).
- DEMO: greeting()="v1" base; RUN1 (persistent) hot-patches→"v2" + writes ledger; RUN2 (fresh process) ledger replays at load→greeting already "v2" (survived restart, base source on disk untouched). Under live: same v2 in-process but NO ledger, restart=v1. Under staged: denied.
- TESTS: tests/patch_ledger.rs (5): persistent survives restart (Session::load replays), live ephemeral (no ledger + restart=base), revert durably clears, ledger hash-chained + stable ids, staged never persists. 237 total green (was 232). Existing live_patch.rs "live" tests now ephemeral → still pass.
- DOCS: LANGUAGE §5.11 (3-way apply + ledger + code.revert/patches; corrected "durable ledger remains design-level" → now implemented) + config §5.38 3-way `[heal] apply`.
- NOTE: `.sema/patches/` is durable runtime state (under gitignored `.sema/`). In-process revert doesn't un-swap this session (needs reload) — honest. One decorators test flaked once under heavy parallel load (passes 3/3 alone; pre-existing, not from this change).

## 2026-07-09 Live in-process code hot-swapping (the frontier) — gated self-modification — DONE (232 tests, 0 warn)
- User: make it parameterizable to allow REAL-TIME code rewriting in production — the runtime rewrites its own running code and uses the new version — enabled/disabled by design choice.
- FEASIBLE because the runtime is a tree-walker resolving functions by NAME per call, and `Env` frames are `Rc<RefCell>`-shared → re-declaring in the module frame hot-swaps a fn (executing call finishes old body, next call runs new — Erlang-style).
- ENGINE (interp.rs): `install_patch_source(module, source)` = parse Sema source → replace FnDefs in the live module env + methods (register_method now pub(crate)). `live_patch_enabled()` = `[heal] apply == "live"` OR `SEMA_HEAL_LIVE=1`. FnVal gained a `captured` field (concurrent closure work) → set None.
- GATE (config.rs): `[heal] apply = "staged"(default) | "live"` → `Config.live_patch`. Off by default.
- PRIMITIVE (native_ops code_op): `code.hotpatch(source)`/`code.reload` — gated (denied+journaled `decision hotpatch verdict=denied` when off), else installs + journals `modification code.hotpatch status=applied`. Needs `code.patch` effect.
- HEAL-LIVE (calls.rs): run_heal_gauntlet now returns bool + emit_heal_suggestion returns the source; when all gates hold AND live enabled, it `install_patch_source`s the healer's proposed fix (status=applied vs staged) and exec_supervise RE-RUNS the work once (heal_used flag, bounded) with the patched code. DEMO: buggy `risky()=1/(7-7)` + `@provides("generate")` returning a fixed `risky()=42` → restart→heal→gates pass→hot-swap→re-run→"risky() returned 42". With live off: same gates pass but status=staged, recovers via fallback.
- TESTS: tests/live_patch.rs (4): hotpatch swaps when enabled (returns 21 = new+old), denied by default (+journaled), heal-live applies+reruns (modification status=applied, verdict=applied action=retry, NO fallback), heal stays staged when live off (status=staged + fallback). 232 total green.
- DOCS: LANGUAGE §5.11 rewritten (gauntlet + staged/live `[heal] apply` switch + code.hotpatch; corrected the old "runtime never rewrites running code" line), config §5.38 `[heal]`. HONEST scope: in-process for the running session; durable cross-restart patch ledger stays design-level. SAFETY: loud explicit opt-in; a program with no supervise + no code.patch + apply unset can never self-modify.

## 2026-07-09 `sema check` unrecognized-directive warning + remaining silent-skip fixes — DONE (57 suites, 0 warn)
- User: implement the review recommendation + fix all remaining silent-skip issues.
- RECOMMENDATION DONE: `sema check` now warns on directive-shaped statements in a `def`/`simulate def` body whose name no runtime handler recognizes — the permissive-parser silent-no-op footgun (typo `esnure false`, or misplaced suite clause `allow:` in a def → inert directive, no effect). check.rs unrecognized_directives + recursive check_dir_block/stmt (walks def bodies + nested if/while/loop/for/with/match/expect/nested-def). KNOWN_DEF_DIRECTIVES allow-list = supervise/scope/solve/budget/use/repair/differential + heal/restart/fallback/enter/lane/rollout + role/text/on/handle → ZERO corpus false positives (found+fixed 2 real gaps: rollout in heal:, differential in ported def). Catches esnure + misplaced allow. tests/unrecognized_directive_check.rs (3).
- SILENT-DROP FIX: simulate `use template`/`use protocol` were dropped → now journaled `simulate.use` (context transition still driven; only `use context` was handled before). engine.rs.
- RECONCILED with concurrent work (parallel actor, uncommitted in shared tree): heal gauntlet is now REAL (run_heal_gauntlet executes require gates + rollout, records EU AI Act substantial-modification) → updated REVIEW-CONSISTENCY heal classification partial→REAL. Committing together per standing instruction.
- Remaining partial (documented, journaled, NOT silent — roadmap features): monitor drift + on-drifted, protocol session-type transitions, collector retention/export. Not faked.
- 57 suites, 0 warn, grammar synced, all 12 examples strict pass, 0 corpus unrecognized. §3.6 doc + REVIEW-CONSISTENCY updated.

## 2026-07-09 Audit journal (EU AI Act) + real heal gauntlet + supervision decisions — DONE (225 tests, 0 warn)
- User: (1) inject a failure to watch restart→fallback escalation; (2) make `heal` actually run; (3) expand the journal — timestamps + EU-AI-Act-grade decision/audit records, configurable presets, performant default. Researched EU AI Act Art. 12 (record-keeping over lifetime for 3 purposes — risk/**substantial-modification**, post-market, operational monitoring), Art. 26(6) (retain ≥6mo); logs must reconstruct individual AI-assisted decisions.
- JOURNAL (journal.rs rewrite, §6.5/§6.6; historical implementation): `JournalLevel` presets Off/Minimal/Standard(default)/Audit via `[journal] level` in sema.toml. Every record gets monotonic `seq`+epoch `ts`; decision/lifecycle records add ISO-8601 UTC `time` (std-only Hinnant civil-from-days, no chrono); this milestone's audit chain used FNV-1a (`prev`+`hash`, order-sensitive), later superseded by D84's per-record SHA-256 chain plus exact-byte readback. New methods: `decision()` (standard+), `modification()` (substantial-modification = Art.12(a)), `run_start`/`run_end` (period-of-use). Preset gates overhead (hot-path `record` stays cheap; ISO/hash only where it matters). retention_days default 186.
- DECISIONS wired: model.invoke (model id+seed+prompt/output preview, interp.agent_generate), policy allow/**deny** (verdict+reason, calls.check_effects), degrade (interp.degrade), + run boundaries (loader run_start/run_end). New `preview()` helper (bounded, whitespace-collapsed).
- HEAL GAUNTLET NOW EXECUTES (calls.exec_supervise + new run_heal_gauntlet): restarts→decisions; on exhaustion the heal captures budget/window, model-proposes a fix, then EVALUATES each `require` gate (journals gate+result), and if ALL pass records a `modification heal.patch accepted status=staged` + logs each `rollout` stage (shadow→canary→full); else `heal rejected`. Honest: patch is STAGED, current run still recovers via fallback (live-code apply = external path). Demo: `100/(5-5)` in a supervised block → 2 restarts → heal attempt → 3 gate evals (2 fail via extern stub) → rejected → fallback → run.end ok, all hash-chained.
- TESTS: tests/journal_audit.rs (8: presets off/minimal/standard/audit, hash-chain links, decision records, restart→heal→fallback trail, accepted-heal modification+rollout) + 3 journal unit tests (iso8601 known epochs incl leap day, level parse, hash determinism). RACE FIX: run_with dir needs an atomic uniquifier (two tests sharing a hashed tmp root clobbered under parallel load).
- DOCS: RUNTIME §6.6 (audit-level table + EU AI Act Art.12/26(6) mapping table), LANGUAGE §5.38 config `[journal]`, trial-safety/sema.toml → level=audit (re-run = 22 hash-chained records + compliance header). Sources: artificialintelligenceact.eu/article/12.

## 2026-07-09 Consistency/silent-no-op review + fixes + VS Code extension v0.2.0 installed (55 suites, 0 warn)
- User: whole-language reflection — are keywords compatible / contradicting / SILENTLY SKIPPED (worst case: parses but no effect/impl)? Don't remove/consolidate; reflect + fix silent skips; upgrade code to new syntax; revise grammar + VS Code ext and INSTALL it.
- AUDIT (subagent + my probes) → docs/REVIEW-CONSISTENCY-2026-07.md: construct-by-construct table (REAL / JOURNALED-ONLY / NO-OP / BY-DESIGN) with file:line. Confirmed empirically.
- FIXES (silent skips):
  1. policy `examples:` were DECORATIVE (NO-OP) → now VERIFIED at load: PolicyVal gains examples_allow/deny; parse_policy collects them (collect_examples handles allow/DENY — examples use `deny` not `forbid`); policy_admits() reuses runtime verdict (path forbid/allow-set + net.connect endpoint); verify_policy_examples errors on contradiction. ONLY direct-effect examples checked (is_effect_path); function-call examples (write_book) SKIPPED (need effect inference) to avoid false positives. Verified: contradictory deny→error; all 12 corpus examples pass. tests/policy_examples.rs (3).
  2. `simulate def` `budget tokens=,time=` was NO-OP (not even journaled) → now journals `simulate.budget` (advisory under mock; enforced on real-model path). engine.rs comment fixed (was overstating sem "for effect").
- DOCUMENTED-as-partial (honest, not silently pretending): monitor body (drift/on-drifted never runs), supervise heal: body (require/rollout never runs), protocol transitions (never checked), collector export/retention (tap only journals), simulate use template/protocol, sem-under-mock, check-non-fatal-by-design, `~=` vs semantic.similar use different similarity fns. Top recommendation: `sema check` warning for unrecognized directives in def bodies (the permissive-parser typo footgun) — deferred (needs curated known-set).
- VS CODE EXT v0.2.0: tmLanguage + LSP KEYWORDS gain loop/until/max_iters/meter (cluster/dedup covered by semantic.<verb>); packaged (vsce) + `code --install-extension` → sema-project.sema-language@0.2.0 installed (editor is Cursor). 
- CODE UPGRADE: research-agent already uses `loop until`; stdlib whiles are genuine (insertion sort / combinator) — left. Corpus already clean.
- 55 suites, 0 warn (default+real-model), 0 dead_code, grammar synced, all 12 examples strict pass. §5.8 doc (examples verified).

## 2026-07-09 `loop until` surface syntax + multiline sem/text/justification (54 suites, 0 warn)
- `loop … until <cond> [max_iters <n>]:` — real STATEMENT (was silently swallowed as an inert directive → no-op; classic silent-ignore). AST StmtKind::LoopUntil{cond, max_iters:Option, body}; parser arm on word "loop" + peek "until" (before directive path); interp exec_stmt = do-until (run body, i++, check cond; bounded by max_iters else 1M guard; break/continue honored). Mirrored While in typecheck/assure(count+mutate)/calls(is-real-body matches!). VM: unknown stmt → Unsupported → tree-walker fallback (safe). tree-sitter loop_until_statement added. EBNF unchanged (sketch omits while/for/if too → drift stays green). VERIFIED: basic n=3, max_iters cap=5, cond-before-cap k=2, break b=4.
- MULTILINE sem/text/justification: ALREADY WORKED via triple-quoted strings (they lex to one Str; sem/text/justification take a string expr). User didn't know. VERIFIED text """l1\nl2""" in a template captured both lines (has_first/has_second true). Documented in §5.5 + added test. No code change needed — just docs+test.
- research-agent app refactored to USE `loop until` (imperative belief loop, dropped loop_until combinator + SearchState) → same result (70% conf, stopped_iter=3), cleaner. loop_until combinator still in std + tested by loop/ port.
- tests/loop_until_syntax.rs (5: basic/max_iters/cond-beats-cap/break/multiline-text). 54 suites, 0 warn, grammar synced, all examples strict pass. §5.5 (multiline), §5.29 (loop until) docs; design doc ④ shipped. ALL requested items now complete.

## 2026-07-09 Cross-run cache (memoize_disk) + research-agent APP on the stdlib (53 suites, 0 warn)
- CROSS-RUN CACHE (the "remaining item"): std.cache.memoize_disk persists JSON results under .sema/cache/<hash>.json keyed by (fn,args); a 2nd process reuses them. New builtins: `hash(v)->int` (fnv1a>>1, non-neg, deterministic) + `json.stringify/dumps/encode(v)->str` (wraps json::to_json) + `json.decode/loads(str)->value`. VERIFIED across two separate `sema run` processes: body runs once total, .sema/cache/<hash>.json persists. tests/equiv_neurosymbolic.rs disk_cache_persists_across_runs (run_project twice on one root → body_runs=1). 11 equiv/behavioral tests.
- RESEARCH-AGENT APP: examples/research-agent/ — a real end-to-end pipeline on the Sema stdlib: std.provenance (citation ids + rewrite → "[2]" remap), semantic.dedup verb (dupe facts→unique), std.agent_loop.loop_until + std.belief (iterate to 70% confidence, stopped_iter=3), `with meter` (model_calls=1, cost tracked), std.document Report+render → full markdown report PRINTED. Compiles + runs + passes SEMA_STRICT. This is "app code on the stdlib, really working."
- 53 suites, 0 warn, grammar synced, ALL 12 examples strict pass (incl research-agent). README + STATUS. loop..until surface syntax = only remaining optional sugar (combinator already shipped/tested).

## 2026-07-09 Sema STANDARD LIBRARY (written in Sema) + parametrization + ports import from std (53 suites, 0 warn)
- User: stop proving via Rust ports — build a real stdlib IN SEMA, importable/compiling/running; make hardcoded numbers (cluster threshold etc.) parametrizable via config, not Rust-only.
- PARAMETRIZATION: semantic.cluster/dedup default threshold now reads [semantic] cluster_threshold from config (prelude), default 0.9 only as fallback. pricing.per_token already config. Belief prior parametrizable in Sema (prior()/prior_with).
- EMBEDDED SEMA STDLIB: stdlib/sema/*.sema (collections, belief, usage, provenance, agent_loop, document, cache) shipped IN the compiler via crates/sema-runtime/src/stdlib.rs (include_str! → STDLIB const). loader build_from_modules injects them (parse + prepend, user module of same stem shadows). Importable everywhere: `from std.belief import Belief` etc. — NO install. VERIFIED fresh project imports std.belief/document/collections + runs.
- REFACTORED all equiv ports to IMPORT from std (belief/usage/provenance/document/loop/cache/purify) — so the STDLIB is what's tested vs Python. All 10 equiv/behavioral tests still pass → stdlib ≡ Python. Added Belief.bumped (functional update) for loop; join_ints/floats now take (xs, sep).
- FIXED REAL BUG: apply_decorators (load Pass 1.6) ran BEFORE resolve_imports (Pass 2), so an IMPORTED decorator (`from std.cache import memoize; @memoize`) wasn't in scope → not applied (cache misses 6 not 3). Reordered: resolve_imports → apply_decorators → resolve_imports again (importers get decorated values) → run top-level. Both imported-decorator AND import-of-decorated-fn now work.
- 53 suites, 0 warn, grammar synced, examples pass. §5.46 doc (std library), README. NEXT: running app on the stdlib; cross-run memoize_disk (needs json.stringify + hash builtins).

## 2026-07-09 Neurosymbolic port BATCH 4 — ⑧ semantic.cluster/dedup verbs + purify merge-core equiv (53 suites, 0 warn)
- ⑧ NATIVE VERBS: semantic.cluster(items, threshold) + semantic.dedup(items, threshold) added to semantic.rs infer_semantic + cluster_items() helper (single-linkage union-find over cosine of engine.embed(flat(item)) — MUST use embed-cosine like `~=`, NOT engine.sim_score which is a jaccard band capped 0.99 so identical strings never reached threshold). Registered in prelude ("semantic", op) mapping: "cluster"|"dedup" => (op, [threshold from kw or arg2, default 0.9]). cluster→groups (first-seen order), dedup→first rep per group. unique stays exact-match. VERIFIED: ["cat","cat","dog","cat"] dedup .99 → [cat,dog]; cluster → [[cat,cat,cat],[dog]]. BTreeMap fully-qualified (import was removed earlier).
- RIGOR: purify equivalence = the DETERMINISTIC merge core of a hand-rolled embed-cluster-merge dedup routine (citation union order-preserving dedup + sequential renumber) — NOT HDBSCAN/LLM (non-deterministic backends, out of scope, stated). examples/neurosymbolic-port/purify/ + purify_ref.py over a FIXED clustering [[0,2],[1],[3,4]] with a shared cid 13 to test union-dedup → count=3, f1=X|10, cmap1=10,12, cmap3=13. equiv_purify byte-identical. Plus dedup/ behavioral test (dedup_verb_behaves: dedup_len=2, group sizes 3/2).
- 10 equiv/behavioral tests (⑤⑥①②③④⑦⑧ + meter/budget + dedup). ALL patterns from BOTH search+writing stages now have runnable tested Sema counterparts. §5.30 doc (cluster/dedup in verb set), design doc ⑧ shipped, README. 53 suites, 0 warn, grammar synced, all examples+10 ports strict pass.
- REMAINING (optional convenience): cross-run content-addressed cache, loop..until surface syntax. Everything substantive is done.

## 2026-07-09 Neurosymbolic port BATCH 3 — ambient meter/budget scopes + typed-doc render + writing analysis (53 suites, 0 warn)
- User: implement the deferred sugar + analyze a conventional Python research pipeline's writing stage for further ideas.
- ANALYSIS of a conventional Python research pipeline's writing stage: same typed input/output contract classes + (res,usage) tuples + a hand-rolled pickle memoization helper + parallel map (all already covered). NEW: ⑦ hand-rolled markdown report assembly builds markdown by parts.append + re.sub REPAIR of freeform LLM markdown + positional string surgery to inject tables → smell = doc is a STRING; fix = typed doc IR + deterministic render. ⑧ a hand-rolled embed-cluster-merge dedup routine = embed→HDBSCAN cluster→LLM-merge → native semantic.cluster/dedup via ~=.
- ⑦ SHIPPED+EQUIV: examples/neurosymbolic-port/document/ — Report struct + render()→markdown, byte-identical to hand-rolled markdown report assembly with regex repair incl "87.0%" (fmt1 via round/floor since no fixed-decimal builtin). equiv_document. reference/document_ref.py, golden (newlines escaped as \n to stay single-line for key=value harness).
- ① AMBIENT + ② BUDGET SCOPES SHIPPED (runtime): interp.meter_stack: Vec<Rc<StructVal>> + budget_stack: Vec<BudgetFrame{acc,cap_tokens,cap_calls}>. new_usage_acc() builds a live Usage struct; agent_generate wraps inner + record_model_usage (prompt/output WORD COUNTS = deterministic mock tokens; cost = tokens×[pricing]per_token default 1e-6) bumps all frames. `with meter as u:` / `with budget(tokens=,calls=) as b:` = new guarded WithHead::Expr arms (bare Name "meter" / Call "budget") — NO grammar change (existing `with` syntax). u.total_calls/prompt_tokens/total_tokens/cost via normal struct attr read (shared Rc → live). generate builtin arm calls budget_exceeded() after → BudgetExceeded error (cap uses `>` so cap=N allows N then blocks N+1). VERIFIED meter calls=2 prompt=5 cost=0.000014; budget(calls=1)→raises on 2nd. tests/equiv_neurosymbolic.rs meter_and_budget_scopes (behavioral, not py-golden; usage math already equiv in usage/). Value has NO as_i64 → used as_f64().map(|x| x as i64).
- 8 equiv/behavioral tests (⑤⑥①②③④⑦ + meter/budget). 53 suites, 0 warn, grammar synced, all examples+ports strict pass. §3.6 doc (with meter/budget) + design doc (⑦/⑧ + ambient status) + README.
- REMAINING (optional): ⑧ semantic.cluster/dedup, cross-run content-addressed cache, loop..until surface syntax.

## 2026-07-09 Neurosymbolic port BATCH 2 — cache (memoize) + loop (loop_until) — ALL SIX PATTERNS EQUIV (53 suites, 0 warn)
- ③ cache: BETTER as a library form than a runtime modifier — `memoize` DECORATOR (§5.53) over the `memory` store (§3.6), keyed str(fn)+str(args); any fn cacheable; users write TTL/namespaced variants as decorators. equiv vs a hand-rolled pickle memoization helper: results=2,2,4,2,4,6 misses=3 (body ran once per distinct key). examples/neurosymbolic-port/cache/.
- ④ loop: `loop_until(init, max_iters, step, done)` COMBINATOR + immutable LoopState threading + composed with Belief. step/done are PURE lambdas (Sema bans lambda mutating captured state → parallel-safe). equiv vs the termination rule of a long hand-rolled agentic search loop. IMPORTANT: threshold 0.68 is an IEEE754 knife-edge — 3.4/5.0 = 0.67999999.. < 0.68 in f64, so BOTH py+sema stop at iter 4 (facts=10, conf=0.725), NOT 3. Equivalence test PROVES Sema f64 semantics == Python (same op order, same threshold outcome). examples/neurosymbolic-port/loop/.
- ALL SIX now ported + equivalence-tested (equiv_neurosymbolic.rs, 6 tests): ⑤belief ⑥provenance ①usage ②budget ③cache ④loop. ③④ delivered as library forms (decorator+combinator) not new syntax = smaller core, inspectable.
- REMAINING = optional ergonomic SUGAR only (cores proven): ambient `with meter as u` (① usage via journal projection + [pricing] config), `with budget(...) as b` (② queryable hard-cap scope), cross-run content-addressed `cache`, `loop..until` surface syntax. Deferred by design (need model-usage plumbing / parser work; low value vs proven cores).
- Lesson: equivalence tests caught the float knife-edge — naive expectation was wrong, both impls agree on real IEEE754. This is why "run both versions" matters.

## 2026-07-09 Neurosymbolic port — stdlib equivalence corpus for conventional Python agent patterns — BATCH 1 DONE (53 suites, 0 warn)
- User: port the patterns a conventional Python research pipeline grows into Sema; ISOLATED tests comparing that Python vs new Sema, prove EQUIVALENT, back-fix if not; go further where cleaner; always test/debug/doc.
- Surveyed how such a pipeline accretes language features: an operation-as-class verb catalog, a search stage, its component tests, a hand-rolled Beta-Bernoulli confidence tracker, an accumulating usage record. Root cause: library-pretending-to-be-language (operation-as-class + runtime tracing hacks + inert values). Most of such a catalog = a verb catalog that Sema has natively → delete, don't port.
- HARNESS (examples/neurosymbolic-port/): faithful stdlib-only Python refs (reference/*_ref.py) run via cortex/.venv/bin/python3 (hook-allowed path) → golden/*.txt (key=value); Sema ports (<pat>/src/main.sema) main() emits same vector; crates/sema-runtime/tests/equiv_neurosymbolic.rs runs Sema + compares (nums 1e-6 tol, strings exact), hermetic (no py/net at test time). reference/regen_golden.sh regenerates. README + docs/DESIGN-NEUROSYMBOLIC-PATTERNS.md.
- CANNOT run bare python (venv hook blocks the word); MUST use .venv/bin/python3 (ALLOW_PATTERN) or uv/make. Golden gen uses that.
- PROVEN EQUIVALENT (byte-identical, then tolerance test): ⑤ belief (Beta-Bernoulli struct vs a hand-rolled Beta-Bernoulli confidence tracker: a+=conf,b+=1-conf,mean,mode,variance,history), ⑥ provenance (build_url_to_id + rewrite vs hand-rolled citation-id allocation and marker rewriting; forward-assembly + insertion sort by start), ① usage (Usage struct .add over 8 fields + estimate_cost vs an accumulating usage record inside a heavyweight framework usage tracker; cost 0.00306), ② budget (min(1,max(iter_ratio,time_ratio))). Sema int/int = float div (matches py3).
- Sema facts learned: struct methods mutate self; list + concat / .append / index-assign; dict `in`/index get+set; string slice s[a:b]; lambda is `lambda x:`/`x =>` not |x|; sorted() has NO key arg; round()->Int so r6=round(x*1e6)/1e6.
- NEXT (batch 2, runtime/syntax): ③ cache modifier (content-addressed memo), ④ loop-until (declarative agent loop), ambient forms of ① meter + ② budget scope. 53 suites, 0 warn, examples pass, grammar synced.

## 2026-07-09 net retries/redirects + db DSN config + shipped psycopg/mysql bridges — DONE (52 suites, 0 warn)
- Follow-ups the user greenlit ("go ahead"): net retry/redirect control + a ready Postgres/MySQL helper so users don't hand-write the glue.
- net.*: http() rewritten with a per-call ureq Agent (redirects policy) + a retry loop. New opts: retries (int), retry_backoff_ms (linear backoff × attempt), redirects (max to follow; 0 = return 3xx unfollowed). Transport errors retry; HTTP Status errors don't. VERIFIED: unresolvable host → 3 attempts (1+2) with ~150ms backoff; httpbin/redirect/1 → redirects:5 final 200, redirects:0 status 302.
- db.*: ensure_db now reads a [db] url DSN (precedence url > path > default). sqlite://PATH / sqlite://:memory: / bare path → SQLite (open_in_memory for :memory:); a non-sqlite server DSN (postgres://) with NO @provides("db") provider → clear DbError pointing to §3.6 (honest, not silent). VERIFIED sqlite://:memory: create/insert/query=7; postgres:// → DbError "requires a @provides(db) backend".
- SHIPPED the pre-written glue: stdlib/py/psycopg_bridge.py + mysql_bridge.py (+ README) — each a `run(dsn, op, sql, params)` matching the (op,sql,params) contract (reads→list[dict], writes→rowcount). Docs §3.6 shows the 4-line @provides("db") wiring. (Bridges need the user's psycopg/mysql-connector + a live server; contract already tested via the pure-Sema provider test.)
- tests/native_ops.rs +3 (run_cfg helper writes sema.toml): db_memory_dsn_from_config, db_external_dsn_without_provider_errors, (net retries/redirects verified manually — need network). 52 suites, 0 warn (default+real-model), grammar synced, examples pass. §3.6 + D72 updated.

## 2026-07-09 Configurable net (full HTTP options) + pluggable db backend — DONE (52 suites, 0 warn)
- User: expand net for "all tethers" (full HTTP control) + let users register/configure a different SQL server to replace SQLite themselves.
- net.* now takes an OPTIONS DICT on every form: net.get/post/put/patch/delete(url[, body][, opts]) where opts = {headers:dict, bearer:token, auth:raw-Authorization, query:dict, timeout_ms:int}. NEW net.request({url,method,...}) + net.fetch(url,{...}) return FULL response {status, headers, body}. http() core in native_ops.rs applies all knobs via ureq (.set/.query/.timeout). check_endpoint moved INTO net_op (per-op, real URL; request/fetch resolve url from opts). VERIFIED against httpbin: custom X-Sema header + query q=42 + bearer echoed, status 200.
- db.* is now PLUGGABLE: every op normalized to (sql, params); if a @provides("db") backend is registered (§5.52) → routed there (def backend(op, sql, params) -> any; rows=list[dict], writes=int), ELSE built-in SQLite. `[db] path` in sema.toml relocates the SQLite file (abs or under root; ensure_db reads config.values["db.path"]). So: different SQLite file via config, ANY other server (Postgres/MySQL/REST) via a Sema provider using python.call / native / net.*. VERIFIED custom @provides("db") intercepts exec+query, SQLite bypassed → rows=[{n:99}].
- dispatch_provider("db",...) reuses the existing capability-provider machinery (registration already scans any @provides cap). Docs §3.6 (net options + db provider example) + §5.52 (db signature added) + D72. tests/native_ops.rs +1 (db_backend_is_replaceable_via_provider). 52 suites, 0 warn (default+real-model), examples pass. NO corpus breakage.

## 2026-07-09 Real HTTPS (ureq/rustls) + real SQLite (rusqlite) — no more honest-boundary caveats — DONE (52 suites, 0 warn)
- User: "add the dependencies and implement everything fully." Done — the two remaining boundaries (https needed TLS; db needed a backend) are now fully real.
- DEPS added to crates/sema-runtime/Cargo.toml (default, not feature-gated): ureq = "2" (rustls TLS, no system lib), rusqlite = { version = "0.32", features = ["bundled"] } (SQLite compiled from source, no server).
- net.*: http_request rewritten to ureq (was raw std TCP, http-only). Now real http:// AND https:// for get/post/put/delete; returns body (4xx/5xx bodies too, curl-style); transport failure → NetError. VERIFIED net.get("https://example.com") → real 559B page containing <title>. net.connect still a real TCP probe. check_endpoint policy still enforced first.
- db.*: replaced in-process db_tables with real SQLite (Interp.db_conn: Option<rusqlite::Connection>, lazy-opened at <root>/.sema/db.sqlite). db.exec(sql[,params])→rows changed; db.query/read/select(sql[,params])→list[dict] (ValueRef→Value: Integer/Real/Text/Blob/Null); db.insert(table,dict)→INSERT; db.count(table); db.clear/drop. `?` placeholders bound from a list arg (to_sql/from_sql/query_rows helpers). VERIFIED create table + raw insert + dict insert + count=2 + parameterized where id=? → bob.
- NO corpus breakage (examples don't CALL net/db at runtime; finops main() row lacks db.read so db.query never executes). tests/native_ops.rs db test rewritten to real SQL (2/bob). 52 suites, 0 warn (default+real-model), examples pass. §3.6 doc updated (removed https-needs-TLS + in-process-store caveats). ZERO remaining stubs/boundaries in the effect namespaces.

## 2026-07-09 Replaced effect-namespace STUBS with real std implementations — DONE (52 suites, 0 warn)
- User: "I don't want stubs — properly implement / complete anything incomplete." Explained tier-0 effect-handler model, then made the stubs real.
- NEW crates/sema-runtime/src/native_ops.rs (Interp methods, zero external deps):
  - path.* REAL algebra: join/basename/dirname/extension/stem/with_extension/is_absolute/normalize/components/exists (+ kept is_relative_to/contains_parent_ref). Was `("path", _) => Bool(true)` — a pure stub returning true for EVERYTHING.
  - fs.* REAL fs rooted at project: read/read_text/write/append/exists/is_dir/is_file/list/remove/mkdir/copy/move/read_json (ok/err values like io.*). Was journal+None.
  - env.* REAL process env: var/get/read/has/set/unset/all.
  - memory.* REAL per-run store (Interp.memory BTreeMap): set/get/has/delete/keys/clear/search.
  - proc.* REAL subprocess (std::process::Command): run/spawn/exec/shell → {stdout,stderr,code}. code.exec REAL (sh -c), code.patch REAL (find/replace in file → count), code.gen → agent_generate seam.
  - net.* REAL HTTP over std TcpStream: connect (real TCP test)/get/post/put/delete; https→clear NetError (no TLS in default build). check_endpoint policy still enforced first.
  - db.* REAL in-process table store (Interp.db_tables): insert/read/query/count/clear; query resolves table from `from <t>` in SQL. ui.* REAL terminal I/O (render/show/print/notify/prompt/input).
- clock: now/now_epoch_s/epoch → FIXED_EPOCH kept DELIBERATELY (hermetic runs + VM/interp parity, like seeded RNG); ADDED wall_s/wall_ms/wall_now real wall clock. observe.* stays journaled = telemetry sink (that IS real). Both documented as intentional, not stubs.
- Dispatch rewired in prelude call_namespaced; removed old ("path",_)→true, ("db",_)→empty, ("clock",_)→epoch, ("env","var") arms + the fs|net|... journal fall-through (now only observe/event/config/package journal). effect_op_known kept for those. NO corpus breakage: examples only DECLARE net/proc/code in policies, never CALL at runtime (verified); fs/db/clock runtime users still work (crisis clock.now_epoch_s, finops db.query→[] real empty store).
- tests/native_ops.rs (8): path real not true, fs write→read roundtrip, exists/remove, memory roundtrip, proc echo capture, db insert→query count=2, clock now-deterministic + wall-real, unknown op errors. 52 suites, 0 warn (default+real-model), examples pass. §3.6 doc "these are real, not mocked". REMAINING honest boundary: db has no networked SQL backend (in-proc store only); https needs TLS feature — both surface clearly.

## 2026-07-08 Closed the last two audit gaps — nested/method decorators + effect-op typo checking — DONE (51 suites, 0 warn)
- User: close the two honest gaps I named (top-level-only decorators; silent-None on effect typos). Don't stop until all closed.
- GAP 1 (decorators on nested + methods): refactored decorator.rs → shared build_decorated(base, decorators, ctx) + has_user_decorator; apply_decorators (top-level) uses it. Nested: exec_stmt StmtKind::Def wraps the closure. Methods: call_instance — if def has user decorators, wrap a RECEIVER-BOUND closure (self+fields in a captured env, self param stripped from inner def) and dispatch through decorators with the EXPLICIT args; call(inner, args) runs body with self/fields visible. VERIFIED: struct @shout, @prefix("M")+self+arg → "M:a/sema", nested @shout, enum method, self-MUTATION persists (n 5→6), decorated recursion fib(7)=13. tests in decorators.rs (+4).
- GAP 2 (effect-op typo checking): call_namespaced effect arm now calls effect_op_known(ns,op); unknown op on a known effect ns (fs/net/code/proc/observe/memory/event/env/config/package/ui) → NameError at call site (not silent journal+None). Effect ROWS stay open (declaring !{fs.raed} still parses); only CALLS checked. Whitelist = superset of canonical §3.6 vocab + standard callable surface (added net.listen, memory.retain, config.reload/watch to align). Corpus calls only 8 ops (all whitelisted). VERIFIED fs.raed → NameError, fs.write ok. tests in audit_fixes.rs (+2).
- KEY: §3.6 has THE canonical effect vocabulary (fs.read/write net.connect/listen proc.spawn code.gen/exec/patch db.* clock random ffi.call memory.query/retain env.read config.reload/watch observe.record/export event.emit/subscribe policy.change package.install ui.render human.approve model.invoke/embed/load). Callable ops ≠ effect names (env.var CALL vs env.read CAPABILITY). §3.6 doc note + §5.53 update + D70 extend + D71. grammar synced. All examples pass.
- FOLLOW-UPS (found while closing, all fixed + tested): (a) kwargs on a decorated call were dropped → flatten_kwargs normalizes kwargs→positional against the wrapped fn's params (fills defaults for gaps); works for fns + methods. (b) inner_def.decorators.clear() in the method path DROPPED aspect decorators when a user decorator was also present (policy silently unenforced) → don't clear (call_fn ignores fn decorators anyway). (c) COMPONENT methods dispatch separately + called call_fn directly → user decorator ignored; factored maybe_call_decorated_method shared by call_instance + component path (injected deps visible; VERIFIED p.emit→"<<P-hi>>"). (d) LIBRARY namespaces (json/csv/http/sql/monitors) had same silent-None typo gap → final `_ =>` arm errors for known namespaces (dynamic ns log/path/tools/mcp/skills/stream/clock/db/python have catch-alls, never reach it). (e) test harness keyed temp dir on src.len() → same-length sources collided in parallel (flaky) → content-hash the dir (audit_fixes/decorators/capability_providers). Suite stable 3x. Commits e541f7c, 707adc1, 3ba985e, a8091e6.

## 2026-07-08 Silent-ignore audit — nested defs, POLICY GOVERNANCE, dead-code cleanup — DONE (51 suites, 0 warn)
- User (angry re: decorator silent-ignore): audit whole codebase for silently-ignored / stubbed / half-finished code; 100% complete + clean.
- SWEEP: grepped todo!/unimplemented! (none real), `_ => {}`/journal-never-evaluate directives, .ok()/unwrap_or masking, dispatch defaults. Findings:
- BUG 1 (silent): NESTED DEFS dropped — exec_stmt `StmtKind::Def(_) => Ok(())` → a nested `def` became a permissive stub (None). FIX: bind as Value::Fn with NEW FnVal.captured: Option<Env> → CLOSURE (call_fn uses captured.child() as parent, else menv). Updated all ~8 FnVal sites (captured:None). VERIFIED outer(5)=helper(5)+1 w/ closure capture of `factor`=51.
- BUG 2 (silent, SECURITY): POLICY GOVERNANCE was a NO-OP for block-form policies. `collect_policy_rule` block handler only collected mythical `effect_item` directives; real block items parse as StmtKind::Expr(Call net.connect(...)) → DROPPED → allow/forbid empty → check_effects/check_endpoint had nothing to enforce. The corpus uses block form. FIX: collect StmtKind::Expr rules via effect_list (flattens `code.exec, proc.spawn` tuple) + effect_pat; skip `cap`/`caps` marker in `forbid cap:`. NOW the whole policy layer enforces. VERIFIED forbid code.exec → Denied; scoped allow net.connect → other host Denied.
- BUG 3 (half-finished feature): check_endpoint (net.connect endpoint policy enforcement) written but NEVER CALLED. FIX: wired into the net effect boundary in call_namespaced (ns=="net" → check_endpoint(url) before effect). Removed its allow(dead_code).
- CLEANUP: removed ALL dead code — 6 unused fns (extract_numbers, dict_of, journal disabled/log, _unused hack, EnumInfo.module reserved field) + their now-unused imports. 0 `allow(dead_code)` remaining, 0 warnings (default + real-model).
- REVIEWED + OK (not silent): eval exhaustive over 29 ExprKind; method/builtin/math/io dispatch all ERROR on unknown; effect-namespace default JOURNALS (recorded, tier-0 boundary); events→subscribers deliver; spawn/validate real; DI/config walkers skip declarative items intentionally.
- tests/audit_fixes.rs (4: nested closure, block-form forbid, net-endpoint deny, allowed pass). 51 suites. §5.8 impl-status note.

## 2026-07-08 User-defined decorators (native `@name` wrapping) — DONE (50 suites, 0 warn)
- User: is there full support for defining new decorators? There was NOT — call_fn only handled policy/container;
  a user-fn decorator was silently ignored (`_ => {}`). Now: ANY Sema fn is a decorator.
- MECHANISM (around-advice, chosen over Python dec(fn)->fn because Sema lambdas are single-expr / no *args closures):
  `Value::Decorated{inner, decorator, dec_args}` (value.rs). apply_decorators pass (decorator.rs, loader Pass 1.6
  after trait-defaults, before imports): for each top-level def with decorators, wrap bottom-up (last-listed=innermost)
  those whose name resolves to Value::Fn/Decorated; rebind name in module env. Aspect decorators (policy/container →
  Policy/Suite, not Fn) skipped → still handled by call_fn on the inner fn. dec_args = @name(x,y) args eval'd at load.
  call_value Decorated arm → decorator(inner, [args], *dec_args). NEW `call(fn, args)` builtin = proceed/dynamic-dispatch.
- Protocol: `def d(fn, args, [extra]) -> any`; `call(fn, args)` proceeds. Transparent to callers (arity checked vs
  UNdecorated sig by typecheck, since it reads AST not runtime value). VERIFIED: wrap (<<hi sema>>), args (@prefix("LOG")),
  stack @shout@prefix("A")→"<<A:core>>" (bottom-up), short-circuit @guard. tests/decorators.rs (4). §5.53 + D70.
  No regression: aspect decorators + 11 examples still pass. NOTE: v1 = top-level defs (nested/method decorators later).

## 2026-07-08 Custom capability providers — override any model backend in Sema — DONE (49 suites, 0 warn)
- User: let users create custom impl of VQA/OCR/vision/STT/embed/generation in SEMA (not Rust), overriding defaults,
  mapping from Rust/Python without reinventing. ANSWER: capability-provider registry — a Sema fn @provides("cap")
  becomes the backend; provider body wraps python.call / native-ported / http; NO Rust reimpl.
- `@provides("cap")` decorator (parses already, decorator in AST). loader register_module scans Def decorators →
  Interp.capability_providers: BTreeMap<cap,(fn,module)>. crates/sema-runtime/src/capability.rs: dispatch_provider
  (re-entrancy guard via active_providers set; provider fault → journal capability.provider_failed + stderr warn +
  fall through), provider_embed (list/tensor→Vec<f64>), provider_text. SEAMS (embed_seam/agent_generate/caption/
  ocr/vqa/transcribe) check provider FIRST. Precedence: provider → native candle (HF id) → default mock/hash.
- VERIFIED: @provides generate/embed/ocr override (CUSTOM-LLM, custom vec, OCR override); ~= routes through custom
  embed; python-wrapping embed (python.call builtins.len → [5,2]); re-entrancy (generate calls generate → wrap[default]);
  graceful degrade (buggy provider → default). tests/capability_providers.rs (4). §5.52 + D69. README + docs.
- Signatures: embed(text)->list[f64], generate(prompt,max)->str, transcribe(audio)->str, caption(img)->str,
  ocr(img)->str, vqa(img,q)->str. NOTE: register_module reads decorators via dec.args first Str literal.

## 2026-07-08 Native VQA via candle moondream (zero Python) — ALL VISION NATIVE — DONE (47 suites, 0 warn)
- sema-model/src/vqa.rs LocalVqa: QUANTIZED moondream (quantized_moondream::Model + moondream::Config::v2()
  reused; VarBuilder::from_gguf(model-q4_0.gguf from santiagomed/candle-moondream, tokenizer.json same repo /
  fallback vikhyatk/moondream2). Image 378x378 mean/std 0.5 → vision_encoder().forward → img_embed. Prompt
  "\n\nQuestion: {q}\n\nAnswer:"; text_model.forward_with_img(bos=<|endoftext|>=50256, prompt, img_embed) →
  last-position logits; then forward(next) with kv-cache until eos(50256). clear_kv_cache first.
- RealBackend.vqa cached; interp.vqa_seam ([models] vqa contains '/'); `vqa(path,q)` builtin (VqaError if
  unconfigured) — re-added natively (earlier removed when BLIP-caption-only gave wrong answers; moondream is a real VLM).
- VERIFIED on-device (metal-gpu): circle.png "what shape?"→"The image features a red circle.", "what color?"→
  "The shape is red." BOTH CORRECT. tests/vqa_native.rs (graceful-no-model). §5.49 all-native-status.
- ALL text/vision/speech-IN modalities now NATIVE zero-Python: generate(GGUF) embed(BERT) STT(Whisper) caption(BLIP)
  OCR(TrOCR) VQA(moondream). Only TTS still Python (no small candle TTS: parler/metavoice ~1B). README + §5.49 updated.

## 2026-07-08 Native OCR via candle TrOCR (zero Python) — DONE (46 suites, 0 warn)
- User: do the deferred native VQA/OCR pass. OCR first. sema-model/src/ocr.rs LocalOcr.
- candle trocr: config.json nests encoder(vit::Config)+decoder(TrOCRConfig) — serde_json::from_value each.
  Weights model.safetensors (~1.3GB, curl fallback). TOKENIZER: trocr-base-printed ships NO tokenizer.json
  (404) → fallback to roberta-base tokenizer.json (same 50265 RoBERTa vocab). Image 384x384 mean/std 0.5.
- CANDLE BUG worked around: TrOCRDecoderLayer::forward reuses self-attn causal mask for CROSS-attn
  (`encoder_attention_mask = attention_mask.clone(); // TODO`) → shape mismatch [16,seq,577]+[seq,seq] when
  seq>1. FIX: incremental kv-cache decode, ONE token/step (seq always 1 → [1,1] mask broadcasts), past_kv_len=step.
- RealBackend.ocr cached (+surfaces error not .ok()-swallow); interp.ocr_seam ([models] ocr contains '/'); `ocr`
  builtin (OcrError if unconfigured). VERIFIED on-device (metal-gpu): "Invoice Total 42"→"INVOICE TOTAL 42",
  "The quick brown fox"→"THE QUICK BROWN FOX" (perfect); short sparse text garbles (trocr-base doc-line-oriented,
  EasyOCR kept for scene). CatmullRom resize. tests/ocr_native.rs (graceful-no-model). §5.49 native-status updated.
- deps: sema-model already had image/serde_json. NEXT: native VQA (moondream).

## 2026-07-08 Trait-aware typecheck: trait-object slot + bounded-generic conformance — DONE (158 tests, 0 warn)
- User: complete the remaining deferred evolution — make the static type checker (typecheck.rs) trait-aware so trait-object slots and generic bounds are ENFORCED, not just declared.
- typecheck.rs `Base` += `Trait(String)` (trait-object slot / resolved bounded type-param) + `TraitList(String)` (`list[Trait]`/`set[Trait]`); both excluded from scalar `conflicts`. Registry += traits/supertraits/conformances (whole-project from trait decls + struct/enum headers + `impl Trait for Type`) + `Registry::conforms(ty,tr)` (transitive via supertraits).
- `base_of` recognizes trait names → `Trait`, `list[Trait]` → `TraitList`. New `param_base` resolves a bounded type-param (`[T: Ord]`) to `Trait(first-known-bound)`. New `evident_named(e)` = concrete type of an evident constructor (`Circle(...)`, `E.variant`, `E.variant(...)`). New `check_slot` = SOUND conformance check (flags only an evident concrete type known-not-to-conform).
- Enforced at: call args, typed bindings (`x: Shape = Blob(...)`), returns, and bounded-generic calls (`pick[T: Shape](Blob())`). Msg: "`Blob` does not conform to trait `Shape` required by parameter 1 of `total`".
- SOUNDNESS: 0 false positives — all examples + polymorphism stay clean; non-evident values left alone; only user-defined traits checked (prelude-trait bounds → Any). Fixed corpus/traits.sema (added default `eq`) so it's conformance-clean.
- TESTS: tests/typecheck_conformance.rs (9). 158 total green. DOCS: LANGUAGE §3.1 + §3.9. Builds ON the concurrently-added typecheck.rs — the right home for this, as flagged last session.

## 2026-07-08 Self-healing supervision loop (`supervise`/`restart`/`fallback`/`heal`) — DONE (46 suites, 0 warn)
- 4th of the 4 next-directions. calls.rs exec_supervise (replaces the journal-only supervise arm).
- Splits supervise body config (restart limit=N / fallback expr / heal:) from executable work. Runs work; on
  Flow::Error: capture_error + trace repair packet, journal supervise.failure; retry up to restart limit
  (supervise.restart; success→supervise.recovered); exhausted→ eval fallback expr (supervise.fallback, recover+continue)
  or re-raise. Real control flow (return/break/continue) propagates, not treated as fault. heal clause → emit_heal_suggestion
  (build_trace markdown → agent_generate → journal supervise.heal; PROPOSES, never patches running code — honest).
- VERIFIED: flaky(require n>=2) recovers on retry n=2; always-fail → fallback → continues; no-fallback → re-raises.
  Existing crisis-logistics/finops-ledger supervise examples still run. tests/healing.rs (3). §5.11 impl-status para.
- NATIVE VQA/OCR: DEFERRED w/ honest reason — candle trocr (OCR) needs 2 configs + preprocessing + gen loop with NO
  candle reference recipe (high-risk like whisper mel bug); moondream (VQA) is a full VLM; BOTH already work via Python
  SDK (blip-vqa, EasyOCR). Documented §5.49 native-backend-status. They plug the caption_seam pattern when added.
- ALL 4 next-directions DONE (type checker, verification engine, solver, self-healing). Commits b623281/993bf88/70a65c2 + this.

## 2026-07-08 Neurosymbolic constraint solver `solve:` — DONE (45 suites, 0 warn)
- 3rd of the 4 next-directions. crates/sema-runtime/src/solver.rs.
- NO PARSER CHANGE: `solve:`/`var`/`constraint` parse as statement directives (`var x in D` = Binary{In,Name,D}, `constraint E` = one expr, `solve:` = Directive w/ body). Hooked in exec_directive ("solve" if body): exec_solve.
- exec_solve: gather vars (name + domain via existing iter_values on the range/list expr) + constraints; backtracking search with FORWARD CHECKING (per-constraint "last mentioned var index" via mentions_name → check as soon as all its vars bound → prune early); first solution binds vars into enclosing scope, `solve all` binds `solutions` list[dict], none → Unsatisfiable error.
- VERIFIED: x+y==10 ∧ x<y → x=1,y=9; solve all pairs summing 6 → 3 dicts; unsatisfiable raises; 3-var a<b<c ∧ sum==9 → 1,3,5. tests/solver.rs (4). §5.51 + D68.
- Committed together with parallel trait-object typecheck-conformance extensions to my typecheck.rs (Base::Trait/TraitList, param_base) + their tests/corpus. GOTCHA: parallel stream edits my new files mid-build; rebuild to resync.

## 2026-07-08 Static type checker + verification engine (assure) — DONE (43 suites, 0 warn)
- User picked ALL 4 next-directions (type checker, verification engine, neurosymbolic solver, self-healing+VQA/OCR). Doing each as tested/committed increment. Commits: b623281 (type checker) + this (assure).
- TYPE CHECKER (§3.1): crates/sema-runtime/src/typecheck.rs — conservative, whole-project, per-module findings.
  Base type model (Int/Float/Str/Bool/List/Dict/Tuple/Named/Any); conflicts() only on certain mismatches (Any never conflicts, int↔float interop). Catches: call arity (too many/few, respects defaults+*args), struct construction unknown field, literal→typed-param base mismatch, return-literal mismatch. Skips simulate/ported/sig_only. Wired in check_project. ZERO false positives on 11 examples; catches all 5 error classes. tests/typecheck.rs.
- VERIFICATION ENGINE (§5.7): crates/sema-runtime/src/assure.rs + `sema assure <proj> [--grade bronze|silver|gold]`.
  (1) TEST RUNNER: executes `test "name":` blocks (were NEVER run before). (2) PROPERTY FUZZING: fns with `ensure` + generatable-typed params → 64 generated cases (xorshift RNG, int/float/bool/str/list[int]), ContractViolation = counterexample with inputs. (3) MUTATION (gold only): count_sites/apply_mutation over fn-body binops (Add↔Sub etc.) + int/bool literals; per-mutant rebuild via NEW Interp::build_from_modules (loader refactored: load = parse-from-disk then build_from_modules) + re-run suite; survived = all pass; score killed/total gated ≥50% for gold. Grades gate exit code.
  BUG FIXED (surfaced by this work): self-referential `ensure add(a,b)==add(b,a)` infinitely recursed (evaluating postcondition re-calls fn → re-checks postcondition → depth limit). FIX: Interp.contract_depth guard — a fn called DURING contract eval runs body but skips its own require/ensure/check (calls.rs enforce_contracts + exec_stmt Require guard). VERIFIED: valid props hold, false props falsified w/ counterexample, self-ref props don't recurse, mutation runs. tests/assure.rs (4).
- COMMITTED TOGETHER with parallel trait-objects work (README/SYNTAX/polymorphism example/grammar/trait_objects.rs). Synced grammar drift (is_expr → LANGUAGE §6).

## 2026-07-08 Trait objects (dynamic dispatch) + `is` operator + boolean fix-it — DONE (141 tests, 0 warn)
- User: address the two gotchas from the polymorphism-trio work + implement the deferred "decision" (trait objects / dynamic dispatch).
- FINDINGS: (a) trait-object dispatch ALREADY WORKS — the tree-walker dispatches `x.method()` by runtime type (`self.methods.get(&s.ty)`), so a heterogeneous `list[Shape]` of different concrete types resolves each call dynamically with zero new runtime machinery (verified: `total([Sq(s=3), Circle(r=2)])` → 22). (b) The silent-extern-stub footgun for bare undefined *value* names was already closed in a prior commit (lookup errors cleanly); only the targeted `True`/`False` hint was missing.
- BOOLEAN FIX-IT (gotcha #1): `python_literal_fixit(name)` in interp.rs → `True`/`False`/`TRUE`/`FALSE` = "booleans are lowercase; use `true`/`false`"; `null`/`nil`/`NULL` = "empty value is `None`". Wired into runtime `lookup` (before the generic NameError) AND `sema check` (typecheck.rs `check_expr` Name arm). Gotcha #2 (tree-sitter body docstrings) was already fixed last session.
- `is` OPERATOR (§3.9): `value is Type` / `value is not Type` → bool. New `ExprKind::Is{value,type_name,negated}`; parsed as a soft keyword at the comparison level (right side = type/trait name via `qualified`); eval via `value_conforms` (exact runtime type OR transitive trait conformance through supertraits, new `Interp::type_conforms`). Works on concrete types, traits, supertraits, and built-ins (`x is int`). Identity-`is` is meaningless under value semantics so `is` = the type/conformance test.
- TRAIT OBJECTS: no runtime rep needed (dynamic dispatch by type name); a trait name in type position (`list[Shape]`, `x: Shape`) is "any conformer". Open-world dual of `enum`+`match`.
- TESTS: `tests/trait_objects.rs` (10) — heterogeneous dispatch, `is` (concrete/trait/supertrait/negation/primitive/narrowing), boolean fix-it (run + check + null→None + lowercase-ok). +existing `tests/traits.rs` (13). All 141 green.
- EXAMPLE: extended `examples/polymorphism/` with `plugins.sema` (Renderer trait + Text/Bullet/Rule + `render_all(list[Renderer])` dynamic dispatch + `count_rules` via `is`); main.sema wires it → `... rendered=Report|----|- alpha|- beta rules=1`.
- GRAMMAR: sema.ebnf `is_expr`; tree-sitter comparison_operator += `'is'`/`seq('is','not')` (regen, parse sweep 66/66, both parsers agree; corpus/traits.sema extended with `is` demos).
- DOCS: LANGUAGE §3.9 (trait-objects + `is` subsections), SYNTAX §19 (trait objects, `is`, lowercase-booleans note), README ruling bullet.
- COORDINATION NOTE: this ran alongside concurrent edits to the same crate (another actor added `typecheck.rs` static checker + refactored loader into `build_from_modules` + added `ai-console` example). check.rs was mid-edit (broken `span_in_module`) then fixed to the zip attribution under me. My trait machinery (apply_trait_defaults etc.) survived the loader refactor. Rebuilt/re-verified frequently to stay consistent (racing-write-agents hazard, see lessons).

## 2026-07-08 AI-native runtime capabilities (prompt debug, multimodal, streaming, batch, widths) — DONE (40 suites, 0 warn)
- User directive: prompt-template debugging; native multimodal (image/audio/attachment, whisper synergy,
  speech-to-speech); streaming STT/TTS; LLM token streaming; parallel/batched model scheduling (ms-batch +
  distribution + remote APIs); f16/f32/f8 + string/operator tests; completeness review + docs + trace validation.
- Mapped seams via 4 parallel Explore agents. KEY CONSTRAINTS: interpreter single-threaded (Rc/RefCell not Send);
  streams EAGER (yield→Value::List); no token streaming before this.
- D66/D67 + §5.14/§5.25/§5.49/§5.50/§3.1. Commits: caca96e(prompt debug) bee2957(widths+strings+operator fix)
  7827d70(token stream) 4b0dd5e(multimodal) b7fd08a(streaming STT + long-audio fix) d8766f3(scheduler) + this.
- PROMPT DEBUG (§5.14): PromptVal.warnings (hard lints: unknown role, split/duplicate system block, empty line)
  vs .notes (advisory: ordering, no-user); .roles/.lines/.tokens/.valid/.debug accessors; template render journals
  roles+tokens+warnings, hard lints → degrade (SEMA_STRICT=1 fails). Hard/advisory split avoids partial-template false positives.
- WIDTHS (§3.1): numfmt.rs f16/bf16/f8-E4M3/f32 round through real format, i8/i16/i32/u8/u16/u32 two's-complement wrap.
  BUG FIXED: operator overload dispatch across numeric aliases (Vec2*f64: declared f64 != runtime "float") → type_name_matches.
  New string methods lstrip/rstrip/find/rfind/count/substring/capitalize/title/isdigit/isalpha/isalnum/isspace/repeat.
- TOKEN STREAM (§5.25): LocalModel::generate_stream (incremental decode+callback), agent_generate_stream seam,
  generate/generate_stream builtins. VERIFIED real TinyLlama on-device streamed "Paris..." token-by-token.
- MULTIMODAL (§5.49): multimodal.rs Content/Message structs; image/audio/attachment/message/compose builtins;
  compose resolves audio→whisper transcript, image→BLIP caption, file→contents (text model "sees/hears"). BUG FIXED:
  compose flattened a Prompt arg → now merges its role-lines. VERIFIED real whisper+BLIP synergy.
- STREAMING STT (§5.25): stt.rs transcribe_stream (30s windows, per-window emit). BUG FIXED (real): candle pcm_to_mel
  rounds frames to mult of 1500 + adds 1500 → 30s window = 4500 frames = 2250 pos > whisper's 1500 → trim mel to N_FRAMES;
  also fixed >30s truncation (transcribe now windows whole file). VERIFIED 35s→2 segments on-device. SDK speak_streaming (sentence TTS).
- SCHEDULER (§5.50): scheduler.rs round-robin partition + concurrent remote dispatch (threads, curl OpenAI-compatible,
  dep-free content extraction, graceful degrade); generate_batch builtin; [scheduler] endpoints/max_batch config.
  VERIFIED real HTTP round-trip via nc mock (local+remote merged in order) + 3-resource round-robin. HONEST: local
  sequential single-thread; parallelism is across remote resources.
- COMPLETENESS: examples/ai-console (all capabilities, deterministic mock, in examples_run); journal shows template
  render (roles/tokens/warnings)+model calls; new builtins work in REPL + reflected by sema doc. Tests: prompt_debug,
  primitives, streaming, multimodal, stt_streaming, scheduler_batch, numfmt+scheduler unit tests. 11 examples pass strict.

## 2026-07-08 Bug-fix pass #5: slice assignment + float(str) + dict-key display — DONE (34 suites, 0 warn)
- User: close the remaining open gaps + test everything.
- SLICE ASSIGNMENT `xs[a:b] = [...]` (interp assign AssignTarget::Expr Slice arm): lists only,
  Vec::splice over the normalized range (grow/shrink), Python-style; step form → ValueError.
  VERIFIED replace/grow/prefix. tests/sequences.rs slice_assignment_replaces_range.
- float(str) BUG: `float("3.14")`→0.0 (raw as_f64 on Str = None). New cast_float (trim+parse like
  cast_int) → 3.14. (to_int gap was a mis-diagnosis: to_int isn't a builtin — int()/float() are;
  int() already trimmed.) tests float_parses_strings.
- dict DISPLAY: string keys were unquoted (`{a: 1}`) while values used repr → now keys quoted via
  repr (`{"a": 1}`), consistent round-trip. No golden regressions (34 suites, 10 examples). test.
- tests/sequences.rs now 10. NOTE: committed together with the parallel Polymorphism trio (below)
  — shared files (interp.rs entangles slice-assign + trait work) can't be split.

## 2026-07-08 Polymorphism trio: trait default methods + supertraits + bounded generics (+ conditional expr) — DONE (34 suites, 104 tests, 0 warn)
- User: close the modern-language gaps (the trait trio from the polymorphism analysis) — impl+test+docs+examples, all working.
- DESIGN (LANGUAGE §3.9 rewrite + §3.1 + README ruling): Sema stays trait-based (no classes/inheritance); reuse = **default (provided) trait methods**, interface hierarchy = **supertraits** (`trait Ord (Eq):`), parametric = **bounded generics** (`[T: Ord]`, `[T: Eq + Ord]`). Conformance is now CHECKED (missing required method = `sema check` error).
- AST (sema-core): new `TypeParam { name, bounds: Vec<String> }` (+ `.render()`); `type_params` on FnDef/StructDecl/EnumDecl changed `Vec<String>`→`Vec<TypeParam>`. New `ExprKind::Cond { then, cond, else_ }` (conditional expression).
- PARSER: `type_params()` parses `[T: A + B]`; new `trait_decl` → `DeclKind::Trait(SuiteDecl{kw:"trait", on=supertraits, body})` (dispatched on `trait` + name-follow, no longer a generic suite); `cond_expr` layer between lambda and tap (`then if cond else else_`, right-assoc `else`).
- RUNTIME: Interp gained `traits: BTreeMap<String,TraitInfo>` + `conformances`. Loader registers traits (methods = required sigs + default bodies; `on`=supertraits), records conformances (struct/enum header + `impl Trait for Type`), and a **Pass 1.5 `apply_trait_defaults`** grafts default methods onto conformers transitively through supertraits (own method wins; idempotent). Enum instance methods now register + dispatch (`call_bound`/`eval_attr` Enum arms) — enums can conform to traits too. `Cond` eval = one-branch. `mentions_name` arm.
- CHECK (check.rs): conformance pass over full project (gather_traits + gather_provided) — user-defined trait's transitive required-minus-default methods must be provided, else error listing them; unknown trait/supertrait/bound names warn (full-view only); prelude traits (Semantic/Iterable/Eq/Ord/Mergeable/…) satisfied by derivation. check_file = single-file view (warnings suppressed).
- TESTS: `tests/traits.rs` (13): default dispatch, own-overrides-default, default-calls-default, supertrait graft, bounded-generic run, out-of-line impl, enum conformance, conditional (incl chained), + 5 `sema check` conformance/bounds diagnostics. All green; existing 9 examples still `sema check` clean (no regressions — whole corpus was trait-free).
- EXAMPLE: `examples/polymorphism/` (runnable, deterministic, 2 modules: `order.sema` reusable Ord/Eq + `maximum[T:Ord]`, `main.sema` Version/Money(impl-for)/Severity(enum) + functional pipeline). Output `latest=2.0 dearest=1799 cheaper=[1299, 999] top=high clamped=2.0`. Added to examples_run PROJECTS.
- GRAMMAR: sema.ebnf (type_param bounds, trait_decl supertraits+default methods, conditional_expr) + tree-sitter (type_parameter w/ bounds, trait_definition + function_signature + law_clause, conditional_expression PREC.conditional, docstring item added to struct/enum/trait bodies). `tree-sitter generate` no conflicts; parse-examples **64/64** (added `corpus/traits.sema`). Both parsers agree.
- GOTCHA: tree-sitter struct/enum/trait bodies had no `"""docstring"""` item (real parser accepted it; only my example exercised it) → added a `docstring` node to all three body item lists. Booleans are lowercase `true`/`false` (NOT Python `True`/`False`; the latter silently became permissive extern stubs at runtime).

## 2026-07-08 Bug-fix pass #3: slicing + orderable sort/min-max + undefined-name strictness — DONE (33 suites, 0 warn)
- User: fix (a) slicing + (b) design tightenings + more hunts.
- (a) SLICING xs[a:b:c] (D65): AST ExprKind::Slice{obj,start?,stop?,step?}; parser expr.rs LBracket
  arm (leading comp optional, `:` → slice, else index; `[]` empty = err); interp.rs eval_slice
  (Python semantics: negative idx, clamp, neg step reverse; step 0 = ValueError) for List/Tuple/Str;
  mentions_name arm. VM: Slice not compiled → tree-walk fallback (bytecode has catch-all). Grammar:
  tree-sitter slice rule (regen via npx, 61/61 corpus incl new corpus/slices.sema) + EBNF+LANGUAGE §6
  index_expr/slice_expr (drift in sync). VERIFIED [1:3],[:2],[2:],[:],[-2:],[::2],[::-1],[1:100],
  str/tuple slices.
- (b1) sorted() treated non-numbers as 0.0 (string sort BROKEN, mixed silent). New classify_order
  (Numeric/Text/Empty or Err) → sorted: strings lexical, mixed → TypeError. (b2) min/max([])→None →
  ValueError; min/max strings lexical; mixed → TypeError (min_max helper). (b3) undefined-name: lookup
  now STRICT (undefined value → NameError); NEW lookup_callee (permissive stub ONLY in call position);
  eval_call uses it for bare-Name callees. VM PARITY: new Op::LoadCallee (uses lookup_callee) emitted
  for bare-name callees in bytecode.rs call() — else VM diverged (read_book→NameError). Verified
  undefined value→NameError, undefined call→stub, all examples pass, VM parity restored.
- tests/sequences.rs (4). GAP: str min/max supported now too.
- MORE HUNTS (same commit series): (1) f-string format spec only did `.Nf` → `{42:05d}`→"42".
  Rewrote format_value = Python mini-lang subset ([fill]align/0/width/.prec/type f,e,d,x,X,o,b,%,s;
  numeric right-align default, str left). (2) modulo was C-style: `-7%3`→-1. Now Python FLOORED
  (sign of divisor): int + float arms + VM fast_bin (parity verified -7%3=2 both). (3) method-op
  footgun: `append(xs,4)` free-fn silently stubbed no-op → lookup_callee errors w/ hint "use x.append(...)"
  for known METHOD_OPS (append/keys/values/items/get/map/... — examples use methods, none free).
  tests/sequences.rs now 7. GAPS (clean errors, deferred): slice ASSIGN xs[1:3]=... (TypeError),
  to_int no whitespace-strip, dict-key display unquoted.

## 2026-07-08 Bug-fix pass #1: arithmetic/collection safety (no hidden errors) — DONE (32 suites, 0 warn)
- User's other priority (after docs+debugging): systematic bug fixing. Baseline: all 9 examples
  run clean normal + SEMA_STRICT=1 + check. Hunted edge cases via black-box probes.
- REAL BUGS FOUND + FIXED (all "hidden error" class — silent-wrong or panic):
  1. Integer overflow SILENT WRAP: `9999999999*9999999999`→wrapped, `MAX+1`→negative, `2**100`→0.
     interp.rs binary_values: Add/Sub/Mul → checked_add/sub/mul → OverflowError; Pow → u32::try_from
     + checked_pow → OverflowError (also catches huge exponent).
  2. `5 % 0` → NaN (fell through int guard to float mod). Now DivisionByZero (int arm + float fallthrough).
  3. `1 << 64` → panic(debug)/mask(release). Shl/Shr → u32::try_from + checked_shl/shr → ValueError.
  4. `len(42)` → 0 (hid a type error). prelude len → TypeError for non-List/Dict/Tuple/Str.
- VM PARITY: bytecode.rs fast_bin Add/Sub/Mul → checked, return None on overflow → defers to
  binary_values which errors (VM ≡ tree-walker; verified SEMA_VM=1 raises OverflowError too).
- NOT bugs (verified clean): OOB index→IndexError, dict miss→KeyError, deep recursion→RuntimeError
  (graceful), neg index works ([1,2,3][-1]=3), unicode index works, 1<"a"/none+1→TypeError.
- GAPS noted (not bugs, clean parse errors): SLICING `xs[a:b]` = parse error (missing feature);
  sorted() of mixed types doesn't error (Python does); min/max([])→None (Python raises).
- tests/arith_safety.rs (5 tests). TEST GOTCHA: parallel tests need unique tmpdir per case (hash
  body, not length — `1<<64` & `1<<10` collided).
- FOLLOW-UP: math domain errors were also silent (math.sqrt(-4)→NaN, log(0)→-inf, exp(1000)→inf).
  prelude ("math", func) dispatch: scalar Int/Float → if finite input yields non-finite output →
  ValueError "math domain error" (matches Python). Tensor path unchanged; normal math intact.
  tests/arith_safety.rs math_domain test (6 total). Float display = "4.0" not "4".

## 2026-07-08 Debugging pt.1: `trace` keyword (LLM self-repair packet) — DONE (31 suites, 0 warn)
- User's 2nd priority = debugging: semad DAP + CLI REPL + a `trace` keyword (stack trace +
  reflected interfaces + docs for LLM self-repair). Started with `trace` (centerpiece).
- errors.rs: RtError.trace = Vec<String> frames (pushed in call_fn on unwind). NEW
  crates/sema-runtime/src/trace.rs: CapturedError{kind,message,frames,evidence};
  Interp.last_error field; capture_error() called at all exec_expect catch sites + the
  top-level uncaught path (loader run_project_impl). build_trace() reflects each frame's
  FnDef (find_fndef scans module_envs Value::Fn + methods) → signature+effects+docstring;
  returns Value::Struct ty="Trace" fields kind/message/frames/interfaces/report/markdown.
- `trace` = prelude BUILTIN (no grammar change): trace(e) sets last_error kind/msg from the
  caught error (frames from capture); trace() = most recent. Attr access via Value::Struct.
- UNCAUGHT errors auto-print the .markdown repair packet to stderr (loader) — the stack
  trace a user sees IS the agent's self-repair context.
- VERIFIED: caught ContractViolation → t.frames=[parse_port,connect], packet has error+
  location + frames + REFLECTED interfaces w/ docstrings + task; uncaught auto-packet.
  Hermetic test tests/trace_packet.rs. Shares the §5.47 doc reflector (signature/docstring).
- Docs LANGUAGE §5.48 + D63.

## 2026-07-08 Debugging pt.2: `sema repl` interactive console — DONE
- crates/sema-runtime/src/repl.rs (pub run_repl): loads a project (its API in scope) or a
  scratch project; persistent Ctx (child of module env). Loop: expressions print, statements
  exec, `def` declares Value::Fn into the module env (persist). Block continuation (line
  ending `:` reads until blank). Meta: `:doc NAME` (interp.reflect → signature+docstring),
  `:trace` (build_trace .report), `:help`, `:q`. `sema repl [project]` wired in main.rs.
- trace.rs: find_fndef + new reflect() made pub(crate) (shared with :doc).
- VERIFIED scripted session: 1+2*3→7, x=10 then x*x→100 (persist), str concat, :doc reflects,
  error → hint, :trace → packet. Docs §5.48 REPL para.

## 2026-07-08 Debugging pt.3: semad — VS Code debugger (DAP) — DONE (31 suites, 0 warn)
- crates/sema-runtime/src/dap.rs (~550 lines): full DAP server on stdio. Inline minimal JSON
  parser (no serde in hot path) + Content-Length framing. Handles initialize/launch/
  setBreakpoints/configurationDone/threads/stackTrace/scopes/variables/evaluate/continue/
  next/stepIn/stepOut/disconnect; events initialized/stopped/output/exited/terminated.
- Interpreter hook: Interp.dbg: Option<DebugState> (breakpoints, frame stack, SourceMap
  cache, step mode, stop_depth, BufReader<Stdin>). exec_stmt calls dbg_step (compute line via
  cached SourceMap, update frame line, pause on breakpoint or step target). call_fn
  dbg_push/dbg_pop (frame w/ name+module+env, after bind so params show as locals). Env.locals()
  added. SINGLE-THREADED RE-ENTRANT: dap_pause runs the DAP loop in-place (Rc/RefCell values
  aren't Send → can't thread). evaluate reuses interp.eval (inspected==executed). Zero cost when
  dbg=None. run_dap: handshake loop → configurationDone → Interp::load + install dbg → run main
  → teardown (terminated/exited) → drain disconnect. Module→file path via canon(run_dir/src/M.sema).
- `sema dap` wired in main.rs. VS Code: editors/vscode contributes breakpoints + `sema` debugger
  type + initialConfigurations; extension.ts registers DebugAdapterDescriptorFactory (sema dap) +
  config provider. tsc ok.
- VERIFIED headless (scripted DAP frames): breakpoint hit @ line 2 → stopped; stackTrace = 2
  frames [add@2, main@6] w/ paths; variables(add) = a=2,b=3; evaluate "a+b"=5; continue → runs
  → sum=5 → terminated; stopOnEntry+next+stepIn+continue steps cleanly, no hang (exit 0).
- Docs LANGUAGE §5.48 (semad shipped) + D64; docs/DEBUGGING.md guide. DEBUGGING COMPLETE
  (trace + repl + semad). Borrow gotcha: clone self.sources BEFORE borrowing self.dbg in dbg_step.

## 2026-07-08 Effect-row discipline: inferred-not-wildcard + `!{*}` escape hatch — DONE
- DESIGN (LANGUAGE §3.6 amendment): an OMITTED `!{...}` row is *inferred*, fail-closed —
  never a wildcard grant. Authority is conspicuous, never the silent default (ocap /
  `unsafe`-style opt-in). Rules: (1) `assure silver`+ requires an explicit row on every
  declared fn; (2) `!{*}` = explicit all-effects top, a `bronze`-only escape hatch.
  `simulate`/`by`, `ported def ... from`, and `provide` derive their row → exempt.
- PARSER/AST (sema-core): `effect_row` accepts `*` → sentinel `Effect{path:["*"]}` +
  `Effect::is_wildcard()`/`row_is_wildcard()`. New `FnDef.from: Option<String>` records
  a `ported def`'s source path (was parsed then discarded) so check can exempt ports.
- RUNTIME (sema-runtime/calls.rs): `check_effects` denies a `!{*}` row under any
  restricting policy (`wildcard_deny_reason`: any unconditional forbid OR non-empty allow);
  runs only under an unrestricting stack. Omitted row = inferred (entry gate no-op; ops
  still gate per-operation).
- STATIC (sema-runtime/check.rs): grade-aware `effect_rows` pass. `Diagnostic` gains a
  `Severity` (Error|Warning); `sema check` prints severity and no longer fails on
  warnings-only. Omitted@silver+ = error; `!{*}`@bronze = warning, @silver+ = error.
- GRAMMAR: sema.ebnf + tree-sitter + SYNTAX.md §3a note updated for `*`.
- VERIFIED: all 9 examples `sema check` clean (found+would-flag 3 latent rowless defs —
  all `ported`/`provide`, correctly exempted); wildcard denied under policy / runs without;
  CLI severity + exit codes. TESTS: +5 core (effect_rows), +6 runtime (effect_rows_check).

## 2026-07-08 Docs: switched `##` → triple-quoted DOCSTRINGS (user pref) — DONE (30 suites, 0 warn)
- User rejected `##` per-line doc comments: token-heavy + ugly + no heading/paragraph
  split. Proposed `#!#` fenced blocks. Offered 3 options (AskUserQuestion w/ previews);
  user picked TRIPLE-QUOTED DOCSTRINGS.
- Sema ALREADY lexes `"""..."""` (raw, multi-line, lex_triple_string → Tok::Str). A
  bare string as the first statement parses: top-level → DeclKind::Stmt(Stmt{Expr(Lit(Str))}),
  body → block.first() same shape. Runtime evaluates it as a NO-OP (check+graphrag pass).
- doc.rs rewritten: extract docstrings from the AST (str_stmt/docstring/module_doc), NO
  source-line scanning. clean_doc = Python inspect.cleandoc (first-line trim + common-indent
  strip + drop lead/trail blanks). Raw triple-quote → LaTeX backslashes survive.
  src_dir falls back to <project> if no src/ (SDK is sdk/sema/, not sdk/src/).
- VERIFIED: module+fn+struct+enum docstrings; multi-line dedent; LaTeX $\|v\|_2=\sqrt{}$
  intact; admonition; ```sema example; --skills frontmatter; SDK ai.sema docstring → docs.
- ADVANTAGE over `##`: fewer tokens, plain-Markdown headings, AND runtime-reflectable (real
  value, future __doc__) — the debugger self-repair substrate. Docs §5.47 rewrite + D62 + DOCUMENTING.md.
- ai.sema header `##`→`"""`. NEXT: debugging (semad + `trace` keyword).

## 2026-07-08 Documentation via reflection (`sema doc`) — DONE (28 suites, 0 warn)
- User: docs + debugging are top priorities, "one after another" — DOCUMENTATION first.
- `##` DOC COMMENTS (§5.47, D62): one more hash than `#`; module block = top of file,
  item block = directly above a def/struct/enum (blank line separates them). Purely
  a doc-tool convention (lexer sees `#` comment — no lexer/parser churn).
- `sema doc <project>` (crates/sema-cli/src/doc.rs): reflects the AST
  (signature/typed params/return/effects/decorators, struct fields + sem descriptors,
  enum variants) → Markdown per module + index.md. Merges the `##` prose (Markdown +
  LaTeX $..$/$$ + GFM admonitions > [!NOTE] + ```sema examples pass through).
  --skills = skill frontmatter (docs load as model context via skills.load, §5.39);
  --html = self-contained KaTeX+marked page. Type rendering via render_type over TypeKind.
  doc_at_top (module) vs doc_above (items) — fixed module-doc grabbing the first fn's doc.
- VERIFIED: reflection output on graphrag modules; ## prose+LaTeX+admonition+example on a
  demo; module vs item doc distinct; DOCS-AS-SKILLS round-trip (skills.load recovers
  name/desc); html has marked.parse+renderMathInElement.
- Docs: LANGUAGE §5.47 + D62; docs/DOCUMENTING.md guide; sdk/sema/ai.sema header → `##`
  (self-documenting SDK showcase). NEXT: debugging (semad + `trace` keyword for LLM
  self-repair) — the reflected-context substrate is now in place.

## 2026-07-08 Native BLIP caption (4th native backend) + hf large-file fix — DONE
- NATIVE VISION CAPTION (candle BLIP, §5.43): sema-model/src/vision.rs
  LocalCaptioner (blip-image-captioning-large + image crate preprocess 384x384
  CLIP-norm + incremental-kv-cache greedy decode, BOS=30522 SEP=102). RealBackend.
  caption cached; interp.caption_seam; native `caption(path)` BUILTIN + VisionError
  fallback. VERIFIED config vision=Salesforce/blip-image-captioning-large →
  caption(scene.png)="there is a red square with a red rectangle on it" on
  metal-gpu, ZERO Python.
- HF LARGE-FILE FIX (sema-model hf_file): hf-hub 0.3 throws RelativeUrlWithoutBase
  on large LFS files (blip 1.9GB failed; embed/whisper small ones worked). Added a
  curl fallback (resolve URL → ~/.cache/sema/models/). General robustness for big models.
- NATIVE VQA REMOVED: candle BLIP is caption-only (no VQA head); prompt-conditioned
  gen gave wrong answers ("hello sema" for "what color?"). NOT shipped. VQA stays on
  Python blip-vqa (correct). Honest.
- NOW FOUR native backends (generate/embed/stt/vision), all zero-Python GPU via the
  config-registry seam. Remaining via Python SDK (all correct): OCR (EasyOCR), VQA
  (blip-vqa), TTS (SpeechT5). Native OCR (TrOCR) deferred (EasyOCR better + trocr
  2-config complex); native TTS deferred (candle TTS = ~1B parler/metavoice, not small).
  deps +image. Docs §5.43 + sdk/README. 28 suites, 0 warn.

## 2026-07-08 Native Whisper STT via candle (zero Python) — DONE
- sema-model/src/stt.rs: LocalTranscriber (candle-transformers whisper + hf-hub
  download + embedded mel filters crates/sema-model/assets/melfilters.bytes 80x201
  f32 + hound WAV read/resample/downmix + greedy decode). RealBackend.transcribe
  cached. interp.transcribe_seam (config [models] stt = HF id/"whisper" + real-model).
  Native `transcribe(path)` BUILTIN (prelude) → seam, typed SttError if unconfigured.
  VERIFIED: config stt=openai/whisper-tiny → transcribe(clip.wav) = "a quick brown
  fox jumps over the lazy dog" on metal-gpu, ZERO Python.
- BUGS fixed: (1) argmax'd decoder HIDDEN states → must final_linear() to vocab
  logits; (2) kv-cache: flush every step (recompute, O(n²), correct for short clips).
- NOW THREE native model backends via config-registry seam (all zero-Python, GPU):
  GGUF generate (§5.33/5.43), candle BERT embed (D61), candle Whisper STT. Docs
  §5.43 updated; sdk/README native STT row. deps +hound, +byteorder.
- default `cargo build` compiles sema-model+candle (workspace member since §5.33);
  the `sema` binary only LINKS candle under real-model. 28 suites green.

## 2026-07-08 Native package registry + native candle embeddings — DONE (28 suites, 0 warn)
> Historical checkpoint; its VCS/URL package and `hf-hub` download descriptions
> are superseded by the current D59/D60 local-only package and cache-only,
> repository-confined Hugging Face contracts at the top of this file.

- NATIVE SEMA PACKAGES (§5.46, D60): sema add now handles BOTH PyPI (uv) AND
  native Sema packages. pkg.rs: is_sema_source (local dir w/ sema-pkg.toml, or
  git+url) → copy/clone into .sema/packages/<name>/ (name from sema-pkg.toml).
  loader.rs: discovers .sema/packages/*/src/*.sema, registers by stem (project
  src overrides). VERIFIED: sema add ../greetings → `from greetings.greet import
  hello` runs. Hermetic test packages_run (temp dir). Hosted index = future.
- NATIVE EMBEDDINGS via candle BERT (§5.43, D61): sema-model/src/embed.rs =
  LocalEmbedder (candle-transformers bert + hf-hub download + mean-pool + L2
  norm). RealBackend.embed (feature-gated, cached). interp.embed_seam: config
  [models] embed contains "/" (HF id) + real-model → real candle embedder, else
  hash. Routed the `embed` builtin + semantic sem_embedding through embed_seam.
  VERIFIED with real-model: all-MiniLM on metal-gpu, "cat on mat"~="kitten on
  rug"=0.62 vs ~="quantum chromodynamics"=-0.045, 384-dim. `~=` now on a real
  model, zero Python. SECOND native backend (after GGUF generate) via same seam.
  Default build = hash fallback (parity preserved). sema-model deps +candle-nn,
  hf-hub, serde_json.
- HONEST: native Whisper STT (candle whisper module exists) = next same-pattern
  adapter; STT works TODAY via the Python SDK (verified). Embeddings chosen as
  the 2nd native backend (higher value — powers ~=/semantic/graphrag).
- Docs §5.46 + §5.43 update + D60/D61.

## 2026-07-08 Package manager + persistent Python worker + pip install — DONE (27 suites, 0 warn)
> Historical checkpoint; its pip-fallback and unpinned-package descriptions are
> superseded by the current exact uv 0.9.17/CPython 3.12.12/fixed-index/hash-lock
> contract at the top of this file.

- PERSISTENT PYTHON WORKER (§5.44, D58, pybridge.rs REWRITE): one warm python
  process (JSON-lines protocol, WORKER_SRC embedded), Interp.py field, lazy start,
  killed on drop. Non-JSON results (numpy arrays, class instances, modules) →
  OBJECT HANDLES (Value::Struct ty="PyObject"). NATIVE dispatch: eval_attr +
  call_value intercept is_pyobj → py_getattr/py_call_obj. numpy/torch scalars
  coerced to values (arrays stay handles → methods work). Worker redirects
  sys.stdout→stderr so lib prints don't corrupt protocol. VERIFIED: np.array().sum()
  =10, .mean()=2.5, .tolist(), numpy.linalg.det=-2. Killed per-call reload.
- SEMA PACKAGE MANAGER (§5.45, D59, crates/sema-cli/src/pkg.rs): sema add/remove/
  list. add → .sema/venv via uv (pip fallback) + install + .sema/packages.txt
  manifest + wire sema.toml [python] bin=<abs venv python> (NOT canonicalized —
  venv symlink must be preserved). VERIFIED: sema add inflection → used from Sema
  (pluralize/humanize/camelize native). Full lifecycle works.
- PIP INSTALL (§32, D... , packaging/pypi/): maturin bin-bindings wheel; project
  "sema-lang", ships the `sema` binary. VERIFIED: built wheel, pip install into
  clean venv, `sema --version`=0.1.0, `sema run examples/graphrag` works. publish
  = maturin publish/twine (needs creds). This was local wheel evidence only:
  PyPI's official endpoint returns 404 for `sema-lang` on 2026-07-11, so the
  public install channel is not shipped. packaging/pypi/README.
- Docs §5.44 rewrite + §5.45 + D58/D59; README/INSTALL/VERDICT updated (pip install
  sema-lang + sema add). Default build/suite unaffected (subprocess/worker uses
  proc; no new heavy dep in default). 27 suites, grammar in sync.
- KEY: the local wheel → `sema add <pypi pkg>` → Python-class interoperability
  path was exercised, but the wheel is not published and package compatibility
  is not universal; neither claim is release evidence yet.

## 2026-07-08 Multimodal SDK RUNNING FOR REAL (no faking) — DONE
- User pushback: "run it outside the sandbox, don't fake." Correct — used
  dangerouslyDisableSandbox + real network. Installed transformers 5.13 + torch
  2.12 (MPS) + easyocr + torchvision into sdk/python/.venv (scripts/build-sdk.sh).
- ALL 4 multimodal capabilities VERIFIED end-to-end THROUGH Sema
  (examples/sdk-multimodal, `sema run`): caption (BLIP) → "a diagram of the two-
  dimensional plane"; ocr (EasyOCR) → "HELLO SEMA"; vqa (BLIP-VQA) "what color is
  the box?" → "red"; speech round-trip TTS(SpeechT5)→wav→STT(whisper-tiny) → "a
  quick brown fox jumps over the lazy dog". Real models, real output.
- transformers 5.x fixes: dropped image-to-text/visual-question-answering pipeline
  tasks → rewrote vision.py (direct BlipForConditionalGeneration/ForQuestionAnswering)
  + ocr.py (TrOCR tokenizer broken in tf5 → switched to EasyOCR, robust) + tts.py
  (direct SpeechT5 + speaker embedding from cmu-arctic-xvectors). stt.py pipeline ok.
- Portable: examples/sdk-multimodal/sema.toml python.bin = "../../sdk/python/.venv/
  bin/python3" (relative → resolves against project cwd = the python subprocess cwd).
- pyproject [models] extras updated (transformers[torch], torchvision, easyocr,
  soundfile, datasets, sentencepiece, sacremoses). models.toml ocr→EasyOCR. sdk/
  README verified-status table. .gitignore: .venv (already), egg-info, spoken.wav.
- NOTE: each python.call spawns a fresh process → reloads the model per call
  (slow but works); embedded persistent python session = the future perf path.
  27 Rust suites still green (multimodal demo not in hermetic suite — needs torch).

## 2026-07-08 Neurosymbolic identity + SDK + install/packaging — DONE (27 suites, 0 warn)
- NEUROSYMBOLIC POSITIONING (docs/NEUROSYMBOLIC.md): researched landscape
  (Scallop PLDI'23, DeepProbLog, NeurASP = neurosymbolic logic DSLs with neural
  predicates). Current claim: Sema targets a general-purpose language with
  neural + symbolic constructs co-native, not a logic DSL. Priority/"first"
  novelty is unverified and is not release evidence. Documented the two halves + 5 guarantee/proof
  DIRECTIONS (effect soundness, syntactic validity, contract-bounded outputs,
  graceful-degradation totality, calibrated Sim). README slogan updated.
- SDK (sdk/, written in Sema): sdk/sema/ai.sema = capability surface (chat/ask/
  embed_text/similarity/caption/vqa/ocr/transcribe/speak) delegating to the
  config-registry seam / python.call HF bindings. sdk/python/sema_sdk/ = real HF
  adapters (blip caption, trocr OCR, whisper-tiny STT, speecht5 TTS) — reuse
  Python, don't reinvent. sdk/models.toml = curated small bundle (hundreds-of-M
  band). examples/sdk-demo (gated in examples_run) VERIFIED: similarity 0.516,
  ask agent works, chat via seam. sdk/README = honest what-runs-where table.
- INSTALL/PACKAGING: scripts/get-models.sh (fetch bundle + write default
  sema.toml), scripts/install.sh (mac/linux build+install+PATH), install.ps1
  (windows), docs/INSTALL.md (3 platforms + cargo-dist path). Cargo.toml
  [workspace.metadata.dist] = cargo-dist config for prebuilt installers (targets
  = 5 OS/arch). HONEST: from-source install + dist config work; signed/notarized
  artifacts = CI release-eng, not executed here.
- HONEST GAPS remaining: vision/OCR/STT/TTS interfaces+adapters are REAL but need
  the HF extras install (transformers[torch]) + models download on first use —
  NOT run in-env (no torch). Second real NATIVE neural backend (candle embed/
  whisper) = future adapter (generate is the proven native one). Embedded CPython,
  per-provider tool adapters, parallel tool calls still future.

## 2026-07-08 Gap-list build: MCP sessions, real-model seam, Node bridge, Sema→Python — DONE (27 suites, 0 warn)
- PERSISTENT MCP SESSIONS (§5.42, D55, skills.rs): McpSession struct (child+stdin+
  reader+next_id) held in Interp.mcp_sessions registry; mcp.connect→Int handle,
  mcp.tools(h)/mcp.call(h,tool,args) reuse the live process, mcp.close(h) kills.
  One-shot string form retained. VERIFIED connect+3 calls+close, 0 leftover procs.
- REAL MODEL SEAM (§5.43, D56, realmodel.rs): sema-runtime gains `real-model`
  feature (optional sema-model dep; sema-cli real-model → sema-runtime/real-model).
  RealBackend (feature-gated; zero-cost stub when off) caches a LocalModel. New
  Interp.agent_generate(prompt,max,mock_fallback) seam: if config [models]
  generate+tokenizer point at real files → real GGUF on GPU drives the turn, else
  mock. tools.run agent step goes through it. VERIFIED: with sema.toml → real model
  loads metal-gpu + generates the loop; without → deterministic mock. THIS is the
  "prove the seam end-to-end" ask; embed/vision/etc plug in identically.
- NODE/TS BRIDGE (§5, INTEROP, crates/sema-node): napi-rs cdylib, EXCLUDED from
  workspace, mirrors sema-py. #[napi] SemaProject{new(path), call(func,arg,module)}.
  build-node.sh → libsema_node.dylib → experiments/interop/node/sema.node.
  VERIFIED node demo.mjs calls Sema in-process, parity results. Same Session surface.
- SEMA→PYTHON (§5.44, D57, pybridge.rs): python.call(module,func,args[,kwargs])
  subprocess bridge (JSON marshaling; interpreter from config python.bin/$SEMA_PYTHON/
  python3). VERIFIED math.sqrt→1.414, statistics.mean→2.5, json.dumps. Embedded
  CPython (PyO3) = next increment, same surface. New stdlib modules: python.
- New stdlib modules: python (STDLIB_MODULES). New Interp fields: mcp_sessions, real.
  Docs §5.42-5.44 + D55-D57; PRIOR-ART gap-list follow-up; VERDICT + interop README
  (3-directions table). Default build/suite unaffected (real-model+node excluded/gated).
- STILL future (honest): per-provider tool adapters, parallel tool calls, verbatim-
  recent compaction tier + disk-offload, real-tokenizer counting, embedded CPython,
  non-text multimodal adapters (vision/OCR/STT/TTS weights+towers) — all plug into
  the config-registry seam `generate` now proves.

## 2026-07-08 Robustness + native tool calling (research-grounded) — DONE (27 suites, 0 warn)
- RESEARCH: 5-agent web sweep → experiments/research/PRIOR-ART.md (OpenCode/Codex/
  Claude Code compaction: headroom-not-% trigger, keep-recent+incremental-summary,
  microcompaction cascade, chars/4 under-counts ~28%; tool-calling common
  denominator + per-provider table + agent-loop guardrails + ~16-item gap list).
  Appended "Sema status vs prior art" completeness review (done/partial/future).
- ROBUSTNESS (§5.40, D53): FOUND+FIXED real crash — stream.rs compact() used
  String::truncate → PANIC on non-UTF8-boundary (budgets 5/9/11 w/ multibyte).
  Fix: truncate_chars (char-safe snap), saturating_mul, clamp_size, catch_unwind
  net on fold/fold_file. degrade() helper: journals + eprintln [sema:warn] +
  recovers; SEMA_STRICT=1 → hard StrictDegrade error. map = per-window recovery.
  Interp.strict field (SEMA_STRICT env). 3 unit tests (truncate/fold crashproof/
  bounded). Verified: prev-crashing budgets + 0 + usize::MAX all complete;
  lenient logs+recovers, strict fails.
- NATIVE TOOL CALLING (§5.41, D54, tools.rs): a Sema fn IS a tool. tools.schema
  (introspect name/params/sem-doc) + tools.run (agentic loop). Model-agnostic
  <tool_call>{...}</tool_call> text protocol (dentate's, OSS gold standard);
  provider-native = adapter (designed). Guardrails: max_steps (1-100), unknown-tool
  + tool-error recovery (via degrade), same-tool-same-args loop detection,
  tool-result truncation w/ marker. mock_agent_step = deterministic policy (real
  candle model = future). Returns {answer,steps,status,trace}. Fixture tools_run
  (loop + VM parity). `tools` stdlib module.
- dentate reference: dentate/dentate/agent.py = the text <tool_call> protocol +
  run_agent loop (parse_tool_call, max_steps) — modeled Sema's on it.
- New stdlib modules: tools (STDLIB_MODULES). Helpers: stream::truncate_chars_pub,
  interp::degrade. Docs §5.40/§5.41, D53/D54; VERDICT §1b + tool-calling note.

## 2026-07-08 In-process Python ext + streams + config + skills/MCP — DONE (26 suites, 0 warn)
> Historical checkpoint; PyO3 0.22 and `import sema` are superseded by PyO3
> 0.29.0 and the `sema-lang-native` / `sema_lang_native` namespace contract.

- IN-PROCESS PYTHON EXTENSION (INTEROP §4.1): crates/sema-py (PyO3 0.22, cdylib
  `sema`, EXCLUDED from workspace so cargo build/test unaffected; built via
  maturin → experiments/interop/build-native.sh). Runtime exposes Session
  (loader.rs: load + call_str JSON-string boundary, no internal types leak).
  `import sema; sema.SemaProject(path).call(fn,arg,module)`. sema_bridge.SemaModule
  prefers native (transport=in-process) else serve fallback — SAME surface.
  graphrag main.sema got top-level api_query/api_search + _CACHE (index built once,
  reused). VERIFIED: demo transport=in-process, parity results, serve fallback works.
  NOTE: wheel embeds sema-runtime → rebuild after runtime changes.
- LONG-STREAM COMPACTION (§5.37, D50, stream.rs): `stream` stdlib module.
  fold/fold_file (streaming fold + budget-triggered compaction, O(window+budget)
  memory — lazy windowing; fold_file streams from disk), search (top-k windows by
  cosine), map (per-window fn), windows. Engine-driven (mock=deterministic proxy).
  VERIFIED: 2.8M-token on-disk book → 127-token digest at 3.4MB RSS (2825 windows,
  161 compactions). Added str.slice/str.len. Fixture stream_run (2 tests, VM parity).
- CONFIG + SMART DEFAULTS (§5.38, D51, config.rs): optional sema.toml (tiny inline
  INI/TOML-subset parser, no dep) → engine.seed/temperature, stream.window/budget,
  [models] capability→model registry. Interp.config field; engine seeded from it;
  stream defaults from it. config.get/config.model/config.temperature namespaces.
  Capability registry: embed/generate/summarize working; ocr/vision/stt/tts =
  adapter interface designed. VERIFIED sema.toml overrides behavior.
- SKILLS + MCP (§5.39, D52, skills.rs): `skills` (load/dir Markdown skills w/
  frontmatter, context merge, register to ModelVal) + `mcp` (REAL stdio JSON-RPC
  client: initialize→tools/list→tools/call; as_skills adapts MCP tools to skills =
  uniform registration). No new syntax (stdlib modules). Child CWD = project root.
  VERIFIED: skills load+merge (hermetic fixture skills_run); MCP client did real
  handshake+call against a Python mock server (2 tools, weather→"sunny 22C").
  MCP not in hermetic suite (needs external proc). New stdlib mods: stream/skills/mcp.
- Docs: §5.37-5.39, D50-D52; VERDICT.md §4b (replace-the-harness); README already current.

## 2026-07-08 Bytecode VM + memory analysis + interop + verdict — DONE (24 suites, 0 warn)
- Committed the full impl first (6a99639; .gitignore now excludes target/node_modules/venv/vsix/models/.sema).
- MEMORY (docs/MEMORY.md): honest analysis + EVIDENCE. Rust = no UAF/overflow/races.
  Measured: 200k transient allocs → 12.7MB peak flat; http.serve 800 reqs → 0MB
  growth (flat 4MB); deep recursion → graceful error (depth>200), no segfault.
  journal streams to file (flat mem). ONE gap: Rc cycles (self-ref data / recursive
  closures) not reclaimed till exit — documented, low severity (OS reclaims;
  serve handlers don't retain cycles), cycle-collector = tier-1.
- BYTECODE VM (§5.36, D49): crates/sema-runtime/src/bytecode.rs — opt-in
  (SEMA_VM=1), slot-resolved locals, stack machine, function-granularity fallback
  to tree-walker (compiler returns None on unsupported constructs → correctness
  safe). Value ops DELEGATE to Interp helpers (binary_values/eval_attr/eval_index/
  call_value/call_bound/call_namespaced) + fast_bin fast path (same-type numeric,
  provably matches). Hook in call_fn_body; get_or_compile cache keyed by Rc ptr;
  is_global from menv+prelude. Measured ~1.35-1.45x on interpreted compute
  (collatz), IDENTICAL results. vm_parity.rs test (whole programs incl graphrag +
  cross-lang parity hold in VM mode). Tree-walker stays reference/default.
  New helpers: vm_iter/vm_set_index/vm_len; eval_index+call_bound pub(crate);
  run_project_vm(root, use_vm) for tests. `[x]*n` repetition already added prior.
- INTEROP (docs/INTEROP.md §0 + experiments/interop/): WORKING v0 Python→Sema
  bridge via serve mode — sema_bridge.py SemaModule spawns `sema run` with
  SEMA_SERVE=1 + SEMA_PORT (free port), talks HTTP, atexit/context-mgr cleanup
  (verified no leftover procs), model/index loaded once. demo.py = plain Python
  using Sema GraphRAG, results match parity. Design doc updated: swappable libs
  (import math ours vs native import python.numpy, explicit + effect-visible when
  incompatible), native FFI (PyO3) + TS (napi) = next. graphrag main honors SEMA_PORT.
- VERDICT (docs/VERDICT.md): the manifesto — fast(parity)/safe(measured)/
  correct(bit-parity)/integrable(interop)/concise(~300 lines), each with evidence
  links. README updated (no longer "no implementation").

## 2026-07-08 Perf pass + explicit imports + modularity — DONE (23 suites, 0 warn)
- PERF: Sema tree-walker now AT PARITY with pure CPython on graphrag (was ~2x
  slower). Index ~7-8ms (was ~17), queries ~1ms (was ~3, now BEATS Python's
  ~1.5ms). Total ~8-9ms both. All bit-parity-preserving. Levers: (1) FxHash
  symbol table (env.rs, replaced SipHash); (2) stable sort_by_score_desc
  (score desc, id asc) → graphrag uses stdlib sort not hand-rolled selection
  sort calling better() ~6300x; (3) `[x]*n` list/str repetition + tensor-based
  l2norm (embeddings flow as native tensors); (4) namespaced-call fast path in
  eval_call (no "math.sqrt" string alloc per call). Bytecode VM = next lever
  (tier-1; also interop/transpile substrate) — documented, not built.
- EXPLICIT IMPORTS (§5.35, D48): math/io/http are library modules requiring
  `import`; effect verbs (fs/net/...) stay ambient (governed by !{} rows); `log`
  stays ambient like print. Missing import = NameError w/ hint (is_stdlib_module
  in prelude.rs, checked in lookup before permissive stub). `import x as y`
  aliases (fixed loader to bind Module(source) not Module(alias)). Only graphrag
  used these, so low blast radius.
- OUTPUT DIR: out/.sema-journal.jsonl → hidden .sema/journal.jsonl (journal.rs);
  gitignored; cleaned stale example out/ dirs.
- MODULARITY: graphrag split into 6 modules (types/embed/similarity/store/api/
  main) with cross-module imports + shared structs + cross-module method
  dispatch. Demonstrates non-monolith layout. sema check clean; tree-sitter
  56/56. Parity STILL bit-exact; HTTP endpoint works.
- New language ops also: list/str repetition `*`, clock.mono_ms, env.var.

## 2026-07-08 GraphRAG parity experiment (Python vs Sema) — DONE
- Full GraphRAG backend in BOTH languages, one-to-one: feature-hash embeddings
  (D=96), JL projection (D→K=32), cosine, coarse-to-fine vector search, kNN graph
  + 1-hop expansion, semantic+full-text search, query API. Spec:
  experiments/graphrag/SPEC.md; shared corpus examples/graphrag/corpus.txt (24).
- Sema impl: examples/graphrag/src/main.sema (gated in examples_run.rs). Python
  ref: experiments/graphrag/python/ (pure stdlib, 13 asserts pass).
- **BIT-EXACT PARITY**: parity_check.py → embeddings max_abs_diff=0.0, all 5
  queries + all FTS terms identical. This is the headline result.
- Perf (M3 Max, both pure interpreters): index build Python ~7.7ms vs Sema
  ~17ms; queries ~1.7ms vs ~3ms. Sema ~2x slower (tree-walker vs CPython
  bytecode VM); native matmul projection halved Sema's build (~35→17ms). Honest:
  does NOT outperform CPython; bytecode compile is the tier-1 path. RESULTS.md.
- HTTP API served from Sema: http.serve → /query, /search (curl-verified).
- Real-LLM capstone: retrieved context → TinyLlama GGUF on Metal GPU via
  `sema infer` → grounded answer. Full stack in the Sema stack.
- Language added: hash_int, words (real tokenizer; `tokens` is a count),
  clock.mono_ms (real clock for bench), http.serve, env.var (real env, gated).
  All bit-parity-preserving. 0 warnings, 23 suites, grammar in sync.

## Definition of done

1. `sema run` executes every example project's `main.sema` under the
   deterministic mock model engine; `sema check` passes on all 47 files.
2. Grammar pipeline: EBNF artifact + lexer + parser + AST (`sema ast` dump);
   all 47 example files parse cleanly.
3. Editor tooling: tree-sitter grammar with highlight queries, VS Code
   extension (highlighting + LSP client), LSP server (diagnostics, completion,
   hover from `sem` descriptors, document symbols).
4. `cargo test` green: lexer/parser golden tests + example E2E runs.

## Architecture rulings (decided, per corpus)

- Rust workspace at `sema/` root: `crates/sema-core` (lexer/parser/AST/diags),
  `crates/sema-runtime` (tree-walking interpreter, prelude, model engine),
  `crates/sema-cli` (`sema` binary: tokens/ast/check/run). `sema-ffi` deferred
  (not needed for Phase-1 deliverables). LSP in `crates/sema-lsp`.
- Interpreter-first (RUNTIME §1.3 tier-0); codegen seam kept, no MLIR yet.
- Model engine = trait; default `MockEngine` (deterministic, seeded) so
  examples run + CI is hermetic; HTTP engine (OpenAI-compatible/ollama) later.
- Soft keywords: lexer emits hard-keyword tokens for the unmarked reserved set
  only; parser matches soft keywords contextually against `Ident`.
- Statistical constructs run honestly-labeled: mock judge returns recorded
  deterministic scores; contracts/effects/policy enforced for real.

## Milestones

- [x] M-A Lexer DONE: indentation (INDENT/DEDENT/NEWLINE, bracket joining),
      f-/sql-/re-strings, triple-quoted strings, `begin lang…end lang`
      foreign-block raw capture, `_` numerics, full operator set;
      `sema tokens --quiet` = 47/47 OK; 6 unit tests.
- [x] M-B Parser + AST DONE: all 47 files parse (`sema parse`, golden test
      crates/sema-core/tests/examples.rs gates it); AST dump via
      `sema parse --ast`; grammar/sema.ebnf extracted + grammar/check-drift.sh
      in sync. Parser notes: soft-keyword directives use adjacency shape
      (Ident+atom ⇒ directive); policy group items → Directive("effect_item")
      with except/where kwargs; `validate expr: block` closes its own line
      (expect_newline tolerates prior Dedent); generators in calls
      `all(x for x in xs)`; chained comparisons desugar to `and`; keywords
      legal as attribute names (`.with(...)`); enum payload variants capture
      kwarg names from call-shaped variant lines.
- [x] M-C `sema check` DONE: `crates/sema-runtime/src/check.rs` — parse
      errors, duplicate top-level defs, and cross-module import resolution
      (name not exported by sibling module), spanned diagnostics. `sema check
      <dir|files>`; all six projects report clean. Undefined *call* targets
      are intentionally not flagged (corpus references illustrative helper
      stubs — see permissive run mode).
- [x] M-D Interpreter + prelude + MockEngine DONE: `sema run <project>`
      executes `main()` for ALL SIX examples to completion (gated by
      crates/sema-runtime/tests/examples_run.rs). Modules: value/env/errors/
      journal/util/json/rex (foundation, by the first interpreter agent) +
      interp/calls/construct/engine (eval, calls, DI, contracts, policies,
      templates, simulate/`~=`/semantics via seeded MockEngine) + the pieces
      completed this session: loader.rs (project discovery, decl registration,
      import wiring, run_main), prelude.rs (builtins + namespaces + verb-typed
      extern stubs), native.rs (ported/bridge externs + real cosine/haversine/
      trapezoid/normalize kernels), CLI run/check. Deterministic (FIXED_EPOCH,
      seeded engine); journals to <project>/out/.sema-journal.jsonl.
      Output: crisis/hybrid/robotics/semantic-library/trial-safety print
      headline log lines; finops-ledger completes with a real journal (DI +
      9 effect crossings + model config) — its data-source stubs return empty
      so the batch loop is skipped (deep pipeline not fixture-wired; runnable
      bar met).
      Key run-mode decisions: undefined corpus helpers (read_book/write_report/
      fetch_*) resolve to journaled extern stubs (Interp.permissive); reader
      verbs (read/fetch/list/import/...) synthesize a typed struct when the
      noun matches a struct name, else empty list; `option()`/`flag()` are the
      args-DSL (option→default kwarg or None, flag→false); no-default config
      fields are None (unset) so consistency `require`s hold; `tokens(x)` is a
      count. Parser fix: block-form enum variants written `a | b | c` on one
      indented line now flatten to variants. Example edit: added a `main()` to
      hybrid-interop (it only had `run_batch`).
- [x] M-G Equations DONE: sema-math kernel engine + interpreter bridge;
      `equation` blocks/defs execute (autodiff/∫/optimizers/linalg/probability).
- [x] M-E Tooling: LSP server DONE (crates/sema-lsp, lib+bin, `sema lsp
      --stdio` CLI alias wired; binary `sema-lsp`:
      stdio JSON-RPC, full-sync diagnostics from parser, hover with `sem`
      descriptors + signatures, completion (keywords + doc symbols),
      documentSymbol; smoke-tested: initialize + didOpen → real diagnostic).
      PENDING: `sema lsp --stdio` alias in sema-cli (add AFTER the
      interpreter agent finishes — avoid concurrent edits to
      crates/sema-cli/src/main.rs); tree-sitter grammar + VS Code extension
      building in background agent (resumed once after an API drop; only
      package scaffolding existed at resume).
- [ ] M-F Test suite green + README quickstart + this file closed out.

## Interpreter design notes (for M-D, decided)

- Value enum: Int/Float/Bool/Str/None/List(Rc<RefCell<Vec>>)/Dict/Set/Tuple/
  Struct{type name, fields BTreeMap}/EnumVariant{enum, variant, payload}/
  Fn(closure)/Builtin/Model(handle)/Sim{score f64, threshold}/Path/Duration/
  Task/Stream(iterator state). Ok/Err/Some are EnumVariant of prelude
  Result/Option; `?` unwraps Ok/Some else early-returns Err.
- Env: lexical scopes, module namespaces from import graph (module path =
  examples/<proj>/src/<file>.sema; package root name maps like
  finops_ledger.domain → src/domain.sema via sema.toml-less convention:
  <pkg>.<mod> where pkg dir name with '-'→'_').
- Contracts: require/ensure/check evaluated (ensure/require raise typed
  ContractViolation error value; check records + passes); `result`/`value`
  bound in postcondition scope.
- simulate def: dispatch to ModelEngine trait (MockEngine: deterministic
  seeded outputs keyed by (fn name, sem text, args digest) producing typed
  values from the declared return type — struct fields filled with
  plausible defaults; log the call to the journal Vec).
- semantics(...)/`~=`: MockEngine returns deterministic score 0.9x (hash-
  seeded); Sim value coerces via threshold with-args; monitors: record only.
- Effects/policy: static row present ⇒ allowed ops recorded; policy decls
  evaluated as allow/forbid lists over effect paths (deny → typed Denied
  error). Taps `|>`: evaluate left, record to collector journal, pass value.
- parallel/spawn/scope: sequential deterministic execution v0.
- print/log.*: real stdout + JSONL journal under out/.sema-journal.jsonl.
- Directives inside defs (scope, expose...) interpreted; unknown suite
  directives are inert config (validated presence only).
- Entry: `sema run <project-dir>` loads src/*.sema, resolves imports,
  runs `main()` in main.sema.

## Log

- 2026-07-07: program started; toolchain verified (rustc 1.92, node 25);
  construct inventory taken (47 files, ~2.5k lines, near-full catalog usage).
- 2026-07-07: M-A + M-B complete (lexer+parser+AST+EBNF artifact+golden
  tests; 47/47). Background agent building tree-sitter grammar + VS Code
  extension (M-E part 1) — check its report under grammar/tree-sitter-sema
  and editors/vscode.
- 2026-07-08: M-C + M-D complete. All six examples run to completion
  (`sema run`) and `sema check` is clean on all; `cargo test` green (11
  suites: lexer, parser golden 47/47, equations, example-run E2E,
  determinism). Two interpreter subagents had raced on the same crate; one
  stood down (collision-detected), leaving the foundation modules. I drove
  the integration solo: wrote loader/prelude/native/check + CLI run/check,
  fixed operator dispatch + enum-block variants + args/config defaults.
  M-E: LSP server done (crates/sema-lsp); tree-sitter + VS Code extension
  done (grammar/tree-sitter-sema 47/47, editors/vscode compiles).
- 2026-07-08: LANGUAGE §5.28 equations (D42) added earlier this session —
  math notation parses (crates/sema-core/src/parser/math.rs + math_ast.rs),
  8 equation tests; native math kernel engine (crates/sema-math) is scaffolded
  but the kernel bodies were NOT completed (that subagent hit the usage limit
  with only the stub in place) — equation *execution* is still pending
  (interp journals+skips EquationBlock). Grammar artifacts: grammar/sema.ebnf
  (synced) + grammar/math.ebnf.

## 2026-07-08 GPU model backend + editor install (D47) — DONE
- Real inference: crates/sema-model (candle 0.8 + Metal GPU, pure Rust, no
  Python). LocalModel::load(gguf, tokenizer) → quantized_llama; generate() greedy/
  temp decode. `sema infer` CLI subcommand behind `real-model` feature (default
  builds link NO candle → stay fast). VERIFIED: TinyLlama-1.1B Q4_K_M loads on
  metal-gpu (~2s), coherent generation, 79.8 tok/s release. Model in models/
  (gitignored); scripts/get-model.sh fetches it. Docs §5.33 + D47.
- FOLLOW-UP: real engine not yet threaded THROUGH the interpreter (sema run still
  uses MockEngine for simulate/semantic; sema infer is the standalone real path).
  candle metal feature is default in sema-model → Mac-only (non-Mac: --no-default-features).
- VS Code extension INSTALLED: packaged sema-language-0.1.0.vsix, `code
  --install-extension` (registered: sema-project.sema-language) + unpacked into
  ~/.vscode/extensions and ~/.cursor/extensions. User must Reload Window.
- Tree-sitter grammar COMPLETED for `**` power (PREC.power=13 right-assoc); sweep
  50/50, new-syntax parse 0 errors. Editor-grammar agent had done the rest.

## 2026-07-08 Semantic operators + math wave 2 (D44–D46) — DONE (20 suites, 0 warnings)
- Semantic operator family EXPANDED (§5.30/D44): full `~` sigil set `~= ~!= ~< ~>
  ~<= ~>= ~+ ~- ~[] ~in ~and ~or ~xor ~not`; **coercion protocol** — a type's
  `embed`/`sem_text` methods pick its representation, so `image_a ~= image_b` is
  real vector cosine (crates/sema-runtime/src/semantic.rs + general struct/impl
  method dispatch in calls.rs `call_instance`). Sigil hygiene: bitwise NOT →
  `bitnot`, strict `xor` added, semantic logic `~and/~or/~xor/~not`.
- Symbolic CAS (§5.31/D45): crates/sema-math/src/symbolic.rs — Sym type +
  simplify/expand/diff/factor/solve(linear,quadratic)/subst; string literal in
  an equation = symbol; arithmetic promotes to symbolic; `sym/diff/simplify/
  expand/factor/solve/subst` equation builtins; renders back as string. Resolves
  Q19 (elementary/univariate). 7 symbolic tests.
- Native tensors (§5.32/D46): Value::Tensor (dense f64, shape) in
  crates/sema-runtime/src/tensor.rs — elementwise +−*/ (+ `**`) with scalar
  broadcast + **dimension safety** (typed ShapeError), matmul, zeros/ones/eye/
  arange/shape/embed, reductions. Bridges equation Vector/Matrix ↔ Tensor.
- Power operator `**` (§5.29): BinOp::Pow, right-assoc, tighter than `*`,
  Int-preserving; StarStar token (also `**kwargs`).
- Stdlib bindings: `math` (pi/e/tau + elementwise cos/sin/exp/ln/sqrt/... over
  scalar or tensor), `io` (read_file/write_file/lines/exists/print/println),
  collections (list append/pop/insert/sort/reverse/index/count/slice/first/last;
  dict get/set/update/pop/setdefault/keys/values/items/len).
- Editor grammars updated by agent a50be3368080d0ecf (tree-sitter grammar.js +
  queries + 3 corpus files; VS Code TextMate) — 50/50 parse, npm compile OK.
  FOLLOW-UP: agent's grammar predates `**` power (minor; examples don't use it).
- Docs: §5.30 expanded, §5.31 + §5.32 new, D44–D46; grammar §6 re-synced; new
  tests semantic_syntax.rs(7)/semantic_run/symbolic.rs(7)/tensors_run + fixtures.
- Q20 (new, implicit): static tensor-shape checker (compile-time dimension
  safety) — runtime enforces today; static layer is future.

## 2026-07-08 Semantic operations (§5.30, D44) — DONE
Brought the core neurosymbolic innovation (semantic operator overloading +
preprocess→infer→postprocess→validate pipeline) into Sema as first-party syntax.
- `~` semantic sigil: `xs ~[query]` semantic subscript, `a ~< b`/`a ~> b`
  semantic ordering (lexer Tilde/SemLt/SemGt; ast SemIndex + BinOp::SemLt/SemGt;
  parser postfix + comparison). `~=` unchanged.
- `semantic` prelude namespace: filter/rank/map/extract/summarize/translate/
  classify/choose/query/combine/correct/unique/similar/select (the curated
  semantic-primitive surface). All derive `model.invoke`.
- Processing pipeline: `with pipeline(pre=[..], post=[..]):` (exec_with special
  form) pushes a SemPipeline; `semantic_op` (crates/sema-runtime/src/semantic.rs)
  runs pre-processors (query transform / modality hooks) → deterministic
  MockEngine inference → post-processors (transform/validate) → BOUNDED
  SELF-REPAIR loop (post returning Err/failing-contract feeds the reason back,
  MAX_REPAIR=3, then RepairExhausted) — closing a loop such libraries leave open,
  reusing the §5.22 ladder concept. Journals `semantic.op`.
- Design choice: strict view is DEFAULT, semantic view is explicitly marked
  (`~`), so model calls stay legible to policy/review — no magic wrapper
  type with a semantic-mode flag, no processor-class sprawl (folded into
  primitives).
- Verified live: `people ~["oldest"]`→Bo(71) via superlative heuristic;
  filter/rank/classify/`~<`; pipeline pre transforms query + post shouts;
  rejecting validator → RepairExhausted caught by expect/except.
- Docs §5.30 + D44; grammar §6 (sem_op) re-synced; fixtures + tests
  (semantic_syntax.rs parse, semantic_run.rs e2e). 18 suites green, 0 warnings.
- Follow-up: tree-sitter + TextMate grammars don't yet highlight the new
  `~[`/`~<`/`~>`/lambda/`*args`/spread/generics syntax (examples don't use them,
  so tree-sitter stays 47/47 — update for editor completeness later).

## 2026-07-08 language-extension program (multi-wave; user request)
Wave 1a DONE (real, tested — 16 suites, 0 warnings, examples green, grammar in
sync, tree-sitter 47/47): `lambda p: e` (parser expr.rs), `*args`/`**kwargs`
(ParamKind + bind_params), `...` spread in list/set/call (ExprKind::Spread +
eval_seq), generics `[T]` on def/struct/enum (type_params, runtime-erased).
Grammar §6 updated (param/type_params/lambda_expr/list_elem), docs §5.29 + D43,
fixture crates/sema-runtime/tests/fixtures/language + language_features.rs test.
Already existed (no work): `with x as T:` (with_stmt), `x => e` lambdas,
`[...]` list literals.

### Remaining waves (tractability assessment)
- Wave 1b [tractable]: namespaces construct; more Python builtins (enumerate,
  zip, map/filter/reduce, slicing `a[i:j]`, dict/set ctors, str.format, etc.).
- Wave 2 [tractable, substantial]: real symbolic CAS in sema-math (symbolic
  expr type; simplify/expand/factor/solve/symbolic-diff/integrate) wired to
  equations returning symbolic forms; resolves Q19.
- Wave 3 [DESIGN+grammar+docs+runtime-scaffold real; live backend needs external
  infra]: tensor/state-dict access (safetensors/candle/tch-rs/ort/tract/GGUF/
  llama.cpp/mistral.rs) — real integration needs those crates (libtorch/ONNX/
  CUDA) + model weights not present here; hardware-close kernel blocks
  (CUDA/OpenMP/MLX) — needs those toolchains; `serve` warm-runtime daemon;
  `sandbox` isolated/limited-privilege execution.
- Wave 4 [docs]: resolve remaining OPEN-QUESTIONS by best real-world approach.
- HONESTY on "no mocks anywhere": the MockEngine is BY DESIGN (deterministic
  hermetic runs, RUNTIME §2.2); real LLM inference requires model weights + a
  backend (llama.cpp/mistral.rs) absent in this env. Wave 3 can add the real
  HTTP model-call engine + GGUF loader + design, but cannot claim live local
  inference or compiled CUDA kernels without that infra. Example helper stubs
  exist because the illustrative examples reference undefined helpers by design.

## Remaining / next
- Optional: fixture-wire finops-ledger's deep pipeline for headline output.
- Optional: equation-purity static check in check.rs (runtime already enforces
  purity: the math engine's surface admits only numeric constructs, so an
  effectful/struct call inside an equation fails as NotImplemented/Undefined).
- Optional: carry `Approx` provenance (method/residual/converged) into the
  runtime instead of unwrapping at the bridge (today it's journaled-lite).

## 2026-07-08 math-engine + final wiring (this turn)
- **sema-math kernel engine DONE** (crates/sema-math, ~1500 lines, std-only,
  5 modules: value/eval/matrix/diff/solvers). Kernels: arithmetic, Σ/Π/⋃/⋂,
  ∀/∃/∃! over finite domains (UnboundedDomain otherwise), sets/logic,
  SetBuilder; dense linear algebra (det/tr/rank/inv/solve/matmul/transpose/
  inner/norm_p/outer/proj/Kron/Hadamard via partial-pivot Gauss);
  probability (E/Var/Cov/Corr/H/cross_entropy/D_KL); numeric ∫ (adaptive
  Simpson), lim (two-sided), Fix (incl. builtin refs like `Fix(cos,·)`), conv;
  optimization (exhaustive-EXACT over discrete, golden-section over intervals,
  gradient-descent+backtracking over Reals(n), quadratic-penalty constraints);
  **forward-mode dual-number autodiff** (vector-forward `Dual{v,d}`) for
  ∇/∂/d-dx/jacobian, Hessian via central-diff of the dual gradient, Δ=tr(H),
  NotDifferentiable on non-smooth points; `‖x‖₂²` special-cased smooth at 0.
  Iterative results are `MathValue::Approx` with method+convergence; exotic
  atlas ops (eig/svd/fft/…) → typed NotImplemented. 19 kernel tests green vs
  analytic ground truth (incl. ridge-loss value + gradient end-to-end).
  Self-authored (the delegated agent produced nothing before I took over; no
  collision). Fixed during bring-up: dual `collect_names` must recurse into
  BigOp/Σ (else the gradient constant-folds to 0); constant args bind as plain
  vars so list-of-vectors data folds through the dual path.
- **Interpreter bridge DONE** (crates/sema-runtime/src/math_bridge.rs): sema-
  runtime now depends on sema-math; `Value::Equation(Rc<EquationDef>)` variant;
  loader registers each `equation` as a callable + into `Interp.equations`;
  `call_value` runs equation calls; `StmtKind::EquationBlock` seeds referenced
  numeric runtime vars, runs items, and flows `:=` bindings back to the runtime
  scope. Value<->MathValue conversion (numeric shapes; Approx unwraps).
  Verified live: `sq_dist=25`, `∇=[-6,-8]`, `∫₀¹x²=0.333`, `argmin=[3,4]`.
  Gated by crates/sema-runtime/tests/equations_run.rs + fixture.
- **`sema lsp --stdio` DONE** (this turn, earlier): see below.

## 2026-07-08 completion-pass log (LSP + review)
- `sema lsp --stdio` DONE: refactored sema-lsp into lib(`sema_lsp::run()`)+bin;
  sema-cli gained a `lsp` subcommand calling the shared server. Smoke-tested
  (initialize handshake responds). VS Code extension already spawns
  `sema lsp --stdio`.
- Code review + cleanup: removed the dead duplicate policy parser
  (build_policy cluster in calls.rs — leftover from the agent collision; mine
  in loader.rs is live), removed the duplicate `flag` match arm, marked
  intentional-future API (`check_endpoint`, Journal::disabled/log,
  extract_numbers, EnumInfo.module) — **workspace now builds with ZERO
  warnings**.
- Verification: `cargo test -p sema-core -p sema-runtime` green; all 6 examples
  run; `sema check` adversarially confirmed catching parse errors + duplicate
  defs + unexported-import diagnostics; interpreter semantics probe confirmed
  correct (contracts enforce, match+guards, `?` propagation, comprehensions,
  f-strings); grammar drift in sync; tree-sitter 47/47.
