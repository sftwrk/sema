//! Exact bounded combinatorics, graph algorithms, and discrete dynamics.
//!
//! The public slice uses exact integers for combinatorics, finite dense-real
//! adjacency matrices for graphs, and finite dense-real vectors for callback
//! orbits. Every algorithm preflights output and work ceilings.

use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, ToPrimitive, Zero};
use sema_core::math_ast::{MathExpr, MathKind};

use crate::eval::{EvalCtx, R};
use crate::value::{FuncVal, MathError, MathValue};

pub const MAX_DISCRETE_ITEMS: usize = 4_096;
pub const MAX_COMBINATORIAL_INPUT: usize = 128;
pub const MAX_COMBINATORIAL_RESULTS: usize = 100_000;
pub const MAX_RECURRENCE_ORDER: usize = 64;
pub const MAX_RECURRENCE_TERMS: usize = 100_000;
pub const MAX_EXACT_BITS: u64 = 16_384;
pub const MAX_GRAPH_VERTICES: usize = 512;
pub const MAX_FLOW_VERTICES: usize = 128;
pub const MAX_GRAPH_WORK: usize = 100_000_000;
pub const MAX_ORBIT_DIMENSION: usize = 64;
pub const MAX_ORBIT_STEPS: usize = 100_000;
const GRAPH_EPSILON: f64 = 1e-12;

#[derive(Debug, Clone, PartialEq)]
pub enum DiscreteError {
    Domain { msg: String },
    Shape { msg: String },
    Resource { msg: String },
    Numerical { msg: String },
    Callback { msg: String },
}

impl fmt::Display for DiscreteError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, msg) = match self {
            Self::Domain { msg } => ("DomainError", msg),
            Self::Shape { msg } => ("ShapeError", msg),
            Self::Resource { msg } => ("ResourceLimit", msg),
            Self::Numerical { msg } => ("DomainError", msg),
            Self::Callback { msg } => ("DomainError", msg),
        };
        write!(formatter, "{kind}: {msg}")
    }
}

impl std::error::Error for DiscreteError {}

impl EvalCtx {
    pub(crate) fn kernel_discrete(&mut self, name: &str, args: &[MathExpr]) -> R<MathValue> {
        let expected = match name {
            "finite_difference" | "combinations" | "permutations" => 2,
            "recurrence" | "stirling_numbers" | "shortest_path" | "max_flow" | "orbit" => 3,
            "integer_partitions"
            | "mobius_inversion"
            | "connected_components"
            | "matching"
            | "coloring"
            | "graph_laplacian" => 1,
            _ => {
                return Err(MathError::Undefined {
                    name: name.to_string(),
                });
            }
        };
        if args.len() != expected {
            return Err(MathError::ShapeError {
                expected: format!("{expected} arguments for {name}"),
                got: format!("{} arguments", args.len()),
            });
        }
        if name == "orbit" {
            return self.kernel_orbit(args);
        }
        let values = self.eval_all(args)?;
        let result = match name {
            "finite_difference" => integer_list(
                finite_difference(
                    &equation_integer_list(values[0].clone(), "finite-difference values")?,
                    equation_usize(values[1].clone(), "finite-difference order")?,
                )
                .map_err(discrete_math_error)?,
            ),
            "recurrence" => integer_list(
                linear_recurrence(
                    &equation_integer_list(values[0].clone(), "recurrence initial values")?,
                    &equation_integer_list(values[1].clone(), "recurrence coefficients")?,
                    equation_usize(values[2].clone(), "recurrence term count")?,
                )
                .map_err(discrete_math_error)?,
            ),
            "combinations" => nested_integer_list(
                combinations(
                    &equation_integer_list(values[0].clone(), "combination values")?,
                    equation_usize(values[1].clone(), "combination size")?,
                )
                .map_err(discrete_math_error)?,
            ),
            "permutations" => nested_integer_list(
                permutations(
                    &equation_integer_list(values[0].clone(), "permutation values")?,
                    equation_usize(values[1].clone(), "permutation size")?,
                )
                .map_err(discrete_math_error)?,
            ),
            "integer_partitions" => nested_usize_list(
                integer_partitions(equation_usize(values[0].clone(), "partition value")?)
                    .map_err(discrete_math_error)?,
            ),
            "stirling_numbers" => MathValue::exact(BigRational::from_integer(
                stirling_number(
                    equation_usize(values[0].clone(), "Stirling n")?,
                    equation_usize(values[1].clone(), "Stirling k")?,
                    equation_usize(values[2].clone(), "Stirling kind")?,
                )
                .map_err(discrete_math_error)?,
            )),
            "mobius_inversion" => integer_list(
                mobius_inversion(&equation_integer_list(
                    values[0].clone(),
                    "Möbius inversion values",
                )?)
                .map_err(discrete_math_error)?,
            ),
            "shortest_path" => {
                let path = shortest_path(
                    &equation_matrix(values[0].clone(), "adjacency matrix")?,
                    equation_usize(values[1].clone(), "source vertex")?,
                    equation_usize(values[2].clone(), "target vertex")?,
                )
                .map_err(discrete_math_error)?;
                MathValue::Tuple(vec![
                    MathValue::Num(path.distance),
                    usize_list(path.vertices),
                ])
            }
            "connected_components" => nested_usize_list(
                connected_components(&equation_matrix(values[0].clone(), "adjacency matrix")?)
                    .map_err(discrete_math_error)?,
            ),
            "max_flow" => MathValue::Num(
                max_flow(
                    &equation_matrix(values[0].clone(), "capacity matrix")?,
                    equation_usize(values[1].clone(), "source vertex")?,
                    equation_usize(values[2].clone(), "sink vertex")?,
                )
                .map_err(discrete_math_error)?,
            ),
            "matching" => nested_usize_list(
                bipartite_matching(&equation_matrix(
                    values[0].clone(),
                    "bipartite adjacency matrix",
                )?)
                .map_err(discrete_math_error)?,
            ),
            "coloring" => usize_list(
                greedy_coloring(&equation_matrix(values[0].clone(), "adjacency matrix")?)
                    .map_err(discrete_math_error)?,
            ),
            "graph_laplacian" => matrix_value(
                graph_laplacian(&equation_matrix(values[0].clone(), "adjacency matrix")?)
                    .map_err(discrete_math_error)?,
            ),
            _ => unreachable!("discrete name was validated"),
        };
        Ok(result)
    }

