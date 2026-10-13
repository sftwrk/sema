//! Native math kernels for `equation` blocks (LANGUAGE §5.28).
//!
//! Evaluates the frozen `sema_core::math_ast` into `MathValue` with native
//! numeric kernels — arithmetic, big operators, quantifiers over finite
//! domains, sets/logic, dense linear algebra, probability/information,
//! numeric integration/limits/fixed-points, optimization, and forward-mode
//! dual-number autodiff. Iterative solvers return `MathValue::Approx` with
//! method + convergence provenance; atlas operators without a kernel surface a
//! typed `MathError::NotImplemented`.

mod approx_domains;
mod calculus;
mod category_type;
mod complex_linalg;
mod constraints;
mod derive;
mod diff;
mod discrete;
mod distribution_inference;
mod distributions;
mod eval;
mod geometry;
mod interpolation;
mod interval;
mod linalg;
mod mathematical_programming;
mod matrix;
mod multivariate;
pub mod native;
mod number_theory;
mod numerics;
mod optimization;
mod pde;
mod proof;
mod proof_checker;
mod proof_producer;
mod scientific_domains;
mod smt;
mod solvers;
mod sparse;
mod sparse_complex;
mod special;
mod statistical_inference;
mod statistics;
mod svd;
mod symbolic;
mod topology;
mod transforms;
mod value;

