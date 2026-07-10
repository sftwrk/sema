//! The equation evaluator (LANGUAGE §5.28): structural evaluation over
//! `MathValue`, native numeric kernels, and forward-mode dual-number autodiff
//! for `∇`/`∂`/`d`/jacobian/hessian/laplacian.

use std::collections::BTreeMap;
use std::rc::Rc;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};
use sema_core::math_ast::*;

use crate::matrix::*;
use crate::value::*;

const MAX_DOMAIN_ELEMENTS: i128 = 1_000_000;

pub enum ItemOutcome {
    Bound(String, MathValue),
    Returned(MathValue),
    Evaluated(MathValue),
}

pub struct EvalCtx {
    pub(crate) vars: BTreeMap<String, MathValue>,
    pub(crate) funcs: BTreeMap<String, Rc<FuncVal>>,
}

pub(crate) type R<T> = Result<T, MathError>;

impl EvalCtx {
    pub fn new() -> EvalCtx {
        let mut vars = BTreeMap::new();
        vars.insert("pi".into(), MathValue::Num(std::f64::consts::PI));
        vars.insert("e".into(), MathValue::Num(std::f64::consts::E));
        vars.insert("tau".into(), MathValue::Num(std::f64::consts::TAU));
        vars.insert("inf".into(), MathValue::Num(f64::INFINITY));
        EvalCtx {
            vars,
            funcs: BTreeMap::new(),
        }
    }

    /// Register a top-level equation as a callable.
    pub fn register(&mut self, def: &EquationDef) {
        self.funcs.insert(
            def.name.clone(),
            Rc::new(FuncVal {
                params: def.params.iter().map(|p| p.name.clone()).collect(),
                param_types: def.params.iter().map(|p| p.ty.clone()).collect(),
                ret: def.ret.clone(),
                body: FuncBody::Block(def.body.clone()),
            }),
        );
    }

    pub fn set_var(&mut self, name: &str, v: MathValue) {
        self.vars.insert(name.to_string(), v);
    }

    pub fn get_var(&self, name: &str) -> Option<MathValue> {
        self.vars.get(name).cloned()
    }

    /// Execute one equation-block/def item.
    pub fn run_item(&mut self, item: &EqItem) -> R<ItemOutcome> {
        match &item.kind {
            EqItemKind::Define {
                name,
                params: Some(ps),
                expr,
            } => {
                let f = Rc::new(FuncVal {
                    params: ps.iter().map(|p| p.name.clone()).collect(),
                    param_types: ps.iter().map(|p| p.ty.clone()).collect(),
                    ret: None,
                    body: FuncBody::Expr(expr.clone()),
                });
                self.funcs.insert(name.clone(), f);
                Ok(ItemOutcome::Bound(name.clone(), MathValue::Bool(true)))
            }
            EqItemKind::Define {
                name,
                params: None,
                expr,
            } => {
                let v = self.eval(expr)?;
                self.vars.insert(name.clone(), v.clone());
                Ok(ItemOutcome::Bound(name.clone(), v))
            }
            EqItemKind::Return(e) => Ok(ItemOutcome::Returned(self.eval(e)?)),
            EqItemKind::Expr(e) => Ok(ItemOutcome::Evaluated(self.eval(e)?)),
        }
    }

    /// Call a registered function by name.
    pub fn call(&mut self, name: &str, args: Vec<MathValue>) -> R<MathValue> {
        let f = self
            .funcs
            .get(name)
            .cloned()
            .ok_or_else(|| MathError::Undefined {
                name: name.to_string(),
            })?;
        self.apply(&f, args)
    }

    pub(crate) fn apply(&mut self, f: &Rc<FuncVal>, args: Vec<MathValue>) -> R<MathValue> {
        if args.len() != f.params.len() {
            return Err(MathError::ShapeError {
                expected: format!("{} equation arguments", f.params.len()),
                got: format!("{} arguments", args.len()),
            });
        }
        let args = f
            .params
            .iter()
            .zip(&f.param_types)
            .zip(args)
            .map(|((name, ty), value)| {
                coerce_equation_annotation(value, ty.as_ref(), &format!("argument `{name}`"))
            })
            .collect::<R<Vec<_>>>()?;
        // Functions are pure and self-contained: fresh var scope with params
        // bound, sharing the global function table + constants.
        let saved = std::mem::take(&mut self.vars);
        self.vars = EvalCtx::new().vars; // constants only
        for (p, a) in f.params.iter().zip(args.into_iter()) {
            self.vars.insert(p.clone(), a);
        }
        let out = (|| match &f.body {
            FuncBody::Expr(e) => self.eval(e),
            FuncBody::Block(items) => {
                let mut last = MathValue::Bool(true);
                let mut result = None;
                for it in items {
                    match self.run_item(it)? {
                        ItemOutcome::Returned(v) => {
                            result = Some(v);
                            break;
                        }
                        ItemOutcome::Bound(_, v) | ItemOutcome::Evaluated(v) => last = v,
                    }
                }
                Ok(result.unwrap_or(last))
            }
        })();
        self.vars = saved;
        out.and_then(|value| coerce_equation_annotation(value, f.ret.as_ref(), "return value"))
    }

    // ---- expression evaluation ---------------------------------------

