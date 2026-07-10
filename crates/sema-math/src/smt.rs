//! Trusted SMT boundary (W4 items 3–4): bounded QF_LIA/QF_LRA obligations and
//! finite-CSP certificates, cross-checked through the pinned external Z3.
//!
//! Fragment: quantifier-free claims built from integer/real *linear* arithmetic
//! (`+`, `-`, scalar `*`, division by a nonzero constant), the comparisons
//! `= != < <= > >=`, and the connectives `and`/`or`/`not`/`implies`. Everything
//! else (nonlinear products, `iff`/`xor`, floor-division/modulo, functions,
//! quantifiers, …) returns a typed `Unknown(reason)` — never an approximation.
//!
//! Trust model mirrors `proof_producer`/`proof_checker`:
//! - [`emit`] lowers a claim into a canonical exact linear IR and a canonical
//!   SMT-LIB2 script (deterministic: variables in lexicographic byte order,
//!   atoms normalized to `term <cmp> 0`).
//! - [`z3run`] drives the *untrusted* external producer: the pinned Z3 binary
//!   (`SEMA_Z3` override, else `/Users/xpitfire/miniforge3/bin/z3`); absent ⇒
//!   typed `Unknown("z3-unavailable…")`, fail closed. Every invocation is
//!   bounded (soft `-t` per query, hard `-T` per process, script and output
//!   byte ceilings).
//! - [`checker`] alone constructs `Proved`/`Disproved`. A claim is proved by
//!   asserting its NEGATION and checking `unsat`; the certificate binds the
//!   obligation digest + logic + z3 version and is replayed (re-lowered,
//!   re-emitted, digest-compared) before acceptance. A `sat` model is only
//!   trusted after exact rational substitution in OUR evaluator falsifies the
//!   claim; `unknown` is preserved. A model (LLM/CAS/solver) can propose an
//!   obligation, but nothing outside [`checker`] can mark it proved.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, ToPrimitive, Zero};
use sema_core::math_ast::MathExpr;

/// Maximum expression nodes lowered per claim.
pub const MAX_SMT_NODES: usize = 20_000;
/// Maximum nesting depth of a lowered claim (keeps recursion bounded).
pub const MAX_SMT_DEPTH: usize = 256;
/// Maximum distinct variables per obligation.
pub const MAX_SMT_VARIABLES: usize = 64;
/// Maximum constant power exponent folded during lowering.
pub const MAX_SMT_POW: u16 = 32;
/// Maximum emitted SMT-LIB2 script size in bytes.
pub const MAX_SMT_SCRIPT_BYTES: usize = 1 << 20;
/// Maximum bytes read back from one z3 invocation.
pub const MAX_Z3_OUTPUT_BYTES: usize = 1 << 20;
/// Soft per-query z3 timeout (`-t:`), milliseconds.
pub const Z3_SOFT_TIMEOUT_MS: u32 = 5_000;
/// Hard per-process z3 timeout (`-T:`), seconds.
pub const Z3_HARD_TIMEOUT_SECS: u32 = 30;
/// Maximum variables in a finite CSP.
pub const MAX_CSP_VARIABLES: usize = 8;
/// Maximum finite-CSP search space (product of domain sizes).
pub const MAX_CSP_SPACE: u64 = 1_000_000;

/// Pinned solver binary; `SEMA_Z3` overrides. Absent ⇒ typed unavailability.
const PINNED_Z3: &str = "/Users/xpitfire/miniforge3/bin/z3";

/// Selected quantifier-free logic. The caller chooses the domain; the same
/// syntactic claim can be a theorem over one sort and false over the other
/// (e.g. `x < y implies x + 1 <= y` holds in `QF_LIA`, not in `QF_LRA`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmtLogic {
    QfLia,
    QfLra,
}

impl SmtLogic {
    pub fn smt_name(self) -> &'static str {
        match self {
            SmtLogic::QfLia => "QF_LIA",
            SmtLogic::QfLra => "QF_LRA",
        }
    }

    pub fn ref_name(self) -> &'static str {
        match self {
            SmtLogic::QfLia => "qf_lia",
            SmtLogic::QfLra => "qf_lra",
        }
    }

    fn sort_name(self) -> &'static str {
        match self {
            SmtLogic::QfLia => "Int",
            SmtLogic::QfLra => "Real",
        }
    }
}

/// Replayable evidence for an `unsat`-negation proof: the canonical decision
/// script, its digest, the selected logic, and the solver identity that
/// produced the verdict. Any field mutation is rejected by
/// [`verify_smt_certificate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmtCertificate {
    pub version: u8,
    pub logic: SmtLogic,
    /// FNV-1a 64 hex digest of `script`.
    pub obligation_digest: String,
    /// Exact `z3 --version` line of the producing solver.
    pub z3_version: String,
    /// Canonical SMT-LIB2 decision script (assert-negation + check-sat).
    pub script: String,
}

impl SmtCertificate {
    /// Stable certificate reference binding digest + logic + solver identity.
    pub fn certificate_ref(&self) -> String {
        let identity = format!(
            "{}|{}|{}|{}",
            self.version,
            self.logic.smt_name(),
            self.obligation_digest,
            self.z3_version
        );
        format!(
            "sema:proof:smt:v1:{}:{:016x}",
            self.logic.ref_name(),
            fnv64(identity.as_bytes())
        )
    }
}

/// Outcome of one bounded SMT obligation. Only [`checker`] constructs the
/// `Proved` and `Disproved` variants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SmtProofResult {
    Proved {
        certificate: SmtCertificate,
    },
    /// Exact counterexample, replayed in our own evaluator before acceptance.
    /// Ordered lexicographically by variable name.
    Disproved {
        counterexample: Vec<(String, BigRational)>,
    },
    Unknown {
        reason: String,
    },
}

/// Prove `claim` over `logic` with the resolved pinned solver. Unavailable or
/// unsupported paths return typed `Unknown`; nothing here approximates.
pub fn prove_claim(claim: &MathExpr, logic: SmtLogic) -> SmtProofResult {
    match Z3Solver::resolve() {
        Ok(solver) => prove_claim_with(&solver, claim, logic),
        Err(reason) => SmtProofResult::Unknown { reason },
    }
}

