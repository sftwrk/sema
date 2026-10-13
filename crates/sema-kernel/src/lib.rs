//! Native kernels for f64-lane Sema equations (LANGUAGE §5.28 "Native
//! kernels", D159; canon C19 — the schedule cannot change meaning).
//!
//! An `equation` whose parameters are all `f64`/`Vec[f64]` evaluates in IEEE
//! f64 in the interpreter (`sema_math::native`). When its body stays inside
//! the kernel fragment (see [`lower`](crate::lower) docs, mirrored in
//! LANGUAGE.md) this crate lowers it to a typed straight-line IR and compiles
//! that with Cranelift. Compiled and interpreted evaluation are bit-identical
//! by construction: the same IEEE operations in the same order, the same
//! nearest-f64 literals, and the same Rust function pointers for every
//! library function.
//!
//! # Rust API (for `sema-physics` and other native engines)
//!
//! ```ignore
//! let eval = sema_math::EvalCtx::with_funcs(table);          // program equations
//! let resolve = |name: &str| eval.resolve(name);
//! let u = Kernel::compile_def(&lj_def, &resolve)?;            // U(r, eps, sigma)
//! let (_force_def, du) = derive_def(&lj_def, "r", &resolve)?;    // dU/dr as an equation + kernel
//! let u_fn: ScalarFn = u.scalar_fn()?;                        // Send + Sync + Clone
//! let energy = u_fn.call(&[r, eps, sigma]);
//! let rhs: RhsFn = ode_kernel.rhs_fn(state_len, n_params)?;   // f(t, y: Vec[f64], p...)
//! rhs.call(t, &y, &params, &mut dy);
//! ```
//!
//! Kernels are cached process-wide by the semantic hash of their IR, are
//! `Send + Sync`, and may be called from any number of threads (rayon).
//!
//! # Backends
//!
//! `SEMA_KERNEL_BACKEND` selects the backend once per process: unset/`auto`
//! = Cranelift JIT on hosts Cranelift supports, else the IR interpreter;
//! `jit` = the JIT (an error on an unsupported host); `interp` = the IR
//! interpreter. Any other value is a [`KernelError::Backend`]. A compile
//! failure is always an error — the IR interpreter is never a silent fallback.

mod interp;
pub mod ir;
mod jit;
mod lower;
pub mod metal_f32;

use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex};

use sema_core::math_ast::EquationDef;
use sema_core::span::Span;
use sema_math::native::{KernelProvider, NativeCallable, NativeFn, Resolver};
use sema_math::{FuncVal, MathError};

pub use sema_math::native::{LaneParam, ResultShape};

use crate::ir::Program;
use crate::jit::RawKernel;

/// Why an equation is not a kernel, or why a kernel could not be built/run.
#[derive(Debug, Clone, PartialEq)]
pub enum KernelError {
    /// A parameter is not annotated `f64`/`Vec[f64]` (or there are none), so
    /// the equation is not in the f64 lane.
    NotF64Lane {
        equation: String,
        param: Option<String>,
        span: Span,
    },
    /// A construct outside the kernel fragment.
    Unsupported {
        equation: String,
        span: Span,
        construct: String,
        detail: String,
    },
    /// The callable is not a top-level equation.
    NotEquation { detail: String },
    /// Symbolic differentiation failed (`derive`).
    Derivative { msg: String },
    /// Backend selection failed (invalid `SEMA_KERNEL_BACKEND`, JIT requested
    /// on a host without a Cranelift ISA).
    Backend { msg: String },
    /// Cranelift rejected the generated code (an internal error).
    Codegen { equation: String, msg: String },
    /// A call does not match the kernel's layout.
    Shape { msg: String },
}

impl KernelError {
    /// Whether this says "the equation is outside the kernel fragment" (as
    /// opposed to a backend failure or a misuse of a built kernel).
    pub fn is_fragment(&self) -> bool {
        matches!(
            self,
            KernelError::NotF64Lane { .. }
                | KernelError::Unsupported { .. }
                | KernelError::NotEquation { .. }
        )
    }

    /// Source span of the offending construct, when there is one.
    pub fn span(&self) -> Option<Span> {
        match self {
            KernelError::NotF64Lane { span, .. } | KernelError::Unsupported { span, .. } => {
                Some(*span)
            }
            _ => None,
        }
    }

    /// The equation whose source contains [`span`](Self::span).
    pub fn equation(&self) -> Option<&str> {
        match self {
            KernelError::NotF64Lane { equation, .. }
            | KernelError::Unsupported { equation, .. } => Some(equation),
            _ => None,
        }
    }
}

