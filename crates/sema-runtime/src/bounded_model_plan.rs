//! Effect-free planning for explicitly completion-bounded structured simulation.
//! This is an operation precondition, not a storage/type bound or a model oracle.

use crate::bounded_verifier::{VerifierPermit, VerifierReservation, VerifierSpec};
use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{type_last_name, Ctx, Interp};
use crate::value::*;
use sema_core::ast::*;
use sema_core::span::Span;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

pub(crate) struct CompletePlan {
    prompt: String,
    completion_tokens: usize,
    tokenizer: String,
    prompt_tokens: u64,
    frames: Vec<Rc<crate::budget::BudgetFrame>>,
    events: Vec<Event>,
    verifiers: Vec<VerifierReservation>,
    deterministic_completion_tokens: Option<u64>,
    model_identity: String,
}

enum Event {
    Contract {
        ctx: Ctx,
        expression: Expr,
        check: bool,
        template: bool,
        owner: String,
    },
    Template {
        ctx: Ctx,
        name: String,
        prompt: Rc<PromptVal>,
    },
    Context {
        value: Rc<StructVal>,
        name: String,
        transition: String,
        to: String,
    },
}

fn unavailable<T>(detail: impl Into<String>) -> ExecResult<T> {
    Err(Flow::Error(RtError::new(
        "RequestPlanningUnavailable",
        detail,
    )))
}

// Resolve values without invoking getters, providers, source functions or a VM.
// Names retain the actual imported value identity; spelling is not authority.
fn reference(interp: &Interp, ctx: &Ctx, expression: &Expr) -> Option<Value> {
    match &expression.kind {
        ExprKind::Name(name) => ctx.env.get(name).or_else(|| {
            crate::prelude::is_prelude_name(name).then(|| crate::prelude::prelude_value(name))
        }),
        ExprKind::Attr { obj, name } => match reference(interp, ctx, obj)? {
            Value::Module(module) => {
                if module.as_ref() == "json" && name == "stringify" {
                    Some(Value::Builtin(Rc::from("json.stringify")))
                } else {
                    interp.menv(&module).get(name)
                }
            }
            Value::Struct(value) => value.fields.borrow().get(name).cloned(),
            _ => None,
        },
        _ => None,
    }
}

/// Only structured simulate declarations with an explicit model max_tokens
/// select this contract. Other generation APIs keep their own documented caps.
/// Both model(..., max_tokens=N) and model.with({"max_tokens": N}) are read;
/// a configured model value takes precedence over its declaration metadata.
pub(crate) fn completion_limit(
    interp: &Interp,
    ctx: &Ctx,
    def: &FnDef,
) -> ExecResult<Option<usize>> {
    if (!def.simulate && def.by.is_none()) || crate::engine::is_runtime_agent(def) {
        return Ok(None);
    }
    let Some(ret) = &def.ret else {
        return Ok(None);
    };
    let name = type_last_name(ret);
    if !interp.structs.contains_key(&name) && !matches!(name.as_str(), "list" | "List") {
        return Ok(None);
    }
    let Some(by) = &def.by else {
        return Ok(None);
    };
    let Some(Value::Model(model)) = reference(interp, ctx, by) else {
        // A dynamic binding cannot opt in by performing effects during planning.
        if !matches!(by.kind, ExprKind::Name(_) | ExprKind::Attr { .. }) {
            return unavailable("structured model binding is not a static model reference");
        }
        return Ok(None);
    };
    let configured = match model.config.borrow().as_ref() {
        Some(Value::Struct(config)) => config.fields.borrow().get("max_tokens").cloned(),
        Some(Value::Dict(config)) => config.borrow().get("max_tokens").cloned(),
        _ => None,
    };
    let declared = model.identity.iter().find(|(key, _)| key == "max_tokens");
    let limit = match configured {
        Some(Value::Int(value)) => usize::try_from(value).ok(),
        Some(_) => None,
        None if declared.is_some() => declared.and_then(|(_, value)| value.parse::<usize>().ok()),
        None => return Ok(None),
    };
    match limit.filter(|limit| *limit > 0 && *limit <= crate::realmodel::MAX_GENERATION_TOKENS) {
        Some(limit) => Ok(Some(limit)),
        None => Err(Flow::Error(RtError::new(
            "ModelArgumentError",
            "structured max_tokens must be an integer in 1..=65536",
        ))),
    }
}

struct Planner<'a> {
    interp: &'a Interp,
    events: Vec<Event>,
    visiting: BTreeSet<String>,
    verifiers: Vec<VerifierReservation>,
    allow_verifiers: bool,
    known_verifier_inputs: bool,
    allow_result_unknown: bool,
}