/// [`prove_claim`] against an already-resolved solver (reuse across batches).
pub fn prove_claim_with(solver: &Z3Solver, claim: &MathExpr, logic: SmtLogic) -> SmtProofResult {
    let obligation = match emit::lower_claim(claim, logic) {
        Ok(obligation) => obligation,
        Err(reason) => return SmtProofResult::Unknown { reason },
    };
    let script = match emit::proof_script(&obligation) {
        Ok(script) => script,
        Err(reason) => return SmtProofResult::Unknown { reason },
    };
    // Phase 1: the canonical decision script only (`check-sat`, no model
    // query), parsed strictly — any output beyond the verdict token fails.
    let raw = match solver.run(&script) {
        Ok(raw) => raw,
        Err(reason) => {
            return SmtProofResult::Unknown {
                reason: format!("z3 invocation failed: {reason}"),
            }
        }
    };
    match z3run::parse_solver_output(&raw) {
        Ok((z3run::Verdict::Unsat, _)) => {
            let digest = format!("{:016x}", fnv64(script.as_bytes()));
            checker::accept_unsat(claim, logic, script, digest, solver.version().to_string())
                .unwrap_or_else(|reason| SmtProofResult::Unknown {
                    reason: format!("certificate rejected: {reason}"),
                })
        }
        Ok((z3run::Verdict::Sat, _)) => {
            // Phase 2: only a `sat` verdict earns a model query. The rerun
            // must reproduce `sat`; any drift is a typed failure.
            let model = if obligation.vars.is_empty() {
                z3run::Model::new()
            } else {
                let model_script = format!(
                    "{script}(get-value ({}))\n",
                    emit::symbol_list(&obligation.vars)
                );
                let raw = match solver.run(&model_script) {
                    Ok(raw) => raw,
                    Err(reason) => {
                        return SmtProofResult::Unknown {
                            reason: format!("z3 model invocation failed: {reason}"),
                        }
                    }
                };
                match z3run::parse_solver_output(&raw) {
                    Ok((z3run::Verdict::Sat, Some(model))) => model,
                    Ok((z3run::Verdict::Sat, None)) => {
                        return SmtProofResult::Unknown {
                            reason: "z3 answered sat without a model".into(),
                        }
                    }
                    Ok((verdict, _)) => {
                        return SmtProofResult::Unknown {
                            reason: format!(
                                "z3 verdict drifted to {verdict:?} between the decision and \
                                 model queries"
                            ),
                        }
                    }
                    Err(reason) => {
                        return SmtProofResult::Unknown {
                            reason: format!("unparseable z3 model output: {reason}"),
                        }
                    }
                }
            };
            checker::accept_model(claim, logic, model).unwrap_or_else(|reason| {
                SmtProofResult::Unknown {
                    reason: format!("counterexample rejected: {reason}"),
                }
            })
        }
        Ok((z3run::Verdict::Unknown, _)) => SmtProofResult::Unknown {
            reason: format!(
                "z3 returned unknown within the {Z3_SOFT_TIMEOUT_MS} ms soft timeout"
            ),
        },
        Ok((z3run::Verdict::Timeout, _)) => SmtProofResult::Unknown {
            reason: format!("z3 hard timeout after {Z3_HARD_TIMEOUT_SECS} s"),
        },
        Err(reason) => SmtProofResult::Unknown {
            reason: format!("unparseable z3 output: {reason}"),
        },
    }
}

/// Independent certificate replay: re-lower the claim, re-emit the canonical
/// script, and compare script + digest (+ solver identity when the caller has
/// a live expectation). Any mutation of `version`, `logic`, `script`,
/// `obligation_digest`, or (given `expected_z3_version`) `z3_version` fails.
pub fn verify_smt_certificate(
    claim: &MathExpr,
    certificate: &SmtCertificate,
    expected_z3_version: Option<&str>,
) -> Result<(), String> {
    if certificate.version != 1 {
        return Err(format!(
            "unsupported SMT certificate version {}",
            certificate.version
        ));
    }
    let obligation = emit::lower_claim(claim, certificate.logic)?;
    let script = emit::proof_script(&obligation)?;
    if script != certificate.script {
        return Err("certificate script does not replay from the claim".into());
    }
    let digest = format!("{:016x}", fnv64(script.as_bytes()));
    if digest != certificate.obligation_digest {
        return Err("certificate obligation digest does not match the replayed script".into());
    }
    if let Some(expected) = expected_z3_version {
        if expected != certificate.z3_version {
            return Err(format!(
                "certificate solver identity '{}' does not match the resolved z3 '{}'",
                certificate.z3_version, expected
            ));
        }
    }
    Ok(())
}

/// Exact evaluation of a supported claim under a rational model — the same
/// evaluator the checker uses to replay z3 models. Missing variables and
/// unsupported constructs are typed errors.
pub fn eval_claim_exact(
    claim: &MathExpr,
    logic: SmtLogic,
    model: &BTreeMap<String, BigRational>,
) -> Result<bool, String> {
    let obligation = emit::lower_claim(claim, logic)?;
    checker::eval_formula(&obligation.formula, model)
}

// ---------------------------------------------------------------------------
// Bounded finite CSPs with replayable certificates (W4 item 3)
// ---------------------------------------------------------------------------

/// One CSP variable over an explicit inclusive integer domain `[lo, hi]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CspVar {
    pub name: String,
    pub lo: i64,
    pub hi: i64,
}

/// A bounded finite CSP: declared integer-interval domains plus one supported
/// quantifier-free constraint formula (the same fragment as `QF_LIA` claims).
#[derive(Clone, Debug)]
pub struct FiniteCsp {
    vars: Vec<CspVar>,
    formula: emit::Formula,
}

impl FiniteCsp {
    pub fn new(vars: Vec<CspVar>, constraint: &MathExpr) -> Result<FiniteCsp, String> {
        if vars.is_empty() {
            return Err("a finite CSP needs at least one variable".into());
        }
        if vars.len() > MAX_CSP_VARIABLES {
            return Err(format!(
                "finite CSP supports at most {MAX_CSP_VARIABLES} variables"
            ));
        }
        let mut names = BTreeSet::new();
        let mut space = 1_u64;
        for var in &vars {
            if !names.insert(var.name.clone()) {
                return Err(format!("duplicate CSP variable '{}'", var.name));
            }
            if var.lo > var.hi {
                return Err(format!(
                    "CSP variable '{}' has an empty domain [{}, {}]",
                    var.name, var.lo, var.hi
                ));
            }
            let width = var
                .hi
                .checked_sub(var.lo)
                .and_then(|w| w.checked_add(1))
                .and_then(|w| u64::try_from(w).ok())
                .ok_or_else(|| format!("CSP variable '{}' domain width overflows", var.name))?;
            space = space
                .checked_mul(width)
                .filter(|space| *space <= MAX_CSP_SPACE)
                .ok_or_else(|| {
                    format!("finite CSP search space exceeds {MAX_CSP_SPACE} assignments")
                })?;
        }
        let obligation = emit::lower_claim(constraint, SmtLogic::QfLia)?;
        for used in &obligation.vars {
            if !names.contains(used) {
                return Err(format!(
                    "constraint references undeclared CSP variable '{used}'"
                ));
            }
        }
        Ok(FiniteCsp {
            vars,
            formula: obligation.formula,
        })
    }

    pub fn vars(&self) -> &[CspVar] {
        &self.vars
    }
}

/// Replayable evidence for one accepted CSP solution: the explicit domain
/// bounds plus the assignment in variable declaration order. Verified by exact
/// substitution; any mutation is rejected by [`verify_csp_certificate`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CspCertificate {
    pub version: u8,
    pub vars: Vec<CspVar>,
    pub assignment: Vec<(String, i64)>,
}

