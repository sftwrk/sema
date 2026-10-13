//! Static dimension checking in `sema check` (§5.55, D-8): a quantity's static
//! type carries its dimension wherever the checker can establish it, so the
//! `DimensionError`s the runtime would raise are reported before execution —
//! with the runtime's own wording — and a program whose dimensions agree (or
//! cannot be established) checks clean.

use std::fs;

use sema_runtime::check::{Diagnostic, Severity};

mod common;

/// Check a project made of `(module stem, source)` files; error diagnostics only.
fn check_project(files: &[(&str, &str)]) -> Vec<Diagnostic> {
    let root = common::fixture_root("units_static");
    fs::create_dir_all(root.join("src")).unwrap();
    for (stem, source) in files {
        fs::write(root.join("src").join(format!("{stem}.sema")), source).unwrap();
    }
    sema_runtime::check::check_project(&root)
        .unwrap()
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .collect()
}

fn check(source: &str) -> Vec<Diagnostic> {
    check_project(&[("main", source)])
}

fn messages(diagnostics: &[Diagnostic]) -> Vec<String> {
    diagnostics
        .iter()
        .map(|diagnostic| {
            format!(
                "{}:{}: {}",
                diagnostic.line, diagnostic.col, diagnostic.message
            )
        })
        .collect()
}

/// Exactly one error, at `line:col`, whose message contains every fragment.
#[track_caller]
fn assert_single(source: &str, line: u32, col: u32, fragments: &[&str]) {
    let diagnostics = check(source);
    let seen = messages(&diagnostics);
    assert_eq!(diagnostics.len(), 1, "{seen:#?}");
    let diagnostic = &diagnostics[0];
    assert_eq!((diagnostic.line, diagnostic.col), (line, col), "{seen:#?}");
    for fragment in fragments {
        assert!(
            diagnostic.message.contains(fragment),
            "missing {fragment:?} in {seen:#?}"
        );
    }
}

#[track_caller]
fn assert_clean(files: &[(&str, &str)]) {
    let diagnostics = check_project(files);
    assert!(diagnostics.is_empty(), "{:#?}", messages(&diagnostics));
}

#[test]
fn adding_different_dimensions_is_an_error() {
    assert_single(
        "def main() -> None !{}:\n    x = 2s + 3nm\n",
        2,
        9,
        &["cannot add length (m) to time (s)"],
    );
    assert_single(
        "def main() -> None !{}:\n    x = 2s - 3nm\n",
        2,
        9,
        &["cannot subtract length (m) from time (s)"],
    );
}

#[test]
fn adding_a_plain_number_to_a_quantity_is_an_error() {
    assert_single(
        "def main() -> None !{}:\n    x = 1s + 1\n",
        2,
        9,
        &[
            "cannot add a plain number to time (s)",
            "a number has no dimension",
        ],
    );
    assert_single(
        "def main() -> None !{}:\n    x = 1.5 - 2nm\n",
        2,
        9,
        &["cannot subtract a plain number from length (m)"],
    );
}

#[test]
fn comparing_different_dimensions_is_an_error() {
    assert_single(
        "def main() -> None !{}:\n    x = 5mM < 3nm\n",
        2,
        9,
        &["cannot compare concentration (mol/m^3) with length (m)"],
    );
    assert_single(
        "def main() -> None !{}:\n    x = 2s >= 1\n",
        2,
        9,
        &["cannot compare time (s) with a plain number"],
    );
}

#[test]
fn an_argument_of_the_wrong_dimension_names_parameter_function_and_dimensions() {
    assert_single(
        "def f(d: Quantity[m^2/s]) -> float !{}:\n    return d.value_si\n\
         def main() -> None !{}:\n    y = f(2nm)\n",
        4,
        11,
        &[
            "argument 1 (`d`) of `f` expects `Quantity[m^2/s]`",
            "(m^2/s), got length (m)",
        ],
    );
    assert_single(
        "def f(d: Quantity[m^2/s]) -> float !{}:\n    return d.value_si\n\
         def main() -> None !{}:\n    y = f(d=2.0)\n",
        4,
        13,
        &[
            "argument `d` of `f` expects `Quantity[m^2/s]`",
            "got `float`, which has no dimension",
        ],
    );
}

