//! Sema `theorem` → Lean 4 elaboration (LANGUAGE D109).
//!
//! A `theorem` declaration writes its proposition in Sema's own equation
//! notation; this module turns it into the single-line Lean 4 declaration the
//! bounded adapter in `super` accepts. The target is deliberately tiny — the
//! verified fragment (`super::verified_fragment`) forbids `import`, so there is
//! no Mathlib, no `def`, and no user notation, and the only proof automation
//! available is what Lean 4 core ships: `omega` (linear integer arithmetic) and
//! `decide` (closed decidable propositions).
//!
//! The guiding rule is precision over coverage. Anything this module cannot
//! translate *soundly* is rejected with a span and the name of the offending
//! construct, because a confusing Lean error three layers down is strictly
//! worse than an accurate Sema diagnostic. In particular the elaborator refuses
//! to emit Lean it already knows `omega` will reject (existentials, nonlinear
//! products), rather than shipping it and letting the kernel complain.

use sema_core::ast::{Param, TypeKind};
use sema_core::math_ast::{
    Binder, EqItem, EqItemKind, MathBin, MathExpr, MathKind, MathUnary, QuantKind, TheoremDef,
};
use sema_core::span::Span;

/// `omega` decides linear integer/natural arithmetic; it is the tactic for any
/// proposition with parameters or quantifiers.
const TACTIC_OMEGA: &str = "by omega";
/// `decide` evaluates a closed decidable proposition. Reserved for theorems
/// with no parameters and no quantifiers — `decide` cannot open a binder, and
/// `omega` reports "no usable constraints" on a variable-free goal.
const TACTIC_DECIDE: &str = "by decide";
/// Sema `int` and the Lean type it elaborates to.
const SEMA_INT: &str = "int";
const LEAN_INT: &str = "Int";
/// Sema `nat` and the Lean type it elaborates to.
const SEMA_NAT: &str = "nat";
const LEAN_NAT: &str = "Nat";

/// One elaborated Lean declaration: always a single line, always accepted by
/// `super::verified_fragment` (the constructor re-checks it).
#[derive(Debug)]
pub(crate) struct LeanTheorem {
    pub name: String,
    pub source: String,
    pub tactic: &'static str,
}

/// A construct the elaborator refuses to translate, with the source span of the
/// offending node so `sema check` can point at it exactly.
#[derive(Debug)]
pub(crate) struct ElabError {
    pub span: Span,
    pub message: String,
}

impl ElabError {
    fn new(span: Span, message: String) -> Self {
        Self { span, message }
    }

    /// The common shape: a construct that has no sound image in the fragment.
    fn unsupported(span: Span, construct: &str, why: &str) -> Self {
        Self::new(
            span,
            format!("`{construct}` is outside the Lean fragment Sema theorems elaborate to: {why}"),
        )
    }
}

/// What a translated subterm denotes. Lean separates `Prop` from data and
/// `omega` only accepts arithmetic under a relation, so carrying the sort lets
/// the elaborator reject `x + (y < z)` here instead of emitting Lean that fails
/// to typecheck. This is not a type system: `Num` covers `Int` and `Nat` alike
/// because every numeric binder in the fragment is one of those two.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Prop,
    Num,
}

impl Sort {
    fn describe(self) -> &'static str {
        match self {
            Sort::Prop => "a proposition",
            Sort::Num => "a number",
        }
    }
}

