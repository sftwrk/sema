//! Parser for `equation` blocks (LANGUAGE §5.28). Inside these blocks the
//! operator space changes: `^` is power, `=` is equality, `¬∧∨⇒⇔` are logic,
//! big operators and quantifiers take `_{binder}` forms, and `:=` defines.
//! Unicode symbols and ASCII spellings are token-equivalent.

use super::{ParseError, Parser};
use crate::ast::Param;
use crate::math_ast::*;
use crate::span::Span;
use crate::token::{Kw, Tok};

impl Parser {
    /// `[pub] equation name(params) [-> type]: eq_block` (cursor past "equation").
    pub(crate) fn equation_decl(&mut self, pub_: bool) -> Result<EquationDef, ParseError> {
        let start = self.span();
        let name = self.ident("equation name")?;
        self.expect_tok(&Tok::LParen, "'(' after equation name")?;
        let params = self.params()?;
        let ret = if self.eat(&Tok::Arrow) {
            Some(self.type_()?)
        } else {
            None
        };
        self.expect_tok(&Tok::Colon, "':' opening the equation block")?;
        let body = self.eq_block()?;
        Ok(EquationDef {
            pub_,
            span: start.merge(self.prev_span()),
            name,
            params,
            ret,
            body,
        })
    }

    /// `theorem name(params): eq_block` (cursor past "theorem"). No `-> type`
    /// arm: a theorem states a proposition rather than computing a value, so a
    /// return type would have nothing to describe.
    pub(crate) fn theorem_decl(&mut self) -> Result<TheoremDef, ParseError> {
        let start = self.span();
        let name = self.ident("theorem name")?;
        self.expect_tok(&Tok::LParen, "'(' after theorem name")?;
        let params = self.params()?;
        self.expect_tok(&Tok::Colon, "':' opening the theorem block")?;
        let body = self.eq_block()?;
        Ok(TheoremDef {
            span: start.merge(self.prev_span()),
            name,
            params,
            body,
        })
    }

    pub(crate) fn eq_block(&mut self) -> Result<Vec<EqItem>, ParseError> {
        self.expect_newline()?;
        while matches!(self.peek(), Tok::Newline) {
            self.bump();
        }
        self.expect_tok(&Tok::Indent, "an indented equation block")?;
        let mut items = Vec::new();
        loop {
            while matches!(self.peek(), Tok::Newline) {
                self.bump();
            }
            if self.eat(&Tok::Dedent) || matches!(self.peek(), Tok::Eof) {
                break;
            }
            items.push(self.eq_item()?);
        }
        Ok(items)
    }

    fn eq_item(&mut self) -> Result<EqItem, ParseError> {
        let start = self.span();
        if self.at(&Tok::Kw(Kw::Return)) {
            self.bump();
            let e = self.math_expr()?;
            self.expect_newline()?;
            return Ok(EqItem {
                span: start.merge(self.prev_span()),
                kind: EqItemKind::Return(e),
            });
        }
        // `name := e` / `name(params) := e` — `:=` lexes as Colon Assign.
        if let Tok::Ident(name) = self.peek().clone() {
            let save = self.save();
            self.bump();
            let params: Option<Vec<Param>> = if self.at(&Tok::LParen) {
                self.bump();
                match self.params() {
                    Ok(p) => Some(p),
                    Err(_) => {
                        self.restore(save);
                        let e = self.math_expr()?;
                        self.expect_newline()?;
                        return Ok(EqItem {
                            span: start.merge(self.prev_span()),
                            kind: EqItemKind::Expr(e),
                        });
                    }
                }
            } else {
                None
            };
            if self.at(&Tok::Colon) && matches!(self.peek_at(1), Tok::Assign) {
                self.bump();
                self.bump();
                let expr = self.math_expr()?;
                self.expect_newline()?;
                return Ok(EqItem {
                    span: start.merge(self.prev_span()),
                    kind: EqItemKind::Define { name, params, expr },
                });
            }
            self.restore(save);
        }
        let e = self.math_expr()?;
        self.expect_newline()?;
        Ok(EqItem {
            span: start.merge(self.prev_span()),
            kind: EqItemKind::Expr(e),
        })
    }

    // ---- expression levels ---------------------------------------------

    pub(crate) fn math_expr(&mut self) -> Result<MathExpr, ParseError> {
        let _depth = self.enter_parse_frame()?;
        self.m_iff()
    }

