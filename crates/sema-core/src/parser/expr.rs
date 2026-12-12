//! Expressions, patterns, and types. Precedence (loosest to tightest):
//! lambda `=>` → tap `|>` → or → and → not → comparison (incl. `~=`, in) →
//! bitor → bitxor → bitand → shift → additive → multiplicative → unary →
//! postfix (call/index/attr/`?`) → atom.

use super::{ParseError, Parser};
use crate::ast::*;
use crate::lexer;
use crate::span::Span;
use crate::token::{Kw, Tok, Token};

/// The `parallel` operation words (LANGUAGE §5.17).
const PARALLEL_OPS: [&str; 6] = ["map", "filter", "find", "any", "all", "reduce"];

impl Parser {
    pub(crate) fn expr(&mut self) -> Result<Expr, ParseError> {
        let _depth = self.enter_parse_frame()?;
        self.lambda_expr()
    }

    fn lambda_expr(&mut self) -> Result<Expr, ParseError> {
        let _depth = self.enter_parse_frame()?;
        let start = self.span();
        // Python-style `lambda x, y: body` (soft keyword).
        if self.at_ident("lambda")
            && !matches!(
                self.peek_at(1),
                Tok::FatArrow | Tok::Dot | Tok::LParen | Tok::Assign
            )
        {
            self.bump(); // 'lambda'
            let mut params = Vec::new();
            if !self.at(&Tok::Colon) {
                loop {
                    let pstart = self.span();
                    let name = self.ident("lambda parameter")?;
                    params.push(Param {
                        span: pstart,
                        name,
                        ty: None,
                        default: None,
                        kind: ParamKind::Normal,
                    });
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
            }
            self.expect_tok(&Tok::Colon, "':' in lambda")?;
            let body = self.lambda_expr()?;
            return Ok(Expr {
                span: start.merge(self.prev_span()),
                kind: ExprKind::Lambda {
                    params,
                    body: Box::new(body),
                },
            });
        }
        // `x => body`
        if matches!(self.peek(), Tok::Ident(_)) && matches!(self.peek_at(1), Tok::FatArrow) {
            let name = self.ident("lambda parameter")?;
            self.bump(); // =>
            let body = self.lambda_expr()?;
            return Ok(Expr {
                span: start.merge(self.prev_span()),
                kind: ExprKind::Lambda {
                    params: vec![Param {
                        span: start,
                        name,
                        ty: None,
                        default: None,
                        kind: ParamKind::Normal,
                    }],
                    body: Box::new(body),
                },
            });
        }
        // `(a, b) => body` — backtrack if the paren group isn't a lambda head.
        if matches!(self.peek(), Tok::LParen) {
            let save = self.save();
            if let Some(params) = self.try_lambda_params() {
                if self.at(&Tok::FatArrow) {
                    self.bump();
                    let body = self.lambda_expr()?;
                    return Ok(Expr {
                        span: start.merge(self.prev_span()),
                        kind: ExprKind::Lambda {
                            params,
                            body: Box::new(body),
                        },
                    });
                }
            }
            self.restore(save);
        }
        self.cond_expr()
    }

    /// Python conditional expression: `then if cond else else_`. The leading
    /// value parses first; a trailing `if` turns it into a `Cond`. Right-
    /// associative in the `else` branch so `a if p else b if q else c` chains.
    fn cond_expr(&mut self) -> Result<Expr, ParseError> {
        let _depth = self.enter_parse_frame()?;
        let then = self.tap_expr()?;
        if self.at(&Tok::Kw(Kw::If)) {
            self.bump(); // `if`
            let cond = self.tap_expr()?;
            self.expect_tok(&Tok::Kw(Kw::Else), "'else' in conditional expression")?;
            let else_ = self.cond_expr()?;
            let span = then.span.merge(else_.span);
            return Ok(Expr {
                span,
                kind: ExprKind::Cond {
                    then: Box::new(then),
                    cond: Box::new(cond),
                    else_: Box::new(else_),
                },
            });
        }
        Ok(then)
    }

    fn try_lambda_params(&mut self) -> Option<Vec<Param>> {
        // Cursor sits on '('. Only names (with optional types) qualify.
        self.bump();
        let mut params = Vec::new();
        loop {
            match self.peek().clone() {
                Tok::RParen => {
                    self.bump();
                    return Some(params);
                }
                Tok::Ident(name) => {
                    let start = self.span();
                    self.bump();
                    let ty = if self.at(&Tok::Colon) {
                        self.bump();
                        match self.type_() {
                            Ok(t) => Some(t),
                            Err(_) => return None,
                        }
                    } else {
                        None
                    };
                    params.push(Param {
                        span: start,
                        name,
                        ty,
                        default: None,
                        kind: ParamKind::Normal,
                    });
                    if self.at(&Tok::Comma) {
                        self.bump();
                    } else if self.at(&Tok::RParen) {
                        self.bump();
                        return Some(params);
                    } else {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }

    /// A list/set element, which may be a `...expr` spread (§5.29).
    fn list_elem(&mut self) -> Result<Expr, ParseError> {
        if self.at(&Tok::Ellipsis) {
            let start = self.span();
            self.bump();
            let inner = self.expr()?;
            return Ok(Expr {
                span: start.merge(self.prev_span()),
                kind: ExprKind::Spread(Box::new(inner)),
            });
        }
        self.expr()
    }

    pub(crate) fn save(&self) -> usize {
        self.pos_get()
    }

    pub(crate) fn restore(&mut self, p: usize) {
        self.pos_set(p);
    }

    fn tap_expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.iff_expr()?;
        while self.at(&Tok::TapPipe) {
            self.bump();
            let sink = self.postfix_expr()?;
            let span = left.span.merge(sink.span);
            left = Expr {
                span,
                kind: ExprKind::Tap {
                    value: Box::new(left),
                    sink: Box::new(sink),
                },
            };
        }
        Ok(left)
    }

    fn iff_expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.implies_expr()?;
        while self.at(&Tok::Math('⇔')) {
            self.bump();
            let right = self.implies_expr()?;
            left = bin(BinOp::Iff, left, right);
        }
        Ok(left)
    }

    fn implies_expr(&mut self) -> Result<Expr, ParseError> {
        let left = self.or_expr()?;
        if self.at(&Tok::Math('⇒')) {
            self.bump();
            return Ok(bin(BinOp::Implies, left, self.implies_expr()?));
        }
        Ok(left)
    }

    fn or_expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.and_expr()?;
        loop {
            // `or`, strict `xor`, and their semantic `~or`/`~xor` forms (§5.30).
            let op = if self.at(&Tok::Kw(Kw::Or)) {
                self.bump();
                BinOp::Or
            } else if self.at(&Tok::Math('∨')) {
                self.bump();
                BinOp::TruthOr
            } else if self.at(&Tok::Math('⊕')) {
                self.bump();
                BinOp::TruthXor
            } else if self.at_ident("xor") {
                self.bump();
                BinOp::Xor
            } else if self.at(&Tok::Tilde) && matches!(self.peek_at(1), Tok::Kw(Kw::Or)) {
                self.bump();
                self.bump();
                BinOp::SemOr
            } else if self.at(&Tok::Tilde) && matches!(self.peek_at(1), Tok::Ident(w) if w == "xor")
            {
                self.bump();
                self.bump();
                BinOp::SemXor
            } else {
                break;
            };
            let right = self.and_expr()?;
            left = bin(op, left, right);
        }
        Ok(left)
    }

    fn and_expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.not_expr()?;
        loop {
            let op = if self.at(&Tok::Kw(Kw::And)) {
                self.bump();
                BinOp::And
            } else if self.at(&Tok::Math('∧')) {
                self.bump();
                BinOp::TruthAnd
            } else if self.at(&Tok::Tilde) && matches!(self.peek_at(1), Tok::Kw(Kw::And)) {
                self.bump();
                self.bump();
                BinOp::SemAnd
            } else {
                break;
            };
            let right = self.not_expr()?;
            left = bin(op, left, right);
        }
        Ok(left)
    }

    fn not_expr(&mut self) -> Result<Expr, ParseError> {
        // `not x`, semantic `~not x`, and bitwise `bitnot x` (since `~` is the
        // semantic sigil, bitwise NOT is spelled `bitnot`, §5.29/§5.30).
        let op = if self.at(&Tok::Kw(Kw::Not)) {
            Some(UnaryOp::Not)
        } else if self.at(&Tok::Math('¬')) {
            Some(UnaryOp::TruthNot)
        } else if self.at(&Tok::Tilde) && matches!(self.peek_at(1), Tok::Kw(Kw::Not)) {
            Some(UnaryOp::SemNot)
        } else if self.at_ident("bitnot") {
            Some(UnaryOp::BitNot)
        } else {
            None
        };
        if let Some(op) = op {
            let start = self.span();
            self.bump();
            if op == UnaryOp::SemNot {
                self.bump(); // the `not` keyword after `~`
            }
            let e = self.not_expr()?;
            return Ok(Expr {
                span: start.merge(e.span),
                kind: ExprKind::Unary {
                    op,
                    expr: Box::new(e),
                },
            });
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.set_expr()?;
        // Track only comparisons consumed by this invocation. Inspecting
        // `left.kind` mistakes a parenthesized comparison for the first leg of
        // a chain: `(a < b) == expected` must compare the boolean result.
        let mut previous_comparison_right = None;
        loop {
            let op = match self.peek() {
                Tok::Eq => BinOp::Eq,
                Tok::NotEq => BinOp::NotEq,
                Tok::Lt => BinOp::Lt,
                Tok::LtEq => BinOp::LtEq,
                Tok::Gt => BinOp::Gt,
                Tok::GtEq => BinOp::GtEq,
                Tok::SemLt => BinOp::SemLt,
                Tok::SemGt => BinOp::SemGt,
                Tok::SemLe => BinOp::SemLe,
                Tok::SemGe => BinOp::SemGe,
                Tok::SemNe => BinOp::SemNe,
                Tok::Kw(Kw::In) => BinOp::In,
                Tok::Math('∈') => BinOp::In,
                Tok::Math('∉') => BinOp::NotIn,
                Tok::Math('⊆') => BinOp::Subset,
                Tok::Math('⊂') => BinOp::ProperSubset,
                Tok::Math('⊇') => BinOp::Superset,
                // `~in` — semantic membership (Tilde followed by `in`).
                Tok::Tilde if matches!(self.peek_at(1), Tok::Kw(Kw::In)) => {
                    self.bump();
                    self.bump();
                    let right = self.set_expr()?;
                    left = bin(BinOp::SemIn, left, right);
                    previous_comparison_right = None;
                    continue;
                }
                Tok::SimEq => {
                    self.bump();
                    let right = self.set_expr()?;
                    let mut with = Vec::new();
                    if self.at(&Tok::Kw(Kw::With)) {
                        self.bump();
                        loop {
                            let k = self.ident("with-option name")?;
                            self.expect_tok(&Tok::Assign, "'='")?;
                            let v = self.bitor_expr()?;
                            with.push((k, v));
                            if !self.eat(&Tok::Comma) {
                                break;
                            }
                        }
                    }
                    let span = left.span.merge(self.prev_span());
                    left = Expr {
                        span,
                        kind: ExprKind::Sim {
                            left: Box::new(left),
                            right: Box::new(right),
                            with,
                        },
                    };
                    previous_comparison_right = None;
                    continue;
                }
                Tok::Kw(Kw::Not) if matches!(self.peek_at(1), Tok::Kw(Kw::In)) => {
                    self.bump();
                    self.bump();
                    let right = self.set_expr()?;
                    left = bin(BinOp::NotIn, left, right);
                    previous_comparison_right = None;
                    continue;
                }
                // `value is Type` / `value is not Type` — type/trait-conformance
                // test (§3.9). `is` is a soft keyword; the right side is a type or
                // trait name (possibly dotted), not a general expression.
                Tok::Ident(w) if w == "is" => {
                    self.bump(); // `is`
                    let negated = self.eat(&Tok::Kw(Kw::Not));
                    let path = self.qualified("type or trait name after `is`")?;
                    let type_name = path.last().cloned().unwrap_or_default();
                    let qualified = path.len() > 1;
                    let span = left.span.merge(self.prev_span());
                    left = Expr {
                        span,
                        kind: ExprKind::Is {
                            value: Box::new(left),
                            type_name,
                            qualified,
                            negated,
                        },
                    };
                    previous_comparison_right = None;
                    continue;
                }
                _ => break,
            };
            self.bump();
            let right = self.set_expr()?;
            // Chained comparisons `0.0 <= s <= 1.0` desugar to `and`.
            left = if is_cmp(op) {
                let next_middle = right.clone();
                let result = match previous_comparison_right.take() {
                    Some(middle) => bin(BinOp::And, left, bin(op, middle, right)),
                    None => bin(op, left, right),
                };
                previous_comparison_right = Some(next_middle);
                result
            } else {
                previous_comparison_right = None;
                bin(op, left, right)
            };
        }
        Ok(left)
    }

    fn set_expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.bitor_expr()?;
        loop {
            let op = match self.peek() {
                Tok::Math('∪') => BinOp::SetUnion,
                Tok::Math('∩') => BinOp::SetIntersection,
                Tok::Math('∖') => BinOp::SetDifference,
                Tok::Math('△') => BinOp::SymmetricDifference,
                _ => break,
            };
            self.bump();
            let right = self.bitor_expr()?;
            left = bin(op, left, right);
        }
        Ok(left)
    }

    fn bitor_expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.bitxor_expr()?;
        while self.at(&Tok::Pipe) {
            self.bump();
            let right = self.bitxor_expr()?;
            left = bin(BinOp::BitOr, left, right);
        }
        Ok(left)
    }

