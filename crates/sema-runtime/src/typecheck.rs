//! A conservative static type checker for `sema check` (LANGUAGE §3.1). Sema
//! claims static typing with local inference; this pass makes `sema check`
//! actually catch type errors *before* running — but only the ones it is certain
//! about, so it never false-positives on loosely-typed or generative code:
//!
//! - **call arity** to a known local function (too many / too few args),
//! - **struct construction** with an unknown field name,
//! - a **literal argument whose base type clearly conflicts** with the declared
//!   parameter type (e.g. a string passed where an `int` is required),
//! - a **`return <literal>`** whose base type conflicts with the declared return.
//!
//! Anything it cannot resolve to a concrete type on *both* sides is left alone
//! (typed `Any`), so generative outputs, `simulate`, extern helpers, and untyped
//! locals never trip it. It is a linter for the errors a type system would catch,
//! grown incrementally toward full inference.

use std::collections::BTreeMap;

use sema_core::ast::*;

/// A base type we can reason about without full inference.
#[derive(Clone, PartialEq, Debug)]
enum Base {
    Int,
    Rational,
    Float,
    Str,
    Bool,
    List,
    Dict,
    Tuple,
    Named(String), // a struct/enum/other named type
    /// A trait-object slot (§3.9): a value must *conform* to this trait. Also the
    /// resolved form of a bounded type parameter (`[T: Ord]` → `Trait("Ord")`).
    Trait(String),
    /// A `list[Trait]`/`set[Trait]` slot: every element must conform to the trait.
    TraitList(String),
    Any, // unknown — never conflicts
}

impl Base {
    /// Does an evident value type conflict with an expected slot? Only
    /// unambiguous mismatches count;
    /// `Any` never conflicts, and int/float are mutually acceptable (numeric).
    /// Trait slots are conformance-checked separately (see `check_slot`), so they
    /// never participate in scalar conflict.
    fn conflicts(&self, other: &Base) -> bool {
        use Base::*;
        if matches!(self, Any | Trait(_) | TraitList(_))
            || matches!(other, Any | Trait(_) | TraitList(_))
        {
            return false;
        }
        // An exact rational slot accepts integers by lossless widening, but a
        // float never becomes QQ implicitly. The explicit QQ(...) constructor
        // remains the deliberate float-to-exact-binary-rational conversion.
        if matches!(other, Rational) && matches!(self, Float) {
            return true;
        }
        // Other numeric annotations retain the existing interoperability rule.
        let norm = |b: &Base| match b {
            Int | Rational | Float => Float,
            x => x.clone(),
        };
        norm(self) != norm(other)
    }
}

struct FnSig {
    params: Vec<(String, Base, bool, ParamKind)>, // (name, type, has_default, kind)
    ret: Base,
}

/// Everything the checker knows about the program's declared types.
struct Registry {
    fns: BTreeMap<String, FnSig>,
    structs: BTreeMap<String, Vec<(String, bool)>>, // name -> [(field, has_default)]
    types: std::collections::BTreeSet<String>,      // known struct/enum names
    traits: std::collections::BTreeSet<String>,     // known trait names
    supertraits: BTreeMap<String, Vec<String>>,     // trait -> its supertraits
    conformances: BTreeMap<String, Vec<String>>,    // type -> traits it declares
    /// Whether `math.<member>` native-signature checking applies at the point
    /// currently being walked. Set per module by `check` (the module must
    /// import `math` unaliased and keep the name unbound at top level);
    /// suppressed per function body that locally rebinds `math`.
    native_math: std::cell::Cell<bool>,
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
            let mut out = Vec::new();
            for decl in &m.decls {
                check_decl(decl, &reg, &mut out);
            }
            out
        })
        .collect()
}