pub use approx_domains::{ApproxDomainError, Complex64, Quaternion64};
pub use calculus::{
    conditional_simplify, integrate, integrate_definite, limit_rational, symbolic_product,
    symbolic_sum, taylor_series_rational, CalcError, CondSym, Condition, LimitResult, LimitSide,
    LimitVerdict, MAX_SERIES_ORDER, MAX_SYMBOLIC_FOLD_TERMS,
};
pub use category_type::{
    functor_laws_hold, infer_stlc_type, natural_transformation_laws_hold, normalize_stlc,
    CategoryTypeError, FiniteCategory, SimpleType, StlcTerm, MAX_CATEGORY_MORPHISMS,
    MAX_CATEGORY_OBJECTS, MAX_STLC_CONTEXT, MAX_STLC_DEPTH, MAX_STLC_NODES, MAX_STLC_NORMAL_NODES,
    MAX_STLC_REDUCTIONS,
};
pub use complex_linalg::{
    complex_cholesky, complex_determinant, complex_hermitian_eigen, complex_inverse,
    complex_lu_decomposition, complex_matmul, complex_matrix_exponential, complex_matrix_logarithm,
    complex_matrix_sqrt, complex_matvec, complex_qr, complex_solve, complex_svd,
    ComplexHermitianEigen, ComplexLuDecomposition, ComplexQrFactor, ComplexSvdFactor,
    MAX_COMPLEX_ELEMENTS, MAX_COMPLEX_WORK,
};
pub use constraints::{
    solve_table_constraints, table_constraints_satisfiable, ConstraintError,
    MAX_CONSTRAINT_ALLOWED_TUPLES, MAX_CONSTRAINT_DOMAIN_VALUES, MAX_CONSTRAINT_RELATIONS,
    MAX_CONSTRAINT_SEARCH_SPACE, MAX_CONSTRAINT_SOLUTIONS, MAX_CONSTRAINT_VARIABLES,
    MAX_CONSTRAINT_WORK,
};
pub use derive::derive_equation;
pub use discrete::{
    bipartite_matching, combinations, connected_components, finite_difference, graph_laplacian,
    greedy_coloring, integer_partitions, linear_recurrence, max_flow, mobius_inversion, orbit,
    permutations, shortest_path, stirling_number, DiscreteError, ShortestPath,
    MAX_COMBINATORIAL_INPUT, MAX_COMBINATORIAL_RESULTS, MAX_DISCRETE_ITEMS, MAX_EXACT_BITS,
    MAX_FLOW_VERTICES, MAX_GRAPH_VERTICES, MAX_GRAPH_WORK, MAX_ORBIT_DIMENSION, MAX_ORBIT_STEPS,
    MAX_RECURRENCE_ORDER, MAX_RECURRENCE_TERMS,
};
pub use distribution_inference::{
    bernoulli_cdf, bernoulli_fit, bernoulli_log_likelihood, bernoulli_moments, bernoulli_pmf,
    bernoulli_ppf, bernoulli_sample, exponential_cdf, exponential_fit, exponential_log_likelihood,
    exponential_moments, exponential_pdf, exponential_ppf, exponential_sample, normal_fit,
    normal_log_likelihood, normal_moments, normal_sample, poisson_cdf, poisson_fit,
    poisson_log_likelihood, poisson_moments, poisson_pmf, poisson_ppf, poisson_sample, uniform_cdf,
    uniform_fit, uniform_log_likelihood, uniform_moments, uniform_pdf, uniform_ppf, uniform_sample,
};
pub use distributions::{
    normal_cdf, normal_logcdf, normal_logpdf, normal_logppf, normal_logsf, normal_pdf, normal_ppf,
    normal_sf,
};
pub use eval::{
    func_val, is_constant_name, scientific_unary, scoped_func_val, EvalCtx, FuncTable, ItemOutcome,
};
pub use geometry::{
    affine_hull, angle, convex_hull_2d, coordinate_transform, curl, distance, divergence, gradient,
    laplacian, simplex_volume, sphere_distance, sphere_exp, sphere_geodesic, sphere_log,
    sphere_project, sphere_tangent, GeometryError, MAX_FIELD_EVALUATIONS, MAX_GEOMETRY_DIMENSION,
    MAX_GEOMETRY_POINTS, MAX_SIMPLEX_DIMENSION,
};
pub use interpolation::{
    interpolate_exact, interpolate_real, polynomial_interpolate_exact, polynomial_interpolate_real,
    MAX_INTERPOLATION_POINTS,
};
pub use interval::{checked_next_down, checked_next_up, Interval64, IntervalError};
pub use linalg::{
    determinant as dense_determinant, eigh as dense_eigh, inverse as dense_inverse,
    matrix_exponential as dense_matrix_exponential, qr as dense_qr, solve as dense_solve,
    LinalgError, QrFactor, SymmetricEigen,
};
pub use mathematical_programming::{
    mixed_integer_program, nonlinear_program, quadratic_program, ProgramError, ProgramSolution,
    ProgramStatus, MAX_MIP_INTEGER_VARIABLES, MAX_MIP_NODES, MAX_NLP_EVALUATIONS,
    MAX_NLP_ITERATIONS, MAX_NLP_VARIABLES, MAX_QP_ACTIVE_SETS, MAX_QP_CONSTRAINTS,
    MAX_QP_VARIABLES,
};
pub use matrix::{convolution, cross_correlation};
pub use multivariate::{
    collect as polynomial_collect, groebner, normal_form, normalize as polynomial_normalize,
    resultant,
};
pub use number_theory::{
    continued_fraction, crt, diophantine, discrete_log, divisor_count, divisors, factorint,
    integer_nth_root, is_prime, mobius, mod_inverse, next_prime, prev_prime, prime_count,
    prime_nth, primitive_root, quadratic_residues, totient, MAX_CRT_CONGRUENCES, MAX_FACTOR_INPUT,
    MAX_PRIME_COUNT_INPUT, MAX_PRIME_INDEX,
};
pub use numerics::{dae_backward_euler, ode_backward_euler};
pub use numerics::{ode_rk45, NumericsError, OdeSolution};
pub use optimization::{
    linear_program, LpError, LpSolution, LpStatus, MAX_LP_CONSTRAINTS, MAX_LP_ITERATIONS,
    MAX_LP_VARIABLES,
};
pub use pde::{
    heat_crank_nicolson, poisson_dirichlet, wave_leapfrog, PdeError, PdeSolution, MAX_PDE_POINTS,
    MAX_PDE_STEPS, MAX_PDE_WORK,
};
pub use proof::{
    BezoutCertificate, PolynomialCertificate, PolynomialTerm, ProofResult, MAX_BEZOUT_INPUT_BITS,
    MAX_BEZOUT_STEPS,
};
pub use proof_checker::{check_bezout_certificate, check_polynomial_certificate};
pub use proof_producer::{produce_bezout_certificate, produce_polynomial_certificate};
pub use scientific_domains::{
    canonical_unit, physical_constant, si_prefix_scale, AlgebraicReal, Quantity64, RealBall64,
    ScientificDomainError, MAX_ALGEBRAIC_COEFFICIENT_BITS, MAX_ALGEBRAIC_DEGREE,
    MAX_ALGEBRAIC_REFINEMENT_STEPS, SI_BASE_UNITS, SI_DERIVED_UNITS,
};
pub use smt::{
    csp_z3_completeness, csp_z3_model_set, eval_claim_exact, prove_checked_smt_claim, prove_claim,
    prove_claim_with, prove_claim_with_executor, solve_finite_csp, verify_checked_smt_proof,
    verify_csp_certificate, verify_smt_solver_evidence, CspCertificate, CspVar, FiniteCsp,
    SmtCheckedProof, SmtLogic, SmtProofResult, SmtSolverEvidence, Z3ProcessExecutor,
    Z3ProcessLimits, Z3ProcessOutput, Z3Solver, MAX_NATIVE_PROOF_ATOMS, MAX_NATIVE_PROOF_NODES,
    NATIVE_PROOF_KERNEL, Z3_UNAVAILABLE_REASON,
};
pub use sparse::{
    CsrMatrix, SparseEigen, SparseLuFactor, MAX_SPARSE_DIMENSION, MAX_SPARSE_FACTOR_NNZ,
    MAX_SPARSE_ITERATIONS, MAX_SPARSE_NNZ, MAX_SPARSE_RESULT_ELEMENTS, MAX_SPARSE_WORK,
};
pub use sparse_complex::{
    sparse_construct, sparse_eigs, sparse_lstsq, sparse_lu, sparse_matmul, sparse_solve,
    sparse_transpose,
};
pub use statistical_inference::{
    anova_oneway, chi_square_test, ks_normal_test, linear_regression, mann_whitney_u, pearson_test,
    spearman_test, t_test_1samp, t_test_ind, t_test_rel,
};
pub use statistics::{
    bayes_update, conditional_probability, correlation, covariance, cross_entropy, entropy,
    histogram, js_divergence, kl_divergence, mean, moment, mutual_information, probability,
    quantile, standard_deviation, variance, MAX_STATISTIC_SAMPLES,
};
pub use svd::{
    condition_number as dense_condition_number, least_squares as dense_least_squares,
    pseudoinverse as dense_pseudoinverse, LeastSquaresResult,
};
pub use svd::{rank as dense_rank, svd as dense_svd, SvdFactor};
pub use symbolic::Sym;
pub use topology::{
    betti_numbers, euler_characteristic, simplicial_topology, TopologyError, TopologySummary,
    MAX_TOPOLOGY_BOUNDARY_WORDS, MAX_TOPOLOGY_FACETS, MAX_TOPOLOGY_SIMPLEX_VERTICES,
    MAX_TOPOLOGY_SIMPLICES, MAX_TOPOLOGY_VERTICES, MAX_TOPOLOGY_XOR_WORK,
};
pub use transforms::{
    autocorrelation_value, dft_value, fft_value, haar_wavelet_value, hilbert_transform_value,
    ifft_value, radon_transform_value, stft_value, MAX_DIRECT_TRANSFORM_WORK, MAX_RADON_ANGLES,
    MAX_TRANSFORM_POINTS, MAX_TRANSFORM_WORK,
};
pub use value::{FuncBody, FuncVal, MathError, MathTruth, MathValue};

