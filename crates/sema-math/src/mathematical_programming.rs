//! Bounded dense-real convex QP, box-constrained local NLP, and mixed-integer LP.
//!
//! Each solver returns an explicit status, scope, residuals, and work count.
//! No local result is labeled global and no exhausted search is labeled optimal.

use std::fmt;
use std::rc::Rc;

use num_traits::ToPrimitive;
use sema_core::math_ast::{MathExpr, MathKind};

use crate::eval::{EvalCtx, R};
use crate::optimization::{linear_program, LpStatus, MAX_LP_CONSTRAINTS};
use crate::value::FuncVal;
use crate::{MathError, MathValue};

pub const MAX_QP_VARIABLES: usize = 8;
pub const MAX_QP_CONSTRAINTS: usize = 8;
pub const MAX_QP_ACTIVE_SETS: u32 = 100_000;
pub const MAX_NLP_VARIABLES: usize = 32;
pub const MAX_NLP_ITERATIONS: u32 = 10_000;
pub const MAX_NLP_EVALUATIONS: u64 = 1_000_000;
pub const MAX_MIP_INTEGER_VARIABLES: usize = 32;
pub const MAX_MIP_NODES: u32 = 10_000;

const FEASIBILITY_TOLERANCE: f64 = 1e-7;
const OPTIMALITY_TOLERANCE: f64 = 1e-7;
const SYMMETRY_TOLERANCE: f64 = 1e-10;
const POSITIVE_DEFINITE_TOLERANCE: f64 = 1e-12;
const INTEGER_TOLERANCE: f64 = 1e-7;
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_992.0;
const MAX_LINE_SEARCH_STEPS: u32 = 32;
const DEFAULT_LP_ITERATIONS: u32 = 10_000;

type Objective<'a> = dyn FnMut(&[f64]) -> Result<f64, ProgramError> + 'a;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramStatus {
    Optimal,
    LocallyOptimal,
    Infeasible,
    RelaxationUnbounded,
    IterationLimit,
    NodeLimit,
    NumericalFailure,
}

impl ProgramStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Optimal => "Optimal",
            Self::LocallyOptimal => "LocallyOptimal",
            Self::Infeasible => "Infeasible",
            Self::RelaxationUnbounded => "RelaxationUnbounded",
            Self::IterationLimit => "IterationLimit",
            Self::NodeLimit => "NodeLimit",
            Self::NumericalFailure => "NumericalFailure",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProgramSolution {
    pub status: ProgramStatus,
    pub solution: Option<Vec<f64>>,
    pub objective: Option<f64>,
    pub primal_residual: Option<f64>,
    pub optimality_residual: Option<f64>,
    pub bound: Option<f64>,
    pub relative_gap: Option<f64>,
    pub iterations: u32,
    pub nodes: u32,
    pub method: &'static str,
    pub scope: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ProgramError {
    Shape { expected: String, got: String },
    Domain { msg: String },
    NonFinite { what: String },
    Resource { msg: String },
}

impl fmt::Display for ProgramError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shape { expected, got } => {
                write!(formatter, "ShapeError: expected {expected}, got {got}")
            }
            Self::Domain { msg } => write!(formatter, "DomainError: {msg}"),
            Self::NonFinite { what } => write!(formatter, "NonFinite: {what}"),
            Self::Resource { msg } => write!(formatter, "ResourceLimit: {msg}"),
        }
    }
}

impl std::error::Error for ProgramError {}

/// Minimize `0.5 x'Qx + c'x` subject to `A x <= b` and `x >= 0`.
///
/// `Q` must be finite, symmetric, and strictly positive definite. Exhaustive
/// bounded active-set enumeration then provides a global convex optimum and a
/// replayable primal/stationarity residual.
pub fn quadratic_program(
    quadratic: &[f64],
    linear: &[f64],
    coefficients: &[f64],
    rhs: &[f64],
    max_active_sets: u32,
) -> Result<ProgramSolution, ProgramError> {
    validate_qp(quadratic, linear, coefficients, rhs, max_active_sets)?;
    let variables = linear.len();
    let constraints = rhs.len();
    if !strictly_positive_definite(quadratic, variables) {
        return Err(ProgramError::Domain {
            msg: "quadratic_program Q must be symmetric positive definite".into(),
        });
    }
    let feasibility = linear_program(
        &vec![0.0; variables],
        coefficients,
        rhs,
        DEFAULT_LP_ITERATIONS,
    )
    .map_err(|error| ProgramError::Resource {
        msg: format!("quadratic_program feasibility relaxation failed: {error}"),
    })?;
    match feasibility.status {
        LpStatus::Infeasible => {
            return Ok(empty_solution(
                ProgramStatus::Infeasible,
                feasibility.iterations,
                0,
                "convex-active-set-enumeration",
                "global-convex",
            ));
        }
        LpStatus::Optimal => {}
        LpStatus::IterationLimit => {
            return Ok(empty_solution(
                ProgramStatus::IterationLimit,
                feasibility.iterations,
                0,
                "convex-active-set-enumeration",
                "global-convex",
            ));
        }
        LpStatus::Unbounded | LpStatus::NumericalFailure => {
            return Ok(empty_solution(
                ProgramStatus::NumericalFailure,
                feasibility.iterations,
                0,
                "convex-active-set-enumeration",
                "global-convex",
            ));
        }
    }

    let total_constraints = constraints + variables;
    let mut active_sets = 0_u32;
    let mut best: Option<(Vec<f64>, f64, f64, f64)> = None;
    for active_count in 0..=variables.min(total_constraints) {
        if active_count == 0 {
            active_sets += 1;
            consider_qp_candidate(quadratic, linear, coefficients, rhs, &[], &mut best);
            continue;
        }
        let mut active = (0..active_count).collect::<Vec<_>>();
        loop {
            active_sets += 1;
            if active_sets > max_active_sets {
                return Ok(empty_solution(
                    ProgramStatus::IterationLimit,
                    feasibility.iterations.saturating_add(active_sets - 1),
                    0,
                    "convex-active-set-enumeration",
                    "global-convex",
                ));
            }
            consider_qp_candidate(quadratic, linear, coefficients, rhs, &active, &mut best);
            let mut position = active_count;
            while position > 0
                && active[position - 1] == total_constraints - active_count + position - 1
            {
                position -= 1;
            }
            if position == 0 {
                break;
            }
            active[position - 1] += 1;
            for next in position..active_count {
                active[next] = active[next - 1] + 1;
            }
        }
    }
    let iterations = feasibility.iterations.saturating_add(active_sets);
    let Some((solution, objective, primal_residual, optimality_residual)) = best else {
        return Ok(empty_solution(
            ProgramStatus::NumericalFailure,
            iterations,
            0,
            "convex-active-set-enumeration",
            "global-convex",
        ));
    };
    Ok(ProgramSolution {
        status: ProgramStatus::Optimal,
        solution: Some(solution),
        objective: Some(objective),
        primal_residual: Some(primal_residual),
        optimality_residual: Some(optimality_residual),
        bound: Some(objective),
        relative_gap: Some(0.0),
        iterations,
        nodes: 0,
        method: "convex-active-set-enumeration",
        scope: "global-convex",
    })
}

