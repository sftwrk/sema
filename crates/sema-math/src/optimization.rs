//! Bounded dense-real linear programming.
//!
//! The public standard form is `max c·x` subject to `A x <= b` and `x >= 0`.
//! A deterministic two-phase tableau simplex uses Bland's entering rule and a
//! stable leaving tie-break. This is deliberately a finite dense-real slice;
//! modeling, exact arithmetic, certificates, bounds, equalities, sparse data,
//! and integer variables remain outside this kernel.

use std::fmt;

use num_traits::ToPrimitive;
use sema_core::math_ast::MathExpr;

use crate::eval::{EvalCtx, R};
use crate::{MathError, MathValue};

pub const MAX_LP_VARIABLES: usize = 64;
pub const MAX_LP_CONSTRAINTS: usize = 128;
pub const MAX_LP_CELLS: usize = 32_768;
pub const MAX_LP_ITERATIONS: u32 = 100_000;

const EPS: f64 = 1e-10;
const FEASIBILITY_TOLERANCE: f64 = 1e-7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LpStatus {
    Optimal,
    Infeasible,
    Unbounded,
    IterationLimit,
    NumericalFailure,
}

impl LpStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Optimal => "Optimal",
            Self::Infeasible => "Infeasible",
            Self::Unbounded => "Unbounded",
            Self::IterationLimit => "IterationLimit",
            Self::NumericalFailure => "NumericalFailure",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LpSolution {
    pub status: LpStatus,
    /// Present only for an optimal result or a feasible iteration-limit
    /// incumbent. It is never presented as an optimum unless status is Optimal.
    pub solution: Option<Vec<f64>>,
    pub objective: Option<f64>,
    pub primal_residual: Option<f64>,
    pub iterations: u32,
    pub method: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LpError {
    Shape { expected: String, got: String },
    NonFinite { what: String },
    Resource { msg: String },
}

impl fmt::Display for LpError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shape { expected, got } => {
                write!(formatter, "ShapeError: expected {expected}, got {got}")
            }
            Self::NonFinite { what } => write!(formatter, "NonFinite: {what}"),
            Self::Resource { msg } => write!(formatter, "ResourceLimit: {msg}"),
        }
    }
}

impl std::error::Error for LpError {}

enum SimplexStop {
    Optimal,
    Unbounded,
    IterationLimit,
    NumericalFailure,
}

struct Tableau {
    rows: Vec<Vec<f64>>,
    basis: Vec<usize>,
    columns: usize,
}

