//! Call machinery: function/operator calls, attribute dispatch, contracts
//! with deferred postconditions, policies over effect rows, DI (container /
//! component / config / args / provide / inject), events, templates,
//! contexts, and directive execution.

use std::collections::BTreeMap;
use std::rc::Rc;

use num_bigint::BigInt;
use num_traits::ToPrimitive;
use sema_core::ast::*;
use sema_core::span::Span;
use sema_syntax::DirectiveHandling;

use crate::dict::DictVal;
use crate::engine;
use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{type_last_name, Ctx, Interp};
use crate::value::*;

type ProgramArgSpec = (bool, bool, bool, Value);

fn optional_arg_type(ty: &Type) -> bool {
    matches!(
        &ty.kind,
        TypeKind::Named { path, .. }
            if matches!(
                path.last().map(String::as_str),
                Some("list" | "set" | "Option")
            )
    )
}

fn cli_type_template(ty: &Type) -> Value {
    let TypeKind::Named { path, .. } = &ty.kind else {
        return Value::None;
    };
    match path.last().map(String::as_str) {
        Some("int" | "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64") => Value::Int(0),
        Some("float" | "f16" | "f32" | "f64") => Value::Float(0.0),
        Some("bool") => Value::Bool(false),
        _ => Value::None,
    }
}

fn cli_arg_template(ty: &Type) -> Value {
    let TypeKind::Named { path, args } = &ty.kind else {
        return Value::None;
    };
    if matches!(
        path.last().map(String::as_str),
        Some("list" | "set" | "Option")
    ) {
        args.first().map(cli_type_template).unwrap_or(Value::None)
    } else {
        cli_type_template(ty)
    }
}

fn typed_arg_option<'a>(ty: &Type, default: &'a Expr) -> Option<(&'a str, bool, Value)> {
    let TypeKind::Named { path, .. } = &ty.kind else {
        return None;
    };
    let ExprKind::Call { func, args } = &default.kind else {
        return None;
    };
    if !matches!(&func.kind, ExprKind::Name(name) if name == "option")
        || args.kwargs.iter().any(|(key, _)| key == "default")
    {
        return None;
    }
    let option = match args.args.first().map(|argument| &argument.kind) {
        Some(ExprKind::Lit(Lit::Str(option))) => option,
        _ => return None,
    };
    let repeated = matches!(path.last().map(String::as_str), Some("list" | "set"));
    let template = cli_arg_template(ty);
    Some((option, repeated, template))
}

fn collect_arg_spec(
    name: &str,
    ty: &Type,
    default: &Expr,
    specs: &mut BTreeMap<String, ProgramArgSpec>,
) -> Result<(), String> {
    let ExprKind::Call { func, args } = &default.kind else {
        return Ok(());
    };
    let ExprKind::Name(kind) = &func.kind else {
        return Ok(());
    };
    if kind != "option" && kind != "flag" {
        return Ok(());
    }
    let Some(Expr {
        kind: ExprKind::Lit(Lit::Str(option)),
        ..
    }) = args.args.first()
    else {
        return Err(format!("args field {name} requires a literal option name"));
    };
    if !option.starts_with("--") || option.len() == 2 {
        return Err(format!("invalid option name {option:?}"));
    }
    let required = kind == "option"
        && !args.kwargs.iter().any(|(key, _)| key == "default")
        && !optional_arg_type(ty);
    let repeated = matches!(
        &ty.kind,
        TypeKind::Named { path, .. }
            if matches!(path.last().map(String::as_str), Some("list" | "set"))
    );
    if specs
        .insert(
            option.clone(),
            (kind == "option", required, repeated, cli_arg_template(ty)),
        )
        .is_some()
    {
        return Err(format!("duplicate option declaration {option}"));
    }
    Ok(())
}