/// Locally minimize a finite scalar callback inside finite box bounds.
///
/// Deterministic finite differences and projected-gradient Armijo steps expose
/// only a local first-order result. Exhaustion remains `IterationLimit`.
pub fn nonlinear_program(
    objective: &mut Objective<'_>,
    initial: &[f64],
    lower: &[f64],
    upper: &[f64],
    max_iterations: u32,
    tolerance: f64,
) -> Result<ProgramSolution, ProgramError> {
    validate_nlp(initial, lower, upper, max_iterations, tolerance)?;
    let mut evaluations = 0_u64;
    let mut point = initial.to_vec();
    let mut value = evaluate_objective(objective, &point, &mut evaluations)?;
    let mut last_residual = None;
    for iteration in 0..max_iterations {
        let gradient =
            finite_difference_gradient(objective, &point, lower, upper, &mut evaluations)?;
        let projected = projected_gradient(&point, &gradient, lower, upper);
        let residual = max_abs(&projected);
        last_residual = Some(residual);
        if residual <= tolerance {
            let primal_residual = box_residual(&point, lower, upper);
            return Ok(ProgramSolution {
                status: ProgramStatus::LocallyOptimal,
                solution: Some(point),
                objective: Some(value),
                primal_residual: Some(primal_residual),
                optimality_residual: Some(residual),
                bound: None,
                relative_gap: None,
                iterations: iteration,
                nodes: 0,
                method: "projected-gradient-finite-difference-armijo",
                scope: "local-first-order",
            });
        }
        let mut accepted = None;
        let mut step = 1.0;
        for _ in 0..MAX_LINE_SEARCH_STEPS {
            let candidate = point
                .iter()
                .zip(&projected)
                .zip(lower.iter().zip(upper))
                .map(|((value, gradient), (low, high))| {
                    (value - step * gradient).clamp(*low, *high)
                })
                .collect::<Vec<_>>();
            let displacement = candidate
                .iter()
                .zip(&point)
                .map(|(next, current)| next - current)
                .collect::<Vec<_>>();
            let directional = dot(&gradient, &displacement);
            if max_abs(&displacement) > 0.0 && directional < 0.0 {
                let candidate_value = evaluate_objective(objective, &candidate, &mut evaluations)?;
                if candidate_value <= value + 1e-4 * directional {
                    accepted = Some((candidate, candidate_value));
                    break;
                }
            }
            step *= 0.5;
        }
        let Some((candidate, candidate_value)) = accepted else {
            return Ok(ProgramSolution {
                status: ProgramStatus::NumericalFailure,
                solution: Some(point),
                objective: Some(value),
                primal_residual: Some(0.0),
                optimality_residual: Some(residual),
                bound: None,
                relative_gap: None,
                iterations: iteration + 1,
                nodes: 0,
                method: "projected-gradient-finite-difference-armijo",
                scope: "local-first-order",
            });
        };
        point = candidate;
        value = candidate_value;
    }
    Ok(ProgramSolution {
        status: ProgramStatus::IterationLimit,
        solution: Some(point),
        objective: Some(value),
        primal_residual: Some(0.0),
        optimality_residual: last_residual,
        bound: None,
        relative_gap: None,
        iterations: max_iterations,
        nodes: 0,
        method: "projected-gradient-finite-difference-armijo",
        scope: "local-first-order",
    })
}