/// Solve `max c·x` subject to `A x <= b`, `x >= 0`.
pub fn linear_program(
    objective: &[f64],
    coefficients: &[f64],
    rhs: &[f64],
    max_iterations: u32,
) -> Result<LpSolution, LpError> {
    validate(objective, coefficients, rhs, max_iterations)?;
    let variables = objective.len();
    let constraints = rhs.len();
    let artificial_rows = rhs.iter().filter(|value| **value < 0.0).count();
    let original_columns = variables + constraints;
    let columns = original_columns + artificial_rows;
    let mut tableau = Tableau {
        rows: vec![vec![0.0; columns + 1]; constraints + 1],
        basis: vec![0; constraints],
        columns,
    };
    let mut artificial = Vec::with_capacity(artificial_rows);
    let mut next_artificial = original_columns;
    for row in 0..constraints {
        let sign = if rhs[row] < 0.0 { -1.0 } else { 1.0 };
        for column in 0..variables {
            tableau.rows[row + 1][column] = sign * coefficients[row * variables + column];
        }
        tableau.rows[row + 1][variables + row] = sign;
        tableau.rows[row + 1][columns] = sign * rhs[row];
        if sign > 0.0 {
            tableau.basis[row] = variables + row;
        } else {
            tableau.rows[row + 1][next_artificial] = 1.0;
            tableau.basis[row] = next_artificial;
            artificial.push(next_artificial);
            next_artificial += 1;
        }
    }

    let mut iterations = 0;
    if !artificial.is_empty() {
        let mut phase_one_cost = vec![0.0; columns];
        for column in &artificial {
            phase_one_cost[*column] = -1.0;
        }
        tableau.set_objective(&phase_one_cost);
        match tableau.optimize(max_iterations, &mut iterations) {
            SimplexStop::IterationLimit => return Ok(result(LpStatus::IterationLimit, iterations)),
            SimplexStop::NumericalFailure | SimplexStop::Unbounded => {
                return Ok(result(LpStatus::NumericalFailure, iterations));
            }
            SimplexStop::Optimal => {}
        }
        let phase_one_value = tableau.rows[0][columns];
        if !phase_one_value.is_finite() {
            return Ok(result(LpStatus::NumericalFailure, iterations));
        }
        if phase_one_value < -FEASIBILITY_TOLERANCE {
            return Ok(result(LpStatus::Infeasible, iterations));
        }
        if !tableau.remove_artificial_basis(original_columns) {
            return Ok(result(LpStatus::NumericalFailure, iterations));
        }
        tableau.remove_columns(original_columns);
    }

    let mut phase_two_cost = vec![0.0; original_columns];
    let objective_scale = objective
        .iter()
        .map(|value| value.abs())
        .fold(0.0_f64, f64::max);
    if objective_scale > 0.0 {
        for (scaled, value) in phase_two_cost[..variables].iter_mut().zip(objective) {
            *scaled = *value / objective_scale;
        }
    }
    tableau.set_objective(&phase_two_cost);
    let remaining = max_iterations.saturating_sub(iterations);
    let stop = tableau.optimize(remaining, &mut iterations);
    match stop {
        SimplexStop::Unbounded => Ok(result(LpStatus::Unbounded, iterations)),
        SimplexStop::NumericalFailure => Ok(result(LpStatus::NumericalFailure, iterations)),
        SimplexStop::Optimal | SimplexStop::IterationLimit => {
            let Some(solution) = tableau.solution(variables) else {
                return Ok(result(LpStatus::NumericalFailure, iterations));
            };
            let objective_value = dot(objective, &solution);
            let residual = primal_residual(coefficients, rhs, &solution);
            let Some(feasible) = primal_is_feasible(coefficients, rhs, &solution) else {
                return Ok(result(LpStatus::NumericalFailure, iterations));
            };
            if !objective_value.is_finite() || !residual.is_finite() {
                return Ok(result(LpStatus::NumericalFailure, iterations));
            }
            if matches!(stop, SimplexStop::IterationLimit) && !feasible {
                return Ok(result(LpStatus::IterationLimit, iterations));
            }
            let status = if matches!(stop, SimplexStop::Optimal) && feasible {
                LpStatus::Optimal
            } else if matches!(stop, SimplexStop::IterationLimit) {
                LpStatus::IterationLimit
            } else {
                return Ok(result(LpStatus::NumericalFailure, iterations));
            };
            Ok(LpSolution {
                status,
                solution: Some(solution),
                objective: Some(objective_value),
                primal_residual: Some(residual),
                iterations,
                method: "two-phase-simplex-bland",
            })
        }
    }
}

fn result(status: LpStatus, iterations: u32) -> LpSolution {
    LpSolution {
        status,
        solution: None,
        objective: None,
        primal_residual: None,
        iterations,
        method: "two-phase-simplex-bland",
    }
}