    fn m_iff(&mut self) -> Result<MathExpr, ParseError> {
        let mut l = self.m_implies()?;
        while self.at(&Tok::Math('⇔')) || self.at_ident("iff") {
            self.bump();
            let r = self.m_implies()?;
            l = mbin(MathBin::Iff, l, r);
        }
        Ok(l)
    }

    fn m_implies(&mut self) -> Result<MathExpr, ParseError> {
        let l = self.m_or()?;
        if self.at(&Tok::Math('⇒')) || self.at_ident("implies") {
            self.bump();
            let r = self.m_implies()?; // right-assoc
            return Ok(mbin(MathBin::Implies, l, r));
        }
        Ok(l)
    }

    fn m_or(&mut self) -> Result<MathExpr, ParseError> {
        let mut l = self.m_and()?;
        loop {
            if self.at(&Tok::Math('∨')) || self.at(&Tok::Kw(Kw::Or)) {
                self.bump();
                let r = self.m_and()?;
                l = mbin(MathBin::Or, l, r);
            } else if self.at(&Tok::Math('⊕')) || self.at_ident("xor") {
                self.bump();
                let r = self.m_and()?;
                l = mbin(MathBin::Xor, l, r);
            } else {
                break;
            }
        }
        Ok(l)
    }

    fn m_and(&mut self) -> Result<MathExpr, ParseError> {
        let mut l = self.m_not()?;
        while self.at(&Tok::Math('∧')) || self.at(&Tok::Kw(Kw::And)) {
            self.bump();
            let r = self.m_not()?;
            l = mbin(MathBin::And, l, r);
        }
        Ok(l)
    }

    fn m_not(&mut self) -> Result<MathExpr, ParseError> {
        if self.at(&Tok::Math('¬')) || self.at(&Tok::Kw(Kw::Not)) {
            let start = self.span();
            self.bump();
            let e = self.m_not()?;
            return Ok(MathExpr {
                span: start.merge(e.span),
                kind: MathKind::Unary {
                    op: MathUnary::Not,
                    expr: Box::new(e),
                },
            });
        }
        self.m_cmp()
    }

    fn m_cmp(&mut self) -> Result<MathExpr, ParseError> {
        let l = self.m_range()?;
        let op = match self.peek() {
            Tok::Assign | Tok::Eq => MathBin::Eq,
            Tok::NotEq => MathBin::Ne,
            Tok::Lt => MathBin::Lt,
            Tok::LtEq => MathBin::Le,
            Tok::Gt => MathBin::Gt,
            Tok::GtEq => MathBin::Ge,
            Tok::Math('∈') | Tok::Kw(Kw::In) => MathBin::In,
            Tok::Math('∉') => MathBin::NotIn,
            Tok::Math('⊆') => MathBin::SubsetEq,
            Tok::Math('⊂') => MathBin::Subset,
            Tok::Math('⊇') => MathBin::Superset,
            _ => return Ok(l),
        };
        self.bump();
        let r = self.m_range()?;
        Ok(mbin(op, l, r))
    }

    fn m_range(&mut self) -> Result<MathExpr, ParseError> {
        let l = self.m_set()?;
        // `a..b` — two consecutive dots.
        if self.at(&Tok::Dot) && matches!(self.peek_at(1), Tok::Dot) {
            self.bump();
            self.bump();
            let r = self.m_set()?;
            let span = l.span.merge(r.span);
            return Ok(MathExpr {
                span,
                kind: MathKind::Range {
                    lo: Box::new(l),
                    hi: Box::new(r),
                },
            });
        }
        Ok(l)
    }

    fn m_set(&mut self) -> Result<MathExpr, ParseError> {
        let mut l = self.m_add()?;
        loop {
            let op = match self.peek() {
                Tok::Math('∪') => MathBin::Union,
                Tok::Math('∩') => MathBin::Inter,
                Tok::Math('∖') => MathBin::SetDiff,
                Tok::Math('△') => MathBin::SymDiff,
                // `\` has no ASCII token; `setminus` spelling.
                Tok::Ident(w) if matches!(w.as_str(), "setminus" | "set_difference") => {
                    MathBin::SetDiff
                }
                Tok::Ident(w) if w == "union" => MathBin::Union,
                Tok::Ident(w) if matches!(w.as_str(), "intersect" | "intersection") => {
                    MathBin::Inter
                }
                Tok::Ident(w) if w == "symmetric_difference" => MathBin::SymDiff,
                _ => break,
            };
            self.bump();
            let r = self.m_add()?;
            l = mbin(op, l, r);
        }
        Ok(l)
    }