    pub fn eval(&mut self, e: &MathExpr) -> R<MathValue> {
        match &e.kind {
            MathKind::Int(i) => Ok(MathValue::Int(*i)),
            // Oversized integer and decimal literals lower exactly: the only
            // text→number constructors for equations live in `value.rs` and
            // enforce the shared digit/bit ceilings (§5.28).
            MathKind::BigInt(text) => Ok(MathValue::exact(BigRational::from_integer(
                exact_integer_literal(text)?,
            ))),
            MathKind::Decimal(text) => Ok(MathValue::exact(exact_decimal_literal(text)?)),
            MathKind::Bool(b) => Ok(MathValue::Bool(*b)),
            // A string literal in an equation is a symbolic variable (§5.31).
            MathKind::Str(s) => Ok(MathValue::Sym(Rc::new(crate::symbolic::Sym::var(s)))),
            MathKind::Infinity => Ok(MathValue::Num(f64::INFINITY)),
            MathKind::Name(n) => self
                .vars
                .get(n)
                .cloned()
                .or_else(|| self.funcs.get(n).map(|f| MathValue::Func(f.clone())))
                .ok_or_else(|| MathError::Undefined { name: n.clone() }),
            MathKind::List(items) => Ok(MathValue::List(self.eval_all(items)?)),
            MathKind::Tuple(items) => Ok(MathValue::Tuple(self.eval_all(items)?)),
            MathKind::SetLit(items) => Ok(dedup_set(self.eval_all(items)?)),
            MathKind::Range { lo, hi } => {
                let (lo, hi) = (self.eval_int(lo)?, self.eval_int(hi)?);
                let elements = i128::from(hi) - i128::from(lo);
                if elements > MAX_DOMAIN_ELEMENTS {
                    return Err(MathError::ResourceLimit {
                        msg: format!(
                            "equation range has {elements} elements, exceeding the {MAX_DOMAIN_ELEMENTS}-element limit"
                        ),
                    });
                }
                Ok(MathValue::List((lo..hi).map(MathValue::Int).collect()))
            }
            MathKind::Interval { .. } => Err(MathError::DomainError {
                msg: "interval [a,b] is only valid as an optimization/binder domain".into(),
            }),
            MathKind::Index { obj, index } => {
                let base = self.eval(obj)?;
                let i = self.eval_int(index)? as usize;
                index_value(&base, i)
            }
            MathKind::Attr { name, .. } => Err(MathError::NotImplemented {
                atlas: "§23".into(),
                symbol: format!("struct field access `.{name}` in equations"),
            }),
            MathKind::Unary { op, expr } => self.eval_unary(*op, expr),
            MathKind::Binary { op, left, right } => self.eval_binary(*op, left, right),
            MathKind::Abs(x) => map_scientific_unary("abs", f64::abs, self.eval(x)?),
            MathKind::Norm { expr, p } => {
                let v = self.eval(expr)?.as_vector().ok_or(MathError::ShapeError {
                    expected: "vector".into(),
                    got: "non-vector".into(),
                })?;
                let p = match p {
                    Some(pe) => self.eval(pe)?,
                    None => MathValue::Int(2),
                };
                Ok(MathValue::Num(norm_p(&v, &p)))
            }
            MathKind::Inner(a, b) => {
                let (x, y) = (self.vec(a)?, self.vec(b)?);
                if x.len() != y.len() {
                    return Err(MathError::ShapeError {
                        expected: format!("vectors of equal length ({})", x.len()),
                        got: format!("{}", y.len()),
                    });
                }
                Ok(MathValue::Num(x.iter().zip(&y).map(|(a, b)| a * b).sum()))
            }
            MathKind::BigOp { op, binder, body } => self.eval_bigop(*op, binder, body),
            MathKind::Integral { var, lo, hi, body } => self.eval_integral(var, lo, hi, body),
            MathKind::Quant { q, binder, pred } => self.eval_quant(*q, binder, pred),
            MathKind::Opt {
                op,
                binder,
                body,
                constraints,
            } => self.eval_opt(*op, binder.as_deref(), body, constraints),
            MathKind::Diff { op, target } => self.eval_diff(op, target),
            MathKind::Limit { var, to, body } => self.eval_limit(var, to, body),
            MathKind::Transpose(m) => {
                let mv = self.eval(m)?;
                transpose(&mv)
            }
            MathKind::Factorial(x) => {
                let n = self.eval_int(x)?;
                if n < 0 {
                    return Err(MathError::DomainError {
                        msg: "factorial of a negative".into(),
                    });
                }
                // Exact arbitrary-precision factorial. The per-step bit check
                // bounds the loop: growth is monotone, so at most ~1,754
                // multiplications fit under the 16,384-bit ceiling.
                let mut acc = BigInt::one();
                for k in 2..=n {
                    acc *= k;
                    if acc.bits() > crate::symbolic::MAX_EXACT_SCALAR_BITS {
                        return Err(MathError::ResourceLimit {
                            msg: format!(
                                "factorial({n}) requires more than the {}-bit exact-integer ceiling",
                                crate::symbolic::MAX_EXACT_SCALAR_BITS
                            ),
                        });
                    }
                }
                Ok(MathValue::exact(BigRational::from_integer(acc)))
            }
            MathKind::SetBuilder { binder, pred } => {
                let domain = self.eval_domain(&binder.domain)?;
                let mut out = Vec::new();
                for item in domain {
                    self.with_var(&binder.var, item.clone(), |ctx| {
                        if ctx.eval(pred)?.as_f64().map(|x| x != 0.0).unwrap_or(false) {
                            out.push(item.clone());
                        }
                        Ok(())
                    })?;
                }
                Ok(dedup_set(out))
            }
            MathKind::Call { func, args } => self.eval_call(func, args),
        }
    }

    fn eval_all(&mut self, items: &[MathExpr]) -> R<Vec<MathValue>> {
        items.iter().map(|e| self.eval(e)).collect()
    }

    /// Evaluate to an `i64` index/range bound. Exact-lane values must be
    /// integers that fit `i64` (typed errors otherwise — a 2^100 index must
    /// never truncate through f64); floats keep their historical truncating
    /// conversion in the approximate lane.
    pub(crate) fn eval_int(&mut self, e: &MathExpr) -> R<i64> {
        let value = self.eval(e)?;
        if let Some(exact) = value.exact_rational() {
            if !exact.denom().is_one() {
                return Err(MathError::DomainError {
                    msg: format!("expected an integer, got exact rational {}", value.display()),
                });
            }
            return exact
                .numer()
                .to_i64()
                .ok_or_else(|| MathError::ResourceLimit {
                    msg: "exact integer exceeds the i64 index/range domain".into(),
                });
        }
        value
            .as_f64()
            .map(|n| n as i64)
            .ok_or(MathError::ShapeError {
                expected: "int".into(),
                got: "non-numeric".into(),
            })
    }

    pub(crate) fn scalar(&mut self, e: &MathExpr) -> R<f64> {
        self.eval(e)?.as_f64().ok_or(MathError::ShapeError {
            expected: "scalar".into(),
            got: "non-numeric".into(),
        })
    }

    pub(crate) fn vec(&mut self, e: &MathExpr) -> R<Vec<f64>> {
        self.eval(e)?.as_vector().ok_or(MathError::ShapeError {
            expected: "vector".into(),
            got: "non-vector".into(),
        })
    }

    pub(crate) fn with_var<T>(
        &mut self,
        name: &str,
        v: MathValue,
        f: impl FnOnce(&mut Self) -> R<T>,
    ) -> R<T> {
        let prev = self.vars.insert(name.to_string(), v);
        let out = f(self);
        match prev {
            Some(p) => {
                self.vars.insert(name.to_string(), p);
            }
            None => {
                self.vars.remove(name);
            }
        }
        out
    }

    fn eval_unary(&mut self, op: MathUnary, e: &MathExpr) -> R<MathValue> {
        match op {
            MathUnary::Neg => {
                let v = self.eval(e)?;
                match v {
                    // `-i64::MIN` promotes exactly instead of wrapping.
                    MathValue::Int(i) => Ok(i
                        .checked_neg()
                        .map(MathValue::Int)
                        .unwrap_or_else(|| {
                            MathValue::exact(-BigRational::from_integer(BigInt::from(i)))
                        })),
                    MathValue::Exact(q) => Ok(MathValue::exact(-q)),
                    MathValue::Vector(xs) => Ok(MathValue::Vector(xs.iter().map(|x| -x).collect())),
                    MathValue::Sym(s) => Ok(MathValue::Sym(Rc::new(crate::symbolic::Sym::neg(
                        (*s).clone(),
                    )))),
                    other => Ok(MathValue::Num(-other.as_f64().ok_or(
                        MathError::ShapeError {
                            expected: "numeric".into(),
                            got: other.type_name().into(),
                        },
                    )?)),
                }
            }
            MathUnary::Not => Ok(MathValue::Bool(!truthy(&self.eval(e)?))),
            MathUnary::Sqrt => map_scientific_unary("sqrt", f64::sqrt, self.eval(e)?),
        }
    }

