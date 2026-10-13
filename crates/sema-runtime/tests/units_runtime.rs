//! D-8 units of measure at run time (LANGUAGE §5.55, D154–D158): prefixed
//! literals, unit expressions, dimension-checked arithmetic and math,
//! conversion and printing, the JSON codec, `std.units` constants,
//! `Quantity[...]` call-boundary checks, and the equation boundary rule.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use sema_runtime::Value;

static NEXT_PROJECT: AtomicU64 = AtomicU64::new(0);

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(label: &str, source: &str) -> Self {
        let unique = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("units-{label}-{}-{unique}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        let package = format!("units_{}_{unique}", label.replace('-', "_"));
        fs::write(
            root.join("sema.toml"),
            format!("[package]\nname = \"{package}\"\nversion = \"0.1.0\"\n\n[engine]\nseed = 42\ndeterministic = true\n"),
        )
        .unwrap();
        fs::write(root.join("src/main.sema"), source).unwrap();
        Self { root }
    }

    fn run_value(&self) -> Value {
        match sema_runtime::run_project(&self.root) {
            Ok(outcome) => outcome.main_result,
            Err(error) => panic!("run failed: {error}"),
        }
    }

    fn run_error(&self) -> String {
        match sema_runtime::run_project(&self.root) {
            Err(error) => error,
            Ok(outcome) => panic!(
                "run unexpectedly succeeded: {}",
                outcome.main_result.display()
            ),
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// `main` returning `[str(e) for e in exprs]`.
fn strings(label: &str, exprs: &[&str]) -> Vec<String> {
    let body = exprs
        .iter()
        .map(|e| format!("str({e})"))
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!(
        "import math\nfrom std.units import celsius\n\ndef main() -> list[str] !{{}}:\n    return [{body}]\n"
    );
    let value = Project::new(label, &source).run_value();
    let Value::List(items) = value else {
        panic!("not a list")
    };
    let items = items.borrow();
    items.iter().map(|item| item.text().to_string()).collect()
}

fn error_of(label: &str, body: &str) -> String {
    Project::new(
        label,
        &format!("import math\n\ndef main() -> any !{{}}:\n    return {body}\n"),
    )
    .run_error()
}

#[test]
fn every_literal_form_evaluates_to_its_quantity() {
    let printed = strings(
        "literals",
        &[
            "2.5nm",
            "310K",
            "5mM",
            "1.2kDa",
            "30pS",
            "-70mV",
            "1e-10m",
            "2m^2",
            "1s^-1",
            "3µM",
            "4uM",
            "1.5Å",
            "2angstrom",
            "10kΩ",
            "250ms",
            "5min",
            "2h",
            "1day",
            "1atm",
            "4mol",
            "2cd",
            "101Pa",
            "1Mm",
            "3pF",
            "7fA",
            "2kcal",
            "1meV",
        ],
    );
    assert_eq!(
        printed,
        [
            "2.5 nm",
            "310 K",
            "5 mM",
            "1.2 kDa",
            "30 pS",
            "-70 mV",
            "1e-10 m",
            "2 m^2",
            "1 s^-1",
            "3 µM",
            "4 uM",
            "1.5 Å",
            "2 angstrom",
            "10 kΩ",
            "250 ms",
            "5 min",
            "2 h",
            "1 day",
            "1 atm",
            "4 mol",
            "2 cd",
            "101 Pa",
            "1 Mm",
            "3 pF",
            "7 fA",
            "2 kcal",
            "1 meV",
        ]
    );
    // The SI magnitudes behind the disambiguation table.
    let source = "def main() -> list[float] !{}:\n    return [5mM.value_si, 1Mm.value_si, 1ms.value_si, 1mS.value_si, 1min.value_si, 1mol.value_si, 1kDa.value_si, 1kg.value_si, 1uM.value_si, 1Å.value_si]\n";
    let value = Project::new("magnitudes", source).run_value();
    assert_eq!(
        value.display(),
        "[5.0, 1000000.0, 0.001, 0.001, 60.0, 1.0, 0.0000000000000000000000016605390666, 1.0, 0.001, 0.0000000001]"
    );
}

#[test]
fn unit_expressions_construct_and_convert() {
    let printed = strings(
        "expressions",
        &[
            "Quantity(2.16e-10, \"m^2/s\")",
            "Quantity(2.16e-10, \"m^2/s\").to(\"um^2/s\")",
            "Quantity(2.16e-10, \"m^2/s\").value_in(\"um^2/s\")",
            "Quantity(1e8, \"M^-1*s^-1\")",
            "Quantity(1e8, \"M^-1*s^-1\").value_si",
            "Quantity(8.314, \"J/(mol*K)\").to(\"kcal/mol/K\")",
            "Quantity(1, \"kg m^2 / s^2\").to(\"J\")",
            "Quantity(1, \"kg·m^2·s^-2\").unit",
            "Quantity(0.5, \"1\")",
            "Quantity(1.0, \"rad\")",
        ],
    );
    assert_eq!(
        printed,
        [
            "2.16e-10 m^2/s",
            "216 um^2/s",
            "216.0",
            "100000000 M^-1*s^-1",
            "100000.0",
            "0.00198709369025 kcal/mol/K",
            "1 J",
            "kg·m^2·s^-2",
            "0.5",
            "1.0",
        ]
    );
    for (expr, needle) in [
        (
            "Quantity(1.0, \"furlong\")",
            "UnitError: unknown unit `furlong`",
        ),
        ("Quantity(1.0, \"m//s\")", "UnitError"),
        ("Quantity(1.0, \"degC\")", "celsius("),
        (
            "2nm.to(\"s\")",
            "DimensionError: cannot convert length (m) to time (s)",
        ),
        (
            "2nm.value_in(\"kg\")",
            "DimensionError: cannot convert length (m) to mass (kg)",
        ),
    ] {
        let error = error_of("bad-unit", expr);
        assert!(error.contains(needle), "{expr}: {error}");
    }
}

#[test]
fn arithmetic_is_dimension_checked_and_prints_readably() {
    let printed = strings(
        "arithmetic",
        &[
            "1.5s + 250ms",
            "250ms + 1.5s",
            "2.5nm + 3Å",
            "2 * 1s",
            "1s / 4",
            "1 / 2s",
            "9.81m / 1s^2",
            "90s / 1.5s",
            "(4m^2) ** 0.5",
            "math.sqrt(4m^2)",
            "2nm ** 2",
            "5mM * 1L",
            "(5mM * 1L).to(\"umol\")",
            "Quantity(1e8, \"M^-1*s^-1\") * 5uM",
            "abs(-70mV)",
            "sum([1s, 250ms])",
            "mean([1nm, 3nm])",
            "max([1nm, 2angstrom])",
            "min(1nm, 2angstrom)",
            "1km == 1000m",
            "1nm < 1um",
        ],
    );
    assert_eq!(
        printed,
        [
            "1.75 s",
            "1750 ms",
            "2.8 nm",
            "2 s",
            "0.25 s",
            "0.5 1/s",
            "9.81 m/s^2",
            "60.0",
            "2 m",
            "2 m",
            "4e-18 m^2",
            "0.005 mol",
            "5000 umol",
            "500 1/s",
            "70 mV",
            "1.25 s",
            "2 nm",
            "1 nm",
            "2 angstrom",
            "true",
            "true",
        ]
    );
    for (expr, needle) in [
        (
            "2s + 3nm",
            "DimensionError: cannot add length (m) to time (s)",
        ),
        (
            "2s - 3nm",
            "DimensionError: cannot subtract length (m) from time (s)",
        ),
        (
            "2s < 3nm",
            "DimensionError: cannot compare time (s) with length (m)",
        ),
        (
            "1s + 1",
            "DimensionError: cannot add a plain number to time (s)",
        ),
        (
            "1 - 1s",
            "DimensionError: cannot subtract a plain number from time (s)",
        ),
        (
            "5mM < 3",
            "DimensionError: cannot compare concentration (mol/m^3) with a plain number",
        ),
        (
            "2m ** 0.5",
            "DimensionError: ** 0.5 of length (m) leaves a non-integral dimension exponent",
        ),
        ("math.sqrt(2m)", "DimensionError: math.sqrt of length (m)"),
        (
            "math.exp(2nm)",
            "DimensionError: math.exp requires a dimensionless argument, got length (m)",
        ),
        (
            "math.sin(1s)",
            "DimensionError: math.sin requires a dimensionless argument",
        ),
        (
            "sum([1s, 1m])",
            "DimensionError: cannot add length (m) to time (s)",
        ),
        (
            "max([1s, 1m])",
            "DimensionError: cannot compare length (m) with time (s)",
        ),
    ] {
        let error = error_of("dimension", expr);
        assert!(error.contains(needle), "{expr}: {error}");
    }
    // Dimensionless results are plain numbers that work everywhere floats do.
    let value = Project::new(
        "dimensionless",
        "import math\n\ndef main() -> float !{}:\n    return math.exp(2nm / 1nm)\n",
    )
    .run_value();
    assert!((value.as_f64().unwrap() - 2f64.exp()).abs() < 1e-12);
}

#[test]
fn temperature_is_kelvin_with_explicit_celsius_conversions() {
    let printed = strings(
        "celsius",
        &[
            "celsius(37.0)",
            "(310.15K).to_celsius()",
            "celsius(-273.15)",
            "(1mK).value_si",
        ],
    );
    assert_eq!(printed, ["310.15 K", "37.0", "0 K", "0.001"]);
    assert!(error_of("to-celsius-length", "2m.to_celsius()")
        .contains("DimensionError: cannot convert length (m) to temperature (K)"));
    assert!(Project::new(
        "celsius-floor",
        "from std.units import celsius\n\ndef main() -> any !{}:\n    return celsius(-300.0)\n"
    )
    .run_error()
    .contains("ContractViolation"));
}

#[test]
fn std_units_constants_are_codata_2018_quantities() {
    let source = "from std.units import c_light, h_planck, hbar, e_charge, k_B, N_A, R, F_faraday, epsilon_0, mu_0, G_newton, m_e, m_p, m_u, g_n, kT\n\ndef main() -> list[any] !{}:\n    return [str(c_light), str(h_planck), str(hbar), str(e_charge), str(k_B), str(N_A), str(R), str(F_faraday), str(epsilon_0), str(mu_0), str(G_newton), str(m_e), str(m_p), str(m_u), str(g_n), str(kT(310K)), (k_B * N_A).value_in(\"J/(mol*K)\"), dimension_check(R, \"J/(mol*K)\"), str(physical_constant(\"k_B\"))]\n";
    let value = Project::new("constants", source).run_value();
    assert_eq!(
        value.display(),
        "[\"299792458 m/s\", \"6.62607015e-34 J*s\", \"1.05457181765e-34 J*s\", \"1.602176634e-19 C\", \"1.380649e-23 J/K\", \"6.02214076e23 1/mol\", \"8.31446261815 J/(mol*K)\", \"96485.3321233 C/mol\", \"8.8541878128e-12 F/m\", \"1.25663706212e-6 N/A^2\", \"6.6743e-11 m^3/(kg*s^2)\", \"9.1093837015e-31 kg\", \"1.67262192369e-27 kg\", \"1.6605390666e-27 kg\", \"9.80665 m/s^2\", \"4.2800119e-21 J\", 8.31446261815324, true, \"1.380649e-23 J/K\"]"
    );
    let error = error_of("unknown-constant", "physical_constant(\"c\")");
    assert!(
        error.contains("unknown physical constant `c`; known: c_light"),
        "{error}"
    );
    assert!(Project::new(
        "kt-dimension",
        "from std.units import kT\n\ndef main() -> any !{}:\n    return kT(2m)\n"
    )
    .run_error()
    .contains("DimensionError: argument 'temperature' for kT() has the wrong dimension"));
}

#[test]
fn annotated_dimensions_are_checked_at_call_boundaries() {
    let program = |call: &str| {
        format!(
            "import math\n\nstruct Channel:\n    conductance: Quantity[S]\n\ndef diffuse(d: Quantity[m^2/s], t: Quantity[s]) -> Quantity[m] !{{}}:\n    return math.sqrt(2.0 * d * t)\n\ndef bad_return(x: Quantity) -> Quantity[J] !{{}}:\n    return x\n\ndef ratio(x: Quantity[1]) -> float !{{}}:\n    return x\n\ndef main() -> any !{{}}:\n    return {call}\n"
        )
    };
    let ok = Project::new("boundary-ok", &program("[str(diffuse(Quantity(2.16e-10, \"m^2/s\"), 1ms).to(\"um\")), str(Channel(conductance=30pS).conductance), ratio(2nm / 1nm), ratio(3)]")).run_value();
    assert_eq!(ok.display(), "[\"0.657267069006 um\", \"30 pS\", 2.0, 3.0]");
    for (call, needle) in [
        (
            "diffuse(2nm, 1ms)",
            "DimensionError: argument 'd' for diffuse() has the wrong dimension: expected Quantity[m^2/s] — diffusivity (m^2/s), got length (m) (2 nm)",
        ),
        ("diffuse(Quantity(1.0, \"m^2/s\"), 3.0)", "DimensionError: argument 't' for diffuse() has the wrong dimension: expected Quantity[s] — time (s), got float (3.0), which has no dimension"),
        ("bad_return(2nm)", "DimensionError: bad_return() returned the wrong dimension: expected Quantity[J] — energy (J), got length (m) (2 nm)"),
        ("Channel(conductance=30pF)", "DimensionError: field 'conductance' of Channel has the wrong dimension: expected Quantity[S] — conductance (S), got capacitance (F) (30 pF)"),
        ("ratio(2nm)", "DimensionError: argument 'x' for ratio() has the wrong dimension: expected Quantity[1]"),
    ] {
        let error = Project::new("boundary", &program(call)).run_error();
        assert!(error.contains(needle), "{call}: {error}");
    }
}

#[test]
fn json_codec_round_trips_value_and_unit() {
    for (expr, expected) in [
        (
            "2.5nm",
            r#"{"$sema.codec":1,"$sema.type":"quantity","$sema.value":{"value":2.5,"unit":"nm"}}"#,
        ),
        (
            "-70mV",
            r#"{"$sema.codec":1,"$sema.type":"quantity","$sema.value":{"value":-70.0,"unit":"mV"}}"#,
        ),
        (
            "Quantity(2.16e-10, \"m^2/s\")",
            r#"{"$sema.codec":1,"$sema.type":"quantity","$sema.value":{"value":0.000000000216,"unit":"m^2/s"}}"#,
        ),
        (
            "9.81m / 1s^2",
            r#"{"$sema.codec":1,"$sema.type":"quantity","$sema.value":{"value":9.81,"unit":"m/s^2"}}"#,
        ),
    ] {
        let value = Project::new(
            "json",
            &format!("def main() -> any !{{}}:\n    return {expr}\n"),
        )
        .run_value();
        let encoded = sema_runtime::encode_json(&value).unwrap();
        assert_eq!(encoded, expected, "{expr}");
        let decoded = sema_runtime::parse_json(&encoded).unwrap();
        assert!(value.eq_val(&decoded), "{expr}");
        assert_eq!(decoded.display(), value.display(), "{expr}");
        assert_eq!(
            sema_runtime::encode_json(&decoded).unwrap(),
            encoded,
            "{expr}"
        );
    }
    for malformed in [
        r#"{"$sema.codec":1,"$sema.type":"quantity","$sema.value":{"value":1.0}}"#,
        r#"{"$sema.codec":1,"$sema.type":"quantity","$sema.value":{"value":"1","unit":"m"}}"#,
        r#"{"$sema.codec":1,"$sema.type":"quantity","$sema.value":{"value":1.0,"unit":"furlong"}}"#,
    ] {
        assert!(sema_runtime::parse_json(malformed).is_err(), "{malformed}");
    }
}

#[test]
fn equations_take_plain_numbers_at_the_boundary() {
    let source = "equation double(x) -> any:\n    return 2 * x\n\ndef main() -> any !{}:\n    return [double(2.5nm.value_in(\"nm\")), str(Quantity(double(2.5nm.value_in(\"nm\")), \"nm\"))]\n";
    assert_eq!(
        Project::new("equation-ok", source).run_value().display(),
        "[5.0, \"5 nm\"]"
    );
    let error = Project::new(
        "equation-quantity",
        "equation double(x) -> any:\n    return 2 * x\n\ndef main() -> any !{}:\n    return double(2.5nm)\n",
    )
    .run_error();
    assert!(
        error.contains("DimensionError: argument 'x' for equation double() is the quantity 2.5 nm (length (m)); equations compute on plain numbers — pass its magnitude in a chosen unit, e.g. `x.value_in(\"nm\")`"),
        "{error}"
    );
    let nested = Project::new(
        "equation-list",
        "equation total(xs) -> any:\n    return xs[0] + xs[1]\n\ndef main() -> any !{}:\n    return total([1nm, 2nm])\n",
    )
    .run_error();
    assert!(
        nested.contains("DimensionError: argument 'xs' for equation total()"),
        "{nested}"
    );
    let block = Project::new(
        "equation-block",
        "def main() -> any !{}:\n    d = 2nm\n    equation:\n        y := d * 2\n    return y\n",
    )
    .run_error();
    assert!(
        block.contains("DimensionError: `d` in an equation block is the quantity 2 nm"),
        "{block}"
    );
}

#[test]
fn pub_module_bindings_export_after_their_module_runs() {
    let unique = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
    let project = Project::new(
        &format!("pub-binding-{unique}"),
        "from params import gap, scale\nimport params\n\ndef main() -> list[str] !{}:\n    return [str(gap), str(scale), str(params.gap)]\n",
    );
    fs::write(
        project.root.join("src/params.sema"),
        "pub gap = 2.5nm\npub scale: float = 2.0\nhidden = 1\n",
    )
    .unwrap();
    assert_eq!(
        project.run_value().display(),
        "[\"2.5 nm\", \"2.0\", \"2.5 nm\"]"
    );
    fs::write(
        project.root.join("src/main.sema"),
        "from params import hidden\n\ndef main() -> int !{}:\n    return hidden\n",
    )
    .unwrap();
    let error = project.run_error();
    assert!(error.contains("hidden") && error.contains("pub"), "{error}");
    fs::write(project.root.join("src/params.sema"), "pub print(1)\n").unwrap();
    assert!(project.run_error().contains("binds no exportable name"));
}

#[test]
fn min_max_over_mixed_quantities_and_plain_values_raise_typed_errors() {
    for (expr, needle) in [
        (
            "min([1, 2, 3m])",
            "DimensionError: cannot compare length (m) with a plain number",
        ),
        (
            "max(1, 2, 3s)",
            "DimensionError: cannot compare time (s) with a plain number",
        ),
        (
            "max(\"a\", \"b\", 1s)",
            "TypeError: cannot compare a quantity with str",
        ),
    ] {
        let error = error_of("min-max-mixed", expr);
        assert!(error.contains(needle), "{expr}: {error}");
    }
}

#[test]
fn dimension_exponents_are_bounded_and_never_overflow_display() {
    for expr in [
        "1m ** 32767",
        "1m ** -32768",
        "(1m ** 40) * (1m ** 40)",
        "(1m ** 40) / (1m ** -40)",
        "1m ** 65",
    ] {
        let error = error_of("exponent-bound", expr);
        assert!(error.contains("ResourceLimit"), "{expr}: {error}");
        assert!(error.contains("±64"), "{expr}: {error}");
    }
    assert_eq!(
        strings("exponent-edge", &["1m ** 64", "1m ** -64"]),
        ["1 m^64", "1 1/m^64"]
    );
    // The bound is exactly what the codec parses back.
    for expr in ["2m ** 64", "2m ** -64"] {
        let value = Project::new(
            "exponent-json",
            &format!("def main() -> any !{{}}:\n    return {expr}\n"),
        )
        .run_value();
        let encoded = sema_runtime::encode_json(&value).unwrap();
        let decoded = sema_runtime::parse_json(&encoded)
            .unwrap_or_else(|error| panic!("{expr}: {encoded}: {error}"));
        assert!(value.eq_val(&decoded), "{expr}: {encoded}");
    }
}

#[test]
fn quantity_equality_follows_the_comparison_dimension_rule() {
    for (expr, needle) in [
        (
            "1m == 1",
            "DimensionError: cannot compare length (m) with a plain number",
        ),
        (
            "1m != 1s",
            "DimensionError: cannot compare length (m) with time (s)",
        ),
        (
            "0 == 2s",
            "DimensionError: cannot compare time (s) with a plain number",
        ),
    ] {
        let error = error_of("quantity-eq", expr);
        assert!(error.contains(needle), "{expr}: {error}");
    }
    assert_eq!(
        strings(
            "quantity-eq-ok",
            &["1m == 100cm", "1m != 2m", "1m == None", "1s != \"1s\""]
        ),
        ["true", "true", "false", "true"]
    );
}

#[test]
fn sorted_orders_quantities_within_one_dimension() {
    assert_eq!(
        strings("sorted-quantities", &["sorted([2m, 1m, 3mm])"]),
        ["[3 mm, 1 m, 2 m]"]
    );
    for (expr, needle) in [
        (
            "sorted([1m, 1s])",
            "DimensionError: cannot compare time (s) with length (m)",
        ),
        (
            "sorted([1m, 2])",
            "DimensionError: cannot compare length (m) with a plain number",
        ),
    ] {
        let error = error_of("sorted-mixed", expr);
        assert!(error.contains(needle), "{expr}: {error}");
    }
}

#[test]
fn exact_derived_constants_equal_their_definitions() {
    let value = Project::new(
        "exact-constants",
        "from std.units import R, N_A, k_B, F_faraday, e_charge, hbar, h_planck\nimport math\n\ndef main() -> list[bool] !{}:\n    return [R == N_A * k_B, F_faraday == N_A * e_charge, hbar == h_planck / (2 * math.pi)]\n",
    )
    .run_value();
    assert_eq!(value.display(), "[true, true, true]");
}

#[test]
fn duration_annotations_and_multi_argument_math_raise_dimension_errors() {
    let error = Project::new(
        "duration-annotation",
        "def f(x: duration) -> duration !{}:\n    return x\n\ndef main() -> any !{}:\n    return f(2m)\n",
    )
    .run_error();
    assert!(error.contains("DimensionError"), "{error}");
    assert!(
        error.contains("expected duration — time (s), got length (m)"),
        "{error}"
    );
    for (expr, name) in [
        ("math.floor(1.5m)", "floor"),
        ("math.hypot(3m, 4m)", "hypot"),
        ("math.atan2(1m, 1s)", "atan2"),
        ("math.pow(2m, 2)", "pow"),
        ("math.log(8m, 2)", "log"),
    ] {
        let error = error_of("math-multi", expr);
        assert!(
            error.contains(&format!(
                "DimensionError: math.{name} requires a dimensionless argument"
            )),
            "{expr}: {error}"
        );
    }
}

#[test]
fn every_coherent_si_derived_unit_constructs() {
    assert_eq!(
        strings(
            "derived-units",
            &[
                "Quantity(1, \"Bq\")",
                "Quantity(2, \"mGy\")",
                "Quantity(3, \"Sv\")",
                "Quantity(4, \"kat\")",
                "Quantity(5, \"lm\")",
                "Quantity(6, \"lx\")",
                "Quantity(1, \"sr\")"
            ],
        ),
        ["1 Bq", "2 mGy", "3 Sv", "4 kat", "5 lm", "6 lx", "1.0"]
    );
}