fn build_registry(modules: &[&Module]) -> Registry {
    let mut fns = BTreeMap::new();
    let mut structs = BTreeMap::new();
    let mut types = std::collections::BTreeSet::new();
    let mut traits = std::collections::BTreeSet::new();
    let mut supertraits: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut conformances: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let record = |ty: &str, ts: &[String], m: &mut BTreeMap<String, Vec<String>>| {
        let e = m.entry(ty.to_string()).or_default();
        for t in ts {
            if !e.contains(t) {
                e.push(t.clone());
            }
        }
    };
    // First pass: gather type/trait names + conformances so param/return
    // resolution and trait-object checking see the whole project (§3.9).
    for m in modules {
        for decl in &m.decls {
            match &decl.kind {
                DeclKind::Struct(s) => {
                    types.insert(s.name.clone());
                    record(&s.name, &s.traits, &mut conformances);
                }
                DeclKind::Enum(e) => {
                    types.insert(e.name.clone());
                    record(&e.name, &e.traits, &mut conformances);
                }
                DeclKind::Trait(t) => {
                    traits.insert(t.name.clone());
                    if let Some(sups) = &t.on {
                        supertraits.insert(t.name.clone(), sups.clone());
                    }
                }
                DeclKind::Impl(i) => {
                    if let (Some(tn), TypeKind::Named { path, .. }) =
                        (&i.trait_name, &i.for_type.kind)
                    {
                        if let Some(ty) = path.last() {
                            record(ty, std::slice::from_ref(tn), &mut conformances);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    for m in modules {
        for decl in &m.decls {
            let callable = match &decl.kind {
                DeclKind::Def(f) => Some(&**f),
                DeclKind::Agent(a) => Some(&a.callable),
                DeclKind::Circuit(c) => Some(&c.callable),
                _ => None,
            };
            if let Some(f) = callable {
                if f.simulate || f.from.is_some() || f.sig_only {
                    continue;
                }
                let bounds: BTreeMap<String, Vec<String>> = f
                    .type_params
                    .iter()
                    .map(|tp| (tp.name.clone(), tp.bounds.clone()))
                    .collect();
                let injected: std::collections::BTreeSet<usize> =
                    crate::decorator::inject_targets(f)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|(i, _)| i)
                        .collect();
                let params = f
                    .params
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        (
                            p.name.clone(),
                            p.ty.as_ref()
                                .map(|t| param_base(t, &bounds, &types, &traits))
                                .unwrap_or(Base::Any),
                            p.default.is_some() || injected.contains(&i),
                            p.kind,
                        )
                    })
                    .collect();
                let ret = f
                    .ret
                    .as_ref()
                    .map(|t| param_base(t, &bounds, &types, &traits))
                    .unwrap_or(Base::Any);
                fns.insert(f.name.clone(), FnSig { params, ret });
                continue;
            }
            match &decl.kind {
                DeclKind::Struct(s) => {
                    let fields = s
                        .fields
                        .iter()
                        .map(|fld| (fld.name.clone(), fld.default.is_some()))
                        .collect();
                    structs.insert(s.name.clone(), fields);
                }
                _ => {}
            }
        }
    }
    Registry {
        fns,
        structs,
        types,
        traits,
        supertraits,
        conformances,
        native_math: std::cell::Cell::new(false),
    }
}

type NameSet = std::collections::BTreeSet<String>;

fn base_of(t: &Type, types: &NameSet, traits: &NameSet) -> Base {
    match &t.kind {
        TypeKind::Named { path, args } => {
            let name = path.last().map(|s| s.as_str()).unwrap_or("");
            match name {
                "int" | "Int" | "ZZ" | "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32"
                | "u64" => Base::Int,
                "QQ" | "Rational" | "rational" => Base::Rational,
                "float" | "f8" | "f16" | "bf16" | "f32" | "f64" => Base::Float,
                "str" => Base::Str,
                "bool" => Base::Bool,
                // `list[Trait]`/`set[Trait]` is a trait-object collection (§3.9):
                // remember the element trait so every element is checked.
                "list" | "set" => match args.first().map(|a| &a.kind) {
                    Some(TypeKind::Named { path: p, .. })
                        if p.last().is_some_and(|e| traits.contains(e)) =>
                    {
                        Base::TraitList(p.last().unwrap().clone())
                    }
                    _ => Base::List,
                },
                "dict" => Base::Dict,
                "tuple" => Base::Tuple,
                other if traits.contains(other) => Base::Trait(other.to_string()),
                other if types.contains(other) => Base::Named(other.to_string()),
                _ => Base::Any, // Option/Result/generics/unknown → Any (conservative)
            }
        }
        TypeKind::Tuple(_) => Base::Tuple,
        _ => Base::Any,
    }
}

/// `base_of`, but a bare type parameter with a bound (`[T: Ord]`) resolves to a
/// trait slot on its (first, known) bound — so `x: T` is checked like `x: Ord`.
fn param_base(
    t: &Type,
    bounds: &BTreeMap<String, Vec<String>>,
    types: &NameSet,
    traits: &NameSet,
) -> Base {
    if let TypeKind::Named { path, args } = &t.kind {
        if let Some(name) = path.last() {
            if args.is_empty() {
                if let Some(bs) = bounds.get(name) {
                    // Check against the first bound that is a trait we can see;
                    // unbounded/unknown-bound type params stay `Any` (sound).
                    return match bs.iter().find(|b| traits.contains(*b)) {
                        Some(b) => Base::Trait(b.clone()),
                        None => Base::Any,
                    };
                }
            }
        }
    }
    base_of(t, types, traits)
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
fn check_slot(e: &Expr, slot: &Base, reg: &Registry, where_: &str, out: &mut Vec<Finding>) {
    match slot {
        Base::Trait(tr) => {
            if let Some(ty) = evident_named(e, reg) {
                if !reg.conforms(&ty, tr) {
                    out.push((
                        e.span,
                        format!("`{ty}` does not conform to trait `{tr}` required by {where_}"),
                    ));
                }
            }
        }
        Base::TraitList(tr) => {
            if let ExprKind::List(items) = &e.kind {
                for it in items {
                    if let Some(ty) = evident_named(it, reg) {
                        if !reg.conforms(&ty, tr) {
                            out.push((
                                it.span,
                                format!(
                                    "`{ty}` does not conform to trait `{tr}` required by {where_}"
                                ),
                            ));
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn base_of_lit(l: &Lit) -> Base {
    match l {
        Lit::Int(_) | Lit::BigInt(_) => Base::Int,
        Lit::Float(_) => Base::Float,
        Lit::Str(_) => Base::Str,
        Lit::Bool(_) => Base::Bool,
        Lit::NoneLit => Base::Any,
    }
}

/// The base type of an expression, only when certain — else `Any`.
fn base_of_expr(e: &Expr) -> Base {
    match &e.kind {
        ExprKind::Lit(l) => base_of_lit(l),
        ExprKind::FString(_) | ExprKind::SqlString(_) => Base::Str,
        ExprKind::List(_) => Base::List,
        ExprKind::Tuple(_) => Base::Tuple,
        ExprKind::Dict(_) => Base::Dict,
        ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Name(name) if matches!(name.as_str(), "QQ" | "Rational" | "rational")) => {
            Base::Rational
        }
        _ => Base::Any,
    }
}

fn check_decl(decl: &Decl, reg: &Registry, out: &mut Vec<Finding>) {
    match &decl.kind {
        DeclKind::Def(f) => {
            if f.simulate || f.from.is_some() || f.sig_only {
                return;
            }
            if let Err(e) = crate::decorator::inject_targets(f) {
                out.push((f.span, e));
            }
            let ret = reg.fns.get(&f.name).map(|s| &s.ret);
            check_fn_body(f, &f.body, reg, ret, out);
        }
        DeclKind::Circuit(c) => {
            let ret = reg.fns.get(&c.callable.name).map(|s| &s.ret);
            check_fn_body(&c.callable, &c.callable.body, reg, ret, out);
        }
        DeclKind::Struct(s) => check_block(&s.items, reg, None, out),
        DeclKind::Enum(e) => check_block(&e.items, reg, None, out),
        DeclKind::Impl(i) => check_block(&i.items, reg, None, out),
        DeclKind::Trait(t) => check_block(&t.body, reg, None, out),
        DeclKind::Stmt(s) => check_stmt(s, reg, None, out),
        _ => {}
    }
}

/// Walk a function body with native `math.` checking suppressed while the
/// body (or its parameters) locally rebinds the name — a rebound `math` is a
/// plain value there, so member checks would false-positive.
fn check_fn_body(
    f: &FnDef,
    body: &Block,
    reg: &Registry,
    ret: Option<&Base>,
    out: &mut Vec<Finding>,
) {
    let active = reg.native_math.get();
    if active && fn_binds_math(f) {
        reg.native_math.set(false);
    }
    check_block(body, reg, ret, out);
    reg.native_math.set(active);
}

fn check_block(block: &Block, reg: &Registry, ret: Option<&Base>, out: &mut Vec<Finding>) {
    for stmt in block {
        check_stmt(stmt, reg, ret, out);
    }
}

fn check_stmt(stmt: &Stmt, reg: &Registry, ret: Option<&Base>, out: &mut Vec<Finding>) {
    match &stmt.kind {
        StmtKind::Expr(e) => check_expr(e, reg, out),
        StmtKind::Assign { value, ty, .. } => {
            check_expr(value, reg, out);
            // A trait-object-typed binding (`x: Shape = ...`) must receive a
            // conforming value (§3.9).
            if let Some(t) = ty {
                let slot = base_of(t, &reg.types, &reg.traits);
                if matches!(slot, Base::Trait(_) | Base::TraitList(_)) {
                    check_slot(value, &slot, reg, "the binding's type", out);
                }
            }
        }
        StmtKind::Return(Some(e)) => {
            check_expr(e, reg, out);
            if let Some(rt) = ret {
                // Trait-object return: the value must conform (§3.9); otherwise
                // the literal-base mismatch check.
                if matches!(rt, Base::Trait(_) | Base::TraitList(_)) {
                    check_slot(e, rt, reg, "the return type", out);
                } else {
                    let b = base_of_expr(e);
                    if b.conflicts(rt) {
                        out.push((
                            e.span,
                            format!(
                                "returns `{}` but the function's return type is `{}`",
                                show(&b),
                                show(rt)
                            ),
                        ));
                    }
                }
            }
        }
        StmtKind::Return(None) => {}
        StmtKind::Yield(e) => check_expr(e, reg, out),
        StmtKind::If { arms, else_ } => {
            for (c, b) in arms {
                check_expr(c, reg, out);
                check_block(b, reg, ret, out);
            }
            if let Some(b) = else_ {
                check_block(b, reg, ret, out);
            }
        }
        StmtKind::While { cond, body } => {
            check_expr(cond, reg, out);
            check_block(body, reg, ret, out);
        }
        StmtKind::LoopUntil {
            cond,
            max_iters,
            body,
        } => {
            check_expr(cond, reg, out);
            if let Some(m) = max_iters {
                check_expr(m, reg, out);
            }
            check_block(body, reg, ret, out);
        }
        StmtKind::For { iter, body, .. } => {
            check_expr(iter, reg, out);
            check_block(body, reg, ret, out);
        }
        StmtKind::Match { scrutinee, arms } => {
            check_expr(scrutinee, reg, out);
            for arm in arms {
                check_block(&arm.body, reg, ret, out);
            }
        }
        StmtKind::With { body, .. } => check_block(body, reg, ret, out),
        StmtKind::Expect { body, excepts, .. } => {
            check_block(body, reg, ret, out);
            for arm in excepts {
                check_block(&arm.body, reg, ret, out);
            }
        }
        StmtKind::Require(e)
        | StmtKind::Ensure(e)
        | StmtKind::Invariant(e)
        | StmtKind::Check(e) => check_expr(e, reg, out),
        StmtKind::Def(f) => {
            if !(f.simulate || f.from.is_some() || f.sig_only) {
                check_fn_body(f, &f.body, reg, None, out);
            }
        }
        _ => {}
    }
}

fn check_expr(e: &Expr, reg: &Registry, out: &mut Vec<Finding>) {
    // Recurse into children first.
    match &e.kind {
        ExprKind::Call { func, args } => {
            check_expr(func, reg, out);
            for a in &args.args {
                check_expr(a, reg, out);
            }
            for (_, v) in &args.kwargs {
                check_expr(v, reg, out);
            }
            check_call(func, args, reg, out);
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Sim { left, right, .. } => {
            check_expr(left, reg, out);
            check_expr(right, reg, out);
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Try(expr)
        | ExprKind::ParallelComprehension(expr) => check_expr(expr, reg, out),
        ExprKind::Attr { obj, name } => {
            // A `math.<member>` read (call or value position): an unknown
            // member is certain to fail at runtime, so flag it here once —
            // `check_call` only validates the shape of known members.
            if reg.native_math.get() {
                if let ExprKind::Name(ns) = &obj.kind {
                    if ns == "math" && crate::native_registry::math_member(name).is_none() {
                        out.push((e.span, unknown_math_member_message(name)));
                    }
                }
            }
            check_expr(obj, reg, out);
        }
        ExprKind::Index { obj, index } => {
            check_expr(obj, reg, out);
            check_expr(index, reg, out);
        }
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
            for it in items {
                check_expr(it, reg, out);
            }
        }
        ExprKind::Dict(pairs) => {
            for (k, v) in pairs {
                check_expr(k, reg, out);
                check_expr(v, reg, out);
            }
        }
        ExprKind::Cond { then, cond, else_ } => {
            check_expr(then, reg, out);
            check_expr(cond, reg, out);
            check_expr(else_, reg, out);
        }
        ExprKind::Is { value, .. } => check_expr(value, reg, out),
        // Common Python-ism caught pre-run: `True`/`False`/`null` are undefined
        // names in Sema (booleans are lowercase; the empty value is `None`).
        ExprKind::Name(n) => {
            if let Some(msg) = crate::interp::python_literal_fixit(n) {
                out.push((e.span, msg));
            }
        }
        _ => {}
    }
}

fn check_call(func: &Expr, args: &CallArgs, reg: &Registry, out: &mut Vec<Finding>) {
    if let ExprKind::Attr { obj, name } = &func.kind {
        // Native-module member call (`math.sqrt(...)`): validated against the
        // native signature registry. Unknown members were already flagged by
        // the `Attr` arm of `check_expr`.
        if reg.native_math.get() {
            if let ExprKind::Name(ns) = &obj.kind {
                if ns == "math" {
                    check_native_math_call(func.span, name, args, out);
                }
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
            let base = base_of_expr(argument);
            let accepted = if args.args.len() == 1 {
                matches!(base, Base::Int | Base::Rational | Base::Float | Base::Any)
            } else {
                matches!(base, Base::Int | Base::Any)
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
                        show(&base)
                    ),
                ));
            }
        }
        return;
    }

    // Struct construction — check field names.
    if let Some(fields) = reg.structs.get(name) {
        for (k, _) in &args.kwargs {
            if !fields.iter().any(|(f, _)| f == k) {
                out.push((func.span, format!("struct `{name}` has no field `{k}`")));
            }
        }
        return;
    }
    // Enum constructor / unknown name / builtin → leave to other passes.
    if reg.types.contains(name) {
        return;
    }
    let Some(sig) = reg.fns.get(name) else { return };

    let has_varargs = sig
        .params
        .iter()
        .any(|(_, _, _, kind)| matches!(kind, ParamKind::VarArgs));
    let has_kwargs = sig
        .params
        .iter()
        .any(|(_, _, _, kind)| matches!(kind, ParamKind::KwArgs));
    let normal = sig
        .params
        .iter()
        .filter(|(_, _, _, kind)| matches!(kind, ParamKind::Normal))
        .collect::<Vec<_>>();
    // `self` is an implicit receiver in methods; a free call won't pass it, so
    // discount a leading `self`-less mismatch is handled by only checking free
    // functions (methods are called as `x.m(...)` → func is Attr, not Name).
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
            .find(|(_, (param, _, _, _))| param == keyword)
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
                    reg,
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
        .filter(|(index, (param, _, has_default, _))| {
            !*has_default
                && (*index < positional || args.kwargs.iter().any(|(keyword, _)| keyword == param))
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

    // Argument checks against declared positional parameters: trait-object slots
    // are conformance-checked (§3.9), other slots by literal base mismatch.
    for (index, argument) in args.args.iter().enumerate() {
        if let Some((_, expected, _, _)) = normal.get(index) {
            check_call_argument(
                argument,
                expected,
                reg,
                &format!("argument {} of `{name}`", index + 1),
                out,
            );
        }
    }
}

fn check_call_argument(
    argument: &Expr,
    expected: &Base,
    registry: &Registry,
    position: &str,
    findings: &mut Vec<Finding>,
) {
    if matches!(expected, Base::Trait(_) | Base::TraitList(_)) {
        check_slot(argument, expected, registry, position, findings);
        return;
    }
    let actual = base_of_expr(argument);
    if actual.conflicts(expected) {
        findings.push((
            argument.span,
            format!(
                "{position} expects `{}`, got `{}`",
                show(expected),
                show(&actual)
            ),
        ));
    }
}

fn show(b: &Base) -> String {
    match b {
        Base::Int => "int".into(),
        Base::Rational => "rational".into(),
        Base::Float => "float".into(),
        Base::Str => "str".into(),
        Base::Bool => "bool".into(),
        Base::List => "list".into(),
        Base::Dict => "dict".into(),
        Base::Tuple => "tuple".into(),
        Base::Named(n) => n.clone(),
        Base::Trait(n) => n.clone(),
        Base::TraitList(n) => format!("list[{n}]"),
        Base::Any => "any".into(),
    }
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
    let mut imported = false;
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Import {
                module: path,
                names,
                alias,
                ..
            } => {
                // `import x as math` / `from m import x [as math]` rebinds.
                if alias.as_deref() == Some("math") {
                    return false;
                }
                if let Some(names) = names {
                    for (name, alias) in names {
                        if alias.as_deref().unwrap_or(name) == "math" {
                            return false;
                        }
                    }
                }
                if path.len() == 1 && path[0] == "math" && names.is_none() && alias.is_none() {
                    imported = true;
                }
            }
            // A top-level declaration named `math` shadows the module.
            DeclKind::Def(f) if f.name == "math" => return false,
            DeclKind::Agent(a) if a.callable.name == "math" => return false,
            DeclKind::Circuit(c) if c.callable.name == "math" => return false,
            DeclKind::Struct(s) if s.name == "math" => return false,
            DeclKind::Enum(e) if e.name == "math" => return false,
            DeclKind::Trait(t) if t.name == "math" => return false,
            DeclKind::Model { name, .. } if name == "math" => return false,
            // A module-level `math = ...` binding shadows it too.
            DeclKind::Stmt(stmt) if stmt_binds_math(stmt) => return false,
            _ => {}
        }
    }
    imported
}

fn fn_binds_math(f: &FnDef) -> bool {
    f.name == "math" || f.params.iter().any(|p| p.name == "math") || block_binds_math(&f.body)
}

fn block_binds_math(block: &Block) -> bool {
    block.iter().any(stmt_binds_math)
}

fn stmt_binds_math(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Assign { target, .. } => match target {
            AssignTarget::Name(name) => name == "math",
            AssignTarget::Tuple(patterns) => patterns.iter().any(pattern_binds_math),
            AssignTarget::Expr(_) => false,
        },
        StmtKind::If { arms, else_ } => {
            arms.iter().any(|(_, block)| block_binds_math(block))
                || else_.as_ref().is_some_and(block_binds_math)
        }
        StmtKind::While { body, .. } | StmtKind::LoopUntil { body, .. } => block_binds_math(body),
        StmtKind::For { pattern, body, .. } => {
            pattern_binds_math(pattern) || block_binds_math(body)
        }
        StmtKind::Match { arms, .. } => arms.iter().any(|arm| {
            pattern_binds_math(&arm.pattern) || block_binds_math(&arm.body)
        }),
        StmtKind::With { head, body } => {
            let head_binds = match head {
                WithHead::Bind { name, .. } => name.first().map(String::as_str) == Some("math"),
                WithHead::Expr { as_, .. } => as_.as_deref() == Some("math"),
                WithHead::Policy(_) => false,
            };
            head_binds || block_binds_math(body)
        }
        StmtKind::Expect {
            head,
            body,
            excepts,
        } => {
            let head_binds = matches!(head, ExpectHead::Bind { name, .. } if name == "math");
            head_binds
                || block_binds_math(body)
                || excepts.iter().any(|arm| {
                    arm.as_.as_deref() == Some("math") || block_binds_math(&arm.body)
                })
        }
        StmtKind::Def(f) => fn_binds_math(f),
        StmtKind::Directive { body, .. } => body.as_ref().is_some_and(block_binds_math),
        _ => false,
    }
}

fn pattern_binds_math(pattern: &Pattern) -> bool {
    match &pattern.kind {
        PatternKind::Bind(name) => name == "math",
        PatternKind::Ctor { args, fields, .. } => {
            args.iter().any(pattern_binds_math)
                || fields.iter().any(|(_, p)| pattern_binds_math(p))
        }
        PatternKind::Tuple(patterns) | PatternKind::Or(patterns) => {
            patterns.iter().any(pattern_binds_math)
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
    out: &mut Vec<Finding>,
) {
    use crate::native_registry as registry;
    let Some(row) = registry::math_member(attr) else {
        return; // unknown members are reported by the Attr walker
    };
    if row.kind == registry::MemberKind::Constant {
        out.push((
            span,
            format!("`math.{attr}` is a constant, not a function — drop the call parentheses"),
        ));
        return;
    }
    if !row.accepts_positional(args.args.len()) {
        out.push((
            span,
            format!(
                "`math.{attr}` expects {}, got {} — signature: `{}`",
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
                    format!("`math.{attr}` does not accept keyword arguments")
                }
                registry::KeywordPolicy::Only(allowed) => format!(
                    "`math.{attr}` accepts only the `{}` keyword, got `{keyword}`",
                    allowed.join("`/`")
                ),
            };
            out.push((argument.span, message));
        }
    }
    for (index, argument) in args.args.iter().enumerate() {
        let base = base_of_expr(argument);
        if literal_outside_domain(row.param_domain(index), &base) {
            out.push((
                argument.span,
                format!(
                    "argument {} of `math.{attr}` expects {}, got `{}`",
                    index + 1,
                    domain_expectation(row.param_domain(index)),
                    show(&base)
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
    if matches!(base, Base::Any | Base::Named(_) | Base::Trait(_) | Base::TraitList(_)) {
        return false;
    }
    match domain {
        ArgDomain::Number | ArgDomain::NumberOrTensor => {
            !matches!(base, Base::Int | Base::Rational | Base::Float)
        }
        // Exact rationals may canonicalize to integers, so only clearly
        // non-integer literals are flagged.
        ArgDomain::Int => !matches!(base, Base::Int | Base::Rational),
        ArgDomain::TensorLike => !matches!(
            base,
            Base::Int | Base::Rational | Base::Float | Base::List | Base::Tuple
        ),
        ArgDomain::Shape => !matches!(
            base,
            Base::Int | Base::Rational | Base::List | Base::Tuple
        ),
        ArgDomain::NumericIterable => !matches!(base, Base::List | Base::Tuple),
        // The runtime coerces any value to text at this boundary.
        ArgDomain::Text => false,
        ArgDomain::Any => false,
    }
}

/// Human wording for a domain in argument-mismatch messages.
fn domain_expectation(domain: crate::native_registry::ArgDomain) -> &'static str {
    use crate::native_registry::ArgDomain;
    match domain {
        ArgDomain::Number => "a number",
        ArgDomain::NumberOrTensor => "a number or tensor",
        ArgDomain::Int => "`int`",
        ArgDomain::TensorLike => "a tensor, numeric list, or number",
        ArgDomain::Shape => "an exact int or list of ints",
        ArgDomain::NumericIterable => "an iterable of numbers",
        ArgDomain::Text => "`str`",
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
            sibling.iter().any(|m| m.contains("`math` has no member `tna`")),
            "{sibling:?}"
        );
        // Valid calls, constant reads, and variadic/optional arities pass.
        assert!(messages(
            "import math\n\ndef main() -> any !{}:\n    a = math.sqrt(2.0)\n    b = math.atan2(1.0, 2.0)\n    c = math.log(8.0, 2.0)\n    d = math.gcd(12, 18, 30)\n    e = math.perm(5)\n    f = math.sum([1, 2], start=3)\n    g = math.pi\n    return math.mean([1.0, g, a, b, c, d, e, f])\n"
        )
        .is_empty());
        // Equation-only operators get a targeted fix-it.
        let equation = messages(
            "import math\n\ndef main() -> any !{}:\n    return math.jacobian([1.0])\n",
        );
        assert!(
            equation
                .iter()
                .any(|message| message.contains("equation-block operator")),
            "{equation:?}"
        );
    }
}