    fn eval_binary(&mut self, op: MathBin, le: &MathExpr, re: &MathExpr) -> R<MathValue> {
        use MathBin::*;
        // Short-circuit logic.
        match op {
            And => {
                return Ok(MathValue::Bool(
                    truthy(&self.eval(le)?) && truthy(&self.eval(re)?),
                ))
            }
            Or => {
                return Ok(MathValue::Bool(
                    truthy(&self.eval(le)?) || truthy(&self.eval(re)?),
                ))
            }
            Implies => {
                let l = truthy(&self.eval(le)?);
                return Ok(MathValue::Bool(!l || truthy(&self.eval(re)?)));
            }
            Iff => {
                return Ok(MathValue::Bool(
                    truthy(&self.eval(le)?) == truthy(&self.eval(re)?),
                ))
            }
            Xor => {
                return Ok(MathValue::Bool(
                    truthy(&self.eval(le)?) ^ truthy(&self.eval(re)?),
                ))
            }
            _ => {}
        }
        let l = self.eval(le)?;
        let r = self.eval(re)?;
        match op {
            Eq => return Ok(MathValue::Bool(l.eq_val(&r))),
            Ne => return Ok(MathValue::Bool(!l.eq_val(&r))),
            In => return Ok(MathValue::Bool(set_contains(&r, &l))),
            NotIn => return Ok(MathValue::Bool(!set_contains(&r, &l))),
            Subset => return Ok(MathValue::Bool(is_subset(&l, &r, true))),
            SubsetEq => return Ok(MathValue::Bool(is_subset(&l, &r, false))),
            Union => return set_op(&l, &r, SetJoin::Union),
            Inter => return set_op(&l, &r, SetJoin::Inter),
            SetDiff => return set_op(&l, &r, SetJoin::Diff),
            _ => {}
        }
        // Comparisons stay in the exact rational lane whenever both operands
        // have scalar representations. Converting a QQ to f64 here loses the
        // distinction between adjacent integers above 2^53.
        if matches!(op, Lt | Le | Gt | Ge) {
            if let Some(ordering) = l.numeric_cmp(&r) {
                return Ok(MathValue::Bool(match op {
                    Lt => ordering.is_lt(),
                    Le => ordering.is_le(),
                    Gt => ordering.is_gt(),
                    Ge => ordering.is_ge(),
                    _ => unreachable!("comparison operator was validated"),
                }));
            }
        }
        // Vector/matrix products & elementwise.
        if let Some(v) = self.numeric_binop(op, &l, &r)? {
            return Ok(v);
        }
        Err(MathError::ShapeError {
            expected: "compatible numeric operands".into(),
            got: format!("{} {} {}", l.type_name(), bin_sym(op), r.type_name()),
        })
    }

