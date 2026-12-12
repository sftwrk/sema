//! Checked, fixed-size approximate number domains.
//!
//! These kernels deliberately expose `f64` approximation in their names and
//! reject non-finite inputs and results. They are internal foundations; Sema
//! syntax, runtime values, and scalar/tensor dispatch are separate layers.

use std::error::Error;
use std::f64::consts::PI;
use std::fmt;

/// A checked error from a fixed-size approximate numerical domain.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ApproxDomainError {
    NonFiniteInput { operation: &'static str },
    NonFiniteOutput { operation: &'static str },
    ZeroDenominator { operation: &'static str },
    ZeroMagnitude { operation: &'static str },
    InvalidRadius { operation: &'static str },
    InterpolationOutOfRange { operation: &'static str },
}

impl fmt::Display for ApproxDomainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteInput { operation } => {
                write!(f, "{operation}: input must be finite")
            }
            Self::NonFiniteOutput { operation } => {
                write!(f, "{operation}: result is not representable as finite f64")
            }
            Self::ZeroDenominator { operation } => {
                write!(f, "{operation}: denominator is zero")
            }
            Self::ZeroMagnitude { operation } => {
                write!(f, "{operation}: magnitude must be nonzero")
            }
            Self::InvalidRadius { operation } => {
                write!(f, "{operation}: radius must be nonnegative")
            }
            Self::InterpolationOutOfRange { operation } => {
                write!(f, "{operation}: interpolation parameter must be in [0, 1]")
            }
        }
    }
}

impl Error for ApproxDomainError {}

/// A finite approximate complex number with two `f64` components.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Complex64 {
    real: f64,
    imag: f64,
}

impl Complex64 {
    /// Additive identity; finite by construction.
    pub const ZERO: Complex64 = Complex64 {
        real: 0.0,
        imag: 0.0,
    };

    /// Multiplicative identity; finite by construction.
    pub const ONE: Complex64 = Complex64 {
        real: 1.0,
        imag: 0.0,
    };

    pub fn new(real: f64, imag: f64) -> Result<Self, ApproxDomainError> {
        if real.is_finite() && imag.is_finite() {
            Ok(Self { real, imag })
        } else {
            Err(ApproxDomainError::NonFiniteInput {
                operation: "Complex64::new",
            })
        }
    }

    pub fn from_real(real: f64) -> Result<Self, ApproxDomainError> {
        Self::new(real, 0.0)
    }

    pub const fn real(self) -> f64 {
        self.real
    }

    pub const fn imag(self) -> f64 {
        self.imag
    }

    pub fn checked_add(self, rhs: Self) -> Result<Self, ApproxDomainError> {
        Self::output(
            "Complex64::checked_add",
            self.real + rhs.real,
            self.imag + rhs.imag,
        )
    }

    pub fn checked_sub(self, rhs: Self) -> Result<Self, ApproxDomainError> {
        Self::output(
            "Complex64::checked_sub",
            self.real - rhs.real,
            self.imag - rhs.imag,
        )
    }

    pub fn checked_mul(self, rhs: Self) -> Result<Self, ApproxDomainError> {
        Self::output(
            "Complex64::checked_mul",
            self.real * rhs.real - self.imag * rhs.imag,
            self.real * rhs.imag + self.imag * rhs.real,
        )
    }

    /// Checked complex division. No `Div` implementation is provided because
    /// division by zero and non-finite results must remain explicit errors.
    pub fn checked_div(self, rhs: Self) -> Result<Self, ApproxDomainError> {
        if rhs.real == 0.0 && rhs.imag == 0.0 {
            return Err(ApproxDomainError::ZeroDenominator {
                operation: "Complex64::checked_div",
            });
        }
        let scale = rhs.real.abs().max(rhs.imag.abs());
        let real = rhs.real / scale;
        let imag = rhs.imag / scale;
        let norm = real * real + imag * imag;
        Self::output(
            "Complex64::checked_div",
            ((self.real / scale) * real + (self.imag / scale) * imag) / norm,
            ((self.imag / scale) * real - (self.real / scale) * imag) / norm,
        )
    }

    /// Complex conjugation preserves the sign of a zero real component and
    /// flips the sign of a zero imaginary component.
    pub const fn conjugate(self) -> Self {
        Self {
            real: self.real,
            imag: -self.imag,
        }
    }

    pub fn abs(self) -> Result<f64, ApproxDomainError> {
        finite_scalar("Complex64::abs", self.real.hypot(self.imag))
    }

    /// Principal argument in `[-pi, pi]`. IEEE `atan2` means an imaginary
    /// `+0.0`/`-0.0` selects `+pi`/`-pi` on the negative-real branch cut.
    pub fn arg(self) -> f64 {
        self.imag.atan2(self.real)
    }

    /// Constructs `radius * exp(i * angle)`. Radius is finite and
    /// nonnegative; the angle and resulting components must be finite.
    pub fn from_polar(radius: f64, angle: f64) -> Result<Self, ApproxDomainError> {
        if !radius.is_finite() || !angle.is_finite() {
            return Err(ApproxDomainError::NonFiniteInput {
                operation: "Complex64::from_polar",
            });
        }
        if radius < 0.0 {
            return Err(ApproxDomainError::InvalidRadius {
                operation: "Complex64::from_polar",
            });
        }
        let (sin, cos) = angle.sin_cos();
        Self::output("Complex64::from_polar", radius * cos, radius * sin)
    }

    pub fn to_polar(self) -> Result<(f64, f64), ApproxDomainError> {
        Ok((self.abs()?, self.arg()))
    }

    /// Principal square root following the C99/Kahan branch convention. The
    /// real component is nonnegative; on the negative-real cut an imaginary
    /// `+0.0`/`-0.0` selects the positive/negative root respectively.
    pub fn sqrt(self) -> Result<Self, ApproxDomainError> {
        if self.real == 0.0 && self.imag == 0.0 {
            return Self::output("Complex64::sqrt", 0.0, self.imag);
        }
        let scale = self.real.abs().max(self.imag.abs());
        let scaled_magnitude = (self.real / scale).hypot(self.imag / scale);
        let scaled_real = self.real / scale;
        let (real, imag) = if self.real >= 0.0 {
            let real = scale.sqrt() * ((scaled_magnitude + scaled_real) * 0.5).sqrt();
            (real, self.imag / (2.0 * real))
        } else {
            let imag_abs = scale.sqrt() * ((scaled_magnitude - scaled_real) * 0.5).sqrt();
            (
                self.imag.abs() / (2.0 * imag_abs),
                imag_abs.copysign(self.imag),
            )
        };
        Self::output("Complex64::sqrt", real, imag)
    }

    /// Complex exponential. Finite inputs whose magnitude is not
    /// representable as finite `f64` return `NonFiniteOutput`.
    pub fn exp(self) -> Result<Self, ApproxDomainError> {
        let magnitude = self.real.exp();
        let (sin, cos) = self.imag.sin_cos();
        Self::output("Complex64::exp", magnitude * cos, magnitude * sin)
    }

    /// Principal logarithm with imaginary part in `[-pi, pi]`. Signed zero
    /// selects the side of the negative-real branch cut. Zero has no finite
    /// logarithm and returns `ZeroMagnitude` rather than `-inf`.
    pub fn log(self) -> Result<Self, ApproxDomainError> {
        if self.real == 0.0 && self.imag == 0.0 {
            return Err(ApproxDomainError::ZeroMagnitude {
                operation: "Complex64::log",
            });
        }
        let high = self.real.abs().max(self.imag.abs());
        let low = self.real.abs().min(self.imag.abs());
        let ratio = low / high;
        let log_abs = high.ln() + 0.5 * (ratio * ratio).ln_1p();
        Self::output("Complex64::log", log_abs, self.arg())
    }

    /// Entire complex sine; overflow of the hyperbolic terms is an explicit
    /// `NonFiniteOutput`.
    pub fn sin(self) -> Result<Self, ApproxDomainError> {
        Self::output(
            "Complex64::sin",
            self.real.sin() * self.imag.cosh(),
            self.real.cos() * self.imag.sinh(),
        )
    }

    /// Entire complex cosine; overflow of the hyperbolic terms is an explicit
    /// `NonFiniteOutput`.
    pub fn cos(self) -> Result<Self, ApproxDomainError> {
        Self::output(
            "Complex64::cos",
            self.real.cos() * self.imag.cosh(),
            -self.real.sin() * self.imag.sinh(),
        )
    }

    /// Complex tangent. Moderate imaginary components use checked `sin/cos`;
    /// large components use a scaled formula whose finite limit is `+/-i`.
    pub fn tan(self) -> Result<Self, ApproxDomainError> {
        if self.imag.abs() <= 20.0 {
            return self.sin()?.checked_div(self.cos()?);
        }
        let reduced_real = self.real % PI;
        let (sin, cos) = (2.0 * reduced_real).sin_cos();
        let exponential = (-2.0 * self.imag.abs()).exp();
        let exponential_squared = exponential * exponential;
        let denominator = 1.0 + exponential_squared + 2.0 * cos * exponential;
        Self::output(
            "Complex64::tan",
            2.0 * sin * exponential / denominator,
            ((1.0 - exponential_squared) / denominator).copysign(self.imag),
        )
    }

    fn output(operation: &'static str, real: f64, imag: f64) -> Result<Self, ApproxDomainError> {
        if real.is_finite() && imag.is_finite() {
            Ok(Self { real, imag })
        } else {
            Err(ApproxDomainError::NonFiniteOutput { operation })
        }
    }
}

impl fmt::Display for Complex64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Complex64({:.17e}, {:+.17e}i)", self.real, self.imag)
    }
}