/// Elaborate one `theorem` declaration to its Lean 4 source line.
///
/// Tactic selection: a theorem with no parameters and no quantifiers is closed,
/// so it is discharged by `decide`; anything else goes to `omega`. The split is
/// forced by the tactics themselves — `decide` needs a variable-free goal to
/// evaluate, `omega` needs constraints over variables to work with.
pub(crate) fn elaborate(def: &TheoremDef) -> Result<LeanTheorem, ElabError> {
    let proposition = single_proposition(def)?;
    // Closedness must be known *before* translating: in a closed goal there is
    // no binder to fix the numeral type, and Lean would default the literals to
    // `Nat`, where `3 - 5 = 0`. Sema means integers, so closed goals ascribe
    // every literal to `Int` and truncating subtraction never sneaks in.
    let closed = def.params.is_empty() && !has_quantifier(proposition);
    let mut binders = String::new();
    let mut elaborator = Elaborator {
        scope: Vec::with_capacity(def.params.len()),
        ascribe_literals: closed,
    };
    for param in &def.params {
        binders.push_str(&elaborator.bind_param(param)?);
    }
    let (body, sort) = elaborator.expr(proposition)?;
    if sort != Sort::Prop {
        return Err(ElabError::new(
            proposition.span,
            format!(
                "a theorem body must state a proposition, but this body denotes {}",
                sort.describe()
            ),
        ));
    }
    let name = lean_ident(&def.name).ok_or_else(|| {
        ElabError::new(
            def.span,
            format!(
                "theorem name `{}` is not a Lean identifier: only ASCII letters, digits and `_` are allowed",
                def.name
            ),
        )
    })?;
    let tactic = if closed { TACTIC_DECIDE } else { TACTIC_OMEGA };
    let source = format!("theorem {name}{binders} : {body} := {tactic}");
    // The fragment scanner is the real gate on generated source, so run it here
    // rather than trusting the constructions above. It also catches names that
    // collide with a forbidden Lean keyword (`def`, `end`, `variable`, ...)
    // without this module having to duplicate that list.
    if let Err(reason) = super::verified_fragment(&source) {
        return Err(ElabError::new(
            def.span,
            format!("elaborated Lean is outside the verified fragment: {reason}"),
        ));
    }
    Ok(LeanTheorem {
        name: def.name.clone(),
        source,
        tactic,
    })
}

/// A theorem states exactly one proposition. `Define` items (`f := ...`) would
/// need Lean `def`, which the fragment forbids outright, and a multi-item body
/// has no meaning: there is no conjunction implied between equation items.
fn single_proposition(def: &TheoremDef) -> Result<&MathExpr, ElabError> {
    let [item] = def.body.as_slice() else {
        return Err(ElabError::new(
            body_span(def),
            format!(
                "a theorem body must be exactly one proposition, found {} items",
                def.body.len()
            ),
        ));
    };
    match &item.kind {
        EqItemKind::Expr(expression) | EqItemKind::Return(expression) => Ok(expression),
        EqItemKind::Define { .. } => Err(ElabError::new(
            item.span,
            "a theorem body cannot define names: `:=` bindings need Lean `def`, which the verified fragment forbids".into(),
        )),
    }
}

fn body_span(def: &TheoremDef) -> Span {
    match def.body.first() {
        Some(EqItem { span, .. }) => def.body.last().map_or(*span, |last| span.merge(last.span)),
        None => def.span,
    }
}

/// Whether any quantifier appears, deciding closedness before translation.
fn has_quantifier(expression: &MathExpr) -> bool {
    match &expression.kind {
        MathKind::Quant { .. } => true,
        MathKind::Unary { expr, .. } => has_quantifier(expr),
        MathKind::Binary { left, right, .. } => has_quantifier(left) || has_quantifier(right),
        _ => false,
    }
}

/// A term `omega` folds into a numeral: integer literals combined with
/// negation, addition, subtraction and multiplication. `omega` decides *linear*
/// arithmetic, so every product needs at least one such constant coefficient.
fn is_constant(expression: &MathExpr) -> bool {
    match &expression.kind {
        MathKind::Int(_) | MathKind::BigInt(_) => true,
        MathKind::Unary {
            op: MathUnary::Neg,
            expr,
        } => is_constant(expr),
        MathKind::Binary {
            op: MathBin::Add | MathBin::Sub | MathBin::Mul,
            left,
            right,
        } => is_constant(left) && is_constant(right),
        _ => false,
    }
}

/// Accept a Sema name as a Lean identifier. Sema's identifier alphabet is
/// wider than what is safe to paste into Lean unquoted, and the alternative
/// («guillemet» quoting) would be invisible to the fragment scanner, so
/// anything outside ASCII word characters is rejected instead.
fn lean_ident(name: &str) -> Option<&str> {
    let mut chars = name.chars();
    let first = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    if chars.any(|c| !(c.is_ascii_alphanumeric() || c == '_')) {
        return None;
    }
    Some(name)
}

