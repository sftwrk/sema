//! Deterministic bounded exact-integer number theory.

use num_bigint::BigInt;
use num_traits::{One, Signed, ToPrimitive, Zero};

use crate::MathError;

pub const MAX_FACTOR_INPUT: u64 = u32::MAX as u64;
const MAX_TRIALS: usize = 65_536;
const MAX_PRIME_CANDIDATES: usize = 1_024;
pub const MAX_CRT_CONGRUENCES: usize = 256;
const MAX_MODULAR_WORK: usize = 1_000_000;
/// Highest `prime_nth` index inside the bounded deterministic sieve profile.
pub const MAX_PRIME_INDEX: u64 = 100_000;
/// Highest `prime_count` input inside the bounded deterministic sieve profile.
pub const MAX_PRIME_COUNT_INPUT: u64 = 2_000_000;
/// Preflight ceiling for one bit-packed sieve allocation.
const MAX_SIEVE_LIMIT: u64 = 2_000_000;

fn bounded_u64(operation: &str, value: &BigInt) -> Result<u64, MathError> {
    if value.is_negative() {
        return Err(MathError::DomainError {
            msg: format!("{operation} requires a non-negative integer"),
        });
    }
    let value = value.to_u64().ok_or_else(|| MathError::NotImplemented {
        atlas: "§8 number theory".into(),
        symbol: format!("{operation} supports integers through {MAX_FACTOR_INPUT}"),
    })?;
    if value > MAX_FACTOR_INPUT {
        return Err(MathError::NotImplemented {
            atlas: "§8 number theory".into(),
            symbol: format!("{operation} supports integers through {MAX_FACTOR_INPUT}"),
        });
    }
    Ok(value)
}

pub fn is_prime(value: &BigInt) -> Result<bool, MathError> {
    let value = bounded_u64("is_prime", value)?;
    if value < 2 {
        return Ok(false);
    }
    if value % 2 == 0 {
        return Ok(value == 2);
    }
    let mut divisor = 3_u64;
    let mut trials = 0_usize;
    while divisor <= value / divisor {
        trials += 1;
        if trials > MAX_TRIALS {
            return Err(MathError::ResourceLimit {
                msg: format!("is_prime exceeded {MAX_TRIALS} trial divisions"),
            });
        }
        if value % divisor == 0 {
            return Ok(false);
        }
        divisor += 2;
    }
    Ok(true)
}

fn positive_bounded_u64(operation: &str, value: &BigInt) -> Result<u64, MathError> {
    let value = bounded_u64(operation, value)?;
    if value == 0 {
        return Err(MathError::DomainError {
            msg: format!("{operation} requires a positive integer"),
        });
    }
    Ok(value)
}

fn factor_u64(operation: &str, mut remaining: u64) -> Result<Vec<(u64, u32)>, MathError> {
    if remaining == 1 {
        return Ok(Vec::new());
    }
    let mut factors = Vec::new();
    let mut divisor = 2_u64;
    let mut trials = 0_usize;
    while divisor <= remaining / divisor {
        trials += 1;
        if trials > MAX_TRIALS {
            return Err(MathError::ResourceLimit {
                msg: format!("{operation} exceeded {MAX_TRIALS} trial divisions"),
            });
        }
        if remaining % divisor == 0 {
            let mut exponent = 0_u32;
            while remaining % divisor == 0 {
                remaining /= divisor;
                exponent += 1;
            }
            factors.push((divisor, exponent));
        }
        divisor = if divisor == 2 { 3 } else { divisor + 2 };
    }
    if remaining > 1 {
        factors.push((remaining, 1));
    }
    Ok(factors)
}

pub fn factorint(value: &BigInt) -> Result<Vec<(u64, u32)>, MathError> {
    factor_u64("factorint", positive_bounded_u64("factorint", value)?)
}