/// Maximize `c'x` subject to `A x <= b`, `x >= 0`, with selected integer vars.
///
/// A deterministic depth-first branch-and-bound wraps the replay-checked LP
/// relaxation. Node exhaustion returns `NodeLimit` with incumbent/bound/gap.
pub fn mixed_integer_program(
    objective: &[f64],
    coefficients: &[f64],
    rhs: &[f64],
    integer_indices: &[usize],
    max_nodes: u32,
) -> Result<ProgramSolution, ProgramError> {
    validate_mip(objective, coefficients, rhs, integer_indices, max_nodes)?;
    let integer_count = integer_indices.len();
    let root = BranchNode {
        lower: vec![None; integer_count],
        upper: vec![None; integer_count],
        bound: f64::INFINITY,
    };
    let mut stack = vec![root];
    let mut incumbent: Option<(Vec<f64>, f64, f64)> = None;
    let mut nodes = 0_u32;
    let mut iterations = 0_u32;
    while let Some(node) = stack.pop() {
        if nodes >= max_nodes {
            stack.push(node);
            break;
        }
        if incumbent
            .as_ref()
            .is_some_and(|(_, objective, _)| node.bound <= *objective + OPTIMALITY_TOLERANCE)
        {
            continue;
        }
        nodes += 1;
        let (node_coefficients, node_rhs) =
            branch_constraints(objective.len(), coefficients, rhs, integer_indices, &node)?;
        let relaxation = linear_program(
            objective,
            &node_coefficients,
            &node_rhs,
            DEFAULT_LP_ITERATIONS,
        )
        .map_err(|error| ProgramError::Resource {
            msg: format!("mixed_integer_program LP relaxation failed: {error}"),
        })?;
        iterations = iterations.saturating_add(relaxation.iterations);
        match relaxation.status {
            LpStatus::Infeasible => continue,
            LpStatus::Unbounded => {
                if nodes == 1 {
                    return Ok(empty_solution(
                        ProgramStatus::RelaxationUnbounded,
                        iterations,
                        nodes,
                        "depth-first-branch-and-bound-bland-lp",
                        "global-bounded-search",
                    ));
                }
                return Ok(with_incumbent(
                    ProgramStatus::NumericalFailure,
                    incumbent,
                    None,
                    iterations,
                    nodes,
                ));
            }
            LpStatus::IterationLimit => {
                return Ok(with_incumbent(
                    ProgramStatus::IterationLimit,
                    incumbent,
                    None,
                    iterations,
                    nodes,
                ));
            }
            LpStatus::NumericalFailure => {
                return Ok(with_incumbent(
                    ProgramStatus::NumericalFailure,
                    incumbent,
                    None,
                    iterations,
                    nodes,
                ));
            }
            LpStatus::Optimal => {}
        }
        let relaxation_objective = relaxation.objective.ok_or_else(|| ProgramError::Resource {
            msg: "mixed_integer_program LP relaxation reported Optimal without an objective".into(),
        })?;
        if incumbent.as_ref().is_some_and(|(_, objective, _)| {
            relaxation_objective <= *objective + OPTIMALITY_TOLERANCE
        }) {
            continue;
        }
        let solution = relaxation.solution.ok_or_else(|| ProgramError::Resource {
            msg: "mixed_integer_program LP relaxation reported Optimal without a solution".into(),
        })?;
        let fractional = integer_indices
            .iter()
            .enumerate()
            .find_map(|(position, index)| {
                let value = solution[*index];
                ((value - value.round()).abs() > INTEGER_TOLERANCE).then_some((position, value))
            });
        let Some((integer_position, value)) = fractional else {
            let mut candidate = solution;
            for index in integer_indices {
                candidate[*index] = candidate[*index].round();
            }
            let residual = linear_primal_residual(coefficients, rhs, &candidate);
            let objective_value = dot(objective, &candidate);
            if !objective_value.is_finite() || residual > FEASIBILITY_TOLERANCE {
                return Ok(with_incumbent(
                    ProgramStatus::NumericalFailure,
                    incumbent,
                    None,
                    iterations,
                    nodes,
                ));
            }
            if incumbent
                .as_ref()
                .is_none_or(|(_, incumbent_objective, _)| objective_value > *incumbent_objective)
            {
                incumbent = Some((candidate, objective_value, residual));
            }
            continue;
        };
        if !value.is_finite() || !(0.0..=MAX_SAFE_INTEGER).contains(&value) {
            return Err(ProgramError::Resource {
                msg: "mixed_integer_program branch value leaves the exact f64 integer range".into(),
            });
        }
        let floor = value.floor() as i64;
        let ceil = value.ceil() as i64;
        let mut lower_child = node.clone();
        lower_child.lower[integer_position] =
            Some(lower_child.lower[integer_position].map_or(ceil, |bound| bound.max(ceil)));
        lower_child.bound = relaxation_objective;
        if branch_is_consistent(&lower_child, integer_position) {
            stack.push(lower_child);
        }
        let mut upper_child = node;
        upper_child.upper[integer_position] =
            Some(upper_child.upper[integer_position].map_or(floor, |bound| bound.min(floor)));
        upper_child.bound = relaxation_objective;
        if branch_is_consistent(&upper_child, integer_position) {
            stack.push(upper_child);
        }
    }
    if !stack.is_empty() {
        let best_bound = stack
            .iter()
            .map(|node| node.bound)
            .filter(|bound| bound.is_finite())
            .fold(
                incumbent.as_ref().map_or(f64::NEG_INFINITY, |item| item.1),
                f64::max,
            );
        return Ok(with_incumbent(
            ProgramStatus::NodeLimit,
            incumbent,
            best_bound.is_finite().then_some(best_bound),
            iterations,
            nodes,
        ));
    }
    let Some((solution, objective_value, residual)) = incumbent else {
        return Ok(empty_solution(
            ProgramStatus::Infeasible,
            iterations,
            nodes,
            "depth-first-branch-and-bound-bland-lp",
            "global-bounded-search",
        ));
    };
    Ok(ProgramSolution {
        status: ProgramStatus::Optimal,
        solution: Some(solution),
        objective: Some(objective_value),
        primal_residual: Some(residual),
        optimality_residual: None,
        bound: Some(objective_value),
        relative_gap: Some(0.0),
        iterations,
        nodes,
        method: "depth-first-branch-and-bound-bland-lp",
        scope: "global-bounded-search",
    })
}

#[derive(Clone)]
struct BranchNode {
    lower: Vec<Option<i64>>,
    upper: Vec<Option<i64>>,
    bound: f64,
}

fn validate_qp(
    quadratic: &[f64],
    linear: &[f64],
    coefficients: &[f64],
    rhs: &[f64],
    max_active_sets: u32,
) -> Result<(), ProgramError> {
    let variables = linear.len();
    if !(1..=MAX_QP_VARIABLES).contains(&variables) {
        return Err(resource(format!(
            "quadratic_program variable count must be in 1..={MAX_QP_VARIABLES}"
        )));
    }
    if !(1..=MAX_QP_CONSTRAINTS).contains(&rhs.len()) {
        return Err(resource(format!(
            "quadratic_program constraint count must be in 1..={MAX_QP_CONSTRAINTS}"
        )));
    }
    if quadratic.len() != variables * variables {
        return Err(shape(
            format!("{variables}x{variables} Q matrix"),
            format!("{} flattened values", quadratic.len()),
        ));
    }
    if coefficients.len() != variables * rhs.len() {
        return Err(shape(
            format!("{}x{variables} coefficient matrix", rhs.len()),
            format!("{} flattened values", coefficients.len()),
        ));
    }
    if !(1..=MAX_QP_ACTIVE_SETS).contains(&max_active_sets) {
        return Err(resource(format!(
            "quadratic_program max_active_sets must be in 1..={MAX_QP_ACTIVE_SETS}"
        )));
    }
    let required = active_set_count(rhs.len() + variables, variables, MAX_QP_ACTIVE_SETS)?;
    if required > max_active_sets {
        return Err(resource(format!(
            "quadratic_program requires {required} active sets; max_active_sets is {max_active_sets}"
        )));
    }
    finite_inputs(
        "quadratic_program",
        &[
            ("Q", quadratic),
            ("c", linear),
            ("A", coefficients),
            ("b", rhs),
        ],
    )?;
    let scale = quadratic
        .iter()
        .map(|value| value.abs())
        .fold(1.0_f64, f64::max);
    for row in 0..variables {
        for column in row + 1..variables {
            if (quadratic[row * variables + column] - quadratic[column * variables + row]).abs()
                > SYMMETRY_TOLERANCE * scale
            {
                return Err(ProgramError::Domain {
                    msg: format!("quadratic_program Q is not symmetric at ({row}, {column})"),
                });
            }
        }
    }
    Ok(())
}