struct Elaborator<'a> {
    /// Names in scope: parameters, then quantifier binders pushed and popped as
    /// the walk enters and leaves them. The fragment has no globals at all
    /// (`def` is forbidden), so a name that is not here cannot be resolved and
    /// must be rejected rather than emitted verbatim.
    scope: Vec<&'a str>,
    /// Ascribe `(n : Int)` to every integer literal. Set only for closed goals;
    /// see the note in `elaborate`.
    ascribe_literals: bool,
}

impl<'a> Elaborator<'a> {
    /// Translate one parameter into a Lean binder group ` (x : Int)`.
    fn bind_param(&mut self, param: &'a Param) -> Result<String, ElabError> {
        let Some(ty) = &param.ty else {
            return Err(ElabError::new(
                param.span,
                format!(
                    "theorem parameter `{}` needs a type annotation; supported types are `int` and `nat`",
                    param.name
                ),
            ));
        };
        let TypeKind::Named { path, args } = &ty.kind else {
            return Err(unsupported_param(param, &ty.canonical()));
        };
        let lean_ty = match (path.as_slice(), args.is_empty()) {
            ([name], true) if name == SEMA_INT => LEAN_INT,
            ([name], true) if name == SEMA_NAT => LEAN_NAT,
            // `bool` is deliberately absent: a Sema `bool` is a `Bool` (data),
            // while a theorem body lives in `Prop`. Bridging the two needs a
            // coercion rule the fragment does not have, and silently reading a
            // `Bool` parameter as a `Prop` would change what was claimed.
            _ => return Err(unsupported_param(param, &ty.canonical())),
        };
        let name = lean_ident(&param.name).ok_or_else(|| {
            ElabError::new(
                param.span,
                format!(
                    "theorem parameter `{}` is not a Lean identifier: only ASCII letters, digits and `_` are allowed",
                    param.name
                ),
            )
        })?;
        self.scope.push(name);
        Ok(format!(" ({name} : {lean_ty})"))
    }

    /// Translate one subterm. Every non-atomic result is fully parenthesised:
    /// grouping is then correct by construction and no Lean precedence table
    /// has to be mirrored (and kept in sync) on the Sema side.
    fn expr(&mut self, expression: &'a MathExpr) -> Result<(String, Sort), ElabError> {
        let span = expression.span;
        match &expression.kind {
            MathKind::Int(value) => Ok((self.literal(&value.to_string()), Sort::Num)),
            MathKind::BigInt(text) => Ok((self.literal(text), Sort::Num)),
            // `True`/`False` are the `Prop`s, not the `Bool`s: a theorem body
            // is a claim, and Lean's `true : Bool` is not a claim.
            MathKind::Bool(true) => Ok(("True".into(), Sort::Prop)),
            MathKind::Bool(false) => Ok(("False".into(), Sort::Prop)),
            MathKind::Name(name) => match self.scope.contains(&name.as_str()) {
                true => Ok((name.clone(), Sort::Num)),
                false => Err(ElabError::new(
                    span,
                    format!(
                        "`{name}` is not a theorem parameter or a bound variable; the Lean fragment has no globals to resolve it against"
                    ),
                )),
            },
            MathKind::Unary { op, expr } => self.unary(span, *op, expr),
            MathKind::Binary { op, left, right } => self.binary(span, *op, left, right),
            MathKind::Quant { q, binder, pred } => match q {
                QuantKind::Forall => self.forall(binder, pred),
                // `omega` is a decision procedure for quantifier-free linear
                // arithmetic after universal closure; it cannot produce a
                // witness, so an existential goal fails with "no usable
                // constraints" rather than being proved or disproved.
                QuantKind::Exists | QuantKind::ExistsUnique => Err(ElabError::new(
                    span,
                    "existentials are outside the supported fragment: `omega` cannot produce witnesses, and the fragment forbids `import`, so no witness-building tactic is available".into(),
                )),
            },
            other => Err(ElabError::unsupported(span, construct(other), reason(other))),
        }
    }

