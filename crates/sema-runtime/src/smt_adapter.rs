//! Governed SMT boundaries for checked native proofs and external decisions.
//!
//! `smt.prove`/`smt.verify` never invoke an external solver: they produce and
//! replay bounded native tautology certificates. `smt.solve`/`smt.check` keep
//! Z3 as an untrusted producer whose `unsat` can never construct `Proved`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::process::Command;
use std::rc::Rc;

use sema_core::math_ast::MathExpr;
use sema_core::span::Span;
use sema_math::{
    SmtCheckedProof, SmtLogic, SmtProofResult, Z3ProcessExecutor, Z3ProcessLimits, Z3ProcessOutput,
    Z3Solver, MAX_NATIVE_PROOF_ATOMS, Z3_UNAVAILABLE_REASON,
};

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::pybridge::process_limits::{
    run_bounded, run_bounded_sandboxed, run_bounded_with_input, CommandLimits,
};
use crate::value::{StructVal, Value};

const MAX_SMT_CLAIM_BYTES: usize = 64 * 1024;
const SMT_RESULT_SCHEMA: &str = "sema.smt-result/v1";
const SMT_PROOF_SCHEMA: &str = "sema.smt-proof/v1";

struct RuntimeZ3Executor<'a> {
    interp: &'a mut Interp,
}

