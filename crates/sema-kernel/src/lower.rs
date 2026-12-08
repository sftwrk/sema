//! Fragment checker + lowering: equation AST → kernel IR.
//!
//! The kernel fragment (LANGUAGE §5.28 "Native kernels"):
//!
//! - signature: every parameter `f64`/`float` or `Vec[f64]`, at least one;
//! - body: `name := expr` locals, local functions `g(x) := expr`, expression
//!   items, `return` of a scalar or a list literal of scalars;
//! - expressions: numeric literals (nearest f64), `∞`, the constants
//!   `pi`/`π`/`e`/`ℯ`/`tau`/`τ`/`inf`/`infinity`, parameters and locals,
//!   constant-index reads `y[3]` of a vector parameter or list, unary `-`,
//!   `√`, `∛`, `|x|`, `+ - * / ^`, the scientific unary table (`exp`, `ln`,
//!   `sin`, `tanh`, `erf`, `gamma`, …), `atan2`, `hypot`, `min`/`max` over
//!   scalars, `floor`/`ceil`/`round`/`trunc`, and calls to other f64-lane
//!   equations or local functions (inlined);
//! - everything else (comparisons — the equation language has no
//!   conditional form for them to feed —, logic, sets, big operators,
//!   integrals, CAS strings, solvers, vector arithmetic, …) is a typed
//!   [`KernelError`] naming the construct and its span.
//!
//! Lowering mirrors `EvalCtx` exactly: the same name-resolution order
//! (locals/parameters, then constants; callees: block-local functions, then
//! program equations, then builtins), the same evaluation order, the same
//! annotation coercions at call boundaries, and the same library function
//! pointers.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use sema_core::ast::{Type, TypeKind};
use sema_core::math_ast::{EqItemKind, EquationDef, MathBin, MathExpr, MathKind, MathUnary};
use sema_core::span::Span;
use sema_math::native::{f64_literal, lane_param, LaneParam, Resolver, ResultShape};
use sema_math::{FuncBody, FuncVal};

use crate::ir::{Fn1, Fn2, Node, NodeId, Program};
use crate::KernelError;

const MAX_INLINE_DEPTH: usize = 64;

