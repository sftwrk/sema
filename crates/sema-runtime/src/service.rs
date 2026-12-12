//! Typed service interfaces and the bounded `sema.service/v1` HTTP transport.
//!
//! A service declaration compiles to one canonical schema digest. The first
//! remote call performs a fail-closed digest handshake; calls then use the same
//! canonical Sema JSON codec as every other language boundary. Redirects are
//! disabled, request/response sizes are bounded, and only explicitly
//! idempotent methods receive deadline-bounded transport retries.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::rc::Rc;
use std::time::{Duration, Instant};

use sema_core::ast::{
    DeclKind, Directive, EnumDecl, Expr, ExprKind, FStringPart, FnDef, ImplDecl, Lit, Module,
    ParamKind, StmtKind, StructDecl, SuiteDecl, SuiteKind, Type, TypeKind,
};
use sema_core::span::Span;
use sha2::{Digest, Sha256};

use crate::errors::{ExecResult, Flow};
use crate::interp::{Ctx, Interp};
use crate::json::{self, JsonLimits};
use crate::value::{FnVal, Value};

const PROTOCOL: &str = "sema.service/v1";
const HANDSHAKE_ROUTE: &str = "__sema/handshake";
const CALL_ROUTE: &str = "__sema/call";
const MAX_BODY_BYTES: usize = 1024 * 1024;
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const WIRE_LIMITS: JsonLimits = JsonLimits {
    bytes: MAX_BODY_BYTES,
    depth: 64,
    members: 10_000,
    string_bytes: 256 * 1024,
};

#[derive(Clone)]
pub(crate) struct ServiceMethod {
    pub def: Rc<FnDef>,
    pub idempotent: bool,
}

#[derive(Clone)]
pub(crate) struct ServiceInfo {
    pub endpoint: String,
    pub schema_sha256: String,
    pub methods: BTreeMap<String, ServiceMethod>,
    pub timeout: Duration,
    pub retry_limit: usize,
}

/// Aggregate declarations that participate in a service's content-addressed
/// wire artifact. The catalog is built before declarations are registered so
/// schema identity never depends on source order.
#[derive(Clone, Default)]
pub(crate) struct WireCatalog {
    structs: BTreeMap<String, StructDecl>,
    enums: BTreeMap<String, EnumDecl>,
}

impl WireCatalog {
    pub(crate) fn from_modules<'a>(modules: impl IntoIterator<Item = &'a Module>) -> Self {
        let mut catalog = Self::default();
        for module in modules {
            for declaration in &module.decls {
                match &declaration.kind {
                    DeclKind::Struct(structure) => {
                        catalog
                            .structs
                            .insert(structure.name.clone(), (**structure).clone());
                    }
                    DeclKind::Enum(enumeration) => {
                        catalog
                            .enums
                            .insert(enumeration.name.clone(), (**enumeration).clone());
                    }
                    _ => {}
                }
            }
        }
        catalog
    }

    fn contains(&self, name: &str) -> bool {
        self.structs.contains_key(name) || self.enums.contains_key(name)
    }
}