/// Least prime strictly greater than `value` within the bounded profile.
pub fn next_prime(value: &BigInt) -> Result<BigInt, MathError> {
    let value = bounded_u64("next_prime", value)?;
    let mut candidate = value.saturating_add(1).max(2);
    if candidate > 2 && candidate % 2 == 0 {
        candidate += 1;
    }
    for _ in 0..MAX_PRIME_CANDIDATES {
        if candidate > MAX_FACTOR_INPUT {
            return Err(MathError::NotImplemented {
                atlas: "§8 number theory".into(),
                symbol: "next_prime result exceeds the bounded 2^32-1 profile".into(),
            });
        }
        if is_prime(&BigInt::from(candidate))? {
            return Ok(BigInt::from(candidate));
        }
        candidate = candidate.saturating_add(if candidate == 2 { 1 } else { 2 });
    }
    Err(MathError::ResourceLimit {
        msg: format!("next_prime exceeded {MAX_PRIME_CANDIDATES} candidate checks"),
    })
}

/// Greatest prime strictly less than `value` within the bounded profile.
pub fn prev_prime(value: &BigInt) -> Result<BigInt, MathError> {
    let value = bounded_u64("prev_prime", value)?;
    if value <= 2 {
        return Err(MathError::DomainError {
            msg: "prev_prime has no prime below an integer <= 2".into(),
        });
    }
    let mut candidate = value - 1;
    if candidate > 2 && candidate % 2 == 0 {
        candidate -= 1;
    }
    for _ in 0..MAX_PRIME_CANDIDATES {
        if is_prime(&BigInt::from(candidate))? {
            return Ok(BigInt::from(candidate));
        }
        if candidate <= 3 {
            break;
        }
        candidate -= 2;
    }
    Err(MathError::ResourceLimit {
        msg: format!("prev_prime exceeded {MAX_PRIME_CANDIDATES} candidate checks"),
    })
}

fn sieve_bounded_u64(operation: &str, value: &BigInt, ceiling: u64) -> Result<u64, MathError> {
    if value.is_negative() {
        return Err(MathError::DomainError {
            msg: format!("{operation} requires a non-negative integer"),
        });
    }
    match value.to_u64() {
        Some(value) if value <= ceiling => Ok(value),
        _ => Err(MathError::NotImplemented {
            atlas: "§8 number theory".into(),
            symbol: format!("{operation} supports integers through {ceiling}"),
        }),
    }
}

/// Composite flags for `0..=limit`, allocated only after the preflight
/// ceiling check; `flags[n]` is false exactly when `n` is prime (0 and 1 are
/// marked composite so counting is direct).
fn sieve_composites(operation: &str, limit: u64) -> Result<Vec<bool>, MathError> {
    if limit > MAX_SIEVE_LIMIT {
        return Err(MathError::ResourceLimit {
            msg: format!("{operation} sieve bound {limit} exceeds the {MAX_SIEVE_LIMIT} ceiling"),
        });
    }
    let limit = usize::try_from(limit).map_err(|_| MathError::ResourceLimit {
        msg: format!("{operation} sieve bound does not fit the host address space"),
    })?;
    let flags = limit
        .checked_add(1)
        .ok_or_else(|| MathError::ResourceLimit {
            msg: format!("{operation} sieve flag count overflowed"),
        })?;
    let mut composite = Vec::new();
    composite
        .try_reserve_exact(flags)
        .map_err(|_| MathError::ResourceLimit {
            msg: format!("{operation} could not reserve {flags} bounded sieve flags"),
        })?;
    composite.resize(flags, false);
    for index in 0..=1.min(limit) {
        composite[index] = true;
    }
    let mut divisor = 2_usize;
    while divisor * divisor <= limit {
        if !composite[divisor] {
            let mut multiple = divisor * divisor;
            while multiple <= limit {
                composite[multiple] = true;
                multiple += divisor;
            }
        }
        divisor += 1;
    }
    Ok(composite)
}

