//! A small computer-algebra system for `equation` blocks (LANGUAGE §5.28/§5.31):
//! symbolic expressions that simplify, expand, differentiate symbolically,
//! substitute, factor simple forms, and solve linear/quadratic equations —
//! returning results in *symbolic* form, not just numbers. Not Lean/Sympy-
//! complete, but a real, deterministic algebra kernel over +,-,*,/,^ and the
//! elementary functions.

use std::collections::BTreeMap;

/// A symbolic expression. Numbers are always `Const`; `Add`/`Mul` are flat
/// n-ary bags kept canonical by `simplify`.
#[derive(Clone, Debug, PartialEq)]
pub enum Sym {
    Const(f64),
    Var(String),
    Add(Vec<Sym>),
    Mul(Vec<Sym>),
    Pow(Box<Sym>, Box<Sym>),
    /// Elementary unary function: sin, cos, exp, ln, sqrt, tan.
    Fun(String, Box<Sym>),
}

impl Sym {
    pub fn int(n: i64) -> Sym {
        Sym::Const(n as f64)
    }
    pub fn var(name: &str) -> Sym {
        Sym::Var(name.to_string())
    }
    pub fn add(a: Sym, b: Sym) -> Sym {
        Sym::Add(vec![a, b]).simplify()
    }
    pub fn sub(a: Sym, b: Sym) -> Sym {
        Sym::Add(vec![a, Sym::Mul(vec![Sym::Const(-1.0), b])]).simplify()
    }
    pub fn mul(a: Sym, b: Sym) -> Sym {
        Sym::Mul(vec![a, b]).simplify()
    }
    pub fn div(a: Sym, b: Sym) -> Sym {
        Sym::Mul(vec![a, Sym::Pow(Box::new(b), Box::new(Sym::Const(-1.0)))]).simplify()
    }
    pub fn pow(a: Sym, b: Sym) -> Sym {
        Sym::Pow(Box::new(a), Box::new(b)).simplify()
    }
    pub fn neg(a: Sym) -> Sym {
        Sym::Mul(vec![Sym::Const(-1.0), a]).simplify()
    }
    pub fn func(name: &str, a: Sym) -> Sym {
        Sym::Fun(name.to_string(), Box::new(a)).simplify()
    }

    fn as_const(&self) -> Option<f64> {
        match self {
            Sym::Const(c) => Some(*c),
            _ => None,
        }
    }

    // ---- simplification ---------------------------------------------------

    pub fn simplify(&self) -> Sym {
        match self {
            Sym::Const(_) | Sym::Var(_) => self.clone(),
            Sym::Fun(name, a) => {
                let a = a.simplify();
                if let Some(c) = a.as_const() {
                    if let Some(v) = eval_fun(name, c) {
                        return Sym::Const(v);
                    }
                }
                Sym::Fun(name.clone(), Box::new(a))
            }
            Sym::Pow(b, e) => simplify_pow(b.simplify(), e.simplify()),
            Sym::Add(terms) => simplify_add(terms),
            Sym::Mul(factors) => simplify_mul(factors),
        }
    }

    // ---- calculus ---------------------------------------------------------