pub(crate) fn build_service_info(
    service: &SuiteDecl,
    catalog: &WireCatalog,
) -> Result<ServiceInfo, String> {
    let endpoint_path = service
        .at
        .as_ref()
        .and_then(expression_path)
        .ok_or_else(|| format!("service `{}` requires `at endpoints.<name>`", service.name))?;
    if endpoint_path.len() != 2 || endpoint_path[0] != "endpoints" {
        return Err(format!(
            "service `{}` endpoint must be exactly `endpoints.<name>`",
            service.name
        ));
    }
    let endpoint = endpoint_path[1].clone();
    let mut methods = BTreeMap::new();
    let mut canonical_methods = BTreeMap::new();
    let mut referenced_types = BTreeSet::new();
    let mut timeout = HTTP_TIMEOUT;
    let mut retry_limit = 2;
    let mut budget_seen = false;
    for statement in &service.body {
        let StmtKind::Def(def) = &statement.kind else {
            match &statement.kind {
                StmtKind::Sem { .. }
                | StmtKind::Expr(Expr {
                    kind: ExprKind::Lit(Lit::Str(_)),
                    ..
                }) => continue,
                StmtKind::Directive {
                    name,
                    args,
                    kwargs,
                    body,
                } if name == &Directive::Budget => {
                    if budget_seen {
                        return Err(format!(
                            "service `{}` declares more than one budget",
                            service.name
                        ));
                    }
                    (timeout, retry_limit) =
                        parse_service_budget(&service.name, args, kwargs, body.as_ref())?;
                    budget_seen = true;
                    continue;
                }
                StmtKind::Directive { name, .. } if name == &Directive::Use => {
                    return Err(format!(
                        "service `{}` protocol sessions are not implemented by the v1 HTTP transport",
                        service.name
                    ));
                }
                _ => {
                    return Err(format!(
                        "service `{}` bodies may contain only documentation, one budget, and method signatures",
                        service.name
                    ));
                }
            }
        };
        if !def.sig_only {
            return Err(format!(
                "service method `{}.{}` must be a signature without a body",
                service.name, def.name
            ));
        }
        let typed_parameters = def
            .params
            .iter()
            .map(|parameter| match &parameter.ty {
                Some(ty)
                    if parameter.kind == ParamKind::Normal && parameter.default.is_none() =>
                {
                    Some((parameter.name.as_str(), ty))
                }
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| {
                format!(
                    "service method `{}.{}` requires typed, non-variadic parameters without defaults",
                    service.name, def.name
                )
            })?;
        let ret = def.ret.as_ref().ok_or_else(|| {
            format!(
                "service method `{}.{}` requires an explicit return type",
                service.name, def.name
            )
        })?;
        let mut parameters = Vec::with_capacity(def.params.len());
        for (name, ty) in typed_parameters {
            let ty = wire_type(ty, catalog, &mut referenced_types)?;
            parameters.push(format!("{name}:{ty}"));
        }
        let ret = wire_type(ret, catalog, &mut referenced_types)?;
        let idempotent = def
            .decorators
            .iter()
            .any(|decorator| decorator.name.join(".") == "idempotent");
        let signature = format!(
            "{}({})->{ret};idempotent={idempotent}",
            def.name,
            parameters.join(",")
        );
        if canonical_methods
            .insert(def.name.clone(), signature)
            .is_some()
        {
            return Err(format!(
                "service `{}` declares method `{}` more than once",
                service.name, def.name
            ));
        }
        methods.insert(
            def.name.clone(),
            ServiceMethod {
                def: Rc::new((**def).clone()),
                idempotent,
            },
        );
    }
    if methods.is_empty() {
        return Err(format!(
            "service `{}` has no method signatures",
            service.name
        ));
    }
    let mut schema = format!(
        "{PROTOCOL}\nservice={}\nendpoint={endpoint}\ntimeout_ms={}\nretry_limit={retry_limit}\n",
        service.name,
        timeout.as_millis()
    );
    for signature in canonical_methods.values() {
        schema.push_str("method=");
        schema.push_str(signature);
        schema.push('\n');
    }
    for (name, definition) in wire_definitions(catalog, referenced_types)? {
        schema.push_str("type=");
        schema.push_str(&name);
        schema.push('=');
        schema.push_str(&definition);
        schema.push('\n');
    }
    Ok(ServiceInfo {
        endpoint,
        schema_sha256: format!("{:x}", Sha256::digest(schema.as_bytes())),
        methods,
        timeout,
        retry_limit,
    })
}

pub(crate) fn validate_service_implementation(
    implementation: &ImplDecl,
    services: &BTreeMap<String, ServiceInfo>,
    catalog: &WireCatalog,
) -> Result<(), String> {
    if implementation.trait_name.is_some() {
        return Ok(());
    }
    let TypeKind::Named { path, args } = &implementation.for_type.kind else {
        return Ok(());
    };
    if !args.is_empty() {
        return Ok(());
    }
    let Some(service_name) = path.last() else {
        return Ok(());
    };
    let Some(service) = services.get(service_name) else {
        return Ok(());
    };
    let mut methods = BTreeMap::new();
    for statement in &implementation.items {
        match &statement.kind {
            StmtKind::Def(method) => {
                if methods.insert(method.name.clone(), &**method).is_some() {
                    return Err(format!(
                        "service implementation `{service_name}` repeats method `{}`",
                        method.name
                    ));
                }
            }
            StmtKind::Sem { .. }
            | StmtKind::Expr(Expr {
                kind: ExprKind::Lit(Lit::Str(_)),
                ..
            }) => {}
            _ => {
                return Err(format!(
                    "service implementation `{service_name}` may contain only documentation and method definitions"
                ));
            }
        }
    }
    for method_name in methods.keys() {
        if !service.methods.contains_key(method_name) {
            return Err(format!(
                "service implementation `{service_name}` defines unknown method `{method_name}`"
            ));
        }
    }
    for (method_name, expected) in &service.methods {
        let actual = methods.get(method_name).ok_or_else(|| {
            format!("service implementation `{service_name}` is missing method `{method_name}`")
        })?;
        if actual.sig_only {
            return Err(format!(
                "service implementation `{service_name}.{method_name}` requires a method body"
            ));
        }
        if actual.params.len() != expected.def.params.len() {
            return Err(format!(
                "service implementation `{service_name}.{method_name}` has {} parameters; interface requires {}",
                actual.params.len(),
                expected.def.params.len()
            ));
        }
        for (actual, expected) in actual.params.iter().zip(&expected.def.params) {
            let actual_type = actual.ty.as_ref().ok_or_else(|| {
                format!(
                    "service implementation `{service_name}.{method_name}` parameter `{}` requires the interface type",
                    actual.name
                )
            })?;
            let expected_type = expected.ty.as_ref().ok_or_else(|| {
                format!(
                    "service interface `{service_name}.{method_name}` parameter `{}` has no type",
                    expected.name
                )
            })?;
            if actual.name != expected.name
                || actual.kind != ParamKind::Normal
                || actual.default.is_some()
                || canonical_wire_type(actual_type, catalog)?
                    != canonical_wire_type(expected_type, catalog)?
            {
                return Err(format!(
                    "service implementation `{service_name}.{method_name}` parameter `{}` does not match interface parameter `{}`",
                    actual.name, expected.name
                ));
            }
        }
        let actual_return = actual.ret.as_ref().ok_or_else(|| {
            format!(
                "service implementation `{service_name}.{method_name}` requires the interface return type"
            )
        })?;
        let expected_return = expected.def.ret.as_ref().ok_or_else(|| {
            format!("service interface `{service_name}.{method_name}` has no return type")
        })?;
        if canonical_wire_type(actual_return, catalog)?
            != canonical_wire_type(expected_return, catalog)?
        {
            return Err(format!(
                "service implementation `{service_name}.{method_name}` return type does not match the interface"
            ));
        }
    }
    Ok(())
}

fn canonical_wire_type(ty: &Type, catalog: &WireCatalog) -> Result<String, String> {
    wire_type(ty, catalog, &mut BTreeSet::new())
}

fn parse_service_budget(
    service: &str,
    args: &[Expr],
    kwargs: &[(String, Expr)],
    body: Option<&Vec<sema_core::ast::Stmt>>,
) -> Result<(Duration, usize), String> {
    if !args.is_empty() || body.is_some() {
        return Err(format!(
            "service `{service}` budget accepts only `time=` and `retries=`"
        ));
    }
    let mut timeout = HTTP_TIMEOUT;
    let mut retry_limit = 2;
    let mut seen = BTreeSet::new();
    for (name, value) in kwargs {
        if !seen.insert(name.as_str()) {
            return Err(format!("service `{service}` budget repeats `{name}`"));
        }
        match (name.as_str(), &value.kind) {
            // `time` is the shared budget key (§5.54): here a per-request wall
            // cap, 1ms..60s, under the one millisecond-duration rule.
            ("time", _) => {
                timeout = crate::budget::duration_millis(value, Duration::from_secs(60))
                    .map_err(|message| format!("service `{service}` budget `time=` {message}"))?;
            }
            ("deadline", _) => {
                return Err(format!(
                    "service `{service}` budget `deadline=` was renamed: write `time=` with a duration literal (`time=250ms`)"
                ));
            }
            ("retries", ExprKind::Lit(Lit::Int(value))) if (0..=5).contains(value) => {
                retry_limit = *value as usize;
            }
            ("retries", _) => {
                return Err(format!(
                    "service `{service}` retries must be an integer from 0 through 5"
                ));
            }
            _ => {
                return Err(format!(
                    "service `{service}` budget has unknown field `{name}`; it takes `time=` and `retries=`"
                ));
            }
        }
    }
    Ok((timeout, retry_limit))
}

fn expression_path(expression: &Expr) -> Option<Vec<String>> {
    match &expression.kind {
        ExprKind::Name(name) => Some(vec![name.clone()]),
        ExprKind::Attr { obj, name } => {
            let mut path = expression_path(obj)?;
            path.push(name.clone());
            Some(path)
        }
        _ => None,
    }
}

fn wire_type(
    ty: &Type,
    catalog: &WireCatalog,
    referenced: &mut BTreeSet<String>,
) -> Result<String, String> {
    match &ty.kind {
        TypeKind::Named { path, args } => {
            let name = path.join(".");
            if matches!(
                name.as_str(),
                "any"
                    | "Any"
                    | "Model"
                    | "Agent"
                    | "Circuit"
                    | "Task"
                    | "Code"
                    | "Bridge"
                    | "Module"
                    | "Suite"
                    | "PythonObject"
                    | "Stream"
            ) {
                return Err(format!("type `{name}` is not wire-mappable"));
            }
            if catalog.contains(&name) {
                referenced.insert(name.clone());
            } else if let Some(short_name) = path.last().filter(|name| catalog.contains(name)) {
                referenced.insert(short_name.clone());
            }
            if args.is_empty() {
                Ok(name)
            } else {
                let args = args
                    .iter()
                    .map(|argument| wire_type(argument, catalog, referenced))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("{name}[{}]", args.join(",")))
            }
        }
        TypeKind::Tuple(items) => Ok(format!(
            "({})",
            items
                .iter()
                .map(|item| wire_type(item, catalog, referenced))
                .collect::<Result<Vec<_>, _>>()?
                .join(",")
        )),
        TypeKind::Union(items) => Ok(items
            .iter()
            .map(|item| wire_type(item, catalog, referenced))
            .collect::<Result<Vec<_>, _>>()?
            .join("|")),
        TypeKind::None => Ok("None".into()),
        TypeKind::Fn { .. } => Err("function types are not wire-mappable".into()),
    }
}

