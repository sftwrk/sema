//! Bounded finite numeric transforms for the equation scientific surface.
//!
//! The public contract is deliberately finite and explicit: rank-1 real or
//! complex signals, CPU execution, deterministic normalization, checked work,
//! and typed rejection of non-finite or unsupported shapes.

use std::borrow::Cow;

use crate::{Complex64, MathError, MathValue};

type R<T> = Result<T, MathError>;

pub const MAX_TRANSFORM_POINTS: usize = 16_384;
pub const MAX_DIRECT_TRANSFORM_WORK: usize = 4_194_304;
pub const MAX_TRANSFORM_WORK: usize = 32_000_000;
pub const MAX_RADON_ANGLES: usize = 720;

struct Signal<'a> {
    values: Cow<'a, [Complex64]>,
    real: bool,
}

#[derive(Default)]
struct Compensated {
    sum: f64,
    correction: f64,
}

impl Compensated {
    fn add(&mut self, value: f64) {
        let next = self.sum + value;
        if self.sum.abs() >= value.abs() {
            self.correction += (self.sum - next) + value;
        } else {
            self.correction += (value - next) + self.sum;
        }
        self.sum = next;
    }

    fn finish(self, operation: &str) -> R<f64> {
        finite(self.sum + self.correction, operation)
    }
}

fn resource(operation: &str, metric: &str, limit: usize) -> MathError {
    MathError::ResourceLimit {
        msg: format!("{operation} exceeds {metric} limit ({limit})"),
    }
}

fn checked_work(operation: &str, factors: &[usize], limit: usize) -> R<usize> {
    let work = factors
        .iter()
        .try_fold(1usize, |value, factor| value.checked_mul(*factor))
        .ok_or_else(|| resource(operation, "work", limit))?;
    if work > limit {
        return Err(resource(operation, "work", limit));
    }
    Ok(work)
}

fn finite(value: f64, operation: &str) -> R<f64> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(MathError::NonFinite {
            what: format!("{operation} produced a non-finite value"),
        })
    }
}

fn complex(real: f64, imag: f64, operation: &str) -> R<Complex64> {
    Complex64::new(real, imag).map_err(|_| MathError::NonFinite {
        what: format!("{operation} produced a non-finite complex value"),
    })
}

fn reserve<T>(len: usize, operation: &str) -> R<Vec<T>> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(len)
        .map_err(|_| resource(operation, "allocation", len))?;
    Ok(values)
}

fn scalar(value: &MathValue, operation: &str) -> R<Complex64> {
    if let MathValue::Complex(value) = value {
        return Ok(*value);
    }
    if matches!(value, MathValue::Bool(_) | MathValue::Truth(_)) {
        return Err(MathError::DTypeError {
            expected: format!("finite real or complex values for {operation}"),
            got: value.type_name().into(),
        });
    }
    let value = value.as_f64().ok_or_else(|| MathError::DTypeError {
        expected: format!("finite real or complex values for {operation}"),
        got: value.type_name().into(),
    })?;
    complex(finite(value, operation)?, 0.0, operation)
}

fn signal<'a>(value: &'a MathValue, operation: &str) -> R<Signal<'a>> {
    let signal = match value {
        MathValue::ComplexVector(values) => Signal {
            values: Cow::Borrowed(values),
            real: values.iter().all(|value| value.imag() == 0.0),
        },
        MathValue::Vector(values) => {
            let mut result = reserve(values.len(), operation)?;
            for value in values {
                result.push(complex(finite(*value, operation)?, 0.0, operation)?);
            }
            Signal {
                values: Cow::Owned(result),
                real: true,
            }
        }
        MathValue::List(values) | MathValue::Tuple(values) => {
            let mut result = reserve(values.len(), operation)?;
            let mut real = true;
            for value in values {
                let value = scalar(value, operation)?;
                real &= value.imag() == 0.0;
                result.push(value);
            }
            Signal {
                values: Cow::Owned(result),
                real,
            }
        }
        MathValue::Approx { value, .. } => return signal(value, operation),
        _ => {
            return Err(MathError::ShapeError {
                expected: format!("nonempty rank-1 numeric signal for {operation}"),
                got: value.type_name().into(),
            })
        }
    };
    if signal.values.is_empty() {
        return Err(MathError::DomainError {
            msg: format!("{operation} requires a nonempty signal"),
        });
    }
    if signal.values.len() > MAX_TRANSFORM_POINTS {
        return Err(resource(operation, "point", MAX_TRANSFORM_POINTS));
    }
    Ok(signal)
}

