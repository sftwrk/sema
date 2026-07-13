# TensorLinalg — Wave 2 handoff (continued through D103)

Status: **dense-f64/bool tensors and the bounded dense-real equation-linalg
slice are landed and focused-green; wider dtype/device/sparse/batched linalg,
performance, and platform evidence remain open.** Historical anchors below
were captured 2026-07-10 and may be stale.

## CONTINUATION DONE (2026-07-11)

- The inherited tensor safety repair now enforces rectangular leaf depth,
  rank-zero-only scalar coercion, bounded constructors/provider embeddings,
  finite-result checks, contraction work limits, typed conversion errors,
  deterministic `max_abs`, consistent NaN clamp semantics, and positive zero
  for empty contractions. Focused runtime regressions are green.
- D99 adds one stride-zero odometer kernel for NumPy-compatible trailing-axis
  broadcasting across ordinary `+ - * / // % **` and binary `math` functions.
  It handles scalars, rank promotion, singleton and zero-sized axes, rejects
  incompatible shapes, and resource-checks the resolved product before
  allocation.
- Evidence: 240/240 seeded add/subtract/multiply cases match executed NumPy
  2.4.6 exactly; tree-walker/VM runtime cases cover ordinary and `math`
  broadcast plus typed shape/resource failures; tensor kernel 4/4, rational
  parity 16/16, scientific stdlib 12/12, registry 7/7, workspace all-target
  check, Tree-sitter 71+5, and the 21/21 release-project gate pass.
- Added `examples/scientific-domains`, a strict runnable Silver project with
  five tests covering the public complex, interval, quaternion, modular, and
  decimal scalar domains.
- D100 adds deterministic signed-axis/`keepdims` dense-f64 `sum` and `mean`
  while preserving exact list reductions. Focused axes 0/1/-1, reduce-all,
  shaped results, empty/error, registry, and tree/VM cases pass; the broad
  NumPy reduction oracle remains open.
- D101 completes product/min/max/arg reductions and closes that oracle gap with
  360/360 executed NumPy cases across ranks 1–3, axes, keepdims, ties, and empty
  identities. Tree/VM and typed empty/NaN/overflow cases are green. Axis arg
  outputs remain f64 tensors until integer dtype lands. The post-D101 full
  workspace, all-target, real-model, registry/docs/LSP, ledger, and 21/21
  release-project gates pass on native arm64.
- D102 replaces monomorphic tensor storage with explicit `f64`/`bool` payloads.
  Uniform bool construction, optional matching `dtype=`, six broadcast
  comparisons, three-way `where`, dtype-preserving iteration/coercion, and
  signed-axis/`keepdims` `any`/`all` are public. Numeric-only kernels and
  foreign numeric boundaries return `DTypeError` for bool tensors. The gate
  matches 360/360 additional NumPy cases and has tree/VM typed-failure parity.
  Post-D102 workspace/all-target/real-model checks, grammar drift, Tree-sitter
  71+5, and all 21 release example projects pass. The release oracle takes
  0.07 s test time (0.16 s process wall time) on this arm64 host; calibrated
  kernel/RSS/platform benchmarks remain open.
- Independent D102 audit then closed five release blockers: all implicit Tensor
  truth contexts now raise `DTypeError` and require explicit `any`/`all` (so
  vector masks cannot bypass contracts); empty bool construction and structural
  Tensor equality work; ordered bool comparisons and bool-branch `where` match
  NumPy; zero-sized broadcasts cannot overflow strides; and reduction output
  shapes are resource-checked before allocation. Invalid bool embedding-provider
  output is journaled before fallback. The strengthened pinned NumPy gate still
  passes 360/360 and runtime lib tests pass 162/162.
- D103 adds shared checked dense-real kernels and public equation `det`, `solve`,
  `inv`, Householder `qr`, and symmetric-only `eigh`. Input/output/work bounds,
  stable finite norms, partial-pivot thresholds, residual/condition checks,
  QR triangularity/orthogonality, and eigen residual/orthogonality are enforced;
  `eig`/`eigenvalues`/`eigenvectors` remain typed unsupported. Registry metadata
  feeds checker/docs/LSP and 4/4 runtime cases cross tree/VM with typed linalg
  errors. One pinned NumPy 2.4.6 subprocess passes 1,000 conditioned matrices
  (`n=1..16`, κ₂≤10⁶), 200 QR, 200 symmetric eigen, and 100 singular cases with
  zero divergences in 0.77 s total on this host; extreme-scale/allocation
  adversarials and full `sema-math` are green.