    fn m_add(&mut self) -> Result<MathExpr, ParseError> {
        let mut l = self.m_mul()?;
        loop {
            let op = match self.peek() {
                Tok::Plus => MathBin::Add,
                Tok::Minus => MathBin::Sub,
                _ => break,
            };
            self.bump();
            let r = self.m_mul()?;
            l = mbin(op, l, r);
        }
        Ok(l)
    }

    pub(crate) fn m_mul(&mut self) -> Result<MathExpr, ParseError> {
        let mut l = self.m_unary()?;
        loop {
            let op = match self.peek() {
                Tok::Star => MathBin::Mul,
                Tok::Slash => MathBin::Div,
                Tok::SlashSlash => MathBin::FloorDiv,
                Tok::Percent => MathBin::Mod,
                Tok::Math('⊙') => MathBin::Hadamard,
                Tok::Math('⊗') => MathBin::Kron,
                Tok::Math('×') => MathBin::Cross,
                Tok::Math('∘') => MathBin::Compose,
                Tok::Kw(Kw::Mut) => break, // never valid here; defensive
                _ => break,
            };
            self.bump();
            let r = self.m_unary()?;
            l = mbin(op, l, r);
        }
        Ok(l)
    }

    fn m_unary(&mut self) -> Result<MathExpr, ParseError> {
        let _depth = self.enter_parse_frame()?;
        let start = self.span();
        if self.at(&Tok::Minus) {
            self.bump();
            let e = self.m_unary()?;
            return Ok(MathExpr {
                span: start.merge(e.span),
                kind: MathKind::Unary {
                    op: MathUnary::Neg,
                    expr: Box::new(e),
                },
            });
        }
        if self.at(&Tok::Math('√')) || self.at(&Tok::Math('∛')) {
            let op = if self.at(&Tok::Math('√')) {
                MathUnary::Sqrt
            } else {
                MathUnary::Cbrt
            };
            self.bump();
            let e = self.m_unary()?;
            return Ok(MathExpr {
                span: start.merge(e.span),
                kind: MathKind::Unary {
                    op,
                    expr: Box::new(e),
                },
            });
        }
        self.m_pow()
    }

    fn m_pow(&mut self) -> Result<MathExpr, ParseError> {
        let _depth = self.enter_parse_frame()?;
        let base = self.m_postfix()?;
        if self.at(&Tok::Caret) {
            self.bump();
            // `^T` = transpose; otherwise right-associative power.
            if let Tok::Ident(w) = self.peek().clone() {
                if w == "T" {
                    self.bump();
                    let span = base.span.merge(self.prev_span());
                    let t = MathExpr {
                        span,
                        kind: MathKind::Transpose(Box::new(base)),
                    };
                    // Allow further postfix/power after transpose.
                    return self.m_pow_tail(t);
                }
            }
            let exp = self.m_unary()?; // right-assoc via unary→pow recursion
            let span = base.span.merge(exp.span);
            return Ok(MathExpr {
                span,
                kind: MathKind::Binary {
                    op: MathBin::Pow,
                    left: Box::new(base),
                    right: Box::new(exp),
                },
            });
        }
        Ok(base)
    }

    fn m_pow_tail(&mut self, base: MathExpr) -> Result<MathExpr, ParseError> {
        let _depth = self.enter_parse_frame()?;
        if self.at(&Tok::Caret) {
            self.bump();
            let exp = self.m_unary()?;
            let span = base.span.merge(exp.span);
            return Ok(MathExpr {
                span,
                kind: MathKind::Binary {
                    op: MathBin::Pow,
                    left: Box::new(base),
                    right: Box::new(exp),
                },
            });
        }
        Ok(base)
    }