#[test]
fn a_return_of_the_wrong_dimension_is_an_error() {
    assert_single(
        "def g() -> Quantity[s] !{}:\n    return 2nm\n",
        2,
        12,
        &["returns length (m) but the function's return type is `Quantity[s]` — time (s)"],
    );
}

#[test]
fn a_field_of_the_wrong_dimension_is_an_error() {
    assert_single(
        "struct Particle:\n    radius: Quantity[nm]\n\
         def main() -> None !{}:\n    p = Particle(radius=2s)\n",
        4,
        25,
        &["field `radius` of struct `Particle` expects `Quantity[m]` — length (m), got time (s)"],
    );
}

#[test]
fn a_binding_annotation_of_the_wrong_dimension_is_an_error() {
    assert_single(
        "def main() -> None !{}:\n    v: Quantity[m/s] = 3nm / 2ms ** 2\n",
        2,
        24,
        &[
            "binding expects `Quantity[m/s]`",
            "got acceleration (m/s^2)",
        ],
    );
}

#[test]
fn converting_to_a_unit_of_another_dimension_is_an_error() {
    assert_single(
        "def main() -> None !{}:\n    x = 2nm\n    y = x.to(\"kg\")\n",
        3,
        14,
        &["cannot convert length (m) to mass (kg)"],
    );
    assert_single(
        "def main() -> None !{}:\n    y = 2nm.value_in(\"s\")\n",
        2,
        22,
        &["cannot convert length (m) to time (s)"],
    );
    assert_single(
        "def main() -> None !{}:\n    y = 2nm.to_celsius()\n",
        2,
        9,
        &["to_celsius needs a temperature (K), got length (m)"],
    );
}

#[test]
fn transcendental_math_needs_a_dimensionless_argument() {
    assert_single(
        "import math\ndef main() -> None !{}:\n    y = math.exp(2m)\n",
        3,
        18,
        &["math.exp requires a dimensionless argument, got length (m)"],
    );
}

#[test]
fn sqrt_of_an_odd_exponent_is_an_error() {
    assert_single(
        "import math\ndef main() -> None !{}:\n    y = math.sqrt(2m)\n",
        3,
        19,
        &["math.sqrt of length (m) leaves a non-integral dimension exponent"],
    );
    assert_single(
        "def main() -> None !{}:\n    y = 2m ** 0.5\n",
        2,
        9,
        &["** 0.5 of length (m) leaves a non-integral dimension exponent"],
    );
}

#[test]
fn agreeing_dimensions_check_clean() {
    assert_clean(&[(
        "main",
        "import math\n\
         struct Particle:\n    radius: Quantity[nm]\n\
         def diffuse(d: Quantity[um^2/s]) -> float !{}:\n    return d.value_in(\"um^2/s\")\n\
         def accelerate(a: Quantity[m/s^2]) -> float !{}:\n    return a.value_si\n\
         def span(x: Quantity[m]) -> float !{}:\n    return x.value_in(\"nm\")\n\
         def ratio(r: float) -> float !{}:\n    return r\n\
         def potential(v: Quantity[V]) -> Quantity[mV] !{}:\n    return v.to(\"mV\")\n\
         def side(area: Quantity[m^2]) -> Quantity[m] !{}:\n    return math.sqrt(area)\n\
         def main() -> None !{}:\n\
         \x20   a = diffuse(Quantity(2.16e-10, \"m^2/s\"))\n\
         \x20   b = accelerate(9.81m / 1s^2)\n\
         \x20   c = span((4m^2) ** 0.5)\n\
         \x20   d = ratio(2s / 1s)\n\
         \x20   e = potential(-70mV)\n\
         \x20   f = side(4m^2)\n\
         \x20   p = Particle(radius=2.5nm)\n\
         \x20   g = span(max(2m, 3m))\n\
         \x20   h = 2s < 2500ms\n\
         \x20   k = span(2m + 3nm)\n\
         \x20   m = ratio(math.exp(2m / 1nm))\n",
    )]);
}

#[test]
fn unknown_dimensions_never_error() {
    assert_clean(&[(
        "main",
        "def any_quantity(x: Quantity) -> Quantity[m] !{}:\n    return x\n\
         def square(x: Quantity) -> float !{}:\n    y = x * x\n    return 1.0\n\
         def main() -> None !{}:\n\
         \x20   q = any_quantity(2s)\n\
         \x20   u = Quantity(1.0, \"furlong\")\n\
         \x20   w = 2s.to(\"fortnight\")\n",
    )]);
}

