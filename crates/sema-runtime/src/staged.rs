//! Resident staged-code admission and sandboxed execution. Admitted code is
//! validated data, never ambient source mutation.

use std::rc::Rc;

use sema_core::ast::*;
use sema_core::parser;
use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::util;
use crate::value::*;

impl Interp {
    pub(crate) fn compile_staged(
        &mut self,
        ctx: &Ctx,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        let Some(Value::Str(source)) = args.first() else {
            return Ok(compile_error("compile() expects SEMA source text"));
        };
        let module = match parser::parse(source) {
            Ok(module) => module,
            Err(error) => {
                return Ok(compile_error(&format!(
                    "{} at {}",
                    error.message, error.span.start
                )))
            }
        };
        let findings = crate::typecheck::check(&[&module]);
        if let Some((_, message)) = findings.into_iter().flatten().next() {
            return Ok(compile_error(&message));
        }
        let entries = module
            .decls
            .iter()
            .filter(|decl| matches!(&decl.kind, DeclKind::Def(_) | DeclKind::Agent(_)))
            .collect::<Vec<_>>();
        if entries.len() != 1 {
            return Ok(compile_error(
                "staged source must contain exactly one def or agent declaration",
            ));
        }
        let digest = format!("{:016x}", util::fnv1a(source.as_bytes()));
        let sandbox =
            text_kwarg(&kwargs, "sandbox").unwrap_or_else(|| "staged-sandbox".to_string());
        if !safe_sandbox(&sandbox) {
            return Ok(compile_error(
                "sandbox must be a non-empty symbolic identifier",
            ));
        }
        let (entry, tools, sandbox) = match &entries[0].kind {
            DeclKind::Def(def) => {
                if let Some(message) = validate_staged_fn(def) {
                    return Ok(compile_error(&message));
                }
                (
                    CodeEntry::Function(Rc::new((**def).clone())),
                    Vec::new(),
                    sandbox,
                )
            }
            DeclKind::Agent(agent) => {
                let envelope = kwargs
                    .iter()
                    .find(|(name, _)| name == "under")
                    .map(|(_, value)| value)
                    .or_else(|| args.get(1));
                let Some(Value::Struct(envelope)) = envelope else {
                    return Ok(compile_error(
                        "Code[Agent] admission requires under=AgentEnvelope(...)",
                    ));
                };
                match self.validate_staged_agent(ctx, agent, envelope, span) {
                    Ok(tools) => (
                        CodeEntry::Agent(Rc::new((**agent).clone())),
                        tools,
                        "agent-sandbox".to_string(),
                    ),
                    Err(message) => return Ok(compile_error(&message)),
                }
            }
            _ => unreachable!(),
        };
        self.journal.decision(
            "code.admitted",
            &[
                ("digest", digest.clone()),
                ("trust", "validated".to_string()),
            ],
        );
        Ok(Value::ok(Value::Code(Rc::new(CodeVal {
            entry,
            module: ctx.module.clone(),
            source: source.to_string(),
            digest,
            sandbox,
            tools,
            policies: self.policies.clone(),
            captured: ctx.env.clone(),
        }))))
    }

    pub(crate) fn run_staged(
        &mut self,
        ctx: &Ctx,
        code: &Rc<CodeVal>,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        self.check_effect_op_scoped(ctx, span, "code.exec", &code.sandbox)?;
        if matches!(&code.entry, CodeEntry::Agent(_)) {
            self.check_effect_op(ctx, span, "agent.spawn")?;
        }
        self.journal.decision(
            "code.run",
            &[
                ("digest", code.digest.clone()),
                ("sandbox", code.sandbox.clone()),
            ],
        );
        let policy_count = self.policies.len();
        self.policies.extend(code.policies.iter().cloned());
        let result = match &code.entry {
            CodeEntry::Function(def) => self.call_fn(
                &FnVal {
                    def: def.clone(),
                    module: code.module.clone(),
                    captured: Some(code.captured.clone()),
                },
                args,
                kwargs,
                Vec::new(),
            ),
            CodeEntry::Agent(decl) => self.call_agent_value(
                ctx,
                &Rc::new(AgentVal {
                    decl: decl.clone(),
                    module: code.module.clone(),
                    dynamic_tools: code.tools.clone(),
                    policies: code.policies.clone(),
                    completion: "contract".to_string(),
                    validated: true,
                    semantic_source: code.source.clone(),
                }),
                args,
                kwargs,
                span,
            ),
        };
        self.policies.truncate(policy_count);
        result
    }