/// A finite approximate Hamilton quaternion with four `f64` components.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quaternion64 {
    w: f64,
    x: f64,
    y: f64,
    z: f64,
}

impl Quaternion64 {
    pub fn new(w: f64, x: f64, y: f64, z: f64) -> Result<Self, ApproxDomainError> {
        if [w, x, y, z].iter().all(|value| value.is_finite()) {
            Ok(Self { w, x, y, z })
        } else {
            Err(ApproxDomainError::NonFiniteInput {
                operation: "Quaternion64::new",
            })
        }
    }

    pub const fn w(self) -> f64 {
        self.w
    }

    pub const fn x(self) -> f64 {
        self.x
    }

    pub const fn y(self) -> f64 {
        self.y
    }

    pub const fn z(self) -> f64 {
        self.z
    }

    /// Hamilton product (`i*j = k`, `j*i = -k`).
    pub fn hamilton_product(self, rhs: Self) -> Result<Self, ApproxDomainError> {
        Self::output(
            "Quaternion64::hamilton_product",
            self.w * rhs.w - self.x * rhs.x - self.y * rhs.y - self.z * rhs.z,
            self.w * rhs.x + self.x * rhs.w + self.y * rhs.z - self.z * rhs.y,
            self.w * rhs.y - self.x * rhs.z + self.y * rhs.w + self.z * rhs.x,
            self.w * rhs.z + self.x * rhs.y - self.y * rhs.x + self.z * rhs.w,
        )
    }

