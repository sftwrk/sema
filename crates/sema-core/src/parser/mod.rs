//! Recursive-descent parser over the token stream. Declarations and
//! statements live here; expressions, patterns, and types in `expr.rs`.
//!
//! Soft-keyword policy: a statement-leading `Ident` becomes a construct or
//! directive only when the following token shape rules out an expression
//! statement (adjacent atom, or a head shape like `name:` / `name on path:`).

mod expr;
mod math;

use std::cell::Cell;
use std::rc::Rc;

use crate::ast::*;
use crate::lexer;
use crate::math_ast::MathExpr;
use crate::span::Span;
use crate::token::{Kw, Tok, Token};
use sema_syntax::effect::WILDCARD_ROW;

#[derive(Debug, Clone)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

/// The fix-it every statement-position `assert` is rejected with (§2, §5.4).
pub const ASSERT_REJECTED: &str = "`assert` is reserved and not a Sema statement: use `ensure <cond>` for a hard contract (raises ContractViolation) or `check <cond>` for a soft monitored check";

pub fn parse(src: &str) -> Result<Module, ParseError> {
    let lexed = lexer::lex_with_source_maps(src).map_err(|e| ParseError {
        message: format!("lex error: {}", e.message),
        span: e.span,
    })?;
    Parser::new(lexed, false).module()
}

/// Parse and retain exact tokens inside interpolations for static navigation.
/// All returned spans address the original source, including decoded escapes.
pub fn parse_with_tokens(src: &str) -> Result<(Module, Vec<Token>), ParseError> {
    let lexed = lexer::lex_with_source_maps(src).map_err(|e| ParseError {
        message: format!("lex error: {}", e.message),
        span: e.span,
    })?;
    let mut parser = Parser::new(lexed, true);
    let module = parser.module()?;
    parser.toks.extend(parser.embedded_tokens);
    parser
        .toks
        .sort_by_key(|token| (token.span.start, token.span.end));
    Ok((module, parser.toks))
}

/// Parse one source type with the same grammar used by declarations.
pub fn parse_type(src: &str) -> Result<Type, ParseError> {
    let tokens = lexer::lex_with_source_maps(src).map_err(|error| ParseError {
        message: format!("lex error: {}", error.message),
        span: error.span,
    })?;
    let mut parser = Parser::new(tokens, false);
    let ty = parser.type_()?;
    parser.eat_newlines();
    if !matches!(parser.peek(), Tok::Eof) {
        return Err(parser.err(format!("expected end of type, found {:?}", parser.peek())));
    }
    Ok(ty)
}

/// Parse one equation-language expression and reject trailing input.
pub fn parse_math_expression(src: &str) -> Result<MathExpr, ParseError> {
    let tokens = lexer::lex_with_source_maps(src).map_err(|error| ParseError {
        message: format!("lex error: {}", error.message),
        span: error.span,
    })?;
    let mut parser = Parser::new(tokens, false);
    let expression = parser.math_expr()?;
    parser.eat_newlines();
    if !matches!(parser.peek(), Tok::Eof) {
        return Err(parser.err(format!(
            "expected end of equation expression, found {:?}",
            parser.peek()
        )));
    }
    Ok(expression)
}

pub(crate) struct Parser {
    toks: Vec<Token>,
    pos: usize,
    depth: Rc<Cell<usize>>,
    /// True while parsing a struct/component body, where an annotated name is a
    /// field declaration rather than a local binding.
    in_struct_body: bool,
    string_maps: std::collections::BTreeMap<u32, Vec<Span>>,
    retain_embedded: bool,
    embedded_tokens: Vec<Token>,
}

const MAX_PARSE_DEPTH: usize = 256;

pub(crate) struct ParseDepth {
    depth: Rc<Cell<usize>>,
}

impl Drop for ParseDepth {
    fn drop(&mut self) {
        self.depth.set(self.depth.get().saturating_sub(1));
    }
}

impl Parser {
    fn new(lexed: lexer::Lexed, retain_embedded: bool) -> Self {
        Parser {
            toks: lexed.tokens,
            string_maps: lexed.string_maps,
            retain_embedded,
            embedded_tokens: Vec::new(),
            pos: 0,
            depth: Rc::new(Cell::new(0)),
            in_struct_body: false,
        }
    }

    pub(crate) fn new_embedded(
        lexed: lexer::Lexed,
        depth: Rc<Cell<usize>>,
        retain_embedded: bool,
    ) -> Self {
        let mut parser = Self::new(lexed, retain_embedded);
        parser.depth = depth;
        parser
    }

    pub(crate) fn enter_parse_frame(&self) -> Result<ParseDepth, ParseError> {
        let depth = self.depth.get();
        if depth >= MAX_PARSE_DEPTH {
            return Err(self.err(format!(
                "parse nesting exceeds the {MAX_PARSE_DEPTH}-frame limit"
            )));
        }
        self.depth.set(depth + 1);
        Ok(ParseDepth {
            depth: self.depth.clone(),
        })
    }

    pub(crate) fn pos_get(&self) -> usize {
        self.pos
    }

    pub(crate) fn pos_set(&mut self, p: usize) {
        self.pos = p;
    }

    // ---- cursor helpers ----------------------------------------------

    pub(crate) fn peek(&self) -> &Tok {
        &self.toks[self.pos.min(self.toks.len() - 1)].tok
    }