fn wire_definitions(
    catalog: &WireCatalog,
    referenced: BTreeSet<String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut pending = referenced;
    let mut definitions = BTreeMap::new();
    while let Some(name) = pending.pop_first() {
        if definitions.contains_key(&name) {
            continue;
        }
        let mut nested = BTreeSet::new();
        let definition = if let Some(structure) = catalog.structs.get(&name) {
            let mut fields = Vec::with_capacity(structure.fields.len());
            for field in &structure.fields {
                let ty = wire_type(&field.ty, catalog, &mut nested)?;
                let invariant = field
                    .where_
                    .as_ref()
                    .map(canonical_contract_expr)
                    .transpose()?
                    .unwrap_or_else(|| "-".into());
                let default = field
                    .default
                    .as_ref()
                    .map(canonical_contract_expr)
                    .transpose()?
                    .unwrap_or_else(|| "-".into());
                fields.push(format!(
                    "{}:{ty};sem={};where={invariant};coerce={};default={default};named={}",
                    field.name,
                    field
                        .sem
                        .as_deref()
                        .map_or_else(|| "-".into(), |value| format!("{value:?}")),
                    field
                        .coerce_by
                        .as_ref()
                        .map_or_else(|| "-".into(), |path| path.join(".")),
                    field
                        .named
                        .as_deref()
                        .map_or_else(|| "-".into(), |value| format!("{value:?}")),
                ));
            }
            format!(
                "struct{};traits={};fields=[{}]",
                canonical_type_params(&structure.type_params),
                structure.traits.join("+"),
                fields.join("|")
            )
        } else if let Some(enumeration) = catalog.enums.get(&name) {
            let mut variants = Vec::with_capacity(enumeration.variants.len());
            for variant in &enumeration.variants {
                let mut parameters = Vec::with_capacity(variant.params.len());
                for parameter in &variant.params {
                    if parameter.kind != ParamKind::Normal {
                        return Err(format!(
                            "enum `{name}` variant `{}` has a non-wire variadic payload",
                            variant.name
                        ));
                    }
                    let ty = parameter.ty.as_ref().ok_or_else(|| {
                        format!(
                            "enum `{name}` variant `{}` payload `{}` requires a wire type",
                            variant.name, parameter.name
                        )
                    })?;
                    let ty = wire_type(ty, catalog, &mut nested)?;
                    let default = parameter
                        .default
                        .as_ref()
                        .map(canonical_contract_expr)
                        .transpose()?
                        .unwrap_or_else(|| "-".into());
                    parameters.push(format!("{}:{ty};default={default}", parameter.name));
                }
                variants.push(format!("{}({})", variant.name, parameters.join(",")));
            }
            format!(
                "enum{};traits={};variants=[{}]",
                canonical_type_params(&enumeration.type_params),
                enumeration.traits.join("+"),
                variants.join("|")
            )
        } else {
            continue;
        };
        definitions.insert(name, definition);
        pending.extend(nested);
    }
    Ok(definitions)
}