    pub const fn conjugate(self) -> Self {
        Self {
            w: self.w,
            x: -self.x,
            y: -self.y,
            z: -self.z,
        }
    }

    pub fn norm(self) -> Result<f64, ApproxDomainError> {
        finite_scalar(
            "Quaternion64::norm",
            self.w.hypot(self.x).hypot(self.y.hypot(self.z)),
        )
    }

    /// Returns an explicitly normalized quaternion. Zero magnitude is an
    /// error; components are scaled first to avoid intermediate overflow.
    pub fn normalized(self) -> Result<Self, ApproxDomainError> {
        self.unit("Quaternion64::normalized")
    }

    /// Multiplicative inverse, computed with scaling so large finite
    /// quaternions can have small finite inverses without squaring overflow.
    pub fn inverse(self) -> Result<Self, ApproxDomainError> {
        let scale = self.max_component();
        if scale == 0.0 {
            return Err(ApproxDomainError::ZeroMagnitude {
                operation: "Quaternion64::inverse",
            });
        }
        let [w, x, y, z] = self.scaled(scale);
        let norm_squared = w * w + x * x + y * y + z * z;
        let factor = (1.0 / scale) / norm_squared;
        Self::output(
            "Quaternion64::inverse",
            w * factor,
            -x * factor,
            -y * factor,
            -z * factor,
        )
    }

    /// Constructs a unit rotation quaternion. The documented operation
    /// explicitly normalizes any finite nonzero axis; angle is in radians.
    pub fn from_axis_angle(axis: [f64; 3], angle: f64) -> Result<Self, ApproxDomainError> {
        if !angle.is_finite() || !axis.iter().all(|value| value.is_finite()) {
            return Err(ApproxDomainError::NonFiniteInput {
                operation: "Quaternion64::from_axis_angle",
            });
        }
        let scale = axis
            .iter()
            .fold(0.0_f64, |high, value| high.max(value.abs()));
        if scale == 0.0 {
            return Err(ApproxDomainError::ZeroMagnitude {
                operation: "Quaternion64::from_axis_angle",
            });
        }
        let scaled = [axis[0] / scale, axis[1] / scale, axis[2] / scale];
        let norm = scaled[0].hypot(scaled[1]).hypot(scaled[2]);
        let half_angle = angle * 0.5;
        let (sin, cos) = half_angle.sin_cos();
        Self::output(
            "Quaternion64::from_axis_angle",
            cos,
            scaled[0] / norm * sin,
            scaled[1] / norm * sin,
            scaled[2] / norm * sin,
        )
    }