    /// Scalar/vector/matrix arithmetic dispatch.
    fn numeric_binop(&self, op: MathBin, l: &MathValue, r: &MathValue) -> R<Option<MathValue>> {
        use MathBin::*;
        // Python-compatible floor division and modulo are closed over exact
        // integers/rationals. Handle them before generic symbolic propagation,
        // which cannot represent `//` as an unevaluated algebraic operator.
        if matches!(op, FloorDiv | Mod) {
            // i64 fast path first (mirrors the ordinary runtime), promoting
            // exactly on the single overflowing case `i64::MIN // -1`.
            if let (MathValue::Int(a), MathValue::Int(b)) = (l, r) {
                let (quotient, remainder) =
                    crate::python_i64_divmod(*a, *b).ok_or(MathError::DomainError {
                        msg: "division by zero".into(),
                    })?;
                return Ok(Some(match op {
                    FloorDiv => match quotient {
                        Some(value) => MathValue::Int(value),
                        None => MathValue::exact(BigRational::from_integer(
                            -BigInt::from(i64::MIN),
                        )),
                    },
                    _ => MathValue::Int(remainder),
                }));
            }
            if let (Some(left), Some(right)) = (l.exact_rational(), r.exact_rational()) {
                if right.is_zero() {
                    return Err(MathError::DomainError {
                        msg: "division by zero".into(),
                    });
                }
                let quotient = floor_rational(&(&left / &right));
                let value = if matches!(op, FloorDiv) {
                    BigRational::from_integer(quotient)
                } else {
                    left - BigRational::from_integer(quotient) * right
                };
                return Ok(Some(MathValue::exact(value)));
            }
        }
        // Exact scalar lane (§5.28): Int/Exact operand pairs never round-trip
        // through f64. `Sym` operands keep the symbolic-propagation lane below
        // so CAS behavior is unchanged.
        if !matches!(l, MathValue::Sym(_)) && !matches!(r, MathValue::Sym(_)) {
            // i64 fast path, mirroring the ordinary runtime's checked path.
            if let (MathValue::Int(a), MathValue::Int(b)) = (l, r) {
                let fast = match op {
                    Add => a.checked_add(*b),
                    Sub => a.checked_sub(*b),
                    Mul => a.checked_mul(*b),
                    _ => None,
                };
                if let Some(value) = fast {
                    return Ok(Some(MathValue::Int(value)));
                }
            }
            if let (Some(a), Some(b)) = (l.exact_rational(), r.exact_rational()) {
                let integral_exponent = !matches!(op, Pow) || b.denom().is_one();
                if matches!(op, Add | Sub | Mul | Div | Pow) && integral_exponent {
                    let value = match op {
                        Add => crate::symbolic::checked_exact_add(&a, &b, "addition")?,
                        Sub => crate::symbolic::checked_exact_add(&a, &(-b), "subtraction")?,
                        Mul => crate::symbolic::checked_exact_mul(&a, &b, "multiplication")?,
                        Div => {
                            if b.is_zero() {
                                return Err(MathError::DomainError {
                                    msg: "division by zero".into(),
                                });
                            }
                            // Integer/integer true division forms an exact
                            // rational — never an f64 quotient.
                            crate::symbolic::checked_exact_div(&a, &b, "division")?
                        }
                        Pow => crate::symbolic::checked_exact_pow(&a, b.numer())?,
                        _ => unreachable!("exact-lane operators were filtered"),
                    };
                    return Ok(Some(MathValue::exact(value)));
                }
                // A non-integer exact exponent falls through to the f64 lane:
                // the explicit exact→approx boundary for radicals, mirroring
                // the ordinary runtime's non-integer-exponent fallback.
            }
        }
        // Symbolic propagation (§5.31): if either operand is symbolic, build a
        // symbolic result instead of computing a number.
        if matches!(l, MathValue::Sym(_)) || matches!(r, MathValue::Sym(_)) {
            if let (Some(a), Some(b)) = (to_sym(l), to_sym(r)) {
                let res = match op {
                    Add => crate::symbolic::Sym::checked_add(a, b)?,
                    Sub => crate::symbolic::Sym::checked_sub(a, b)?,
                    Mul => crate::symbolic::Sym::checked_mul(a, b)?,
                    Div => crate::symbolic::Sym::checked_div(a, b)?,
                    Pow => crate::symbolic::Sym::checked_pow(a, b)?,
                    _ => return Ok(None),
                };
                return Ok(Some(MathValue::Sym(Rc::new(res))));
            }
        }
        // Scalar op Scalar in the approximate lane (any float operand).
        if let (Some(a), Some(b)) = (l.as_f64(), r.as_f64()) {
            if matches!(op, Div | FloorDiv | Mod) && b == 0.0 {
                return Err(MathError::DomainError {
                    msg: "division by zero".into(),
                });
            }
            let val = match op {
                Add => a + b,
                Sub => a - b,
                Mul => a * b,
                Div => a / b,
                FloorDiv => crate::python_float_divmod(a, b).0,
                Mod => crate::python_float_divmod(a, b).1,
                Pow => a.powf(b),
                _ => return Ok(None),
            };
            return Ok(Some(MathValue::Num(val)));
        }
        let lv = l.as_vector();
        let rv = r.as_vector();
        // Scalar/vector broadcasting. Division-family zero checks are shared
        // with ordinary tensor semantics.
        if let (Some(s), Some(v)) = (l.as_f64(), &rv) {
            if matches!(op, Div | FloorDiv | Mod) && v.iter().any(|value| *value == 0.0) {
                return Err(MathError::DomainError {
                    msg: "vector division by zero".into(),
                });
            }
            let f: Option<fn(f64, f64) -> f64> = match op {
                Add => Some(|a, b| a + b),
                Sub => Some(|a, b| a - b),
                Mul => Some(|a, b| a * b),
                Div => Some(|a, b| a / b),
                FloorDiv => Some(|a, b| crate::python_float_divmod(a, b).0),
                Mod => Some(|a, b| crate::python_float_divmod(a, b).1),
                Pow => Some(|a, b| a.powf(b)),
                _ => None,
            };
            if let Some(f) = f {
                return Ok(Some(MathValue::Vector(
                    v.iter().map(|value| f(s, *value)).collect(),
                )));
            }
        }
        if let (Some(v), Some(s)) = (&lv, r.as_f64()) {
            if matches!(op, Div | FloorDiv | Mod) && s == 0.0 {
                return Err(MathError::DomainError {
                    msg: "vector division by zero".into(),
                });
            }
            let f: Option<fn(f64, f64) -> f64> = match op {
                Add => Some(|a, b| a + b),
                Sub => Some(|a, b| a - b),
                Mul => Some(|a, b| a * b),
                Div => Some(|a, b| a / b),
                FloorDiv => Some(|a, b| crate::python_float_divmod(a, b).0),
                Mod => Some(|a, b| crate::python_float_divmod(a, b).1),
                Pow => Some(|a, b| a.powf(b)),
                _ => None,
            };
            if let Some(f) = f {
                return Ok(Some(MathValue::Vector(
                    v.iter().map(|value| f(*value, s)).collect(),
                )));
            }
        }
        // vector +/- vector, Hadamard.
        if let (Some(a), Some(b)) = (&lv, &rv) {
            if a.len() == b.len() {
                let f: Option<fn(f64, f64) -> f64> = match op {
                    Add => Some(|x, y| x + y),
                    Sub => Some(|x, y| x - y),
                    Hadamard => Some(|x, y| x * y),
                    Div if b.iter().all(|value| *value != 0.0) => Some(|x, y| x / y),
                    FloorDiv if b.iter().all(|value| *value != 0.0) => {
                        Some(|x, y| crate::python_float_divmod(x, y).0)
                    }
                    Mod if b.iter().all(|value| *value != 0.0) => {
                        Some(|x, y| crate::python_float_divmod(x, y).1)
                    }
                    Div | FloorDiv | Mod => {
                        return Err(MathError::DomainError {
                            msg: "vector division by zero".into(),
                        })
                    }
                    _ => None,
                };
                if let Some(f) = f {
                    return Ok(Some(MathValue::Vector(
                        a.iter().zip(b).map(|(x, y)| f(*x, *y)).collect(),
                    )));
                }
            }
        }
        // Matrix products.
        if is_matrix(l) || is_matrix(r) {
            return matrix_binop(op, l, r).map(Some);
        }
        Ok(None)
    }

    pub(crate) fn eval_domain(&mut self, e: &MathExpr) -> R<Vec<MathValue>> {
        match self.eval(e)? {
            MathValue::List(items) | MathValue::Set(items) => Ok(items),
            MathValue::Vector(v) => Ok(v.into_iter().map(MathValue::Num).collect()),
            other => Err(MathError::DomainError {
                msg: format!("cannot iterate domain of type {}", other.type_name()),
            }),
        }
    }

    fn eval_bigop(&mut self, op: BigOpKind, binder: &Binder, body: &MathExpr) -> R<MathValue> {
        let domain = self.eval_domain(&binder.domain)?;
        match op {
            BigOpKind::Sum | BigOpKind::Prod => {
                let is_sum = matches!(op, BigOpKind::Sum);
                // Exact accumulation while every term stays in the exact lane;
                // the first approximate term switches the aggregate to f64 at
                // an explicit boundary (never element-wise rounding).
                let mut exact_acc: Option<BigRational> = Some(if is_sum {
                    BigRational::zero()
                } else {
                    BigRational::one()
                });
                let mut approx_acc = if is_sum { 0.0 } else { 1.0 };
                for item in domain {
                    let term = self.with_var(&binder.var, item, |ctx| ctx.eval(body))?;
                    let exact_term = term.exact_rational();
                    match (&mut exact_acc, exact_term) {
                        (Some(acc), Some(term)) => {
                            *acc = if is_sum {
                                crate::symbolic::checked_exact_add(acc, &term, "sum")?
                            } else {
                                crate::symbolic::checked_exact_mul(acc, &term, "product")?
                            };
                        }
                        _ => {
                            if let Some(acc) = exact_acc.take() {
                                approx_acc = crate::symbolic::rational_to_f64(&acc);
                            }
                            let term = term.as_f64().ok_or(MathError::ShapeError {
                                expected: "scalar".into(),
                                got: "non-numeric".into(),
                            })?;
                            if is_sum {
                                approx_acc += term;
                            } else {
                                approx_acc *= term;
                            }
                        }
                    }
                }
                Ok(match exact_acc {
                    Some(value) => MathValue::exact(value),
                    None => MathValue::Num(approx_acc),
                })
            }
            BigOpKind::UnionN | BigOpKind::InterN => {
                let mut acc: Option<MathValue> = None;
                for item in domain {
                    let set = self.with_var(&binder.var, item, |ctx| ctx.eval(body))?;
                    acc = Some(match acc {
                        None => set,
                        Some(a) => set_op(
                            &a,
                            &set,
                            if matches!(op, BigOpKind::UnionN) {
                                SetJoin::Union
                            } else {
                                SetJoin::Inter
                            },
                        )?,
                    });
                }
                Ok(acc.unwrap_or(MathValue::Set(Vec::new())))
            }
        }
    }