impl PartialOrd for CspVar {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CspVar {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (&self.name, self.lo, self.hi).cmp(&(&other.name, other.lo, other.hi))
    }
}

/// Deterministically enumerate every solution of the CSP and emit one verified
/// certificate per accepted solution.
///
/// ORDER KEY (documented contract): depth-first over variables in DECLARATION
/// order, each domain ascending `lo..=hi` — i.e. the returned certificates are
/// sorted lexicographically by their assignment tuple `(v_0, v_1, …)` under
/// the declaration order, ascending. The enumeration is total (no pruning), so
/// the order is independent of the constraint shape.
pub fn solve_finite_csp(csp: &FiniteCsp) -> Result<Vec<CspCertificate>, String> {
    let mut assignment = Vec::with_capacity(csp.vars.len());
    let mut accepted = Vec::new();
    enumerate_csp(csp, &mut assignment, &mut accepted)?;
    Ok(accepted)
}

fn enumerate_csp(
    csp: &FiniteCsp,
    assignment: &mut Vec<i64>,
    accepted: &mut Vec<CspCertificate>,
) -> Result<(), String> {
    if assignment.len() == csp.vars.len() {
        let pairs: Vec<(String, i64)> = csp
            .vars
            .iter()
            .zip(assignment.iter())
            .map(|(var, value)| (var.name.clone(), *value))
            .collect();
        let model = pairs
            .iter()
            .map(|(name, value)| (name.clone(), BigRational::from_integer(BigInt::from(*value))))
            .collect::<BTreeMap<_, _>>();
        if checker::eval_formula(&csp.formula, &model)? {
            let certificate = CspCertificate {
                version: 1,
                vars: csp.vars.clone(),
                assignment: pairs,
            };
            // Fail closed: an accepted solution that cannot replay is an
            // internal defect, never silently returned.
            verify_csp_certificate(csp, &certificate)
                .map_err(|reason| format!("enumerator produced an uncertifiable solution: {reason}"))?;
            accepted.push(certificate);
        }
        return Ok(());
    }
    let var = &csp.vars[assignment.len()];
    for value in var.lo..=var.hi {
        assignment.push(value);
        enumerate_csp(csp, assignment, accepted)?;
        assignment.pop();
    }
    Ok(())
}

/// Replay one CSP certificate by exact substitution: the domain bounds must
/// match the problem, every value must lie inside its declared domain, and the
/// assignment must satisfy the constraint formula exactly.
pub fn verify_csp_certificate(csp: &FiniteCsp, certificate: &CspCertificate) -> Result<(), String> {
    if certificate.version != 1 {
        return Err(format!(
            "unsupported CSP certificate version {}",
            certificate.version
        ));
    }
    if certificate.vars != csp.vars {
        return Err("certificate domain bounds do not match the problem".into());
    }
    if certificate.assignment.len() != csp.vars.len() {
        return Err("certificate assignment arity does not match the problem".into());
    }
    let mut model = BTreeMap::new();
    for (var, (name, value)) in csp.vars.iter().zip(certificate.assignment.iter()) {
        if *name != var.name {
            return Err(format!(
                "certificate assignment names '{name}' where the problem declares '{}'",
                var.name
            ));
        }
        if *value < var.lo || *value > var.hi {
            return Err(format!(
                "assignment value {value} for '{name}' escapes its declared domain [{}, {}]",
                var.lo, var.hi
            ));
        }
        model.insert(name.clone(), BigRational::from_integer(BigInt::from(*value)));
    }
    if !checker::eval_formula(&csp.formula, &model)? {
        return Err("assignment does not satisfy the constraint under exact substitution".into());
    }
    Ok(())
}

/// Cross-check completeness of an enumerated model set against z3: assert the
/// domains + constraint, block every accepted assignment, and require `unsat`
/// (z3 finds no model outside the set). Soundness of each accepted model is
/// separately established by [`verify_csp_certificate`] substitution.
pub fn csp_z3_completeness(
    solver: &Z3Solver,
    csp: &FiniteCsp,
    accepted: &[CspCertificate],
) -> Result<(), String> {
    let blocked: Vec<&[(String, i64)]> = accepted
        .iter()
        .map(|certificate| certificate.assignment.as_slice())
        .collect();
    match csp_check(solver, csp, &blocked)? {
        (z3run::Verdict::Unsat, _) => Ok(()),
        (z3run::Verdict::Sat, model) => Err(format!(
            "z3 found a model outside the enumerated set: {:?}",
            model.unwrap_or_default()
        )),
        (z3run::Verdict::Unknown, _) => Err("z3 returned unknown on a bounded CSP".into()),
        (z3run::Verdict::Timeout, _) => Err(format!(
            "z3 hard timeout after {Z3_HARD_TIMEOUT_SECS} s on a bounded CSP"
        )),
    }
}

/// Two-phase bounded CSP query: run the strict `check-sat` decision script
/// first; only a `sat` verdict earns a second run with `(get-value …)`, which
/// must reproduce `sat` and yield a parseable model.
fn csp_check(
    solver: &Z3Solver,
    csp: &FiniteCsp,
    blocked: &[&[(String, i64)]],
) -> Result<(z3run::Verdict, Option<z3run::Model>), String> {
    let raw = solver.run(&csp_script(csp, blocked, false)?)?;
    let (verdict, _) = z3run::parse_solver_output(&raw)?;
    if verdict != z3run::Verdict::Sat {
        return Ok((verdict, None));
    }
    let raw = solver.run(&csp_script(csp, blocked, true)?)?;
    match z3run::parse_solver_output(&raw)? {
        (z3run::Verdict::Sat, Some(model)) => Ok((z3run::Verdict::Sat, Some(model))),
        (z3run::Verdict::Sat, None) => Err("z3 answered sat without a model".into()),
        (verdict, _) => Err(format!(
            "z3 verdict drifted to {verdict:?} between the decision and model queries"
        )),
    }
}