impl CompletePlan {
    pub(crate) fn build(interp: &Interp, ctx: &Ctx, def: &FnDef) -> ExecResult<Option<Self>> {
        let Some(completion_tokens) = completion_limit(interp, ctx, def)? else {
            return Ok(None);
        };
        if !interp.config.deterministic && !crate::engine::has_generate_backend(interp) {
            return Err(Flow::Error(RtError::new(
                "SimulationUnavailable",
                "complete editing has no generation backend",
            )));
        }
        let mut planner = Planner {
            interp,
            events: Vec::new(),
            visiting: BTreeSet::new(),
            verifiers: Vec::new(),
            allow_verifiers: true,
            known_verifier_inputs: true,
            allow_result_unknown: false,
        };
        let mut lines = Vec::new();
        for statement in callable_signature_preamble(&def.body) {
            match &statement.kind {
                StmtKind::Require(expression) => planner.contract_expression(ctx, expression, 0)?,
                StmtKind::Check(expression) => {
                    planner.allow_result_unknown = true;
                    planner.contract_expression(ctx, expression, 0)?;
                    planner.allow_result_unknown = false;
                }
                StmtKind::Ensure(expression) => {
                    // Repair may evaluate an ensure operand more than once;
                    // arbitrary real semantic repair has no fixed call envelope.
                    planner.allow_verifiers = false;
                    planner.contract_expression(ctx, expression, 0)?;
                    planner.allow_verifiers = true;
                }
                StmtKind::Directive {
                    name: Directive::Use,
                    args,
                    ..
                } => match args.first().map(|expression| &expression.kind) {
                    Some(ExprKind::Name(kind)) if kind == "context" => {
                        let Some(call) = args.get(1) else {
                            return unavailable("missing context transition");
                        };
                        lines.extend(planner.context(ctx, call)?);
                    }
                    Some(ExprKind::Name(kind)) if kind == "template" => {
                        let Some(call) = args.get(1) else {
                            return unavailable("missing template call");
                        };
                        let Value::Prompt(prompt) = planner.value(ctx, call, 0)? else {
                            return unavailable("use template did not name a template");
                        };
                        lines.extend(prompt.lines.iter().cloned());
                    }
                    _ => {
                        return unavailable(
                            "complete-document simulation cannot plan agent/tool effects",
                        )
                    }
                },
                _ => {}
            }
        }
        planner.allow_verifiers = false;
        if let Some(ret) = &def.ret {
            planner.return_contracts(ret, &mut BTreeSet::new())?;
        }
        // Stable canonical role ordering. Equal-role lines retain directive order;
        // context slots retain lexical slot-name order, not map/hash iteration order.
        lines.sort_by_key(|(role, _)| {
            CANONICAL_ROLES
                .iter()
                .position(|known| known == role)
                .unwrap_or(usize::MAX)
        });
        let composed = PromptVal { lines };
        let text = (!composed.lines.is_empty()).then(|| composed.text());
        let ret_name = def.ret.as_ref().map(type_last_name).unwrap_or_default();
        let (prompt, _) =
            crate::engine::render_simulate_prompt(interp, ctx, def, &ret_name, text.as_deref())?;
        let tokenizer = interp.complete_tokenizer_identity()?;
        let prompt_tokens = interp.count_complete_request_tokens(&prompt)?;
        // This is the EXACT native deterministic same-typed fill, not a bound
        // on a genuine edit. Providers/native inference NEVER use this fact.
        let deterministic_completion_tokens =
            if interp.config.deterministic && !crate::engine::has_generate_backend(interp) {
                let copied = def
                    .params
                    .iter()
                    .find(|parameter| {
                        parameter
                            .ty
                            .as_ref()
                            .is_some_and(|ty| type_last_name(ty) == ret_name)
                    })
                    .and_then(|parameter| ctx.env.get(&parameter.name));
                copied
                    .map(|value| {
                        let encoded = crate::json::try_to_json(&value).map_err(|error| {
                            Flow::Error(RtError::new("ValueEncodingError", error.to_string()))
                        })?;
                        interp.count_complete_tokens(&encoded)
                    })
                    .transpose()?
            } else {
                None
            };
        let model = def.by.as_ref().and_then(|by| reference(interp, ctx, by));
        let Some(Value::Model(model)) = model else {
            return unavailable("complete model identity changed during planning");
        };
        let model_identity = crate::json::try_to_json(&Value::dict(BTreeMap::from([
            ("name".into(), Value::str(&model.name)),
            ("id".into(), Value::str(&model.id)),
            (
                "identity".into(),
                Value::dict(
                    model
                        .identity
                        .iter()
                        .map(|(key, value)| (key.clone(), Value::str(value)))
                        .collect(),
                ),
            ),
        ])))
        .map_err(|error| Flow::Error(RtError::new("ValueEncodingError", error.to_string())))?;
        Ok(Some(Self {
            prompt,
            completion_tokens,
            tokenizer,
            prompt_tokens,
            frames: interp.budget_stack.clone(),
            events: planner.events,
            verifiers: planner.verifiers,
            deterministic_completion_tokens,
            model_identity,
        }))
    }