    /// Render an integer literal, ascribing `Int` in closed goals so Lean does
    /// not default the numerals to `Nat`. Negative values are parenthesised
    /// because bare `-3` would bind against a neighbouring operator.
    fn literal(&self, text: &str) -> String {
        let negative = text.starts_with('-');
        match (self.ascribe_literals, negative) {
            (true, _) => format!("({text} : {LEAN_INT})"),
            (false, true) => format!("({text})"),
            (false, false) => text.to_string(),
        }
    }

    fn unary(
        &mut self,
        span: Span,
        op: MathUnary,
        operand: &'a MathExpr,
    ) -> Result<(String, Sort), ElabError> {
        match op {
            MathUnary::Neg => {
                let text = self.at_sort(operand, Sort::Num)?;
                Ok((format!("(-{text})"), Sort::Num))
            }
            MathUnary::Not => {
                let text = self.at_sort(operand, Sort::Prop)?;
                Ok((format!("(¬ {text})"), Sort::Prop))
            }
            // Roots leave the integers: their results are irrational in general
            // and the fragment has no real-number theory to state them in.
            MathUnary::Sqrt | MathUnary::Cbrt => Err(ElabError::unsupported(
                span,
                match op {
                    MathUnary::Sqrt => "sqrt",
                    _ => "cbrt",
                },
                "the fragment is exact integer arithmetic and has no real-number theory",
            )),
        }
    }

    fn binary(
        &mut self,
        span: Span,
        op: MathBin,
        left: &'a MathExpr,
        right: &'a MathExpr,
    ) -> Result<(String, Sort), ElabError> {
        // Lean 4 core has no `Prop`-level xor, so it is expanded to the
        // equivalent `¬(a ↔ b)` instead of naming an operator that only exists
        // for `Bool`.
        if op == MathBin::Xor {
            let a = self.at_sort(left, Sort::Prop)?;
            let b = self.at_sort(right, Sort::Prop)?;
            return Ok((format!("(¬ ({a} ↔ {b}))"), Sort::Prop));
        }
        // A product of two variable terms is nonlinear, which `omega` rejects.
        // Catch it structurally here so the author gets "nonlinear" instead of
        // an opaque tactic failure.
        if op == MathBin::Mul && !is_constant(left) && !is_constant(right) {
            return Err(ElabError::new(
                span,
                "nonlinear multiplication is outside the supported fragment: `omega` decides linear arithmetic, so at least one factor must be an integer-literal coefficient".into(),
            ));
        }
        let Some((symbol, operand_sort, result_sort)) = binary_op(op) else {
            return Err(ElabError::unsupported(
                span,
                binary_name(op),
                binary_reason(op),
            ));
        };
        let a = self.at_sort(left, operand_sort)?;
        let b = self.at_sort(right, operand_sort)?;
        Ok((format!("({a} {symbol} {b})"), result_sort))
    }

    /// `∀ v ∈ D : P` with the domain deciding the Lean binder type and, for a
    /// range, the guarding hypotheses.
    fn forall(
        &mut self,
        binder: &'a Binder,
        pred: &'a MathExpr,
    ) -> Result<(String, Sort), ElabError> {
        // Bounds are translated before the variable enters scope: `∀ i ∈ 0..i`
        // must not resolve its own bound, and the emitted hypotheses sit inside
        // the binder where an outer name is still visible.
        let (lean_ty, guard) = match &binder.domain.kind {
            MathKind::Name(name) if name == SEMA_INT => (LEAN_INT, String::new()),
            MathKind::Name(name) if name == SEMA_NAT => (LEAN_NAT, String::new()),
            // `Range` is half-open (math_ast: "like slice bounds"), so it
            // guards with `lo ≤ v` and the strict `v < hi`.
            MathKind::Range { lo, hi } => {
                let low = self.at_sort(lo, Sort::Num)?;
                let high = self.at_sort(hi, Sort::Num)?;
                (
                    LEAN_INT,
                    format!("{low} ≤ {var} → {var} < {high} → ", var = binder.var),
                )
            }
            _ => {
                return Err(ElabError::new(
                    binder.domain.span,
                    "a quantifier domain must be `int`, `nat`, or an integer range `lo..hi`".into(),
                ))
            }
        };
        let var = lean_ident(&binder.var).ok_or_else(|| {
            ElabError::new(
                binder.span,
                format!(
                    "bound variable `{}` is not a Lean identifier: only ASCII letters, digits and `_` are allowed",
                    binder.var
                ),
            )
        })?;
        self.scope.push(var);
        let body = self.at_sort(pred, Sort::Prop);
        self.scope.pop();
        Ok((
            format!("(∀ ({var} : {lean_ty}), {guard}{})", body?),
            Sort::Prop,
        ))
    }

