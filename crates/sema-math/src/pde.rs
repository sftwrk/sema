//! Bounded one-dimensional finite-difference PDE kernels.
//!
//! The public slice is deliberately explicit: uniform grids, fixed Dirichlet
//! boundaries, finite dense-real vectors, and operation-specific work limits.

use std::fmt;

use num_traits::ToPrimitive;
use sema_core::math_ast::MathExpr;

use crate::eval::{EvalCtx, R};
use crate::value::{MathError, MathValue};

pub const MAX_PDE_POINTS: usize = 4_096;
pub const MAX_PDE_STEPS: usize = 1_000_000;
pub const MAX_PDE_WORK: usize = 32_000_000;

#[derive(Debug, Clone, PartialEq)]
pub enum PdeError {
    Domain { msg: String },
    Resource { msg: String },
}

impl fmt::Display for PdeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Domain { msg } => write!(formatter, "DomainError: {msg}"),
            Self::Resource { msg } => write!(formatter, "ResourceLimit: {msg}"),
        }
    }
}

impl std::error::Error for PdeError {}

#[derive(Debug, Clone, PartialEq)]
pub struct PdeSolution {
    pub values: Vec<f64>,
    /// Normalized residual of the final discrete system, not continuum error.
    pub residual: f64,
    pub iterations: u32,
    pub method: &'static str,
}

impl EvalCtx {
    pub(crate) fn kernel_poisson(&mut self, args: &[MathExpr]) -> R<MathValue> {
        arity("poisson", args, 5)?;
        let source_value = self.eval(&args[0])?;
        let x0_value = self.eval(&args[1])?;
        let x1_value = self.eval(&args[2])?;
        let left_value = self.eval(&args[3])?;
        let right_value = self.eval(&args[4])?;
        let solution = poisson_dirichlet(
            &pde_vector(source_value, "source")?,
            pde_scalar(x0_value, "x0")?,
            pde_scalar(x1_value, "x1")?,
            pde_scalar(left_value, "left boundary")?,
            pde_scalar(right_value, "right boundary")?,
        )
        .map_err(math_error)?;
        Ok(solution_value(solution))
    }

    pub(crate) fn kernel_heat_equation(&mut self, args: &[MathExpr]) -> R<MathValue> {
        arity("heat_equation", args, 7)?;
        let initial_value = self.eval(&args[0])?;
        let diffusivity_value = self.eval(&args[1])?;
        let dx_value = self.eval(&args[2])?;
        let dt_value = self.eval(&args[3])?;
        let steps_value = self.eval(&args[4])?;
        let left_value = self.eval(&args[5])?;
        let right_value = self.eval(&args[6])?;
        let solution = heat_crank_nicolson(
            &pde_vector(initial_value, "initial temperature")?,
            pde_scalar(diffusivity_value, "diffusivity")?,
            pde_scalar(dx_value, "dx")?,
            pde_scalar(dt_value, "dt")?,
            pde_steps(steps_value)?,
            pde_scalar(left_value, "left boundary")?,
            pde_scalar(right_value, "right boundary")?,
        )
        .map_err(math_error)?;
        Ok(solution_value(solution))
    }

    pub(crate) fn kernel_wave_equation(&mut self, args: &[MathExpr]) -> R<MathValue> {
        arity("wave_equation", args, 8)?;
        let initial_value = self.eval(&args[0])?;
        let velocity_value = self.eval(&args[1])?;
        let speed_value = self.eval(&args[2])?;
        let dx_value = self.eval(&args[3])?;
        let dt_value = self.eval(&args[4])?;
        let steps_value = self.eval(&args[5])?;
        let left_value = self.eval(&args[6])?;
        let right_value = self.eval(&args[7])?;
        let solution = wave_leapfrog(
            &pde_vector(initial_value, "initial displacement")?,
            &pde_vector(velocity_value, "initial velocity")?,
            pde_scalar(speed_value, "wave speed")?,
            pde_scalar(dx_value, "dx")?,
            pde_scalar(dt_value, "dt")?,
            pde_steps(steps_value)?,
            pde_scalar(left_value, "left boundary")?,
            pde_scalar(right_value, "right boundary")?,
        )
        .map_err(math_error)?;
        Ok(solution_value(solution))
    }
}