    fn bitxor_expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.bitand_expr()?;
        while self.at(&Tok::Caret) {
            self.bump();
            let right = self.bitand_expr()?;
            left = bin(BinOp::BitXor, left, right);
        }
        Ok(left)
    }

    fn bitand_expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.shift_expr()?;
        while self.at(&Tok::Amp) {
            self.bump();
            let right = self.shift_expr()?;
            left = bin(BinOp::BitAnd, left, right);
        }
        Ok(left)
    }

    fn shift_expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.add_expr()?;
        loop {
            let op = match self.peek() {
                Tok::Shl => BinOp::Shl,
                Tok::Shr => BinOp::Shr,
                _ => break,
            };
            self.bump();
            let right = self.add_expr()?;
            left = bin(op, left, right);
        }
        Ok(left)
    }

    fn add_expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.mul_expr()?;
        loop {
            let op = match self.peek() {
                Tok::Plus => BinOp::Add,
                Tok::Minus => BinOp::Sub,
                Tok::SemAdd => BinOp::SemAdd,
                Tok::SemSub => BinOp::SemSub,
                _ => break,
            };
            self.bump();
            let right = self.mul_expr()?;
            left = bin(op, left, right);
        }
        Ok(left)
    }

    fn mul_expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.pow_expr()?;
        loop {
            let op = match self.peek() {
                Tok::Star => BinOp::Mul,
                Tok::Slash => BinOp::Div,
                Tok::SlashSlash => BinOp::FloorDiv,
                Tok::Percent => BinOp::Mod,
                _ => break,
            };
            self.bump();
            let right = self.pow_expr()?;
            left = bin(op, left, right);
        }
        Ok(left)
    }

    /// `**` exponentiation — binds tighter than `*`/`/`, right-associative
    /// (`2 ** 3 ** 2` = `2 ** (3 ** 2)`), §5.29.
    fn pow_expr(&mut self) -> Result<Expr, ParseError> {
        let _depth = self.enter_parse_frame()?;
        let base = self.unary_expr()?;
        if self.at(&Tok::StarStar) {
            self.bump();
            let exp = self.pow_expr()?;
            return Ok(bin(BinOp::Pow, base, exp));
        }
        Ok(base)
    }

    fn unary_expr(&mut self) -> Result<Expr, ParseError> {
        let _depth = self.enter_parse_frame()?;
        if self.at(&Tok::Minus) {
            let start = self.span();
            self.bump();
            let e = self.unary_expr()?;
            return Ok(Expr {
                span: start.merge(e.span),
                kind: ExprKind::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(e),
                },
            });
        }
        self.postfix_expr()
    }

    pub(crate) fn postfix_expr(&mut self) -> Result<Expr, ParseError> {
        let mut e = self.atom()?;
        loop {
            match self.peek() {
                Tok::Dot => {
                    self.bump();
                    // Keywords are legal attribute names (`writer.with(...)`).
                    let name = match self.peek().clone() {
                        Tok::Kw(kw) => {
                            self.bump();
                            kw.as_str().to_string()
                        }
                        _ => self.ident("attribute name")?,
                    };
                    let span = e.span.merge(self.prev_span());
                    e = Expr {
                        span,
                        kind: ExprKind::Attr {
                            obj: Box::new(e),
                            name,
                        },
                    };
                }
                Tok::LParen => {
                    self.bump();
                    let args = self.call_args()?;
                    let span = e.span.merge(self.prev_span());
                    // `semantics(...)` gets its own node for α accounting.
                    let is_semantics = matches!(&e.kind, ExprKind::Name(n) if n == "semantics");
                    e = if is_semantics {
                        Expr {
                            span,
                            kind: ExprKind::Semantics(args),
                        }
                    } else {
                        Expr {
                            span,
                            kind: ExprKind::Call {
                                func: Box::new(e),
                                args,
                            },
                        }
                    };
                }
                Tok::LBracket => {
                    self.bump();
                    // A leading component is optional (`[:n]`). A `:` makes it a
                    // slice (§3.1); otherwise it is an index.
                    let first = if self.at(&Tok::Colon) || self.at(&Tok::RBracket) {
                        None
                    } else {
                        Some(Box::new(self.expr()?))
                    };
                    if self.eat(&Tok::Colon) {
                        // Slice: `[start? : stop? : step?]`.
                        let stop = if self.at(&Tok::Colon) || self.at(&Tok::RBracket) {
                            None
                        } else {
                            Some(Box::new(self.expr()?))
                        };
                        let step = if self.eat(&Tok::Colon) {
                            if self.at(&Tok::RBracket) {
                                None
                            } else {
                                Some(Box::new(self.expr()?))
                            }
                        } else {
                            None
                        };
                        self.expect_tok(&Tok::RBracket, "']'")?;
                        let span = e.span.merge(self.prev_span());
                        e = Expr {
                            span,
                            kind: ExprKind::Slice {
                                obj: Box::new(e),
                                start: first,
                                stop,
                                step,
                            },
                        };
                    } else {
                        let index = match first {
                            Some(i) => i,
                            None => return Err(self.err("empty subscript '[]'")),
                        };
                        self.expect_tok(&Tok::RBracket, "']'")?;
                        let span = e.span.merge(self.prev_span());
                        e = Expr {
                            span,
                            kind: ExprKind::Index {
                                obj: Box::new(e),
                                index,
                            },
                        };
                    }
                }
                Tok::Question => {
                    self.bump();
                    let span = e.span.merge(self.prev_span());
                    e = Expr {
                        span,
                        kind: ExprKind::Try(Box::new(e)),
                    };
                }
                // `obj ~[ query ]` — semantic subscript (§5.30).
                Tok::Tilde if matches!(self.peek_at(1), Tok::LBracket) => {
                    self.bump(); // ~
                    self.bump(); // [
                    let query = self.expr()?;
                    self.expect_tok(&Tok::RBracket, "']' closing semantic subscript")?;
                    let span = e.span.merge(self.prev_span());
                    e = Expr {
                        span,
                        kind: ExprKind::SemIndex {
                            obj: Box::new(e),
                            query: Box::new(query),
                        },
                    };
                }
                _ => break,
            }
        }
        Ok(e)
    }

    pub(crate) fn call_args(&mut self) -> Result<CallArgs, ParseError> {
        // Cursor is just past '('.
        let mut args = Vec::new();
        let mut kwargs = Vec::new();
        loop {
            if self.eat(&Tok::RParen) {
                break;
            }
            if matches!(self.peek(), Tok::Ident(_)) && matches!(self.peek_at(1), Tok::Assign) {
                let k = self.ident("keyword argument")?;
                if kwargs.iter().any(|(name, _)| name == &k) {
                    return Err(self.err(format!("duplicate keyword argument `{k}`")));
                }
                self.bump();
                let v = self.expr()?;
                kwargs.push((k, v));
            } else {
                let e = self.list_elem()?;
                // Bare generator argument: `all(t >= 0.0 for t in result)`.
                if self.at(&Tok::Kw(Kw::For)) {
                    let comp = self.comprehension_tail(
                        e.span,
                        ComprehensionKind::List,
                        e,
                        None,
                        Tok::RParen,
                    )?;
                    args.push(comp);
                    return Ok(CallArgs { args, kwargs });
                }
                args.push(e);
            }
            if !self.eat(&Tok::Comma) {
                self.expect_tok(&Tok::RParen, "')' closing the call")?;
                break;
            }
        }
        Ok(CallArgs { args, kwargs })
    }

    fn atom(&mut self) -> Result<Expr, ParseError> {
        let start = self.span();
        let kind = match self.peek().clone() {
            Tok::Int(v) => {
                self.bump();
                ExprKind::Lit(Lit::Int(v))
            }
            Tok::BigInt(v) => {
                self.bump();
                ExprKind::Lit(Lit::BigInt(v))
            }
            Tok::Float(v, _) => {
                self.bump();
                ExprKind::Lit(Lit::Float(v))
            }
            Tok::Quantity(value, unit) => {
                self.bump();
                ExprKind::Lit(Lit::Quantity { value, unit })
            }
            Tok::Str(s) => {
                self.bump();
                ExprKind::Lit(Lit::Str(s))
            }
            Tok::FStr(s, raw) => {
                self.bump();
                ExprKind::FString(self.split_fstring(&s, start, raw)?)
            }
            Tok::SqlStr(s) => {
                self.bump();
                ExprKind::SqlString(s)
            }
            Tok::ReStr(s) => {
                self.bump();
                // In expression position a regex literal is a Str-like value.
                ExprKind::Lit(Lit::Str(s))
            }
            Tok::Kw(Kw::True) => {
                self.bump();
                ExprKind::Lit(Lit::Bool(true))
            }
            Tok::Kw(Kw::False) => {
                self.bump();
                ExprKind::Lit(Lit::Bool(false))
            }
            Tok::Ident(w) => {
                // Prefix forms recognized in expression position.
                match w.as_str() {
                    "None" => {
                        self.bump();
                        ExprKind::Lit(Lit::NoneLit)
                    }
                    "parallel" if matches!(self.peek_at(1), Tok::LBracket) => {
                        self.bump();
                        let inner = self.atom()?;
                        // `parallel [1, 2, 3] map x => f(x)`: a bracketed
                        // iterable followed by an operation is the op form,
                        // not the comprehension shortcut.
                        if self.at_parallel_op() {
                            return self.parallel_tail(start, false, inner);
                        }
                        return Ok(Expr {
                            span: start.merge(self.prev_span()),
                            kind: ExprKind::ParallelComprehension(Box::new(inner)),
                        });
                    }
                    "parallel" => {
                        self.bump(); // 'parallel'
                        let stream = self.eat_ident("stream");
                        let iterable = self.postfix_expr()?;
                        return self.parallel_tail(start, stream, iterable);
                    }
                    "spawn" if self.spawnable_at(1) => {
                        self.bump();
                        let call = self.postfix_expr()?;
                        return Ok(Expr {
                            span: start.merge(self.prev_span()),
                            kind: ExprKind::Spawn(Box::new(call)),
                        });
                    }
                    "validate" if self.spawnable_at(1) => {
                        self.bump();
                        let value = self.postfix_expr()?;
                        self.expect_tok(&Tok::Colon, "':' after validate value")?;
                        let body = self.block()?;
                        return Ok(Expr {
                            span: start.merge(self.prev_span()),
                            kind: ExprKind::Validate {
                                value: Box::new(value),
                                body,
                            },
                        });
                    }
                    "inject" if matches!(self.peek_at(1), Tok::Ident(_)) => {
                        self.bump();
                        let ty = self.type_()?;
                        let named = if self.eat_ident("named") {
                            match self.bump() {
                                Tok::Str(s) => Some(s),
                                _ => return Err(self.err("expected string after 'named'")),
                            }
                        } else {
                            None
                        };
                        return Ok(Expr {
                            span: start.merge(self.prev_span()),
                            kind: ExprKind::Inject {
                                ty: Box::new(ty),
                                named,
                            },
                        });
                    }
                    _ => {
                        self.bump();
                        ExprKind::Name(w)
                    }
                }
            }
            Tok::LParen => {
                self.bump();
                let first = self.expr()?;
                if self.eat(&Tok::Comma) {
                    let mut items = vec![first];
                    loop {
                        if self.at(&Tok::RParen) {
                            break;
                        }
                        items.push(self.expr()?);
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect_tok(&Tok::RParen, "')'")?;
                    ExprKind::Tuple(items)
                } else {
                    self.expect_tok(&Tok::RParen, "')'")?;
                    return Ok(first);
                }
            }
            Tok::LBracket => {
                self.bump();
                if self.eat(&Tok::RBracket) {
                    ExprKind::List(Vec::new())
                } else {
                    let first_is_spread = self.at(&Tok::Ellipsis);
                    let first = self.list_elem()?;
                    if !first_is_spread && self.at(&Tok::Kw(Kw::For)) {
                        return self.comprehension_tail(
                            start,
                            ComprehensionKind::List,
                            first,
                            None,
                            Tok::RBracket,
                        );
                    }
                    let mut items = vec![first];
                    while self.eat(&Tok::Comma) {
                        if self.at(&Tok::RBracket) {
                            break;
                        }
                        items.push(self.list_elem()?);
                    }
                    self.expect_tok(&Tok::RBracket, "']'")?;
                    ExprKind::List(items)
                }
            }
            Tok::LBrace => {
                self.bump();
                if self.eat(&Tok::RBrace) {
                    ExprKind::Dict(Vec::new())
                } else {
                    let first_is_spread = self.at(&Tok::Ellipsis);
                    let first = self.list_elem()?;
                    if self.eat(&Tok::Colon) {
                        let value = self.expr()?;
                        if self.at(&Tok::Kw(Kw::For)) {
                            return self.comprehension_tail(
                                start,
                                ComprehensionKind::Dict,
                                first,
                                Some(value),
                                Tok::RBrace,
                            );
                        }
                        let mut pairs = vec![(first, value)];
                        while self.eat(&Tok::Comma) {
                            if self.at(&Tok::RBrace) {
                                break;
                            }
                            let k = self.expr()?;
                            self.expect_tok(&Tok::Colon, "':'")?;
                            let v = self.expr()?;
                            pairs.push((k, v));
                        }
                        self.expect_tok(&Tok::RBrace, "'}'")?;
                        ExprKind::Dict(pairs)
                    } else if !first_is_spread && self.at(&Tok::Kw(Kw::For)) {
                        return self.comprehension_tail(
                            start,
                            ComprehensionKind::Set,
                            first,
                            None,
                            Tok::RBrace,
                        );
                    } else {
                        let mut items = vec![first];
                        while self.eat(&Tok::Comma) {
                            if self.at(&Tok::RBrace) {
                                break;
                            }
                            items.push(self.list_elem()?);
                        }
                        self.expect_tok(&Tok::RBrace, "'}'")?;
                        ExprKind::Set(items)
                    }
                }
            }
            other => {
                return Err(self.err(format!("expected an expression, found {other:?}")));
            }
        };
        Ok(Expr {
            span: start.merge(self.prev_span()),
            kind,
        })
    }

    fn spawnable_at(&self, n: usize) -> bool {
        matches!(
            self.peek_at(n),
            Tok::Ident(_) | Tok::SqlStr(_) | Tok::FStr(..) | Tok::Str(_)
        )
    }

    fn comprehension_tail(
        &mut self,
        start: Span,
        kind: ComprehensionKind,
        key: Expr,
        value: Option<Expr>,
        close: Tok,
    ) -> Result<Expr, ParseError> {
        self.expect_tok(&Tok::Kw(Kw::For), "'for'")?;
        let pattern = self.for_pattern_pub()?;
        self.expect_tok(&Tok::Kw(Kw::In), "'in'")?;
        let iter = self.or_expr()?;
        let cond = if self.eat(&Tok::Kw(Kw::If)) {
            Some(Box::new(self.or_expr()?))
        } else {
            None
        };
        self.expect_tok(&close, "closing bracket of comprehension")?;
        Ok(Expr {
            span: start.merge(self.prev_span()),
            kind: ExprKind::Comprehension {
                kind,
                key: Box::new(key),
                value: value.map(Box::new),
                pattern,
                iter: Box::new(iter),
                cond,
            },
        })
    }

    /// Whether the next token is a `parallel` operation word.
    fn at_parallel_op(&self) -> bool {
        PARALLEL_OPS.iter().any(|op| self.at_ident(op))
    }

    /// `parallel [stream] iterable op lambda [reduce init with lambda]
    /// [ordered|unordered|stable] [limit e] [chunk e] [on_error mode]`,
    /// after the iterable.
    ///
    /// The reference executor is sequential (LANGUAGE §5.17, D153): merge
    /// modes, `limit`, and `chunk` are satisfied by construction and their
    /// values are validated at run time; `on_error` selects one of the three
    /// implemented failure policies. `by <profile>` names a worker profile,
    /// which is not implemented, so it is a parse error instead of a clause
    /// that silently selects nothing.
    fn parallel_tail(
        &mut self,
        start: Span,
        stream: bool,
        iterable: Expr,
    ) -> Result<Expr, ParseError> {
        let op_span = self.span();
        let op = self.ident("parallel operation")?;
        if !PARALLEL_OPS.contains(&op.as_str()) {
            return Err(ParseError {
                message: format!(
                    "unknown parallel operation `{op}`; expected one of {}",
                    PARALLEL_OPS.join(", ")
                ),
                span: op_span,
            });
        }
        let (init, lambda) = if op == "reduce" {
            let init = self.postfix_expr()?;
            self.expect_tok(&Tok::Kw(Kw::With), "'with' after reduce init")?;
            let lam = self.lambda_expr()?;
            (Some(Box::new(init)), lam)
        } else {
            (None, self.lambda_expr()?)
        };
        let mut merge = None;
        let mut opts: Vec<(String, Expr)> = Vec::new();
        loop {
            let span = self.span();
            if self.at_ident("by") {
                return Err(ParseError {
                    message: "`parallel … by <profile>` selects a worker profile, and worker profiles are not implemented: the reference executor runs `parallel` sequentially (§5.17) — remove `by …`".to_string(),
                    span,
                });
            }
            let option = [
                "ordered",
                "unordered",
                "stable",
                "limit",
                "chunk",
                "on_error",
            ]
            .into_iter()
            .find(|word| self.at_ident(word));
            let Some(option) = option else { break };
            let repeated = match option {
                "ordered" | "unordered" | "stable" => merge.is_some(),
                key => opts.iter().any(|(k, _)| k == key),
            };
            if repeated {
                return Err(ParseError {
                    message: format!("`{option}` is given twice on one `parallel` expression"),
                    span,
                });
            }
            self.bump();
            match option {
                "ordered" | "unordered" | "stable" => merge = Some(option.to_string()),
                "limit" | "chunk" => {
                    let e = self.unary_expr()?;
                    opts.push((option.to_string(), e));
                }
                _ => {
                    let mode_span = self.span();
                    let mode = self.ident("on_error mode")?;
                    if !matches!(mode.as_str(), "fail_fast" | "collect" | "skip") {
                        return Err(ParseError {
                            message: format!(
                                "unknown `on_error` mode `{mode}`; expected `fail_fast`, `collect`, or `skip`"
                            ),
                            span: mode_span,
                        });
                    }
                    if mode == "collect" && op != "map" {
                        return Err(ParseError {
                            message: format!(
                                "`on_error collect` returns one `Result` per item, so it applies to `map` only (this is `{op}`)"
                            ),
                            span: mode_span,
                        });
                    }
                    if mode == "skip" && !matches!(op.as_str(), "map" | "filter") {
                        return Err(ParseError {
                            message: format!(
                                "`on_error skip` drops failing items, so it applies to `map` and `filter` only (this is `{op}`)"
                            ),
                            span: mode_span,
                        });
                    }
                    opts.push((
                        "on_error".to_string(),
                        Expr {
                            span: mode_span,
                            kind: ExprKind::Name(mode),
                        },
                    ));
                }
            }
        }
        Ok(Expr {
            span: start.merge(self.prev_span()),
            kind: ExprKind::Parallel {
                stream,
                iterable: Box::new(iterable),
                op,
                init,
                lambda: Box::new(lambda),
                merge,
                opts,
            },
        })
    }

    /// Splits an f-string body into literal and `{expr[:format]}` parts,
    /// sub-parsing each interpolation with a fresh mini-parser. `{{`/`}}`
    /// always spell literal braces. In the non-raw form `\{`/`\}` (kept
    /// verbatim by the lexer) also spell literal braces — a Sema extension.
    /// In the raw form (`rf`/`fr`) a backslash is an ordinary character and
    /// a following `{` still opens an interpolation, Python's raw-f rule.
    fn split_fstring(
        &mut self,
        raw: &str,
        span: Span,
        raw_form: bool,
    ) -> Result<Vec<FStringPart>, ParseError> {
        let source_map = self
            .string_maps
            .remove(&span.start)
            .ok_or_else(|| ParseError {
                message: "missing interpolation source map".into(),
                span,
            })?;
        let mut parts = Vec::new();
        let mut lit = String::new();
        let bytes = raw.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\\'
                    if !raw_form
                        && i + 1 < bytes.len()
                        && (bytes[i + 1] == b'{' || bytes[i + 1] == b'}') =>
                {
                    lit.push(bytes[i + 1] as char);
                    i += 2;
                }
                b'{' if i + 1 < bytes.len() && bytes[i + 1] == b'{' => {
                    lit.push('{');
                    i += 2;
                }
                b'}' if i + 1 < bytes.len() && bytes[i + 1] == b'}' => {
                    lit.push('}');
                    i += 2;
                }
                b'{' => {
                    if !lit.is_empty() {
                        parts.push(FStringPart::Lit(std::mem::take(&mut lit)));
                    }
                    // Find the matching close at depth 0, tracking nesting.
                    let mut depth = 1;
                    let expr_start = i + 1;
                    let mut fmt_split = None;
                    let mut j = expr_start;
                    let mut quoted: Option<(u8, usize, bool)> = None;
                    let mut groups = 0usize;
                    while j < bytes.len() {
                        if let Some((quote, width, raw_string)) = quoted {
                            if bytes[j] == b'\\' && width == 1 {
                                j = (j + if !raw_string || bytes.get(j + 1) == Some(&quote) {
                                    2
                                } else {
                                    1
                                })
                                .min(bytes.len());
                                continue;
                            }
                            if bytes[j] == quote
                                && (width == 1
                                    || bytes.get(j..j + 3) == Some(&[quote, quote, quote]))
                            {
                                quoted = None;
                                j += width;
                                continue;
                            }
                            j += 1;
                            continue;
                        }
                        match bytes[j] {
                            b'#' if fmt_split.is_none() => {
                                while j < bytes.len() && bytes[j] != b'\n' {
                                    j += 1;
                                }
                                continue;
                            }
                            quote @ (b'\'' | b'"') if fmt_split.is_none() => {
                                let width = if bytes.get(j..j + 3) == Some(&[quote, quote, quote]) {
                                    3
                                } else {
                                    1
                                };
                                let mut prefix = j;
                                while prefix > 0
                                    && (bytes[prefix - 1].is_ascii_alphanumeric()
                                        || bytes[prefix - 1] == b'_'
                                        || bytes[prefix - 1] >= 0x80)
                                {
                                    prefix -= 1;
                                }
                                let raw_string = matches!(&bytes[prefix..j], b"r" | b"rf" | b"fr");
                                quoted = Some((quote, width, raw_string));
                                j += width;
                                continue;
                            }
                            b'(' | b'[' => groups += 1,
                            b')' | b']' => groups = groups.saturating_sub(1),
                            b'{' => depth += 1,
                            b'}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            b':' if depth == 1 && groups == 0 && fmt_split.is_none() => {
                                fmt_split = Some(j);
                            }
                            _ => {}
                        }
                        j += 1;
                    }
                    if depth != 0 {
                        return Err(ParseError {
                            message: "unbalanced '{' in f-string".to_string(),
                            span,
                        });
                    }
                    let (expr_src, format) = match fmt_split {
                        Some(k) => (&raw[expr_start..k], Some(raw[k + 1..j].to_string())),
                        None => (&raw[expr_start..j], None),
                    };
                    let (expr, tokens) = parse_embedded_expr(
                        expr_src,
                        span,
                        &source_map[expr_start..expr_start + expr_src.len() + 1],
                        self.depth.clone(),
                        self.retain_embedded,
                    )?;
                    self.embedded_tokens.extend(tokens);
                    parts.push(FStringPart::Expr {
                        expr: Box::new(expr),
                        format,
                    });
                    i = j + 1;
                }
                b'}' => {
                    return Err(ParseError {
                        message: "unbalanced '}' in f-string".to_string(),
                        span,
                    });
                }
                c if c < 0x80 => {
                    lit.push(c as char);
                    i += 1;
                }
                _ => {
                    // Copy the full UTF-8 sequence.
                    let ch_len = raw[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                    lit.push_str(&raw[i..i + ch_len]);
                    i += ch_len;
                }
            }
        }
        if !lit.is_empty() {
            parts.push(FStringPart::Lit(lit));
        }
        Ok(parts)
    }

    /// `for` patterns reachable from expr.rs (comprehensions).
    pub(crate) fn for_pattern_pub(&mut self) -> Result<Pattern, ParseError> {
        let start = self.span();
        let first = self.pattern()?;
        if !self.eat(&Tok::Comma) {
            return Ok(first);
        }
        let mut patterns = vec![first];
        while !self.at(&Tok::Kw(Kw::In)) {
            patterns.push(self.pattern()?);
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        Ok(Pattern {
            span: start.merge(self.prev_span()),
            kind: PatternKind::Tuple(patterns),
        })
    }

    // ---- patterns ------------------------------------------------------

    pub(crate) fn pattern(&mut self) -> Result<Pattern, ParseError> {
        let _depth = self.enter_parse_frame()?;
        let mut first = self.base_pattern()?;
        if self.at(&Tok::Pipe) {
            let mut pats = vec![first.clone()];
            while self.eat(&Tok::Pipe) {
                pats.push(self.base_pattern()?);
            }
            first = Pattern {
                span: first.span.merge(self.prev_span()),
                kind: PatternKind::Or(pats),
            };
        }
        Ok(first)
    }

    fn base_pattern(&mut self) -> Result<Pattern, ParseError> {
        let start = self.span();
        let kind = match self.peek().clone() {
            Tok::Ident(w) if w == "_" => {
                self.bump();
                PatternKind::Wildcard
            }
            Tok::Int(v) => {
                self.bump();
                PatternKind::Literal(Lit::Int(v))
            }
            Tok::BigInt(v) => {
                self.bump();
                PatternKind::Literal(Lit::BigInt(v))
            }
            Tok::Float(v, _) => {
                self.bump();
                PatternKind::Literal(Lit::Float(v))
            }
            Tok::Str(s) => {
                self.bump();
                PatternKind::Literal(Lit::Str(s))
            }
            Tok::ReStr(s) => {
                self.bump();
                PatternKind::Regex(s)
            }
            Tok::Kw(Kw::True) => {
                self.bump();
                PatternKind::Literal(Lit::Bool(true))
            }
            Tok::Kw(Kw::False) => {
                self.bump();
                PatternKind::Literal(Lit::Bool(false))
            }
            Tok::Minus => {
                self.bump();
                match self.bump() {
                    Tok::Int(v) => PatternKind::Literal(Lit::Int(-v)),
                    Tok::BigInt(v) => PatternKind::Literal(Lit::BigInt(format!("-{v}"))),
                    Tok::Float(v, _) => PatternKind::Literal(Lit::Float(-v)),
                    _ => return Err(self.err("expected number after '-' in pattern")),
                }
            }
            Tok::LParen => {
                self.bump();
                let mut pats = Vec::new();
                loop {
                    pats.push(self.pattern()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect_tok(&Tok::RParen, "')'")?;
                PatternKind::Tuple(pats)
            }
            Tok::Ident(_) => {
                let path = self.qualified("pattern name")?;
                if self.at(&Tok::LParen) {
                    self.bump();
                    let mut args = Vec::new();
                    let mut fields = Vec::new();
                    loop {
                        if self.eat(&Tok::RParen) {
                            break;
                        }
                        if matches!(self.peek(), Tok::Ident(_))
                            && matches!(self.peek_at(1), Tok::Assign)
                        {
                            let f = self.ident("field name")?;
                            self.bump();
                            fields.push((f, self.pattern()?));
                        } else {
                            args.push(self.pattern()?);
                        }
                        if !self.eat(&Tok::Comma) {
                            self.expect_tok(&Tok::RParen, "')'")?;
                            break;
                        }
                    }
                    PatternKind::Ctor { path, args, fields }
                } else {
                    // `qualified` always yields at least one segment: a lone
                    // name binds (or is `None`), a dotted path is a unit ctor.
                    match <[String; 1]>::try_from(path) {
                        Ok([name]) if name == "None" => PatternKind::Literal(Lit::NoneLit),
                        Ok([name]) => PatternKind::Bind(name),
                        Err(path) => PatternKind::Ctor {
                            path,
                            args: Vec::new(),
                            fields: Vec::new(),
                        },
                    }
                }
            }
            other => return Err(self.err(format!("expected a pattern, found {other:?}"))),
        };
        Ok(Pattern {
            span: start.merge(self.prev_span()),
            kind,
        })
    }

    // ---- types ---------------------------------------------------------

    pub(crate) fn type_(&mut self) -> Result<Type, ParseError> {
        let _depth = self.enter_parse_frame()?;
        let start = self.span();
        let first = self.type_atom()?;
        if !self.eat(&Tok::Pipe) {
            return Ok(first);
        }
        let mut members = vec![first];
        loop {
            members.push(self.type_atom()?);
            if !self.eat(&Tok::Pipe) {
                break;
            }
        }
        Ok(Type {
            span: start.merge(self.prev_span()),
            kind: TypeKind::Union(members),
        })
    }

    fn type_atom(&mut self) -> Result<Type, ParseError> {
        let start = self.span();
        // `(T, U)` tuple or `(T, U) -> R` function type.
        if self.at(&Tok::LParen) {
            self.bump();
            let mut items = Vec::new();
            loop {
                if self.at(&Tok::RParen) {
                    break;
                }
                items.push(self.type_()?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect_tok(&Tok::RParen, "')'")?;
            if self.eat(&Tok::Arrow) {
                let ret = self.type_()?;
                let effects = if self.at(&Tok::Bang) {
                    self.bump();
                    self.effect_row()?
                } else {
                    EffectRow::Inferred
                };
                return Ok(Type {
                    span: start.merge(self.prev_span()),
                    kind: TypeKind::Fn {
                        params: items,
                        ret: Box::new(ret),
                        effects,
                    },
                });
            }
            return Ok(Type {
                span: start.merge(self.prev_span()),
                kind: TypeKind::Tuple(items),
            });
        }
        if self.at_ident("None") {
            self.bump();
            return Ok(Type {
                span: start,
                kind: TypeKind::None,
            });
        }
        let path = self.qualified("type name")?;
        let mut args = Vec::new();
        // `Quantity[m/s]`, `Quantity[M^-1*s^-1]`: a dimension written as a unit
        // expression (§5.55). Its one argument carries the expression text as
        // a single-segment path; the unit table validates it here.
        if path.len() == 1 && path[0] == "Quantity" && self.at(&Tok::LBracket) {
            self.bump();
            let arg_start = self.span();
            let mut text = String::new();
            let mut atom_before = false;
            loop {
                // (text, starts an atom, ends an atom)
                let (piece, opens, closes) = match self.peek().clone() {
                    Tok::RBracket => break,
                    Tok::Ident(name) => (name, true, true),
                    // An exponent continues its factor: `m^2`, `s^-1`.
                    Tok::Int(value) if text.ends_with('^') || text.ends_with("^-") => {
                        (value.to_string(), false, true)
                    }
                    Tok::Int(value) => (value.to_string(), true, true),
                    Tok::LParen => ("(".to_string(), true, false),
                    Tok::RParen => (")".to_string(), false, true),
                    Tok::Star => ("*".to_string(), false, false),
                    Tok::Slash => ("/".to_string(), false, false),
                    Tok::Caret => ("^".to_string(), false, false),
                    Tok::Minus => ("-".to_string(), false, false),
                    _ => {
                        return Err(self.err(
                            "expected a unit expression such as `Quantity[m/s]` or `Quantity[M^-1*s^-1]`",
                        ))
                    }
                };
                // Juxtaposed atoms multiply (`Quantity[kg m^2]`), as in unit strings.
                if opens && atom_before {
                    text.push(' ');
                }
                atom_before = closes;
                text.push_str(&piece);
                self.bump();
            }
            if let Err(error) = sema_syntax::units::resolve(&text) {
                return Err(self.err(&format!("invalid dimension in `Quantity[{text}]`: {error}")));
            }
            let arg_span = arg_start.merge(self.prev_span());
            self.expect_tok(&Tok::RBracket, "']' closing the Quantity dimension")?;
            args.push(Type {
                span: arg_span,
                kind: TypeKind::Named {
                    path: vec![text],
                    args: Vec::new(),
                },
            });
        } else if self.at(&Tok::LBracket) {
            self.bump();
            loop {
                args.push(self.type_()?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect_tok(&Tok::RBracket, "']' closing type arguments")?;
        }
        Ok(Type {
            span: start.merge(self.prev_span()),
            kind: TypeKind::Named { path, args },
        })
    }
}

fn bin(op: BinOp, left: Expr, right: Expr) -> Expr {
    let span = left.span.merge(right.span);
    Expr {
        span,
        kind: ExprKind::Binary {
            op,
            left: Box::new(left),
            right: Box::new(right),
        },
    }
}

fn is_cmp(op: BinOp) -> bool {
    matches!(
        op,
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
    )
}

/// Parses one embedded expression (f-string interpolation) standalone.
fn parse_embedded_expr(
    src: &str,
    outer: Span,
    source_map: &[Span],
    depth: std::rc::Rc<std::cell::Cell<usize>>,
    retain_embedded: bool,
) -> Result<(Expr, Vec<Token>), ParseError> {
    let trimmed = src.trim_start();
    let skip = src.len() - trimmed.len();
    let src = trimmed.trim_end();
    let source_map = &source_map[skip..skip + src.len() + 1];
    let mut lexed = lexer::lex_with_source_maps(&format!("{src}\n")).map_err(|e| ParseError {
        message: format!("invalid interpolation: {}", e.message),
        span: outer,
    })?;
    let mapped = |location: Span| {
        let start = (location.start as usize).min(source_map.len() - 1);
        let end = (location.end as usize).min(source_map.len() - 1);
        if end > start {
            Span::new(source_map[start].start, source_map[end - 1].end)
        } else {
            Span::new(source_map[start].start, source_map[start].start)
        }
    };
    let mut string_maps = std::collections::BTreeMap::new();
    for (start, map) in lexed.string_maps {
        let key = mapped(Span::new(start, start)).start;
        string_maps.insert(key, map.into_iter().map(&mapped).collect());
    }
    lexed.string_maps = string_maps;
    for token in &mut lexed.tokens {
        token.span = mapped(token.span);
    }
    let mut p = Parser::new_embedded(lexed, depth, retain_embedded);
    let e = p.expr().map_err(|e| ParseError {
        message: format!("invalid interpolation: {}", e.message),
        span: e.span,
    })?;
    if retain_embedded {
        p.toks.extend(p.embedded_tokens);
        Ok((e, p.toks))
    } else {
        Ok((e, Vec::new()))
    }
}