fn canonical_type_params(parameters: &[sema_core::ast::TypeParam]) -> String {
    if parameters.is_empty() {
        return String::new();
    }
    format!(
        "[{}]",
        parameters
            .iter()
            .map(|parameter| format!("{}:{}", parameter.name, parameter.bounds.join("+")))
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn canonical_contract_expr(expression: &Expr) -> Result<String, String> {
    let render_many = |items: &[Expr]| {
        items
            .iter()
            .map(canonical_contract_expr)
            .collect::<Result<Vec<_>, _>>()
            .map(|items| items.join(","))
    };
    match &expression.kind {
        ExprKind::Lit(Lit::Int(value)) => Ok(format!("int:{value}")),
        ExprKind::Lit(Lit::BigInt(value)) => Ok(format!("bigint:{value}")),
        ExprKind::Lit(Lit::Float(value)) => Ok(format!("float:{:016x}", value.to_bits())),
        ExprKind::Lit(Lit::Str(value)) => Ok(format!("str:{value:?}")),
        ExprKind::Lit(Lit::Bool(value)) => Ok(format!("bool:{value}")),
        ExprKind::Lit(Lit::NoneLit) => Ok("none".into()),
        ExprKind::Name(name) => Ok(format!("name:{name}")),
        ExprKind::SqlString(value) => Ok(format!("sql:{value:?}")),
        ExprKind::List(items) => Ok(format!("list:[{}]", render_many(items)?)),
        ExprKind::Tuple(items) => Ok(format!("tuple:({})", render_many(items)?)),
        ExprKind::Set(items) => {
            let mut items = items
                .iter()
                .map(canonical_contract_expr)
                .collect::<Result<Vec<_>, _>>()?;
            items.sort();
            Ok(format!("set:{{{}}}", items.join(",")))
        }
        ExprKind::Dict(items) => Ok(format!(
            "dict:{{{}}}",
            items
                .iter()
                .map(|(key, value)| Ok(format!(
                    "{}:{}",
                    canonical_contract_expr(key)?,
                    canonical_contract_expr(value)?
                )))
                .collect::<Result<Vec<_>, String>>()?
                .join(",")
        )),
        ExprKind::FString(parts) => Ok(format!(
            "fstr:[{}]",
            parts
                .iter()
                .map(|part| match part {
                    FStringPart::Lit(value) => Ok(format!("lit:{value:?}")),
                    FStringPart::Expr { expr, format } => Ok(format!(
                        "expr:{}:{:?}",
                        canonical_contract_expr(expr)?,
                        format
                    )),
                })
                .collect::<Result<Vec<_>, String>>()?
                .join(",")
        )),
        ExprKind::Attr { obj, name } => {
            Ok(format!("attr:{}.{name}", canonical_contract_expr(obj)?))
        }
        ExprKind::Index { obj, index } => Ok(format!(
            "index:{}[{}]",
            canonical_contract_expr(obj)?,
            canonical_contract_expr(index)?
        )),
        ExprKind::Slice {
            obj,
            start,
            stop,
            step,
        } => Ok(format!(
            "slice:{}[{}:{}:{}]",
            canonical_contract_expr(obj)?,
            canonical_optional_expr(start.as_deref())?,
            canonical_optional_expr(stop.as_deref())?,
            canonical_optional_expr(step.as_deref())?
        )),
        ExprKind::Call { func, args } => Ok(format!(
            "call:{}({})",
            canonical_contract_expr(func)?,
            canonical_call_args(args)?
        )),
        ExprKind::Unary { op, expr } => {
            Ok(format!("unary:{op:?}:{}", canonical_contract_expr(expr)?))
        }
        ExprKind::Binary { op, left, right } => Ok(format!(
            "binary:{op:?}:{}:{}",
            canonical_contract_expr(left)?,
            canonical_contract_expr(right)?
        )),
        ExprKind::Try(value) => Ok(format!("try:{}", canonical_contract_expr(value)?)),
        ExprKind::Cond { then, cond, else_ } => Ok(format!(
            "cond:{}:{}:{}",
            canonical_contract_expr(then)?,
            canonical_contract_expr(cond)?,
            canonical_contract_expr(else_)?
        )),
        ExprKind::Is {
            value,
            type_name,
            negated,
            ..
        } => Ok(format!(
            "is:{negated}:{type_name}:{}",
            canonical_contract_expr(value)?
        )),
        _ => Err("wire contracts/defaults contain a non-canonical expression".into()),
    }
}

fn canonical_optional_expr(expression: Option<&Expr>) -> Result<String, String> {
    expression
        .map(canonical_contract_expr)
        .transpose()
        .map(|value| value.unwrap_or_else(|| "-".into()))
}

fn canonical_call_args(args: &sema_core::ast::CallArgs) -> Result<String, String> {
    let mut rendered = args
        .args
        .iter()
        .map(canonical_contract_expr)
        .collect::<Result<Vec<_>, _>>()?;
    for (name, value) in &args.kwargs {
        rendered.push(format!("{name}={}", canonical_contract_expr(value)?));
    }
    Ok(rendered.join(","))
}

impl Interp {
    pub(crate) fn call_service(
        &mut self,
        ctx: &Ctx,
        service_name: &str,
        method_name: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        let service = match self.services.get(service_name).cloned() {
            Some(service) => service,
            None => {
                return self.err_at(
                    ctx,
                    span,
                    "ServiceError",
                    &format!("unknown service `{service_name}`"),
                )
            }
        };
        let method = match service.methods.get(method_name).cloned() {
            Some(method) => method,
            None => {
                return self.err_at(
                    ctx,
                    span,
                    "ServiceError",
                    &format!("service `{service_name}` has no method `{method_name}`"),
                )
            }
        };
        let bind_ctx = Ctx {
            module: ctx.module.clone(),
            env: ctx.env.child(),
        };

        let qualified = format!("{service_name}.{method_name}");
        self.bind_params(&bind_ctx, &method.def.params, args, kwargs, &qualified)?;
        let mut arguments = BTreeMap::new();
        let mut local_args = Vec::with_capacity(method.def.params.len());
        for parameter in &method.def.params {
            let value = bind_ctx.env.get(&parameter.name).ok_or_else(|| {
                crate::errors::Flow::Error(crate::errors::RtError::new(
                    "ServiceError",
                    format!("bound service argument `{}` disappeared", parameter.name),
                ))
            })?;
            let value = self
                .coerce_to_type(
                    value,
                    parameter
                        .ty
                        .as_ref()
                        .expect("validated service parameter type"),
                )
                .map_err(|reason| {
                    service_flow(
                        "ServiceRequestError",
                        format!(
                            "caller supplied an invalid `{}` argument to `{qualified}`: {reason}",
                            parameter.name
                        ),
                    )
                })?;
            local_args.push(value.clone());
            arguments.insert(parameter.name.clone(), value);
        }

        let local_binding = self
            .uses_local_service_implementation(service_name)
            .map_err(|reason| service_flow("ServiceBindingError", reason))?;
        if local_binding {
            return self.call_local_service(
                ctx,
                service_name,
                method_name,
                &service,
                &method,
                local_args,
                span,
            );
        }

        let endpoint_key = format!("endpoints.{}", service.endpoint);
        let endpoint = match self.config.values.get(&endpoint_key).cloned() {
            Some(endpoint) => endpoint,
            None => {
                return self.err_at(
                    ctx,
                    span,
                    "ServiceUnreachable",
                    &format!("missing sema.toml setting `{endpoint_key}`"),
                )
            }
        };
        if let Err(reason) = validate_endpoint(&endpoint) {
            return self.err_at(ctx, span, "ServiceUnreachable", &reason);
        }
        self.check_effect_op_scoped(ctx, span, "net.connect", &service.endpoint)?;

        let handshake_key = format!("{endpoint}\n{}", service.schema_sha256);
        if !self.service_handshakes.contains(&handshake_key) {
            self.check_endpoint(ctx, &endpoint, span)?;
            let request = object([
                ("protocol", Value::str(PROTOCOL)),
                ("service", Value::str(service_name)),
                ("schema_sha256", Value::str(&service.schema_sha256)),
            ]);
            let response = self.service_post(
                ctx,
                span,
                &route(&endpoint, HANDSHAKE_ROUTE),
                &request,
                service.timeout,
            )?;
            validate_handshake(&response, service_name, &service.schema_sha256)
                .map_err(|reason| service_flow("ServiceVersionSkew", reason))?;
            self.service_handshakes.insert(handshake_key);
            self.journal.decision(
                "service.handshake",
                &[
                    ("service", service_name.to_string()),
                    ("endpoint", service.endpoint.clone()),
                    ("schema_sha256", service.schema_sha256.clone()),
                ],
            );
        }

        let call_id = self.next_service_call_id;
        self.next_service_call_id = self.next_service_call_id.checked_add(1).ok_or_else(|| {
            crate::errors::Flow::Error(crate::errors::RtError::new(
                "ResourceLimit",
                "service call identity overflow",
            ))
        })?;
        let correlation_id = format!("{service_name}:{method_name}:{call_id}");
        let request = object([
            ("protocol", Value::str(PROTOCOL)),
            ("service", Value::str(service_name)),
            ("method", Value::str(method_name)),
            ("schema_sha256", Value::str(&service.schema_sha256)),
            ("correlation_id", Value::str(&correlation_id)),
            ("arguments", Value::dict(arguments)),
        ]);
        self.journal.decision(
            "service.call.start",
            &[
                ("service", service_name.to_string()),
                ("method", method_name.to_string()),
                ("schema_sha256", service.schema_sha256.clone()),
                ("correlation_id", correlation_id.clone()),
                ("idempotent", method.idempotent.to_string()),
                ("binding", "remote".into()),
            ],
        );
        let deadline = Instant::now()
            .checked_add(service.timeout)
            .unwrap_or_else(Instant::now);
        let attempt_limit = if method.idempotent {
            service.retry_limit.saturating_add(1)
        } else {
            1
        };
        let call_url = route(&endpoint, CALL_ROUTE);
        let mut successful_response = None;
        for attempt in 1..=attempt_limit {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                let failure = service_flow(
                    "ServiceDeadlineExceeded",
                    format!("service call `{correlation_id}` exceeded its total deadline"),
                );
                record_service_failure(self, service_name, method_name, &correlation_id, &failure);
                return Err(failure);
            };
            if let Err(failure) = self.check_endpoint(ctx, &endpoint, span) {
                record_service_failure(self, service_name, method_name, &correlation_id, &failure);
                return Err(failure);
            }
            match self.service_post(ctx, span, &call_url, &request, remaining) {
                Ok(response) => {
                    successful_response = Some(response);
                    break;
                }
                Err(failure)
                    if method.idempotent
                        && attempt < attempt_limit
                        && retryable_service_failure(&failure) =>
                {
                    self.journal.decision(
                        "service.call.retry",
                        &[
                            ("service", service_name.to_string()),
                            ("method", method_name.to_string()),
                            ("correlation_id", correlation_id.clone()),
                            ("attempt", attempt.to_string()),
                            ("reason", flow_kind(&failure)),
                        ],
                    );
                    let backoff = Duration::from_millis(
                        10_u64
                            .checked_shl((attempt - 1).min(6) as u32)
                            .unwrap_or(640),
                    );
                    if deadline
                        .checked_duration_since(Instant::now())
                        .is_none_or(|remaining| remaining <= backoff)
                    {
                        record_service_failure(
                            self,
                            service_name,
                            method_name,
                            &correlation_id,
                            &failure,
                        );
                        return Err(failure);
                    }
                    std::thread::sleep(backoff);
                }
                Err(failure) => {
                    record_service_failure(
                        self,
                        service_name,
                        method_name,
                        &correlation_id,
                        &failure,
                    );
                    return Err(failure);
                }
            }
        }
        let response = successful_response.expect("bounded service attempt produced no outcome");
        let value = match decode_call_response(
            &response,
            service_name,
            &service.schema_sha256,
            &correlation_id,
        ) {
            Ok(value) => value,
            Err(error) => {
                let failure = Flow::Error(crate::errors::RtError::with_evidence(
                    &error.kind,
                    error.message,
                    error.evidence,
                ));
                record_service_failure(self, service_name, method_name, &correlation_id, &failure);
                return Err(failure);
            }
        };
        let ret = method
            .def
            .ret
            .as_ref()
            .expect("validated service return type");
        let value = match self.coerce_to_type(value, ret) {
            Ok(value) => value,
            Err(reason) => {
                let failure = service_flow("ServiceDecodeError", reason);
                record_service_failure(self, service_name, method_name, &correlation_id, &failure);
                return Err(failure);
            }
        };
        self.journal.decision(
            "service.call",
            &[
                ("service", service_name.to_string()),
                ("method", method_name.to_string()),
                ("schema_sha256", service.schema_sha256),
                ("correlation_id", correlation_id),
                ("binding", "remote".into()),
            ],
        );
        Ok(value)
    }

    fn uses_local_service_implementation(&self, service_name: &str) -> Result<bool, String> {
        let Some(container_name) = &self.active_container else {
            return Ok(false);
        };
        let container = self
            .suites
            .get(container_name)
            .ok_or_else(|| format!("active container `{container_name}` is not registered"))?;
        if container.decl.kw != SuiteKind::Container {
            return Err(format!(
                "active suite `{container_name}` is not a container"
            ));
        }
        let mut binding = None;
        for statement in &container.decl.body {
            let StmtKind::Directive {
                name, args, kwargs, ..
            } = &statement.kind
            else {
                continue;
            };
            if name != &Directive::Bind
                || !matches!(
                    args.first(),
                    Some(Expr {
                        kind: ExprKind::Name(name),
                        ..
                    }) if name == service_name
                )
            {
                continue;
            }
            if binding.is_some() {
                return Err(format!(
                    "container `{container_name}` binds service `{service_name}` more than once"
                ));
            }
            let provider = kwargs
                .iter()
                .find_map(|(name, value)| (name == "=").then_some(value))
                .ok_or_else(|| {
                    format!(
                        "container `{container_name}` binding for `{service_name}` has no provider"
                    )
                })?;
            let ExprKind::Name(provider) = &provider.kind else {
                return Err(format!(
                    "container `{container_name}` binding for `{service_name}` must name `local` or `remote`"
                ));
            };
            binding = Some(match provider.as_str() {
                "local" => true,
                "remote" => false,
                other => {
                    return Err(format!(
                        "container `{container_name}` binding for `{service_name}` has unknown provider `{other}`"
                    ))
                }
            });
        }
        Ok(binding.unwrap_or(false))
    }

    #[allow(clippy::too_many_arguments)]
    fn call_local_service(
        &mut self,
        ctx: &Ctx,
        service_name: &str,
        method_name: &str,
        service: &ServiceInfo,
        method: &ServiceMethod,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        let Some((definition, module)) = self
            .methods
            .get(service_name)
            .and_then(|methods| methods.get(method_name))
            .cloned()
        else {
            return self.err_at(
                ctx,
                span,
                "ServiceImplementationError",
                &format!(
                    "container selected local service `{service_name}`, but `{service_name}.{method_name}` has no implementation"
                ),
            );
        };
        let call_id = self.next_service_call_id;
        self.next_service_call_id = self.next_service_call_id.checked_add(1).ok_or_else(|| {
            Flow::Error(crate::errors::RtError::new(
                "ResourceLimit",
                "service call identity overflow",
            ))
        })?;
        let correlation_id = format!("{service_name}:{method_name}:{call_id}");
        self.journal.decision(
            "service.call.start",
            &[
                ("service", service_name.to_string()),
                ("method", method_name.to_string()),
                ("schema_sha256", service.schema_sha256.clone()),
                ("correlation_id", correlation_id.clone()),
                ("idempotent", method.idempotent.to_string()),
                ("binding", "local".into()),
            ],
        );
        let function = FnVal {
            def: definition,
            module,
            captured: None,
            policies: Vec::new(),
        };
        let value = match self.call_fn(&function, args, Vec::new(), Vec::new()) {
            Ok(value) => value,
            Err(failure) => {
                record_service_failure(self, service_name, method_name, &correlation_id, &failure);
                return Err(failure);
            }
        };
        let ret = method
            .def
            .ret
            .as_ref()
            .expect("validated service return type");
        let value = match self.coerce_to_type(value, ret) {
            Ok(value) => value,
            Err(reason) => {
                let failure = service_flow(
                    "ServiceImplementationError",
                    format!(
                        "local service `{service_name}.{method_name}` returned an invalid value: {reason}"
                    ),
                );
                record_service_failure(self, service_name, method_name, &correlation_id, &failure);
                return Err(failure);
            }
        };
        self.journal.decision(
            "service.call",
            &[
                ("service", service_name.to_string()),
                ("method", method_name.to_string()),
                ("schema_sha256", service.schema_sha256.clone()),
                ("correlation_id", correlation_id),
                ("binding", "local".into()),
            ],
        );
        Ok(value)
    }

    fn service_post(
        &mut self,
        ctx: &Ctx,
        span: Span,
        url: &str,
        value: &Value,
        timeout: Duration,
    ) -> ExecResult<BTreeMap<String, Value>> {
        let body = json::try_to_json_with_limits(value, WIRE_LIMITS)
            .map_err(|error| service_flow("ServiceDecodeError", error.to_string()))?;
        let agent = ureq::builder().redirects(0).build();
        let request = agent
            .post(url)
            .timeout(timeout)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json")
            .set("Sema-Service-Protocol", PROTOCOL);
        let response = match request.send_string(&body) {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(error) => {
                let message = error.to_string();
                let kind = if message.to_ascii_lowercase().contains("timed out") {
                    "ServiceDeadlineExceeded"
                } else {
                    "ServiceUnreachable"
                };
                return self.err_at(ctx, span, kind, &message);
            }
        };
        let status = response.status();
        let body =
            read_response(response).map_err(|reason| service_flow("ServiceDecodeError", reason))?;
        if !(200..300).contains(&status) {
            let kind = if status == 408 {
                "ServiceDeadlineExceeded"
            } else if status == 429 || status >= 500 {
                "ServiceUnavailable"
            } else {
                "ServiceRemoteError"
            };
            return self.err_at(
                ctx,
                span,
                kind,
                &format!("remote HTTP status {status}: {body}"),
            );
        }
        json::parse_object_with_limits(&body, WIRE_LIMITS)
            .map_err(|reason| service_flow("ServiceDecodeError", reason))
    }
}

fn flow_kind(flow: &Flow) -> String {
    match flow {
        Flow::Error(error) => error.kind(),
        Flow::Return(_) => "Return".into(),
        Flow::Propagate(_) => "Propagate".into(),
        Flow::Break => "Break".into(),
        Flow::Continue => "Continue".into(),
    }
}

fn retryable_service_failure(flow: &Flow) -> bool {
    matches!(
        flow,
        Flow::Error(error)
            if matches!(
                error.kind().as_str(),
                "ServiceUnreachable" | "ServiceDeadlineExceeded" | "ServiceUnavailable"
            )
    )
}

fn record_service_failure(
    interp: &mut Interp,
    service: &str,
    method: &str,
    correlation_id: &str,
    failure: &Flow,
) {
    interp.journal.decision(
        "service.call.failure",
        &[
            ("service", service.to_string()),
            ("method", method.to_string()),
            ("correlation_id", correlation_id.to_string()),
            ("reason", flow_kind(failure)),
        ],
    );
}

fn object<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::dict(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
    )
}