fn dft(input: &[Complex64], inverse: bool, operation: &str) -> R<Vec<Complex64>> {
    let len = input.len();
    checked_work(operation, &[len, len], MAX_DIRECT_TRANSFORM_WORK)?;
    let mut output = reserve(len, operation)?;
    let direction = if inverse { 1.0 } else { -1.0 };
    let scale = if inverse { 1.0 / len as f64 } else { 1.0 };
    for frequency in 0..len {
        let mut real = Compensated::default();
        let mut imag = Compensated::default();
        for (sample, value) in input.iter().enumerate() {
            let phase_index = frequency
                .checked_mul(sample)
                .ok_or_else(|| resource(operation, "phase index", MAX_TRANSFORM_POINTS))?
                % len;
            let angle = direction * std::f64::consts::TAU * phase_index as f64 / len as f64;
            let (sin, cos) = angle.sin_cos();
            real.add(value.real() * cos - value.imag() * sin);
            imag.add(value.real() * sin + value.imag() * cos);
        }
        output.push(complex(
            real.finish(operation)? * scale,
            imag.finish(operation)? * scale,
            operation,
        )?);
    }
    Ok(output)
}

fn fft_radix_two(input: &[Complex64], inverse: bool, operation: &str) -> R<Vec<Complex64>> {
    let len = input.len();
    debug_assert!(len.is_power_of_two());
    let stages = len.ilog2() as usize;
    checked_work(operation, &[len, stages.max(1)], MAX_TRANSFORM_WORK)?;
    let mut output = input.to_vec();

    let mut target = 0usize;
    for source in 1..len {
        let mut bit = len >> 1;
        while target & bit != 0 {
            target ^= bit;
            bit >>= 1;
        }
        target ^= bit;
        if source < target {
            output.swap(source, target);
        }
    }

    let direction = if inverse { 1.0 } else { -1.0 };
    let mut width = 2usize;
    while width <= len {
        let half = width / 2;
        for start in (0..len).step_by(width) {
            for offset in 0..half {
                let angle = direction * std::f64::consts::TAU * offset as f64 / width as f64;
                let (sin, cos) = angle.sin_cos();
                let odd = output[start + offset + half];
                let twiddled_real = odd.real() * cos - odd.imag() * sin;
                let twiddled_imag = odd.real() * sin + odd.imag() * cos;
                let even = output[start + offset];
                output[start + offset] = complex(
                    even.real() + twiddled_real,
                    even.imag() + twiddled_imag,
                    operation,
                )?;
                output[start + offset + half] = complex(
                    even.real() - twiddled_real,
                    even.imag() - twiddled_imag,
                    operation,
                )?;
            }
        }
        width = width
            .checked_mul(2)
            .ok_or_else(|| resource(operation, "stage", MAX_TRANSFORM_POINTS))?;
    }
    if inverse {
        let scale = 1.0 / len as f64;
        for value in &mut output {
            *value = complex(value.real() * scale, value.imag() * scale, operation)?;
        }
    }
    Ok(output)
}

fn fft(input: &[Complex64], inverse: bool, operation: &str) -> R<Vec<Complex64>> {
    if input.len().is_power_of_two() {
        fft_radix_two(input, inverse, operation)
    } else {
        dft(input, inverse, operation)
    }
}

pub fn dft_value(value: &MathValue) -> R<MathValue> {
    let signal = signal(value, "dft")?;
    Ok(MathValue::ComplexVector(dft(&signal.values, false, "dft")?))
}

pub fn fft_value(value: &MathValue) -> R<MathValue> {
    let signal = signal(value, "fft")?;
    Ok(MathValue::ComplexVector(fft(&signal.values, false, "fft")?))
}

pub fn ifft_value(value: &MathValue) -> R<MathValue> {
    let signal = signal(value, "ifft")?;
    Ok(MathValue::ComplexVector(fft(&signal.values, true, "ifft")?))
}

