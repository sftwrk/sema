//! Native math kernels for `equation` blocks (LANGUAGE §5.28).
//!
//! Evaluates the frozen `sema_core::math_ast` into `MathValue` with native
//! numeric kernels — arithmetic, big operators, quantifiers over finite
//! domains, sets/logic, dense linear algebra, probability/information,
//! numeric integration/limits/fixed-points, optimization, and forward-mode
//! dual-number autodiff. Iterative solvers return `MathValue::Approx` with
//! method + convergence provenance; atlas operators without a kernel surface a
//! typed `MathError::NotImplemented`.

mod diff;
mod eval;
mod matrix;
mod solvers;
mod symbolic;
mod value;

pub use eval::{EvalCtx, ItemOutcome};
pub use symbolic::Sym;
pub use value::{FuncBody, FuncVal, MathError, MathValue};

use sema_core::math_ast::EquationDef;

/// Register `def` (plus any `others` it may call) and invoke it with `args`.
pub fn run_equation(def: &EquationDef, args: Vec<MathValue>, others: &[EquationDef]) -> Result<MathValue, MathError> {
    let mut ctx = EvalCtx::new();
    for o in others {
        ctx.register(o);
    }
    ctx.register(def);
    ctx.call(&def.name, args)
}