    fn kernel_orbit(&mut self, args: &[MathExpr]) -> R<MathValue> {
        let callback = discrete_callback(self, &args[0])?;
        if callback.params.len() != 1 {
            return Err(MathError::ShapeError {
                expected: "an orbit callback with exactly one state argument".into(),
                got: format!("{} callback arguments", callback.params.len()),
            });
        }
        let initial = equation_vector(self.eval(&args[1])?, "initial orbit state")?;
        let steps = equation_usize(self.eval(&args[2])?, "orbit step count")?;
        let native = self.native_callback(&callback)?;
        let mut callback_error = None;
        let result = orbit(
            |state| {
                equation_vector(
                    self.apply_callback(
                        &callback,
                        native.as_ref(),
                        vec![MathValue::Vector(state.to_vec())],
                    )
                    .map_err(|error| {
                        callback_error = Some(error);
                        DiscreteError::Callback {
                            msg: "orbit callback failed".into(),
                        }
                    })?,
                    "orbit callback result",
                )
                .map_err(|error| {
                    callback_error = Some(error);
                    DiscreteError::Callback {
                        msg: "orbit callback returned an invalid state".into(),
                    }
                })
            },
            &initial,
            steps,
        );
        if let Some(error) = callback_error {
            return Err(error);
        }
        Ok(matrix_value(result.map_err(discrete_math_error)?))
    }
}

pub(crate) fn is_discrete_builtin(name: &str) -> bool {
    matches!(
        name,
        "finite_difference"
            | "recurrence"
            | "combinations"
            | "permutations"
            | "integer_partitions"
            | "stirling_numbers"
            | "mobius_inversion"
            | "shortest_path"
            | "connected_components"
            | "max_flow"
            | "matching"
            | "coloring"
            | "graph_laplacian"
            | "orbit"
    )
}

fn discrete_callback(context: &mut EvalCtx, expression: &MathExpr) -> R<Rc<FuncVal>> {
    match &expression.kind {
        MathKind::Name(name) => context.func(name),
        _ => match context.eval(expression)? {
            MathValue::Func(callback) => Some(callback),
            _ => None,
        },
    }
    .ok_or_else(|| MathError::ShapeError {
        expected: "a registered equation orbit callback".into(),
        got: "non-callable".into(),
    })
}

fn equation_usize(value: MathValue, name: &str) -> R<usize> {
    value
        .exact_rational()
        .filter(|value| value.is_integer() && !value.is_negative())
        .and_then(|value| value.to_usize())
        .ok_or_else(|| MathError::ShapeError {
            expected: format!("{name} as a nonnegative exact integer"),
            got: value.type_name().into(),
        })
}