fn validate_nlp(
    initial: &[f64],
    lower: &[f64],
    upper: &[f64],
    max_iterations: u32,
    tolerance: f64,
) -> Result<(), ProgramError> {
    if !(1..=MAX_NLP_VARIABLES).contains(&initial.len()) {
        return Err(resource(format!(
            "nonlinear_program variable count must be in 1..={MAX_NLP_VARIABLES}"
        )));
    }
    if lower.len() != initial.len() || upper.len() != initial.len() {
        return Err(shape(
            format!("lower/upper vectors of length {}", initial.len()),
            format!("lower={} upper={}", lower.len(), upper.len()),
        ));
    }
    if !(1..=MAX_NLP_ITERATIONS).contains(&max_iterations) {
        return Err(resource(format!(
            "nonlinear_program max_iterations must be in 1..={MAX_NLP_ITERATIONS}"
        )));
    }
    let evaluations = u64::from(max_iterations)
        .checked_mul(2 * initial.len() as u64 + u64::from(MAX_LINE_SEARCH_STEPS))
        .ok_or_else(|| resource("nonlinear_program evaluation budget overflow".into()))?;
    if evaluations > MAX_NLP_EVALUATIONS {
        return Err(resource(format!(
            "nonlinear_program needs at most {evaluations} evaluations; limit is {MAX_NLP_EVALUATIONS}"
        )));
    }
    if !tolerance.is_finite() || !(1e-12..=1e-2).contains(&tolerance) {
        return Err(ProgramError::Domain {
            msg: "nonlinear_program tolerance must be finite and in 1e-12..=1e-2".into(),
        });
    }
    finite_inputs(
        "nonlinear_program",
        &[("initial", initial), ("lower", lower), ("upper", upper)],
    )?;
    for index in 0..initial.len() {
        if lower[index] > upper[index]
            || initial[index] < lower[index]
            || initial[index] > upper[index]
        {
            return Err(ProgramError::Domain {
                msg: format!("nonlinear_program invalid bound or initial point at index {index}"),
            });
        }
    }
    Ok(())
}

fn validate_mip(
    objective: &[f64],
    coefficients: &[f64],
    rhs: &[f64],
    integer_indices: &[usize],
    max_nodes: u32,
) -> Result<(), ProgramError> {
    if objective.is_empty() || objective.len() > crate::MAX_LP_VARIABLES {
        return Err(resource(format!(
            "mixed_integer_program variable count must be in 1..={} ",
            crate::MAX_LP_VARIABLES
        )));
    }
    if rhs.is_empty() || rhs.len() > MAX_LP_CONSTRAINTS {
        return Err(resource(format!(
            "mixed_integer_program constraint count must be in 1..={MAX_LP_CONSTRAINTS}"
        )));
    }
    if coefficients.len() != objective.len() * rhs.len() {
        return Err(shape(
            format!("{}x{} coefficient matrix", rhs.len(), objective.len()),
            format!("{} flattened values", coefficients.len()),
        ));
    }
    if integer_indices.is_empty() || integer_indices.len() > MAX_MIP_INTEGER_VARIABLES {
        return Err(resource(format!(
            "mixed_integer_program integer variable count must be in 1..={MAX_MIP_INTEGER_VARIABLES}"
        )));
    }
    if !(1..=MAX_MIP_NODES).contains(&max_nodes) {
        return Err(resource(format!(
            "mixed_integer_program max_nodes must be in 1..={MAX_MIP_NODES}"
        )));
    }
    if rhs.len() + 2 * integer_indices.len() > MAX_LP_CONSTRAINTS {
        return Err(resource(format!(
            "mixed_integer_program base plus branch constraints exceed {MAX_LP_CONSTRAINTS}"
        )));
    }
    let mut previous = None;
    for index in integer_indices {
        if *index >= objective.len() || previous.is_some_and(|value| value >= *index) {
            return Err(ProgramError::Domain {
                msg: "mixed_integer_program integer indices must be unique, strictly increasing, and in range".into(),
            });
        }
        previous = Some(*index);
    }
    finite_inputs(
        "mixed_integer_program",
        &[("objective", objective), ("A", coefficients), ("b", rhs)],
    )
}

fn active_set_count(total: usize, maximum: usize, limit: u32) -> Result<u32, ProgramError> {
    let mut sum = 1_u64;
    let mut combination = 1_u64;
    for count in 1..=maximum.min(total) {
        combination = combination
            .checked_mul((total - count + 1) as u64)
            .and_then(|value| value.checked_div(count as u64))
            .ok_or_else(|| resource("quadratic_program active-set count overflow".into()))?;
        sum = sum
            .checked_add(combination)
            .ok_or_else(|| resource("quadratic_program active-set count overflow".into()))?;
        if sum > u64::from(limit) {
            return Err(resource(format!(
                "quadratic_program active-set count exceeds {limit}"
            )));
        }
    }
    Ok(sum as u32)
}

fn strictly_positive_definite(matrix: &[f64], dimension: usize) -> bool {
    let mut lower = vec![0.0; dimension * dimension];
    let scale = matrix
        .iter()
        .map(|value| value.abs())
        .fold(1.0_f64, f64::max);
    for row in 0..dimension {
        for column in 0..=row {
            let mut value = matrix[row * dimension + column];
            for inner in 0..column {
                value -= lower[row * dimension + inner] * lower[column * dimension + inner];
            }
            if row == column {
                if !value.is_finite() || value <= POSITIVE_DEFINITE_TOLERANCE * scale {
                    return false;
                }
                lower[row * dimension + column] = value.sqrt();
            } else {
                let pivot = lower[column * dimension + column];
                let entry = value / pivot;
                if !entry.is_finite() {
                    return false;
                }
                lower[row * dimension + column] = entry;
            }
        }
    }
    true
}