/// The `index`-th prime, 1-indexed (`prime_nth(1) = 2`), within the bounded
/// sieve profile.
pub fn prime_nth(index: &BigInt) -> Result<BigInt, MathError> {
    let index = sieve_bounded_u64("prime_nth", index, MAX_PRIME_INDEX)?;
    if index == 0 {
        return Err(MathError::DomainError {
            msg: "prime_nth requires a positive integer".into(),
        });
    }
    // Rosser's theorem gives p_n < n (ln n + ln ln n) for n >= 6; the small
    // indexes are covered by the fixed bound 11 (p_5), so the sieve bound is
    // provably sufficient and stays inside the preflighted ceiling for every
    // admissible index (about 1.4 million at the 100,000 cap).
    let bound = if index < 6 {
        11
    } else {
        let n = index as f64;
        (n * (n.ln() + n.ln().ln())).ceil() as u64 + 1
    };
    let composite = sieve_composites("prime_nth", bound)?;
    let mut seen = 0_u64;
    for (candidate, flag) in composite.iter().enumerate() {
        if !*flag {
            seen += 1;
            if seen == index {
                return Ok(BigInt::from(candidate));
            }
        }
    }
    Err(MathError::ResourceLimit {
        msg: format!("prime_nth sieve bound {bound} held fewer than {index} primes"),
    })
}

/// Exact prime-counting function π(value) within the bounded sieve profile.
pub fn prime_count(value: &BigInt) -> Result<BigInt, MathError> {
    let value = sieve_bounded_u64("prime_count", value, MAX_PRIME_COUNT_INPUT)?;
    if value < 2 {
        return Ok(BigInt::zero());
    }
    let composite = sieve_composites("prime_count", value)?;
    let count = composite.iter().filter(|flag| !**flag).count();
    Ok(BigInt::from(count))
}

/// Euler's totient for positive integers through `u32::MAX`.
pub fn totient(value: &BigInt) -> Result<BigInt, MathError> {
    let value = positive_bounded_u64("totient", value)?;
    let mut result = BigInt::from(value);
    for (prime, _) in factor_u64("totient", value)? {
        result = result / prime * (prime - 1);
    }
    Ok(result)
}

/// All positive divisors in strictly increasing canonical order.
pub fn divisors(value: &BigInt) -> Result<Vec<u64>, MathError> {
    let value = positive_bounded_u64("divisors", value)?;
    let mut divisors = vec![1_u64];
    for (prime, exponent) in factor_u64("divisors", value)? {
        let base_len = divisors.len();
        let mut power = 1_u64;
        for _ in 0..exponent {
            power = power
                .checked_mul(prime)
                .ok_or_else(|| MathError::ResourceLimit {
                    msg: "divisors overflowed the bounded exact-integer profile".into(),
                })?;
            for index in 0..base_len {
                divisors.push(divisors[index] * power);
            }
        }
    }
    divisors.sort_unstable();
    Ok(divisors)
}

/// Number of positive divisors of a positive bounded integer.
pub fn divisor_count(value: &BigInt) -> Result<u64, MathError> {
    let value = positive_bounded_u64("divisor_count", value)?;
    factor_u64("divisor_count", value)?
        .into_iter()
        .try_fold(1_u64, |count, (_, exponent)| {
            count
                .checked_mul(u64::from(exponent) + 1)
                .ok_or_else(|| MathError::ResourceLimit {
                    msg: "divisor_count overflowed the bounded exact-integer profile".into(),
                })
        })
}

/// Möbius μ(n) for positive integers through `u32::MAX`.
pub fn mobius(value: &BigInt) -> Result<i8, MathError> {
    let value = positive_bounded_u64("mobius", value)?;
    let factors = factor_u64("mobius", value)?;
    if factors.iter().any(|(_, exponent)| *exponent > 1) {
        Ok(0)
    } else if factors.len() % 2 == 0 {
        Ok(1)
    } else {
        Ok(-1)
    }
}