fn validate(
    objective: &[f64],
    coefficients: &[f64],
    rhs: &[f64],
    max_iterations: u32,
) -> Result<(), LpError> {
    if objective.is_empty() || objective.len() > MAX_LP_VARIABLES {
        return Err(LpError::Resource {
            msg: format!("linear_program variable count must be in 1..={MAX_LP_VARIABLES}"),
        });
    }
    if rhs.is_empty() || rhs.len() > MAX_LP_CONSTRAINTS {
        return Err(LpError::Resource {
            msg: format!("linear_program constraint count must be in 1..={MAX_LP_CONSTRAINTS}"),
        });
    }
    let expected = objective
        .len()
        .checked_mul(rhs.len())
        .ok_or_else(|| LpError::Resource {
            msg: "linear_program coefficient shape overflow".into(),
        })?;
    if coefficients.len() != expected {
        return Err(LpError::Shape {
            expected: format!("{}x{} coefficient matrix", rhs.len(), objective.len()),
            got: format!("{} flattened coefficients", coefficients.len()),
        });
    }
    let cells = (rhs.len() + 1)
        .checked_mul(objective.len() + rhs.len() * 2 + 1)
        .ok_or_else(|| LpError::Resource {
            msg: "linear_program tableau shape overflow".into(),
        })?;
    if cells > MAX_LP_CELLS {
        return Err(LpError::Resource {
            msg: format!("linear_program tableau needs {cells} cells; limit is {MAX_LP_CELLS}"),
        });
    }
    if !(1..=MAX_LP_ITERATIONS).contains(&max_iterations) {
        return Err(LpError::Resource {
            msg: format!("linear_program max_iterations must be in 1..={MAX_LP_ITERATIONS}"),
        });
    }
    for (name, values) in [
        ("objective", objective),
        ("coefficient matrix", coefficients),
        ("right-hand side", rhs),
    ] {
        if let Some(index) = values.iter().position(|value| !value.is_finite()) {
            return Err(LpError::NonFinite {
                what: format!("linear_program {name}[{index}] is not finite"),
            });
        }
    }
    Ok(())
}

impl Tableau {
    fn set_objective(&mut self, cost: &[f64]) {
        self.rows[0].fill(0.0);
        for (column, value) in cost.iter().enumerate() {
            self.rows[0][column] = -*value;
        }
        for row in 0..self.basis.len() {
            let basic_cost = cost[self.basis[row]];
            if basic_cost != 0.0 {
                for column in 0..=self.columns {
                    self.rows[0][column] += basic_cost * self.rows[row + 1][column];
                }
            }
        }
        self.zero_small();
    }

    fn optimize(&mut self, budget: u32, iterations: &mut u32) -> SimplexStop {
        for _ in 0..budget {
            if self.rows.iter().flatten().any(|value| !value.is_finite()) {
                return SimplexStop::NumericalFailure;
            }
            let Some(entering) = (0..self.columns).find(|column| self.rows[0][*column] < -EPS)
            else {
                return SimplexStop::Optimal;
            };
            let mut leaving = None;
            let mut best_ratio = f64::INFINITY;
            let mut best_basis = usize::MAX;
            for row in 1..self.rows.len() {
                let coefficient = self.rows[row][entering];
                if coefficient <= EPS {
                    continue;
                }
                let ratio = self.rows[row][self.columns] / coefficient;
                let basis = self.basis[row - 1];
                if ratio < best_ratio - EPS
                    || ((ratio - best_ratio).abs() <= EPS && basis < best_basis)
                {
                    leaving = Some(row);
                    best_ratio = ratio;
                    best_basis = basis;
                }
            }
            let Some(leaving) = leaving else {
                if (1..self.rows.len()).any(|row| self.rows[row][entering] > 0.0) {
                    return SimplexStop::NumericalFailure;
                }
                return SimplexStop::Unbounded;
            };
            if !self.pivot(leaving, entering) {
                return SimplexStop::NumericalFailure;
            }
            self.basis[leaving - 1] = entering;
            *iterations += 1;
        }
        SimplexStop::IterationLimit
    }

