//! Reduced-precision numeric formats (LANGUAGE §3.1) — real width semantics for
//! the float and integer primitives. Sema stores every number as `i64`/`f64`,
//! but a width cast (`f16(x)`, `bf16(x)`, `f8(x)`, `i8(x)`, `u8(x)`, …) applies
//! that width's actual rounding/range, so the widths are observable and testable
//! (e.g. `f16(0.1) != 0.1`, `i8(200) == -56`, `f8(1000) == 448`). std-only, no
//! external crates — the same discipline as the math engine.

/// Round an f64 through IEEE-754 binary32 (f32) and back.
pub fn to_f32(x: f64) -> f64 {
    x as f32 as f64
}

/// Round an f64 to bfloat16 (1 sign, 8 exp, 7 mantissa) — the top 16 bits of an
/// f32 with round-to-nearest-even.
pub fn to_bf16(x: f64) -> f64 {
    let f = x as f32;
    if !f.is_finite() {
        return f as f64;
    }
    let bits = f.to_bits();
    // Round-to-nearest-even on the truncated 16 low bits.
    let lsb = (bits >> 16) & 1;
    let rounded = bits.wrapping_add(0x7fff + lsb);
    f32::from_bits(rounded & 0xffff_0000).into()
}

/// Round an f64 to IEEE-754 binary16 (half: 1 sign, 5 exp, 10 mantissa) and back
/// to f64. Round-to-nearest-even; overflow → ±inf, subnormals handled.
pub fn to_f16(x: f64) -> f64 {
    f16_bits_to_f64(f64_to_f16_bits(x))
}

/// f64 → IEEE half bit pattern (u16).
fn f64_to_f16_bits(x: f64) -> u16 {
    let f = x as f32;
    let bits = f.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x007f_ffff;

    if exp == 0xff {
        // Inf / NaN.
        return sign | 0x7c00 | if mant != 0 { 0x0200 } else { 0 };
    }
    // Rebase exponent from f32 bias (127) to f16 bias (15).
    let mut he = exp - 127 + 15;
    if he >= 0x1f {
        return sign | 0x7c00; // overflow → inf
    }
    if he <= 0 {
        // Subnormal or underflow.
        if he < -10 {
            return sign; // too small → signed zero
        }
        let m = mant | 0x0080_0000; // implicit leading 1
        let shift = (14 - he) as u32;
        let mut half = (m >> shift) as u16;
        // round to nearest even
        if (m >> (shift - 1)) & 1 != 0 {
            half += 1;
        }
        return sign | half;
    }
    // Normalized: take top 10 mantissa bits, round to nearest even.
    let mut half_mant = (mant >> 13) as u16;
    let round_bit = (mant >> 12) & 1;
    let sticky = mant & 0x0fff;
    if round_bit != 0 && (sticky != 0 || (half_mant & 1) != 0) {
        half_mant += 1;
        if half_mant == 0x400 {
            // mantissa overflow bumps exponent
            half_mant = 0;
            he += 1;
            if he >= 0x1f {
                return sign | 0x7c00;
            }
        }
    }
    sign | ((he as u16) << 10) | half_mant
}

/// IEEE half bit pattern (u16) → f64.
fn f16_bits_to_f64(h: u16) -> f64 {
    let sign = if (h & 0x8000) != 0 { -1.0f64 } else { 1.0 };
    let exp = ((h >> 10) & 0x1f) as i32;
    let mant = (h & 0x03ff) as f64;
    if exp == 0 {
        // subnormal / zero
        sign * mant * 2f64.powi(-24)
    } else if exp == 0x1f {
        if mant == 0.0 {
            sign * f64::INFINITY
        } else {
            f64::NAN
        }
    } else {
        sign * (1.0 + mant / 1024.0) * 2f64.powi(exp - 15)
    }
}

/// Round an f64 to the FP8 E4M3 format (1 sign, 4 exp, 3 mantissa, bias 7) and
/// back — the common ML 8-bit float. Finite range ±448; overflow saturates.
pub fn to_f8_e4m3(x: f64) -> f64 {
    if x == 0.0 {
        return 0.0;
    }
    let sign = x.signum();
    let a = x.abs();
    const MAX: f64 = 448.0;
    if a >= MAX {
        return sign * MAX; // E4M3 saturates (no inf)
    }
    // Decompose into 2^e * m with 1 <= m < 2, then quantize 3 mantissa bits.
    let e = a.log2().floor() as i32;
    let e = e.clamp(-6, 8); // exp range for bias 7 (normals) with subnormal floor
    let scale = 2f64.powi(e);
    let m = a / scale; // in [1,2) for normals
    let q = (m * 8.0).round() / 8.0; // 3 mantissa bits
    sign * q * scale
}

/// Wrap an i64 to a signed integer of `bits` width (two's-complement truncation),
/// matching a systems `as iN` cast: `i8(200) == -56`.
#[cfg(test)]
fn wrap_signed(x: i64, bits: u32) -> i64 {
    if bits >= 64 {
        return x;
    }
    let shift = 64 - bits;
    (x << shift) >> shift
}

/// Wrap an i64 to an unsigned integer of `bits` width: `u8(300) == 44`.
#[cfg(test)]
fn wrap_unsigned(x: i64, bits: u32) -> i64 {
    if bits >= 64 {
        return x;
    }
    let mask = (1i128 << bits) - 1;
    ((x as i128) & mask) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f16_loses_precision() {
        // 0.1 is not representable in half precision.
        assert!((to_f16(0.1) - 0.1).abs() > 1e-9);
        // exact half values round-trip
        assert_eq!(to_f16(0.5), 0.5);
        assert_eq!(to_f16(1.0), 1.0);
        assert_eq!(to_f16(-2.0), -2.0);
    }

    #[test]
    fn f16_overflow_to_inf() {
        assert!(to_f16(1.0e9).is_infinite());
    }

    #[test]
    fn bf16_keeps_range_loses_mantissa() {
        // bf16 keeps f32's exponent range but only 7 mantissa bits.
        assert_eq!(to_bf16(1.0), 1.0);
        // bf16 has 7 mantissa bits → ~2^-8 relative error; 0.1 rounds to ~9.8e-5 off.
        assert!((to_bf16(0.1) - 0.1).abs() > 5e-5);
        assert!(to_bf16(1.0e30).is_finite()); // range preserved (unlike f16)
    }

    #[test]
    fn f32_round_trip() {
        assert_eq!(to_f32(1.5), 1.5);
        assert!((to_f32(0.1) - 0.1).abs() < 1e-7);
    }

    #[test]
    fn f8_saturates_and_quantizes() {
        assert_eq!(to_f8_e4m3(1000.0), 448.0);
        assert_eq!(to_f8_e4m3(-1000.0), -448.0);
        assert_eq!(to_f8_e4m3(1.0), 1.0);
        assert_eq!(to_f8_e4m3(0.0), 0.0);
    }

    #[test]
    fn integer_widths_wrap() {
        assert_eq!(wrap_signed(200, 8), -56);
        assert_eq!(wrap_signed(127, 8), 127);
        assert_eq!(wrap_signed(-1, 8), -1);
        assert_eq!(wrap_unsigned(300, 8), 44);
        assert_eq!(wrap_unsigned(-1, 8), 255);
        assert_eq!(wrap_signed(70000, 16), 4464);
    }
}
