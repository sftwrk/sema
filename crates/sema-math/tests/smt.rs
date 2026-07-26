//! W4 SMT/CSP release gate: QF_LIA/QF_LRA `unsat` reports produced by asserting
//! the NEGATION, with integrity-replayed but explicitly unverified evidence;
//! false claims produce counterexamples replayed by exact substitution in our
//! own evaluator; 500 seeded bounded CSPs are cross-checked against Z3 model
//! sets under explicit domain bounds; corrupt evidence mutations are
//! rejected.
//!
//! Upstream solver: the z3 binary named by `SEMA_Z3`. There is no compiled-in
//! default path, because an SMT report only means something when the operator
//! can name the exact prover that produced it. Tests needing the upstream skip
//! when `SEMA_Z3` is unset and FAIL when it is set but unusable, so a broken
//! gate can never look like an absent one. CI exports `SEMA_Z3`
//! (`.github/workflows/release-gate.yml`), so the release gate still runs the
//! whole upstream lane (release contract §3.2/§5).

use std::collections::BTreeMap;

use num_bigint::BigInt;
use num_rational::BigRational;
use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, MathExpr};
use sema_core::parser;
use sema_math::{
    csp_z3_completeness, csp_z3_model_set, eval_claim_exact, prove_claim_with, solve_finite_csp,
    verify_csp_certificate, verify_smt_solver_evidence, CspVar, FiniteCsp, SmtLogic,
    SmtProofResult, Z3Solver,
};

fn claim(src: &str) -> MathExpr {
    let module = parser::parse(&format!("equation claim() -> Bool:\n    return {src}\n"))
        .unwrap_or_else(|error| panic!("claim `{src}` failed to parse: {error:?}"));
    let equation = module
        .decls
        .into_iter()
        .find_map(|decl| match decl.kind {
            DeclKind::Equation(equation) => Some(*equation),
            _ => None,
        })
        .expect("equation decl");
    equation
        .body
        .into_iter()
        .find_map(|item| match item.kind {
            EqItemKind::Return(expression) => Some(expression),
            _ => None,
        })
        .expect("return item")
}

/// Bind the operator-authorized solver, or skip this test.
///
/// Skipping is keyed on `SEMA_Z3` being unset: an unconfigured machine has no
/// authorized prover, and reporting that as a verification defect would be a
/// lie. A configured-but-unusable solver still fails hard.
macro_rules! solver_or_skip {
    () => {
        match Z3Solver::configured_path() {
            None => {
                eprintln!("skipped: set SEMA_Z3 to the authorized z3 binary for this gate test");
                return;
            }
            Some(_) => Z3Solver::resolve()
                .expect("SEMA_Z3 names a solver that failed to resolve; the W4 gate needs a z3"),
        }
    };
}

fn rational(value: i64) -> BigRational {
    BigRational::from_integer(BigInt::from(value))
}

