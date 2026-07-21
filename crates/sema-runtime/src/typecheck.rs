//! Whole-project conservative static checking over the shared typed-IR vocabulary
//! (`sema_core::typed_ir`; LANGUAGE §3.1).
//!
//! The pass builds one registry for functions, structs, enums, traits, native
//! signatures, and equation declarations, then performs flow-sensitive local
//! inference across assignments, branches, loops, destructuring, and match arms.
//! It checks generic substitutions, collection/tuple/function/union/option/result
//! flows, trait bounds, call and return types, effect-row containment, exhaustive
//! finite matches, and the statically knowable equation/tensor/native domains.
//!
//! Analysis remains deliberately sound and conservative: `Any` means the checker
//! could not establish a narrower type, never that runtime coercion is permitted.
//! Generative or foreign values therefore stay unknown until a declared boundary
//! supplies evidence, while every certain mismatch is rejected before execution.

use std::collections::{BTreeMap, BTreeSet};

use sema_core::ast::*;
use sema_core::math_ast::{
    BigOpKind, EqItem, EqItemKind, EquationDef, MathBin, MathExpr, MathKind, MathUnary, OptKind,
};
use sema_core::typed_ir::StaticType as Base;

#[derive(Clone)]
struct FnSig {
    params: Vec<(String, Base, bool, ParamKind)>, // (name, type, has_default, kind)
    ret: Base,
    effects: Option<std::collections::BTreeSet<String>>,
}

struct OperatorSig {
    op: String,
    left: Base,
    right: Base,
    ret: Base,
    effects: Option<BTreeSet<String>>,
}

struct StructField {
    name: String,
    ty: Base,
    has_default: bool,
}

#[derive(Clone, Default)]
struct TypeEnv {
    locals: BTreeMap<String, Base>,
    allowed_effects: Option<std::collections::BTreeSet<String>>,
    local_services: BTreeSet<String>,
    ignored_effect_callee: Option<String>,
}

impl TypeEnv {
    fn get(&self, name: &str) -> Base {
        self.locals.get(name).cloned().unwrap_or(Base::Any)
    }

