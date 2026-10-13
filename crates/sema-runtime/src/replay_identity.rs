//! Versioned, comment-insensitive durable execution identities.
use sema_core::ast::*;
use sema_core::span::Span;
use std::collections::BTreeMap;

pub(crate) const SCHEMA: &str = "sema.replay/v4";

pub(crate) fn semantic(source: &str) -> Result<String, String> {
    let tokens = sema_core::lexer::lex(source).map_err(|e| e.message)?;
    let mut text = String::new();
    for token in tokens {
        // Blank/comment lines have no semantic content. Layout nesting does.
        if !matches!(token.tok, sema_core::token::Tok::Eof) {
            text.push_str(&format!("{:?};", token.tok));
        }
    }
    Ok(crate::observation::sha256_hex(text.as_bytes()))
}

pub(crate) fn project(
    sources: &BTreeMap<String, String>,
    config: &crate::config::Config,
) -> Result<(String, BTreeMap<(String, u32, u32), String>), String> {
    let mut identity = format!("{SCHEMA}|{}", configuration(config));
    let mut sites = BTreeMap::new();
    for (module, source) in sources {
        identity.push_str(&format!("|{module}:{}", semantic(source)?));
        let ast = sema_core::parser::parse(source).map_err(|e| e.message)?;
        for (index, decl) in ast.decls.iter().enumerate() {
            let path = match &decl.kind {
                DeclKind::Def(d) | DeclKind::Provide(d, _) => format!("{module}/fn:{}", d.name),
                DeclKind::Agent(d) => format!("{module}/agent:{}", d.callable.name),
                DeclKind::Circuit(d) => format!("{module}/circuit:{}", d.callable.name),
                _ => format!("{module}/decl:{index}"),
            };
            match &decl.kind {
                DeclKind::Def(d) | DeclKind::Provide(d, _) => {
                    callable(module, d, &path, &mut sites)
                }
                DeclKind::Agent(d) => callable(module, &d.callable, &path, &mut sites),
                DeclKind::Circuit(d) => callable(module, &d.callable, &path, &mut sites),
                DeclKind::Struct(d) => {
                    for (index, field) in d.fields.iter().enumerate() {
                        if let Some(default) = &field.default {
                            expr(
                                module,
                                default,
                                &format!("{path}/field:{index}/default"),
                                &mut sites,
                            );
                        }
                    }
                    block(module, &d.items, &path, &mut sites);
                }
                DeclKind::Enum(d) => block(module, &d.items, &path, &mut sites),
                DeclKind::Trait(d) | DeclKind::Suite(d) => {
                    block(module, &d.body, &path, &mut sites)
                }
                DeclKind::Impl(d) => block(module, &d.items, &path, &mut sites),
                DeclKind::Bridge(d) => block(module, &d.items, &path, &mut sites),
                DeclKind::Test { body, .. } => block(module, body, &path, &mut sites),
                DeclKind::Stmt(s) => stmt(module, s, &path, &mut sites),
                _ => {}
            }
        }
    }
    Ok((crate::observation::sha256_hex(identity.as_bytes()), sites))
}

type Sites = BTreeMap<(String, u32, u32), String>;
fn callable(module: &str, def: &FnDef, path: &str, sites: &mut Sites) {
    for (index, param) in def.params.iter().enumerate() {
        if let Some(default) = &param.default {
            expr(
                module,
                default,
                &format!("{path}/param:{index}/default"),
                sites,
            );
        }
    }
    for (index, decorator) in def.decorators.iter().enumerate() {
        if let Some(args) = &decorator.args {
            for (argument, value) in args
                .args
                .iter()
                .chain(args.kwargs.iter().map(|(_, value)| value))
                .enumerate()
            {
                expr(
                    module,
                    value,
                    &format!("{path}/decorator:{index}/argument:{argument}"),
                    sites,
                );
            }
        }
    }
    block(module, &def.body, path, sites);
}