    /// Symbolic derivative w.r.t. `var`, simplified.
    pub fn diff(&self, var: &str) -> Sym {
        let d = match self {
            Sym::Const(_) => Sym::Const(0.0),
            Sym::Var(v) => Sym::Const(if v == var { 1.0 } else { 0.0 }),
            Sym::Add(terms) => Sym::Add(terms.iter().map(|t| t.diff(var)).collect()),
            Sym::Mul(factors) => {
                // product rule: sum over i of (d f_i) * prod_{j!=i} f_j
                let mut sum = Vec::new();
                for i in 0..factors.len() {
                    let mut prod = vec![factors[i].diff(var)];
                    for (j, f) in factors.iter().enumerate() {
                        if j != i {
                            prod.push(f.clone());
                        }
                    }
                    sum.push(Sym::Mul(prod));
                }
                Sym::Add(sum)
            }
            Sym::Pow(b, e) => {
                match (e.as_const(), b.as_const()) {
                    // d/dx b^n = n * b^(n-1) * b'   (constant exponent)
                    (Some(n), _) => Sym::Mul(vec![
                        Sym::Const(n),
                        Sym::Pow(b.clone(), Box::new(Sym::Const(n - 1.0))),
                        b.diff(var),
                    ]),
                    // d/dx a^g = a^g * ln(a) * g'   (constant base)
                    (None, Some(a)) => Sym::Mul(vec![
                        Sym::Pow(b.clone(), e.clone()),
                        Sym::Const(a.ln()),
                        e.diff(var),
                    ]),
                    // general: b^e * (e' ln b + e b'/b)
                    _ => Sym::Mul(vec![
                        Sym::Pow(b.clone(), e.clone()),
                        Sym::Add(vec![
                            Sym::Mul(vec![e.diff(var), Sym::Fun("ln".into(), b.clone())]),
                            Sym::Mul(vec![
                                (**e).clone(),
                                b.diff(var),
                                Sym::Pow(b.clone(), Box::new(Sym::Const(-1.0))),
                            ]),
                        ]),
                    ]),
                }
            }
            Sym::Fun(name, a) => {
                let inner = a.diff(var);
                let outer = match name.as_str() {
                    "sin" => Sym::Fun("cos".into(), a.clone()),
                    "cos" => Sym::Mul(vec![Sym::Const(-1.0), Sym::Fun("sin".into(), a.clone())]),
                    "exp" => Sym::Fun("exp".into(), a.clone()),
                    "ln" => Sym::Pow(a.clone(), Box::new(Sym::Const(-1.0))),
                    "sqrt" => Sym::Mul(vec![
                        Sym::Const(0.5),
                        Sym::Pow(a.clone(), Box::new(Sym::Const(-0.5))),
                    ]),
                    "tan" => Sym::Pow(
                        Box::new(Sym::Fun("cos".into(), a.clone())),
                        Box::new(Sym::Const(-2.0)),
                    ),
                    _ => Sym::Const(0.0),
                };
                Sym::Mul(vec![outer, inner])
            }
        };
        d.simplify()
    }

    // ---- algebra ----------------------------------------------------------

    /// Distribute products over sums, then simplify.
    pub fn expand(&self) -> Sym {
        expand(self).simplify()
    }

    /// Substitute `var := value`.
    pub fn subst(&self, var: &str, value: &Sym) -> Sym {
        let r = match self {
            Sym::Var(v) if v == var => value.clone(),
            Sym::Const(_) | Sym::Var(_) => self.clone(),
            Sym::Add(t) => Sym::Add(t.iter().map(|x| x.subst(var, value)).collect()),
            Sym::Mul(f) => Sym::Mul(f.iter().map(|x| x.subst(var, value)).collect()),
            Sym::Pow(b, e) => Sym::Pow(Box::new(b.subst(var, value)), Box::new(e.subst(var, value))),
            Sym::Fun(n, a) => Sym::Fun(n.clone(), Box::new(a.subst(var, value))),
        };
        r.simplify()
    }

    /// Numeric evaluation given variable bindings.
    pub fn eval(&self, env: &BTreeMap<String, f64>) -> Option<f64> {
        match self {
            Sym::Const(c) => Some(*c),
            Sym::Var(v) => env.get(v).copied(),
            Sym::Add(t) => t.iter().map(|x| x.eval(env)).sum(),
            Sym::Mul(f) => f.iter().map(|x| x.eval(env)).product(),
            Sym::Pow(b, e) => Some(b.eval(env)?.powf(e.eval(env)?)),
            Sym::Fun(n, a) => eval_fun(n, a.eval(env)?),
        }
    }

    /// Coefficients [c0, c1, c2, ...] if `self` is a polynomial in `var`, else None.
    pub fn poly_coeffs(&self, var: &str) -> Option<Vec<f64>> {
        let e = self.expand();
        let mut coeffs = vec![0.0];
        collect_poly(&e, var, 1.0, &mut coeffs)?;
        while coeffs.len() > 1 && coeffs.last() == Some(&0.0) {
            coeffs.pop();
        }
        Some(coeffs)
    }