    fn set(&mut self, name: impl Into<String>, ty: Base) {
        self.locals.insert(name.into(), ty);
    }
}
fn canonical_effect(effect: &Effect) -> String {
    if effect.is_wildcard() {
        return "*".into();
    }
    let path = crate::governor::canonical_effect(&effect.path.join("."));
    if effect.args.is_empty() {
        return path;
    }
    let args = effect
        .args
        .iter()
        .map(|argument| match &argument.kind {
            ExprKind::Lit(Lit::Str(value)) => format!("{value:?}"),
            ExprKind::Name(value) => value.clone(),
            ExprKind::Lit(Lit::Int(value)) => value.to_string(),
            _ => "<dynamic>".into(),
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("{path}({args})")
}

fn canonical_required_effect(effect: &str) -> String {
    match effect.split_once('(') {
        Some((path, args)) => {
            format!("{}({args}", crate::governor::canonical_effect(path))
        }
        None => crate::governor::canonical_effect(effect),
    }
}

fn check_required_effects<'a>(
    span: sema_core::span::Span,
    callee: &str,
    required: impl IntoIterator<Item = &'a str>,
    env: &TypeEnv,
    findings: &mut Vec<Finding>,
) {
    if env.ignored_effect_callee.as_deref() == Some(callee) {
        return;
    }
    let Some(allowed) = &env.allowed_effects else {
        return;
    };
    if allowed.contains("*") {
        return;
    }
    let missing = required
        .into_iter()
        .map(canonical_required_effect)
        .filter(|effect| effect == "*" || !effect_row_contains(allowed, effect))
        .collect::<std::collections::BTreeSet<_>>();
    if !missing.is_empty() {
        findings.push((
            span,
            format!(
                "call to `{callee}` requires undeclared effect(s) {}; add them to this function's effect row",
                missing
                    .iter()
                    .map(|effect| format!("`{effect}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    }
}
fn single_effect_scope(effect: &str) -> Option<(&str, &str)> {
    let (path, argument) = effect.strip_suffix(')')?.split_once('(')?;
    if argument.contains(',') {
        return None;
    }
    let scope = match argument
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
    {
        Some(value) if !value.contains('\\') => value,
        Some(_) => return None,
        None => argument,
    };
    Some((path, scope))
}

fn effect_row_contains(allowed: &std::collections::BTreeSet<String>, required: &str) -> bool {
    let required_path = required.split_once('(').map_or(required, |(path, _)| path);
    allowed.iter().any(|declared| {
        if declared == required || declared == required_path {
            return true;
        }
        if let (Some((declared_path, declared_scope)), Some((required_path, required_scope))) =
            (single_effect_scope(declared), single_effect_scope(required))
        {
            return declared_path == required_path
                && crate::calls::scope_matches(required_path, declared_scope, required_scope);
        }
        if declared.contains('(') {
            return false;
        }
        required_path
            .strip_prefix(declared)
            .is_some_and(|suffix| suffix.starts_with('.'))
    })
}

/// Everything the checker knows about the program's declared types.
struct Registry {
    fns: BTreeMap<String, FnSig>,
    operators: Vec<OperatorSig>,
    structs: BTreeMap<String, Vec<StructField>>,
    services: BTreeMap<String, BTreeMap<String, FnSig>>,
    service_infos: BTreeMap<String, crate::service::ServiceInfo>,
    container_local_services: BTreeMap<String, BTreeSet<String>>,
    service_impl_effects: BTreeMap<String, BTreeMap<String, Option<BTreeSet<String>>>>,
    wire_catalog: crate::service::WireCatalog,
    enums: BTreeMap<String, std::collections::BTreeSet<String>>,
    types: std::collections::BTreeSet<String>,
    traits: std::collections::BTreeSet<String>,
    supertraits: BTreeMap<String, Vec<String>>,
    conformances: BTreeMap<String, Vec<String>>,
    /// Whether `math.<member>` native-signature checking applies at the point
    enum_payloads: BTreeMap<(String, String), Vec<(String, Base, bool, ParamKind)>>,
    /// currently being walked. Set per module by `check` (the module must
    /// import `math` unaliased and keep the name unbound at top level);
    /// suppressed per function body that locally rebinds `math`.
    native_math: std::cell::Cell<bool>,
    /// Same registry-backed checking for an explicitly imported, unshadowed
    /// `lean` adapter namespace.
    native_lean: std::cell::Cell<bool>,
    /// Same registry-backed checking for the governed `smt` adapter namespace.
    native_smt: std::cell::Cell<bool>,
    /// Same registry-backed checking for the bounded external `cas` namespace.
    native_cas: std::cell::Cell<bool>,
    /// Same registry-backed checking for an explicitly imported, unshadowed
    /// `latex` renderer namespace.
    native_latex: std::cell::Cell<bool>,
    /// Same registry-backed checking for the governed `python` bridge namespace.
    native_python: std::cell::Cell<bool>,
}

impl Registry {
    /// Whether concrete type `ty` conforms to trait `tr`, following the declared
    /// conformance set and supertrait chains (mirrors the runtime, §3.9).
    fn conforms(&self, ty: &str, tr: &str) -> bool {
        let mut seen: Vec<String> = Vec::new();
        let mut queue: Vec<String> = self.conformances.get(ty).cloned().unwrap_or_default();
        while let Some(t) = queue.pop() {
            if t == tr {
                return true;
            }
            if seen.contains(&t) {
                continue;
            }
            seen.push(t.clone());
            if let Some(sups) = self.supertraits.get(&t) {
                queue.extend(sups.iter().cloned());
            }
        }
        false
    }
}

/// A found problem: (span, message).
pub type Finding = (sema_core::span::Span, String);

/// Type-check every module against a shared (whole-project) registry. Returns
/// findings **per module** (same order as `modules`) so the caller attributes
/// each to the right file — module spans are per-module (start at 0), so they
/// must not be matched across modules.
pub fn check(modules: &[&Module]) -> Vec<Vec<Finding>> {
    let reg = build_registry(modules);
    modules
        .iter()
        .map(|m| {
            reg.native_math.set(native_math_active(m));
            reg.native_lean.set(native_lean_active(m));
            reg.native_smt.set(native_smt_active(m));
            reg.native_cas.set(native_cas_active(m));
            reg.native_latex.set(native_latex_active(m));
            reg.native_python.set(native_python_active(m));
            let mut out = Vec::new();
            let mut env = TypeEnv::default();
            for decl in &m.decls {
                check_decl(decl, &reg, &mut env, &mut out);
            }
            out
        })
        .collect()
}

fn build_registry(modules: &[&Module]) -> Registry {
    let wire_catalog = crate::service::WireCatalog::from_modules(modules.iter().copied());
    let mut fns = BTreeMap::new();
    let mut operators = Vec::new();
    let mut structs = BTreeMap::new();
    let mut enums = BTreeMap::new();
    let mut services = BTreeMap::new();
    let mut service_infos = BTreeMap::new();
    let mut container_local_services = BTreeMap::new();
    let mut enum_payloads = BTreeMap::new();
    let mut types = std::collections::BTreeSet::new();
    let mut traits = std::collections::BTreeSet::new();
    let mut supertraits: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut conformances: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let record = |ty: &str, ts: &[String], map: &mut BTreeMap<String, Vec<String>>| {
        let entries = map.entry(ty.to_string()).or_default();
        for trait_ in ts {
            if !entries.contains(trait_) {
                entries.push(trait_.clone());
            }
        }
    };

    for module in modules {
        for declaration in &module.decls {
            match &declaration.kind {
                DeclKind::Struct(structure) => {
                    types.insert(structure.name.clone());
                    record(&structure.name, &structure.traits, &mut conformances);
                }
                DeclKind::Enum(enum_) => {
                    types.insert(enum_.name.clone());
                    record(&enum_.name, &enum_.traits, &mut conformances);
                    enums.insert(
                        enum_.name.clone(),
                        enum_
                            .variants
                            .iter()
                            .map(|variant| variant.name.clone())
                            .collect(),
                    );
                }
                DeclKind::Trait(trait_) => {
                    traits.insert(trait_.name.clone());
                    if let Some(parents) = &trait_.on {
                        supertraits.insert(trait_.name.clone(), parents.clone());
                    }
                }
                DeclKind::Impl(implementation) => {
                    if let (Some(trait_), TypeKind::Named { path, .. }) =
                        (&implementation.trait_name, &implementation.for_type.kind)
                    {
                        if let Some(ty) = path.last() {
                            record(ty, std::slice::from_ref(trait_), &mut conformances);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    for module in modules {
        for declaration in &module.decls {
            let callable = match &declaration.kind {
                DeclKind::Def(function) => Some(&**function),
                DeclKind::Agent(agent) => Some(&agent.callable),
                DeclKind::Circuit(circuit) => Some(&circuit.callable),
                _ => None,
            };
            if let Some(function) = callable {
                let bounds = function
                    .type_params
                    .iter()
                    .map(|parameter| (parameter.name.clone(), parameter.bounds.clone()))
                    .collect::<BTreeMap<_, _>>();
                let injected = crate::decorator::inject_targets(function)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(index, _)| index)
                    .collect::<std::collections::BTreeSet<_>>();
                let params = function
                    .params
                    .iter()
                    .enumerate()
                    .map(|(index, parameter)| {
                        (
                            parameter.name.clone(),
                            parameter
                                .ty
                                .as_ref()
                                .map(|ty| param_base(ty, &bounds, &types, &traits))
                                .unwrap_or(Base::Any),
                            parameter.default.is_some() || injected.contains(&index),
                            parameter.kind,
                        )
                    })
                    .collect();
                let ret = function
                    .ret
                    .as_ref()
                    .map(|ty| param_base(ty, &bounds, &types, &traits))
                    .unwrap_or(Base::Any);
                let effects = function
                    .effects
                    .as_ref()
                    .map(|effects| effects.iter().map(canonical_effect).collect());
                fns.insert(
                    function.name.clone(),
                    FnSig {
                        params,
                        ret,
                        effects,
                    },
                );
                continue;
            }

            if let DeclKind::Operator(operator) = &declaration.kind {
                if let [left, right] = operator.params.as_slice() {
                    operators.push(OperatorSig {
                        op: operator.op.clone(),
                        left: left
                            .ty
                            .as_ref()
                            .map(|ty| base_of(ty, &types, &traits))
                            .unwrap_or(Base::Any),
                        right: right
                            .ty
                            .as_ref()
                            .map(|ty| base_of(ty, &types, &traits))
                            .unwrap_or(Base::Any),
                        ret: operator
                            .ret
                            .as_ref()
                            .map(|ty| base_of(ty, &types, &traits))
                            .unwrap_or(Base::Any),
                        effects: operator
                            .effects
                            .as_ref()
                            .map(|effects| effects.iter().map(canonical_effect).collect()),
                    });
                }
            }

            match &declaration.kind {
                DeclKind::Struct(structure) => {
                    structs.insert(
                        structure.name.clone(),
                        structure
                            .fields
                            .iter()
                            .map(|field| StructField {
                                name: field.name.clone(),
                                ty: base_of(&field.ty, &types, &traits),
                                has_default: field.default.is_some(),
                            })
                            .collect(),
                    );
                }
                DeclKind::Enum(enum_) => {
                    let bounds = enum_
                        .type_params
                        .iter()
                        .map(|parameter| (parameter.name.clone(), parameter.bounds.clone()))
                        .collect::<BTreeMap<_, _>>();
                    for variant in &enum_.variants {
                        enum_payloads.insert(
                            (enum_.name.clone(), variant.name.clone()),
                            variant
                                .params
                                .iter()
                                .map(|parameter| {
                                    (
                                        parameter.name.clone(),
                                        parameter
                                            .ty
                                            .as_ref()
                                            .map(|ty| param_base(ty, &bounds, &types, &traits))
                                            .unwrap_or(Base::Any),
                                        parameter.default.is_some(),
                                        parameter.kind,
                                    )
                                })
                                .collect(),
                        );
                    }
                }
                DeclKind::Suite(service) if service.kw == "service" => {
                    let Ok(service_info) =
                        crate::service::build_service_info(service, &wire_catalog)
                    else {
                        continue;
                    };
                    let mut methods = BTreeMap::new();
                    for (method_name, method) in &service_info.methods {
                        let params = method
                            .def
                            .params
                            .iter()
                            .map(|parameter| {
                                (
                                    parameter.name.clone(),
                                    base_of(
                                        parameter.ty.as_ref().expect("validated service parameter"),
                                        &types,
                                        &traits,
                                    ),
                                    false,
                                    parameter.kind,
                                )
                            })
                            .collect();
                        let ret = base_of(
                            method.def.ret.as_ref().expect("validated service return"),
                            &types,
                            &traits,
                        );
                        let signature = FnSig {
                            params,
                            ret,
                            effects: Some(BTreeSet::from([format!(
                                "net.connect({:?})",
                                service_info.endpoint
                            )])),
                        };
                        fns.insert(
                            format!("{}.{}", service.name, method_name),
                            signature.clone(),
                        );
                        methods.insert(method_name.clone(), signature);
                    }
                    services.insert(service.name.clone(), methods);
                    service_infos.insert(service.name.clone(), service_info);
                }
                DeclKind::Suite(container) if container.kw == "container" => {
                    let local_services = container
                        .body
                        .iter()
                        .filter_map(|statement| {
                            let StmtKind::Directive {
                                name, args, kwargs, ..
                            } = &statement.kind
                            else {
                                return None;
                            };
                            if name != "bind"
                                || !matches!(
                                    kwargs.iter().find(|(name, _)| name == "="),
                                    Some((_, Expr {
                                        kind: ExprKind::Name(provider),
                                        ..
                                    })) if provider == "local"
                                )
                            {
                                return None;
                            }
                            match args.first() {
                                Some(Expr {
                                    kind: ExprKind::Name(service),
                                    ..
                                }) => Some(service.clone()),
                                _ => None,
                            }
                        })
                        .collect();
                    container_local_services.insert(container.name.clone(), local_services);
                }
                _ => {}
            }
        }
    }

    let mut service_impl_effects =
        BTreeMap::<String, BTreeMap<String, Option<BTreeSet<String>>>>::new();
    for module in modules {
        for declaration in &module.decls {
            let DeclKind::Impl(implementation) = &declaration.kind else {
                continue;
            };
            if implementation.trait_name.is_some() {
                continue;
            }
            let TypeKind::Named { path, args } = &implementation.for_type.kind else {
                continue;
            };
            let Some(service_name) = path.last().filter(|_| args.is_empty()) else {
                continue;
            };
            if !service_infos.contains_key(service_name) {
                continue;
            }
            let methods = service_impl_effects
                .entry(service_name.clone())
                .or_default();
            for statement in &implementation.items {
                if let StmtKind::Def(method) = &statement.kind {
                    methods.insert(
                        method.name.clone(),
                        method
                            .effects
                            .as_ref()
                            .map(|effects| effects.iter().map(canonical_effect).collect()),
                    );
                }
            }
        }
    }

    Registry {
        fns,
        operators,
        structs,
        services,
        service_infos,
        container_local_services,
        service_impl_effects,
        wire_catalog,
        enums,
        enum_payloads,
        types,
        traits,
        supertraits,
        conformances,
        native_math: std::cell::Cell::new(false),
        native_lean: std::cell::Cell::new(false),
        native_smt: std::cell::Cell::new(false),
        native_cas: std::cell::Cell::new(false),
        native_latex: std::cell::Cell::new(false),
        native_python: std::cell::Cell::new(false),
    }
}

type NameSet = std::collections::BTreeSet<String>;

fn base_of(ty: &Type, types: &NameSet, traits: &NameSet) -> Base {
    lower_type(ty, None, types, traits)
}

fn param_base(
    ty: &Type,
    bounds: &BTreeMap<String, Vec<String>>,
    types: &NameSet,
    traits: &NameSet,
) -> Base {
    lower_type(ty, Some(bounds), types, traits)
}

fn lower_type(
    ty: &Type,
    bounds: Option<&BTreeMap<String, Vec<String>>>,
    types: &NameSet,
    traits: &NameSet,
) -> Base {
    match &ty.kind {
        TypeKind::Named { path, args } => {
            let name = path.last().map(String::as_str).unwrap_or("");
            if args.is_empty() {
                if let Some(type_bounds) = bounds.and_then(|bounds| bounds.get(name)) {
                    return Base::TypeVar {
                        name: name.to_string(),
                        bounds: type_bounds.clone(),
                    };
                }
            }
            let argument = |index| {
                args.get(index)
                    .map(|argument| lower_type(argument, bounds, types, traits))
                    .unwrap_or(Base::Any)
            };
            match name {
                "int" | "Int" | "ZZ" | "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32"
                | "u64" => Base::Int,
                "QQ" | "Rational" | "rational" => Base::Rational,
                "float" | "f8" | "f16" | "bf16" | "f32" | "f64" | "Real" => Base::Float,
                "str" => Base::Str,
                "bool" => Base::Bool,
                "list" => match args.first() {
                    Some(_) => match argument(0) {
                        Base::Trait(name) => Base::TraitList(name),
                        item => Base::ListOf(Box::new(item)),
                    },
                    None => Base::List,
                },
                "set" | "Set" | "FiniteSet" => match args.first() {
                    Some(_) => Base::SetOf(Box::new(argument(0))),
                    None => Base::FiniteSet,
                },
                "dict" => match args.as_slice() {
                    [_, _] => Base::DictOf(Box::new(argument(0)), Box::new(argument(1))),
                    _ => Base::Dict,
                },
                "tuple" => match args.is_empty() {
                    true => Base::Tuple,
                    false => Base::TupleOf(
                        args.iter()
                            .map(|argument| lower_type(argument, bounds, types, traits))
                            .collect(),
                    ),
                },
                "Tensor" | "DenseTensor" | "SparseTensor" | "tensor" => Base::Tensor {
                    element: Box::new(argument(0)),
                    rank: None,
                },
                "Option" if args.len() == 1 => Base::Option(Box::new(argument(0))),
                "Result" if args.len() == 2 => {
                    Base::Result(Box::new(argument(0)), Box::new(argument(1)))
                }
                "Signal" if args.len() == 1 => Base::Signal(Box::new(argument(0))),
                other if traits.contains(other) => Base::Trait(other.to_string()),
                other if types.contains(other) => Base::Named(other.to_string()),
                _ => Base::Any,
            }
        }
        TypeKind::Tuple(items) => Base::TupleOf(
            items
                .iter()
                .map(|item| lower_type(item, bounds, types, traits))
                .collect(),
        ),
        TypeKind::Union(items) => Base::union(
            items
                .iter()
                .map(|item| lower_type(item, bounds, types, traits)),
        ),
        TypeKind::Fn {
            params,
            ret,
            effects,
        } => Base::Function {
            params: params
                .iter()
                .map(|param| lower_type(param, bounds, types, traits))
                .collect(),
            ret: Box::new(lower_type(ret, bounds, types, traits)),
            effects: effects
                .iter()
                .flatten()
                .map(|effect| effect.path.join("."))
                .collect(),
        },
        TypeKind::None => Base::None,
    }
}

/// The concrete type a value is *evidently* constructed as — a struct/enum
/// constructor whose type we know — else `None` (leave to runtime/other passes):
///   `Circle(r=1)` → `Circle`; `Severity.high` / `Escalation.page(...)` → the enum.
fn evident_named(e: &Expr, reg: &Registry) -> Option<String> {
    match &e.kind {
        // `T(...)` struct/enum constructor.
        ExprKind::Call { func, .. } => evident_named(func, reg),
        // `E.variant` (payload-less) or the callee `E.variant` of `E.variant(..)`.
        ExprKind::Attr { obj, .. } => match &obj.kind {
            ExprKind::Name(n) if reg.types.contains(n) => Some(n.clone()),
            _ => None,
        },
        ExprKind::Name(n) if reg.types.contains(n) => Some(n.clone()),
        _ => None,
    }
}

/// Conformance check for a value flowing into a trait-object slot. Sound: only a
/// value whose concrete type is *evident* and *known not to conform* is flagged.
fn check_slot(
    expression: &Expr,
    slot: &Base,
    reg: &Registry,
    where_: &str,
    out: &mut Vec<Finding>,
) {
    match slot {
        Base::Trait(trait_) => check_trait(expression, trait_, reg, where_, out),
        Base::TypeVar { bounds, .. } => {
            for trait_ in bounds.iter().filter(|bound| reg.traits.contains(*bound)) {
                check_trait(expression, trait_, reg, where_, out);
            }
        }
        Base::TraitList(trait_) => {
            if let ExprKind::List(items) = &expression.kind {
                for item in items {
                    check_trait(item, trait_, reg, where_, out);
                }
            }
        }
        Base::ListOf(item) => {
            if let ExprKind::List(items) = &expression.kind {
                for expression in items {
                    check_slot(expression, item, reg, where_, out);
                }
            }
        }
        Base::SetOf(item) => {
            if let ExprKind::Set(items) = &expression.kind {
                for expression in items {
                    check_slot(expression, item, reg, where_, out);
                }
            }
        }
        Base::TupleOf(slots) => {
            if let ExprKind::Tuple(items) = &expression.kind {
                for (expression, slot) in items.iter().zip(slots) {
                    check_slot(expression, slot, reg, where_, out);
                }
            }
        }
        Base::DictOf(key_slot, value_slot) => {
            if let ExprKind::Dict(entries) = &expression.kind {
                for (key, value) in entries {
                    check_slot(key, key_slot, reg, where_, out);
                    check_slot(value, value_slot, reg, where_, out);
                }
            }
        }
        Base::Option(slot) => {
            if let ExprKind::Call { func, args } = &expression.kind {
                if matches!(&func.kind, ExprKind::Name(name) if name == "Some") {
                    if let Some(value) = args.args.first() {
                        check_slot(value, slot, reg, where_, out);
                    }
                }
            }
        }
        Base::Result(ok, error) => {
            if let ExprKind::Call { func, args } = &expression.kind {
                let slot = match &func.kind {
                    ExprKind::Name(name) if name == "Ok" => ok,
                    ExprKind::Name(name) if name == "Err" => error,
                    _ => return,
                };
                if let Some(value) = args.args.first() {
                    check_slot(value, slot, reg, where_, out);
                }
            }
        }
        _ => {}
    }
}

fn check_trait(
    expression: &Expr,
    trait_: &str,
    reg: &Registry,
    where_: &str,
    out: &mut Vec<Finding>,
) {
    if let Some(ty) = evident_named(expression, reg) {
        if !reg.conforms(&ty, trait_) {
            out.push((
                expression.span,
                format!("`{ty}` does not conform to trait `{trait_}` required by {where_}"),
            ));
        }
    }
}

fn has_trait_constraints(ty: &Base) -> bool {
    match ty {
        Base::Trait(_) | Base::TraitList(_) => true,
        Base::TypeVar { bounds, .. } => !bounds.is_empty(),
        Base::ListOf(item) | Base::SetOf(item) | Base::Option(item) => has_trait_constraints(item),
        Base::DictOf(key, value) | Base::Result(key, value) => {
            has_trait_constraints(key) || has_trait_constraints(value)
        }
        Base::TupleOf(items) | Base::Union(items) => items.iter().any(has_trait_constraints),
        Base::Tensor { element, .. } => has_trait_constraints(element),
        Base::Function { params, ret, .. } => {
            params.iter().any(has_trait_constraints) || has_trait_constraints(ret)
        }
        _ => false,
    }
}

fn base_of_lit(l: &Lit) -> Base {
    match l {
        Lit::Int(_) | Lit::BigInt(_) => Base::Int,
        Lit::Float(_) => Base::Float,
        Lit::Str(_) => Base::Str,
        Lit::Bool(_) => Base::Bool,
        Lit::NoneLit => Base::None,
    }
}

fn operator_fn(span: sema_core::span::Span, operator: &OperatorDecl) -> FnDef {
    FnDef {
        span,
        decorators: Vec::new(),
        type_params: Vec::new(),
        pub_: false,
        simulate: operator.simulate,
        stream: false,
        mut_: false,
        name: format!("operator{}", operator.op),
        params: operator.params.clone(),
        ret: operator.ret.clone(),
        effects: operator.effects.clone(),
        by: operator.by.clone(),
        from: None,
        body: operator.body.clone(),
        sig_only: false,
    }
}

fn check_decl(decl: &Decl, reg: &Registry, env: &mut TypeEnv, out: &mut Vec<Finding>) {
    match &decl.kind {
        DeclKind::Def(function) => {
            if function.simulate || function.from.is_some() || function.sig_only {
                return;
            }
            if let Err(error) = crate::decorator::inject_targets(function) {
                out.push((function.span, error));
            }
            let ret = reg.fns.get(&function.name).map(|signature| &signature.ret);
            check_fn_body(function, &function.body, reg, ret, env, out);
        }
        DeclKind::Operator(operator) => {
            if operator.simulate || operator.by.is_some() {
                return;
            }
            let function = operator_fn(decl.span, operator);
            let ret = operator
                .ret
                .as_ref()
                .map(|ty| base_of(ty, &reg.types, &reg.traits));
            check_fn_body(&function, &operator.body, reg, ret.as_ref(), env, out);
        }
        DeclKind::Circuit(circuit) => {
            let ret = reg
                .fns
                .get(&circuit.callable.name)
                .map(|signature| &signature.ret);
            check_fn_body(
                &circuit.callable,
                &circuit.callable.body,
                reg,
                ret,
                env,
                out,
            );
        }
        DeclKind::Struct(structure) => {
            check_block(&structure.items, reg, None, &mut env.clone(), out)
        }
        DeclKind::Enum(enumeration) => {
            check_block(&enumeration.items, reg, None, &mut env.clone(), out)
        }
        DeclKind::Impl(implementation) => {
            if let Err(error) = crate::service::validate_service_implementation(
                implementation,
                &reg.service_infos,
                &reg.wire_catalog,
            ) {
                out.push((
                    decl.span,
                    format!("invalid service implementation: {error}"),
                ));
            }
            check_block(&implementation.items, reg, None, &mut env.clone(), out)
        }
        DeclKind::Trait(trait_) => check_block(&trait_.body, reg, None, &mut env.clone(), out),
        DeclKind::Suite(service) if service.kw == "service" => {
            if let Err(error) = crate::service::build_service_info(service, &reg.wire_catalog) {
                out.push((decl.span, format!("invalid service declaration: {error}")));
            }
        }
        DeclKind::Equation(equation) => check_equation(equation, reg, out),
        DeclKind::Stmt(statement) => check_stmt(statement, reg, None, env, out),
        _ => {}
    }
}

/// Walk a function body in an isolated environment seeded from module globals
/// and parameters. Native namespace checks are suppressed only when that
/// namespace is rebound by this function.
fn check_fn_body(
    function: &FnDef,
    body: &Block,
    reg: &Registry,
    ret: Option<&Base>,
    parent_env: &TypeEnv,
    out: &mut Vec<Finding>,
) {
    let math_active = reg.native_math.get();
    let lean_active = reg.native_lean.get();
    let smt_active = reg.native_smt.get();
    let cas_active = reg.native_cas.get();
    let latex_active = reg.native_latex.get();
    let python_active = reg.native_python.get();
    if math_active && fn_binds_name(function, "math") {
        reg.native_math.set(false);
    }
    if lean_active && fn_binds_name(function, "lean") {
        reg.native_lean.set(false);
    }
    if smt_active && fn_binds_name(function, "smt") {
        reg.native_smt.set(false);
    }
    if cas_active && fn_binds_name(function, "cas") {
        reg.native_cas.set(false);
    }
    if latex_active && fn_binds_name(function, "latex") {
        reg.native_latex.set(false);
    }
    if python_active && fn_binds_name(function, "python") {
        reg.native_python.set(false);
    }

    let bounds = function
        .type_params
        .iter()
        .map(|parameter| (parameter.name.clone(), parameter.bounds.clone()))
        .collect::<BTreeMap<_, _>>();
    let mut env = parent_env.clone();
    env.allowed_effects = function.effects.as_ref().map(|effects| {
        effects
            .iter()
            .map(|effect| canonical_effect(effect))
            .collect()
    });
    for parameter in &function.params {
        let ty = parameter
            .ty
            .as_ref()
            .map(|ty| param_base(ty, &bounds, &reg.types, &reg.traits))
            .unwrap_or(Base::Any);
        env.set(parameter.name.clone(), ty);
    }
    check_block(body, reg, ret, &mut env, out);
    reg.native_math.set(math_active);
    reg.native_lean.set(lean_active);
    reg.native_smt.set(smt_active);
    reg.native_cas.set(cas_active);
    reg.native_latex.set(latex_active);
    reg.native_python.set(python_active);
}

fn check_block(
    block: &Block,
    reg: &Registry,
    ret: Option<&Base>,
    env: &mut TypeEnv,
    out: &mut Vec<Finding>,
) {
    for statement in block {
        check_stmt(statement, reg, ret, env, out);
    }
}

fn tensor_list_item_conflicts(element: &Base, rank: usize, expected: &Base) -> bool {
    if rank == 1 {
        return element.conflicts_with(expected);
    }
    match expected {
        Base::List => false,
        Base::ListOf(item) => tensor_list_item_conflicts(element, rank - 1, item),
        _ => true,
    }
}

fn annotation_conflicts(actual: &Base, expected: &Base) -> bool {
    match (actual, expected) {
        (Base::Union(actual), expected) => actual
            .iter()
            .any(|actual| annotation_conflicts(actual, expected)),
        (Base::Tensor { rank, .. }, Base::List) => rank == &Some(0),
        (Base::Tensor { element, rank }, Base::ListOf(item)) => match rank {
            None => false,
            Some(0) => true,
            Some(rank) => tensor_list_item_conflicts(element, *rank, item),
        },
        _ => actual.conflicts_with(expected),
    }
}

fn check_stmt(
    statement: &Stmt,
    reg: &Registry,
    ret: Option<&Base>,
    env: &mut TypeEnv,
    out: &mut Vec<Finding>,
) {
    match &statement.kind {
        StmtKind::Expr(expression) => check_expr(expression, reg, env, out),
        StmtKind::Assign {
            target, ty, value, ..
        } => {
            check_expr(value, reg, env, out);
            let actual = infer_expr(value, reg, env);
            let binding = match ty {
                Some(annotation) => {
                    let expected = base_of(annotation, &reg.types, &reg.traits);
                    if has_trait_constraints(&expected) {
                        check_slot(value, &expected, reg, "the binding's type", out);
                    } else if annotation_conflicts(&actual, &expected) {
                        out.push((
                            value.span,
                            format!(
                                "binding expects `{}`, got `{}`",
                                show(&expected),
                                show(&actual)
                            ),
                        ));
                    }
                    expected
                }
                None => actual,
            };
            if let AssignTarget::Pattern(pattern) = target {
                validate_pattern(pattern, &binding, reg, out);
                if !pattern_is_irrefutable(pattern, &binding, reg) {
                    out.push((
                        pattern.span,
                        "destructuring assignment requires an irrefutable pattern; use `match` for conditional patterns".into(),
                    ));
                }
            }
            bind_assign_target(target, binding, reg, env);
        }
        StmtKind::Return(value) => {
            let actual = match value {
                Some(expression) => {
                    check_expr(expression, reg, env, out);
                    infer_expr(expression, reg, env)
                }
                None => Base::None,
            };
            if let Some(expected) = ret {
                if let Some(expression) = value {
                    if has_trait_constraints(expected) {
                        check_slot(expression, expected, reg, "the return type", out);
                    } else if annotation_conflicts(&actual, expected) {
                        out.push((
                            expression.span,
                            format!(
                                "returns `{}` but the function's return type is `{}`",
                                show(&actual),
                                show(expected)
                            ),
                        ));
                    }
                } else if annotation_conflicts(&actual, expected) {
                    out.push((
                        statement.span,
                        format!(
                            "returns `None` but the function's return type is `{}`",
                            show(expected)
                        ),
                    ));
                }
            }
        }
        StmtKind::Yield(expression) => check_expr(expression, reg, env, out),
        StmtKind::If { arms, else_ } => {
            let mut branches = Vec::new();
            for (condition, body) in arms {
                check_expr(condition, reg, env, out);
                let mut branch = env.clone();
                check_block(body, reg, ret, &mut branch, out);
                branches.push(branch);
            }
            if let Some(body) = else_ {
                let mut branch = env.clone();
                check_block(body, reg, ret, &mut branch, out);
                branches.push(branch);
            } else {
                branches.push(env.clone());
            }
            merge_branch_envs(env, &branches);
        }
        StmtKind::While { cond, body } => {
            check_expr(cond, reg, env, out);
            let mut branch = env.clone();
            check_block(body, reg, ret, &mut branch, out);
            merge_loop_env(env, &branch);
        }
        StmtKind::LoopUntil {
            cond,
            max_iters,
            body,
        } => {
            let mut branch = env.clone();
            check_block(body, reg, ret, &mut branch, out);
            check_expr(cond, reg, &branch, out);
            if let Some(max_iters) = max_iters {
                check_expr(max_iters, reg, env, out);
                let actual = infer_expr(max_iters, reg, env);
                if actual.conflicts_with(&Base::Int) {
                    out.push((
                        max_iters.span,
                        format!("`max_iters` expects `int`, got `{}`", show(&actual)),
                    ));
                }
            }
            *env = branch;
        }
        StmtKind::For {
            pattern,
            iter,
            body,
        } => {
            check_expr(iter, reg, env, out);
            let item_type = iterable_item(infer_expr(iter, reg, env));
            validate_pattern(pattern, &item_type, reg, out);
            if !pattern_is_irrefutable(pattern, &item_type, reg) {
                out.push((
                    pattern.span,
                    "`for` requires an irrefutable binding pattern".into(),
                ));
            }
            let mut branch = env.clone();
            bind_pattern(pattern, item_type, reg, &mut branch);
            check_block(body, reg, ret, &mut branch, out);
            merge_loop_env(env, &branch);
        }
        StmtKind::Match { scrutinee, arms } => {
            check_expr(scrutinee, reg, env, out);
            let scrutinee_type = infer_expr(scrutinee, reg, env);
            let mut branches = Vec::new();
            for arm in arms {
                let mut branch = env.clone();
                validate_pattern(&arm.pattern, &scrutinee_type, reg, out);
                bind_pattern(&arm.pattern, scrutinee_type.clone(), reg, &mut branch);
                if let Some(guard) = &arm.guard {
                    check_expr(guard, reg, &branch, out);
                }
                check_block(&arm.body, reg, ret, &mut branch, out);
                branches.push(branch);
            }
            check_match_exhaustiveness(statement.span, &scrutinee_type, arms, reg, out);
            if !branches.is_empty() {
                merge_branch_envs(env, &branches);
            }
        }
        StmtKind::With { head, body } => {
            let mut branch = env.clone();
            match head {
                WithHead::Policy(value) => check_expr(value, reg, env, out),
                WithHead::Bind { name, value } => {
                    check_expr(value, reg, env, out);
                    branch.set(name.join("."), infer_expr(value, reg, env));
                }
                WithHead::Expr { value, as_ } => {
                    check_expr(value, reg, env, out);
                    if let ExprKind::Name(container_name) = &value.kind {
                        if let Some(local_services) =
                            reg.container_local_services.get(container_name)
                        {
                            branch.local_services = local_services.clone();
                        }
                    }
                    if let Some(name) = as_ {
                        branch.set(name.clone(), infer_expr(value, reg, env));
                    }
                }
            }
            check_block(body, reg, ret, &mut branch, out);
        }
        StmtKind::Expect {
            head,
            body,
            excepts,
        } => {
            let mut branches = Vec::new();
            let mut success = env.clone();
            match head {
                ExpectHead::Bind { name, value } => {
                    check_expr(value, reg, env, out);
                    let success_type = match infer_expr(value, reg, env) {
                        Base::Result(value, _) => *value,
                        value => value,
                    };
                    success.set(name.clone(), success_type);
                }
                ExpectHead::Expr(value) => check_expr(value, reg, env, out),
            }
            check_block(body, reg, ret, &mut success, out);
            branches.push(success);
            for arm in excepts {
                let mut branch = env.clone();
                if let Some(name) = &arm.as_ {
                    branch.set(name.clone(), Base::Named(arm.error.join(".")));
                }
                check_block(&arm.body, reg, ret, &mut branch, out);
                branches.push(branch);
            }
            merge_branch_envs(env, &branches);
        }
        StmtKind::Emit { args, .. } => {
            for argument in &args.args {
                check_expr(argument, reg, env, out);
            }
            for (_, argument) in &args.kwargs {
                check_expr(argument, reg, env, out);
            }
        }
        StmtKind::Require(expression)
        | StmtKind::Ensure(expression)
        | StmtKind::Invariant(expression)
        | StmtKind::Check(expression) => check_expr(expression, reg, env, out),
        StmtKind::Breakpoint {
            when: Some(expression),
        } => check_expr(expression, reg, env, out),
        StmtKind::Def(function) => {
            if !(function.simulate || function.from.is_some() || function.sig_only) {
                check_fn_body(function, &function.body, reg, None, env, out);
            }
        }
        StmtKind::EquationBlock(items) => check_equation_items(items, out),
        StmtKind::Directive {
            args, kwargs, body, ..
        } => {
            for argument in args {
                check_expr(argument, reg, env, out);
            }
            for (_, argument) in kwargs {
                check_expr(argument, reg, env, out);
            }
            if let Some(body) = body {
                check_block(body, reg, ret, &mut env.clone(), out);
            }
        }
        _ => {}
    }
}

fn bind_assign_target(target: &AssignTarget, ty: Base, reg: &Registry, env: &mut TypeEnv) {
    match target {
        AssignTarget::Name(name) => env.set(name.clone(), ty),
        AssignTarget::Pattern(pattern) => bind_pattern(pattern, ty, reg, env),
        AssignTarget::Expr(_) => {}
    }
}

fn bind_pattern(pattern: &Pattern, ty: Base, reg: &Registry, env: &mut TypeEnv) {
    match &pattern.kind {
        PatternKind::Bind(name) => env.set(name.clone(), ty),
        PatternKind::Tuple(patterns) => {
            let members = match ty {
                Base::TupleOf(members) if members.len() == patterns.len() => members,
                other => vec![iterable_item(other); patterns.len()],
            };
            for (pattern, member) in patterns.iter().zip(members) {
                bind_pattern(pattern, member, reg, env);
            }
        }
        PatternKind::Ctor { path, args, fields } => {
            let variant = path.last().map(String::as_str).unwrap_or_default();
            let payloads = match (&ty, variant) {
                (Base::Option(item), "Some") => {
                    vec![("value".into(), (**item).clone(), false, ParamKind::Normal)]
                }
                (Base::Result(ok, _), "Ok") => {
                    vec![("value".into(), (**ok).clone(), false, ParamKind::Normal)]
                }
                (Base::Result(_, error), "Err") => {
                    vec![("error".into(), (**error).clone(), false, ParamKind::Normal)]
                }
                (Base::Named(type_name), _) => reg
                    .enum_payloads
                    .get(&(type_name.clone(), variant.to_string()))
                    .cloned()
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            for (index, argument) in args.iter().enumerate() {
                bind_pattern(
                    argument,
                    payloads
                        .get(index)
                        .map(|(_, ty, _, _)| ty.clone())
                        .unwrap_or(Base::Any),
                    reg,
                    env,
                );
            }

            let structure = match &ty {
                Base::Named(type_name) if reg.structs.contains_key(type_name) => {
                    Some(type_name.as_str())
                }
                _ => path
                    .last()
                    .map(String::as_str)
                    .filter(|type_name| reg.structs.contains_key(*type_name)),
            };
            for (name, field) in fields {
                let field_type = payloads
                    .iter()
                    .find(|(parameter, _, _, _)| parameter == name)
                    .map(|(_, ty, _, _)| ty.clone())
                    .or_else(|| {
                        structure
                            .and_then(|type_name| reg.structs.get(type_name))
                            .and_then(|declared| declared.iter().find(|item| item.name == *name))
                            .map(|item| item.ty.clone())
                    })
                    .unwrap_or(Base::Any);
                bind_pattern(field, field_type, reg, env);
            }
        }
        PatternKind::Or(patterns) => {
            let mut branches = Vec::new();
            for pattern in patterns {
                let mut branch = env.clone();
                bind_pattern(pattern, ty.clone(), reg, &mut branch);
                branches.push(branch);
            }
            if !branches.is_empty() {
                merge_branch_envs(env, &branches);
            }
        }
        PatternKind::Regex(pattern) => {
            if let Ok(regex) = crate::rex::compile(pattern) {
                for (name, conversion) in regex.capture_types() {
                    env.set(
                        name,
                        match conversion {
                            crate::rex::Conv::Str => Base::Str,
                            crate::rex::Conv::Int => Base::Int,
                        },
                    );
                }
            }
        }
        PatternKind::Wildcard | PatternKind::Literal(_) => {}
    }
}

fn constructor_members(
    ty: &Base,
    path: &[String],
    reg: &Registry,
) -> Result<Option<(bool, Vec<(String, Base)>)>, String> {
    let variant = path.last().map(String::as_str).unwrap_or_default();
    let parent_matches = |name: &str| path.len() == 1 || path[path.len() - 2] == name;
    match ty {
        Base::Any | Base::Union(_) => Ok(None),
        Base::Option(item) if variant == "Some" && parent_matches("Option") => {
            Ok(Some((false, vec![("value".into(), (**item).clone())])))
        }
        Base::Result(ok, _) if variant == "Ok" && parent_matches("Result") => {
            Ok(Some((false, vec![("value".into(), (**ok).clone())])))
        }
        Base::Result(_, error) if variant == "Err" && parent_matches("Result") => {
            Ok(Some((false, vec![("error".into(), (**error).clone())])))
        }
        Base::Named(type_name) if reg.structs.contains_key(type_name) && variant == type_name => {
            Ok(Some((
                true,
                reg.structs[type_name]
                    .iter()
                    .map(|field| (field.name.clone(), field.ty.clone()))
                    .collect(),
            )))
        }
        Base::Named(type_name)
            if reg
                .enums
                .get(type_name)
                .is_some_and(|variants| variants.contains(variant))
                && parent_matches(type_name) =>
        {
            Ok(Some((
                false,
                reg.enum_payloads
                    .get(&(type_name.clone(), variant.into()))
                    .into_iter()
                    .flatten()
                    .map(|(name, ty, _, _)| (name.clone(), ty.clone()))
                    .collect(),
            )))
        }
        _ => Err(format!(
            "constructor pattern `{}` cannot match `{}`",
            path.join("."),
            show(ty)
        )),
    }
}

fn validate_pattern(pattern: &Pattern, ty: &Base, reg: &Registry, out: &mut Vec<Finding>) {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Bind(_) => {}
        PatternKind::Literal(literal) => {
            let actual = base_of_lit(literal);
            if actual.conflicts_with(ty) {
                out.push((
                    pattern.span,
                    format!("pattern `{}` cannot match `{}`", show(&actual), show(ty)),
                ));
            }
        }
        PatternKind::Regex(source) => {
            if ty.conflicts_with(&Base::Str) {
                out.push((
                    pattern.span,
                    format!("regex pattern requires `str`, got `{}`", show(ty)),
                ));
            }
            match crate::rex::compile(source) {
                Ok(regex) => {
                    let mut captures = BTreeSet::new();
                    for (name, _) in regex.capture_types() {
                        if !captures.insert(name.clone()) {
                            out.push((
                                pattern.span,
                                format!("regex pattern binds capture `{name}` more than once"),
                            ));
                        }
                    }
                }
                Err(error) => out.push((pattern.span, format!("invalid regex pattern: {error}"))),
            }
        }
        PatternKind::Tuple(patterns) => {
            let members = match ty {
                Base::TupleOf(members) if members.len() == patterns.len() => members.clone(),
                Base::TupleOf(members) => {
                    out.push((
                        pattern.span,
                        format!(
                            "tuple pattern expects {} values, got {}",
                            patterns.len(),
                            members.len()
                        ),
                    ));
                    return;
                }
                Base::ListOf(item) => vec![(**item).clone(); patterns.len()],
                Base::Any | Base::Tuple | Base::List | Base::Union(_) => {
                    vec![Base::Any; patterns.len()]
                }
                other => {
                    out.push((
                        pattern.span,
                        format!("tuple pattern cannot match `{}`", show(other)),
                    ));
                    return;
                }
            };
            for (pattern, member) in patterns.iter().zip(&members) {
                validate_pattern(pattern, member, reg, out);
            }
        }
        PatternKind::Ctor { path, args, fields } => {
            let members = match constructor_members(ty, path, reg) {
                Ok(Some((structure, members))) => {
                    if structure && !args.is_empty() {
                        out.push((
                            pattern.span,
                            "struct patterns require named fields; positional fields are not allowed".into(),
                        ));
                    }
                    members
                }
                Ok(None) => return,
                Err(error) => {
                    out.push((pattern.span, error));
                    return;
                }
            };
            if args.len() > members.len() {
                out.push((
                    pattern.span,
                    format!(
                        "constructor pattern has {} positional fields, but only {} exist",
                        args.len(),
                        members.len()
                    ),
                ));
            }
            for (argument, (_, member)) in args.iter().zip(&members) {
                validate_pattern(argument, member, reg, out);
            }
            let mut claimed = members
                .iter()
                .take(args.len())
                .map(|(name, _)| name.clone())
                .collect::<BTreeSet<_>>();
            for (name, field) in fields {
                let Some((_, member)) = members.iter().find(|(member, _)| member == name) else {
                    out.push((
                        field.span,
                        format!("constructor pattern has no field `{name}`"),
                    ));
                    continue;
                };
                if !claimed.insert(name.clone()) {
                    out.push((
                        field.span,
                        format!("constructor pattern binds field `{name}` more than once"),
                    ));
                    continue;
                }
                validate_pattern(field, member, reg, out);
            }
        }
        PatternKind::Or(patterns) => {
            let mut expected = None;
            for alternative in patterns {
                validate_pattern(alternative, ty, reg, out);
                let mut bindings = TypeEnv::default();
                bind_pattern(alternative, ty.clone(), reg, &mut bindings);
                if expected
                    .as_ref()
                    .is_some_and(|expected| expected != &bindings.locals)
                {
                    out.push((
                        alternative.span,
                        "or-pattern alternatives must bind the same names at the same types".into(),
                    ));
                } else if expected.is_none() {
                    expected = Some(bindings.locals);
                }
            }
        }
    }
}

fn pattern_is_irrefutable(pattern: &Pattern, ty: &Base, reg: &Registry) -> bool {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Bind(_) => true,
        PatternKind::Tuple(patterns) => match ty {
            Base::TupleOf(members) if patterns.len() == members.len() => patterns
                .iter()
                .zip(members)
                .all(|(pattern, member)| pattern_is_irrefutable(pattern, member, reg)),
            _ => false,
        },
        PatternKind::Ctor { path, args, fields } if args.is_empty() => {
            let Ok(Some((true, members))) = constructor_members(ty, path, reg) else {
                return false;
            };
            let mut seen = BTreeSet::new();
            fields.iter().all(|(name, pattern)| {
                seen.insert(name)
                    && members
                        .iter()
                        .find(|(member, _)| member == name)
                        .is_some_and(|(_, member)| pattern_is_irrefutable(pattern, member, reg))
            })
        }
        PatternKind::Literal(_)
        | PatternKind::Regex(_)
        | PatternKind::Ctor { .. }
        | PatternKind::Or(_) => false,
    }
}

fn iterable_item(ty: Base) -> Base {
    match ty {
        Base::ListOf(item) | Base::SetOf(item) | Base::Option(item) => *item,
        Base::DictOf(key, _) => *key,
        Base::TupleOf(items) => Base::union(items),
        Base::Tensor { element, rank } => Base::Tensor {
            element,
            rank: rank.map(|rank| rank.saturating_sub(1)),
        },
        Base::Str => Base::Str,
        _ => Base::Any,
    }
}

fn merge_branch_envs(env: &mut TypeEnv, branches: &[TypeEnv]) {
    let Some(first) = branches.first() else {
        return;
    };
    let mut merged = first.locals.clone();
    merged.retain(|name, ty| {
        for branch in &branches[1..] {
            let Some(other) = branch.locals.get(name) else {
                return false;
            };
            *ty = Base::join(ty.clone(), other.clone());
        }
        true
    });
    env.locals = merged;
}

fn merge_loop_env(env: &mut TypeEnv, body: &TypeEnv) {
    for (name, original) in &mut env.locals {
        if let Some(updated) = body.locals.get(name) {
            *original = Base::join(original.clone(), updated.clone());
        }
    }
}

fn check_match_exhaustiveness(
    span: sema_core::span::Span,
    scrutinee: &Base,
    arms: &[MatchArm],
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    let mut covered = std::collections::BTreeSet::new();
    let mut catch_all = false;
    for arm in arms.iter().filter(|arm| arm.guard.is_none()) {
        record_pattern_coverage(&arm.pattern, &mut covered, &mut catch_all);
    }
    if arms
        .iter()
        .filter(|arm| arm.guard.is_none())
        .any(|arm| pattern_is_irrefutable(&arm.pattern, scrutinee, reg))
    {
        return;
    }
    if catch_all {
        return;
    }
    let expected = match scrutinee {
        Base::Option(_) => ["None".to_string(), "Some".to_string()]
            .into_iter()
            .collect(),
        Base::Result(_, _) => ["Err".to_string(), "Ok".to_string()].into_iter().collect(),
        Base::Bool => ["false".to_string(), "true".to_string()]
            .into_iter()
            .collect(),
        Base::Named(name) => match reg.enums.get(name) {
            Some(variants) => variants.clone(),
            None => return,
        },
        Base::Str => {
            out.push((
                span,
                "non-exhaustive match for `str`; add an unguarded wildcard or binding case".into(),
            ));
            return;
        }
        _ => return,
    };
    let missing = expected.difference(&covered).cloned().collect::<Vec<_>>();
    if !missing.is_empty() {
        out.push((
            span,
            format!(
                "non-exhaustive match for `{}`; missing {}",
                show(scrutinee),
                missing
                    .iter()
                    .map(|variant| format!("`{variant}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    }
}

fn record_pattern_coverage(
    pattern: &Pattern,
    covered: &mut std::collections::BTreeSet<String>,
    catch_all: &mut bool,
) {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Bind(_) => *catch_all = true,
        PatternKind::Literal(Lit::NoneLit) => {
            covered.insert("None".into());
        }
        PatternKind::Literal(Lit::Bool(value)) => {
            covered.insert(value.to_string());
        }
        PatternKind::Ctor { path, .. } => {
            if let Some(variant) = path.last() {
                covered.insert(variant.clone());
            }
        }
        PatternKind::Or(patterns) => {
            for pattern in patterns {
                record_pattern_coverage(pattern, covered, catch_all);
            }
        }
        PatternKind::Literal(_) | PatternKind::Regex(_) | PatternKind::Tuple(_) => {}
    }
}

fn infer_expr(expression: &Expr, reg: &Registry, env: &TypeEnv) -> Base {
    match &expression.kind {
        ExprKind::Lit(literal) => base_of_lit(literal),
        ExprKind::Name(name) => {
            let local = env.get(name);
            if local != Base::Any {
                return local;
            }
            if let Some(signature) = reg.fns.get(name) {
                return Base::Function {
                    params: signature
                        .params
                        .iter()
                        .filter(|(_, _, _, kind)| *kind == ParamKind::Normal)
                        .map(|(_, ty, _, _)| ty.clone())
                        .collect(),
                    ret: Box::new(signature.ret.clone()),
                    effects: signature.effects.clone().unwrap_or_default(),
                };
            }
            if reg.types.contains(name) {
                Base::Named(name.clone())
            } else {
                Base::Any
            }
        }
        ExprKind::FString(_) | ExprKind::SqlString(_) => Base::Str,
        ExprKind::List(items) => infer_collection(items, reg, env, Base::List, Base::ListOf),
        ExprKind::Set(items) => infer_collection(items, reg, env, Base::FiniteSet, Base::SetOf),
        ExprKind::Tuple(items) => Base::TupleOf(
            items
                .iter()
                .map(|item| infer_expr(item, reg, env))
                .collect(),
        ),
        ExprKind::Dict(entries) => {
            let Some((first_key, first_value)) = entries.first() else {
                return Base::Dict;
            };
            let mut key = infer_expr(first_key, reg, env);
            let mut value = infer_expr(first_value, reg, env);
            for (next_key, next_value) in &entries[1..] {
                key = Base::join(key, infer_expr(next_key, reg, env));
                value = Base::join(value, infer_expr(next_value, reg, env));
            }
            Base::DictOf(Box::new(key), Box::new(value))
        }
        ExprKind::Attr { obj, name } => {
            if let ExprKind::Name(namespace) = &obj.kind {
                if namespace == "math" && reg.native_math.get() {
                    if let Some(signature) = crate::native_registry::math_member(name) {
                        return native_return_type(signature.returns, &[], reg, env);
                    }
                }
                if let Some(variants) = reg.enums.get(namespace) {
                    if variants.contains(name) {
                        return Base::Named(namespace.clone());
                    }
                }
            }
            if let Base::Signal(payload) = infer_expr(obj, reg, env) {
                if name == "wait" {
                    return Base::Function {
                        params: Vec::new(),
                        ret: payload,
                        effects: BTreeSet::new(),
                    };
                }
            }
            if let Base::Named(type_name) = infer_expr(obj, reg, env) {
                if let Some(field) = reg
                    .structs
                    .get(&type_name)
                    .and_then(|fields| fields.iter().find(|field| field.name == *name))
                {
                    return field.ty.clone();
                }
            }
            Base::Any
        }
        ExprKind::Index { obj, index } => {
            let object = infer_expr(obj, reg, env);
            match object {
                Base::ListOf(item) | Base::SetOf(item) => *item,
                Base::DictOf(_, value) => *value,
                Base::TupleOf(items) => match &index.kind {
                    ExprKind::Lit(Lit::Int(index)) if *index >= 0 => {
                        items.get(*index as usize).cloned().unwrap_or(Base::Any)
                    }
                    _ => Base::union(items),
                },
                Base::Tensor { element, rank } => Base::Tensor {
                    element,
                    rank: rank.map(|rank| rank.saturating_sub(1)),
                },
                Base::Str => Base::Str,
                _ => Base::Any,
            }
        }
        ExprKind::Slice { obj, .. } => infer_expr(obj, reg, env),
        ExprKind::Call { func, args } => infer_call(func, args, reg, env),
        ExprKind::Unary { op, expr } => match op {
            UnaryOp::Not | UnaryOp::TruthNot | UnaryOp::SemNot => Base::Bool,
            UnaryOp::Neg | UnaryOp::BitNot => infer_expr(expr, reg, env),
        },
        ExprKind::Binary { op, left, right } => {
            let left = infer_expr(left, reg, env);
            let right = infer_expr(right, reg, env);
            binary_type(*op, left, right, reg)
        }
        ExprKind::Sim { .. } | ExprKind::Is { .. } | ExprKind::Semantics(_) => Base::Bool,
        ExprKind::Tap { value, .. } => infer_expr(value, reg, env),
        ExprKind::Try(inner) => match infer_expr(inner, reg, env) {
            Base::Option(value) | Base::Result(value, _) => *value,
            _ => Base::Any,
        },
        ExprKind::Cond { then, else_, .. } => {
            Base::join(infer_expr(then, reg, env), infer_expr(else_, reg, env))
        }
        ExprKind::Lambda { params, body } => {
            let mut child = env.clone();
            let params = params
                .iter()
                .map(|param| {
                    let ty = param
                        .ty
                        .as_ref()
                        .map(|ty| base_of(ty, &reg.types, &reg.traits))
                        .unwrap_or(Base::Any);
                    child.set(param.name.clone(), ty.clone());
                    ty
                })
                .collect();
            Base::Function {
                params,
                ret: Box::new(infer_expr(body, reg, &child)),
                effects: Default::default(),
            }
        }
        ExprKind::Parallel {
            stream,
            iterable,
            op,
            init,
            lambda,
            ..
        } => {
            let input = infer_expr(iterable, reg, env);
            let output = match infer_expr(lambda, reg, env) {
                Base::Function { ret, .. } => *ret,
                _ => Base::Any,
            };
            if *stream {
                return Base::Named("Stream".into());
            }
            match op.as_str() {
                "map" => match input {
                    Base::Tensor { rank, .. } => Base::Tensor {
                        element: Box::new(output),
                        rank,
                    },
                    _ => Base::ListOf(Box::new(output)),
                },
                "filter" => input,
                "find" => Base::Option(Box::new(iterable_item(input))),
                "any" | "all" => Base::Bool,
                "reduce" => init
                    .as_deref()
                    .map(|value| infer_expr(value, reg, env))
                    .unwrap_or(output),
                _ => Base::Any,
            }
        }
        ExprKind::ParallelComprehension(inner) => infer_expr(inner, reg, env),
        ExprKind::Comprehension {
            kind,
            key,
            value,
            pattern,
            iter,
            ..
        } => {
            let mut child = env.clone();
            bind_pattern(
                pattern,
                iterable_item(infer_expr(iter, reg, env)),
                reg,
                &mut child,
            );
            match kind {
                ComprehensionKind::List => Base::ListOf(Box::new(infer_expr(key, reg, &child))),
                ComprehensionKind::Set => Base::SetOf(Box::new(infer_expr(key, reg, &child))),
                ComprehensionKind::Dict => Base::DictOf(
                    Box::new(infer_expr(key, reg, &child)),
                    Box::new(
                        value
                            .as_deref()
                            .map(|value| infer_expr(value, reg, &child))
                            .unwrap_or(Base::Any),
                    ),
                ),
            }
        }
        ExprKind::Spawn(inner) => {
            Base::Named(format!("Task[{}]", infer_expr(inner, reg, env).display()))
        }
        ExprKind::Validate { value, .. } | ExprKind::Spread(value) => infer_expr(value, reg, env),
        ExprKind::Inject { ty, .. } => base_of(ty, &reg.types, &reg.traits),
        ExprKind::SemIndex { .. } => Base::Any,
    }
}

fn infer_collection(
    items: &[Expr],
    reg: &Registry,
    env: &TypeEnv,
    empty: Base,
    wrap: fn(Box<Base>) -> Base,
) -> Base {
    let Some(first) = items.first() else {
        return empty;
    };
    let mut item_type = infer_expr(first, reg, env);
    for item in &items[1..] {
        item_type = Base::join(item_type, infer_expr(item, reg, env));
    }
    wrap(Box::new(item_type))
}

fn infer_call(func: &Expr, args: &CallArgs, reg: &Registry, env: &TypeEnv) -> Base {
    if let ExprKind::Name(name) = &func.kind {
        // Runtime name lookup resolves declared callables and types before the
        // prelude. Keep static inference aligned so user declarations may
        // intentionally shadow constructor-like builtins such as `signal`.
        if let Some(signature) = reg.fns.get(name) {
            return infer_function_return(signature, args, reg, env);
        }
        if reg.types.contains(name) {
            return Base::Named(name.clone());
        }
        match name.as_str() {
            "Some" => {
                return Base::Option(Box::new(
                    args.args
                        .first()
                        .map(|argument| infer_expr(argument, reg, env))
                        .unwrap_or(Base::Any),
                ))
            }
            "Ok" => {
                return Base::Result(
                    Box::new(
                        args.args
                            .first()
                            .map(|argument| infer_expr(argument, reg, env))
                            .unwrap_or(Base::Any),
                    ),
                    Box::new(Base::Any),
                )
            }
            "Err" => {
                return Base::Result(
                    Box::new(Base::Any),
                    Box::new(
                        args.args
                            .first()
                            .map(|argument| infer_expr(argument, reg, env))
                            .unwrap_or(Base::Any),
                    ),
                )
            }
            "map" => {
                let output = args
                    .args
                    .first()
                    .map(|callback| match infer_expr(callback, reg, env) {
                        Base::Function { ret, .. } => *ret,
                        _ => Base::Any,
                    })
                    .unwrap_or(Base::Any);
                return match args.args.get(1).map(|input| infer_expr(input, reg, env)) {
                    Some(Base::Tensor { rank, .. }) => Base::Tensor {
                        element: Box::new(output),
                        rank,
                    },
                    _ => Base::ListOf(Box::new(output)),
                };
            }
            "signal" => return Base::Signal(Box::new(Base::Any)),
            "QQ" | "Rational" | "rational" => return Base::Rational,
            "FiniteSet" | "set" => {
                return Base::SetOf(Box::new(
                    args.args
                        .first()
                        .map(|argument| infer_expr(argument, reg, env))
                        .unwrap_or(Base::Any),
                ))
            }
            _ => {}
        }
        if let Some(signature) = crate::native_registry::builtin_member(name) {
            return native_return_type(signature.returns, &args.args, reg, env);
        }
    }
    if let ExprKind::Attr { obj, name } = &func.kind {
        if let ExprKind::Name(namespace) = &obj.kind {
            if namespace == "math" && reg.native_math.get() {
                if let Some(signature) = crate::native_registry::math_member(name) {
                    return native_return_type(signature.returns, &args.args, reg, env);
                }
            }
            if let Some(signature) = reg
                .services
                .get(namespace)
                .and_then(|methods| methods.get(name))
            {
                return infer_function_return(signature, args, reg, env);
            }
            if let Some(variants) = reg.enums.get(namespace) {
                if variants.contains(name) {
                    return Base::Named(namespace.clone());
                }
            }
        }
        if let Base::Tensor { element, rank } = infer_expr(obj, reg, env) {
            let axis_reduction = args.kwargs.iter().any(|(keyword, value)| {
                keyword == "axis" && !matches!(value.kind, ExprKind::Lit(Lit::NoneLit))
            });
            let keepdims = args.kwargs.iter().any(|(keyword, value)| {
                keyword == "keepdims" && matches!(value.kind, ExprKind::Lit(Lit::Bool(true)))
            });
            let reduced_rank = if keepdims {
                rank
            } else {
                rank.map(|value| value.saturating_sub(1))
            };
            return match name.as_str() {
                "map" => {
                    let output = args
                        .args
                        .first()
                        .map(|callback| match infer_expr(callback, reg, env) {
                            Base::Function { ret, .. } => *ret,
                            _ => Base::Any,
                        })
                        .unwrap_or(Base::Any);
                    Base::Tensor {
                        element: Box::new(output),
                        rank,
                    }
                }
                "sum" | "mean" | "product" | "prod" | "min" | "max" => {
                    if axis_reduction || keepdims {
                        Base::Tensor {
                            element,
                            rank: reduced_rank,
                        }
                    } else {
                        *element
                    }
                }
                "argmin" | "argmax" => {
                    if axis_reduction || keepdims {
                        Base::Tensor {
                            element: Box::new(Base::Int),
                            rank: reduced_rank,
                        }
                    } else {
                        Base::Int
                    }
                }
                "all" | "any" => {
                    if axis_reduction || keepdims {
                        Base::Tensor {
                            element: Box::new(Base::Bool),
                            rank: reduced_rank,
                        }
                    } else {
                        Base::Bool
                    }
                }
                _ => Base::Any,
            };
        }
    }
    match infer_expr(func, reg, env) {
        Base::Function { ret, .. } => *ret,
        _ => Base::Any,
    }
}

fn infer_function_return(
    signature: &FnSig,
    args: &CallArgs,
    reg: &Registry,
    env: &TypeEnv,
) -> Base {
    let normal = signature
        .params
        .iter()
        .filter(|(_, _, _, kind)| *kind == ParamKind::Normal)
        .collect::<Vec<_>>();
    let mut substitutions = BTreeMap::new();
    for (argument, (_, expected, _, _)) in args.args.iter().zip(&normal) {
        let actual = infer_expr(argument, reg, env);
        let _ = bind_type_variables(expected, &actual, &mut substitutions);
    }
    for (keyword, argument) in &args.kwargs {
        if let Some((_, expected, _, _)) = normal
            .iter()
            .find(|(parameter, _, _, _)| parameter == keyword)
        {
            let actual = infer_expr(argument, reg, env);
            let _ = bind_type_variables(expected, &actual, &mut substitutions);
        }
    }
    instantiate_type(&signature.ret, &substitutions)
}

fn native_return_type(
    returns: crate::native_registry::ReturnKind,
    args: &[Expr],
    reg: &Registry,
    env: &TypeEnv,
) -> Base {
    let input = args
        .first()
        .map(|argument| infer_expr(argument, reg, env))
        .unwrap_or(Base::Any);
    native_return_from_input(returns, input)
}

fn native_return_from_input(returns: crate::native_registry::ReturnKind, input: Base) -> Base {
    use crate::native_registry::ReturnKind;
    let tensor = |rank| Base::Tensor {
        element: Box::new(Base::Float),
        rank,
    };
    let complex_tensor = |rank| Base::Tensor {
        element: Box::new(Base::Any),
        rank,
    };
    let matrix = || tensor(Some(2));
    let vector = || tensor(Some(1));
    match returns {
        ReturnKind::Any | ReturnKind::Rounded | ReturnKind::Proof | ReturnKind::LeanCheck => {
            Base::Any
        }
        ReturnKind::Bool | ReturnKind::Truth => Base::Bool,
        ReturnKind::Float => Base::Float,
        ReturnKind::ExactInt => Base::Int,
        ReturnKind::Rational => Base::Rational,
        ReturnKind::MatchInput => input,
        ReturnKind::IntOrTensor => match input {
            Base::Tensor { rank, .. } => tensor(rank),
            _ => Base::Int,
        },
        ReturnKind::Number => match input {
            Base::Int | Base::Rational | Base::Float => input,
            _ => Base::Float,
        },
        ReturnKind::NumberOrTensor => match input {
            Base::Tensor { .. } | Base::Int | Base::Rational | Base::Float => input,
            _ => Base::Float,
        },
        ReturnKind::Tensor => tensor(collection_rank(&input)),
        ReturnKind::Vector => vector(),
        ReturnKind::ComplexAwareVector => complex_tensor(Some(1)),
        ReturnKind::Matrix => matrix(),
        ReturnKind::ComplexAwareMatrix => complex_tensor(Some(2)),
        ReturnKind::ComplexAwareScalar => Base::union([Base::Float, Base::Named("complex".into())]),
        ReturnKind::SparseMatrixRecord => Base::Named("SparseMatrix".into()),
        ReturnKind::VectorOrMatrix => tensor(None),
        ReturnKind::SparseProduct => {
            Base::union([Base::Named("SparseMatrix".into()), vector(), matrix()])
        }
        ReturnKind::SparseLu => Base::TupleOf(vec![
            Base::Named("SparseMatrix".into()),
            Base::Named("SparseMatrix".into()),
            Base::ListOf(Box::new(Base::Int)),
        ]),
        ReturnKind::SparseEigen => Base::TupleOf(vec![
            Base::Float,
            vector(),
            Base::Float,
            Base::Int,
            Base::Bool,
        ]),
        ReturnKind::ScalarOrVector => Base::union([Base::Float, vector()]),
        ReturnKind::BoolOrTensor => match input {
            Base::Tensor { rank, .. } => Base::Tensor {
                element: Box::new(Base::Bool),
                rank,
            },
            _ => Base::Bool,
        },
        ReturnKind::Text => Base::Str,
        ReturnKind::IntList => Base::ListOf(Box::new(Base::Int)),
        ReturnKind::FloatList => Base::ListOf(Box::new(Base::Float)),
        ReturnKind::NumberList | ReturnKind::Factorization => Base::ListOf(Box::new(Base::Any)),
        ReturnKind::MatrixPair => Base::TupleOf(vec![matrix(), matrix()]),
        ReturnKind::ComplexAwareMatrixPair => {
            Base::TupleOf(vec![complex_tensor(Some(2)), complex_tensor(Some(2))])
        }
        ReturnKind::ComplexAwareLu => Base::TupleOf(vec![
            complex_tensor(Some(2)),
            complex_tensor(Some(2)),
            Base::ListOf(Box::new(Base::Int)),
        ]),
        ReturnKind::ComplexAwareEigenPair => Base::TupleOf(vec![vector(), complex_tensor(Some(2))]),
        ReturnKind::ComplexAwareSvdTriple => Base::TupleOf(vec![
            complex_tensor(Some(2)),
            vector(),
            complex_tensor(Some(2)),
        ]),
        ReturnKind::ComplexAwareLeastSquares => Base::TupleOf(vec![
            complex_tensor(Some(1)),
            Base::Float,
            Base::Int,
            vector(),
        ]),
        ReturnKind::SymmetricEigenPair => Base::TupleOf(vec![vector(), matrix()]),
        ReturnKind::NumberPair => Base::TupleOf(vec![Base::Any, Base::Any]),
        ReturnKind::ExactIntPair => Base::TupleOf(vec![Base::Int, Base::Int]),
        ReturnKind::TopologySummary => Base::TupleOf(vec![
            Base::ListOf(Box::new(Base::Int)),
            Base::ListOf(Box::new(Base::Int)),
            Base::Int,
        ]),
        ReturnKind::NestedIntList => Base::ListOf(Box::new(Base::ListOf(Box::new(Base::Int)))),
        ReturnKind::GraphPath => {
            Base::TupleOf(vec![Base::Float, Base::ListOf(Box::new(Base::Int))])
        }
        ReturnKind::SvdTriple => Base::TupleOf(vec![matrix(), vector(), matrix()]),
        ReturnKind::LeastSquares => Base::TupleOf(vec![vector(), Base::Float, Base::Int, vector()]),
        ReturnKind::SymbolicConditional
        | ReturnKind::OdeSolution
        | ReturnKind::ApproxVector
        | ReturnKind::LinearProgram
        | ReturnKind::OptimizationProgram => Base::Named(returns.display().into()),
        ReturnKind::Domain(name) => Base::Named(name.into()),
        ReturnKind::FiniteSet => Base::FiniteSet,
    }
}

fn collection_rank(ty: &Base) -> Option<usize> {
    match ty {
        Base::Tensor { rank, .. } => *rank,
        Base::ListOf(item) => collection_rank(item).unwrap_or(0).checked_add(1),
        Base::TupleOf(items) if !items.is_empty() => {
            let rank = collection_rank(&items[0]).unwrap_or(0);
            items
                .iter()
                .all(|item| collection_rank(item).unwrap_or(0) == rank)
                .then(|| rank.saturating_add(1))
        }
        _ => None,
    }
}

fn tensor_arithmetic_type(left: &Base, right: &Base) -> Option<Base> {
    let scalar = |ty: &Base| matches!(ty, Base::Int | Base::Rational | Base::Float);
    match (left, right) {
        (tensor @ Base::Tensor { .. }, scalar_ty) if scalar(scalar_ty) => Some(tensor.clone()),
        (scalar_ty, tensor @ Base::Tensor { .. }) if scalar(scalar_ty) => Some(tensor.clone()),
        (Base::Tensor { .. }, Base::Tensor { .. }) => Some(Base::join(left.clone(), right.clone())),
        _ => None,
    }
}

fn repeated_sequence_type(left: &Base, right: &Base) -> Option<Base> {
    match (left, right) {
        (
            sequence @ (Base::List | Base::ListOf(_) | Base::Tuple | Base::TupleOf(_) | Base::Str),
            Base::Int,
        )
        | (
            Base::Int,
            sequence @ (Base::List | Base::ListOf(_) | Base::Tuple | Base::TupleOf(_) | Base::Str),
        ) => Some(sequence.clone()),
        _ => None,
    }
}

enum OperatorMatch<'a> {
    None,
    One(&'a OperatorSig),
    Ambiguous,
}

fn operator_match<'a>(
    reg: &'a Registry,
    op: BinOp,
    left: &Base,
    right: &Base,
) -> OperatorMatch<'a> {
    let symbol = crate::interp::op_symbol(op);
    let left_is_struct = matches!(left, Base::Named(name) if reg.structs.contains_key(name));
    if symbol.is_empty() || !left_is_struct || matches!(right, Base::Any) {
        return OperatorMatch::None;
    }
    let mut matches = reg.operators.iter().filter(|signature| {
        signature.op == symbol && &signature.left == left && &signature.right == right
    });
    let Some(first) = matches.next() else {
        return OperatorMatch::None;
    };
    if matches.next().is_some() {
        OperatorMatch::Ambiguous
    } else {
        OperatorMatch::One(first)
    }
}

fn binary_type(op: BinOp, left: Base, right: Base, reg: &Registry) -> Base {
    match operator_match(reg, op, &left, &right) {
        OperatorMatch::One(signature) => return signature.ret.clone(),
        OperatorMatch::Ambiguous => return Base::Any,
        OperatorMatch::None => {}
    }
    match op {
        BinOp::Eq
        | BinOp::NotEq
        | BinOp::Lt
        | BinOp::LtEq
        | BinOp::Gt
        | BinOp::GtEq
        | BinOp::In
        | BinOp::NotIn
        | BinOp::Subset
        | BinOp::ProperSubset
        | BinOp::Superset
        | BinOp::Or
        | BinOp::And
        | BinOp::TruthOr
        | BinOp::TruthAnd
        | BinOp::TruthXor
        | BinOp::Implies
        | BinOp::Iff
        | BinOp::Xor
        | BinOp::SemLt
        | BinOp::SemGt
        | BinOp::SemLe
        | BinOp::SemGe
        | BinOp::SemNe
        | BinOp::SemIn
        | BinOp::SemAnd
        | BinOp::SemOr
        | BinOp::SemXor => Base::Bool,
        BinOp::SetUnion
        | BinOp::SetIntersection
        | BinOp::SetDifference
        | BinOp::SymmetricDifference
        | BinOp::SemAdd
        | BinOp::SemSub => Base::join(left, right),
        BinOp::BitOr | BinOp::BitXor | BinOp::BitAnd | BinOp::Shl | BinOp::Shr => Base::Int,
        BinOp::Div => tensor_arithmetic_type(&left, &right).unwrap_or(Base::Float),
        BinOp::Mul => repeated_sequence_type(&left, &right)
            .or_else(|| tensor_arithmetic_type(&left, &right))
            .unwrap_or_else(|| Base::join(left, right)),
        BinOp::Add | BinOp::Sub | BinOp::FloorDiv | BinOp::Mod | BinOp::Pow => {
            tensor_arithmetic_type(&left, &right).unwrap_or_else(|| Base::join(left, right))
        }
    }
}

fn check_equation(equation: &EquationDef, reg: &Registry, out: &mut Vec<Finding>) {
    let mut env = TypeEnv::default();
    for parameter in &equation.params {
        let ty = parameter
            .ty
            .as_ref()
            .map(|ty| base_of(ty, &reg.types, &reg.traits))
            .unwrap_or(Base::Any);
        env.set(parameter.name.clone(), ty);
    }
    let mut result = (Base::Bool, equation.span);
    for item in &equation.body {
        let expression = match &item.kind {
            EqItemKind::Define { expr, .. } | EqItemKind::Return(expr) | EqItemKind::Expr(expr) => {
                expr
            }
        };
        check_equation_expr(expression, out);
        match &item.kind {
            EqItemKind::Define { name, params, expr } => {
                let (binding, item_result) = if let Some(params) = params {
                    let mut child = env.clone();
                    let param_types = params
                        .iter()
                        .map(|parameter| {
                            let ty = parameter
                                .ty
                                .as_ref()
                                .map(|ty| base_of(ty, &reg.types, &reg.traits))
                                .unwrap_or(Base::Any);
                            child.set(parameter.name.clone(), ty.clone());
                            ty
                        })
                        .collect();
                    (
                        Base::Function {
                            params: param_types,
                            ret: Box::new(infer_equation_expr(expr, &child)),
                            effects: Default::default(),
                        },
                        Base::Bool,
                    )
                } else {
                    let value = infer_equation_expr(expr, &env);
                    (value.clone(), value)
                };
                env.set(name.clone(), binding);
                result = (item_result, expression.span);
            }
            EqItemKind::Return(expression) => {
                result = (infer_equation_expr(expression, &env), expression.span);
                break;
            }
            EqItemKind::Expr(expression) => {
                result = (infer_equation_expr(expression, &env), expression.span);
            }
        }
    }
    if let Some(expected) = equation
        .ret
        .as_ref()
        .map(|ty| base_of(ty, &reg.types, &reg.traits))
    {
        if result.0.conflicts_with(&expected) {
            out.push((
                result.1,
                format!(
                    "returns `{}` but equation `{}` declares `{}`",
                    show(&result.0),
                    equation.name,
                    show(&expected)
                ),
            ));
        }
    }
}

fn infer_equation_expr(expression: &MathExpr, env: &TypeEnv) -> Base {
    match &expression.kind {
        MathKind::Int(_) | MathKind::BigInt(_) => Base::Int,
        MathKind::Decimal(_) => Base::Rational,
        MathKind::Bool(_) => Base::Bool,
        MathKind::Str(_) => Base::Str,
        MathKind::Infinity => Base::Float,
        MathKind::Name(name) => env.get(name),
        MathKind::Attr { .. } => Base::Any,
        MathKind::Index { obj, index } => match infer_equation_expr(obj, env) {
            Base::ListOf(item) | Base::SetOf(item) => *item,
            Base::TupleOf(items) => match &index.kind {
                MathKind::Int(index) => usize::try_from(*index)
                    .ok()
                    .and_then(|index| items.get(index).cloned())
                    .unwrap_or(Base::Any),
                _ => Base::union(items),
            },
            Base::Tensor { element, rank } => match rank {
                Some(0 | 1) => *element,
                Some(rank) => Base::Tensor {
                    element,
                    rank: Some(rank - 1),
                },
                None => Base::Tensor {
                    element,
                    rank: None,
                },
            },
            _ => Base::Any,
        },
        MathKind::Call { func, args } => {
            if let MathKind::Name(name) = &func.kind {
                if let Base::Function { ret, .. } = env.get(name) {
                    return *ret;
                }
            }
            let name = match &func.kind {
                MathKind::Name(name) => Some(name.clone()),
                MathKind::Attr { obj, name } => match &obj.kind {
                    MathKind::Name(namespace) => Some(format!("{namespace}.{name}")),
                    _ => None,
                },
                _ => None,
            };
            name.and_then(|name| crate::native_registry::equation_member(&name))
                .map(|signature| {
                    let input = args
                        .first()
                        .map(|argument| infer_equation_expr(argument, env))
                        .unwrap_or(Base::Any);
                    native_return_from_input(signature.returns, input)
                })
                .unwrap_or(Base::Any)
        }
        MathKind::List(items) => Base::ListOf(Box::new(Base::union(
            items.iter().map(|item| infer_equation_expr(item, env)),
        ))),
        MathKind::Tuple(items) => Base::TupleOf(
            items
                .iter()
                .map(|item| infer_equation_expr(item, env))
                .collect(),
        ),
        MathKind::SetLit(_) | MathKind::SetBuilder { .. } => Base::FiniteSet,
        MathKind::Range { .. } => Base::ListOf(Box::new(Base::Int)),
        MathKind::Interval { .. } => Base::Named("Interval".into()),
        MathKind::Unary { op, expr } => match op {
            MathUnary::Not => Base::Bool,
            MathUnary::Neg => infer_equation_expr(expr, env),
            MathUnary::Sqrt | MathUnary::Cbrt => match infer_equation_expr(expr, env) {
                Base::Tensor { element, rank } => Base::Tensor { element, rank },
                _ => Base::Rational,
            },
        },
        MathKind::Binary { op, left, right } => {
            let left = infer_equation_expr(left, env);
            let right = infer_equation_expr(right, env);
            match op {
                MathBin::Eq
                | MathBin::Ne
                | MathBin::Lt
                | MathBin::Le
                | MathBin::Gt
                | MathBin::Ge
                | MathBin::And
                | MathBin::Or
                | MathBin::Xor
                | MathBin::Implies
                | MathBin::Iff
                | MathBin::In
                | MathBin::NotIn
                | MathBin::Subset
                | MathBin::SubsetEq
                | MathBin::Superset => Base::Bool,
                MathBin::Div => match (&left, &right) {
                    (Base::Tensor { .. }, _) | (_, Base::Tensor { .. }) => Base::join(left, right),
                    _ => Base::Rational,
                },
                _ => Base::join(left, right),
            }
        }
        MathKind::Abs(expression)
        | MathKind::Transpose(expression)
        | MathKind::Diff {
            target: expression, ..
        } => infer_equation_expr(expression, env),
        MathKind::Norm { .. } | MathKind::Inner(_, _) | MathKind::Integral { .. } => Base::Float,
        MathKind::BigOp { op, body, .. } => match op {
            BigOpKind::UnionN | BigOpKind::InterN => Base::FiniteSet,
            BigOpKind::Sum | BigOpKind::Prod => infer_equation_expr(body, env),
        },
        MathKind::Quant { .. } => Base::Bool,
        MathKind::Opt { op, body, .. } => match op {
            OptKind::Min | OptKind::Max | OptKind::Sup | OptKind::Inf => {
                infer_equation_expr(body, env)
            }
            OptKind::Argmin | OptKind::Argmax => Base::Any,
        },
        MathKind::Limit { body, .. } => infer_equation_expr(body, env),
        MathKind::Factorial(expression) => match infer_equation_expr(expression, env) {
            Base::Int => Base::Int,
            _ => Base::Any,
        },
    }
}

fn check_equation_items(items: &[EqItem], out: &mut Vec<Finding>) {
    for item in items {
        match &item.kind {
            EqItemKind::Define { expr, .. } | EqItemKind::Return(expr) | EqItemKind::Expr(expr) => {
                check_equation_expr(expr, out)
            }
        }
    }
}

fn check_equation_expr(expression: &MathExpr, out: &mut Vec<Finding>) {
    match &expression.kind {
        MathKind::Attr { obj, .. }
        | MathKind::Unary { expr: obj, .. }
        | MathKind::Abs(obj)
        | MathKind::Transpose(obj)
        | MathKind::Factorial(obj)
        | MathKind::Diff { target: obj, .. } => check_equation_expr(obj, out),
        MathKind::Index { obj, index }
        | MathKind::Binary {
            left: obj,
            right: index,
            ..
        }
        | MathKind::Inner(obj, index)
        | MathKind::Range { lo: obj, hi: index }
        | MathKind::Interval { lo: obj, hi: index } => {
            check_equation_expr(obj, out);
            check_equation_expr(index, out);
        }
        MathKind::Norm { expr, p } => {
            check_equation_expr(expr, out);
            if let Some(p) = p {
                check_equation_expr(p, out);
            }
        }
        MathKind::Call { func, args } => {
            check_equation_expr(func, out);
            for argument in args {
                check_equation_expr(argument, out);
            }
            // Mirror the evaluator's callee normalization: `ns.member(...)`
            // dispatches as the dotted registry key (e.g. `sparse.matmul`).
            let name = match &func.kind {
                MathKind::Name(name) => name.clone(),
                MathKind::Attr { obj, name } => match &obj.kind {
                    MathKind::Name(namespace) => format!("{namespace}.{name}"),
                    _ => return,
                },
                _ => return,
            };
            let name = name.as_str();
            let Some(signature) = crate::native_registry::equation_member(name) else {
                return;
            };
            if !signature.accepts_positional(args.len()) {
                out.push((
                    expression.span,
                    format!(
                        "`{name}` expects {}, got {} — signature: `{}`",
                        signature.arity_phrase(),
                        args.len(),
                        signature.signature()
                    ),
                ));
                return;
            }
            for (index, argument) in args.iter().enumerate() {
                let domain = signature.param_domain(index);
                if equation_literal_outside_domain(domain, argument) {
                    out.push((
                        argument.span,
                        format!(
                            "argument {} of `{name}` expects {}, got `{}`",
                            index + 1,
                            domain.label(),
                            equation_literal_name(argument)
                        ),
                    ));
                }
            }
        }
        MathKind::List(items) | MathKind::Tuple(items) | MathKind::SetLit(items) => {
            for item in items {
                check_equation_expr(item, out);
            }
        }
        MathKind::SetBuilder { binder, pred } | MathKind::Quant { binder, pred, .. } => {
            check_equation_expr(&binder.domain, out);
            check_equation_expr(pred, out);
        }
        MathKind::BigOp { binder, body, .. } => {
            check_equation_expr(&binder.domain, out);
            check_equation_expr(body, out);
        }
        MathKind::Integral { lo, hi, body, .. } => {
            check_equation_expr(lo, out);
            check_equation_expr(hi, out);
            check_equation_expr(body, out);
        }
        MathKind::Opt {
            binder,
            body,
            constraints,
            ..
        } => {
            if let Some(binder) = binder {
                check_equation_expr(&binder.domain, out);
            }
            check_equation_expr(body, out);
            for constraint in constraints {
                check_equation_expr(constraint, out);
            }
        }
        MathKind::Limit { to, body, .. } => {
            check_equation_expr(to, out);
            check_equation_expr(body, out);
        }
        MathKind::Int(_)
        | MathKind::BigInt(_)
        | MathKind::Decimal(_)
        | MathKind::Bool(_)
        | MathKind::Str(_)
        | MathKind::Infinity
        | MathKind::Name(_) => {}
    }
}

fn equation_literal_outside_domain(
    domain: crate::native_registry::ArgDomain,
    expression: &MathExpr,
) -> bool {
    use crate::native_registry::ArgDomain;
    if domain == ArgDomain::Roundable {
        return roundable_literal_outside_domain(expression);
    }
    // A dense real-or-complex matrix literal can only ever be real: equations
    // have no complex literal syntax, so the real matrix shape check applies.
    if matches!(domain, ArgDomain::DenseRealMatrix | ArgDomain::DenseMatrix) {
        return dense_real_matrix_literal_outside_domain(expression);
    }
    if matches!(
        domain,
        ArgDomain::NumericIterable
            | ArgDomain::ComplexNumericIterable
            | ArgDomain::ExactIntIterable
    ) {
        if let MathKind::List(items) | MathKind::Tuple(items) = &expression.kind {
            return items.iter().any(|item| {
                matches!(
                    item.kind,
                    MathKind::Bool(_)
                        | MathKind::Str(_)
                        | MathKind::List(_)
                        | MathKind::Tuple(_)
                        | MathKind::SetLit(_)
                )
            });
        }
    }
    let known = match expression.kind {
        MathKind::Int(_) | MathKind::BigInt(_) => "int",
        MathKind::Decimal(_) | MathKind::Infinity => "number",
        MathKind::Bool(_) => "bool",
        MathKind::Str(_) => "str",
        MathKind::List(_) => "list",
        MathKind::Tuple(_) => "tuple",
        MathKind::SetLit(_) => "set",
        _ => return false,
    };
    match domain {
        ArgDomain::Number => !matches!(known, "int" | "number"),
        ArgDomain::NumberOrTensor | ArgDomain::TensorLike => {
            !matches!(known, "int" | "number" | "list" | "tuple")
        }
        ArgDomain::Roundable => unreachable!("handled before literal classification"),
        // Equation decimals are exact and may canonicalize to an integer at
        // runtime, so only an unmistakably non-numeric literal conflicts.
        ArgDomain::Int => !matches!(known, "int" | "number"),
        ArgDomain::Shape => !matches!(known, "int" | "list" | "tuple"),
        ArgDomain::NumericIterable => !matches!(known, "list" | "tuple"),
        ArgDomain::ComplexNumericIterable => !matches!(known, "list" | "tuple"),
        ArgDomain::ExactIntIterable => !matches!(known, "list" | "tuple"),
        ArgDomain::FiniteSet => known != "set",
        ArgDomain::FiniteSetFamily => !matches!(known, "list" | "tuple" | "set"),
        ArgDomain::TruthOrBool => known != "bool",
        ArgDomain::DenseRealMatrix | ArgDomain::DenseMatrix => {
            unreachable!("handled before literal classification")
        }
        // No literal is ever a sparse matrix; only `sparse(...)` builds one.
        ArgDomain::SparseMatrix => true,
        ArgDomain::Callable => true,
        ArgDomain::StrictText => known != "str",
        ArgDomain::List => known != "list",
        ArgDomain::Text | ArgDomain::Any => false,
    }
}

fn dense_real_matrix_literal_outside_domain(expression: &MathExpr) -> bool {
    let MathKind::List(rows) = &expression.kind else {
        return matches!(
            expression.kind,
            MathKind::Int(_)
                | MathKind::BigInt(_)
                | MathKind::Decimal(_)
                | MathKind::Bool(_)
                | MathKind::Str(_)
                | MathKind::Tuple(_)
                | MathKind::SetLit(_)
                | MathKind::Infinity
        );
    };
    let Some(first) = rows.first() else {
        return true;
    };
    let MathKind::List(first) = &first.kind else {
        return true;
    };
    let columns = first.len();
    columns == 0
        || rows.iter().any(|row| {
            let MathKind::List(values) = &row.kind else {
                return true;
            };
            values.len() != columns
                || values.iter().any(|value| {
                    matches!(
                        value.kind,
                        MathKind::Bool(_)
                            | MathKind::Str(_)
                            | MathKind::Infinity
                            | MathKind::List(_)
                            | MathKind::Tuple(_)
                            | MathKind::SetLit(_)
                            | MathKind::SetBuilder { .. }
                            | MathKind::Range { .. }
                            | MathKind::Interval { .. }
                    )
                })
        })
}

fn roundable_literal_outside_domain(expression: &MathExpr) -> bool {
    match &expression.kind {
        MathKind::Int(_) | MathKind::BigInt(_) | MathKind::Decimal(_) | MathKind::Str(_) => false,
        MathKind::Bool(_) | MathKind::Infinity | MathKind::SetLit(_) => true,
        MathKind::List(items) | MathKind::Tuple(items) => {
            items.iter().any(roundable_literal_outside_domain)
        }
        _ => false,
    }
}

fn equation_literal_name(expression: &MathExpr) -> &'static str {
    match expression.kind {
        MathKind::Int(_) | MathKind::BigInt(_) => "int",
        MathKind::Decimal(_) | MathKind::Infinity => "number",
        MathKind::Bool(_) => "bool",
        MathKind::Str(_) => "str",
        MathKind::List(_) => "list",
        MathKind::Tuple(_) => "tuple",
        MathKind::SetLit(_) => "set",
        _ => "unknown",
    }
}

fn check_expr(expression: &Expr, reg: &Registry, env: &TypeEnv, out: &mut Vec<Finding>) {
    match &expression.kind {
        ExprKind::Call { func, args } => {
            check_expr(func, reg, env, out);
            for argument in &args.args {
                check_expr(argument, reg, env, out);
            }
            for (_, argument) in &args.kwargs {
                check_expr(argument, reg, env, out);
            }
            check_call(func, args, env, reg, out);
        }
        ExprKind::FString(parts) => {
            for part in parts {
                if let FStringPart::Expr { expr, .. } = part {
                    check_expr(expr, reg, env, out);
                }
            }
        }
        ExprKind::Binary { op, left, right } => {
            check_expr(left, reg, env, out);
            check_expr(right, reg, env, out);
            check_binary_operands(*op, left, right, reg, env, out);
        }
        ExprKind::Sim { left, right, with } => {
            check_expr(left, reg, env, out);
            check_expr(right, reg, env, out);
            for (_, value) in with {
                check_expr(value, reg, env, out);
            }
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Try(expr)
        | ExprKind::ParallelComprehension(expr)
        | ExprKind::Spawn(expr)
        | ExprKind::Spread(expr) => check_expr(expr, reg, env, out),
        ExprKind::Attr { obj, name } => {
            if reg.native_math.get() {
                if let ExprKind::Name(namespace) = &obj.kind {
                    if namespace == "math" && crate::native_registry::math_member(name).is_none() {
                        out.push((expression.span, unknown_math_member_message(name)));
                    }
                }
            }
            if reg.native_lean.get() {
                if let ExprKind::Name(namespace) = &obj.kind {
                    if namespace == "lean" && crate::native_registry::lean_member(name).is_none() {
                        out.push((expression.span, format!("`lean` has no member `{name}`")));
                    }
                }
            }
            if reg.native_smt.get() {
                if let ExprKind::Name(namespace) = &obj.kind {
                    if namespace == "smt" && crate::native_registry::smt_member(name).is_none() {
                        out.push((expression.span, format!("`smt` has no member `{name}`")));
                    }
                }
            }
            if reg.native_cas.get() {
                if let ExprKind::Name(namespace) = &obj.kind {
                    if namespace == "cas" && crate::native_registry::cas_member(name).is_none() {
                        out.push((expression.span, format!("`cas` has no member `{name}`")));
                    }
                }
            }
            if reg.native_latex.get() {
                if let ExprKind::Name(namespace) = &obj.kind {
                    if namespace == "latex" && crate::native_registry::latex_member(name).is_none()
                    {
                        out.push((expression.span, format!("`latex` has no member `{name}`")));
                    }
                }
            }
            if reg.native_python.get() {
                if let ExprKind::Name(namespace) = &obj.kind {
                    if namespace == "python"
                        && crate::native_registry::python_member(name).is_none()
                    {
                        out.push((expression.span, format!("`python` has no member `{name}`")));
                    }
                }
            }
            check_expr(obj, reg, env, out);
        }
        ExprKind::Index { obj, index } => {
            check_expr(obj, reg, env, out);
            check_expr(index, reg, env, out);
            let object = infer_expr(obj, reg, env);
            let index_type = infer_expr(index, reg, env);
            let expected = match object {
                Base::Dict | Base::DictOf(_, _) | Base::Any => None,
                Base::List
                | Base::ListOf(_)
                | Base::Tuple
                | Base::TupleOf(_)
                | Base::Tensor { .. }
                | Base::Str => Some(Base::Int),
                _ => None,
            };
            if let Some(expected) = expected {
                if index_type.conflicts_with(&expected) {
                    out.push((
                        index.span,
                        format!("index expects `int`, got `{}`", show(&index_type)),
                    ));
                }
            }
        }
        ExprKind::Slice {
            obj,
            start,
            stop,
            step,
        } => {
            check_expr(obj, reg, env, out);
            for component in [start, stop, step].into_iter().flatten() {
                check_expr(component, reg, env, out);
                let actual = infer_expr(component, reg, env);
                if actual.conflicts_with(&Base::Int) {
                    out.push((
                        component.span,
                        format!("slice component expects `int`, got `{}`", show(&actual)),
                    ));
                }
            }
        }
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
            for item in items {
                check_expr(item, reg, env, out);
            }
        }
        ExprKind::Dict(entries) => {
            for (key, value) in entries {
                check_expr(key, reg, env, out);
                check_expr(value, reg, env, out);
            }
        }
        ExprKind::Tap { value, sink }
        | ExprKind::SemIndex {
            obj: value,
            query: sink,
        } => {
            check_expr(value, reg, env, out);
            check_expr(sink, reg, env, out);
        }
        ExprKind::Cond { then, cond, else_ } => {
            check_expr(then, reg, env, out);
            check_expr(cond, reg, env, out);
            check_expr(else_, reg, env, out);
        }
        ExprKind::Is { value, .. } => check_expr(value, reg, env, out),
        ExprKind::Lambda { params, body } => {
            let mut child = env.clone();
            for parameter in params {
                child.set(
                    parameter.name.clone(),
                    parameter
                        .ty
                        .as_ref()
                        .map(|ty| base_of(ty, &reg.types, &reg.traits))
                        .unwrap_or(Base::Any),
                );
            }
            check_expr(body, reg, &child, out);
        }
        ExprKind::Parallel {
            iterable,
            init,
            lambda,
            by,
            opts,
            ..
        } => {
            check_expr(iterable, reg, env, out);
            if let Some(init) = init {
                check_expr(init, reg, env, out);
            }
            check_expr(lambda, reg, env, out);
            if let Some(by) = by {
                check_expr(by, reg, env, out);
            }
            for (_, option) in opts {
                check_expr(option, reg, env, out);
            }
        }
        ExprKind::Comprehension {
            key,
            value,
            pattern,
            iter,
            cond,
            ..
        } => {
            check_expr(iter, reg, env, out);
            let item_type = iterable_item(infer_expr(iter, reg, env));
            validate_pattern(pattern, &item_type, reg, out);
            let mut child = env.clone();
            bind_pattern(pattern, item_type, reg, &mut child);
            check_expr(key, reg, &child, out);
            if let Some(value) = value {
                check_expr(value, reg, &child, out);
            }
            if let Some(condition) = cond {
                check_expr(condition, reg, &child, out);
            }
        }
        ExprKind::Validate { value, body } => {
            check_expr(value, reg, env, out);
            check_block(body, reg, None, &mut env.clone(), out);
        }
        ExprKind::Semantics(args) => {
            for argument in &args.args {
                check_expr(argument, reg, env, out);
            }
            for (_, argument) in &args.kwargs {
                check_expr(argument, reg, env, out);
            }
        }
        ExprKind::Name(name) => {
            if let Some(message) = crate::interp::python_literal_fixit(name) {
                out.push((expression.span, message));
            }
        }
        ExprKind::Lit(_) | ExprKind::SqlString(_) | ExprKind::Inject { .. } => {}
    }
}

fn check_call(func: &Expr, args: &CallArgs, env: &TypeEnv, reg: &Registry, out: &mut Vec<Finding>) {
    if let ExprKind::Attr { obj, name } = &func.kind {
        if let ExprKind::Name(service_name) = &obj.kind {
            if let Some(methods) = reg.services.get(service_name) {
                if methods.contains_key(name) {
                    let qualified = Expr {
                        span: func.span,
                        kind: ExprKind::Name(format!("{service_name}.{name}")),
                    };
                    if env.local_services.contains(service_name) {
                        let mut interface_env = env.clone();
                        interface_env.ignored_effect_callee =
                            Some(format!("{service_name}.{name}"));
                        check_call(&qualified, args, &interface_env, reg, out);
                        match reg
                            .service_impl_effects
                            .get(service_name)
                            .and_then(|methods| methods.get(name))
                        {
                            Some(Some(required)) => check_required_effects(
                                func.span,
                                &format!("{service_name}.{name}"),
                                required.iter().map(String::as_str),
                                env,
                                out,
                            ),
                            Some(None) => {}
                            None => out.push((
                                func.span,
                                format!(
                                    "container selects local service `{service_name}`, but `{service_name}.{name}` has no implementation"
                                ),
                            )),
                        }
                    } else {
                        check_call(&qualified, args, env, reg, out);
                    }
                } else {
                    out.push((
                        func.span,
                        format!("service `{service_name}` has no method `{name}`"),
                    ));
                }
                return;
            }
        }
        if reg.native_math.get() {
            if let ExprKind::Name(namespace) = &obj.kind {
                if namespace == "math" {
                    check_native_math_call(func.span, name, args, env, reg, out);
                }
            }
        }
        if reg.native_lean.get() {
            if let ExprKind::Name(namespace) = &obj.kind {
                if namespace == "lean" {
                    check_native_lean_call(func.span, name, args, env, reg, out);
                }
            }
        }
        if reg.native_smt.get() {
            if let ExprKind::Name(namespace) = &obj.kind {
                if namespace == "smt" {
                    check_native_smt_call(func.span, name, args, env, reg, out);
                }
            }
        }
        if reg.native_cas.get() {
            if let ExprKind::Name(namespace) = &obj.kind {
                if namespace == "cas" {
                    check_native_cas_call(func.span, name, args, env, reg, out);
                }
            }
        }
        if reg.native_latex.get() {
            if let ExprKind::Name(namespace) = &obj.kind {
                if namespace == "latex" {
                    check_native_latex_call(func.span, name, args, env, reg, out);
                }
            }
        }
        if reg.native_python.get() {
            if let ExprKind::Name(namespace) = &obj.kind {
                if namespace == "python" {
                    check_native_python_call(func.span, name, args, env, reg, out);
                }
            }
        }
        if let ExprKind::Name(enum_name) = &obj.kind {
            if let Some(parameters) = reg.enum_payloads.get(&(enum_name.clone(), name.clone())) {
                check_enum_constructor_call(
                    func.span, enum_name, name, parameters, args, env, reg, out,
                );
            }
        }
        return;
    }
    let ExprKind::Name(name) = &func.kind else {
        return;
    };

    if matches!(name.as_str(), "QQ" | "Rational" | "rational") {
        if !matches!(args.args.len(), 1 | 2) || !args.kwargs.is_empty() {
            out.push((
                func.span,
                format!("`{name}` expects one numeric value or two positional integer arguments"),
            ));
        }
        for (index, argument) in args.args.iter().take(2).enumerate() {
            let actual = infer_expr(argument, reg, env);
            let accepted = if args.args.len() == 1 {
                !actual.conflicts_with(&Base::Float)
            } else {
                matches!(&actual, Base::Int | Base::Any)
            };
            if !accepted {
                out.push((
                    argument.span,
                    format!(
                        "argument {} of `{name}` expects {}, got `{}`",
                        index + 1,
                        if args.args.len() == 1 {
                            "a numeric value"
                        } else {
                            "`int`"
                        },
                        show(&actual)
                    ),
                ));
            }
        }
        return;
    }
    if let Some(row) = crate::native_registry::builtin_member(name)
        .filter(|_| crate::native_registry::is_statically_routed_builtin(name))
    {
        check_native_registry_call(func.span, name, row, args, env, reg, out);
        return;
    }

    if let Some(fields) = reg.structs.get(name) {
        if args.args.len() > fields.len() {
            out.push((
                func.span,
                format!(
                    "struct `{name}` has {} field(s) but {} positional values were given",
                    fields.len(),
                    args.args.len()
                ),
            ));
        }
        let mut supplied = std::collections::BTreeSet::new();
        for (index, argument) in args.args.iter().enumerate() {
            if let Some(field) = fields.get(index) {
                supplied.insert(field.name.as_str());
                let mut substitutions = BTreeMap::new();
                check_call_argument(
                    argument,
                    &field.ty,
                    env,
                    reg,
                    &mut substitutions,
                    &format!("field `{}` of struct `{name}`", field.name),
                    out,
                );
            }
        }
        for (keyword, argument) in &args.kwargs {
            let Some(field) = fields.iter().find(|field| field.name == *keyword) else {
                out.push((
                    argument.span,
                    format!("struct `{name}` has no field `{keyword}`"),
                ));
                continue;
            };
            if !supplied.insert(field.name.as_str()) {
                out.push((
                    argument.span,
                    format!("struct `{name}` got multiple values for field `{keyword}`"),
                ));
            }
            let mut substitutions = BTreeMap::new();
            check_call_argument(
                argument,
                &field.ty,
                env,
                reg,
                &mut substitutions,
                &format!("field `{keyword}` of struct `{name}`"),
                out,
            );
        }
        let missing = fields
            .iter()
            .filter(|field| !field.has_default && !supplied.contains(field.name.as_str()))
            .map(|field| format!("`{}`", field.name))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            out.push((
                func.span,
                format!(
                    "struct `{name}` is missing required field(s) {}",
                    missing.join(", ")
                ),
            ));
        }
        return;
    }
    if reg.types.contains(name) {
        return;
    }
    let Some(signature) = reg.fns.get(name) else {
        if let Base::Function {
            params, effects, ..
        } = env.get(name)
        {
            check_required_effects(
                func.span,
                name,
                effects.iter().map(String::as_str),
                env,
                out,
            );
            check_function_value_call(name, func.span, &params, args, env, reg, out);
        }
        return;
    };
    if let Some(required) = &signature.effects {
        check_required_effects(
            func.span,
            name,
            required.iter().map(String::as_str),
            env,
            out,
        );
    }

    let has_varargs = signature
        .params
        .iter()
        .any(|(_, _, _, kind)| *kind == ParamKind::VarArgs);
    let has_kwargs = signature
        .params
        .iter()
        .any(|(_, _, _, kind)| *kind == ParamKind::KwArgs);
    let normal = signature
        .params
        .iter()
        .filter(|(_, _, _, kind)| *kind == ParamKind::Normal)
        .collect::<Vec<_>>();
    let required = normal
        .iter()
        .filter(|(_, _, has_default, _)| !has_default)
        .count();
    let positional = args.args.len();

    if !has_varargs && positional > normal.len() {
        out.push((
            func.span,
            format!(
                "`{name}` takes {} argument(s) but {positional} were given",
                normal.len()
            ),
        ));
    }

    let mut substitutions = BTreeMap::new();
    let mut seen_keywords = std::collections::BTreeSet::new();
    for (keyword, argument) in &args.kwargs {
        if !seen_keywords.insert(keyword.as_str()) {
            out.push((
                argument.span,
                format!("`{name}` received keyword `{keyword}` more than once"),
            ));
            continue;
        }
        match normal
            .iter()
            .enumerate()
            .find(|(_, (parameter, _, _, _))| parameter == keyword)
        {
            Some((index, (_, expected, _, _))) => {
                if index < positional {
                    out.push((
                        argument.span,
                        format!("`{name}` got multiple values for argument `{keyword}`"),
                    ));
                }
                check_call_argument(
                    argument,
                    expected,
                    env,
                    reg,
                    &mut substitutions,
                    &format!("argument `{keyword}` of `{name}`"),
                    out,
                );
            }
            None if !has_kwargs => out.push((
                argument.span,
                format!("`{name}` has no keyword parameter `{keyword}`"),
            )),
            None => {}
        }
    }

    let supplied_required = normal
        .iter()
        .enumerate()
        .filter(|(index, (parameter, _, has_default, _))| {
            !*has_default
                && (*index < positional
                    || args.kwargs.iter().any(|(keyword, _)| keyword == parameter))
        })
        .count();
    if supplied_required < required {
        out.push((
            func.span,
            format!(
                "`{name}` needs {required} required argument(s) but {supplied_required} were supplied"
            ),
        ));
    }

    for (index, argument) in args.args.iter().enumerate() {
        if let Some((_, expected, _, _)) = normal.get(index) {
            check_call_argument(
                argument,
                expected,
                env,
                reg,
                &mut substitutions,
                &format!("argument {} of `{name}`", index + 1),
                out,
            );
        }
    }
}

fn check_enum_constructor_call(
    span: sema_core::span::Span,
    enum_name: &str,
    variant: &str,
    parameters: &[(String, Base, bool, ParamKind)],
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    let qualified = format!("{enum_name}.{variant}");
    if parameters.is_empty() {
        out.push((
            span,
            format!("`{qualified}` is a nullary enum value; drop the call parentheses"),
        ));
        return;
    }
    let normal = parameters
        .iter()
        .filter(|(_, _, _, kind)| *kind == ParamKind::Normal)
        .collect::<Vec<_>>();
    let has_varargs = parameters
        .iter()
        .any(|(_, _, _, kind)| *kind == ParamKind::VarArgs);
    let has_kwargs = parameters
        .iter()
        .any(|(_, _, _, kind)| *kind == ParamKind::KwArgs);
    if !has_varargs && args.args.len() > normal.len() {
        out.push((
            span,
            format!(
                "`{qualified}` takes {} positional argument(s) but {} were given",
                normal.len(),
                args.args.len()
            ),
        ));
    }

    let mut substitutions = BTreeMap::new();
    let mut supplied = std::collections::BTreeSet::new();
    for (index, argument) in args.args.iter().enumerate() {
        if let Some((name, expected, _, _)) = normal.get(index) {
            supplied.insert(name.as_str());
            check_call_argument(
                argument,
                expected,
                env,
                reg,
                &mut substitutions,
                &format!("argument {} of `{qualified}`", index + 1),
                out,
            );
        }
    }
    for (keyword, argument) in &args.kwargs {
        let Some((_, expected, _, _)) = normal
            .iter()
            .copied()
            .find(|(name, _, _, _)| name == keyword)
        else {
            if !has_kwargs {
                out.push((
                    argument.span,
                    format!("`{qualified}` has no keyword parameter `{keyword}`"),
                ));
            }
            continue;
        };
        if !supplied.insert(keyword.as_str()) {
            out.push((
                argument.span,
                format!("`{qualified}` got multiple values for argument `{keyword}`"),
            ));
        }
        check_call_argument(
            argument,
            expected,
            env,
            reg,
            &mut substitutions,
            &format!("argument `{keyword}` of `{qualified}`"),
            out,
        );
    }
    let missing = normal
        .iter()
        .filter(|(name, _, has_default, _)| !*has_default && !supplied.contains(name.as_str()))
        .map(|(name, _, _, _)| format!("`{name}`"))
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        out.push((
            span,
            format!(
                "`{qualified}` is missing required argument(s) {}",
                missing.join(", ")
            ),
        ));
    }
}

fn check_function_value_call(
    name: &str,
    span: sema_core::span::Span,
    params: &[Base],
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    if args.args.len() != params.len() || !args.kwargs.is_empty() {
        out.push((
            span,
            format!(
                "function value `{name}` expects {} positional argument(s), got {}",
                params.len(),
                args.args.len()
            ),
        ));
    }
    let mut substitutions = BTreeMap::new();
    for (index, (argument, expected)) in args.args.iter().zip(params).enumerate() {
        check_call_argument(
            argument,
            expected,
            env,
            reg,
            &mut substitutions,
            &format!("argument {} of `{name}`", index + 1),
            out,
        );
    }
}

fn check_call_argument(
    argument: &Expr,
    expected: &Base,
    env: &TypeEnv,
    registry: &Registry,
    substitutions: &mut BTreeMap<String, Base>,
    position: &str,
    findings: &mut Vec<Finding>,
) {
    if has_trait_constraints(expected) {
        check_slot(argument, expected, registry, position, findings);
    }
    let actual = infer_expr(argument, registry, env);
    if let Some((name, previous)) = bind_type_variables(expected, &actual, substitutions) {
        findings.push((
            argument.span,
            format!(
                "{position} infers type parameter `{name}` as `{}`, conflicting with earlier `{}`",
                show(&actual),
                show(&previous)
            ),
        ));
        return;
    }
    let expected = instantiate_type(expected, substitutions);
    if annotation_conflicts(&actual, &expected) {
        findings.push((
            argument.span,
            format!(
                "{position} expects `{}`, got `{}`",
                show(&expected),
                show(&actual)
            ),
        ));
    }
}

fn bind_type_variables(
    expected: &Base,
    actual: &Base,
    substitutions: &mut BTreeMap<String, Base>,
) -> Option<(String, Base)> {
    match expected {
        Base::TypeVar { name, .. } => {
            if *actual == Base::Any {
                return None;
            }
            if let Some(previous) = substitutions.get(name) {
                if previous != actual {
                    return Some((name.clone(), previous.clone()));
                }
            } else {
                substitutions.insert(name.clone(), actual.clone());
            }
        }
        Base::ListOf(expected) | Base::SetOf(expected) => match actual {
            Base::ListOf(actual) | Base::SetOf(actual) => {
                return bind_type_variables(expected, actual, substitutions)
            }
            _ => {}
        },
        Base::DictOf(expected_key, expected_value) => {
            if let Base::DictOf(actual_key, actual_value) = actual {
                if let Some(conflict) = bind_type_variables(expected_key, actual_key, substitutions)
                {
                    return Some(conflict);
                }
                return bind_type_variables(expected_value, actual_value, substitutions);
            }
        }
        Base::TupleOf(expected) => {
            if let Base::TupleOf(actual) = actual {
                for (expected, actual) in expected.iter().zip(actual) {
                    if let Some(conflict) = bind_type_variables(expected, actual, substitutions) {
                        return Some(conflict);
                    }
                }
            }
        }
        Base::Tensor {
            element: expected, ..
        } => {
            if let Base::Tensor {
                element: actual, ..
            } = actual
            {
                return bind_type_variables(expected, actual, substitutions);
            }
        }
        Base::Option(expected) => match actual {
            Base::Option(actual) => return bind_type_variables(expected, actual, substitutions),
            Base::None => {}
            actual => return bind_type_variables(expected, actual, substitutions),
        },
        Base::Result(expected_ok, expected_error) => {
            if let Base::Result(actual_ok, actual_error) = actual {
                if let Some(conflict) = bind_type_variables(expected_ok, actual_ok, substitutions) {
                    return Some(conflict);
                }
                return bind_type_variables(expected_error, actual_error, substitutions);
            }
        }
        Base::Function {
            params: expected_params,
            ret: expected_ret,
            ..
        } => {
            if let Base::Function {
                params: actual_params,
                ret: actual_ret,
                ..
            } = actual
            {
                for (expected, actual) in expected_params.iter().zip(actual_params) {
                    if let Some(conflict) = bind_type_variables(expected, actual, substitutions) {
                        return Some(conflict);
                    }
                }
                return bind_type_variables(expected_ret, actual_ret, substitutions);
            }
        }
        Base::Union(types) => {
            if let Some(expected) = types
                .iter()
                .find(|expected| !actual.conflicts_with(expected))
            {
                return bind_type_variables(expected, actual, substitutions);
            }
        }
        _ => {}
    }
    None
}

fn instantiate_type(ty: &Base, substitutions: &BTreeMap<String, Base>) -> Base {
    match ty {
        Base::TypeVar { name, .. } => substitutions
            .get(name)
            .cloned()
            .unwrap_or_else(|| ty.clone()),
        Base::ListOf(item) => Base::ListOf(Box::new(instantiate_type(item, substitutions))),
        Base::DictOf(key, value) => Base::DictOf(
            Box::new(instantiate_type(key, substitutions)),
            Box::new(instantiate_type(value, substitutions)),
        ),
        Base::TupleOf(items) => Base::TupleOf(
            items
                .iter()
                .map(|item| instantiate_type(item, substitutions))
                .collect(),
        ),
        Base::SetOf(item) => Base::SetOf(Box::new(instantiate_type(item, substitutions))),
        Base::Tensor { element, rank } => Base::Tensor {
            element: Box::new(instantiate_type(element, substitutions)),
            rank: *rank,
        },
        Base::Option(item) => Base::Option(Box::new(instantiate_type(item, substitutions))),
        Base::Result(ok, error) => Base::Result(
            Box::new(instantiate_type(ok, substitutions)),
            Box::new(instantiate_type(error, substitutions)),
        ),
        Base::Union(items) => Base::union(
            items
                .iter()
                .map(|item| instantiate_type(item, substitutions)),
        ),
        Base::Function {
            params,
            ret,
            effects,
        } => Base::Function {
            params: params
                .iter()
                .map(|param| instantiate_type(param, substitutions))
                .collect(),
            ret: Box::new(instantiate_type(ret, substitutions)),
            effects: effects.clone(),
        },
        _ => ty.clone(),
    }
}

fn check_binary_operands(
    operator: BinOp,
    left: &Expr,
    right: &Expr,
    reg: &Registry,
    env: &TypeEnv,
    out: &mut Vec<Finding>,
) {
    let left_type = infer_expr(left, reg, env);
    let right_type = infer_expr(right, reg, env);
    match operator_match(reg, operator, &left_type, &right_type) {
        OperatorMatch::One(signature) => {
            if let Some(effects) = &signature.effects {
                check_required_effects(
                    left.span.merge(right.span),
                    &format!("operator{}", signature.op),
                    effects.iter().map(String::as_str),
                    env,
                    out,
                );
            }
            return;
        }
        OperatorMatch::Ambiguous => {
            out.push((
                left.span.merge(right.span),
                format!(
                    "ambiguous operator overload `{}` for `{}` and `{}`",
                    crate::interp::op_symbol(operator),
                    show(&left_type),
                    show(&right_type)
                ),
            ));
            return;
        }
        OperatorMatch::None => {}
    }

    let invalid = match operator {
        BinOp::BitOr | BinOp::BitXor | BinOp::BitAnd | BinOp::Shl | BinOp::Shr => {
            primitive(&left_type) && left_type.conflicts_with(&Base::Int)
                || primitive(&right_type) && right_type.conflicts_with(&Base::Int)
        }
        BinOp::Add => {
            primitive(&left_type)
                && primitive(&right_type)
                && !numeric_pair(&left_type, &right_type)
                && !matches!(
                    (&left_type, &right_type),
                    (Base::Str, Base::Str)
                        | (Base::List | Base::ListOf(_), Base::List | Base::ListOf(_))
                        | (
                            Base::Tuple | Base::TupleOf(_),
                            Base::Tuple | Base::TupleOf(_)
                        )
                )
        }
        BinOp::Sub | BinOp::Div | BinOp::FloorDiv | BinOp::Mod | BinOp::Pow => {
            primitive(&left_type)
                && primitive(&right_type)
                && !numeric_pair(&left_type, &right_type)
        }
        BinOp::Mul => {
            primitive(&left_type)
                && primitive(&right_type)
                && !numeric_pair(&left_type, &right_type)
                && !matches!(
                    (&left_type, &right_type),
                    (Base::Str | Base::List | Base::ListOf(_), Base::Int)
                        | (Base::Int, Base::Str | Base::List | Base::ListOf(_))
                )
        }
        _ => false,
    };
    if invalid {
        out.push((
            left.span.merge(right.span),
            format!(
                "operator `{operator:?}` is not defined for `{}` and `{}`",
                show(&left_type),
                show(&right_type)
            ),
        ));
    }
}

fn primitive(ty: &Base) -> bool {
    !matches!(
        ty,
        Base::Any
            | Base::Named(_)
            | Base::Trait(_)
            | Base::TraitList(_)
            | Base::TypeVar { .. }
            | Base::Function { .. }
    )
}

fn numeric_pair(left: &Base, right: &Base) -> bool {
    matches!(
        left,
        Base::Int | Base::Rational | Base::Float | Base::Tensor { .. }
    ) && matches!(
        right,
        Base::Int | Base::Rational | Base::Float | Base::Tensor { .. }
    )
}

fn show(base: &Base) -> String {
    base.display()
}

// ----------------------------------------------------------------------------
// Native-module signature checking (§5.32; release contract §W3)
//
// `math.<member>` calls are validated against the declarative registry in
// `native_registry.rs`: unknown members, wrong arity, rejected keywords,
// constants called as functions, and literal arguments outside the declared
// domain are all certain errors. The gate is conservative but scoped: checks
// require an unaliased `import math` and an unshadowed top-level name in the
// SAME module, and are suppressed only inside function bodies that locally
// rebind `math` (see `check_fn_body`) — never for the whole project.
// ----------------------------------------------------------------------------

/// Whether native `math.` checking applies to this module.
fn native_math_active(module: &Module) -> bool {
    native_module_active(module, "math")
}

fn native_lean_active(module: &Module) -> bool {
    native_module_active(module, "lean")
}

fn native_smt_active(module: &Module) -> bool {
    native_module_active(module, "smt")
}
fn native_cas_active(module: &Module) -> bool {
    native_module_active(module, "cas")
}

fn native_latex_active(module: &Module) -> bool {
    native_module_active(module, "latex")
}

fn native_python_active(module: &Module) -> bool {
    native_module_active(module, "python")
}

fn native_module_active(module: &Module, module_name: &str) -> bool {
    let mut imported = false;
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Import {
                module: path,
                names,
                alias,
                ..
            } => {
                if alias.as_deref() == Some(module_name) {
                    return false;
                }
                if let Some(names) = names {
                    for (name, alias) in names {
                        if alias.as_deref().unwrap_or(name) == module_name {
                            return false;
                        }
                    }
                }
                if path.len() == 1 && path[0] == module_name && names.is_none() && alias.is_none() {
                    imported = true;
                }
            }
            DeclKind::Def(f) if f.name == module_name => return false,
            DeclKind::Agent(a) if a.callable.name == module_name => return false,
            DeclKind::Circuit(c) if c.callable.name == module_name => return false,
            DeclKind::Struct(s) if s.name == module_name => return false,
            DeclKind::Enum(e) if e.name == module_name => return false,
            DeclKind::Trait(t) if t.name == module_name => return false,
            DeclKind::Model { name, .. } if name == module_name => return false,
            DeclKind::Stmt(stmt) if stmt_binds_name(stmt, module_name) => return false,
            _ => {}
        }
    }
    imported
}

fn fn_binds_name(f: &FnDef, name: &str) -> bool {
    f.name == name || f.params.iter().any(|p| p.name == name) || block_binds_name(&f.body, name)
}

fn block_binds_name(block: &Block, name: &str) -> bool {
    block.iter().any(|stmt| stmt_binds_name(stmt, name))
}

fn stmt_binds_name(stmt: &Stmt, name: &str) -> bool {
    match &stmt.kind {
        StmtKind::Assign { target, .. } => match target {
            AssignTarget::Name(target) => target == name,
            AssignTarget::Pattern(pattern) => pattern_binds_name(pattern, name),
            AssignTarget::Expr(_) => false,
        },
        StmtKind::If { arms, else_ } => {
            arms.iter().any(|(_, block)| block_binds_name(block, name))
                || else_
                    .as_ref()
                    .is_some_and(|block| block_binds_name(block, name))
        }
        StmtKind::While { body, .. } | StmtKind::LoopUntil { body, .. } => {
            block_binds_name(body, name)
        }
        StmtKind::For { pattern, body, .. } => {
            pattern_binds_name(pattern, name) || block_binds_name(body, name)
        }
        StmtKind::Match { arms, .. } => arms
            .iter()
            .any(|arm| pattern_binds_name(&arm.pattern, name) || block_binds_name(&arm.body, name)),
        StmtKind::With { head, body } => {
            let head_binds = match head {
                WithHead::Bind { name: path, .. } => path.first().map(String::as_str) == Some(name),
                WithHead::Expr { as_, .. } => as_.as_deref() == Some(name),
                WithHead::Policy(_) => false,
            };
            head_binds || block_binds_name(body, name)
        }
        StmtKind::Expect {
            head,
            body,
            excepts,
        } => {
            let head_binds = matches!(head, ExpectHead::Bind { name: bound, .. } if bound == name);
            head_binds
                || block_binds_name(body, name)
                || excepts.iter().any(|arm| {
                    arm.as_.as_deref() == Some(name) || block_binds_name(&arm.body, name)
                })
        }
        StmtKind::Def(f) => fn_binds_name(f, name),
        StmtKind::Directive { body, .. } => body
            .as_ref()
            .is_some_and(|block| block_binds_name(block, name)),
        _ => false,
    }
}

fn pattern_binds_name(pattern: &Pattern, name: &str) -> bool {
    match &pattern.kind {
        PatternKind::Bind(bound) => bound == name,
        PatternKind::Ctor { args, fields, .. } => {
            args.iter().any(|p| pattern_binds_name(p, name))
                || fields.iter().any(|(_, p)| pattern_binds_name(p, name))
        }
        PatternKind::Tuple(patterns) | PatternKind::Or(patterns) => {
            patterns.iter().any(|p| pattern_binds_name(p, name))
        }
        _ => false,
    }
}

/// The fix-it message for an unknown `math.` member.
fn unknown_math_member_message(attr: &str) -> String {
    if let Some(row) = crate::native_registry::equation_member(attr) {
        return format!(
            "`{attr}` is an equation-block operator — use it inside `equation:` items, not as `math.{attr}` (signature: `{}`)",
            row.signature()
        );
    }
    match crate::native_registry::suggest_math_member(attr) {
        Some(suggestion) => {
            format!("`math` has no member `{attr}` — did you mean `math.{suggestion}`?")
        }
        None => format!("`math` has no member `{attr}`"),
    }
}

/// Validate a call to a KNOWN `math.` member against its registry row.
fn check_native_math_call(
    span: sema_core::span::Span,
    attr: &str,
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    let Some(row) = crate::native_registry::math_member(attr) else {
        return;
    };
    check_native_registry_call(span, &format!("math.{attr}"), row, args, env, reg, out);
}

fn check_native_lean_call(
    span: sema_core::span::Span,
    attr: &str,
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    let Some(row) = crate::native_registry::lean_member(attr) else {
        return;
    };
    check_native_registry_call(span, &format!("lean.{attr}"), row, args, env, reg, out);
}

fn check_native_smt_call(
    span: sema_core::span::Span,
    attr: &str,
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    let Some(row) = crate::native_registry::smt_member(attr) else {
        return;
    };
    check_native_registry_call(span, &format!("smt.{attr}"), row, args, env, reg, out);
}
fn check_native_cas_call(
    span: sema_core::span::Span,
    attr: &str,
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    let Some(row) = crate::native_registry::cas_member(attr) else {
        return;
    };
    check_native_registry_call(span, &format!("cas.{attr}"), row, args, env, reg, out);
}

fn check_native_latex_call(
    span: sema_core::span::Span,
    attr: &str,
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    let Some(row) = crate::native_registry::latex_member(attr) else {
        return;
    };
    check_native_registry_call(span, &format!("latex.{attr}"), row, args, env, reg, out);
}

fn check_native_python_call(
    span: sema_core::span::Span,
    attr: &str,
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    let Some(row) = crate::native_registry::python_member(attr) else {
        return;
    };
    check_native_registry_call(span, &format!("python.{attr}"), row, args, env, reg, out);
}

fn check_native_registry_call(
    span: sema_core::span::Span,
    qualified: &str,
    row: &crate::native_registry::NativeSignature,
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    use crate::native_registry as registry;
    if row.kind == registry::MemberKind::Constant {
        out.push((
            span,
            format!("`{qualified}` is a constant, not a function — drop the call parentheses"),
        ));
        return;
    }
    check_required_effects(span, qualified, row.effects.iter().copied(), env, out);
    if !row.accepts_positional(args.args.len()) {
        out.push((
            span,
            format!(
                "`{qualified}` expects {}, got {} — signature: `{}`",
                row.arity_phrase(),
                args.args.len(),
                row.signature()
            ),
        ));
    }
    for (keyword, argument) in &args.kwargs {
        if !row.accepts_keyword(keyword) {
            let message = match row.keywords {
                registry::KeywordPolicy::Rejected => {
                    format!("`{qualified}` does not accept keyword arguments")
                }
                registry::KeywordPolicy::Only(allowed) => format!(
                    "`{qualified}` accepts only the `{}` keyword, got `{keyword}`",
                    allowed.join("`/`")
                ),
                registry::KeywordPolicy::Any => unreachable!("any keyword is accepted"),
            };
            out.push((argument.span, message));
        }
    }
    for (index, argument) in args.args.iter().enumerate() {
        let actual = infer_expr(argument, reg, env);
        if literal_outside_domain(row.param_domain(index), &actual) {
            out.push((
                argument.span,
                format!(
                    "argument {} of `{qualified}` expects {}, got `{}`",
                    index + 1,
                    domain_expectation(row.param_domain(index)),
                    show(&actual)
                ),
            ));
        }
    }
}

/// Whether a literal of evident base type cannot inhabit the declared domain.
/// Sound: `Any` (unknown) never conflicts, and coercing domains accept what
/// the runtime coerces.
fn literal_outside_domain(domain: crate::native_registry::ArgDomain, base: &Base) -> bool {
    use crate::native_registry::ArgDomain;
    if matches!(
        base,
        Base::Any | Base::Named(_) | Base::Trait(_) | Base::TraitList(_) | Base::TypeVar { .. }
    ) {
        return false;
    }
    if let Base::Union(types) = base {
        return types.iter().any(|ty| literal_outside_domain(domain, ty));
    }
    match domain {
        ArgDomain::Number => !matches!(base, Base::Int | Base::Rational | Base::Float),
        ArgDomain::NumberOrTensor => !matches!(
            base,
            Base::Int | Base::Rational | Base::Float | Base::Tensor { .. }
        ),
        ArgDomain::Roundable => !matches!(
            base,
            Base::Int
                | Base::Rational
                | Base::Float
                | Base::Str
                | Base::List
                | Base::ListOf(_)
                | Base::Tuple
                | Base::TupleOf(_)
                | Base::Tensor { .. }
        ),
        ArgDomain::Int => !matches!(base, Base::Int | Base::Rational),
        ArgDomain::TensorLike => !matches!(
            base,
            Base::Int
                | Base::Rational
                | Base::Float
                | Base::List
                | Base::ListOf(_)
                | Base::Tuple
                | Base::TupleOf(_)
                | Base::Tensor { .. }
        ),
        ArgDomain::Shape => !matches!(
            base,
            Base::Int
                | Base::Rational
                | Base::List
                | Base::ListOf(_)
                | Base::Tuple
                | Base::TupleOf(_)
        ),
        ArgDomain::NumericIterable => !matches!(
            base,
            Base::List | Base::ListOf(_) | Base::Tuple | Base::TupleOf(_) | Base::Tensor { .. }
        ),
        ArgDomain::ComplexNumericIterable => !matches!(
            base,
            Base::List | Base::ListOf(_) | Base::Tuple | Base::TupleOf(_) | Base::Tensor { .. }
        ),
        ArgDomain::ExactIntIterable => !matches!(
            base,
            Base::List | Base::ListOf(_) | Base::Tuple | Base::TupleOf(_)
        ),
        ArgDomain::FiniteSet => !matches!(base, Base::FiniteSet | Base::SetOf(_)),
        ArgDomain::FiniteSetFamily => !matches!(
            base,
            Base::List
                | Base::ListOf(_)
                | Base::Tuple
                | Base::TupleOf(_)
                | Base::FiniteSet
                | Base::SetOf(_)
        ),
        ArgDomain::TruthOrBool => !matches!(base, Base::Bool),
        ArgDomain::DenseRealMatrix | ArgDomain::DenseMatrix => {
            !matches!(base, Base::List | Base::ListOf(_) | Base::Tensor { .. })
        }
        ArgDomain::SparseMatrix => true,
        ArgDomain::Text => false,
        ArgDomain::StrictText => !matches!(base, Base::Str),
        ArgDomain::List => !matches!(base, Base::List | Base::ListOf(_)),
        ArgDomain::Callable => !matches!(base, Base::Function { .. }),
        ArgDomain::Any => false,
    }
}

/// Human wording for a domain in argument-mismatch messages.
fn domain_expectation(domain: crate::native_registry::ArgDomain) -> &'static str {
    use crate::native_registry::ArgDomain;
    match domain {
        ArgDomain::Number => "a number",
        ArgDomain::NumberOrTensor => "a number or tensor",
        ArgDomain::Roundable => "a finite number, symbolic expression, or numeric container",
        ArgDomain::Int => "`int`",
        ArgDomain::TensorLike => "a tensor, numeric list, or number",
        ArgDomain::Shape => "an exact int or list of ints",
        ArgDomain::NumericIterable => "an iterable of numbers",
        ArgDomain::ComplexNumericIterable => "an iterable of real or complex numbers",
        ArgDomain::ExactIntIterable => "a list or tuple of exact integers",
        ArgDomain::Text => "`str`",
        ArgDomain::StrictText => "`str`",
        ArgDomain::List => "`list`",
        ArgDomain::Callable => "a callable",
        ArgDomain::FiniteSet => "`FiniteSet`",
        ArgDomain::FiniteSetFamily => "an iterable of `FiniteSet` values",
        ArgDomain::TruthOrBool => "`bool` or `Truth`",
        ArgDomain::DenseRealMatrix => "a finite nonempty rank-2 dense-real matrix",
        ArgDomain::DenseMatrix => "a finite nonempty rank-2 dense real or complex matrix",
        ArgDomain::SparseMatrix => "a sparse matrix built by `sparse(...)`",
        ArgDomain::Any => "any value",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages(source: &str) -> Vec<String> {
        let module = sema_core::parser::parse(source).unwrap();
        check(&[&module])
            .into_iter()
            .flatten()
            .map(|(_, message)| message)
            .collect()
    }

    #[test]
    fn scoped_filesystem_effects_use_segment_containment() {
        assert!(messages(
            "def child() -> None !{fs.read(\".\")}:\n    pass\n\ndef main() -> None !{fs.read(\"**\")}:\n    child()\n"
        )
        .is_empty());
        let findings = messages(
            "def child() -> None !{fs.read(\"data-adjacent/value.txt\")}:\n    pass\n\ndef main() -> None !{fs.read(\"data/**\")}:\n    child()\n"
        );
        assert!(findings
            .iter()
            .any(|message| message.contains("requires undeclared effect")));
    }

    #[test]
    fn declared_function_shadows_constructor_like_builtin() {
        assert!(messages(
            "import math\n\ndef signal() -> Tensor !{}:\n    return tensor([1.0, 2.0])\n\ndef main() -> any !{}:\n    values = signal()\n    return math.exp(values)\n"
        )
        .is_empty());
    }

    #[test]
    fn user_operator_signatures_drive_return_types_and_effects() {
        let valid = "struct Book:\n    title: str\n\nstruct Paper:\n    title: str\n\noperator +(book: Book, paper: Paper) -> Book !{model.invoke}:\n    return book\n\ndef merge(book: Book, paper: Paper) -> Book !{model.invoke}:\n    return book + paper\n";
        assert!(messages(valid).is_empty(), "{:?}", messages(valid));

        let findings = messages(
            "struct Book:\n    title: str\n\nstruct Paper:\n    title: str\n\noperator +(book: Book, paper: Paper) -> Book !{model.invoke}:\n    return book\n\ndef merge(book: Book, paper: Paper) -> Book !{}:\n    return book + paper\n",
        );
        assert!(
            findings.iter().any(|message| {
                message.contains("call to `operator+` requires undeclared effect(s) `model.invoke`")
            }),
            "{findings:?}"
        );

        let simulated = "struct Book:\n    title: str\n\nstruct Paper:\n    title: str\n\nsimulate operator +(book: Book, paper: Paper) -> Book !{model.invoke} by library_editor:\n    sem \"merge the paper into the book\"\n    require true\n\ndef write_book(path: str, book: Book) -> None !{fs.write}:\n    return None\n\ndef integrate(book: Book, paper: Paper) -> Book !{model.invoke, fs.write}:\n    result = book\n    if true:\n        result = book + paper\n    write_book(\"book.json\", result)\n    return result\n";
        assert!(messages(simulated).is_empty(), "{:?}", messages(simulated));
    }

    #[test]
    fn sequence_repeat_and_tensor_scalar_arithmetic_preserve_container_types() {
        assert!(messages(
            "def normalize(values: list[f64]) -> Tensor !{}:\n    result = tensor(values)\n    return result / 2.0\n\ndef main(size: int) -> Tensor !{}:\n    values = [0.0] * size\n    return normalize(values)\n"
        )
        .is_empty());
    }

    #[test]
    fn tensor_to_concrete_list_annotations_follow_runtime_materialization() {
        assert!(messages(
            "def consume(values: list[f64]) -> list[f64] !{}:\n    return values\n\ndef produce() -> list[f64] !{}:\n    values = tensor([1.0, 2.0])\n    return consume(values)\n"
        )
        .is_empty());
        let source = "def bad() -> list[f64] !{}:\n    return tensor([[1.0]])\n";
        assert!(
            messages(source)
                .iter()
                .any(|message| message.contains("function's return type is `list[float]`")),
            "{source}"
        );
    }

    #[test]
    fn rational_constructor_and_annotations_are_checked() {
        assert!(messages("def f() -> QQ !{}:\n    a = QQ(0.1)\n    return QQ(1, 2)\n").is_empty());

        let constructor_messages = messages(
            "def bad() -> QQ !{}:\n    x = QQ()\n    y = Rational(1.0, 2)\n    z = rational(\"1/2\")\n    return \"not rational\"\n",
        );
        assert!(constructor_messages
            .iter()
            .any(|message| message.contains("one numeric value or two")));
        assert!(constructor_messages
            .iter()
            .any(|message| message.contains("expects `int`, got `float`")));
        assert!(constructor_messages
            .iter()
            .any(|message| message.contains("expects a numeric value, got `str`")));
        assert!(constructor_messages
            .iter()
            .any(|message| message.contains("return type is `rational`")));

        let annotation_messages = messages(
            "def identity(value: QQ) -> QQ !{}:\n    return value\n\ndef wrong() -> QQ !{}:\n    return 0.5\n\ndef main() -> QQ !{}:\n    return identity(0.5)\n",
        );
        assert!(annotation_messages.iter().any(|message| {
            message.contains("argument 1 of `identity` expects `rational`, got `float`")
        }));
        assert!(annotation_messages.iter().any(|message| {
            message.contains("returns `float` but the function's return type is `rational`")
        }));
        assert!(messages(
            "def identity(value: QQ) -> QQ !{}:\n    return value\n\ndef main() -> QQ !{}:\n    return identity(1)\n"
        )
        .is_empty());
    }

    #[test]
    fn expect_bind_unwraps_result_success_type() {
        assert!(messages(
            "def load() -> Result[list[int], ContractViolation] !{}:\n    return Ok([1, 2])\n\ndef consume(values: list[int]) -> int !{}:\n    return len(values)\n\ndef main() -> int !{}:\n    expect values = load():\n        return consume(values)\n    except ContractViolation as error:\n        return 0\n"
        )
        .is_empty());
    }

    #[test]
    fn keyword_arguments_are_resolved_by_name_and_type() {
        let prefix = "def identity(value: QQ) -> QQ !{}:\n    return value\n\n";
        let findings = messages(&format!(
            "{prefix}def main() -> any !{{}}:\n    a = identity(value=0.5)\n    b = identity(typo=QQ(1, 2))\n    c = identity(QQ(1, 2), value=QQ(1, 3))\n    return identity(value=QQ(1, 2), value=QQ(1, 3))\n"
        ));
        for expected in [
            "argument `value` of `identity` expects `rational`, got `float`",
            "`identity` has no keyword parameter `typo`",
            "`identity` got multiple values for argument `value`",
            "`identity` received keyword `value` more than once",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn modular_domain_constructors_are_checked_from_registry_metadata() {
        assert!(
            messages("def main() -> any !{}:\n    return [modint(1, 7), Modular(-3, 7)]\n")
                .is_empty()
        );

        let findings = messages(
            "def main() -> any !{}:\n    a = modint(1)\n    b = Modular(1, 7, 9)\n    c = modint(1, modulus=7)\n    d = Modular(value=1, modulus=7)\n    return Modular(\"1\", 7)\n",
        );
        for expected in [
            "`modint` expects exactly two arguments, got 1 — signature: `modint(value, modulus) -> modint`",
            "`Modular` expects exactly two arguments, got 3 — signature: `Modular(value, modulus) -> modint`",
            "`modint` does not accept keyword arguments",
            "`Modular` does not accept keyword arguments",
            "argument 1 of `Modular` expects `int`, got `str`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn unit_metadata_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "def main() -> any !{}:\n    return [dimension(\"m\"), dimension_check(\"J\", \"N*m\"), unit_prefix(\"k\"), physical_constant(\"c\")]\n"
        )
        .is_empty());

        let findings = messages(
            "def main() -> any !{}:\n    a = base_units(1)\n    b = dimension_check(\"m\")\n    c = unit_prefix(1)\n    d = physical_constant(1)\n    return simplify_unit(value=\"m\")\n",
        );
        for expected in [
            "`base_units` expects no arguments, got 1",
            "`dimension_check` expects exactly two arguments, got 1",
            "argument 1 of `unit_prefix` expects `str`, got `int`",
            "argument 1 of `physical_constant` expects `str`, got `int`",
            "`simplify_unit` does not accept keyword arguments",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn native_math_calls_are_checked_against_the_registry() {
        let findings = messages(
            "import math\n\ndef main() -> any !{}:\n    a = math.tna(1.0)\n    b = math.atan2(1.0)\n    c = math.sqrt(4.0, precision=8)\n    d = math.pi()\n    e = math.factorial(\"five\")\n    return a\n",
        );
        for expected in [
            "`math` has no member `tna` — did you mean `math.tan`?",
            "`math.atan2` expects exactly two arguments, got 1 — signature: `math.atan2(y, x) -> float | Tensor`",
            "`math.sqrt` does not accept keyword arguments",
            "`math.pi` is a constant, not a function",
            "argument 1 of `math.factorial` expects `int`, got `str`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn native_math_checking_is_conservative() {
        // No `import math` -> the member checks stay silent.
        assert!(messages("def main() -> any !{}:\n    return math.tna(1.0)\n").is_empty());
        // A rebound `math` local suppresses checks in that function only.
        assert!(messages(
            "import math\n\ndef main() -> any !{}:\n    math = 3\n    return math.tna(1.0)\n"
        )
        .is_empty());
        // ... while a sibling function in the same module keeps its checks.
        let sibling = messages(
            "import math\n\ndef rebinding() -> any !{}:\n    math = 3\n    return math\n\ndef main() -> any !{}:\n    return math.tna(1.0)\n",
        );
        assert!(
            sibling
                .iter()
                .any(|m| m.contains("`math` has no member `tna`")),
            "{sibling:?}"
        );
        // Valid calls, constant reads, and variadic/optional arities pass.
        assert!(messages(
            "import math\n\ndef main() -> any !{}:\n    a = math.sqrt(2.0)\n    b = math.atan2(1.0, 2.0)\n    c = math.log(8.0, 2.0)\n    d = math.gcd(12, 18, 30)\n    e = math.perm(5)\n    f = math.sum([1, 2], start=3)\n    g = math.pi\n    return math.mean([1.0, g, a, b, c, d, e, f])\n"
        )
        .is_empty());
        // Equation-only operators get a targeted fix-it.
        let equation =
            messages("import math\n\ndef main() -> any !{}:\n    return math.jacobian([1.0])\n");
        assert!(
            equation
                .iter()
                .any(|message| message.contains("equation-block operator")),
            "{equation:?}"
        );
    }

    #[test]
    fn native_lean_calls_are_checked_against_the_registry() {
        assert!(messages(
            "import lean\n\ndef main() -> any !{proc.run}:\n    return lean.check(\"theorem t : True := True.intro\")\n"
        )
        .is_empty());
        assert!(messages(
            "import lean\n\ndef main(value: any) -> bool !{}:\n    return lean.is_verified(value)\n"
        )
        .is_empty());
        let findings = messages(
            "import lean\n\ndef main() -> any !{proc.run}:\n    a = lean.chek(\"x\")\n    b = lean.check()\n    c = lean.check(1)\n    return a\n",
        );
        for expected in [
            "`lean` has no member `chek`",
            "`lean.check` expects exactly one argument, got 0",
            "argument 1 of `lean.check` expects `str`, got `int`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
        assert!(messages("def main() -> any !{}:\n    return lean.check(\"x\")\n").is_empty());
        assert!(messages(
            "import lean\n\ndef main(lean: any) -> any !{}:\n    return lean.check(\"x\")\n"
        )
        .is_empty());
    }

    #[test]
    fn native_smt_calls_are_checked_against_the_registry() {
        assert!(messages(
            "import smt\n\ndef main() -> any !{proc.run}:\n    external = smt.check(\"x < 2\", \"QF_LIA\")\n    proof = smt.prove(\"x = x\", \"QF_LIA\")\n    return smt.verify(\"x = x\", proof.proof_object)\n"
        )
        .is_empty());
        let findings = messages(
            "import smt\n\ndef main() -> any !{}:\n    a = smt.prove(1, \"QF_LIA\")\n    b = smt.solve(\"x < 2\")\n    c = smt.check(1, \"QF_LIA\")\n    d = smt.check(\"x < 2\", \"QF_LIA\")\n    e = smt.verify(\"x = x\")\n    return a\n",
        );
        for expected in [
            "argument 1 of `smt.prove` expects `str`, got `int`",
            "`smt.solve` expects exactly two arguments, got 1",
            "argument 1 of `smt.check` expects `str`, got `int`",
            "call to `smt.check` requires undeclared effect(s) `proc.run`",
            "`smt.verify` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
        assert!(messages(
            "import smt\n\ndef main(smt: any) -> any !{}:\n    return smt.check(\"x\", \"QF_LIA\")\n"
        )
        .is_empty());
    }

    #[test]
    fn native_latex_calls_are_checked_against_the_registry() {
        assert!(messages(
            "import latex\n\ndef main() -> any !{}:\n    block = latex.render(\"\\\\frac{1}{2}\")\n    return block + latex.of(42)\n"
        )
        .is_empty());
        let findings = messages(
            "import latex\n\ndef main() -> any !{}:\n    a = latex.rendr(\"x\")\n    b = latex.render()\n    c = latex.render(1)\n    d = latex.render(\"x\", pretty=true)\n    e = latex.of()\n    return a\n",
        );
        for expected in [
            "`latex` has no member `rendr`",
            "`latex.render` expects exactly one argument, got 0",
            "argument 1 of `latex.render` expects `str`, got `int`",
            "`latex.render` does not accept keyword arguments",
            "`latex.of` expects exactly one argument, got 0",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
        assert!(messages("def main() -> any !{}:\n    return latex.render(\"x\")\n").is_empty());
        assert!(messages(
            "import latex\n\ndef main(latex: any) -> any !{}:\n    return latex.render(\"x\")\n"
        )
        .is_empty());
    }

    #[test]
    fn native_python_calls_are_checked_against_the_registry() {
        assert!(messages(
            "import python\n\ndef main() -> any !{ffi.call}:\n    return python.call(\"builtins\", \"dict\", [], alpha=1, beta=\"two\")\n"
        )
        .is_empty());

        let findings = messages(
            "import python\n\ndef main() -> any !{ffi.call}:\n    a = python.missing(1)\n    b = python.import()\n    c = python.import(\"builtins\", other=1)\n    d = python.call(\"builtins\", \"len\", 7)\n    return a\n",
        );
        for expected in [
            "`python` has no member `missing`",
            "`python.import` expects exactly one argument, got 0",
            "`python.import` does not accept keyword arguments",
            "argument 3 of `python.call` expects `list`, got `int`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn native_python_checking_is_conservative_when_unimported_or_shadowed() {
        assert!(messages("def main() -> any !{}:\n    return python.missing(1)\n").is_empty());
        assert!(messages(
            "import python\n\ndef main(python: any) -> any !{}:\n    return python.missing(1)\n"
        )
        .is_empty());
        assert!(messages(
            "import python\n\ndef main() -> any !{}:\n    python = 3\n    return python.missing(1)\n"
        )
        .is_empty());

        let sibling = messages(
            "import python\n\ndef rebound(python: any) -> any !{}:\n    return python.missing(1)\n\ndef main() -> any !{}:\n    return python.missing(1)\n",
        );
        assert!(
            sibling
                .iter()
                .any(|message| message.contains("`python` has no member `missing`")),
            "{sibling:?}"
        );
    }

    #[test]
    fn equation_ode_calls_are_checked_from_registry_metadata() {
        let valid = "equation rhs(t, y) -> any:\n    return [0 - y[0]]\n\nequation rhs_parameterized(t, y, rate) -> any:\n    return [rate * y[0]]\n\nequation solve() -> any:\n    a := ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [], \"rk45\")\n    return ode(rhs_parameterized, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [-1.0], \"rk45\")\n";
        assert!(messages(valid).is_empty());

        let findings = messages(
            "equation bad() -> any:\n    a := ode(3, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [], \"rk45\")\n    b := ode(rhs, 0.0, [true], 1.0, 1e-9, 1e-12, true, [], \"rk45\")\n    c := ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [true], \"rk45\")\n    d := ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [], 45)\n    return ode(rhs, 0.0)\n",
        );
        for expected in [
            "argument 1 of `ode` expects callable, got `int`",
            "argument 3 of `ode` expects iterable[number], got `list`",
            "argument 7 of `ode` expects int, got `bool`",
            "argument 8 of `ode` expects iterable[number], got `list`",
            "argument 9 of `ode` expects str, got `int`",
            "`ode` expects exactly 9 arguments, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_dae_and_pde_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation residual(t, y, ydot) -> any:\n    return [ydot[0] + y[0]]\n\nequation good() -> any:\n    return (dae(residual, 0.0, [1.0], [-1.0], 1.0, 0.00001, 0.00000001, 10000, [], \"backward_euler\"), poisson([2.0], 0.0, 1.0, 0.0, 0.0), heat_equation([0.0, 1.0, 0.0], 0.1, 0.5, 0.01, 2, 0.0, 0.0), wave_equation([0.0, 1.0, 0.0], [0.0, 0.0, 0.0], 1.0, 0.5, 0.01, 2, 0.0, 0.0))\n"
        )
        .is_empty());
        let findings = messages(
            "equation residual(t, y, ydot) -> any:\n    return [ydot[0] + y[0]]\n\nequation bad() -> any:\n    a := dae(1, 0.0, [1.0], [-1.0], 1.0, 0.00001, 0.00000001, 10000, [], \"backward_euler\")\n    b := dae(residual, 0.0, [1.0], false, 1.0, 0.00001, 0.00000001, 10000, [], \"backward_euler\")\n    c := dae(residual, 0.0, [1.0], [-1.0], 1.0, 0.00001, 0.00000001, false, [], 1)\n    d := poisson(false, 0.0, 1.0, 0.0, 0.0)\n    e := heat_equation([0.0, 1.0, 0.0], 0.1, 0.5, 0.01, false, 0.0, 0.0)\n    f := wave_equation([0.0, 1.0, 0.0], false, 1.0, 0.5, 0.01, 2, 0.0, 0.0)\n    return poisson([1.0])\n",
        );
        for expected in [
            "argument 1 of `dae` expects callable, got `int`",
            "argument 4 of `dae` expects iterable[number], got `bool`",
            "argument 8 of `dae` expects int, got `bool`",
            "argument 10 of `dae` expects str, got `int`",
            "argument 1 of `poisson` expects iterable[number], got `bool`",
            "argument 5 of `heat_equation` expects int, got `bool`",
            "argument 2 of `wave_equation` expects iterable[number], got `bool`",
            "`poisson` expects exactly 5 arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_geometry_and_topology_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation scalar_field(point) -> any:\n    return point[0]^2\n\nequation vector_field(point) -> any:\n    return [point[0], point[1], point[2]]\n\nequation good() -> any:\n    return (distance([0.0, 0.0], [3.0, 4.0]), field.gradient(scalar_field, [1.0], 0.0001), curl(vector_field, [1.0, 2.0, 3.0], 0.0001), volume([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]), sphere.distance([1.0, 0.0], [0.0, 1.0], 1.0), betti_numbers([[0, 1], [1, 2], [0, 2]]), simplicial_topology([[0, 1, 2]]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation scalar_field(point) -> any:\n    return point[0]^2\n\nequation bad() -> any:\n    a := distance(1, [1.0])\n    b := geodesic([1.0, 0.0], [0.0, 1.0], 1.0, false)\n    c := coordinate_transform(false, [1.0], [0.0])\n    d := field.gradient(1, [1.0], 0.0001)\n    e := curl(scalar_field, [1.0, 2.0, 3.0], [])\n    f := volume(false)\n    g := sphere.distance([1.0, 0.0], [0.0, 1.0], false)\n    h := betti_numbers(false)\n    return distance([1.0])\n",
        );
        for expected in [
            "argument 1 of `distance` expects iterable[number], got `int`",
            "argument 4 of `geodesic` expects int, got `bool`",
            "argument 1 of `coordinate_transform` expects Matrix[float], got `bool`",
            "argument 1 of `field.gradient` expects callable, got `int`",
            "argument 3 of `curl` expects number, got `list`",
            "argument 1 of `volume` expects Matrix[float], got `bool`",
            "argument 3 of `sphere.distance` expects number, got `bool`",
            "argument 1 of `betti_numbers` expects list, got `bool`",
            "`distance` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_discrete_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation update(state) -> any:\n    return [state[0] + 1.0]\n\nequation good() -> any:\n    return (finite_difference([1, 4, 9], 1), recurrence([0, 1], [1, 1], 8), combinations([1, 2, 3], 2), shortest_path([[0.0, 1.0], [0.0, 0.0]], 0, 1), graph_laplacian([[0.0, 1.0], [1.0, 0.0]]), orbit(update, [0.0], 2))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := finite_difference(false, 1)\n    b := combinations([1, 2], false)\n    c := shortest_path(false, 0, 1)\n    d := max_flow([[0.0]], false, 0)\n    e := orbit(1, [0.0], 1)\n    f := graph_laplacian(false)\n    return recurrence([0], [1])\n",
        );
        for expected in [
            "argument 1 of `finite_difference` expects list[int] | tuple[int], got `bool`",
            "argument 2 of `combinations` expects int, got `bool`",
            "argument 1 of `shortest_path` expects Matrix[float], got `bool`",
            "argument 2 of `max_flow` expects int, got `bool`",
            "argument 1 of `orbit` expects callable, got `int`",
            "argument 1 of `graph_laplacian` expects Matrix[float], got `bool`",
            "`recurrence` expects exactly 3 arguments, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_constraint_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (csp([[0, 1]], [], 4), solve_constraints([[0, 1]], [], 4), sat([[0, 1]], []))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := csp(false, [], 4)\n    b := solve_constraints([], false, 4)\n    c := csp([], [], false)\n    d := sat([], false)\n    return sat([])\n",
        );
        for expected in [
            "argument 1 of `csp` expects list, got `bool`",
            "argument 2 of `solve_constraints` expects list, got `bool`",
            "argument 3 of `csp` expects int, got `bool`",
            "argument 2 of `sat` expects list, got `bool`",
            "`sat` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_category_type_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    category := [2, [0, 1, 0], [0, 1, 1], [0, 1], [[0, -1, -1], [-1, 1, 2], [2, -1, -1]]]\n    return (category_validate(category), category_compose(category, 1, 2), category_hom(category, 0, 1), category_isomorphisms(category), functor_validate(category, category, [0, 1], [0, 1, 2]), natural_transformation_validate(category, category, [0, 1], [0, 1, 2], [0, 1], [0, 1, 2], [0, 1]), stlc_type([\"lam\", \"Nat\", [\"var\", 0]], []), stlc_check([\"nat\", 1], [], \"Nat\"), stlc_normalize([\"nat\", 1], 0), stlc_definitional_equal([\"nat\", 1], [\"nat\", 1], 0))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := category_validate(false)\n    b := category_compose([], false, 0)\n    c := functor_validate([], [], false, [])\n    d := stlc_type(false, [])\n    e := stlc_check([], false, \"Nat\")\n    f := stlc_normalize([], false)\n    return stlc_definitional_equal([], [])\n",
        );
        for expected in [
            "argument 1 of `category_validate` expects list, got `bool`",
            "argument 2 of `category_compose` expects int, got `bool`",
            "argument 3 of `functor_validate` expects list[int] | tuple[int], got `bool`",
            "argument 1 of `stlc_type` expects list, got `bool`",
            "argument 2 of `stlc_check` expects list, got `bool`",
            "argument 2 of `stlc_normalize` expects int, got `bool`",
            "`stlc_definitional_equal` expects exactly 3 arguments, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_lp_calls_are_checked_from_registry_metadata() {
        let valid = "equation solve() -> any:\n    return linear_program([3.0, 2.0], [[1.0, 1.0]], [4.0])\n";
        assert!(messages(valid).is_empty());

        let findings = messages(
            "equation bad() -> any:\n    a := linear_program([true], [[1.0]], [1.0])\n    b := lp([1.0], [[1.0]], \"bad\")\n    c := lp([1.0], [[1.0]], [1.0], false)\n    return linear_program([1.0])\n",
        );
        for expected in [
            "argument 1 of `linear_program` expects iterable[number], got `list`",
            "argument 3 of `lp` expects iterable[number], got `str`",
            "argument 4 of `lp` expects int, got `bool`",
            "`linear_program` expects 3 to 4 arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_qp_nlp_mip_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation objective(point) -> any:\n    return point[0]^2\n\nequation good() -> any:\n    return (quadratic_program([[2]], [-4], [[1]], [3]), qp([[2]], [-4], [[1]], [3]), nonlinear_program(objective, [0], [-2], [2], 100, 0.000001, \"projected_gradient_fd\"), nlp(objective, [0], [-2], [2], 100, 0.000001, \"projected_gradient_fd\"), mixed_integer_program([1], [[1]], [2.5], [0]), mip([1], [[1]], [2.5], [0]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := quadratic_program([[2]], false, [[1]], [3])\n    b := qp([[2]], [-4], [[1]], false)\n    c := qp([[2]], [-4], [[1]], [3], false)\n    d := nonlinear_program(1, [0], [-2], [2], 100, 0.000001, \"projected_gradient_fd\")\n    e := nlp(1, [false], [-2], [2], 100, 0.000001, \"projected_gradient_fd\")\n    f := nlp(1, [0], [-2], false, 100, 0.000001, \"projected_gradient_fd\")\n    g := nlp(1, [0], [-2], [2], false, [], 1)\n    h := mixed_integer_program(false, [[1]], [2.5], [0])\n    i := mip([1], [[1]], [2.5], [false])\n    j := mip([1], [[1]], [2.5], [0], false)\n    return quadratic_program([[2]])\n",
        );
        for expected in [
            "argument 2 of `quadratic_program` expects iterable[number], got `bool`",
            "argument 4 of `qp` expects iterable[number], got `bool`",
            "argument 5 of `qp` expects int, got `bool`",
            "argument 1 of `nonlinear_program` expects callable, got `int`",
            "argument 2 of `nlp` expects iterable[number], got `list`",
            "argument 4 of `nlp` expects iterable[number], got `bool`",
            "argument 5 of `nlp` expects int, got `bool`",
            "argument 6 of `nlp` expects number, got `list`",
            "argument 7 of `nlp` expects str, got `int`",
            "argument 1 of `mixed_integer_program` expects iterable[number], got `bool`",
            "argument 4 of `mip` expects list[int] | tuple[int], got `list`",
            "argument 5 of `mip` expects int, got `bool`",
            "`quadratic_program` expects 4 to 5 arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_linalg_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good(x: any, a: any, b: any) -> any:\n    return (svd([[-x, 1 / 2], [a + b, 2.0]]), rank([[1e-12]]), det([[-1.0]]), pinv([[1.0]]), cond([[2.0]]), lstsq([[1.0]], [b]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := svd([])\n    b := rank([1.0, 2.0])\n    c := inv([[true]])\n    d := qr([[1.0], [2.0, 3.0]])\n    e := pinv([[true]])\n    f := cond([1.0])\n    g := lstsq([[1.0]], true)\n    return svd([[1.0]], [[2.0]])\n",
        );
        for expected in [
            "argument 1 of `svd` expects Matrix[float | complex], got `list`",
            "argument 1 of `rank` expects Matrix[float | complex], got `list`",
            "argument 1 of `inv` expects Matrix[float | complex], got `list`",
            "argument 1 of `qr` expects Matrix[float | complex], got `list`",
            "argument 1 of `pinv` expects Matrix[float | complex], got `list`",
            "argument 1 of `cond` expects Matrix[float | complex], got `list`",
            "argument 2 of `lstsq` expects iterable[number | complex], got `bool`",
            "`svd` expects exactly one argument, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_complex_decompositions_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good(a: any, b: any) -> any:\n    return (det(a), trace(a), inv(a), qr(a), lu(a), cholesky(a), svd(a), eigh(a), rank(a), pinv(a), cond(a), lstsq(a, b), matrix_exp(a), matrix_sqrt(a), matrix_log(a))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := lu([1.0])\n    b := cholesky(true)\n    c := eigh([[1.0]], [[2.0]])\n    d := matrix_exp(\"bad\")\n    e := matrix_sqrt([])\n    return matrix_log([[true]])\n",
        );
        for expected in [
            "argument 1 of `lu` expects Matrix[float | complex], got `list`",
            "argument 1 of `cholesky` expects Matrix[float | complex], got `bool`",
            "`eigh` expects exactly one argument, got 2",
            "argument 1 of `matrix_exp` expects Matrix[float | complex], got `str`",
            "argument 1 of `matrix_sqrt` expects Matrix[float | complex], got `list`",
            "argument 1 of `matrix_log` expects Matrix[float | complex], got `list`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_sparse_and_complex_linalg_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good(a: any, x: any) -> any:\n    s := sparse(2, 2, [0, 1], [0, 1], [1.0, 2.0])\n    return (sparse.matmul(s, x), sparse.solve(s, [1.0, 2.0]), matmul(a, [[1.0]]), matvec([[1.0]], x))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := sparse(2, 2, [0], [0])\n    b := sparse(true, 2, [0], [0], [1.0])\n    c := sparse.matmul([[1.0]], [1.0])\n    d := sparse.solve(sparse(1, 1, [0], [0], [2.0]))\n    e := matmul([[1.0]])\n    return matvec([1.0], [[true]], 3)\n",
        );
        for expected in [
            "`sparse` expects exactly 5 arguments, got 4",
            "argument 1 of `sparse` expects int, got `bool`",
            "argument 1 of `sparse.matmul` expects SparseMatrix, got `list`",
            "`sparse.solve` expects exactly two arguments, got 1",
            "`matmul` expects exactly two arguments, got 1",
            "`matvec` expects exactly two arguments, got 3",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_number_theory_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (next_prime(100), prev_prime(100), totient(36), divisors(36), divisor_count(360), mobius(30), mod_inverse(-3, 11), crt([3, 5], [2, 3]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := mod_inverse(true, 11)\n    b := crt([3], \"bad\")\n    c := totient(false)\n    d := divisors(12, 24)\n    e := next_prime(false)\n    f := divisor_count(12, 24)\n    return chinese_remainder([3])\n",
        );
        for expected in [
            "argument 1 of `mod_inverse` expects int, got `bool`",
            "argument 2 of `crt` expects list[int] | tuple[int], got `str`",
            "argument 1 of `totient` expects int, got `bool`",
            "`divisors` expects exactly one argument, got 2",
            "argument 1 of `next_prime` expects int, got `bool`",
            "`divisor_count` expects exactly one argument, got 2",
            "`chinese_remainder` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_prime_counting_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (prime_nth(25), prime(1), prime_count(100), primepi(541))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := prime_nth(true)\n    b := prime(1, 2)\n    c := prime_count([100])\n    return primepi()\n",
        );
        for expected in [
            "argument 1 of `prime_nth` expects int, got `bool`",
            "`prime` expects exactly one argument, got 2",
            "argument 1 of `prime_count` expects int, got `list`",
            "`primepi` expects exactly one argument, got 0",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_interpolation_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (interpolate([0, 1, 2], [1, 3, 7], 1 / 2), polynomial_interpolate([0.0, 1.0], [1.0, 3.0]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := interpolate(true, [1, 3], 2)\n    b := interpolate([0, 1], [1, 3], [2])\n    c := interpolate([0, 1], [1, 3])\n    return polynomial_interpolate([0, 1], \"bad\")\n",
        );
        for expected in [
            "argument 1 of `interpolate` expects iterable[number], got `bool`",
            "argument 3 of `interpolate` expects number, got `list`",
            "`interpolate` expects exactly 3 arguments, got 2",
            "argument 2 of `polynomial_interpolate` expects iterable[number], got `str`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_statistics_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (expectation([1, 2]), variance([1, 2]), covariance([1, 2], [2, 4]), correlation([1, 2], [2, 4]), entropy([0.25, 0.75]), kl_divergence([0.25, 0.75], [0.5, 0.5]), JS([0.25, 0.75], [0.5, 0.5]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := mean(true)\n    b := covariance([1, 2])\n    c := entropy([[1]])\n    return js_divergence([0.5, 0.5], \"bad\")\n",
        );
        for expected in [
            "argument 1 of `mean` expects iterable[number], got `bool`",
            "`covariance` expects exactly two arguments, got 1",
            "argument 1 of `entropy` expects iterable[number], got `list`",
            "argument 2 of `js_divergence` expects iterable[number], got `str`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_rounding_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (floor(7 / 2), ceil(-7 / 2), round([3 / 2, 5 / 2]), trunc((\"x\", -7 / 2)), fract(\"x\"))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := floor(true)\n    b := ceil([1, false])\n    c := round(∞)\n    d := trunc({1, 2})\n    return fract(1, 2)\n",
        );
        for expected in [
            "argument 1 of `floor` expects number | symbolic | numeric container, got `bool`",
            "argument 1 of `ceil` expects number | symbolic | numeric container, got `list`",
            "argument 1 of `round` expects number | symbolic | numeric container, got `number`",
            "argument 1 of `trunc` expects number | symbolic | numeric container, got `set`",
            "`fract` expects exactly one argument, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_convolution_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (convolution([1, 2], [3, 4]), convolve((1, 2), (3, 4)))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := convolution([true], [1])\n    b := convolve([[1]], [1])\n    return convolution([1])\n",
        );
        for expected in [
            "argument 1 of `convolution` expects iterable[number], got `list`",
            "argument 1 of `convolve` expects iterable[number], got `list`",
            "`convolution` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_cross_correlation_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (cross_correlation([1, 2], [3, 4]), correlate((1, 2), (3, 4)))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := cross_correlation([true], [1])\n    b := correlate([[1]], [1])\n    return cross_correlation([1])\n",
        );
        for expected in [
            "argument 1 of `cross_correlation` expects iterable[number], got `list`",
            "argument 1 of `correlate` expects iterable[number], got `list`",
            "`cross_correlation` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_transform_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (dft([1, 0]), FFT((1, 0)), IFFT(fft([1, 2])), autocorrelation([1, 2]), stft([1, 2, 3, 4], 2, 1), wavelet([1, 1, -1, -1], 2), hilbert_transform([1, 0, -1, 0]), radon_transform([[1, 0], [0, 1]], [0, 1]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := dft([true])\n    b := fft([[1]])\n    c := stft([1, 2], false, 1)\n    d := wavelet([1, 2], false)\n    e := radon_transform([[true]], [0])\n    return hilbert_transform([1], 2)\n",
        );
        for expected in [
            "argument 1 of `dft` expects iterable[number | complex], got `list`",
            "argument 1 of `fft` expects iterable[number | complex], got `list`",
            "argument 2 of `stft` expects int, got `bool`",
            "argument 2 of `wavelet` expects int, got `bool`",
            "argument 1 of `radon_transform` expects Matrix[float], got `list`",
            "`hilbert_transform` expects exactly one argument, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_normal_functions_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (normal_pdf(0, 0, 1), normal_logpdf(0, 0, 1), normal_cdf(0, 0, 1), normal_sf(0, 0, 1), normal_logcdf(0, 0, 1), normal_logsf(0, 0, 1), normal_ppf(0.5, 0, 1), normal_logppf(-1, 0, 1))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := normal_pdf(true, 0, 1)\n    b := normal_logpdf([0], 0, 1)\n    c := normal_cdf([[0]], 0, 1)\n    d := normal_logcdf([0], 0, 1)\n    e := normal_logsf(0, 0)\n    f := normal_ppf([0.5], 0, 1)\n    g := normal_logppf([-1], 0, 1)\n    h := normal_logppf(-1, 0)\n    return normal_ppf(0.5, 0)\n",
        );
        for expected in [
            "argument 1 of `normal_pdf` expects number, got `bool`",
            "argument 1 of `normal_logpdf` expects number, got `list`",
            "argument 1 of `normal_cdf` expects number, got `list`",
            "argument 1 of `normal_logcdf` expects number, got `list`",
            "`normal_logsf` expects exactly 3 arguments, got 2",
            "argument 1 of `normal_ppf` expects number, got `list`",
            "argument 1 of `normal_logppf` expects number, got `list`",
            "`normal_logppf` expects exactly 3 arguments, got 2",
            "`normal_ppf` expects exactly 3 arguments, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_distribution_inference_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (normal_sample(0, 1, 4, 42), normal_fit([-1, 1]), normal_moments(0, 1), normal_log_likelihood([-1, 1], 0, 1), bernoulli_sample(0.25, 4, 42), bernoulli_fit([0, 1]), uniform_sample(-1, 1, 4, 42), uniform_fit([-1, 1]), exponential_sample(2, 4, 42), exponential_fit([0.25, 0.75]), poisson_sample(4, 4, 42), poisson_fit([2, 4, 6]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := normal_sample(true, 1, 4, 42)\n    b := normal_sample(0, 1, false, 42)\n    c := normal_fit([false])\n    d := bernoulli_fit([false])\n    e := poisson_fit([false])\n    f := exponential_sample(2, 4, [])\n    return uniform_sample(-1, 1, 4)\n",
        );
        for expected in [
            "argument 1 of `normal_sample` expects number, got `bool`",
            "argument 3 of `normal_sample` expects int, got `bool`",
            "argument 1 of `normal_fit` expects iterable[number], got `list`",
            "argument 1 of `bernoulli_fit` expects list[int] | tuple[int], got `list`",
            "argument 1 of `poisson_fit` expects list[int] | tuple[int], got `list`",
            "argument 3 of `exponential_sample` expects int, got `list`",
            "`uniform_sample` expects exactly 4 arguments, got 3",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_statistical_inference_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (linear_regression([1, 2, 3], [2, 4, 5]), pearson_test([1, 2, 3], [1, 2, 4]), spearman_test([1, 2, 2], [3, 1, 2]), t_test_1samp([1, 2, 4], 2), t_test_ind([1, 2], [3, 4]), t_test_rel([1, 2], [2, 4]), chi_square_test([10, 20], [15, 15]), anova_oneway([[1, 2], [3, 4]]), mann_whitney_u([1, 2], [3, 4]), ks_normal_test([-1, 0, 1], 0, 1))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := linear_regression(true, [1, 2, 3])\n    b := pearson_test([1, 2, 3], false)\n    c := spearman_test([1, false], [1, 2])\n    d := t_test_1samp([1, 2], false)\n    e := t_test_ind(false, [1, 2])\n    f := t_test_rel([1, 2], false)\n    g := chi_square_test(false, [1, 2])\n    h := mann_whitney_u([1, 2], false)\n    i := ks_normal_test([1, 2], false, 1)\n    return linear_regression([1, 2, 3])\n",
        );
        for expected in [
            "argument 1 of `linear_regression` expects iterable[number], got `bool`",
            "argument 2 of `pearson_test` expects iterable[number], got `bool`",
            "argument 1 of `spearman_test` expects iterable[number], got `list`",
            "argument 2 of `t_test_1samp` expects number, got `bool`",
            "argument 1 of `t_test_ind` expects iterable[number], got `bool`",
            "argument 2 of `t_test_rel` expects iterable[number], got `bool`",
            "argument 1 of `chi_square_test` expects iterable[number], got `bool`",
            "argument 2 of `mann_whitney_u` expects iterable[number], got `bool`",
            "argument 2 of `ks_normal_test` expects number, got `bool`",
            "`linear_regression` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_bezout_calls_are_checked_from_registry_metadata() {
        assert!(
            messages("equation proof() -> any:\n    return (prove_bezout(-240, 46), verify_bezout(-240, 46, 2, 9, 47))\n").is_empty()
        );
        let findings = messages(
            "equation bad() -> any:\n    a := prove_bezout(true, 46)\n    b := verify_bezout(-240, 46, false, 9, 47)\n    c := verify_bezout(-240, 46, 2)\n    return prove_bezout(240)\n",
        );
        for expected in [
            "argument 1 of `prove_bezout` expects int, got `bool`",
            "argument 3 of `verify_bezout` expects int, got `bool`",
            "`verify_bezout` expects exactly 5 arguments, got 3",
            "`prove_bezout` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }
}
