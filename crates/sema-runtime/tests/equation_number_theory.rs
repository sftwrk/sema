//! Bounded exact number theory and scalar special functions across both engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(expression: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-number-theory")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        format!(
            "equation probe() -> any:\n    return {expression}\n\ndef main() -> any !{{}}:\n    return probe()\n"
        ),
    )
    .unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

#[test]
fn bounded_number_theory_crosses_both_runtime_engines() {
    let expression = "(is_prime(4294967291), factorint(4294967295), factorint(1), next_prime(100), prev_prime(100), totient(1), totient(4294967295), divisors(12), divisor_count(360), mobius(1), mobius(30), mobius(12), mod_inverse(3, 11), mod_inverse(-3, 11), crt([3, 5, 7], [2, 3, 2]), crt([6, 8], [4, 4]), chinese_remainder([1, 6], [-99, -2]))";
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(
        tree,
        "(true, [(3, 1), (5, 1), (17, 1), (257, 1), (65537, 1)], [], 101, 97, 1, 2147483648, [1, 2, 3, 4, 6, 12], 24, 1, -1, 0, 4, 7, (23, 105), (4, 24), (4, 6))"
    );
}

#[test]
fn bounded_prime_indexing_and_counting_cross_both_engines_and_aliases() {
    let expression = "(prime_nth(1), prime(6), prime_nth(100000), prime_count(0), prime_count(2), primepi(100), prime_count(2000000))";
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(tree, "(2, 13, 1299709, 0, 1, 25, 148933)");
}

#[test]
fn bounded_prime_indexing_and_counting_fail_typed_before_evaluation() {
    for vm in [false, true] {
        for (expression, kind) in [
            ("prime_nth(0)", "DomainError:"),
            ("prime(-1)", "DomainError:"),
            ("prime_nth(100001)", "NotImplemented:"),
            ("prime_nth(1.5)", "DTypeError:"),
            ("prime(true)", "DTypeError:"),
            ("prime_count(-1)", "DomainError:"),
            ("primepi(2000001)", "NotImplemented:"),
            ("prime_count(1.5)", "DTypeError:"),
            ("primepi(false)", "DTypeError:"),
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
        }
        for expression in [
            "prime_nth(missing, 2)",
            "prime(missing, 2)",
            "prime_count(missing, 2)",
            "primepi(missing, 2)",
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(
                error.starts_with("ShapeError:"),
                "{expression}, vm={vm}: {error}"
            );
            assert!(
                !error.contains("Undefined"),
                "{expression}, vm={vm}: {error}"
            );
        }
    }
}

#[test]
fn number_theory_failures_are_typed_and_preflighted() {
    for vm in [false, true] {
        for (expression, kind) in [
            ("is_prime(-1)", "DomainError:"),
            ("factorint(0)", "DomainError:"),
            ("factorint(4294967296)", "NotImplemented:"),
            ("factorint(1.5)", "DTypeError:"),
            ("next_prime(-1)", "DomainError:"),
            ("next_prime(4294967295)", "NotImplemented:"),
            ("prev_prime(2)", "DomainError:"),
            ("prev_prime(true)", "DTypeError:"),
            ("totient(0)", "DomainError:"),
            ("totient(4294967296)", "NotImplemented:"),
            ("divisors(-1)", "DomainError:"),
            ("divisors(1.5)", "DTypeError:"),
            ("divisor_count(0)", "DomainError:"),
            ("divisor_count(false)", "DTypeError:"),
            ("mobius(0)", "DomainError:"),
            ("mobius(true)", "DTypeError:"),
            ("mod_inverse(6, 9)", "DomainError:"),
            ("mod_inverse(3, 1)", "DomainError:"),
            ("mod_inverse(true, 11)", "DTypeError:"),
            ("crt([6, 8], [4, 5])", "DomainError:"),
            ("crt([3], [1, 2])", "ShapeError:"),
            ("crt([0], [0])", "DomainError:"),
            ("crt([3], [1.5])", "DTypeError:"),
            ("crt([2^9000 - 1, 2^9000 + 1], [0, 0])", "ResourceLimit:"),
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
        }
        let error = run("is_prime(missing, 2)", vm).unwrap_err();
        assert!(error.starts_with("ShapeError:"), "vm={vm}: {error}");
        assert!(!error.contains("Undefined"), "vm={vm}: {error}");

        let error = run("totient(missing, 2)", vm).unwrap_err();
        assert!(error.starts_with("ShapeError:"), "vm={vm}: {error}");
        assert!(!error.contains("Undefined"), "vm={vm}: {error}");

        let error = run("next_prime(missing, 2)", vm).unwrap_err();
        assert!(error.starts_with("ShapeError:"), "vm={vm}: {error}");
        assert!(!error.contains("Undefined"), "vm={vm}: {error}");

        let error = run("crt([3], missing, extra)", vm).unwrap_err();
        assert!(error.starts_with("ShapeError:"), "vm={vm}: {error}");
        assert!(!error.contains("Undefined"), "vm={vm}: {error}");
    }
}