#[test]
fn imported_std_units_constants_and_helpers_carry_their_dimensions() {
    assert_clean(&[(
        "main",
        "from std.units import k_B, kT, celsius\n\
         def energy(e: Quantity[J]) -> float !{}:\n    return e.value_si\n\
         def temperature(t: Quantity[K]) -> float !{}:\n    return t.to_celsius()\n\
         def main() -> None !{}:\n\
         \x20   a = energy(k_B * 310K)\n\
         \x20   b = energy(kT(310K))\n\
         \x20   c = temperature(celsius(37.0))\n",
    )]);
    assert_single(
        "from std.units import k_B\n\
         def energy(e: Quantity[J]) -> float !{}:\n    return e.value_si\n\
         def main() -> None !{}:\n    a = energy(k_B)\n",
        5,
        16,
        &["argument 1 (`e`) of `energy` expects `Quantity[J]` — energy (J), got entropy (J/K)"],
    );
    assert_single(
        "from std.units import kT\n\
         def main() -> None !{}:\n    a = kT(2nm)\n",
        3,
        12,
        &[
            "argument 1 (`temperature`) of `kT` expects `Quantity[K]`",
            "got length (m)",
        ],
    );
}

#[test]
fn imported_project_bindings_carry_their_dimensions() {
    let diagnostics = check_project(&[
        ("consts", "pub DIFFUSIVITY = Quantity(1e-9, \"m^2/s\")\n"),
        (
            "main",
            "from consts import DIFFUSIVITY as D\n\
             def wait(t: Quantity[s]) -> float !{}:\n    return t.value_si\n\
             def main() -> None !{}:\n    a = wait(D)\n",
        ),
    ]);
    let seen = messages(&diagnostics);
    assert_eq!(diagnostics.len(), 1, "{seen:#?}");
    assert!(
        diagnostics[0]
            .message
            .contains("argument 1 (`t`) of `wait` expects `Quantity[s]` — time (s), got"),
        "{seen:#?}"
    );
    assert!(diagnostics[0].file.ends_with("main.sema"), "{seen:#?}");
}

#[test]
fn quantity_equality_across_dimensions_is_a_check_error() {
    assert_single(
        "def main() -> None !{}:\n    x = 1m == 1s\n",
        2,
        9,
        &["cannot compare length (m) with time (s)"],
    );
    assert_single(
        "def main() -> None !{}:\n    x = 2s != 0\n",
        2,
        9,
        &["cannot compare time (s) with a plain number"],
    );
    assert_clean(&[(
        "main",
        "def main() -> None !{}:\n    x = 1m == 100cm\n    y = 1m == None\n",
    )]);
}

#[test]
fn dimension_exponent_overflow_is_a_check_error_not_a_panic() {
    assert_single(
        "def main() -> None !{}:\n    x = 1m ** 32767\n    y = x + 1s\n",
        2,
        9,
        &["exceeds the dimension exponent bound ±64"],
    );
    assert_single(
        "def main() -> None !{}:\n    x = 1m ** -32768\n",
        2,
        9,
        &["exceeds the dimension exponent bound ±64"],
    );
    assert_single(
        "def main() -> None !{}:\n    x = 1m ** 40\n    y = x * x\n",
        3,
        9,
        &["exceeds the dimension exponent bound ±64"],
    );
}

#[test]
fn multi_argument_math_on_quantities_is_a_check_error() {
    assert_single(
        "import math\n\ndef main() -> None !{}:\n    x = math.hypot(3m, 4m)\n",
        4,
        20,
        &["math.hypot requires a dimensionless argument, got length (m)"],
    );
    assert_single(
        "import math\n\ndef main() -> None !{}:\n    x = math.floor(1.5m)\n",
        4,
        20,
        &["math.floor requires a dimensionless argument"],
    );
}

#[test]
fn literal_unit_constructors_of_every_si_derived_unit_infer_their_dimension() {
    assert_single(
        "def main() -> None !{}:\n    x = Quantity(1, \"Bq\") + 1s\n",
        2,
        9,
        &["cannot add time (s) to frequency (1/s)"],
    );
    assert_clean(&[(
        "main",
        "def main() -> None !{}:\n    x = Quantity(1, \"Gy\") + Quantity(2, \"mSv\")\n",
    )]);
}