fn consider_qp_candidate(
    quadratic: &[f64],
    linear: &[f64],
    coefficients: &[f64],
    rhs: &[f64],
    active: &[usize],
    best: &mut Option<(Vec<f64>, f64, f64, f64)>,
) {
    let variables = linear.len();
    let constraints = rhs.len();
    let dimension = variables + active.len();
    let mut system = vec![0.0; dimension * dimension];
    let mut target = vec![0.0; dimension];
    for row in 0..variables {
        target[row] = -linear[row];
        for column in 0..variables {
            system[row * dimension + column] = quadratic[row * variables + column];
        }
    }
    for (active_position, constraint) in active.iter().enumerate() {
        let row = variables + active_position;
        for column in 0..variables {
            let coefficient = if *constraint < constraints {
                coefficients[*constraint * variables + column]
            } else if column == *constraint - constraints {
                -1.0
            } else {
                0.0
            };
            system[row * dimension + column] = coefficient;
            system[column * dimension + row] = coefficient;
        }
        target[row] = if *constraint < constraints {
            rhs[*constraint]
        } else {
            0.0
        };
    }
    let Some(solution) = solve_linear(system, target, dimension) else {
        return;
    };
    if solution[variables..]
        .iter()
        .any(|multiplier| *multiplier < -OPTIMALITY_TOLERANCE)
    {
        return;
    }
    let mut point = solution[..variables].to_vec();
    for value in &mut point {
        if *value < -FEASIBILITY_TOLERANCE || !value.is_finite() {
            return;
        }
        if *value < 0.0 {
            *value = 0.0;
        }
    }
    let primal_residual = linear_primal_residual(coefficients, rhs, &point);
    if primal_residual > FEASIBILITY_TOLERANCE {
        return;
    }
    let mut gradient = linear.to_vec();
    for row in 0..variables {
        gradient[row] += dot(&quadratic[row * variables..(row + 1) * variables], &point);
    }
    for (active_position, constraint) in active.iter().enumerate() {
        let multiplier = solution[variables + active_position];
        for column in 0..variables {
            gradient[column] += multiplier
                * if *constraint < constraints {
                    coefficients[*constraint * variables + column]
                } else if column == *constraint - constraints {
                    -1.0
                } else {
                    0.0
                };
        }
    }
    let optimality_residual = max_abs(&gradient);
    let objective = 0.5 * quadratic_form(quadratic, &point) + dot(linear, &point);
    if !objective.is_finite() || !optimality_residual.is_finite() {
        return;
    }
    if best
        .as_ref()
        .is_none_or(|candidate| objective < candidate.1)
    {
        *best = Some((point, objective, primal_residual, optimality_residual));
    }
}

fn solve_linear(mut matrix: Vec<f64>, mut rhs: Vec<f64>, dimension: usize) -> Option<Vec<f64>> {
    let scale = matrix
        .iter()
        .map(|value| value.abs())
        .fold(1.0_f64, f64::max);
    for column in 0..dimension {
        let pivot = (column..dimension).max_by(|left, right| {
            matrix[*left * dimension + column]
                .abs()
                .total_cmp(&matrix[*right * dimension + column].abs())
        })?;
        if matrix[pivot * dimension + column].abs() <= 1e-12 * scale {
            return None;
        }
        if pivot != column {
            for current in 0..dimension {
                matrix.swap(column * dimension + current, pivot * dimension + current);
            }
            rhs.swap(column, pivot);
        }
        let divisor = matrix[column * dimension + column];
        for current in column..dimension {
            matrix[column * dimension + current] /= divisor;
        }
        rhs[column] /= divisor;
        for row in 0..dimension {
            if row == column {
                continue;
            }
            let factor = matrix[row * dimension + column];
            for current in column..dimension {
                matrix[row * dimension + current] -= factor * matrix[column * dimension + current];
            }
            rhs[row] -= factor * rhs[column];
        }
    }
    rhs.iter().all(|value| value.is_finite()).then_some(rhs)
}

fn finite_difference_gradient(
    objective: &mut Objective<'_>,
    point: &[f64],
    lower: &[f64],
    upper: &[f64],
    evaluations: &mut u64,
) -> Result<Vec<f64>, ProgramError> {
    let mut gradient = Vec::with_capacity(point.len());
    for index in 0..point.len() {
        if lower[index] == upper[index] {
            gradient.push(0.0);
            continue;
        }
        let step = f64::EPSILON.cbrt() * (1.0 + point[index].abs());
        let low = (point[index] - step).max(lower[index]);
        let high = (point[index] + step).min(upper[index]);
        if low == high {
            gradient.push(0.0);
            continue;
        }
        let mut probe = point.to_vec();
        probe[index] = high;
        let high_value = evaluate_objective(objective, &probe, evaluations)?;
        probe[index] = low;
        let low_value = evaluate_objective(objective, &probe, evaluations)?;
        let derivative = (high_value - low_value) / (high - low);
        if !derivative.is_finite() {
            return Err(ProgramError::NonFinite {
                what: format!("nonlinear_program gradient[{index}] is not finite"),
            });
        }
        gradient.push(derivative);
    }
    Ok(gradient)
}

fn projected_gradient(point: &[f64], gradient: &[f64], lower: &[f64], upper: &[f64]) -> Vec<f64> {
    point
        .iter()
        .zip(gradient)
        .zip(lower.iter().zip(upper))
        .map(|((value, gradient), (low, high))| {
            if (*value <= *low + OPTIMALITY_TOLERANCE && *gradient > 0.0)
                || (*value >= *high - OPTIMALITY_TOLERANCE && *gradient < 0.0)
            {
                0.0
            } else {
                *gradient
            }
        })
        .collect()
}

fn evaluate_objective(
    objective: &mut Objective<'_>,
    point: &[f64],
    evaluations: &mut u64,
) -> Result<f64, ProgramError> {
    if *evaluations >= MAX_NLP_EVALUATIONS {
        return Err(resource(format!(
            "nonlinear_program exceeded {MAX_NLP_EVALUATIONS} objective evaluations"
        )));
    }
    *evaluations += 1;
    let value = objective(point)?;
    if !value.is_finite() {
        return Err(ProgramError::NonFinite {
            what: "nonlinear_program objective is not finite".into(),
        });
    }
    Ok(value)
}