impl Z3ProcessExecutor for RuntimeZ3Executor<'_> {
    fn execute(
        &mut self,
        path: &std::path::Path,
        args: &[String],
        input: Option<Vec<u8>>,
        limits: Z3ProcessLimits,
        label: &str,
    ) -> Result<Z3ProcessOutput, String> {
        let program = path
            .to_str()
            .ok_or_else(|| "z3 executable path is not UTF-8".to_string())?;
        let prepared = self
            .interp
            .sandbox_command(program.to_string(), args.to_vec())?;
        let mut command = Command::new(&prepared.program);
        command.args(&prepared.argv).current_dir(&self.interp.root);
        let command_limits = CommandLimits {
            stdout_bytes: limits.stdout_bytes,
            stderr_bytes: limits.stderr_bytes,
            timeout: limits.timeout,
        };
        let output = match prepared.scratch.as_deref() {
            Some(scratch) => {
                run_bounded_sandboxed(&mut command, label, command_limits, input, Some(scratch))
            }
            None => match input {
                Some(input) => run_bounded_with_input(&mut command, label, command_limits, input),
                None => run_bounded(&mut command, label, command_limits),
            },
        };
        self.interp
            .release_sandbox_scratch(prepared.scratch.as_deref());
        let output = output.map_err(|error| error.to_string())?;
        Ok(Z3ProcessOutput {
            status: output.status,
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }
}

impl Interp {
    pub(crate) fn smt_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        if !matches!(op, "solve" | "check" | "prove" | "verify") {
            return self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'smt.{op}'"),
            );
        }
        if args.len() != 2 || !kwargs.is_empty() {
            return self.err_at(
                ctx,
                span,
                "ShapeError",
                &format!(
                    "smt.{op} expects exactly two positional arguments and no keywords, got {} positional and {} keyword argument(s)",
                    args.len(),
                    kwargs.len()
                ),
            );
        }
        match op {
            "solve" | "check" => self.external_smt_decision(ctx, &args, span),
            "prove" => self.checked_smt_prove(ctx, &args, span),
            "verify" => self.checked_smt_verify(ctx, &args, span),
            _ => unreachable!("SMT operation was validated above"),
        }
    }

    fn external_smt_decision(
        &mut self,
        ctx: &Ctx,
        args: &[Value],
        span: Span,
    ) -> ExecResult<Value> {
        let claim = self.parse_smt_claim(ctx, &args[0], span)?;
        let logic = self.parse_smt_logic(ctx, &args[1], span)?;

        // Select without I/O, authorize, then permit resolution/version
        // probing and bounded solver execution. `smt.solve`/`smt.check` are
        // registered `!{proc.run}` members (LANGUAGE §5.29/D145), so authority
        // is demanded for every valid call: whether a program may consult an
        // external solver is a property of its declared effect row, never of
        // the operator's `SEMA_Z3` setting. Only the resource the grant is
        // scoped to depends on configuration.
        let result = match Z3Solver::configured_path() {
            // Authorized, but nothing is configured, so there is no executable
            // spelling to scope the grant to: report typed unavailability.
            None => {
                self.check_effect_op(ctx, span, "proc.run")?;
                SmtProofResult::Unknown {
                    reason: Z3_UNAVAILABLE_REASON.to_string(),
                }
            }
            Some(solver_path) => {
                let solver_resource = solver_path.to_string_lossy();
                self.check_effect_op_scoped_resource(
                    ctx,
                    span,
                    "proc.run",
                    &solver_resource,
                    &solver_resource,
                )?;
                let mut executor = RuntimeZ3Executor { interp: self };
                match Z3Solver::resolve_with_executor(Some(solver_path), &mut executor) {
                    Ok(solver) => {
                        sema_math::prove_claim_with_executor(&solver, &claim, logic, &mut executor)
                    }
                    Err(reason) => SmtProofResult::Unknown { reason },
                }
            }
        };
        let result = smt_result_value(logic, result).map_err(|error| {
            crate::errors::Flow::Error(crate::errors::RtError::new(
                "ResourceLimit",
                format!("{error} [{}]", self.locate(&ctx.module, span)),
            ))
        })?;
        self.authenticate_smt_evidence(&result);
        Ok(result)
    }

    fn checked_smt_prove(&mut self, ctx: &Ctx, args: &[Value], span: Span) -> ExecResult<Value> {
        let claim = self.parse_smt_claim(ctx, &args[0], span)?;
        let logic = self.parse_smt_logic(ctx, &args[1], span)?;
        let result = match sema_math::prove_checked_smt_claim(&claim, logic) {
            Ok(Some(proof)) => checked_smt_result_value(&proof),
            Ok(None) => smt_result_value(
                logic,
                SmtProofResult::Unknown {
                    reason: "claim is not established by the bounded native SMT proof calculus"
                        .into(),
                },
            ),
            Err(reason) => smt_result_value(logic, SmtProofResult::Unknown { reason }),
        }
        .map_err(|error| {
            crate::errors::Flow::Error(crate::errors::RtError::new(
                "ResourceLimit",
                format!("{error} [{}]", self.locate(&ctx.module, span)),
            ))
        })?;
        self.authenticate_smt_evidence(&result);
        Ok(result)
    }

    fn checked_smt_verify(&mut self, ctx: &Ctx, args: &[Value], span: Span) -> ExecResult<Value> {
        let claim = self.parse_smt_claim(ctx, &args[0], span)?;
        let proof = checked_proof_from_value(&args[1]).map_err(|error| {
            crate::errors::Flow::Error(crate::errors::RtError::new(
                "ProofDecodeError",
                format!("{error} [{}]", self.locate(&ctx.module, span)),
            ))
        })?;
        let result = match sema_math::verify_checked_smt_proof(&claim, &proof) {
            Ok(()) => checked_smt_result_value(&proof),
            Err(reason) => smt_result_value(
                proof.logic,
                SmtProofResult::Unknown {
                    reason: format!("checked SMT proof replay rejected: {reason}"),
                },
            ),
        }
        .map_err(|error| {
            crate::errors::Flow::Error(crate::errors::RtError::new(
                "ResourceLimit",
                format!("{error} [{}]", self.locate(&ctx.module, span)),
            ))
        })?;
        self.authenticate_smt_evidence(&result);
        Ok(result)
    }

    fn parse_smt_claim(&self, ctx: &Ctx, value: &Value, span: Span) -> ExecResult<MathExpr> {
        let Value::Str(claim_source) = value else {
            return self.err_at(ctx, span, "DTypeError", "SMT claim source must be str");
        };
        if claim_source.len() > MAX_SMT_CLAIM_BYTES {
            return self.err_at(
                ctx,
                span,
                "ResourceLimit",
                &format!("SMT claim exceeds {MAX_SMT_CLAIM_BYTES} bytes"),
            );
        }
        sema_core::parser::parse_math_expression(claim_source).map_err(|error| {
            crate::errors::Flow::Error(crate::errors::RtError::new(
                "ParseError",
                format!(
                    "invalid SMT claim: {} [{}]",
                    error.message,
                    self.locate(&ctx.module, span)
                ),
            ))
        })
    }

    fn parse_smt_logic(&self, ctx: &Ctx, value: &Value, span: Span) -> ExecResult<SmtLogic> {
        let Value::Str(logic_name) = value else {
            return self.err_at(ctx, span, "DTypeError", "SMT logic must be str");
        };
        parse_logic(logic_name).ok_or_else(|| {
            crate::errors::Flow::Error(crate::errors::RtError::new(
                "UnsupportedTheory",
                format!(
                    "SMT logic must be exactly QF_LIA or QF_LRA [{}]",
                    self.locate(&ctx.module, span)
                ),
            ))
        })
    }

    fn authenticate_smt_evidence(&mut self, result: &Value) {
        let Value::Struct(result) = result else {
            return;
        };
        let proof = result.fields.borrow().get("proof_object").cloned();
        self.smt_evidence
            .insert(Rc::as_ptr(result) as usize, Rc::downgrade(result));
        if let Some(Value::Struct(proof)) = proof {
            self.smt_evidence
                .insert(Rc::as_ptr(&proof) as usize, Rc::downgrade(&proof));
        }
    }

    pub(crate) fn is_smt_evidence(&self, value: &Rc<StructVal>) -> bool {
        self.smt_evidence
            .get(&(Rc::as_ptr(value) as usize))
            .and_then(std::rc::Weak::upgrade)
            .is_some_and(|registered| Rc::ptr_eq(&registered, value))
    }
}