/// Solve `-u'' = source` on a uniform one-dimensional grid with Dirichlet ends.
pub fn poisson_dirichlet(
    source: &[f64],
    x0: f64,
    x1: f64,
    left: f64,
    right: f64,
) -> Result<PdeSolution, PdeError> {
    finite_scalars("poisson", &[x0, x1, left, right])?;
    if x1 <= x0 {
        return domain("poisson requires x1 > x0");
    }
    if source.is_empty() || source.len() + 2 > MAX_PDE_POINTS {
        return domain(format!(
            "poisson interior point count must be in 1..={}",
            MAX_PDE_POINTS - 2
        ));
    }
    finite_vector("poisson source", source)?;
    let dx = (x1 - x0) / (source.len() + 1) as f64;
    let dx_squared = dx * dx;
    if !dx_squared.is_finite() || dx_squared == 0.0 {
        return domain("poisson grid spacing is not representable");
    }
    let mut rhs = source
        .iter()
        .map(|value| dx_squared * value)
        .collect::<Vec<_>>();
    rhs[0] += left;
    let last = rhs.len() - 1;
    rhs[last] += right;
    finite_vector("poisson scaled source", &rhs)?;
    let factor = Tridiagonal::new(rhs.len(), -1.0, 2.0, -1.0)?;
    let mut interior = vec![0.0; rhs.len()];
    let mut work = vec![0.0; rhs.len()];
    factor.solve_into(&rhs, &mut interior, &mut work);
    finite_vector("poisson solution", &interior)?;
    let residual = tridiagonal_residual(-1.0, 2.0, -1.0, &interior, &rhs);
    let mut values = Vec::with_capacity(source.len() + 2);
    values.push(left);
    values.extend(interior);
    values.push(right);
    Ok(PdeSolution {
        values,
        residual,
        iterations: source.len() as u32,
        method: "pde:poisson-1d:dirichlet-centered-second-order",
    })
}

/// Evolve `u_t = diffusivity * u_xx` with fixed Dirichlet boundaries.
pub fn heat_crank_nicolson(
    initial: &[f64],
    diffusivity: f64,
    dx: f64,
    dt: f64,
    steps: usize,
    left: f64,
    right: f64,
) -> Result<PdeSolution, PdeError> {
    validate_evolution("heat_equation", initial, dx, dt, steps, left, right)?;
    if !diffusivity.is_finite() || diffusivity <= 0.0 {
        return domain("heat_equation requires finite diffusivity > 0");
    }
    let ratio = diffusivity * dt / (dx * dx);
    if !ratio.is_finite() {
        return domain("heat_equation diffusivity * dt / dx^2 must be finite");
    }
    if steps == 0 || dt == 0.0 {
        return Ok(PdeSolution {
            values: initial.to_vec(),
            residual: 0.0,
            iterations: steps as u32,
            method: "pde:heat-1d:crank-nicolson",
        });
    }
    let interior_count = initial.len() - 2;
    let factor = Tridiagonal::new(interior_count, -0.5 * ratio, 1.0 + ratio, -0.5 * ratio)?;
    let mut state = initial.to_vec();
    let mut next = state.clone();
    let mut rhs = vec![0.0; interior_count];
    let mut work = vec![0.0; interior_count];
    for _ in 0..steps {
        for index in 0..interior_count {
            let point = index + 1;
            rhs[index] =
                (1.0 - ratio) * state[point] + 0.5 * ratio * (state[point - 1] + state[point + 1]);
        }
        rhs[0] += 0.5 * ratio * left;
        rhs[interior_count - 1] += 0.5 * ratio * right;
        factor.solve_into(&rhs, &mut next[1..initial.len() - 1], &mut work);
        next[0] = left;
        next[initial.len() - 1] = right;
        std::mem::swap(&mut state, &mut next);
    }
    finite_vector("heat_equation result", &state)?;
    let residual = tridiagonal_residual(
        -0.5 * ratio,
        1.0 + ratio,
        -0.5 * ratio,
        &state[1..state.len() - 1],
        &rhs,
    );
    Ok(PdeSolution {
        values: state,
        residual,
        iterations: steps as u32,
        method: "pde:heat-1d:crank-nicolson",
    })
}