/// A value during lowering.
#[derive(Clone, Debug)]
enum Val {
    Scalar(NodeId),
    /// A vector parameter (runtime length; reads are bounds-recorded).
    VecParam(u32),
    /// A list literal (or a list coerced through `Vec[f64]`) of known length.
    Elems(Rc<Vec<Val>>, ListKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListKind {
    /// `MathValue::List`.
    List,
    /// `MathValue::Vector`.
    Vector,
}

struct Lowerer<'r> {
    resolve: Resolver<'r>,
    program_scope: Option<Rc<sema_math::FuncTable>>,
    nodes: Vec<Node>,
    keys: HashMap<String, NodeId>,
    min_lens: Vec<usize>,
    /// Block-local function definitions seen so far. Like `EvalCtx::funcs`
    /// they stay visible to every later call in the same evaluation.
    overlay: HashMap<String, (Rc<FuncVal>, String, Rc<HashMap<String, Val>>)>,
    /// Callee names resolved through the program table; a later local
    /// definition of the same name would change resolution between calls.
    resolved: HashSet<String>,
    stack: Vec<String>,
    work_remaining: Option<usize>,
}

fn unsupported(
    equation: &str,
    span: Span,
    construct: impl Into<String>,
    detail: impl Into<String>,
) -> KernelError {
    KernelError::Unsupported {
        equation: equation.to_string(),
        span,
        construct: construct.into(),
        detail: detail.into(),
    }
}

/// Lower a top-level equation callable into a pruned kernel program.
pub(crate) fn lower(f: &Rc<FuncVal>, resolve: Resolver<'_>) -> Result<Program, KernelError> {
    let FuncBody::Block(def) = &f.body else {
        return Err(KernelError::NotEquation {
            detail: "only a top-level `equation` compiles to a kernel (not a local, composed, or builtin callable)".into(),
        });
    };
    match f.scope_table() {
        Some(table) => lower_def(def, &|name| table.get(name).cloned()),
        None => lower_def(def, resolve),
    }
}

/// Lower an equation definition into a pruned kernel program.
pub(crate) fn lower_def(
    def: &Rc<EquationDef>,
    resolve: Resolver<'_>,
) -> Result<Program, KernelError> {
    lower_def_bounded(def, resolve, None)
}

pub(crate) fn lower_def_bounded(
    def: &Rc<EquationDef>,
    resolve: Resolver<'_>,
    work_limit: Option<usize>,
) -> Result<Program, KernelError> {
    if work_limit.is_some_and(|limit| def.params.len() > limit) {
        return Err(unsupported(
            &def.name,
            def.span,
            "lowering work budget",
            "parameter count exceeds the explicit backend work limit",
        ));
    }
    if def.params.is_empty() {
        return Err(KernelError::NotF64Lane {
            equation: def.name.clone(),
            param: None,
            span: def.span,
        });
    }
    let mut lanes = Vec::with_capacity(def.params.len());
    for p in &def.params {
        match lane_param(p.ty.as_ref()) {
            Some(lane) => lanes.push(lane),
            None => {
                return Err(KernelError::NotF64Lane {
                    equation: def.name.clone(),
                    param: Some(p.name.clone()),
                    span: p.span,
                })
            }
        }
    }
    let mut lw = Lowerer {
        resolve,
        program_scope: None,
        nodes: Vec::new(),
        keys: HashMap::new(),
        min_lens: Vec::new(),
        overlay: HashMap::new(),
        resolved: HashSet::new(),
        stack: Vec::new(),
        work_remaining: work_limit,
    };
    let mut scalar_count = 0u32;
    let mut args = Vec::with_capacity(lanes.len());
    for lane in &lanes {
        args.push(match lane {
            LaneParam::Scalar => {
                scalar_count += 1;
                Val::Scalar(lw.push(Node::Scalar(scalar_count - 1)))
            }
            LaneParam::Vector => {
                lw.min_lens.push(0);
                Val::VecParam(lw.min_lens.len() as u32 - 1)
            }
        });
    }
    let result = lw.block(def, args)?;
    let (outputs, shape) = match result {
        Val::Scalar(id) => (vec![id], ResultShape::Scalar),
        Val::Elems(items, kind) => {
            let ids = items
                .iter()
                .map(|item| match item {
                    Val::Scalar(id) => Ok(*id),
                    _ => Err(unsupported(
                        &def.name,
                        def.span,
                        "nested list result",
                        "a kernel returns a scalar or a flat list of scalars",
                    )),
                })
                .collect::<Result<Vec<_>, _>>()?;
            let n = ids.len();
            (
                ids,
                match kind {
                    ListKind::List => ResultShape::List(n),
                    ListKind::Vector => ResultShape::Vector(n),
                },
            )
        }
        Val::VecParam(_) => {
            return Err(unsupported(
                &def.name,
                def.span,
                "whole-vector result",
                "returning a vector parameter itself has no compile-time length; return a list of its elements",
            ))
        }
    };
    Ok(Program {
        name: def.name.clone(),
        params: lanes,
        scalar_count: scalar_count as usize,
        min_vector_lens: lw.min_lens,
        nodes: lw.nodes,
        outputs,
        shape,
    }
    .prune())
}

impl<'r> Lowerer<'r> {
    /// Hash-consed node insertion: identical pure operations share a node.
    fn push(&mut self, node: Node) -> NodeId {
        let key = node.key();
        if let Some(id) = self.keys.get(&key) {
            return *id;
        }
        let id = self.nodes.len() as NodeId;
        self.nodes.push(node);
        self.keys.insert(key, id);
        id
    }

    fn konst(&mut self, value: f64) -> Val {
        Val::Scalar(self.push(Node::Const(value)))
    }