pub fn autocorrelation_value(value: &MathValue) -> R<MathValue> {
    let signal = signal(value, "autocorrelation")?;
    let len = signal.values.len();
    checked_work("autocorrelation", &[len, len], MAX_DIRECT_TRANSFORM_WORK)?;
    let output_len = len
        .checked_mul(2)
        .and_then(|value| value.checked_sub(1))
        .ok_or_else(|| resource("autocorrelation", "output", MAX_TRANSFORM_POINTS * 2 - 1))?;
    let mut output = reserve(output_len, "autocorrelation")?;
    for lag in -((len - 1) as isize)..=(len - 1) as isize {
        let (left_start, right_start, count) = if lag >= 0 {
            (lag as usize, 0, len - lag as usize)
        } else {
            (0, (-lag) as usize, len - (-lag) as usize)
        };
        let mut real = Compensated::default();
        let mut imag = Compensated::default();
        for index in 0..count {
            let left = signal.values[left_start + index];
            let right = signal.values[right_start + index].conjugate();
            real.add(left.real() * right.real() - left.imag() * right.imag());
            imag.add(left.real() * right.imag() + left.imag() * right.real());
        }
        output.push(complex(
            real.finish("autocorrelation")?,
            imag.finish("autocorrelation")?,
            "autocorrelation",
        )?);
    }
    Ok(MathValue::ComplexVector(output))
}

pub fn stft_value(value: &MathValue, window_size: usize, hop_size: usize) -> R<MathValue> {
    let signal = signal(value, "stft")?;
    if window_size == 0 || window_size > signal.values.len() {
        return Err(MathError::DomainError {
            msg: format!(
                "stft window_size must be in 1..={}, got {window_size}",
                signal.values.len()
            ),
        });
    }
    if hop_size == 0 || hop_size > window_size {
        return Err(MathError::DomainError {
            msg: format!("stft hop_size must be in 1..={window_size}, got {hop_size}"),
        });
    }
    let frames = 1 + (signal.values.len() - window_size) / hop_size;
    let transform_work = if window_size.is_power_of_two() {
        window_size * (window_size.ilog2() as usize).max(1)
    } else {
        window_size
            .checked_mul(window_size)
            .ok_or_else(|| resource("stft", "work", MAX_TRANSFORM_WORK))?
    };
    checked_work("stft", &[frames, transform_work], MAX_TRANSFORM_WORK)?;
    let output_len = checked_work("stft", &[frames, window_size], MAX_TRANSFORM_WORK)?;
    let mut output = reserve(output_len, "stft")?;
    let mut frame = reserve(window_size, "stft")?;
    for frame_index in 0..frames {
        frame.clear();
        let start = frame_index * hop_size;
        for offset in 0..window_size {
            let weight = if window_size == 1 {
                1.0
            } else {
                0.5 - 0.5 * (std::f64::consts::TAU * offset as f64 / window_size as f64).cos()
            };
            let value = signal.values[start + offset];
            frame.push(complex(
                value.real() * weight,
                value.imag() * weight,
                "stft",
            )?);
        }
        output.extend(fft(&frame, false, "stft")?);
    }
    Ok(MathValue::ComplexMatrix {
        rows: frames,
        cols: window_size,
        data: output,
    })
}

pub fn hilbert_transform_value(value: &MathValue) -> R<MathValue> {
    let signal = signal(value, "hilbert_transform")?;
    if !signal.real {
        return Err(MathError::DTypeError {
            expected: "finite real signal for hilbert_transform".into(),
            got: "complex signal".into(),
        });
    }
    let len = signal.values.len();
    let mut spectrum = fft(&signal.values, false, "hilbert_transform")?;
    for (index, value) in spectrum.iter_mut().enumerate() {
        let multiplier = if index == 0 || (len.is_multiple_of(2) && index == len / 2) {
            1.0
        } else if index < len.div_ceil(2) {
            2.0
        } else {
            0.0
        };
        *value = complex(
            value.real() * multiplier,
            value.imag() * multiplier,
            "hilbert_transform",
        )?;
    }
    Ok(MathValue::ComplexVector(fft(
        &spectrum,
        true,
        "hilbert_transform",
    )?))
}