    fn pivot(&mut self, row: usize, column: usize) -> bool {
        let pivot = self.rows[row][column];
        if !pivot.is_finite() || pivot.abs() <= EPS {
            return false;
        }
        for cell in &mut self.rows[row] {
            *cell /= pivot;
        }
        for other in 0..self.rows.len() {
            if other == row {
                continue;
            }
            let factor = self.rows[other][column];
            if factor != 0.0 {
                for current in 0..=self.columns {
                    self.rows[other][current] -= factor * self.rows[row][current];
                }
            }
        }
        self.zero_small();
        self.rows.iter().flatten().all(|value| value.is_finite())
    }

    fn zero_small(&mut self) {
        for value in self.rows.iter_mut().flatten() {
            if value.abs() <= EPS {
                *value = 0.0;
            }
        }
    }

    fn remove_artificial_basis(&mut self, original_columns: usize) -> bool {
        let mut row = 0;
        while row < self.basis.len() {
            if self.basis[row] < original_columns {
                row += 1;
                continue;
            }
            if let Some(column) =
                (0..original_columns).find(|column| self.rows[row + 1][*column].abs() > EPS)
            {
                if !self.pivot(row + 1, column) {
                    return false;
                }
                self.basis[row] = column;
                row += 1;
            } else if self.rows[row + 1][self.columns].abs() <= FEASIBILITY_TOLERANCE {
                self.rows.remove(row + 1);
                self.basis.remove(row);
            } else {
                return false;
            }
        }
        true
    }

    fn remove_columns(&mut self, columns: usize) {
        let rhs = self.columns;
        for row in &mut self.rows {
            let value = row[rhs];
            row.truncate(columns);
            row.push(value);
        }
        self.columns = columns;
    }

    fn solution(&self, variables: usize) -> Option<Vec<f64>> {
        let mut solution = vec![0.0; variables];
        let mut seen = vec![false; self.columns];
        for (row, basic) in self.basis.iter().enumerate() {
            let value = self.rows[row + 1][self.columns];
            // Initial basis RHS values are nonnegative; every pivot and
            // objective installation applies `zero_small`. Any negative value
            // surviving that invariant is numerical failure, never clampable
            // evidence, irrespective of another row's scale.
            if *basic >= self.columns || !value.is_finite() || value < 0.0 || seen[*basic] {
                return None;
            }
            seen[*basic] = true;
            if *basic < variables {
                solution[*basic] = value;
            }
        }
        Some(solution)
    }
}

fn dot(left: &[f64], right: &[f64]) -> f64 {
    left.iter().zip(right).map(|(a, b)| a * b).sum()
}