    /// Translate a subterm and require it to denote `want`.
    fn at_sort(&mut self, expression: &'a MathExpr, want: Sort) -> Result<String, ElabError> {
        let (text, got) = self.expr(expression)?;
        if got == want {
            return Ok(text);
        }
        Err(ElabError::new(
            expression.span,
            format!(
                "expected {} here, but `{text}` denotes {}",
                want.describe(),
                got.describe()
            ),
        ))
    }
}

fn unsupported_param(param: &Param, canonical: &str) -> ElabError {
    ElabError::new(
        param.span,
        format!(
            "theorem parameter `{}: {canonical}` is unsupported; theorem parameters must be `int` or `nat` (a Sema `bool` is a `Bool`, but a theorem body is a `Prop`, and no coercion between them exists in the fragment)",
            param.name
        ),
    )
}

/// Lean spelling, the sort both operands must have, and the sort produced.
fn binary_op(op: MathBin) -> Option<(&'static str, Sort, Sort)> {
    let row = match op {
        MathBin::Add => ("+", Sort::Num, Sort::Num),
        MathBin::Sub => ("-", Sort::Num, Sort::Num),
        MathBin::Mul => ("*", Sort::Num, Sort::Num),
        // Sema's `//` is floor division; Lean's `/` on `Int`/`Nat` is integer
        // division, and `omega` understands it when the divisor is a literal.
        MathBin::FloorDiv => ("/", Sort::Num, Sort::Num),
        MathBin::Mod => ("%", Sort::Num, Sort::Num),
        MathBin::Eq => ("=", Sort::Num, Sort::Prop),
        MathBin::Ne => ("≠", Sort::Num, Sort::Prop),
        MathBin::Lt => ("<", Sort::Num, Sort::Prop),
        MathBin::Le => ("≤", Sort::Num, Sort::Prop),
        MathBin::Gt => (">", Sort::Num, Sort::Prop),
        MathBin::Ge => ("≥", Sort::Num, Sort::Prop),
        MathBin::And => ("∧", Sort::Prop, Sort::Prop),
        MathBin::Or => ("∨", Sort::Prop, Sort::Prop),
        MathBin::Implies => ("→", Sort::Prop, Sort::Prop),
        MathBin::Iff => ("↔", Sort::Prop, Sort::Prop),
        _ => return None,
    };
    Some(row)
}

fn binary_name(op: MathBin) -> &'static str {
    match op {
        MathBin::Div => "/",
        MathBin::Pow => "^",
        MathBin::In => "∈",
        MathBin::NotIn => "∉",
        MathBin::Subset => "⊂",
        MathBin::SubsetEq => "⊆",
        MathBin::Superset => "⊃",
        MathBin::Union => "∪",
        MathBin::Inter => "∩",
        MathBin::SetDiff => "\\",
        MathBin::SymDiff => "△",
        MathBin::Compose => "∘",
        MathBin::Hadamard => "⊙",
        MathBin::Kron => "⊗",
        MathBin::Cross => "×",
        _ => "operator",
    }
}

fn binary_reason(op: MathBin) -> &'static str {
    match op {
        // True division leaves the integers; `//` is the exact operator.
        MathBin::Div => "the fragment is exact integer arithmetic; use `//` for floor division",
        // `x ^ n` with a variable exponent is nonlinear even for literal bases.
        MathBin::Pow => "powers are nonlinear and `omega` decides linear arithmetic only",
        _ => "the fragment has no sets, tensors, or function algebra (`import` is forbidden, so Lean core provides no theory for them)",
    }
}