fn equation_integer_list(value: MathValue, name: &str) -> R<Vec<BigInt>> {
    let values = match value {
        MathValue::List(values) | MathValue::Tuple(values) => values,
        other => {
            return Err(MathError::ShapeError {
                expected: format!("{name} as a list or tuple of exact integers"),
                got: other.type_name().into(),
            });
        }
    };
    values
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            value
                .exact_rational()
                .filter(BigRational::is_integer)
                .map(|value| value.to_integer())
                .ok_or_else(|| MathError::ShapeError {
                    expected: format!("{name}[{index}] as an exact integer"),
                    got: value.type_name().into(),
                })
        })
        .collect()
}

fn equation_vector(value: MathValue, name: &str) -> R<Vec<f64>> {
    let values = match value {
        MathValue::Vector(values) => return Ok(values),
        MathValue::List(values) | MathValue::Tuple(values) => values,
        other => {
            return Err(MathError::ShapeError {
                expected: format!("{name} as a dense real vector"),
                got: other.type_name().into(),
            });
        }
    };
    values
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            value.as_f64().ok_or_else(|| MathError::ShapeError {
                expected: format!("{name}[{index}] as a real scalar"),
                got: value.type_name().into(),
            })
        })
        .collect()
}

fn equation_matrix(value: MathValue, name: &str) -> R<Vec<Vec<f64>>> {
    match value {
        MathValue::Matrix { rows, cols, data } if rows.checked_mul(cols) == Some(data.len()) => {
            Ok(data.chunks(cols).map(|row| row.to_vec()).collect())
        }
        MathValue::List(rows) | MathValue::Tuple(rows) => rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| equation_vector(row, &format!("{name}[{index}]")))
            .collect(),
        other => Err(MathError::ShapeError {
            expected: format!("{name} as a dense real matrix"),
            got: other.type_name().into(),
        }),
    }
}

fn integer_list(values: Vec<BigInt>) -> MathValue {
    MathValue::List(
        values
            .into_iter()
            .map(|value| MathValue::exact(BigRational::from_integer(value)))
            .collect(),
    )
}

fn usize_list(values: Vec<usize>) -> MathValue {
    MathValue::List(
        values
            .into_iter()
            .map(|value| MathValue::Int(value as i64))
            .collect(),
    )
}

fn nested_integer_list(rows: Vec<Vec<BigInt>>) -> MathValue {
    MathValue::List(rows.into_iter().map(integer_list).collect())
}

fn nested_usize_list(rows: Vec<Vec<usize>>) -> MathValue {
    MathValue::List(rows.into_iter().map(usize_list).collect())
}

fn matrix_value(rows: Vec<Vec<f64>>) -> MathValue {
    let row_count = rows.len();
    let column_count = rows.first().map_or(0, Vec::len);
    MathValue::Matrix {
        rows: row_count,
        cols: column_count,
        data: rows.into_iter().flatten().collect(),
    }
}

fn discrete_math_error(error: DiscreteError) -> MathError {
    match error {
        DiscreteError::Domain { msg }
        | DiscreteError::Numerical { msg }
        | DiscreteError::Callback { msg } => MathError::DomainError { msg },
        DiscreteError::Shape { msg } => MathError::ShapeError {
            expected: msg,
            got: "invalid discrete input".into(),
        },
        DiscreteError::Resource { msg } => MathError::ResourceLimit { msg },
    }
}

pub fn finite_difference(values: &[BigInt], order: usize) -> Result<Vec<BigInt>, DiscreteError> {
    validate_integer_items("finite_difference", values)?;
    if order >= values.len() {
        return domain("finite_difference order must be smaller than the input length");
    }
    let mut result = values.to_vec();
    for _ in 0..order {
        result = result.windows(2).map(|pair| &pair[1] - &pair[0]).collect();
        validate_exact_values("finite_difference", &result)?;
    }
    Ok(result)
}

pub fn linear_recurrence(
    initial: &[BigInt],
    coefficients: &[BigInt],
    count: usize,
) -> Result<Vec<BigInt>, DiscreteError> {
    validate_integer_items("recurrence initial values", initial)?;
    validate_integer_items("recurrence coefficients", coefficients)?;
    if initial.len() != coefficients.len() || initial.len() > MAX_RECURRENCE_ORDER {
        return shape(format!(
            "recurrence requires matching initial/coefficient lengths in 1..={MAX_RECURRENCE_ORDER}"
        ));
    }
    if count < initial.len() || count > MAX_RECURRENCE_TERMS {
        return resource(format!(
            "recurrence term count must be in {}..={MAX_RECURRENCE_TERMS}",
            initial.len()
        ));
    }
    let work = count
        .checked_sub(initial.len())
        .and_then(|terms| terms.checked_mul(initial.len()))
        .ok_or_else(|| DiscreteError::Resource {
            msg: "recurrence work overflowed".into(),
        })?;
    if work > MAX_GRAPH_WORK {
        return resource(format!("recurrence work {work} exceeds {MAX_GRAPH_WORK}"));
    }
    let mut result = initial.to_vec();
    while result.len() < count {
        let next = coefficients
            .iter()
            .enumerate()
            .fold(BigInt::zero(), |sum, (offset, coefficient)| {
                sum + coefficient * &result[result.len() - 1 - offset]
            });
        validate_exact("recurrence", &next)?;
        result.push(next);
    }
    Ok(result)
}