#[test]
fn crt_rejects_lossy_tensor_inputs_in_both_engines() {
    for vm in [false, true] {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("equation-number-theory")
            .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/main.sema"),
            "equation probe(moduli: any, residues: any) -> any:\n    return crt(moduli, residues)\n\ndef main() -> any !{}:\n    return probe(tensor([3, 5]), tensor([2, 3]))\n",
        )
        .unwrap();
        let error = match sema_runtime::run_project_vm(&root, vm) {
            Ok(_) => panic!("tensor CRT unexpectedly succeeded, vm={vm}"),
            Err(error) => error,
        };
        assert!(error.starts_with("DTypeError:"), "vm={vm}: {error}");
        assert!(error.contains("list of exact integers"), "vm={vm}: {error}");
    }
}

#[test]
fn discrete_and_diophantine_number_theory_crosses_both_engines() {
    let expression = "(integer_nth_root(28, 3), integer_nth_root(27, 3), continued_fraction(415 / 93), diophantine(15, 21, 6), quadratic_residues(11), discrete_log(2, 8, 13), primitive_root(17))";
    for vm in [false, true] {
        assert_eq!(
            run(expression, vm).unwrap(),
            "(3, 3, [4, 2, 6, 7], (6, -4), [0, 1, 3, 4, 5, 9], 3, 3)",
            "vm={vm}"
        );
    }
}

#[test]
fn bounded_special_functions_and_unicode_aliases_cross_both_engines() {
    let expression = "(1 ＋ 2 == 3, 8 ÷ 4 == 2, √9 == 3, ∛(-8) == -2, mod(7, 3) == 1, choose(5, 2) == 10, π == pi, τ == tau, ℯ == e, imaginary_unit == ⅈ, infinity == ∞, abs(Γ(5.0) - 24.0) < 1e-13, erf(0.0) == 0.0, erfc(0.0) == 1.0, abs(exp(lgamma(5.0)) - 24.0) < 1e-12, abs(beta(2.0, 3.0) - 1.0 / 12.0) < 1e-15, Β(2.0, 3.0) == beta(2.0, 3.0), bessel_j(0, 0.0) == 1.0, Jν(0, 0.0) == bessel_j(0, 0.0), Yν(0, 1.0) == bessel_y(0, 1.0), abs(zeta(2.0) - 1.6449340668482264) < 1e-12, ζ(2.0) == zeta(2.0), abs(polylog(1.0, 0.5) - 0.6931471805599453) < 1e-12, legendre(3, 1.0) == 1.0, hermite(3, 0.0) == 0.0)";
    for vm in [false, true] {
        assert_eq!(
            run(expression, vm).unwrap(),
            "(true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true)",
            "vm={vm}"
        );
    }
}

#[test]
fn elementary_real_functions_are_typed_and_cross_both_engines() {
    let expression = "(exp(0) == 1, expm1(0) == 0, abs(log(e) - 1) < 1e-15, abs(ln(e) - 1) < 1e-15, log1p(0) == 0, log2(8) == 3, log10(100) == 2, sin(0) == 0, cos(0) == 1, tan(0) == 0, asin(0) == 0, acos(1) == 0, atan(0) == 0, atan2(0, 1) == 0, sinh(0) == 0, cosh(0) == 1, tanh(0) == 0, asinh(0) == 0, acosh(1) == 0, atanh(0) == 0, hypot(3, 4) == 5, degrees(pi) == 180, abs(radians(180) - pi) < 1e-15)";
    let expected = format!("({})", vec!["true"; 23].join(", "));
    for vm in [false, true] {
        assert_eq!(run(expression, vm).unwrap(), expected, "vm={vm}");
        assert!(run("atanh(1)", vm).unwrap_err().starts_with("DomainError:"));
        assert!(
            run("hypot(1.7976931348623157e308, 1.7976931348623157e308)", vm)
                .unwrap_err()
                .starts_with("DomainError:")
        );
    }
}