fn mark(module: &str, span: Span, path: &str, sites: &mut Sites) {
    sites.insert((module.to_string(), span.start, span.end), path.to_string());
}
fn block(module: &str, body: &Block, path: &str, sites: &mut Sites) {
    for (i, s) in body.iter().enumerate() {
        stmt(module, s, &format!("{path}/stmt:{i}"), sites);
    }
}
fn stmt(module: &str, s: &Stmt, path: &str, sites: &mut Sites) {
    let mut expressions = Vec::new();
    let mut blocks = Vec::new();
    match &s.kind {
        StmtKind::Expr(e)
        | StmtKind::Yield(e)
        | StmtKind::Require(e)
        | StmtKind::Ensure(e)
        | StmtKind::Invariant(e)
        | StmtKind::Check(e) => expressions.push(e),
        StmtKind::Assign { target, value, .. } => {
            if let AssignTarget::Expr(e) = target {
                expressions.push(e);
            }
            expressions.push(value);
        }
        StmtKind::Return(e) | StmtKind::Breakpoint { when: e } => expressions.extend(e),
        StmtKind::If { arms, else_ } => {
            for (e, b) in arms {
                expressions.push(e);
                blocks.push(b);
            }
            blocks.extend(else_);
        }
        StmtKind::While { cond, body } => {
            expressions.push(cond);
            blocks.push(body);
        }
        StmtKind::LoopUntil {
            cond,
            max_iters,
            body,
        } => {
            expressions.push(cond);
            expressions.extend(max_iters);
            blocks.push(body);
        }
        StmtKind::For { iter, body, .. } => {
            expressions.push(iter);
            blocks.push(body);
        }
        StmtKind::Match { scrutinee, arms } => {
            expressions.push(scrutinee);
            for arm in arms {
                expressions.extend(&arm.guard);
                blocks.push(&arm.body);
            }
        }
        StmtKind::With { head, body } => {
            expressions.push(match head {
                WithHead::Policy(e)
                | WithHead::Bind { value: e, .. }
                | WithHead::Expr { value: e, .. } => e,
            });
            blocks.push(body);
        }
        StmtKind::Expect {
            head,
            body,
            excepts,
        } => {
            expressions.push(match head {
                ExpectHead::Bind { value, .. } | ExpectHead::Expr(value) => value,
            });
            blocks.push(body);
            for arm in excepts {
                blocks.push(&arm.body);
            }
        }
        StmtKind::Emit { args, .. } => {
            expressions.extend(&args.args);
            expressions.extend(args.kwargs.iter().map(|(_, e)| e));
        }
        StmtKind::Directive {
            args, kwargs, body, ..
        } => {
            expressions.extend(args);
            expressions.extend(kwargs.iter().map(|(_, e)| e));
            blocks.extend(body);
        }
        StmtKind::Field(f) => expressions.extend(&f.default),
        StmtKind::Def(d) => callable(module, d, &format!("{path}/fn:{}", d.name), sites),
        _ => {}
    }
    for (i, e) in expressions.into_iter().enumerate() {
        expr(module, e, &format!("{path}/expr:{i}"), sites);
    }
    for (i, b) in blocks.into_iter().enumerate() {
        block(module, b, &format!("{path}/block:{i}"), sites);
    }
}
fn expr(module: &str, e: &Expr, path: &str, sites: &mut Sites) {
    mark(module, e.span, path, sites);
    let mut children: Vec<&Expr> = Vec::new();
    match &e.kind {
        ExprKind::List(v) | ExprKind::Tuple(v) | ExprKind::Set(v) => children.extend(v),
        ExprKind::Dict(v) => {
            for (k, v) in v {
                children.push(k);
                children.push(v);
            }
        }
        ExprKind::FString(v) => {
            for p in v {
                if let FStringPart::Expr { expr, .. } = p {
                    children.push(expr);
                }
            }
        }
        ExprKind::Attr { obj, .. } => children.push(obj),
        ExprKind::Index { obj, index } => {
            children.push(obj);
            children.push(index);
        }
        ExprKind::SemIndex { obj, query } => {
            children.push(obj);
            children.push(query);
        }
        ExprKind::Slice {
            obj,
            start,
            stop,
            step,
        } => {
            children.push(obj);
            children.extend(start.as_deref());
            children.extend(stop.as_deref());
            children.extend(step.as_deref());
        }
        ExprKind::Call { func, args } => {
            children.push(func);
            children.extend(&args.args);
            children.extend(args.kwargs.iter().map(|(_, e)| e));
        }
        ExprKind::Semantics(args) => {
            children.extend(&args.args);
            children.extend(args.kwargs.iter().map(|(_, e)| e));
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Try(expr)
        | ExprKind::Spawn(expr)
        | ExprKind::Spread(expr)
        | ExprKind::ParallelComprehension(expr) => children.push(expr),
        ExprKind::Binary { left, right, .. } => {
            children.push(left);
            children.push(right);
        }
        ExprKind::Sim { left, right, with } => {
            children.push(left);
            children.push(right);
            children.extend(with.iter().map(|(_, e)| e));
        }
        ExprKind::Tap { value, sink } => {
            children.push(value);
            children.push(sink);
        }
        ExprKind::Cond { then, cond, else_ } => {
            children.push(then);
            children.push(cond);
            children.push(else_);
        }
        ExprKind::Is { value, .. } => children.push(value),
        ExprKind::Lambda { params, body } => {
            for p in params {
                children.extend(&p.default);
            }
            children.push(body);
        }
        ExprKind::Parallel {
            iterable,
            init,
            lambda,
            opts,
            ..
        } => {
            children.push(iterable);
            children.extend(init.as_deref());
            children.push(lambda);
            children.extend(opts.iter().map(|(_, e)| e));
        }
        ExprKind::Comprehension {
            key,
            value,
            iter,
            cond,
            ..
        } => {
            children.push(key);
            children.extend(value.as_deref());
            children.push(iter);
            children.extend(cond.as_deref());
        }
        ExprKind::Validate { value, body } => {
            children.push(value);
            block(module, body, &format!("{path}/validate"), sites);
        }
        _ => {}
    }
    for (i, child) in children.into_iter().enumerate() {
        expr(module, child, &format!("{path}/child:{i}"), sites);
    }
}

pub(crate) fn configuration(config: &crate::config::Config) -> String {
    let text = format!(
        "{}|{}|{}|{:?}|{:?}",
        config.seed,
        config.temperature.to_bits(),
        config.deterministic,
        config.models,
        config.values
    );
    #[cfg(feature = "real-model")]
    let text = format!(
        "{text}|{:?}|{:?}|{:?}",
        config.legacy_model_paths, config.model_bundle, config.model_bundle_identity
    );
    crate::observation::sha256_hex(text.as_bytes())
}

/// Convert the existing graph's canonical rows through the language parser,
/// once at load, so inferred scopes and wildcard authority are not discarded.
pub(crate) fn effect_row(paths: &std::collections::BTreeSet<String>) -> Result<EffectRow, String> {
    if paths.contains("*") {
        return Ok(EffectRow::Wildcard(Span::dummy()));
    }
    let source = format!(
        "def __derived() !{{{}}}:\n    pass\n",
        paths.iter().cloned().collect::<Vec<_>>().join(", ")
    );
    let module = sema_core::parser::parse(&source)
        .map_err(|error| format!("EffectInferenceError: {}", error.message))?;
    match module.decls.into_iter().next().map(|decl| decl.kind) {
        Some(DeclKind::Def(def)) => Ok(def.effects),
        _ => Err("EffectInferenceError: inferred row has no callable schema".to_string()),
    }
}

impl crate::interp::Interp {
    /// Exact, pre-effect invocation identity. Capability values without a
    /// faithful input schema fail before binding; never use diagnostic repr.
    pub(crate) fn agent_replay_identity(
        &self,
        agent: &crate::value::AgentVal,
        args: &[crate::value::Value],
        kwargs: &[(String, crate::value::Value)],
    ) -> Result<String, String> {
        use crate::value::Value;
        let mut text = format!(
            "{}|{}|{}",
            SCHEMA,
            agent.semantic_identity,
            configuration(&self.config)
        );
        for value in args {
            let encoded = crate::json::try_to_durable_json(value).map_err(|error| {
                format!("durable invocation input cannot be encoded exactly: {error}")
            })?;
            text.push_str(&format!(
                "|{}:{}:{encoded}",
                value.type_name(),
                encoded.len()
            ));
        }
        let mut keywords: Vec<_> = kwargs.iter().collect();
        keywords.sort_by(|(a, _), (b, _)| a.cmp(b));
        for (name, value) in keywords {
            let encoded = crate::json::try_to_durable_json(value).map_err(|error| {
                format!("durable keyword input cannot be encoded exactly: {error}")
            })?;
            text.push_str(&format!(
                "|{name}:{}:{}:{encoded}",
                value.type_name(),
                encoded.len()
            ));
        }
        let mut policies = Vec::new();
        for policy in self.policies.iter().chain(&agent.policies) {
            fn describe(
                patterns: &[crate::value::EffectPat],
            ) -> Vec<(&String, &Vec<String>, &Vec<String>)> {
                patterns
                    .iter()
                    .map(|pattern| (&pattern.path, &pattern.args, &pattern.excepts))
                    .collect()
            }
            policies.push(format!(
                "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
                policy.name,
                describe(&policy.allow),
                describe(&policy.forbid),
                describe(&policy.examples_allow),
                describe(&policy.examples_deny),
                policy.justification
            ));
        }
        policies.sort();
        policies.dedup();
        text.push_str(&format!("|policy:{policies:?}"));
        let mut budgets: Vec<String> = self
            .budget_stack
            .iter()
            .map(|frame| {
                format!(
                    "{}:{:?}:{}",
                    frame.owner, frame.spec, frame.base_spawn_depth
                )
            })
            .collect();
        budgets.sort();
        budgets.dedup();
        text.push_str(&format!("|budget:{budgets:?}"));
        text.push_str(&format!(
            "|rows:{:?}|scopes:{:?}",
            self.effect_stack, self.effect_scope_stack
        ));
        for (_, (name, module)) in &self.capability_providers {
            if let Some(value) = self.menv(module).get(name) {
                self.tool_replay_identity(
                    &value,
                    &mut text,
                    &mut std::collections::BTreeSet::new(),
                )?;
            } else {
                return Err("durable provider has no faithful callable identity".to_string());
            }
        }
        for tool in &agent.dynamic_tools {
            self.tool_replay_identity(tool, &mut text, &mut std::collections::BTreeSet::new())?;
        }
        let module = self.ctx(&agent.module);
        if let Some(by) = &agent.decl.callable.by {
            fn binding(
                interp: &crate::interp::Interp,
                env: &crate::env::Env,
                expr: &Expr,
            ) -> Option<Value> {
                match &expr.kind {
                    ExprKind::Name(name) => env.get(name),
                    ExprKind::Attr { obj, name } => match binding(interp, env, obj)? {
                        Value::Module(module) => interp.menv(&module).get(name),
                        Value::Struct(namespace) => namespace.fields.borrow().get(name).cloned(),
                        _ => None,
                    },
                    _ => None,
                }
            }
            match &by.kind {
                ExprKind::Attr { obj, name } if matches!(&obj.kind, ExprKind::Name(seam) if seam == "models") => {
                    text.push_str(&format!("|model-seam:{name}"));
                }
                ExprKind::Name(name) if agent.envelope_admitted => {
                    text.push_str(&format!("|model-admission:{name}"));
                }
                _ => match binding(self, &module.env, by) {
                    Some(Value::Model(model)) => self.model_replay_identity(&model, &mut text)?,
                    _ => return Err("durable model selection has no faithful binding; bind the Model before invocation".to_string()),
                },
            }
        }
        for parameter in &agent.decl.callable.params {
            if let Some(default) = &parameter.default {
                let mut names = std::collections::BTreeSet::new();
                crate::totality::walk_expr(default, &mut |expr| {
                    if let ExprKind::Name(name) = &expr.kind {
                        names.insert(name.clone());
                    }
                });
                for name in names {
                    if let Some(value) = module.env.get(&name) {
                        text.push_str(&format!("|default-binding:{name}"));
                        self.binding_replay_identity(
                            &value,
                            &mut text,
                            &mut std::collections::BTreeSet::new(),
                        )?;
                    }
                }
            }
        }
        for statement in &agent.decl.callable.body {
            if let StmtKind::Directive {
                name: Directive::Use,
                args,
                ..
            } = &statement.kind
            {
                if !matches!(args.first().map(|expr| &expr.kind), Some(ExprKind::Name(name)) if name == "tools")
                {
                    continue;
                }
                if let Some(Expr {
                    kind: ExprKind::List(tools),
                    ..
                }) = args.get(1)
                {
                    for tool in tools {
                        match &tool.kind {
                            ExprKind::Name(name) if !agent.decl.callable.params.iter().any(|param| &param.name == name) => {
                                if let Some(value) = module.env.get(name) {
                                    self.tool_replay_identity(&value, &mut text, &mut std::collections::BTreeSet::new())?;
                                }
                            }
                            ExprKind::Attr { obj, name } => {
                                if let ExprKind::Name(namespace) = &obj.kind {
                                    let value = match module.env.get(namespace) {
                                        Some(Value::Module(module)) => self.menv(&module).get(name),
                                        Some(Value::Struct(namespace)) => namespace.fields.borrow().get(name).cloned(),
                                        _ => None,
                                    };
                                    if let Some(value) = value {
                                        self.tool_replay_identity(&value, &mut text, &mut std::collections::BTreeSet::new())?;
                                        continue;
                                    }
                                }
                                return Err("durable tool selection has no faithful static binding; select the tool pool with Agent.build before the invocation".to_string());
                            }
                            ExprKind::Name(_) => {}
                            _ => return Err("durable tool selection must be bindings, not effectful selector expressions; use Agent.build for an explicit selected pool".to_string()),
                        }
                    }
                }
            }
        }
        Ok(crate::observation::sha256_hex(text.as_bytes()))
    }

    fn binding_replay_identity(
        &self,
        value: &crate::value::Value,
        text: &mut String,
        seen: &mut std::collections::BTreeSet<usize>,
    ) -> Result<(), String> {
        use crate::value::Value;
        text.push_str(&format!("|binding-type:{}:", value.type_name()));
        match value {
            Value::Fn(_) => self.tool_replay_identity(value, text, seen),
            Value::Circuit(circuit) => self.callable_replay_identity(
                &circuit.decl.callable,
                &circuit.module,
                None,
                &[],
                std::rc::Rc::as_ptr(circuit) as usize,
                text,
                seen,
            ),
            Value::Model(model) => self.model_replay_identity(model, text),
            Value::Policy(policy) => {
                fn describe(
                    rules: &[crate::value::EffectPat],
                ) -> Vec<(&String, &Vec<String>, &Vec<String>)> {
                    rules
                        .iter()
                        .map(|rule| (&rule.path, &rule.args, &rule.excepts))
                        .collect()
                }
                text.push_str(&format!(
                    "|policy:{}:{:?}:{:?}:{:?}:{:?}:{:?}",
                    policy.name,
                    describe(&policy.allow),
                    describe(&policy.forbid),
                    describe(&policy.examples_allow),
                    describe(&policy.examples_deny),
                    policy.justification
                ));
                Ok(())
            }
            Value::Type(reference) => {
                use crate::value::TypeRef;
                let (name, module, identity, items): (&str, &str, usize, &Block) =
                    match reference.as_ref() {
                        TypeRef::Struct(name) => {
                            let schema = self
                                .structs
                                .get(name)
                                .ok_or_else(|| "durable type has no declared schema".to_string())?;
                            (
                                name,
                                &schema.module,
                                std::rc::Rc::as_ptr(&schema.decl) as usize,
                                &schema.decl.items,
                            )
                        }
                        TypeRef::Enum(name) => {
                            let schema = self
                                .enums
                                .get(name)
                                .ok_or_else(|| "durable type has no declared schema".to_string())?;
                            (
                                name,
                                &schema.module,
                                std::rc::Rc::as_ptr(&schema.decl) as usize,
                                &schema.decl.items,
                            )
                        }
                    };
                text.push_str(&format!("|schema:{module}:{name}"));
                if !seen.insert(identity) {
                    return Ok(());
                }
                let mut names = std::collections::BTreeSet::new();
                let mut record = |expr: &Expr| {
                    crate::totality::walk_expr(expr, &mut |expr| {
                        if let ExprKind::Name(name) = &expr.kind {
                            names.insert(name.clone());
                        }
                    });
                };
                match reference.as_ref() {
                    TypeRef::Struct(name) => {
                        for field in &self.structs[name].decl.fields {
                            for expression in field.default.iter().chain(&field.where_) {
                                record(expression);
                            }
                        }
                    }
                    TypeRef::Enum(name) => {
                        for variant in &self.enums[name].decl.variants {
                            for parameter in &variant.params {
                                if let Some(default) = &parameter.default {
                                    record(default);
                                }
                            }
                        }
                    }
                }
                crate::totality::walk_stmts(items, &mut |statement| {
                    crate::totality::walk_stmt_exprs(statement, &mut record);
                });
                if let TypeRef::Struct(name) = reference.as_ref() {
                    for field in &self.structs[name].decl.fields {
                        if let Some(path) = &field.coerce_by {
                            if let Some(binding) = path.first() {
                                names.insert(binding.clone());
                            }
                        }
                    }
                }
                for dependency in names {
                    if let Some(value) = self.menv(module).get(&dependency) {
                        text.push_str(&format!("|schema-binding:{dependency}"));
                        self.binding_replay_identity(&value, text, seen)?;
                    }
                }
                Ok(())
            }
            Value::Struct(namespace) if namespace.ty.starts_with("module<") => {
                text.push_str(&format!("|namespace:{}", namespace.ty));
                if !seen.insert(std::rc::Rc::as_ptr(namespace) as usize) {
                    return Ok(());
                }
                for (name, value) in namespace.fields.borrow().iter() {
                    text.push_str(&format!("|namespace-binding:{name}"));
                    self.binding_replay_identity(value, text, seen)?;
                }
                Ok(())
            }
            Value::Builtin(name) | Value::Module(name) => {
                text.push_str(&format!("{}:{name}", name.len()));
                Ok(())
            }
            _ => {
                text.push_str(&crate::json::try_to_durable_json(value).map_err(|error| {
                    format!("durable binding cannot be encoded exactly: {error}")
                })?);
                Ok(())
            }
        }
    }
    fn model_replay_identity(
        &self,
        model: &crate::value::ModelVal,
        text: &mut String,
    ) -> Result<(), String> {
        let config = model.config.borrow();
        let encoded = config
            .as_ref()
            .map(crate::json::try_to_durable_json)
            .transpose()
            .map_err(|error| {
                format!("durable model configuration cannot be encoded exactly: {error}")
            })?;
        text.push_str(&format!(
            "|model:{}|{}|{}|{:?}|{:?}",
            model.name, model.id, model.role, model.identity, encoded
        ));
        Ok(())
    }

    fn tool_replay_identity(
        &self,
        value: &crate::value::Value,
        text: &mut String,
        seen: &mut std::collections::BTreeSet<usize>,
    ) -> Result<(), String> {
        use crate::value::Value;
        let Value::Fn(function) = value else {
            return Err("durable tools must be ordinary Sema functions".to_string());
        };
        self.callable_replay_identity(
            &function.def,
            &function.module,
            function.captured.as_ref(),
            &function.policies,
            std::rc::Rc::as_ptr(function) as usize,
            text,
            seen,
        )
    }

    fn callable_replay_identity(
        &self,
        def: &FnDef,
        module: &str,
        captured: Option<&crate::env::Env>,
        policies: &[std::rc::Rc<crate::value::PolicyVal>],
        identity: usize,
        text: &mut String,
        seen: &mut std::collections::BTreeSet<usize>,
    ) -> Result<(), String> {
        let source = self
            .sources
            .get(module)
            .and_then(|source| source.get(def.span.start as usize..def.span.end as usize))
            .ok_or_else(|| "durable callable has no immutable semantic source".to_string())?;
        text.push_str(&format!(
            "|callable:{module}:{}:{}",
            def.name,
            semantic(source)?
        ));
        if !seen.insert(identity) {
            return Ok(());
        }
        for policy in policies {
            text.push_str(&format!(
                "|closure-policy:{}:{:?}:{:?}",
                policy.name,
                policy
                    .allow
                    .iter()
                    .map(|rule| (&rule.path, &rule.args, &rule.excepts))
                    .collect::<Vec<_>>(),
                policy
                    .forbid
                    .iter()
                    .map(|rule| (&rule.path, &rule.args, &rule.excepts))
                    .collect::<Vec<_>>()
            ));
        }
        {
            let mut names = std::collections::BTreeSet::new();
            crate::totality::walk_stmts(&def.body, &mut |statement| {
                crate::totality::walk_stmt_exprs(statement, &mut |expr| {
                    if let ExprKind::Name(name) = &expr.kind {
                        names.insert(name.clone());
                    }
                });
                if let StmtKind::Def(nested) = &statement.kind {
                    for parameter in &nested.params {
                        if let Some(default) = &parameter.default {
                            crate::totality::walk_expr(default, &mut |expr| {
                                if let ExprKind::Name(name) = &expr.kind {
                                    names.insert(name.clone());
                                }
                            });
                        }
                    }
                }
            });
            let mut default_names = std::collections::BTreeSet::new();
            for parameter in &def.params {
                if let Some(default) = &parameter.default {
                    crate::totality::walk_expr(default, &mut |expr| {
                        if let ExprKind::Name(name) = &expr.kind {
                            default_names.insert(name.clone());
                        }
                    });
                }
            }
            names.extend(default_names.iter().cloned());
            let module = self.menv(module);
            for name in names {
                if def.params.iter().any(|param| param.name == name)
                    && !default_names.contains(&name)
                {
                    continue;
                }
                let environment = captured.unwrap_or(&module);
                if let Some(value) = environment.get(&name) {
                    text.push_str(&format!("|capture:{name}:{}", value.type_name()));
                    self.binding_replay_identity(&value, text, seen)?;
                }
            }
        }
        Ok(())
    }
}
