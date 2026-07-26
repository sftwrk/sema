//! Bounded SMT boundary (W4 items 3–4): checked native QF_LIA/QF_LRA
//! tautology certificates, external solver reports, and finite-CSP certificates.
//!
//! Fragment: quantifier-free claims built from integer/real *linear* arithmetic
//! (`+`, `-`, scalar `*`, division by a nonzero constant), the comparisons
//! `= != < <= > >=`, and the connectives `and`/`or`/`not`/`implies`. Everything
//! else (nonlinear products, `iff`/`xor`, floor-division/modulo, functions,
//! quantifiers, …) returns a typed `Unknown(reason)` — never an approximation.
//!
//! Trust model keeps external decisions separate from checked native proofs:
//! - [`emit`] lowers a claim into a canonical exact linear IR and a canonical
//!   SMT-LIB2 script (deterministic: variables in lexicographic byte order,
//!   atoms normalized to `term <cmp> 0`).
//! - [`z3run`] drives the *untrusted* external producer: the Z3 binary the
//!   operator authorizes through `SEMA_Z3`. There is no compiled-in default
//!   path and no PATH fallback; unconfigured ⇒ typed
//!   `Unknown("z3-unavailable…")`, fail closed. Every invocation is bounded
//!   (soft `-t` per query, hard `-T` per process, script and output byte
//!   ceilings).
//! - [`native_proof`] proves only formulas that survive exhaustive replay in a
//!   bounded propositional kernel after exact linear normalization. This is
//!   sound for every theory valuation because every such valuation induces one
//!   of the exhaustively checked atom valuations. Its proof object and
//!   single-assertion negated-obligation core are independently replayable.
//! - [`solver_evidence`] records external negation-`unsat` only as
//!   `UnverifiedUnsat`. Its SHA-256-bound script, logic, and self-reported
//!   solver identity provide replayable provenance, not theorem truth. An
//!   arbitrary configured executable can print `unsat`, so this boundary
//!   cannot construct `Proved`.
//! - [`checker`] accepts a `sat` model only after exact rational substitution
//!   in our evaluator independently demonstrates that it falsifies the claim;
//!   `unknown` is preserved. External output never enters the checked native
//!   proof path.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, ToPrimitive, Zero};
use sema_core::math_ast::MathExpr;
use sha2::{Digest, Sha256};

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
/// Maximum diagnostic bytes read from one z3 invocation.
pub const MAX_Z3_STDERR_BYTES: usize = 8 << 10;
/// Soft per-query z3 timeout (`-t:`), milliseconds.
pub const Z3_SOFT_TIMEOUT_MS: u32 = 5_000;
/// Hard per-process z3 timeout (`-T:`), seconds.
pub const Z3_HARD_TIMEOUT_SECS: u32 = 30;
/// Host-enforced wall deadline; independent of solver-provided timeout flags.
pub const Z3_HOST_TIMEOUT_MS: u64 = (Z3_HARD_TIMEOUT_SECS as u64 + 1) * 1_000;
/// Host-enforced wall deadline for the solver identity probe.
pub const Z3_VERSION_TIMEOUT_MS: u64 = 5_000;
/// Maximum variables in a finite CSP.
pub const MAX_CSP_VARIABLES: usize = 8;
/// Maximum finite-CSP search space (product of domain sizes).
pub const MAX_CSP_SPACE: u64 = 1_000_000;
/// Maximum independent normalized atoms in one checked native proof.
pub const MAX_NATIVE_PROOF_ATOMS: usize = 12;
/// Maximum formula nodes replayed for every native-proof atom valuation.
pub const MAX_NATIVE_PROOF_NODES: usize = 4_096;
/// Stable identity of the bounded native proof calculus.
pub const NATIVE_PROOF_KERNEL: &str = "sema-native-qf-linear-tautology-v1";

/// Environment variable naming the operator-authorized solver binary.
const Z3_ENV_OVERRIDE: &str = "SEMA_Z3";
/// Typed unavailability reported when no solver binary is authorized.
pub const Z3_UNAVAILABLE_REASON: &str =
    "z3-unavailable: no solver configured; set SEMA_Z3 to the path of a z3 binary";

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

/// Replayable provenance for an external solver's `unsat` report: the
/// canonical decision script, its digest, the selected logic, and the
/// self-reported solver identity. This evidence does not contain an
/// independently checkable proof object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmtSolverEvidence {
    pub version: u8,
    pub logic: SmtLogic,
    /// SHA-256 hex digest of `script`.
    pub obligation_digest: String,
    /// Exact `z3 --version` line of the producing solver.
    pub z3_version: String,
    /// Canonical SMT-LIB2 decision script (assert-negation + check-sat).
    pub script: String,
}

impl SmtSolverEvidence {
    /// Stable evidence reference binding digest + logic + solver identity.
    pub fn evidence_ref(&self) -> String {
        let identity = format!(
            "{}|{}|{}|{}",
            self.version,
            self.logic.smt_name(),
            self.obligation_digest,
            self.z3_version
        );
        format!(
            "sema:evidence:smt-solver:v1:{}:{}",
            self.logic.ref_name(),
            sha256_hex(identity.as_bytes())
        )
    }
}
/// Independently replayable certificate for a bounded native linear-arithmetic
/// tautology proof. `unsat_core` names the sole assertion in the canonical
/// negated-obligation script; it is never sourced from an external solver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmtCheckedProof {
    pub version: u8,
    pub logic: SmtLogic,
    pub kernel: String,
    pub obligation_digest: String,
    pub atom_digests: Vec<String>,
    pub assignments_checked: u64,
    pub unsat_core: Vec<String>,
}

impl SmtCheckedProof {
    /// Domain-separated stable identity over every proof field.
    pub fn proof_ref(&self) -> String {
        let mut identity = Vec::new();
        append_identity_field(&mut identity, &self.version.to_string());
        append_identity_field(&mut identity, self.logic.smt_name());
        append_identity_field(&mut identity, &self.kernel);
        append_identity_field(&mut identity, &self.obligation_digest);
        append_identity_field(&mut identity, &self.assignments_checked.to_string());
        append_identity_field(&mut identity, "atom_digests");
        append_identity_field(&mut identity, &self.atom_digests.len().to_string());
        for atom in &self.atom_digests {
            append_identity_field(&mut identity, atom);
        }
        append_identity_field(&mut identity, "unsat_core");
        append_identity_field(&mut identity, &self.unsat_core.len().to_string());
        for core in &self.unsat_core {
            append_identity_field(&mut identity, core);
        }
        format!(
            "sema:proof:smt-native:v1:{}:{}",
            self.logic.ref_name(),
            sha256_hex(&identity)
        )
    }
}