fn branch_constraints(
    variables: usize,
    coefficients: &[f64],
    rhs: &[f64],
    integer_indices: &[usize],
    node: &BranchNode,
) -> Result<(Vec<f64>, Vec<f64>), ProgramError> {
    let extra = node.lower.iter().filter(|bound| bound.is_some()).count()
        + node.upper.iter().filter(|bound| bound.is_some()).count();
    if rhs.len() + extra > MAX_LP_CONSTRAINTS {
        return Err(resource(format!(
            "mixed_integer_program node exceeds {MAX_LP_CONSTRAINTS} constraints"
        )));
    }
    let mut matrix = Vec::with_capacity(coefficients.len() + extra * variables);
    matrix.extend_from_slice(coefficients);
    let mut bounds = Vec::with_capacity(rhs.len() + extra);
    bounds.extend_from_slice(rhs);
    for (position, index) in integer_indices.iter().enumerate() {
        if let Some(upper) = node.upper[position] {
            let mut row = vec![0.0; variables];
            row[*index] = 1.0;
            matrix.extend(row);
            bounds.push(upper as f64);
        }
        if let Some(lower) = node.lower[position] {
            let mut row = vec![0.0; variables];
            row[*index] = -1.0;
            matrix.extend(row);
            bounds.push(-(lower as f64));
        }
    }
    Ok((matrix, bounds))
}

fn branch_is_consistent(node: &BranchNode, position: usize) -> bool {
    match (node.lower[position], node.upper[position]) {
        (Some(lower), Some(upper)) => lower <= upper,
        _ => true,
    }
}

fn with_incumbent(
    status: ProgramStatus,
    incumbent: Option<(Vec<f64>, f64, f64)>,
    bound: Option<f64>,
    iterations: u32,
    nodes: u32,
) -> ProgramSolution {
    let gap = incumbent.as_ref().and_then(|(_, objective, _)| {
        bound.map(|bound| ((bound - objective).max(0.0) / objective.abs().max(1.0)).max(0.0))
    });
    ProgramSolution {
        status,
        solution: incumbent.as_ref().map(|item| item.0.clone()),
        objective: incumbent.as_ref().map(|item| item.1),
        primal_residual: incumbent.as_ref().map(|item| item.2),
        optimality_residual: None,
        bound,
        relative_gap: gap,
        iterations,
        nodes,
        method: "depth-first-branch-and-bound-bland-lp",
        scope: "global-bounded-search",
    }
}

fn empty_solution(
    status: ProgramStatus,
    iterations: u32,
    nodes: u32,
    method: &'static str,
    scope: &'static str,
) -> ProgramSolution {
    ProgramSolution {
        status,
        solution: None,
        objective: None,
        primal_residual: None,
        optimality_residual: None,
        bound: None,
        relative_gap: None,
        iterations,
        nodes,
        method,
        scope,
    }
}

fn finite_inputs(operation: &str, inputs: &[(&str, &[f64])]) -> Result<(), ProgramError> {
    for (name, values) in inputs {
        if let Some(index) = values.iter().position(|value| !value.is_finite()) {
            return Err(ProgramError::NonFinite {
                what: format!("{operation} {name}[{index}] is not finite"),
            });
        }
    }
    Ok(())
}

fn quadratic_form(matrix: &[f64], vector: &[f64]) -> f64 {
    vector
        .iter()
        .enumerate()
        .map(|(row, value)| {
            value
                * dot(
                    &matrix[row * vector.len()..(row + 1) * vector.len()],
                    vector,
                )
        })
        .sum()
}

fn linear_primal_residual(coefficients: &[f64], rhs: &[f64], solution: &[f64]) -> f64 {
    let variables = solution.len();
    let inequality = rhs
        .iter()
        .enumerate()
        .map(|(row, bound)| {
            dot(
                &coefficients[row * variables..(row + 1) * variables],
                solution,
            ) - bound
        })
        .fold(0.0_f64, f64::max);
    let nonnegative = solution.iter().map(|value| -*value).fold(0.0_f64, f64::max);
    inequality.max(nonnegative).max(0.0)
}

fn box_residual(point: &[f64], lower: &[f64], upper: &[f64]) -> f64 {
    point
        .iter()
        .zip(lower.iter().zip(upper))
        .map(|(value, (low, high))| (low - value).max(value - high).max(0.0))
        .fold(0.0, f64::max)
}

fn max_abs(values: &[f64]) -> f64 {
    values.iter().map(|value| value.abs()).fold(0.0, f64::max)
}

fn dot(left: &[f64], right: &[f64]) -> f64 {
    left.iter()
        .zip(right)
        .map(|(left, right)| left * right)
        .sum()
}

fn shape(expected: String, got: String) -> ProgramError {
    ProgramError::Shape { expected, got }
}

fn resource(msg: String) -> ProgramError {
    ProgramError::Resource { msg }
}

impl EvalCtx {
    pub(crate) fn kernel_quadratic_program(&mut self, args: &[MathExpr]) -> R<MathValue> {
        if !matches!(args.len(), 4 | 5) {
            return Err(MathError::ShapeError {
                expected: "4 or 5 arguments for quadratic_program(Q, c, A, b[, max_active_sets])"
                    .into(),
                got: format!("{} arguments", args.len()),
            });
        }
        let values = self.eval_all(args)?;
        let (q_rows, q_columns, quadratic) = program_matrix(&values[0], "Q")?;
        let linear = program_vector(&values[1], "c")?;
        let (rows, columns, coefficients) = program_matrix(&values[2], "A")?;
        let rhs = program_vector(&values[3], "b")?;
        if q_rows != linear.len()
            || q_columns != linear.len()
            || columns != linear.len()
            || rows != rhs.len()
        {
            return Err(MathError::ShapeError {
                expected: format!(
                    "Q shape {0}x{0}, A shape {1}x{0}, and b length {1} for c length {0}",
                    linear.len(),
                    rhs.len()
                ),
                got: format!("Q={q_rows}x{q_columns}, A={rows}x{columns}"),
            });
        }
        let max_active_sets = if let Some(value) = values.get(4) {
            exact_u32(value, "quadratic_program max_active_sets")?
        } else {
            MAX_QP_ACTIVE_SETS
        };
        quadratic_program(&quadratic, &linear, &coefficients, &rhs, max_active_sets)
            .map(MathValue::OptimizationProgram)
            .map_err(program_math_error)
    }