    pub(crate) fn peek_at(&self, n: usize) -> &Tok {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)].tok
    }

    pub(crate) fn span(&self) -> Span {
        self.toks[self.pos.min(self.toks.len() - 1)].span
    }

    pub(crate) fn prev_span(&self) -> Span {
        self.toks[self.pos.saturating_sub(1)].span
    }

    pub(crate) fn bump(&mut self) -> Tok {
        let t = self.toks[self.pos.min(self.toks.len() - 1)].tok.clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }

    pub(crate) fn at(&self, t: &Tok) -> bool {
        self.peek() == t
    }

    pub(crate) fn eat(&mut self, t: &Tok) -> bool {
        if self.at(t) {
            self.bump();
            true
        } else {
            false
        }
    }

    pub(crate) fn expect_tok(&mut self, t: &Tok, what: &str) -> Result<(), ParseError> {
        if self.eat(t) {
            Ok(())
        } else {
            Err(self.err(format!("expected {what}, found {:?}", self.peek())))
        }
    }

    pub(crate) fn err(&self, message: impl Into<String>) -> ParseError {
        // Messages echo tokens (`found Str("…")`); a token can be a whole
        // docstring, so the echo is bounded.
        const MAX_MESSAGE_BYTES: usize = 2_048;
        let mut message = message.into();
        if message.len() > MAX_MESSAGE_BYTES {
            let total = message.len();
            let mut end = MAX_MESSAGE_BYTES;
            while !message.is_char_boundary(end) {
                end -= 1;
            }
            message.truncate(end);
            message.push_str(&format!("…[{total} bytes]"));
        }
        ParseError {
            message,
            span: self.span(),
        }
    }

    pub(crate) fn at_ident(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Ident(i) if i == s)
    }

    pub(crate) fn eat_ident(&mut self, s: &str) -> bool {
        if self.at_ident(s) {
            self.bump();
            true
        } else {
            false
        }
    }

    pub(crate) fn ident(&mut self, what: &str) -> Result<String, ParseError> {
        match self.peek().clone() {
            Tok::Ident(i) => {
                self.bump();
                Ok(i)
            }
            // Soft-keyword collisions: allow hard keywords that read as
            // names in head positions (`test`, `match` never collide here).
            other => Err(self.err(format!("expected {what}, found {other:?}"))),
        }
    }

    fn eat_newlines(&mut self) {
        while matches!(self.peek(), Tok::Newline) {
            self.bump();
        }
    }

    pub(crate) fn expect_newline(&mut self) -> Result<(), ParseError> {
        if matches!(self.peek(), Tok::Newline | Tok::Eof | Tok::Dedent) {
            if matches!(self.peek(), Tok::Newline) {
                self.bump();
            }
            Ok(())
        } else if self.pos > 0 && matches!(self.toks[self.pos - 1].tok, Tok::Dedent) {
            // A block-bearing expression (validate, inline suite) already
            // closed this logical line.
            Ok(())
        } else {
            Err(self.err(format!("expected end of line, found {:?}", self.peek())))
        }
    }

    /// Dotted name: `a.b.c`.
    pub(crate) fn qualified(&mut self, what: &str) -> Result<Vec<String>, ParseError> {
        let mut path = vec![self.ident(what)?];
        while self.at(&Tok::Dot) {
            self.bump();
            path.push(self.ident(what)?);
        }
        Ok(path)
    }

    // ---- module ------------------------------------------------------

    fn module(&mut self) -> Result<Module, ParseError> {
        let mut decls = Vec::new();
        self.eat_newlines();
        while !matches!(self.peek(), Tok::Eof) {
            decls.push(self.decl()?);
            self.eat_newlines();
        }
        Ok(Module { decls })
    }

    // ---- declarations --------------------------------------------------

    fn decl(&mut self) -> Result<Decl, ParseError> {
        let start = self.span();
        let mut decorators = Vec::new();
        while self.at(&Tok::At) {
            decorators.push(self.decorator()?);
            self.eat_newlines();
        }
        let pub_ = self.eat_ident("pub");

        let kind = match self.peek().clone() {
            Tok::Kw(Kw::From) | Tok::Kw(Kw::Import) => self.import_decl(pub_, Membrane::Plain)?,
            Tok::Kw(Kw::Def) => {
                DeclKind::Def(Box::new(self.fn_def(decorators, pub_, false, false)?))
            }
            Tok::Kw(Kw::Struct) => self.struct_decl(pub_)?,
            Tok::Kw(Kw::Enum) => self.enum_decl(pub_)?,
            Tok::Kw(Kw::Impl) => self.impl_decl()?,
            Tok::Ident(w) => {
                return self.soft_decl(start, decorators, pub_, &w);
            }
            _ => {
                if pub_ && decorators.is_empty() && matches!(self.peek(), Tok::Kw(Kw::Mut)) {
                    return Err(self.err(
                        "`pub mut` is not allowed: an exported binding is immutable (§5.18) — write `pub NAME = expr`, or keep `mut NAME` private and export a function that reads it",
                    ));
                }
                if !decorators.is_empty() || pub_ {
                    return Err(self.err("expected a declaration after decorator/pub"));
                }
                DeclKind::Stmt(self.stmt()?)
            }
        };
        Ok(Decl {
            span: start.merge(self.prev_span()),
            kind,
            pub_binding: false,
        })
    }

    fn soft_decl(
        &mut self,
        start: Span,
        decorators: Vec<Decorator>,
        pub_: bool,
        word: &str,
    ) -> Result<Decl, ParseError> {
        let kind = match word {
            "native" | "ported" if matches!(self.peek_at(1), Tok::Kw(Kw::Import)) => {
                self.bump();
                let membrane = if word == "native" {
                    Membrane::Native
                } else {
                    Membrane::Ported
                };
                self.import_decl(pub_, membrane)?
            }
            "ported" if matches!(self.peek_at(1), Tok::Kw(Kw::Def)) => {
                self.bump();
                let mut def = self.fn_def(decorators, pub_, false, false)?;
                def.sig_only = false;
                DeclKind::Def(Box::new(def))
            }
            "agent"
                if matches!(self.peek_at(1), Tok::Ident(_))
                    && matches!(self.peek_at(2), Tok::LParen | Tok::LBracket) =>
            {
                self.bump();
                DeclKind::Agent(Box::new(AgentDecl {
                    callable: self.actor_decl(decorators, pub_, "agent")?,
                }))
            }
            "circuit"
                if matches!(self.peek_at(1), Tok::Ident(_))
                    && matches!(self.peek_at(2), Tok::LParen | Tok::LBracket) =>
            {
                self.bump();
                DeclKind::Circuit(Box::new(CircuitDecl {
                    callable: self.actor_decl(decorators, pub_, "circuit")?,
                }))
            }
            "simulate" => {
                self.bump();
                if self.eat_ident("operator") {
                    self.reject_pub(pub_, "operator")?;
                    DeclKind::Operator(Box::new(self.operator_decl(true)?))
                } else if self.eat_ident("stream") {
                    DeclKind::Def(Box::new(self.fn_def(decorators, pub_, true, true)?))
                } else {
                    DeclKind::Def(Box::new(self.fn_def(decorators, pub_, true, false)?))
                }
            }
            "stream" if matches!(self.peek_at(1), Tok::Kw(Kw::Def)) => {
                self.bump();
                DeclKind::Def(Box::new(self.fn_def(decorators, pub_, false, true)?))
            }
            "operator" => {
                self.bump();
                self.reject_pub(pub_, "operator")?;
                DeclKind::Operator(Box::new(self.operator_decl(false)?))
            }
            "assure" if matches!(self.peek_at(1), Tok::Ident(_)) => {
                self.bump();
                let grade = self.ident("assure grade")?;
                self.expect_newline()?;
                DeclKind::Assure { grade }
            }
            "test" if matches!(self.peek_at(1), Tok::Str(_)) => {
                self.bump();
                let name = match self.bump() {
                    Tok::Str(s) => s,
                    _ => unreachable!(),
                };
                self.expect_tok(&Tok::Colon, "':' after test name")?;
                let body = self.block()?;
                DeclKind::Test { name, body }
            }
            "model"
                if matches!(self.peek_at(1), Tok::Ident(_))
                    && matches!(self.peek_at(2), Tok::Assign) =>
            {
                self.bump();
                let name = self.ident("model name")?;
                self.expect_tok(&Tok::Assign, "'='")?;
                // `model(...)` call on the right-hand side.
                if !self.eat_ident("model") {
                    return Err(self.err("expected model(...) initializer"));
                }
                self.expect_tok(&Tok::LParen, "'('")?;
                let args = self.call_args()?;
                self.expect_newline()?;
                DeclKind::Model { pub_, name, args }
            }
            "policy" if matches!(self.peek_at(1), Tok::Ident(a) if a == "attach") => {
                self.bump();
                self.bump();
                let name = self.ident("policy name")?;
                self.expect_newline()?;
                DeclKind::PolicyAttach { name }
            }
            "bridge" => {
                self.bump();
                DeclKind::Bridge(Box::new(self.bridge_decl(pub_)?))
            }
            // `trait Name [(Super1, Super2)]:` — a first-class construct (§3.9),
            // not a generic suite, so supertraits and default methods get real
            // structure. Guarded on a name follow so a bare `trait` identifier
            // used as an expression still parses as a statement.
            "trait" if matches!(self.peek_at(1), Tok::Ident(_)) => self.trait_decl(pub_)?,
            "equation"
                if matches!(self.peek_at(1), Tok::Ident(_))
                    && matches!(self.peek_at(2), Tok::LParen) =>
            {
                self.bump();
                DeclKind::Equation(Box::new(self.equation_decl(pub_)?))
            }
            // Same soft-keyword shape as `equation`: only a `theorem Name(`
            // head is a declaration, so `theorem` stays usable as an ordinary
            // identifier everywhere else.
            "theorem"
                if matches!(self.peek_at(1), Tok::Ident(_))
                    && matches!(self.peek_at(2), Tok::LParen) =>
            {
                self.bump();
                self.reject_pub(pub_, "theorem")?;
                DeclKind::Theorem(Box::new(self.theorem_decl()?))
            }
            "provide" => {
                self.bump();
                let (def, lifetime) = self.provide_decl(decorators, pub_)?;
                DeclKind::Provide(Box::new(def), lifetime)
            }
            "sem"
                if matches!(self.peek_at(1), Tok::Str(_))
                    || (matches!(self.peek_at(1), Tok::Ident(_))
                        && !matches!(self.peek_at(2), Tok::Colon)) =>
            {
                DeclKind::Stmt(self.stmt()?)
            }
            // A suite keyword only opens a suite when a suite head follows;
            // otherwise the word is an ordinary identifier and falls through.
            _ if let Some(kw) =
                SuiteKind::from_str(word).filter(|_| self.suite_head_follows(word)) =>
            {
                self.suite_decl(pub_, kw)?
            }
            _ => {
                // `pub NAME += expr` desugars to a plain `NAME = NAME + expr`
                // below, which would pass for an export; it rebinds an existing
                // name rather than declaring one.
                if pub_ && Self::aug_op_of(self.peek_at(1)).is_some() {
                    return Err(self.err(
                        "`pub` cannot export an augmented assignment: `pub NAME op= expr` rebinds an existing name — export the final value with `pub NAME = expr`",
                    ));
                }
                let stmt = self.stmt()?;
                // `pub NAME [: T] = expr` exports a module-level binding
                // (§5.18) — the constants of `std.units`. Any other statement
                // has no name to export, so the marker is an error, not a
                // silently dropped word.
                if pub_
                    && !matches!(
                        &stmt.kind,
                        StmtKind::Assign {
                            mut_: false,
                            target: AssignTarget::Name(_),
                            ..
                        }
                    )
                {
                    return Err(ParseError {
                        message: "`pub` exports a declaration or a module-level binding `pub NAME = expr`; this statement binds no exportable name".into(),
                        span: stmt.span,
                    });
                }
                return Ok(Decl {
                    span: start.merge(self.prev_span()),
                    kind: DeclKind::Stmt(stmt),
                    pub_binding: pub_,
                });
            }
        };
        Ok(Decl {
            span: start.merge(self.prev_span()),
            kind,
            pub_binding: false,
        })
    }

    /// Reject `pub` on a declaration that binds no importable name, instead of
    /// accepting the marker and silently dropping it. `operator` dispatches on
    /// its symbol and `theorem` is a static proof obligation with no runtime
    /// value (LANGUAGE §5.18, D109), so neither can ever be the target of an
    /// import and neither has a public surface to mark.
    fn reject_pub(&self, pub_: bool, kw: &str) -> Result<(), ParseError> {
        if pub_ {
            return Err(self.err(&format!(
                "`{kw}` binds no importable name, so it cannot be `pub`"
            )));
        }
        Ok(())
    }

    /// Does `kw ...` look like a suite head rather than an expression?
    /// Accepts: `kw:` (scope), `kw Name:`, `kw Name on ...:`, `kw Name at ...:`,
    /// `kw Name(params) ...:`, `kw mode.name Name ...:` (bridge handled apart).
    fn suite_head_follows(&self, word: &str) -> bool {
        if word == "scope" {
            return matches!(self.peek_at(1), Tok::Colon);
        }
        match self.peek_at(1) {
            Tok::Ident(_) => matches!(
                self.peek_at(2),
                Tok::Colon | Tok::LParen | Tok::Ident(_) | Tok::Dot
            ),
            _ => false,
        }
    }

    fn import_decl(&mut self, pub_: bool, membrane: Membrane) -> Result<DeclKind, ParseError> {
        match self.bump() {
            Tok::Kw(Kw::Import) => {
                // `import a.b [as x]` — also `native import "header.h" as x`.
                let (module, alias) = match self.peek().clone() {
                    Tok::Str(s) => {
                        self.bump();
                        let alias = if self.eat(&Tok::Kw(Kw::As)) {
                            Some(self.ident("alias")?)
                        } else {
                            None
                        };
                        (vec![s], alias)
                    }
                    _ => {
                        let module = self.qualified("module path")?;
                        let alias = if self.eat(&Tok::Kw(Kw::As)) {
                            Some(self.ident("alias")?)
                        } else {
                            None
                        };
                        (module, alias)
                    }
                };
                self.expect_newline()?;
                Ok(DeclKind::Import {
                    pub_,
                    module,
                    names: None,
                    alias,
                    membrane,
                })
            }
            Tok::Kw(Kw::From) => {
                let module = self.qualified("module path")?;
                self.expect_tok(&Tok::Kw(Kw::Import), "'import'")?;
                let mut names = Vec::new();
                loop {
                    let n = self.ident("imported name")?;
                    let alias = if self.eat(&Tok::Kw(Kw::As)) {
                        Some(self.ident("alias")?)
                    } else {
                        None
                    };
                    names.push((n, alias));
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect_newline()?;
                Ok(DeclKind::Import {
                    pub_,
                    module,
                    names: Some(names),
                    alias: None,
                    membrane,
                })
            }
            _ => unreachable!(),
        }
    }

    fn decorator(&mut self) -> Result<Decorator, ParseError> {
        let start = self.span();
        self.expect_tok(&Tok::At, "'@'")?;
        let name = self.qualified("decorator name")?;
        let args = if self.at(&Tok::LParen) {
            self.bump();
            // Native `@inject(name: Type, ...)` / `@inject(Type, ...)` uses a
            // dedicated spec parse (typed names -> kwargs, bare types -> args).
            if name.last().map(|s| s == "inject").unwrap_or(false) {
                Some(self.inject_args()?)
            } else {
                Some(self.call_args()?)
            }
        } else {
            None
        };
        Ok(Decorator {
            span: start.merge(self.prev_span()),
            name,
            args,
        })
    }

    /// Parse a native `@inject(...)` spec (§5.53). `name: Type` -> a kwarg
    /// (parameter name -> type-name expr); a bare `Type` -> a positional
    /// type-name expr. Comma-separated until ')'. Cursor is just past '('.
    fn inject_args(&mut self) -> Result<CallArgs, ParseError> {
        let mut args = Vec::new();
        let mut kwargs = Vec::new();
        loop {
            self.eat_newlines_in_brackets();
            if self.eat(&Tok::RParen) {
                break;
            }
            let start = self.span();
            let head = self.qualified("inject parameter or type")?;
            if self.eat(&Tok::Colon) {
                let ty = self.qualified("inject type")?;
                let span = start.merge(self.prev_span());
                kwargs.push((
                    head.join("."),
                    Expr {
                        span,
                        kind: ExprKind::Name(ty.last().cloned().unwrap_or_default()),
                    },
                ));
            } else {
                let span = start.merge(self.prev_span());
                args.push(Expr {
                    span,
                    kind: ExprKind::Name(head.last().cloned().unwrap_or_default()),
                });
            }
            self.eat_newlines_in_brackets();
            if !self.eat(&Tok::Comma) {
                self.expect_tok(&Tok::RParen, "')' after @inject spec")?;
                break;
            }
        }
        Ok(CallArgs { args, kwargs })
    }

    pub(crate) fn fn_def(
        &mut self,
        decorators: Vec<Decorator>,
        pub_: bool,
        simulate: bool,
        stream: bool,
    ) -> Result<FnDef, ParseError> {
        let start = self.span();
        let mut_ = self.eat(&Tok::Kw(Kw::Mut));
        self.expect_tok(&Tok::Kw(Kw::Def), "'def'")?;
        let name = self.ident("function name")?;
        let type_params = self.type_params()?;
        self.expect_tok(&Tok::LParen, "'(' after function name")?;
        let params = self.params()?;
        let ret = if self.eat(&Tok::Arrow) {
            Some(self.type_()?)
        } else {
            None
        };
        let (effects, mut by) = self.effects_and_by()?;
        // `from "path"` on ported defs — record the translated-source path.
        let from = if self.eat(&Tok::Kw(Kw::From)) {
            match self.bump() {
                Tok::Str(s) => Some(s),
                _ => return Err(self.err("expected string after 'from'")),
            }
        } else {
            None
        };
        if by.is_none() && self.eat_ident("by") {
            by = Some(self.expr()?);
        }
        let (body, sig_only) = if self.eat(&Tok::Colon) {
            (self.block()?, false)
        } else {
            self.expect_newline()?;
            (Vec::new(), true)
        };
        Ok(FnDef {
            span: start.merge(self.prev_span()),
            decorators,
            pub_,
            simulate,
            stream,
            mut_,
            name,
            type_params,
            params,
            ret,
            effects,
            by,
            from,
            body,
            sig_only,
        })
    }

    /// The effect row and the `by <model>` binding, in either order:
    /// `-> T !{..} by m` and `-> T by m !{..}` are the same signature.
    fn effects_and_by(&mut self) -> Result<(EffectRow, Option<Expr>), ParseError> {
        let mut by = None;
        if self.eat_ident("by") {
            by = Some(self.expr()?);
        }
        let effects = if self.eat(&Tok::Bang) {
            self.effect_row()?
        } else {
            EffectRow::Inferred
        };
        if self.at_ident("by") {
            if by.is_some() {
                return Err(self.err("`by` appears twice; a callable binds one model"));
            }
            self.bump();
            by = Some(self.expr()?);
        }
        Ok((effects, by))
    }

    /// Function-shaped head shared by the two agentic declaration forms. The
    /// leading soft keyword has already been consumed. Unlike `def`, both forms
    /// require a body: an agent body declares behavior/tools/contracts, while a
    /// circuit body is executable orchestration.
    fn actor_decl(
        &mut self,
        decorators: Vec<Decorator>,
        pub_: bool,
        kind: &str,
    ) -> Result<FnDef, ParseError> {
        let start = self.span();
        let name = self.ident(&format!("{kind} name"))?;
        let type_params = self.type_params()?;
        self.expect_tok(&Tok::LParen, "'(' after name")?;
        let params = self.params()?;
        let ret = if self.eat(&Tok::Arrow) {
            Some(self.type_()?)
        } else {
            None
        };
        let by_start = self.span();
        let (effects, by) = self.effects_and_by()?;
        if kind == "circuit" && by.is_some() {
            return Err(ParseError {
                message: "a circuit cannot bind a model with `by`: it orchestrates; give the model to the agents it calls (`agent a(...) -> T by m:`)".into(),
                span: by_start,
            });
        }
        self.expect_tok(&Tok::Colon, &format!("':' opening the {kind} body"))?;
        let body = self.block()?;
        Ok(FnDef {
            span: start.merge(self.prev_span()),
            decorators,
            pub_,
            simulate: false,
            stream: false,
            mut_: false,
            name,
            type_params,
            params,
            ret,
            effects,
            by,
            from: None,
            body,
            sig_only: false,
        })
    }

    /// Optional generic parameter list `[T, U: Ord + Eq, ...]` after a def/type
    /// name (§5.29). Erased at runtime; the optional `: Trait + Trait` bounds are
    /// declared trait obligations surfaced to `sema check`, reflection, and docs.
    pub(crate) fn type_params(&mut self) -> Result<Vec<TypeParam>, ParseError> {
        let mut out = Vec::new();
        if self.at(&Tok::LBracket) {
            self.bump();
            loop {
                let name = self.ident("type parameter")?;
                let mut bounds = Vec::new();
                if self.eat(&Tok::Colon) {
                    // `T: A + B` — one or more trait bounds joined by `+`.
                    loop {
                        bounds.push(self.ident("trait bound")?);
                        if !self.eat(&Tok::Plus) {
                            break;
                        }
                    }
                }
                out.push(TypeParam { name, bounds });
                if !self.eat(&Tok::Comma) {
                    self.expect_tok(&Tok::RBracket, "']' after type parameters")?;
                    break;
                }
            }
        }
        Ok(out)
    }

    pub(crate) fn params(&mut self) -> Result<Vec<Param>, ParseError> {
        let mut params = Vec::new();
        loop {
            self.eat_newlines_in_brackets();
            if self.eat(&Tok::RParen) {
                break;
            }
            let start = self.span();
            // `*args` / `**kwargs` variadic markers.
            let mut kind = ParamKind::Normal;
            if self.eat(&Tok::StarStar) {
                kind = ParamKind::KwArgs;
            } else if self.eat(&Tok::Star) {
                kind = ParamKind::VarArgs;
            }
            let name = match self.peek().clone() {
                Tok::Ident(i) => {
                    self.bump();
                    i
                }
                // `self` etc. are ordinary idents; `mut` receivers not in v0.
                other => return Err(self.err(format!("expected parameter name, found {other:?}"))),
            };
            let ty = if self.eat(&Tok::Colon) {
                Some(self.type_()?)
            } else {
                None
            };
            let default = if self.eat(&Tok::Assign) {
                Some(self.expr()?)
            } else {
                None
            };
            params.push(Param {
                span: start.merge(self.prev_span()),
                name,
                ty,
                default,
                kind,
            });
            self.eat_newlines_in_brackets();
            if !self.eat(&Tok::Comma) {
                self.expect_tok(&Tok::RParen, "')' after parameters")?;
                break;
            }
        }
        Ok(params)
    }

    /// Inside brackets the lexer suppresses NEWLINE, so nothing to skip —
    /// kept as an explicit hook for clarity.
    fn eat_newlines_in_brackets(&mut self) {}

    /// The `!{...}` row after a consumed `!`.
    ///
    /// A `*` entry makes the WHOLE row a wildcard, which is how every consumer
    /// has always read it (the old `row_is_wildcard` was an `.any()` over the
    /// entries). The loop still runs to the closing brace so a mixed
    /// `!{*, fs.read}` parses exactly as before; the star simply subsumes the
    /// named entries instead of sitting beside them as a magic star-path entry.
    pub(crate) fn effect_row(&mut self) -> Result<EffectRow, ParseError> {
        self.expect_tok(&Tok::LBrace, "'{' opening the effect row")?;
        let mut effects = Vec::new();
        let mut wildcard = None;
        loop {
            if self.eat(&Tok::RBrace) {
                break;
            }
            let start = self.span();
            // `!{*}` — the explicit all-effects wildcard (§3.6), grade-gated by
            // `sema check`. The first star's span is the one diagnostics point at.
            if self.at(&Tok::Star) {
                self.bump();
                wildcard.get_or_insert_with(|| start.merge(self.prev_span()));
                if !self.eat(&Tok::Comma) {
                    self.expect_tok(&Tok::RBrace, "'}' closing the effect row")?;
                    break;
                }
                continue;
            }
            let path = self.qualified("effect name")?;
            let args = if self.at(&Tok::LParen) {
                self.bump();
                let ca = self.call_args()?;
                // Scopes are positional (`fs.read("assets/**")`). A keyword
                // argument would be dropped, leaving the effect unscoped —
                // wider than written — so it is a parse error.
                if let Some((key, value)) = ca.kwargs.first() {
                    return Err(ParseError {
                        message: format!(
                            "effect `{}` takes positional scope arguments only (`{}(\"…\")`); keyword `{key}=` is not read",
                            path.join("."),
                            path.join(".")
                        ),
                        span: value.span,
                    });
                }
                ca.args
            } else {
                Vec::new()
            };
            effects.push(Effect {
                span: start.merge(self.prev_span()),
                path,
                args,
            });
            if !self.eat(&Tok::Comma) {
                self.expect_tok(&Tok::RBrace, "'}' closing the effect row")?;
                break;
            }
        }
        Ok(match wildcard {
            Some(span) => EffectRow::Wildcard(span),
            None => EffectRow::Declared(effects),
        })
    }

    fn struct_decl(&mut self, pub_: bool) -> Result<DeclKind, ParseError> {
        self.expect_tok(&Tok::Kw(Kw::Struct), "'struct'")?;
        let name = self.ident("struct name")?;
        let type_params = self.type_params()?;
        let traits = self.trait_list()?;
        self.expect_tok(&Tok::Colon, "':'")?;
        // Inside a struct body an annotated name is always a field, whether or
        // not it carries a default or a `sem`/`where`/`coerce by` tail. Deciding
        // that from the tails instead dropped `name: T = value` on the floor:
        // it became a local assignment, `struct_decl` never saw a Field, and the
        // declared default could not be honoured because the field did not exist.
        let outer = self.in_struct_body;
        self.in_struct_body = true;
        let items = self.block();
        self.in_struct_body = outer;
        let items = items?;
        let fields = items
            .iter()
            .filter_map(|s| match &s.kind {
                StmtKind::Field(f) => Some(f.clone()),
                _ => None,
            })
            .collect();
        Ok(DeclKind::Struct(Box::new(StructDecl {
            pub_,
            name,
            type_params,
            traits,
            items,
            fields,
        })))
    }

    fn trait_list(&mut self) -> Result<Vec<String>, ParseError> {
        let mut traits = Vec::new();
        if self.eat(&Tok::LParen) {
            loop {
                traits.push(self.ident("trait name")?);
                if !self.eat(&Tok::Comma) {
                    self.expect_tok(&Tok::RParen, "')'")?;
                    break;
                }
            }
        }
        Ok(traits)
    }

    fn enum_decl(&mut self, pub_: bool) -> Result<DeclKind, ParseError> {
        self.expect_tok(&Tok::Kw(Kw::Enum), "'enum'")?;
        let name = self.ident("enum name")?;
        let type_params = self.type_params()?;
        let traits = self.trait_list()?;
        self.expect_tok(&Tok::Colon, "':'")?;
        // Inline sugar: `enum Name: a | b | c` on one line.
        if let Tok::Ident(_) = self.peek() {
            let mut variants = Vec::new();
            loop {
                let start = self.span();
                let vname = self.ident("variant name")?;
                variants.push(Variant {
                    span: start,
                    name: vname,
                    params: Vec::new(),
                });
                if !self.eat(&Tok::Pipe) {
                    break;
                }
            }
            self.expect_newline()?;
            return Ok(DeclKind::Enum(Box::new(EnumDecl {
                pub_,
                name,
                type_params,
                traits,
                variants,
                items: Vec::new(),
            })));
        }
        let mut variants = Vec::new();
        let mut items = Vec::new();
        self.expect_newline()?;
        self.eat_newlines();
        self.expect_tok(&Tok::Indent, "an indented enum body")?;
        loop {
            self.eat_newlines();
            if self.eat(&Tok::Dedent) || matches!(self.peek(), Tok::Eof) {
                break;
            }
            let variant_line = matches!(
                (self.peek(), self.peek_at(1)),
                (Tok::Ident(_), Tok::Newline | Tok::LParen | Tok::Pipe)
            );
            if !variant_line {
                items.push(self.stmt()?);
                continue;
            }
            loop {
                let start = self.span();
                let name = self.ident("variant name")?;
                let params = if self.eat(&Tok::LParen) {
                    self.params()?
                } else {
                    Vec::new()
                };
                variants.push(Variant {
                    span: start.merge(self.prev_span()),
                    name,
                    params,
                });
                if !self.eat(&Tok::Pipe) {
                    break;
                }
            }
            self.expect_newline()?;
        }
        Ok(DeclKind::Enum(Box::new(EnumDecl {
            pub_,
            name,
            type_params,
            traits,
            variants,
            items,
        })))
    }

    /// `trait Name [(Super1, Super2)]: <method sigs | default methods | laws>`
    /// (§3.9). Supertraits (the parenthesized list) are stored in `SuiteDecl.on`;
    /// the body holds required signatures (`def f(...)` with no block), provided
    /// default methods (`def f(...): block`), and `law` contracts (directives).
    fn trait_decl(&mut self, pub_: bool) -> Result<DeclKind, ParseError> {
        self.bump(); // `trait`
        let name = self.ident("trait name")?;
        // Supertraits reuse the `(A, B)` conformance-list grammar.
        let supers = self.trait_list()?;
        self.expect_tok(&Tok::Colon, "':' opening the trait body")?;
        let body = self.block()?;
        Ok(DeclKind::Trait(Box::new(SuiteDecl {
            kw: SuiteKind::Trait,
            pub_,
            name,
            on: if supers.is_empty() {
                None
            } else {
                Some(supers)
            },
            at: None,
            body,
        })))
    }

    fn impl_decl(&mut self) -> Result<DeclKind, ParseError> {
        self.expect_tok(&Tok::Kw(Kw::Impl), "'impl'")?;
        let first = self.type_()?;
        let (trait_name, for_type) = if self.eat(&Tok::Kw(Kw::For)) {
            let t = self.type_()?;
            let tn = match &first.kind {
                TypeKind::Named { path, .. } => path.join("."),
                _ => return Err(self.err("expected trait name before 'for'")),
            };
            (Some(tn), t)
        } else {
            (None, first)
        };
        self.expect_tok(&Tok::Colon, "':'")?;
        let items = self.block()?;
        Ok(DeclKind::Impl(Box::new(ImplDecl {
            trait_name,
            for_type,
            items,
        })))
    }

    fn operator_decl(&mut self, simulate: bool) -> Result<OperatorDecl, ParseError> {
        // operator_head: token form or reserved infix form.
        let op = match self.bump() {
            Tok::Plus => "+".to_string(),
            Tok::Minus => "-".to_string(),
            Tok::Star => "*".to_string(),
            Tok::Slash => "/".to_string(),
            Tok::SlashSlash => "//".to_string(),
            Tok::Percent => "%".to_string(),
            Tok::Amp => "&".to_string(),
            Tok::Pipe => "|".to_string(),
            Tok::Caret => "^".to_string(),
            Tok::Shl => "<<".to_string(),
            Tok::Shr => ">>".to_string(),
            Tok::Eq => "==".to_string(),
            Tok::SimEq => "~=".to_string(),
            // `operator infix "⊖" precedence additive` was parsed, registered,
            // and could never be invoked: no expression form spells a custom
            // symbol, so the declaration and its precedence did nothing (D152).
            Tok::Ident(w) if w == "infix" => {
                return Err(self.err(
                    "custom infix operators (`operator infix \"…\"`) are reserved and not implemented: no expression can invoke one, so the declaration and its `precedence` would do nothing (§5.3); overload a built-in operator token (`+ - * / // % & | ^ << >> == ~=`) instead",
                ))
            }
            other => return Err(self.err(format!("expected operator token, found {other:?}"))),
        };
        self.expect_tok(&Tok::LParen, "'('")?;
        let params = self.params()?;
        let ret = if self.eat(&Tok::Arrow) {
            Some(self.type_()?)
        } else {
            None
        };
        let (effects, by) = self.effects_and_by()?;
        self.expect_tok(&Tok::Colon, "':'")?;
        let body = self.block()?;
        Ok(OperatorDecl {
            simulate,
            op,
            params,
            ret,
            effects,
            by,
            body,
        })
    }

    fn bridge_decl(&mut self, pub_: bool) -> Result<BridgeDecl, ParseError> {
        // mode is a dotted ident: python.inline, js.component, c.abi ...
        let mode = self.qualified("bridge mode")?.join(".");
        let name = self.ident("bridge name")?;
        let from = if self.eat(&Tok::Kw(Kw::From)) {
            match self.bump() {
                Tok::Str(s) => Some(s),
                _ => return Err(self.err("expected string path after 'from'")),
            }
        } else {
            None
        };
        self.expect_tok(&Tok::Colon, "':'")?;
        let items = self.block()?;
        Ok(BridgeDecl {
            pub_,
            mode,
            name,
            from,
            items,
        })
    }

    fn provide_decl(
        &mut self,
        decorators: Vec<Decorator>,
        pub_: bool,
    ) -> Result<(FnDef, ProvideLifetime), ParseError> {
        let start = self.span();
        let name = self.ident("provide name")?;
        self.expect_tok(&Tok::LParen, "'('")?;
        let params = self.params()?;
        self.expect_tok(&Tok::Arrow, "'->'")?;
        let ret = Some(self.type_()?);
        let lifetime = if self.eat_ident("lifetime") {
            let span = self.span();
            match self.ident("provider lifetime")?.as_str() {
                "singleton" => ProvideLifetime::Singleton,
                "transient" => {
                    return Err(ParseError {
                        message: "a provider is transient by default — remove `lifetime transient`".to_string(),
                        span,
                    })
                }
                other => {
                    return Err(ParseError {
                        message: format!(
                            "unknown provider lifetime `{other}`; the implemented lifetime is `singleton` (one result per run); omit the clause for a provider that runs on every call"
                        ),
                        span,
                    })
                }
            }
        } else {
            ProvideLifetime::Transient
        };
        self.expect_tok(&Tok::Colon, "':'")?;
        let body = self.block()?;
        let def = FnDef {
            span: start.merge(self.prev_span()),
            decorators,
            pub_,
            simulate: false,
            stream: false,
            mut_: false,
            name,
            type_params: Vec::new(),
            params,
            ret,
            effects: EffectRow::Inferred,
            by: None,
            from: None,
            body,
            sig_only: false,
        };
        Ok((def, lifetime))
    }

    fn suite_decl(&mut self, pub_: bool, kw: SuiteKind) -> Result<DeclKind, ParseError> {
        self.bump(); // the suite keyword
        let mut name = String::new();
        let mut on = None;
        let mut at = None;
        if kw != SuiteKind::Scope {
            name = self.ident("name")?;
            if self.eat_ident("on") {
                on = Some(self.qualified("target path")?);
            } else if self.eat_ident("at") {
                at = Some(self.expr()?);
            }
        }
        // Template heads carry params and a return type; represent them by
        // re-parsing as a Def-shaped suite body item at lowering. Here we
        // capture them loosely into the suite via a synthetic head directive.
        let mut head_params: Option<Vec<Param>> = None;
        let mut head_ret: Option<Type> = None;
        if kw == SuiteKind::Template && !self.at(&Tok::LParen) {
            return Err(
                self.err("a template declares its parameters: `template name(...) -> Prompt[T]:`")
            );
        }
        if self.at(&Tok::LParen) {
            self.bump();
            head_params = Some(self.params()?);
            if self.eat(&Tok::Arrow) {
                head_ret = Some(self.type_()?);
            } else if kw == SuiteKind::Template {
                // LANGUAGE §5.14 / EBNF `template_decl`: a template is a typed
                // prompt builder and always declares `-> Prompt[T]`.
                return Err(self.err("a template declares its result type: `-> Prompt[T]`"));
            }
        }
        self.expect_tok(&Tok::Colon, "':' opening the suite")?;
        let mut body = self.block()?;
        if let Some(params) = head_params {
            // Prepend a synthetic head record so lowering sees the signature.
            body.insert(
                0,
                Stmt {
                    span: self.prev_span(),
                    kind: StmtKind::Def(Box::new(FnDef {
                        span: self.prev_span(),
                        decorators: Vec::new(),
                        pub_: false,
                        simulate: false,
                        stream: false,
                        mut_: false,
                        name: "__head".to_string(),
                        type_params: Vec::new(),
                        params,
                        ret: head_ret,
                        effects: EffectRow::Inferred,
                        by: None,
                        from: None,
                        body: Vec::new(),
                        sig_only: true,
                    })),
                },
            );
        }
        Ok(DeclKind::Suite(Box::new(SuiteDecl {
            kw,
            pub_,
            name,
            on,
            at,
            body,
        })))
    }

    // ---- blocks and statements ----------------------------------------

    pub(crate) fn block(&mut self) -> Result<Block, ParseError> {
        let _depth = self.enter_parse_frame()?;
        // Inline suite: simple statements on the same line.
        if !matches!(self.peek(), Tok::Newline) {
            let mut stmts = vec![self.stmt()?];
            while self.eat(&Tok::Semi) {
                stmts.push(self.stmt()?);
            }
            return Ok(stmts);
        }
        self.bump(); // newline
        self.eat_newlines();
        self.expect_tok(&Tok::Indent, "an indented block")?;
        let mut stmts = Vec::new();
        loop {
            self.eat_newlines();
            if self.eat(&Tok::Dedent) {
                break;
            }
            if matches!(self.peek(), Tok::Eof) {
                break;
            }
            stmts.push(self.stmt()?);
        }
        Ok(stmts)
    }

    pub(crate) fn stmt(&mut self) -> Result<Stmt, ParseError> {
        let _depth = self.enter_parse_frame()?;
        let start = self.span();
        let kind = self.stmt_kind()?;
        Ok(Stmt {
            span: start.merge(self.prev_span()),
            kind,
        })
    }

    fn stmt_kind(&mut self) -> Result<StmtKind, ParseError> {
        match self.peek().clone() {
            Tok::ForeignText(lang, text) => {
                self.bump();
                self.expect_newline()?;
                Ok(StmtKind::Foreign { lang, text })
            }
            Tok::Kw(Kw::Return) => {
                self.bump();
                if matches!(self.peek(), Tok::Newline | Tok::Dedent | Tok::Eof) {
                    self.expect_newline()?;
                    Ok(StmtKind::Return(None))
                } else {
                    let e = self.expr()?;
                    self.expect_newline()?;
                    Ok(StmtKind::Return(Some(e)))
                }
            }
            Tok::Kw(Kw::Yield) => {
                self.bump();
                let e = self.expr()?;
                self.expect_newline()?;
                Ok(StmtKind::Yield(e))
            }
            Tok::Kw(Kw::Pass) => {
                self.bump();
                self.expect_newline()?;
                Ok(StmtKind::Pass)
            }
            Tok::Kw(Kw::Break) => {
                self.bump();
                self.expect_newline()?;
                Ok(StmtKind::Break)
            }
            Tok::Kw(Kw::Continue) => {
                self.bump();
                self.expect_newline()?;
                Ok(StmtKind::Continue)
            }
            Tok::Kw(Kw::If) => self.if_stmt(),
            Tok::Kw(Kw::While) => {
                self.bump();
                let cond = self.expr()?;
                self.expect_tok(&Tok::Colon, "':'")?;
                let body = self.block()?;
                Ok(StmtKind::While { cond, body })
            }
            Tok::Kw(Kw::For) => {
                self.bump();
                let pattern = self.for_pattern()?;
                self.expect_tok(&Tok::Kw(Kw::In), "'in'")?;
                let iter = self.expr()?;
                self.expect_tok(&Tok::Colon, "':'")?;
                let body = self.block()?;
                Ok(StmtKind::For {
                    pattern,
                    iter,
                    body,
                })
            }
            Tok::Kw(Kw::Match) => self.match_stmt(),
            Tok::Kw(Kw::With) => self.with_stmt(),
            Tok::Kw(Kw::Mut) => {
                self.bump();
                let name = self.ident("binding name")?;
                let ty = if self.eat(&Tok::Colon) {
                    Some(self.type_()?)
                } else {
                    None
                };
                if self.aug_op().is_some() {
                    return Err(self.err(
                        "`mut` declares a new binding with `=`; augmented assignment cannot declare one — write `mut x = …` first, then `x += …`",
                    ));
                }
                self.expect_tok(&Tok::Assign, "'=' in mut binding")?;
                let value = self.expr()?;
                self.expect_newline()?;
                Ok(StmtKind::Assign {
                    mut_: true,
                    target: AssignTarget::Name(name),
                    ty,
                    value,
                })
            }
            Tok::Kw(Kw::Def) => {
                let def = self.fn_def(Vec::new(), false, false, false)?;
                Ok(StmtKind::Def(Box::new(def)))
            }
            Tok::At => {
                // Decorated nested def inside suites.
                let mut decorators = Vec::new();
                while self.at(&Tok::At) {
                    decorators.push(self.decorator()?);
                    self.eat_newlines();
                }
                let simulate = self.eat_ident("simulate");
                let stream = self.eat_ident("stream");
                let def = self.fn_def(decorators, false, simulate, stream)?;
                Ok(StmtKind::Def(Box::new(def)))
            }
            Tok::Kw(Kw::Import) | Tok::Kw(Kw::From) => {
                Err(self.err("imports are only allowed at module level"))
            }
            Tok::Ident(w) => self.ident_led_stmt(&w),
            _ => {
                let e = self.expr()?;
                self.finish_expr_stmt(e)
            }
        }
    }

    fn if_stmt(&mut self) -> Result<StmtKind, ParseError> {
        self.expect_tok(&Tok::Kw(Kw::If), "'if'")?;
        let mut arms = Vec::new();
        let cond = self.expr()?;
        self.expect_tok(&Tok::Colon, "':'")?;
        arms.push((cond, self.block()?));
        let mut else_ = None;
        loop {
            self.eat_newlines();
            if self.at(&Tok::Kw(Kw::Elif)) {
                self.bump();
                let c = self.expr()?;
                self.expect_tok(&Tok::Colon, "':'")?;
                arms.push((c, self.block()?));
            } else if self.at(&Tok::Kw(Kw::Else)) {
                self.bump();
                self.expect_tok(&Tok::Colon, "':'")?;
                else_ = Some(self.block()?);
                break;
            } else {
                break;
            }
        }
        Ok(StmtKind::If { arms, else_ })
    }

    fn match_stmt(&mut self) -> Result<StmtKind, ParseError> {
        self.expect_tok(&Tok::Kw(Kw::Match), "'match'")?;
        let scrutinee = self.expr()?;
        self.expect_tok(&Tok::Colon, "':'")?;
        self.expect_newline()?;
        self.eat_newlines();
        self.expect_tok(&Tok::Indent, "indented match arms")?;
        let mut arms = Vec::new();
        loop {
            self.eat_newlines();
            if self.eat(&Tok::Dedent) || matches!(self.peek(), Tok::Eof) {
                break;
            }
            let start = self.span();
            self.expect_tok(&Tok::Kw(Kw::Case), "'case'")?;
            let pattern = self.pattern()?;
            let guard = if self.eat(&Tok::Kw(Kw::If)) {
                Some(self.expr()?)
            } else {
                None
            };
            self.expect_tok(&Tok::Colon, "':'")?;
            let body = self.block()?;
            arms.push(MatchArm {
                span: start.merge(self.prev_span()),
                pattern,
                guard,
                body,
            });
        }
        Ok(StmtKind::Match { scrutinee, arms })
    }

    fn with_stmt(&mut self) -> Result<StmtKind, ParseError> {
        self.expect_tok(&Tok::Kw(Kw::With), "'with'")?;
        // `with policy(expr):` | `with name = expr:` | `with expr [as x]:`
        let head = if self.at_ident("policy") && matches!(self.peek_at(1), Tok::LParen) {
            self.bump();
            self.bump();
            let e = self.expr()?;
            self.expect_tok(&Tok::RParen, "')'")?;
            WithHead::Policy(e)
        } else {
            // Try `qualified = expr`.
            let save = self.pos;
            let mut bind = None;
            if matches!(self.peek(), Tok::Ident(_)) {
                if let Ok(path) = self.qualified("name") {
                    if self.eat(&Tok::Assign) {
                        let value = self.expr()?;
                        bind = Some(WithHead::Bind { name: path, value });
                    }
                }
            }
            match bind {
                Some(h) => h,
                None => {
                    self.pos = save;
                    let value = self.expr()?;
                    let as_ = if self.eat(&Tok::Kw(Kw::As)) {
                        Some(self.ident("binding name")?)
                    } else {
                        None
                    };
                    WithHead::Expr { value, as_ }
                }
            }
        };
        self.expect_tok(&Tok::Colon, "':'")?;
        let body = self.block()?;
        Ok(StmtKind::With { head, body })
    }

    fn expect_stmt(&mut self) -> Result<StmtKind, ParseError> {
        // 'expect' already consumed by caller.
        let head = if matches!(self.peek(), Tok::Ident(_)) && matches!(self.peek_at(1), Tok::Assign)
        {
            let name = self.ident("binding name")?;
            self.bump(); // '='
            let value = self.expr()?;
            ExpectHead::Bind { name, value }
        } else {
            ExpectHead::Expr(self.expr()?)
        };
        self.expect_tok(&Tok::Colon, "':' after expect head")?;
        let body = self.block()?;
        let mut excepts = Vec::new();
        loop {
            self.eat_newlines();
            if !self.at_ident("except") {
                break;
            }
            let start = self.span();
            self.bump();
            let error = self.qualified("error type")?;
            let as_ = if self.eat(&Tok::Kw(Kw::As)) {
                Some(self.ident("binding name")?)
            } else {
                None
            };
            self.expect_tok(&Tok::Colon, "':'")?;
            let body = self.block()?;
            excepts.push(ExceptArm {
                span: start.merge(self.prev_span()),
                error,
                as_,
                body,
            });
        }
        Ok(StmtKind::Expect {
            head,
            body,
            excepts,
        })
    }

    /// Statements starting with a soft-keyword or plain identifier.
    fn ident_led_stmt(&mut self, word: &str) -> Result<StmtKind, ParseError> {
        // Contract clauses first — they are the assertion vocabulary.
        match word {
            "require" | "ensure" | "invariant" | "check" if self.starts_expr_at(1) => {
                self.bump();
                let e = self.expr()?;
                self.expect_newline()?;
                return Ok(match word {
                    "require" => StmtKind::Require(e),
                    "ensure" => StmtKind::Ensure(e),
                    "invariant" => StmtKind::Invariant(e),
                    _ => StmtKind::Check(e),
                });
            }
            "sem" => {
                if let Tok::Str(s) = self.peek_at(1).clone() {
                    self.bump();
                    self.bump();
                    self.expect_newline()?;
                    return Ok(StmtKind::Sem {
                        target: None,
                        text: s,
                    });
                }
                // `sem path.to.thing = "..."`.
                if matches!(self.peek_at(1), Tok::Ident(_)) {
                    let save = self.pos;
                    self.bump();
                    if let Ok(path) = self.qualified("sem target") {
                        if self.eat(&Tok::Assign) {
                            if let Tok::Str(s) = self.peek().clone() {
                                self.bump();
                                self.expect_newline()?;
                                return Ok(StmtKind::Sem {
                                    target: Some(path),
                                    text: s,
                                });
                            }
                        }
                    }
                    self.pos = save;
                }
            }
            "emit" => {
                if matches!(self.peek_at(1), Tok::Ident(_)) {
                    self.bump();
                    let event = self.qualified("event name")?;
                    let args = if self.eat(&Tok::LParen) {
                        self.call_args()?
                    } else {
                        CallArgs::empty()
                    };
                    self.expect_newline()?;
                    return Ok(StmtKind::Emit { event, args });
                }
            }
            // Python's `assert` strips under optimization and unwinds; Sema's
            // assertion vocabulary is the contract clauses (§5.4, D35). It
            // used to fall through to the generic-directive path and run as a
            // silent no-op, so it is rejected here with the fix-it.
            "assert"
                if self.starts_expr_at(1)
                    || matches!(
                        self.peek_at(1),
                        Tok::Tilde | Tok::Newline | Tok::Eof | Tok::Dedent
                    ) =>
            {
                return Err(ParseError {
                    message: ASSERT_REJECTED.to_string(),
                    span: self.span(),
                });
            }
            // `try:` is Python's spelling and Sema's is `expect`. Without this it
            // parsed as a bare expression statement and its whole block was
            // silently discarded - the body never ran, the handler never ran, and
            // nothing was reported at check time. A construct that cannot be
            // implemented must say so rather than quietly do nothing.
            "try" if matches!(self.peek_at(1), Tok::Colon) => {
                return Err(ParseError {
                    message: "`try:` is not a Sema construct; use `expect <expr>:` with `except <Error>:` arms".to_string(),
                    span: self.span(),
                });
            }
            "expect" => {
                if self.starts_expr_at(1) {
                    self.bump();
                    return self.expect_stmt();
                }
            }
            "breakpoint" => {
                if matches!(self.peek_at(1), Tok::Newline)
                    || matches!(self.peek_at(1), Tok::Ident(w) if w == "when")
                {
                    self.bump();
                    let when = if self.eat_ident("when") {
                        Some(self.expr()?)
                    } else {
                        None
                    };
                    self.expect_newline()?;
                    return Ok(StmtKind::Breakpoint { when });
                }
            }
            "loop" if matches!(self.peek_at(1), Tok::Ident(w) if w == "until") => {
                self.bump(); // loop
                self.bump(); // until
                let cond = self.expr()?;
                let max_iters = if self.eat_ident("max_iters") {
                    Some(self.expr()?)
                } else {
                    None
                };
                self.expect_tok(&Tok::Colon, "':'")?;
                let body = self.block()?;
                return Ok(StmtKind::LoopUntil {
                    cond,
                    max_iters,
                    body,
                });
            }
            "equation" if matches!(self.peek_at(1), Tok::Colon) => {
                self.bump();
                self.bump();
                let items = self.eq_block()?;
                return Ok(StmtKind::EquationBlock(items));
            }
            "scope" if matches!(self.peek_at(1), Tok::Colon) => {
                self.bump();
                self.bump();
                let body = self.block()?;
                return Ok(StmtKind::Directive {
                    name: Directive::Scope,
                    args: Vec::new(),
                    kwargs: Vec::new(),
                    body: Some(body),
                });
            }
            "simulate" | "stream" => {
                if matches!(self.peek_at(1), Tok::Kw(Kw::Def))
                    || matches!(self.peek_at(1), Tok::Ident(w) if w == "stream")
                {
                    let simulate = self.eat_ident("simulate");
                    let stream = self.eat_ident("stream");
                    let def = self.fn_def(Vec::new(), false, simulate, stream)?;
                    return Ok(StmtKind::Def(Box::new(def)));
                }
            }
            _ => {}
        }

        // Annotated binding, field, or nested named block: `name: ...`.
        if matches!(self.peek_at(1), Tok::Colon) {
            return self.annotated_binding_or_field();
        }

        // Directive: identifier immediately followed by another atom start
        // (Ident, string, number, keyword-literal) — never valid expression
        // juxtaposition — or a known block-directive with ':' handling.
        if self.is_directive_shape() {
            return self.directive_stmt(word);
        }

        // Plain expression statement / assignment.
        let e = self.expr()?;
        self.finish_expr_stmt(e)
    }

    fn starts_expr_at(&self, n: usize) -> bool {
        matches!(
            self.peek_at(n),
            Tok::Ident(_)
                | Tok::Int(_)
                | Tok::BigInt(_)
                | Tok::Float(..)
                | Tok::Quantity(..)
                | Tok::Str(_)
                | Tok::FStr(..)
                | Tok::SqlStr(_)
                | Tok::ReStr(_)
                | Tok::LParen
                | Tok::LBracket
                | Tok::LBrace
                | Tok::Minus
                | Tok::Kw(Kw::Not)
                | Tok::Kw(Kw::True)
                | Tok::Kw(Kw::False)
        )
    }

    fn is_directive_shape(&self) -> bool {
        matches!(
            self.peek_at(1),
            Tok::Ident(_)
                | Tok::Str(_)
                | Tok::FStr(..)
                | Tok::Int(_)
                | Tok::BigInt(_)
                | Tok::Float(..)
                | Tok::Quantity(..)
                | Tok::Kw(Kw::True)
                | Tok::Kw(Kw::False)
                | Tok::Kw(Kw::Def)
                | Tok::Kw(Kw::From)
        ) || (matches!(self.peek(), Tok::Ident(w) if Directive::from_str(w).takes_block())
            && matches!(self.peek_at(1), Tok::Colon))
    }

    /// Parses `name <units>` directives: loose expression units, `k=v`
    /// kwargs, `except`/`where` markers, optional trailing `: block`.
    fn directive_stmt(&mut self, name: &str) -> Result<StmtKind, ParseError> {
        self.bump(); // directive name
        let name = Directive::from_str(name);
        let mut args = Vec::new();
        let mut kwargs = Vec::new();
        let mut body = None;
        let mut on_params = None;
        // Preserve the two-token selector in `use tools [fn, ...]` instead of
        // letting expression postfix parsing reinterpret it as `tools[...]`.
        if name == Directive::Use
            && self.at_ident("tools")
            && matches!(self.peek_at(1), Tok::LBracket)
        {
            let span = self.span();
            self.bump();
            args.push(Expr {
                span,
                kind: ExprKind::Name("tools".to_string()),
            });
            args.push(self.expr()?);
            self.expect_newline()?;
            return Ok(StmtKind::Directive {
                name,
                args,
                kwargs,
                body,
            });
        }
        loop {
            match self.peek().clone() {
                Tok::Newline | Tok::Eof | Tok::Dedent => break,
                Tok::Colon => {
                    self.bump();
                    body = Some(self.block()?);
                    break;
                }
                Tok::Comma => {
                    self.bump();
                }
                Tok::Kw(Kw::Def) => {
                    // `expose def ...` — nested definition as the body.
                    let def = self.fn_def(Vec::new(), false, false, false)?;
                    body = Some(vec![Stmt {
                        span: def.span,
                        kind: StmtKind::Def(Box::new(def)),
                    }]);
                    return Ok(StmtKind::Directive {
                        name,
                        args,
                        kwargs,
                        body,
                    });
                }
                Tok::Ident(w) if w == "except" => {
                    self.bump();
                    let mut items = Vec::new();
                    loop {
                        items.push(self.expr()?);
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    let span = items.first().map(|e| e.span).unwrap_or_else(Span::dummy);
                    kwargs.push((
                        "except".to_string(),
                        Expr {
                            span,
                            kind: ExprKind::Tuple(items),
                        },
                    ));
                }
                Tok::Ident(w) if w == "where" => {
                    self.bump();
                    let e = self.expr()?;
                    kwargs.push(("where".to_string(), e));
                }
                Tok::Kw(Kw::From) => {
                    // `baseline from calibration_set` (monitor sources).
                    self.bump();
                    let e = self.expr()?;
                    kwargs.push(("from".to_string(), e));
                }
                Tok::Kw(Kw::As) => {
                    // `source ... as <alias>` — sub-namespace the overlay under <alias>.
                    self.bump();
                    let alias = self.ident("source alias")?;
                    let span = self.prev_span();
                    kwargs.push((
                        "as".to_string(),
                        Expr {
                            span,
                            kind: ExprKind::Name(alias),
                        },
                    ));
                }
                Tok::Ident(w) if w == "on" && matches!(self.peek_at(1), Tok::Ident(_)) => {
                    // `transition a -> b on integrate(book: Book, ...)` —
                    // a call *signature*, parsed with typed params.
                    self.bump();
                    let sig_span = self.span();
                    let path = self.qualified("signature name")?;
                    if self.at(&Tok::LParen) {
                        self.bump();
                        on_params = Some((sig_span, self.params()?));
                    }
                    kwargs.push((
                        "on".to_string(),
                        Expr {
                            span: sig_span,
                            kind: ExprKind::Name(path.join(".")),
                        },
                    ));
                }
                Tok::Arrow => {
                    self.bump();
                    let e = self.expr()?;
                    kwargs.push(("->".to_string(), e));
                }
                Tok::Assign => {
                    self.bump();
                    let e = self.expr()?;
                    kwargs.push(("=".to_string(), e));
                }
                Tok::Bang => {
                    self.bump();
                    // An inline row on a directive (`handle event !{fs.write("out/**")}:`)
                    // is carried whole as one `!` kwarg: a list whose items are
                    // the entries — `path` or `path(args)` — so `!{}` (pure)
                    // and scoped entries survive. `!{*}` is the one-item list
                    // `[*]`. The subscriber `handle` is the only reader; the
                    // clause validator rejects the row anywhere else.
                    let row_span = self.span();
                    let items = match self.effect_row()? {
                        // `effect_row` yields only the two written forms; the
                        // `!` above is what proves a row was written.
                        EffectRow::Inferred => Vec::new(),
                        EffectRow::Declared(row) => row
                            .into_iter()
                            .map(|eff| {
                                let path = Expr {
                                    span: eff.span,
                                    kind: ExprKind::Name(eff.path.join(".")),
                                };
                                if eff.args.is_empty() {
                                    path
                                } else {
                                    Expr {
                                        span: eff.span,
                                        kind: ExprKind::Call {
                                            func: Box::new(path),
                                            args: CallArgs {
                                                args: eff.args,
                                                kwargs: Vec::new(),
                                            },
                                        },
                                    }
                                }
                            })
                            .collect(),
                        EffectRow::Wildcard(span) => vec![Expr {
                            span,
                            kind: ExprKind::Name(WILDCARD_ROW.to_string()),
                        }],
                    };
                    kwargs.push((
                        "!".to_string(),
                        Expr {
                            span: row_span.merge(self.prev_span()),
                            kind: ExprKind::List(items),
                        },
                    ));
                }
                Tok::Ident(_)
                    if name != Directive::Bind && matches!(self.peek_at(1), Tok::Assign) =>
                {
                    let k = self.ident("kwarg name")?;
                    self.bump(); // '='
                    let v = self.expr()?;
                    kwargs.push((k, v));
                }
                _ => {
                    args.push(self.expr()?);
                }
            }
        }
        if body.is_none() {
            self.expect_newline()?;
        }
        if let Some((span, params)) = on_params {
            let Some(body) = body.as_mut() else {
                return Err(
                    self.err("an `on` signature with parameters requires a transition body")
                );
            };
            body.insert(
                0,
                Stmt {
                    span,
                    kind: StmtKind::Def(Box::new(FnDef {
                        span,
                        decorators: Vec::new(),
                        pub_: false,
                        simulate: false,
                        stream: false,
                        mut_: false,
                        name: "__head".to_string(),
                        type_params: Vec::new(),
                        params,
                        ret: None,
                        effects: EffectRow::Inferred,
                        by: None,
                        from: None,
                        body: Vec::new(),
                        sig_only: true,
                    })),
                },
            );
        }
        Ok(StmtKind::Directive {
            name,
            args,
            kwargs,
            body,
        })
    }

    /// `name: Type [= expr] [sem "..."] [where e] [coerce by path]` — field
    /// declaration or annotated assignment, disambiguated by the extras.
    fn annotated_binding_or_field(&mut self) -> Result<StmtKind, ParseError> {
        let start = self.span();
        let name = self.ident("name")?;
        self.expect_tok(&Tok::Colon, "':'")?;
        // Nested config block: `paths:` NEWLINE INDENT fields DEDENT.
        if matches!(self.peek(), Tok::Newline) {
            let body = self.block()?;
            return Ok(StmtKind::Directive {
                name: Directive::from_str(&name),
                args: Vec::new(),
                kwargs: Vec::new(),
                body: Some(body),
            });
        }
        let ty = self.type_()?;
        if self.aug_op().is_some() {
            return Err(self.err(
                "augmented assignment cannot carry a type annotation; the target is an existing binding — write `x += …` (annotate where the binding is declared)",
            ));
        }
        // Protocol transition: `name: Type -> State | State`.
        if self.eat(&Tok::Arrow) {
            let mut states = vec![self.ident("state name")?];
            while self.eat(&Tok::Pipe) {
                states.push(self.ident("state name")?);
            }
            self.expect_newline()?;
            let kwargs = states
                .into_iter()
                .map(|s| {
                    (
                        "to".to_string(),
                        Expr {
                            span: start,
                            kind: ExprKind::Name(s),
                        },
                    )
                })
                .collect();
            return Ok(StmtKind::Directive {
                name: Directive::Transition,
                args: vec![Expr {
                    span: start,
                    kind: ExprKind::Name(name),
                }],
                kwargs,
                body: None,
            });
        }
        let default = if self.eat(&Tok::Assign) {
            Some(self.expr()?)
        } else {
            None
        };
        let sem = if self.at_ident("sem") {
            self.bump();
            match self.bump() {
                Tok::Str(s) => Some(s),
                _ => return Err(self.err("expected string after 'sem'")),
            }
        } else {
            None
        };
        let where_ = if self.at_ident("where") {
            self.bump();
            Some(self.expr()?)
        } else {
            None
        };
        let coerce_by = if self.at_ident("coerce") {
            self.bump();
            if !self.eat_ident("by") {
                return Err(self.err("expected 'by' after 'coerce'"));
            }
            Some(self.qualified("normalizer path")?)
        } else {
            None
        };
        let named = if self.at_ident("named") {
            self.bump();
            match self.bump() {
                Tok::Str(s) => Some(s),
                _ => return Err(self.err("expected string after 'named'")),
            }
        } else {
            None
        };
        // Collector channel tail (`mode series retention ring(1_000)`, §5.16),
        // parsed into its typed vocabulary; unknown or unimplemented modes and
        // retentions are parse errors rather than silently becoming `series`.
        let collect = self.collector_tail()?;
        self.expect_newline()?;
        let span = start.merge(self.prev_span());
        let field_only = self.in_struct_body
            || sem.is_some()
            || where_.is_some()
            || coerce_by.is_some()
            || collect.is_some();
        match default {
            Some(value) if !field_only => Ok(StmtKind::Assign {
                mut_: false,
                target: AssignTarget::Name(name),
                ty: Some(ty),
                value,
            }),
            default => Ok(StmtKind::Field(FieldDecl {
                span,
                name,
                ty,
                sem,
                where_,
                coerce_by,
                default,
                named,
                collect,
            })),
        }
    }

    /// `[mode <word>] [retention <kind>(<N>)]` after a field declaration.
    fn collector_tail(&mut self) -> Result<Option<CollectorSpec>, ParseError> {
        let mut spec = CollectorSpec {
            mode: None,
            retention: None,
        };
        loop {
            if self.at_ident("mode") {
                if spec.mode.is_some() {
                    return Err(self.err("a collector field declares `mode` once"));
                }
                self.bump();
                let span = self.span();
                let word = self.ident("collector mode")?;
                spec.mode = Some(
                    CollectorMode::parse(&word).map_err(|message| ParseError { message, span })?,
                );
            } else if self.at_ident("retention") {
                if spec.retention.is_some() {
                    return Err(self.err("a collector field declares `retention` once"));
                }
                self.bump();
                let span = self.span();
                let kind = self.ident("retention kind")?;
                if kind == "sample" {
                    return Err(ParseError {
                        message: Retention::parse("sample", 1).unwrap_err(),
                        span,
                    });
                }
                self.expect_tok(&Tok::LParen, "'(' after the retention kind")?;
                let cap = match self.bump() {
                    Tok::Int(n) if n >= 0 => n as u64,
                    _ => {
                        return Err(ParseError {
                            message: format!(
                                "`retention {kind}(N)` takes a positive integer literal"
                            ),
                            span,
                        })
                    }
                };
                self.expect_tok(&Tok::RParen, "')' closing the retention bound")?;
                spec.retention = Some(
                    Retention::parse(&kind, cap).map_err(|message| ParseError { message, span })?,
                );
            } else {
                break;
            }
        }
        Ok((spec.mode.is_some() || spec.retention.is_some()).then_some(spec))
    }

    /// Policy-group effect items may carry `except`/`where` tails:
    /// `net.connect except "a:443", "b:443"` — capture as a directive.
    fn effect_item_tail(&mut self, items: Vec<Expr>) -> Result<StmtKind, ParseError> {
        let mut kwargs = Vec::new();
        loop {
            if self.eat_ident("except") {
                let mut ex = Vec::new();
                loop {
                    ex.push(self.expr()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                let span = ex.first().map(|x| x.span).unwrap_or_else(Span::dummy);
                kwargs.push((
                    "except".to_string(),
                    Expr {
                        span,
                        kind: ExprKind::Tuple(ex),
                    },
                ));
            } else if self.eat_ident("where") {
                let e = self.expr()?;
                kwargs.push(("where".to_string(), e));
            } else {
                break;
            }
        }
        self.expect_newline()?;
        Ok(StmtKind::Directive {
            name: Directive::EffectItem,
            args: items,
            kwargs,
            body: None,
        })
    }

    /// After parsing a leading expression: assignment or expression stmt.
    fn finish_expr_stmt(&mut self, e: Expr) -> Result<StmtKind, ParseError> {
        if let Some(op) = self.aug_op() {
            return self.aug_assign(e, op);
        }
        if self.eat(&Tok::Assign) {
            let value = self.expr()?;
            self.expect_newline()?;
            let target = match &e.kind {
                ExprKind::Name(n) if n == "_" => {
                    AssignTarget::Pattern(self.assignment_pattern(&e)?)
                }
                ExprKind::Name(n) => AssignTarget::Name(n.clone()),
                ExprKind::Tuple(_) | ExprKind::Call { .. } => {
                    AssignTarget::Pattern(self.assignment_pattern(&e)?)
                }
                // A slice target (`xs[a:b] = [...]`) splices the receiver in
                // place, so it is an in-place mutation of an evaluated object
                // exactly like attribute and index assignment (§3.1).
                ExprKind::Attr { .. } | ExprKind::Index { .. } | ExprKind::Slice { .. } => {
                    AssignTarget::Expr(e.clone())
                }
                _ => {
                    return Err(ParseError {
                        message: "invalid assignment target; expected a name, destructure, attribute, index, or slice".into(),
                        span: e.span,
                    });
                }
            };
            return Ok(StmtKind::Assign {
                mut_: false,
                target,
                ty: None,
                value,
            });
        }
        // Comma continuation: tuple destructuring assignment (`a, b = e`)
        // or a bare expression list (effect lists in policy group bodies).
        if self.at(&Tok::Comma) {
            let first_span = e.span;
            let mut last_span = e.span;
            let mut items = vec![e];
            while self.eat(&Tok::Comma) {
                if matches!(self.peek(), Tok::Newline | Tok::Eof | Tok::Dedent) {
                    break;
                }
                let item = self.expr()?;
                last_span = item.span;
                items.push(item);
            }
            if self.aug_op().is_some() {
                return Err(self.err(
                    "augmented assignment cannot target a destructuring pattern; expected a name, attribute, index, or slice",
                ));
            }
            if self.eat(&Tok::Assign) {
                let patterns = items
                    .iter()
                    .map(|item| self.assignment_pattern(item))
                    .collect::<Result<Vec<_>, _>>()?;
                let value = self.expr()?;
                self.expect_newline()?;
                return Ok(StmtKind::Assign {
                    mut_: false,
                    target: AssignTarget::Pattern(Pattern {
                        span: first_span.merge(last_span),
                        kind: PatternKind::Tuple(patterns),
                    }),
                    ty: None,
                    value,
                });
            }
            if self.at_ident("except") || self.at_ident("where") {
                return self.effect_item_tail(items);
            }
            self.expect_newline()?;
            let span = first_span.merge(last_span);
            return Ok(StmtKind::Expr(Expr {
                span,
                kind: ExprKind::Tuple(items),
            }));
        }
        if self.at_ident("except") || self.at_ident("where") {
            return self.effect_item_tail(vec![e]);
        }
        self.expect_newline()?;
        Ok(StmtKind::Expr(e))
    }

    /// The binary operator of the augmented-assignment token at the cursor.
    fn aug_op(&self) -> Option<BinOp> {
        Self::aug_op_of(self.peek())
    }

    /// The binary operator an augmented-assignment token stands for.
    fn aug_op_of(tok: &Tok) -> Option<BinOp> {
        Some(match tok {
            Tok::PlusAssign => BinOp::Add,
            Tok::MinusAssign => BinOp::Sub,
            Tok::StarAssign => BinOp::Mul,
            Tok::SlashAssign => BinOp::Div,
            Tok::SlashSlashAssign => BinOp::FloorDiv,
            Tok::PercentAssign => BinOp::Mod,
            _ => return None,
        })
    }

    /// `target op= value` (LANGUAGE §3.8) desugars here to the plain
    /// assignment `target = target op value`, so binding, mutability, and
    /// mutable-struct rules are exactly those of `=`. The target expression
    /// is evaluated twice (an index target re-evaluates its index).
    fn aug_assign(&mut self, target: Expr, op: BinOp) -> Result<StmtKind, ParseError> {
        let assign_target = match &target.kind {
            ExprKind::Name(n) if n != "_" => AssignTarget::Name(n.clone()),
            ExprKind::Attr { .. } | ExprKind::Index { .. } | ExprKind::Slice { .. } => {
                AssignTarget::Expr(target.clone())
            }
            ExprKind::Tuple(_) | ExprKind::Call { .. } | ExprKind::Name(_) => {
                return Err(ParseError {
                    message: "augmented assignment cannot target a destructuring pattern; expected a name, attribute, index, or slice".into(),
                    span: target.span,
                });
            }
            _ => {
                return Err(ParseError {
                    message: "invalid augmented-assignment target; expected a name, attribute, index, or slice".into(),
                    span: target.span,
                });
            }
        };
        self.bump(); // the `op=` token
        let rhs = self.expr()?;
        self.expect_newline()?;
        let span = target.span.merge(rhs.span);
        Ok(StmtKind::Assign {
            mut_: false,
            target: assign_target,
            ty: None,
            value: Expr {
                span,
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(target),
                    right: Box::new(rhs),
                },
            },
        })
    }

    fn assignment_pattern(&self, expression: &Expr) -> Result<Pattern, ParseError> {
        let kind = match &expression.kind {
            ExprKind::Name(name) if name == "_" => PatternKind::Wildcard,
            ExprKind::Name(name) => PatternKind::Bind(name.clone()),
            ExprKind::Lit(literal) => PatternKind::Literal(literal.clone()),
            ExprKind::Tuple(items) => PatternKind::Tuple(
                items
                    .iter()
                    .map(|item| self.assignment_pattern(item))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            ExprKind::Attr { .. } => PatternKind::Ctor {
                path: Self::assignment_pattern_path(expression)
                    .ok_or_else(|| self.err("invalid destructuring constructor"))?,
                args: Vec::new(),
                fields: Vec::new(),
            },
            ExprKind::Call { func, args } => PatternKind::Ctor {
                path: Self::assignment_pattern_path(func)
                    .ok_or_else(|| self.err("invalid destructuring constructor"))?,
                args: args
                    .args
                    .iter()
                    .map(|item| self.assignment_pattern(item))
                    .collect::<Result<Vec<_>, _>>()?,
                fields: args
                    .kwargs
                    .iter()
                    .map(|(name, item)| {
                        self.assignment_pattern(item)
                            .map(|pattern| (name.clone(), pattern))
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            },
            _ => return Err(self.err("invalid destructuring target")),
        };
        Ok(Pattern {
            span: expression.span,
            kind,
        })
    }

    fn assignment_pattern_path(expression: &Expr) -> Option<Vec<String>> {
        match &expression.kind {
            ExprKind::Name(name) => Some(vec![name.clone()]),
            ExprKind::Attr { obj, name } => {
                let mut path = Self::assignment_pattern_path(obj)?;
                path.push(name.clone());
                Some(path)
            }
            _ => None,
        }
    }

    fn for_pattern(&mut self) -> Result<Pattern, ParseError> {
        self.for_pattern_pub()
    }
}