    /// Uses the very bytes later submitted to generation. Admission has no
    /// journal/provider/model/template/context transition side effects.
    pub(crate) fn admit(&self, interp: &Interp, def: &FnDef) -> ExecResult<()> {
        if self.tokenizer != interp.complete_tokenizer_identity()? {
            return unavailable("canonical tokenizer identity changed after planning");
        }
        if self.frames.len() != interp.budget_stack.len()
            || self
                .frames
                .iter()
                .zip(&interp.budget_stack)
                .any(|(planned, active)| !Rc::ptr_eq(planned, active))
        {
            return unavailable("active budget identity changed after planning");
        }
        if self.prompt.len() > crate::realmodel::MAX_PROMPT_BYTES {
            return Err(Flow::Error(RtError::with_fields(
                "ResourceAdmissionRejected",
                "canonical request exceeds the provider prompt-byte ceiling",
                vec![("operation".into(), Value::str(&def.name))],
            )));
        }
        interp.admit_complete_native_context(self.prompt_tokens, self.completion_tokens)?;
        // A bounded judge may transparently delegate to native generation.
        // Reserve each possible turn, not the aggregate operation, against its
        // own context ceiling. Unknown future requests use their full envelope.
        for reservation in &self.verifiers {
            interp.admit_complete_native_context(
                reservation.reserved_request_tokens,
                reservation.spec.completion_tokens,
            )?;
        }
        if self
            .deterministic_completion_tokens
            .is_some_and(|tokens| tokens > self.completion_tokens as u64)
        {
            return Err(Flow::Error(RtError::with_fields(
                "ResourceAdmissionRejected",
                "exact native deterministic fill exceeds its complete-output ceiling",
                vec![("operation".into(), Value::str(&def.name))],
            )));
        }
        if self.verifiers.iter().any(|reservation| {
            reservation.reserved_request_tokens > reservation.spec.request_tokens
        }) {
            return Err(Flow::Error(RtError::with_fields(
                "ResourceAdmissionRejected",
                "known canonical verifier request exceeds its declared request_tokens envelope",
                vec![("operation".into(), Value::str(&def.name))],
            )));
        }
        if let Err(breach) =
            interp.admit_complete_operation(self.model_calls(), self.reserved_tokens())
        {
            return Err(Flow::Error(RtError::with_fields(
                "ResourceAdmissionRejected",
                breach.message(),
                vec![
                    ("operation".into(), Value::str(&def.name)),
                    (
                        "prompt_tokens".into(),
                        Value::Int(self.prompt_tokens as i64),
                    ),
                    (
                        "completion_tokens".into(),
                        Value::Int(self.completion_tokens as i64),
                    ),
                ],
            )));
        }
        Ok(())
    }

    pub(crate) fn prompt(&self) -> &str {
        &self.prompt
    }
    pub(crate) fn completion_tokens(&self) -> usize {
        self.completion_tokens
    }
    pub(crate) fn prompt_tokens(&self) -> i64 {
        self.prompt_tokens as i64
    }
    pub(crate) fn model_identity(&self) -> &str {
        &self.model_identity
    }
    pub(crate) fn tokenizer_identity(&self) -> &str {
        &self.tokenizer
    }
    pub(crate) fn model_calls(&self) -> u64 {
        1 + self.verifiers.len() as u64
    }
    pub(crate) fn reserved_tokens(&self) -> u64 {
        self.verifiers.iter().fold(
            self.prompt_tokens
                .saturating_add(self.completion_tokens as u64),
            |total, reservation| total.saturating_add(reservation.total_tokens()),
        )
    }

    pub(crate) fn verifier_permits(&self) -> Vec<VerifierPermit> {
        self.verifiers
            .iter()
            .map(VerifierReservation::permit)
            .collect()
    }

    /// A post-admission recheck never reclassifies a spent budget as an invalid
    /// property input. It uses the cached count of the immutable request.
    pub(crate) fn preflight_execution(&self, interp: &Interp) -> ExecResult<()> {
        if self.tokenizer != interp.complete_tokenizer_identity()? {
            return Err(Flow::Error(RtError::new(
                "ModelTokenizerChanged",
                "tokenizer changed between complete admission and execution",
            )));
        }
        if self.frames.len() != interp.budget_stack.len()
            || self
                .frames
                .iter()
                .zip(&interp.budget_stack)
                .any(|(planned, active)| !Rc::ptr_eq(planned, active))
        {
            return unavailable("active budget identity changed before complete execution");
        }
        interp
            .admit_complete_request(self.prompt_tokens, self.completion_tokens)
            .map_err(|breach| interp.breach_at_call_site(&breach))
    }

    /// Execute all retained template/context contracts, lints and transitions
    /// only after admission. Interpolations are not evaluated a second time.
    pub(crate) fn execute_context(&self, interp: &mut Interp) -> ExecResult<()> {
        for event in &self.events {
            match event {
                Event::Contract {
                    ctx,
                    expression,
                    check,
                    template,
                    owner,
                } => {
                    if crate::totality::is_total_claim(expression) {
                        return interp.err_at(
                            ctx,
                            expression.span,
                            "ContractViolation",
                            "ensure total is not a template/context contract",
                        );
                    }
                    if *check || (*template && matches!(expression.kind, ExprKind::Semantics(_))) {
                        interp.run_check(ctx, expression)?;
                    } else if !interp.eval_truth(ctx, expression)? {
                        return interp.err_at(
                            ctx,
                            expression.span,
                            "ContractViolation",
                            &format!("{owner} postcondition failed"),
                        );
                    }
                }
                Event::Template { ctx, name, prompt } => {
                    let warnings = prompt.warnings();
                    interp.journal.record(
                        "template",
                        &[
                            ("name", name.clone()),
                            ("roles", prompt.roles().join("|")),
                            ("tokens", interp.count_tokens(&prompt.text()).to_string()),
                            ("warnings", warnings.len().to_string()),
                        ],
                    );
                    for warning in warnings {
                        interp.degrade(
                            ctx,
                            Span::dummy(),
                            "PromptComposition",
                            &format!("template {name}: {warning}"),
                        )?;
                    }
                }
                Event::Context {
                    value,
                    name,
                    transition,
                    to,
                } => {
                    value
                        .fields
                        .borrow_mut()
                        .insert("state".into(), Value::str(to));
                    interp.journal.record(
                        "context.transition",
                        &[
                            ("context", name.clone()),
                            ("on", transition.clone()),
                            ("to", to.clone()),
                        ],
                    );
                }
            }
        }
        Ok(())
    }
}

