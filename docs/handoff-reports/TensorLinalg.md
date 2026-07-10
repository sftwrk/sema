# TensorLinalg — Wave 2 handoff (BUDGET WRAP-UP at recon completion)

Status: **recon + design complete, ZERO code edits made**. Tree untouched by this lane; baseline compiles as inherited. All file/line anchors below verified 2026-07-10 against snapshot tags noted inline (re-`read` before editing; tags go stale).

## DONE (evidence)
- Full recon of tensor stack: `sema-runtime/src/tensor.rs` (558 ln, tag #2159), `value.rs` TensorVal (435-457, #F48F), `prelude.rs` dispatch (#7897), `native_registry.rs` (#5CDE), `sema-math/src/matrix.rs` (#DE87), `sema-math/src/lib.rs` (#C43B), `sema-math/src/value.rs` MathError (69-79, #7FF3).
- Engine routing proven: VM binops defer to `Interp::binary_values` (bytecode.rs:651-658); tensors never hit `fast_bin`; builtins route through `prelude::call_builtin` (calls.rs:287) for both engines. So kernel+prelude changes cover tree-walker AND VM; parity must still be *tested* via `run_project` + `run_project_vm(root, true)` (loader.rs:50, 264).
- Comparison dispatch confirmed: `binary_values` (interp.rs:697-770) tries `tensor_binop` FIRST (708-712); `tensor_binop` currently returns `None` for Eq/NotEq/Lt/LtEq/Gt/GtEq → falls to `eq_val` (structural, no Tensor arm → false) / numeric_cmp TypeError. Elementwise bool-tensor comparisons slot in cleanly at tensor_binop.
- **Ownership clearance obtained**: SciDomains (irc msg 152ac8a3e947b3aa) approved my editing the `TensorVal` block + its display fn in sema-runtime/src/value.rs. They are adding `Value::Domain(Rc<DomainVal>)` + domains.rs — leave any new `Domain` match arms alone; ping them before whole-file value.rs rewrites.
- Oracle harness convention extracted from `tests/numeric_release_gate.rs` (#1755): pinned `/Users/xpitfire/workspace/cortex/.venv/bin/python3`, `SEMA_W2_PYTHON` override, skip-unless-`SEMA_REQUIRE_PYTHON_PARITY=1`, splitmix64 seeding, ONE python subprocess over JSON-lines, `W2-EVIDENCE`/`W2-TIMING` output lines. Versions to record in headers: numpy 2.4.6, scipy 1.17.1, sympy 1.14.0, torch 2.12.1.

## IN-TREE-BUT-UNVERIFIED
None. No files were created or modified by this lane (this report excepted).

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
- `pub fn broadcast_shapes(a, b) -> Result<Vec<usize>, String>`: NumPy rule — trailing alignment, equal-or-1, rank promotion; else ShapeError. Odometer iteration (incremental offsets, stride 0 on stretched axes) for deterministic row-major order.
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

### Acceptance left (unchanged from assignment)
Items 1-6 all unimplemented. Both new test targets green on both engines with oracle case counts ≥300/≥200/≥100 and ≥1,000 linalg gate; `cargo build -q` 0 warnings; this report updated with evidence lines + exit codes.