impl fmt::Display for KernelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KernelError::NotF64Lane {
                equation,
                param: Some(param),
                ..
            } => write!(
                f,
                "equation `{equation}` is not kernel-able: parameter `{param}` must be annotated `f64` or `Vec[f64]`"
            ),
            KernelError::NotF64Lane { equation, param: None, .. } => write!(
                f,
                "equation `{equation}` is not kernel-able: a kernel needs at least one `f64`/`Vec[f64]` parameter"
            ),
            KernelError::Unsupported {
                equation,
                construct,
                detail,
                ..
            } => {
                write!(f, "equation `{equation}` is not kernel-able: {construct}")?;
                if !detail.is_empty() {
                    write!(f, " — {detail}")?;
                }
                Ok(())
            }
            KernelError::NotEquation { detail } => write!(f, "not kernel-able: {detail}"),
            KernelError::Derivative { msg } => write!(f, "symbolic derivative failed: {msg}"),
            KernelError::Backend { msg } => write!(f, "kernel backend unavailable: {msg}"),
            KernelError::Codegen { equation, msg } => {
                write!(f, "native code generation failed for `{equation}`: {msg}")
            }
            KernelError::Shape { msg } => write!(f, "kernel call shape mismatch: {msg}"),
        }
    }
}

impl std::error::Error for KernelError {}

/// The kernel execution backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// Cranelift JIT-compiled native code.
    Jit,
    /// The IR interpreter (explicit `SEMA_KERNEL_BACKEND=interp`, or a host
    /// without a Cranelift ISA).
    Interp,
}

static BACKEND: LazyLock<Result<Backend, String>> = LazyLock::new(|| {
    let auto = || {
        if jit::host_supported() {
            Backend::Jit
        } else {
            Backend::Interp
        }
    };
    match std::env::var("SEMA_KERNEL_BACKEND") {
        Err(std::env::VarError::NotPresent) => Ok(auto()),
        Err(std::env::VarError::NotUnicode(_)) => {
            Err("SEMA_KERNEL_BACKEND is not valid UTF-8".into())
        }
        Ok(value) => match value.as_str() {
            "" | "auto" => Ok(auto()),
            "jit" if jit::host_supported() => Ok(Backend::Jit),
            "jit" => {
                Err("SEMA_KERNEL_BACKEND=jit, but Cranelift has no backend for this host".into())
            }
            "interp" => Ok(Backend::Interp),
            other => Err(format!(
                "SEMA_KERNEL_BACKEND={other:?} is not one of `auto`, `jit`, `interp`"
            )),
        },
    }
});

/// The process's kernel backend (selected once from `SEMA_KERNEL_BACKEND`).
pub fn backend() -> Result<Backend, KernelError> {
    BACKEND.clone().map_err(|msg| KernelError::Backend { msg })
}

struct Compiled {
    program: Program,
    hash: String,
    raw: Option<RawKernel>,
}

static CACHE: LazyLock<Mutex<HashMap<String, Arc<Compiled>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Number of distinct compiled kernels in the process cache.
pub fn cache_len() -> usize {
    CACHE.lock().unwrap_or_else(|p| p.into_inner()).len()
}

fn compiled(program: Program) -> Result<Arc<Compiled>, KernelError> {
    let backend = backend()?;
    let hash = program.semantic_hash();
    if let Some(hit) = CACHE.lock().unwrap_or_else(|p| p.into_inner()).get(&hash) {
        return Ok(hit.clone());
    }
    let raw = match backend {
        Backend::Jit => Some(jit::compile(&program)?),
        Backend::Interp => None,
    };
    let entry = Arc::new(Compiled {
        program,
        hash: hash.clone(),
        raw,
    });
    Ok(CACHE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .entry(hash)
        .or_insert(entry)
        .clone())
}

/// A compiled f64-lane equation. Cheap to clone; `Send + Sync`.
#[derive(Clone)]
pub struct Kernel {
    compiled: Arc<Compiled>,
    name: String,
}

impl fmt::Debug for Kernel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Kernel")
            .field("name", &self.name)
            .field("hash", &self.compiled.hash)
            .field("params", &self.compiled.program.params)
            .field("shape", &self.compiled.program.shape)
            .finish()
    }
}

/// Check that `def` is a kernel-able equation without generating code (the
/// `sema check` hook).
pub fn check(def: &Rc<EquationDef>, resolve: Resolver<'_>) -> Result<(), KernelError> {
    lower::lower_def(def, resolve).map(|_| ())
}