    fn enter(&mut self, owner: &str, name: &str, span: Span) -> Result<(), KernelError> {
        if self.stack.iter().any(|n| n == name) || self.stack.len() >= MAX_INLINE_DEPTH {
            return Err(unsupported(
                owner,
                span,
                format!("recursive call to `{name}`"),
                "kernels inline every call, so recursion is outside the fragment",
            ));
        }
        self.stack.push(name.to_string());
        Ok(())
    }

    fn block(&mut self, def: &EquationDef, args: Vec<Val>) -> Result<Val, KernelError> {
        self.enter(&def.name, &format!("{}@{:p}", def.name, def), def.span)?;
        let mut scope: HashMap<String, Val> = def
            .params
            .iter()
            .map(|p| p.name.clone())
            .zip(args)
            .collect();
        // `None` = the interpreter's `Bool(true)` (no item value yet, or a
        // local function definition was the last item).
        let mut last: Option<Val> = None;
        for item in &def.body {
            self.charge(&def.name, item.span)?;
            match &item.kind {
                EqItemKind::Define {
                    name,
                    params: None,
                    expr,
                } => {
                    let value = self.expr(&def.name, expr, &scope)?;
                    scope.insert(name.clone(), value.clone());
                    last = Some(value);
                }
                EqItemKind::Define {
                    name,
                    params: Some(params),
                    expr,
                } => {
                    if self.resolved.contains(name) {
                        return Err(unsupported(
                            &def.name,
                            item.span,
                            format!("local function `{name}`"),
                            "it shadows a callee an earlier call already resolved, so resolution would differ between calls",
                        ));
                    }
                    let f = Rc::new(FuncVal {
                        params: params.iter().map(|p| p.name.clone()).collect(),
                        param_types: params.iter().map(|p| p.ty.clone()).collect(),
                        ret: None,
                        body: FuncBody::Expr(Rc::new(expr.clone())),
                        captures: Rc::new(std::collections::BTreeMap::new()),
                        scope: None,
                    });
                    let mut captures = HashMap::new();
                    sema_core::math_ast::visit_names(expr, &f.params, &mut |name, _, bound, _| {
                        if !bound {
                            if let Some(value) = scope.get(name) {
                                captures.insert(name.to_string(), value.clone());
                            }
                        }
                    });
                    self.overlay
                        .insert(name.clone(), (f, def.name.clone(), Rc::new(captures)));
                    last = None;
                }
                EqItemKind::Return(expr) => {
                    let value = self.expr(&def.name, expr, &scope)?;
                    self.stack.pop();
                    return Ok(value);
                }
                EqItemKind::Expr(expr) => last = Some(self.expr(&def.name, expr, &scope)?),
            }
        }
        self.stack.pop();
        last.ok_or_else(|| {
            unsupported(
                &def.name,
                def.span,
                "non-numeric result",
                "the equation's value is `true` (its last item defines a local function)",
            )
        })
    }

    fn scalar(
        &mut self,
        owner: &str,
        e: &MathExpr,
        scope: &HashMap<String, Val>,
        what: &str,
    ) -> Result<NodeId, KernelError> {
        match self.expr(owner, e, scope)? {
            Val::Scalar(id) => Ok(id),
            _ => Err(unsupported(
                owner,
                e.span,
                format!("vector operand of {what}"),
                "kernels compute on scalars; read elements with a constant index",
            )),
        }
    }

    fn charge(&mut self, owner: &str, span: Span) -> Result<(), KernelError> {
        if let Some(remaining) = &mut self.work_remaining {
            if *remaining == 0 {
                return Err(unsupported(
                    owner,
                    span,
                    "lowering work budget",
                    "explicit backend work limit exceeded before IR generation",
                ));
            }
            *remaining -= 1;
        }
        Ok(())
    }