/// Literally enumerate z3's model set for the CSP (blocking-clause loop, one
/// bounded process per round). Every z3 model is replayed in OUR evaluator and
/// bounds-checked before it is counted. Returned assignments use declaration
/// order per model; the set is sorted lexicographically for comparison.
pub fn csp_z3_model_set(
    solver: &Z3Solver,
    csp: &FiniteCsp,
    max_models: usize,
) -> Result<Vec<Vec<(String, i64)>>, String> {
    let mut found: Vec<Vec<(String, i64)>> = Vec::new();
    loop {
        if found.len() > max_models {
            return Err(format!("z3 model set exceeds the {max_models} model bound"));
        }
        let blocked: Vec<&[(String, i64)]> = found.iter().map(Vec::as_slice).collect();
        match csp_check(solver, csp, &blocked)? {
            (z3run::Verdict::Unsat, _) => break,
            (z3run::Verdict::Sat, model) => {
                let model = model.ok_or("z3 answered sat without a model")?;
                let mut assignment = Vec::with_capacity(csp.vars.len());
                for var in &csp.vars {
                    let value = model.get(&var.name).ok_or_else(|| {
                        format!("z3 model omits CSP variable '{}'", var.name)
                    })?;
                    if !value.is_integer() {
                        return Err(format!(
                            "z3 model value {value} for '{}' is not an integer",
                            var.name
                        ));
                    }
                    let value = value.to_integer().to_i64().ok_or_else(|| {
                        format!("z3 model value for '{}' overflows i64", var.name)
                    })?;
                    if value < var.lo || value > var.hi {
                        return Err(format!(
                            "z3 model value {value} for '{}' escapes its domain [{}, {}]",
                            var.name, var.lo, var.hi
                        ));
                    }
                    assignment.push((var.name.clone(), value));
                }
                // Producer/checker separation: replay the z3 model by exact
                // substitution before trusting it.
                let certificate = CspCertificate {
                    version: 1,
                    vars: csp.vars.to_vec(),
                    assignment,
                };
                verify_csp_certificate(csp, &certificate)
                    .map_err(|reason| format!("z3 model failed exact replay: {reason}"))?;
                found.push(certificate.assignment);
            }
            (z3run::Verdict::Unknown, _) => {
                return Err("z3 returned unknown on a bounded CSP".into())
            }
            (z3run::Verdict::Timeout, _) => {
                return Err(format!(
                    "z3 hard timeout after {Z3_HARD_TIMEOUT_SECS} s on a bounded CSP"
                ))
            }
        }
    }
    found.sort();
    Ok(found)
}

/// SMT-LIB2 script for a CSP: explicit domain bounds, the constraint asserted
/// positively, and one blocking clause per already-found assignment.
fn csp_script(
    csp: &FiniteCsp,
    blocked: &[&[(String, i64)]],
    with_model: bool,
) -> Result<String, String> {
    let logic = SmtLogic::QfLia;
    let mut script = String::new();
    script.push_str("(set-option :produce-models true)\n");
    script.push_str(&format!("(set-logic {})\n", logic.smt_name()));
    for var in &csp.vars {
        emit::check_symbol(&var.name)?;
        script.push_str(&format!("(declare-const |{}| Int)\n", var.name));
    }
    for var in &csp.vars {
        script.push_str(&format!(
            "(assert (<= {} |{}|))\n(assert (<= |{}| {}))\n",
            emit::integer_literal(var.lo),
            var.name,
            var.name,
            emit::integer_literal(var.hi)
        ));
    }
    script.push_str(&format!(
        "(assert {})\n",
        emit::formula_smt(&csp.formula, logic)
    ));
    for assignment in blocked {
        let conjuncts = assignment
            .iter()
            .map(|(name, value)| format!("(= |{}| {})", name, emit::integer_literal(*value)))
            .collect::<Vec<_>>()
            .join(" ");
        script.push_str(&format!("(assert (not (and {conjuncts})))\n"));
    }
    script.push_str("(check-sat)\n");
    if with_model {
        let names = csp
            .vars
            .iter()
            .map(|var| format!("|{}|", var.name))
            .collect::<Vec<_>>()
            .join(" ");
        script.push_str(&format!("(get-value ({names}))\n"));
    }
    if script.len() > MAX_SMT_SCRIPT_BYTES {
        return Err(format!(
            "CSP script exceeds {MAX_SMT_SCRIPT_BYTES} bytes"
        ));
    }
    Ok(script)
}

fn fnv64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

// ---------------------------------------------------------------------------
// emit — canonical lowering + SMT-LIB2 emission (untrusted producer side)
// ---------------------------------------------------------------------------

pub(crate) mod emit {
    use super::*;
    use sema_core::math_ast::{MathBin, MathKind, MathUnary};

    /// Exact linear combination `constant + Σ coeff·var` (no zero coeffs kept).
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct LinExpr {
        pub constant: BigRational,
        pub coeffs: BTreeMap<String, BigRational>,
    }

    impl LinExpr {
        fn from_constant(constant: BigRational) -> LinExpr {
            LinExpr {
                constant,
                coeffs: BTreeMap::new(),
            }
        }

        fn from_var(name: &str) -> LinExpr {
            LinExpr {
                constant: BigRational::zero(),
                coeffs: BTreeMap::from([(
                    name.to_string(),
                    BigRational::from_integer(BigInt::from(1)),
                )]),
            }
        }

        fn is_constant(&self) -> bool {
            self.coeffs.is_empty()
        }

        fn add(mut self, other: LinExpr) -> LinExpr {
            self.constant += other.constant;
            for (name, coeff) in other.coeffs {
                let entry = self.coeffs.entry(name).or_insert_with(BigRational::zero);
                *entry += coeff;
            }
            self.coeffs.retain(|_, coeff| !coeff.is_zero());
            self
        }

        fn neg(self) -> LinExpr {
            self.scale(&BigRational::from_integer(BigInt::from(-1)))
        }

        fn sub(self, other: LinExpr) -> LinExpr {
            self.add(other.neg())
        }

        fn scale(mut self, factor: &BigRational) -> LinExpr {
            if factor.is_zero() {
                return LinExpr::from_constant(BigRational::zero());
            }
            self.constant *= factor;
            for coeff in self.coeffs.values_mut() {
                *coeff *= factor;
            }
            self
        }

        fn is_integral(&self) -> bool {
            self.constant.is_integer() && self.coeffs.values().all(BigRational::is_integer)
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Cmp {
        Eq,
        Ne,
        Lt,
        Le,
        Gt,
        Ge,
    }

    /// Quantifier-free formula over canonical atoms `term <cmp> 0`.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) enum Formula {
        Bool(bool),
        Atom(Cmp, LinExpr),
        Not(Box<Formula>),
        And(Box<Formula>, Box<Formula>),
        Or(Box<Formula>, Box<Formula>),
        Implies(Box<Formula>, Box<Formula>),
    }

    pub(crate) struct Obligation {
        pub logic: SmtLogic,
        pub formula: Formula,
        pub vars: BTreeSet<String>,
    }

    struct Budget {
        nodes: usize,
        depth: usize,
    }

    impl Budget {
        fn enter(&mut self) -> Result<(), String> {
            self.nodes += 1;
            if self.nodes > MAX_SMT_NODES {
                return Err(format!("claim exceeds {MAX_SMT_NODES} expression nodes"));
            }
            self.depth += 1;
            if self.depth > MAX_SMT_DEPTH {
                return Err(format!("claim exceeds nesting depth {MAX_SMT_DEPTH}"));
            }
            Ok(())
        }

        fn exit(&mut self) {
            self.depth -= 1;
        }
    }

    pub(crate) fn lower_claim(claim: &MathExpr, logic: SmtLogic) -> Result<Obligation, String> {
        let mut vars = BTreeSet::new();
        let mut budget = Budget { nodes: 0, depth: 0 };
        let formula = lower_formula(claim, logic, &mut vars, &mut budget)?;
        Ok(Obligation {
            logic,
            formula,
            vars,
        })
    }