/// The IR a kernel-able equation lowers to (diagnostics, tests).
pub fn lower(def: &Rc<EquationDef>, resolve: Resolver<'_>) -> Result<Program, KernelError> {
    lower::lower_def(def, resolve)
}

/// Symbolic derivative `∂eq/∂var` as an f64-lane equation (the same value
/// `diff(eq, "var")` returns in Sema) plus its compiled kernel.
pub fn derive(
    f: &Rc<FuncVal>,
    var: &str,
    resolve: Resolver<'_>,
) -> Result<(Rc<EquationDef>, Kernel), KernelError> {
    let def = sema_math::derive_equation(f, var, resolve)
        .map_err(|e| KernelError::Derivative { msg: e.to_string() })?;
    let kernel = Kernel::compile_def(&def, resolve)?;
    Ok((def, kernel))
}

/// [`derive`] from an equation definition.
pub fn derive_def(
    def: &Rc<EquationDef>,
    var: &str,
    resolve: Resolver<'_>,
) -> Result<(Rc<EquationDef>, Kernel), KernelError> {
    derive(&sema_math::func_val(def), var, resolve)
}

impl Kernel {
    /// Compile a callable (must be a top-level equation).
    pub fn compile(f: &Rc<FuncVal>, resolve: Resolver<'_>) -> Result<Kernel, KernelError> {
        let program = lower::lower(f, resolve)?;
        let name = program.name.clone();
        Ok(Kernel {
            compiled: compiled(program)?,
            name,
        })
    }

    /// Compile an equation definition.
    pub fn compile_def(
        def: &Rc<EquationDef>,
        resolve: Resolver<'_>,
    ) -> Result<Kernel, KernelError> {
        let program = lower::lower_def(def, resolve)?;
        let name = program.name.clone();
        Ok(Kernel {
            compiled: compiled(program)?,
            name,
        })
    }

    /// The equation this handle was compiled from.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Hex SHA-256 of the kernel IR (the cache key).
    pub fn semantic_hash(&self) -> &str {
        &self.compiled.hash
    }

    pub fn backend(&self) -> Backend {
        if self.compiled.raw.is_some() {
            Backend::Jit
        } else {
            Backend::Interp
        }
    }

    /// Lane of each equation parameter, in order.
    pub fn params(&self) -> &[LaneParam] {
        &self.compiled.program.params
    }

    pub fn scalar_count(&self) -> usize {
        self.compiled.program.scalar_count
    }

    /// Minimum length of each vector parameter, in vector order.
    pub fn min_vector_lens(&self) -> &[usize] {
        &self.compiled.program.min_vector_lens
    }

    pub fn result_shape(&self) -> ResultShape {
        self.compiled.program.shape
    }

    /// Number of IR nodes after pruning (a size measure).
    pub fn node_count(&self) -> usize {
        self.compiled.program.nodes.len()
    }

    /// Checked call: `scalars` are the scalar parameters in order, `vectors`
    /// the vector parameters in order, `out` receives `result_shape().len()`
    /// values.
    pub fn call(
        &self,
        scalars: &[f64],
        vectors: &[&[f64]],
        out: &mut [f64],
    ) -> Result<(), KernelError> {
        let p = &self.compiled.program;
        if scalars.len() != p.scalar_count {
            return Err(KernelError::Shape {
                msg: format!(
                    "`{}` takes {} scalar(s), got {}",
                    self.name,
                    p.scalar_count,
                    scalars.len()
                ),
            });
        }
        if vectors.len() != p.min_vector_lens.len() {
            return Err(KernelError::Shape {
                msg: format!(
                    "`{}` takes {} vector(s), got {}",
                    self.name,
                    p.min_vector_lens.len(),
                    vectors.len()
                ),
            });
        }
        for (i, (v, need)) in vectors.iter().zip(&p.min_vector_lens).enumerate() {
            if v.len() < *need {
                return Err(KernelError::Shape {
                    msg: format!(
                        "`{}` vector #{i} needs at least {need} element(s), got {}",
                        self.name,
                        v.len()
                    ),
                });
            }
        }
        if out.len() != p.shape.len() {
            return Err(KernelError::Shape {
                msg: format!(
                    "`{}` produces {} value(s), output has {}",
                    self.name,
                    p.shape.len(),
                    out.len()
                ),
            });
        }
        // SAFETY: every length the generated code relies on was checked above.
        unsafe { self.call_unchecked(scalars, vectors, out) };
        Ok(())
    }