    fn expr(
        &mut self,
        owner: &str,
        e: &MathExpr,
        scope: &HashMap<String, Val>,
    ) -> Result<Val, KernelError> {
        self.charge(owner, e.span)?;
        if let Some(literal) = f64_literal(&e.kind) {
            let value = literal.map_err(|error| {
                unsupported(owner, e.span, "numeric literal", error.to_string())
            })?;
            return Ok(self.konst(value));
        }
        match &e.kind {
            MathKind::Infinity => Ok(self.konst(f64::INFINITY)),
            MathKind::Name(name) => {
                if let Some(value) = scope.get(name) {
                    return Ok(value.clone());
                }
                if let Some(value) = constant(name) {
                    return Ok(self.konst(value));
                }
                let detail = if matches!(name.as_str(), "imaginary_unit" | "ⅈ") {
                    "complex values are outside the f64 kernel fragment".to_string()
                } else if self.overlay.contains_key(name) || (self.resolve)(name).is_some() {
                    "an equation used as a value (not called)".to_string()
                } else {
                    "undefined name".to_string()
                };
                Err(unsupported(owner, e.span, format!("name `{name}`"), detail))
            }
            MathKind::Index { obj, index } => {
                let base = self.expr(owner, obj, scope)?;
                let MathKind::Int(k) = index.kind else {
                    return Err(unsupported(
                        owner,
                        index.span,
                        "non-literal index",
                        "kernels read vectors at constant integer-literal indices",
                    ));
                };
                let k = usize::try_from(k)
                    .map_err(|_| unsupported(owner, index.span, "negative index", ""))?;
                match base {
                    Val::VecParam(v) => {
                        let index = u32::try_from(k).map_err(|_| {
                            unsupported(owner, index.span, "index", "index exceeds u32")
                        })?;
                        let need = &mut self.min_lens[v as usize];
                        *need = (*need).max(k + 1);
                        Ok(Val::Scalar(self.push(Node::Elem { vector: v, index })))
                    }
                    Val::Elems(items, _) => items.get(k).cloned().ok_or_else(|| {
                        unsupported(
                            owner,
                            index.span,
                            format!("index {k}"),
                            format!("out of range for a list of length {}", items.len()),
                        )
                    }),
                    Val::Scalar(_) => Err(unsupported(owner, e.span, "indexing a scalar", "")),
                }
            }
            MathKind::Unary { op, expr } => {
                let what = match op {
                    MathUnary::Neg => "unary minus",
                    MathUnary::Sqrt => "√",
                    MathUnary::Cbrt => "∛",
                    MathUnary::Not => {
                        return Err(unsupported(
                            owner,
                            e.span,
                            "logical `not`",
                            "booleans are outside the f64 kernel fragment",
                        ))
                    }
                };
                let a = self.scalar(owner, expr, scope, what)?;
                Ok(Val::Scalar(match op {
                    MathUnary::Neg => self.push(Node::Neg(a)),
                    MathUnary::Sqrt => self.push(Node::Sqrt(a)),
                    MathUnary::Cbrt => {
                        let (name, f) = sema_math::scientific_unary("cbrt").ok_or_else(|| {
                            unsupported(
                                owner,
                                e.span,
                                "cube root",
                                "cbrt is missing from the scientific function table",
                            )
                        })?;
                        self.push(Node::Call1(Fn1 { name, f }, a))
                    }
                    MathUnary::Not => unreachable!("rejected above"),
                }))
            }
            MathKind::Abs(inner) => {
                let a = self.scalar(owner, inner, scope, "|x|")?;
                Ok(Val::Scalar(self.push(Node::Abs(a))))
            }
            MathKind::Binary { op, left, right } => self.binary(owner, e, *op, left, right, scope),
            MathKind::Call { func, args } => {
                let MathKind::Name(name) = &func.kind else {
                    return Err(unsupported(
                        owner,
                        func.span,
                        "computed or namespaced callee",
                        "kernels call equations and builtins by name",
                    ));
                };
                self.call(owner, e.span, name, args, scope)
            }
            MathKind::List(items) => {
                let values = items
                    .iter()
                    .map(|item| self.expr(owner, item, scope))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Val::Elems(Rc::new(values), ListKind::List))
            }
            other => Err(unsupported(
                owner,
                e.span,
                construct_name(other),
                "outside the f64 kernel fragment",
            )),
        }
    }