fn primal_residual(coefficients: &[f64], rhs: &[f64], solution: &[f64]) -> f64 {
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

fn primal_is_feasible(coefficients: &[f64], rhs: &[f64], solution: &[f64]) -> Option<bool> {
    let variables = solution.len();
    if solution
        .iter()
        .any(|value| !value.is_finite() || *value < 0.0)
    {
        return Some(false);
    }
    for (row, bound) in rhs.iter().enumerate() {
        let mut activity = 0.0;
        let mut magnitude = 0.0;
        for (coefficient, value) in coefficients[row * variables..(row + 1) * variables]
            .iter()
            .zip(solution)
        {
            activity += coefficient * value;
            magnitude += coefficient.abs() * value.abs();
        }
        let scale = 1.0 + bound.abs() + magnitude;
        if !activity.is_finite() || !scale.is_finite() {
            return None;
        }
        if activity - bound > FEASIBILITY_TOLERANCE * scale {
            return Some(false);
        }
    }
    Some(true)
}

impl EvalCtx {
    /// Equation surface: `linear_program(c, A, b[, max_iterations])` and `lp`.
    pub(crate) fn kernel_linear_program(&mut self, args: &[MathExpr]) -> R<MathValue> {
        if !matches!(args.len(), 3 | 4) {
            return Err(MathError::ShapeError {
                expected: "3 or 4 arguments for linear_program(c, A, b[, max_iterations])".into(),
                got: format!("{} arguments", args.len()),
            });
        }
        let values = self.eval_all(args)?;
        let objective = lp_vector(&values[0], "objective")?;
        let (rows, columns, coefficients) = lp_matrix(&values[1], "coefficient matrix")?;
        let rhs = lp_vector(&values[2], "right-hand side")?;
        if columns != objective.len() || rows != rhs.len() {
            return Err(MathError::ShapeError {
                expected: format!(
                    "A shape {}x{} for objective length {} and right-hand side length {}",
                    rhs.len(),
                    objective.len(),
                    objective.len(),
                    rhs.len()
                ),
                got: format!("A shape {rows}x{columns}"),
            });
        }
        let max_iterations = if let Some(value) = values.get(3) {
            let exact = value
                .exact_rational()
                .filter(|number| number.is_integer())
                .ok_or_else(|| MathError::DTypeError {
                    expected: "max_iterations as an exact positive integer".into(),
                    got: value.type_name().into(),
                })?;
            exact.to_u32().ok_or_else(|| MathError::ResourceLimit {
                msg: format!("linear_program max_iterations must be in 1..={MAX_LP_ITERATIONS}"),
            })?
        } else {
            10_000
        };
        linear_program(&objective, &coefficients, &rhs, max_iterations)
            .map(MathValue::LinearProgram)
            .map_err(lp_math_error)
    }
}

fn lp_scalar(value: &MathValue, position: &str) -> R<f64> {
    let number = match value {
        MathValue::Int(value) => *value as f64,
        MathValue::Exact(value) => crate::symbolic::rational_to_f64(value),
        MathValue::Num(value) => *value,
        other => {
            return Err(MathError::DTypeError {
                expected: format!("{position} as a finite dense-real scalar"),
                got: other.type_name().into(),
            })
        }
    };
    if !number.is_finite() {
        return Err(MathError::NonFinite {
            what: format!("linear_program {position} is not finite"),
        });
    }
    Ok(number)
}

fn lp_vector(value: &MathValue, name: &str) -> R<Vec<f64>> {
    match value {
        MathValue::Vector(values) => values
            .iter()
            .enumerate()
            .map(|(index, value)| lp_scalar(&MathValue::Num(*value), &format!("{name}[{index}]")))
            .collect(),
        MathValue::List(values) | MathValue::Tuple(values) => values
            .iter()
            .enumerate()
            .map(|(index, value)| lp_scalar(value, &format!("{name}[{index}]")))
            .collect(),
        other => Err(MathError::ShapeError {
            expected: format!("{name} as one dense real vector"),
            got: other.type_name().into(),
        }),
    }
}

fn lp_matrix(value: &MathValue, name: &str) -> R<(usize, usize, Vec<f64>)> {
    match value {
        MathValue::Matrix { rows, cols, data } => {
            for (index, value) in data.iter().enumerate() {
                lp_scalar(&MathValue::Num(*value), &format!("{name}[{index}]"))?;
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
                let values = lp_vector(row, &format!("{name} row {row_index}"))?;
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

fn lp_math_error(error: LpError) -> MathError {
    match error {
        LpError::Shape { expected, got } => MathError::ShapeError { expected, got },
        LpError::NonFinite { what } => MathError::NonFinite { what },
        LpError::Resource { msg } => MathError::ResourceLimit { msg },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_core_standard_form_cases() {
        let feasible = linear_program(
            &[3.0, 2.0],
            &[1.0, 1.0, 1.0, 0.0, 0.0, 1.0],
            &[4.0, 2.0, 3.0],
            100,
        )
        .unwrap();
        assert_eq!(feasible.status, LpStatus::Optimal);
        assert!((feasible.objective.unwrap() - 10.0).abs() < 1e-8);
        assert!(feasible.primal_residual.unwrap() < 1e-8);

        let infeasible = linear_program(&[1.0], &[1.0, -1.0], &[0.0, -1.0], 100).unwrap();
        assert_eq!(infeasible.status, LpStatus::Infeasible);
        assert_eq!(infeasible.solution, None);

        let unbounded = linear_program(&[1.0], &[-1.0], &[0.0], 100).unwrap();
        assert_eq!(unbounded.status, LpStatus::Unbounded);
        assert_eq!(unbounded.objective, None);
    }

    #[test]
    fn stable_pivots_handle_boundary_degeneracy_and_iteration_limit() {
        let degenerate = linear_program(
            &[1.0, 1.0],
            &[1.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            &[1.0, 1.0, 1.0],
            100,
        )
        .unwrap();
        assert_eq!(degenerate.status, LpStatus::Optimal);
        assert!((degenerate.objective.unwrap() - 1.0).abs() < 1e-8);
        assert_eq!(degenerate.method, "two-phase-simplex-bland");

        let tiny_objective = linear_program(&[1e-12], &[1.0], &[1.0], 100).unwrap();
        assert_eq!(tiny_objective.status, LpStatus::Optimal);
        assert_eq!(tiny_objective.solution, Some(vec![1.0]));
        assert_eq!(tiny_objective.objective, Some(1e-12));

        let limited = linear_program(
            &[3.0, 2.0],
            &[1.0, 1.0, 1.0, 0.0, 0.0, 1.0],
            &[4.0, 2.0, 3.0],
            1,
        )
        .unwrap();
        assert_eq!(limited.status, LpStatus::IterationLimit);
        assert_eq!(limited.iterations, 1);
        assert!(limited
            .primal_residual
            .is_some_and(|residual| residual <= 1e-7));

        let numerical = linear_program(&[1e308], &[1.0], &[2.0], 100).unwrap();
        assert_eq!(numerical.status, LpStatus::NumericalFailure);
        assert_eq!(numerical.solution, None);
    }

    #[test]
    fn validation_is_typed_and_bounded() {
        assert!(matches!(
            linear_program(&[f64::NAN], &[1.0], &[1.0], 10),
            Err(LpError::NonFinite { .. })
        ));
        assert!(matches!(
            linear_program(&[1.0, 2.0], &[1.0], &[1.0], 10),
            Err(LpError::Shape { .. })
        ));
        assert!(matches!(
            linear_program(&[1.0], &[1.0], &[1.0], 0),
            Err(LpError::Resource { .. })
        ));
        assert!(matches!(
            linear_program(&vec![1.0; MAX_LP_VARIABLES + 1], &[], &[1.0], 10),
            Err(LpError::Resource { .. })
        ));
        assert!(matches!(
            linear_program(&vec![1.0; 64], &vec![0.0; 64 * 128], &vec![1.0; 128], 10),
            Err(LpError::Resource { .. })
        ));
    }

    #[test]
    fn material_negative_basic_rhs_is_never_clamped_into_evidence() {
        let material = Tableau {
            rows: vec![vec![0.0, 0.0], vec![1.0, -1e-3]],
            basis: vec![0],
            columns: 1,
        };
        assert_eq!(material.solution(1), None);

        let heterogeneous = Tableau {
            rows: vec![
                vec![0.0, 0.0, 0.0],
                vec![1.0, 0.0, -1e-12],
                vec![0.0, 1.0, 1e300],
            ],
            basis: vec![0, 1],
            columns: 2,
        };
        assert_eq!(heterogeneous.solution(2), None);

        let exact_zero = Tableau {
            rows: vec![vec![0.0, 0.0], vec![1.0, -1e-12]],
            basis: vec![0],
            columns: 1,
        };
        let mut normalized = exact_zero;
        normalized.zero_small();
        assert_eq!(normalized.solution(1), Some(vec![0.0]));

        assert_eq!(
            primal_is_feasible(&[1.0, 0.0, 0.0, 1e300], &[0.0, 1e300], &[1.0, 1.0]),
            Some(false),
            "an unrelated huge row must not hide a first-row violation"
        );
    }
}