/// Evolve `u_tt = speed^2 * u_xx` by a CFL-checked centered leapfrog scheme.
pub fn wave_leapfrog(
    initial: &[f64],
    velocity: &[f64],
    speed: f64,
    dx: f64,
    dt: f64,
    steps: usize,
    left: f64,
    right: f64,
) -> Result<PdeSolution, PdeError> {
    validate_evolution("wave_equation", initial, dx, dt, steps, left, right)?;
    if velocity.len() != initial.len() {
        return domain("wave_equation velocity must match initial displacement shape");
    }
    finite_vector("wave_equation velocity", velocity)?;
    if !boundary_matches(velocity[0], 0.0) || !boundary_matches(velocity[velocity.len() - 1], 0.0) {
        return domain("wave_equation fixed-boundary velocities must be zero");
    }
    if !speed.is_finite() || speed <= 0.0 {
        return domain("wave_equation requires finite wave speed > 0");
    }
    let courant = speed * dt / dx;
    if !courant.is_finite() || courant > 1.0 + 32.0 * f64::EPSILON {
        return domain(format!(
            "wave_equation CFL requires wave_speed * dt / dx <= 1, got {courant}"
        ));
    }
    if steps == 0 || dt == 0.0 {
        return Ok(PdeSolution {
            values: initial.to_vec(),
            residual: 0.0,
            iterations: steps as u32,
            method: "pde:wave-1d:centered-leapfrog",
        });
    }
    let ratio = courant * courant;
    let mut previous = initial.to_vec();
    let mut current = initial.to_vec();
    for index in 1..initial.len() - 1 {
        current[index] = initial[index]
            + dt * velocity[index]
            + 0.5 * ratio * (initial[index - 1] - 2.0 * initial[index] + initial[index + 1]);
    }
    current[0] = left;
    current[initial.len() - 1] = right;
    let mut residual = 0.0_f64;
    for _ in 1..steps {
        let mut next = vec![0.0; initial.len()];
        next[0] = left;
        next[initial.len() - 1] = right;
        for index in 1..initial.len() - 1 {
            let laplacian = current[index - 1] - 2.0 * current[index] + current[index + 1];
            next[index] = 2.0 * current[index] - previous[index] + ratio * laplacian;
            let recurrence =
                next[index] - 2.0 * current[index] + previous[index] - ratio * laplacian;
            residual = residual.max(
                recurrence.abs()
                    / (1.0 + next[index].abs() + current[index].abs() + previous[index].abs()),
            );
        }
        previous = current;
        current = next;
    }
    finite_vector("wave_equation result", &current)?;
    Ok(PdeSolution {
        values: current,
        residual,
        iterations: steps as u32,
        method: "pde:wave-1d:centered-leapfrog",
    })
}

struct Tridiagonal {
    lower: f64,
    upper_factors: Vec<f64>,
    denominators: Vec<f64>,
}

impl Tridiagonal {
    fn new(size: usize, lower: f64, diagonal: f64, upper: f64) -> Result<Self, PdeError> {
        let mut upper_factors = vec![0.0; size];
        let mut denominators = vec![0.0; size];
        denominators[0] = diagonal;
        if denominators[0] == 0.0 || !denominators[0].is_finite() {
            return domain("PDE tridiagonal system has an invalid first pivot");
        }
        if size > 1 {
            upper_factors[0] = upper / denominators[0];
        }
        for index in 1..size {
            denominators[index] = diagonal - lower * upper_factors[index - 1];
            if denominators[index] == 0.0 || !denominators[index].is_finite() {
                return domain("PDE tridiagonal system is singular or non-finite");
            }
            if index + 1 < size {
                upper_factors[index] = upper / denominators[index];
            }
        }
        Ok(Self {
            lower,
            upper_factors,
            denominators,
        })
    }