    /// # Safety
    /// `scalars.len() == scalar_count()`, each `vectors[i].len() >=
    /// min_vector_lens()[i]`, `out.len() == result_shape().len()`.
    unsafe fn call_unchecked(&self, scalars: &[f64], vectors: &[&[f64]], out: &mut [f64]) {
        match self.compiled.raw {
            Some(raw) => {
                let mut ptrs = [std::ptr::null::<f64>(); 4];
                let heap: Vec<*const f64>;
                let vp = if vectors.len() <= ptrs.len() {
                    for (slot, v) in ptrs.iter_mut().zip(vectors) {
                        *slot = v.as_ptr();
                    }
                    ptrs.as_ptr()
                } else {
                    heap = vectors.iter().map(|v| v.as_ptr()).collect();
                    heap.as_ptr()
                };
                // SAFETY: lengths guaranteed by the caller; `raw` has the
                // `RawKernel` ABI and reads only the checked slots.
                unsafe { raw(scalars.as_ptr(), vp, out.as_mut_ptr()) }
            }
            None => interp::run(&self.compiled.program, scalars, vectors, out),
        }
    }

    /// Evaluate through the IR interpreter regardless of the process backend
    /// (same checks as [`call`](Self::call)). For differential testing: the
    /// JIT, the IR interpreter and the equation interpreter must agree.
    pub fn call_ir(
        &self,
        scalars: &[f64],
        vectors: &[&[f64]],
        out: &mut [f64],
    ) -> Result<(), KernelError> {
        let mut probe = vec![0.0; out.len()];
        self.call(scalars, vectors, &mut probe)?;
        interp::run(&self.compiled.program, scalars, vectors, out);
        Ok(())
    }

    /// Evaluate an all-scalar, scalar-result kernel.
    pub fn eval_scalar(&self, args: &[f64]) -> Result<f64, KernelError> {
        let mut out = [0.0];
        self.call(args, &[], &mut out)?;
        Ok(out[0])
    }

    /// A hot-loop handle for an all-scalar, scalar-result kernel
    /// (`U(r, eps, sigma)`): `ScalarFn::call(&[f64]) -> f64`.
    pub fn scalar_fn(&self) -> Result<ScalarFn, KernelError> {
        let p = &self.compiled.program;
        if !p.min_vector_lens.is_empty() || p.shape != ResultShape::Scalar {
            return Err(KernelError::Shape {
                msg: format!("`{}` is not an all-scalar, scalar-result kernel", self.name),
            });
        }
        Ok(ScalarFn {
            compiled: self.compiled.clone(),
            arity: p.scalar_count,
        })
    }

    /// Evaluate a scalar kernel over `rows` (row-major, `scalar_count()`
    /// values per row) into `out` (one value per row).
    pub fn scalar_batch(&self, rows: &[f64], out: &mut [f64]) -> Result<(), KernelError> {
        let f = self.scalar_fn()?;
        if f.arity == 0 || rows.len() != out.len() * f.arity {
            return Err(KernelError::Shape {
                msg: format!(
                    "`{}` batch: {} inputs for {} outputs of arity {}",
                    self.name,
                    rows.len(),
                    out.len(),
                    f.arity
                ),
            });
        }
        for (row, slot) in rows.chunks_exact(f.arity).zip(out.iter_mut()) {
            *slot = f.call(row);
        }
        Ok(())
    }

    /// A hot-loop handle for an ODE right-hand side `f(t: f64, y: Vec[f64],
    /// p1: f64, …) -> [..]` with a state of `state_len` and `param_count`
    /// parameters: `RhsFn::call(t, &y, &params, &mut dy)`.
    pub fn rhs_fn(&self, state_len: usize, param_count: usize) -> Result<RhsFn, KernelError> {
        let p = &self.compiled.program;
        let mut lanes = vec![LaneParam::Scalar, LaneParam::Vector];
        lanes.resize(2 + param_count, LaneParam::Scalar);
        if p.params != lanes {
            return Err(KernelError::Shape {
                msg: format!(
                    "`{}` is not an ODE right-hand side f(t: f64, y: Vec[f64], {param_count} f64 parameter(s))",
                    self.name
                ),
            });
        }
        if state_len < p.min_vector_lens[0] {
            return Err(KernelError::Shape {
                msg: format!(
                    "`{}` reads y[{}], but the state has {state_len} element(s)",
                    self.name,
                    p.min_vector_lens[0] - 1
                ),
            });
        }
        let outputs = match p.shape {
            ResultShape::List(n) | ResultShape::Vector(n) => n,
            ResultShape::Scalar => {
                return Err(KernelError::Shape {
                    msg: format!("`{}` returns a scalar, not a derivative vector", self.name),
                })
            }
        };
        Ok(RhsFn {
            compiled: self.compiled.clone(),
            state_len,
            param_count,
            outputs,
        })
    }
}