/// Canonical inverse in `0..modulus`; the modulus must be greater than one.
pub fn mod_inverse(value: &BigInt, modulus: &BigInt) -> Result<BigInt, MathError> {
    validate_modular_input("mod_inverse", value)?;
    validate_modulus("mod_inverse", modulus, false)?;
    let mut work = 0;
    let (gcd, coefficient) = extended_gcd(value, modulus, &mut work)?;
    if gcd != BigInt::one() {
        return Err(MathError::DomainError {
            msg: format!("mod_inverse does not exist because gcd(value, modulus) is {gcd}"),
        });
    }
    Ok(normalize_mod(coefficient, modulus))
}

/// Generalized Chinese remainder merge. Consistent non-coprime systems are
/// accepted; the result is `(least_nonnegative_solution, lcm(moduli))`.
pub fn crt(moduli: &[BigInt], residues: &[BigInt]) -> Result<(BigInt, BigInt), MathError> {
    if moduli.len() != residues.len() {
        return Err(MathError::ShapeError {
            expected: "equal-length modulus and residue lists".into(),
            got: format!("{} moduli and {} residues", moduli.len(), residues.len()),
        });
    }
    if moduli.len() > MAX_CRT_CONGRUENCES {
        return Err(MathError::ResourceLimit {
            msg: format!(
                "crt received {} congruences, exceeding the {MAX_CRT_CONGRUENCES}-congruence limit",
                moduli.len()
            ),
        });
    }
    let mut solution = BigInt::zero();
    let mut combined_modulus = BigInt::one();
    let mut work = 0;
    for (index, (modulus, residue)) in moduli.iter().zip(residues).enumerate() {
        validate_modulus("crt", modulus, true)?;
        validate_modular_input("crt", residue)?;
        let residue = normalize_mod(residue.clone(), modulus);
        let (gcd, coefficient) = extended_gcd(&combined_modulus, modulus, &mut work)?;
        let difference = &residue - &solution;
        if &difference % &gcd != BigInt::zero() {
            return Err(MathError::DomainError {
                msg: format!("crt congruence {index} is inconsistent with the preceding system"),
            });
        }
        let reduced_modulus = modulus / &gcd;
        let step = if reduced_modulus.is_one() {
            BigInt::zero()
        } else {
            normalize_mod((difference / &gcd) * coefficient, &reduced_modulus)
        };
        if combined_modulus.bits() + reduced_modulus.bits()
            > crate::symbolic::MAX_EXACT_SCALAR_BITS as u64 + 1
        {
            return Err(MathError::ResourceLimit {
                msg: format!(
                    "crt combined modulus exceeds the {}-bit exact integer limit",
                    crate::symbolic::MAX_EXACT_SCALAR_BITS
                ),
            });
        }
        let next_modulus = &combined_modulus * reduced_modulus;
        if next_modulus.bits() > crate::symbolic::MAX_EXACT_SCALAR_BITS as u64 {
            return Err(MathError::ResourceLimit {
                msg: format!(
                    "crt combined modulus exceeds the {}-bit exact integer limit",
                    crate::symbolic::MAX_EXACT_SCALAR_BITS
                ),
            });
        }
        solution = normalize_mod(solution + &combined_modulus * step, &next_modulus);
        combined_modulus = next_modulus;
    }
    Ok((solution, combined_modulus))
}

const MAX_DISCRETE_MODULUS: u64 = 65_536;