    fn m_postfix(&mut self) -> Result<MathExpr, ParseError> {
        let mut e = self.m_atom()?;
        loop {
            match self.peek() {
                Tok::Dot if !matches!(self.peek_at(1), Tok::Dot) => {
                    self.bump();
                    let name = self.ident("attribute name")?;
                    let span = e.span.merge(self.prev_span());
                    e = MathExpr {
                        span,
                        kind: MathKind::Attr {
                            obj: Box::new(e),
                            name,
                        },
                    };
                }
                Tok::LParen => {
                    self.bump();
                    let mut args = Vec::new();
                    loop {
                        if self.eat(&Tok::RParen) {
                            break;
                        }
                        args.push(self.math_expr()?);
                        // `D_KL(p ‖ q)` — ‖ separates arguments.
                        if self.eat(&Tok::Math('‖')) || self.eat(&Tok::Comma) {
                            continue;
                        }
                        self.expect_tok(&Tok::RParen, "')' closing the call")?;
                        break;
                    }
                    let span = e.span.merge(self.prev_span());
                    e = MathExpr {
                        span,
                        kind: MathKind::Call {
                            func: Box::new(e),
                            args,
                        },
                    };
                }
                Tok::LBracket => {
                    self.bump();
                    let idx = self.math_expr()?;
                    self.expect_tok(&Tok::RBracket, "']'")?;
                    let span = e.span.merge(self.prev_span());
                    e = MathExpr {
                        span,
                        kind: MathKind::Index {
                            obj: Box::new(e),
                            index: Box::new(idx),
                        },
                    };
                }
                Tok::Bang => {
                    self.bump();
                    let span = e.span.merge(self.prev_span());
                    e = MathExpr {
                        span,
                        kind: MathKind::Factorial(Box::new(e)),
                    };
                }
                _ => break,
            }
        }
        Ok(e)
    }