fn collect_arg_specs(
    body: &Block,
    specs: &mut BTreeMap<String, ProgramArgSpec>,
) -> Result<(), String> {
    for statement in body {
        match &statement.kind {
            StmtKind::Field(field) => {
                if let Some(default) = &field.default {
                    collect_arg_spec(&field.name, &field.ty, default, specs)?;
                }
            }
            StmtKind::Assign {
                target: AssignTarget::Name(name),
                ty: Some(ty),
                value,
                ..
            } => collect_arg_spec(name, ty, value, specs)?,
            StmtKind::Directive {
                body: Some(nested), ..
            } => collect_arg_specs(nested, specs)?,
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn program_arg_specs(body: &Block) -> Result<BTreeMap<String, ProgramArgSpec>, String> {
    let mut specs = BTreeMap::new();
    collect_arg_specs(body, &mut specs)?;
    Ok(specs)
}

pub(crate) fn program_args_help(specs: &BTreeMap<String, ProgramArgSpec>) -> String {
    let options = specs
        .iter()
        .map(|(name, (takes_value, required, _, _))| {
            format!(
                "{name}{}{}",
                if *takes_value { " <value>" } else { "" },
                if *required { " (required)" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("usage: {options}")
}

pub(crate) fn validate_program_args(
    program_args: &[String],
    body: &Block,
    allowed_specs: Option<&BTreeMap<String, ProgramArgSpec>>,
) -> Result<(), String> {
    let specs = program_arg_specs(body)?;
    let accepted = allowed_specs.unwrap_or(&specs);
    if program_args.iter().any(|argument| argument == "--help") {
        return Err(program_args_help(accepted));
    }
    let mut seen = BTreeMap::new();
    let mut index = 0;
    while index < program_args.len() {
        let argument = &program_args[index];
        let (option, inline_value) = match argument.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (argument.as_str(), None),
        };
        let Some((takes_value, _, _, template)) = accepted.get(option) else {
            return Err(format!("unknown program argument {option}"));
        };
        if *takes_value {
            let value = if let Some(value) = inline_value {
                if value.is_empty() {
                    return Err(format!("{option} requires a value"));
                }
                value
            } else {
                let Some(value) = program_args.get(index + 1) else {
                    return Err(format!("{option} requires a value"));
                };
                if value.starts_with("--") {
                    return Err(format!("{option} requires a value"));
                }
                index += 1;
                value
            };
            crate::prelude::cli_scalar(value, template)
                .map_err(|error| format!("{option}: {error}"))?;
        } else if inline_value.is_some() {
            return Err(format!("{option} does not accept a value"));
        }
        *seen.entry(option.to_string()).or_insert(0) += 1;
        index += 1;
    }
    for (option, count) in &seen {
        if *count > 1 && !accepted.get(option).is_some_and(|spec| spec.2) {
            return Err(format!("{option} may be provided only once"));
        }
    }
    for (option, (_, required, _, _)) in specs {
        if required && !seen.contains_key(&option) {
            return Err(format!("missing required program argument {option}"));
        }
    }
    Ok(())
}

fn decorated_base_fn(value: &Value) -> Option<Rc<FnVal>> {
    let mut current = value.clone();
    loop {
        match current {
            Value::Decorated(decorated) => current = decorated.inner.clone(),
            Value::Fn(function) => return Some(function),
            _ => return None,
        }
    }
}

fn decorated_functions(value: &Value, functions: &mut Vec<Rc<FnVal>>) {
    match value {
        Value::Fn(function) => functions.push(function.clone()),
        Value::Decorated(decorated) => {
            decorated_functions(&decorated.decorator, functions);
            decorated_functions(&decorated.inner, functions);
        }
        _ => {}
    }
}

pub(crate) const TENSOR_METHODS: &[(&str, &str)] = &[
    ("map", "map"),
    ("sum", "sum"),
    ("mean", "mean"),
    ("product", "prod"),
    ("prod", "prod"),
    ("min", "min"),
    ("max", "max"),
    ("argmin", "argmin"),
    ("argmax", "argmax"),
    ("all", "all"),
    ("any", "any"),
];

pub(crate) fn tensor_method_builtin(name: &str) -> Option<&'static str> {
    TENSOR_METHODS
        .iter()
        .find(|(method, _)| *method == name)
        .map(|(_, builtin)| *builtin)
}

impl Interp {
    // ------------------------------------------------------------------
    // Calls
    // ------------------------------------------------------------------

    pub fn eval_call(
        &mut self,
        ctx: &Ctx,
        func: &Expr,
        args: &CallArgs,
        span: Span,
    ) -> ExecResult<Value> {
        // Fast path: `namespace.method(...)` (e.g. `math.sqrt(x)`) — dispatch
        // straight to the namespaced builtin instead of materializing a
        // "ns.method" Builtin string (two allocations + a split) on every call,
        // which is hot in numeric loops (§5.32 perf).
        if let ExprKind::Attr { obj, name } = &func.kind {
            if let ExprKind::Name(n) = &obj.kind {
                let m = ctx.env.get(n).or_else(|| {
                    crate::prelude::is_prelude_name(n).then(|| crate::prelude::prelude_value(n))
                });
                if let Some(Value::Module(ns)) = m {
                    let is_constant = ns.as_ref() == "math"
                        && crate::prelude::MATH_CONSTANTS
                            .iter()
                            .any(|(constant, _)| constant == name);
                    if !is_constant {
                        let pos = self.eval_seq(ctx, &args.args)?;
                        let mut kw = Vec::new();
                        for (k, v) in &args.kwargs {
                            kw.push((k.clone(), self.eval(ctx, v)?));
                        }
                        return crate::prelude::call_namespaced(
                            self, ctx, &ns, name, pos, kw, span,
                        );
                    }
                }
            }
        }
        // A bare-name callee resolves through `lookup_callee` (methods/prelude);
        // an undefined callee is a loud NameError, never a fabricated stub.
        let callee = match &func.kind {
            ExprKind::Name(n) => self.lookup_callee(ctx, n, func.span)?,
            _ => self.eval(ctx, func)?,
        };
        // Positional args, flattening `...xs` spreads (§5.29).
        let pos = self.eval_seq(ctx, &args.args)?;
        let mut kw = Vec::new();
        for (k, v) in &args.kwargs {
            kw.push((k.clone(), self.eval(ctx, v)?));
        }
        self.call_value(ctx, &callee, pos, kw, span)
    }

    /// Normalize a decorated call under its live callee policies and task owner.
    /// Defaults and managed injections remain owned until wrapper completion.
    fn normalize_decorated_arguments(
        &mut self,
        inner: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        ctx: &Ctx,
    ) -> ExecResult<Vec<Value>> {
        let Some(function) = decorated_base_fn(inner) else {
            // Unknown signature: append kwarg values in given order (best effort).
            let mut args = args;
            args.extend(kwargs.into_iter().map(|(_, v)| v));
            return Ok(args);
        };
        let def = function.def.clone();
        let normal = def
            .params
            .iter()
            .filter(|param| param.kind == ParamKind::Normal)
            .collect::<Vec<_>>();
        let has_varargs = def
            .params
            .iter()
            .any(|param| param.kind == ParamKind::VarArgs);
        let has_kwargs = def
            .params
            .iter()
            .any(|param| param.kind == ParamKind::KwArgs);
        if !has_varargs && args.len() > normal.len() {
            return self.err_at(
                ctx,
                def.span,
                "TypeError",
                &format!(
                    "{}() takes at most {} positional arguments but {} were given",
                    def.name,
                    normal.len(),
                    args.len()
                ),
            );
        }
        let named = normal
            .iter()
            .map(|param| param.name.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        let mut seen = std::collections::BTreeSet::new();
        for (name, _) in &kwargs {
            if !seen.insert(name.as_str()) {
                return self.err_at(
                    ctx,
                    def.span,
                    "TypeError",
                    &format!("{}() received keyword '{name}' more than once", def.name),
                );
            }
            if !has_kwargs && !named.contains(name.as_str()) {
                return self.err_at(
                    ctx,
                    def.span,
                    "TypeError",
                    &format!("{}() got an unexpected keyword argument '{name}'", def.name),
                );
            }
        }
        for param in normal.iter().take(args.len()) {
            if kwargs.iter().any(|(name, _)| name == &param.name) {
                return self.err_at(
                    ctx,
                    param.span,
                    "TypeError",
                    &format!(
                        "{}() got multiple values for argument '{}'",
                        def.name, param.name
                    ),
                );
            }
        }
        let extra_keywords = kwargs
            .iter()
            .filter(|(name, _)| !named.contains(name.as_str()))
            .count();
        if extra_keywords > 0 {
            return self.err_at(
                ctx,
                def.span,
                "TypeError",
                "decorated **kwargs forwarding is not supported by call(fn, args)",
            );
        }

        let kwmap = kwargs.into_iter().collect::<BTreeMap<_, _>>();
        let injected = crate::decorator::inject_targets(&def)
            .unwrap_or_default()
            .into_iter()
            .map(|(index, _)| index)
            .collect::<std::collections::BTreeSet<_>>();
        let parent = function
            .captured
            .clone()
            .unwrap_or_else(|| self.menv(&function.module));
        let bind_ctx = Ctx {
            module: function.module.clone(),
            env: parent.child(),
        };
        let mut positional = args.into_iter();
        let mut normalized = Vec::new();
        for (index, param) in def.params.iter().enumerate() {
            match param.kind {
                ParamKind::VarArgs => {
                    normalized.extend(positional.by_ref());
                    continue;
                }
                ParamKind::KwArgs => continue,
                ParamKind::Normal => {}
            }
            let value = match positional
                .next()
                .or_else(|| kwmap.get(&param.name).cloned())
            {
                Some(value) => value,
                None if injected.contains(&index) => continue,
                None => match &param.default {
                    Some(default) => self.eval(&bind_ctx, default)?,
                    None => {
                        return self.err_at(
                            ctx,
                            param.span,
                            "TypeError",
                            &format!("missing argument '{}' for {}()", param.name, def.name),
                        )
                    }
                },
            };
            let value = self.materialize_suite(value)?;
            let value = match param.ty.as_ref() {
                Some(ty) => self
                    .coerce_runtime_annotation(value, ty)
                    .map_err(|reason| {
                        Flow::Error(RtError::new(
                            crate::interop::annotation_error_kind(&reason),
                            annotation_arg_error(&param.name, &def.name, ty, reason),
                        ))
                    })?,
                None => value,
            };
            bind_ctx.env.declare(&param.name, value.clone());
            normalized.push(value);
        }
        if let Some(unexpected) = positional.next() {
            let _ = unexpected;
            return self.err_at(
                ctx,
                def.span,
                "TypeError",
                &format!("{}() received surplus positional arguments", def.name),
            );
        }
        Ok(normalized)
    }

    /// Push the policies a call to `def` runs under — its module's
    /// `policy attach` set, then its `@Policy` decorators — returning the
    /// stack height to truncate back to.
    pub(crate) fn push_callee_policies(&mut self, ctx: &Ctx, def: &FnDef) -> usize {
        let before = self.policies.len();
        if let Some(attached) = self.module_policies.get(&ctx.module) {
            self.policies.extend(attached.iter().cloned());
        }
        for dec in &def.decorators {
            if let Some(Value::Policy(policy)) = dec.name.last().and_then(|name| ctx.env.get(name))
            {
                self.policies.push(policy);
            }
        }
        before
    }

    /// Assurance's read-only admission runs with the direct callee's authority,
    /// including binding defaults/injection. This does not execute the body,
    /// decorators, container startup, contexts, providers, or model loading.
    pub(crate) fn with_signature_admission_authority<T>(
        &mut self,
        ctx: &Ctx,
        def: &FnDef,
        action: impl FnOnce(&mut Self) -> ExecResult<T>,
    ) -> ExecResult<T> {
        let policies_before = self.push_callee_policies(ctx, def);
        let container_before = self.active_container.clone();
        for decorator in &def.decorators {
            if let Some(Value::Suite(suite)) =
                decorator.name.last().and_then(|name| ctx.env.get(name))
            {
                if suite.kw == SuiteKind::Container {
                    self.active_container = Some(suite.name.clone());
                }
            }
        }
        let (row, scopes) = self.frame_row(def);
        let rows_before = self.effect_stack.len();
        let scopes_before = self.effect_scope_stack.len();
        let taints_before = self.frame_taint.len();
        let result = (|| {
            self.check_effects(ctx, def)?;
            self.check_callee_effects(ctx, def, &row)?;
            self.effect_stack.push(row);
            self.effect_scope_stack.push(scopes);
            self.frame_taint
                .push(self.frame_taint.last().copied().unwrap_or(false));
            action(self)
        })();
        if self.frame_taint.len() > taints_before
            && self.frame_taint.last().copied().unwrap_or(false)
        {
            if taints_before > 0 {
                self.frame_taint[taints_before - 1] = true;
            }
        }
        self.frame_taint.truncate(taints_before);
        self.effect_stack.truncate(rows_before);
        self.effect_scope_stack.truncate(scopes_before);
        self.policies.truncate(policies_before);
        self.active_container = container_before;
        result
    }

    /// A decorated callable's contract scope, bound under its own policies
    /// (a parameter default evaluates on the callee's behalf).
    fn decorated_contract_context(&mut self, function: &FnVal, args: &[Value]) -> ExecResult<Ctx> {
        let parent = function
            .captured
            .clone()
            .unwrap_or_else(|| self.menv(&function.module));
        let ctx = Ctx {
            module: function.module.clone(),
            env: parent.child(),
        };
        let before = self.push_callee_policies(&ctx, &function.def);
        let bound = self
            .inject_trailing(&ctx, &function.def, args.to_vec(), Vec::new())
            .and_then(|(args, kwargs)| {
                self.bind_params(&ctx, &function.def.params, args, kwargs, &function.def.name)
            });
        self.policies.truncate(before);
        bound.map(|()| ctx)
    }

    fn enforce_decorated_preconditions(
        &mut self,
        function: &FnVal,
        args: &[Value],
    ) -> ExecResult<()> {
        let signature = callable_signature_preamble(&function.def.body);
        if self.contract_depth > 0
            || !signature
                .iter()
                .any(|statement| matches!(statement.kind, StmtKind::Require(_)))
        {
            return Ok(());
        }
        let ctx = self.decorated_contract_context(function, args)?;
        self.contract_depth += 1;
        let result = (|| {
            for statement in signature {
                if let StmtKind::Require(expr) = &statement.kind {
                    if !self.eval_truth(&ctx, expr)? {
                        return self.err_at(
                            &ctx,
                            expr.span,
                            "ContractViolation",
                            &format!("require failed in {}()", function.def.name),
                        );
                    }
                }
            }
            Ok(())
        })();
        self.contract_depth -= 1;
        result
    }

    fn enforce_decorated_postconditions(
        &mut self,
        function: &FnVal,
        args: &[Value],
        result: &Value,
    ) -> ExecResult<()> {
        let signature = callable_signature_preamble(&function.def.body);
        if self.contract_depth > 0
            || !signature
                .iter()
                .any(|statement| matches!(statement.kind, StmtKind::Ensure(_) | StmtKind::Check(_)))
        {
            return Ok(());
        }
        let ctx = self.decorated_contract_context(function, args)?;
        ctx.env.declare("result", result.clone());
        self.contract_depth += 1;
        let outcome = (|| {
            for statement in signature {
                if let StmtKind::Ensure(expr) = &statement.kind {
                    if crate::totality::is_total_claim(expr) {
                        self.totality_claim_guard(&ctx, expr.span)?;
                        continue;
                    }
                    if !self.eval_truth(&ctx, expr)? {
                        return self.err_at(
                            &ctx,
                            expr.span,
                            "ContractViolation",
                            &format!(
                                "decorated {}() public postcondition failed",
                                function.def.name
                            ),
                        );
                    }
                }
            }
            for statement in signature {
                if let StmtKind::Check(expr) = &statement.kind {
                    self.run_check(&ctx, expr)?;
                }
            }
            Ok(())
        })();
        self.contract_depth -= 1;
        outcome
    }

    /// Admit the complete public chain even when a wrapper returns a cache hit.
    /// Its policies remain live until the decorated call's owner exits;
    /// forwarding carries only the inner rows.
    fn admit_decorated_chain(
        &mut self,
        decorated: &DecoratedVal,
    ) -> ExecResult<(Vec<String>, Vec<(String, Vec<String>)>)> {
        let mut functions = Vec::new();
        decorated_functions(&decorated.decorator, &mut functions);
        let inner_start = functions.len();
        decorated_functions(&decorated.inner, &mut functions);
        for function in &functions {
            let ctx = Ctx {
                module: function.module.clone(),
                env: function
                    .captured
                    .clone()
                    .unwrap_or_else(|| self.menv(&function.module)),
            };
            self.policies.extend(function.policies.iter().cloned());
            self.push_callee_policies(&ctx, &function.def);
        }
        let mut forwarded = (Vec::new(), Vec::new());
        for (index, function) in functions.iter().enumerate() {
            let ctx = Ctx {
                module: function.module.clone(),
                env: function
                    .captured
                    .clone()
                    .unwrap_or_else(|| self.menv(&function.module)),
            };
            let (row, scopes) = self.frame_row(&function.def);
            self.check_effects(&ctx, &function.def)?;
            for caller in 0..self.effect_stack.len() {
                self.check_callee_effects_at(&ctx, &function.def, &row, caller)?;
            }
            if index >= inner_start {
                for path in row {
                    if !forwarded.0.contains(&path) {
                        forwarded.0.push(path);
                    }
                }
                for scope in scopes {
                    if !forwarded.1.contains(&scope) {
                        forwarded.1.push(scope);
                    }
                }
            }
        }
        Ok(forwarded)
    }
    pub fn call_value(
        &mut self,
        ctx: &Ctx,
        callee: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        // Calling a Python object handle (§5.44) — e.g. a bound method or class
        // — dispatches to the worker. The bridge owns the unconditional,
        // resource-aware effect check so every entry path shares one gate.
        if crate::pybridge::is_pyobj(callee) {
            return self.py_call_obj(ctx, callee, args, kwargs, span);
        }
        match callee {
            Value::Proceed(proceed) => {
                if !Rc::ptr_eq(&proceed.context, &self.effect_context) {
                    return self.err_at(
                        ctx,
                        span,
                        "Denied",
                        "decorator proceed belongs to another effect context",
                    );
                }
                let frame = match proceed.frame.get() {
                    // Wrapper defaults run before its row is pushed. They need
                    // no row substitution and retain the current caller bound.
                    ProceedFrame::Pending => {
                        return self.call_value(ctx, &proceed.inner, args, kwargs, span);
                    }
                    ProceedFrame::Active(frame)
                        if frame < self.effect_stack.len()
                            && frame < self.effect_scope_stack.len() =>
                    {
                        frame
                    }
                    _ => {
                        return self.err_at(ctx, span, "Denied", "decorator proceed is not active")
                    }
                };
                // Replace only this wrapper's row. A narrow intervening helper,
                // deferred task row, and every ambient policy still constrain it.
                proceed.frame.set(ProceedFrame::Suspended);
                {
                    let mut rows = proceed.rows.borrow_mut();
                    std::mem::swap(&mut self.effect_stack[frame], &mut rows.0);
                    std::mem::swap(&mut self.effect_scope_stack[frame], &mut rows.1);
                }
                let result = self.call_value(ctx, &proceed.inner, args, kwargs, span);
                {
                    let mut rows = proceed.rows.borrow_mut();
                    std::mem::swap(&mut self.effect_stack[frame], &mut rows.0);
                    std::mem::swap(&mut self.effect_scope_stack[frame], &mut rows.1);
                }
                proceed.frame.set(ProceedFrame::Active(frame));
                result
            }
            Value::Fn(f) => self.call_fn(&f.clone(), args, kwargs, Vec::new()),
            Value::Agent(agent) => self.call_agent_value(ctx, agent, args, kwargs, span),
            Value::Circuit(circuit) => self.call_circuit_value(ctx, circuit, args, kwargs, span),
            Value::Lambda(l) => {
                let scope = Ctx {
                    module: l.module.clone(),
                    env: l.env.child(),
                };
                for (i, p) in l.params.iter().enumerate() {
                    scope
                        .env
                        .declare(p, args.get(i).cloned().unwrap_or(Value::None));
                }
                // Closure authority pinning (§4.2): re-apply the policy meet captured
                // at creation so a lambda made under `with policy(...)` stays confined
                // when invoked elsewhere. Duplicated sealed root is harmless (meet).
                let before = self.policies.len();
                for pol in &l.policies {
                    self.policies.push(pol.clone());
                }
                self.task_owners.push(Vec::new());
                let result = self.eval(&scope, &l.body);
                let result = self.finish_task_owner(result);
                self.policies.truncate(before);
                result
            }
            Value::Builtin(name) => {
                let name = name.to_string();
                crate::prelude::call_builtin(self, ctx, &name, args, kwargs, span)
            }
            Value::Bound(b) => {
                let b = b.clone();
                self.call_bound(ctx, &b, args, kwargs, span)
            }
            Value::Type(t) => match &**t {
                TypeRef::Struct(name) => {
                    let name = name.clone();
                    self.construct_struct(ctx, &name, args, kwargs, span)
                }
                TypeRef::Enum(name) => self.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("enum {name} is not callable"),
                ),
            },
            Value::Suite(s) if s.kw == SuiteKind::Template => {
                let name = s.name.clone();
                self.eval_template(&name, args)
            }
            Value::Equation(def) => {
                let def = def.clone();
                if !kwargs.is_empty() {
                    return self.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!("equation {}() does not accept keyword arguments", def.name),
                    );
                }
                self.call_equation(&def, args, span)
            }
            // A user-decorated callable (§5.53): dispatch to
            // `decorator(inner, [args], *dec_args)`; the decorator calls
            // `call(inner, args)` to proceed down the chain. Keyword arguments are
            // normalized into positional order (against the wrapped function's
            // params) so the positional `(fn, args)` protocol forwards them.
            Value::Decorated(d) => {
                let d = d.clone();
                let signature = decorated_base_fn(&d.inner);
                let policies_before = self.policies.len();
                self.task_owners.push(Vec::new());
                let result = (|| {
                    let mut rows = self.admit_decorated_chain(&d)?;
                    let args = self.normalize_decorated_arguments(&d.inner, args, kwargs, ctx)?;
                    if let Some(function) = &signature {
                        self.enforce_decorated_preconditions(function, &args)?;
                    }
                    // A decorator may itself be decorated. Its surrounding
                    // wrappers forward this invocation's latent proceed row,
                    // but the decorator body still runs under its own row.
                    if let (Some(function), Some(Value::Proceed(incoming))) =
                        (&signature, args.first())
                    {
                        if Rc::ptr_eq(function, &incoming.owner)
                            && matches!(incoming.frame.get(), ProceedFrame::Pending)
                            && Rc::ptr_eq(&incoming.context, &self.effect_context)
                        {
                            let incoming_rows = incoming.rows.borrow();
                            for path in &incoming_rows.0 {
                                if !rows.0.contains(path) {
                                    rows.0.push(path.clone());
                                }
                            }
                            for scope in &incoming_rows.1 {
                                if !rows.1.contains(scope) {
                                    rows.1.push(scope.clone());
                                }
                            }
                        }
                    }
                    let mut dargs = Vec::with_capacity(2 + d.dec_args.len());
                    let owner = decorated_base_fn(&d.decorator).ok_or_else(|| {
                        Flow::Error(RtError::new(
                            "DecoratorError",
                            "decorator has no function body",
                        ))
                    })?;
                    let proceed = Rc::new(ProceedVal {
                        inner: d.inner.clone(),
                        owner,
                        context: self.effect_context.clone(),
                        frame: std::cell::Cell::new(ProceedFrame::Pending),
                        rows: std::cell::RefCell::new(rows),
                    });
                    dargs.push(Value::Proceed(proceed.clone()));
                    dargs.push(Value::list(args.clone()));
                    dargs.extend(d.dec_args.iter().cloned());
                    let result = self.call_value(ctx, &d.decorator, dargs, Vec::new(), span);
                    proceed.frame.set(ProceedFrame::Expired);
                    let result = result?;
                    let result = match signature
                        .as_ref()
                        .and_then(|function| function.def.ret.clone())
                    {
                        Some(ty) => {
                            self.coerce_runtime_annotation(result, &ty)
                                .map_err(|reason| {
                                    Flow::Error(RtError::new(
                                        crate::interop::annotation_error_kind(&reason),
                                        annotation_return_error("decorated call", &ty, reason),
                                    ))
                                })?
                        }
                        _ => result,
                    };
                    if let Some(function) = &signature {
                        self.enforce_decorated_postconditions(function, &args, &result)?;
                    }
                    Ok(result)
                })();
                let result = self.finish_task_owner(result);
                self.policies.truncate(policies_before);
                result
            }
            other => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("{} is not callable", other.type_name()),
            ),
        }
    }
    fn construct_enum_variant(
        &mut self,
        ctx: &Ctx,
        enum_name: &str,
        variant_name: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        let Some(info) = self.enums.get(enum_name) else {
            return self.err_at(ctx, span, "TypeError", &format!("unknown enum {enum_name}"));
        };
        let declaration = info.decl.clone();
        let module = info.module.clone();
        let Some(variant) = declaration
            .variants
            .iter()
            .find(|variant| variant.name == variant_name)
        else {
            return self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("enum {enum_name} has no variant '{variant_name}'"),
            );
        };
        let scope = Ctx {
            module: module.clone(),
            env: self.menv(&module).child(),
        };
        let qualified = format!("{enum_name}.{variant_name}");
        self.bind_params(&scope, &variant.params, args, kwargs, &qualified)?;
        let payload = variant
            .params
            .iter()
            .map(|parameter| scope.env.get(&parameter.name).unwrap_or(Value::None))
            .collect();
        Ok(Value::enum_val(enum_name, variant_name, payload))
    }

    /// Observe every user function inside a durable circuit, then delegate to
    /// the ordinary call implementation through one exit path so failures close
    /// their typed span in stack order.
    pub fn call_fn(
        &mut self,
        fnval: &FnVal,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        extra: Vec<(String, Value)>,
    ) -> ExecResult<Value> {
        let node_kind = crate::observation::function_node_kind(&fnval.def);
        let observation = self.begin_operation_observation(
            &fnval.module,
            fnval.def.span,
            node_kind,
            &fnval.def.name,
            &args,
            &kwargs,
        )?;
        // `provide … lifetime singleton` (§5.15): the first call's result is
        // the run's one instance; a later call must ask for the same thing.
        let singleton = format!("{}::{}", fnval.module, fnval.def.name);
        let singleton = (fnval.captured.is_none() && self.singletons.contains_key(&singleton))
            .then_some(singleton);
        if let Some(key) = &singleton {
            if let Some(Some((first_args, first_kwargs, value))) = self.singletons.get(key) {
                let same = first_args.len() == args.len()
                    && first_args.iter().zip(&args).all(|(a, b)| a.eq_val(b))
                    && first_kwargs.len() == kwargs.len()
                    && first_kwargs
                        .iter()
                        .zip(&kwargs)
                        .all(|((ka, a), (kb, b))| ka == kb && a.eq_val(b));
                let value = value.clone();
                self.finish_operation_observation(observation, None)?;
                if !same {
                    return Err(Flow::Error(RtError::new(
                        "SingletonConflict",
                        format!(
                            "provider {}() is `lifetime singleton` and was first called with different arguments; a singleton has one instance per run",
                            fnval.def.name
                        ),
                    )));
                }
                return Ok(value);
            }
        }
        let first_call = singleton.as_ref().map(|_| (args.clone(), kwargs.clone()));
        let result = self.call_fn_inner(fnval, args, kwargs, extra);
        if let (Some(key), Some((args, kwargs)), Ok(value)) = (&singleton, first_call, &result) {
            self.singletons
                .insert(key.clone(), Some((args, kwargs, value.clone())));
        }
        let failure = match &result {
            Err(Flow::Error(error)) => Some(format!("{}: {}", error.kind(), error.message())),
            Err(_) => Some("non-local control flow escaped a function call".to_string()),
            Ok(_) => None,
        };
        self.finish_operation_observation(observation, failure.as_deref())?;
        result
    }

    /// Full function call: params, decorators (policy push / container),
    /// effect-row check, contract handling, simulate/extern dispatch.
    fn call_fn_inner(
        &mut self,
        fnval: &FnVal,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        extra: Vec<(String, Value)>,
    ) -> ExecResult<Value> {
        self.depth += 1;
        if self.depth > 200 {
            self.depth -= 1;
            return Err(Flow::Error(RtError::new(
                "RuntimeError",
                "call depth limit exceeded",
            )));
        }
        let def = fnval.def.clone();
        let module = fnval.module.clone();
        // A nested def (closure) resolves names against its captured scope; a
        // top-level fn against the bare module scope (§5.29).
        let parent = match &fnval.captured {
            Some(env) => env.clone(),
            None => self.menv(&module),
        };
        let ctx = Ctx {
            module: module.clone(),
            env: parent.child(),
        };
        for (k, v) in extra {
            ctx.env.declare(&k, v);
        }
        // Module attachment (`policy attach P`), then decorators: policies +
        // containers. Pushed BEFORE parameter binding: a parameter default and
        // an `@inject`ed component are evaluated on this call's behalf, so
        // they run under the callee's policies, never around them.
        let policies_before = self.policies.len();
        self.policies.extend(fnval.policies.iter().cloned());
        self.push_callee_policies(&ctx, &def);
        let container_before = self.active_container.clone();
        for dec in &def.decorators {
            if let Some(Value::Suite(s)) = dec.name.last().and_then(|name| ctx.env.get(name)) {
                if s.kw == SuiteKind::Container {
                    self.active_container = Some(s.name.clone());
                }
            }
        }
        // Parameter binding: positional, then kwargs, then defaults.
        // Native @inject (§5.53): supply each managed singleton the caller omitted
        // as a keyword arg (by parameter name), robust across positional/keyword
        // call styles; an explicit argument overrides it.
        self.task_owners.push(Vec::new());
        // Mint from the value selected by the shared parameter binder, before
        // subsequent defaults execute. Raw args alone miss keyword/variadic
        // binding and can outlive the invocation that actually consumes them.
        let mut proceed = None;
        let bound = self
            .inject_trailing(&ctx, &def, args, kwargs)
            .and_then(|(args, kwargs)| {
                self.bind_params_inner(
                    &ctx,
                    &def.params,
                    args,
                    kwargs,
                    &def.name,
                    Some((fnval, &mut proceed)),
                )
            });
        if let Err(e) = bound {
            let result = self.finish_task_owner(Err(e));
            if let Some(proceed) = &proceed {
                proceed.frame.set(ProceedFrame::Expired);
            }
            self.policies.truncate(policies_before);
            self.active_container = container_before;
            self.depth -= 1;
            return result;
        }
        // Debugger call frame (§5.48): pushed after binding so params show as
        // locals; popped on every exit below.
        let dbg_frame = self.dbg.is_some();
        if dbg_frame {
            self.dbg_push(&def.name, &module, &ctx.env);
        }
        let (row, scopes) = self.frame_row(&def);
        let admission = self
            .instantiate_active_args()
            .and_then(|()| self.check_effects(&ctx, &def))
            .and_then(|()| self.check_callee_effects(&ctx, &def, &row));
        let result = match admission {
            Ok(()) => {
                if let Some(proceed) = &proceed {
                    proceed
                        .frame
                        .set(ProceedFrame::Active(self.effect_stack.len()));
                }
                self.effect_stack.push(row);
                self.effect_scope_stack.push(scopes);
                self.frame_taint
                    .push(self.frame_taint.last().copied().unwrap_or(false));
                let result = self.call_fn_body(&ctx, &def);
                let result = self.finish_task_owner(result);
                let child_taint = self.frame_taint.pop().unwrap_or(false);
                if child_taint {
                    if let Some(parent_taint) = self.frame_taint.last_mut() {
                        *parent_taint = true;
                    }
                }
                self.effect_stack.pop();
                self.effect_scope_stack.pop();
                match result {
                    Err(Flow::Propagate(value)) => Ok(value),
                    other => other,
                }
            }
            Err(error) => self.finish_task_owner(Err(error)),
        };
        if let Some(proceed) = proceed {
            proceed.frame.set(ProceedFrame::Expired);
        }
        self.policies.truncate(policies_before);
        self.active_container = container_before;
        if dbg_frame {
            self.dbg_pop();
        }
        self.depth -= 1;
        match result {
            Err(Flow::Error(mut err)) => {
                err.trace.push(def.name.clone());
                Err(Flow::Error(err))
            }
            Ok(v) => {
                let v = match def.ret.as_ref() {
                    Some(ty) => match self.coerce_runtime_annotation(v, ty) {
                        Ok(value) => value,
                        Err(reason) => {
                            let error = self.err_at(
                                &ctx,
                                def.span,
                                crate::interop::annotation_error_kind(&reason),
                                &annotation_return_error(&format!("{}()", def.name), ty, reason),
                            );
                            return match error {
                                Err(Flow::Error(mut error)) => {
                                    error.trace.push(def.name.clone());
                                    Err(Flow::Error(error))
                                }
                                other => other,
                            };
                        }
                    },
                    _ => v,
                };
                // Feed the output distribution to any monitors on this function
                // (§5.9): a drift crossing runs its `on drifted:` block.
                if self
                    .monitors
                    .get(&module)
                    .is_some_and(|targets| targets.contains_key(&def.span.start))
                {
                    let before = self.policies.len();
                    self.policies.extend(fnval.policies.iter().cloned());
                    self.push_callee_policies(&ctx, &def);
                    let monitored = self.run_monitors(&def.name, def.span.start, &v, &ctx);
                    self.policies.truncate(before);
                    monitored?;
                }
                Ok(v)
            }
            other => other,
        }
    }

    /// Invoke a capability provider (`@provides`) under its OWN declared effect
    /// row. A provider is a capability implementation the runtime calls, so its
    /// effects are NOT contained by the immediate caller (a `@provides("embed")`
    /// may use `proc.run` even when the caller only holds `model.embed`, and a
    /// `@provides("generate")` may read env / call the model). We push the
    /// provider's own row as the active frame so `call_fn`'s caller-containment
    /// check trivially passes, while the provider's own `check_effects` and every
    /// per-op check still enforce (and journal) exactly that row.
    pub(crate) fn call_provider_fn(
        &mut self,
        fnval: &FnVal,
        args: Vec<Value>,
    ) -> ExecResult<Value> {
        let parent_rows =
            std::mem::replace(&mut self.effect_stack, vec![effect_row_paths(&fnval.def)]);
        let parent_scopes = std::mem::replace(
            &mut self.effect_scope_stack,
            vec![effect_row_scopes(&fnval.def)],
        );
        let parent_context = std::mem::replace(&mut self.effect_context, Rc::new(()));
        let result = self.call_fn(fnval, args, Vec::new(), Vec::new());
        self.effect_stack = parent_rows;
        self.effect_scope_stack = parent_scopes;
        self.effect_context = parent_context;
        result
    }

    /// Native `@inject` (§5.53) uses the same managed dependency resolution as
    /// `inject Type` and component fields, including providers and singleton
    /// identity. Missing trailing parameters are supplied as keyword arguments;
    /// explicit arguments override injection. `ctx` is the callee's defining
    /// scope and its policy/container aspects are already active.
    pub(crate) fn inject_trailing(
        &mut self,
        ctx: &Ctx,
        def: &FnDef,
        args: Vec<Value>,
        mut kwargs: Vec<(String, Value)>,
    ) -> ExecResult<(Vec<Value>, Vec<(String, Value)>)> {
        if def.decorators.is_empty() {
            return Ok((args, kwargs));
        }
        let targets = match crate::decorator::inject_targets(def) {
            Ok(t) => t,
            Err(e) => return self.err_at(ctx, def.span, "InjectError", &e),
        };
        // Supply each injected param the caller did NOT provide (positionally or
        // by keyword) as a keyword arg keyed by parameter name. An explicit
        // argument (either style) overrides the managed singleton.
        for (idx, tyname) in &targets {
            let pname = &def.params[*idx].name;
            if *idx < args.len() || kwargs.iter().any(|(k, _)| k == pname) {
                continue;
            }
            let inst = self.di_resolve(ctx, tyname, None, def.span)?;
            kwargs.push((pname.clone(), inst));
        }
        Ok((args, kwargs))
    }

    /// Only a pending template owned by this exact wrapper can mint an
    /// invocation lifetime. Expired instances are never templates again.
    fn bind_proceed_value(&self, value: &mut Value, owner: &FnVal) -> Option<Rc<ProceedVal>> {
        let Value::Proceed(template) = value else {
            return None;
        };
        if !std::ptr::eq(owner, template.owner.as_ref())
            || !matches!(template.frame.get(), ProceedFrame::Pending)
            || !Rc::ptr_eq(&template.context, &self.effect_context)
        {
            return None;
        }
        let instance = Rc::new(ProceedVal {
            inner: template.inner.clone(),
            owner: template.owner.clone(),
            context: template.context.clone(),
            frame: std::cell::Cell::new(ProceedFrame::Pending),
            rows: std::cell::RefCell::new(template.rows.borrow().clone()),
        });
        *value = Value::Proceed(instance.clone());
        Some(instance)
    }

    pub(crate) fn bind_params(
        &mut self,
        ctx: &Ctx,
        params: &[Param],
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        fname: &str,
    ) -> ExecResult<()> {
        self.bind_params_inner(ctx, params, args, kwargs, fname, None)
    }

    fn bind_params_inner(
        &mut self,
        ctx: &Ctx,
        params: &[Param],
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        fname: &str,
        mut proceed: Option<(&FnVal, &mut Option<Rc<ProceedVal>>)>,
    ) -> ExecResult<()> {
        // Names consumed by keyword so `**kwargs` collects only the surplus.
        let named: std::collections::BTreeSet<&str> = params
            .iter()
            .filter(|p| p.kind == ParamKind::Normal)
            .map(|p| p.name.as_str())
            .collect();
        let normal = params
            .iter()
            .filter(|param| param.kind == ParamKind::Normal)
            .collect::<Vec<_>>();
        let has_varargs = params.iter().any(|param| param.kind == ParamKind::VarArgs);
        let has_kwargs = params.iter().any(|param| param.kind == ParamKind::KwArgs);
        let error_span = params.first().map_or_else(Span::dummy, |param| param.span);
        if !has_varargs && args.len() > normal.len() {
            return self.err_at(
                ctx,
                error_span,
                "TypeError",
                &format!(
                    "{fname}() takes at most {} positional arguments but {} were given",
                    normal.len(),
                    args.len()
                ),
            );
        }
        let mut seen_keywords = std::collections::BTreeSet::new();
        for (name, _) in &kwargs {
            if !seen_keywords.insert(name.as_str()) {
                return self.err_at(
                    ctx,
                    error_span,
                    "TypeError",
                    &format!("{fname}() received keyword '{name}' more than once"),
                );
            }
            if !has_kwargs && !named.contains(name.as_str()) {
                return self.err_at(
                    ctx,
                    error_span,
                    "TypeError",
                    &format!("{fname}() got an unexpected keyword argument '{name}'"),
                );
            }
        }
        for param in normal.iter().take(args.len()) {
            if kwargs.iter().any(|(name, _)| name == &param.name) {
                return self.err_at(
                    ctx,
                    param.span,
                    "TypeError",
                    &format!(
                        "{fname}() got multiple values for argument '{}'",
                        param.name
                    ),
                );
            }
        }
        let mut args = args.into_iter();
        for p in params {
            match p.kind {
                ParamKind::VarArgs => {
                    // Collect all remaining positional arguments into a tuple.
                    let mut rest: Vec<Value> = args.by_ref().collect();
                    if let Some((owner, instance)) = proceed.take() {
                        *instance = rest
                            .first_mut()
                            .and_then(|value| self.bind_proceed_value(value, owner));
                    }
                    ctx.env.declare(&p.name, Value::tuple(rest));
                    continue;
                }
                ParamKind::KwArgs => {
                    // Collect keyword args not matched by a named parameter.
                    let mut map = BTreeMap::new();
                    for (k, v) in &kwargs {
                        if !named.contains(k.as_str()) {
                            map.insert(k.clone(), v.clone());
                        }
                    }
                    ctx.env.declare(&p.name, Value::dict(map));
                    continue;
                }
                ParamKind::Normal => {}
            }
            let mut v = args.next();
            if v.is_none() {
                v = kwargs
                    .iter()
                    .find(|(k, _)| k == &p.name)
                    .map(|(_, v)| v.clone());
            }
            let mut v = match (v, &p.default) {
                (Some(v), _) => v,
                (None, Some(d)) => self.eval(ctx, d)?,
                (None, None) => {
                    return self.err_at(
                        ctx,
                        p.span,
                        "TypeError",
                        &format!("missing argument '{}' for {fname}()", p.name),
                    )
                }
            };
            if let Some((owner, instance)) = proceed.take() {
                *instance = self.bind_proceed_value(&mut v, owner);
            }
            // Config/args suite handles passed as values materialize to their
            // instances (container binds pass `LedgerConfig` by name).
            let v = self.materialize_suite(v)?;
            let v = match p.ty.as_ref() {
                Some(ty) => match self.coerce_runtime_annotation(v, ty) {
                    Ok(value) => value,
                    Err(reason) => {
                        return self.err_at(
                            ctx,
                            p.span,
                            crate::interop::annotation_error_kind(&reason),
                            &annotation_arg_error(&p.name, fname, ty, reason),
                        )
                    }
                },
                None => v,
            };
            ctx.env.declare(&p.name, v);
        }
        Ok(())
    }

    /// Call a struct/impl instance method with the receiver's fields in scope.
    /// If the method declares a leading `self` parameter it is bound from the
    /// receiver; otherwise `self` is injected as an extra (component style).
    /// If a struct/enum/component method carries user-defined decorators (§5.53),
    /// run it through the wrapper path: bind `self` + fields in a captured scope,
    /// strip `self` from the inner signature, and dispatch through the decorators
    /// with the explicit args (keeping the decorators so aspect ones still apply).
    /// Returns `None` when there is no user decorator (the caller runs normally).
    fn maybe_call_decorated_method(
        &mut self,
        recv: &Value,
        def: &Rc<FnDef>,
        module: &str,
        args: &[Value],
        kwargs: &[(String, Value)],
    ) -> Option<ExecResult<Value>> {
        if def.decorators.is_empty() {
            return None;
        }
        let mctx = self.ctx(module);
        let cap = self.menv(module).child();
        if let Value::Struct(s) = recv {
            for (k, v) in s.fields.borrow().iter() {
                cap.declare(k, v.clone());
            }
        }
        cap.declare("self", recv.clone());
        let has_self = def.params.first().map_or(false, |p| p.name == "self");
        let mut inner_def = (**def).clone();
        if has_self {
            inner_def.params.remove(0);
        }
        let inner = Value::Fn(Rc::new(FnVal {
            def: Rc::new(inner_def),
            module: module.to_string(),
            captured: Some(cap),
            policies: self.policies.clone(),
        }));
        let decorated = match self.build_decorated(inner, &def.decorators, &mctx) {
            Ok(value) => value,
            Err(error) => return Some(Err(error)),
        };
        if !matches!(decorated, Value::Decorated(_)) {
            return None;
        }
        let span = def.span;
        Some(self.call_value(&mctx, &decorated, args.to_vec(), kwargs.to_vec(), span))
    }

    pub(crate) fn call_instance(
        &mut self,
        recv: Value,
        def: Rc<FnDef>,
        module: String,
        mut args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> ExecResult<Value> {
        // User-defined decorators on a method (§5.53) take the wrapper path.
        if let Some(r) = self.maybe_call_decorated_method(&recv, &def, &module, &args, &kwargs) {
            return r;
        }
        let has_self = def.params.first().map_or(false, |p| p.name == "self");
        let mut extra: Vec<(String, Value)> = if let Value::Struct(s) = &recv {
            s.fields
                .borrow()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        } else {
            Vec::new()
        };
        if has_self {
            args.insert(0, recv);
        } else {
            extra.push(("self".to_string(), recv));
        }
        let fnval = FnVal {
            def,
            module,
            captured: None,
            policies: Vec::new(),
        };
        self.call_fn(&fnval, args, kwargs, extra)
    }

    pub fn materialize_suite(&mut self, v: Value) -> ExecResult<Value> {
        if let Value::Suite(s) = &v {
            if matches!(s.kw, SuiteKind::Config | SuiteKind::Args) {
                let name = s.name.clone();
                return self.suite_instance(&name);
            }
        }
        Ok(v)
    }

    pub(crate) fn coerce_runtime_annotation(
        &self,
        value: Value,
        ty: &Type,
    ) -> Result<Value, String> {
        if self.should_coerce_runtime_annotation(ty) {
            self.coerce_to_type(value, ty)
        } else {
            Ok(value)
        }
    }

    pub(crate) fn coerce_binding_annotation(
        &self,
        value: Value,
        annotation: &Type,
    ) -> ExecResult<Value> {
        self.coerce_runtime_annotation(value, annotation)
            .map_err(|reason| {
                Flow::Error(RtError::new(
                    "TypeError",
                    format!(
                        "annotated binding expects `{}`: {reason}",
                        annotation.canonical()
                    ),
                ))
            })
    }

    fn should_coerce_runtime_annotation(&self, ty: &Type) -> bool {
        match &ty.kind {
            TypeKind::Tuple(types) => {
                !types.is_empty()
                    && types
                        .iter()
                        .all(|element_type| self.annotation_codec_supported(element_type))
            }
            TypeKind::Union(types) => {
                !types.is_empty()
                    && types
                        .iter()
                        .all(|element_type| self.annotation_codec_supported(element_type))
            }
            TypeKind::None => true,
            TypeKind::Fn { .. } => false,
            TypeKind::Named { path, args } => {
                let name = path.last().map(String::as_str).unwrap_or_default();
                is_exact_rational_annotation(ty)
                    || matches!(
                        name,
                        "int"
                            | "Int"
                            | "ZZ"
                            | "i64"
                            | "i32"
                            | "u64"
                            | "u32"
                            | "i16"
                            | "u16"
                            | "i8"
                            | "u8"
                            | "f32"
                            | "f64"
                            | "float"
                            | "bool"
                            | "str"
                            | "String"
                            | "bytes"
                    )
                    || matches!(
                        name,
                        "complex"
                            | "Complex"
                            | "interval"
                            | "Interval"
                            | "quaternion"
                            | "Quaternion"
                            | "modint"
                            | "ModInt"
                            | "quantity"
                            | "Quantity"
                            | "duration"
                            | "decimal"
                            | "Decimal"
                            | "FiniteSet"
                            | "Truth"
                    )
                    || name == "Signal"
                        && args.len() == 1
                        && self.annotation_codec_supported(&args[0])
                    || name == "Result"
                        && (args.len() != 2
                            || args
                                .iter()
                                .all(|payload| self.annotation_codec_supported(payload)))
                    || matches!(name, "dict" | "Dict" | "Map")
                        && args.len() == 2
                        && args
                            .iter()
                            .all(|element_type| self.annotation_codec_supported(element_type))
                    || matches!(
                        name,
                        "list" | "List" | "set" | "Set" | "tuple" | "Tuple" | "Option"
                    ) && !args.is_empty()
                        && args
                            .iter()
                            .all(|element_type| self.annotation_codec_supported(element_type))
                    || self
                        .structs
                        .get(name)
                        .is_some_and(|_| args.iter().all(|ty| self.annotation_codec_supported(ty)))
                    || self
                        .enums
                        .get(name)
                        .is_some_and(|_| args.iter().all(|ty| self.annotation_codec_supported(ty)))
            }
        }
    }

    fn annotation_codec_supported(&self, ty: &Type) -> bool {
        match &ty.kind {
            TypeKind::Tuple(types) => types
                .iter()
                .all(|element_type| self.annotation_codec_supported(element_type)),
            TypeKind::Union(types) => {
                !types.is_empty()
                    && types
                        .iter()
                        .all(|element_type| self.annotation_codec_supported(element_type))
            }
            TypeKind::None => true,
            TypeKind::Fn { .. } => false,
            TypeKind::Named { path, args } => {
                let name = path.last().map(String::as_str).unwrap_or_default();
                is_exact_rational_annotation(ty)
                    || matches!(
                        name,
                        "any"
                            | "Any"
                            | "None"
                            | "none"
                            | "int"
                            | "Int"
                            | "ZZ"
                            | "i64"
                            | "i32"
                            | "u64"
                            | "u32"
                            | "i16"
                            | "u16"
                            | "i8"
                            | "u8"
                            | "f32"
                            | "f64"
                            | "float"
                            | "Tensor"
                            | "tensor"
                            | "complex"
                            | "Complex"
                            | "interval"
                            | "Interval"
                            | "quaternion"
                            | "Quaternion"
                            | "modint"
                            | "ModInt"
                            | "quantity"
                            | "Quantity"
                            | "duration"
                            | "decimal"
                            | "Decimal"
                            | "FiniteSet"
                            | "Truth"
                            | "bool"
                            | "str"
                            | "String"
                            | "bytes"
                    )
                    || name == "Signal"
                        && args.len() == 1
                        && self.annotation_codec_supported(&args[0])
                    || matches!(name, "dict" | "Dict" | "Map")
                        && matches!(args.len(), 0 | 2)
                        && args
                            .iter()
                            .all(|element_type| self.annotation_codec_supported(element_type))
                    || matches!(name, "list" | "List" | "set" | "Set" | "tuple" | "Tuple")
                        && args
                            .iter()
                            .all(|element_type| self.annotation_codec_supported(element_type))
                    || name == "Option"
                        && args.len() == 1
                        && self.annotation_codec_supported(&args[0])
                    || name == "Result"
                        && (args.len() != 2
                            || args
                                .iter()
                                .all(|payload| self.annotation_codec_supported(payload)))
                    || (self.structs.contains_key(name) || self.enums.contains_key(name))
                        && args
                            .iter()
                            .all(|argument| self.annotation_codec_supported(argument))
            }
        }
    }

    fn call_fn_body(&mut self, ctx: &Ctx, def: &Rc<FnDef>) -> ExecResult<Value> {
        let model_backed = def.simulate || def.by.is_some();
        let bridge_exposed = self
            .bridge_target_for(&ctx.module, &def.name, def.span)
            .is_some();
        if def.from.is_some() && bridge_exposed {
            return self.err_at(
                ctx,
                def.span,
                "DefinitionError",
                &format!(
                    "{}() declares conflicting foreign implementations",
                    def.name
                ),
            );
        }
        let foreign = def.from.is_some() || bridge_exposed;
        if model_backed && foreign {
            return self.err_at(
                ctx,
                def.span,
                "DefinitionError",
                &format!(
                    "{}() declares conflicting model-backed and foreign implementations",
                    def.name
                ),
            );
        }
        let coverage_key = Rc::as_ptr(def) as usize;
        if model_backed {
            self.execution_counters.record(
                coverage_key,
                &ctx.module,
                &def.name,
                crate::bytecode::ExecutionEngine::Model,
                None,
            );
            return engine::simulate_call(self, ctx, def);
        }
        // Foreign boundaries dispatch by declaration identity, never by body
        // shape: an invalid executable body must not become a Sema fallback for
        // a ported or bridge-exposed declaration.
        if foreign {
            self.execution_counters.record(
                coverage_key,
                &ctx.module,
                &def.name,
                crate::bytecode::ExecutionEngine::Foreign,
                None,
            );
            return self.call_extern(ctx, def);
        }
        // Params are already bound in ctx.env; run_chunk seeds slots from them.
        if self.use_vm {
            match self.get_or_compile(&ctx.module, def) {
                crate::bytecode::CachedChunk::Bytecode(chunk) => {
                    self.execution_counters.record(
                        coverage_key,
                        &ctx.module,
                        &def.name,
                        crate::bytecode::ExecutionEngine::Bytecode,
                        None,
                    );
                    return self.run_chunk(ctx, &chunk, def.span);
                }
                crate::bytecode::CachedChunk::InterpreterOnly(reason) => {
                    self.execution_counters.record(
                        coverage_key,
                        &ctx.module,
                        &def.name,
                        crate::bytecode::ExecutionEngine::TreeWalker,
                        Some(reason),
                    );
                }
            }
        } else {
            self.execution_counters.record(
                coverage_key,
                &ctx.module,
                &def.name,
                crate::bytecode::ExecutionEngine::TreeWalker,
                None,
            );
        }
        if def.stream {
            ctx.env.declare("__yields", Value::list(Vec::new()));
        }
        // Contracts are enforced only at the outermost level: a function called
        // *during* a contract's evaluation runs its body but skips its own
        // require/ensure/check, so a self-referential property (`ensure f(x) ==
        // f(y)`) neither recurses nor re-checks (§5.7).
        let enforce_contracts = self.contract_depth == 0;
        let signature = callable_signature_preamble(&def.body);
        let deferred_ensures = enforce_contracts
            .then(|| {
                signature
                    .iter()
                    .filter_map(|statement| match &statement.kind {
                        StmtKind::Ensure(expr) => Some(expr.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let deferred_checks = enforce_contracts
            .then(|| {
                signature
                    .iter()
                    .filter_map(|statement| match &statement.kind {
                        StmtKind::Check(expr) => Some(expr.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if enforce_contracts {
            for statement in signature {
                if matches!(statement.kind, StmtKind::Require(_)) {
                    self.exec_stmt(ctx, statement)?;
                }
            }
        }
        let mut flow_result = Value::None;
        let mut returned = false;
        let mut propagated = false;
        for (index, stmt) in def.body.iter().enumerate() {
            if index < signature.len()
                && matches!(
                    stmt.kind,
                    StmtKind::Require(_) | StmtKind::Ensure(_) | StmtKind::Check(_)
                )
            {
                continue;
            }
            match self.exec_stmt(ctx, stmt) {
                Ok(()) => {}
                Err(Flow::Return(v)) => {
                    flow_result = v;
                    returned = true;
                    break;
                }
                Err(Flow::Propagate(v)) => {
                    flow_result = v;
                    returned = true;
                    propagated = true;
                    break;
                }
                Err(other) => return Err(other),
            }
        }
        if def.stream && !returned {
            if let Some(y) = ctx.env.get("__yields") {
                flow_result = y;
            }
        }
        // Postconditions observe the declared return domain for annotations the
        // runtime can enforce structurally.
        if let Some(ty) = def.ret.as_ref() {
            // A `?` propagates by handing the `Err` back as the function result. When the declared
            // return type cannot hold it, the coercion below would see only a shape mismatch and
            // report "expected T, got Result" — discarding the fs/io/contract error that actually
            // stopped the function, which is the one thing the caller needs. Surface that cause.
            // Only propagation qualifies: `return some_err_value` is a value the function meant to
            // produce (`-> any` returning a typed error is a supported idiom), not a failure.
            if propagated {
                if let Some(error) = propagated_err_out_of_band(&flow_result, ty, &def.name) {
                    return Err(Flow::Error(error));
                }
            }
            flow_result = match self.coerce_runtime_annotation(flow_result, ty) {
                Ok(value) => value,
                Err(reason) => {
                    return self.err_at(
                        ctx,
                        def.span,
                        crate::interop::annotation_error_kind(&reason),
                        &annotation_return_error(&format!("{}()", def.name), ty, reason),
                    )
                }
            };
        }
        ctx.env.declare("result", flow_result.clone());
        self.contract_depth += 1;
        let ensure_result = (|| {
            for e in &deferred_ensures {
                if crate::totality::is_total_claim(e) {
                    // Verified statically at load (§3.6); never evaluated.
                    self.totality_claim_guard(ctx, e.span)?;
                    continue;
                }
                if !self.eval_truth(ctx, e)? {
                    return self.err_at(
                        ctx,
                        e.span,
                        "ContractViolation",
                        &format!(
                            "ensure failed in {}(): {}",
                            def.name,
                            self.span_text(&ctx.module, e.span)
                        ),
                    );
                }
            }
            for e in &deferred_checks {
                self.run_check(ctx, e)?;
            }
            Ok(())
        })();
        self.contract_depth -= 1;
        ensure_result?;
        if propagated {
            Err(Flow::Propagate(flow_result))
        } else {
            Ok(flow_result)
        }
    }

    /// Ported defs and bridge-exposed defs: contract-only bodies dispatched to
    /// the native registry, with require/ensure enforced on the boundary.
    fn call_extern(&mut self, ctx: &Ctx, def: &Rc<FnDef>) -> ExecResult<Value> {
        let signature = callable_signature_preamble(&def.body);
        let tail = &def.body[signature.len()..];
        if !tail.is_empty() && !is_lone_pass_callable_placeholder(&def.body) {
            let kind = if def.from.is_some() {
                "ported"
            } else {
                "bridge"
            };
            return self.err_at(
                ctx,
                tail[0].span,
                "DefinitionError",
                &format!(
                    "{kind} {}() has an executable or unrecognized body statement; {kind} bodies are declarative",
                    def.name
                ),
            );
        }
        let enforce_contracts = self.contract_depth == 0;
        if enforce_contracts {
            self.contract_depth += 1;
            let preconditions = (|| {
                for stmt in signature {
                    if let StmtKind::Require(e) = &stmt.kind {
                        if !self.eval_truth(ctx, e)? {
                            return self.err_at(
                                ctx,
                                e.span,
                                "ContractViolation",
                                &format!("require failed in {}()", def.name),
                            );
                        }
                    }
                }
                Ok(())
            })();
            self.contract_depth -= 1;
            preconditions?;
        }
        let params: Vec<Value> = def
            .params
            .iter()
            .map(|p| ctx.env.get(&p.name).unwrap_or(Value::None))
            .collect();
        let result = crate::native::call_native(self, ctx, &def.name, &params, def)?;
        ctx.env.declare("result", result.clone());
        if enforce_contracts {
            self.contract_depth += 1;
            let postconditions = (|| {
                for stmt in signature {
                    match &stmt.kind {
                        StmtKind::Ensure(e) if crate::totality::is_total_claim(e) => {
                            self.totality_claim_guard(ctx, e.span)?;
                        }
                        StmtKind::Ensure(e) => {
                            if !self.eval_truth(ctx, e)? {
                                return self.err_at(
                                    ctx,
                                    e.span,
                                    "ContractViolation",
                                    &format!(
                                        "extern ensure failed in {}(): {}",
                                        def.name,
                                        self.span_text(&ctx.module, e.span)
                                    ),
                                );
                            }
                        }
                        StmtKind::Check(e) => self.run_check(ctx, e)?,
                        _ => {}
                    }
                }
                Ok(())
            })();
            self.contract_depth -= 1;
            postconditions?;
        }
        Ok(result)
    }

    pub fn call_operator(&mut self, idx: usize, l: Value, r: Value) -> ExecResult<Value> {
        let function = Rc::clone(&self.operators[idx].function);
        self.call_fn(&function, vec![l, r], Vec::new(), Vec::new())
    }

    pub(crate) fn call_bound(
        &mut self,
        ctx: &Ctx,
        b: &Rc<BoundVal>,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        let recv = &b.recv;
        let m = b.method.as_str();
        let receiver = match recv {
            Value::Str(_) => Some("str"),
            Value::List(_) => Some("list"),
            Value::Dict(_) => Some("dict"),
            Value::Bytes(_) => Some("bytes"),
            Value::Task(_) => Some("Task"),
            Value::Code(_) => Some("Code"),
            Value::Model(_) => Some("Model"),
            Value::Tensor(_) => Some("Tensor"),
            Value::Struct(value) if value.ty == "Signal" => Some("Signal"),
            Value::Domain(value) if crate::domains::is_quantity_val(value) => Some("Quantity"),
            Value::Type(value) if matches!(&**value, TypeRef::Struct(_)) && m == "parse" => {
                Some("StructType")
            }
            _ => None,
        };
        if let Some(row) =
            receiver.and_then(|receiver| crate::native_registry::receiver_member(receiver, m))
        {
            if let Err(message) =
                row.validate_arguments(args.len(), kwargs.iter().map(|(name, _)| name.as_str()))
            {
                return self.err_at(ctx, span, "TypeError", &message);
            }
        }
        match recv {
            Value::Physics(handle) => {
                let handle = handle.clone();
                self.physics_method(ctx, &handle, m, args, kwargs, span)
            }
            Value::Domain(quantity)
                if m == "to_celsius" && crate::domains::is_quantity_val(quantity) =>
            {
                if !args.is_empty() || !kwargs.is_empty() {
                    return self.err_at(
                        ctx,
                        span,
                        "TypeError",
                        "Quantity.to_celsius takes no arguments",
                    );
                }
                match crate::domains::quantity_to_celsius(recv) {
                    Ok(value) => Ok(value),
                    Err(error) => self.err_at(ctx, span, error.kind, &error.message),
                }
            }
            Value::Domain(quantity)
                if matches!(m, "to" | "value_in") && crate::domains::is_quantity_val(quantity) =>
            {
                let [Value::Str(unit)] = args.as_slice() else {
                    return self.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!("Quantity.{m} expects one unit name, e.g. q.{m}(\"ms\")"),
                    );
                };
                if !kwargs.is_empty() {
                    return self.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!("Quantity.{m} takes no keyword arguments"),
                    );
                }
                let converted = if m == "to" {
                    crate::domains::convert_quantity(recv, unit)
                } else {
                    crate::domains::quantity_value_in(recv, unit)
                };
                match converted {
                    Ok(value) => Ok(value),
                    Err(error) => self.err_at(ctx, span, error.kind, &error.message),
                }
            }
            Value::Struct(signal) if signal.ty == "Signal" => {
                if m != "wait" {
                    return self.err_at(
                        ctx,
                        span,
                        "AttributeError",
                        &format!("Signal has no method `{m}`"),
                    );
                }
                if !args.is_empty() || !kwargs.is_empty() {
                    return self.err_at(ctx, span, "TypeError", "Signal.wait expects no arguments");
                }
                let (signal_id, schema, schema_sha256) = {
                    let fields = signal.fields.borrow();
                    let text = |name: &str| match fields.get(name) {
                        Some(Value::Str(value)) => Some(value.to_string()),
                        _ => None,
                    };
                    (
                        text("__signal_id"),
                        text("__signal_schema"),
                        text("__signal_schema_sha256"),
                    )
                };
                let Some(signal_id) = signal_id else {
                    return self.err_at(ctx, span, "SignalIdentityError", "Signal has no identity");
                };
                let Some(schema) = schema else {
                    return self.err_at(ctx, span, "SignalSchemaError", "Signal has no schema");
                };
                let Some(schema_sha256) = schema_sha256 else {
                    return self.err_at(
                        ctx,
                        span,
                        "SignalSchemaError",
                        "Signal has no schema digest",
                    );
                };
                let payload_type = match sema_core::parser::parse_type(&schema) {
                    Ok(payload_type) => payload_type,
                    Err(error) => {
                        return self.err_at(
                            ctx,
                            span,
                            "SignalSchemaError",
                            &format!("Signal schema is invalid: {}", error.message),
                        );
                    }
                };
                let poll = match self.circuit_stack.last_mut() {
                    Some(frame) => frame.poll_signal(&signal_id, &schema, &schema_sha256),
                    None => {
                        return self.err_at(
                            ctx,
                            span,
                            "SignalContextError",
                            "Signal.wait is only valid inside a circuit",
                        );
                    }
                };
                match poll {
                    Ok(crate::circuit::SignalPoll::Pending) => self.err_at(
                        ctx,
                        span,
                        "NeedsSignal",
                        &format!(
                            "circuit is awaiting signal `{signal_id}` with schema {schema_sha256}"
                        ),
                    ),
                    Err((kind, message)) => self.err_at(ctx, span, &kind, &message),
                    Ok(crate::circuit::SignalPoll::Ready {
                        value_json,
                        value_sha256,
                    }) => {
                        let value = match crate::json::parse(&value_json) {
                            Ok(value) => value,
                            Err(error) => {
                                return self.err_at(
                                    ctx,
                                    span,
                                    "SignalDecodeError",
                                    &format!("signal `{signal_id}` value is invalid: {error}"),
                                );
                            }
                        };
                        let value = match self.coerce_runtime_annotation(value, &payload_type) {
                            Ok(value) => value,
                            Err(error) => {
                                return self.err_at(ctx, span, "SignalSchemaError", &error);
                            }
                        };
                        if let Some(frame) = self.circuit_stack.last_mut() {
                            if let Err(error) =
                                frame.acknowledge_signal(&signal_id, &schema_sha256, &value_sha256)
                            {
                                return self.err_at(ctx, span, "CircuitStoreError", &error);
                            }
                        }
                        Ok(value)
                    }
                }
            }
            Value::Suite(service) if service.kw == SuiteKind::Service => {
                self.call_service(ctx, &service.name, m, args, kwargs, span)
            }
            Value::Tensor(_) => {
                let Some(builtin) = tensor_method_builtin(m) else {
                    return self.err_at(
                        ctx,
                        span,
                        "AttributeError",
                        &format!("Tensor has no method '{m}'"),
                    );
                };
                let mut positional = Vec::with_capacity(args.len() + 1);
                if builtin == "map" {
                    if args.len() != 1 || !kwargs.is_empty() {
                        return self.err_at(
                            ctx,
                            span,
                            "TypeError",
                            "Tensor.map expects one callback argument",
                        );
                    }
                    positional.extend(args);
                    positional.push(recv.clone());
                } else {
                    positional.push(recv.clone());
                    positional.extend(args);
                }
                crate::prelude::call_builtin(self, ctx, builtin, positional, kwargs, span)
            }
            Value::List(items) => match m {
                "append" => {
                    let value = args.into_iter().next().unwrap_or(Value::None);
                    let destination = Value::List(items.clone());
                    self.ensure_acyclic_mutation(ctx, span, &destination, &value)?;
                    if items.borrow().len() >= MAX_LIST_ELEMENTS {
                        return self.err_at(
                            ctx,
                            span,
                            "ResourceLimit",
                            "list append exceeds the 1000000-item limit",
                        );
                    }
                    items.borrow_mut().push(value);
                    Ok(Value::None)
                }
                "extend" => {
                    if let Some(Value::List(other)) = args.first() {
                        let extra = other.borrow().clone();
                        let Some(output_len) = items.borrow().len().checked_add(extra.len()) else {
                            return self.err_at(
                                ctx,
                                span,
                                "ResourceLimit",
                                "list extend size overflow",
                            );
                        };
                        if output_len > MAX_LIST_ELEMENTS {
                            return self.err_at(
                                ctx,
                                span,
                                "ResourceLimit",
                                "list extend exceeds the 1000000-item limit",
                            );
                        }
                        let destination = Value::List(items.clone());
                        for value in &extra {
                            self.ensure_acyclic_mutation(ctx, span, &destination, value)?;
                        }
                        items.borrow_mut().extend(extra);
                    } else {
                        return self.err_at(ctx, span, "TypeError", "list.extend expects one list");
                    }
                    Ok(Value::None)
                }
                "join" => {
                    // list.join(sep) mirror of str.join.
                    let sep = match args.first() {
                        Some(Value::Str(value)) => (**value).clone(),
                        Some(value) => {
                            return self.err_at(
                                ctx,
                                span,
                                "TypeError",
                                &format!(
                                    "list.join separator must be str, got {}",
                                    value.type_name()
                                ),
                            )
                        }
                        None => String::new(),
                    };
                    let mut joined = Vec::with_capacity(items.borrow().len());
                    for value in items.borrow().iter() {
                        let Value::Str(text) = value else {
                            return self.err_at(
                                ctx,
                                span,
                                "TypeError",
                                &format!("list.join item must be str, got {}", value.type_name()),
                            );
                        };
                        joined.push((**text).clone());
                    }
                    Ok(Value::str(joined.join(&sep)))
                }
                "contains" => {
                    let target = args.first().cloned().unwrap_or(Value::None);
                    Ok(Value::Bool(
                        items.borrow().iter().any(|v| v.eq_val(&target)),
                    ))
                }
                "pop" => {
                    let mut b = items.borrow_mut();
                    match args.first().and_then(|v| v.as_f64()) {
                        Some(i) if (i as usize) < b.len() => Ok(b.remove(i as usize)),
                        Some(_) => Ok(Value::None),
                        None => Ok(b.pop().unwrap_or(Value::None)),
                    }
                }
                "insert" => {
                    let i = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
                    let v = args.get(1).cloned().unwrap_or(Value::None);
                    let destination = Value::List(items.clone());
                    self.ensure_acyclic_mutation(ctx, span, &destination, &v)?;
                    let mut b = items.borrow_mut();
                    let i = i.min(b.len());
                    b.insert(i, v);
                    Ok(Value::None)
                }
                "reverse" => {
                    items.borrow_mut().reverse();
                    Ok(Value::None)
                }
                "sort" => {
                    items.borrow_mut().sort_by(|a, b| {
                        a.numeric_cmp(b)
                            .unwrap_or(std::cmp::Ordering::Equal)
                            .then_with(|| a.text().cmp(&b.text()))
                    });
                    Ok(Value::None)
                }
                "index" => {
                    let target = args.first().cloned().unwrap_or(Value::None);
                    Ok(items
                        .borrow()
                        .iter()
                        .position(|v| v.eq_val(&target))
                        .map(|i| Value::Int(i as i64))
                        .unwrap_or(Value::Int(-1)))
                }
                "count" => {
                    let target = args.first().cloned().unwrap_or(Value::None);
                    Ok(Value::Int(
                        items.borrow().iter().filter(|v| v.eq_val(&target)).count() as i64,
                    ))
                }
                "first" => Ok(items.borrow().first().cloned().unwrap_or(Value::None)),
                "last" => Ok(items.borrow().last().cloned().unwrap_or(Value::None)),
                "slice" => {
                    let b = items.borrow();
                    let lo = args
                        .first()
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0)
                        .max(0.0) as usize;
                    let hi = args
                        .get(1)
                        .and_then(|v| v.as_f64())
                        .map(|x| x as usize)
                        .unwrap_or(b.len())
                        .min(b.len());
                    Ok(Value::list(if lo <= hi {
                        b[lo..hi].to_vec()
                    } else {
                        Vec::new()
                    }))
                }
                _ => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("list has no method '{m}'"),
                ),
            },
            Value::Dict(map) => match m {
                "get" => {
                    let key = args.first().cloned().unwrap_or_else(|| Value::str(""));
                    let value = match map.borrow().get_value(&key) {
                        Ok(value) => value.cloned(),
                        Err(error) => return self.dict_key_error(ctx, span, error),
                    };
                    Ok(value.unwrap_or_else(|| args.get(1).cloned().unwrap_or(Value::None)))
                }
                "keys" => Ok(Value::list(map.borrow().keys().cloned().collect())),
                "values" => Ok(Value::list(map.borrow().values().cloned().collect())),
                "items" => Ok(Value::list(
                    map.borrow()
                        .entries()
                        .map(|(key, value)| Value::tuple(vec![key.clone(), value.clone()]))
                        .collect(),
                )),
                "contains" | "has" => {
                    let key = args.first().cloned().unwrap_or_else(|| Value::str(""));
                    match map.borrow().contains_value(&key) {
                        Ok(found) => Ok(Value::Bool(found)),
                        Err(error) => self.dict_key_error(ctx, span, error),
                    }
                }
                "set" | "put" => {
                    let key = args.first().cloned().unwrap_or_else(|| Value::str(""));
                    let v = args.get(1).cloned().unwrap_or(Value::None);
                    let destination = Value::Dict(map.clone());
                    self.ensure_acyclic_mutation(ctx, span, &destination, &v)?;
                    match map.borrow_mut().try_insert(key, v) {
                        Ok(_) => Ok(Value::None),
                        Err(error) => self.dict_key_error(ctx, span, error),
                    }
                }
                "pop" | "remove" => {
                    let key = args.first().cloned().unwrap_or_else(|| Value::str(""));
                    match map.borrow_mut().remove_value(&key) {
                        Ok(Some(value)) => Ok(value),
                        Ok(None) if args.len() > 1 => Ok(args[1].clone()),
                        Ok(None) => self.err_at(
                            ctx,
                            span,
                            "KeyError",
                            &format!("missing key {}", key.repr()),
                        ),
                        Err(error) => self.dict_key_error(ctx, span, error),
                    }
                }
                "setdefault" => {
                    let key = args.first().cloned().unwrap_or_else(|| Value::str(""));
                    let d = args.get(1).cloned().unwrap_or(Value::None);
                    match map.borrow().get_value(&key) {
                        Ok(Some(value)) => return Ok(value.clone()),
                        Ok(None) => {}
                        Err(error) => return self.dict_key_error(ctx, span, error),
                    }
                    let destination = Value::Dict(map.clone());
                    self.ensure_acyclic_mutation(ctx, span, &destination, &d)?;
                    match map.borrow_mut().try_insert(key, d.clone()) {
                        Ok(_) => Ok(d),
                        Err(error) => self.dict_key_error(ctx, span, error),
                    }
                }
                "update" => {
                    let Some(Value::Dict(other)) = args.first() else {
                        return self.err_at(ctx, span, "TypeError", "dict.update expects a dict");
                    };
                    let extra = other.borrow().clone();
                    let destination = Value::Dict(map.clone());
                    for value in extra.values() {
                        self.ensure_acyclic_mutation(ctx, span, &destination, value)?;
                    }
                    if let Err(error) = map.borrow_mut().try_extend(&extra) {
                        return self.dict_key_error(ctx, span, error);
                    }
                    Ok(Value::None)
                }
                "len" | "size" => Ok(Value::Int(map.borrow().len() as i64)),
                _ => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("dict has no method '{m}'"),
                ),
            },
            Value::Str(s) if m == "encode" => {
                match crate::byteseq::check_encoding("str.encode", &args, &kwargs) {
                    Ok(()) => Ok(Value::Bytes(Rc::new(s.as_bytes().to_vec()))),
                    Err((kind, message)) => self.err_at(ctx, span, kind, &message),
                }
            }
            Value::Str(s) => self.call_str_method(ctx, s, m, args, span),
            Value::Bytes(bytes) => match m {
                "decode" => match crate::byteseq::check_encoding("bytes.decode", &args, &kwargs)
                    .and_then(|()| crate::byteseq::decode_utf8(bytes))
                {
                    Ok(text) => Ok(text),
                    Err((kind, message)) => self.err_at(ctx, span, kind, &message),
                },
                _ => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("bytes has no attribute '{m}'"),
                ),
            },
            Value::Task(task) => {
                if !args.is_empty() || !kwargs.is_empty() {
                    return self.err_at(ctx, span, "TypeError", "Task methods take no arguments");
                }
                match m {
                    "cancel" => {
                        let cancelled = {
                            let mut state = task.state.borrow_mut();
                            let cancelled = matches!(*state, TaskState::Pending { .. });
                            if cancelled {
                                *state = TaskState::Cancelled;
                            }
                            cancelled
                        };
                        if cancelled {
                            task.observed.set(true);
                            if let Some(frame) = self.circuit_stack.last_mut() {
                                frame.task_terminal(task).map_err(|message| {
                                    Flow::Error(RtError::new("CircuitStoreError", message))
                                })?;
                            }
                        }
                        Ok(Value::Bool(cancelled))
                    }
                    "join" => {
                        task.observed.set(true);
                        self.join_task(task)
                    }
                    "status" => Ok(Value::str(task.status())),
                    _ => self.err_at(
                        ctx,
                        span,
                        "AttributeError",
                        &format!("Task has no method '{m}'"),
                    ),
                }
            }
            Value::Code(code) => match m {
                "run" => self.run_staged(ctx, code, args, kwargs, span),
                "digest" => Ok(Value::str(code.digest.clone())),
                "sandbox" => Ok(Value::str(code.sandbox.clone())),
                "trust" => Ok(Value::str("validated")),
                _ => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("Code has no method '{m}'"),
                ),
            },
            Value::Model(mv) => match m {
                "with" => {
                    let cfg = args.into_iter().next().unwrap_or(Value::None);
                    self.journal.record(
                        "model.configure",
                        &[("model", mv.name.clone()), ("config", cfg.display())],
                    );
                    Ok(Value::Model(Rc::new(ModelVal {
                        name: mv.name.clone(),
                        id: mv.id.clone(),
                        role: mv.role.clone(),
                        identity: mv.identity.clone(),
                        config: std::cell::RefCell::new(Some(cfg)),
                    })))
                }
                _ => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("model has no method '{m}'"),
                ),
            },
            Value::Type(t) => match (&**t, m) {
                (TypeRef::Struct(name), "parse") => {
                    let raw = args.into_iter().next().unwrap_or(Value::None);
                    let name = name.clone();
                    Ok(self.parse_struct_json(ctx, &name, raw))
                }
                (TypeRef::Enum(name), variant) => {
                    let name = name.clone();
                    self.construct_enum_variant(ctx, &name, variant, args, kwargs, span)
                }
                _ => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("type has no method '{m}'"),
                ),
            },
            // Enum instance method (`x.method(...)`, §3.9), incl. grafted trait
            // defaults. Enums carry no fields, so `self` binds as the receiver.
            Value::Enum(e) => {
                if m == "unwrap" && unwrappable(recv) {
                    return self.checked_unwrap(ctx, recv, &args, &kwargs, span);
                }
                let ty = e.enum_name.clone();
                if let Some((def, module)) = self.methods.get(&ty).and_then(|m2| m2.get(m)).cloned()
                {
                    return self.call_instance(recv.clone(), def, module, args, kwargs);
                }
                self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("{ty} has no method '{m}'"),
                )
            }
            Value::Struct(s) => {
                let field = s.fields.borrow().get(m).cloned();
                if let Some(field) = field {
                    return self.call_value(ctx, &field, args, kwargs, span);
                }
                let ty = s.ty.clone();
                // Struct/impl instance method (`x.method(...)`, §3.9/§5.30).
                if let Some((def, module)) = self.methods.get(&ty).and_then(|m2| m2.get(m)).cloned()
                {
                    return self.call_instance(recv.clone(), def, module, args, kwargs);
                }
                // Component method: run with injected fields in scope.
                let (decl, module) = match self.suites.get(&ty) {
                    Some(info) if info.decl.kw == SuiteKind::Component => {
                        (info.decl.clone(), info.module.clone())
                    }
                    _ => {
                        return self.err_at(
                            ctx,
                            span,
                            "AttributeError",
                            &format!("{ty} has no method '{m}'"),
                        )
                    }
                };
                let def = decl.body.iter().find_map(|stmt| match &stmt.kind {
                    StmtKind::Def(d) if d.name == m => Some(d.clone()),
                    _ => None,
                });
                let Some(def) = def else {
                    return self.err_at(
                        ctx,
                        span,
                        "AttributeError",
                        &format!("component {ty} has no method '{m}'"),
                    );
                };
                let def = Rc::new((*def).clone());
                self.call_instance(recv.clone(), def, module, args, kwargs)
            }
            Value::None if m == "unwrap" => self.checked_unwrap(ctx, recv, &args, &kwargs, span),
            other => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("cannot call method '{m}' on {}", other.type_name()),
            ),
        }
    }

    /// `x.unwrap()` (§5.20, D30): `Some(v)`/`Ok(v)` yield `v`; `None` and
    /// `Err(e)` abort at the call site with an `UnwrapFailed` fault — the same
    /// payload split as `?`, aborting instead of propagating.
    fn checked_unwrap(
        &mut self,
        ctx: &Ctx,
        recv: &Value,
        args: &[Value],
        kwargs: &[(String, Value)],
        span: Span,
    ) -> ExecResult<Value> {
        if !args.is_empty() || !kwargs.is_empty() {
            return self.err_at(ctx, span, "TypeError", "unwrap() takes no arguments");
        }
        match recv {
            Value::Enum(e)
                if matches!(
                    (e.enum_name.as_str(), e.variant.as_str()),
                    ("Option", "Some") | ("Result", "Ok")
                ) =>
            {
                Ok(e.payload.first().cloned().unwrap_or(Value::None))
            }
            Value::Enum(e) if e.enum_name == "Result" => {
                let error = e.payload.first().map(Value::display).unwrap_or_default();
                self.err_at(
                    ctx,
                    span,
                    "UnwrapFailed",
                    &format!("unwrap() on Err({error})"),
                )
            }
            _ => self.err_at(ctx, span, "UnwrapFailed", "unwrap() on None"),
        }
    }

    pub(crate) fn finish_task_owner<T>(&mut self, mut result: ExecResult<T>) -> ExecResult<T> {
        let mut index = 0;
        loop {
            let task = self
                .task_owners
                .last()
                .and_then(|owner| owner.get(index))
                .cloned();
            let Some(task) = task else { break };
            index += 1;
            let suspended = match &*task.state.borrow() {
                TaskState::Failed(value) => {
                    let error = RtError::from_value(value.clone());
                    error.suspension_kind().map(|kind| (value.clone(), kind))
                }
                _ => None,
            };
            if let Some((cause, kind)) = suspended {
                match &mut result {
                    Err(Flow::Error(original)) => {
                        let prior = original.suspension_kind();
                        if prior.is_none()
                            || prior == Some("NeedsSignal") && kind == "NeedsReconciliation"
                        {
                            original.add_field("ownership_error", cause);
                        }
                    }
                    Err(Flow::Propagate(Value::Enum(value)))
                        if value.enum_name == "Result" && value.variant == "Err" =>
                    {
                        let mut original = RtError::from_value(
                            value.payload.first().cloned().unwrap_or(Value::None),
                        );
                        if matches!(original.value, Value::Error(_)) {
                            original.add_field("ownership_error", cause);
                            result = Err(Flow::Error(original));
                        } else {
                            result = Err(Flow::Error(RtError::with_fields(
                                "TaskError",
                                "owner propagation reached suspended work",
                                vec![
                                    ("cause".to_string(), cause),
                                    ("owner_value".to_string(), original.value),
                                ],
                            )));
                        }
                    }
                    _ => result = Err(Flow::Error(RtError::from_value(cause))),
                }
            }
            if matches!(&result, Err(Flow::Error(_) | Flow::Propagate(_))) {
                if matches!(*task.state.borrow(), TaskState::Pending { .. }) {
                    *task.state.borrow_mut() = TaskState::Cancelled;
                    if let Some(frame) = self.circuit_stack.last_mut() {
                        if let Err(message) = frame.task_terminal(&task) {
                            if let Err(Flow::Error(original)) = &mut result {
                                let cleanup = Value::error("CircuitStoreError", message);
                                let mut fields = match &original.value {
                                    Value::Error(error) => error.fields.clone(),
                                    _ => Vec::new(),
                                };
                                fields.push(("ownership_error".to_string(), cleanup));
                                let evidence = match &original.value {
                                    Value::Error(error) => error.evidence.clone(),
                                    _ => Vec::new(),
                                };
                                original.value = Value::Error(Rc::new(ErrorVal {
                                    kind: original.kind(),
                                    message: original.message(),
                                    evidence,
                                    fields,
                                }));
                            }
                        }
                    }
                }
                continue;
            }
            if task.observed.get() {
                continue;
            }
            match self.join_task(&task) {
                Ok(Value::Enum(value)) if value.enum_name == "Result" && value.variant == "Err" => {
                    result = Err(Flow::Error(RtError::from_value(value.payload[0].clone())));
                }
                Err(error) => result = Err(error),
                _ => {}
            }
        }
        self.task_owners.pop();
        result
    }

    fn join_task(&mut self, task: &Rc<TaskVal>) -> ExecResult<Value> {
        let pending = {
            let mut state = task.state.borrow_mut();
            match std::mem::replace(&mut *state, TaskState::Running) {
                TaskState::Pending {
                    expr,
                    module,
                    env,
                    row,
                    budgets,
                    policies,
                    tainted,
                } => Some((expr, module, env, row, budgets, policies, tainted)),
                other => {
                    *state = other;
                    None
                }
            }
        };
        if let Some((expr, module, env, row, budgets, policies, tainted)) = pending {
            let scope = Ctx { module, env };
            let depth_before = self.current_spawn_depth;
            let parent_before = self.current_work_parent.clone();
            self.current_spawn_depth = task.spawn_depth;
            self.current_work_parent = Some(task.identity.clone());
            // The task runs under its spawner's row and budget frames, not
            // the joiner's (§5.54: a budget caps everything its invocation
            // spawns, even when the task is joined after the scope ended).
            let has_row = row.is_some();
            if let Some((paths, scopes)) = row {
                self.effect_stack.push(paths);
                self.effect_scope_stack.push(scopes);
            }
            // Captured caps and current caps both constrain deferred work.
            let budgets_before = self.budget_stack.len();
            for budget in budgets {
                if !self
                    .budget_stack
                    .iter()
                    .any(|active| Rc::ptr_eq(active, &budget))
                {
                    self.budget_stack.push(budget);
                }
            }
            let policies_before = self.policies.len();
            self.policies.extend(policies);
            self.frame_taint
                .push(tainted || self.frame_taint.last().copied().unwrap_or(false));
            self.task_owners.push(Vec::new());
            let outcome = self.eval(&scope, &expr);
            let outcome = self.finish_task_owner(outcome);
            let output_tainted = self.frame_taint.pop().unwrap_or(false);
            task.output_tainted.set(output_tainted);
            if output_tainted {
                if let Some(parent) = self.frame_taint.last_mut() {
                    *parent = true;
                }
            }
            self.policies.truncate(policies_before);
            self.budget_stack.truncate(budgets_before);
            if has_row {
                self.effect_stack.pop();
                self.effect_scope_stack.pop();
            }
            match outcome {
                Ok(value) => *task.state.borrow_mut() = TaskState::Complete(value),
                Err(Flow::Error(err)) => {
                    *task.state.borrow_mut() = TaskState::Failed(
                        RtError::with_fields(
                            "TaskError",
                            format!("task {} failed: {}: {}", task.id, err.kind(), err.message()),
                            vec![
                                ("cause".to_string(), err.value),
                                ("task_id".to_string(), Value::Int(task.id as i64)),
                            ],
                        )
                        .value,
                    )
                }
                Err(_) => {
                    *task.state.borrow_mut() = TaskState::Failed(Value::error(
                        "TaskError",
                        "task terminated with non-local control flow",
                    ));
                }
            }
            self.current_spawn_depth = depth_before;
            self.current_work_parent = parent_before;
        }
        if let Some(frame) = self.circuit_stack.last_mut() {
            frame
                .task_terminal(task)
                .map_err(|message| Flow::Error(RtError::new("CircuitStoreError", message)))?;
        }
        if task.output_tainted.get() {
            if let Some(parent) = self.frame_taint.last_mut() {
                *parent = true;
            }
        }
        match &*task.state.borrow() {
            TaskState::Complete(value) => Ok(Value::ok(value.clone())),
            TaskState::Failed(error) => Ok(Value::err(error.clone())),
            TaskState::Cancelled => Ok(Value::err(
                RtError::with_fields(
                    "TaskError",
                    "task was cancelled",
                    vec![
                        (
                            "cause".to_string(),
                            Value::error("TaskCancelled", "pending task cancelled"),
                        ),
                        ("task_id".to_string(), Value::Int(task.id as i64)),
                    ],
                )
                .value,
            )),
            TaskState::Pending { .. } | TaskState::Running => self.err_at(
                &self.ctx("main"),
                Span::dummy(),
                "TaskError",
                "task did not reach a terminal state",
            ),
        }
    }

    fn call_str_method(
        &mut self,
        ctx: &Ctx,
        s: &Rc<String>,
        m: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        let string_arg = |index: usize| match args.get(index) {
            Some(Value::Str(value)) => Ok((**value).clone()),
            Some(value) => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("str.{m} argument must be str, got {}", value.type_name()),
            ),
            None => Ok(String::new()),
        };
        match m {
            "replace" => {
                let arg0 = string_arg(0)?;
                let to = string_arg(1)?;
                Ok(Value::str(s.replace(&arg0, &to)))
            }
            "split" => {
                let parts: Vec<Value> = if args.is_empty() {
                    s.split_whitespace().map(Value::str).collect()
                } else {
                    let arg0 = string_arg(0)?;
                    s.split(&arg0).map(Value::str).collect()
                };
                Ok(Value::list(parts))
            }
            "strip" => Ok(Value::str(s.trim().to_string())),
            "lstrip" => Ok(Value::str(s.trim_start().to_string())),
            "rstrip" => Ok(Value::str(s.trim_end().to_string())),
            "lower" => Ok(Value::str(s.to_lowercase())),
            "upper" => Ok(Value::str(s.to_uppercase())),
            // find / rfind return the char index of a substring, or -1 (Python-ish
            // but -1 sentinel instead of raising, matching Sema's None-free style).
            "find" => Ok(Value::Int(char_index(s, &string_arg(0)?, false))),
            "rfind" => Ok(Value::Int(char_index(s, &string_arg(0)?, true))),
            "count" => {
                let arg0 = string_arg(0)?;
                Ok(Value::Int(if arg0.is_empty() {
                    0
                } else {
                    s.matches(&arg0).count() as i64
                }))
            }
            "substring" => {
                // substring(start, len) — start + count of characters (bounds-safe).
                let chars: Vec<char> = s.chars().collect();
                let n = chars.len();
                let start = args
                    .first()
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    .max(0.0) as usize;
                let count = args
                    .get(1)
                    .and_then(|v| v.as_f64())
                    .map(|x| x.max(0.0) as usize)
                    .unwrap_or(n);
                let lo = start.min(n);
                let hi = (start + count).min(n);
                Ok(Value::str(chars[lo..hi].iter().collect::<String>()))
            }
            "capitalize" => {
                let mut c = s.chars();
                Ok(Value::str(match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                    None => String::new(),
                }))
            }
            "title" => Ok(Value::str(
                s.split(' ')
                    .map(capitalize_word)
                    .collect::<Vec<_>>()
                    .join(" "),
            )),
            "isdigit" => Ok(Value::Bool(
                !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()),
            )),
            "isalpha" => Ok(Value::Bool(
                !s.is_empty() && s.chars().all(|c| c.is_alphabetic()),
            )),
            "isalnum" => Ok(Value::Bool(
                !s.is_empty() && s.chars().all(|c| c.is_alphanumeric()),
            )),
            "isspace" => Ok(Value::Bool(
                !s.is_empty() && s.chars().all(|c| c.is_whitespace()),
            )),
            "repeat" => Ok(Value::str(
                s.repeat(
                    args.first()
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0)
                        .max(0.0) as usize,
                ),
            )),
            "slice" => {
                let chars: Vec<char> = s.chars().collect();
                let n = chars.len();
                let lo = args
                    .first()
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    .max(0.0) as usize;
                let hi = args
                    .get(1)
                    .and_then(|v| v.as_f64())
                    .map(|x| x as usize)
                    .unwrap_or(n)
                    .min(n);
                Ok(Value::str(if lo <= hi {
                    chars[lo..hi].iter().collect::<String>()
                } else {
                    String::new()
                }))
            }
            "len" => Ok(Value::Int(s.chars().count() as i64)),
            "startswith" => Ok(Value::Bool(s.starts_with(&string_arg(0)?))),
            "endswith" => Ok(Value::Bool(s.ends_with(&string_arg(0)?))),
            "contains" => Ok(Value::Bool(s.contains(&string_arg(0)?))),
            "join" => match args.first() {
                Some(Value::List(items)) => {
                    let mut parts = Vec::with_capacity(items.borrow().len());
                    for value in items.borrow().iter() {
                        let Value::Str(text) = value else {
                            return self.err_at(
                                ctx,
                                span,
                                "TypeError",
                                &format!("str.join item must be str, got {}", value.type_name()),
                            );
                        };
                        parts.push((**text).clone());
                    }
                    Ok(Value::str(parts.join(s.as_str())))
                }
                Some(value) => self.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("str.join expects list[str], got {}", value.type_name()),
                ),
                None => self.err_at(ctx, span, "TypeError", "str.join expects list[str]"),
            },
            _ => self.err_at(
                ctx,
                span,
                "AttributeError",
                &format!("str has no method '{m}'"),
            ),
        }
    }

    // ------------------------------------------------------------------
    // Attribute dispatch
    // ------------------------------------------------------------------

    pub fn eval_attr(
        &mut self,
        ctx: &Ctx,
        base: &Value,
        name: &str,
        span: Span,
    ) -> ExecResult<Value> {
        // A Python object handle (§5.44): `obj.attr` routes to the worker, so
        // Python attributes/methods are accessed natively. `py_getattr` owns
        // the unconditional, resource-aware effect check.
        if crate::pybridge::is_pyobj(base) {
            return self.py_getattr(ctx, base, name, span);
        }
        match base {
            Value::Struct(s) => {
                if let Some(v) = s.fields.borrow().get(name) {
                    return Ok(v.clone());
                }
                // A name that is neither a field nor a method is a mistake, and
                // it used to become a bound method anyway: truthy, unequal to
                // everything, and silently steering control flow. `r.statuscode`
                // for `status_code` answered every `if` it appeared in. The enum
                // arm below has always raised for the same mistake.
                let has_impl_method = self
                    .methods
                    .get(&s.ty)
                    .is_some_and(|table| table.contains_key(name));
                // A component's methods live in its suite body, not the impl
                // table, so mirror what `call_bound` accepts as a receiver.
                let has_component_method = || {
                    self.suites.get(&s.ty).is_some_and(|info| {
                        info.decl.kw == SuiteKind::Component
                            && info.decl.body.iter().any(
                                |stmt| matches!(&stmt.kind, StmtKind::Def(d) if d.name == name),
                            )
                    })
                };
                // `Signal.wait` is dispatched by a native arm in `call_bound`
                // ahead of any method table, so it has no entry to find.
                let is_native_method = s.ty == "Signal" && name == "wait";
                if !has_impl_method && !is_native_method && !has_component_method() {
                    return self.err_at(
                        ctx,
                        span,
                        "AttributeError",
                        &format!("struct {} has no field or method '{}'", s.ty, name),
                    );
                }
                Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                })))
            }
            Value::Type(t) => match &**t {
                TypeRef::Enum(enum_name) => {
                    let variant = self.enums.get(enum_name).and_then(|info| {
                        info.decl
                            .variants
                            .iter()
                            .find(|variant| variant.name == name)
                    });
                    match variant {
                        Some(variant) if variant.params.is_empty() => {
                            Ok(Value::enum_val(enum_name, name, Vec::new()))
                        }
                        Some(_) => Ok(Value::Bound(Rc::new(BoundVal {
                            recv: base.clone(),
                            method: name.to_string(),
                        }))),
                        None => self.err_at(
                            ctx,
                            span,
                            "AttributeError",
                            &format!("enum {enum_name} has no variant '{name}'"),
                        ),
                    }
                }
                TypeRef::Struct(_) => Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                }))),
            },
            Value::Module(ns) => {
                if ns.as_ref() == "monitors" {
                    return Ok(Value::Bool(true));
                }
                // Rust std math constants surfaced as `math.pi` etc. (§5.32),
                // resolved from the enumerable table the registry mirrors.
                if ns.as_ref() == "math" {
                    if let Some((_, value)) = crate::prelude::MATH_CONSTANTS
                        .iter()
                        .find(|(spelling, _)| *spelling == name)
                    {
                        return Ok(Value::Float(*value));
                    }
                }
                if ns.as_ref() == "Truth" {
                    let truth = match name {
                        "false" => Some(crate::finite::TruthValue::False),
                        "unknown" => Some(crate::finite::TruthValue::Unknown(Rc::from(
                            "explicit unknown",
                        ))),
                        "true" => Some(crate::finite::TruthValue::True),
                        _ => None,
                    };
                    if let Some(value) = truth {
                        return Ok(Value::Truth(value));
                    }
                }
                Ok(Value::Builtin(Rc::from(format!("{ns}.{name}").as_str())))
            }
            Value::Suite(s) => match s.kw {
                SuiteKind::Config | SuiteKind::Args => {
                    let inst = self.suite_instance(&s.name)?;
                    self.eval_attr(ctx, &inst, name, span)
                }
                _ => Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                }))),
            },
            Value::Sim(score) => match name {
                "score" => Ok(Value::Float(*score)),
                _ => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("Sim has no attribute '{name}'"),
                ),
            },
            Value::Rational(value) => match name {
                "numerator" => Value::integer(value.numer().clone())
                    .map_err(|error| Flow::Error(RtError::new("ResourceLimit", error.to_string()))),
                "denominator" => Value::integer(value.denom().clone())
                    .map_err(|error| Flow::Error(RtError::new("ResourceLimit", error.to_string()))),
                _ => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("rational has no attribute '{name}'"),
                ),
            },
            // `q.to("ms")` re-expresses a quantity in a unit, `q.value_in("ms")`
            // is its magnitude there, `t.to_celsius()` a temperature's Celsius
            // reading (§5.55).
            Value::Domain(value)
                if matches!(name, "to" | "value_in" | "to_celsius")
                    && crate::domains::is_quantity_val(value) =>
            {
                Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                })))
            }
            Value::Domain(value) => match crate::domains::attribute(value, name) {
                Some(Ok(value)) => Ok(value),
                Some(Err(error)) => self.err_at(ctx, span, error.kind, &error.message),
                None => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("{} has no attribute '{name}'", base.type_name()),
                ),
            },
            Value::Prompt(p) => match name {
                "tokens" => Ok(Value::Int(self.count_tokens(&p.text()))),
                "text" => Ok(Value::str(p.text())),
                // Prompt debugging (§5.14): inspect the fully-composed prompt.
                "roles" => Ok(Value::list(p.roles().into_iter().map(Value::str).collect())),
                "lines" => Ok(Value::list(
                    p.lines
                        .iter()
                        .map(|(r, t)| {
                            Value::tuple(vec![Value::str(r.clone()), Value::str(t.clone())])
                        })
                        .collect(),
                )),
                "warnings" => Ok(Value::list(
                    p.warnings().into_iter().map(Value::str).collect(),
                )),
                "notes" => Ok(Value::list(p.notes().into_iter().map(Value::str).collect())),
                "valid" => Ok(Value::Bool(p.warnings().is_empty())),
                "debug" => Ok(Value::str(p.debug_view(self.count_tokens(&p.text())))),
                _ => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("Prompt has no attribute '{name}'"),
                ),
            },
            Value::Model(m) => match name {
                "name" => Ok(Value::str(m.name.clone())),
                "id" => Ok(Value::str(m.id.clone())),
                "role" => Ok(Value::str(m.role.clone())),
                _ => Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                }))),
            },
            Value::Error(e) => match name {
                "kind" => Ok(Value::str(e.kind.clone())),
                "message" => Ok(Value::str(e.message.clone())),
                "evidence" => Ok(Value::list(e.evidence.clone())),
                _ if e.fields.iter().any(|(field, _)| field == name) => Ok(e
                    .fields
                    .iter()
                    .find(|(field, _)| field == name)
                    .map(|(_, value)| value.clone())
                    .expect("field presence was checked")),
                _ => Ok(Value::str(format!("{}:{}", e.kind, name))),
            },
            Value::Str(s) => match name {
                "embedding" => {
                    crate::prelude::authorize_configured_model(self, ctx, span, "embed", "embed")?;
                    match self.embed_seam(s) {
                        Ok(vector) => Ok(Value::Embedding(Rc::new(vector))),
                        Err(error) => self.model_err_at(ctx, span, &error),
                    }
                }
                _ => Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                }))),
            },
            Value::Enum(e) => match name {
                "name" => Ok(Value::str(e.variant.clone())),
                // `x.unwrap()` on Option/Result (§5.20, D30).
                "unwrap" if unwrappable(base) => Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                }))),
                // Enum instance methods (§3.9), including grafted trait defaults.
                _ if self
                    .methods
                    .get(&e.enum_name)
                    .map(|m| m.contains_key(name))
                    .unwrap_or(false) =>
                {
                    Ok(Value::Bound(Rc::new(BoundVal {
                        recv: base.clone(),
                        method: name.to_string(),
                    })))
                }
                _ => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("{}.{} has no attribute '{name}'", e.enum_name, e.variant),
                ),
            },
            Value::Bridge(b) => {
                let bridge_key = format!("{}::{}", b.module, b.name);
                let (decl, module) = match self.bridges.get(&bridge_key) {
                    Some(info) => (info.decl.clone(), info.module.clone()),
                    None => {
                        return self.err_at(
                            ctx,
                            span,
                            "AttributeError",
                            &format!("unknown bridge {}", b.name),
                        )
                    }
                };
                match find_bridge_def(&decl, name) {
                    Some(def) => Ok(Value::Fn(Rc::new(FnVal {
                        def: Rc::new(def),
                        module,
                        captured: None,
                        policies: Vec::new(),
                    }))),
                    None => self.err_at(
                        ctx,
                        span,
                        "AttributeError",
                        &format!("bridge {} exposes no '{name}'", b.name),
                    ),
                }
            }
            Value::SparseMatrix(matrix) => match name {
                "schema" => Ok(Value::str("sema.sparse-matrix/v1")),
                "format" => Ok(Value::str("csr")),
                "rows" => Ok(Value::Int(matrix.rows() as i64)),
                "cols" => Ok(Value::Int(matrix.cols() as i64)),
                "nnz" => Ok(Value::Int(matrix.nnz() as i64)),
                "shape" => Ok(Value::list(vec![
                    Value::Int(matrix.rows() as i64),
                    Value::Int(matrix.cols() as i64),
                ])),
                "indptr" => Ok(Value::list(
                    matrix
                        .indptr()
                        .iter()
                        .map(|value| Value::Int(*value as i64))
                        .collect(),
                )),
                "indices" => Ok(Value::list(
                    matrix
                        .indices()
                        .iter()
                        .map(|value| Value::Int(*value as i64))
                        .collect(),
                )),
                "values" => Ok(Value::list(
                    matrix.values().iter().copied().map(Value::Float).collect(),
                )),
                _ => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("SparseMatrix has no attribute '{name}'"),
                ),
            },
            Value::Tensor(_) => match tensor_method_builtin(name) {
                Some(_) => Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                }))),
                None => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("Tensor has no attribute '{name}'"),
                ),
            },
            Value::Physics(handle) => {
                if crate::physics::is_method(handle, name) {
                    Ok(Value::Bound(Rc::new(BoundVal {
                        recv: base.clone(),
                        method: name.to_string(),
                    })))
                } else {
                    self.err_at(
                        ctx,
                        span,
                        "AttributeError",
                        &format!("physics.{} has no attribute '{name}'", handle.kind()),
                    )
                }
            }
            Value::Bytes(_) if name == "decode" => Ok(Value::Bound(Rc::new(BoundVal {
                recv: base.clone(),
                method: name.to_string(),
            }))),
            Value::List(_) | Value::Dict(_) | Value::Task(_) | Value::Code(_) => {
                Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                })))
            }
            Value::None if name == "unwrap" => Ok(Value::Bound(Rc::new(BoundVal {
                recv: base.clone(),
                method: name.to_string(),
            }))),
            other => self.err_at(
                ctx,
                span,
                "AttributeError",
                &format!("{} has no attribute '{name}'", other.type_name()),
            ),
        }
    }

    // ------------------------------------------------------------------
    // Policies over effect rows
    // ------------------------------------------------------------------

    /// Policy admissibility of a function's OWN declared row at entry — not a
    /// call's demand, so this does not go through `crate::effect_demand`.
    ///
    /// Note it polices the row's *authored* path (`proc.spawn`) while
    /// [`effect_row_paths`] canonicalizes the same row for the effect stack
    /// (`proc.run`), so a policy forbidding `proc.run` does not deny an
    /// `!{proc.spawn}` row here. The per-operation gate still catches the
    /// actual crossing. Pre-existing; left alone deliberately.
    fn check_effects(&mut self, ctx: &Ctx, def: &FnDef) -> ExecResult<()> {
        let effects = match &def.effects {
            // Omitted row (§3.6): the effect set is *inferred*, fail-closed —
            // never a wildcard grant. There is nothing declared to police at
            // this entry gate; actual effectful operations remain gated per
            // operation, and `sema check` enforces the grade requirement
            // (an explicit row is mandatory at `assure silver`+).
            EffectRow::Inferred => return Ok(()),
            // `!{*}` claims *all* effects: it cannot be admitted under any
            // policy that forbids or restricts capability (fail-closed). It is
            // usable only under an empty/unrestricting policy stack — the
            // `assure bronze` escape hatch.
            EffectRow::Wildcard(_) => {
                for policy in self.policies.clone() {
                    if let Some(reason) = wildcard_deny_reason(&policy) {
                        self.journal.decision(
                            "policy",
                            &[
                                ("verdict", "deny".to_string()),
                                ("policy", policy.name.clone()),
                                ("effect", "*".to_string()),
                                ("reason", reason.clone()),
                                ("fn", def.name.clone()),
                            ],
                        );
                        return self.err_at(
                            ctx,
                            def.span,
                            "Denied",
                            &policy.denial(&format!(
                                "does not admit the wildcard effect row !{{*}} in {}(): {reason}; declare an explicit row",
                                def.name
                            )),
                        );
                    }
                }
                self.journal.record(
                    "effect",
                    &[("path", "*".to_string()), ("fn", def.name.clone())],
                );
                return Ok(());
            }
            EffectRow::Declared(effects) => effects,
        };
        for eff in effects {
            let path = eff.path.join(".");
            for policy in self.policies.clone() {
                if let Some(reason) = deny_reason(&policy, &path) {
                    self.journal.decision(
                        "policy",
                        &[
                            ("verdict", "deny".to_string()),
                            ("policy", policy.name.clone()),
                            ("effect", path.clone()),
                            ("reason", reason.clone()),
                            ("fn", def.name.clone()),
                        ],
                    );
                    return self.err_at(
                        ctx,
                        def.span,
                        "Denied",
                        &policy
                            .denial(&format!("denies effect {path} in {}(): {reason}", def.name)),
                    );
                }
            }
            self.journal
                .record("effect", &[("path", path), ("fn", def.name.clone())]);
        }
        Ok(())
    }

    /// Endpoint-level policy check for net-touching operations (§5.8): enforces
    /// `net.connect` forbid/allow rules on the target host, denying with a typed
    /// `Denied` error when a policy does not admit the endpoint.
    pub fn check_endpoint(&mut self, ctx: &Ctx, url: &str, span: Span) -> ExecResult<()> {
        let host = url::Url::parse(url)
            .ok()
            .and_then(|parsed| {
                parsed.host_str().map(|host| match parsed.port() {
                    Some(port) => format!("{host}:{port}"),
                    None => host.to_string(),
                })
            })
            .unwrap_or_else(|| {
                url.split("://")
                    .nth(1)
                    .unwrap_or(url)
                    .split('/')
                    .next()
                    .unwrap_or(url)
                    .to_string()
            });
        for policy in self.policies.clone() {
            for pat in &policy.forbid {
                if pat.path == "net.connect"
                    && !pat.excepts.is_empty()
                    && !pat.excepts.iter().any(|e| e == &host)
                {
                    self.journal.record(
                        "policy.deny",
                        &[("policy", policy.name.clone()), ("endpoint", host.clone())],
                    );
                    return self.err_at(
                        ctx,
                        span,
                        "Denied",
                        &policy.denial(&format!("does not admit endpoint {host}")),
                    );
                }
            }
            let scoped: Vec<&EffectPat> = policy
                .allow
                .iter()
                .filter(|p| p.path == "net.connect" && !p.args.is_empty())
                .collect();
            if !scoped.is_empty() && !scoped.iter().any(|p| p.args.iter().any(|a| a == &host)) {
                return self.err_at(
                    ctx,
                    span,
                    "Denied",
                    &policy.denial(&format!(
                        "allows net.connect only to {:?}",
                        scoped
                            .iter()
                            .flat_map(|p| p.args.clone())
                            .collect::<Vec<_>>()
                    )),
                );
            }
        }
        self.journal.record("net.connect", &[("endpoint", host)]);
        Ok(())
    }

    pub(crate) fn check_effect_op(&mut self, ctx: &Ctx, span: Span, path: &str) -> ExecResult<()> {
        self.check_effect_op_inner(ctx, span, path, "", true)
    }

    pub(crate) fn check_effect_op_scoped_resource(
        &mut self,
        ctx: &Ctx,
        span: Span,
        path: &str,
        scope: &str,
        resource: &str,
    ) -> ExecResult<()> {
        self.check_effect_op_scoped_inner(ctx, span, path, scope, resource)
    }

    pub(crate) fn check_effect_op_deferred(
        &mut self,
        ctx: &Ctx,
        span: Span,
        path: &str,
    ) -> ExecResult<()> {
        self.check_effect_op_inner(ctx, span, path, "", false)
    }

    fn check_effect_op_inner(
        &mut self,
        ctx: &Ctx,
        span: Span,
        path: &str,
        resource: &str,
        record: bool,
    ) -> ExecResult<()> {
        // `time` budgets are cooperative: checked at every effect operation
        // (and every model/agent call), never by preempting computation.
        if let Err(breach) = self.check_time_budget("this effect operation") {
            return Err(self.breach_at(ctx, span, &breach));
        }
        for row in &self.effect_stack {
            if !row_declares(row, path) {
                return self.err_at(
                    ctx,
                    span,
                    "Denied",
                    &format!("effect {path} is not declared in the active function row"),
                );
            }
        }
        for policy in self.policies.clone() {
            if let Some(reason) = deny_reason(&policy, path) {
                self.journal.decision(
                    "policy",
                    &[
                        ("verdict", "deny".to_string()),
                        ("policy", policy.name.clone()),
                        ("effect", path.to_string()),
                        ("reason", reason.clone()),
                    ],
                );
                return self.err_at(
                    ctx,
                    span,
                    "Denied",
                    &policy.denial(&format!("denies effect {path}: {reason}")),
                );
            }
        }
        // Cortex-governed extras (only when a sealed root policy is present).
        if self.governed() {
            // Untrusted-source-to-exec-sink watermark (§3.5, bounded): a model/
            // net/ffi return earlier in this frame taints it; an exec/proc sink
            // then cannot fire (non-admin). Blocks fetched/generated -> exec.
            if crate::governor::is_taint_sink(path)
                && self.frame_taint.last().copied().unwrap_or(false)
                && !self.root_is_admin()
            {
                self.journal.decision(
                    "policy",
                    &[
                        ("verdict", "deny".to_string()),
                        ("effect", path.to_string()),
                        ("reason", "untrusted-source-to-exec-sink".to_string()),
                    ],
                );
                return self.err_at(ctx, span, "Denied", &format!("effect {path}: untrusted data (model/net/ffi output) may not reach an execution sink; endorse via human.approve"));
            }
            // Approval-required capability: ask the interactive governor when an
            // endpoint is attached; headless (no endpoint) fails closed to deny.
            if self.root_approval.iter().any(|e| e == path) {
                if self.policy_endpoint.is_some() {
                    if !self.governor_decision(path, resource) {
                        return self.err_at(
                            ctx,
                            span,
                            "Denied",
                            &format!("effect {path}: the Cortex governor denied approval"),
                        );
                    }
                } else {
                    self.journal.decision(
                        "policy",
                        &[
                            ("verdict", "deny".to_string()),
                            ("effect", path.to_string()),
                            ("resource", resource.to_string()),
                            ("reason", "approval-required-headless".to_string()),
                        ],
                    );
                    return self.err_at(ctx, span, "Denied", &format!("effect {path} requires approval; no interactive governor is attached (headless fail-closed)"));
                }
            }
            // A source effect taints the current frame for the sink check above.
            if crate::governor::is_taint_source(path) {
                if let Some(t) = self.frame_taint.last_mut() {
                    *t = true;
                }
            }
        }
        if record {
            self.journal.record_effect_path(path);
        }
        Ok(())
    }

    pub(crate) fn effect_op_is_resource_constrained(&self, path: &str) -> bool {
        let row_constrained = self.effect_scope_stack.iter().any(|row| {
            let scoped = row
                .iter()
                .any(|(declared_path, args)| declared_path == path && !args.is_empty());
            let unscoped = row.iter().any(|(declared_path, args)| {
                declared_path == "*" || (declared_path == path && args.is_empty())
            });
            scoped && !unscoped
        });
        row_constrained
            || self.policies.iter().any(|policy| {
                let scoped_allow = policy
                    .allow
                    .iter()
                    .any(|pattern| pattern.path == path && !pattern.args.is_empty());
                let unscoped_allow = policy
                    .allow
                    .iter()
                    .any(|pattern| pattern.path == path && pattern.args.is_empty());
                scoped_allow && !unscoped_allow
                    || policy.forbid.iter().any(|pattern| {
                        pattern.path == path
                            && (!pattern.args.is_empty() || !pattern.excepts.is_empty())
                    })
            })
    }

    pub(crate) fn check_effect_op_scoped(
        &mut self,
        ctx: &Ctx,
        span: Span,
        path: &str,
        scope: &str,
    ) -> ExecResult<()> {
        self.check_effect_op_scoped_inner(ctx, span, path, scope, scope)
    }

    fn check_effect_op_scoped_inner(
        &mut self,
        ctx: &Ctx,
        span: Span,
        path: &str,
        scope: &str,
        resource: &str,
    ) -> ExecResult<()> {
        if scope == UNRESOLVED_EFFECT_SCOPE && self.effect_op_is_resource_constrained(path) {
            self.journal.decision(
                "effect",
                &[
                    ("verdict", "deny".to_string()),
                    ("effect", path.to_string()),
                    ("resource", resource.to_string()),
                    ("reason", "unresolved-scoped-resource".to_string()),
                ],
            );
            return self.err_at(
                ctx,
                span,
                "Denied",
                &format!(
                    "effect {path} cannot resolve every resource required by scoped authority"
                ),
            );
        }
        for row in &self.effect_scope_stack {
            let declared = row.iter().any(|(declared_path, args)| {
                declared_path == "*"
                    || (declared_path == path
                        && (args.is_empty()
                            || args
                                .iter()
                                .any(|declared| scope_matches(path, declared, scope))))
            });
            if !declared {
                self.journal.decision(
                    "effect",
                    &[
                        ("verdict", "deny".to_string()),
                        ("effect", path.to_string()),
                        ("scope", scope.to_string()),
                        ("resource", resource.to_string()),
                        ("reason", "outside-active-effect-row".to_string()),
                    ],
                );
                return self.err_at(
                    ctx,
                    span,
                    "Denied",
                    &format!(
                        "effect {path}(\"{scope}\") is not explicitly declared in the active function row"
                    ),
                );
            }
        }
        for policy in self.policies.clone() {
            let unscoped_allow = policy
                .allow
                .iter()
                .any(|pattern| pattern.path == path && pattern.args.is_empty());
            let scoped_allows = policy
                .allow
                .iter()
                .filter(|pattern| pattern.path == path && !pattern.args.is_empty())
                .collect::<Vec<_>>();
            if !unscoped_allow
                && !scoped_allows.is_empty()
                && !scoped_allows.iter().any(|pattern| {
                    pattern
                        .args
                        .iter()
                        .any(|allowed| scope_matches(path, allowed, scope))
                })
            {
                self.journal.decision(
                    "policy",
                    &[
                        ("verdict", "deny".to_string()),
                        ("policy", policy.name.clone()),
                        ("effect", path.to_string()),
                        ("scope", scope.to_string()),
                        ("resource", resource.to_string()),
                        ("reason", "outside-scoped-allow".to_string()),
                    ],
                );
                return self.err_at(
                    ctx,
                    span,
                    "Denied",
                    &policy.denial(&format!("does not allow {path}(\"{scope}\")")),
                );
            }
            let forbidden = policy.forbid.iter().any(|pattern| {
                if pattern.path != path {
                    return false;
                }
                pattern
                    .args
                    .iter()
                    .any(|forbidden| scope_matches(path, forbidden, scope))
                    || pattern.args.is_empty()
                        && !pattern.excepts.is_empty()
                        && !pattern
                            .excepts
                            .iter()
                            .any(|allowed| scope_matches(path, allowed, scope))
            });
            if forbidden {
                self.journal.decision(
                    "policy",
                    &[
                        ("verdict", "deny".to_string()),
                        ("policy", policy.name.clone()),
                        ("effect", path.to_string()),
                        ("scope", scope.to_string()),
                        ("resource", resource.to_string()),
                        ("reason", "scoped-forbid".to_string()),
                    ],
                );
                return self.err_at(
                    ctx,
                    span,
                    "Denied",
                    &policy.denial(&format!("forbids {path}(\"{scope}\")")),
                );
            }
        }
        self.check_effect_op_inner(ctx, span, path, resource, true)
    }

    /// The row (and endpoint scopes) a call's frame runs under.
    ///
    /// A declared row is the frame's row. An omitted row is *inferred* (§3.6):
    /// `sema check` derives the minimal row from the body and proves it is
    /// contained in every caller's row, so the runtime bounds the frame by the
    /// active caller frame — the same bound, enforced per operation. Reading
    /// silence as `!{}` here denied every effect a check-clean body performs
    /// (a row-less helper calling `log.info` passed check and was `Denied` at
    /// run time). With no caller frame there is no row to inherit and nothing
    /// is bounded by a row, exactly as when no frame is active at all; policies
    /// still apply per operation. A `ported def` keeps its declared-or-empty
    /// row: its body is foreign and inference never saw it.
    fn frame_row(&self, def: &FnDef) -> (Vec<String>, Vec<(String, Vec<String>)>) {
        if def.effects.is_inferred() && def.from.is_none() {
            return match (self.effect_stack.last(), self.effect_scope_stack.last()) {
                (Some(row), Some(scopes)) => (row.clone(), scopes.clone()),
                _ => (
                    vec![crate::effects::WILDCARD_ROW.to_string()],
                    vec![(crate::effects::WILDCARD_ROW.to_string(), Vec::new())],
                ),
            };
        }
        (effect_row_paths(def), effect_row_scopes(def))
    }

    fn check_callee_effects(&mut self, ctx: &Ctx, def: &FnDef, row: &[String]) -> ExecResult<()> {
        let Some(caller) = self.effect_stack.len().checked_sub(1) else {
            return Ok(());
        };
        self.check_callee_effects_at(ctx, def, row, caller)
    }

    fn check_callee_effects_at(
        &mut self,
        ctx: &Ctx,
        def: &FnDef,
        row: &[String],
        caller: usize,
    ) -> ExecResult<()> {
        let parent = &self.effect_stack[caller];
        for path in row {
            if !row_declares(parent, path) {
                return self.err_at(
                    ctx,
                    def.span,
                    "Denied",
                    &format!(
                        "call to {}() requires effect {path}, which is not declared by the caller",
                        def.name
                    ),
                );
            }
        }
        if let Some(parent_scopes) = self.effect_scope_stack.get(caller) {
            for (child_path, child_args) in effect_row_scopes(def) {
                let admitted = parent_scopes.iter().any(|(parent_path, parent_args)| {
                    if parent_path == "*" {
                        return true;
                    }
                    if parent_path != &child_path
                        && !child_path.starts_with(&format!("{parent_path}."))
                    {
                        return false;
                    }
                    if child_args.is_empty() {
                        return parent_args.is_empty();
                    }
                    parent_args.is_empty()
                        || child_args.iter().all(|child_scope| {
                            parent_args.iter().any(|parent_scope| {
                                scope_matches(&child_path, parent_scope, child_scope)
                            })
                        })
                });
                if !admitted {
                    let display = if child_args.is_empty() {
                        child_path.clone()
                    } else {
                        format!("{child_path}({})", child_args.join(", "))
                    };
                    return self.err_at(
                        ctx,
                        def.span,
                        "Denied",
                        &format!(
                            "call to {}() requires effect {display}, which exceeds the caller's scoped authority",
                            def.name
                        ),
                    );
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // with / expect / emit / directives
    // ------------------------------------------------------------------

    pub fn exec_with(&mut self, ctx: &Ctx, head: &WithHead, body: &Block) -> ExecResult<()> {
        match head {
            WithHead::Policy(e) => {
                let v = self.eval(ctx, e)?;
                let pushed = matches!(v, Value::Policy(_));
                if let Value::Policy(p) = v {
                    self.policies.push(p);
                }
                let result = self.exec_block(ctx, body);
                if pushed {
                    self.policies.pop();
                }
                result
            }
            WithHead::Bind { name, value } => {
                let v = self.eval(ctx, value)?;
                let scope = Ctx {
                    module: ctx.module.clone(),
                    env: ctx.env.child(),
                };
                scope
                    .env
                    .declare(name.last().map(String::as_str).unwrap_or("it"), v);
                self.exec_block(&scope, body)
            }
            // `with pipeline(pre=[...], post=[...]):` activates a semantic
            // pipeline for the block's dynamic extent (§5.30).
            WithHead::Expr { value, as_: None } if matches!(&value.kind, ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Name(n) if n == "pipeline")) =>
            {
                let ExprKind::Call { args, .. } = &value.kind else {
                    unreachable!()
                };
                let pre = self.eval_pipeline_stage(ctx, args, "pre")?;
                let post = self.eval_pipeline_stage(ctx, args, "post")?;
                self.push_pipeline(crate::interp::SemPipeline { pre, post });
                let result = self.exec_block(ctx, body);
                self.pop_pipeline();
                result
            }
            // `with meter as u:` — accumulate every model call's usage into `u`
            // for the block's extent (§3.6, design ⑦). No usage tuples to thread.
            WithHead::Expr { value, as_ } if matches!(&value.kind, ExprKind::Name(n) if n == "meter") =>
            {
                let acc = Interp::new_usage_acc();
                self.meter_stack.push(acc.clone());
                let scope = Ctx {
                    module: ctx.module.clone(),
                    env: ctx.env.child(),
                };
                if let Some(n) = as_ {
                    scope.env.declare(n, Value::Struct(acc));
                }
                let result = self.exec_block(&scope, body);
                self.meter_stack.pop();
                result
            }
            // `with budget(model_calls=N, tokens=T, ...) as b:` — the scope is
            // one budgeted invocation (§5.54): same keys, same validator, same
            // pre-flight accounting as a construct's `budget` clause.
            WithHead::Expr { value, as_ } if matches!(&value.kind, ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Name(n) if n == "budget")) =>
            {
                let ExprKind::Call { args, .. } = &value.kind else {
                    unreachable!()
                };
                let spec = match self.scoped_budget(ctx, args) {
                    Ok(spec) => spec,
                    Err(message) => return self.err_at(ctx, value.span, "BudgetError", &message),
                };
                let acc = self.push_budget(spec, "with budget(...)".to_string(), None);
                let scope = Ctx {
                    module: ctx.module.clone(),
                    env: ctx.env.child(),
                };
                if let Some(n) = as_ {
                    scope.env.declare(n, Value::Struct(acc));
                }
                let result = self.exec_block(&scope, body);
                self.budget_stack.pop();
                result
            }
            WithHead::Expr { value, as_ } => {
                let v = self.eval(ctx, value)?;
                let mut previous_container = None;
                let activates_container =
                    matches!(&v, Value::Suite(suite) if suite.kw == SuiteKind::Container);
                if !activates_container {
                    let release = self
                        .methods
                        .get(&v.type_name())
                        .and_then(|methods| methods.get("release"));
                    if !matches!(release, Some((def, _)) if !def.effects.is_inferred()
                        && (def.params.is_empty() || matches!(def.params.as_slice(), [param] if param.name == "self")))
                    {
                        return self.err_at(
                            ctx,
                            value.span,
                            "TypeError",
                            "with resource requires Scoped.release() with an explicit effect row",
                        );
                    }
                }
                if let Value::Suite(suite) = &v {
                    if suite.kw == SuiteKind::Container {
                        previous_container = self.active_container.replace(suite.name.clone());
                    }
                }
                let scope = Ctx {
                    module: ctx.module.clone(),
                    env: ctx.env.child(),
                };
                if let Some(n) = as_ {
                    scope.env.declare(n, v.clone());
                }
                self.journal
                    .decision("resource.acquired", &[("type", v.type_name())]);
                self.task_owners.push(Vec::new());
                let result = self.exec_block(&scope, body);
                let result = self.finish_task_owner(result);
                let result = if activates_container {
                    result
                } else {
                    let release = Rc::new(BoundVal {
                        recv: v.clone(),
                        method: "release".to_string(),
                    });
                    let cleanup =
                        self.call_bound(ctx, &release, Vec::new(), Vec::new(), value.span);
                    self.journal.decision(
                        "resource.released",
                        &[
                            ("type", v.type_name()),
                            (
                                "status",
                                if cleanup.is_ok() { "ok" } else { "failed" }.to_string(),
                            ),
                        ],
                    );
                    match (result, cleanup) {
                        (result, Ok(_)) => result,
                        (Err(Flow::Error(mut original)), Err(Flow::Error(cleanup))) => {
                            original.add_field("release_error", cleanup.value);
                            Err(Flow::Error(original))
                        }
                        (
                            Err(Flow::Propagate(Value::Enum(mut result))),
                            Err(Flow::Error(cleanup)),
                        ) if result.enum_name == "Result" && result.variant == "Err" => {
                            let mut original = RtError::from_value(
                                result.payload.first().cloned().unwrap_or(Value::None),
                            );
                            original.add_field("release_error", cleanup.value);
                            // Preserve propagation, not a new release-only failure.
                            let value = Rc::make_mut(&mut result);
                            value.payload = vec![original.value];
                            Err(Flow::Propagate(Value::Enum(result)))
                        }
                        (_, Err(Flow::Error(cleanup))) => Err(Flow::Error(RtError::with_fields(
                            "ReleaseError",
                            "Scoped.release failed",
                            vec![("cause".to_string(), cleanup.value)],
                        ))),
                        (_, Err(other)) => Err(other),
                    }
                };
                if activates_container {
                    self.active_container = previous_container;
                }
                result
            }
        }
    }

    /// Evaluate a `pre=[...]`/`post=[...]` kwarg of `pipeline(...)` into a list
    /// of callable processor values.
    fn eval_pipeline_stage(
        &mut self,
        ctx: &Ctx,
        args: &CallArgs,
        key: &str,
    ) -> ExecResult<Vec<Value>> {
        let Some((_, expr)) = args.kwargs.iter().find(|(k, _)| k == key) else {
            return Ok(Vec::new());
        };
        match self.eval(ctx, expr)? {
            Value::List(items) => Ok(items.borrow().clone()),
            Value::Tuple(items) => Ok(items.to_vec()),
            other => Ok(vec![other]),
        }
    }

    pub fn exec_expect(
        &mut self,
        ctx: &Ctx,
        head: &ExpectHead,
        body: &Block,
        excepts: &[ExceptArm],
    ) -> ExecResult<()> {
        let scope = Ctx {
            module: ctx.module.clone(),
            env: ctx.env.child(),
        };
        // Evaluate the head; failures and Err(...) payloads route to arms.
        let head_err: Option<Value> = match head {
            ExpectHead::Bind { name, value } => match self.eval(&scope, value) {
                Ok(Value::Enum(en)) if en.enum_name == "Result" && en.variant == "Ok" => {
                    scope
                        .env
                        .declare(name, en.payload.first().cloned().unwrap_or(Value::None));
                    None
                }
                Ok(Value::Enum(en)) if en.enum_name == "Result" && en.variant == "Err" => {
                    Some(en.payload.first().cloned().unwrap_or(Value::None))
                }
                Ok(v) => {
                    scope.env.declare(name, v);
                    None
                }
                Err(Flow::Error(err)) => {
                    self.capture_error(&err);
                    Some(err.value)
                }
                Err(other) => return Err(other),
            },
            ExpectHead::Expr(e) => match self.eval(&scope, e) {
                Ok(value) => match self.checked_truth(&scope, e.span, &value) {
                    Ok(true) => None,
                    Ok(false) => Some(Value::error(
                        "SemanticsViolation",
                        format!(
                            "expect predicate failed: {}",
                            self.span_text(&scope.module, e.span)
                        ),
                    )),
                    Err(Flow::Error(err)) => {
                        self.capture_error(&err);
                        Some(err.value)
                    }
                    Err(other) => return Err(other),
                },
                Err(Flow::Error(err)) => {
                    self.capture_error(&err);
                    Some(err.value)
                }
                Err(other) => return Err(other),
            },
        };
        if let Some(errv) = head_err {
            return self.route_except(&scope, errv, excepts);
        }
        match self.exec_block(&scope, body) {
            Err(Flow::Error(err)) => {
                self.capture_error(&err);
                self.route_except(&scope, err.value, excepts)
            }
            other => other,
        }
    }

    fn route_except(&mut self, ctx: &Ctx, errv: Value, excepts: &[ExceptArm]) -> ExecResult<()> {
        if RtError::from_value(errv.clone())
            .suspension_kind()
            .is_some()
        {
            return Err(Flow::Error(RtError::from_value(errv)));
        }
        let kind = match &errv {
            Value::Error(e) => e.kind.clone(),
            other => other.type_name(),
        };
        for arm in excepts {
            let want = arm.error.last().map(String::as_str).unwrap_or("");
            if want == kind || want == "Error" {
                let scope = Ctx {
                    module: ctx.module.clone(),
                    env: ctx.env.child(),
                };
                if let Some(name) = &arm.as_ {
                    scope.env.declare(name, errv.clone());
                }
                self.journal.record("expect.caught", &[("kind", kind)]);
                return self.exec_block(&scope, &arm.body);
            }
        }
        Err(Flow::Error(RtError::from_value(errv)))
    }

    pub fn exec_emit(
        &mut self,
        ctx: &Ctx,
        event: &[String],
        args: &CallArgs,
        _span: Span,
    ) -> ExecResult<()> {
        let event_name = event.last().cloned().unwrap_or_default();
        // A declared `event` is the payload schema (§5.19): every keyword must
        // be a declared field, a field without a default is required, an
        // omitted field takes its default (evaluated in the event's module),
        // and a field's `where` refinement holds of the value (`value` bound).
        let schema = self
            .suites
            .get(&event_name)
            .filter(|info| info.decl.kw == SuiteKind::Event)
            .map(|info| {
                // `(name, default, where)`: a bare `n: int [where …]` field,
                // or a typed `tag: str = "x"` field with its default.
                let fields = info
                    .decl
                    .body
                    .iter()
                    .filter_map(|stmt| match &stmt.kind {
                        StmtKind::Field(field) => Some(EventField {
                            name: field.name.clone(),
                            default: field.default.clone(),
                            where_: field.where_.clone(),
                        }),
                        StmtKind::Assign {
                            target: AssignTarget::Name(name),
                            ty: Some(_),
                            value,
                            ..
                        } => Some(EventField {
                            name: name.clone(),
                            default: Some(value.clone()),
                            where_: None,
                        }),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                (info.module.clone(), fields)
            });
        if let Some((_, fields)) = &schema {
            for (key, _) in &args.kwargs {
                if !fields.iter().any(|field| &field.name == key) {
                    return self.err_at(
                        ctx,
                        _span,
                        "TypeError",
                        &format!("event {event_name} declares no field `{key}`"),
                    );
                }
            }
            for field in fields {
                if field.default.is_none() && !args.kwargs.iter().any(|(key, _)| key == &field.name)
                {
                    return self.err_at(
                        ctx,
                        _span,
                        "TypeError",
                        &format!("emit {event_name} is missing field `{}`", field.name),
                    );
                }
            }
        }
        let mut fields = BTreeMap::new();
        for (k, v) in &args.kwargs {
            fields.insert(k.clone(), self.eval(ctx, v)?);
        }
        if let Some((module, declared)) = &schema {
            let event_scope = Ctx {
                module: module.clone(),
                env: self.menv(module).child(),
            };
            for field in declared {
                if !fields.contains_key(&field.name) {
                    if let Some(default) = &field.default {
                        let value = self.eval(&event_scope, default)?;
                        fields.insert(field.name.clone(), value);
                    }
                }
                if let (Some(predicate), Some(value)) = (&field.where_, fields.get(&field.name)) {
                    let check = Ctx {
                        module: module.clone(),
                        env: event_scope.env.child(),
                    };
                    check.env.declare("value", value.clone());
                    if !self.eval_truth(&check, predicate)? {
                        return self.err_at(
                            ctx,
                            _span,
                            "ContractViolation",
                            &format!(
                                "emit {event_name}: field `{}` failed its where-clause",
                                field.name
                            ),
                        );
                    }
                }
            }
        }
        let payload = Value::Struct(Rc::new(StructVal {
            ty: event_name.clone(),
            fields: std::cell::RefCell::new(fields),
        }));
        self.journal.record_value("emit", &event_name, &payload);
        // Deliver synchronously to declared subscribers (events lite).
        let subs: Vec<(Rc<SuiteDecl>, String)> = self
            .suites
            .values()
            .filter(|s| {
                s.decl.kw == SuiteKind::Subscriber
                    && s.decl.on.as_ref().map_or(false, |on| {
                        on.last().map(String::as_str) == Some(event_name.as_str())
                    })
            })
            .map(|s| (s.decl.clone(), s.module.clone()))
            .collect();
        for (decl, module) in subs {
            let handle = decl.body.iter().find_map(|stmt| match &stmt.kind {
                StmtKind::Directive {
                    name,
                    args,
                    kwargs,
                    body: Some(body),
                } if name == &Directive::Handle => {
                    let bind = args
                        .first()
                        .and_then(|a| match &a.kind {
                            ExprKind::Name(n) => Some(n.clone()),
                            _ => None,
                        })
                        .unwrap_or_else(|| "event".to_string());
                    // `handle event !{fs.write("out/**")}:` — the handler's
                    // own effect row, scopes and `!{}` included.
                    let row = crate::effect_demand::directive_row(kwargs);
                    Some((bind, body.clone(), row))
                }
                _ => None,
            });
            if let Some((bind, body, row)) = handle {
                let scope = Ctx {
                    module: module.clone(),
                    env: self.menv(&module).child(),
                };
                scope.env.declare(&bind, payload.clone());
                // A declared row confines the handler exactly like a function's;
                // without one the handler runs under the emitter's frame.
                let confined = row.is_some();
                if let Some(row) = &row {
                    self.effect_scope_stack.push(
                        row.iter()
                            .map(|effect| (effect.path().to_string(), effect.scopes().to_vec()))
                            .collect(),
                    );
                    self.effect_stack
                        .push(row.iter().map(|effect| effect.path().to_string()).collect());
                }
                let outcome = self.exec_block(&scope, &body);
                if confined {
                    self.effect_stack.pop();
                    self.effect_scope_stack.pop();
                }
                match outcome {
                    Ok(()) | Err(Flow::Return(_)) => {}
                    Err(Flow::Error(err)) => {
                        // Subscriber isolation: journal, do not poison the emitter.
                        self.journal.record(
                            "subscriber.error",
                            &[("subscriber", decl.name.clone()), ("error", err.message())],
                        );
                    }
                    Err(Flow::Propagate(value)) => {
                        // A `?` that failed inside the handler ends it early. That is a subscriber
                        // failure like any other and must be isolated the same way — before this
                        // arm existed it fell through to the catch-all and poisoned the emitter.
                        self.journal.record(
                            "subscriber.error",
                            &[
                                ("subscriber", decl.name.clone()),
                                ("error", value.display()),
                            ],
                        );
                    }
                    Err(other) => return Err(other),
                }
                self.journal
                    .record("subscriber.handled", &[("subscriber", decl.name.clone())]);
            }
        }
        Ok(())
    }

    /// `supervise <scope>:` — a bounded, restart-first self-healing scope (§5.11).
    /// Runs the scope's executable work; on failure it captures the `trace`
    /// self-repair packet (§5.48), retries up to `restart limit=N` per entry
    /// (with `window=D`, additionally at most N restarts of this scope within
    /// any sliding window of D across entries), and — if all retries fail —
    /// runs the `heal` gauntlet (at most `attempts=N` per entry, one
    /// model-suggested patch each, every `require` gate journaled), then the
    /// `fallback <expr>` (recovering) or re-raises. Patch APPLICATION is governed
    /// by `[heal] apply` / `SEMA_HEAL_LIVE`: `staged` (default) records only —
    /// the runtime does not rewrite running code; `live` hot-swaps in-process;
    /// `persistent` additionally commits to the durable patch ledger. The
    /// clause shapes (`restart` options only with `limit=` required, one
    /// `fallback` expression, `heal` options plus a block) are closed by
    /// `crate::clauses` at check, load, REPL, and live patch.
    pub fn exec_supervise(&mut self, ctx: &Ctx, args: &[Expr], body: &Block) -> ExecResult<()> {
        let label = args
            .first()
            .map(|a| self.span_text(&ctx.module, a.span))
            .unwrap_or_default();
        self.journal
            .record("supervise.enter", &[("scope", label.clone())]);

        // Split config directives from the executable work.
        let mut restart_limit = 0i64;
        // `restart window=D` (§5.11): restarts are also counted across entries
        // of this scope within a sliding window of D, Erlang-supervisor style.
        let mut restart_window: Option<((String, u32), f64)> = None;
        let mut fallback: Option<Expr> = None;
        // The `heal` block's options (`attempts`/`window`) + its acceptance
        // gauntlet body (`require` gates + `rollout` stages), captured for the
        // gauntlet run if restarts are exhausted (§5.11 / RUNTIME §5.2).
        let mut heal: Option<(Span, &Vec<(String, Expr)>, Option<&Block>)> = None;
        let mut work: Vec<&Stmt> = Vec::new();
        for stmt in body {
            match &stmt.kind {
                StmtKind::Directive { name, kwargs, .. } if name == &Directive::Restart => {
                    for (key, e) in kwargs {
                        let value = self.clause_const(ctx, e).map_err(|message| {
                            Flow::Error(RtError::new(
                                "HealConfigError",
                                format!("`restart {key}=`: {message}"),
                            ))
                        })?;
                        match (key.as_str(), value) {
                            ("limit", crate::budget::Const::Int(n)) if n >= 0 => {
                                restart_limit = n as i64;
                            }
                            ("window", crate::budget::Const::Seconds(seconds)) if seconds > 0.0 => {
                                restart_window = Some(((ctx.module.clone(), stmt.span.start), seconds));
                            }
                            _ => {
                                return self.err_at(
                                    ctx,
                                    e.span,
                                    "HealConfigError",
                                    &format!("`restart {key}=` has the wrong kind of value (limit: integer, window: duration)"),
                                )
                            }
                        }
                    }
                }
                StmtKind::Directive { name, args, .. } if name == &Directive::Fallback => {
                    fallback = args.first().cloned();
                }
                StmtKind::Directive {
                    name, kwargs, body, ..
                } if name == &Directive::Heal => {
                    heal = Some((stmt.span, kwargs, body.as_ref()));
                }
                _ => work.push(stmt),
            }
        }
        let supervise_depth = self.begin_supervise_observation(
            ctx,
            args.first()
                .map(|a| a.span)
                .or_else(|| work.first().map(|s| s.span)),
            restart_limit,
        )?;
        let retry_span = work.first().map_or_else(Span::dummy, |stmt| stmt.span);
        let environment_snapshot = match crate::env::EnvSnapshot::capture(
            self.module_envs.values().chain(std::iter::once(&ctx.env)),
        ) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.finish_supervise_observation(supervise_depth, None)?;
                return self.err_at(ctx, retry_span, "RetrySnapshotError", &error);
            }
        };
        let circuit_snapshot = match self
            .circuit_stack
            .last()
            .map(crate::circuit::CircuitFrame::snapshot_attempt)
            .transpose()
        {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.finish_supervise_observation(supervise_depth, None)?;
                return self.err_at(ctx, retry_span, "RetrySnapshotError", &error);
            }
        };
        let next_task_id_snapshot = self.next_task_id;
        let task_counts_snapshot = self.task_spawn_counts.clone();
        let spawn_depth_snapshot = self.current_spawn_depth;
        let work_parent_snapshot = self.current_work_parent.clone();

        // Run the work, retrying on error up to `restart_limit` times.
        let mut attempt = 0i64;
        // Heal gauntlet attempts (`heal attempts=N`, §5.11): at most N gauntlet
        // attempts per supervise entry. Resolved once, at the first gauntlet
        // attempt, as a clause constant (a literal or a module constant — the
        // same rule as `restart limit=`/`window=`).
        let mut heal_budget: Option<i64> = None;
        let mut heal_attempts = 0i64;
        loop {
            self.task_owners.push(Vec::new());
            let mut exit = Ok(());
            for stmt in &work {
                match self.exec_stmt(ctx, stmt) {
                    Ok(()) => {}
                    Err(other) => {
                        exit = Err(other);
                        break;
                    }
                }
            }
            let failed = match self.finish_task_owner(exit) {
                Err(Flow::Error(error)) => Some(error),
                Err(other) => {
                    self.finish_supervise_observation(supervise_depth, None)?;
                    return Err(other);
                }
                Ok(()) => None,
            };
            let Some(err) = failed else {
                if attempt > 0 {
                    self.journal.record(
                        "supervise.recovered",
                        &[("scope", label.clone()), ("attempt", attempt.to_string())],
                    );
                }
                self.finish_supervise_observation(supervise_depth, None)?;
                return Ok(());
            };
            let error_kind = err.kind();
            if err.suspension_kind().is_some() {
                self.finish_supervise_observation(supervise_depth, Some(&err))?;
                return Err(Flow::Error(err));
            }
            // Capture the repair packet and record the failure.
            self.capture_error(&err);
            self.journal.record(
                "supervise.failure",
                &[
                    ("scope", label.clone()),
                    ("attempt", attempt.to_string()),
                    ("error", format!("{error_kind}: {}", err.message())),
                ],
            );
            self.record_supervise_attempt_failure(supervise_depth, &err)?;
            environment_snapshot.rollback();
            if let (Some(frame), Some(snapshot)) =
                (self.circuit_stack.last_mut(), circuit_snapshot.as_ref())
            {
                if let Err(error) = frame.rollback_attempt(snapshot) {
                    self.finish_supervise_observation(supervise_depth, Some(&err))?;
                    return self.err_at(ctx, retry_span, "RetryRollbackError", &error);
                }
            }
            self.next_task_id = next_task_id_snapshot;
            self.task_spawn_counts.clone_from(&task_counts_snapshot);
            self.current_spawn_depth = spawn_depth_snapshot;
            self.current_work_parent.clone_from(&work_parent_snapshot);
            let (frames, mutable_values) = environment_snapshot.counts();
            self.journal.record(
                "supervise.rollback",
                &[
                    ("scope", label.clone()),
                    ("attempt", attempt.to_string()),
                    ("frames", frames.to_string()),
                    ("mutable_values", mutable_values.to_string()),
                    ("boundary", "runtime_state".to_string()),
                ],
            );
            // Restart first (transient-fault assumption) — a governed decision.
            // `limit=N` caps the restarts of this entry; `window=D` additionally
            // caps the restarts of this scope across entries, so a fault slower
            // than D/N still stops after N restarts per entry.
            let restart_allowed = attempt < restart_limit
                && match &restart_window {
                    Some((key, window)) => {
                        self.window_admits(key.clone(), *window, restart_limit as u64)
                    }
                    None => true,
                };
            if restart_allowed {
                attempt += 1;
                self.journal.decision(
                    "restart",
                    &[
                        ("scope", label.clone()),
                        ("attempt", attempt.to_string()),
                        ("of", restart_limit.to_string()),
                    ],
                );
                self.record_supervise_retry(supervise_depth, true)?;
                continue;
            }
            // Restarts exhausted → last resort: the governed self-heal gauntlet.
            // It proposes a patch and evaluates every acceptance gate. When live
            // patching is enabled (`[heal] apply = "live"`) and all gates hold, it
            // hot-swaps the running code and we RE-RUN the work once with the
            // patched version. Otherwise the patch is staged and the run recovers
            // via `fallback` (applying to running code stays the external path).
            if let Some((heal_span, kwargs, hbody)) = heal {
                // Resolve the budget once, at the first gauntlet attempt.
                let budget = match heal_budget {
                    Some(budget) => budget,
                    None => {
                        let budget = match kwargs.iter().find(|(k, _)| k == "attempts") {
                            Some((_, expr)) => match self.clause_const(ctx, expr) {
                                Ok(crate::budget::Const::Int(n)) if n >= 1 => i64::try_from(n).unwrap_or(i64::MAX),
                                _ => {
                                    return self.err_at(
                                        ctx,
                                        expr.span,
                                        "HealConfigError",
                                        "`heal attempts=` must be a positive integer (the maximum gauntlet attempts per supervise entry)",
                                    )
                                }
                            },
                            None => 1,
                        };
                        heal_budget = Some(budget);
                        budget
                    }
                };
                // `heal window=D`: attempts are also counted across entries of
                // this scope within a sliding window of D.
                let heal_window = match kwargs.iter().find(|(k, _)| k == "window") {
                    Some((_, expr)) => match self.clause_const(ctx, expr) {
                        Ok(crate::budget::Const::Seconds(seconds)) if seconds > 0.0 => {
                            Some(seconds)
                        }
                        _ => {
                            return self.err_at(
                                ctx,
                                expr.span,
                                "HealConfigError",
                                "`heal window=` must be a positive duration (e.g. `window=1h`)",
                            )
                        }
                    },
                    None => None,
                };
                let heal_allowed = heal_attempts < budget
                    && match heal_window {
                        Some(window) => self.window_admits(
                            (ctx.module.clone(), heal_span.start),
                            window,
                            budget as u64,
                        ),
                        None => true,
                    };
                if heal_allowed {
                    heal_attempts += 1;
                    if self.run_heal_gauntlet(ctx, &label, kwargs, hbody, budget, heal_attempts)? {
                        self.journal.decision(
                            "heal",
                            &[
                                ("scope", label.clone()),
                                ("verdict", "applied".to_string()),
                                ("action", "retry".to_string()),
                                ("attempt", heal_attempts.to_string()),
                                ("of", budget.to_string()),
                            ],
                        );
                        self.record_supervise_retry(supervise_depth, false)?;
                        continue; // re-run the work with the hot-swapped code
                    }
                }
            }
            self.finish_supervise_observation(supervise_depth, Some(&err))?;
            if let Some(fb) = &fallback {
                let v = self.eval(ctx, fb)?;
                self.journal.decision(
                    "fallback",
                    &[
                        ("scope", label.clone()),
                        ("value", crate::interp::preview(&v.display(), 96)),
                    ],
                );
                return Err(Flow::Return(v));
            }
            return Err(Flow::Error(err));
        }
    }

    /// Run the `heal` acceptance gauntlet after restarts are exhausted (§5.11).
    /// The healer proposes a minimal fix, then every `require` gate is evaluated
    /// and journaled; if all hold, the patch is recorded as a **substantial
    /// modification** (EU AI Act Art. 12(a)) and its rollout stages are logged.
    ///
    /// Returns `true` iff the patch was **applied live** — i.e. `[heal] apply =
    /// "live"` is set, all gates held, and the proposed source parsed and
    /// hot-swapped into the running module. Otherwise the patch is *staged* and
    /// the caller recovers via `fallback` (application stays the external path).
    fn run_heal_gauntlet(
        &mut self,
        ctx: &Ctx,
        scope: &str,
        kwargs: &[(String, Expr)],
        body: Option<&Block>,
        budget: i64,
        attempt: i64,
    ) -> ExecResult<bool> {
        // `budget` is the resolved `attempts=` cap (resolved once per
        // supervise entry by the caller, which also enforced `window=`); the
        // window is journaled as its source text.
        let window = kwargs
            .iter()
            .find(|(k, _)| k == "window")
            .map(|(_, e)| self.span_text(&ctx.module, e.span))
            .unwrap_or_default();
        self.journal.decision(
            "heal",
            &[
                ("scope", scope.to_string()),
                ("verdict", "attempt".to_string()),
                ("attempt", attempt.to_string()),
                ("attempts", budget.to_string()),
                ("window", window),
            ],
        );
        // The healer proposes the minimal fix (model-backed, bounded).
        let patch_source = self.emit_heal_suggestion(ctx, scope)?;

        // Evaluate the acceptance gauntlet: every `require` gate must hold.
        let mut all_pass = true;
        let mut stages = "shadow -> canary -> full".to_string();
        if let Some(b) = body {
            for stmt in b {
                match &stmt.kind {
                    StmtKind::Require(expr) => {
                        let gate = self.span_text(&ctx.module, expr.span);
                        let (result, error) = match self.eval_truth(ctx, expr) {
                            Ok(true) => ("pass", None),
                            Ok(false) => ("fail", None),
                            Err(Flow::Error(err)) => {
                                ("error", Some(format!("{}: {}", err.kind(), err.message())))
                            }
                            Err(flow) => return Err(flow),
                        };
                        self.journal.decision(
                            "heal.gate",
                            &[
                                ("scope", scope.to_string()),
                                ("gate", gate),
                                ("result", result.to_string()),
                                ("error", error.unwrap_or_default()),
                            ],
                        );
                        if result != "pass" {
                            all_pass = false;
                        }
                    }
                    StmtKind::Directive { name, .. } if name == &Directive::Rollout => {
                        let raw = self.span_text(&ctx.module, stmt.span);
                        let r = raw.trim_start_matches("rollout").trim().to_string();
                        if !r.is_empty() {
                            stages = r;
                        }
                    }
                    _ => {}
                }
            }
        }
        if !all_pass {
            self.journal.decision(
                "heal",
                &[
                    ("scope", scope.to_string()),
                    ("verdict", "rejected".to_string()),
                    (
                        "reason",
                        "a required acceptance gate did not hold".to_string(),
                    ),
                ],
            );
            return Ok(false);
        }
        // Every gate held. In `live` mode, hot-swap the proposed source into the
        // running module — the runtime rewrites its own code. Otherwise stage it.
        let mut applied = false;
        if self.live_patch_enabled() && !patch_source.trim().is_empty() {
            // Persists to the durable ledger too when `apply = persistent`.
            if let Ok(n) = self.apply_live_patch(&ctx.module, &patch_source, "heal") {
                applied = n > 0;
            }
        }
        let status = if applied { "applied" } else { "staged" };
        self.journal.modification(
            "heal.patch",
            &[
                ("scope", scope.to_string()),
                ("verdict", "accepted".to_string()),
                ("rollout", stages.clone()),
                ("status", status.to_string()),
            ],
        );
        for stage in stages.split("->") {
            self.journal.decision(
                "heal.rollout",
                &[
                    ("scope", scope.to_string()),
                    ("stage", stage.trim().to_string()),
                ],
            );
        }
        Ok(applied)
    }

    /// Hand the captured repair packet to a configured heal/generate model and
    /// journal + return its suggested fix (bounded, best-effort). The suggestion
    /// is what the gauntlet installs in `live` mode.
    fn emit_heal_suggestion(&mut self, ctx: &Ctx, scope: &str) -> ExecResult<String> {
        let packet = match self.build_trace() {
            Value::Struct(t) => t
                .fields
                .borrow()
                .get("markdown")
                .map(Value::text)
                .unwrap_or_default(),
            _ => String::new(),
        };
        if packet.is_empty() {
            return Ok(String::new());
        }
        let prompt =
            format!("A supervised Sema scope failed. Propose the minimal fix.\n\n{packet}");
        crate::prelude::authorize_configured_model(
            self,
            ctx,
            Span::dummy(),
            "generate",
            "generate",
        )?;
        let suggestion = self.agent_generate_observed(ctx, Span::dummy(), &prompt, 128, || {
            "(configure [models] generate for a heal suggestion)".to_string()
        })?;
        self.journal.decision(
            "heal.suggestion",
            &[
                ("scope", scope.to_string()),
                ("patch_preview", crate::interp::preview(&suggestion, 160)),
            ],
        );
        Ok(suggestion)
    }

    pub fn exec_directive(
        &mut self,
        ctx: &Ctx,
        name: &Directive,
        args: &[Expr],
        kwargs: &[(String, Expr)],
        body: Option<&Block>,
        span: Span,
    ) -> ExecResult<()> {
        // `crate::clauses` closes every shape at check, load, REPL, and live
        // patch; these guards keep a bypassing path loud rather than inert.
        match (name, body) {
            (Directive::Supervise, Some(body)) => self.exec_supervise(ctx, args, body),
            (Directive::Scope, Some(body)) if args.is_empty() && kwargs.is_empty() => {
                self.task_owners.push(Vec::new());
                let result = self.exec_block(ctx, body);
                self.finish_task_owner(result)
            }
            (Directive::Role | Directive::Text, _) if self.template_sink.is_none() => self.err_at(
                ctx,
                span,
                "ClauseError",
                &format!("`{name}` writes a `template`'s messages; outside a template body nothing reads it"),
            ),
            (Directive::Role, _) => {
                let role = args
                    .first()
                    .map(|a| self.span_text(&ctx.module, a.span))
                    .unwrap_or_else(|| "user".into());
                if self.template_sink.is_some() {
                    let prev = self
                        .template_sink
                        .as_ref()
                        .map(|(r, _)| r.clone())
                        .unwrap_or_default();
                    if let Some(sink) = self.template_sink.as_mut() {
                        sink.0 = role;
                    }
                    if let Some(body) = body {
                        self.exec_block(ctx, body)?;
                    }
                    if let Some(sink) = self.template_sink.as_mut() {
                        sink.0 = prev;
                    }
                }
                Ok(())
            }
            (Directive::Text, _) => {
                if self.template_sink.is_some() {
                    let v = match args.first() {
                        Some(e) => self.eval(ctx, e)?.text(),
                        None => String::new(),
                    };
                    if let Some((role, lines)) = self.template_sink.as_mut() {
                        lines.push((role.clone(), v));
                    }
                }
                Ok(())
            }
            // Neurosymbolic constraint solving (§5.51): `solve:` / `solve all:`.
            (Directive::Solve, Some(body)) => {
                let all = args
                    .iter()
                    .any(|a| matches!(&a.kind, ExprKind::Name(n) if n == "all"));
                self.exec_solve(ctx, body, all, span)
            }
            (Directive::Supervise | Directive::Scope | Directive::Solve, _) => self.err_at(
                ctx,
                span,
                "ClauseError",
                &format!("`{name}` takes a block (and `scope` no arguments); without it nothing runs"),
            ),
            // `budget`/`use` are read at the call boundary of the agent,
            // circuit, or simulate def whose top-level clause they are; running
            // that body passes over them.
            (Directive::Budget | Directive::Use, _) => {
                self.journal
                    .record("directive", &[("name", name.to_string())]);
                Ok(())
            }
            // Every other clause is consumed by its owning construct without
            // being executed (`solve:` reads `var`/`constraint`, `supervise:`
            // splits off `restart`/`fallback`/`heal`, `heal:` reads `rollout`),
            // and an inert word is read by nothing: executing one means it sits
            // where nothing reads it (D152).
            (other, _) => {
                let reason = match other.handling() {
                    DirectiveHandling::Clause => "it is a clause of another construct, which reads it only as its own line",
                    DirectiveHandling::Executed | DirectiveHandling::Inert => "nothing reads it",
                };
                self.err_at(
                    ctx,
                    span,
                    "ClauseError",
                    &format!("`{other}` is not a statement here; {reason}"),
                )
            }
        }
    }

    // ------------------------------------------------------------------
    // Templates and contexts
    // ------------------------------------------------------------------

    pub fn eval_template(&mut self, name: &str, args: Vec<Value>) -> ExecResult<Value> {
        let (decl, module) = match self.suites.get(name) {
            Some(info) => (info.decl.clone(), info.module.clone()),
            None => {
                return Err(Flow::Error(RtError::new(
                    "NameError",
                    format!("unknown template {name}"),
                )))
            }
        };
        let ctx = Ctx {
            module: module.clone(),
            env: self.menv(&module).child(),
        };
        // The parser stores the template signature as a sig-only __head def.
        let params: Vec<Param> = decl
            .body
            .iter()
            .find_map(|s| match &s.kind {
                StmtKind::Def(d) if d.name == "__head" => Some(d.params.clone()),
                _ => None,
            })
            .unwrap_or_default();
        for (p, v) in params.iter().zip(args) {
            ctx.env.declare(&p.name, v);
        }
        let saved = self.template_sink.take();
        self.template_sink = Some(("system".into(), Vec::new()));
        let mut deferred: Vec<Expr> = Vec::new();
        let mut run = || -> ExecResult<()> {
            for stmt in &decl.body {
                match &stmt.kind {
                    StmtKind::Def(_) => {}
                    StmtKind::Ensure(e) | StmtKind::Check(e) => deferred.push(e.clone()),
                    _ => self.exec_stmt(&ctx, stmt)?,
                }
            }
            Ok(())
        };
        let result = run();
        let lines = self
            .template_sink
            .take()
            .map(|(_, lines)| lines)
            .unwrap_or_default();
        self.template_sink = saved;
        result?;
        let prompt = Value::Prompt(Rc::new(PromptVal { lines }));
        ctx.env.declare("prompt", prompt.clone());
        for e in &deferred {
            if crate::totality::is_total_claim(e) {
                return self.err_at(
                    &ctx,
                    e.span,
                    "ContractViolation",
                    "`ensure total` is a def signature contract (§3.6); it has no meaning in a template suite",
                );
            }
            if matches!(e.kind, ExprKind::Semantics(_)) {
                self.run_check(&ctx, e)?;
            } else if !self.eval_truth(&ctx, e)? {
                return self.err_at(
                    &ctx,
                    e.span,
                    "ContractViolation",
                    &format!("template {name} postcondition failed"),
                );
            }
        }
        // Prompt-composition lints (§5.14): journal every render with its roles +
        // token estimate, and surface warnings (duplicate/missing/misordered
        // roles, empty lines) so a wrong prompt is caught before the model call.
        // Under strict mode a warning is a hard degradation, not just a log.
        if let Value::Prompt(p) = &prompt {
            let warnings = p.warnings();
            self.journal.record(
                "template",
                &[
                    ("name", name.to_string()),
                    ("roles", p.roles().join("|")),
                    ("tokens", self.count_tokens(&p.text()).to_string()),
                    ("warnings", warnings.len().to_string()),
                ],
            );
            for warn in &warnings {
                self.degrade(
                    &ctx,
                    Span::dummy(),
                    "PromptComposition",
                    &format!("template {name}: {warn}"),
                )?;
            }
        }
        Ok(prompt)
    }

    /// `use context Ctx.transition(args)` from a simulate def: execute the
    /// matching transition (slot replacement via templates + contracts). An
    /// unknown context or transition is a typed `NameError`, never a no-op
    /// (`crate::clauses` rejects it statically when the context is local).
    pub fn run_context_transition(
        &mut self,
        caller: &Ctx,
        context_name: &str,
        transition: &str,
        call_args: &CallArgs,
    ) -> ExecResult<Value> {
        let Some(info) = self
            .suites
            .get(context_name)
            .filter(|info| info.decl.kw == SuiteKind::Context)
        else {
            return Err(Flow::Error(RtError::new(
                "NameError",
                format!("`use context {context_name}.{transition}(...)`: no context `{context_name}` is declared"),
            )));
        };
        let decl = info.decl.clone();
        let module = info.module.clone();
        let mut fields = BTreeMap::new();
        fields.insert("name".to_string(), Value::str(context_name));
        // The first declared `state` is the initial state (`idle` when the
        // context declares none).
        let initial = decl
            .body
            .iter()
            .find_map(|stmt| match &stmt.kind {
                StmtKind::Directive {
                    name: Directive::State,
                    args,
                    ..
                } => {
                    let mut first = args.first()?;
                    while let ExprKind::Binary { left, .. } = &first.kind {
                        first = left;
                    }
                    match &first.kind {
                        ExprKind::Name(state) => Some(state.clone()),
                        _ => None,
                    }
                }
                _ => None,
            })
            .unwrap_or_else(|| "idle".to_string());
        // Validate the source gate before slot initialization, replacements,
        // contracts, or any other context work can produce effects.
        let target = decl.body.iter().find(|stmt| match &stmt.kind {
            StmtKind::Directive { name: Directive::Transition, args, kwargs, .. } => {
                let Some((_, on)) = kwargs.iter().find(|(key, _)| key == "on") else { return false };
                let event = match &on.kind { ExprKind::Call { func, .. } => &func.kind, _ => &on.kind };
                matches!(event, ExprKind::Name(name) if name == transition)
                    && matches!(args.first().map(|e| &e.kind), Some(ExprKind::Name(state)) if state == &initial)
            }
            _ => false,
        });
        let Some(target) = target else {
            return self.err_at(
                caller,
                Span::dummy(),
                "ProtocolViolation",
                &format!("context transition `{transition}` cannot run from state `{initial}`"),
            );
        };
        fields.insert("state".to_string(), Value::str(initial));
        let self_val = Value::Struct(Rc::new(StructVal {
            ty: context_name.to_string(),
            fields: std::cell::RefCell::new(fields),
        }));
        // Context-level slots (evaluated in the context's module).
        let mctx = Ctx {
            module: module.clone(),
            env: self.menv(&module).child(),
        };
        for stmt in &decl.body {
            if let StmtKind::Directive {
                name, args, kwargs, ..
            } = &stmt.kind
            {
                // `slot <name> = <expr>` parses as the one keyword pair
                // `(name, expr)`; the shape is enforced by `crate::clauses`.
                if name == &Directive::Slot && args.is_empty() {
                    if let Some((slot_name, expr)) = kwargs.first() {
                        let v = self.eval(&mctx, expr)?;
                        if let Value::Struct(s) = &self_val {
                            s.fields.borrow_mut().insert(format!("slot_{slot_name}"), v);
                        }
                    }
                }
            }
        }
        // Execute exactly the source-and-event declaration selected above.
        for stmt in std::iter::once(target) {
            if let StmtKind::Directive {
                name,
                kwargs,
                body: Some(body),
                ..
            } = &stmt.kind
            {
                if name != &Directive::Transition {
                    continue;
                }
                // `on <event>` or `on <event>(params)`: match the event name.
                let on = kwargs
                    .iter()
                    .find(|(k, _)| k == "on")
                    .map(|(_, e)| match &e.kind {
                        ExprKind::Call { func, .. } => func.as_ref(),
                        _ => e,
                    });
                if !matches!(on.map(|e| &e.kind), Some(ExprKind::Name(event)) if event == transition)
                {
                    continue;
                }
                let to = kwargs
                    .iter()
                    .find(|(k, _)| k == "->")
                    .map(|(_, e)| self.span_text(&module, e.span))
                    .unwrap_or_default();
                let scope = Ctx {
                    module: module.clone(),
                    env: self.menv(&module).child(),
                };
                scope.env.declare("self", self_val.clone());
                let params = body
                    .iter()
                    .find_map(|statement| match &statement.kind {
                        StmtKind::Def(head) if head.name == "__head" => {
                            Some(head.params.as_slice())
                        }
                        _ => None,
                    })
                    .unwrap_or(&[]);
                let values = self.eval_seq(caller, &call_args.args)?;
                let mut keywords = Vec::with_capacity(call_args.kwargs.len());
                for (name, expr) in &call_args.kwargs {
                    keywords.push((name.clone(), self.eval(caller, expr)?));
                }
                self.bind_params(&scope, params, values, keywords, transition)?;
                for tstmt in body {
                    match &tstmt.kind {
                        // `replace slot <name> = <expr>`: the `slot` word, then
                        // the `(name, expr)` keyword pair.
                        StmtKind::Directive { name, kwargs, .. } if name == &Directive::Replace => {
                            if let Some((slot_name, expr)) = kwargs.first() {
                                let v = self.eval(&scope, expr)?;
                                if let Value::Struct(s) = &self_val {
                                    self.ensure_acyclic_mutation(
                                        &scope, tstmt.span, &self_val, &v,
                                    )?;
                                    s.fields.borrow_mut().insert(format!("slot_{slot_name}"), v);
                                }
                            }
                        }
                        StmtKind::Ensure(e) if crate::totality::is_total_claim(e) => {
                            return self.err_at(
                                &scope,
                                e.span,
                                "ContractViolation",
                                "`ensure total` is a def signature contract (§3.6); it has no meaning in a context transition",
                            );
                        }
                        StmtKind::Ensure(e) => {
                            if !self.eval_truth(&scope, e)? {
                                return self.err_at(
                                    &scope,
                                    e.span,
                                    "ContractViolation",
                                    &format!("context {context_name} transition contract failed"),
                                );
                            }
                        }
                        StmtKind::Check(e) => self.run_check(&scope, e)?,
                        _ => {}
                    }
                }
                if let Value::Struct(s) = &self_val {
                    s.fields
                        .borrow_mut()
                        .insert("state".into(), Value::str(to.clone()));
                }
                self.journal.record(
                    "context.transition",
                    &[
                        ("context", context_name.to_string()),
                        ("on", transition.to_string()),
                        ("to", to),
                    ],
                );
                return Ok(self_val);
            }
        }
        Err(Flow::Error(RtError::new(
            "NameError",
            format!("context `{context_name}` has no transition `on {transition}(...)`"),
        )))
    }

    // ------------------------------------------------------------------
    // Dependency injection
    // ------------------------------------------------------------------

    pub fn di_resolve(
        &mut self,
        ctx: &Ctx,
        ty_name: &str,
        named: Option<&str>,
        span: Span,
    ) -> ExecResult<Value> {
        let key = format!("{ty_name}#{}", named.unwrap_or(""));
        if let Some(v) = self.di_cache.get(&key) {
            return Ok(v.clone());
        }
        let resolved = self.di_resolve_uncached(ctx, ty_name, named, span)?;
        self.di_cache.insert(key, resolved.clone());
        self.journal.record(
            "di.resolve",
            &[
                ("type", ty_name.to_string()),
                ("named", named.unwrap_or("").to_string()),
            ],
        );
        Ok(resolved)
    }

    fn di_resolve_uncached(
        &mut self,
        ctx: &Ctx,
        ty_name: &str,
        named: Option<&str>,
        span: Span,
    ) -> ExecResult<Value> {
        if named.is_none() {
            if let Some(info) = self.suites.get(ty_name) {
                match info.decl.kw {
                    SuiteKind::Component => {
                        let (decl, module) = (info.decl.clone(), info.module.clone());
                        return self.build_component(ctx, &decl, &module, span);
                    }
                    SuiteKind::Config | SuiteKind::Args => return self.suite_instance(ty_name),
                    _ => {}
                }
            }
        }
        // Container binds: `bind Type [named "x"] [= provider(...)]`.
        let container_names: Vec<String> = match &self.active_container {
            Some(c) => vec![c.clone()],
            None => self
                .suites
                .values()
                .filter(|s| s.decl.kw == SuiteKind::Container)
                .map(|s| s.decl.name.clone())
                .collect(),
        };
        for cname in container_names {
            let Some(info) = self.suites.get(&cname) else {
                continue;
            };
            if info.decl.kw != SuiteKind::Container {
                continue;
            }
            let (decl, module) = (info.decl.clone(), info.module.clone());
            let mctx = Ctx {
                module: module.clone(),
                env: self.menv(&module).child(),
            };
            for stmt in &decl.body {
                let StmtKind::Directive {
                    name, args, kwargs, ..
                } = &stmt.kind
                else {
                    continue;
                };
                if name != &Directive::Bind {
                    continue;
                }
                let bound_ty = args.first().and_then(|a| match &a.kind {
                    ExprKind::Name(n) => Some(n.clone()),
                    _ => None,
                });
                if bound_ty.as_deref() != Some(ty_name) {
                    continue;
                }
                let bind_named = args.iter().enumerate().find_map(|(i, a)| match &a.kind {
                    ExprKind::Name(n) if n == "named" => {
                        args.get(i + 1).and_then(|next| match &next.kind {
                            ExprKind::Lit(Lit::Str(s)) => Some(s.clone()),
                            _ => None,
                        })
                    }
                    _ => None,
                });
                if bind_named.as_deref() != named {
                    continue;
                }
                if let Some((_, expr)) = kwargs.iter().find(|(k, _)| k == "=") {
                    return self.eval(&mctx, expr);
                }
                // `bind LedgerRuntime lifetime scoped(run)` without provider:
                // fall back to component construction.
                if let Some(info) = self.suites.get(ty_name) {
                    if info.decl.kw == SuiteKind::Component {
                        let (d, m) = (info.decl.clone(), info.module.clone());
                        return self.build_component(ctx, &d, &m, span);
                    }
                }
            }
        }
        self.err_at(
            ctx,
            span,
            "InjectionError",
            &format!("no binding for {ty_name} named {named:?}"),
        )
    }

    fn build_component(
        &mut self,
        ctx: &Ctx,
        decl: &Rc<SuiteDecl>,
        _module: &str,
        span: Span,
    ) -> ExecResult<Value> {
        let mut fields = BTreeMap::new();
        for stmt in &decl.body {
            if let StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } = &stmt.kind
            {
                if name == &Directive::Inject {
                    for field_stmt in body {
                        if let StmtKind::Field(f) = &field_stmt.kind {
                            let ty = type_last_name(&f.ty);

                            let v = self.di_resolve(ctx, &ty, f.named.as_deref(), span)?;
                            fields.insert(f.name.clone(), v);
                        }
                    }
                }
            }
        }
        Ok(Value::Struct(Rc::new(StructVal {
            ty: decl.name.clone(),
            fields: std::cell::RefCell::new(fields),
        })))
    }

    fn instantiate_active_args(&mut self) -> ExecResult<()> {
        let Some(container_name) = self.active_container.clone() else {
            return Ok(());
        };
        let Some(container) = self.suites.get(&container_name) else {
            return Ok(());
        };
        let body = container.decl.body.clone();
        for statement in &body {
            let StmtKind::Directive { name, args, .. } = &statement.kind else {
                continue;
            };
            // `args A` and `config C` are instantiated (loaded and validated)
            // when the container is entered, so a bad source fails up front.
            if !matches!(name, Directive::Args | Directive::Config) {
                continue;
            }
            let Some(Expr {
                kind: ExprKind::Name(args_name),
                ..
            }) = args.first()
            else {
                return Err(Flow::Error(RtError::new(
                    "ArgParseError",
                    format!("container {container_name} has an invalid `{name}` declaration"),
                )));
            };
            self.suite_instance(args_name)?;
        }
        Ok(())
    }

    /// Config/args suite instance (cached). Field defaults + group nesting;
    /// `source` directives are inert in tier-0 (defaults only, by design).
    pub fn suite_instance(&mut self, name: &str) -> ExecResult<Value> {
        let key = format!("suite#{name}");
        if let Some(v) = self.di_cache.get(&key) {
            return Ok(v.clone());
        }
        let (decl, module) = match self.suites.get(name) {
            Some(info) => (info.decl.clone(), info.module.clone()),
            None => {
                return Err(Flow::Error(RtError::new(
                    "NameError",
                    format!("unknown suite {name}"),
                )))
            }
        };
        let ctx = Ctx {
            module: module.clone(),
            env: self.menv(&module).child(),
        };
        let v = self.build_config_group(
            &ctx,
            name,
            &decl.body,
            &ConfigOverlay::default(),
            decl.kw == SuiteKind::Config,
        )?;
        self.di_cache.insert(key, v.clone());
        Ok(v)
    }

    fn eval_config_default(
        &mut self,
        ctx: &Ctx,
        ty: &Type,
        default: &Expr,
        span: Span,
    ) -> ExecResult<Value> {
        let Some((option, repeated, template)) = typed_arg_option(ty, default) else {
            return self.eval(ctx, default);
        };
        let parsed = if repeated {
            crate::prelude::cli_collection_option(&self.program_args, option, &template)
        } else {
            crate::prelude::cli_typed_option(&self.program_args, option, Value::None, &template)
        };
        match parsed {
            Ok(value) => Ok(value),
            Err(error) => self.err_at(ctx, span, "ArgParseError", &error),
        }
    }

    fn build_config_group(
        &mut self,
        ctx: &Ctx,
        ty: &str,
        body: &Block,
        inherited: &ConfigOverlay,
        is_config: bool,
    ) -> ExecResult<Value> {
        // 1. Build this level's overlay from its `source` directives. File sources
        //    (yaml/json/toml) are kept apart from env/cli so an unknown *file* key
        //    can be flagged (a typo guard); env/cli overlay only declared paths.
        let mut file_here: Option<Value> = None;
        let mut over_here: Option<Value> = None;
        for stmt in body {
            if let StmtKind::Directive {
                name, args, kwargs, ..
            } = &stmt.kind
            {
                if name == &Directive::Source {
                    let loaded = self.load_source(ctx, args, stmt.span)?;
                    // `source ... as <alias>` nests the overlay under <alias>, so
                    // multiple sources/configs never collide at the root.
                    let loaded = match (source_alias(kwargs), loaded) {
                        (Some(a), Some(v)) => {
                            Some(Value::dict(std::collections::BTreeMap::from([(a, v)])))
                        }
                        (_, other) => other,
                    };
                    match source_kind(args).as_str() {
                        "env" | "cli" => {
                            over_here = match merge_over(over_here.take(), loaded) {
                                Ok(value) => value,
                                Err(error) => {
                                    return self.err_at(
                                        ctx,
                                        stmt.span,
                                        "ConfigValidationError",
                                        &error,
                                    )
                                }
                            }
                        }
                        _ => {
                            file_here = match merge_over(file_here.take(), loaded) {
                                Ok(value) => value,
                                Err(error) => {
                                    return self.err_at(
                                        ctx,
                                        stmt.span,
                                        "ConfigValidationError",
                                        &error,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
        // `file` (defaults-excluded file subtree) drives ONLY the unknown-key
        // check. Values come from `merged`: the parent overlay with this level's
        // own sources folded on top (env/cli over file). Never re-fold the parent
        // file here, or it would out-rank an env override inherited from above.
        let merge_span = body.first().map_or(Span::dummy(), |stmt| stmt.span);
        let file = match merge_over(inherited.file.clone(), file_here.clone()) {
            Ok(value) => value,
            Err(error) => return self.err_at(ctx, merge_span, "ConfigValidationError", &error),
        };
        let local = match merge_over(file_here, over_here) {
            Ok(value) => value,
            Err(error) => return self.err_at(ctx, merge_span, "ConfigValidationError", &error),
        };
        let merged = match merge_over(inherited.merged.clone(), local) {
            Ok(value) => value,
            Err(error) => return self.err_at(ctx, merge_span, "ConfigValidationError", &error),
        };

        // 2. Materialize fields, applying the overlay (env/cli > file > default)
        //    and validating each `where`-clause on the FINAL (overlaid) value.
        let scope = Ctx {
            module: ctx.module.clone(),
            env: ctx.env.child(),
        };
        let mut fields: BTreeMap<String, Value> = BTreeMap::new();
        let mut declared: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut requires: Vec<Expr> = Vec::new();
        for stmt in body {
            match &stmt.kind {
                StmtKind::Field(f) => {
                    let default = match &f.default {
                        Some(default) => {
                            self.eval_config_default(&scope, &f.ty, default, stmt.span)?
                        }
                        None => Value::None,
                    };
                    let v = match ov_child(&merged, &f.name) {
                        Some(x) => match coerce(x, &default) {
                            Ok(cv) => cv,
                            Err(e) => {
                                return self.err_at(
                                    &scope,
                                    stmt.span,
                                    "ConfigValidationError",
                                    &format!("config field {}.{}: {e}", ty, f.name),
                                )
                            }
                        },
                        None => default,
                    };
                    if let Some(w) = &f.where_ {
                        if !matches!(v, Value::None) {
                            let wscope = Ctx {
                                module: scope.module.clone(),
                                env: scope.env.child(),
                            };
                            wscope.env.declare("value", v.clone());
                            if !self.eval_truth(&wscope, w)? {
                                return self.err_at(
                                    &wscope,
                                    w.span,
                                    "ConfigValidationError",
                                    &format!(
                                        "config field {}.{} failed its where-clause",
                                        ty, f.name
                                    ),
                                );
                            }
                        }
                    }
                    scope.env.declare(&f.name, v.clone());
                    fields.insert(f.name.clone(), v);
                    declared.insert(f.name.clone());
                }
                StmtKind::Assign {
                    target: AssignTarget::Name(n),
                    ty: field_type,
                    value,
                    ..
                } => {
                    let default = match field_type {
                        Some(field_type) => {
                            self.eval_config_default(&scope, field_type, value, stmt.span)?
                        }
                        None => self.eval(&scope, value)?,
                    };
                    let v = match ov_child(&merged, n) {
                        Some(x) => match coerce(x, &default) {
                            Ok(cv) => cv,
                            Err(e) => {
                                return self.err_at(
                                    &scope,
                                    stmt.span,
                                    "ConfigValidationError",
                                    &format!("config field {}.{}: {e}", ty, n),
                                )
                            }
                        },
                        None => default,
                    };
                    scope.env.declare(n, v.clone());
                    fields.insert(n.clone(), v);
                    declared.insert(n.clone());
                }
                StmtKind::Directive {
                    name,
                    body: Some(group),
                    ..
                } if name.is_config_group() => {
                    // Any directive with a body that is not one of the reserved
                    // config clauses declares a nested group named after itself;
                    // `Directive::is_config_group` is the one definition of that
                    // rule (it replaced the local `GROUP_EXCLUDES` table).
                    let group_name = name.as_str();
                    let child = ConfigOverlay {
                        merged: ov_child(&merged, group_name),
                        file: ov_child(&file, group_name),
                    };
                    let nested = self.build_config_group(
                        &scope,
                        &format!("{ty}.{group_name}"),
                        group,
                        &child,
                        is_config,
                    )?;
                    scope.env.declare(group_name, nested.clone());
                    fields.insert(group_name.to_string(), nested);
                    declared.insert(group_name.to_string());
                }
                StmtKind::Directive { .. } => {}
                StmtKind::Require(e) => requires.push(e.clone()),
                _ => {}
            }
        }
        // Schemaless (dynamic) config (§5.15): a `config` suite declaring NO
        // fields, groups, or requires beyond its `source` directives. The value
        // tree IS the merged overlay (files + env), materialized as a nested
        // dot-accessible record inferred from the sources — no unknown-key guard
        // (there is no schema to violate) and no compile-time typing. The editor
        // infers the available fields from the referenced file.
        if is_config && declared.is_empty() && requires.is_empty() {
            return Ok(match &merged {
                Some(Value::Dict(d)) => match dict_to_record(ty, &d.borrow()) {
                    Ok(value) => value,
                    Err(error) => {
                        return self.err_at(
                            &scope,
                            body.first().map_or(Span::dummy(), |stmt| stmt.span),
                            "ConfigValidationError",
                            &error,
                        )
                    }
                },
                _ => Value::Struct(Rc::new(StructVal {
                    ty: ty.to_string(),
                    fields: std::cell::RefCell::new(BTreeMap::new()),
                })),
            });
        }
        // 3. Unknown-key guard: a key present in a FILE source but not declared at
        //    this level is a typo / shape defect (§5.15) — fail loudly, not silent.
        if let (Some(Value::Dict(d)), Some(gspan)) = (&file, body.first().map(|s| s.span)) {
            let dictionary = d.borrow();
            let entries = match dictionary.string_entries() {
                Ok(entries) => entries,
                Err(_) => {
                    return self.err_at(
                        &scope,
                        gspan,
                        "ConfigValidationError",
                        "config source mappings require string keys",
                    )
                }
            };
            for (k, _) in entries {
                if !declared.contains(k) {
                    return self.err_at(&scope, gspan, "ConfigValidationError", &format!("unknown config key '{ty}.{k}' from a file source (not a declared field)"));
                }
            }
        }
        // 4. Cross-field `require` clauses, checked on the final overlaid values.
        for e in &requires {
            if !self.eval_truth(&scope, e)? {
                return self.err_at(
                    &scope,
                    e.span,
                    "ConfigValidationError",
                    &format!("config {ty} require failed"),
                );
            }
        }
        Ok(Value::Struct(Rc::new(StructVal {
            ty: ty.to_string(),
            fields: std::cell::RefCell::new(fields),
        })))
    }

    /// Gate a config-source effect (`fs.read`/`env.read`) at the config *boundary*:
    /// the effect is attributed to the config declaration via a synthetic one-effect
    /// frame, not the injecting caller's row (§5.15 — config reads belong at config
    /// boundaries), while policy/governance checks still apply. Narrow by design:
    /// path/prefix expressions are evaluated by the caller BEFORE this gate, so a
    /// config body cannot smuggle effects past its declared surface.
    fn gate_config_effect(&mut self, ctx: &Ctx, span: Span, effect: &str) -> ExecResult<()> {
        self.effect_stack.push(vec![effect.to_string()]);
        self.effect_scope_stack
            .push(vec![(effect.to_string(), Vec::new())]);
        let r = self.check_effect_op(ctx, span, effect);
        self.effect_stack.pop();
        self.effect_scope_stack.pop();
        r
    }

    /// Load one config `source` directive (LANGUAGE §5.15) into a `Value::Dict`
    /// overlay, or `None` (optional file absent, empty env/cli). File reads gate
    /// `fs.read` and env reads gate `env.read`, so config loading stays a declared
    /// effect at the boundary that performs it.
    fn load_source(&mut self, ctx: &Ctx, args: &[Expr], span: Span) -> ExecResult<Option<Value>> {
        match source_kind(args).as_str() {
            kind @ ("yaml" | "json" | "toml") => {
                let Some(path_expr) = args.get(1) else {
                    return self.err_at(
                        ctx,
                        span,
                        "ConfigError",
                        "config source: missing file path",
                    );
                };
                let optional = args
                    .iter()
                    .skip(2)
                    .any(|e| matches!(&e.kind, ExprKind::Name(n) if n == "optional"));
                let p = self.eval(ctx, path_expr)?.text();
                self.gate_config_effect(ctx, span, "fs.read")?;
                let path = match self.project_path(&p) {
                    Ok(pp) => pp,
                    Err(e) => return self.err_at(ctx, span, "Denied", &e),
                };
                let text = match std::fs::read_to_string(&path) {
                    Ok(t) => t,
                    Err(_) => {
                        if optional {
                            return Ok(None);
                        }
                        return self.err_at(ctx, span, "ConfigError", &format!("config source file not found: {p} (add `optional` to fall back to defaults)"));
                    }
                };
                let parsed = match kind {
                    "json" => crate::json::parse(&text),
                    "yaml" => crate::yaml::parse(&text),
                    "toml" => crate::toml_codec::parse(&text),
                    _ => unreachable!(),
                };
                match parsed {
                    Ok(v @ Value::Dict(_)) => {
                        if let Err(error) =
                            crate::value::reject_typed_map_boundary(&v, "config source")
                        {
                            return self.err_at(ctx, span, "ConfigError", &error);
                        }
                        Ok(Some(v))
                    }
                    Ok(Value::None) => Ok(None),
                    Ok(_) => self.err_at(
                        ctx,
                        span,
                        "ConfigError",
                        &format!("config source {p}: top level must be a mapping"),
                    ),
                    Err(e) => {
                        self.err_at(ctx, span, "ConfigError", &format!("config source {p}: {e}"))
                    }
                }
            }
            "env" => {
                let prefix = match args
                    .iter()
                    .skip(1)
                    .find(|e| !matches!(&e.kind, ExprKind::Name(_)))
                {
                    Some(e) => self.eval(ctx, e)?.text(),
                    None => {
                        return self.err_at(
                            ctx,
                            span,
                            "ConfigError",
                            "config `source env` requires a `prefix \"...\"`",
                        )
                    }
                };
                self.gate_config_effect(ctx, span, "env.read")?;
                match env_overlay(&prefix) {
                    Ok(value) => Ok(value),
                    Err(error) => self.err_at(ctx, span, "ConfigError", &error),
                }
            }
            "cli" => match args.get(1) {
                Some(e) => {
                    let v = self.eval(ctx, e)?;
                    match cli_overlay(&v) {
                        Ok(value) => Ok(value),
                        Err(error) => self.err_at(ctx, span, "ConfigError", &error),
                    }
                }
                None => Ok(None),
            },
            other => self.err_at(
                ctx,
                span,
                "ConfigError",
                &format!(
                    "unknown config source kind '{other}' (expected yaml, json, toml, env, or cli)"
                ),
            ),
        }
    }
}

pub(crate) fn is_exact_rational_annotation(ty: &Type) -> bool {
    matches!(
        &ty.kind,
        TypeKind::Named { path, .. }
            if matches!(path.last().map(String::as_str), Some("QQ" | "Rational" | "rational"))
    )
}

fn annotation_type_name(ty: &Type) -> String {
    if is_exact_rational_annotation(ty) {
        "rational".to_string()
    } else {
        type_last_name(ty)
    }
}

fn annotation_arg_error(param: &str, function: &str, ty: &Type, reason: String) -> String {
    if let Some(dimension) = reason.strip_prefix(crate::interop::DIMENSION_REASON) {
        format!("argument '{param}' for {function}() has the wrong dimension: {dimension}")
    } else if is_exact_rational_annotation(ty) {
        format!("argument '{param}' for {function}() requires rational: {reason}")
    } else {
        format!("argument '{param}' for {function}() has invalid type: {reason}")
    }
}

fn annotation_return_error(callee: &str, ty: &Type, reason: String) -> String {
    if let Some(dimension) = reason.strip_prefix(crate::interop::DIMENSION_REASON) {
        return format!("{callee} returned the wrong dimension: {dimension}");
    }
    format!(
        "{callee} declared return type {}: {reason}",
        annotation_type_name(ty)
    )
}

/// The error to raise when `?` propagated a `Result::Err` out of a function whose declared return
/// type cannot hold it; `None` for any ordinary return.
///
/// Without this the declared-return check turns a real failure into a bare shape complaint and the
/// cause never reaches the caller: a missing input file surfaced as "expected ViewerSceneArtifact,
/// got Result" instead of the IoError naming the path. Propagated `Option::None` is left alone —
/// it carries no cause to lose, and the existing mismatch message already names the declared type.
fn propagated_err_out_of_band(value: &Value, ty: &Type, callee: &str) -> Option<RtError> {
    let Value::Enum(en) = value else {
        return None;
    };
    // A declared `Result` return legitimately carries `Err`; only an inexpressible one is a problem.
    if en.enum_name != "Result" || en.variant != "Err" || type_last_name(ty) == "Result" {
        return None;
    }
    Some(match en.payload.first() {
        // A typed error value travels verbatim: kind, message, evidence and origin are already right.
        Some(payload @ Value::Error(_)) => RtError::from_value(payload.clone()),
        // Any other payload is still a genuine failure; name it and keep the payload as evidence.
        other => {
            let payload = other.cloned().unwrap_or(Value::None);
            let reason = format!("propagated Err({})", payload.display());
            RtError::with_evidence(
                "TypeError",
                annotation_return_error(&format!("{callee}()"), ty, reason),
                vec![payload],
            )
        }
    })
}

pub(crate) fn coerce_exact_rational(value: Value) -> Result<Value, String> {
    match value {
        value @ Value::Rational(_) => Ok(value),
        Value::Int(value) => Value::rational(BigInt::from(value), BigInt::from(1)),
        Value::BigInt(value) => Value::rational((*value).clone(), BigInt::from(1)),
        other => {
            return Err(format!(
                "expected rational or integer, got {}",
                other.type_name()
            ))
        }
    }
    .map_err(|error| error.to_string())
}

/// Overlay applied to a config group (LANGUAGE §5.15): `merged` supplies values
/// (env/cli over file over declared defaults); `file` is the file-sourced subtree
/// used only to flag unknown keys — env/cli never flag unknowns (shared namespace).
#[derive(Default, Clone)]
struct ConfigOverlay {
    merged: Option<Value>,
    file: Option<Value>,
}

/// The `as <alias>` of a `source ... as <alias>` directive (from its kwargs).
fn source_alias(kwargs: &[(String, Expr)]) -> Option<String> {
    kwargs
        .iter()
        .find(|(k, _)| k == "as")
        .and_then(|(_, e)| match &e.kind {
            ExprKind::Name(n) => Some(n.clone()),
            _ => None,
        })
}

/// The source-kind keyword of a `source <kind> ...` directive (its first arg).
fn source_kind(args: &[Expr]) -> String {
    match args.first().map(|e| &e.kind) {
        Some(ExprKind::Name(n)) => n.clone(),
        _ => String::new(),
    }
}

/// The child value at `key` when `v` is a dict.
fn ov_child(v: &Option<Value>, key: &str) -> Option<Value> {
    match v {
        Some(Value::Dict(d)) => d.borrow().get(key).cloned(),
        _ => None,
    }
}

/// Deep-merge `top` onto `base`: dicts merge key-wise (recursively); anything else
/// means `top` replaces `base`. `top` (higher precedence) always wins.
fn merge_over(base: Option<Value>, top: Option<Value>) -> Result<Option<Value>, String> {
    Ok(match (base, top) {
        (b, None) => b,
        (None, t) => t,
        (Some(Value::Dict(bd)), Some(Value::Dict(td))) => {
            let mut m = bd.borrow().clone();
            let top = td.borrow();
            let entries = top
                .string_entries()
                .map_err(|_| "config mappings require string keys".to_string())?;
            for (k, v) in entries {
                if let Some(mv) = merge_over(m.get(k).cloned(), Some(v.clone()))? {
                    m.try_insert_string(k.to_string(), mv)
                        .map_err(|error| format!("config mapping: {error}"))?;
                }
            }
            Some(Value::Dict(Rc::new(std::cell::RefCell::new(m))))
        }
        (_, t) => t,
    })
}

/// Convert a parsed config mapping into a nested, dot-accessible record
/// (`Value::Struct`) — the schemaless/dynamic `config` materialization (§5.15).
/// Nested mappings recurse; lists map element-wise; scalars keep the type the
/// YAML/JSON parser inferred (int/float/bool/str).
fn dict_to_record(ty: &str, dict: &DictVal) -> Result<Value, String> {
    let mut fields = BTreeMap::new();
    let entries = dict
        .string_entries()
        .map_err(|_| format!("config mapping {ty} requires string keys"))?;
    for (k, v) in entries {
        fields.insert(k.to_string(), value_to_record(&format!("{ty}.{k}"), v)?);
    }
    Ok(Value::Struct(Rc::new(StructVal {
        ty: ty.to_string(),
        fields: std::cell::RefCell::new(fields),
    })))
}

fn value_to_record(ty: &str, v: &Value) -> Result<Value, String> {
    match v {
        Value::Dict(d) => dict_to_record(ty, &d.borrow()),
        Value::List(l) => Ok(Value::list(
            l.borrow()
                .iter()
                .map(|e| value_to_record(ty, e))
                .collect::<Result<_, _>>()?,
        )),
        other => Ok(other.clone()),
    }
}

/// Coerce an overlay scalar to the declared field's runtime type (inferred from
/// its default): `10` from YAML lands as an f64 where the default is float, and a
/// stringly env value parses to int/float/bool.
fn coerce(v: Value, template: &Value) -> Result<Value, String> {
    let mismatch = |want: &str, got: &Value| -> Result<Value, String> {
        Err(format!(
            "expected {want}, got {} `{}`",
            val_kind(got),
            got.display()
        ))
    };
    match template {
        Value::Int(_) | Value::BigInt(_) => match &v {
            Value::Int(_) | Value::BigInt(_) => Ok(v),
            Value::Float(f) if f.fract() == 0.0 => Ok(Value::Int(*f as i64)),
            Value::Str(s) => match Value::parse_integer(s.trim()) {
                Ok(value) => Ok(value),
                Err(_) => mismatch("int", &v),
            },
            _ => mismatch("int", &v),
        },
        Value::Rational(_) => match &v {
            Value::Rational(_) => Ok(v),
            _ => mismatch("rational", &v),
        },
        Value::Float(_) => match &v {
            Value::Float(_) => Ok(v),
            Value::Int(i) => Ok(Value::Float(*i as f64)),
            Value::BigInt(i) => match i.to_f64().filter(|value| value.is_finite()) {
                Some(value) => Ok(Value::Float(value)),
                None => mismatch("finite float", &v),
            },
            Value::Str(s) => match s.trim().parse::<f64>() {
                Ok(f) => Ok(Value::Float(f)),
                Err(_) => mismatch("float", &v),
            },
            _ => mismatch("float", &v),
        },
        Value::Bool(_) => match &v {
            Value::Bool(_) => Ok(v),
            Value::Str(s) => match s.trim() {
                "true" | "True" | "1" => Ok(Value::Bool(true)),
                "false" | "False" | "0" => Ok(Value::Bool(false)),
                _ => mismatch("bool", &v),
            },
            _ => mismatch("bool", &v),
        },
        // A string field accepts any scalar (lossless render); a list/mapping is a
        // structural mismatch and fails loudly.
        Value::Str(_) => match &v {
            Value::List(_) | Value::Dict(_) | Value::Struct(_) => mismatch("string", &v),
            other => Ok(Value::str(other.text())),
        },
        // A list field must receive a list.
        Value::List(_) => match &v {
            Value::List(_) => Ok(v),
            _ => mismatch("list", &v),
        },
        // Unset default (no declared type) or a structural default: take the
        // parsed value as-is (its type is inferred from the source).
        _ => Ok(v),
    }
}

/// A short type label for config-coercion diagnostics.
fn val_kind(v: &Value) -> &'static str {
    match v {
        Value::None => "null",
        Value::Bool(_) => "bool",
        Value::Int(_) | Value::BigInt(_) => "int",
        Value::Rational(_) => "rational",
        Value::Float(_) => "float",
        Value::Str(_) => "string",
        Value::List(_) => "list",
        Value::Dict(_) | Value::Struct(_) => "mapping",
        _ => "value",
    }
}

/// Nested overlay dict from environment variables sharing `prefix`; the suffix
/// splits on `__` into a dotted path and lowercases (`SEARCH_CFG_A__B` -> `a.b`).
/// Single underscores stay part of a field name (`max_results`).
fn env_overlay(prefix: &str) -> Result<Option<Value>, String> {
    let mut root = DictVal::new();
    let mut any = false;
    for (k, val) in std::env::vars() {
        let Some(rest) = k.strip_prefix(prefix) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let path: Vec<String> = rest.split("__").map(|s| s.to_lowercase()).collect();
        insert_path(&mut root, &path, Value::str(val))?;
        any = true;
    }
    if any {
        Ok(Some(Value::Dict(Rc::new(std::cell::RefCell::new(root)))))
    } else {
        Ok(None)
    }
}

/// Nested overlay dict from CLI `dotted.path=value` override strings.
fn cli_overlay(v: &Value) -> Result<Option<Value>, String> {
    let Value::List(l) = v else { return Ok(None) };
    let mut root = DictVal::new();
    let mut any = false;
    for item in l.borrow().iter() {
        if let Value::Str(s) = item {
            if let Some((path, val)) = s.split_once('=') {
                let keys: Vec<String> = path.split('.').map(|x| x.trim().to_string()).collect();
                insert_path(&mut root, &keys, Value::str(val.to_string()))?;
                any = true;
            }
        }
    }
    if any {
        Ok(Some(Value::Dict(Rc::new(std::cell::RefCell::new(root)))))
    } else {
        Ok(None)
    }
}

/// Insert `v` at the nested `path` in `map`, creating intermediate dicts.
fn insert_path(map: &mut DictVal, path: &[String], v: Value) -> Result<(), String> {
    match path {
        [] => Ok(()),
        [last] => map
            .try_insert_string(last.clone(), v)
            .map(|_| ())
            .map_err(|error| format!("config overlay: {error}")),
        [head, tail @ ..] => {
            if !map.contains_key(head) {
                map.try_insert_string(
                    head.clone(),
                    Value::Dict(Rc::new(std::cell::RefCell::new(DictVal::new()))),
                )
                .map_err(|error| format!("config overlay: {error}"))?;
            }
            match map.get_mut(head) {
                Some(Value::Dict(d)) => insert_path(&mut d.borrow_mut(), tail, v),
                Some(_) => Err(format!(
                    "config overlay cannot create a nested field below scalar key '{head}'"
                )),
                None => Err(format!(
                    "config overlay lost key '{head}' right after inserting it"
                )),
            }
        }
    }
}

// ----------------------------------------------------------------------
// Policy construction + matching (pure AST walks)
// ----------------------------------------------------------------------

pub fn attr_path(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Name(n) => Some(n.clone()),
        ExprKind::Attr { obj, name } => attr_path(obj).map(|p| format!("{p}.{name}")),
        _ => None,
    }
}

/// Verdict for a `!{*}` wildcard row against one policy. A wildcard cannot be a
/// subset of any bounded authority, so any unconditional forbid or any non-empty
/// allow set denies it. `None` means the policy imposes no restriction (the
/// wildcard is admissible — the unpoliced `assure bronze` case).
fn wildcard_deny_reason(policy: &PolicyVal) -> Option<String> {
    if policy.forbid.iter().any(|p| p.excepts.is_empty()) {
        return Some("it forbids capabilities".into());
    }
    if !policy.allow.is_empty() {
        return Some("it restricts effects to an allow set".into());
    }
    None
}

/// Canonical effect paths the callee demands. An omitted row yields nothing to
/// enforce here, exactly as before — but it is `Unknown`, not proven purity;
/// the actual operations stay gated per operation (see `crate::effect_demand`).
/// One field of a declared `event` payload schema (§5.19).
struct EventField {
    name: String,
    default: Option<Expr>,
    where_: Option<Expr>,
}

fn effect_row_paths(def: &FnDef) -> Vec<String> {
    crate::effect_demand::required_effects(&crate::effect_demand::Callee::definition(def))
        .enforceable()
        .iter()
        .map(|effect| effect.path().to_string())
        .collect()
}

/// The same demand, keeping each effect's endpoint scopes (`fs.read("a/**")`)
/// so scoped authority survives the call.
fn effect_row_scopes(def: &FnDef) -> Vec<(String, Vec<String>)> {
    crate::effect_demand::required_effects(&crate::effect_demand::Callee::definition(def))
        .enforceable()
        .iter()
        .map(|effect| (effect.path().to_string(), effect.scopes().to_vec()))
        .collect()
}

fn row_declares(row: &[String], path: &str) -> bool {
    row.iter()
        .any(|p| p == "*" || p == path || path.starts_with(&format!("{p}.")))
}

pub(crate) const UNRESOLVED_EFFECT_SCOPE: &str = "\0unresolved-effect-resource";

pub(crate) fn scope_matches(path: &str, declared: &str, actual: &str) -> bool {
    if actual == UNRESOLVED_EFFECT_SCOPE {
        return false;
    }
    if path.starts_with("fs.") {
        return filesystem_scope_matches(declared, actual);
    }
    if path != "ffi.call" {
        return declared == actual;
    }
    if matches!(declared, "python" | "py") {
        return actual == "python" || actual.starts_with("python:");
    }
    if matches!(declared, "js" | "ts") {
        return matches!(actual, "js" | "ts")
            || actual.starts_with("js:")
            || actual.starts_with("ts:");
    }
    if declared == "c" {
        return actual == "c" || actual.starts_with("c:");
    }
    declared == actual
}

fn filesystem_scope_segments(scope: &str, pattern: bool) -> Option<Vec<&str>> {
    if scope.is_empty() || scope.starts_with('/') || scope.contains('\\') {
        return None;
    }
    let segments = scope.split('/').collect::<Vec<_>>();
    if segments.iter().any(|segment| {
        segment.is_empty()
            || matches!(*segment, "." | "..")
            || !pattern && segment.contains('*')
            || pattern && segment.contains('*') && !matches!(*segment, "*" | "**")
    }) {
        return None;
    }
    Some(segments)
}

fn filesystem_scope_matches(declared: &str, actual: &str) -> bool {
    if declared == actual {
        return true;
    }
    let pattern = match filesystem_scope_segments(declared, true) {
        Some(segments) => segments,
        None => return false,
    };
    if actual == "." {
        return pattern.iter().all(|segment| *segment == "**");
    }
    let resource = match filesystem_scope_segments(actual, false) {
        Some(segments) => segments,
        None => return false,
    };
    let (mut pattern_index, mut resource_index) = (0, 0);
    let (mut recursive, mut retry_resource) = (None, 0);
    while resource_index < resource.len() {
        if pattern_index < pattern.len()
            && (pattern[pattern_index] == "*" || pattern[pattern_index] == resource[resource_index])
        {
            pattern_index += 1;
            resource_index += 1;
        } else if pattern_index < pattern.len() && pattern[pattern_index] == "**" {
            recursive = Some(pattern_index);
            pattern_index += 1;
            retry_resource = resource_index;
        } else if let Some(recursive_index) = recursive {
            retry_resource += 1;
            resource_index = retry_resource;
            pattern_index = recursive_index + 1;
        } else {
            return false;
        }
    }
    while pattern_index < pattern.len() && pattern[pattern_index] == "**" {
        pattern_index += 1;
    }
    pattern_index == pattern.len()
}

#[cfg(test)]
mod effect_scope_tests {
    use super::scope_matches;

    #[test]
    fn foreign_scopes_are_exact_except_for_explicit_family_grants() {
        let target = "python:v1:module=numpy.fft:member=rfft";
        assert!(scope_matches("ffi.call", "python", target));
        assert!(!scope_matches("ffi.call", "numpy.fft", target));
        assert!(!scope_matches("ffi.call", "builtins", "builtins.str"));
        assert!(scope_matches("ffi.call", target, target));
        assert!(!scope_matches(
            "ffi.call",
            "python:v1:module=numpy:attr=fft:attr=rfft",
            target
        ));
        assert!(!scope_matches(
            "ffi.call",
            "builtins.str",
            "builtins.strength"
        ));
        assert!(!scope_matches("ffi.call", "python", "js"));
        assert!(!scope_matches("fs.read", "allowed.md", "allowed.md.secret"));
        assert!(scope_matches("fs.read", "data/**", "data/nested/item.json"));
        assert!(scope_matches(
            "fs.write",
            "data/*/result.json",
            "data/run/result.json"
        ));
        assert!(!scope_matches("fs.read", "data/*", "data/nested/item.json"));
        assert!(scope_matches("fs.read", "**", "."));
        assert!(!scope_matches("fs.read", "*", "."));
        assert!(!scope_matches(
            "fs.read",
            "data/**",
            "data-adjacent/item.json"
        ));
    }
}

/// Row-level policy verdict for one declared effect path. Forbid entries with
/// excepts pass here (their endpoints are checked at the operation).
fn deny_reason(policy: &PolicyVal, path: &str) -> Option<String> {
    let mut has_scoped_forbid = false;
    for pat in &policy.forbid {
        if pat.path == path {
            if pat.args.is_empty() && pat.excepts.is_empty() {
                return Some("forbidden capability".into());
            }
            has_scoped_forbid = true;
        }
    }
    if has_scoped_forbid {
        return None;
    }
    if !policy.allow.is_empty() && !policy.allow.iter().any(|p| p.path == path) {
        return Some("not in the policy allow set".into());
    }
    None
}

fn find_bridge_def(decl: &BridgeDecl, name: &str) -> Option<FnDef> {
    for stmt in &decl.items {
        match &stmt.kind {
            StmtKind::Def(d) if d.name == name => return Some((**d).clone()),
            StmtKind::Directive {
                name: dname,
                body: Some(body),
                ..
            } if dname == &Directive::Expose => {
                for inner in body {
                    if let StmtKind::Def(d) = &inner.kind {
                        if d.name == name {
                            return Some((**d).clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// Char-index of `needle` in `haystack` (first or last), or -1 if absent — the
/// backing for `str.find`/`str.rfind`. Indices are in characters, not bytes.
fn char_index(haystack: &str, needle: &str, last: bool) -> i64 {
    if needle.is_empty() {
        return 0;
    }
    let byte = if last {
        haystack.rfind(needle)
    } else {
        haystack.find(needle)
    };
    match byte {
        Some(b) => haystack[..b].chars().count() as i64,
        None => -1,
    }
}

/// Capitalize the first character of a word, lowercasing the rest — for
/// `str.title`.
fn capitalize_word(w: &str) -> String {
    let mut c = w.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
        None => String::new(),
    }
}

/// Built-in `Option`/`Result` values answer `unwrap()` (§5.20); `None` is
/// matched separately as `Value::None` by the callers.
fn unwrappable(value: &Value) -> bool {
    matches!(value, Value::Enum(e) if e.enum_name == "Option" || e.enum_name == "Result")
}