fn parse_logic(name: &str) -> Option<SmtLogic> {
    match name {
        "QF_LIA" => Some(SmtLogic::QfLia),
        "QF_LRA" => Some(SmtLogic::QfLra),
        _ => None,
    }
}

fn smt_result_fields(logic: SmtLogic) -> BTreeMap<String, Value> {
    BTreeMap::from([
        ("schema".into(), Value::str(SMT_RESULT_SCHEMA)),
        ("version".into(), Value::Int(1)),
        ("accepted".into(), Value::Bool(false)),
        ("verified".into(), Value::Bool(false)),
        ("logic".into(), Value::str(logic.smt_name())),
        ("proof_ref".into(), Value::None),
        ("proof_object".into(), Value::None),
        ("unsat_core".into(), Value::None),
        ("evidence_ref".into(), Value::None),
        ("obligation_sha256".into(), Value::None),
        ("solver_version".into(), Value::None),
        ("script".into(), Value::None),
        ("counterexample".into(), Value::None),
        ("reason".into(), Value::None),
    ])
}

fn checked_smt_result_value(proof: &SmtCheckedProof) -> Result<Value, String> {
    let proof_ref = proof.proof_ref();
    let proof_object = checked_proof_value(proof, &proof_ref);
    let mut fields = smt_result_fields(proof.logic);
    fields.insert("status".into(), Value::str("proved"));
    fields.insert("accepted".into(), Value::Bool(true));
    fields.insert("verified".into(), Value::Bool(true));
    fields.insert("proof_ref".into(), Value::str(proof_ref));
    fields.insert("proof_object".into(), proof_object);
    fields.insert(
        "unsat_core".into(),
        Value::tuple(
            proof
                .unsat_core
                .iter()
                .map(|entry| Value::str(entry.clone()))
                .collect(),
        ),
    );
    fields.insert(
        "obligation_sha256".into(),
        Value::str(proof.obligation_digest.clone()),
    );
    Ok(Value::Struct(Rc::new(StructVal {
        ty: "SmtResult".into(),
        fields: RefCell::new(fields),
    })))
}