    fn eval_quant(&mut self, q: QuantKind, binder: &Binder, pred: &MathExpr) -> R<MathValue> {
        let domain = match self.eval_domain(&binder.domain) {
            Ok(d) => d,
            Err(_) => return Err(MathError::UnboundedDomain),
        };
        let mut count = 0usize;
        let mut all = true;
        for item in domain {
            let hit = self.with_var(&binder.var, item, |ctx| Ok(truthy(&ctx.eval(pred)?)))?;
            if hit {
                count += 1;
            } else {
                all = false;
            }
        }
        Ok(MathValue::Bool(match q {
            QuantKind::Forall => all,
            QuantKind::Exists => count >= 1,
            QuantKind::ExistsUnique => count == 1,
        }))
    }

    fn eval_call(&mut self, func: &MathExpr, args: &[MathExpr]) -> R<MathValue> {
        let name = match &func.kind {
            MathKind::Name(n) => n.clone(),
            _ => {
                // Higher-order: evaluate func to a Func value.
                let f = self.eval(func)?;
                let argv = self.eval_all(args)?;
                return match f {
                    MathValue::Func(f) => self.apply(&f, argv),
                    _ => Err(MathError::DomainError {
                        msg: "call of a non-function".into(),
                    }),
                };
            }
        };
        // User-defined function?
        if let Some(f) = self.funcs.get(&name).cloned() {
            let argv = self.eval_all(args)?;
            return self.apply(&f, argv);
        }
        self.eval_builtin(&name, args)
    }

    fn eval_builtin(&mut self, name: &str, args: &[MathExpr]) -> R<MathValue> {
        // Fixed-point and convolution take function/vector args specially.
        match name {
            "Fix" => return self.kernel_fix(args),
            "prove_identity" if args.len() == 2 => {
                return Ok(MathValue::Proof(crate::prove_polynomial_identity(
                    &args[0], &args[1],
                )))
            }
            "Reals" => {
                return Err(MathError::DomainError {
                    msg: "Reals(n) is a domain marker, valid only in an optimization binder".into(),
                })
            }
            _ => {}
        }
        if let Some((canonical, function)) = scientific_unary(name) {
            if args.len() != 1 {
                return Err(unary_arity_error(name, args.len()));
            }
            return map_scientific_unary(canonical, function, self.eval(&args[0])?);
        }
        let a = self.eval_all(args)?;
        let s = |i: usize| a.get(i).and_then(|v| v.as_f64());
        match name {
            "min" => Ok(MathValue::Num(fold_args(&a, f64::min)?)),
            "max" => Ok(MathValue::Num(fold_args(&a, f64::max)?)),
            "floor" => exact_rounding("floor", RoundMode::Floor, &a),
            "ceil" => exact_rounding("ceil", RoundMode::Ceil, &a),
            "round" => exact_rounding("round", RoundMode::HalfEven, &a),
            "trunc" => exact_rounding("trunc", RoundMode::Trunc, &a),
            "fract" => exact_rounding("fract", RoundMode::Fract, &a),
            "sgn" => Ok(MathValue::Int(s(0).ok_or(argerr("sgn"))?.signum() as i64)),
            "C" => checked_binomial(
                exact_i64_arg("C", &a, 0)?,
                exact_i64_arg("C", &a, 1)?,
            ),
            // Linear algebra.
            "det" => Ok(MathValue::Num(determinant(&a[0])?)),
            "tr" | "trace" => Ok(MathValue::Num(trace(&a[0])?)),
            "rank" => Ok(MathValue::Int(matrix_rank(&a[0])? as i64)),
            "dim" => Ok(MathValue::Int(dim_of(&a[0]) as i64)),
            "inv" => inverse(&a[0]),
            // Linear-algebra solve `A x = b`; symbolic `solve(expr, var)` is
            // routed to the CAS arm below when the first arg is symbolic.
            "solve" if !matches!(a.first(), Some(MathValue::Sym(_))) => solve(&a[0], &a[1]),
            "outer" => outer(&a[0], &a[1]),
            "proj" => projection(&a[0], &a[1]),
            "conv" => convolution(&a[0], &a[1]),
            // Probability / information (over concrete lists).
            "E" | "mean" => Ok(MathValue::Num(mean(&data_vec(&a[0])?))),
            "Var" | "variance" => Ok(MathValue::Num(variance(&data_vec(&a[0])?))),
            "std" => Ok(MathValue::Num(variance(&data_vec(&a[0])?).sqrt())),
            "Cov" => Ok(MathValue::Num(covariance(
                &data_vec(&a[0])?,
                &data_vec(&a[1])?,
            )?)),
            "Corr" => Ok(MathValue::Num(correlation(
                &data_vec(&a[0])?,
                &data_vec(&a[1])?,
            )?)),
            "H" | "entropy" => Ok(MathValue::Num(entropy(&data_vec(&a[0])?)?)),
            "cross_entropy" => Ok(MathValue::Num(cross_entropy(
                &data_vec(&a[0])?,
                &data_vec(&a[1])?,
            )?)),
            "D_KL" | "KL" => Ok(MathValue::Num(kl_divergence(
                &data_vec(&a[0])?,
                &data_vec(&a[1])?,
            )?)),
            // Symbolic algebra (§5.31): build and manipulate symbolic forms.
            "sym" => Ok(MathValue::Sym(Rc::new(as_sym(&a[0])?))),
            "simplify" => Ok(MathValue::Sym(Rc::new(as_sym(&a[0])?.simplify()))),
            "expand" => {
                symbolic_result(as_sym(&a[0])?.expand()).map(|value| MathValue::Sym(Rc::new(value)))
            }
            "diff" if a.len() >= 2 => symbolic_result(as_sym(&a[0])?.diff(&sym_var(&a[1])))
                .map(|value| MathValue::Sym(Rc::new(value))),
            "factor" if a.len() >= 2 => symbolic_result(as_sym(&a[0])?.factor(&sym_var(&a[1])))
                .map(|value| MathValue::Sym(Rc::new(value))),
            "subst" if a.len() >= 3 => Ok(MathValue::Sym(Rc::new(
                as_sym(&a[0])?.subst(&sym_var(&a[1]), &as_sym(&a[2])?),
            ))),
            "solve" if a.len() >= 2 => {
                let roots = as_sym(&a[0])?
                    .solve(&sym_var(&a[1]))
                    .map_err(|m| MathError::DomainError { msg: m })?;
                Ok(MathValue::List(
                    roots
                        .into_iter()
                        .map(|r| MathValue::Sym(Rc::new(r)))
                        .collect(),
                ))
            }
            // Deliberately unimplemented atlas kernels — notation-complete,
            // honestly partial (§5.28 rejected: symbolic/exotic-by-default).
            "eig" | "eigenvalues" | "spectrum" | "spec" => Err(MathError::NotImplemented {
                atlas: "§6".into(),
                symbol: name.into(),
            }),
            "svd" | "qr" | "lu" | "cholesky" => Err(MathError::NotImplemented {
                atlas: "§6".into(),
                symbol: name.into(),
            }),
            "fft" | "dft" | "fourier" | "laplace" => Err(MathError::NotImplemented {
                atlas: "§13".into(),
                symbol: name.into(),
            }),
            _ => Err(MathError::Undefined { name: name.into() }),
        }
    }
}