    pub(crate) fn kernel_nonlinear_program(&mut self, args: &[MathExpr]) -> R<MathValue> {
        if args.len() != 7 {
            return Err(MathError::ShapeError {
                expected: "7 arguments for nonlinear_program(objective, initial, lower, upper, max_iterations, tolerance, method)".into(),
                got: format!("{} arguments", args.len()),
            });
        }
        let method = match &args[6].kind {
            MathKind::Str(method) => method.as_str(),
            _ => {
                return Err(MathError::ShapeError {
                    expected: "a literal nonlinear_program method id as the final argument".into(),
                    got: "non-literal method".into(),
                });
            }
        };
        if method != "projected_gradient_fd" {
            return Err(MathError::DomainError {
                msg: format!("unsupported nonlinear_program method `{method}`; supported methods: `projected_gradient_fd`"),
            });
        }
        let callback = program_callback(self, &args[0], "nonlinear_program")?;
        if callback.params.len() != 1 {
            return Err(MathError::ShapeError {
                expected: "a nonlinear_program objective callback with exactly one vector argument"
                    .into(),
                got: format!("{} callback arguments", callback.params.len()),
            });
        }
        let initial = program_vector(&self.eval(&args[1])?, "initial")?;
        let lower = program_vector(&self.eval(&args[2])?, "lower")?;
        let upper = program_vector(&self.eval(&args[3])?, "upper")?;
        let max_iterations_value = self.eval(&args[4])?;
        let max_iterations = exact_u32(&max_iterations_value, "nonlinear_program max_iterations")?;
        let tolerance = program_scalar(&self.eval(&args[5])?, "tolerance")?;
        let native = self.native_callback(&callback)?;
        let mut callback_error = None;
        let mut objective = |point: &[f64]| {
            let value = match self.apply_callback(
                &callback,
                native.as_ref(),
                vec![MathValue::Vector(point.to_vec())],
            ) {
                Ok(value) => value,
                Err(error) => {
                    callback_error = Some(error);
                    return Err(ProgramError::Domain {
                        msg: "nonlinear_program objective callback failed".into(),
                    });
                }
            };
            match program_scalar(&value, "objective result") {
                Ok(value) => Ok(value),
                Err(error) => {
                    callback_error = Some(error);
                    Err(ProgramError::Domain {
                        msg: "nonlinear_program objective callback returned an invalid scalar"
                            .into(),
                    })
                }
            }
        };
        let result = nonlinear_program(
            &mut objective,
            &initial,
            &lower,
            &upper,
            max_iterations,
            tolerance,
        );
        if let Some(error) = callback_error {
            return Err(error);
        }
        result
            .map(MathValue::OptimizationProgram)
            .map_err(program_math_error)
    }

    pub(crate) fn kernel_mixed_integer_program(&mut self, args: &[MathExpr]) -> R<MathValue> {
        if !matches!(args.len(), 4 | 5) {
            return Err(MathError::ShapeError {
                expected: "4 or 5 arguments for mixed_integer_program(c, A, b, integer_indices[, max_nodes])".into(),
                got: format!("{} arguments", args.len()),
            });
        }
        let values = self.eval_all(args)?;
        let objective = program_vector(&values[0], "objective")?;
        let (rows, columns, coefficients) = program_matrix(&values[1], "A")?;
        let rhs = program_vector(&values[2], "b")?;
        if columns != objective.len() || rows != rhs.len() {
            return Err(MathError::ShapeError {
                expected: format!(
                    "A shape {}x{} and b length {} for objective length {}",
                    rhs.len(),
                    objective.len(),
                    rhs.len(),
                    objective.len()
                ),
                got: format!("A shape {rows}x{columns}"),
            });
        }
        let integer_indices = exact_indices(&values[3], objective.len())?;
        let max_nodes = if let Some(value) = values.get(4) {
            exact_u32(value, "mixed_integer_program max_nodes")?
        } else {
            1_000
        };
        mixed_integer_program(&objective, &coefficients, &rhs, &integer_indices, max_nodes)
            .map(MathValue::OptimizationProgram)
            .map_err(program_math_error)
    }
}

fn program_callback(
    context: &mut EvalCtx,
    expression: &MathExpr,
    operation: &str,
) -> R<Rc<FuncVal>> {
    match &expression.kind {
        MathKind::Name(name) => context.func(name),
        _ => match context.eval(expression)? {
            MathValue::Func(callback) => Some(callback),
            _ => None,
        },
    }
    .ok_or_else(|| MathError::ShapeError {
        expected: format!("a registered equation callback for {operation}"),
        got: "non-callable".into(),
    })
}

fn program_scalar(value: &MathValue, position: &str) -> R<f64> {
    let number = match value {
        MathValue::Int(value) => *value as f64,
        MathValue::Exact(value) => crate::symbolic::rational_to_f64(value),
        MathValue::Num(value) => *value,
        other => {
            return Err(MathError::DTypeError {
                expected: format!("{position} as a finite dense-real scalar"),
                got: other.type_name().into(),
            });
        }
    };
    if !number.is_finite() {
        return Err(MathError::NonFinite {
            what: format!("mathematical program {position} is not finite"),
        });
    }
    Ok(number)
}

fn program_vector(value: &MathValue, name: &str) -> R<Vec<f64>> {
    match value {
        MathValue::Vector(values) => values
            .iter()
            .enumerate()
            .map(|(index, value)| {
                program_scalar(&MathValue::Num(*value), &format!("{name}[{index}]"))
            })
            .collect(),
        MathValue::List(values) | MathValue::Tuple(values) => values
            .iter()
            .enumerate()
            .map(|(index, value)| program_scalar(value, &format!("{name}[{index}]")))
            .collect(),
        other => Err(MathError::ShapeError {
            expected: format!("{name} as one dense real vector"),
            got: other.type_name().into(),
        }),
    }
}