impl Planner<'_> {
    fn value(&mut self, ctx: &Ctx, expression: &Expr, depth: usize) -> ExecResult<Value> {
        if depth >= 64 {
            return unavailable("planning expression recursion exceeds 64");
        }
        match &expression.kind {
            ExprKind::Lit(Lit::Str(text)) => Ok(Value::str(text)),
            ExprKind::Lit(Lit::Int(value)) => Ok(Value::Int(*value)),
            ExprKind::Lit(Lit::Bool(value)) => Ok(Value::Bool(*value)),
            ExprKind::Lit(Lit::NoneLit) => Ok(Value::None),
            ExprKind::Name(_) | ExprKind::Attr { .. } => reference(self.interp, ctx, expression)
                .ok_or_else(|| {
                    Flow::Error(RtError::new(
                        "RequestPlanningUnavailable",
                        "interpolation requires a dynamic attribute or unresolved name",
                    ))
                }),
            ExprKind::FString(parts) => {
                let mut text = String::new();
                for part in parts {
                    match part {
                        FStringPart::Lit(literal) => text.push_str(literal),
                        FStringPart::Expr { expr, format: None } => {
                            let value = self.value(ctx, expr, depth + 1)?;
                            match value {
                                Value::Str(value) => text.push_str(&value),
                                Value::Int(value) => text.push_str(&value.to_string()),
                                _ => return unavailable("f-string planning supports string/integer values without formatting"),
                            }
                        }
                        _ => {
                            return unavailable(
                                "formatted interpolation has no effect-free planner",
                            )
                        }
                    }
                }
                Ok(Value::str(text))
            }
            ExprKind::Call { func, args } => {
                let callee = reference(self.interp, ctx, func);
                if let Some(Value::Builtin(name)) = &callee {
                    if name.as_ref() == "json.stringify"
                        && args.args.len() == 1
                        && args.kwargs.is_empty()
                    {
                        let value = self.value(ctx, &args.args[0], depth + 1)?;
                        let encoded = crate::json::try_to_json(&value).map_err(|error| {
                            Flow::Error(RtError::new("ValueEncodingError", error.to_string()))
                        })?;
                        return Ok(Value::str(encoded));
                    }
                }
                if let Some(Value::Suite(suite)) = callee {
                    if suite.kw == SuiteKind::Template {
                        return self.template(ctx, &suite.name, args, depth + 1);
                    }
                }
                unavailable("interpolation is not a resolved template or canonical json.stringify; no source/provider function is run to estimate cost")
            }
            _ => unavailable("interpolation is outside the effect-free planning vocabulary"),
        }
    }

    fn bind(
        &mut self,
        caller: &Ctx,
        scope: &Ctx,
        params: &[Param],
        args: &CallArgs,
        depth: usize,
    ) -> ExecResult<()> {
        if args.args.len() > params.len() {
            return unavailable("too many planned arguments");
        }
        for (index, param) in params.iter().enumerate() {
            if param.kind != ParamKind::Normal {
                return unavailable("variadic template parameters have no planner");
            }
            let keyword = args
                .kwargs
                .iter()
                .filter(|(name, _)| name == &param.name)
                .collect::<Vec<_>>();
            if keyword.len() > 1 || (index < args.args.len() && !keyword.is_empty()) {
                return unavailable("duplicate planned argument");
            }
            let value = if let Some(argument) = args
                .args
                .get(index)
                .or_else(|| keyword.first().map(|(_, expression)| expression))
            {
                self.value(caller, argument, depth + 1)?
            } else if let Some(default) = &param.default {
                self.value(scope, default, depth + 1)?
            } else {
                return unavailable(format!("missing planned argument {}", param.name));
            };
            scope.env.declare(&param.name, value);
        }
        if args
            .kwargs
            .iter()
            .any(|(name, _)| !params.iter().any(|param| &param.name == name))
        {
            return unavailable("unknown planned keyword argument");
        }
        Ok(())
    }

    fn template(
        &mut self,
        caller: &Ctx,
        name: &str,
        args: &CallArgs,
        depth: usize,
    ) -> ExecResult<Value> {
        if depth >= 64 || !self.visiting.insert(format!("template:{name}")) {
            return unavailable("recursive template cannot be planned");
        }
        let info = self.interp.suites.get(name).ok_or_else(|| {
            Flow::Error(RtError::new(
                "NameError",
                format!("unknown template {name}"),
            ))
        })?;
        let decl = info.decl.clone();
        let scope = Ctx {
            module: info.module.clone(),
            env: self.interp.menv(&info.module).child(),
        };
        let params = decl
            .body
            .iter()
            .find_map(|statement| match &statement.kind {
                StmtKind::Def(head) if head.name == "__head" => Some(head.params.as_slice()),
                _ => None,
            })
            .unwrap_or(&[]);
        self.bind(caller, &scope, params, args, depth)?;
        let mut lines = Vec::new();
        let mut deferred = Vec::new();
        self.template_body(
            &scope,
            &decl.body,
            "system",
            &mut lines,
            &mut deferred,
            depth,
        )?;
        let prompt = Rc::new(PromptVal { lines });
        scope.env.declare("prompt", Value::Prompt(prompt.clone()));
        for (expression, check) in deferred {
            self.contract_expression(&scope, &expression, 0)?;
            self.events.push(Event::Contract {
                ctx: scope.clone(),
                expression,
                check,
                template: true,
                owner: format!("template {name}"),
            });
        }
        self.events.push(Event::Template {
            ctx: scope,
            name: name.into(),
            prompt: prompt.clone(),
        });
        self.visiting.remove(&format!("template:{name}"));
        Ok(Value::Prompt(prompt))
    }

    fn template_body(
        &mut self,
        ctx: &Ctx,
        body: &[Stmt],
        role: &str,
        lines: &mut Vec<(String, String)>,
        deferred: &mut Vec<(Expr, bool)>,
        depth: usize,
    ) -> ExecResult<()> {
        if depth >= 64 {
            return unavailable("template role nesting exceeds 64");
        }
        for statement in body {
            match &statement.kind {
                StmtKind::Def(head) if head.name == "__head" => {}
                StmtKind::Sem { .. } => {}
                StmtKind::Ensure(expression) => deferred.push((expression.clone(), false)),
                StmtKind::Check(expression) => deferred.push((expression.clone(), true)),
                StmtKind::Directive {
                    name: Directive::Role,
                    args,
                    body: Some(body),
                    kwargs,
                } if kwargs.is_empty() => {
                    let Some(Expr {
                        kind: ExprKind::Name(role),
                        ..
                    }) = args.first()
                    else {
                        return unavailable("role must be a canonical literal name");
                    };
                    if !CANONICAL_ROLES.contains(&role.as_str()) {
                        return unavailable("unknown prompt role");
                    }
                    self.template_body(ctx, body, role, lines, deferred, depth + 1)?;
                }
                StmtKind::Directive {
                    name: Directive::Text,
                    args,
                    kwargs,
                    body: None,
                } if args.len() == 1 && kwargs.is_empty() => {
                    let Value::Str(text) = self.value(ctx, &args[0], depth + 1)? else {
                        return unavailable("planned text must be str; serialize data explicitly");
                    };
                    lines.push((role.to_string(), (*text).clone()));
                }
                _ => return unavailable("template statement has no effect-free planner"),
            }
        }
        Ok(())
    }

    fn context(&mut self, caller: &Ctx, expression: &Expr) -> ExecResult<Vec<(String, String)>> {
        let ExprKind::Call {
            func,
            args: call_args,
        } = &expression.kind
        else {
            return unavailable("context must name a transition call");
        };
        let ExprKind::Attr {
            obj,
            name: transition,
        } = &func.kind
        else {
            return unavailable("context must name a transition");
        };
        let Some(Value::Suite(suite)) = reference(self.interp, caller, obj) else {
            return unavailable("context is not a resolved suite");
        };
        if suite.kw != SuiteKind::Context {
            return unavailable("use context requires a context suite");
        }
        let info = self
            .interp
            .suites
            .get(&suite.name)
            .ok_or_else(|| Flow::Error(RtError::new("NameError", "unknown context")))?;
        let decl = info.decl.clone();
        let module = info.module.clone();
        let initial = decl
            .body
            .iter()
            .find_map(|statement| match &statement.kind {
                StmtKind::Directive {
                    name: Directive::State,
                    args,
                    ..
                } => {
                    let mut first = args.first()?;
                    while let ExprKind::Binary { left, .. } = &first.kind {
                        first = left;
                    }
                    if let ExprKind::Name(state) = &first.kind {
                        Some(state.clone())
                    } else {
                        None
                    }
                }
                _ => None,
            })
            .unwrap_or_else(|| "idle".into());
        let target = decl.body.iter().find(|statement| match &statement.kind {
            StmtKind::Directive { name: Directive::Transition, args, kwargs, .. } => {
                let Some((_, on)) = kwargs.iter().find(|(key, _)| key == "on") else { return false; };
                let event = match &on.kind { ExprKind::Call { func, .. } => &func.kind, _ => &on.kind };
                matches!(event, ExprKind::Name(name) if name == transition)
                    && matches!(args.first().map(|arg| &arg.kind), Some(ExprKind::Name(state)) if state == &initial)
            }
            _ => false,
        }).ok_or_else(|| Flow::Error(RtError::new("ProtocolViolation", format!("context transition {transition} cannot run from {initial}"))))?;
        let StmtKind::Directive {
            kwargs,
            body: Some(body),
            ..
        } = &target.kind
        else {
            return unavailable("context transition requires a body");
        };
        let to = kwargs
            .iter()
            .find(|(key, _)| key == "->")
            .map(|(_, value)| self.interp.span_text(&module, value.span))
            .unwrap_or_default();
        let value = Rc::new(StructVal {
            ty: suite.name.clone(),
            fields: RefCell::new(BTreeMap::from([
                ("name".into(), Value::str(&suite.name)),
                ("state".into(), Value::str(initial)),
            ])),
        });
        let scope = Ctx {
            module: module.clone(),
            env: self.interp.menv(&module).child(),
        };
        scope.env.declare("self", Value::Struct(value.clone()));
        let mut slots = Vec::new();
        for statement in &decl.body {
            if let StmtKind::Directive {
                name: Directive::Slot,
                kwargs,
                ..
            } = &statement.kind
            {
                let Some((name, expression)) = kwargs.first() else {
                    return unavailable("invalid context slot");
                };
                let initial = self.value(&scope, expression, 0)?;
                if let Value::Prompt(prompt) = &initial {
                    slots.push((name.clone(), prompt.clone()));
                }
                value
                    .fields
                    .borrow_mut()
                    .insert(format!("slot_{name}"), initial);
            }
        }
        let params = body
            .iter()
            .find_map(|statement| match &statement.kind {
                StmtKind::Def(head) if head.name == "__head" => Some(head.params.as_slice()),
                _ => None,
            })
            .unwrap_or(&[]);
        self.bind(caller, &scope, params, call_args, 0)?;
        for statement in body {
            match &statement.kind {
                StmtKind::Def(head) if head.name == "__head" => {}
                StmtKind::Sem { .. } => {}
                StmtKind::Directive {
                    name: Directive::Replace,
                    kwargs,
                    ..
                } => {
                    let Some((name, expression)) = kwargs.first() else {
                        return unavailable("invalid context replacement");
                    };
                    let replacement = self.value(&scope, expression, 0)?;
                    if let Value::Prompt(prompt) = &replacement {
                        if let Some((_, previous)) = slots.iter_mut().find(|(slot, _)| slot == name)
                        {
                            *previous = prompt.clone();
                        } else {
                            slots.push((name.clone(), prompt.clone()));
                        }
                    } else {
                        slots.retain(|(slot, _)| slot != name);
                    }
                    value
                        .fields
                        .borrow_mut()
                        .insert(format!("slot_{name}"), replacement);
                }
                StmtKind::Ensure(expression) | StmtKind::Check(expression) => {
                    self.contract_expression(&scope, expression, 0)?;
                    // Each contract gets the exact context state at its source
                    // location, not a later slot replacement or final state.
                    let checkpoint = Ctx {
                        module: module.clone(),
                        env: scope.env.child(),
                    };
                    checkpoint
                        .env
                        .declare("self", Value::Struct(value.clone()).deep_clone());
                    self.events.push(Event::Contract {
                        ctx: checkpoint,
                        expression: expression.clone(),
                        check: matches!(statement.kind, StmtKind::Check(_)),
                        template: false,
                        owner: format!("context {}", suite.name),
                    });
                }
                _ => return unavailable("context transition statement has no effect-free planner"),
            }
        }
        self.events.push(Event::Context {
            value,
            name: suite.name.clone(),
            transition: transition.clone(),
            to,
        });
        slots.sort_by(|(left, _), (right, _)| left.cmp(right));
        Ok(slots
            .into_iter()
            .flat_map(|(_, prompt)| prompt.lines.clone())
            .collect())
    }

    /// Prove that deferred contracts cannot consume unreserved resources. A
    /// deterministic hash judge has a known zero-model-call envelope. The
    /// current arbitrary @provides("judge") ABI has NO resource envelope and
    /// cannot be admitted, even when deterministic mode is also configured.
    fn contract_expression(
        &mut self,
        ctx: &Ctx,
        expression: &Expr,
        depth: usize,
    ) -> ExecResult<()> {
        if depth >= 64 {
            return unavailable("contract planning recursion exceeds 64");
        }
        match &expression.kind {
            ExprKind::Lit(_) | ExprKind::Name(_) => Ok(()),
            ExprKind::Attr { obj, name } if name != "embedding" => {
                self.contract_expression(ctx, obj, depth + 1)
            }
            ExprKind::List(items) | ExprKind::Tuple(items) => {
                for item in items {
                    self.contract_expression(ctx, item, depth + 1)?;
                }
                Ok(())
            }
            ExprKind::Dict(items) => {
                for (key, value) in items {
                    self.contract_expression(ctx, key, depth + 1)?;
                    self.contract_expression(ctx, value, depth + 1)?;
                }
                Ok(())
            }
            ExprKind::Index { obj, index } => {
                self.contract_expression(ctx, obj, depth + 1)?;
                self.contract_expression(ctx, index, depth + 1)
            }
            ExprKind::Unary {
                op: UnaryOp::Not | UnaryOp::Neg | UnaryOp::BitNot,
                expr,
            } => self.contract_expression(ctx, expr, depth + 1),
            ExprKind::Binary { op, left, right }
                if matches!(
                    op,
                    BinOp::Eq
                        | BinOp::NotEq
                        | BinOp::Lt
                        | BinOp::LtEq
                        | BinOp::Gt
                        | BinOp::GtEq
                        | BinOp::And
                        | BinOp::Or
                ) =>
            {
                self.contract_expression(ctx, left, depth + 1)?;
                self.contract_expression(ctx, right, depth + 1)
            }
            ExprKind::Semantics(args) => {
                for expression in args
                    .args
                    .iter()
                    .chain(args.kwargs.iter().map(|(_, expression)| expression))
                {
                    self.contract_expression(ctx, expression, depth + 1)?;
                }
                let model = args
                    .kwargs
                    .iter()
                    .find(|(name, _)| name == "judge")
                    .and_then(|(_, expression)| reference(self.interp, ctx, expression));
                let model = match &model {
                    Some(Value::Model(model)) => Some(model),
                    _ => None,
                };
                if let Some(spec) = VerifierSpec::select(self.interp, model)? {
                    if !self.allow_verifiers {
                        return unavailable("semantic repair/return predicates have unknown invocation multiplicity; no finite verifier envelope is declared");
                    }
                    let argument = |expression: &Expr| {
                        if self.allow_result_unknown && result_dependent(expression) {
                            return None;
                        }
                        match &expression.kind {
                            ExprKind::Lit(Lit::Str(text)) => Some(Value::str(text)),
                            ExprKind::Lit(Lit::Int(value)) => Some(Value::Int(*value)),
                            ExprKind::Lit(Lit::Float(value)) => Some(Value::Float(*value)),
                            ExprKind::Lit(Lit::Bool(value)) => Some(Value::Bool(*value)),
                            ExprKind::Lit(Lit::NoneLit) => Some(Value::None),
                            _ => reference(self.interp, ctx, expression),
                        }
                    };
                    let known = self
                        .known_verifier_inputs
                        .then(|| args.args.iter().map(&argument).collect::<Option<Vec<_>>>())
                        .flatten();
                    let threshold = args
                        .kwargs
                        .iter()
                        .find(|(name, _)| name == "threshold")
                        .map(|(_, expression)| {
                            argument(expression).and_then(|value| value.as_f64())
                        })
                        .unwrap_or(Some(0.75));
                    if threshold.is_none()
                        && !args.kwargs.iter().any(|(name, expression)| {
                            name == "threshold"
                                && self.allow_result_unknown
                                && result_dependent(expression)
                        })
                    {
                        return unavailable(
                            "verifier threshold cannot be planned as a numeric value",
                        );
                    }
                    let request = if let (Some(values), Some(threshold)) = (known, threshold) {
                        let Some(Value::Str(claim)) = values.first() else {
                            return unavailable("bounded semantic claim must be str");
                        };
                        Some(spec.render(
                            &self.interp.complete_tokenizer_identity()?,
                            claim,
                            &values[1..],
                            threshold,
                        )?)
                    } else {
                        let pending_only = self.known_verifier_inputs
                            && self.allow_result_unknown
                            && args.args.iter().all(|expression| {
                                argument(expression).is_some() || result_dependent(expression)
                            })
                            && args
                                .kwargs
                                .iter()
                                .filter(|(name, _)| name == "threshold")
                                .all(|(_, expression)| {
                                    argument(expression).is_some() || result_dependent(expression)
                                });
                        if !pending_only {
                            return unavailable("pre-generation verifier arguments cannot be rendered effect-free; only generated-result-dependent requests may use a declared future envelope");
                        }
                        None
                    };
                    let reserved_request_tokens = match &request {
                        Some(request) => self.interp.count_complete_request_tokens(request)?,
                        None => spec.request_tokens,
                    };
                    self.verifiers.push(VerifierReservation {
                        module: ctx.module.clone(),
                        span: expression.span,
                        spec,
                        request,
                        reserved_request_tokens,
                    });
                }
                Ok(())
            }
            ExprKind::Call { func, args } => {
                for argument in args
                    .args
                    .iter()
                    .chain(args.kwargs.iter().map(|(_, expression)| expression))
                {
                    self.contract_expression(ctx, argument, depth + 1)?;
                }
                match reference(self.interp, ctx, func) {
                    Some(Value::Builtin(name)) if matches!(name.as_ref(), "len" | "tokens") => {
                        Ok(())
                    }
                    Some(Value::Fn(function))
                        if !function.def.simulate
                            && function.def.decorators.is_empty()
                            && function.def.by.is_none()
                            && function.def.from.is_none() =>
                    {
                        let scope = Ctx {
                            module: function.module.clone(),
                            env: function
                                .captured
                                .clone()
                                .unwrap_or_else(|| self.interp.menv(&function.module))
                                .child(),
                        };
                        // Never resolve a callable parameter to an unrelated
                        // module builtin while proving its source body pure.
                        for parameter in &function.def.params {
                            scope.env.declare(&parameter.name, Value::None);
                        }
                        let previous_known = self.known_verifier_inputs;
                        self.known_verifier_inputs = false;
                        // Defaults execute in bind_params_inner before the helper
                        // body. Conservatively prove every default, even when a
                        // particular caller supplies that parameter. Defaults may
                        // not hide a verifier/provider behind a zero-cost body.
                        let previous_verifiers = self.allow_verifiers;
                        self.allow_verifiers = false;
                        for parameter in &function.def.params {
                            if let Some(default) = &parameter.default {
                                self.contract_expression(&scope, default, depth + 1)?;
                            }
                        }
                        self.allow_verifiers = previous_verifiers;
                        for statement in &function.def.body {
                            match &statement.kind {
                                StmtKind::Return(Some(expression))
                                | StmtKind::Require(expression)
                                | StmtKind::Ensure(expression) => {
                                    self.contract_expression(&scope, expression, depth + 1)?
                                }
                                StmtKind::Sem { .. } => {}
                                _ => {
                                    return unavailable(
                                        "contract helper has no verified zero-resource envelope",
                                    )
                                }
                            }
                        }
                        self.known_verifier_inputs = previous_known;
                        Ok(())
                    }
                    _ => unavailable("contract call has no verified zero-resource envelope"),
                }
            }
            _ => unavailable("contract expression has no enforceable resource envelope"),
        }
    }

    fn return_contracts(&mut self, ty: &Type, seen: &mut BTreeSet<String>) -> ExecResult<()> {
        if seen.len() >= 64 {
            return unavailable("return contract nesting exceeds 64");
        }
        match &ty.kind {
            TypeKind::Named { args, .. } => {
                for arg in args {
                    self.return_contracts(arg, seen)?;
                }
            }
            TypeKind::Tuple(items) | TypeKind::Union(items) => {
                for item in items {
                    self.return_contracts(item, seen)?;
                }
            }
            _ => {}
        }
        let name = type_last_name(ty);
        if matches!(name.as_str(), "any" | "Any" | "Error")
            || crate::errors::ERROR_KINDS.contains(&name.as_str())
        {
            return unavailable(
                "dynamic any/error payloads have no statically enumerable refinement envelope",
            );
        }
        if !seen.insert(name.clone()) {
            return Ok(());
        }
        if let Some(info) = self.interp.structs.get(&name) {
            let declaration = info.decl.clone();
            let scope = Ctx {
                module: info.module.clone(),
                env: self.interp.menv(&info.module).child(),
            };
            for field in &declaration.fields {
                if field.coerce_by.is_some() {
                    return unavailable(
                        "model-backed field coercion has no complete-operation envelope",
                    );
                }
                if let Some(expression) = &field.where_ {
                    self.contract_expression(&scope, expression, 0)?;
                }
                self.return_contracts(&field.ty, seen)?;
            }
            for statement in &declaration.items {
                if let StmtKind::Invariant(expression)
                | StmtKind::Ensure(expression)
                | StmtKind::Check(expression) = &statement.kind
                {
                    self.contract_expression(&scope, expression, 0)?;
                }
            }
        }
        if let Some(info) = self.interp.enums.get(&name) {
            // Enum payload types can carry nested struct refinements too.
            let declaration = info.decl.clone();
            for variant in &declaration.variants {
                for parameter in &variant.params {
                    if let Some(ty) = &parameter.ty {
                        self.return_contracts(ty, seen)?;
                    }
                }
            }
        }
        seen.remove(&name);
        Ok(())
    }
}