    fn binary(
        &mut self,
        owner: &str,
        e: &MathExpr,
        op: MathBin,
        left: &MathExpr,
        right: &MathExpr,
        scope: &HashMap<String, Val>,
    ) -> Result<Val, KernelError> {
        let symbol = match op {
            MathBin::Add => "+",
            MathBin::Sub => "-",
            MathBin::Mul => "*",
            MathBin::Div => "/",
            MathBin::Pow => "^",
            MathBin::Eq | MathBin::Ne | MathBin::Lt | MathBin::Le | MathBin::Gt | MathBin::Ge => {
                return Err(unsupported(
                    owner,
                    e.span,
                    format!("comparison {op:?}"),
                    "the equation language has no conditional form, so a comparison cannot contribute to a numeric kernel result",
                ))
            }
            other => return Err(unsupported(owner, e.span, format!("operator {other:?}"), "outside the f64 kernel fragment")),
        };
        let a = self.scalar(owner, left, scope, symbol)?;
        let b = self.scalar(owner, right, scope, symbol)?;
        Ok(Val::Scalar(self.push(match op {
            MathBin::Add => Node::Add(a, b),
            MathBin::Sub => Node::Sub(a, b),
            MathBin::Mul => Node::Mul(a, b),
            MathBin::Div => Node::Div(a, b),
            MathBin::Pow => Node::Call2(
                Fn2 {
                    name: "pow",
                    f: sema_math::native::F64_POW,
                },
                a,
                b,
            ),
            _ => unreachable!("filtered above"),
        })))
    }

    fn call(
        &mut self,
        owner: &str,
        span: Span,
        name: &str,
        args: &[MathExpr],
        scope: &HashMap<String, Val>,
    ) -> Result<Val, KernelError> {
        // 1. User-defined callables: block-local definitions, then program
        //    equations (the `EvalCtx::func` order).
        let callee = match self.overlay.get(name) {
            Some((f, defined_in, captures)) => {
                Some((f.clone(), defined_in.clone(), Some(captures.clone())))
            }
            None => {
                let function = match &self.program_scope {
                    Some(table) => table.get(name).cloned(),
                    None => (self.resolve)(name),
                };
                function.map(|f| {
                    self.resolved.insert(name.to_string());
                    (f, name.to_string(), None)
                })
            }
        };
        if let Some((f, defined_in, captures)) = callee {
            let values = args
                .iter()
                .map(|a| self.expr(owner, a, scope))
                .collect::<Result<Vec<_>, _>>()?;
            return self.inline(
                owner,
                span,
                name,
                &defined_in,
                &f,
                values,
                captures.as_deref(),
            );
        }
        // 2. Builtins (a variable never holds a callable inside a kernel).
        let scalars = |lw: &mut Self| -> Result<Vec<NodeId>, KernelError> {
            args.iter()
                .map(|a| lw.scalar(owner, a, scope, &format!("`{name}`")))
                .collect()
        };
        let arity = |n: usize| -> Result<(), KernelError> {
            if args.len() == n {
                Ok(())
            } else {
                Err(unsupported(
                    owner,
                    span,
                    format!("call to `{name}`"),
                    format!("expects {n} argument(s), got {}", args.len()),
                ))
            }
        };
        if let Some((canonical, f)) = sema_math::scientific_unary(name) {
            arity(1)?;
            let a = scalars(self)?[0];
            return Ok(Val::Scalar(self.push(match canonical {
                "sqrt" => Node::Sqrt(a),
                "abs" => Node::Abs(a),
                _ => Node::Call1(Fn1 { name: canonical, f }, a),
            })));
        }
        let node = match name {
            "atan2" | "hypot" => {
                arity(2)?;
                let v = scalars(self)?;
                let f = if name == "atan2" {
                    sema_math::native::F64_ATAN2
                } else {
                    sema_math::native::F64_HYPOT
                };
                Node::Call2(Fn2 { name: if name == "atan2" { "atan2" } else { "hypot" }, f }, v[0], v[1])
            }
            "min" | "max" if !args.is_empty() => {
                let v = scalars(self)?;
                let f = Fn2 {
                    name: if name == "min" { "min" } else { "max" },
                    f: if name == "min" {
                        sema_math::native::F64_MIN
                    } else {
                        sema_math::native::F64_MAX
                    },
                };
                let mut acc = v[0];
                for &next in &v[1..] {
                    acc = self.push(Node::Call2(f, acc, next));
                }
                return Ok(Val::Scalar(acc));
            }
            "floor" | "ceil" | "round" | "trunc" => {
                arity(1)?;
                let a = scalars(self)?[0];
                match name {
                    "floor" => Node::Floor(a),
                    "ceil" => Node::Ceil(a),
                    "round" => Node::Nearest(a),
                    _ => Node::Trunc(a),
                }
            }
            _ => {
                return Err(unsupported(
                    owner,
                    span,
                    format!("call to `{name}`"),
                    "not an f64-lane equation or a kernel builtin (elementary functions, atan2, hypot, min, max, floor, ceil, round, trunc)",
                ))
            }
        };
        Ok(Val::Scalar(self.push(node)))
    }