    fn lower_formula(
        expression: &MathExpr,
        logic: SmtLogic,
        vars: &mut BTreeSet<String>,
        budget: &mut Budget,
    ) -> Result<Formula, String> {
        budget.enter()?;
        let lowered = lower_formula_inner(expression, logic, vars, budget);
        budget.exit();
        lowered
    }

    fn lower_formula_inner(
        expression: &MathExpr,
        logic: SmtLogic,
        vars: &mut BTreeSet<String>,
        budget: &mut Budget,
    ) -> Result<Formula, String> {
        match &expression.kind {
            MathKind::Bool(value) => Ok(Formula::Bool(*value)),
            MathKind::Unary {
                op: MathUnary::Not,
                expr,
            } => Ok(Formula::Not(Box::new(lower_formula(
                expr, logic, vars, budget,
            )?))),
            MathKind::Binary { op, left, right } => match op {
                MathBin::And => Ok(Formula::And(
                    Box::new(lower_formula(left, logic, vars, budget)?),
                    Box::new(lower_formula(right, logic, vars, budget)?),
                )),
                MathBin::Or => Ok(Formula::Or(
                    Box::new(lower_formula(left, logic, vars, budget)?),
                    Box::new(lower_formula(right, logic, vars, budget)?),
                )),
                MathBin::Implies => Ok(Formula::Implies(
                    Box::new(lower_formula(left, logic, vars, budget)?),
                    Box::new(lower_formula(right, logic, vars, budget)?),
                )),
                MathBin::Eq | MathBin::Ne | MathBin::Lt | MathBin::Le | MathBin::Gt
                | MathBin::Ge => {
                    let lhs = lower_linear(left, logic, vars, budget)?;
                    let rhs = lower_linear(right, logic, vars, budget)?;
                    let term = lhs.sub(rhs);
                    if logic == SmtLogic::QfLia && !term.is_integral() {
                        return Err(
                            "comparison has non-integer coefficients; QF_LIA is integer-only \
                             (prove over QF_LRA instead)"
                                .into(),
                        );
                    }
                    let cmp = match op {
                        MathBin::Eq => Cmp::Eq,
                        MathBin::Ne => Cmp::Ne,
                        MathBin::Lt => Cmp::Lt,
                        MathBin::Le => Cmp::Le,
                        MathBin::Gt => Cmp::Gt,
                        MathBin::Ge => Cmp::Ge,
                        _ => unreachable!("comparison arm covers exactly these operators"),
                    };
                    Ok(Formula::Atom(cmp, term))
                }
                MathBin::Iff | MathBin::Xor => Err(format!(
                    "connective {op:?} is outside the supported fragment (and/or/not/implies)"
                )),
                other => Err(format!(
                    "operator {other:?} does not form a quantifier-free boolean claim"
                )),
            },
            other => Err(format!(
                "construct {other:?} is outside the supported quantifier-free claim fragment \
                 (expected a comparison or and/or/not/implies)"
            )),
        }
    }

    fn lower_linear(
        expression: &MathExpr,
        logic: SmtLogic,
        vars: &mut BTreeSet<String>,
        budget: &mut Budget,
    ) -> Result<LinExpr, String> {
        budget.enter()?;
        let lowered = lower_linear_inner(expression, logic, vars, budget);
        budget.exit();
        lowered
    }

    fn lower_linear_inner(
        expression: &MathExpr,
        logic: SmtLogic,
        vars: &mut BTreeSet<String>,
        budget: &mut Budget,
    ) -> Result<LinExpr, String> {
        match &expression.kind {
            MathKind::Int(value) => Ok(LinExpr::from_constant(BigRational::from_integer(
                BigInt::from(*value),
            ))),
            MathKind::BigInt(text) => Ok(LinExpr::from_constant(BigRational::from_integer(
                parse_big_integer(text)?,
            ))),
            MathKind::Decimal(text) => {
                let value = parse_exact_decimal(text)?;
                if logic == SmtLogic::QfLia && !value.is_integer() {
                    return Err(format!(
                        "decimal literal {text} is outside QF_LIA (prove over QF_LRA instead)"
                    ));
                }
                Ok(LinExpr::from_constant(value))
            }
            MathKind::Str(name) => {
                register_var(name, vars)?;
                Ok(LinExpr::from_var(name))
            }
            // `sym("x")` mirrors the polynomial-proof slice's variable syntax.
            MathKind::Call { func, args }
                if matches!(&func.kind, MathKind::Name(name) if name == "sym")
                    && matches!(
                        args.as_slice(),
                        [MathExpr {
                            kind: MathKind::Str(_),
                            ..
                        }]
                    ) =>
            {
                lower_linear(&args[0], logic, vars, budget)
            }
            MathKind::Unary {
                op: MathUnary::Neg,
                expr,
            } => Ok(lower_linear(expr, logic, vars, budget)?.neg()),
            MathKind::Binary { op, left, right } => match op {
                MathBin::Add => Ok(lower_linear(left, logic, vars, budget)?
                    .add(lower_linear(right, logic, vars, budget)?)),
                MathBin::Sub => Ok(lower_linear(left, logic, vars, budget)?
                    .sub(lower_linear(right, logic, vars, budget)?)),
                MathBin::Mul => {
                    let lhs = lower_linear(left, logic, vars, budget)?;
                    let rhs = lower_linear(right, logic, vars, budget)?;
                    if lhs.is_constant() {
                        Ok(rhs.scale(&lhs.constant))
                    } else if rhs.is_constant() {
                        Ok(lhs.scale(&rhs.constant))
                    } else {
                        Err("nonlinear multiplication of two variable terms is outside \
                             QF_LIA/QF_LRA linear arithmetic"
                            .into())
                    }
                }
                MathBin::Div => {
                    let lhs = lower_linear(left, logic, vars, budget)?;
                    let rhs = lower_linear(right, logic, vars, budget)?;
                    if !rhs.is_constant() {
                        return Err(
                            "division by a variable term is outside linear arithmetic".into()
                        );
                    }
                    if rhs.constant.is_zero() {
                        return Err("division by the zero constant has no value".into());
                    }
                    let scaled = lhs.scale(&rhs.constant.recip());
                    // QF_LIA stays integral at EVERY lowering step — a
                    // fractional intermediate must not launder through
                    // cross-side cancellation.
                    if logic == SmtLogic::QfLia && !scaled.is_integral() {
                        return Err("division yields non-integer coefficients in QF_LIA \
                                    (prove over QF_LRA instead)"
                            .into());
                    }
                    Ok(scaled)
                }
                MathBin::Pow => {
                    let exponent = constant_exponent(right)?;
                    let base = lower_linear(left, logic, vars, budget)?;
                    match exponent {
                        0 => Ok(LinExpr::from_constant(BigRational::from_integer(
                            BigInt::from(1),
                        ))),
                        1 => Ok(base),
                        _ if base.is_constant() => {
                            let mut folded = BigRational::from_integer(BigInt::from(1));
                            for _ in 0..exponent {
                                folded *= &base.constant;
                            }
                            Ok(LinExpr::from_constant(folded))
                        }
                        _ => Err(
                            "nonlinear power of a variable term is outside QF_LIA/QF_LRA linear \
                             arithmetic"
                                .into(),
                        ),
                    }
                }
                MathBin::FloorDiv | MathBin::Mod => Err(format!(
                    "operator {op:?} is outside the supported linear fragment"
                )),
                other => Err(format!("operator {other:?} is outside linear arithmetic")),
            },
            other => Err(format!(
                "construct {other:?} is outside the supported linear fragment"
            )),
        }
    }