// ---- helpers (free functions) --------------------------------------------

/// Canonical equation scientific-unary name and its numeric kernel. Aliases
/// share one symbolic spelling so evaluation, AD, and rendered forms agree.
pub(crate) fn scientific_unary(name: &str) -> Option<(&'static str, fn(f64) -> f64)> {
    Some(match name {
        "sin" => ("sin", f64::sin),
        "cos" => ("cos", f64::cos),
        "tan" => ("tan", f64::tan),
        "asin" => ("asin", f64::asin),
        "acos" => ("acos", f64::acos),
        "atan" => ("atan", f64::atan),
        "sinh" => ("sinh", f64::sinh),
        "cosh" => ("cosh", f64::cosh),
        "tanh" => ("tanh", f64::tanh),
        "asinh" => ("asinh", f64::asinh),
        "acosh" => ("acosh", f64::acosh),
        "atanh" => ("atanh", f64::atanh),
        "exp" => ("exp", f64::exp),
        "exp2" => ("exp2", f64::exp2),
        "expm1" => ("expm1", f64::exp_m1),
        "log" | "ln" => ("ln", f64::ln),
        "log2" => ("log2", f64::log2),
        "log10" => ("log10", f64::log10),
        "log1p" => ("log1p", f64::ln_1p),
        "sqrt" => ("sqrt", f64::sqrt),
        "cbrt" => ("cbrt", f64::cbrt),
        "abs" | "fabs" => ("abs", f64::abs),
        "sign" | "sgn" => ("sign", f64::signum),
        "recip" => ("recip", f64::recip),
        "degrees" | "rad2deg" => ("degrees", f64::to_degrees),
        "radians" | "deg2rad" => ("radians", f64::to_radians),
        "erf" => ("erf", libm::erf),
        "erfc" => ("erfc", libm::erfc),
        "gamma" => ("gamma", libm::tgamma),
        "lgamma" => ("lgamma", libm::lgamma),
        _ => return None,
    })
}

pub(crate) fn checked_scientific_unary(
    name: &str,
    function: fn(f64) -> f64,
    input: f64,
    index: Option<usize>,
) -> R<f64> {
    let output = function(input);
    if input.is_finite() && !output.is_finite() {
        let location = index
            .map(|index| format!(" at element {index}"))
            .unwrap_or_default();
        return Err(MathError::DomainError {
            msg: format!("{name}{location} is outside the finite real domain at {input}"),
        });
    }
    Ok(output)
}

fn map_scientific_unary(name: &str, function: fn(f64) -> f64, value: MathValue) -> R<MathValue> {
    match value {
        // Integer identities stay exact (Python parity); transcendental
        // kernels use the explicit int→f64 boundary as before.
        MathValue::Int(input) => match name {
            "abs" => Ok(input.checked_abs().map(MathValue::Int).unwrap_or_else(|| {
                MathValue::exact(-BigRational::from_integer(BigInt::from(input)))
            })),
            "sign" => Ok(MathValue::Int(input.signum())),
            _ => checked_scientific_unary(name, function, input as f64, None).map(MathValue::Num),
        },
        // Exact scalars: total exact identities compute exactly; everything
        // else crosses the explicit exact→f64 kernel boundary, failing typed
        // when the value has no finite f64 image.
        MathValue::Exact(exact) => match name {
            "abs" => Ok(MathValue::exact(exact.abs())),
            "sign" => Ok(MathValue::exact(exact.signum())),
            "recip" => {
                // Canonical `Exact` is never zero (zero fits i64), but stay total.
                if exact.is_zero() {
                    return Err(MathError::DomainError {
                        msg: "recip is undefined at zero".into(),
                    });
                }
                Ok(MathValue::exact(exact.recip()))
            }
            _ => {
                let input = crate::symbolic::rational_to_f64(&exact);
                if !input.is_finite() {
                    return Err(MathError::DomainError {
                        msg: format!("{name} of an exact value beyond the finite f64 kernel range"),
                    });
                }
                checked_scientific_unary(name, function, input, None).map(MathValue::Num)
            }
        },
        MathValue::Num(input) => {
            checked_scientific_unary(name, function, input, None).map(MathValue::Num)
        }
        MathValue::Vector(inputs) => inputs
            .into_iter()
            .enumerate()
            .map(|(index, input)| checked_scientific_unary(name, function, input, Some(index)))
            .collect::<R<_>>()
            .map(MathValue::Vector),
        MathValue::Matrix { rows, cols, data } => data
            .into_iter()
            .enumerate()
            .map(|(index, input)| checked_scientific_unary(name, function, input, Some(index)))
            .collect::<R<_>>()
            .map(|data| MathValue::Matrix { rows, cols, data }),
        MathValue::Sym(value) => {
            symbolic_result(crate::symbolic::Sym::checked_func(name, (*value).clone()))
                .map(|value| MathValue::Sym(Rc::new(value)))
        }
        other => Err(MathError::ShapeError {
            expected: format!("scalar, vector, or matrix argument to {name}"),
            got: other.type_name().into(),
        }),
    }
}

fn unary_arity_error(name: &str, actual: usize) -> MathError {
    MathError::DomainError {
        msg: format!("{name} expects exactly one argument, got {actual}"),
    }
}

fn argerr(f: &str) -> MathError {
    MathError::ShapeError {
        expected: format!("numeric argument to {f}"),
        got: "none".into(),
    }
}

/// Coerce a numeric/symbolic value into a symbolic expression.
fn to_sym(v: &MathValue) -> Option<crate::symbolic::Sym> {
    match v {
        MathValue::Sym(s) => Some((**s).clone()),
        MathValue::Int(i) => Some(crate::symbolic::Sym::int(*i)),
        MathValue::Exact(q) => Some(crate::symbolic::Sym::Exact(q.clone())),
        MathValue::Num(n) => Some(crate::symbolic::Sym::approx(*n)),
        _ => None,
    }
}

