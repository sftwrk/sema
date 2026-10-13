//! Symbolic derivative of an f64-lane equation as a new f64-lane equation
//! (LANGUAGE §5.28 "Native kernels", D159).
//!
//! `diff(U, "r")` with an equation `U` lowers `U`'s body (locals and calls to
//! other f64-lane equations inlined) to a [`Sym`], differentiates it with
//! `Sym::diff` (product/chain/power rules, then `simplify`), and lowers the
//! result back into an equation with `U`'s exact signature. The derivative is
//! therefore an ordinary f64-lane equation: the interpreter evaluates it and
//! `sema-kernel` compiles it under the same bit-identity rule as any other.
//!
//! Literals and constants enter the CAS as the exact rational value of the
//! `f64` they denote in the f64 lane, so the derivative is the exact
//! derivative of the function the equation actually computes (up to the
//! rounding of evaluating it).

use std::collections::BTreeMap;
use std::rc::Rc;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive};
use sema_core::ast::{Type, TypeKind};
use sema_core::math_ast::{
    EqItem, EqItemKind, EquationDef, MathBin, MathExpr, MathKind, MathUnary,
};
use sema_core::span::Span;

use crate::native::{f64_literal, func_is_f64_lane, lane_param, LaneParam, Resolver};
use crate::symbolic::Sym;
use crate::value::{FuncBody, FuncVal, MathError};

type R<T> = Result<T, MathError>;

const MAX_INLINE_DEPTH: usize = 64;

/// `diff(eq, var)` for an f64-lane equation: the derivative equation.
pub fn derive_equation(f: &FuncVal, var: &str, resolve: Resolver<'_>) -> R<Rc<EquationDef>> {
    let FuncBody::Block(def) = &f.body else {
        return Err(domain(
            "diff(equation, variable) needs a top-level equation, not a local or composed callable",
        ));
    };
    if !func_is_f64_lane(&f.param_types) {
        return Err(domain(&format!(
            "diff({}, \"{var}\") needs an f64-lane equation: annotate every parameter `f64`",
            def.name
        )));
    }
    if def
        .params
        .iter()
        .any(|p| lane_param(p.ty.as_ref()) == Some(LaneParam::Vector))
    {
        return Err(domain(&format!(
            "diff({}, \"{var}\") supports scalar `f64` parameters only",
            def.name
        )));
    }
    if !def.params.iter().any(|p| p.name == var) {
        return Err(domain(&format!(
            "diff({}, \"{var}\"): `{var}` is not a parameter of `{}`",
            def.name, def.name
        )));
    }
    let mut lower = Lower {
        resolve,
        depth: 0,
        program_scope: f.scope_table(),
    };
    let env: BTreeMap<String, Sym> = def
        .params
        .iter()
        .map(|p| (p.name.clone(), Sym::var(&p.name)))
        .collect();
    let body = lower.items(&def.name, &def.body, env)?;
    let derivative = body.diff(var).map_err(|msg| domain(&msg))?;
    let span = def.span;
    let expr = emit(&derivative, span)?;
    Ok(Rc::new(EquationDef {
        span,
        pub_: false,
        name: format!("d{}_d{var}", def.name),
        params: def.params.clone(),
        ret: Some(Type {
            span,
            kind: TypeKind::Named {
                path: vec!["f64".into()],
                args: Vec::new(),
            },
        }),
        body: vec![EqItem {
            span,
            kind: EqItemKind::Return(expr),
        }],
    }))
}

fn domain(msg: &str) -> MathError {
    MathError::DomainError {
        msg: msg.to_string(),
    }
}

fn exact_f64(x: f64, what: &str) -> R<Sym> {
    BigRational::from_float(x)
        .map(Sym::Exact)
        .ok_or_else(|| domain(&format!("diff: {what} is not a finite real ({x})")))
}

struct Lower<'a> {
    resolve: Resolver<'a>,
    depth: usize,
    program_scope: Option<Rc<crate::eval::FuncTable>>,
}

/// A block-local function definition (`g(x) := expr`).
struct LocalFn<'e> {
    params: Vec<String>,
    expr: &'e MathExpr,
    captures: BTreeMap<String, Sym>,
}