    fn constant_exponent(expression: &MathExpr) -> Result<u16, String> {
        let value = match &expression.kind {
            MathKind::Int(value) => BigRational::from_integer(BigInt::from(*value)),
            MathKind::BigInt(text) => BigRational::from_integer(parse_big_integer(text)?),
            MathKind::Decimal(text) => parse_exact_decimal(text)?,
            _ => return Err("power requires a constant non-negative integer exponent".into()),
        };
        if !value.is_integer() {
            return Err("power requires a constant non-negative integer exponent".into());
        }
        value
            .to_integer()
            .to_u16()
            .filter(|exponent| *exponent <= MAX_SMT_POW)
            .ok_or_else(|| format!("power exponent must be in 0..={MAX_SMT_POW}"))
    }

    /// Shared exact-literal conventions from `crate::value` (the BigInt
    /// migration's single source of truth for literal semantics), surfaced as
    /// typed `String` reasons for the SMT fragment.
    fn parse_big_integer(text: &str) -> Result<BigInt, String> {
        crate::value::exact_integer_literal(text).map_err(|error| error.to_string())
    }

    fn parse_exact_decimal(text: &str) -> Result<BigRational, String> {
        crate::value::exact_decimal_literal(text).map_err(|error| error.to_string())
    }

    fn register_var(name: &str, vars: &mut BTreeSet<String>) -> Result<(), String> {
        check_symbol(name)?;
        vars.insert(name.to_string());
        if vars.len() > MAX_SMT_VARIABLES {
            return Err(format!(
                "obligation exceeds {MAX_SMT_VARIABLES} distinct variables"
            ));
        }
        Ok(())
    }

    /// SMT quoted symbols `|…|` cannot contain `|` or `\`; reject rather than
    /// mangle (mangling would break certificate replay determinism).
    pub(crate) fn check_symbol(name: &str) -> Result<(), String> {
        if name.is_empty()
            || name.contains('|')
            || name.contains('\\')
            || name.chars().any(char::is_control)
        {
            return Err(format!(
                "variable name {name:?} is not a supported SMT symbol"
            ));
        }
        Ok(())
    }

    /// Canonical decision script: options, logic, declarations in lexicographic
    /// variable order, the NEGATED claim, `check-sat`. This exact byte string
    /// is what the obligation digest binds.
    pub(crate) fn proof_script(obligation: &Obligation) -> Result<String, String> {
        let mut script = String::new();
        script.push_str("(set-option :produce-models true)\n");
        script.push_str(&format!("(set-logic {})\n", obligation.logic.smt_name()));
        for name in &obligation.vars {
            script.push_str(&format!(
                "(declare-const |{}| {})\n",
                name,
                obligation.logic.sort_name()
            ));
        }
        script.push_str(&format!(
            "(assert (not {}))\n",
            formula_smt(&obligation.formula, obligation.logic)
        ));
        script.push_str("(check-sat)\n");
        if script.len() > MAX_SMT_SCRIPT_BYTES {
            return Err(format!(
                "obligation script exceeds {MAX_SMT_SCRIPT_BYTES} bytes"
            ));
        }
        Ok(script)
    }