fn symbolic_result(result: Result<crate::symbolic::Sym, String>) -> R<crate::symbolic::Sym> {
    result.map_err(|msg| MathError::DomainError { msg })
}

fn coerce_equation_annotation(
    value: MathValue,
    annotation: Option<&sema_core::ast::Type>,
    position: &str,
) -> R<MathValue> {
    let Some(sema_core::ast::Type {
        kind: sema_core::ast::TypeKind::Named { path, .. },
        ..
    }) = annotation
    else {
        return Ok(value);
    };
    if !matches!(
        path.last().map(String::as_str),
        Some("QQ" | "Rational" | "rational")
    ) {
        return Ok(value);
    }
    match &value {
        MathValue::Int(_) | MathValue::Exact(_) => Ok(value),
        MathValue::Sym(symbol) if symbol.exact_value().is_some() => Ok(value),
        other => Err(MathError::ShapeError {
            expected: format!("exact rational {position}"),
            got: other.type_name().into(),
        }),
    }
}

fn as_sym(v: &MathValue) -> R<crate::symbolic::Sym> {
    to_sym(v).ok_or(MathError::ShapeError {
        expected: "symbolic expression".into(),
        got: v.type_name().into(),
    })
}

/// Extract a variable name from a symbolic `Var` (or the value's display).
fn sym_var(v: &MathValue) -> String {
    match v {
        MathValue::Sym(s) => match &**s {
            crate::symbolic::Sym::Var(n) => n.clone(),
            other => other.render(),
        },
        other => other.display(),
    }
}

fn floor_rational(value: &BigRational) -> BigInt {
    let quotient = value.numer() / value.denom();
    let remainder = value.numer() % value.denom();
    if value.is_negative() && !remainder.is_zero() {
        quotient - 1
    } else {
        quotient
    }
}

/// Rounding modes for the equation-level rounding builtins (§5.28).
#[derive(Clone, Copy)]
enum RoundMode {
    Floor,
    Ceil,
    Trunc,
    HalfEven,
    Fract,
}

/// Rounding with exact semantics for the exact lane and Python-parity floats:
/// `round` is banker's (ties to even) in both lanes, integral float results
/// are exact integers even past 2^53, and `fract` keeps the input's sign.
fn exact_rounding(name: &str, mode: RoundMode, args: &[MathValue]) -> R<MathValue> {
    if args.len() != 1 {
        return Err(unary_arity_error(name, args.len()));
    }
    let value = &args[0];
    if let Some(exact) = value.exact_rational() {
        return Ok(match mode {
            RoundMode::Floor => MathValue::exact(exact.floor()),
            RoundMode::Ceil => MathValue::exact(exact.ceil()),
            RoundMode::Trunc => MathValue::exact(exact.trunc()),
            RoundMode::HalfEven => MathValue::exact(round_half_even(&exact)),
            RoundMode::Fract => MathValue::exact(exact.fract()),
        });
    }
    let input = value.as_f64().ok_or(argerr(name))?;
    if let RoundMode::Fract = mode {
        return Ok(MathValue::Num(input.fract()));
    }
    if !input.is_finite() {
        return Err(MathError::DomainError {
            msg: format!("{name} of a non-finite value"),
        });
    }
    let rounded = match mode {
        RoundMode::Floor => input.floor(),
        RoundMode::Ceil => input.ceil(),
        RoundMode::Trunc => input.trunc(),
        RoundMode::HalfEven => input.round_ties_even(),
        RoundMode::Fract => unreachable!("fract handled above"),
    };
    let exact = BigRational::from_float(rounded).ok_or_else(|| MathError::DomainError {
        msg: format!("{name} produced a non-finite value"),
    })?;
    Ok(MathValue::exact(exact))
}

/// Banker's rounding (round half to even), matching Python `round`.
fn round_half_even(value: &BigRational) -> BigRational {
    let floor = value.floor();
    let fraction = value - &floor;
    let half = BigRational::new(BigInt::one(), BigInt::from(2));
    let round_up = if fraction > half {
        true
    } else if fraction < half {
        false
    } else {
        // Exactly half: round to the even neighbor.
        !(floor.to_integer() % BigInt::from(2)).is_zero()
    };
    if round_up {
        floor + BigRational::one()
    } else {
        floor
    }
}

/// Exact `i64` argument for integer builtins: exact-lane values must be
/// integers in the `i64` domain (typed errors otherwise); floats keep the
/// historical truncating conversion.
fn exact_i64_arg(name: &str, args: &[MathValue], index: usize) -> R<i64> {
    let value = args.get(index).ok_or(argerr(name))?;
    if let Some(exact) = value.exact_rational() {
        if !exact.denom().is_one() {
            return Err(MathError::DomainError {
                msg: format!("{name} expects integers, got {}", value.display()),
            });
        }
        return exact
            .numer()
            .to_i64()
            .ok_or_else(|| MathError::ResourceLimit {
                msg: format!("{name} argument exceeds the i64 domain"),
            });
    }
    Ok(value.as_f64().ok_or(argerr(name))? as i64)
}

/// Exact binomial coefficient under the shared bit ceiling. The running
/// value is the exact `C(n, i+1)` prefix, monotone over the loop, so the
/// per-step check bounds the work for every admissible result.
fn checked_binomial(n: i64, k: i64) -> R<MathValue> {
    if k < 0 || k > n {
        return Ok(MathValue::Int(0));
    }
    let k = k.min(n - k);
    let mut result = BigInt::one();
    for i in 0..k {
        result *= n - i;
        result /= i + 1;
        if result.bits() > crate::symbolic::MAX_EXACT_SCALAR_BITS {
            return Err(MathError::ResourceLimit {
                msg: format!(
                    "C({n}, {k}) requires more than the {}-bit exact-integer ceiling",
                    crate::symbolic::MAX_EXACT_SCALAR_BITS
                ),
            });
        }
    }
    Ok(MathValue::exact(BigRational::from_integer(result)))
}

fn truthy(v: &MathValue) -> bool {
    match v {
        MathValue::Bool(b) => *b,
        other => other.as_f64().map(|x| x != 0.0).unwrap_or(false),
    }
}

fn fold_args(a: &[MathValue], f: fn(f64, f64) -> f64) -> R<f64> {
    let items: Vec<f64> = if a.len() == 1 {
        a[0].as_vector().unwrap_or_default()
    } else {
        a.iter().filter_map(|v| v.as_f64()).collect()
    };
    items.into_iter().reduce(f).ok_or(MathError::DomainError {
        msg: "min/max of empty".into(),
    })
}