    fn m_atom(&mut self) -> Result<MathExpr, ParseError> {
        let start = self.span();
        match self.peek().clone() {
            Tok::Int(v) => {
                self.bump();
                Ok(mk(start, MathKind::Int(v)))
            }
            Tok::BigInt(text) => {
                self.bump();
                Ok(mk(start, MathKind::BigInt(text)))
            }
            // Equation decimal/scientific literals are exact rationals
            // (§5.28): keep the canonical source text, not the rounded f64.
            Tok::Float(_, raw) => {
                self.bump();
                Ok(mk(start, MathKind::Decimal(raw)))
            }
            Tok::Str(s) => {
                self.bump();
                Ok(mk(start, MathKind::Str(s)))
            }
            Tok::Kw(Kw::True) => {
                self.bump();
                Ok(mk(start, MathKind::Bool(true)))
            }
            Tok::Kw(Kw::False) => {
                self.bump();
                Ok(mk(start, MathKind::Bool(false)))
            }
            Tok::Math('∞') => {
                self.bump();
                Ok(mk(start, MathKind::Infinity))
            }
            // Quantifiers.
            Tok::Math('∀') => {
                self.bump();
                self.quantifier(start, QuantKind::Forall)
            }
            Tok::Math('∃') => {
                self.bump();
                let q = if self.eat(&Tok::Bang) {
                    QuantKind::ExistsUnique
                } else {
                    QuantKind::Exists
                };
                self.quantifier(start, q)
            }
            // Big operators.
            Tok::Math('Σ') => {
                self.bump();
                self.big_op(start, BigOpKind::Sum)
            }
            Tok::Math('Π') => {
                self.bump();
                self.big_op(start, BigOpKind::Prod)
            }
            Tok::Math('⋃') => {
                self.bump();
                self.big_op(start, BigOpKind::UnionN)
            }
            Tok::Math('⋂') => {
                self.bump();
                self.big_op(start, BigOpKind::InterN)
            }
            Tok::Math('∫') => {
                self.bump();
                self.integral(start)
            }
            Tok::Math('∮') => Err(self.err(
                "∮ is reserved notation (no v0 kernel) — math.NotImplemented, \
                 see FUNDAMENTAL_MATHEMATICAL_OPERATORS.md §4",
            )),
            // Differential operators.
            Tok::Math('∇') => {
                self.bump();
                // ∇² = Hessian, ∇^2 likewise; ∇·/∇× reserved.
                let op = if self.at(&Tok::Caret) && matches!(self.peek_at(1), Tok::Int(2)) {
                    self.bump();
                    self.bump();
                    DiffKind::Hessian
                } else {
                    DiffKind::Grad
                };
                let target = self.m_postfix()?;
                Ok(mk(
                    start.merge(target.span),
                    MathKind::Diff {
                        op,
                        target: Box::new(target),
                    },
                ))
            }
            Tok::Math('Δ') => {
                self.bump();
                let target = self.m_postfix()?;
                Ok(mk(
                    start.merge(target.span),
                    MathKind::Diff {
                        op: DiffKind::Laplacian,
                        target: Box::new(target),
                    },
                ))
            }
            Tok::Math('∂') => {
                // ∂f/∂x
                self.bump();
                let target = self.m_postfix()?;
                self.expect_tok(&Tok::Slash, "'/' in ∂f/∂x")?;
                self.expect_tok(&Tok::Math('∂'), "'∂' in ∂f/∂x")?;
                let var = self.ident("partial variable")?;
                Ok(mk(
                    start.merge(self.prev_span()),
                    MathKind::Diff {
                        op: DiffKind::Partial(var),
                        target: Box::new(target),
                    },
                ))
            }
            // Delimited forms.
            Tok::Math('⟨') => {
                self.bump();
                let l = self.math_expr()?;
                self.expect_tok(&Tok::Comma, "',' in inner product")?;
                let r = self.math_expr()?;
                self.expect_tok(&Tok::Math('⟩'), "'⟩' closing inner product")?;
                Ok(mk(
                    start.merge(self.prev_span()),
                    MathKind::Inner(Box::new(l), Box::new(r)),
                ))
            }
            Tok::Math('‖') => {
                self.bump();
                let e = self.math_expr()?;
                self.expect_tok(&Tok::Math('‖'), "'‖' closing norm")?;
                let p = self.norm_subscript()?;
                Ok(mk(
                    start.merge(self.prev_span()),
                    MathKind::Norm {
                        expr: Box::new(e),
                        p,
                    },
                ))
            }
            Tok::Pipe => {
                self.bump();
                let e = self.math_expr()?;
                self.expect_tok(&Tok::Pipe, "'|' closing absolute value")?;
                Ok(mk(
                    start.merge(self.prev_span()),
                    MathKind::Abs(Box::new(e)),
                ))
            }
            Tok::LParen => {
                self.bump();
                let first = self.math_expr()?;
                if self.eat(&Tok::Comma) {
                    let mut items = vec![first];
                    loop {
                        if self.at(&Tok::RParen) {
                            break;
                        }
                        items.push(self.math_expr()?);
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect_tok(&Tok::RParen, "')'")?;
                    Ok(mk(start.merge(self.prev_span()), MathKind::Tuple(items)))
                } else {
                    self.expect_tok(&Tok::RParen, "')'")?;
                    Ok(first)
                }
            }
            Tok::LBracket => {
                self.bump();
                let mut items = Vec::new();
                loop {
                    if self.eat(&Tok::RBracket) {
                        break;
                    }
                    items.push(self.math_expr()?);
                    if !self.eat(&Tok::Comma) {
                        self.expect_tok(&Tok::RBracket, "']'")?;
                        break;
                    }
                }
                Ok(mk(start.merge(self.prev_span()), MathKind::List(items)))
            }
            Tok::LBrace => {
                self.bump();
                // Set builder `{ x ∈ D : P }` or set literal `{a, b}`.
                if let Tok::Ident(var) = self.peek().clone() {
                    if matches!(self.peek_at(1), Tok::Math('∈') | Tok::Kw(Kw::In)) {
                        self.bump();
                        self.bump();
                        let domain = self.m_range()?;
                        self.expect_tok(&Tok::Colon, "':' in set builder")?;
                        let pred = self.math_expr()?;
                        self.expect_tok(&Tok::RBrace, "'}' closing set builder")?;
                        let bspan = start.merge(self.prev_span());
                        return Ok(mk(
                            bspan,
                            MathKind::SetBuilder {
                                binder: Box::new(Binder {
                                    span: bspan,
                                    var,
                                    domain,
                                }),
                                pred: Box::new(pred),
                            },
                        ));
                    }
                }
                let mut items = Vec::new();
                loop {
                    if self.eat(&Tok::RBrace) {
                        break;
                    }
                    items.push(self.math_expr()?);
                    if !self.eat(&Tok::Comma) {
                        self.expect_tok(&Tok::RBrace, "'}'")?;
                        break;
                    }
                }
                Ok(mk(start.merge(self.prev_span()), MathKind::SetLit(items)))
            }
            Tok::Ident(w) => self.m_ident_atom(start, w),
            other => Err(self.err(format!(
                "expected a mathematical expression, found {other:?}"
            ))),
        }
    }

    /// Identifier-led atoms: ASCII operator spellings and special forms.
    fn m_ident_atom(&mut self, start: Span, w: String) -> Result<MathExpr, ParseError> {
        // Trailing-underscore fusion: `argmin_{` lexes as Ident("argmin_").
        let (base, fused_binder) = match w.strip_suffix('_') {
            Some(b) if matches!(self.peek_at(1), Tok::LBrace) => (b.to_string(), true),
            _ => (w.clone(), false),
        };
        match base.as_str() {
            "forall" => {
                self.bump();
                return self.quantifier(start, QuantKind::Forall);
            }
            "exists" => {
                self.bump();
                let q = if self.eat(&Tok::Bang) {
                    QuantKind::ExistsUnique
                } else {
                    QuantKind::Exists
                };
                return self.quantifier(start, q);
            }
            "sum" => {
                self.bump();
                return self.big_op(start, BigOpKind::Sum);
            }
            "prod" => {
                self.bump();
                return self.big_op(start, BigOpKind::Prod);
            }
            "integral" => {
                self.bump();
                return self.integral(start);
            }
            "lim" => {
                self.bump();
                return self.limit(start);
            }
            "grad" if !matches!(self.peek_at(1), Tok::LParen) => {
                self.bump();
                let target = self.m_postfix()?;
                return Ok(mk(
                    start.merge(target.span),
                    MathKind::Diff {
                        op: DiffKind::Grad,
                        target: Box::new(target),
                    },
                ));
            }
            "jvp" if matches!(self.peek_at(1), Tok::LParen) => {
                self.bump();
                self.bump();
                let target = self.math_expr()?;
                self.expect_tok(&Tok::Comma, "',' between jvp target and tangent")?;
                let tangent = self.math_expr()?;
                if self.eat(&Tok::Comma) {
                    return Err(self.err("jvp expects exactly target and tangent"));
                }
                self.expect_tok(&Tok::RParen, "')' closing jvp")?;
                return Ok(mk(
                    start.merge(self.prev_span()),
                    MathKind::Call {
                        func: Box::new(mk(start, MathKind::Name("jvp".into()))),
                        args: vec![target, tangent],
                    },
                ));
            }
            "jacobian" | "hessian" if matches!(self.peek_at(1), Tok::LParen) => {
                self.bump();
                self.bump();
                let target = self.math_expr()?;
                if self.eat(&Tok::Comma) {
                    return Err(self.err(format!("{base} expects exactly one target expression")));
                }
                self.expect_tok(&Tok::RParen, "')' closing the differential call")?;
                let op = if base == "jacobian" {
                    DiffKind::Jacobian
                } else {
                    DiffKind::Hessian
                };
                return Ok(mk(
                    start.merge(self.prev_span()),
                    MathKind::Diff {
                        op,
                        target: Box::new(target),
                    },
                ));
            }
            "d" if matches!(self.peek_at(1), Tok::Slash) => {
                // `d/dx f(x)`
                self.bump();
                self.bump();
                let dv = self.ident("d<var>")?;
                let var = dv
                    .strip_prefix('d')
                    .filter(|r| !r.is_empty())
                    .ok_or_else(|| self.err("expected d<var> in d/d<var>"))?
                    .to_string();
                let target = self.m_postfix()?;
                return Ok(mk(
                    start.merge(target.span),
                    MathKind::Diff {
                        op: DiffKind::Deriv(var),
                        target: Box::new(target),
                    },
                ));
            }
            "min" | "max" | "argmin" | "argmax" | "sup" | "inf" => {
                let op = match base.as_str() {
                    "min" => OptKind::Min,
                    "max" => OptKind::Max,
                    "argmin" => OptKind::Argmin,
                    "argmax" => OptKind::Argmax,
                    "sup" => OptKind::Sup,
                    _ => OptKind::Inf,
                };
                // Binder form: `argmin_{x ∈ D} body [s.t. cs]`; otherwise an
                // ordinary call like `min(a, b)` falls through to Name.
                let has_binder = fused_binder
                    || (matches!(self.peek_at(1), Tok::Ident(u) if u == "_")
                        && matches!(self.peek_at(2), Tok::LBrace));
                let has_ascii_binder = matches!(self.peek_at(1), Tok::LParen)
                    && matches!(self.peek_at(2), Tok::Ident(_))
                    && matches!(self.peek_at(3), Tok::Math('∈') | Tok::Kw(Kw::In));
                if has_binder || has_ascii_binder {
                    self.bump(); // the (possibly fused) ident
                    let binder = if has_ascii_binder {
                        self.bump(); // "("
                        let var = self.ident("binder variable")?;
                        self.bump(); // "in" / "∈"
                        let domain = self.m_range()?;
                        self.expect_tok(&Tok::RParen, "')' closing the binder")?;
                        Binder {
                            span: start.merge(self.prev_span()),
                            var,
                            domain,
                        }
                    } else {
                        if !fused_binder {
                            self.bump(); // "_"
                        }
                        self.braced_binder()?
                    };
                    let body = self.m_add()?;
                    let constraints = self.constraint_tail()?;
                    return Ok(mk(
                        start.merge(self.prev_span()),
                        MathKind::Opt {
                            op,
                            binder: Some(Box::new(binder)),
                            body: Box::new(body),
                            constraints,
                        },
                    ));
                }
            }
            _ => {}
        }
        self.bump();
        Ok(mk(start, MathKind::Name(w)))
    }

    /// Bare binder for quantifiers: `x ∈ D` (no braces).
    fn quantifier(&mut self, start: Span, q: QuantKind) -> Result<MathExpr, ParseError> {
        let var = self.ident("quantified variable")?;
        if !(self.eat(&Tok::Math('∈')) || self.eat(&Tok::Kw(Kw::In))) {
            return Err(self.err("expected '∈'/'in' after quantified variable"));
        }
        let domain = self.m_range()?;
        self.expect_tok(&Tok::Colon, "':' before the quantified predicate")?;
        let pred = self.math_expr()?;
        let span = start.merge(self.prev_span());
        Ok(mk(
            span,
            MathKind::Quant {
                q,
                binder: Box::new(Binder { span, var, domain }),
                pred: Box::new(pred),
            },
        ))
    }

    /// `_{i ∈ D}` or `_{i = lo}^{hi}` after a big operator; ASCII form
    /// `sum(i in D)` when the next token is '('.
    fn big_op(&mut self, start: Span, op: BigOpKind) -> Result<MathExpr, ParseError> {
        let binder = if self.at(&Tok::LParen) {
            self.bump();
            let var = self.ident("binder variable")?;
            if !(self.eat(&Tok::Math('∈')) || self.eat(&Tok::Kw(Kw::In))) {
                return Err(self.err("expected 'in' in binder"));
            }
            let domain = self.m_range()?;
            self.expect_tok(&Tok::RParen, "')'")?;
            let span = start.merge(self.prev_span());
            Binder { span, var, domain }
        } else {
            if !self.eat_underscore() {
                return Err(self.err("expected '_{binder}' after big operator"));
            }
            self.braced_binder()?
        };
        let body = self.m_mul()?;
        Ok(mk(
            start.merge(body.span),
            MathKind::BigOp {
                op,
                binder: Box::new(binder),
                body: Box::new(body),
            },
        ))
    }

    /// `∫_{a}^{b} body d<var>` / `integral(a, b) body d<var>`.
    fn integral(&mut self, start: Span) -> Result<MathExpr, ParseError> {
        let (lo, hi) = if self.at(&Tok::LParen) {
            self.bump();
            let lo = self.math_expr()?;
            self.expect_tok(&Tok::Comma, "','")?;
            let hi = self.math_expr()?;
            self.expect_tok(&Tok::RParen, "')'")?;
            (lo, hi)
        } else {
            if !self.eat_underscore() {
                return Err(self.err("expected '_{lower}' after ∫"));
            }
            self.expect_tok(&Tok::LBrace, "'{'")?;
            let lo = self.math_expr()?;
            self.expect_tok(&Tok::RBrace, "'}'")?;
            self.expect_tok(&Tok::Caret, "'^{upper}' after ∫ lower bound")?;
            self.expect_tok(&Tok::LBrace, "'{'")?;
            let hi = self.math_expr()?;
            self.expect_tok(&Tok::RBrace, "'}'")?;
            (lo, hi)
        };
        let body = self.m_add()?;
        // The measure token: `dx`, `dt`, ...
        let dv = self.ident("integration measure d<var>")?;
        let var = dv
            .strip_prefix('d')
            .filter(|r| !r.is_empty())
            .ok_or_else(|| self.err("expected d<var> closing the integral"))?
            .to_string();
        Ok(mk(
            start.merge(self.prev_span()),
            MathKind::Integral {
                var,
                lo: Box::new(lo),
                hi: Box::new(hi),
                body: Box::new(body),
            },
        ))
    }

    /// `lim(x -> a) body`.
    fn limit(&mut self, start: Span) -> Result<MathExpr, ParseError> {
        self.expect_tok(&Tok::LParen, "'(' after lim")?;
        let var = self.ident("limit variable")?;
        self.expect_tok(&Tok::Arrow, "'->' in lim")?;
        let to = self.math_expr()?;
        self.expect_tok(&Tok::RParen, "')'")?;
        let body = self.m_add()?;
        Ok(mk(
            start.merge(body.span),
            MathKind::Limit {
                var,
                to: Box::new(to),
                body: Box::new(body),
            },
        ))
    }

    /// `{ var ∈ D }` or `{ var = lo }^{hi}` (cursor at '{'). A two-element
    /// bracket list as the domain is a continuous interval.
    fn braced_binder(&mut self) -> Result<Binder, ParseError> {
        let start = self.span();
        self.expect_tok(&Tok::LBrace, "'{' opening the binder")?;
        let var = self.ident("binder variable")?;
        let domain = if self.eat(&Tok::Math('∈')) || self.eat(&Tok::Kw(Kw::In)) {
            let mut d = self.m_range()?;
            // In binder position, [a, b] means the continuous interval.
            if let MathKind::List(items) = &d.kind {
                if items.len() == 2 {
                    d = MathExpr {
                        span: d.span,
                        kind: MathKind::Interval {
                            lo: Box::new(items[0].clone()),
                            hi: Box::new(items[1].clone()),
                        },
                    };
                }
            }
            self.expect_tok(&Tok::RBrace, "'}' closing the binder")?;
            d
        } else if self.eat(&Tok::Assign) {
            let lo = self.math_expr()?;
            self.expect_tok(&Tok::RBrace, "'}' closing the binder")?;
            self.expect_tok(&Tok::Caret, "'^{upper}' after `_{i = lo}`")?;
            self.expect_tok(&Tok::LBrace, "'{'")?;
            let hi = self.math_expr()?;
            self.expect_tok(&Tok::RBrace, "'}'")?;
            let span = lo.span.merge(hi.span);
            MathExpr {
                span,
                kind: MathKind::Range {
                    lo: Box::new(lo),
                    hi: Box::new(hi),
                },
            }
        } else {
            return Err(self.err("expected '∈ domain' or '= lower' in binder"));
        };
        Ok(Binder {
            span: start.merge(self.prev_span()),
            var,
            domain,
        })
    }

    /// `s.t. c1, c2, ...` / `subject to c1, ...` — optional.
    fn constraint_tail(&mut self) -> Result<Vec<MathExpr>, ParseError> {
        let has = if self.at_ident("s")
            && matches!(self.peek_at(1), Tok::Dot)
            && matches!(self.peek_at(2), Tok::Ident(t) if t == "t")
            && matches!(self.peek_at(3), Tok::Dot)
        {
            self.bump();
            self.bump();
            self.bump();
            self.bump();
            true
        } else if self.at_ident("subject") {
            self.bump();
            if !self.eat_ident("to") {
                return Err(self.err("expected 'to' after 'subject'"));
            }
            true
        } else {
            false
        };
        if !has {
            return Ok(Vec::new());
        }
        let mut cs = vec![self.math_expr()?];
        while self.eat(&Tok::Comma) {
            cs.push(self.math_expr()?);
        }
        Ok(cs)
    }

    fn norm_subscript(&mut self) -> Result<Option<Box<MathExpr>>, ParseError> {
        // `_2` lexes as Ident("_2"); `_∞` as Ident("_") + Math('∞');
        // `_p` as Ident("_p").
        match self.peek().clone() {
            Tok::Ident(w) if w.starts_with('_') && w.len() > 1 => {
                self.bump();
                let rest = &w[1..];
                let kind = match rest.parse::<i64>() {
                    Ok(n) => MathKind::Int(n),
                    Err(_) => MathKind::Name(rest.to_string()),
                };
                Ok(Some(Box::new(mk(self.prev_span(), kind))))
            }
            Tok::Ident(w) if w == "_" && matches!(self.peek_at(1), Tok::Math('∞')) => {
                self.bump();
                self.bump();
                Ok(Some(Box::new(mk(self.prev_span(), MathKind::Infinity))))
            }
            _ => Ok(None),
        }
    }

    fn eat_underscore(&mut self) -> bool {
        if matches!(self.peek(), Tok::Ident(w) if w == "_") {
            self.bump();
            true
        } else {
            false
        }
    }
}

fn mk(span: Span, kind: MathKind) -> MathExpr {
    MathExpr { span, kind }
}

fn mbin(op: MathBin, l: MathExpr, r: MathExpr) -> MathExpr {
    let span = l.span.merge(r.span);
    MathExpr {
        span,
        kind: MathKind::Binary {
            op,
            left: Box::new(l),
            right: Box::new(r),
        },
    }
}