use std::rc::Rc;

use sema_core::math_ast::EquationDef;

/// Produce and independently replay an exact `ZZ` polynomial-identity
/// certificate. Unsupported domains and bounded-search incompleteness remain
/// `Unknown`; only the checker constructs `Proved`.
pub fn prove_polynomial_identity(
    lhs: &sema_core::math_ast::MathExpr,
    rhs: &sema_core::math_ast::MathExpr,
) -> ProofResult {
    let certificate = match produce_polynomial_certificate(lhs, rhs) {
        Ok(certificate) => certificate,
        Err(reason) => return ProofResult::Unknown { reason },
    };
    check_polynomial_certificate(lhs, rhs, &certificate).unwrap_or_else(|reason| {
        ProofResult::Unknown {
            reason: format!("certificate rejected: {reason}"),
        }
    })
}

/// Produce and independently replay a bounded exact Bézout certificate over
/// `ZZ`. Bound violations and rejected certificates remain `Unknown`.
pub fn prove_bezout(left: &num_bigint::BigInt, right: &num_bigint::BigInt) -> ProofResult {
    let certificate = match produce_bezout_certificate(left, right) {
        Ok(certificate) => certificate,
        Err(reason) => return ProofResult::Unknown { reason },
    };
    check_bezout_certificate(left, right, &certificate).unwrap_or_else(|reason| {
        ProofResult::Unknown {
            reason: format!("certificate rejected: {reason}"),
        }
    })
}