impl NativeCallable for Kernel {
    fn params(&self) -> &[LaneParam] {
        Kernel::params(self)
    }

    fn min_vector_lens(&self) -> &[usize] {
        Kernel::min_vector_lens(self)
    }

    fn result_shape(&self) -> ResultShape {
        Kernel::result_shape(self)
    }

    fn call(&self, scalars: &[f64], vectors: &[&[f64]], out: &mut [f64]) {
        // The interpreter seam validated vector lengths; this re-checks every
        // length so a misuse can never read out of bounds.
        if let Err(error) = Kernel::call(self, scalars, vectors, out) {
            panic!("native kernel seam called with a mismatched layout: {error}");
        }
    }
}

/// Hot-loop handle for an all-scalar kernel. `Send + Sync + Clone`.
#[derive(Clone)]
pub struct ScalarFn {
    compiled: Arc<Compiled>,
    arity: usize,
}

impl ScalarFn {
    pub fn arity(&self) -> usize {
        self.arity
    }

    /// Evaluate; panics if `args.len() != arity()`.
    #[inline]
    pub fn call(&self, args: &[f64]) -> f64 {
        assert_eq!(args.len(), self.arity, "ScalarFn arity mismatch");
        let mut out = 0.0f64;
        match self.compiled.raw {
            // SAFETY: arity checked; a scalar kernel reads no vectors and
            // writes exactly one output.
            Some(raw) => unsafe { raw(args.as_ptr(), std::ptr::null(), &mut out) },
            None => interp::run(
                &self.compiled.program,
                args,
                &[],
                std::slice::from_mut(&mut out),
            ),
        }
        out
    }
}

/// Hot-loop handle for an ODE right-hand side. `Send + Sync + Clone`.
#[derive(Clone)]
pub struct RhsFn {
    compiled: Arc<Compiled>,
    state_len: usize,
    param_count: usize,
    outputs: usize,
}

impl RhsFn {
    pub fn state_len(&self) -> usize {
        self.state_len
    }

    pub fn param_count(&self) -> usize {
        self.param_count
    }

    pub fn outputs(&self) -> usize {
        self.outputs
    }

    /// `dy = f(t, y, params...)`; panics on a length mismatch with the
    /// layout the handle was built for.
    #[inline]
    pub fn call(&self, t: f64, y: &[f64], params: &[f64], dy: &mut [f64]) {
        assert_eq!(y.len(), self.state_len, "RhsFn state length mismatch");
        assert_eq!(
            params.len(),
            self.param_count,
            "RhsFn parameter count mismatch"
        );
        assert_eq!(dy.len(), self.outputs, "RhsFn output length mismatch");
        let mut stack = [0.0f64; 32];
        let heap: Vec<f64>;
        let scalars: &[f64] = if params.len() < stack.len() {
            stack[0] = t;
            stack[1..=params.len()].copy_from_slice(params);
            &stack[..=params.len()]
        } else {
            heap = std::iter::once(t).chain(params.iter().copied()).collect();
            &heap
        };
        match self.compiled.raw {
            Some(raw) => {
                let vectors = [y.as_ptr()];
                // SAFETY: the state length was validated against the
                // kernel's largest index when the handle was built and is
                // asserted above; scalars and outputs match the layout.
                unsafe { raw(scalars.as_ptr(), vectors.as_ptr(), dy.as_mut_ptr()) }
            }
            None => interp::run(&self.compiled.program, scalars, &[y], dy),
        }
    }
}

/// The [`KernelProvider`] the runtime installs on equation contexts: callback
/// consumers (`ode`, `dae`, `orbit`, `Fix`, `nonlinear_program`) then run
/// kernel-able f64-lane callbacks natively, bit-identically.
pub struct NativeKernels;

impl KernelProvider for NativeKernels {
    fn native(
        &self,
        f: &Rc<FuncVal>,
        resolve: Resolver<'_>,
    ) -> Result<Option<NativeFn>, MathError> {
        match Kernel::compile(f, resolve) {
            Ok(kernel) => Ok(Some(Arc::new(kernel))),
            Err(error) if error.is_fragment() => Ok(None),
            Err(error) => Err(MathError::KernelError {
                msg: error.to_string(),
            }),
        }
    }
}