fn index_value(base: &MathValue, i: usize) -> R<MathValue> {
    match base {
        MathValue::Vector(v) => v.get(i).map(|x| MathValue::Num(*x)).ok_or(oob(i)),
        MathValue::List(items) | MathValue::Tuple(items) | MathValue::Set(items) => {
            items.get(i).cloned().ok_or(oob(i))
        }
        MathValue::Matrix { cols, data, rows } => {
            if i >= *rows {
                return Err(oob(i));
            }
            Ok(MathValue::Vector(data[i * cols..(i + 1) * cols].to_vec()))
        }
        _ => Err(MathError::ShapeError {
            expected: "indexable".into(),
            got: base.type_name().into(),
        }),
    }
}

fn oob(i: usize) -> MathError {
    MathError::DomainError {
        msg: format!("index {i} out of range"),
    }
}

fn dedup_set(items: Vec<MathValue>) -> MathValue {
    let mut out: Vec<MathValue> = Vec::new();
    for v in items {
        if !out.iter().any(|x| x.eq_val(&v)) {
            out.push(v);
        }
    }
    MathValue::Set(out)
}

fn set_items(v: &MathValue) -> Vec<MathValue> {
    match v {
        MathValue::Set(items) | MathValue::List(items) | MathValue::Tuple(items) => items.clone(),
        MathValue::Vector(xs) => xs.iter().map(|x| MathValue::Num(*x)).collect(),
        other => vec![other.clone()],
    }
}

fn set_contains(set: &MathValue, x: &MathValue) -> bool {
    set_items(set).iter().any(|y| y.eq_val(x))
}

fn is_subset(a: &MathValue, b: &MathValue, proper: bool) -> bool {
    let (ai, bi) = (set_items(a), set_items(b));
    let subset = ai.iter().all(|x| bi.iter().any(|y| y.eq_val(x)));
    if proper {
        subset && ai.len() < bi.len()
    } else {
        subset
    }
}

enum SetJoin {
    Union,
    Inter,
    Diff,
}

fn set_op(a: &MathValue, b: &MathValue, join: SetJoin) -> R<MathValue> {
    let (ai, bi) = (set_items(a), set_items(b));
    let mut out: Vec<MathValue> = Vec::new();
    let push = |v: MathValue, out: &mut Vec<MathValue>| {
        if !out.iter().any(|x| x.eq_val(&v)) {
            out.push(v);
        }
    };
    match join {
        SetJoin::Union => {
            for v in ai.into_iter().chain(bi.into_iter()) {
                push(v, &mut out);
            }
        }
        SetJoin::Inter => {
            for v in ai {
                if bi.iter().any(|y| y.eq_val(&v)) {
                    push(v, &mut out);
                }
            }
        }
        SetJoin::Diff => {
            for v in ai {
                if !bi.iter().any(|y| y.eq_val(&v)) {
                    push(v, &mut out);
                }
            }
        }
    }
    Ok(MathValue::Set(out))
}

fn norm_p(v: &[f64], p: &MathValue) -> f64 {
    if let MathValue::Num(x) = p {
        if x.is_infinite() {
            return v.iter().fold(0.0, |m, e| m.max(e.abs()));
        }
    }
    match p.as_f64() {
        Some(pp) if pp.is_infinite() => v.iter().fold(0.0, |m, e| m.max(e.abs())),
        Some(pp) if (pp - 1.0).abs() < 1e-12 => v.iter().map(|e| e.abs()).sum(),
        Some(pp) if (pp - 2.0).abs() < 1e-12 => v.iter().map(|e| e * e).sum::<f64>().sqrt(),
        Some(pp) => v
            .iter()
            .map(|e| e.abs().powf(pp))
            .sum::<f64>()
            .powf(1.0 / pp),
        None => v.iter().map(|e| e * e).sum::<f64>().sqrt(),
    }
}


fn bin_sym(op: MathBin) -> &'static str {
    use MathBin::*;
    match op {
        Add => "+",
        Sub => "-",
        Mul => "*",
        Div => "/",
        FloorDiv => "//",
        Mod => "%",
        Pow => "^",
        _ => "?",
    }
}

fn dim_of(v: &MathValue) -> usize {
    match v {
        MathValue::Vector(x) => x.len(),
        MathValue::List(x) | MathValue::Set(x) | MathValue::Tuple(x) => x.len(),
        MathValue::Matrix { rows, cols, .. } => rows * cols,
        _ => 1,
    }
}

fn data_vec(v: &MathValue) -> R<Vec<f64>> {
    v.as_vector().ok_or(MathError::ShapeError {
        expected: "numeric data".into(),
        got: v.type_name().into(),
    })
}

fn mean(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        0.0
    } else {
        xs.iter().sum::<f64>() / xs.len() as f64
    }
}

fn variance(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    let m = mean(xs);
    xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / xs.len() as f64
}

fn covariance(xs: &[f64], ys: &[f64]) -> R<f64> {
    if xs.len() != ys.len() || xs.is_empty() {
        return Err(MathError::ShapeError {
            expected: "equal non-empty vectors".into(),
            got: "mismatch".into(),
        });
    }
    let (mx, my) = (mean(xs), mean(ys));
    Ok(xs
        .iter()
        .zip(ys)
        .map(|(x, y)| (x - mx) * (y - my))
        .sum::<f64>()
        / xs.len() as f64)
}

fn correlation(xs: &[f64], ys: &[f64]) -> R<f64> {
    let c = covariance(xs, ys)?;
    let d = variance(xs).sqrt() * variance(ys).sqrt();
    Ok(if d == 0.0 { 0.0 } else { c / d })
}

fn entropy(p: &[f64]) -> R<f64> {
    if (p.iter().sum::<f64>() - 1.0).abs() > 1e-6 || p.iter().any(|&x| x < -1e-12) {
        return Err(MathError::DomainError {
            msg: "entropy expects a probability simplex".into(),
        });
    }
    Ok(-p
        .iter()
        .filter(|&&x| x > 0.0)
        .map(|&x| x * x.ln())
        .sum::<f64>())
}

fn cross_entropy(p: &[f64], q: &[f64]) -> R<f64> {
    if p.len() != q.len() {
        return Err(MathError::ShapeError {
            expected: "equal-length distributions".into(),
            got: "mismatch".into(),
        });
    }
    let mut acc = 0.0;
    for (pi, qi) in p.iter().zip(q) {
        if *pi > 0.0 {
            if *qi <= 0.0 {
                return Err(MathError::DomainError {
                    msg: "cross-entropy: q=0 where p>0".into(),
                });
            }
            acc -= pi * qi.ln();
        }
    }
    Ok(acc)
}

fn kl_divergence(p: &[f64], q: &[f64]) -> R<f64> {
    if p.len() != q.len() {
        return Err(MathError::ShapeError {
            expected: "equal-length distributions".into(),
            got: "mismatch".into(),
        });
    }
    let mut acc = 0.0;
    for (pi, qi) in p.iter().zip(q) {
        if *pi > 0.0 {
            if *qi <= 0.0 {
                return Err(MathError::DomainError {
                    msg: "KL: q=0 where p>0".into(),
                });
            }
            acc += pi * (pi / qi).ln();
        }
    }
    Ok(acc)
}