fn checked_proof_value(proof: &SmtCheckedProof, proof_ref: &str) -> Value {
    let fields = BTreeMap::from([
        ("schema".into(), Value::str(SMT_PROOF_SCHEMA)),
        ("version".into(), Value::Int(i64::from(proof.version))),
        ("logic".into(), Value::str(proof.logic.smt_name())),
        ("kernel".into(), Value::str(proof.kernel.clone())),
        (
            "obligation_sha256".into(),
            Value::str(proof.obligation_digest.clone()),
        ),
        (
            "atom_digests".into(),
            Value::tuple(
                proof
                    .atom_digests
                    .iter()
                    .map(|digest| Value::str(digest.clone()))
                    .collect(),
            ),
        ),
        (
            "assignments_checked".into(),
            Value::Int(proof.assignments_checked as i64),
        ),
        (
            "unsat_core".into(),
            Value::tuple(
                proof
                    .unsat_core
                    .iter()
                    .map(|entry| Value::str(entry.clone()))
                    .collect(),
            ),
        ),
        ("proof_ref".into(), Value::str(proof_ref)),
    ]);
    Value::Struct(Rc::new(StructVal {
        ty: "SmtProofObject".into(),
        fields: RefCell::new(fields),
    }))
}

fn checked_proof_from_value(value: &Value) -> Result<SmtCheckedProof, String> {
    let Value::Struct(value) = value else {
        return Err("checked SMT proof must be an SmtProofObject".into());
    };
    if value.ty != "SmtProofObject" {
        return Err(format!(
            "checked SMT proof must be SmtProofObject, got {}",
            value.ty
        ));
    }
    let fields = value.fields.borrow();
    const FIELD_NAMES: [&str; 9] = [
        "schema",
        "version",
        "logic",
        "kernel",
        "obligation_sha256",
        "atom_digests",
        "assignments_checked",
        "unsat_core",
        "proof_ref",
    ];
    if fields.len() != FIELD_NAMES.len()
        || FIELD_NAMES.iter().any(|name| !fields.contains_key(*name))
    {
        return Err("SmtProofObject fields do not match sema.smt-proof/v1".into());
    }
    if text_field(&fields, "schema")? != SMT_PROOF_SCHEMA {
        return Err("unsupported checked SMT proof schema".into());
    }
    let version = integer_field(&fields, "version")?;
    let version = u8::try_from(version)
        .map_err(|_| "checked SMT proof version must be an unsigned byte".to_string())?;
    let logic_name = text_field(&fields, "logic")?;
    let logic =
        parse_logic(logic_name).ok_or_else(|| "unsupported checked SMT proof logic".to_string())?;
    let kernel = text_field(&fields, "kernel")?.to_string();
    let obligation_digest = text_field(&fields, "obligation_sha256")?.to_string();
    let atom_digests = text_tuple_field(&fields, "atom_digests")?;
    if atom_digests.len() > MAX_NATIVE_PROOF_ATOMS {
        return Err(format!(
            "checked SMT proof has more than {MAX_NATIVE_PROOF_ATOMS} atom digests"
        ));
    }
    let assignments_checked = integer_field(&fields, "assignments_checked")?;
    let assignments_checked = u64::try_from(assignments_checked)
        .map_err(|_| "checked SMT assignment count must be non-negative".to_string())?;
    let unsat_core = text_tuple_field(&fields, "unsat_core")?;
    let proof = SmtCheckedProof {
        version,
        logic,
        kernel,
        obligation_digest,
        atom_digests,
        assignments_checked,
        unsat_core,
    };
    if text_field(&fields, "proof_ref")? != proof.proof_ref() {
        return Err("checked SMT proof reference does not match its fields".into());
    }
    Ok(proof)
}

fn text_field<'a>(fields: &'a BTreeMap<String, Value>, name: &str) -> Result<&'a str, String> {
    match fields.get(name) {
        Some(Value::Str(value)) => Ok(value),
        _ => Err(format!("SmtProofObject.{name} must be str")),
    }
}