    /// Solve `self = 0` for `var` (linear or quadratic), returning symbolic roots.
    pub fn solve(&self, var: &str) -> Result<Vec<Sym>, String> {
        let c = self
            .poly_coeffs(var)
            .ok_or_else(|| "not a polynomial in the target variable".to_string())?;
        match c.len() {
            0 | 1 => {
                if c.first().copied().unwrap_or(0.0) == 0.0 {
                    Err("identically zero: infinitely many solutions".into())
                } else {
                    Ok(Vec::new()) // no solution
                }
            }
            2 => Ok(vec![Sym::Const(-c[0] / c[1]).simplify()]), // linear a1 x + a0 = 0
            3 => {
                let (a, b, cc) = (c[2], c[1], c[0]);
                let disc = b * b - 4.0 * a * cc;
                if disc < 0.0 {
                    return Err("no real roots (negative discriminant)".into());
                }
                let s = disc.sqrt();
                let r1 = (-b + s) / (2.0 * a);
                let r2 = (-b - s) / (2.0 * a);
                let mut roots = vec![Sym::Const(r1), Sym::Const(r2)];
                roots.dedup();
                Ok(roots)
            }
            _ => Err("only linear and quadratic solving is supported (§5.31)".into()),
        }
    }

    /// Best-effort factoring: pull a common numeric/variable factor and, for a
    /// monic-friendly quadratic with rational roots, render `(x - r1)(x - r2)`.
    pub fn factor(&self, var: &str) -> Sym {
        if let Some(c) = self.poly_coeffs(var) {
            if c.len() == 3 {
                let (a, b, cc) = (c[2], c[1], c[0]);
                let disc = b * b - 4.0 * a * cc;
                if disc >= 0.0 {
                    let s = disc.sqrt();
                    let r1 = (-b + s) / (2.0 * a);
                    let r2 = (-b - s) / (2.0 * a);
                    // a (x - r1)(x - r2)
                    let factor1 = Sym::sub(Sym::var(var), Sym::Const(r1));
                    let factor2 = Sym::sub(Sym::var(var), Sym::Const(r2));
                    let mut factors = vec![factor1, factor2];
                    if (a - 1.0).abs() > 1e-12 {
                        factors.insert(0, Sym::Const(a));
                    }
                    return Sym::Mul(factors).simplify();
                }
            }
        }
        self.simplify()
    }

    /// Render to a human-readable string.
    pub fn render(&self) -> String {
        render(self, 0)
    }
}

// ---- simplification helpers ----------------------------------------------

fn simplify_pow(b: Sym, e: Sym) -> Sym {
    if let (Some(bc), Some(ec)) = (b.as_const(), e.as_const()) {
        return Sym::Const(bc.powf(ec));
    }
    match e.as_const() {
        Some(0.0) => Sym::Const(1.0),
        Some(1.0) => b,
        _ => Sym::Pow(Box::new(b), Box::new(e)),
    }
}

fn simplify_add(terms: &[Sym]) -> Sym {
    // Flatten, simplify, fold constants, combine like terms by symbolic key.
    let mut flat = Vec::new();
    let mut konst = 0.0;
    let acc = |t: Sym, flat: &mut Vec<Sym>, konst: &mut f64| {
        match t {
            Sym::Const(c) => *konst += c,
            Sym::Add(inner) => flat.extend(inner),
            other => flat.push(other),
        }
    };
    for t in terms {
        acc(t.simplify(), &mut flat, &mut konst);
    }
    // Re-flatten any Add produced by simplify.
    let mut worklist = flat;
    let mut terms2 = Vec::new();
    while let Some(t) = worklist.pop() {
        match t {
            Sym::Const(c) => konst += c,
            Sym::Add(inner) => worklist.extend(inner),
            other => terms2.push(other),
        }
    }
    // Combine like terms: split each into (coeff, rest-key).
    let mut groups: BTreeMap<String, (f64, Sym)> = BTreeMap::new();
    for t in terms2 {
        let (coeff, rest) = split_coeff(&t);
        let key = rest.render();
        groups.entry(key).and_modify(|g| g.0 += coeff).or_insert((coeff, rest));
    }
    let mut out: Vec<Sym> = Vec::new();
    for (_, (coeff, rest)) in groups {
        if coeff == 0.0 {
            continue;
        }
        if matches!(rest, Sym::Const(c) if c == 1.0) {
            out.push(Sym::Const(coeff));
        } else if coeff == 1.0 {
            out.push(rest);
        } else {
            out.push(Sym::Mul(vec![Sym::Const(coeff), rest]).simplify());
        }
    }
    if konst != 0.0 {
        out.push(Sym::Const(konst));
    }
    finalize(out, 0.0, Sym::Add)
}