    pub(crate) fn symbol_list(vars: &BTreeSet<String>) -> String {
        vars.iter()
            .map(|name| format!("|{name}|"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(crate) fn formula_smt(formula: &Formula, logic: SmtLogic) -> String {
        match formula {
            Formula::Bool(value) => if *value { "true" } else { "false" }.to_string(),
            Formula::Atom(cmp, term) => {
                let lhs = linexpr_smt(term, logic);
                let zero = number_smt(&BigRational::zero(), logic);
                match cmp {
                    Cmp::Eq => format!("(= {lhs} {zero})"),
                    Cmp::Ne => format!("(not (= {lhs} {zero}))"),
                    Cmp::Lt => format!("(< {lhs} {zero})"),
                    Cmp::Le => format!("(<= {lhs} {zero})"),
                    Cmp::Gt => format!("(> {lhs} {zero})"),
                    Cmp::Ge => format!("(>= {lhs} {zero})"),
                }
            }
            Formula::Not(inner) => format!("(not {})", formula_smt(inner, logic)),
            Formula::And(left, right) => format!(
                "(and {} {})",
                formula_smt(left, logic),
                formula_smt(right, logic)
            ),
            Formula::Or(left, right) => format!(
                "(or {} {})",
                formula_smt(left, logic),
                formula_smt(right, logic)
            ),
            Formula::Implies(left, right) => format!(
                "(=> {} {})",
                formula_smt(left, logic),
                formula_smt(right, logic)
            ),
        }
    }

    fn linexpr_smt(term: &LinExpr, logic: SmtLogic) -> String {
        if term.coeffs.is_empty() {
            return number_smt(&term.constant, logic);
        }
        let mut parts = vec![number_smt(&term.constant, logic)];
        for (name, coeff) in &term.coeffs {
            parts.push(format!("(* {} |{}|)", number_smt(coeff, logic), name));
        }
        format!("(+ {})", parts.join(" "))
    }

    /// Exact numeral emission. QF_LIA renders integers (`5`, `(- 5)`); QF_LRA
    /// renders decimals and exact quotients (`5.0`, `(- (/ 1.0 2.0))`),
    /// matching z3's own model output style.
    fn number_smt(value: &BigRational, logic: SmtLogic) -> String {
        let negative = value.is_negative();
        let magnitude = if negative { -value.clone() } else { value.clone() };
        let body = match logic {
            SmtLogic::QfLia => magnitude.numer().to_string(),
            SmtLogic::QfLra => {
                if magnitude.is_integer() {
                    format!("{}.0", magnitude.numer())
                } else {
                    format!("(/ {}.0 {}.0)", magnitude.numer(), magnitude.denom())
                }
            }
        };
        if negative {
            format!("(- {body})")
        } else {
            body
        }
    }

    pub(crate) fn integer_literal(value: i64) -> String {
        number_smt(
            &BigRational::from_integer(BigInt::from(value)),
            SmtLogic::QfLia,
        )
    }
}

// ---------------------------------------------------------------------------
// z3run — bounded external solver invocation + strict output parsing
// ---------------------------------------------------------------------------

/// A resolved external z3 binary plus its recorded identity.
#[derive(Clone, Debug)]
pub struct Z3Solver {
    path: PathBuf,
    version: String,
}

impl Z3Solver {
    /// Resolve `SEMA_Z3` (override) or the pinned binary. No PATH fallback:
    /// an absent binary is a typed `z3-unavailable` error, fail closed.
    pub fn resolve() -> Result<Z3Solver, String> {
        Z3Solver::resolve_with_override(std::env::var_os("SEMA_Z3").map(PathBuf::from))
    }

    /// [`Z3Solver::resolve`] with an explicit override (tests use this instead
    /// of mutating the process environment).
    pub fn resolve_with_override(override_path: Option<PathBuf>) -> Result<Z3Solver, String> {
        let path = override_path.unwrap_or_else(|| PathBuf::from(PINNED_Z3));
        if !path.is_file() {
            return Err(format!(
                "z3-unavailable: solver binary {} not found (set SEMA_Z3 to override)",
                path.display()
            ));
        }
        let output = std::process::Command::new(&path)
            .arg("--version")
            .output()
            .map_err(|error| {
                format!(
                    "z3-unavailable: failed to execute {}: {error}",
                    path.display()
                )
            })?;
        if !output.status.success() {
            return Err(format!(
                "z3-unavailable: {} --version exited with {}",
                path.display(),
                output.status
            ));
        }
        let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if version.is_empty() {
            return Err(format!(
                "z3-unavailable: {} --version produced no output",
                path.display()
            ));
        }
        Ok(Z3Solver { path, version })
    }

    /// Recorded `z3 --version` identity line.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Run one bounded SMT-LIB2 script through a fresh solver process and
    /// return its raw stdout. Script/output sizes and both timeouts are typed
    /// bounds; failures are errors, never fabricated verdicts.
    fn run(&self, script: &str) -> Result<String, String> {
        use std::io::Read;
        use std::io::Write;
        use std::process::{Command, Stdio};

        if script.len() > MAX_SMT_SCRIPT_BYTES {
            return Err(format!("script exceeds {MAX_SMT_SCRIPT_BYTES} bytes"));
        }
        let mut child = Command::new(&self.path)
            .arg("-smt2")
            .arg("-in")
            .arg(format!("-t:{Z3_SOFT_TIMEOUT_MS}"))
            .arg(format!("-T:{Z3_HARD_TIMEOUT_SECS}"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("failed to spawn {}: {error}", self.path.display()))?;
        let mut stdin = child.stdin.take().expect("stdin was piped");
        let script_bytes = script.as_bytes().to_vec();
        // Feed stdin from a helper thread so a solver that streams output
        // early can never deadlock both pipes.
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&script_bytes);
            drop(stdin);
        });
        let mut stdout = String::new();
        let read = child
            .stdout
            .take()
            .expect("stdout was piped")
            .take(MAX_Z3_OUTPUT_BYTES as u64 + 1)
            .read_to_string(&mut stdout);
        let mut stderr = String::new();
        let _ = child
            .stderr
            .take()
            .expect("stderr was piped")
            .take(8_192)
            .read_to_string(&mut stderr);
        let status = child
            .wait()
            .map_err(|error| format!("failed to wait for z3: {error}"))?;
        writer.join().map_err(|_| "z3 stdin writer panicked")?;
        read.map_err(|error| format!("failed to read z3 output: {error}"))?;
        if stdout.len() > MAX_Z3_OUTPUT_BYTES {
            return Err(format!("z3 output exceeds {MAX_Z3_OUTPUT_BYTES} bytes"));
        }
        if !stderr.trim().is_empty() {
            return Err(format!("z3 wrote to stderr: {}", stderr.trim()));
        }
        // `-T:` hard timeouts legitimately exit nonzero after printing the
        // `timeout` token; every other nonzero exit is a hard failure.
        if !status.success() && stdout.trim() != "timeout" {
            return Err(format!(
                "z3 exited with {status}: {}",
                stdout.trim()
            ));
        }
        if stdout.trim().is_empty() {
            return Err(format!("z3 produced no output (status {status})"));
        }
        Ok(stdout)
    }
}

pub(crate) mod z3run {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Verdict {
        Sat,
        Unsat,
        Unknown,
        Timeout,
    }

    pub(crate) type Model = BTreeMap<String, BigRational>;

    /// Strict verdict + model parsing. A decision script yields exactly one
    /// verdict token; a model script yields `sat` plus one model s-expression.
    /// Any other output — including solver `(error …)` lines — is a typed
    /// failure. No verdict is ever guessed.
    pub(crate) fn parse_solver_output(raw: &str) -> Result<(Verdict, Option<Model>), String> {
        let mut lines = raw.lines().filter(|line| !line.trim().is_empty());
        let first = lines.next().ok_or("empty z3 output")?.trim();
        let rest = lines.collect::<Vec<_>>().join("\n");
        let bare_only = |rest: &str| -> Result<(), String> {
            if rest.is_empty() {
                Ok(())
            } else {
                Err(format!("unexpected z3 output after verdict: {rest}"))
            }
        };
        match first {
            "unsat" => {
                bare_only(&rest)?;
                Ok((Verdict::Unsat, None))
            }
            "unknown" => {
                bare_only(&rest)?;
                Ok((Verdict::Unknown, None))
            }
            "timeout" => {
                bare_only(&rest)?;
                Ok((Verdict::Timeout, None))
            }
            "sat" => {
                if rest.is_empty() {
                    return Ok((Verdict::Sat, None));
                }
                let model = parse_model(&rest)?;
                Ok((Verdict::Sat, Some(model)))
            }
            other => Err(format!("unrecognized z3 verdict line: {other}")),
        }
    }

    /// Parse `((|x| 5) (y (- (/ 1.0 2.0))) …)` into exact rationals.
    fn parse_model(text: &str) -> Result<Model, String> {
        let tokens = tokenize(text)?;
        let mut cursor = 0usize;
        let sexpr = parse_sexpr(&tokens, &mut cursor, 0)?;
        if cursor != tokens.len() {
            return Err("trailing tokens after z3 model".into());
        }
        let Sexpr::List(entries) = sexpr else {
            return Err("z3 model is not a list".into());
        };
        let mut model = Model::new();
        for entry in entries {
            let Sexpr::List(pair) = entry else {
                return Err("z3 model entry is not a (name value) pair".into());
            };
            let [Sexpr::Atom(name), value] = pair.as_slice() else {
                return Err("z3 model entry is not a (name value) pair".into());
            };
            let name = name
                .strip_prefix('|')
                .and_then(|name| name.strip_suffix('|'))
                .unwrap_or(name)
                .to_string();
            let value = rational_value(value)?;
            if model.insert(name.clone(), value).is_some() {
                return Err(format!("z3 model repeats variable '{name}'"));
            }
        }
        Ok(model)
    }

    enum Sexpr {
        Atom(String),
        List(Vec<Sexpr>),
    }