/// Floor integer root of a nonnegative value in the bounded exact-u32 profile.
pub fn integer_nth_root(value: &BigInt, degree: &BigInt) -> Result<BigInt, MathError> {
    let degree = positive_bounded_u64("integer_nth_root degree", degree)?;
    if degree > 64 {
        return Err(MathError::ResourceLimit {
            msg: "integer_nth_root degree exceeds 64".into(),
        });
    }
    if value.is_negative() {
        return Err(MathError::DomainError {
            msg: "integer_nth_root requires a nonnegative integer".into(),
        });
    }
    let magnitude = bounded_u64("integer_nth_root", value)?;
    let mut low = 0_u64;
    let mut high = magnitude.saturating_add(1);
    while low + 1 < high {
        let candidate = low + (high - low) / 2;
        let mut power = 1_u64;
        for _ in 0..degree {
            power = match power.checked_mul(candidate) {
                Some(power) if power <= magnitude => power,
                _ => magnitude.saturating_add(1),
            };
        }
        if power <= magnitude {
            low = candidate;
        } else {
            high = candidate;
        }
    }
    Ok(BigInt::from(low))
}

/// Canonical finite simple continued fraction of one exact rational.
pub fn continued_fraction(
    numerator: &BigInt,
    denominator: &BigInt,
) -> Result<Vec<BigInt>, MathError> {
    validate_modular_input("continued_fraction", numerator)?;
    validate_modular_input("continued_fraction", denominator)?;
    if denominator.is_zero() {
        return Err(MathError::DomainError {
            msg: "continued_fraction denominator must be nonzero".into(),
        });
    }
    let (mut numerator, mut denominator) = if denominator.is_negative() {
        (-numerator, -denominator)
    } else {
        (numerator.clone(), denominator.clone())
    };
    let mut terms = Vec::new();
    while !denominator.is_zero() {
        if terms.len() >= 4_096 {
            return Err(MathError::ResourceLimit {
                msg: "continued_fraction exceeds 4,096 Euclidean terms".into(),
            });
        }
        let mut quotient = &numerator / &denominator;
        let mut remainder = &numerator % &denominator;
        if remainder.is_negative() {
            quotient -= 1;
            remainder += &denominator;
        }
        terms.push(quotient);
        numerator = denominator;
        denominator = remainder;
    }
    Ok(terms)
}

/// One exact solution to `a*x + b*y = c`, chosen by extended Euclid.
pub fn diophantine(
    left: &BigInt,
    right: &BigInt,
    target: &BigInt,
) -> Result<(BigInt, BigInt), MathError> {
    for value in [left, right, target] {
        validate_modular_input("diophantine", value)?;
    }
    if left.is_zero() && right.is_zero() {
        return if target.is_zero() {
            Ok((BigInt::zero(), BigInt::zero()))
        } else {
            Err(MathError::DomainError {
                msg: "diophantine equation 0*x + 0*y cannot equal a nonzero target".into(),
            })
        };
    }
    let mut work = 0;
    let (gcd, left_coefficient) = extended_gcd(left, right, &mut work)?;
    if target % &gcd != BigInt::zero() {
        return Err(MathError::DomainError {
            msg: format!("diophantine target is not divisible by gcd {gcd}"),
        });
    }
    let right_coefficient = if right.is_zero() {
        BigInt::zero()
    } else {
        (&gcd - left * &left_coefficient) / right
    };
    let scale = target / gcd;
    Ok((left_coefficient * &scale, right_coefficient * scale))
}

/// Sorted quadratic residues modulo one bounded positive modulus.
pub fn quadratic_residues(modulus: &BigInt) -> Result<Vec<u64>, MathError> {
    let modulus = positive_bounded_u64("quadratic_residues", modulus)?;
    if modulus > MAX_DISCRETE_MODULUS {
        return Err(MathError::ResourceLimit {
            msg: format!(
                "quadratic_residues modulus exceeds the {MAX_DISCRETE_MODULUS} enumeration ceiling"
            ),
        });
    }
    let mut present = vec![false; modulus as usize];
    for value in 0..modulus {
        present[(value * value % modulus) as usize] = true;
    }
    Ok(present
        .into_iter()
        .enumerate()
        .filter_map(|(value, present)| present.then_some(value as u64))
        .collect())
}

fn bounded_discrete_operand(
    operation: &str,
    value: &BigInt,
    modulus: &BigInt,
) -> Result<u64, MathError> {
    normalize_mod(value.clone(), modulus)
        .to_u64()
        .ok_or_else(|| MathError::ResourceLimit {
            msg: format!("{operation} residue does not fit the bounded u64 profile"),
        })
}