fn simplify_mul(factors: &[Sym]) -> Sym {
    let mut konst = 1.0;
    let mut worklist: Vec<Sym> = factors.iter().map(|f| f.simplify()).collect();
    let mut atoms: Vec<Sym> = Vec::new();
    while let Some(f) = worklist.pop() {
        match f {
            Sym::Const(c) => konst *= c,
            Sym::Mul(inner) => worklist.extend(inner),
            other => atoms.push(other),
        }
    }
    if konst == 0.0 {
        return Sym::Const(0.0);
    }
    // Combine powers of the same base.
    let mut bases: BTreeMap<String, (Sym, Sym)> = BTreeMap::new(); // key -> (base, exp-sum)
    for a in atoms {
        let (base, exp) = match a {
            Sym::Pow(b, e) => ((*b).clone(), (*e).clone()),
            other => (other.clone(), Sym::Const(1.0)),
        };
        let key = base.render();
        bases
            .entry(key)
            .and_modify(|(_, e)| *e = Sym::Add(vec![e.clone(), exp.clone()]).simplify())
            .or_insert((base, exp));
    }
    let mut out: Vec<Sym> = Vec::new();
    for (_, (base, exp)) in bases {
        let p = simplify_pow(base, exp);
        if !matches!(p, Sym::Const(c) if c == 1.0) {
            out.push(p);
        }
    }
    if konst != 1.0 {
        out.insert(0, Sym::Const(konst));
    }
    finalize(out, 1.0, Sym::Mul)
}

fn finalize(mut out: Vec<Sym>, identity: f64, ctor: fn(Vec<Sym>) -> Sym) -> Sym {
    // Sums render in descending polynomial degree (constant last); products put
    // the numeric coefficient first — canonical, readable, deterministic.
    let is_add = matches!(ctor(Vec::new()), Sym::Add(_));
    if is_add {
        out.sort_by(|a, b| total_degree(b).cmp(&total_degree(a)).then(a.render().cmp(&b.render())));
    } else {
        out.sort_by(|a, b| {
            let ka = if matches!(a, Sym::Const(_)) { 0 } else { 1 };
            let kb = if matches!(b, Sym::Const(_)) { 0 } else { 1 };
            ka.cmp(&kb).then(a.render().cmp(&b.render()))
        });
    }
    match out.len() {
        0 => Sym::Const(identity),
        1 => out.pop().unwrap(),
        _ => ctor(out),
    }
}

/// Total polynomial degree of a term (sum of variable exponents).
fn total_degree(s: &Sym) -> i64 {
    match s {
        Sym::Const(_) => 0,
        Sym::Var(_) => 1,
        Sym::Fun(_, _) => 1,
        Sym::Pow(b, e) => match (total_degree(b), e.as_const()) {
            (bd, Some(n)) if n.fract() == 0.0 => bd * (n as i64),
            _ => 1,
        },
        Sym::Mul(f) => f.iter().map(total_degree).sum(),
        Sym::Add(t) => t.iter().map(total_degree).max().unwrap_or(0),
    }
}

/// Split a term into (numeric coefficient, remaining symbolic part).
fn split_coeff(t: &Sym) -> (f64, Sym) {
    match t {
        Sym::Const(c) => (*c, Sym::Const(1.0)),
        Sym::Mul(factors) => {
            let mut coeff = 1.0;
            let mut rest = Vec::new();
            for f in factors {
                match f {
                    Sym::Const(c) => coeff *= c,
                    other => rest.push(other.clone()),
                }
            }
            (coeff, finalize(rest, 1.0, Sym::Mul))
        }
        other => (1.0, other.clone()),
    }
}