fn program_matrix(value: &MathValue, name: &str) -> R<(usize, usize, Vec<f64>)> {
    match value {
        MathValue::Matrix { rows, cols, data } => {
            for (index, value) in data.iter().enumerate() {
                program_scalar(&MathValue::Num(*value), &format!("{name}[{index}]"))?;
            }
            Ok((*rows, *cols, data.clone()))
        }
        MathValue::List(rows) | MathValue::Tuple(rows) => {
            if rows.is_empty() {
                return Err(MathError::ShapeError {
                    expected: format!("{name} as a nonempty rectangular matrix"),
                    got: "empty outer sequence".into(),
                });
            }
            let mut data = Vec::new();
            let mut columns = None;
            for (row_index, row) in rows.iter().enumerate() {
                let values = program_vector(row, &format!("{name} row {row_index}"))?;
                if values.is_empty() || columns.is_some_and(|expected| expected != values.len()) {
                    return Err(MathError::ShapeError {
                        expected: format!("{name} as a nonempty rectangular matrix"),
                        got: format!("row {row_index} has {} columns", values.len()),
                    });
                }
                columns.get_or_insert(values.len());
                data.extend(values);
            }
            Ok((rows.len(), columns.unwrap_or(0), data))
        }
        other => Err(MathError::ShapeError {
            expected: format!("{name} as one dense real matrix"),
            got: other.type_name().into(),
        }),
    }
}

fn exact_u32(value: &MathValue, name: &str) -> R<u32> {
    value
        .exact_rational()
        .filter(|number| number.is_integer())
        .and_then(|number| number.to_u32())
        .ok_or_else(|| MathError::ResourceLimit {
            msg: format!("{name} must be a nonnegative exact integer in the supported u32 range"),
        })
}

fn exact_indices(value: &MathValue, variables: usize) -> R<Vec<usize>> {
    let values = match value {
        MathValue::List(values) | MathValue::Tuple(values) => values,
        other => {
            return Err(MathError::DTypeError {
                expected: "integer_indices as a list or tuple of exact nonnegative integers".into(),
                got: other.type_name().into(),
            });
        }
    };
    values
        .iter()
        .enumerate()
        .map(|(position, value)| {
            value
                .exact_rational()
                .filter(|number| number.is_integer())
                .and_then(|number| number.to_usize())
                .filter(|index| *index < variables)
                .ok_or_else(|| MathError::DTypeError {
                    expected: format!(
                        "integer_indices[{position}] as an exact index in 0..{variables}"
                    ),
                    got: value.type_name().into(),
                })
        })
        .collect()
}

fn program_math_error(error: ProgramError) -> MathError {
    match error {
        ProgramError::Shape { expected, got } => MathError::ShapeError { expected, got },
        ProgramError::Domain { msg } => MathError::DomainError { msg },
        ProgramError::NonFinite { what } => MathError::NonFinite { what },
        ProgramError::Resource { msg } => MathError::ResourceLimit { msg },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convex_qp_returns_global_kkt_evidence() {
        let result = quadratic_program(
            &[2.0, 0.0, 0.0, 2.0],
            &[-2.0, -4.0],
            &[1.0, 1.0, 1.0, 0.0, 0.0, 1.0],
            &[2.5, 2.0, 2.0],
            100,
        )
        .unwrap();
        assert_eq!(result.status, ProgramStatus::Optimal);
        assert_eq!(result.scope, "global-convex");
        assert!(result.primal_residual.unwrap() <= FEASIBILITY_TOLERANCE);
        assert!(result.optimality_residual.unwrap() <= OPTIMALITY_TOLERANCE);
        assert!((result.objective.unwrap() + 4.875).abs() < 1e-9);
    }

    #[test]
    fn projected_nlp_is_local_and_bounded() {
        let mut objective =
            |point: &[f64]| Ok((point[0] - 1.5).powi(2) + 2.0 * (point[1] + 0.5).powi(2));
        let result = nonlinear_program(
            &mut objective,
            &[0.0, 0.0],
            &[-2.0, -2.0],
            &[2.0, 2.0],
            1_000,
            1e-7,
        )
        .unwrap();
        assert_eq!(result.status, ProgramStatus::LocallyOptimal);
        assert_eq!(result.scope, "local-first-order");
        let solution = result.solution.unwrap();
        assert!((solution[0] - 1.5).abs() < 1e-5);
        assert!((solution[1] + 0.5).abs() < 1e-5);
    }

    #[test]
    fn mixed_integer_branch_and_bound_proves_bounded_optimum() {
        let result = mixed_integer_program(
            &[5.0, 4.0],
            &[6.0, 4.0, 1.0, 2.0, -1.0, 1.0],
            &[24.0, 6.0, 1.0],
            &[0, 1],
            100,
        )
        .unwrap();
        assert_eq!(result.status, ProgramStatus::Optimal);
        assert_eq!(result.objective, Some(20.0));
        assert_eq!(result.relative_gap, Some(0.0));
        assert!(result
            .solution
            .unwrap()
            .iter()
            .all(|value| value.fract() == 0.0));
    }

    #[test]
    fn invalid_programs_and_exhausted_search_fail_honestly() {
        assert!(matches!(
            quadratic_program(&[0.0], &[1.0], &[1.0], &[1.0], 10),
            Err(ProgramError::Domain { .. })
        ));
        assert!(matches!(
            quadratic_program(&[1.0, 0.0, 1.0], &[1.0], &[1.0], &[1.0], 10),
            Err(ProgramError::Shape { .. })
        ));
        let mut objective = |_point: &[f64]| Ok(f64::NAN);
        assert!(matches!(
            nonlinear_program(&mut objective, &[0.0], &[-1.0], &[1.0], 10, 1e-6),
            Err(ProgramError::NonFinite { .. })
        ));
        assert!(matches!(
            mixed_integer_program(&[1.0], &[1.0], &[2.0], &[1], 10),
            Err(ProgramError::Domain { .. })
        ));
        let limited = mixed_integer_program(&[1.0, 1.0], &[2.0, 1.0], &[2.5], &[0, 1], 1).unwrap();
        assert_eq!(limited.status, ProgramStatus::NodeLimit);
    }
}