    fn tokenize(text: &str) -> Result<Vec<String>, String> {
        let mut tokens = Vec::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '(' | ')' => tokens.push(c.to_string()),
                c if c.is_whitespace() => {}
                '|' => {
                    let mut atom = String::from("|");
                    loop {
                        match chars.next() {
                            Some('|') => {
                                atom.push('|');
                                break;
                            }
                            Some(c) => atom.push(c),
                            None => return Err("unterminated quoted symbol in z3 model".into()),
                        }
                    }
                    tokens.push(atom);
                }
                c => {
                    let mut atom = String::new();
                    atom.push(c);
                    while let Some(&next) = chars.peek() {
                        if next == '(' || next == ')' || next.is_whitespace() {
                            break;
                        }
                        atom.push(next);
                        chars.next();
                    }
                    tokens.push(atom);
                }
            }
            if tokens.len() > 65_536 {
                return Err("z3 model exceeds the token bound".into());
            }
        }
        Ok(tokens)
    }

    fn parse_sexpr(tokens: &[String], cursor: &mut usize, depth: usize) -> Result<Sexpr, String> {
        if depth > 64 {
            return Err("z3 model nests deeper than 64 levels".into());
        }
        match tokens.get(*cursor) {
            Some(token) if token == "(" => {
                *cursor += 1;
                let mut items = Vec::new();
                loop {
                    match tokens.get(*cursor) {
                        Some(token) if token == ")" => {
                            *cursor += 1;
                            return Ok(Sexpr::List(items));
                        }
                        Some(_) => items.push(parse_sexpr(tokens, cursor, depth + 1)?),
                        None => return Err("unbalanced parentheses in z3 model".into()),
                    }
                }
            }
            Some(token) if token == ")" => Err("unexpected ')' in z3 model".into()),
            Some(token) => {
                *cursor += 1;
                Ok(Sexpr::Atom(token.clone()))
            }
            None => Err("truncated z3 model".into()),
        }
    }

    /// Exact numeric values: numerals, decimals, `(- v)`, `(/ a b)`.
    fn rational_value(sexpr: &Sexpr) -> Result<BigRational, String> {
        match sexpr {
            Sexpr::Atom(atom) => rational_atom(atom),
            Sexpr::List(items) => match items.as_slice() {
                [Sexpr::Atom(op), value] if op == "-" => Ok(-rational_value(value)?),
                [Sexpr::Atom(op), numer, denom] if op == "/" => {
                    let denom = rational_value(denom)?;
                    if denom.is_zero() {
                        return Err("z3 model contains a zero denominator".into());
                    }
                    Ok(rational_value(numer)? / denom)
                }
                _ => Err("unsupported z3 model value shape".into()),
            },
        }
    }

    fn rational_atom(atom: &str) -> Result<BigRational, String> {
        if let Some((int_part, frac_part)) = atom.split_once('.') {
            if int_part.is_empty()
                || !int_part.bytes().all(|b| b.is_ascii_digit())
                || !frac_part.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(format!("unsupported z3 numeral '{atom}'"));
            }
            let digits = format!("{int_part}{frac_part}");
            let numer = digits
                .parse::<BigInt>()
                .map_err(|error| format!("unsupported z3 numeral '{atom}': {error}"))?;
            let denom = BigInt::from(10u8).pow(frac_part.len() as u32);
            return Ok(BigRational::new(numer, denom));
        }
        if atom.is_empty() || !atom.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("unsupported z3 numeral '{atom}'"));
        }
        atom.parse::<BigInt>()
            .map(BigRational::from_integer)
            .map_err(|error| format!("unsupported z3 numeral '{atom}': {error}"))
    }
}

// ---------------------------------------------------------------------------
// checker — the ONLY constructor of Proved/Disproved (trusted side)
// ---------------------------------------------------------------------------

pub(crate) mod checker {
    use super::emit::{Cmp, Formula, LinExpr};
    use super::*;

    /// Accept an `unsat` negation verdict: independently replay the
    /// certificate (re-lower, re-emit, digest-compare, solver identity) before
    /// constructing `Proved`.
    pub(crate) fn accept_unsat(
        claim: &MathExpr,
        logic: SmtLogic,
        script: String,
        obligation_digest: String,
        z3_version: String,
    ) -> Result<SmtProofResult, String> {
        let certificate = SmtCertificate {
            version: 1,
            logic,
            obligation_digest,
            z3_version,
            script,
        };
        let expected_version = certificate.z3_version.clone();
        verify_smt_certificate(claim, &certificate, Some(&expected_version))?;
        Ok(SmtProofResult::Proved { certificate })
    }

    /// Accept a `sat` model of the NEGATED claim: the model must be sorted for
    /// the logic (integers in QF_LIA), cover every obligation variable, and
    /// FALSIFY the claim under exact rational substitution in our evaluator —
    /// z3's own verdict is never the acceptance criterion.
    pub(crate) fn accept_model(
        claim: &MathExpr,
        logic: SmtLogic,
        model: z3run::Model,
    ) -> Result<SmtProofResult, String> {
        let obligation = emit::lower_claim(claim, logic)?;
        for name in &obligation.vars {
            let value = model
                .get(name)
                .ok_or_else(|| format!("z3 model omits variable '{name}'"))?;
            if logic == SmtLogic::QfLia && !value.is_integer() {
                return Err(format!(
                    "z3 model value {value} for '{name}' is not an integer in QF_LIA"
                ));
            }
        }
        if eval_formula(&obligation.formula, &model)? {
            return Err("z3 model does not falsify the claim under exact replay".into());
        }
        // BTreeMap iteration = lexicographic by variable name (documented
        // counterexample order).
        Ok(SmtProofResult::Disproved {
            counterexample: model.into_iter().collect(),
        })
    }

    /// Exact rational evaluation of a lowered formula under a model.
    pub(crate) fn eval_formula(
        formula: &Formula,
        model: &BTreeMap<String, BigRational>,
    ) -> Result<bool, String> {
        match formula {
            Formula::Bool(value) => Ok(*value),
            Formula::Atom(cmp, term) => {
                let value = eval_linexpr(term, model)?;
                Ok(match cmp {
                    Cmp::Eq => value.is_zero(),
                    Cmp::Ne => !value.is_zero(),
                    Cmp::Lt => value.is_negative(),
                    Cmp::Le => !value.is_positive(),
                    Cmp::Gt => value.is_positive(),
                    Cmp::Ge => !value.is_negative(),
                })
            }
            Formula::Not(inner) => Ok(!eval_formula(inner, model)?),
            Formula::And(left, right) => {
                Ok(eval_formula(left, model)? && eval_formula(right, model)?)
            }
            Formula::Or(left, right) => {
                Ok(eval_formula(left, model)? || eval_formula(right, model)?)
            }
            Formula::Implies(left, right) => {
                Ok(!eval_formula(left, model)? || eval_formula(right, model)?)
            }
        }
    }

    fn eval_linexpr(
        term: &LinExpr,
        model: &BTreeMap<String, BigRational>,
    ) -> Result<BigRational, String> {
        let mut sum = term.constant.clone();
        for (name, coeff) in &term.coeffs {
            let value = model
                .get(name)
                .ok_or_else(|| format!("model omits variable '{name}'"))?;
            sum += coeff * value;
        }
        Ok(sum)
    }
}