    fn solve_into(&self, rhs: &[f64], solution: &mut [f64], work: &mut [f64]) {
        work[0] = rhs[0] / self.denominators[0];
        for index in 1..rhs.len() {
            work[index] = (rhs[index] - self.lower * work[index - 1]) / self.denominators[index];
        }
        solution[rhs.len() - 1] = work[rhs.len() - 1];
        for index in (0..rhs.len() - 1).rev() {
            solution[index] = work[index] - self.upper_factors[index] * solution[index + 1];
        }
    }
}

fn validate_evolution(
    operation: &str,
    initial: &[f64],
    dx: f64,
    dt: f64,
    steps: usize,
    left: f64,
    right: f64,
) -> Result<(), PdeError> {
    if initial.len() < 3 || initial.len() > MAX_PDE_POINTS {
        return domain(format!(
            "{operation} point count must be in 3..={MAX_PDE_POINTS}"
        ));
    }
    finite_vector(&format!("{operation} initial state"), initial)?;
    finite_scalars(operation, &[dx, dt, left, right])?;
    if dx <= 0.0 || dt < 0.0 {
        return domain(format!("{operation} requires dx > 0 and dt >= 0"));
    }
    if !boundary_matches(initial[0], left) || !boundary_matches(initial[initial.len() - 1], right) {
        return domain(format!(
            "{operation} initial endpoints must match fixed Dirichlet boundaries"
        ));
    }
    if steps > MAX_PDE_STEPS {
        return resource(format!("{operation} steps {steps} exceed {MAX_PDE_STEPS}"));
    }
    let work = (initial.len() - 2)
        .checked_mul(steps)
        .ok_or_else(|| PdeError::Resource {
            msg: format!("{operation} work count overflow"),
        })?;
    if work > MAX_PDE_WORK {
        return resource(format!(
            "{operation} work {work} exceeds {MAX_PDE_WORK} point-steps"
        ));
    }
    Ok(())
}

fn tridiagonal_residual(
    lower: f64,
    diagonal: f64,
    upper: f64,
    solution: &[f64],
    rhs: &[f64],
) -> f64 {
    (0..solution.len()).fold(0.0_f64, |worst, index| {
        let mut value = diagonal * solution[index] - rhs[index];
        if index > 0 {
            value += lower * solution[index - 1];
        }
        if index + 1 < solution.len() {
            value += upper * solution[index + 1];
        }
        worst.max(value.abs() / (1.0 + rhs[index].abs()))
    })
}

fn boundary_matches(value: f64, boundary: f64) -> bool {
    (value - boundary).abs() <= 32.0 * f64::EPSILON * value.abs().max(boundary.abs()).max(1.0)
}

fn arity(operation: &str, args: &[MathExpr], expected: usize) -> R<()> {
    if args.len() == expected {
        Ok(())
    } else {
        Err(MathError::ShapeError {
            expected: format!("{expected} arguments for {operation}"),
            got: format!("{} arguments", args.len()),
        })
    }
}

fn pde_scalar(value: MathValue, name: &str) -> R<f64> {
    let scalar = match value {
        MathValue::Int(value) => value as f64,
        MathValue::Exact(value) => crate::symbolic::rational_to_f64(&value),
        MathValue::Num(value) => value,
        other => {
            return Err(MathError::ShapeError {
                expected: format!("{name} as a real scalar"),
                got: other.type_name().into(),
            });
        }
    };
    if scalar.is_finite() {
        Ok(scalar)
    } else {
        Err(MathError::DomainError {
            msg: format!("{name} must be finite"),
        })
    }
}

fn pde_vector(value: MathValue, name: &str) -> R<Vec<f64>> {
    let values = match value {
        MathValue::Vector(values) => values,
        MathValue::List(values) | MathValue::Tuple(values) => values
            .into_iter()
            .enumerate()
            .map(|(index, value)| pde_scalar(value, &format!("{name}[{index}]")))
            .collect::<R<Vec<_>>>()?,
        other => {
            return Err(MathError::ShapeError {
                expected: format!("{name} as a dense real vector"),
                got: other.type_name().into(),
            });
        }
    };
    Ok(values)
}