/// Assurance consumes the language-defined precondition, not exceptions from an
/// already-executed function. Only this direct callable is considered: a nested
/// call's refusal is a counterexample of its caller, not a silently skipped case.
pub(crate) fn signature_admitted(
    interp: &mut Interp,
    module: &str,
    def: &FnDef,
    args: &[Value],
) -> ExecResult<bool> {
    if !def.simulate && def.by.is_none() {
        return Ok(true);
    }
    let ctx = Ctx {
        module: module.into(),
        env: interp.menv(module).child(),
    };
    signature_bound_admitted(interp, &ctx, def, args.to_vec())
}

pub(crate) fn signature_method_admitted(
    interp: &mut Interp,
    module: &str,
    def: &FnDef,
    receiver: &Value,
    args: &[Value],
) -> ExecResult<bool> {
    if !def.simulate && def.by.is_none() {
        return Ok(true);
    }
    let ctx = Ctx {
        module: module.into(),
        env: interp.menv(module).child(),
    };
    if let Value::Struct(value) = receiver {
        for (name, value) in value.fields.borrow().iter() {
            ctx.env.declare(name, value.clone());
        }
    }
    ctx.env.declare("self", receiver.clone());
    let mut bound = args.to_vec();
    if def
        .params
        .first()
        .is_some_and(|parameter| parameter.name == "self")
    {
        bound.insert(0, receiver.clone());
    }
    signature_bound_admitted(interp, &ctx, def, bound)
}