/// Name a non-translatable node for the diagnostic. Kept exhaustive so a new
/// `MathKind` variant forces a decision here instead of silently reaching the
/// catch-all.
fn construct(kind: &MathKind) -> &'static str {
    match kind {
        MathKind::Decimal(_) => "decimal literal",
        MathKind::Str(_) => "symbolic string",
        MathKind::Infinity => "∞",
        MathKind::Attr { .. } => "attribute access",
        MathKind::Index { .. } => "indexing",
        MathKind::Call { .. } => "function call",
        MathKind::List(_) => "list",
        MathKind::Tuple(_) => "tuple",
        MathKind::SetLit(_) => "set literal",
        MathKind::SetBuilder { .. } => "set-builder",
        MathKind::Range { .. } => "range",
        MathKind::Interval { .. } => "interval",
        MathKind::Abs(_) => "|x|",
        MathKind::Norm { .. } => "‖x‖",
        MathKind::Inner(..) => "⟨x, y⟩",
        MathKind::BigOp { .. } => "big operator",
        MathKind::Integral { .. } => "integral",
        MathKind::Opt { .. } => "optimization operator",
        MathKind::Diff { .. } => "derivative",
        MathKind::Limit { .. } => "limit",
        MathKind::Transpose(_) => "transpose",
        MathKind::Factorial(_) => "factorial",
        MathKind::Int(_)
        | MathKind::BigInt(_)
        | MathKind::Bool(_)
        | MathKind::Name(_)
        | MathKind::Unary { .. }
        | MathKind::Binary { .. }
        | MathKind::Quant { .. } => "expression",
    }
}

