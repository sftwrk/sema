//! Call machinery: function/operator calls, attribute dispatch, contracts
//! with deferred postconditions, policies over effect rows, DI (container /
//! component / config / args / provide / inject), events, templates,
//! contexts, and directive execution.

use std::collections::BTreeMap;
use std::rc::Rc;

use sema_core::ast::*;
use sema_core::span::Span;

use crate::engine;
use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{mentions_name, type_last_name, Ctx, Interp};
use crate::value::*;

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
                    let pos = self.eval_seq(ctx, &args.args)?;
                    let mut kw = Vec::new();
                    for (k, v) in &args.kwargs {
                        kw.push((k.clone(), self.eval(ctx, v)?));
                    }
                    return crate::prelude::call_namespaced(self, ctx, &ns, name, pos, kw, span);
                }
            }
        }
        // A bare-name callee resolves through `lookup_callee`, so an undefined
        // helper in permissive mode becomes a stub *only here* (call position),
        // while an undefined value reference stays a NameError (§5.40).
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

    /// Normalize keyword arguments into positional order against the params of the
    /// function at the base of a decorator chain, so the positional `(fn, args)`
    /// decorator protocol can forward them (§5.53). Fills defaults for gaps; a
    /// still-missing required param is left short for `call_fn` to report.
    fn flatten_kwargs(
        &mut self,
        inner: &Value,
        mut args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        ctx: &Ctx,
    ) -> ExecResult<Vec<Value>> {
        // Walk the chain to the base function's signature.
        let mut cur = inner.clone();
        let def = loop {
            match cur {
                Value::Decorated(d) => cur = d.inner.clone(),
                Value::Fn(f) => break Some(f.def.clone()),
                _ => break None,
            }
        };
        let Some(def) = def else {
            // Unknown signature: append kwarg values in given order (best effort).
            args.extend(kwargs.into_iter().map(|(_, v)| v));
            return Ok(args);
        };
        let kwmap: std::collections::BTreeMap<String, Value> = kwargs.into_iter().collect();
        for p in def.params.iter().skip(args.len()) {
            if let Some(v) = kwmap.get(&p.name) {
                args.push(v.clone());
            } else if let Some(default) = &p.default {
                let v = self.eval(ctx, default)?;
                args.push(v);
            } else {
                break; // missing required arg → call_fn raises a precise error
            }
        }
        Ok(args)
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
        // — dispatches to the worker.
        if crate::pybridge::is_pyobj(callee) {
            // Governed FFI: a Python handle call is a foreign effect (ffi.call).
            // Gate + journal it under governance so the one-time import toll is
            // not a per-use bypass (§3 Component B, gap 2.2#2).
            if self.governed() {
                self.check_effect_op(ctx, span, "ffi.call")?;
            }
            return self.py_call_obj(ctx, callee, args, kwargs, span);
        }
        match callee {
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
                let result = self.eval(&scope, &l.body);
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
            Value::Suite(s) if s.kw == "template" => {
                let name = s.name.clone();
                self.eval_template(&name, args)
            }
            Value::Equation(def) => {
                let def = def.clone();
                self.call_equation(&def, args, span)
            }
            // A user-decorated callable (§5.53): dispatch to
            // `decorator(inner, [args], *dec_args)`; the decorator calls
            // `call(inner, args)` to proceed down the chain. Keyword arguments are
            // normalized into positional order (against the wrapped function's
            // params) so the positional `(fn, args)` protocol forwards them.
            Value::Decorated(d) => {
                let d = d.clone();
                let args = if kwargs.is_empty() {
                    args
                } else {
                    self.flatten_kwargs(&d.inner, args, kwargs, ctx)?
                };
                let mut dargs = Vec::with_capacity(2 + d.dec_args.len());
                dargs.push(d.inner.clone());
                dargs.push(Value::list(args));
                dargs.extend(d.dec_args.iter().cloned());
                self.call_value(ctx, &d.decorator, dargs, Vec::new(), span)
            }
            other => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("{} is not callable", other.type_name()),
            ),
        }
    }

    /// Full function call: params, decorators (policy push / container),
    /// effect-row check, contract handling, simulate/extern dispatch.
    pub fn call_fn(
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
        // Parameter binding: positional, then kwargs, then defaults.
        // Native @inject (§5.53): supply each managed singleton the caller omitted
        // as a keyword arg (by parameter name), robust across positional/keyword
        // call styles; an explicit argument overrides it.
        let (args, kwargs) = match self.inject_trailing(&ctx, &def, args, kwargs) {
            Ok(pair) => pair,
            Err(e) => {
                self.depth -= 1;
                return Err(e);
            }
        };
        let bind = self.bind_params(&ctx, &def.params, args, kwargs, &def.name);
        if let Err(e) = bind {
            self.depth -= 1;
            return Err(e);
        }
        // Debugger call frame (§5.48): pushed after binding so params show as
        // locals; popped on every exit below.
        let dbg_frame = self.dbg.is_some();
        if dbg_frame {
            self.dbg_push(&def.name, &module, &ctx.env);
        }
        // Decorators: policies + containers.
        let policies_before = self.policies.len();
        let container_before = self.active_container.clone();
        for dec in &def.decorators {
            let name = dec.name.last().cloned().unwrap_or_default();
            match ctx.env.get(&name) {
                Some(Value::Policy(p)) => self.policies.push(p),
                Some(Value::Suite(s)) if s.kw == "container" => {
                    self.active_container = Some(s.name.clone());
                }
                _ => {}
            }
        }
        let row = effect_row_paths(&def);
        let result = self.check_effects(&ctx, &def).and_then(|()| {
            self.check_callee_effects(&ctx, &def, &row)?;
            self.effect_stack.push(row);
            self.effect_scope_stack.push(effect_row_scopes(&def));
            self.frame_taint.push(false);
            let result = self.call_fn_body(&ctx, &def);
            self.frame_taint.pop();
            self.effect_stack.pop();
            self.effect_scope_stack.pop();
            result
        });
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
                // Feed the output distribution to any monitors on this function
                // (§5.9): a drift crossing runs its `on drifted:` block.
                if self.monitors.contains_key(&def.name) {
                    self.run_monitors(&def.name, &v)?;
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
        self.effect_stack.push(effect_row_paths(&fnval.def));
        self.effect_scope_stack.push(effect_row_scopes(&fnval.def));
        let result = self.call_fn(fnval, args, Vec::new(), Vec::new());
        self.effect_stack.pop();
        self.effect_scope_stack.pop();
        result
    }

    /// Native `@inject` (§5.53): resolve each declared managed component to its
    /// runtime-managed singleton (`suite_instance`, cached) and append it to the
    /// caller's positional args (injected params are trailing). The config
    /// boundary owns any fs/env reads, so the decorated function need not declare
    /// them.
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
            let inst = self.suite_instance(tyname)?;
            kwargs.push((pname.clone(), inst));
        }
        Ok((args, kwargs))
    }

    pub(crate) fn bind_params(
        &mut self,
        ctx: &Ctx,
        params: &[Param],
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        fname: &str,
    ) -> ExecResult<()> {
        // Names consumed by keyword so `**kwargs` collects only the surplus.
        let named: std::collections::BTreeSet<&str> = params
            .iter()
            .filter(|p| p.kind == ParamKind::Normal)
            .map(|p| p.name.as_str())
            .collect();
        let mut args = args.into_iter();
        for p in params {
            match p.kind {
                ParamKind::VarArgs => {
                    // Collect all remaining positional arguments into a tuple.
                    let rest: Vec<Value> = args.by_ref().collect();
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
                    ctx.env
                        .declare(&p.name, Value::Dict(Rc::new(std::cell::RefCell::new(map))));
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
            let v = match (v, &p.default) {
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
            // Config/args suite handles passed as values materialize to their
            // instances (container binds pass `LedgerConfig` by name).
            let v = self.materialize_suite(v)?;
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
        if !self.has_user_decorator(&def.decorators, &mctx) {
            return None;
        }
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
        }));
        let decorated = self.build_decorated(inner, &def.decorators, &mctx);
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
        };
        self.call_fn(&fnval, args, kwargs, extra)
    }

    pub fn materialize_suite(&mut self, v: Value) -> ExecResult<Value> {
        if let Value::Suite(s) = &v {
            if s.kw == "config" || s.kw == "args" {
                let name = s.name.clone();
                return self.suite_instance(&name);
            }
        }
        Ok(v)
    }

    fn call_fn_body(&mut self, ctx: &Ctx, def: &Rc<FnDef>) -> ExecResult<Value> {
        // Bytecode VM fast path (§5.36): compilable functions (no simulate/
        // stream/contracts/extern — the compiler bails on those) run on the VM.
        // Params are already bound in ctx.env; run_chunk seeds slots from them.
        if self.use_vm {
            if let Some(chunk) = self.get_or_compile(&ctx.module, def) {
                return self.run_chunk(ctx, &chunk, def.span);
            }
        }
        if def.simulate {
            return engine::simulate_call(self, ctx, def);
        }
        if def.stream {
            ctx.env.declare("__yields", Value::list(Vec::new()));
        }
        // Contract-only body => ported/bridge extern with contracts.
        if !body_has_executable(&def.body) && def.ret.is_some() && !def.sig_only {
            return self.call_extern(ctx, def);
        }
        // Contracts are enforced only at the outermost level: a function called
        // *during* a contract's evaluation runs its body but skips its own
        // require/ensure/check, so a self-referential property (`ensure f(x) ==
        // f(y)`) neither recurses nor re-checks (§5.7).
        let enforce_contracts = self.contract_depth == 0;
        let mut deferred_ensures: Vec<Expr> = Vec::new();
        let mut deferred_checks: Vec<Expr> = Vec::new();
        let mut flow_result = Value::None;
        let mut returned = false;
        for stmt in &def.body {
            match &stmt.kind {
                StmtKind::Ensure(e) if enforce_contracts => deferred_ensures.push(e.clone()),
                StmtKind::Ensure(_) => {}
                StmtKind::Check(e) if enforce_contracts && mentions_name(e, "result") => {
                    deferred_checks.push(e.clone())
                }
                _ => match self.exec_stmt(ctx, stmt) {
                    Ok(()) => {}
                    Err(Flow::Return(v)) => {
                        flow_result = v;
                        returned = true;
                        break;
                    }
                    Err(other) => return Err(other),
                },
            }
        }
        if def.stream && !returned {
            if let Some(y) = ctx.env.get("__yields") {
                flow_result = y;
            }
        }
        ctx.env.declare("result", flow_result.clone());
        self.contract_depth += 1;
        let ensure_result = (|| {
            for e in &deferred_ensures {
                if !self.eval(ctx, e)?.truthy() {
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
        Ok(flow_result)
    }

    /// Ported defs and bridge-exposed defs: contract-only bodies dispatched to
    /// the native registry, with require/ensure enforced on the boundary.
    fn call_extern(&mut self, ctx: &Ctx, def: &Rc<FnDef>) -> ExecResult<Value> {
        for stmt in &def.body {
            if let StmtKind::Require(e) = &stmt.kind {
                if !self.eval(ctx, e)?.truthy() {
                    return self.err_at(
                        ctx,
                        e.span,
                        "ContractViolation",
                        &format!("require failed in {}()", def.name),
                    );
                }
            }
        }
        let params: Vec<Value> = def
            .params
            .iter()
            .map(|p| ctx.env.get(&p.name).unwrap_or(Value::None))
            .collect();
        let result = crate::native::call_native(self, ctx, &def.name, &params, def)?;
        ctx.env.declare("result", result.clone());
        for stmt in &def.body {
            match &stmt.kind {
                StmtKind::Ensure(e) => {
                    if !self.eval(ctx, e)?.truthy() {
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
        Ok(result)
    }

    pub fn call_operator(&mut self, idx: usize, l: Value, r: Value) -> ExecResult<Value> {
        let (decl, module) = {
            let info = &self.operators[idx];
            (info.decl.clone(), info.module.clone())
        };
        // An operator shares a function's execution shape; adapt it to a FnDef.
        let fndef = FnDef {
            span: Span::dummy(),
            decorators: Vec::new(),
            type_params: Vec::new(),
            pub_: false,
            simulate: decl.simulate,
            stream: false,
            mut_: false,
            name: format!("operator{}", decl.op),
            params: decl.params.clone(),
            ret: decl.ret.clone(),
            effects: decl.effects.clone(),
            by: decl.by.clone(),
            from: None,
            body: decl.body.clone(),
            sig_only: false,
        };
        let fnval = FnVal {
            def: Rc::new(fndef),
            module,
            captured: None,
        };
        self.call_fn(&fnval, vec![l, r], Vec::new(), Vec::new())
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
        match recv {
            Value::List(items) => match m {
                "append" => {
                    items
                        .borrow_mut()
                        .push(args.into_iter().next().unwrap_or(Value::None));
                    Ok(Value::None)
                }
                "extend" => {
                    if let Some(Value::List(other)) = args.first() {
                        let extra = other.borrow().clone();
                        items.borrow_mut().extend(extra);
                    }
                    Ok(Value::None)
                }
                "join" => {
                    // list.join(sep) mirror of str.join.
                    let sep = args.first().map(|v| v.display()).unwrap_or_default();
                    let joined: Vec<String> = items.borrow().iter().map(|v| v.display()).collect();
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
                        a.as_f64()
                            .unwrap_or(0.0)
                            .partial_cmp(&b.as_f64().unwrap_or(0.0))
                            .unwrap_or(std::cmp::Ordering::Equal)
                            .then_with(|| a.display().cmp(&b.display()))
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
                    let k = args.first().map(|v| v.display()).unwrap_or_default();
                    Ok(map
                        .borrow()
                        .get(&k)
                        .cloned()
                        .unwrap_or_else(|| args.get(1).cloned().unwrap_or(Value::None)))
                }
                "keys" => Ok(Value::list(
                    map.borrow().keys().map(|k| Value::str(k.clone())).collect(),
                )),
                "values" => Ok(Value::list(map.borrow().values().cloned().collect())),
                "items" => Ok(Value::list(
                    map.borrow()
                        .iter()
                        .map(|(k, v)| Value::tuple(vec![Value::str(k.clone()), v.clone()]))
                        .collect(),
                )),
                "contains" | "has" => {
                    let k = args.first().map(|v| v.display()).unwrap_or_default();
                    Ok(Value::Bool(map.borrow().contains_key(&k)))
                }
                "set" | "put" => {
                    let k = args.first().map(|v| v.display()).unwrap_or_default();
                    let v = args.get(1).cloned().unwrap_or(Value::None);
                    map.borrow_mut().insert(k, v);
                    Ok(Value::None)
                }
                "pop" | "remove" => {
                    let k = args.first().map(|v| v.display()).unwrap_or_default();
                    Ok(map.borrow_mut().remove(&k).unwrap_or(Value::None))
                }
                "setdefault" => {
                    let k = args.first().map(|v| v.display()).unwrap_or_default();
                    let d = args.get(1).cloned().unwrap_or(Value::None);
                    let mut b = map.borrow_mut();
                    Ok(b.entry(k).or_insert(d).clone())
                }
                "update" => {
                    if let Some(Value::Dict(other)) = args.first() {
                        let extra = other.borrow().clone();
                        map.borrow_mut().extend(extra);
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
            Value::Str(s) => self.call_str_method(ctx, s, m, args, span),
            Value::Task(task) => match m {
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
                        if let Some(frame) = self.circuit_stack.last_mut() {
                            frame.task_terminal(task).map_err(|message| {
                                Flow::Error(RtError::new("CircuitStoreError", message))
                            })?;
                        }
                    }
                    Ok(Value::Bool(cancelled))
                }
                "await" => self.join_task(task, false),
                "join" => self.join_task(task, true),
                "status" => Ok(Value::str(task.status())),
                _ => self.err_at(
                    ctx,
                    span,
                    "AttributeError",
                    &format!("Task has no method '{m}'"),
                ),
            },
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
                let ty = s.ty.clone();
                // Struct/impl instance method (`x.method(...)`, §3.9/§5.30).
                if let Some((def, module)) = self.methods.get(&ty).and_then(|m2| m2.get(m)).cloned()
                {
                    return self.call_instance(recv.clone(), def, module, args, kwargs);
                }
                // Component method: run with injected fields in scope.
                let (decl, module) = match self.suites.get(&ty) {
                    Some(info) if info.decl.kw == "component" => {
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
                // User decorators on a component method take the wrapper path too.
                if let Some(r) =
                    self.maybe_call_decorated_method(&recv, &def, &module, &args, &kwargs)
                {
                    return r;
                }
                let extra: Vec<(String, Value)> = s
                    .fields
                    .borrow()
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .chain(std::iter::once(("self".to_string(), recv.clone())))
                    .collect();
                let fnval = FnVal {
                    def,
                    module,
                    captured: None,
                };
                self.call_fn(&fnval, args, kwargs, extra)
            }
            other => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("cannot call method '{m}' on {}", other.type_name()),
            ),
        }
    }

    fn join_task(&mut self, task: &Rc<TaskVal>, wrap_result: bool) -> ExecResult<Value> {
        let pending = {
            let mut state = task.state.borrow_mut();
            match std::mem::replace(&mut *state, TaskState::Running) {
                TaskState::Pending { expr, module, env } => Some((expr, module, env)),
                other => {
                    *state = other;
                    None
                }
            }
        };
        if let Some((expr, module, env)) = pending {
            let scope = Ctx { module, env };
            let depth_before = self.current_spawn_depth;
            let parent_before = self.current_work_parent.clone();
            self.current_spawn_depth = task.spawn_depth;
            self.current_work_parent = Some(format!("task-{}", task.id));
            match self.eval(&scope, &expr) {
                Ok(value) => *task.state.borrow_mut() = TaskState::Complete(value),
                Err(Flow::Error(err)) => *task.state.borrow_mut() = TaskState::Failed(err.value),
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
        match &*task.state.borrow() {
            TaskState::Complete(value) if wrap_result => Ok(Value::ok(value.clone())),
            TaskState::Complete(value) => Ok(value.clone()),
            TaskState::Failed(error) if wrap_result => Ok(Value::err(error.clone())),
            TaskState::Failed(error) => Err(Flow::Error(RtError {
                value: error.clone(),
                trace: Vec::new(),
            })),
            TaskState::Cancelled if wrap_result => {
                Ok(Value::err(Value::error("TaskError", "task was cancelled")))
            }
            TaskState::Cancelled => {
                Err(Flow::Error(RtError::new("TaskError", "task was cancelled")))
            }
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
        let arg0 = args.first().map(|v| v.display()).unwrap_or_default();
        match m {
            "replace" => {
                let to = args.get(1).map(|v| v.display()).unwrap_or_default();
                Ok(Value::str(s.replace(&arg0, &to)))
            }
            "split" => {
                let parts: Vec<Value> = if args.is_empty() {
                    s.split_whitespace().map(Value::str).collect()
                } else {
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
            "find" => Ok(Value::Int(char_index(s, &arg0, false))),
            "rfind" => Ok(Value::Int(char_index(s, &arg0, true))),
            "count" => Ok(Value::Int(if arg0.is_empty() {
                0
            } else {
                s.matches(&arg0).count() as i64
            })),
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
            "startswith" => Ok(Value::Bool(s.starts_with(&arg0))),
            "endswith" => Ok(Value::Bool(s.ends_with(&arg0))),
            "contains" => Ok(Value::Bool(s.contains(&arg0))),
            "join" => match args.first() {
                Some(Value::List(items)) => {
                    let parts: Vec<String> = items.borrow().iter().map(|v| v.display()).collect();
                    Ok(Value::str(parts.join(s.as_str())))
                }
                _ => Ok(Value::str(s.to_string())),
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
        // Python attributes/methods are accessed natively.
        if crate::pybridge::is_pyobj(base) {
            // Governed FFI: attribute access on a Python handle is a foreign call.
            if self.governed() {
                self.check_effect_op(ctx, span, "ffi.call")?;
            }
            return self.py_getattr(ctx, base, name, span);
        }
        match base {
            Value::Struct(s) => {
                if let Some(v) = s.fields.borrow().get(name) {
                    return Ok(v.clone());
                }
                // Component method or generic bound method.
                Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                })))
            }
            Value::Type(t) => match &**t {
                TypeRef::Enum(ename) => {
                    let known = self
                        .enums
                        .get(ename)
                        .map(|e| e.variants.iter().any(|v| v == name))
                        .unwrap_or(false);
                    if known {
                        Ok(Value::enum_val(ename, name, Vec::new()))
                    } else {
                        self.err_at(
                            ctx,
                            span,
                            "AttributeError",
                            &format!("enum {ename} has no variant '{name}'"),
                        )
                    }
                }
                TypeRef::Struct(_) => Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                }))),
            },
            Value::Module(ns) => Ok(match (ns.as_ref(), name) {
                ("monitors", _) => Value::Bool(true),
                // Rust std math constants surfaced as `math.pi` etc. (§5.32).
                ("math", "pi") => Value::Float(std::f64::consts::PI),
                ("math", "e") => Value::Float(std::f64::consts::E),
                ("math", "tau") => Value::Float(std::f64::consts::TAU),
                ("math", "inf") => Value::Float(f64::INFINITY),
                ("math", "nan") => Value::Float(f64::NAN),
                _ => Value::Builtin(Rc::from(format!("{ns}.{name}").as_str())),
            }),
            Value::Suite(s) => match s.kw.as_str() {
                "config" | "args" => {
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
            Value::Prompt(p) => match name {
                "tokens" => Ok(Value::Int(p.tokens())),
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
                "debug" => Ok(Value::str(p.debug_view())),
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
                _ => Ok(Value::str(format!("{}:{}", e.kind, name))),
            },
            Value::Str(s) => match name {
                "embedding" => Ok(Value::Embedding(Rc::new(self.engine.embed(s)))),
                _ => Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                }))),
            },
            Value::Enum(e) => match name {
                "name" => Ok(Value::str(e.variant.clone())),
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
                let (decl, module) = match self.bridges.get(&b.name) {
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
                    }))),
                    None => self.err_at(
                        ctx,
                        span,
                        "AttributeError",
                        &format!("bridge {} exposes no '{name}'", b.name),
                    ),
                }
            }
            Value::List(_) | Value::Dict(_) | Value::Task(_) | Value::Code(_) => {
                Ok(Value::Bound(Rc::new(BoundVal {
                    recv: base.clone(),
                    method: name.to_string(),
                })))
            }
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

    fn check_effects(&mut self, ctx: &Ctx, def: &FnDef) -> ExecResult<()> {
        let Some(effects) = &def.effects else {
            // Omitted row (§3.6): the effect set is *inferred*, fail-closed —
            // never a wildcard grant. There is nothing declared to police at
            // this entry gate; actual effectful operations remain gated per
            // operation, and `sema check` enforces the grade requirement
            // (an explicit row is mandatory at `assure silver`+).
            return Ok(());
        };
        for eff in effects {
            // `!{*}` claims *all* effects: it cannot be admitted under any
            // policy that forbids or restricts capability (fail-closed). It is
            // usable only under an empty/unrestricting policy stack — the
            // `assure bronze` escape hatch.
            if eff.is_wildcard() {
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
                            &format!(
                                "policy {} does not admit the wildcard effect row !{{*}} in {}(): {reason}; declare an explicit row",
                                policy.name, def.name
                            ),
                        );
                    }
                }
                self.journal.record(
                    "effect",
                    &[("path", "*".to_string()), ("fn", def.name.clone())],
                );
                continue;
            }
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
                        &format!(
                            "policy {} denies effect {path} in {}(): {reason}",
                            policy.name, def.name
                        ),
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
        let host = url
            .split("://")
            .nth(1)
            .unwrap_or(url)
            .split('/')
            .next()
            .unwrap_or(url)
            .to_string();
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
                        &format!("policy {} does not admit endpoint {host}", policy.name),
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
                    &format!(
                        "policy {} allows net.connect only to {:?}",
                        policy.name,
                        scoped
                            .iter()
                            .flat_map(|p| p.args.clone())
                            .collect::<Vec<_>>()
                    ),
                );
            }
        }
        self.journal.record("net.connect", &[("endpoint", host)]);
        Ok(())
    }

    pub(crate) fn check_effect_op(&mut self, ctx: &Ctx, span: Span, path: &str) -> ExecResult<()> {
        if let Some(row) = self.effect_stack.last() {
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
                    &format!("policy {} denies effect {path}: {reason}", policy.name),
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
                    if !self.governor_decision(path, "") {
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
        self.journal.record("effect", &[("path", path.to_string())]);
        Ok(())
    }

    pub(crate) fn check_effect_op_scoped(
        &mut self,
        ctx: &Ctx,
        span: Span,
        path: &str,
        scope: &str,
    ) -> ExecResult<()> {
        if let Some(row) = self.effect_scope_stack.last() {
            let declared = row.iter().any(|(declared_path, args)| {
                declared_path == "*"
                    || (declared_path == path && args.iter().any(|arg| arg == scope))
            });
            if !declared {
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
            let scoped_allows = policy
                .allow
                .iter()
                .filter(|pattern| pattern.path == path && !pattern.args.is_empty())
                .collect::<Vec<_>>();
            if !scoped_allows.is_empty()
                && !scoped_allows
                    .iter()
                    .any(|pattern| pattern.args.iter().any(|arg| arg == scope))
            {
                return self.err_at(
                    ctx,
                    span,
                    "Denied",
                    &format!("policy {} does not allow {path}(\"{scope}\")", policy.name),
                );
            }
            if policy
                .forbid
                .iter()
                .any(|pattern| pattern.path == path && pattern.args.iter().any(|arg| arg == scope))
            {
                return self.err_at(
                    ctx,
                    span,
                    "Denied",
                    &format!("policy {} forbids {path}(\"{scope}\")", policy.name),
                );
            }
        }
        self.check_effect_op(ctx, span, path)
    }

    fn check_callee_effects(&mut self, ctx: &Ctx, def: &FnDef, row: &[String]) -> ExecResult<()> {
        let Some(parent) = self.effect_stack.last() else {
            return Ok(());
        };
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
            // `with budget(tokens=N, calls=M) as b:` — like a meter, but a model
            // call that pushes spend past a cap raises `BudgetExceeded` (§3.6).
            WithHead::Expr { value, as_ } if matches!(&value.kind, ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Name(n) if n == "budget")) =>
            {
                let ExprKind::Call { args, .. } = &value.kind else {
                    unreachable!()
                };
                let cap = |k: &str, this: &mut Self| -> ExecResult<Option<i64>> {
                    match args.kwargs.iter().find(|(name, _)| name == k) {
                        Some((_, e)) => Ok(this.eval(ctx, e)?.as_f64().map(|x| x as i64)),
                        None => Ok(None),
                    }
                };
                let cap_tokens = cap("tokens", self)?;
                let cap_calls = cap("calls", self)?;
                let acc = Interp::new_usage_acc();
                self.budget_stack.push(crate::interp::BudgetFrame {
                    acc: acc.clone(),
                    cap_tokens,
                    cap_calls,
                });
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
                let scope = Ctx {
                    module: ctx.module.clone(),
                    env: ctx.env.child(),
                };
                if let Some(n) = as_ {
                    scope.env.declare(n, v);
                }
                self.exec_block(&scope, body)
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
                Ok(v) if v.truthy() => None,
                Ok(_) => Some(Value::error(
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
        Err(Flow::Error(RtError {
            value: errv,
            trace: Vec::new(),
        }))
    }

    pub fn exec_emit(
        &mut self,
        ctx: &Ctx,
        event: &[String],
        args: &CallArgs,
        _span: Span,
    ) -> ExecResult<()> {
        let event_name = event.last().cloned().unwrap_or_default();
        let mut fields = BTreeMap::new();
        for (k, v) in &args.kwargs {
            fields.insert(k.clone(), self.eval(ctx, v)?);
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
                s.decl.kw == "subscriber"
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
                    body: Some(body),
                    ..
                } if name == "handle" => {
                    let bind = args
                        .first()
                        .and_then(|a| match &a.kind {
                            ExprKind::Name(n) => Some(n.clone()),
                            _ => None,
                        })
                        .unwrap_or_else(|| "event".to_string());
                    Some((bind, body.clone()))
                }
                _ => None,
            });
            if let Some((bind, body)) = handle {
                let scope = Ctx {
                    module: module.clone(),
                    env: self.menv(&module).child(),
                };
                scope.env.declare(&bind, payload.clone());
                match self.exec_block(&scope, &body) {
                    Ok(()) | Err(Flow::Return(_)) => {}
                    Err(Flow::Error(err)) => {
                        // Subscriber isolation: journal, do not poison the emitter.
                        self.journal.record(
                            "subscriber.error",
                            &[("subscriber", decl.name.clone()), ("error", err.message())],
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
    /// self-repair packet (§5.48), retries up to `restart limit=N`, and — if all
    /// retries fail — runs the `fallback <expr>` (recovering) or re-raises. A
    /// configured `heal`/generate model is handed the repair packet to record a
    /// suggested fix (bounded), closing the debug→repair loop. Code patching stays
    /// external: the runtime never rewrites running code, it retries + surfaces.
    pub fn exec_supervise(
        &mut self,
        ctx: &Ctx,
        args: &[Expr],
        body: Option<&Block>,
    ) -> ExecResult<()> {
        let label = args
            .first()
            .map(|a| self.span_text(&ctx.module, a.span))
            .unwrap_or_default();
        self.journal
            .record("supervise.enter", &[("scope", label.clone())]);
        let Some(body) = body else { return Ok(()) };

        // Split config directives from the executable work.
        let mut restart_limit = 0i64;
        let mut fallback: Option<Expr> = None;
        // The `heal` block's config kwargs (budget/window/scope) + its acceptance
        // gauntlet body (`require` gates + `rollout` stages), captured for the
        // gauntlet run if restarts are exhausted (§5.11 / RUNTIME §5.2).
        let mut heal: Option<(&Vec<(String, Expr)>, Option<&Block>)> = None;
        let mut work: Vec<&Stmt> = Vec::new();
        for stmt in body {
            match &stmt.kind {
                StmtKind::Directive {
                    name, kwargs, args, ..
                } if name == "restart" => {
                    if let Some((_, e)) = kwargs.iter().find(|(k, _)| k == "limit") {
                        restart_limit = self
                            .eval(ctx, e)
                            .ok()
                            .and_then(|v| v.as_f64())
                            .map(|x| x as i64)
                            .unwrap_or(0);
                    }
                    let _ = args;
                }
                StmtKind::Directive { name, args, .. } if name == "fallback" => {
                    fallback = args.first().cloned();
                }
                StmtKind::Directive {
                    name, kwargs, body, ..
                } if name == "heal" => {
                    heal = Some((kwargs, body.as_ref()));
                }
                // Other config directives (on_error/...) are journaled.
                StmtKind::Directive { name, .. } if matches!(name.as_str(), "on_error") => {
                    self.journal.record(
                        "supervise.config",
                        &[("scope", label.clone()), ("directive", name.clone())],
                    );
                }
                _ => work.push(stmt),
            }
        }

        // Run the work, retrying on error up to `restart_limit` times.
        let mut attempt = 0i64;
        // At most one heal attempt per supervise entry (the `budget` bound).
        let mut heal_used = false;
        loop {
            let mut failed: Option<crate::errors::RtError> = None;
            for stmt in &work {
                match self.exec_stmt(ctx, stmt) {
                    Ok(()) => {}
                    Err(Flow::Error(e)) => {
                        failed = Some(e);
                        break;
                    }
                    // A real control-flow signal (return/break/continue) is not a
                    // fault — propagate it.
                    Err(other) => return Err(other),
                }
            }
            let Some(err) = failed else {
                if attempt > 0 {
                    self.journal.record(
                        "supervise.recovered",
                        &[("scope", label.clone()), ("attempt", attempt.to_string())],
                    );
                }
                return Ok(());
            };
            // Capture the repair packet and record the failure.
            self.capture_error(&err);
            self.journal.record(
                "supervise.failure",
                &[
                    ("scope", label.clone()),
                    ("attempt", attempt.to_string()),
                    ("error", format!("{}: {}", err.kind(), err.message())),
                ],
            );
            // Restart first (transient-fault assumption) — a governed decision.
            if attempt < restart_limit {
                attempt += 1;
                self.journal.decision(
                    "restart",
                    &[
                        ("scope", label.clone()),
                        ("attempt", attempt.to_string()),
                        ("of", restart_limit.to_string()),
                    ],
                );
                continue;
            }
            // Restarts exhausted → last resort: the governed self-heal gauntlet.
            // It proposes a patch and evaluates every acceptance gate. When live
            // patching is enabled (`[heal] apply = "live"`) and all gates hold, it
            // hot-swaps the running code and we RE-RUN the work once with the
            // patched version. Otherwise the patch is staged and the run recovers
            // via `fallback` (applying to running code stays the external path).
            if let Some((kwargs, hbody)) = heal {
                if !heal_used {
                    heal_used = true;
                    if self.run_heal_gauntlet(ctx, &label, kwargs, hbody) {
                        self.journal.decision(
                            "heal",
                            &[
                                ("scope", label.clone()),
                                ("verdict", "applied".to_string()),
                                ("action", "retry".to_string()),
                            ],
                        );
                        continue; // re-run the work with the hot-swapped code
                    }
                }
            }
            if let Some(fb) = &fallback {
                let v = self.eval(ctx, fb)?;
                self.journal.decision(
                    "fallback",
                    &[
                        ("scope", label.clone()),
                        ("value", crate::interp::preview(&v.display(), 96)),
                    ],
                );
                return Ok(());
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
    ) -> bool {
        let eval_kw = |me: &mut Self, key: &str| -> Option<String> {
            kwargs
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, e)| me.eval(ctx, e).map(|v| v.display()).unwrap_or_default())
        };
        let budget = eval_kw(self, "budget").unwrap_or_else(|| "1".into());
        let window = eval_kw(self, "window").unwrap_or_default();
        self.journal.decision(
            "heal",
            &[
                ("scope", scope.to_string()),
                ("verdict", "attempt".to_string()),
                ("budget", budget),
                ("window", window),
            ],
        );
        // The healer proposes the minimal fix (model-backed, bounded).
        let patch_source = self.emit_heal_suggestion(ctx, scope);

        // Evaluate the acceptance gauntlet: every `require` gate must hold.
        let mut all_pass = true;
        let mut stages = "shadow -> canary -> full".to_string();
        if let Some(b) = body {
            for stmt in b {
                match &stmt.kind {
                    StmtKind::Require(expr) => {
                        let gate = self.span_text(&ctx.module, expr.span);
                        let ok = self.eval(ctx, expr).map(|v| v.truthy()).unwrap_or(false);
                        self.journal.decision(
                            "heal.gate",
                            &[
                                ("scope", scope.to_string()),
                                ("gate", gate),
                                ("result", if ok { "pass" } else { "fail" }.to_string()),
                            ],
                        );
                        if !ok {
                            all_pass = false;
                        }
                    }
                    StmtKind::Directive { name, .. } if name == "rollout" => {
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
            return false;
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
        applied
    }

    /// Hand the captured repair packet to a configured heal/generate model and
    /// journal + return its suggested fix (bounded, best-effort). The suggestion
    /// is what the gauntlet installs in `live` mode.
    fn emit_heal_suggestion(&mut self, ctx: &Ctx, scope: &str) -> String {
        let _ = ctx;
        let packet = match self.build_trace() {
            Value::Struct(t) => t
                .fields
                .borrow()
                .get("markdown")
                .map(|v| v.display())
                .unwrap_or_default(),
            _ => String::new(),
        };
        if packet.is_empty() {
            return String::new();
        }
        let prompt =
            format!("A supervised Sema scope failed. Propose the minimal fix.\n\n{packet}");
        let suggestion = self.agent_generate(&prompt, 128, || {
            "(configure [models] generate for a heal suggestion)".to_string()
        });
        self.journal.decision(
            "heal.suggestion",
            &[
                ("scope", scope.to_string()),
                ("patch_preview", crate::interp::preview(&suggestion, 160)),
            ],
        );
        suggestion
    }

    pub fn exec_directive(
        &mut self,
        ctx: &Ctx,
        name: &str,
        args: &[Expr],
        _kwargs: &[(String, Expr)],
        body: Option<&Block>,
        _span: Span,
    ) -> ExecResult<()> {
        match name {
            "supervise" => self.exec_supervise(ctx, args, body),
            "scope" => {
                if let Some(body) = body {
                    self.exec_block(ctx, body)?;
                }
                Ok(())
            }
            "role" => {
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
            "text" => {
                if self.template_sink.is_some() {
                    let v = match args.first() {
                        Some(e) => self.eval(ctx, e)?.display(),
                        None => String::new(),
                    };
                    if let Some((role, lines)) = self.template_sink.as_mut() {
                        lines.push((role.clone(), v));
                    }
                }
                Ok(())
            }
            // Neurosymbolic constraint solving (§5.51): `solve:` / `solve all:`.
            "solve" if body.is_some() => {
                let all = args
                    .iter()
                    .any(|a| matches!(&a.kind, ExprKind::Name(n) if n == "all"));
                self.exec_solve(ctx, body.unwrap(), all, _span)
            }
            // All remaining soft-keyword directives are declarative config in
            // tier-0: journal their presence, never evaluate their arguments.
            other => {
                self.journal
                    .record("directive", &[("name", other.to_string())]);
                Ok(())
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
            if matches!(e.kind, ExprKind::Semantics(_)) {
                self.run_check(&ctx, e)?;
            } else if !self.eval(&ctx, e)?.truthy() {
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
                    ("tokens", p.tokens().to_string()),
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
    /// matching transition (slot replacement via templates + contracts).
    pub fn run_context_transition(
        &mut self,
        caller: &Ctx,
        context_name: &str,
        transition: &str,
    ) -> ExecResult<Option<Value>> {
        let Some(info) = self.suites.get(context_name) else {
            return Ok(None);
        };
        if info.decl.kw != "context" {
            return Ok(None);
        }
        let decl = info.decl.clone();
        let module = info.module.clone();
        let mut fields = BTreeMap::new();
        fields.insert("name".to_string(), Value::str(context_name));
        fields.insert("state".to_string(), Value::str("idle"));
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
                if name == "slot" {
                    let slot_name = args
                        .first()
                        .map(|a| self.span_text(&mctx.module, a.span))
                        .unwrap_or_else(|| "base".into());
                    if let Some((_, expr)) = kwargs.first() {
                        let v = self.eval(&mctx, expr)?;
                        if let Value::Struct(s) = &self_val {
                            s.fields.borrow_mut().insert(format!("slot_{slot_name}"), v);
                        }
                    }
                }
            }
        }
        // Find + run the transition matching the `on` name.
        for stmt in &decl.body {
            if let StmtKind::Directive {
                name,
                kwargs,
                body: Some(body),
                ..
            } = &stmt.kind
            {
                if name != "transition" {
                    continue;
                }
                let on = kwargs
                    .iter()
                    .find(|(k, _)| k == "on")
                    .map(|(_, e)| self.span_text(&module, e.span));
                if on.as_deref() != Some(transition) {
                    continue;
                }
                let to = kwargs
                    .iter()
                    .find(|(k, _)| k == "->")
                    .map(|(_, e)| self.span_text(&module, e.span))
                    .unwrap_or_default();
                let scope = Ctx {
                    module: caller.module.clone(),
                    env: caller.env.child(),
                };
                scope.env.declare("self", self_val.clone());
                for tstmt in body {
                    match &tstmt.kind {
                        StmtKind::Directive {
                            name, args, kwargs, ..
                        } if name == "replace" => {
                            let slot_name = args
                                .get(1)
                                .map(|a| self.span_text(&scope.module, a.span))
                                .unwrap_or_else(|| "task".into());
                            if let Some((_, expr)) = kwargs.first() {
                                let v = self.eval(&scope, expr)?;
                                if let Value::Struct(s) = &self_val {
                                    s.fields.borrow_mut().insert(format!("slot_{slot_name}"), v);
                                }
                            }
                        }
                        StmtKind::Ensure(e) => {
                            if !self.eval(&scope, e)?.truthy() {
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
                return Ok(Some(self_val));
            }
        }
        Ok(None)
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
                match info.decl.kw.as_str() {
                    "component" => {
                        let (decl, module) = (info.decl.clone(), info.module.clone());
                        return self.build_component(ctx, &decl, &module, span);
                    }
                    "config" | "args" => return self.suite_instance(ty_name),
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
                .filter(|s| s.decl.kw == "container")
                .map(|s| s.decl.name.clone())
                .collect(),
        };
        for cname in container_names {
            let Some(info) = self.suites.get(&cname) else {
                continue;
            };
            if info.decl.kw != "container" {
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
                if name != "bind" {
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
                    if info.decl.kw == "component" {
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
                if name == "inject" {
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
        let v = self.build_config_group(&ctx, name, &decl.body, &ConfigOverlay::default(), decl.kw == "config")?;
        self.di_cache.insert(key, v.clone());
        Ok(v)
    }

    fn build_config_group(
        &mut self,
        ctx: &Ctx,
        ty: &str,
        body: &Block,
        inherited: &ConfigOverlay,
        is_config: bool,
    ) -> ExecResult<Value> {
        const GROUP_EXCLUDES: &[&str] = &[
            "source", "lifetime", "inject", "expose", "bind", "args", "config", "export", "queue",
            "handle",
        ];
        // 1. Build this level's overlay from its `source` directives. File sources
        //    (yaml/json/toml) are kept apart from env/cli so an unknown *file* key
        //    can be flagged (a typo guard); env/cli overlay only declared paths.
        let mut file_here: Option<Value> = None;
        let mut over_here: Option<Value> = None;
        for stmt in body {
            if let StmtKind::Directive { name, args, kwargs, .. } = &stmt.kind {
                if name == "source" {
                    let loaded = self.load_source(ctx, args, stmt.span)?;
                    // `source ... as <alias>` nests the overlay under <alias>, so
                    // multiple sources/configs never collide at the root.
                    let loaded = match (source_alias(kwargs), loaded) {
                        (Some(a), Some(v)) => Some(Value::Dict(Rc::new(
                            std::cell::RefCell::new(std::collections::BTreeMap::from([(a, v)])),
                        ))),
                        (_, other) => other,
                    };
                    match source_kind(args).as_str() {
                        "env" | "cli" => over_here = merge_over(over_here.take(), loaded),
                        _ => file_here = merge_over(file_here.take(), loaded),
                    }
                }
            }
        }
        // `file` (defaults-excluded file subtree) drives ONLY the unknown-key
        // check. Values come from `merged`: the parent overlay with this level's
        // own sources folded on top (env/cli over file). Never re-fold the parent
        // file here, or it would out-rank an env override inherited from above.
        let file = merge_over(inherited.file.clone(), file_here.clone());
        let local = merge_over(file_here, over_here);
        let merged = merge_over(inherited.merged.clone(), local);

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
                        Some(d) => self.eval(&scope, d)?,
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
                            if !self.eval(&wscope, w)?.truthy() {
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
                    value,
                    ..
                } => {
                    let default = self.eval(&scope, value)?;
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
                } if !GROUP_EXCLUDES.contains(&name.as_str()) => {
                    let child = ConfigOverlay {
                        merged: ov_child(&merged, name),
                        file: ov_child(&file, name),
                    };
                    let nested =
                        self.build_config_group(&scope, &format!("{ty}.{name}"), group, &child, is_config)?;
                    scope.env.declare(name, nested.clone());
                    fields.insert(name.clone(), nested);
                    declared.insert(name.clone());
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
                Some(Value::Dict(d)) => dict_to_record(ty, &d.borrow()),
                _ => Value::Struct(Rc::new(StructVal {
                    ty: ty.to_string(),
                    fields: std::cell::RefCell::new(BTreeMap::new()),
                })),
            });
        }
        // 3. Unknown-key guard: a key present in a FILE source but not declared at
        //    this level is a typo / shape defect (§5.15) — fail loudly, not silent.
        if let (Some(Value::Dict(d)), Some(gspan)) = (&file, body.first().map(|s| s.span)) {
            for k in d.borrow().keys() {
                if !declared.contains(k) {
                    return self.err_at(&scope, gspan, "ConfigValidationError", &format!("unknown config key '{ty}.{k}' from a file source (not a declared field)"));
                }
            }
        }
        // 4. Cross-field `require` clauses, checked on the final overlaid values.
        for e in &requires {
            if !self.eval(&scope, e)?.truthy() {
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
                let p = self.eval(ctx, path_expr)?.display();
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
                    _ => {
                        return self.err_at(
                            ctx,
                            span,
                            "ConfigError",
                            "config source `toml` is not yet supported; use yaml or json",
                        )
                    }
                };
                match parsed {
                    Ok(v @ Value::Dict(_)) => Ok(Some(v)),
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
                    Some(e) => self.eval(ctx, e)?.display(),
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
                Ok(env_overlay(&prefix))
            }
            "cli" => match args.get(1) {
                Some(e) => {
                    let v = self.eval(ctx, e)?;
                    Ok(cli_overlay(&v))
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
fn merge_over(base: Option<Value>, top: Option<Value>) -> Option<Value> {
    match (base, top) {
        (b, None) => b,
        (None, t) => t,
        (Some(Value::Dict(bd)), Some(Value::Dict(td))) => {
            let mut m = bd.borrow().clone();
            for (k, v) in td.borrow().iter() {
                if let Some(mv) = merge_over(m.get(k).cloned(), Some(v.clone())) {
                    m.insert(k.clone(), mv);
                }
            }
            Some(Value::Dict(Rc::new(std::cell::RefCell::new(m))))
        }
        (_, t) => t,
    }
}

/// Convert a parsed config mapping into a nested, dot-accessible record
/// (`Value::Struct`) — the schemaless/dynamic `config` materialization (§5.15).
/// Nested mappings recurse; lists map element-wise; scalars keep the type the
/// YAML/JSON parser inferred (int/float/bool/str).
fn dict_to_record(ty: &str, dict: &BTreeMap<String, Value>) -> Value {
    let mut fields = BTreeMap::new();
    for (k, v) in dict {
        fields.insert(k.clone(), value_to_record(&format!("{ty}.{k}"), v));
    }
    Value::Struct(Rc::new(StructVal {
        ty: ty.to_string(),
        fields: std::cell::RefCell::new(fields),
    }))
}

fn value_to_record(ty: &str, v: &Value) -> Value {
    match v {
        Value::Dict(d) => dict_to_record(ty, &d.borrow()),
        Value::List(l) => Value::list(l.borrow().iter().map(|e| value_to_record(ty, e)).collect()),
        other => other.clone(),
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
        Value::Int(_) => match &v {
            Value::Int(_) => Ok(v),
            Value::Float(f) if f.fract() == 0.0 => Ok(Value::Int(*f as i64)),
            Value::Str(s) => match s.trim().parse::<i64>() {
                Ok(n) => Ok(Value::Int(n)),
                Err(_) => mismatch("int", &v),
            },
            _ => mismatch("int", &v),
        },
        Value::Float(_) => match &v {
            Value::Float(_) => Ok(v),
            Value::Int(i) => Ok(Value::Float(*i as f64)),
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
            other => Ok(Value::str(other.display())),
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
        Value::Int(_) => "int",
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
fn env_overlay(prefix: &str) -> Option<Value> {
    let mut root: BTreeMap<String, Value> = BTreeMap::new();
    let mut any = false;
    for (k, val) in std::env::vars() {
        let Some(rest) = k.strip_prefix(prefix) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let path: Vec<String> = rest.split("__").map(|s| s.to_lowercase()).collect();
        insert_path(&mut root, &path, Value::str(val));
        any = true;
    }
    if any {
        Some(Value::Dict(Rc::new(std::cell::RefCell::new(root))))
    } else {
        None
    }
}

/// Nested overlay dict from CLI `dotted.path=value` override strings.
fn cli_overlay(v: &Value) -> Option<Value> {
    let Value::List(l) = v else { return None };
    let mut root: BTreeMap<String, Value> = BTreeMap::new();
    let mut any = false;
    for item in l.borrow().iter() {
        if let Value::Str(s) = item {
            if let Some((path, val)) = s.split_once('=') {
                let keys: Vec<String> = path.split('.').map(|x| x.trim().to_string()).collect();
                insert_path(&mut root, &keys, Value::str(val.to_string()));
                any = true;
            }
        }
    }
    if any {
        Some(Value::Dict(Rc::new(std::cell::RefCell::new(root))))
    } else {
        None
    }
}

/// Insert `v` at the nested `path` in `map`, creating intermediate dicts.
fn insert_path(map: &mut BTreeMap<String, Value>, path: &[String], v: Value) {
    match path {
        [] => {}
        [last] => {
            map.insert(last.clone(), v);
        }
        [head, tail @ ..] => {
            let entry = map
                .entry(head.clone())
                .or_insert_with(|| Value::Dict(Rc::new(std::cell::RefCell::new(BTreeMap::new()))));
            if let Value::Dict(d) = entry {
                insert_path(&mut d.borrow_mut(), tail, v);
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

fn effect_row_paths(def: &FnDef) -> Vec<String> {
    def.effects
        .as_ref()
        .map(|effects| {
            effects
                .iter()
                .map(|eff| {
                    if eff.is_wildcard() {
                        "*".to_string()
                    } else {
                        crate::governor::canonical_effect(&eff.path.join("."))
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn effect_row_scopes(def: &FnDef) -> Vec<(String, Vec<String>)> {
    def.effects
        .as_ref()
        .map(|effects| {
            effects
                .iter()
                .map(|effect| {
                    let path = if effect.is_wildcard() {
                        "*".to_string()
                    } else {
                        crate::governor::canonical_effect(&effect.path.join("."))
                    };
                    let args = effect
                        .args
                        .iter()
                        .filter_map(|arg| match &arg.kind {
                            ExprKind::Lit(Lit::Str(value)) | ExprKind::Name(value) => {
                                Some(value.clone())
                            }
                            _ => None,
                        })
                        .collect();
                    (path, args)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn row_declares(row: &[String], path: &str) -> bool {
    row.iter()
        .any(|p| p == "*" || p == path || path.starts_with(&format!("{p}.")))
}

/// Row-level policy verdict for one declared effect path. Forbid entries with
/// excepts pass here (their endpoints are checked at the operation).
fn deny_reason(policy: &PolicyVal, path: &str) -> Option<String> {
    let mut has_scoped_forbid = false;
    for pat in &policy.forbid {
        if pat.path == path {
            if pat.excepts.is_empty() {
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
            } if dname == "expose" => {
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

pub fn body_has_executable(body: &Block) -> bool {
    body.iter().any(|s| {
        matches!(
            s.kind,
            StmtKind::Expr(_)
                | StmtKind::Assign { .. }
                | StmtKind::Return(_)
                | StmtKind::Yield(_)
                | StmtKind::If { .. }
                | StmtKind::While { .. }
                | StmtKind::LoopUntil { .. }
                | StmtKind::For { .. }
                | StmtKind::Match { .. }
                | StmtKind::With { .. }
                | StmtKind::Expect { .. }
                | StmtKind::Emit { .. }
        )
    })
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