fn pde_steps(value: MathValue) -> R<usize> {
    value
        .exact_rational()
        .filter(|value| value.is_integer())
        .and_then(|value| value.to_usize())
        .ok_or_else(|| MathError::ShapeError {
            expected: "steps as a nonnegative exact integer".into(),
            got: value.type_name().into(),
        })
}

fn solution_value(solution: PdeSolution) -> MathValue {
    MathValue::Approx {
        value: Box::new(MathValue::Vector(solution.values)),
        residual: solution.residual,
        converged: true,
        method: solution.method.into(),
        iterations: solution.iterations,
    }
}

fn math_error(error: PdeError) -> MathError {
    match error {
        PdeError::Domain { msg } => MathError::DomainError { msg },
        PdeError::Resource { msg } => MathError::ResourceLimit { msg },
    }
}

fn finite_scalars(operation: &str, values: &[f64]) -> Result<(), PdeError> {
    if values.iter().all(|value| value.is_finite()) {
        Ok(())
    } else {
        domain(format!("{operation} requires finite scalar parameters"))
    }
}

fn finite_vector(operation: &str, values: &[f64]) -> Result<(), PdeError> {
    if values.iter().all(|value| value.is_finite()) {
        Ok(())
    } else {
        domain(format!("{operation} requires finite vector values"))
    }
}

fn domain<T>(msg: impl Into<String>) -> Result<T, PdeError> {
    Err(PdeError::Domain { msg: msg.into() })
}

fn resource<T>(msg: impl Into<String>) -> Result<T, PdeError> {
    Err(PdeError::Resource { msg: msg.into() })
}

#[cfg(test)]
mod tests {
    use super::{heat_crank_nicolson, poisson_dirichlet, wave_leapfrog, PdeError};

    fn sine_grid(intervals: usize) -> Vec<f64> {
        (0..=intervals)
            .map(|index| (std::f64::consts::PI * index as f64 / intervals as f64).sin())
            .collect()
    }

    #[test]
    fn poisson_recovers_a_quadratic_dirichlet_solution() {
        let interior = 31;
        let solution = poisson_dirichlet(&vec![2.0; interior], 0.0, 1.0, 0.0, 0.0).unwrap();
        for (index, value) in solution.values.iter().enumerate() {
            let x = index as f64 / (interior + 1) as f64;
            assert!((value - x * (1.0 - x)).abs() < 2e-14);
        }
        assert!(solution.residual < 1e-14);
    }

    #[test]
    fn crank_nicolson_tracks_the_heat_sine_mode() {
        let intervals = 32;
        let dx = 1.0 / intervals as f64;
        let steps = 100;
        let dt = 0.001;
        let solution =
            heat_crank_nicolson(&sine_grid(intervals), 0.1, dx, dt, steps, 0.0, 0.0).unwrap();
        let factor = (-0.1 * std::f64::consts::PI.powi(2) * dt * steps as f64).exp();
        for (index, value) in solution.values.iter().enumerate() {
            let expected = factor * (std::f64::consts::PI * index as f64 / intervals as f64).sin();
            assert!((value - expected).abs() < 8e-5);
        }
        assert!(solution.residual < 1e-14);
    }

    #[test]
    fn leapfrog_tracks_the_wave_sine_mode_and_rejects_bad_cfl() {
        let intervals = 64;
        let dx = 1.0 / intervals as f64;
        let dt = 0.001;
        let steps = 100;
        let initial = sine_grid(intervals);
        let solution = wave_leapfrog(
            &initial,
            &vec![0.0; initial.len()],
            1.0,
            dx,
            dt,
            steps,
            0.0,
            0.0,
        )
        .unwrap();
        let factor = (std::f64::consts::PI * dt * steps as f64).cos();
        for (value, initial) in solution.values.iter().zip(initial) {
            assert!((value - factor * initial).abs() < 2e-5);
        }
        assert!(matches!(
            wave_leapfrog(&[0.0, 1.0, 0.0], &[0.0; 3], 2.0, 0.1, 0.1, 1, 0.0, 0.0),
            Err(PdeError::Domain { .. })
        ));
    }
}
