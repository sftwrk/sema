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
use sema_core::math_ast::{EqItem, EqItemKind, MathExpr, MathKind};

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
    FiniteSet,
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
    /// Same registry-backed checking for an explicitly imported, unshadowed
    /// `lean` adapter namespace.
    native_lean: std::cell::Cell<bool>,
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
            reg.native_latex.set(native_latex_active(m));
            reg.native_python.set(native_python_active(m));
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
        native_lean: std::cell::Cell::new(false),
        native_latex: std::cell::Cell::new(false),
        native_python: std::cell::Cell::new(false),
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
                "list" => match args.first().map(|a| &a.kind) {
                    Some(TypeKind::Named { path: p, .. })
                        if p.last().is_some_and(|e| traits.contains(e)) =>
                    {
                        Base::TraitList(p.last().unwrap().clone())
                    }
                    _ => Base::List,
                },
                "set" | "Set" | "FiniteSet" => Base::FiniteSet,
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
        ExprKind::Set(_) => Base::FiniteSet,
        ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Name(name) if matches!(name.as_str(), "QQ" | "Rational" | "rational")) => {
            Base::Rational
        }
        ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Name(name) if matches!(name.as_str(), "FiniteSet" | "set")) => {
            Base::FiniteSet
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
        DeclKind::Equation(equation) => check_equation_items(&equation.body, out),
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
    let math_active = reg.native_math.get();
    let lean_active = reg.native_lean.get();
    let latex_active = reg.native_latex.get();
    let python_active = reg.native_python.get();
    if math_active && fn_binds_name(f, "math") {
        reg.native_math.set(false);
    }
    if lean_active && fn_binds_name(f, "lean") {
        reg.native_lean.set(false);
    }
    if latex_active && fn_binds_name(f, "latex") {
        reg.native_latex.set(false);
    }
    if python_active && fn_binds_name(f, "python") {
        reg.native_python.set(false);
    }
    check_block(body, reg, ret, out);
    reg.native_math.set(math_active);
    reg.native_lean.set(lean_active);
    reg.native_latex.set(latex_active);
    reg.native_python.set(python_active);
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
        StmtKind::EquationBlock(items) => check_equation_items(items, out),
        _ => {}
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
        ArgDomain::NumericIterable | ArgDomain::ExactIntIterable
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
            if reg.native_lean.get() {
                if let ExprKind::Name(ns) = &obj.kind {
                    if ns == "lean" && crate::native_registry::lean_member(name).is_none() {
                        out.push((e.span, format!("`lean` has no member `{name}`")));
                    }
                }
            }
            if reg.native_latex.get() {
                if let ExprKind::Name(ns) = &obj.kind {
                    if ns == "latex" && crate::native_registry::latex_member(name).is_none() {
                        out.push((e.span, format!("`latex` has no member `{name}`")));
                    }
                }
            }
            if reg.native_python.get() {
                if let ExprKind::Name(ns) = &obj.kind {
                    if ns == "python" && crate::native_registry::python_member(name).is_none() {
                        out.push((e.span, format!("`python` has no member `{name}`")));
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
        if reg.native_lean.get() {
            if let ExprKind::Name(ns) = &obj.kind {
                if ns == "lean" {
                    check_native_lean_call(func.span, name, args, out);
                }
            }
        }
        if reg.native_latex.get() {
            if let ExprKind::Name(ns) = &obj.kind {
                if ns == "latex" {
                    check_native_latex_call(func.span, name, args, out);
                }
            }
        }
        if reg.native_python.get() {
            if let ExprKind::Name(ns) = &obj.kind {
                if ns == "python" {
                    check_native_python_call(func.span, name, args, out);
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
    if let Some(row) = crate::native_registry::builtin_member(name)
        .filter(|row| row.family == "sets_logic" || matches!(name.as_str(), "modint" | "Modular"))
    {
        check_native_registry_call(func.span, name, row, args, out);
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
        Base::FiniteSet => "FiniteSet".into(),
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
    native_module_active(module, "math")
}

fn native_lean_active(module: &Module) -> bool {
    native_module_active(module, "lean")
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
            AssignTarget::Tuple(patterns) => patterns.iter().any(|p| pattern_binds_name(p, name)),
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
    out: &mut Vec<Finding>,
) {
    use crate::native_registry as registry;
    let Some(row) = registry::math_member(attr) else {
        return; // unknown members are reported by the Attr walker
    };
    check_native_registry_call(span, &format!("math.{attr}"), row, args, out);
}

fn check_native_lean_call(
    span: sema_core::span::Span,
    attr: &str,
    args: &CallArgs,
    out: &mut Vec<Finding>,
) {
    let Some(row) = crate::native_registry::lean_member(attr) else {
        return;
    };
    check_native_registry_call(span, &format!("lean.{attr}"), row, args, out);
}

fn check_native_latex_call(
    span: sema_core::span::Span,
    attr: &str,
    args: &CallArgs,
    out: &mut Vec<Finding>,
) {
    let Some(row) = crate::native_registry::latex_member(attr) else {
        return;
    };
    check_native_registry_call(span, &format!("latex.{attr}"), row, args, out);
}

fn check_native_python_call(
    span: sema_core::span::Span,
    attr: &str,
    args: &CallArgs,
    out: &mut Vec<Finding>,
) {
    let Some(row) = crate::native_registry::python_member(attr) else {
        return;
    };
    check_native_registry_call(span, &format!("python.{attr}"), row, args, out);
}

fn check_native_registry_call(
    span: sema_core::span::Span,
    qualified: &str,
    row: &crate::native_registry::NativeSignature,
    args: &CallArgs,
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
        let base = base_of_expr(argument);
        if literal_outside_domain(row.param_domain(index), &base) {
            out.push((
                argument.span,
                format!(
                    "argument {} of `{qualified}` expects {}, got `{}`",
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
    if matches!(
        base,
        Base::Any | Base::Named(_) | Base::Trait(_) | Base::TraitList(_)
    ) {
        return false;
    }
    match domain {
        ArgDomain::Number | ArgDomain::NumberOrTensor => {
            !matches!(base, Base::Int | Base::Rational | Base::Float)
        }
        ArgDomain::Roundable => !matches!(
            base,
            Base::Int | Base::Rational | Base::Float | Base::Str | Base::List | Base::Tuple
        ),
        // Exact rationals may canonicalize to integers, so only clearly
        // non-integer literals are flagged.
        ArgDomain::Int => !matches!(base, Base::Int | Base::Rational),
        ArgDomain::TensorLike => !matches!(
            base,
            Base::Int | Base::Rational | Base::Float | Base::List | Base::Tuple
        ),
        ArgDomain::Shape => !matches!(base, Base::Int | Base::Rational | Base::List | Base::Tuple),
        ArgDomain::NumericIterable => !matches!(base, Base::List | Base::Tuple),
        ArgDomain::ExactIntIterable => !matches!(base, Base::List | Base::Tuple),
        ArgDomain::FiniteSet => !matches!(base, Base::FiniteSet),
        ArgDomain::FiniteSetFamily => !matches!(base, Base::List | Base::Tuple | Base::FiniteSet),
        ArgDomain::TruthOrBool => !matches!(base, Base::Bool),
        ArgDomain::DenseRealMatrix | ArgDomain::DenseMatrix => !matches!(base, Base::List),
        // Only `sparse(...)` results inhabit this domain; every literal conflicts.
        ArgDomain::SparseMatrix => true,
        // The runtime coerces any value to text at this boundary.
        ArgDomain::Text => false,
        ArgDomain::StrictText => !matches!(base, Base::Str),
        ArgDomain::List => !matches!(base, Base::List),
        ArgDomain::Callable => false,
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
        let valid = "equation rhs(t, y) -> any:\n    return [0 - y[0]]\n\nequation solve() -> any:\n    return ode_rk45(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000)\n";
        assert!(messages(valid).is_empty());

        let findings = messages(
            "equation bad() -> any:\n    a := ode_rk45(3, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000)\n    b := ode_rk45(rhs, 0.0, [true], 1.0, 1e-9, 1e-12, true)\n    return ode_rk45(rhs, 0.0)\n",
        );
        for expected in [
            "argument 1 of `ode_rk45` expects callable, got `int`",
            "argument 3 of `ode_rk45` expects iterable[number], got `list`",
            "argument 7 of `ode_rk45` expects int, got `bool`",
            "`ode_rk45` expects exactly 7 arguments, got 2",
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
    fn equation_linalg_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good(x: any, a: any, b: any) -> any:\n    return (svd([[-x, 1 / 2], [a + b, 2.0]]), rank([[1e-12]]), det([[-1.0]]), pinv([[1.0]]), cond([[2.0]]), lstsq([[1.0]], [b]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := svd([])\n    b := rank([1.0, 2.0])\n    c := inv([[true]])\n    d := qr([[1.0], [2.0, 3.0]])\n    e := pinv([[true]])\n    f := cond([1.0])\n    g := lstsq([[1.0]], true)\n    return svd([[1.0]], [[2.0]])\n",
        );
        for expected in [
            "argument 1 of `svd` expects Matrix[float], got `list`",
            "argument 1 of `rank` expects Matrix[float], got `list`",
            "argument 1 of `inv` expects Matrix[float], got `list`",
            "argument 1 of `qr` expects Matrix[float], got `list`",
            "argument 1 of `pinv` expects Matrix[float], got `list`",
            "argument 1 of `cond` expects Matrix[float], got `list`",
            "argument 2 of `lstsq` expects iterable[number], got `bool`",
            "`svd` expects exactly one argument, got 2",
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