impl<'a> Lower<'a> {
    fn items(&mut self, owner: &str, items: &[EqItem], mut env: BTreeMap<String, Sym>) -> R<Sym> {
        let mut locals: BTreeMap<String, LocalFn<'_>> = BTreeMap::new();
        let mut last = None;
        for item in items {
            match &item.kind {
                EqItemKind::Define {
                    name,
                    params: None,
                    expr,
                } => {
                    let value = self.expr(owner, expr, &env, &locals)?;
                    env.insert(name.clone(), value.clone());
                    last = Some(value);
                }
                EqItemKind::Define {
                    name,
                    params: Some(params),
                    expr,
                } => {
                    let bound: Vec<String> =
                        params.iter().map(|param| param.name.clone()).collect();
                    let mut captures = BTreeMap::new();
                    sema_core::math_ast::visit_names(expr, &bound, &mut |name, _, is_bound, _| {
                        if !is_bound {
                            if let Some(value) = env.get(name) {
                                captures.insert(name.to_string(), value.clone());
                            }
                        }
                    });
                    locals.insert(
                        name.clone(),
                        LocalFn {
                            params: params.iter().map(|p| p.name.clone()).collect(),
                            expr,
                            captures,
                        },
                    );
                }
                EqItemKind::Return(expr) => return self.expr(owner, expr, &env, &locals),
                EqItemKind::Expr(expr) => last = Some(self.expr(owner, expr, &env, &locals)?),
            }
        }
        last.ok_or_else(|| {
            domain(&format!(
                "diff: equation `{owner}` has no value to differentiate"
            ))
        })
    }

    fn expr(
        &mut self,
        owner: &str,
        e: &MathExpr,
        env: &BTreeMap<String, Sym>,
        locals: &BTreeMap<String, LocalFn<'_>>,
    ) -> R<Sym> {
        if let Some(value) = f64_literal(&e.kind) {
            return exact_f64(value?, "a literal");
        }
        match &e.kind {
            MathKind::Name(name) => match env.get(name) {
                Some(value) => Ok(value.clone()),
                None => match crate::eval::constant_vars()
                    .get(name)
                    .and_then(|v| match v {
                        crate::value::MathValue::Num(x) => Some(*x),
                        _ => None,
                    }) {
                    Some(x) => exact_f64(x, &format!("constant `{name}`")),
                    None => Err(domain(&format!(
                        "diff: `{name}` is not a scalar in `{owner}`"
                    ))),
                },
            },
            MathKind::Unary { op, expr } => {
                let a = self.expr(owner, expr, env, locals)?;
                match op {
                    MathUnary::Neg => Ok(Sym::neg(a)),
                    MathUnary::Sqrt => Sym::checked_func("sqrt", a).map_err(|m| domain(&m)),
                    MathUnary::Cbrt => Sym::checked_func("cbrt", a).map_err(|m| domain(&m)),
                    MathUnary::Not => Err(domain("diff: logical `not` is not differentiable")),
                }
            }
            MathKind::Abs(inner) => {
                let a = self.expr(owner, inner, env, locals)?;
                Sym::checked_func("abs", a).map_err(|m| domain(&m))
            }
            MathKind::Binary { op, left, right } => {
                let l = self.expr(owner, left, env, locals)?;
                let r = self.expr(owner, right, env, locals)?;
                match op {
                    MathBin::Add => Sym::checked_add(l, r),
                    MathBin::Sub => Sym::checked_sub(l, r),
                    MathBin::Mul => Sym::checked_mul(l, r),
                    MathBin::Div => Sym::checked_div(l, r),
                    MathBin::Pow => Sym::checked_pow(l, r),
                    other => Err(domain(&format!(
                        "diff: operator {other:?} in `{owner}` is not differentiable"
                    ))),
                }
            }
            MathKind::Call { func, args } => {
                let MathKind::Name(name) = &func.kind else {
                    return Err(domain(&format!("diff: computed callee in `{owner}`")));
                };
                let values = args
                    .iter()
                    .map(|a| self.expr(owner, a, env, locals))
                    .collect::<R<Vec<_>>>()?;
                if let Some(local) = locals.get(name) {
                    return self.inline(
                        name,
                        &local.params,
                        |lower, mut env| {
                            for (name, value) in &local.captures {
                                env.entry(name.clone()).or_insert_with(|| value.clone());
                            }
                            lower.expr(name, local.expr, &env, locals)
                        },
                        values,
                    );
                }
                let callee = match &self.program_scope {
                    Some(table) => table.get(name).cloned(),
                    None => (self.resolve)(name),
                };
                if let Some(callee) = callee {
                    return self.call(name, &callee, values);
                }
                if let Some((canonical, _)) = crate::eval::scientific_unary(name) {
                    let [arg] = <[Sym; 1]>::try_from(values).map_err(|_| {
                        domain(&format!("diff: `{name}` takes exactly one argument"))
                    })?;
                    return Sym::checked_func(canonical, arg).map_err(|m| domain(&m));
                }
                Err(domain(&format!(
                    "diff: `{name}` in `{owner}` has no symbolic derivative"
                )))
            }
            _ => Err(domain(&format!(
                "diff: this construct in `{owner}` is outside the differentiable scalar fragment"
            ))),
        }
    }

