//! Bounded dense-real geometry, field, and sphere-manifold kernels.
//!
//! The public slice is deliberately finite: Euclidean vectors up to 64 coordinates,
//! two-dimensional convex hulls, simplices up to dimension 16, central-difference
//! fields, and round spheres. Every kernel rejects non-finite inputs and preflights
//! its work before allocating or invoking a callback.

use std::fmt;
use std::rc::Rc;

use num_traits::{Signed, ToPrimitive};
use sema_core::math_ast::{MathExpr, MathKind};

use crate::eval::{EvalCtx, R};
use crate::value::{FuncVal, MathError, MathValue};

pub const MAX_GEOMETRY_DIMENSION: usize = 64;
pub const MAX_GEOMETRY_POINTS: usize = 4_096;
pub const MAX_FIELD_EVALUATIONS: usize = 1_024;
pub const MAX_SIMPLEX_DIMENSION: usize = 16;
const GEOMETRY_EPS: f64 = 1e-12;

#[derive(Debug, Clone, PartialEq)]
pub enum GeometryError {
    Domain { msg: String },
    Shape { msg: String },
    Resource { msg: String },
    Numerical { msg: String },
    Callback { msg: String },
}

impl fmt::Display for GeometryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, msg) = match self {
            Self::Domain { msg } => ("DomainError", msg),
            Self::Shape { msg } => ("ShapeError", msg),
            Self::Resource { msg } => ("ResourceLimit", msg),
            Self::Numerical { msg } => ("NumericalFailure", msg),
            Self::Callback { msg } => ("CallbackError", msg),
        };
        write!(formatter, "{kind}: {msg}")
    }
}