fn route(endpoint: &str, route: &str) -> String {
    format!("{}/{route}", endpoint.trim_end_matches('/'))
}

fn validate_endpoint(endpoint: &str) -> Result<(), String> {
    let parsed = url::Url::parse(endpoint)
        .map_err(|error| format!("invalid service endpoint `{endpoint}`: {error}"))?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err(format!(
            "service endpoint `{endpoint}` must be an http(s) URL without credentials or a fragment"
        ));
    }
    Ok(())
}

fn read_response(response: ureq::Response) -> Result<String, String> {
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take((MAX_BODY_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("read service response: {error}"))?;
    if bytes.len() > MAX_BODY_BYTES {
        return Err(format!(
            "service response exceeds the {MAX_BODY_BYTES}-byte limit"
        ));
    }
    String::from_utf8(bytes).map_err(|_| "service response is not UTF-8".into())
}

fn validate_handshake(
    response: &BTreeMap<String, Value>,
    service: &str,
    schema_sha256: &str,
) -> Result<(), String> {
    let expected = BTreeSet::from(["accepted", "protocol", "schema_sha256", "service"]);
    if response.keys().map(String::as_str).collect::<BTreeSet<_>>() != expected {
        return Err("handshake response has an invalid field set".into());
    }
    if text(response, "protocol")? != PROTOCOL
        || text(response, "service")? != service
        || text(response, "schema_sha256")? != schema_sha256
        || !matches!(response.get("accepted"), Some(Value::Bool(true)))
    {
        return Err(format!(
            "service `{service}` rejected or returned a mismatched schema handshake"
        ));
    }
    Ok(())
}

struct ServiceResponseError {
    kind: String,
    message: String,
    evidence: Vec<Value>,
}

fn service_response_error(
    kind: impl Into<String>,
    message: impl Into<String>,
) -> ServiceResponseError {
    ServiceResponseError {
        kind: kind.into(),
        message: message.into(),
        evidence: Vec::new(),
    }
}

fn decode_call_response(
    response: &BTreeMap<String, Value>,
    service: &str,
    schema_sha256: &str,
    correlation_id: &str,
) -> Result<Value, ServiceResponseError> {
    for (name, expected) in [
        ("protocol", PROTOCOL),
        ("service", service),
        ("schema_sha256", schema_sha256),
        ("correlation_id", correlation_id),
    ] {
        let actual = text(response, name)
            .map_err(|error| service_response_error("ServiceDecodeError", error))?;
        if actual != expected {
            return Err(service_response_error(
                "ServiceVersionSkew",
                format!("call response field `{name}` does not match the request"),
            ));
        }
    }
    match (response.get("result"), response.get("error")) {
        (Some(result), None) => {
            let expected = BTreeSet::from([
                "correlation_id",
                "protocol",
                "result",
                "schema_sha256",
                "service",
            ]);
            if response.keys().map(String::as_str).collect::<BTreeSet<_>>() != expected {
                return Err(service_response_error(
                    "ServiceDecodeError",
                    "successful call response has an invalid field set",
                ));
            }
            Ok(result.clone())
        }
        (None, Some(Value::Dict(error))) => {
            let expected = BTreeSet::from([
                "correlation_id",
                "error",
                "protocol",
                "schema_sha256",
                "service",
            ]);
            if response.keys().map(String::as_str).collect::<BTreeSet<_>>() != expected {
                return Err(service_response_error(
                    "ServiceDecodeError",
                    "failed call response has an invalid field set",
                ));
            }
            let envelope = Value::Dict(error.clone());
            let error = error.borrow();
            let allowed = BTreeSet::from([
                "blame",
                "evidence",
                "journal_ref",
                "kind",
                "message",
                "origin",
            ]);
            if error.keys().any(
                |field| !matches!(field, Value::Str(field) if allowed.contains(field.as_str())),
            ) {
                return Err(service_response_error(
                    "ServiceDecodeError",
                    "remote error envelope has an unknown field",
                ));
            }
            let kind = match error.get("kind") {
                Some(Value::Str(kind))
                    if !kind.is_empty()
                        && kind.len() <= 128
                        && kind.chars().all(|character| {
                            character.is_ascii_alphanumeric() || "._".contains(character)
                        }) =>
                {
                    kind.to_string()
                }
                _ => {
                    return Err(service_response_error(
                        "ServiceDecodeError",
                        "remote error `kind` must be a bounded identifier",
                    ))
                }
            };
            let message = match error.get("message") {
                Some(Value::Str(message)) => message.to_string(),
                _ => {
                    return Err(service_response_error(
                        "ServiceDecodeError",
                        "remote error `message` must be a string",
                    ))
                }
            };
            Err(ServiceResponseError {
                kind: format!("Remote({kind})"),
                message,
                evidence: vec![envelope],
            })
        }
        _ => Err(service_response_error(
            "ServiceDecodeError",
            "call response requires exactly one of `result` or `error`",
        )),
    }
}

fn text(response: &BTreeMap<String, Value>, field: &str) -> Result<String, String> {
    match response.get(field) {
        Some(Value::Str(value)) => Ok(value.to_string()),
        _ => Err(format!("service response field `{field}` must be a string")),
    }
}

fn service_flow(kind: &'static str, message: impl Into<String>) -> crate::errors::Flow {
    crate::errors::Flow::Error(crate::errors::RtError::new(kind, message))
}