    fn call(&mut self, name: &str, callee: &Rc<FuncVal>, values: Vec<Sym>) -> R<Sym> {
        match &callee.body {
            FuncBody::Block(def) => {
                if !func_is_f64_lane(&callee.param_types)
                    || def
                        .params
                        .iter()
                        .any(|p| lane_param(p.ty.as_ref()) != Some(LaneParam::Scalar))
                {
                    return Err(domain(&format!(
                        "diff: callee `{name}` is not a scalar f64-lane equation"
                    )));
                }
                let def = def.clone();
                let saved = callee
                    .scope_table()
                    .map(|table| self.program_scope.replace(table));
                let result = self.inline(
                    name,
                    &callee.params,
                    |lower, env| lower.items(&def.name, &def.body, env),
                    values,
                );
                if let Some(scope) = saved {
                    self.program_scope = scope;
                }
                result
            }
            FuncBody::Expr(expr) => {
                let expr = expr.clone();
                self.inline(
                    name,
                    &callee.params,
                    |lower, env| lower.expr(name, &expr, &env, &BTreeMap::new()),
                    values,
                )
            }
            _ => Err(domain(&format!(
                "diff: callee `{name}` is not differentiable"
            ))),
        }
    }

    fn inline(
        &mut self,
        name: &str,
        params: &[String],
        body: impl FnOnce(&mut Self, BTreeMap<String, Sym>) -> R<Sym>,
        values: Vec<Sym>,
    ) -> R<Sym> {
        if params.len() != values.len() {
            return Err(domain(&format!(
                "diff: `{name}` expects {} arguments, got {}",
                params.len(),
                values.len()
            )));
        }
        if self.depth >= MAX_INLINE_DEPTH {
            return Err(domain(&format!(
                "diff: call depth through `{name}` exceeds {MAX_INLINE_DEPTH} (recursion?)"
            )));
        }
        self.depth += 1;
        let env = params.iter().cloned().zip(values).collect();
        let out = body(self, env);
        self.depth -= 1;
        out
    }
}

// ---- Sym → equation AST ---------------------------------------------------

fn node(span: Span, kind: MathKind) -> MathExpr {
    MathExpr { span, kind }
}

fn bin(span: Span, op: MathBin, l: MathExpr, r: MathExpr) -> MathExpr {
    node(
        span,
        MathKind::Binary {
            op,
            left: Box::new(l),
            right: Box::new(r),
        },
    )
}

fn integer(span: Span, value: &BigInt) -> MathExpr {
    let magnitude = value.abs();
    let lit = match magnitude.to_i64() {
        Some(n) => node(span, MathKind::Int(n)),
        None => node(span, MathKind::BigInt(magnitude.to_string())),
    };
    if value.is_negative() {
        node(
            span,
            MathKind::Unary {
                op: MathUnary::Neg,
                expr: Box::new(lit),
            },
        )
    } else {
        lit
    }
}

fn rational(span: Span, q: &BigRational) -> MathExpr {
    if q.is_integer() {
        return integer(span, q.numer());
    }
    let positive = bin(
        span,
        MathBin::Div,
        integer(span, &q.numer().abs()),
        integer(span, q.denom()),
    );
    if q.is_negative() {
        node(
            span,
            MathKind::Unary {
                op: MathUnary::Neg,
                expr: Box::new(positive),
            },
        )
    } else {
        positive
    }
}