impl std::error::Error for GeometryError {}
impl EvalCtx {
    pub(crate) fn kernel_geometry(&mut self, name: &str, args: &[MathExpr]) -> R<MathValue> {
        let expected = match name {
            "distance" | "d" | "angle" => 2,
            "geodesic" => 4,
            "coordinate_transform" => 3,
            "field.gradient" | "divergence" | "div" | "curl" | "laplacian" => 3,
            "convex_hull" | "conv" | "affine_hull" | "aff" | "volume" | "vol" => 1,
            "sphere.project" => 2,
            "sphere.tangent" | "sphere.exp" | "sphere.log" | "sphere.distance" => 3,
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
        if matches!(
            name,
            "field.gradient" | "divergence" | "div" | "curl" | "laplacian"
        ) {
            return self.kernel_field(name, args);
        }
        let values = self.eval_all(args)?;
        let result = match name {
            "distance" | "d" => MathValue::Num(
                distance(
                    &equation_vector(values[0].clone(), "left point")?,
                    &equation_vector(values[1].clone(), "right point")?,
                )
                .map_err(math_error)?,
            ),
            "angle" => MathValue::Num(
                angle(
                    &equation_vector(values[0].clone(), "left vector")?,
                    &equation_vector(values[1].clone(), "right vector")?,
                )
                .map_err(math_error)?,
            ),
            "geodesic" => matrix_value(
                sphere_geodesic(
                    &equation_vector(values[0].clone(), "start point")?,
                    &equation_vector(values[1].clone(), "target point")?,
                    equation_scalar(values[2].clone(), "sphere radius")?,
                    equation_usize(values[3].clone(), "segment count")?,
                )
                .map_err(math_error)?,
            ),
            "coordinate_transform" => MathValue::Vector(
                coordinate_transform(
                    &equation_matrix(values[0].clone(), "coordinate matrix")?,
                    &equation_vector(values[1].clone(), "point")?,
                    &equation_vector(values[2].clone(), "offset")?,
                )
                .map_err(math_error)?,
            ),
            "convex_hull" | "conv" => matrix_value(
                convex_hull_2d(&equation_matrix(values[0].clone(), "points")?)
                    .map_err(math_error)?,
            ),
            "affine_hull" | "aff" => matrix_value(
                affine_hull(&equation_matrix(values[0].clone(), "points")?).map_err(math_error)?,
            ),
            "volume" | "vol" => MathValue::Num(
                simplex_volume(&equation_matrix(values[0].clone(), "simplex vertices")?)
                    .map_err(math_error)?,
            ),
            "sphere.project" => MathValue::Vector(
                sphere_project(
                    &equation_vector(values[0].clone(), "point")?,
                    equation_scalar(values[1].clone(), "sphere radius")?,
                )
                .map_err(math_error)?,
            ),
            "sphere.tangent" => MathValue::Vector(
                sphere_tangent(
                    &equation_vector(values[0].clone(), "point")?,
                    &equation_vector(values[1].clone(), "vector")?,
                    equation_scalar(values[2].clone(), "sphere radius")?,
                )
                .map_err(math_error)?,
            ),
            "sphere.exp" => MathValue::Vector(
                sphere_exp(
                    &equation_vector(values[0].clone(), "point")?,
                    &equation_vector(values[1].clone(), "tangent")?,
                    equation_scalar(values[2].clone(), "sphere radius")?,
                )
                .map_err(math_error)?,
            ),
            "sphere.log" => MathValue::Vector(
                sphere_log(
                    &equation_vector(values[0].clone(), "point")?,
                    &equation_vector(values[1].clone(), "target")?,
                    equation_scalar(values[2].clone(), "sphere radius")?,
                )
                .map_err(math_error)?,
            ),
            "sphere.distance" => MathValue::Num(
                sphere_distance(
                    &equation_vector(values[0].clone(), "point")?,
                    &equation_vector(values[1].clone(), "target")?,
                    equation_scalar(values[2].clone(), "sphere radius")?,
                )
                .map_err(math_error)?,
            ),
            _ => unreachable!("geometry name was validated"),
        };
        Ok(result)
    }

    fn kernel_field(&mut self, name: &str, args: &[MathExpr]) -> R<MathValue> {
        let callback = geometry_callback(self, &args[0])?;
        if callback.params.len() != 1 {
            return Err(MathError::ShapeError {
                expected: "a field callback with exactly one point argument".into(),
                got: format!("{} callback arguments", callback.params.len()),
            });
        }
        let point = equation_vector(self.eval(&args[1])?, "field point")?;
        let step = equation_scalar(self.eval(&args[2])?, "finite-difference step")?;
        let mut callback_error = None;
        let result = match name {
            "field.gradient" => {
                let value = gradient(
                    |sample| {
                        scalar_callback(self, &callback, sample).map_err(|error| {
                            callback_error = Some(error);
                            GeometryError::Callback {
                                msg: "gradient callback failed".into(),
                            }
                        })
                    },
                    &point,
                    step,
                );
                value.map(MathValue::Vector)
            }
            "laplacian" => {
                let value = laplacian(
                    |sample| {
                        scalar_callback(self, &callback, sample).map_err(|error| {
                            callback_error = Some(error);
                            GeometryError::Callback {
                                msg: "laplacian callback failed".into(),
                            }
                        })
                    },
                    &point,
                    step,
                );
                value.map(MathValue::Num)
            }
            "divergence" | "div" => {
                let value = divergence(
                    |sample| {
                        vector_callback(self, &callback, sample).map_err(|error| {
                            callback_error = Some(error);
                            GeometryError::Callback {
                                msg: "divergence callback failed".into(),
                            }
                        })
                    },
                    &point,
                    step,
                );
                value.map(MathValue::Num)
            }
            "curl" => {
                let value = curl(
                    |sample| {
                        vector_callback(self, &callback, sample).map_err(|error| {
                            callback_error = Some(error);
                            GeometryError::Callback {
                                msg: "curl callback failed".into(),
                            }
                        })
                    },
                    &point,
                    step,
                );
                value.map(MathValue::Vector)
            }
            _ => unreachable!("field name was validated"),
        };
        if let Some(error) = callback_error {
            return Err(error);
        }
        result.map_err(math_error)
    }
}

pub(crate) fn is_geometry_builtin(name: &str) -> bool {
    matches!(
        name,
        "distance"
            | "d"
            | "angle"
            | "geodesic"
            | "coordinate_transform"
            | "field.gradient"
            | "divergence"
            | "div"
            | "curl"
            | "laplacian"
            | "convex_hull"
            | "conv"
            | "affine_hull"
            | "aff"
            | "volume"
            | "vol"
            | "sphere.project"
            | "sphere.tangent"
            | "sphere.exp"
            | "sphere.log"
            | "sphere.distance"
    )
}

fn geometry_callback(context: &mut EvalCtx, expression: &MathExpr) -> R<Rc<FuncVal>> {
    match &expression.kind {
        MathKind::Name(name) => context.funcs.get(name).cloned(),
        _ => match context.eval(expression)? {
            MathValue::Func(callback) => Some(callback),
            _ => None,
        },
    }
    .ok_or_else(|| MathError::ShapeError {
        expected: "a registered equation field callback".into(),
        got: "non-callable".into(),
    })
}

fn scalar_callback(context: &mut EvalCtx, callback: &Rc<FuncVal>, point: &[f64]) -> R<f64> {
    equation_scalar(
        context.apply(callback, vec![MathValue::Vector(point.to_vec())])?,
        "field callback result",
    )
}

fn vector_callback(context: &mut EvalCtx, callback: &Rc<FuncVal>, point: &[f64]) -> R<Vec<f64>> {
    equation_vector(
        context.apply(callback, vec![MathValue::Vector(point.to_vec())])?,
        "field callback result",
    )
}

fn equation_scalar(value: MathValue, name: &str) -> R<f64> {
    match value {
        MathValue::Int(value) => Ok(value as f64),
        MathValue::Exact(value) => Ok(crate::symbolic::rational_to_f64(&value)),
        MathValue::Num(value) => Ok(value),
        other => Err(MathError::ShapeError {
            expected: format!("{name} as a real scalar"),
            got: other.type_name().into(),
        }),
    }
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

fn equation_vector(value: MathValue, name: &str) -> R<Vec<f64>> {
    match value {
        MathValue::Vector(values) => Ok(values),
        MathValue::List(values) | MathValue::Tuple(values) => values
            .into_iter()
            .enumerate()
            .map(|(index, value)| equation_scalar(value, &format!("{name}[{index}]")))
            .collect(),
        other => Err(MathError::ShapeError {
            expected: format!("{name} as a dense real vector"),
            got: other.type_name().into(),
        }),
    }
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

fn matrix_value(rows: Vec<Vec<f64>>) -> MathValue {
    let row_count = rows.len();
    let column_count = rows.first().map_or(0, Vec::len);
    MathValue::Matrix {
        rows: row_count,
        cols: column_count,
        data: rows.into_iter().flatten().collect(),
    }
}

fn math_error(error: GeometryError) -> MathError {
    match error {
        GeometryError::Domain { msg } | GeometryError::Callback { msg } => {
            MathError::DomainError { msg }
        }
        GeometryError::Shape { msg } => MathError::ShapeError {
            expected: msg,
            got: "invalid geometry input".into(),
        },
        GeometryError::Resource { msg } => MathError::ResourceLimit { msg },
        GeometryError::Numerical { msg } => MathError::DomainError { msg },
    }
}

pub fn distance(left: &[f64], right: &[f64]) -> Result<f64, GeometryError> {
    validate_pair("distance", left, right)?;
    let value = left
        .iter()
        .zip(right)
        .map(|(left, right)| (left - right).powi(2))
        .sum::<f64>()
        .sqrt();
    finite_result("distance", value)
}

pub fn angle(left: &[f64], right: &[f64]) -> Result<f64, GeometryError> {
    validate_pair("angle", left, right)?;
    let left_norm = norm(left);
    let right_norm = norm(right);
    if left_norm <= GEOMETRY_EPS || right_norm <= GEOMETRY_EPS {
        return domain("angle is undefined for a zero vector");
    }
    let cosine = dot(left, right) / (left_norm * right_norm);
    finite_result("angle", cosine.clamp(-1.0, 1.0).acos())
}

pub fn coordinate_transform(
    matrix: &[Vec<f64>],
    point: &[f64],
    offset: &[f64],
) -> Result<Vec<f64>, GeometryError> {
    validate_vector("coordinate_transform point", point)?;
    if matrix.is_empty() || matrix.len() > MAX_GEOMETRY_DIMENSION {
        return shape(format!(
            "coordinate_transform requires 1..={MAX_GEOMETRY_DIMENSION} matrix rows"
        ));
    }
    if offset.len() != matrix.len() {
        return shape("coordinate_transform offset length must equal matrix rows");
    }
    validate_finite("coordinate_transform offset", offset)?;
    let mut transformed = Vec::with_capacity(matrix.len());
    for row in matrix {
        if row.len() != point.len() {
            return shape("coordinate_transform matrix columns must equal point dimension");
        }
        validate_finite("coordinate_transform matrix", row)?;
        transformed.push(dot(row, point));
    }
    for (value, offset) in transformed.iter_mut().zip(offset) {
        *value += offset;
    }
    validate_finite("coordinate_transform result", &transformed)?;
    Ok(transformed)
}

pub fn gradient<F>(mut field: F, point: &[f64], step: f64) -> Result<Vec<f64>, GeometryError>
where
    F: FnMut(&[f64]) -> Result<f64, GeometryError>,
{
    validate_field_input("gradient", point, step, point.len() * 2)?;
    let mut result = Vec::with_capacity(point.len());
    let mut sample = point.to_vec();
    for coordinate in 0..point.len() {
        sample[coordinate] = point[coordinate] + step;
        let upper = field(&sample)?;
        sample[coordinate] = point[coordinate] - step;
        let lower = field(&sample)?;
        sample[coordinate] = point[coordinate];
        result.push(
            (finite_callback("gradient", upper)? - finite_callback("gradient", lower)?)
                / (2.0 * step),
        );
    }
    validate_finite("gradient result", &result)?;
    Ok(result)
}

pub fn divergence<F>(mut field: F, point: &[f64], step: f64) -> Result<f64, GeometryError>
where
    F: FnMut(&[f64]) -> Result<Vec<f64>, GeometryError>,
{
    validate_field_input("divergence", point, step, point.len() * 2)?;
    let mut sample = point.to_vec();
    let mut result = 0.0;
    for coordinate in 0..point.len() {
        sample[coordinate] = point[coordinate] + step;
        let upper = field(&sample)?;
        sample[coordinate] = point[coordinate] - step;
        let lower = field(&sample)?;
        sample[coordinate] = point[coordinate];
        validate_field_output("divergence", &upper, point.len())?;
        validate_field_output("divergence", &lower, point.len())?;
        result += (upper[coordinate] - lower[coordinate]) / (2.0 * step);
    }
    finite_result("divergence", result)
}

pub fn curl<F>(mut field: F, point: &[f64], step: f64) -> Result<Vec<f64>, GeometryError>
where
    F: FnMut(&[f64]) -> Result<Vec<f64>, GeometryError>,
{
    validate_field_input("curl", point, step, 6)?;
    if point.len() != 3 {
        return shape("curl requires a three-dimensional point");
    }
    let mut derivative = [[0.0; 3]; 3];
    let mut sample = point.to_vec();
    for coordinate in 0..3 {
        sample[coordinate] = point[coordinate] + step;
        let upper = field(&sample)?;
        sample[coordinate] = point[coordinate] - step;
        let lower = field(&sample)?;
        sample[coordinate] = point[coordinate];
        validate_field_output("curl", &upper, 3)?;
        validate_field_output("curl", &lower, 3)?;
        for component in 0..3 {
            derivative[component][coordinate] =
                (upper[component] - lower[component]) / (2.0 * step);
        }
    }
    let result = vec![
        derivative[2][1] - derivative[1][2],
        derivative[0][2] - derivative[2][0],
        derivative[1][0] - derivative[0][1],
    ];
    validate_finite("curl result", &result)?;
    Ok(result)
}

pub fn laplacian<F>(mut field: F, point: &[f64], step: f64) -> Result<f64, GeometryError>
where
    F: FnMut(&[f64]) -> Result<f64, GeometryError>,
{
    validate_field_input("laplacian", point, step, point.len() * 2 + 1)?;
    let center = finite_callback("laplacian", field(point)?)?;
    let mut sample = point.to_vec();
    let mut result = 0.0;
    for coordinate in 0..point.len() {
        sample[coordinate] = point[coordinate] + step;
        let upper = finite_callback("laplacian", field(&sample)?)?;
        sample[coordinate] = point[coordinate] - step;
        let lower = finite_callback("laplacian", field(&sample)?)?;
        sample[coordinate] = point[coordinate];
        result += (upper - 2.0 * center + lower) / step.powi(2);
    }
    finite_result("laplacian", result)
}

pub fn convex_hull_2d(points: &[Vec<f64>]) -> Result<Vec<Vec<f64>>, GeometryError> {
    validate_points("convex_hull", points, Some(2))?;
    let mut points = points.to_vec();
    points.sort_by(|left, right| {
        left[0]
            .total_cmp(&right[0])
            .then_with(|| left[1].total_cmp(&right[1]))
    });
    points.dedup();
    if points.len() <= 2 {
        return Ok(points);
    }
    let mut lower = Vec::<Vec<f64>>::with_capacity(points.len());
    for point in &points {
        while lower.len() >= 2
            && cross_2d(&lower[lower.len() - 2], &lower[lower.len() - 1], point) <= 0.0
        {
            lower.pop();
        }
        lower.push(point.clone());
    }
    let mut upper = Vec::<Vec<f64>>::with_capacity(points.len());
    for point in points.iter().rev() {
        while upper.len() >= 2
            && cross_2d(&upper[upper.len() - 2], &upper[upper.len() - 1], point) <= 0.0
        {
            upper.pop();
        }
        upper.push(point.clone());
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    Ok(lower)
}

/// Returns an origin followed by a deterministic orthonormal affine basis.
pub fn affine_hull(points: &[Vec<f64>]) -> Result<Vec<Vec<f64>>, GeometryError> {
    let dimension = validate_points("affine_hull", points, None)?;
    let origin = points[0].clone();
    let mut basis: Vec<Vec<f64>> = Vec::new();
    for point in &points[1..] {
        let mut candidate = point
            .iter()
            .zip(&origin)
            .map(|(value, origin)| value - origin)
            .collect::<Vec<_>>();
        for vector in &basis {
            let projection = dot(&candidate, vector);
            for (value, basis_value) in candidate.iter_mut().zip(vector) {
                *value -= projection * basis_value;
            }
        }
        let length = norm(&candidate);
        if length > GEOMETRY_EPS * (1.0 + norm(point) + norm(&origin)) {
            for value in &mut candidate {
                *value /= length;
            }
            basis.push(candidate);
            if basis.len() == dimension {
                break;
            }
        }
    }
    let mut result = Vec::with_capacity(basis.len() + 1);
    result.push(origin);
    result.extend(basis);
    Ok(result)
}

pub fn simplex_volume(vertices: &[Vec<f64>]) -> Result<f64, GeometryError> {
    let dimension = validate_points("volume", vertices, None)?;
    if dimension > MAX_SIMPLEX_DIMENSION {
        return resource(format!(
            "volume dimension {dimension} exceeds {MAX_SIMPLEX_DIMENSION}"
        ));
    }
    if vertices.len() != dimension + 1 {
        return shape("volume requires exactly dimension + 1 simplex vertices");
    }
    let origin = &vertices[0];
    let mut matrix = (1..vertices.len())
        .map(|column| {
            (0..dimension)
                .map(|row| vertices[column][row] - origin[row])
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let determinant = determinant(&mut matrix).abs();
    let factorial = (1..=dimension).fold(1.0, |value, factor| value * factor as f64);
    finite_result("volume", determinant / factorial)
}

pub fn sphere_project(point: &[f64], radius: f64) -> Result<Vec<f64>, GeometryError> {
    validate_sphere_input("sphere_project", point, radius)?;
    let length = norm(point);
    if length <= GEOMETRY_EPS {
        return domain("sphere_project cannot project the zero vector");
    }
    Ok(point.iter().map(|value| radius * value / length).collect())
}

pub fn sphere_tangent(
    point: &[f64],
    vector: &[f64],
    radius: f64,
) -> Result<Vec<f64>, GeometryError> {
    validate_pair("sphere_tangent", point, vector)?;
    validate_sphere_point("sphere_tangent", point, radius)?;
    let radial = dot(point, vector) / radius.powi(2);
    let result = point
        .iter()
        .zip(vector)
        .map(|(point, vector)| vector - radial * point)
        .collect::<Vec<_>>();
    validate_finite("sphere_tangent result", &result)?;
    Ok(result)
}

pub fn sphere_exp(point: &[f64], tangent: &[f64], radius: f64) -> Result<Vec<f64>, GeometryError> {
    validate_pair("sphere_exp", point, tangent)?;
    validate_sphere_point("sphere_exp", point, radius)?;
    let tangent = sphere_tangent(point, tangent, radius)?;
    let length = norm(&tangent);
    if length <= GEOMETRY_EPS {
        return Ok(point.to_vec());
    }
    let angle = length / radius;
    let result = point
        .iter()
        .zip(&tangent)
        .map(|(point, tangent)| angle.cos() * point + radius * angle.sin() * tangent / length)
        .collect::<Vec<_>>();
    validate_finite("sphere_exp result", &result)?;
    Ok(result)
}

pub fn sphere_log(point: &[f64], target: &[f64], radius: f64) -> Result<Vec<f64>, GeometryError> {
    validate_pair("sphere_log", point, target)?;
    validate_sphere_point("sphere_log point", point, radius)?;
    validate_sphere_point("sphere_log target", target, radius)?;
    let cosine = (dot(point, target) / radius.powi(2)).clamp(-1.0, 1.0);
    let angle = cosine.acos();
    if angle <= GEOMETRY_EPS {
        return Ok(vec![0.0; point.len()]);
    }
    let sine = angle.sin();
    if sine.abs() <= GEOMETRY_EPS {
        return domain("sphere_log is ambiguous for antipodal points");
    }
    let result = point
        .iter()
        .zip(target)
        .map(|(point, target)| angle * (target - cosine * point) / sine)
        .collect::<Vec<_>>();
    validate_finite("sphere_log result", &result)?;
    Ok(result)
}

pub fn sphere_distance(point: &[f64], target: &[f64], radius: f64) -> Result<f64, GeometryError> {
    validate_pair("sphere_distance", point, target)?;
    validate_sphere_point("sphere_distance point", point, radius)?;
    validate_sphere_point("sphere_distance target", target, radius)?;
    finite_result(
        "sphere_distance",
        radius
            * (dot(point, target) / radius.powi(2))
                .clamp(-1.0, 1.0)
                .acos(),
    )
}

pub fn sphere_geodesic(
    point: &[f64],
    target: &[f64],
    radius: f64,
    segments: usize,
) -> Result<Vec<Vec<f64>>, GeometryError> {
    if segments == 0 || segments >= MAX_GEOMETRY_POINTS {
        return resource(format!(
            "sphere_geodesic segments must be in 1..={}",
            MAX_GEOMETRY_POINTS - 1
        ));
    }
    let tangent = sphere_log(point, target, radius)?;
    (0..=segments)
        .map(|index| {
            let fraction = index as f64 / segments as f64;
            let scaled = tangent
                .iter()
                .map(|value| fraction * value)
                .collect::<Vec<_>>();
            sphere_exp(point, &scaled, radius)
        })
        .collect()
}

fn validate_pair(kind: &str, left: &[f64], right: &[f64]) -> Result<(), GeometryError> {
    validate_vector(kind, left)?;
    if left.len() != right.len() {
        return shape(format!("{kind} vector dimensions must match"));
    }
    validate_finite(kind, right)
}

fn validate_vector(kind: &str, vector: &[f64]) -> Result<(), GeometryError> {
    if vector.is_empty() || vector.len() > MAX_GEOMETRY_DIMENSION {
        return shape(format!(
            "{kind} dimension must be in 1..={MAX_GEOMETRY_DIMENSION}"
        ));
    }
    validate_finite(kind, vector)
}

fn validate_points(
    kind: &str,
    points: &[Vec<f64>],
    required_dimension: Option<usize>,
) -> Result<usize, GeometryError> {
    if points.is_empty() || points.len() > MAX_GEOMETRY_POINTS {
        return resource(format!(
            "{kind} point count must be in 1..={MAX_GEOMETRY_POINTS}"
        ));
    }
    let dimension = points[0].len();
    validate_vector(kind, &points[0])?;
    if required_dimension.is_some_and(|required| required != dimension) {
        return shape(format!(
            "{kind} requires {required_dimension:?}-dimensional points"
        ));
    }
    for point in &points[1..] {
        if point.len() != dimension {
            return shape(format!("{kind} point dimensions must match"));
        }
        validate_finite(kind, point)?;
    }
    Ok(dimension)
}

fn validate_field_input(
    kind: &str,
    point: &[f64],
    step: f64,
    evaluations: usize,
) -> Result<(), GeometryError> {
    validate_vector(kind, point)?;
    if !step.is_finite() || step <= 0.0 {
        return domain(format!("{kind} step must be finite and positive"));
    }
    if evaluations > MAX_FIELD_EVALUATIONS {
        return resource(format!(
            "{kind} requires {evaluations} evaluations, exceeding {MAX_FIELD_EVALUATIONS}"
        ));
    }
    Ok(())
}

fn validate_field_output(kind: &str, value: &[f64], dimension: usize) -> Result<(), GeometryError> {
    if value.len() != dimension {
        return shape(format!(
            "{kind} callback output dimension must match its point"
        ));
    }
    validate_finite(&format!("{kind} callback"), value)
}

fn validate_sphere_input(kind: &str, point: &[f64], radius: f64) -> Result<(), GeometryError> {
    validate_vector(kind, point)?;
    if !radius.is_finite() || radius <= 0.0 {
        return domain(format!("{kind} radius must be finite and positive"));
    }
    Ok(())
}

fn validate_sphere_point(kind: &str, point: &[f64], radius: f64) -> Result<(), GeometryError> {
    validate_sphere_input(kind, point, radius)?;
    if (norm(point) - radius).abs() > 1e-9 * (1.0 + radius) {
        return domain(format!(
            "{kind} point must lie on the radius-{radius} sphere"
        ));
    }
    Ok(())
}

fn finite_callback(kind: &str, value: f64) -> Result<f64, GeometryError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(GeometryError::Callback {
            msg: format!("{kind} callback returned a non-finite value"),
        })
    }
}

fn validate_finite(kind: &str, values: &[f64]) -> Result<(), GeometryError> {
    if values.iter().all(|value| value.is_finite()) {
        Ok(())
    } else {
        domain(format!("{kind} values must be finite"))
    }
}

fn finite_result(kind: &str, value: f64) -> Result<f64, GeometryError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(GeometryError::Numerical {
            msg: format!("{kind} produced a non-finite result"),
        })
    }
}

fn dot(left: &[f64], right: &[f64]) -> f64 {
    left.iter()
        .zip(right)
        .map(|(left, right)| left * right)
        .sum()
}

fn norm(vector: &[f64]) -> f64 {
    dot(vector, vector).sqrt()
}

fn cross_2d(origin: &[f64], left: &[f64], right: &[f64]) -> f64 {
    (left[0] - origin[0]) * (right[1] - origin[1]) - (left[1] - origin[1]) * (right[0] - origin[0])
}

fn determinant(matrix: &mut [Vec<f64>]) -> f64 {
    let mut determinant = 1.0;
    for column in 0..matrix.len() {
        let pivot = (column..matrix.len())
            .max_by(|left, right| {
                matrix[*left][column]
                    .abs()
                    .total_cmp(&matrix[*right][column].abs())
            })
            .unwrap();
        if matrix[pivot][column].abs() <= GEOMETRY_EPS {
            return 0.0;
        }
        if pivot != column {
            matrix.swap(pivot, column);
            determinant = -determinant;
        }
        let pivot_value = matrix[column][column];
        determinant *= pivot_value;
        for row in column + 1..matrix.len() {
            let factor = matrix[row][column] / pivot_value;
            for entry in column + 1..matrix.len() {
                matrix[row][entry] -= factor * matrix[column][entry];
            }
        }
    }
    determinant
}

fn domain<T>(msg: impl Into<String>) -> Result<T, GeometryError> {
    Err(GeometryError::Domain { msg: msg.into() })
}

fn shape<T>(msg: impl Into<String>) -> Result<T, GeometryError> {
    Err(GeometryError::Shape { msg: msg.into() })
}

fn resource<T>(msg: impl Into<String>) -> Result<T, GeometryError> {
    Err(GeometryError::Resource { msg: msg.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn euclidean_affine_and_simplex_geometry_is_bounded() {
        assert!((distance(&[0.0, 0.0], &[3.0, 4.0]).unwrap() - 5.0).abs() < 1e-12);
        assert!(
            (angle(&[1.0, 0.0], &[0.0, 1.0]).unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-12
        );
        assert_eq!(
            coordinate_transform(
                &[vec![0.0, -1.0], vec![1.0, 0.0]],
                &[2.0, 3.0],
                &[1.0, -1.0]
            )
            .unwrap(),
            vec![-2.0, 1.0]
        );
        let hull = convex_hull_2d(&[
            vec![0.0, 0.0],
            vec![1.0, 0.0],
            vec![1.0, 1.0],
            vec![0.0, 1.0],
            vec![0.5, 0.5],
        ])
        .unwrap();
        assert_eq!(hull.len(), 4);
        assert_eq!(
            affine_hull(&[
                vec![1.0, 2.0, 3.0],
                vec![2.0, 2.0, 3.0],
                vec![1.0, 4.0, 3.0]
            ])
            .unwrap()
            .len(),
            3
        );
        assert!(
            (simplex_volume(&[vec![0.0, 0.0], vec![1.0, 0.0], vec![0.0, 1.0]]).unwrap() - 0.5)
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn finite_difference_fields_recover_polynomials() {
        let point = [1.0, 2.0, 3.0];
        let gradient = gradient(|x| Ok(x[0].powi(2) + x[1] * x[2]), &point, 1e-5).unwrap();
        assert!((gradient[0] - 2.0).abs() < 1e-8);
        assert!((gradient[1] - 3.0).abs() < 1e-8);
        assert!((gradient[2] - 2.0).abs() < 1e-8);
        let divergence =
            divergence(|x| Ok(vec![x[0], 2.0 * x[1], 3.0 * x[2]]), &point, 1e-5).unwrap();
        assert!((divergence - 6.0).abs() < 1e-8);
        let curl = curl(|x| Ok(vec![-x[1], x[0], 0.0]), &point, 1e-5).unwrap();
        assert!((curl[2] - 2.0).abs() < 1e-8);
        let laplacian = laplacian(
            |x| Ok(x.iter().map(|value| value.powi(2)).sum()),
            &point,
            1e-4,
        )
        .unwrap();
        assert!((laplacian - 6.0).abs() < 1e-6);
    }

    #[test]
    fn sphere_maps_round_trip_and_keep_tangent_constraints() {
        let point = [1.0, 0.0, 0.0];
        let target = [0.0, 1.0, 0.0];
        let tangent = sphere_log(&point, &target, 1.0).unwrap();
        assert!(dot(&point, &tangent).abs() < 1e-12);
        let reconstructed = sphere_exp(&point, &tangent, 1.0).unwrap();
        assert!(distance(&reconstructed, &target).unwrap() < 1e-12);
        assert!(
            (sphere_distance(&point, &target, 1.0).unwrap() - std::f64::consts::FRAC_PI_2).abs()
                < 1e-12
        );
        let path = sphere_geodesic(&point, &target, 1.0, 4).unwrap();
        assert_eq!(path.len(), 5);
        assert!(
            distance(&path[2], &[2.0_f64.sqrt() / 2.0, 2.0_f64.sqrt() / 2.0, 0.0]).unwrap() < 1e-12
        );
    }

    #[test]
    fn geometry_rejects_invalid_domains_and_limits() {
        assert!(matches!(
            angle(&[0.0], &[1.0]),
            Err(GeometryError::Domain { .. })
        ));
        assert!(matches!(
            simplex_volume(&[vec![0.0], vec![1.0], vec![2.0]]),
            Err(GeometryError::Shape { .. })
        ));
        assert!(matches!(
            sphere_log(&[1.0, 0.0], &[-1.0, 0.0], 1.0),
            Err(GeometryError::Domain { .. })
        ));
        assert!(matches!(
            sphere_geodesic(&[1.0, 0.0], &[0.0, 1.0], 1.0, MAX_GEOMETRY_POINTS),
            Err(GeometryError::Resource { .. })
        ));
    }
}