    /// Rotates a finite 3-vector. Any nonzero quaternion represents the same
    /// rotation as its explicitly computed unit form; no stored value mutates.
    pub fn rotate_vector(self, vector: [f64; 3]) -> Result<[f64; 3], ApproxDomainError> {
        if !vector.iter().all(|value| value.is_finite()) {
            return Err(ApproxDomainError::NonFiniteInput {
                operation: "Quaternion64::rotate_vector",
            });
        }
        let unit = self.unit("Quaternion64::rotate_vector")?;
        let pure = Self {
            w: 0.0,
            x: vector[0],
            y: vector[1],
            z: vector[2],
        };
        let result = unit
            .hamilton_product(pure)?
            .hamilton_product(unit.conjugate())?;
        if [result.x, result.y, result.z]
            .iter()
            .all(|value| value.is_finite())
        {
            Ok([result.x, result.y, result.z])
        } else {
            Err(ApproxDomainError::NonFiniteOutput {
                operation: "Quaternion64::rotate_vector",
            })
        }
    }

    /// Shortest-path spherical interpolation over `t in [0, 1]`. Both
    /// orientation inputs are explicitly normalized; a negative dot product
    /// negates the endpoint representation to select the shorter arc.
    pub fn slerp_shortest(self, end: Self, t: f64) -> Result<Self, ApproxDomainError> {
        if !t.is_finite() {
            return Err(ApproxDomainError::NonFiniteInput {
                operation: "Quaternion64::slerp_shortest",
            });
        }
        if !(0.0..=1.0).contains(&t) {
            return Err(ApproxDomainError::InterpolationOutOfRange {
                operation: "Quaternion64::slerp_shortest",
            });
        }
        let start = self.unit("Quaternion64::slerp_shortest")?;
        let mut end = end.unit("Quaternion64::slerp_shortest")?;
        let mut dot = start.dot(end);
        if dot < 0.0 {
            end = end.negated();
            dot = -dot;
        }
        dot = dot.clamp(-1.0, 1.0);
        if t == 0.0 {
            return Ok(start);
        }
        if t == 1.0 {
            return Ok(end);
        }
        if dot > 0.9995 {
            return start
                .linear_combination(end, 1.0 - t, t, "Quaternion64::slerp_shortest")?
                .unit("Quaternion64::slerp_shortest");
        }
        let angle = dot.acos();
        let sin_angle = angle.sin();
        start
            .linear_combination(
                end,
                ((1.0 - t) * angle).sin() / sin_angle,
                (t * angle).sin() / sin_angle,
                "Quaternion64::slerp_shortest",
            )?
            .unit("Quaternion64::slerp_shortest")
    }

    fn max_component(self) -> f64 {
        self.w
            .abs()
            .max(self.x.abs())
            .max(self.y.abs())
            .max(self.z.abs())
    }

    fn scaled(self, scale: f64) -> [f64; 4] {
        [
            self.w / scale,
            self.x / scale,
            self.y / scale,
            self.z / scale,
        ]
    }

    fn unit(self, operation: &'static str) -> Result<Self, ApproxDomainError> {
        let scale = self.max_component();
        if scale == 0.0 {
            return Err(ApproxDomainError::ZeroMagnitude { operation });
        }
        let [w, x, y, z] = self.scaled(scale);
        let norm = w.hypot(x).hypot(y.hypot(z));
        Self::output(operation, w / norm, x / norm, y / norm, z / norm)
    }

    fn dot(self, rhs: Self) -> f64 {
        self.w * rhs.w + self.x * rhs.x + self.y * rhs.y + self.z * rhs.z
    }

    fn negated(self) -> Self {
        Self {
            w: -self.w,
            x: -self.x,
            y: -self.y,
            z: -self.z,
        }
    }

    fn linear_combination(
        self,
        rhs: Self,
        lhs_weight: f64,
        rhs_weight: f64,
        operation: &'static str,
    ) -> Result<Self, ApproxDomainError> {
        Self::output(
            operation,
            lhs_weight * self.w + rhs_weight * rhs.w,
            lhs_weight * self.x + rhs_weight * rhs.x,
            lhs_weight * self.y + rhs_weight * rhs.y,
            lhs_weight * self.z + rhs_weight * rhs.z,
        )
    }

    fn output(
        operation: &'static str,
        w: f64,
        x: f64,
        y: f64,
        z: f64,
    ) -> Result<Self, ApproxDomainError> {
        if [w, x, y, z].iter().all(|value| value.is_finite()) {
            Ok(Self { w, x, y, z })
        } else {
            Err(ApproxDomainError::NonFiniteOutput { operation })
        }
    }
}

impl fmt::Display for Quaternion64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Quaternion64({:.17e}, {:+.17e}i, {:+.17e}j, {:+.17e}k)",
            self.w, self.x, self.y, self.z
        )
    }
}

fn finite_scalar(operation: &'static str, value: f64) -> Result<f64, ApproxDomainError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ApproxDomainError::NonFiniteOutput { operation })
    }
}