fn emit(s: &Sym, span: Span) -> R<MathExpr> {
    Ok(match s {
        Sym::Exact(q) => rational(span, q),
        Sym::Approx(x) => {
            if !x.is_finite() {
                return Err(domain(&format!(
                    "diff: derivative has a non-finite coefficient {x}"
                )));
            }
            let lit = node(span, MathKind::Decimal(format!("{:e}", x.abs())));
            if x.is_sign_negative() {
                node(
                    span,
                    MathKind::Unary {
                        op: MathUnary::Neg,
                        expr: Box::new(lit),
                    },
                )
            } else {
                lit
            }
        }
        Sym::Var(name) => node(span, MathKind::Name(name.clone())),
        Sym::Add(terms) => {
            let mut iter = terms.iter();
            let first = iter.next().map(|t| emit(t, span)).transpose()?;
            let mut acc = first.unwrap_or_else(|| node(span, MathKind::Int(0)));
            for term in iter {
                acc = match negated(term) {
                    Some(positive) => bin(span, MathBin::Sub, acc, emit(&positive, span)?),
                    None => bin(span, MathBin::Add, acc, emit(term, span)?),
                };
            }
            acc
        }
        Sym::Mul(factors) => {
            let mut numerator = Vec::new();
            let mut denominator = Vec::new();
            for factor in factors {
                match factor {
                    Sym::Pow(base, exponent)
                        if exponent.exact_value().is_some_and(|e| e.is_negative()) =>
                    {
                        let e = -exponent.exact_value().expect("checked exact").clone();
                        denominator.push(power(base, &Sym::Exact(e), span)?);
                    }
                    other => numerator.push(emit(other, span)?),
                }
            }
            let num = product(numerator, span);
            if denominator.is_empty() {
                num
            } else {
                bin(span, MathBin::Div, num, product(denominator, span))
            }
        }
        Sym::Pow(base, exponent) => match exponent.exact_value() {
            Some(e) if e.is_negative() => bin(
                span,
                MathBin::Div,
                node(span, MathKind::Int(1)),
                power(base, &Sym::Exact(-e.clone()), span)?,
            ),
            _ => power(base, exponent, span)?,
        },
        Sym::Fun(name, arg) => node(
            span,
            MathKind::Call {
                func: Box::new(node(span, MathKind::Name(name.clone()))),
                args: vec![emit(arg, span)?],
            },
        ),
    })
}

/// `base ^ exponent` with a non-negative exponent; `x^(1/2)` emits `sqrt(x)`
/// and `x^1` emits `x`.
fn power(base: &Sym, exponent: &Sym, span: Span) -> R<MathExpr> {
    let b = emit(base, span)?;
    if let Some(e) = exponent.exact_value() {
        if e.is_one() {
            return Ok(b);
        }
        if *e == BigRational::new(BigInt::one(), BigInt::from(2)) {
            return Ok(node(
                span,
                MathKind::Unary {
                    op: MathUnary::Sqrt,
                    expr: Box::new(b),
                },
            ));
        }
    }
    Ok(bin(span, MathBin::Pow, b, emit(exponent, span)?))
}

fn product(factors: Vec<MathExpr>, span: Span) -> MathExpr {
    let mut iter = factors.into_iter();
    let first = iter.next().unwrap_or_else(|| node(span, MathKind::Int(1)));
    iter.fold(first, |acc, f| bin(span, MathBin::Mul, acc, f))
}

/// `-c·rest` with an exact negative leading coefficient → `c·rest`, so a sum
/// renders as a subtraction (`a + (-x)` and `a - x` are the same IEEE value).
fn negated(term: &Sym) -> Option<Sym> {
    match term {
        Sym::Exact(q) if q.is_negative() => Some(Sym::Exact(-q.clone())),
        Sym::Mul(factors) => match factors.first() {
            Some(Sym::Exact(q)) if q.is_negative() => {
                let c = -q.clone();
                let mut rest: Vec<Sym> = factors[1..].to_vec();
                if !c.is_one() {
                    rest.insert(0, Sym::Exact(c));
                }
                Some(match rest.len() {
                    0 => Sym::Exact(BigRational::one()),
                    1 => rest.pop().expect("one factor"),
                    _ => Sym::Mul(rest),
                })
            }
            _ => None,
        },
        _ => None,
    }
}