fn mod_pow(mut base: u64, mut exponent: u64, modulus: u64) -> u64 {
    let mut result = 1 % modulus;
    while exponent > 0 {
        if exponent & 1 == 1 {
            result = result * base % modulus;
        }
        base = base * base % modulus;
        exponent >>= 1;
    }
    result
}

/// Least nonnegative exponent `x` with `base^x = target (mod modulus)`.
pub fn discrete_log(base: &BigInt, target: &BigInt, modulus: &BigInt) -> Result<BigInt, MathError> {
    validate_modulus("discrete_log", modulus, false)?;
    let modulus_u64 = positive_bounded_u64("discrete_log", modulus)?;
    if modulus_u64 > MAX_DISCRETE_MODULUS {
        return Err(MathError::ResourceLimit {
            msg: format!(
                "discrete_log modulus exceeds the {MAX_DISCRETE_MODULUS} exhaustive-search ceiling"
            ),
        });
    }
    let base = bounded_discrete_operand("discrete_log", base, modulus)?;
    let target = bounded_discrete_operand("discrete_log", target, modulus)?;
    let mut value = 1 % modulus_u64;
    for exponent in 0..=modulus_u64 {
        if value == target {
            return Ok(BigInt::from(exponent));
        }
        value = value * base % modulus_u64;
    }
    Err(MathError::DomainError {
        msg: "discrete_log target is not in the generated modular orbit".into(),
    })
}

/// Least primitive root modulo one bounded prime.
pub fn primitive_root(modulus: &BigInt) -> Result<BigInt, MathError> {
    let modulus = positive_bounded_u64("primitive_root", modulus)?;
    if modulus > MAX_DISCRETE_MODULUS {
        return Err(MathError::ResourceLimit {
            msg: format!(
                "primitive_root modulus exceeds the {MAX_DISCRETE_MODULUS} search ceiling"
            ),
        });
    }
    if modulus == 2 {
        return Ok(BigInt::one());
    }
    if !is_prime(&BigInt::from(modulus))? {
        return Err(MathError::DomainError {
            msg: "primitive_root currently requires a prime modulus".into(),
        });
    }
    let order = modulus - 1;
    let prime_factors = factor_u64("primitive_root", order)?;
    for candidate in 2..modulus {
        if prime_factors
            .iter()
            .all(|(prime, _)| mod_pow(candidate, order / prime, modulus) != 1)
        {
            return Ok(BigInt::from(candidate));
        }
    }
    Err(MathError::DomainError {
        msg: "primitive_root found no generator for the supplied modulus".into(),
    })
}

fn validate_modular_input(operation: &str, value: &BigInt) -> Result<(), MathError> {
    if value.bits() > crate::symbolic::MAX_EXACT_SCALAR_BITS as u64 {
        return Err(MathError::ResourceLimit {
            msg: format!(
                "{operation} input exceeds the {}-bit exact integer limit",
                crate::symbolic::MAX_EXACT_SCALAR_BITS
            ),
        });
    }
    Ok(())
}

fn validate_modulus(operation: &str, modulus: &BigInt, allow_one: bool) -> Result<(), MathError> {
    validate_modular_input(operation, modulus)?;
    let minimum = if allow_one {
        BigInt::one()
    } else {
        BigInt::from(2)
    };
    if modulus < &minimum {
        return Err(MathError::DomainError {
            msg: format!("{operation} requires modulus >= {minimum}"),
        });
    }
    Ok(())
}