    fn inline(
        &mut self,
        owner: &str,
        span: Span,
        name: &str,
        defined_in: &str,
        f: &Rc<FuncVal>,
        values: Vec<Val>,
        captures: Option<&HashMap<String, Val>>,
    ) -> Result<Val, KernelError> {
        if values.len() != f.params.len() {
            return Err(unsupported(
                owner,
                span,
                format!("call to `{name}`"),
                format!(
                    "expects {} argument(s), got {}",
                    f.params.len(),
                    values.len()
                ),
            ));
        }
        match &f.body {
            FuncBody::Block(def) => {
                if !sema_math::native::is_f64_lane(&def.params) {
                    return Err(unsupported(
                        owner,
                        span,
                        format!("call to `{name}`"),
                        format!("`{name}` is not an f64-lane equation (annotate every parameter `f64` or `Vec[f64]`)"),
                    ));
                }
                let coerced = def
                    .params
                    .iter()
                    .zip(values)
                    .map(|(p, v)| {
                        coerce(
                            owner,
                            span,
                            v,
                            p.ty.as_ref(),
                            &format!("argument `{}` of `{name}`", p.name),
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                // Report recursion at the call site (not the callee header).
                self.enter(owner, &format!("{}@{:p}", def.name, Rc::as_ptr(def)), span)?;
                self.stack.pop();
                let saved_scope = f
                    .scope_table()
                    .map(|table| self.program_scope.replace(table));
                let saved_overlay = std::mem::take(&mut self.overlay);
                let saved_resolved = std::mem::take(&mut self.resolved);
                let value = self.block(def, coerced);
                self.overlay = saved_overlay;
                self.resolved = saved_resolved;
                if let Some(scope) = saved_scope {
                    self.program_scope = scope;
                }
                let value = value?;
                coerce(
                    owner,
                    span,
                    value,
                    def.ret.as_ref(),
                    &format!("return value of `{name}`"),
                )
            }
            FuncBody::Expr(expr) => {
                let mut scope = HashMap::new();
                if let Some(captures) = captures {
                    scope.extend(
                        captures
                            .iter()
                            .map(|(name, value)| (name.clone(), value.clone())),
                    );
                }
                for ((param, ty), value) in f.params.iter().zip(&f.param_types).zip(values) {
                    let value = coerce(
                        owner,
                        span,
                        value,
                        ty.as_ref(),
                        &format!("argument `{param}` of `{name}`"),
                    )?;
                    scope.insert(param.clone(), value);
                }
                self.enter(owner, &format!("{name}@{:p}", Rc::as_ptr(f)), span)?;
                let value = self.expr(defined_in, expr, &scope)?;
                self.stack.pop();
                coerce(
                    owner,
                    span,
                    value,
                    f.ret.as_ref(),
                    &format!("return value of `{name}`"),
                )
            }
            _ => Err(unsupported(
                owner,
                span,
                format!("call to `{name}`"),
                "a composed or builtin callable value",
            )),
        }
    }
}

/// Static mirror of the interpreter's annotation coercion
/// (`coerce_equation_annotation`) over kernel values.
fn coerce(
    owner: &str,
    span: Span,
    value: Val,
    ty: Option<&Type>,
    position: &str,
) -> Result<Val, KernelError> {
    let Some(Type {
        kind: TypeKind::Named { path, .. },
        ..
    }) = ty
    else {
        return Ok(value);
    };
    let Some(name) = path.last().map(String::as_str) else {
        return Ok(value);
    };
    let reject = |why: &str| -> Result<Val, KernelError> {
        Err(unsupported(
            owner,
            span,
            format!("{position} annotated `{name}`"),
            why.to_string(),
        ))
    };
    match name {
        "Vec" | "Vector" => match value {
            Val::VecParam(_) => Ok(value),
            Val::Elems(items, _) if items.iter().all(|i| matches!(i, Val::Scalar(_))) => {
                Ok(Val::Elems(items, ListKind::Vector))
            }
            _ => reject("the value is not a dense real vector, which the annotation rejects"),
        },
        "f64" | "float" => match value {
            Val::Scalar(_) => Ok(value),
            _ => reject("a vector does not coerce to a scalar"),
        },
        "list" => match value {
            Val::Elems(_, ListKind::List) => Ok(value),
            _ => reject("the value is not a list"),
        },
        "Approx" | "Matrix" | "QQ" | "Rational" | "rational" | "int" | "i64" | "bool" | "Truth"
        | "str" => reject("an f64 value does not satisfy this annotation"),
        _ => Ok(value),
    }
}

/// The f64 constants every equation scope opens with (`constant_vars`).
fn constant(name: &str) -> Option<f64> {
    Some(match name {
        "pi" | "π" => std::f64::consts::PI,
        "e" | "ℯ" => std::f64::consts::E,
        "tau" | "τ" => std::f64::consts::TAU,
        "inf" | "infinity" => f64::INFINITY,
        _ => return None,
    })
}

fn construct_name(kind: &MathKind) -> String {
    match kind {
        MathKind::Bool(_) => "boolean literal".into(),
        MathKind::Str(s) => format!("symbolic variable \"{s}\" (CAS)"),
        MathKind::Attr { name, .. } => format!("field access `.{name}`"),
        MathKind::Tuple(_) => "tuple".into(),
        MathKind::SetLit(_) | MathKind::SetBuilder { .. } => "set".into(),
        MathKind::Range { .. } => "range".into(),
        MathKind::Interval { .. } => "interval".into(),
        MathKind::Norm { .. } => "norm ‖x‖".into(),
        MathKind::Inner(..) => "inner product ⟨x, y⟩".into(),
        MathKind::BigOp { .. } => "big operator (Σ/Π/⋃/⋂)".into(),
        MathKind::Integral { .. } => "integral ∫".into(),
        MathKind::Quant { .. } => "quantifier".into(),
        MathKind::Opt { .. } => "optimization operator".into(),
        MathKind::Diff { .. } => "differential operator".into(),
        MathKind::Limit { .. } => "limit".into(),
        MathKind::Transpose(_) => "transpose".into(),
        MathKind::Factorial(_) => "factorial".into(),
        other => format!("{other:?}").chars().take(40).collect(),
    }
}