fn unverified_unsat_evidence(
    solver: &Z3Solver,
    src: &str,
    logic: SmtLogic,
) -> sema_math::SmtSolverEvidence {
    let expression = claim(src);
    match prove_claim_with(solver, &expression, logic) {
        SmtProofResult::UnverifiedUnsat { evidence } => {
            verify_smt_solver_evidence(&expression, &evidence, Some(solver.version()))
                .unwrap_or_else(|reason| panic!("`{src}` evidence failed replay: {reason}"));
            assert_eq!(evidence.version, 1);
            assert_eq!(evidence.logic, logic);
            assert_eq!(evidence.z3_version, solver.version());
            assert!(evidence.evidence_ref().starts_with(&format!(
                "sema:evidence:smt-solver:v1:{}:",
                logic.ref_name()
            )));
            evidence
        }
        other => panic!("`{src}` did not produce solver-unsat evidence over {logic:?}: {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Obligations: negation-unsat reports with integrity-replayed evidence
// ---------------------------------------------------------------------------

#[test]
fn qf_lia_obligations_report_negation_unsat_with_replayed_evidence() {
    let solver = solver_or_skip!();
    let mut reported = 0usize;

    let handcrafted = [
        // Integer-specific truth: fails over the reals.
        "(\"x\" < \"y\") implies (\"x\" + 1 <= \"y\")",
        "(\"x\" > 0) implies (\"x\" >= 1)",
        "(\"x\" + \"y\") = (\"y\" + \"x\")",
        "(\"x\" + (\"y\" + \"z\")) = ((\"x\" + \"y\") + \"z\")",
        "2*\"x\" + 3 > 2*\"x\"",
        "(\"x\" - \"x\") = 0",
        "3*\"x\" - 2*\"x\" = \"x\"",
        "(\"x\" = \"y\" and \"y\" = \"z\") implies \"x\" = \"z\"",
        "(\"x\" <= \"y\" and \"y\" <= \"x\") implies \"x\" = \"y\"",
        "not (\"x\" < \"x\")",
        "(\"x\" < \"y\" or \"x\" = \"y\") implies \"x\" <= \"y\"",
        "(2*\"x\" = 2*\"y\") implies (\"x\" = \"y\")",
        "(\"x\" != \"y\") implies (\"x\" < \"y\" or \"y\" < \"x\")",
        "(\"x\" >= 0 and \"y\" >= 0) implies (\"x\" + \"y\" >= 0)",
        "1 + 1 = 2",
        "\"x\"^1 = \"x\"",
        "\"x\"^0 = 1",
        "2^3 = 8",
        // Exact integral scientific literal in the integer logic.
        "1.5e3 = 1500",
        "10000000000000000000000000 = 10000000000000000000000000",
    ];
    for src in handcrafted {
        unverified_unsat_evidence(&solver, src, SmtLogic::QfLia);
        reported += 1;
    }

    // Family A: x > k implies x >= k+1 (integers only).
    for k in -10i64..10 {
        let (k, k1) = (literal(k), literal(k + 1));
        unverified_unsat_evidence(
            &solver,
            &format!("(\"x\" > {k}) implies (\"x\" >= {k1})"),
            SmtLogic::QfLia,
        );
        reported += 1;
    }
    // Family B: (x + k) - k = x.
    for k in 1i64..=20 {
        unverified_unsat_evidence(
            &solver,
            &format!("(\"x\" + {k}) - {k} = \"x\""),
            SmtLogic::QfLia,
        );
        reported += 1;
    }
    // Family C: k*x - (k-1)*x = x.
    for k in 2i64..=21 {
        let k1 = k - 1;
        unverified_unsat_evidence(
            &solver,
            &format!("{k}*\"x\" - {k1}*\"x\" = \"x\""),
            SmtLogic::QfLia,
        );
        reported += 1;
    }

    assert!(
        reported >= 80,
        "expected >= 80 LIA solver reports, got {reported}"
    );
    eprintln!(
        "QF_LIA solver-unsat reports with replayed evidence: {reported} ({})",
        solver.version()
    );
}

#[test]
fn qf_lra_obligations_report_negation_unsat_with_replayed_evidence() {
    let solver = solver_or_skip!();
    let mut reported = 0usize;

    let handcrafted = [
        // Density of the rationals via the midpoint — meaningless in QF_LIA.
        "(\"x\" < \"y\") implies ((\"x\" + \"y\")/2 < \"y\" and \"x\" < (\"x\" + \"y\")/2)",
        "(2*\"x\" = \"y\") implies (\"x\" = \"y\"/2)",
        "0.5*\"x\" + 0.5*\"x\" = \"x\"",
        "(\"x\" > 0.1) implies (\"x\" > 0.05)",
        "(\"x\"/3 + \"x\"/6) = \"x\"/2",
        "0.1 + 0.2 = 0.3",
        "(\"x\" < \"y\" and \"y\" < \"z\") implies \"x\" < \"z\"",
        "(\"x\" + \"y\") - \"y\" = \"x\"",
        "not (\"x\" < \"x\")",
        "10*\"x\" = 10*\"x\"",
    ];
    for src in handcrafted {
        unverified_unsat_evidence(&solver, src, SmtLogic::QfLra);
        reported += 1;
    }

    // Family: scaling preserves order for positive constants k.
    for k in 1i64..=20 {
        unverified_unsat_evidence(
            &solver,
            &format!("(\"x\" < \"y\") implies ({k}*\"x\" < {k}*\"y\")"),
            SmtLogic::QfLra,
        );
        reported += 1;
    }
    // Family: exact division round-trip x = (k*x)/k.
    for k in 1i64..=20 {
        unverified_unsat_evidence(
            &solver,
            &format!("({k}*\"x\")/{k} = \"x\""),
            SmtLogic::QfLra,
        );
        reported += 1;
    }

    assert!(
        reported >= 50,
        "expected >= 50 LRA solver reports, got {reported}"
    );
    eprintln!(
        "QF_LRA solver-unsat reports with replayed evidence: {reported} ({})",
        solver.version()
    );
}

#[test]
fn smt_solver_evidence_binds_the_negation_script() {
    let solver = solver_or_skip!();
    let evidence = unverified_unsat_evidence(&solver, "\"x\" + 1 > \"x\"", SmtLogic::QfLia);
    assert!(evidence
        .script
        .starts_with("(set-option :produce-models true)\n(set-logic QF_LIA)\n"));
    assert!(evidence.script.contains("(declare-const |x| Int)"));
    assert!(evidence.script.contains("(assert (not "));
    assert!(evidence.script.trim_end().ends_with("(check-sat)"));
}

// ---------------------------------------------------------------------------
// False claims: checked counterexamples
// ---------------------------------------------------------------------------

#[test]
fn false_claims_produce_checked_counterexamples() {
    let solver = solver_or_skip!();
    let mut disproved = 0usize;

    // LIA: x < y does not leave room for 2 over the integers.
    let expression = claim("(\"x\" < \"y\") implies (\"x\" + 2 <= \"y\")");
    match prove_claim_with(&solver, &expression, SmtLogic::QfLia) {
        SmtProofResult::Disproved { counterexample } => {
            let model: BTreeMap<String, BigRational> = counterexample.iter().cloned().collect();
            assert!(
                model.values().all(BigRational::is_integer),
                "LIA model must be integral"
            );
            // Independent replay through the public exact evaluator.
            assert_eq!(
                eval_claim_exact(&expression, SmtLogic::QfLia, &model),
                Ok(false),
                "counterexample must falsify the claim exactly"
            );
            disproved += 1;
        }
        other => panic!("false LIA claim was not disproved: {other:?}"),
    }

    // LRA: the integer-specific theorem fails over the reals, with a rational
    // witness strictly between 0 and 1.
    let expression = claim("(\"x\" > 0) implies (\"x\" >= 1)");
    match prove_claim_with(&solver, &expression, SmtLogic::QfLra) {
        SmtProofResult::Disproved { counterexample } => {
            let model: BTreeMap<String, BigRational> = counterexample.iter().cloned().collect();
            assert_eq!(
                eval_claim_exact(&expression, SmtLogic::QfLra, &model),
                Ok(false)
            );
            let x = model.get("x").expect("witness for x");
            assert!(
                x > &rational(0) && x < &rational(1),
                "witness {x} not in (0,1)"
            );
            disproved += 1;
        }
        other => panic!("false LRA claim was not disproved: {other:?}"),
    }

    // Closed false claim: empty counterexample, still checked.
    let expression = claim("1 = 2");
    match prove_claim_with(&solver, &expression, SmtLogic::QfLia) {
        SmtProofResult::Disproved { counterexample } => {
            assert!(counterexample.is_empty());
            assert_eq!(
                eval_claim_exact(&expression, SmtLogic::QfLia, &BTreeMap::new()),
                Ok(false)
            );
            disproved += 1;
        }
        other => panic!("closed false claim was not disproved: {other:?}"),
    }

    // Family: `x != k` is refuted exactly at x = k.
    for k in -8i64..=8 {
        let expression = claim(&format!("\"x\" != {}", literal(k)));
        match prove_claim_with(&solver, &expression, SmtLogic::QfLia) {
            SmtProofResult::Disproved { counterexample } => {
                assert_eq!(counterexample, vec![("x".to_string(), rational(k))]);
                let model: BTreeMap<String, BigRational> = counterexample.into_iter().collect();
                assert_eq!(
                    eval_claim_exact(&expression, SmtLogic::QfLia, &model),
                    Ok(false)
                );
                disproved += 1;
            }
            other => panic!("false claim x != {k} was not disproved: {other:?}"),
        }
    }

    assert!(
        disproved >= 20,
        "expected >= 20 checked counterexamples, got {disproved}"
    );
}

// ---------------------------------------------------------------------------
// Typed Unknown: unsupported fragments and unavailable solver
// ---------------------------------------------------------------------------

#[test]
fn unsupported_fragments_stay_typed_unknown() {
    let solver = solver_or_skip!();
    let unknown = |src: &str, logic: SmtLogic, needle: &str| match prove_claim_with(
        &solver,
        &claim(src),
        logic,
    ) {
        SmtProofResult::Unknown { reason } => assert!(
            reason.contains(needle),
            "`{src}` reason `{reason}` does not mention `{needle}`"
        ),
        other => panic!("`{src}` should be Unknown over {logic:?}, got {other:?}"),
    };

    unknown("\"x\" * \"y\" >= 0", SmtLogic::QfLia, "nonlinear");
    unknown("\"x\"^2 >= 0", SmtLogic::QfLia, "nonlinear");
    unknown(
        "\"x\" / \"y\" = 1",
        SmtLogic::QfLra,
        "division by a variable",
    );
    unknown("\"x\" / 0 = 1", SmtLogic::QfLra, "zero constant");
    unknown("(\"x\" > 0) iff (\"x\" >= 1)", SmtLogic::QfLia, "Iff");
    unknown("(\"x\" > 0) xor (\"x\" < 0)", SmtLogic::QfLia, "Xor");
    unknown("\"x\" > 0.5", SmtLogic::QfLia, "QF_LIA");
    unknown("\"x\"/2 = \"x\"/2", SmtLogic::QfLia, "non-integer");
    unknown(
        "sin(\"x\") = 0",
        SmtLogic::QfLra,
        "outside the supported linear fragment",
    );

    // The same midpoint theorem that QF_LRA proves is a typed Unknown in
    // QF_LIA (non-integer coefficients), never a silent approximation.
    unknown(
        "(\"x\" < \"y\") implies ((\"x\" + \"y\")/2 < \"y\" and \"x\" < (\"x\" + \"y\")/2)",
        SmtLogic::QfLia,
        "non-integer",
    );
}

#[test]
fn missing_solver_is_a_typed_unavailability() {
    let error = Z3Solver::resolve_with_override(Some("/nonexistent/sema-z3-gate".into()))
        .expect_err("a missing binary must not resolve");
    assert!(error.contains("z3-unavailable"), "{error}");
    assert!(error.contains("/nonexistent/sema-z3-gate"), "{error}");
    // The message must be actionable: it names the way to authorize a solver.
    assert!(error.contains("SEMA_Z3"), "{error}");
}

// ---------------------------------------------------------------------------
// Solver-evidence corruption: every mutation is rejected
// ---------------------------------------------------------------------------

#[test]
fn corrupt_smt_solver_evidence_mutations_are_rejected() {
    let solver = solver_or_skip!();
    let expression = claim("(\"x\" < \"y\") implies (\"x\" + 1 <= \"y\")");
    let SmtProofResult::UnverifiedUnsat { evidence } =
        prove_claim_with(&solver, &expression, SmtLogic::QfLia)
    else {
        panic!("gate claim must produce unverified solver-unsat evidence");
    };
    let live = solver.version();

    verify_smt_solver_evidence(&expression, &evidence, Some(live)).unwrap();

    // Script tampering.
    let mut tampered = evidence.clone();
    tampered.script = tampered.script.replace("(<= ", "(< ");
    assert!(
        verify_smt_solver_evidence(&expression, &tampered, Some(live))
            .unwrap_err()
            .contains("does not replay")
    );

    // Digest tampering.
    let mut tampered = evidence.clone();
    tampered.obligation_digest = "00".repeat(32);
    assert!(
        verify_smt_solver_evidence(&expression, &tampered, Some(live))
            .unwrap_err()
            .contains("digest")
    );

    // Version tampering.
    let mut tampered = evidence.clone();
    tampered.version = 2;
    assert!(
        verify_smt_solver_evidence(&expression, &tampered, Some(live))
            .unwrap_err()
            .contains("version")
    );

    // Logic tampering (the canonical script embeds the logic and sorts).
    let mut tampered = evidence.clone();
    tampered.logic = SmtLogic::QfLra;
    assert!(verify_smt_solver_evidence(&expression, &tampered, Some(live)).is_err());

    // Solver-identity tampering is rejected against a live expectation…
    let mut tampered = evidence.clone();
    tampered.z3_version = "Z3 version 0.0.0 - forged".into();
    assert!(
        verify_smt_solver_evidence(&expression, &tampered, Some(live))
            .unwrap_err()
            .contains("solver evidence identity")
    );
    // …and shifts the evidence reference either way.
    assert_ne!(tampered.evidence_ref(), evidence.evidence_ref());

    // A different claim does not replay someone else's evidence.
    let other = claim("(\"x\" < \"y\") implies (\"x\" + 1 <= \"y\" + 1)");
    assert!(verify_smt_solver_evidence(&other, &evidence, Some(live)).is_err());
}

#[test]
fn corrupt_csp_certificate_mutations_are_rejected() {
    let csp = FiniteCsp::new(
        vec![
            CspVar {
                name: "x".into(),
                lo: 1,
                hi: 9,
            },
            CspVar {
                name: "y".into(),
                lo: 1,
                hi: 9,
            },
        ],
        &claim("\"x\" + \"y\" = 10 and \"x\" < \"y\""),
    )
    .unwrap();
    let certificates = solve_finite_csp(&csp).unwrap();
    // ORDER KEY: ascending lexicographic assignment tuples in declaration
    // order — (1,9), (2,8), (3,7), (4,6).
    let assignments: Vec<Vec<i64>> = certificates
        .iter()
        .map(|certificate| {
            certificate
                .assignment
                .iter()
                .map(|(_, value)| *value)
                .collect()
        })
        .collect();
    assert_eq!(
        assignments,
        vec![vec![1, 9], vec![2, 8], vec![3, 7], vec![4, 6]]
    );

    for certificate in &certificates {
        verify_csp_certificate(&csp, certificate).unwrap();
    }
    let base = certificates[0].clone();

    // Out-of-domain assignment value.
    let mut tampered = base.clone();
    tampered.assignment[0].1 = 12;
    assert!(verify_csp_certificate(&csp, &tampered)
        .unwrap_err()
        .contains("escapes its declared domain"));

    // Unsatisfying (but in-domain) assignment.
    let mut tampered = base.clone();
    tampered.assignment = vec![("x".into(), 2), ("y".into(), 9)];
    assert!(verify_csp_certificate(&csp, &tampered)
        .unwrap_err()
        .contains("does not satisfy the constraint"));

    // Tampered domain bounds.
    let mut tampered = base.clone();
    tampered.vars[0].hi = 12;
    assert!(verify_csp_certificate(&csp, &tampered)
        .unwrap_err()
        .contains("domain bounds do not match"));

    // Unsupported version.
    let mut tampered = base.clone();
    tampered.version = 2;
    assert!(verify_csp_certificate(&csp, &tampered)
        .unwrap_err()
        .contains("version"));

    // Renamed variable.
    let mut tampered = base.clone();
    tampered.assignment[0].0 = "q".into();
    assert!(verify_csp_certificate(&csp, &tampered).is_err());
}

// ---------------------------------------------------------------------------
// Determinism of the CSP enumeration order
// ---------------------------------------------------------------------------

#[test]
fn csp_enumeration_order_is_deterministic_and_declaration_driven() {
    let constraint = claim("\"a\" + \"b\" >= 3");
    let vars = vec![
        CspVar {
            name: "a".into(),
            lo: 1,
            hi: 2,
        },
        CspVar {
            name: "b".into(),
            lo: 1,
            hi: 2,
        },
    ];
    let csp = FiniteCsp::new(vars.clone(), &constraint).unwrap();
    let first = solve_finite_csp(&csp).unwrap();
    let second = solve_finite_csp(&csp).unwrap();
    assert_eq!(first, second, "enumeration must be reproducible");
    let tuples: Vec<Vec<i64>> = first
        .iter()
        .map(|certificate| {
            certificate
                .assignment
                .iter()
                .map(|(_, value)| *value)
                .collect()
        })
        .collect();
    // DFS in declaration order, domains ascending: (1,2), (2,1), (2,2).
    assert_eq!(tuples, vec![vec![1, 2], vec![2, 1], vec![2, 2]]);

    // Reversing the declaration order reorders solutions by the same key.
    let reversed = FiniteCsp::new(vec![vars[1].clone(), vars[0].clone()], &constraint).unwrap();
    let tuples: Vec<Vec<i64>> = solve_finite_csp(&reversed)
        .unwrap()
        .iter()
        .map(|certificate| {
            certificate
                .assignment
                .iter()
                .map(|(_, value)| *value)
                .collect()
        })
        .collect();
    assert_eq!(tuples, vec![vec![1, 2], vec![2, 1], vec![2, 2]]);
}

// ---------------------------------------------------------------------------
// THE 500-CSP gate: seeded problems cross-checked against Z3 model sets
// ---------------------------------------------------------------------------

/// xorshift64* — deterministic, seeded, documented. Never zero-seeded.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    fn range_i64(&mut self, lo: i64, hi: i64) -> i64 {
        lo + self.below((hi - lo + 1) as u64) as i64
    }
}

/// Renders `value` as parser-safe source (negatives parenthesized as `0 - n`).
fn literal(value: i64) -> String {
    if value < 0 {
        format!("(0 - {})", value.unsigned_abs())
    } else {
        value.to_string()
    }
}

fn generated_atom(rng: &mut Rng, names: &[&str]) -> String {
    let mut used: Vec<&str> = names
        .iter()
        .copied()
        .filter(|_| rng.below(2) == 0)
        .collect();
    if used.is_empty() {
        used.push(names[rng.below(names.len() as u64) as usize]);
    }
    let mut lhs = String::new();
    for (index, name) in used.iter().enumerate() {
        let coefficient = loop {
            let candidate = rng.range_i64(-3, 3);
            if candidate != 0 {
                break candidate;
            }
        };
        if index == 0 {
            lhs = format!("{}*\"{name}\"", literal(coefficient));
        } else if coefficient < 0 {
            lhs = format!("{lhs} - {}*\"{name}\"", coefficient.unsigned_abs());
        } else {
            lhs = format!("{lhs} + {coefficient}*\"{name}\"");
        }
    }
    let op = ["=", "!=", "<", "<=", ">", ">="][rng.below(6) as usize];
    format!("({lhs} {op} {})", literal(rng.range_i64(-8, 8)))
}

fn generated_formula(rng: &mut Rng, names: &[&str], depth: u32) -> String {
    if depth == 0 {
        return generated_atom(rng, names);
    }
    match rng.below(4) {
        0 => format!(
            "({} and {})",
            generated_formula(rng, names, depth - 1),
            generated_formula(rng, names, depth - 1)
        ),
        1 => format!(
            "({} or {})",
            generated_formula(rng, names, depth - 1),
            generated_formula(rng, names, depth - 1)
        ),
        2 => format!(
            "({} implies {})",
            generated_formula(rng, names, depth - 1),
            generated_formula(rng, names, depth - 1)
        ),
        _ => format!("(not {})", generated_formula(rng, names, depth - 1)),
    }
}

#[test]
fn five_hundred_seeded_csps_match_z3_model_sets() {
    const TOTAL: usize = 500;
    const SEED: u64 = 0x5345_4D41_5734_4353; // "SEMAW4CS"
    const LITERAL_SAMPLE_STRIDE: usize = 6;
    const LITERAL_MODEL_BOUND: usize = 48;

    let solver = solver_or_skip!();
    let mut rng = Rng(SEED);
    let all_names = ["x", "y", "z"];
    let (mut satisfiable, mut unsatisfiable, mut literal_checked, mut total_models) =
        (0usize, 0usize, 0usize, 0usize);

    for index in 0..TOTAL {
        let var_count = 2 + rng.below(2) as usize;
        let names = &all_names[..var_count];
        let vars: Vec<CspVar> = names
            .iter()
            .map(|name| {
                let lo = rng.range_i64(-6, 0);
                let hi = lo + rng.range_i64(2, 6);
                CspVar {
                    name: (*name).into(),
                    lo,
                    hi,
                }
            })
            .collect();
        let depth = 1 + rng.below(2) as u32;
        let source = generated_formula(&mut rng, names, depth);
        let constraint = claim(&source);
        let csp = FiniteCsp::new(vars, &constraint)
            .unwrap_or_else(|reason| panic!("CSP #{index} `{source}` rejected: {reason}"));

        // Deterministic enumeration; every accepted solution carries an
        // internally verified certificate — replay each again from here.
        let certificates = solve_finite_csp(&csp)
            .unwrap_or_else(|reason| panic!("CSP #{index} enumeration failed: {reason}"));
        for certificate in &certificates {
            verify_csp_certificate(&csp, certificate)
                .unwrap_or_else(|reason| panic!("CSP #{index} certificate rejected: {reason}"));
        }
        total_models += certificates.len();
        if certificates.is_empty() {
            unsatisfiable += 1;
        } else {
            satisfiable += 1;
        }

        // Completeness against the upstream: z3 must find NO model outside the
        // enumerated set under the explicit domain bounds.
        csp_z3_completeness(&solver, &csp, &certificates).unwrap_or_else(|reason| {
            panic!("CSP #{index} `{source}` failed the z3 completeness cross-check: {reason}")
        });

        // Deterministic subsample: literal z3 model-set enumeration compared
        // as exact sets (our order key already yields sorted tuples).
        if index % LITERAL_SAMPLE_STRIDE == 0 && certificates.len() <= LITERAL_MODEL_BOUND {
            let z3_models = csp_z3_model_set(&solver, &csp, LITERAL_MODEL_BOUND)
                .unwrap_or_else(|reason| panic!("CSP #{index} z3 enumeration failed: {reason}"));
            let ours: Vec<Vec<(String, i64)>> = certificates
                .iter()
                .map(|certificate| certificate.assignment.clone())
                .collect();
            assert_eq!(
                z3_models, ours,
                "CSP #{index} `{source}`: z3 model set differs from the enumerated set"
            );
            literal_checked += 1;
        }
    }

    assert_eq!(satisfiable + unsatisfiable, TOTAL);
    assert!(satisfiable > 0, "generator produced no satisfiable CSPs");
    assert!(
        unsatisfiable > 0,
        "generator produced no unsatisfiable CSPs"
    );
    assert!(
        literal_checked >= 40,
        "literal z3 cross-checks: {literal_checked}"
    );
    eprintln!(
        "500-CSP gate: {satisfiable} sat / {unsatisfiable} unsat, {total_models} total models, \
         {literal_checked} literal z3 set comparisons, upstream: {}",
        solver.version()
    );
}

// ---------------------------------------------------------------------------
// CSP construction bounds stay typed
// ---------------------------------------------------------------------------

#[test]
fn csp_bounds_are_typed() {
    let constraint = claim("\"x\" > 0");
    // Empty domain.
    assert!(FiniteCsp::new(
        vec![CspVar {
            name: "x".into(),
            lo: 3,
            hi: 1
        }],
        &constraint
    )
    .unwrap_err()
    .contains("empty domain"));
    // Undeclared constraint variable.
    assert!(FiniteCsp::new(
        vec![CspVar {
            name: "y".into(),
            lo: 0,
            hi: 1
        }],
        &constraint
    )
    .unwrap_err()
    .contains("undeclared CSP variable"));
    // Search-space ceiling.
    assert!(FiniteCsp::new(
        vec![
            CspVar {
                name: "x".into(),
                lo: 0,
                hi: 999
            },
            CspVar {
                name: "y".into(),
                lo: 0,
                hi: 999
            },
            CspVar {
                name: "z".into(),
                lo: 0,
                hi: 999
            },
        ],
        &claim("\"x\" + \"y\" + \"z\" > 0"),
    )
    .unwrap_err()
    .contains("search space"));
    // Nonlinear constraints are typed rejections, not silent drops.
    assert!(FiniteCsp::new(
        vec![
            CspVar {
                name: "x".into(),
                lo: 0,
                hi: 3
            },
            CspVar {
                name: "y".into(),
                lo: 0,
                hi: 3
            },
        ],
        &claim("\"x\" * \"y\" = 2"),
    )
    .unwrap_err()
    .contains("nonlinear"));
}

#[test]
fn replayed_csp_certificate_survives_problem_reconstruction() {
    // A certificate is replayable evidence: rebuild the SAME problem from
    // source and verify the stored certificate against the reconstruction.
    let build = || {
        FiniteCsp::new(
            vec![
                CspVar {
                    name: "x".into(),
                    lo: -2,
                    hi: 4,
                },
                CspVar {
                    name: "y".into(),
                    lo: -3,
                    hi: 3,
                },
            ],
            &claim("(2*\"x\" - \"y\" <= 4) and (\"x\" + \"y\" != 0)"),
        )
        .unwrap()
    };
    let certificates = solve_finite_csp(&build()).unwrap();
    assert!(!certificates.is_empty());
    let reconstructed = build();
    for certificate in &certificates {
        verify_csp_certificate(&reconstructed, certificate).unwrap();
    }
    // And the enumeration is bitwise reproducible across reconstructions.
    assert_eq!(solve_finite_csp(&build()).unwrap(), certificates);
}