fn extended_gcd(
    left: &BigInt,
    right: &BigInt,
    work: &mut usize,
) -> Result<(BigInt, BigInt), MathError> {
    let (mut old_remainder, mut remainder) = (left.clone(), right.clone());
    let (mut old_coefficient, mut coefficient) = (BigInt::one(), BigInt::zero());
    while !remainder.is_zero() {
        *work = work
            .checked_add(1)
            .ok_or_else(|| MathError::ResourceLimit {
                msg: "modular Euclidean work counter overflow".into(),
            })?;
        if *work > MAX_MODULAR_WORK {
            return Err(MathError::ResourceLimit {
                msg: format!("modular Euclidean work exceeds {MAX_MODULAR_WORK} iterations"),
            });
        }
        let quotient = &old_remainder / &remainder;
        (old_remainder, remainder) = (remainder.clone(), old_remainder - &quotient * &remainder);
        (old_coefficient, coefficient) = (
            coefficient.clone(),
            old_coefficient - quotient * &coefficient,
        );
    }
    if old_remainder.is_negative() {
        Ok((-old_remainder, -old_coefficient))
    } else {
        Ok((old_remainder, old_coefficient))
    }
}

fn normalize_mod(value: BigInt, modulus: &BigInt) -> BigInt {
    let residue = value % modulus;
    if residue.is_negative() {
        residue + modulus
    } else {
        residue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_primes_and_factors_are_exact() {
        assert!(!is_prime(&BigInt::from(0)).unwrap());
        assert!(is_prime(&BigInt::from(4_294_967_291_u64)).unwrap());
        assert_eq!(
            factorint(&BigInt::from(4_294_967_295_u64)).unwrap(),
            vec![(3, 1), (5, 1), (17, 1), (257, 1), (65_537, 1)]
        );
        assert!(matches!(
            factorint(&BigInt::from(0)),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            is_prime(&BigInt::from(MAX_FACTOR_INPUT + 1)),
            Err(MathError::NotImplemented { .. })
        ));
        assert_eq!(next_prime(&BigInt::from(100)).unwrap(), BigInt::from(101));
        assert_eq!(prev_prime(&BigInt::from(100)).unwrap(), BigInt::from(97));
        assert!(matches!(
            next_prime(&BigInt::from(MAX_FACTOR_INPUT)),
            Err(MathError::NotImplemented { .. })
        ));
        assert!(matches!(
            prev_prime(&BigInt::from(2)),
            Err(MathError::DomainError { .. })
        ));
    }

    #[test]
    fn bounded_nth_prime_and_prime_count_are_exact_and_preflighted() {
        assert_eq!(prime_nth(&BigInt::one()).unwrap(), BigInt::from(2));
        assert_eq!(prime_nth(&BigInt::from(5)).unwrap(), BigInt::from(11));
        assert_eq!(prime_nth(&BigInt::from(6)).unwrap(), BigInt::from(13));
        assert_eq!(prime_nth(&BigInt::from(25)).unwrap(), BigInt::from(97));
        assert_eq!(
            prime_nth(&BigInt::from(MAX_PRIME_INDEX)).unwrap(),
            BigInt::from(1_299_709)
        );
        assert!(matches!(
            prime_nth(&BigInt::zero()),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            prime_nth(&BigInt::from(-3)),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            prime_nth(&BigInt::from(MAX_PRIME_INDEX + 1)),
            Err(MathError::NotImplemented { .. })
        ));

        assert_eq!(prime_count(&BigInt::zero()).unwrap(), BigInt::zero());
        assert_eq!(prime_count(&BigInt::one()).unwrap(), BigInt::zero());
        assert_eq!(prime_count(&BigInt::from(2)).unwrap(), BigInt::one());
        assert_eq!(prime_count(&BigInt::from(100)).unwrap(), BigInt::from(25));
        assert_eq!(prime_count(&BigInt::from(541)).unwrap(), BigInt::from(100));
        assert_eq!(
            prime_count(&BigInt::from(MAX_PRIME_COUNT_INPUT)).unwrap(),
            BigInt::from(148_933)
        );
        assert!(matches!(
            prime_count(&BigInt::from(-1)),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            prime_count(&BigInt::from(MAX_PRIME_COUNT_INPUT + 1)),
            Err(MathError::NotImplemented { .. })
        ));
        assert!(matches!(
            sieve_composites("test", MAX_SIEVE_LIMIT + 1),
            Err(MathError::ResourceLimit { .. })
        ));

        // The sieve agrees with bounded trial division on an exhaustive prefix
        // and the two public views agree with each other at prime positions.
        let mut count = BigInt::zero();
        for candidate in 0_u64..=1_000 {
            if is_prime(&BigInt::from(candidate)).unwrap() {
                count += 1;
            }
            assert_eq!(
                prime_count(&BigInt::from(candidate)).unwrap(),
                count,
                "candidate={candidate}"
            );
        }
        for index in [1_u64, 2, 5, 6, 100, 1_000] {
            let prime = prime_nth(&BigInt::from(index)).unwrap();
            assert_eq!(prime_count(&prime).unwrap(), BigInt::from(index));
            assert!(is_prime(&prime).unwrap());
        }
    }

    #[test]
    fn bounded_arithmetic_functions_are_exact_and_canonical() {
        assert_eq!(totient(&BigInt::one()).unwrap(), BigInt::one());
        assert_eq!(totient(&BigInt::from(12)).unwrap(), BigInt::from(4));
        assert_eq!(
            totient(&BigInt::from(MAX_FACTOR_INPUT)).unwrap(),
            BigInt::from(2_147_483_648_u64)
        );
        assert_eq!(
            divisors(&BigInt::from(12)).unwrap(),
            vec![1, 2, 3, 4, 6, 12]
        );
        assert_eq!(mobius(&BigInt::one()).unwrap(), 1);
        assert_eq!(mobius(&BigInt::from(30)).unwrap(), -1);
        assert_eq!(mobius(&BigInt::from(12)).unwrap(), 0);
        assert_eq!(divisor_count(&BigInt::one()).unwrap(), 1);
        assert_eq!(divisor_count(&BigInt::from(360)).unwrap(), 24);
        for operation in [
            totient(&BigInt::zero()).map(|_| ()),
            divisors(&BigInt::zero()).map(|_| ()),
            divisor_count(&BigInt::zero()).map(|_| ()),
            mobius(&BigInt::zero()).map(|_| ()),
        ] {
            assert!(matches!(operation, Err(MathError::DomainError { .. })));
        }
    }

    #[test]
    fn modular_inverse_and_generalized_crt_are_exact_and_bounded() {
        assert_eq!(
            mod_inverse(&BigInt::from(-3), &BigInt::from(11)).unwrap(),
            BigInt::from(7)
        );
        assert!(matches!(
            mod_inverse(&BigInt::from(6), &BigInt::from(9)),
            Err(MathError::DomainError { .. })
        ));
        assert_eq!(
            crt(
                &[BigInt::from(3), BigInt::from(5), BigInt::from(7)],
                &[BigInt::from(2), BigInt::from(3), BigInt::from(2)]
            )
            .unwrap(),
            (BigInt::from(23), BigInt::from(105))
        );
        assert_eq!(
            crt(
                &[BigInt::from(6), BigInt::from(8)],
                &[BigInt::from(4), BigInt::from(4)]
            )
            .unwrap(),
            (BigInt::from(4), BigInt::from(24))
        );
        assert!(matches!(
            crt(
                &[BigInt::from(6), BigInt::from(8)],
                &[BigInt::from(4), BigInt::from(5)]
            ),
            Err(MathError::DomainError { .. })
        ));
        assert_eq!(crt(&[], &[]).unwrap(), (BigInt::zero(), BigInt::one()));
        assert!(matches!(
            crt(
                &vec![BigInt::one(); MAX_CRT_CONGRUENCES + 1],
                &vec![BigInt::zero(); MAX_CRT_CONGRUENCES + 1]
            ),
            Err(MathError::ResourceLimit { .. })
        ));
    }
}