fn expand(s: &Sym) -> Sym {
    match s {
        Sym::Add(t) => Sym::Add(t.iter().map(expand).collect()),
        Sym::Mul(factors) => {
            // Multiply out: fold factors, distributing over any Add.
            let mut acc = vec![Sym::Const(1.0)];
            for f in factors {
                let ef = expand(f);
                let terms = match &ef {
                    Sym::Add(t) => t.clone(),
                    other => vec![other.clone()],
                };
                let mut next = Vec::new();
                for a in &acc {
                    for t in &terms {
                        next.push(Sym::Mul(vec![a.clone(), t.clone()]));
                    }
                }
                acc = next;
            }
            Sym::Add(acc)
        }
        Sym::Pow(b, e) => {
            // Expand integer powers of a sum: (…)^n
            if let (Sym::Add(_), Some(n)) = (&**b, e.as_const()) {
                if n.fract() == 0.0 && n >= 0.0 && n <= 6.0 {
                    let mut acc = Sym::Const(1.0);
                    for _ in 0..(n as usize) {
                        acc = expand(&Sym::Mul(vec![acc, (**b).clone()]));
                    }
                    return acc;
                }
            }
            Sym::Pow(Box::new(expand(b)), Box::new(expand(e)))
        }
        other => other.clone(),
    }
}

/// Accumulate polynomial coefficients of `s` (scaled by `scale`) in `var`.
fn collect_poly(s: &Sym, var: &str, scale: f64, coeffs: &mut Vec<f64>) -> Option<()> {
    match s {
        Sym::Add(terms) => {
            for t in terms {
                collect_poly(t, var, scale, coeffs)?;
            }
            Some(())
        }
        _ => {
            let (deg, coeff) = monomial_degree(s, var)?;
            while coeffs.len() <= deg {
                coeffs.push(0.0);
            }
            coeffs[deg] += scale * coeff;
            Some(())
        }
    }
}

/// (degree-in-var, numeric-coefficient) for a single monomial, else None.
fn monomial_degree(s: &Sym, var: &str) -> Option<(usize, f64)> {
    match s {
        Sym::Const(c) => Some((0, *c)),
        Sym::Var(v) => {
            if v == var {
                Some((1, 1.0))
            } else {
                None // another free variable → not a univariate polynomial
            }
        }
        Sym::Pow(b, e) => {
            if let (Sym::Var(v), Some(n)) = (&**b, e.as_const()) {
                if v == var && n.fract() == 0.0 && n >= 0.0 {
                    return Some((n as usize, 1.0));
                }
            }
            None
        }
        Sym::Mul(factors) => {
            let mut deg = 0;
            let mut coeff = 1.0;
            for f in factors {
                let (d, c) = monomial_degree(f, var)?;
                deg += d;
                coeff *= c;
            }
            Some((deg, coeff))
        }
        _ => None,
    }
}

fn eval_fun(name: &str, x: f64) -> Option<f64> {
    Some(match name {
        "sin" => x.sin(),
        "cos" => x.cos(),
        "tan" => x.tan(),
        "exp" => x.exp(),
        "ln" => x.ln(),
        "sqrt" => x.sqrt(),
        _ => return None,
    })
}

// ---- rendering ------------------------------------------------------------

fn render(s: &Sym, prec: u8) -> String {
    match s {
        Sym::Const(c) => {
            if c.fract() == 0.0 && c.abs() < 1e15 {
                format!("{c:.0}")
            } else {
                format!("{c}")
            }
        }
        Sym::Var(v) => v.clone(),
        Sym::Fun(n, a) => format!("{n}({})", render(a, 0)),
        Sym::Pow(b, e) => {
            let s = format!("{}^{}", render(b, 3), render(e, 3));
            paren(s, prec, 2)
        }
        Sym::Mul(factors) => {
            let parts: Vec<String> = factors.iter().map(|f| render(f, 2)).collect();
            paren(parts.join("*"), prec, 1)
        }
        Sym::Add(terms) => {
            let parts: Vec<String> = terms.iter().map(|t| render(t, 1)).collect();
            paren(parts.join(" + "), prec, 0)
        }
    }
}

fn paren(s: String, outer: u8, inner: u8) -> String {
    if outer > inner {
        format!("({s})")
    } else {
        s
    }
}