fn signature_bound_admitted(
    interp: &mut Interp,
    ctx: &Ctx,
    def: &FnDef,
    args: Vec<Value>,
) -> ExecResult<bool> {
    let spec = interp
        .declared_budget(
            sema_core::budget::BudgetSite::Simulate,
            &ctx.module,
            &def.name,
            &def.body,
        )
        .map_err(|message| Flow::Error(RtError::new("BudgetError", message)))?;
    let budgets_before = interp.budget_stack.len();
    interp.push_budget(spec, format!("simulate def `{}`", def.name), None);
    let result = interp.with_signature_admission_authority(ctx, def, |interp| {
        let (args, kwargs) = interp.inject_trailing(ctx, def, args, Vec::new())?;
        interp.bind_params(ctx, &def.params, args, kwargs, &def.name)?;
        if completion_limit(interp, ctx, def)?.is_none() {
            return Ok(());
        }
        // Only explicitly authorized bounded tokenizer/manifest reads occur;
        // the supported native context ceiling is a compiled backend limit.
        // No GGUF byte reads, weight initialization, or dummy generation.
        interp.prepare_complete_backend(ctx, def.span)?;
        let plan = CompletePlan::build(interp, ctx, def)?.ok_or_else(|| {
            Flow::Error(RtError::new(
                "RequestPlanningUnavailable",
                "completion policy changed during admission",
            ))
        })?;
        plan.admit(interp, def)
    });
    interp.budget_stack.truncate(budgets_before);
    match result {
        Ok(()) => Ok(true),
        Err(Flow::Error(error)) if error.kind() == "ResourceAdmissionRejected" => Ok(false),
        Err(error) => Err(error),
    }
}

fn result_dependent(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Name(name) => name == "result",
        ExprKind::Attr { obj, .. } => result_dependent(obj),
        ExprKind::Index { obj, index } => result_dependent(obj) || result_dependent(index),
        ExprKind::List(items) | ExprKind::Tuple(items) => items.iter().any(result_dependent),
        ExprKind::Unary { expr, .. } => result_dependent(expr),
        ExprKind::Binary { left, right, .. } => result_dependent(left) || result_dependent(right),
        ExprKind::Call { args, .. } | ExprKind::Semantics(args) => args
            .args
            .iter()
            .chain(args.kwargs.iter().map(|(_, value)| value))
            .any(result_dependent),
        _ => false,
    }
}