/// Produce a checked proof only when the bounded native calculus establishes
/// the claim for every valuation of its normalized propositional atoms.
///
/// This never invokes or consumes an external solver. `Ok(None)` means the
/// bounded calculus did not establish the claim; it is not a disproof.
pub fn prove_checked_smt_claim(
    claim: &MathExpr,
    logic: SmtLogic,
) -> Result<Option<SmtCheckedProof>, String> {
    let proof = native_proof::derive(claim, logic)?;
    if let Some(proof) = &proof {
        verify_checked_smt_proof(claim, proof)?;
    }
    Ok(proof)
}

/// Replay every derivable field and the complete bounded valuation proof.
/// Mutated, mismatched, or unsupported certificates fail closed.
pub fn verify_checked_smt_proof(claim: &MathExpr, proof: &SmtCheckedProof) -> Result<(), String> {
    native_proof::verify(claim, proof)
}

fn append_identity_field(identity: &mut Vec<u8>, field: &str) {
    identity.extend_from_slice(&(field.len() as u64).to_be_bytes());
    identity.extend_from_slice(field.as_bytes());
}

/// Outcome of one bounded SMT obligation. External `unsat` is deliberately
/// distinct from proof: only an independently checkable proof object may ever
/// introduce a proved outcome in a higher-level proof API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SmtProofResult {
    UnverifiedUnsat {
        evidence: SmtSolverEvidence,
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
    let mut executor = HostZ3Executor;
    prove_claim_with_executor(solver, claim, logic, &mut executor)
}