pub fn combinations(values: &[BigInt], choose: usize) -> Result<Vec<Vec<BigInt>>, DiscreteError> {
    validate_combinatorial_input("combinations", values.len(), choose)?;
    let count = bounded_binomial(values.len(), choose)?;
    if count > MAX_COMBINATORIAL_RESULTS {
        return resource(format!(
            "combination output {count} exceeds {MAX_COMBINATORIAL_RESULTS}"
        ));
    }
    let mut output = Vec::with_capacity(count);
    let mut current = Vec::with_capacity(choose);
    combinations_from(values, choose, 0, &mut current, &mut output);
    Ok(output)
}

fn combinations_from(
    values: &[BigInt],
    choose: usize,
    start: usize,
    current: &mut Vec<BigInt>,
    output: &mut Vec<Vec<BigInt>>,
) {
    if current.len() == choose {
        output.push(current.clone());
        return;
    }
    let remaining = choose - current.len();
    for index in start..=values.len() - remaining {
        current.push(values[index].clone());
        combinations_from(values, choose, index + 1, current, output);
        current.pop();
    }
}

pub fn permutations(values: &[BigInt], length: usize) -> Result<Vec<Vec<BigInt>>, DiscreteError> {
    validate_combinatorial_input("permutations", values.len(), length)?;
    let mut count = 1usize;
    for factor in values.len() - length + 1..=values.len() {
        count = count
            .checked_mul(factor)
            .ok_or_else(|| DiscreteError::Resource {
                msg: "permutation output count overflowed".into(),
            })?;
        if count > MAX_COMBINATORIAL_RESULTS {
            return resource(format!(
                "permutation output exceeds {MAX_COMBINATORIAL_RESULTS}"
            ));
        }
    }
    let mut output = Vec::with_capacity(count);
    let mut current = Vec::with_capacity(length);
    let mut used = vec![false; values.len()];
    permutations_from(values, length, &mut used, &mut current, &mut output);
    Ok(output)
}

fn permutations_from(
    values: &[BigInt],
    length: usize,
    used: &mut [bool],
    current: &mut Vec<BigInt>,
    output: &mut Vec<Vec<BigInt>>,
) {
    if current.len() == length {
        output.push(current.clone());
        return;
    }
    for index in 0..values.len() {
        if used[index] {
            continue;
        }
        used[index] = true;
        current.push(values[index].clone());
        permutations_from(values, length, used, current, output);
        current.pop();
        used[index] = false;
    }
}

pub fn integer_partitions(value: usize) -> Result<Vec<Vec<usize>>, DiscreteError> {
    if value == 0 || value > MAX_COMBINATORIAL_INPUT {
        return domain(format!(
            "integer_partitions value must be in 1..={MAX_COMBINATORIAL_INPUT}"
        ));
    }
    let mut output = Vec::new();
    let mut current = Vec::new();
    partition_from(value, value, &mut current, &mut output)?;
    Ok(output)
}

fn partition_from(
    remaining: usize,
    maximum: usize,
    current: &mut Vec<usize>,
    output: &mut Vec<Vec<usize>>,
) -> Result<(), DiscreteError> {
    if remaining == 0 {
        if output.len() == MAX_COMBINATORIAL_RESULTS {
            return resource(format!(
                "partition output exceeds {MAX_COMBINATORIAL_RESULTS}"
            ));
        }
        output.push(current.clone());
        return Ok(());
    }
    for part in (1..=remaining.min(maximum)).rev() {
        current.push(part);
        partition_from(remaining - part, part, current, output)?;
        current.pop();
    }
    Ok(())
}

pub fn stirling_number(n: usize, k: usize, kind: usize) -> Result<BigInt, DiscreteError> {
    if n > 256 || k > n || !matches!(kind, 1 | 2) {
        return domain("stirling_numbers requires 0 <= k <= n <= 256 and kind 1 or 2");
    }
    let mut row = vec![BigInt::zero(); k + 1];
    row[0] = 1.into();
    for index in 1..=n {
        let upper = index.min(k);
        for subset_count in (1..=upper).rev() {
            let multiplier = if kind == 1 { index - 1 } else { subset_count };
            row[subset_count] =
                &row[subset_count - 1] + BigInt::from(multiplier) * &row[subset_count];
            validate_exact("stirling_numbers", &row[subset_count])?;
        }
        row[0] = BigInt::zero();
    }
    Ok(row[k].clone())
}