pub fn haar_wavelet_value(value: &MathValue, levels: usize) -> R<MathValue> {
    let signal = signal(value, "wavelet")?;
    let len = signal.values.len();
    if !len.is_power_of_two() {
        return Err(MathError::ShapeError {
            expected: "power-of-two signal length for Haar wavelet".into(),
            got: len.to_string(),
        });
    }
    let max_levels = len.ilog2() as usize;
    if levels == 0 || levels > max_levels {
        return Err(MathError::DomainError {
            msg: format!("wavelet levels must be in 1..={max_levels}, got {levels}"),
        });
    }
    checked_work("wavelet", &[len, levels], MAX_TRANSFORM_WORK)?;
    let mut output = signal.values.into_owned();
    let mut scratch = reserve(len, "wavelet")?;
    scratch.resize(len, Complex64::ZERO);
    let scale = std::f64::consts::FRAC_1_SQRT_2;
    let mut active = len;
    for _ in 0..levels {
        let half = active / 2;
        for index in 0..half {
            let left = output[index * 2];
            let right = output[index * 2 + 1];
            scratch[index] = complex(
                (left.real() + right.real()) * scale,
                (left.imag() + right.imag()) * scale,
                "wavelet",
            )?;
            scratch[half + index] = complex(
                (left.real() - right.real()) * scale,
                (left.imag() - right.imag()) * scale,
                "wavelet",
            )?;
        }
        output[..active].copy_from_slice(&scratch[..active]);
        active = half;
    }
    if signal.real {
        Ok(MathValue::Vector(
            output.into_iter().map(Complex64::real).collect(),
        ))
    } else {
        Ok(MathValue::ComplexVector(output))
    }
}

pub fn radon_transform_value(image: &MathValue, angles: &MathValue) -> R<MathValue> {
    let (rows, cols, image) =
        crate::matrix::checked_matrix(image, "radon_transform")?.ok_or_else(|| {
            MathError::ShapeError {
                expected: "nonempty rank-2 finite-real image for radon_transform".into(),
                got: image.type_name().into(),
            }
        })?;
    if rows == 0 || cols == 0 {
        return Err(MathError::DomainError {
            msg: "radon_transform requires a nonempty image".into(),
        });
    }
    let angles = crate::matrix::checked_vector(angles, "radon_transform")?.ok_or_else(|| {
        MathError::ShapeError {
            expected: "nonempty rank-1 finite-real angles in radians".into(),
            got: angles.type_name().into(),
        }
    })?;
    if angles.is_empty() {
        return Err(MathError::DomainError {
            msg: "radon_transform requires at least one angle".into(),
        });
    }
    if angles.len() > MAX_RADON_ANGLES {
        return Err(resource("radon_transform", "angle", MAX_RADON_ANGLES));
    }
    if angles.iter().any(|angle| !angle.is_finite()) {
        return Err(MathError::NonFinite {
            what: "radon_transform angle".into(),
        });
    }
    let diagonal_squared = rows
        .checked_mul(rows)
        .and_then(|value| {
            cols.checked_mul(cols)
                .and_then(|cols| value.checked_add(cols))
        })
        .ok_or_else(|| resource("radon_transform", "detector", MAX_TRANSFORM_POINTS))?;
    let mut detectors = (diagonal_squared as f64).sqrt().ceil() as usize;
    detectors += usize::from(detectors.is_multiple_of(2));
    if detectors > MAX_TRANSFORM_POINTS {
        return Err(resource(
            "radon_transform",
            "detector",
            MAX_TRANSFORM_POINTS,
        ));
    }
    checked_work(
        "radon_transform",
        &[rows, cols, angles.len()],
        MAX_TRANSFORM_WORK,
    )?;
    let output_len = checked_work(
        "radon_transform",
        &[angles.len(), detectors],
        MAX_TRANSFORM_WORK,
    )?;
    let mut output = reserve(output_len, "radon_transform")?;
    output.resize(output_len, 0.0);
    let row_center = (rows - 1) as f64 * 0.5;
    let col_center = (cols - 1) as f64 * 0.5;
    let detector_center = (detectors - 1) as f64 * 0.5;
    for (angle_index, angle) in angles.iter().enumerate() {
        let (sin, cos) = angle.sin_cos();
        let projection = &mut output[angle_index * detectors..(angle_index + 1) * detectors];
        for row in 0..rows {
            let y = row as f64 - row_center;
            for col in 0..cols {
                let x = col as f64 - col_center;
                let detector = x * cos + y * sin + detector_center;
                let lower = detector.floor() as usize;
                let fraction = detector - lower as f64;
                let value = image[row * cols + col];
                projection[lower] = finite(
                    projection[lower] + value * (1.0 - fraction),
                    "radon_transform",
                )?;
                if fraction != 0.0 && lower + 1 < detectors {
                    projection[lower + 1] =
                        finite(projection[lower + 1] + value * fraction, "radon_transform")?;
                }
            }
        }
    }
    Ok(MathValue::Matrix {
        rows: angles.len(),
        cols: detectors,
        data: output,
    })
}