/// Run one proof through a caller-provided process boundary. The runtime uses
/// this seam to apply policy-derived OS confinement without coupling this crate
/// to interpreter or governance state.
pub fn prove_claim_with_executor(
    solver: &Z3Solver,
    claim: &MathExpr,
    logic: SmtLogic,
    executor: &mut dyn Z3ProcessExecutor,
) -> SmtProofResult {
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
    let raw = match solver.run_with_executor(&script, executor) {
        Ok(raw) => raw,
        Err(reason) => {
            return SmtProofResult::Unknown {
                reason: format!("z3 invocation failed: {reason}"),
            }
        }
    };
    match z3run::parse_solver_output(&raw) {
        Ok((z3run::Verdict::Unsat, _)) => {
            let digest = sha256_hex(script.as_bytes());
            solver_evidence::record_unsat(
                claim,
                logic,
                script,
                digest,
                solver.version().to_string(),
            )
            .unwrap_or_else(|reason| SmtProofResult::Unknown {
                reason: format!("solver evidence rejected: {reason}"),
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
                let raw = match solver.run_with_executor(&model_script, executor) {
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
            reason: format!("z3 returned unknown within the {Z3_SOFT_TIMEOUT_MS} ms soft timeout"),
        },
        Ok((z3run::Verdict::Timeout, _)) => SmtProofResult::Unknown {
            reason: format!("z3 hard timeout after {Z3_HARD_TIMEOUT_SECS} s"),
        },
        Err(reason) => SmtProofResult::Unknown {
            reason: format!("unparseable z3 output: {reason}"),
        },
    }
}

/// Verify external-solver provenance: re-lower the claim, re-emit the
/// canonical script, and compare script + digest (+ the self-reported solver
/// identity when supplied). This checks evidence integrity, not theorem truth.
pub fn verify_smt_solver_evidence(
    claim: &MathExpr,
    evidence: &SmtSolverEvidence,
    expected_z3_version: Option<&str>,
) -> Result<(), String> {
    if evidence.version != 1 {
        return Err(format!(
            "unsupported SMT solver evidence version {}",
            evidence.version
        ));
    }
    let obligation = emit::lower_claim(claim, evidence.logic)?;
    let script = emit::proof_script(&obligation)?;
    if script != evidence.script {
        return Err("solver evidence script does not replay from the claim".into());
    }
    let digest = sha256_hex(script.as_bytes());
    if digest != evidence.obligation_digest {
        return Err("solver evidence digest does not match the replayed script".into());
    }
    if let Some(expected) = expected_z3_version {
        if expected != evidence.z3_version {
            return Err(format!(
                "solver evidence identity '{}' does not match the resolved z3 '{}'",
                evidence.z3_version, expected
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
            .map(|(name, value)| {
                (
                    name.clone(),
                    BigRational::from_integer(BigInt::from(*value)),
                )
            })
            .collect::<BTreeMap<_, _>>();
        if checker::eval_formula(&csp.formula, &model)? {
            let certificate = CspCertificate {
                version: 1,
                vars: csp.vars.clone(),
                assignment: pairs,
            };
            // Fail closed: an accepted solution that cannot replay is an
            // internal defect, never silently returned.
            verify_csp_certificate(csp, &certificate).map_err(|reason| {
                format!("enumerator produced an uncertifiable solution: {reason}")
            })?;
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
        model.insert(
            name.clone(),
            BigRational::from_integer(BigInt::from(*value)),
        );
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
                    let value = model
                        .get(&var.name)
                        .ok_or_else(|| format!("z3 model omits CSP variable '{}'", var.name))?;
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
        return Err(format!("CSP script exceeds {MAX_SMT_SCRIPT_BYTES} bytes"));
    }
    Ok(script)
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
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
                MathBin::Eq
                | MathBin::Ne
                | MathBin::Lt
                | MathBin::Le
                | MathBin::Gt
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
        let magnitude = if negative {
            -value.clone()
        } else {
            value.clone()
        };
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
// native_proof — bounded, solver-independent tautology certificates
// ---------------------------------------------------------------------------

mod native_proof {
    use super::emit::{Cmp, Formula, LinExpr};
    use super::*;

    #[derive(Clone, Debug)]
    enum ReplayFormula {
        Constant(bool),
        Atom { index: usize, polarity: bool },
        Not(Box<ReplayFormula>),
        And(Box<ReplayFormula>, Box<ReplayFormula>),
        Or(Box<ReplayFormula>, Box<ReplayFormula>),
        Implies(Box<ReplayFormula>, Box<ReplayFormula>),
    }

    impl ReplayFormula {
        fn evaluate(&self, assignment: u64) -> bool {
            match self {
                ReplayFormula::Constant(value) => *value,
                ReplayFormula::Atom { index, polarity } => {
                    ((assignment >> index) & 1 == 1) == *polarity
                }
                ReplayFormula::Not(inner) => !inner.evaluate(assignment),
                ReplayFormula::And(left, right) => {
                    left.evaluate(assignment) && right.evaluate(assignment)
                }
                ReplayFormula::Or(left, right) => {
                    left.evaluate(assignment) || right.evaluate(assignment)
                }
                ReplayFormula::Implies(left, right) => {
                    !left.evaluate(assignment) || right.evaluate(assignment)
                }
            }
        }
    }

    enum AtomProjection {
        Constant(bool),
        Symbol { key: String, polarity: bool },
    }

    pub(super) fn derive(
        claim: &MathExpr,
        logic: SmtLogic,
    ) -> Result<Option<SmtCheckedProof>, String> {
        let obligation = emit::lower_claim(claim, logic)?;
        let mut atoms = BTreeSet::new();
        let mut nodes = 0;
        collect_atoms(&obligation.formula, logic, &mut atoms, &mut nodes)?;
        if atoms.len() > MAX_NATIVE_PROOF_ATOMS {
            return Err(format!(
                "checked native SMT proofs support at most {MAX_NATIVE_PROOF_ATOMS} \
                 independent normalized atoms, got {}",
                atoms.len()
            ));
        }
        let atom_indices = atoms
            .iter()
            .enumerate()
            .map(|(index, atom)| (atom.clone(), index))
            .collect::<BTreeMap<_, _>>();
        let replay = compile(&obligation.formula, logic, &atom_indices)?;
        let assignments_checked = 1_u64 << atoms.len();
        for assignment in 0..assignments_checked {
            if !replay.evaluate(assignment) {
                return Ok(None);
            }
        }
        let script = emit::proof_script(&obligation)?;
        let obligation_digest = sha256_hex(script.as_bytes());
        Ok(Some(SmtCheckedProof {
            version: 1,
            logic,
            kernel: NATIVE_PROOF_KERNEL.into(),
            obligation_digest: obligation_digest.clone(),
            atom_digests: atoms
                .iter()
                .map(|atom| sha256_hex(atom.as_bytes()))
                .collect(),
            assignments_checked,
            unsat_core: vec![format!("assert:not:{obligation_digest}")],
        }))
    }

    pub(super) fn verify(claim: &MathExpr, proof: &SmtCheckedProof) -> Result<(), String> {
        if proof.version != 1 {
            return Err(format!(
                "unsupported checked SMT proof version {}",
                proof.version
            ));
        }
        if proof.kernel != NATIVE_PROOF_KERNEL {
            return Err(format!(
                "unsupported checked SMT proof kernel '{}'",
                proof.kernel
            ));
        }
        let expected = derive(claim, proof.logic)?.ok_or_else(|| {
            "claim is not established by the checked native SMT kernel".to_string()
        })?;
        if &expected != proof {
            return Err("checked SMT proof fields do not match complete native replay".into());
        }
        Ok(())
    }

    fn collect_atoms(
        formula: &Formula,
        logic: SmtLogic,
        atoms: &mut BTreeSet<String>,
        nodes: &mut usize,
    ) -> Result<(), String> {
        *nodes += 1;
        if *nodes > MAX_NATIVE_PROOF_NODES {
            return Err(format!(
                "checked native SMT proofs support at most {MAX_NATIVE_PROOF_NODES} formula nodes"
            ));
        }
        match formula {
            Formula::Bool(_) => {}
            Formula::Atom(cmp, term) => {
                if let AtomProjection::Symbol { key, .. } = project_atom(*cmp, term, logic) {
                    atoms.insert(key);
                }
            }
            Formula::Not(inner) => collect_atoms(inner, logic, atoms, nodes)?,
            Formula::And(left, right)
            | Formula::Or(left, right)
            | Formula::Implies(left, right) => {
                collect_atoms(left, logic, atoms, nodes)?;
                collect_atoms(right, logic, atoms, nodes)?;
            }
        }
        Ok(())
    }

    fn compile(
        formula: &Formula,
        logic: SmtLogic,
        atom_indices: &BTreeMap<String, usize>,
    ) -> Result<ReplayFormula, String> {
        Ok(match formula {
            Formula::Bool(value) => ReplayFormula::Constant(*value),
            Formula::Atom(cmp, term) => match project_atom(*cmp, term, logic) {
                AtomProjection::Constant(value) => ReplayFormula::Constant(value),
                AtomProjection::Symbol { key, polarity } => ReplayFormula::Atom {
                    index: *atom_indices
                        .get(&key)
                        .ok_or_else(|| "native proof atom index is missing".to_string())?,
                    polarity,
                },
            },
            Formula::Not(inner) => {
                ReplayFormula::Not(Box::new(compile(inner, logic, atom_indices)?))
            }
            Formula::And(left, right) => ReplayFormula::And(
                Box::new(compile(left, logic, atom_indices)?),
                Box::new(compile(right, logic, atom_indices)?),
            ),
            Formula::Or(left, right) => ReplayFormula::Or(
                Box::new(compile(left, logic, atom_indices)?),
                Box::new(compile(right, logic, atom_indices)?),
            ),
            Formula::Implies(left, right) => ReplayFormula::Implies(
                Box::new(compile(left, logic, atom_indices)?),
                Box::new(compile(right, logic, atom_indices)?),
            ),
        })
    }

    fn project_atom(cmp: Cmp, term: &LinExpr, logic: SmtLogic) -> AtomProjection {
        if term.coeffs.is_empty() {
            let value = &term.constant;
            return AtomProjection::Constant(match cmp {
                Cmp::Eq => value.is_zero(),
                Cmp::Ne => !value.is_zero(),
                Cmp::Lt => value.is_negative(),
                Cmp::Le => !value.is_positive(),
                Cmp::Gt => value.is_positive(),
                Cmp::Ge => !value.is_negative(),
            });
        }
        let (base_cmp, polarity) = match cmp {
            Cmp::Eq => (Cmp::Eq, true),
            Cmp::Ne => (Cmp::Eq, false),
            Cmp::Lt => (Cmp::Lt, true),
            Cmp::Ge => (Cmp::Lt, false),
            Cmp::Le => (Cmp::Le, true),
            Cmp::Gt => (Cmp::Le, false),
        };
        AtomProjection::Symbol {
            key: emit::formula_smt(&Formula::Atom(base_cmp, term.clone()), logic),
            polarity,
        }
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
    /// Pathname of the solver the operator authorized, selected without
    /// touching the filesystem or starting a process, so callers can
    /// authorize that exact resource first.
    ///
    /// Resolution is deliberately two-step:
    /// 1. `SEMA_Z3` — used verbatim as the solver pathname.
    /// 2. `None` — nothing is configured, which is typed unavailability
    ///    ([`Z3_UNAVAILABLE_REASON`]), never a panic.
    ///
    /// There is intentionally no compiled-in default and no `PATH` fallback:
    /// an SMT report only means something when the operator can name the exact
    /// binary that produced it, and adopting whatever `z3` happens to sit on
    /// `PATH` would silently substitute an unauthorized prover.
    pub fn configured_path() -> Option<PathBuf> {
        std::env::var_os(Z3_ENV_OVERRIDE).map(PathBuf::from)
    }

    /// Resolve and identity-check the solver named by
    /// [`Z3Solver::configured_path`]. Unconfigured or absent ⇒ typed
    /// `z3-unavailable` error, fail closed.
    pub fn resolve() -> Result<Z3Solver, String> {
        Z3Solver::resolve_with_override(None)
    }

    /// [`Z3Solver::resolve`] pinned to an explicit path (tests use this
    /// instead of mutating the process environment); `None` defers to
    /// [`Z3Solver::configured_path`].
    pub fn resolve_with_override(override_path: Option<PathBuf>) -> Result<Z3Solver, String> {
        let mut executor = HostZ3Executor;
        Self::resolve_with_timeout_and_executor(
            override_path,
            Duration::from_millis(Z3_VERSION_TIMEOUT_MS),
            &mut executor,
        )
    }

    /// Resolve and identity-check a configured solver through a caller-owned
    /// process executor.
    pub fn resolve_with_executor(
        override_path: Option<PathBuf>,
        executor: &mut dyn Z3ProcessExecutor,
    ) -> Result<Z3Solver, String> {
        Self::resolve_with_timeout_and_executor(
            override_path,
            Duration::from_millis(Z3_VERSION_TIMEOUT_MS),
            executor,
        )
    }

    #[cfg(test)]
    fn resolve_with_timeout(
        override_path: Option<PathBuf>,
        timeout: Duration,
    ) -> Result<Z3Solver, String> {
        let mut executor = HostZ3Executor;
        Self::resolve_with_timeout_and_executor(override_path, timeout, &mut executor)
    }

    fn resolve_with_timeout_and_executor(
        override_path: Option<PathBuf>,
        timeout: Duration,
        executor: &mut dyn Z3ProcessExecutor,
    ) -> Result<Z3Solver, String> {
        let path = match override_path.or_else(Self::configured_path) {
            Some(path) => path,
            None => return Err(Z3_UNAVAILABLE_REASON.to_string()),
        };
        if !path.is_file() {
            return Err(format!(
                "z3-unavailable: solver binary {} not found (set {Z3_ENV_OVERRIDE} to a z3 binary)",
                path.display()
            ));
        }
        let output = executor
            .execute(
                &path,
                &["--version".to_string()],
                None,
                Z3ProcessLimits {
                    stdout_bytes: 4_096,
                    stderr_bytes: 4_096,
                    timeout,
                },
                "z3 version probe",
            )
            .map_err(|error| format!("z3-unavailable: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "z3-unavailable: {} --version exited with {}",
                path.display(),
                output.status
            ));
        }
        let version = String::from_utf8(output.stdout)
            .map_err(|error| format!("z3-unavailable: --version is not UTF-8: {error}"))?
            .trim()
            .to_string();
        if version.is_empty() {
            return Err(format!(
                "z3-unavailable: {} --version produced no output",
                path.display()
            ));
        }
        if !output.stderr.is_empty() {
            return Err(format!(
                "z3-unavailable: {} --version wrote to stderr: {}",
                path.display(),
                String::from_utf8_lossy(&output.stderr).trim()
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
        let mut executor = HostZ3Executor;
        self.run_with_executor(script, &mut executor)
    }

    fn run_with_executor(
        &self,
        script: &str,
        executor: &mut dyn Z3ProcessExecutor,
    ) -> Result<String, String> {
        if script.len() > MAX_SMT_SCRIPT_BYTES {
            return Err(format!("script exceeds {MAX_SMT_SCRIPT_BYTES} bytes"));
        }
        let args = [
            "-smt2".to_string(),
            "-in".to_string(),
            format!("-t:{Z3_SOFT_TIMEOUT_MS}"),
            format!("-T:{Z3_HARD_TIMEOUT_SECS}"),
        ];
        let output = executor.execute(
            &self.path,
            &args,
            Some(script.as_bytes().to_vec()),
            Z3ProcessLimits {
                stdout_bytes: MAX_Z3_OUTPUT_BYTES,
                stderr_bytes: MAX_Z3_STDERR_BYTES,
                timeout: Duration::from_millis(Z3_HOST_TIMEOUT_MS),
            },
            "z3 query",
        )?;
        let stdout = String::from_utf8(output.stdout)
            .map_err(|error| format!("z3-protocol: stdout is not UTF-8: {error}"))?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.trim().is_empty() {
            return Err(format!("z3-stderr: {}", stderr.trim()));
        }
        // `-T:` hard timeouts legitimately exit nonzero after printing the
        // `timeout` token; every other nonzero exit is a hard failure.
        if !output.status.success() && stdout.trim() != "timeout" {
            return Err(format!(
                "z3-exit: z3 exited with {}: {}",
                output.status,
                stdout.trim()
            ));
        }
        if stdout.trim().is_empty() {
            return Err(format!(
                "z3-protocol: z3 produced no output (status {})",
                output.status
            ));
        }
        Ok(stdout)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Z3ProcessLimits {
    pub stdout_bytes: usize,
    pub stderr_bytes: usize,
    pub timeout: Duration,
}

#[derive(Debug)]
pub struct Z3ProcessOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Host-process execution seam. `sema-math` owns lowering, strict protocol
/// parsing, and evidence semantics; callers own the confinement boundary.
pub trait Z3ProcessExecutor {
    fn execute(
        &mut self,
        path: &std::path::Path,
        args: &[String],
        input: Option<Vec<u8>>,
        limits: Z3ProcessLimits,
        label: &str,
    ) -> Result<Z3ProcessOutput, String>;
}

struct HostZ3Executor;

impl Z3ProcessExecutor for HostZ3Executor {
    fn execute(
        &mut self,
        path: &std::path::Path,
        args: &[String],
        input: Option<Vec<u8>>,
        limits: Z3ProcessLimits,
        label: &str,
    ) -> Result<Z3ProcessOutput, String> {
        run_z3_process(path, args, input, limits, label)
    }
}

enum Z3ProcessEvent {
    Complete,
    Error(String),
}

/// Concurrency contract.
///
/// Four threads take part. Three detached workers each own exactly one pipe and
/// report through `event_tx`; the caller owns the child, the deadline, and the
/// reap. The stdout/stderr readers stream until EOF, bounded by
/// `limits.stdout_bytes`/`limits.stderr_bytes`; the stdin writer pushes
/// `input` once. Each signals `Complete` on success, or `Error` for a read
/// failure, a write failure, or an over-limit stream.
///
/// No required `Complete` can be dropped. Every worker sends at most one event
/// and returns on the next statement, so at most three events ever exist for a
/// capacity-4 channel and `try_send` can never fail with `Full`.
/// `required_completions` therefore counts real terminations, not best-effort
/// pings.
///
/// The call is bounded unconditionally. `recv_timeout` counts down to one
/// deadline derived from `started`, so every early exit returns by
/// `limits.timeout`. The joins after the loop cannot reintroduce a stall: a
/// worker signals `Complete` only immediately before returning, and the direct
/// child is `SIGKILL`ed before `wait`, which no child can catch or defer.
///
/// Workers are deliberately NOT bounded. Every early return drops the worker
/// handles instead of joining them, because joining would let a solver that
/// withholds EOF drag the call past its own deadline — the exact attack
/// `escaped_pipe_holder_cannot_extend_the_call_deadline` pins down. The
/// consequence is that a descendant which escapes the process group (`setsid`)
/// while holding a pipe end can keep one worker parked in `read`/`write_all`
/// after this function has returned. Such a worker leaks until that descendant
/// exits; its buffer stays bounded by `limits`, and it can never influence a
/// verdict, because the caller has already returned a typed error. Bounding the
/// workers themselves needs `O_NONBLOCK` pipes driven by `poll`, which this
/// crate does not do today.
///
/// Descendant containment is Unix-only: `isolate_z3_process_group` and
/// `kill_z3_process_group` are no-ops elsewhere, so on non-Unix hosts only the
/// direct child is terminated.
fn run_z3_process(
    path: &std::path::Path,
    args: &[String],
    input: Option<Vec<u8>>,
    limits: Z3ProcessLimits,
    label: &str,
) -> Result<Z3ProcessOutput, String> {
    let started = Instant::now();
    let mut command = Command::new(path);
    command
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    isolate_z3_process_group(&mut command);
    let mut child = command
        .spawn()
        .map_err(|error| format!("z3-spawn: failed to spawn {}: {error}", path.display()))?;
    let stdout = take_pipe(&mut child, label, "stdout", |child| child.stdout.take())?;
    let stderr = take_pipe(&mut child, label, "stderr", |child| child.stderr.take())?;
    let (event_tx, event_rx) = mpsc::sync_channel(4);
    let stdout_reader =
        match capture_z3_output(stdout, "stdout", limits.stdout_bytes, event_tx.clone()) {
            Ok(reader) => reader,
            Err(error) => {
                terminate_z3(&mut child);
                return Err(error);
            }
        };
    let stderr_reader =
        match capture_z3_output(stderr, "stderr", limits.stderr_bytes, event_tx.clone()) {
            Ok(reader) => reader,
            Err(error) => {
                terminate_z3(&mut child);
                return Err(error);
            }
        };
    let writer = match input {
        Some(input) => {
            let mut stdin = match take_pipe(&mut child, label, "stdin", |child| child.stdin.take())
            {
                Ok(stdin) => stdin,
                Err(error) => return Err(error),
            };
            let writer_events = event_tx.clone();
            let writer = thread::Builder::new()
                .name("sema-z3-stdin".into())
                .spawn(move || {
                    let result = match stdin.write_all(&input) {
                        Ok(()) => Ok(()),
                        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                        Err(error) => Err(format!("z3-io: write stdin: {error}")),
                    };
                    match &result {
                        Ok(()) => {
                            let _ = writer_events.try_send(Z3ProcessEvent::Complete);
                        }
                        Err(error) => {
                            let _ = writer_events.try_send(Z3ProcessEvent::Error(error.clone()));
                        }
                    }
                    result
                });
            match writer {
                Ok(writer) => Some(writer),
                Err(error) => {
                    terminate_z3(&mut child);
                    return Err(format!("z3-spawn: spawn stdin writer: {error}"));
                }
            }
        }
        None => None,
    };
    drop(event_tx);
    let deadline = started
        .checked_add(limits.timeout)
        .unwrap_or_else(Instant::now);
    let required_completions = if writer.is_some() { 3 } else { 2 };
    let mut completions = 0;
    while completions < required_completions {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match event_rx.recv_timeout(remaining) {
            Ok(Z3ProcessEvent::Complete) => completions += 1,
            Ok(Z3ProcessEvent::Error(error)) => {
                terminate_z3(&mut child);
                return Err(error);
            }
            Err(RecvTimeoutError::Disconnected) => {
                terminate_z3(&mut child);
                return Err(format!("z3-io: {label} protocol workers disconnected"));
            }
            Err(RecvTimeoutError::Timeout) => {
                terminate_z3(&mut child);
                return Err(format!(
                    "z3-timeout: {label} exceeded {} ms",
                    limits.timeout.as_millis()
                ));
            }
        }
    }
    // The group leader remains unreaped until this point, so its process-group
    // id cannot be recycled while descendants are terminated.
    kill_z3_process_group(&child);
    // A process that closes both protocol streams but remains alive is not a
    // successful solver; terminate the direct child before the bounded reap.
    let _ = child.kill();
    let status = match child.wait() {
        Ok(status) => status,
        Err(error) => {
            terminate_z3(&mut child);
            return Err(format!("z3-io: wait for {label}: {error}"));
        }
    };
    let writer_result = match writer {
        Some(writer) => writer
            .join()
            .map_err(|_| "z3-io: stdin writer panicked".to_string())?,
        None => Ok(()),
    };
    let stdout = join_capture(stdout_reader);
    let stderr = join_capture(stderr_reader);
    writer_result?;
    Ok(Z3ProcessOutput {
        status,
        stdout: stdout?,
        stderr: stderr?,
    })
}

fn take_pipe<T>(
    child: &mut Child,
    label: &str,
    pipe: &str,
    take: impl FnOnce(&mut Child) -> Option<T>,
) -> Result<T, String> {
    take(child).ok_or_else(|| {
        terminate_z3(child);
        format!("z3-spawn: {label} did not expose piped {pipe}")
    })
}

fn capture_z3_output<R: Read + Send + 'static>(
    mut reader: R,
    stream: &'static str,
    limit: usize,
    events: SyncSender<Z3ProcessEvent>,
) -> Result<JoinHandle<Result<Vec<u8>, String>>, String> {
    thread::Builder::new()
        .name(format!("sema-z3-{stream}"))
        .spawn(move || {
            let mut output = Vec::with_capacity(limit.min(8_192));
            let mut chunk = [0u8; 8_192];
            loop {
                let count = match reader.read(&mut chunk) {
                    Ok(count) => count,
                    Err(error) => {
                        let error = format!("z3-io: read {stream}: {error}");
                        let _ = events.try_send(Z3ProcessEvent::Error(error.clone()));
                        return Err(error);
                    }
                };
                if count == 0 {
                    let _ = events.try_send(Z3ProcessEvent::Complete);
                    return Ok(output);
                }
                if output.len().saturating_add(count) > limit {
                    let error = format!("z3-output-too-large: {stream} exceeded {limit} bytes");
                    let _ = events.try_send(Z3ProcessEvent::Error(error.clone()));
                    return Err(error);
                }
                output.extend_from_slice(&chunk[..count]);
            }
        })
        .map_err(|error| format!("z3-spawn: spawn {stream} reader: {error}"))
}

fn join_capture(handle: JoinHandle<Result<Vec<u8>, String>>) -> Result<Vec<u8>, String> {
    handle
        .join()
        .map_err(|_| "z3-io: output reader panicked".to_string())?
}

fn terminate_z3(child: &mut Child) {
    kill_z3_process_group(child);
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(unix)]
fn isolate_z3_process_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;

    command.process_group(0);
}

#[cfg(not(unix))]
fn isolate_z3_process_group(_command: &mut Command) {}

#[cfg(unix)]
fn kill_z3_process_group(child: &Child) {
    extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }

    // SAFETY: the child is placed in a fresh group whose id is its positive
    // OS-issued PID; the negative id targets only that group.
    unsafe {
        let _ = kill(-(child.id() as i32), 9);
    }
}

#[cfg(not(unix))]
fn kill_z3_process_group(_child: &Child) {}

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
// solver_evidence — integrity-bound, explicitly unverified solver reports
// ---------------------------------------------------------------------------

mod solver_evidence {
    use super::*;

    pub(crate) fn record_unsat(
        claim: &MathExpr,
        logic: SmtLogic,
        script: String,
        obligation_digest: String,
        z3_version: String,
    ) -> Result<SmtProofResult, String> {
        let evidence = SmtSolverEvidence {
            version: 1,
            logic,
            obligation_digest,
            z3_version,
            script,
        };
        verify_smt_solver_evidence(claim, &evidence, None)?;
        Ok(SmtProofResult::UnverifiedUnsat { evidence })
    }
}

// ---------------------------------------------------------------------------
// checker — exact local replay for external counterexamples
// ---------------------------------------------------------------------------

pub(crate) mod checker {
    use super::emit::{Cmp, Formula, LinExpr};
    use super::*;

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

#[cfg(test)]
mod native_proof_tests {
    use super::*;
    use sema_core::ast::DeclKind;
    use sema_core::math_ast::EqItemKind;
    use sema_core::parser;

    fn claim(source: &str) -> MathExpr {
        let module =
            parser::parse(&format!("equation claim() -> Bool:\n    return {source}\n")).unwrap();
        let equation = module
            .decls
            .into_iter()
            .find_map(|declaration| match declaration.kind {
                DeclKind::Equation(equation) => Some(*equation),
                _ => None,
            })
            .unwrap();
        equation
            .body
            .into_iter()
            .find_map(|item| match item.kind {
                EqItemKind::Return(expression) => Some(expression),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn native_proof_replays_normalized_theory_and_propositional_tautologies() {
        let normalized = claim(r#""x" + 1 = 1 + "x""#);
        let normalized_proof = prove_checked_smt_claim(&normalized, SmtLogic::QfLia)
            .unwrap()
            .expect("linear normalization must prove commutativity");
        assert_eq!(normalized_proof.assignments_checked, 1);
        assert!(normalized_proof.atom_digests.is_empty());
        verify_checked_smt_proof(&normalized, &normalized_proof).unwrap();

        let total_order = claim(r#""x" < 0 or "x" >= 0"#);
        let total_order_proof = prove_checked_smt_claim(&total_order, SmtLogic::QfLra)
            .unwrap()
            .expect("complementary normalized atoms must form a tautology");
        assert_eq!(total_order_proof.assignments_checked, 2);
        assert_eq!(total_order_proof.atom_digests.len(), 1);
        assert_eq!(
            total_order_proof.unsat_core,
            vec![format!(
                "assert:not:{}",
                total_order_proof.obligation_digest
            )]
        );
        verify_checked_smt_proof(&total_order, &total_order_proof).unwrap();
    }

    #[test]
    fn native_proof_never_promotes_an_unestablished_claim() {
        let false_claim = claim(r#""x" < "x""#);
        assert!(prove_checked_smt_claim(&false_claim, SmtLogic::QfLia)
            .unwrap()
            .is_none());

        let outside_calculus = claim(r#""x" < "y" implies "x" <= "y""#);
        assert!(
            prove_checked_smt_claim(&outside_calculus, SmtLogic::QfLra)
                .unwrap()
                .is_none(),
            "related but non-identical theory atoms need a stronger proof calculus"
        );
    }

    #[test]
    fn native_proof_rejects_every_mutated_field() {
        let expression = claim(r#""x" = "x""#);
        let proof = prove_checked_smt_claim(&expression, SmtLogic::QfLia)
            .unwrap()
            .unwrap();

        let mut mutated = proof.clone();
        mutated.assignments_checked += 1;
        assert!(verify_checked_smt_proof(&expression, &mutated).is_err());

        mutated = proof.clone();
        mutated.obligation_digest.push('0');
        assert!(verify_checked_smt_proof(&expression, &mutated).is_err());

        mutated = proof.clone();
        mutated.unsat_core.push("forged".into());
        assert!(verify_checked_smt_proof(&expression, &mutated).is_err());

        mutated = proof.clone();
        mutated.kernel = "forged-kernel".into();
        assert!(verify_checked_smt_proof(&expression, &mutated).is_err());
    }

    #[test]
    fn proof_reference_frames_variable_length_sections() {
        let common = SmtCheckedProof {
            version: 1,
            logic: SmtLogic::QfLia,
            kernel: NATIVE_PROOF_KERNEL.into(),
            obligation_digest: "d".repeat(64),
            atom_digests: vec!["a".into()],
            assignments_checked: 1,
            unsat_core: vec!["b".into()],
        };
        let mut repartitioned = common.clone();
        repartitioned.atom_digests.clear();
        repartitioned.unsat_core = vec!["a".into(), "b".into()];
        assert_ne!(common.proof_ref(), repartitioned.proof_ref());
    }
}

#[cfg(all(test, unix))]
mod z3_process_tests {
    use super::*;
    use sema_core::ast::DeclKind;
    use sema_core::math_ast::EqItemKind;
    use sema_core::parser;
    use std::collections::VecDeque;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::ExitStatusExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_FAKE: AtomicU64 = AtomicU64::new(0);
    const Z3_FLOOD_TEST_TIMEOUT: Duration = Duration::from_secs(10);

    struct FakeSolver {
        dir: PathBuf,
        path: PathBuf,
    }

    impl Drop for FakeSolver {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    // Each fake solver is a brand-new executable file, and some hosts screen
    // such a file on its first `execve`. Measured on Darwin 25.1/arm64: the
    // first exec of a freshly written `#!/bin/sh` script stalled 61-160 s,
    // while re-exec of the same file returned in 0 s. While a host is in that
    // state every test needing a fake to actually emit output fails with
    // `z3-timeout`, and the tests that only assert a timeout still pass — that
    // split is the tell for a host property rather than a defect in
    // `run_z3_process`. A warm host runs this whole module in ~2 s.
    fn executable(source: &str) -> FakeSolver {
        let serial = NEXT_FAKE.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("sema-z3-boundary-{}-{serial}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("fake-z3");
        fs::write(&path, source).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        FakeSolver { dir, path }
    }

    fn solver(query: &str) -> (FakeSolver, Z3Solver) {
        let fake = executable(&format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  printf 'Z3 version fake\\n'\n  exit 0\nfi\n{query}\n"
        ));
        let solver = Z3Solver {
            path: fake.path.clone(),
            version: "Z3 version fake".into(),
        };
        (fake, solver)
    }

    fn claim(source: &str) -> MathExpr {
        let module =
            parser::parse(&format!("equation claim() -> Bool:\n    return {source}\n")).unwrap();
        let equation = module
            .decls
            .into_iter()
            .find_map(|declaration| match declaration.kind {
                DeclKind::Equation(equation) => Some(*equation),
                _ => None,
            })
            .unwrap();
        equation
            .body
            .into_iter()
            .find_map(|item| match item.kind {
                EqItemKind::Return(expression) => Some(expression),
                _ => None,
            })
            .unwrap()
    }
    struct RecordedCall {
        args: Vec<String>,
        input: Option<Vec<u8>>,
        limits: Z3ProcessLimits,
        label: String,
    }

    struct RecordingExecutor {
        responses: VecDeque<Z3ProcessOutput>,
        calls: Vec<RecordedCall>,
    }

    impl RecordingExecutor {
        fn new(stdout: &[&str]) -> Self {
            Self {
                responses: stdout
                    .iter()
                    .map(|stdout| Z3ProcessOutput {
                        status: ExitStatus::from_raw(0),
                        stdout: stdout.as_bytes().to_vec(),
                        stderr: Vec::new(),
                    })
                    .collect(),
                calls: Vec::new(),
            }
        }
    }

    impl Z3ProcessExecutor for RecordingExecutor {
        fn execute(
            &mut self,
            _path: &std::path::Path,
            args: &[String],
            input: Option<Vec<u8>>,
            limits: Z3ProcessLimits,
            label: &str,
        ) -> Result<Z3ProcessOutput, String> {
            self.calls.push(RecordedCall {
                args: args.to_vec(),
                input,
                limits,
                label: label.to_string(),
            });
            self.responses
                .pop_front()
                .ok_or_else(|| "unexpected Z3 executor call".to_string())
        }
    }

    fn source_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/smt.rs")
    }

    #[test]
    fn injected_executor_handles_version_probe_and_decision_query() {
        let mut executor = RecordingExecutor::new(&["Z3 version injected\n", "unsat\n"]);
        let solver = Z3Solver::resolve_with_executor(Some(source_path()), &mut executor).unwrap();
        let result =
            prove_claim_with_executor(&solver, &claim("1 = 2"), SmtLogic::QfLia, &mut executor);

        assert!(matches!(result, SmtProofResult::UnverifiedUnsat { .. }));
        assert_eq!(executor.calls.len(), 2);
        assert_eq!(executor.calls[0].args, ["--version"]);
        assert!(executor.calls[0].input.is_none());
        assert_eq!(executor.calls[0].label, "z3 version probe");
        assert_eq!(executor.calls[0].limits.stdout_bytes, 4_096);
        let query = String::from_utf8(executor.calls[1].input.clone().unwrap()).unwrap();
        assert_eq!(executor.calls[1].label, "z3 query");
        assert!(executor.calls[1].args.iter().any(|arg| arg == "-smt2"));
        assert!(query.contains("(check-sat)"));
        assert!(!query.contains("(get-value"));
        assert!(executor.responses.is_empty());
    }

    #[test]
    fn injected_executor_handles_sat_model_rerun() {
        let mut executor =
            RecordingExecutor::new(&["Z3 version injected\n", "sat\n", "sat\n((|x| 4))\n"]);
        let solver = Z3Solver::resolve_with_executor(Some(source_path()), &mut executor).unwrap();
        let result = prove_claim_with_executor(
            &solver,
            &claim(r#""x" = 3"#),
            SmtLogic::QfLia,
            &mut executor,
        );

        assert!(
            matches!(result, SmtProofResult::Disproved { .. }),
            "{result:?}"
        );
        assert_eq!(executor.calls.len(), 3);
        let decision = String::from_utf8(executor.calls[1].input.clone().unwrap()).unwrap();
        let model = String::from_utf8(executor.calls[2].input.clone().unwrap()).unwrap();
        assert!(decision.contains("(check-sat)"));
        assert!(!decision.contains("(get-value"));
        assert!(model.contains("(check-sat)"));
        assert!(model.contains("(get-value (|x|))"));
        assert!(executor.responses.is_empty());
    }

    fn attack_limits(stdout_bytes: usize, stderr_bytes: usize) -> Z3ProcessLimits {
        Z3ProcessLimits {
            stdout_bytes,
            stderr_bytes,
            timeout: Duration::from_millis(100),
        }
    }

    fn python3_present() -> bool {
        Command::new("python3")
            .args(["-c", ""])
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    #[test]
    fn version_probe_has_a_host_deadline() {
        let fake = executable("#!/bin/sh\nwhile :; do :; done\n");
        let started = Instant::now();
        let error =
            Z3Solver::resolve_with_timeout(Some(fake.path.clone()), Duration::from_millis(75))
                .unwrap_err();
        assert!(error.contains("z3-timeout"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn query_has_a_host_deadline_and_kills_descendants() {
        let marker_dir = std::env::temp_dir().join(format!(
            "sema-z3-marker-{}-{}",
            std::process::id(),
            NEXT_FAKE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&marker_dir).unwrap();
        let marker = marker_dir.join("survived");
        let (_fake, solver) = solver(&format!(
            "( sleep 0.2; printf survived > {} ) &\nwhile :; do :; done",
            marker.display()
        ));
        let error = run_z3_process(
            &solver.path,
            &["-smt2".into(), "-in".into()],
            Some(b"(check-sat)\n".to_vec()),
            attack_limits(1_024, 1_024),
            "fake z3 query",
        )
        .unwrap_err();
        assert!(error.contains("z3-timeout"), "{error}");
        thread::sleep(Duration::from_millis(350));
        assert!(
            !marker.exists(),
            "z3 descendant survived process-group kill"
        );
        fs::remove_dir_all(marker_dir).unwrap();
    }

    #[test]
    fn closed_protocol_streams_cannot_turn_reap_into_a_hang() {
        let (_fake, solver) = solver("exec </dev/null >/dev/null 2>/dev/null\nwhile :; do :; done");
        let started = Instant::now();
        let result = run_z3_process(
            &solver.path,
            &["-smt2".into(), "-in".into()],
            Some(b"(check-sat)\n".to_vec()),
            attack_limits(1_024, 1_024),
            "closed-stream z3 query",
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        match result {
            Ok(output) => assert!(!output.status.success()),
            Err(error) => assert!(error.starts_with("z3-"), "{error}"),
        }
    }

    #[test]
    fn escaped_pipe_holder_cannot_extend_the_call_deadline() {
        if !python3_present() {
            return;
        }
        let (_fake, solver) = solver(
            "python3 -c 'import os,time; os.setsid(); time.sleep(1)' &\nwhile :; do :; done",
        );
        let started = Instant::now();
        let error = run_z3_process(
            &solver.path,
            &["-smt2".into(), "-in".into()],
            Some(b"(check-sat)\n".to_vec()),
            attack_limits(1_024, 1_024),
            "escaped-descendant z3 query",
        )
        .unwrap_err();
        assert!(error.contains("z3-timeout"), "{error}");
        assert!(started.elapsed() < Duration::from_millis(550));
        thread::sleep(Duration::from_millis(1_050));
    }

    #[test]
    fn blocked_large_stdin_and_dual_stream_flood_fail_within_deadline() {
        if !python3_present() {
            return;
        }
        let (_fake, solver) = solver(
            "python3 -c 'import sys,threading; threading.Thread(target=lambda: [sys.stderr.write(\"e\"*1024) for _ in range(1024)]).start(); [sys.stdout.write(\"o\"*1024) for _ in range(1024)]'",
        );
        let started = Instant::now();
        let error = run_z3_process(
            &solver.path,
            &["-smt2".into(), "-in".into()],
            Some(vec![b'x'; 1 << 20]),
            Z3ProcessLimits {
                stdout_bytes: 1_024,
                stderr_bytes: 1_024,
                timeout: Z3_FLOOD_TEST_TIMEOUT,
            },
            "dual-flood z3 query",
        )
        .unwrap_err();
        assert!(error.contains("z3-output-too-large"), "{error}");
        assert!(started.elapsed() < Z3_FLOOD_TEST_TIMEOUT);
    }

    #[test]
    fn stdout_and_stderr_floods_are_bounded() {
        for (stream, redirect) in [("stdout", ""), ("stderr", ">&2")] {
            let (_fake, solver) = solver(&format!(
                "while :; do printf '0123456789abcdef0123456789abcdef' {redirect}; done"
            ));
            let error = run_z3_process(
                &solver.path,
                &["-smt2".into(), "-in".into()],
                Some(b"(check-sat)\n".to_vec()),
                Z3ProcessLimits {
                    stdout_bytes: 1_024,
                    stderr_bytes: 1_024,
                    timeout: Z3_FLOOD_TEST_TIMEOUT,
                },
                "fake z3 query",
            )
            .unwrap_err();
            assert!(
                error.contains(&format!("z3-output-too-large: {stream}")),
                "{error}"
            );
        }
    }

    #[test]
    fn invalid_protocol_and_nonzero_exit_fail_loudly() {
        let (_fake, invalid) = solver("printf 'not-a-verdict\\n'");
        let raw = invalid.run("(check-sat)\n").unwrap();
        let error = z3run::parse_solver_output(&raw).unwrap_err();
        assert!(error.contains("unrecognized z3 verdict"), "{error}");

        let (_fake, failing) = solver("exit 7");
        let error = failing.run("(check-sat)\n").unwrap_err();
        assert!(error.contains("z3-exit"), "{error}");
    }

    #[test]
    fn arbitrary_unsat_executable_cannot_construct_a_proof() {
        let (_fake, solver) = solver("printf 'unsat\\n'");
        let expression = claim("1 = 2");
        let SmtProofResult::UnverifiedUnsat { evidence } =
            prove_claim_with(&solver, &expression, SmtLogic::QfLia)
        else {
            panic!("fake unsat must remain explicitly unverified");
        };
        verify_smt_solver_evidence(&expression, &evidence, Some(solver.version())).unwrap();
        assert!(evidence
            .evidence_ref()
            .starts_with("sema:evidence:smt-solver:v1:qf_lia:"));
    }
}