pub fn mobius_inversion(values: &[BigInt]) -> Result<Vec<BigInt>, DiscreteError> {
    validate_integer_items("mobius_inversion", values)?;
    let mut result = Vec::with_capacity(values.len());
    for index in 1..=values.len() {
        let mut value = values[index - 1].clone();
        for divisor in 1..index {
            if index % divisor == 0 {
                value -= &result[divisor - 1];
            }
        }
        validate_exact("mobius_inversion", &value)?;
        result.push(value);
    }
    Ok(result)
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShortestPath {
    pub distance: f64,
    pub vertices: Vec<usize>,
}

pub fn shortest_path(
    adjacency: &[Vec<f64>],
    source: usize,
    target: usize,
) -> Result<ShortestPath, DiscreteError> {
    let vertices = validate_square_graph("shortest_path", adjacency, false)?;
    validate_vertex_pair(vertices, source, target)?;
    let mut distances = vec![f64::INFINITY; vertices];
    let mut previous = vec![None; vertices];
    let mut visited = vec![false; vertices];
    distances[source] = 0.0;
    for _ in 0..vertices {
        let current = (0..vertices)
            .filter(|vertex| !visited[*vertex])
            .min_by(|left, right| distances[*left].total_cmp(&distances[*right]));
        let Some(current) = current.filter(|vertex| distances[*vertex].is_finite()) else {
            break;
        };
        if current == target {
            break;
        }
        visited[current] = true;
        for next in 0..vertices {
            let weight = adjacency[current][next];
            if next == current || weight <= 0.0 {
                continue;
            }
            let candidate = distances[current] + weight;
            if !candidate.is_finite() {
                return numerical("shortest_path distance overflowed");
            }
            if candidate < distances[next] {
                distances[next] = candidate;
                previous[next] = Some(current);
            }
        }
    }
    if !distances[target].is_finite() {
        return domain("shortest_path target is unreachable");
    }
    let mut path = vec![target];
    let mut vertex = target;
    while vertex != source {
        vertex = previous[vertex].ok_or_else(|| DiscreteError::Domain {
            msg: "shortest_path predecessor chain is incomplete".into(),
        })?;
        path.push(vertex);
    }
    path.reverse();
    Ok(ShortestPath {
        distance: distances[target],
        vertices: path,
    })
}

pub fn connected_components(adjacency: &[Vec<f64>]) -> Result<Vec<Vec<usize>>, DiscreteError> {
    let vertices = validate_square_graph("connected_components", adjacency, false)?;
    let mut visited = vec![false; vertices];
    let mut components = Vec::new();
    for start in 0..vertices {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        let mut queue = VecDeque::from([start]);
        let mut component = Vec::new();
        while let Some(vertex) = queue.pop_front() {
            component.push(vertex);
            for next in 0..vertices {
                if !visited[next]
                    && (adjacency[vertex][next] > 0.0 || adjacency[next][vertex] > 0.0)
                {
                    visited[next] = true;
                    queue.push_back(next);
                }
            }
        }
        components.push(component);
    }
    Ok(components)
}

pub fn max_flow(capacity: &[Vec<f64>], source: usize, sink: usize) -> Result<f64, DiscreteError> {
    let vertices = validate_square_graph("max_flow", capacity, false)?;
    if vertices > MAX_FLOW_VERTICES {
        return resource(format!(
            "max_flow vertex count {vertices} exceeds {MAX_FLOW_VERTICES}"
        ));
    }
    validate_vertex_pair(vertices, source, sink)?;
    if source == sink {
        return domain("max_flow source and sink must differ");
    }
    let mut residual = capacity.to_vec();
    let mut total = 0.0;
    let mut work = 0usize;
    loop {
        let mut parent = vec![None; vertices];
        parent[source] = Some(source);
        let mut queue = VecDeque::from([source]);
        while let Some(vertex) = queue.pop_front() {
            for next in 0..vertices {
                work = work.checked_add(1).ok_or_else(|| DiscreteError::Resource {
                    msg: "max_flow work overflowed".into(),
                })?;
                if work > MAX_GRAPH_WORK {
                    return resource(format!("max_flow work exceeds {MAX_GRAPH_WORK}"));
                }
                if parent[next].is_none() && residual[vertex][next] > GRAPH_EPSILON {
                    parent[next] = Some(vertex);
                    queue.push_back(next);
                }
            }
        }
        if parent[sink].is_none() {
            break;
        }
        // The augmenting path, sink to source, as (from, to) residual edges.
        let mut path = Vec::new();
        let mut vertex = sink;
        while vertex != source {
            let previous = parent[vertex].ok_or_else(|| DiscreteError::Domain {
                msg: "max_flow augmenting path is incomplete".into(),
            })?;
            path.push((previous, vertex));
            vertex = previous;
        }
        let increment = path.iter().fold(f64::INFINITY, |increment, &(from, to)| {
            increment.min(residual[from][to])
        });
        if !increment.is_finite() || increment <= GRAPH_EPSILON {
            return numerical("max_flow produced an invalid augmenting capacity");
        }
        for (previous, vertex) in path {
            residual[previous][vertex] -= increment;
            residual[vertex][previous] += increment;
            if !residual[vertex][previous].is_finite() {
                return numerical("max_flow residual capacity overflowed");
            }
        }
        total += increment;
        if !total.is_finite() {
            return numerical("max_flow total overflowed");
        }
    }
    Ok(total)
}

pub fn bipartite_matching(adjacency: &[Vec<f64>]) -> Result<Vec<Vec<usize>>, DiscreteError> {
    let (left, right) = validate_rectangular_graph("matching", adjacency)?;
    let mut matched_left = vec![None; right];
    for vertex in 0..left {
        let mut seen = vec![false; right];
        augment_matching(vertex, adjacency, &mut seen, &mut matched_left);
    }
    let mut result = matched_left
        .into_iter()
        .enumerate()
        .filter_map(|(right, left)| left.map(|left| vec![left, right]))
        .collect::<Vec<_>>();
    result.sort_unstable();
    Ok(result)
}

fn augment_matching(
    left: usize,
    adjacency: &[Vec<f64>],
    seen: &mut [bool],
    matched_left: &mut [Option<usize>],
) -> bool {
    for right in 0..matched_left.len() {
        if adjacency[left][right] <= 0.0 || seen[right] {
            continue;
        }
        seen[right] = true;
        if matched_left[right].is_none()
            || augment_matching(matched_left[right].unwrap(), adjacency, seen, matched_left)
        {
            matched_left[right] = Some(left);
            return true;
        }
    }
    false
}

pub fn greedy_coloring(adjacency: &[Vec<f64>]) -> Result<Vec<usize>, DiscreteError> {
    let vertices = validate_square_graph("coloring", adjacency, true)?;
    let mut colors = vec![usize::MAX; vertices];
    let mut unavailable = vec![false; vertices];
    for vertex in 0..vertices {
        unavailable.fill(false);
        for neighbor in 0..vertices {
            if adjacency[vertex][neighbor] > 0.0 && colors[neighbor] != usize::MAX {
                unavailable[colors[neighbor]] = true;
            }
        }
        // Without self loops a vertex has at most `vertices - 1` colored
        // neighbors, so one of the `vertices` slots is always free: the first
        // free color is the length of the leading run of used ones.
        colors[vertex] = unavailable.iter().take_while(|used| **used).count();
    }
    Ok(colors)
}

pub fn graph_laplacian(adjacency: &[Vec<f64>]) -> Result<Vec<Vec<f64>>, DiscreteError> {
    let vertices = validate_square_graph("graph_laplacian", adjacency, true)?;
    let mut result = vec![vec![0.0; vertices]; vertices];
    for row in 0..vertices {
        let degree = adjacency[row].iter().sum::<f64>();
        if !degree.is_finite() {
            return numerical("graph_laplacian degree overflowed");
        }
        for column in 0..vertices {
            result[row][column] = if row == column {
                degree
            } else {
                -adjacency[row][column]
            };
        }
    }
    Ok(result)
}

pub fn orbit<F>(
    mut update: F,
    initial: &[f64],
    steps: usize,
) -> Result<Vec<Vec<f64>>, DiscreteError>
where
    F: FnMut(&[f64]) -> Result<Vec<f64>, DiscreteError>,
{
    if initial.is_empty() || initial.len() > MAX_ORBIT_DIMENSION {
        return shape(format!(
            "orbit state dimension must be in 1..={MAX_ORBIT_DIMENSION}"
        ));
    }
    if steps > MAX_ORBIT_STEPS {
        return resource(format!("orbit steps {steps} exceed {MAX_ORBIT_STEPS}"));
    }
    validate_finite("orbit initial state", initial)?;
    let output_values =
        (steps + 1)
            .checked_mul(initial.len())
            .ok_or_else(|| DiscreteError::Resource {
                msg: "orbit output size overflowed".into(),
            })?;
    if output_values > MAX_DISCRETE_ITEMS * MAX_ORBIT_DIMENSION {
        return resource("orbit output exceeds the bounded value ceiling");
    }
    let mut result = Vec::with_capacity(steps + 1);
    let mut state = initial.to_vec();
    for _ in 0..steps {
        let next = update(&state)?;
        if next.len() != initial.len() {
            return shape("orbit callback must preserve state dimension");
        }
        validate_finite("orbit callback result", &next)?;
        result.push(std::mem::replace(&mut state, next));
    }
    result.push(state);
    Ok(result)
}

fn validate_integer_items(kind: &str, values: &[BigInt]) -> Result<(), DiscreteError> {
    if values.is_empty() || values.len() > MAX_DISCRETE_ITEMS {
        return shape(format!(
            "{kind} requires 1..={MAX_DISCRETE_ITEMS} exact integers"
        ));
    }
    validate_exact_values(kind, values)
}

fn validate_exact_values(kind: &str, values: &[BigInt]) -> Result<(), DiscreteError> {
    for value in values {
        validate_exact(kind, value)?;
    }
    Ok(())
}

fn validate_exact(kind: &str, value: &BigInt) -> Result<(), DiscreteError> {
    if value.bits() > MAX_EXACT_BITS {
        return resource(format!("{kind} exact value exceeds {MAX_EXACT_BITS} bits"));
    }
    Ok(())
}

fn validate_combinatorial_input(
    kind: &str,
    length: usize,
    selected: usize,
) -> Result<(), DiscreteError> {
    if length == 0 || length > MAX_COMBINATORIAL_INPUT || selected > length {
        return domain(format!(
            "{kind} requires 1..={MAX_COMBINATORIAL_INPUT} values and a selected size no larger than the input"
        ));
    }
    Ok(())
}

fn bounded_binomial(n: usize, k: usize) -> Result<usize, DiscreteError> {
    let k = k.min(n - k);
    let mut result = 1usize;
    for index in 0..k {
        result = result
            .checked_mul(n - index)
            .and_then(|value| value.checked_div(index + 1))
            .ok_or_else(|| DiscreteError::Resource {
                msg: "combination output count overflowed".into(),
            })?;
        if result > MAX_COMBINATORIAL_RESULTS {
            break;
        }
    }
    Ok(result)
}

fn validate_square_graph(
    kind: &str,
    matrix: &[Vec<f64>],
    undirected: bool,
) -> Result<usize, DiscreteError> {
    let (rows, columns) = validate_rectangular_graph(kind, matrix)?;
    if rows != columns {
        return shape(format!("{kind} requires a square matrix"));
    }
    if undirected {
        for row in 0..rows {
            if matrix[row][row].abs() > GRAPH_EPSILON {
                return domain(format!("{kind} does not accept self loops"));
            }
            for column in row + 1..rows {
                let scale = 1.0 + matrix[row][column].abs() + matrix[column][row].abs();
                if (matrix[row][column] - matrix[column][row]).abs() > GRAPH_EPSILON * scale {
                    return domain(format!("{kind} requires symmetric adjacency"));
                }
            }
        }
    }
    Ok(rows)
}

fn validate_rectangular_graph(
    kind: &str,
    matrix: &[Vec<f64>],
) -> Result<(usize, usize), DiscreteError> {
    let columns = matrix.first().map_or(0, Vec::len);
    if matrix.is_empty()
        || columns == 0
        || matrix.len() > MAX_GRAPH_VERTICES
        || columns > MAX_GRAPH_VERTICES
    {
        return shape(format!(
            "{kind} matrix dimensions must be in 1..={MAX_GRAPH_VERTICES}"
        ));
    }
    for row in matrix {
        if row.len() != columns {
            return shape(format!("{kind} requires a rectangular matrix"));
        }
        for value in row {
            if !value.is_finite() || *value < 0.0 {
                return domain(format!(
                    "{kind} adjacency weights must be finite and nonnegative"
                ));
            }
        }
    }
    Ok((matrix.len(), columns))
}

fn validate_vertex_pair(
    vertices: usize,
    source: usize,
    target: usize,
) -> Result<(), DiscreteError> {
    if source >= vertices || target >= vertices {
        return domain(format!(
            "graph vertex indices must be smaller than {vertices}"
        ));
    }
    Ok(())
}

fn validate_finite(kind: &str, values: &[f64]) -> Result<(), DiscreteError> {
    if values.iter().any(|value| !value.is_finite()) {
        return domain(format!("{kind} values must be finite"));
    }
    Ok(())
}

fn domain<T>(msg: impl Into<String>) -> Result<T, DiscreteError> {
    Err(DiscreteError::Domain { msg: msg.into() })
}

fn shape<T>(msg: impl Into<String>) -> Result<T, DiscreteError> {
    Err(DiscreteError::Shape { msg: msg.into() })
}

fn resource<T>(msg: impl Into<String>) -> Result<T, DiscreteError> {
    Err(DiscreteError::Resource { msg: msg.into() })
}

fn numerical<T>(msg: impl Into<String>) -> Result<T, DiscreteError> {
    Err(DiscreteError::Numerical { msg: msg.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(values: &[i64]) -> Vec<BigInt> {
        values.iter().copied().map(BigInt::from).collect()
    }

    #[test]
    fn exact_combinatorics_are_canonical() {
        assert_eq!(
            finite_difference(&ints(&[1, 4, 9, 16]), 2).unwrap(),
            ints(&[2, 2])
        );
        assert_eq!(
            linear_recurrence(&ints(&[0, 1]), &ints(&[1, 1]), 8).unwrap(),
            ints(&[0, 1, 1, 2, 3, 5, 8, 13])
        );
        assert_eq!(combinations(&ints(&[1, 2, 3]), 2).unwrap().len(), 3);
        assert_eq!(permutations(&ints(&[1, 2, 3]), 2).unwrap().len(), 6);
        assert_eq!(integer_partitions(5).unwrap().len(), 7);
        assert_eq!(stirling_number(5, 2, 2).unwrap(), BigInt::from(15));
        assert_eq!(
            mobius_inversion(&ints(&[1, 3, 4, 7])).unwrap(),
            ints(&[1, 2, 3, 4])
        );
    }

    #[test]
    fn graph_algorithms_return_bounded_deterministic_results() {
        let directed = vec![
            vec![0.0, 2.0, 5.0, 0.0],
            vec![0.0, 0.0, 1.0, 4.0],
            vec![0.0, 0.0, 0.0, 1.0],
            vec![0.0, 0.0, 0.0, 0.0],
        ];
        assert_eq!(
            shortest_path(&directed, 0, 3).unwrap(),
            ShortestPath {
                distance: 4.0,
                vertices: vec![0, 1, 2, 3]
            }
        );
        let undirected = vec![
            vec![0.0, 1.0, 0.0, 0.0],
            vec![1.0, 0.0, 0.0, 0.0],
            vec![0.0, 0.0, 0.0, 1.0],
            vec![0.0, 0.0, 1.0, 0.0],
        ];
        assert_eq!(
            connected_components(&undirected).unwrap(),
            vec![vec![0, 1], vec![2, 3]]
        );
        assert_eq!(greedy_coloring(&undirected).unwrap(), vec![0, 1, 0, 1]);
        assert_eq!(
            graph_laplacian(&undirected).unwrap()[0],
            vec![1.0, -1.0, -0.0, -0.0]
        );
    }

    #[test]
    fn flow_matching_and_orbit_are_explicit() {
        let capacity = vec![
            vec![0.0, 3.0, 2.0, 0.0],
            vec![0.0, 0.0, 1.0, 2.0],
            vec![0.0, 0.0, 0.0, 3.0],
            vec![0.0, 0.0, 0.0, 0.0],
        ];
        assert_eq!(max_flow(&capacity, 0, 3).unwrap(), 5.0);
        let bipartite = vec![vec![1.0, 1.0, 0.0], vec![0.0, 1.0, 1.0]];
        assert_eq!(bipartite_matching(&bipartite).unwrap().len(), 2);
        let values = orbit(|state| Ok(vec![0.5 * state[0] + 1.0]), &[0.0], 3).unwrap();
        assert_eq!(values, vec![vec![0.0], vec![1.0], vec![1.5], vec![1.75]]);
    }

    #[test]
    fn limits_and_invalid_graphs_fail_typed() {
        assert!(matches!(
            permutations(&ints(&(0..20).collect::<Vec<_>>()), 20),
            Err(DiscreteError::Resource { .. })
        ));
        assert!(matches!(
            shortest_path(&[vec![0.0, -1.0], vec![0.0, 0.0]], 0, 1),
            Err(DiscreteError::Domain { .. })
        ));
        assert!(matches!(
            graph_laplacian(&[vec![0.0, 1.0], vec![0.0, 0.0]]),
            Err(DiscreteError::Domain { .. })
        ));
        assert!(matches!(
            orbit(|_| Ok(vec![1.0, 2.0]), &[0.0], 1),
            Err(DiscreteError::Shape { .. })
        ));
    }
}