## HISTORICAL RECON (completed; retained for provenance)
- Full recon of tensor stack: `sema-runtime/src/tensor.rs` (558 ln, tag #2159), `value.rs` TensorVal (435-457, #F48F), `prelude.rs` dispatch (#7897), `native_registry.rs` (#5CDE), `sema-math/src/matrix.rs` (#DE87), `sema-math/src/lib.rs` (#C43B), `sema-math/src/value.rs` MathError (69-79, #7FF3).
- Engine routing proven: VM binops defer to `Interp::binary_values` (bytecode.rs:651-658); tensors never hit `fast_bin`; builtins route through `prelude::call_builtin` (calls.rs:287) for both engines. So kernel+prelude changes cover tree-walker AND VM; parity must still be *tested* via `run_project` + `run_project_vm(root, true)` (loader.rs:50, 264).
- Comparison dispatch confirmed: `binary_values` (interp.rs:697-770) tries `tensor_binop` FIRST (708-712); `tensor_binop` currently returns `None` for Eq/NotEq/Lt/LtEq/Gt/GtEq → falls to `eq_val` (structural, no Tensor arm → false) / numeric_cmp TypeError. Elementwise bool-tensor comparisons slot in cleanly at tensor_binop.
- **Ownership clearance obtained**: SciDomains (irc msg 152ac8a3e947b3aa) approved my editing the `TensorVal` block + its display fn in sema-runtime/src/value.rs. They are adding `Value::Domain(Rc<DomainVal>)` + domains.rs — leave any new `Domain` match arms alone; ping them before whole-file value.rs rewrites.
- Oracle harness convention extracted from `tests/numeric_release_gate.rs` (#1755): pinned `/Users/xpitfire/workspace/cortex/.venv/bin/python3`, `SEMA_W2_PYTHON` override, skip-unless-`SEMA_REQUIRE_PYTHON_PARITY=1`, splitmix64 seeding, ONE python subprocess over JSON-lines, `W2-EVIDENCE`/`W2-TIMING` output lines. Versions to record in headers: numpy 2.4.6, scipy 1.17.1, sympy 1.14.0, torch 2.12.1.

## IN-TREE-BUT-UNVERIFIED

- D99 is verified on native arm64 but has no dedicated performance or
  multi-platform evidence.
- Integer/complex/sparse dtype/device, Tensor/batched linalg, sparse tensors,
  general eig/SVD/LU/Cholesky/expm, calibrated performance, and platform gates
  remain unimplemented.

## NEXT-ACTIONS (ordered; designs are final unless a sibling landed conflicting code — re-grep first)

Toolchain for every step:
`RUSTC=/opt/homebrew/bin/rustc RUSTDOC=/opt/homebrew/bin/rustdoc CARGO_TARGET_DIR=/tmp/sema-target-tensorlinalg /opt/homebrew/bin/cargo <cmd>` from `sema/`. 0 warnings required; explicit exit codes.

### 1. value.rs — dtype payload (SciDomains-cleared)
Replace `TensorVal { shape, data: Vec<f64> }` (value.rs:433-457) with:
- `pub enum DType { F64, Bool }` + `name() -> "f64"|"bool"`.
- `pub enum TensorData { F64(Vec<f64>), Bool(Vec<u8>) }` (derive Debug, Clone, PartialEq; u8 0/1 — spec forbids float 0/1 truth).
- `TensorVal { shape, data: TensorData }` + methods: `numel()` (keep), `len()`, `is_empty()`, `dtype()`, `f64s() -> Option<&[f64]>`, `bools() -> Option<&[u8]>`, `shape_str()` (keep).
- `Value::as_f64` (value.rs:763): rank-0 unwrap via `f64s()` only — Bool scalar tensor stays non-numeric.
- Display `fn tensor` (value.rs:1196-1215): match payload; bool renders `true/false`, header `Tensor[2]:bool([...])`; f64 rendering unchanged.
- `truthy(Tensor)` stays `true` (container-like, document); `eq_val` unchanged (no Tensor arm).

### 2. Compile-fallout sites (exhaustive from grep; compiler will confirm)
Numeric-only sites get `f64s()` + typed `DTypeError` ("bool tensor" message) — NEVER silent 0/1:
- interp.rs:1608, 1680 (`len`→`t.len()`), 1997 — iteration: F64 → Float items; Bool → `Value::Bool` items (iteration as bools is honest, not a numeric bridge).
- interop.rs:222-224; cabi.rs:551-555; capability.rs:64-65; math_bridge.rs:51-57 — f64s() or typed reject for Bool.
- json.rs:1803-1806 (test fixture construction) — `TensorData::F64(vec![1.0])`.
- prelude.rs: 497-515 (dot), 1216-1233 (math unary), 1944-1982 (max_abs), 2100-2105 (clamp), 2151, 2672-2674 (rounding), 2755-2806 (binary math), 3099 (as_list) — f64-only w/ typed DTypeError for Bool.
- tensor.rs everywhere (rewritten anyway); tests at tensor.rs:508-555.

### 3. tensor.rs — kernels (pure fns so sema-math-style direct tests + oracle can hit them without Interp)
- `TensorBuildError` += `DType(String)`, `Unsupported(String)`; `tensor_build_error` maps → kinds `"DTypeError"`, `"UnsupportedError"` (grep first: match existing kind spelling for unsupported, e.g. `NotImplemented`, and reuse if one exists).
- `from_value`/`coerce_tensor`: leaf-kind detection numeric|bool (Value::Bool → Bool dtype; mixed → DType error); `Value::Bool` scalar → rank-0 Bool.
- **DONE D99:** `broadcast_shapes` plus one bounded stride-zero odometer implement
  NumPy trailing alignment for ordinary arithmetic and binary `math` calls.
- `pub fn elementwise_binop(op, a, b) -> Result<TensorVal, TensorKernelError>`; new `TensorKernelError { Shape, DType, Domain, Overflow, Resource, DivisionByZero }`. Arithmetic (Add/Sub/Mul/Div/FloorDiv/Mod/Pow): F64⊗F64 only, Bool → DType (msg: use comparisons + where). Lt/LtEq/Gt/GtEq: F64⊗F64 → Bool tensor, IEEE NaN-compares-false (documented). Eq/NotEq: F64⊗F64 and Bool⊗Bool → Bool; mixed dtype → DType. Keep existing div-zero pre-scan + finite-in/non-finite-out Domain/Overflow checks (tensor.rs:320-357 semantics).
- `Interp::tensor_binop`: route comparisons too (advisory: binary_values already tries tensors first).
- Reductions: `pub enum Reduction { Sum, Prod, Mean, Min, Max, ArgMin, ArgMax }`; `pub fn reduce(t, op, axis: Option<i64>, keepdims: bool) -> Result<ReduceOut, TensorKernelError>`, `ReduceOut { Scalar(f64), Index(usize), Tensor(TensorVal) }`. F64 only (Bool → DType). Axis: negative normalized, OOB → Shape; rank-0 + axis → Shape. Decomposition outer×axis×inner, sequential j-loop = deterministic order, f64 accumulator. Empty: Sum→0.0, Prod→1.0 (identities); Mean/Min/Max/ArgMin/ArgMax → Domain (documented NumPy divergence: typed error, not NaN/warning). NaN in Min/Max/Arg* slice → Domain "cannot order NaN" (matches max_abs convention, prelude.rs:1974-1980). All-finite→non-finite accumulator → Overflow. Arg* axis output = f64 tensor of exact small ints (≤1e6 exact in f64, documented); axis=None → Index → Value::Int.
- `pub fn bool_reduce(t, all: bool, axis, keepdims)`: Bool payload ONLY (spec: no float 0/1 truth) → any (empty→false) / all (empty→true); F64 tensor → DType error at the kernel boundary.
- `pub fn where_select(cond, a, b)`: cond Bool; a.dtype == b.dtype (F64→F64, Bool→Bool; mixed → DType); 3-way broadcast.
- `tensor_matmul`: Bool operand → DTypeError; doc: batched rank>2 matmul explicitly out of scope → ShapeError (no NumPy stacking implied). Matrix exponential: NOT a runtime name (fail-closed registry can't hold an always-erroring example) — lives in linalg.rs as typed Unsupported.
### 4. prelude.rs (arms small; append-only; irc siblings on overlap)
- BUILTINS const (prelude.rs:66-170): append `"prod", "argmin", "argmax", "where", "dtype"`.
- New arms delegating to tensor.rs: `"prod"|"argmin"|"argmax"` → shared `tensor_reduce_builtin` (TensorLike coerce, kwargs axis:Int|None, keepdims:Bool, others → TypeError); `"where"` (3 args); `"dtype"` (returns Str "f64"/"bool").
- `sum_builtin`/`mean_builtin`: tensor branch ONLY when `args[0]` is `Value::Tensor` (advisory: legacy exact int/rational path for lists MUST stay; Embedding stays legacy). `sum(tensor, start=…)` → TypeError (documented). Empty tensor sum → Float(0.0) (was exact Int 0 via legacy flatten — documented NumPy-aligned change).
- `"min"/"max"` arms: tensor branch when single Tensor arg (axis/keepdims kwargs); NaN → typed Domain (was silent keep-left); legacy path untouched otherwise.
- `"any"/"all"` arms: tensor branch first — Bool tensors only; F64 tensor → typed DTypeError prescribing the explicit rewrite `any(t != 0.0)` / `all(t != 0.0)` (documented behavior change: today `any(f64_tensor)` works via as_list truthiness — add a both-engine test asserting the new typed error). Legacy list/iterable path untouched after the tensor branch.
- `"tensor"` arm: accept `dtype=` kwarg: "f64"/"bool" enforced against payload kind (no implicit conversion → DTypeError); "i64"/"f32"/"f16"/"bf16" → UnsupportedError (typed, message names the supported set); unknown → ValueError.

### 5. native_registry.rs
- Modify 6 existing rows (justified: tensor family is this lane's): Math.sum + Builtin.sum keywords → `Only(["start","axis","keepdims"])`; Math.mean + Builtin.mean → `Only(["axis","keepdims"])`; Math.tensor + Builtin.tensor → `Only(["dtype"])` + domain note. Update matmul/dot rows' doc: "no batched rank>2 stacking".
- Append marked section `// ---- TensorLinalg lane (W2): reductions, dtype, bool tensors ----` with Builtin rows: prod, argmin, argmax, where, dtype, min, max, any, all (examples must EXECUTE: `prod(tensor([2.0,3.0]))`, `any([true])`, `min(3,1)`…). No Math forwards added (keeps `runtime_math_dispatch_names` untouched). Consistency test `tests/native_registry.rs` will enforce.

### 6. sema-math: linalg.rs + matrix.rs rewiring
- lib.rs: `mod linalg;` + `pub use linalg::{...}` (public so tests/linalg.rs hits kernels directly, no eval glue).
- linalg.rs: `pub enum LinalgError { Shape{..}, Singular{detail}, IllConditioned{condition: f64, residual: f64, detail}, NonSymmetric{max_asymmetry: f64}, NonFinite{what}, Unsupported{what}, Resource{msg} }` — tests assert variants, not substrings. Kernels over `(n, &[f64])` row-major: `lu_factor` (partial pivot; pivot < eps·‖A‖∞ → Singular), `solve` (LU + residual check ‖Ax−b‖∞/(‖A‖∞‖x‖∞+‖b‖∞) ≤ 1e-10 else IllConditioned with cond∞ = ‖A‖∞·‖A⁻¹‖∞ computed via n LU solves — n≤16 so exact is cheap), `det` (LU product; singular → Ok(0.0)), `inv` (n RHS solves + ‖AX−I‖ residual gate), `qr` (Householder; self-checks ‖QᵀQ−I‖ ≤ 1e-10 and ‖QR−A‖/‖A‖ ≤ 1e-10), `eigh` (symmetry gate max|a−aᵀ| ≤ tol·‖A‖ else NonSymmetric; cyclic Jacobi, ≤64 sweeps bound → else typed nonconvergence via IllConditioned/Diverged-style variant; ascending eigenvalues, ‖Av−λv‖ residual), `expm` → `Err(Unsupported)` + test.
- matrix.rs: reroute `determinant`/`solve`/`inverse` (matrix.rs:292-449) through linalg kernels, mapping LinalgError → MathError. FIRST grep `MathError::` match sites: if only constructed/Displayed, append `SingularMatrix{..}`/`IllConditioned{condition,residual}` variants in sema-math/src/value.rs (unowned; tiny append + Display arms); if exhaustive matches exist in CasCalc files, fall back to `DomainError{msg}` with `SingularMatrix:`/`IllConditioned:` prefixes and note it.

### 7. Tests (the acceptance)
- `sema-runtime/tests/tensor_core.rs` + `tests/fixtures/tensor_oracle.py`:
  (a) Oracle vs PURE KERNELS (volume): splitmix64-seeded generation; ONE python (numpy) subprocess, JSON-lines; rel tol 1e-12·scale (NumPy pairwise summation ≠ our sequential — bit-equality is WRONG target). Counts: reductions ≥300 (shapes rank 0-4, all axes, keepdims both, empty-axis cases, identities), broadcasting ≥200 (incl. scalar, (3,1)×(1,4), rank promotion, ≥30 asserted reject cases), bool/comparison/any/all/where ≥100. Print `W2-EVIDENCE` case counts; skip-vs-require via `SEMA_REQUIRE_PYTHON_PARITY`.
  (b) BOTH-ENGINE runtime suite (advisory blocker — kernels alone insufficient): ~30 sema snippets through `run_project` AND `run_project_vm(root,true)` (pattern: scientific_stdlib.rs:10-21 tmp-project builder + loader.rs:264): axis/keepdims kwargs, dtype= kwarg incl. UnsupportedError for "f32", comparisons→bool tensor display, where/any/all, broadcast success + ShapeError text, DTypeError on bool arithmetic, empty-reduction identities + typed errors, argmin Int result, sum-legacy-list exactness regression (`sum([1,2,3]) == 6` stays Int).
- `sema-math/tests/linalg.rs` + `tests/fixtures/linalg_oracle.py`: ≥1,000 seeded matrices n∈1..=16 built A=Q₁·diag(σ)·Q₂ᵀ (σ log-spaced, cond ≤1e6) — solve/det/inv vs numpy (residual-checked, det rel tol 1e-8); symmetric subset A=QDQᵀ → eigh vs `numpy.linalg.eigvalsh`; ~100 constructed singular (rank-deficient) → assert `LinalgError::Singular` classification, never a solution; expm → Unsupported.
- Commands: `cargo test -q -p sema-runtime --test tensor_core`, `cargo test -q -p sema-math --test linalg`, `cargo build -q` (0 warnings), plus `cargo test -q -p sema-runtime --test native_registry --test tensors_run --test scientific_stdlib` (regression on touched surface). Oracle runs with `SEMA_REQUIRE_PYTHON_PARITY=1`.

### Coordination state
- SciDomains: value.rs TensorVal/display clearance granted (do NOT touch their Value::Domain arms / domains.rs).
- Registry: 6-row modification set listed above must be mentioned to SciRegistry when landing.
- CasCalc: matrix.rs reroute changes MathError *construction* only; if adding MathError variants, irc CasCalc first (their eval.rs/solvers.rs may match on it).
- DO-NOT-TOUCH list unchanged: grammar (NO new syntax — `where`/`prod`/etc. are plain builtins), journal/debug_web/replay/loader, pkg.rs, STATUS/TODO/tasks/PRODUCTION-READINESS/LANGUAGE §6.

### Acceptance left

Items 1–6 are complete through D103. Broadcasting has 240 executed NumPy cases,
numeric reductions have 360, bool/comparison/where/reduction has 360, and dense
linalg has the required 1,000 conditioned matrices plus decomposition/singular
subsets, with runtime tree/VM evidence. Integer/complex/sparse/device dtypes,
Tensor/batched/sparse/general linalg, and performance/platform gates remain.