/// Independently replay caller-supplied exact Bézout certificate fields.
/// Rejected or resource-bounded certificates remain `Unknown`; this function
/// cannot directly construct an accepted proof.
pub fn verify_bezout(
    left: &num_bigint::BigInt,
    right: &num_bigint::BigInt,
    gcd: &num_bigint::BigInt,
    left_coefficient: &num_bigint::BigInt,
    right_coefficient: &num_bigint::BigInt,
) -> ProofResult {
    let certificate = BezoutCertificate {
        version: 1,
        domain: "ZZ".into(),
        left: left.clone(),
        right: right.clone(),
        gcd: gcd.clone(),
        left_coefficient: left_coefficient.clone(),
        right_coefficient: right_coefficient.clone(),
    };
    check_bezout_certificate(left, right, &certificate).unwrap_or_else(|reason| {
        ProofResult::Unknown {
            reason: format!("certificate rejected: {reason}"),
        }
    })
}

/// Python-compatible checked `i64` quotient/remainder. `None` means a zero
/// divisor; an absent quotient means the mathematical quotient does not fit in
/// `i64` (`i64::MIN // -1`), while the remainder remains exactly representable.
pub fn python_i64_divmod(dividend: i64, divisor: i64) -> Option<(Option<i64>, i64)> {
    if divisor == 0 {
        return None;
    }
    let remainder = dividend.checked_rem(divisor).unwrap_or(0);
    let adjust = remainder != 0 && (remainder < 0) != (divisor < 0);
    let quotient = dividend.checked_div(divisor).and_then(|value| {
        if adjust {
            value.checked_sub(1)
        } else {
            Some(value)
        }
    });
    Some((
        quotient,
        if adjust {
            remainder + divisor
        } else {
            remainder
        },
    ))
}

/// Python-compatible floating quotient and remainder. This follows CPython's
/// `_float_div_mod`, including quotient snapping and signed zero behavior.
pub fn python_float_divmod(dividend: f64, divisor: f64) -> (f64, f64) {
    debug_assert!(divisor != 0.0);
    let mut remainder = dividend % divisor;
    let mut quotient = (dividend - remainder) / divisor;
    if remainder != 0.0 {
        if (divisor < 0.0) != (remainder < 0.0) {
            remainder += divisor;
            quotient -= 1.0;
        }
    } else {
        remainder = 0.0_f64.copysign(divisor);
    }
    let floored = if quotient != 0.0 {
        let floor = quotient.floor();
        floor + if quotient - floor > 0.5 { 1.0 } else { 0.0 }
    } else {
        0.0_f64.copysign(dividend / divisor)
    };
    (floored, remainder)
}

/// Register `def` (plus any `others` it may call) and invoke it with `args`.
///
/// Convenience path for one-off calls: it registers `others` on every
/// invocation, so cost is O(`others`). A host that calls equations repeatedly
/// must instead build a [`FuncTable`] once and construct contexts with
/// [`EvalCtx::with_funcs`], which is O(1) per call.
pub fn run_equation(
    def: &Rc<EquationDef>,
    args: Vec<MathValue>,
    others: &[Rc<EquationDef>],
) -> Result<MathValue, MathError> {
    let mut ctx = EvalCtx::new();
    for o in others {
        ctx.register(o);
    }
    ctx.register(def);
    ctx.call(&def.name, args)
}

#[cfg(test)]
mod tests {
    use super::{python_float_divmod, python_i64_divmod};

    #[test]
    fn integer_divmod_preserves_overflow_remainder() {
        assert_eq!(python_i64_divmod(i64::MIN, -1), Some((None, 0)));
        assert_eq!(python_i64_divmod(-7, 3), Some((Some(-3), 2)));
        assert_eq!(python_i64_divmod(7, -3), Some((Some(-3), -2)));
        assert_eq!(python_i64_divmod(1, 0), None);
    }

    #[test]
    fn float_divmod_matches_python_special_values() {
        let (quotient, remainder) = python_float_divmod(f64::INFINITY, 2.0);
        assert!(quotient.is_nan() && remainder.is_nan());
        let (quotient, remainder) = python_float_divmod(1.0, f64::INFINITY);
        assert_eq!(quotient, 0.0);
        assert_eq!(remainder, 1.0);
        let (quotient, remainder) = python_float_divmod(-0.0, 3.0);
        assert!(quotient.is_sign_negative());
        assert!(remainder.is_sign_positive());
    }
}