    fn validate_staged_agent(
        &mut self,
        ctx: &Ctx,
        agent: &AgentDecl,
        envelope: &StructVal,
        span: Span,
    ) -> Result<Vec<Value>, String> {
        if envelope.ty != "AgentEnvelope" {
            return Err("Code[Agent] requires an AgentEnvelope".to_string());
        }
        let def = &agent.callable;
        if def.params.len() != 1 || def.params[0].ty.is_none() || def.ret.is_none() {
            return Err("staged agents require one typed input and a typed output".to_string());
        }
        let input = type_name(def.params[0].ty.as_ref().unwrap());
        let output = type_name(def.ret.as_ref().unwrap());
        if input != struct_text(envelope, "input_type")?
            || output != struct_text(envelope, "output_type")?
        {
            return Err("staged agent I/O types do not match the envelope".to_string());
        }
        let model = def
            .by
            .as_ref()
            .and_then(expr_path)
            .ok_or_else(|| "staged agent requires a symbolic model binding".to_string())?;
        if !struct_strings(envelope, "allowed_models")?.contains(&model) {
            return Err(format!("model `{model}` is outside the agent envelope"));
        }
        if !def
            .body
            .iter()
            .any(|stmt| matches!(&stmt.kind, StmtKind::Sem { .. }))
        {
            return Err("staged agent requires a role-aware sem instruction".to_string());
        }
        let allowed = struct_values(envelope, "tools")?;
        let allowed_names = allowed.iter().filter_map(fn_name).collect::<Vec<_>>();
        let mut tools = Vec::new();
        for name in agent_tool_names(def)? {
            if !allowed_names.contains(&name) {
                return Err(format!("tool `{name}` is outside the delegated pool"));
            }
            let value = ctx
                .env
                .get(&name)
                .ok_or_else(|| format!("delegated tool `{name}` is not in scope at admission"))?;
            if !matches!(value, Value::Fn(_)) {
                return Err(format!(
                    "delegated tool `{name}` is not an ordinary function"
                ));
            }
            tools.push(value);
        }
        let calls = literal_budget(def, "model_calls")
            .ok_or_else(|| "staged agent requires an explicit model_calls budget".to_string())?;
        let tokens = literal_budget(def, "tokens").unwrap_or(0);
        if calls < 1
            || calls > struct_int(envelope, "max_model_calls")?
            || tokens > struct_int(envelope, "max_tokens")?
        {
            return Err("staged agent budget exceeds its envelope".to_string());
        }
        self.journal
            .record("code.agent_envelope", &[("site", span.start.to_string())]);
        Ok(tools)
    }
}

fn validate_staged_fn(def: &FnDef) -> Option<String> {
    if def.params.iter().any(|param| param.ty.is_none()) || def.ret.is_none() {
        return Some("staged functions require fully typed inputs and output".to_string());
    }
    match &def.effects {
        EffectRow::Inferred => Some("staged functions require an explicit effect row".to_string()),
        EffectRow::Wildcard(_) => {
            Some("staged functions cannot use the wildcard effect row".to_string())
        }
        EffectRow::Declared(_) => None,
    }
}

fn agent_tool_names(def: &FnDef) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for stmt in &def.body {
        let StmtKind::Directive { name, args, .. } = &stmt.kind else {
            continue;
        };
        if name != &Directive::Use
            || !matches!(args.first().map(|expr| &expr.kind), Some(ExprKind::Name(name)) if name == "tools")
        {
            continue;
        }
        let Some(expr) = args.get(1) else {
            return Err("use tools requires an explicit list".to_string());
        };
        let ExprKind::List(items) = &expr.kind else {
            return Err("staged agent tools must be a literal list".to_string());
        };
        for item in items {
            let ExprKind::Name(name) = &item.kind else {
                return Err("staged agent tools must be symbolic function names".to_string());
            };
            names.push(name.clone());
        }
    }
    Ok(names)
}

fn literal_budget(def: &FnDef, key: &str) -> Option<i64> {
    def.body.iter().find_map(|stmt| match &stmt.kind {
        StmtKind::Directive { name, kwargs, .. } if name == &Directive::Budget => kwargs
            .iter()
            .find(|(name, _)| name == key)
            .and_then(|(_, expr)| match expr.kind {
                ExprKind::Lit(Lit::Int(value)) if value >= 0 => Some(value),
                _ => None,
            }),
        _ => None,
    })
}

fn expr_path(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name.clone()),
        ExprKind::Attr { obj, name } => Some(format!("{}.{}", expr_path(obj)?, name)),
        _ => None,
    }
}

fn type_name(ty: &Type) -> String {
    match &ty.kind {
        TypeKind::Named { path, .. } => path.join("."),
        _ => "<compound>".to_string(),
    }
}

fn fn_name(value: &Value) -> Option<String> {
    match value {
        Value::Fn(function) => Some(function.def.name.clone()),
        _ => None,
    }
}

fn struct_field(value: &StructVal, name: &str) -> Result<Value, String> {
    value
        .fields
        .borrow()
        .get(name)
        .cloned()
        .ok_or_else(|| format!("agent envelope is missing `{name}`"))
}

fn struct_text(value: &StructVal, name: &str) -> Result<String, String> {
    match struct_field(value, name)? {
        Value::Str(text) => Ok(text.to_string()),
        _ => Err(format!("agent envelope `{name}` must be str")),
    }
}

fn struct_int(value: &StructVal, name: &str) -> Result<i64, String> {
    match struct_field(value, name)? {
        Value::Int(number) => Ok(number),
        _ => Err(format!("agent envelope `{name}` must be int")),
    }
}

fn struct_values(value: &StructVal, name: &str) -> Result<Vec<Value>, String> {
    match struct_field(value, name)? {
        Value::List(items) => Ok(items.borrow().clone()),
        _ => Err(format!("agent envelope `{name}` must be list")),
    }
}

fn struct_strings(value: &StructVal, name: &str) -> Result<Vec<String>, String> {
    struct_values(value, name)?
        .into_iter()
        .map(|value| match value {
            Value::Str(text) => Ok(text.to_string()),
            _ => Err(format!("agent envelope `{name}` must contain strings")),
        })
        .collect()
}

fn text_kwarg(kwargs: &[(String, Value)], name: &str) -> Option<String> {
    kwargs
        .iter()
        .find_map(|(key, value)| match (key.as_str(), value) {
            (key, Value::Str(text)) if key == name => Some(text.to_string()),
            _ => None,
        })
}

fn safe_sandbox(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn compile_error(message: &str) -> Value {
    Value::err(Value::list(vec![Value::str(message)]))
}