fn reason(kind: &MathKind) -> &'static str {
    match kind {
        // Equation decimals are exact rationals; Lean core integers are not,
        // and rounding one into an integer would change the claim.
        MathKind::Decimal(_) => "the fragment is exact integer arithmetic (`Int`/`Nat` only)",
        MathKind::Infinity => "the fragment has no extended reals",
        // `Range`/`Interval` are binder domains, not values.
        MathKind::Range { .. } | MathKind::Interval { .. } => {
            "ranges are only meaningful as a quantifier domain, not as a term"
        }
        MathKind::Factorial(_) | MathKind::BigOp { .. } => {
            "`omega` decides linear arithmetic and the fragment forbids `import`, so no recursive theory is in scope"
        }
        _ => "the fragment forbids `import`, so Lean core offers no theory for it",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sema_core::ast::DeclKind;

    /// Parse one `theorem` declaration out of Sema source.
    fn theorem(source: &str) -> TheoremDef {
        sema_core::parser::parse(source)
            .expect("parse")
            .decls
            .into_iter()
            .find_map(|decl| match decl.kind {
                DeclKind::Theorem(def) => Some(*def),
                _ => None,
            })
            .expect("theorem declaration")
    }

    fn lean(source: &str) -> String {
        elaborate(&theorem(source))
            .unwrap_or_else(|error| panic!("elaboration failed: {}", error.message))
            .source
    }

    fn rejection(source: &str) -> ElabError {
        match elaborate(&theorem(source)) {
            Ok(theorem) => panic!("expected rejection, got `{}`", theorem.source),
            Err(error) => error,
        }
    }

    #[test]
    fn succ_bound_elaborates_to_one_omega_line() {
        assert_eq!(
            lean("theorem succ_bound(x: int, y: int):\n    x < y ⇒ x + 1 ≤ y\n"),
            "theorem succ_bound (x : Int) (y : Int) : ((x < y) → ((x + 1) ≤ y)) := by omega"
        );
    }

    #[test]
    fn nat_parameters_elaborate_to_nat_binders() {
        assert_eq!(
            lean("theorem nat_mono(n: nat):\n    n ≤ n + 1\n"),
            "theorem nat_mono (n : Nat) : (n ≤ (n + 1)) := by omega"
        );
    }

    #[test]
    fn floor_division_and_modulus_by_literals_elaborate() {
        assert_eq!(
            lean("theorem div_mod(n: int):\n    2 * (n // 2) + n % 2 = n\n"),
            "theorem div_mod (n : Int) : (((2 * (n / 2)) + (n % 2)) = n) := by omega"
        );
    }

    #[test]
    fn iff_and_xor_elaborate_to_prop_connectives() {
        assert_eq!(
            lean("theorem iff_shift(x: int):\n    x > 0 ⇔ x ≥ 1\n"),
            "theorem iff_shift (x : Int) : ((x > 0) ↔ (x ≥ 1)) := by omega"
        );
        // Lean core has no Prop-level xor; it expands to ¬(a ↔ b).
        assert_eq!(
            lean("theorem xor_split(x: int):\n    (x > 0) xor (x ≤ 0)\n"),
            "theorem xor_split (x : Int) : (¬ ((x > 0) ↔ (x ≤ 0))) := by omega"
        );
    }

    #[test]
    fn range_domain_becomes_half_open_hypotheses() {
        assert_eq!(
            lean("theorem in_range(n: int):\n    ∀ i ∈ 0..n : i < n\n"),
            "theorem in_range (n : Int) : (∀ (i : Int), 0 ≤ i → i < n → (i < n)) := by omega"
        );
    }

    #[test]
    fn closed_goals_ascribe_int_and_use_decide() {
        // Without the ascription Lean would default these numerals to `Nat`,
        // where truncating subtraction proves a claim the author did not make.
        assert_eq!(
            lean("theorem product(): \n    7 * 6 = 42\n"),
            "theorem product : (((7 : Int) * (6 : Int)) = (42 : Int)) := by decide"
        );
    }

    #[test]
    fn existentials_are_rejected_by_name() {
        let error = rejection("theorem witness(n: int):\n    ∃ i ∈ int : i > n\n");
        assert!(error.message.contains("existentials"), "{}", error.message);
        assert!(error.message.contains("`omega`"), "{}", error.message);
        assert!(error.span.start > 0);
    }

    #[test]
    fn nonlinear_multiplication_is_rejected_structurally() {
        let error = rejection("theorem square(x: int, y: int):\n    x * y ≥ 0 ∨ x * y < 0\n");
        assert!(error.message.contains("nonlinear"), "{}", error.message);
        assert!(
            error.message.contains("linear arithmetic"),
            "{}",
            error.message
        );
    }

    #[test]
    fn decimal_literals_are_rejected() {
        let error = rejection("theorem half(x: int):\n    x + 0.5 > x\n");
        assert!(
            error.message.contains("decimal literal"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("exact integer arithmetic"),
            "{}",
            error.message
        );
    }

    #[test]
    fn bool_parameters_are_rejected_with_the_supported_types() {
        let error = rejection("theorem flagged(p: bool):\n    p ∨ true\n");
        assert!(error.message.contains("`p: bool`"), "{}", error.message);
        assert!(
            error.message.contains("`int` or `nat`"),
            "{}",
            error.message
        );
    }

    #[test]
    fn multi_item_bodies_are_rejected() {
        let error = rejection("theorem two(x: int):\n    x < x + 1\n    x < x + 2\n");
        assert!(error.message.contains("exactly one"), "{}", error.message);
        let defined = rejection("theorem bound(x: int):\n    y := x + 1\n");
        assert!(
            defined.message.contains("cannot define names"),
            "{}",
            defined.message
        );
    }

    #[test]
    fn unbound_names_are_rejected() {
        let error = rejection("theorem stray(x: int):\n    x < k\n");
        assert!(error.message.contains("`k`"), "{}", error.message);
        assert!(error.message.contains("no globals"), "{}", error.message);
    }

    #[test]
    fn non_propositional_bodies_are_rejected() {
        let error = rejection("theorem value(x: int):\n    x + 1\n");
        assert!(
            error.message.contains("must state a proposition"),
            "{}",
            error.message
        );
    }

    /// The `examples/lean-theorems` project, elaborated. Every expected line
    /// here was fed to a real Lean 4.10.0 and accepted with no diagnostics, so
    /// this is the golden that pins the example to a checked translation.
    #[test]
    fn example_project_theorems_elaborate_inside_the_verified_fragment() {
        for (sema, expected) in [
            (
                "theorem succ_bound(x: int, y: int):\n    x < y ⟹ x + 1 ≤ y\n",
                "theorem succ_bound (x : Int) (y : Int) : ((x < y) → ((x + 1) ≤ y)) := by omega",
            ),
            (
                "theorem div_mod_reconstructs(n: int):\n    2 * (n // 2) + n % 2 = n\n",
                "theorem div_mod_reconstructs (n : Int) : (((2 * (n / 2)) + (n % 2)) = n) := by omega",
            ),
            (
                "theorem nat_is_non_negative(n: nat):\n    n ≥ 0\n",
                "theorem nat_is_non_negative (n : Nat) : (n ≥ 0) := by omega",
            ),
            (
                "theorem range_is_half_open(n: int):\n    ∀ i ∈ 0..n : i < n\n",
                "theorem range_is_half_open (n : Int) : (∀ (i : Int), 0 ≤ i → i < n → (i < n)) := by omega",
            ),
            (
                "theorem positive_iff_at_least_one(x: int):\n    x > 0 ⟺ x ≥ 1\n",
                "theorem positive_iff_at_least_one (x : Int) : ((x > 0) ↔ (x ≥ 1)) := by omega",
            ),
            (
                "theorem product_is_exact():\n    7 * 6 = 42\n",
                "theorem product_is_exact : (((7 : Int) * (6 : Int)) = (42 : Int)) := by decide",
            ),
        ] {
            let elaborated = elaborate(&theorem(sema)).expect("elaboration");
            assert_eq!(elaborated.source, expected);
            assert!(!elaborated.source.contains('\n'), "{expected}");
            assert!(elaborated.source.starts_with("theorem "), "{expected}");
            super::super::verified_fragment(&elaborated.source).expect("verified fragment");
        }
    }

    /// Discharge a generated theorem through the real adapter: `lean.check`
    /// takes the elaborated line, so no extra runtime surface is needed.
    ///
    /// The honest ceiling is `CheckedUntrusted` with `accepted = false`. The
    /// development path never authenticates its toolchain and the confined
    /// runner is disabled by design, so `Verified` is unreachable; what this
    /// asserts is that a development Lean 4.10.0 read the source and exited
    /// clean with no diagnostics. Skips when no such toolchain is on PATH,
    /// which the adapter reports as `Unavailable`.
    #[test]
    fn generated_theorems_round_trip_through_the_lean_adapter() {
        let root = std::env::temp_dir().join(format!(
            "sema-lean-theorem-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(root.join("src")).expect("scratch project");
        std::fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n")
            .expect("manifest");
        let claim = elaborate(&theorem(
            "theorem succ_bound(x: int, y: int):\n    x < y ⇒ x + 1 ≤ y\n",
        ))
        .expect("elaboration");
        // A deliberately false companion: if the kernel were not really reading
        // the source, both would come back with the same verdict.
        let false_claim =
            elaborate(&theorem("theorem always_less(x: int):\n    x < x\n")).expect("elaboration");
        std::fs::write(
            root.join("src/main.sema"),
            format!(
                "import lean\n\ndef main() -> any !{{proc.run}}:\n    ok = lean.check({:?})\n    bad = lean.check({:?})\n    return (ok.status, ok.reason, ok.accepted, lean.is_verified(ok), bad.status, bad.reason)\n",
                claim.source, false_claim.source
            ),
        )
        .expect("program");
        let rendered = crate::run_project(&root)
            .expect("run")
            .main_result
            .display();
        if rendered.contains("Unavailable") {
            eprintln!("skipped: no Lean 4.10.0 toolchain configured ({rendered})");
            return;
        }
        assert!(rendered.contains("CheckedUntrusted"), "{rendered}");
        assert!(
            rendered.contains("lean-process-clean-with-untrusted-input-and-provenance"),
            "{rendered}"
        );
        // Never "proved": the pipeline reports untrusted evidence, not proof.
        assert!(rendered.contains("false, false"), "{rendered}");
        assert!(rendered.contains("lean-rejected-source"), "{rendered}");
    }
}