fn integer_field(fields: &BTreeMap<String, Value>, name: &str) -> Result<i64, String> {
    match fields.get(name) {
        Some(Value::Int(value)) => Ok(*value),
        _ => Err(format!("SmtProofObject.{name} must be int")),
    }
}

fn text_tuple_field(fields: &BTreeMap<String, Value>, name: &str) -> Result<Vec<String>, String> {
    let Some(Value::Tuple(values)) = fields.get(name) else {
        return Err(format!("SmtProofObject.{name} must be an immutable tuple"));
    };
    values
        .iter()
        .map(|value| match value {
            Value::Str(value) => Ok(value.to_string()),
            _ => Err(format!("SmtProofObject.{name} entries must be str")),
        })
        .collect()
}

fn smt_result_value(logic: SmtLogic, result: SmtProofResult) -> Result<Value, String> {
    let mut fields = smt_result_fields(logic);
    match result {
        SmtProofResult::UnverifiedUnsat { evidence } => {
            fields.insert("status".into(), Value::str("unverified_unsat"));
            fields.insert("logic".into(), Value::str(evidence.logic.smt_name()));
            fields.insert("evidence_ref".into(), Value::str(evidence.evidence_ref()));
            fields.insert(
                "obligation_sha256".into(),
                Value::str(evidence.obligation_digest),
            );
            fields.insert("solver_version".into(), Value::str(evidence.z3_version));
            fields.insert("script".into(), Value::str(evidence.script));
        }
        SmtProofResult::Disproved { counterexample } => {
            fields.insert("status".into(), Value::str("disproved"));
            let values = counterexample
                .into_iter()
                .map(|(name, value)| {
                    Value::rational_value(value)
                        .map(|value| (name, value))
                        .map_err(|error| error.to_string())
                })
                .collect::<Result<BTreeMap<_, _>, _>>()?;
            fields.insert("counterexample".into(), Value::dict(values));
        }
        SmtProofResult::Unknown { reason } => {
            fields.insert("status".into(), Value::str("unknown"));
            fields.insert("reason".into(), Value::str(reason));
        }
    }
    Ok(Value::Struct(Rc::new(StructVal {
        ty: "SmtResult".into(),
        fields: RefCell::new(fields),
    })))
}

#[cfg(test)]
mod tests {
    use num_bigint::BigInt;
    use num_rational::BigRational;
    use sema_math::SmtSolverEvidence;

    use super::*;

    #[test]
    fn unverified_unsat_never_crosses_the_proved_boundary() {
        let result = smt_result_value(
            SmtLogic::QfLia,
            SmtProofResult::UnverifiedUnsat {
                evidence: SmtSolverEvidence {
                    version: 1,
                    logic: SmtLogic::QfLia,
                    obligation_digest: "a".repeat(64),
                    z3_version: "Z3 version test".into(),
                    script: "(check-sat)\n".into(),
                },
            },
        )
        .unwrap();
        let Value::Struct(result) = result else {
            panic!("SMT evidence must be a typed result")
        };
        let fields = result.fields.borrow();
        assert!(matches!(fields.get("accepted"), Some(Value::Bool(false))));
        assert!(matches!(fields.get("verified"), Some(Value::Bool(false))));
        assert!(matches!(fields.get("proof_ref"), Some(Value::None)));
        assert!(
            matches!(fields.get("status"), Some(Value::Str(status)) if status.as_str() == "unverified_unsat")
        );
    }

    #[test]
    fn disproved_result_preserves_exact_rational_counterexamples() {
        let result = smt_result_value(
            SmtLogic::QfLra,
            SmtProofResult::Disproved {
                counterexample: vec![(
                    "x".into(),
                    BigRational::new(BigInt::from(1), BigInt::from(3)),
                )],
            },
        )
        .unwrap();
        let Value::Struct(result) = result else {
            panic!("SMT counterexample must be a typed result")
        };
        let fields = result.fields.borrow();
        let Some(Value::Dict(counterexample)) = fields.get("counterexample") else {
            panic!("SMT counterexample must be a dictionary")
        };
        assert_eq!(counterexample.borrow().get("x").unwrap().display(), "1/3");
    }
}
