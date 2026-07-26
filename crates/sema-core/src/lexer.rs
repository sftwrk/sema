//! Indentation-aware lexer: Python-style INDENT/DEDENT with implicit line
//! joining inside brackets, `#` comments, f-/sql-string prefixes, `_` numeric
//! separators, and the full Sema operator set.

use unicode_ident::{is_xid_continue, is_xid_start};

use crate::span::Span;
use crate::token::{Kw, Tok, Token};

const MAX_SOURCE_BYTES: usize = 8 * 1024 * 1024;
const MAX_TOKENS: usize = 250_000;
pub const MAX_INTEGER_DECIMAL_DIGITS: usize = 4_300;

#[derive(Debug, Clone)]
pub struct LexError {
    pub message: String,
    pub span: Span,
}

pub fn lex(src: &str) -> Result<Vec<Token>, LexError> {
    if src.len() > MAX_SOURCE_BYTES {
        return Err(LexError {
            message: format!("source exceeds the {MAX_SOURCE_BYTES}-byte lexer limit"),
            span: Span::new(0, 0),
        });
    }
    Lexer::new(src).run()
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    indents: Vec<u32>,
    bracket_depth: u32,
    at_line_start: bool,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Lexer {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            tokens: Vec::new(),
            indents: vec![0],
            bracket_depth: 0,
            at_line_start: true,
        }
    }

    fn err(&self, message: impl Into<String>, start: usize) -> LexError {
        LexError {
            message: message.into(),
            span: Span::new(start as u32, self.pos as u32),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek2(&self) -> Option<u8> {
        self.bytes.get(self.pos + 1).copied()
    }

    fn peek3(&self) -> Option<u8> {
        self.bytes.get(self.pos + 2).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn push(&mut self, tok: Tok, start: usize) {
        self.tokens.push(Token {
            tok,
            span: Span::new(start as u32, self.pos as u32),
        });
    }

    fn run(mut self) -> Result<Vec<Token>, LexError> {
        loop {
            if self.at_line_start && self.bracket_depth == 0 {
                if !self.handle_line_start()? {
                    break; // EOF
                }
            }
            match self.peek() {
                None => break,
                Some(b) => self.lex_one(b)?,
            }
            self.ensure_token_limit()?;
        }
        // Close the final logical line and any open indentation.
        if self
            .tokens
            .last()
            .map(|t| !matches!(t.tok, Tok::Newline))
            .unwrap_or(false)
        {
            let p = self.pos;
            self.push(Tok::Newline, p);
        }
        while self.indents.len() > 1 {
            self.indents.pop();
            let p = self.pos;
            self.push(Tok::Dedent, p);
            self.ensure_token_limit()?;
        }
        let p = self.pos;
        self.push(Tok::Eof, p);
        self.ensure_token_limit()?;
        Ok(self.tokens)
    }

    fn ensure_token_limit(&self) -> Result<(), LexError> {
        if self.tokens.len() > MAX_TOKENS {
            return Err(self.err(
                format!("source exceeds the {MAX_TOKENS}-token lexer limit"),
                self.pos,
            ));
        }
        Ok(())
    }

    /// Measures indentation at a fresh logical line, emitting INDENT/DEDENT.
    /// Skips blank and comment-only lines entirely. Returns false at EOF.
    fn handle_line_start(&mut self) -> Result<bool, LexError> {
        loop {
            let line_pos = self.pos;
            let mut width: u32 = 0;
            loop {
                match self.peek() {
                    Some(b' ') => {
                        width += 1;
                        self.pos += 1;
                    }
                    Some(b'\t') => {
                        return Err(
                            self.err("tab indentation is not allowed; use spaces", self.pos)
                        );
                    }
                    _ => break,
                }
            }
            match self.peek() {
                None => return Ok(false),
                Some(b'\n') => {
                    self.pos += 1; // blank line
                    continue;
                }
                Some(b'\r') => {
                    self.pos += 1;
                    continue;
                }
                Some(b'#') => {
                    self.skip_comment();
                    continue;
                }
                Some(_) => {
                    // Foreign block capture: a line reading `begin <lang>`
                    // swallows raw text until the matching `end <lang>` line.
                    // Only legal inside bridge bodies; the parser enforces
                    // placement — the lexer only performs the raw capture.
                    if let Some(lang) = self.match_begin_line() {
                        self.lex_foreign_block(line_pos, width, &lang)?;
                        continue;
                    }
                    let current = *self.indents.last().unwrap();
                    if width > current {
                        self.indents.push(width);
                        self.push(Tok::Indent, line_pos);
                    } else if width < current {
                        while width < *self.indents.last().unwrap() {
                            self.indents.pop();
                            self.push(Tok::Dedent, line_pos);
                        }
                        if width != *self.indents.last().unwrap() {
                            return Err(self.err(
                                "dedent does not match any outer indentation level",
                                line_pos,
                            ));
                        }
                    }
                    self.at_line_start = false;
                    return Ok(true);
                }
            }
        }
    }

    /// If the current line (pos is at its first non-space byte) is exactly
    /// `begin <ident>`, returns the language ident without consuming input.
    fn match_begin_line(&mut self) -> Option<String> {
        let rest = &self.src[self.pos..];
        let line_end = rest.find('\n').unwrap_or(rest.len());
        let line = rest[..line_end].trim_end();
        let stripped = line.strip_prefix("begin ")?;
        let lang = stripped.trim();
        if !lang.is_empty() && lang.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            Some(lang.to_string())
        } else {
            None
        }
    }

    /// Captures everything until the `end <lang>` line at matching-or-less
    /// indentation, emitting one ForeignText token flanked by Newlines. The
    /// captured body keeps its own indentation verbatim.
    fn lex_foreign_block(
        &mut self,
        line_pos: usize,
        width: u32,
        lang: &str,
    ) -> Result<(), LexError> {
        // Emit indentation bookkeeping for the `begin` line itself.
        let current = *self.indents.last().unwrap();
        if width > current {
            self.indents.push(width);
            self.push(Tok::Indent, line_pos);
        } else if width < current {
            while width < *self.indents.last().unwrap() {
                self.indents.pop();
                self.push(Tok::Dedent, line_pos);
            }
            if width != *self.indents.last().unwrap() {
                return Err(self.err(
                    "dedent does not match any outer indentation level",
                    line_pos,
                ));
            }
        }
        // Skip past the `begin <lang>` line.
        let rest = &self.src[self.pos..];
        let nl = rest
            .find('\n')
            .map(|i| self.pos + i + 1)
            .unwrap_or(self.src.len());
        self.pos = nl;
        let body_start = self.pos;
        let end_marker = format!("end {lang}");
        loop {
            if self.pos >= self.src.len() {
                return Err(self.err(
                    format!("unterminated foreign block: missing 'end {lang}'"),
                    line_pos,
                ));
            }
            let rest = &self.src[self.pos..];
            let line_end = rest.find('\n').unwrap_or(rest.len());
            let line = rest[..line_end].trim();
            if line == end_marker {
                let body = self.src[body_start..self.pos].to_string();
                self.push(Tok::ForeignText(lang.to_string(), body), body_start);
                self.pos += line_end;
                if self.peek() == Some(b'\n') {
                    self.pos += 1;
                }
                let p = self.pos;
                self.push(Tok::Newline, p);
                self.at_line_start = true;
                return Ok(());
            }
            self.pos += line_end;
            if self.peek() == Some(b'\n') {
                self.pos += 1;
            }
        }
    }

    fn skip_comment(&mut self) {
        while let Some(b) = self.peek() {
            if b == b'\n' {
                break;
            }
            self.pos += 1;
        }
    }

    fn lex_one(&mut self, b: u8) -> Result<(), LexError> {
        let start = self.pos;
        match b {
            b' ' => {
                self.pos += 1;
            }
            b'\r' => {
                self.pos += 1;
            }
            b'\n' => {
                self.pos += 1;
                if self.bracket_depth == 0 {
                    self.push(Tok::Newline, start);
                    self.at_line_start = true;
                }
            }
            b'#' => self.skip_comment(),
            b'"' | b'\'' => {
                let s = self.lex_string(start, b, false)?;
                self.push(Tok::Str(s), start);
            }
            b'0'..=b'9' => self.lex_number(start)?,
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => self.lex_word(start)?,
            _ if b >= 0x80 => {
                // Unicode XID identifiers coexist with the mathematical
                // symbol tokens below. Byte spans remain UTF-8 offsets.
                let ch = self.src[self.pos..]
                    .chars()
                    .next()
                    .ok_or_else(|| self.err("invalid UTF-8", start))?;
                if is_xid_start(ch) && !matches!(ch, 'Σ' | 'Π' | 'Δ') {
                    self.lex_word(start)?;
                    return Ok(());
                }
                self.pos += ch.len_utf8();
                let tok = match ch {
                    '＋' => Tok::Plus,
                    '÷' => Tok::Slash,
                    '≤' => Tok::LtEq,
                    '≥' => Tok::GtEq,
                    '≠' => Tok::NotEq,
                    '∑' => Tok::Math('Σ'),
                    '∏' => Tok::Math('Π'),
                    // `⟹`/`⟺` (LaTeX \Longrightarrow / \Longleftrightarrow) are
                    // the long-arrow spellings of implication and equivalence.
                    // Normalized here so every downstream match sees one form.
                    '⟹' => Tok::Math('⇒'),
                    '⟺' => Tok::Math('⇔'),
                    '∀' | '∃' | 'Σ' | 'Π' | '∫' | '∮' | '⋃' | '⋂' | '∇' | '∂' | 'Δ' | '√' | '∛'
                    | '∈' | '∉' | '⊆' | '⊂' | '⊇' | '∪' | '∩' | '∖' | '△' | '∧' | '∨' | '¬'
                    | '⊕' | '⇒' | '⇔' | '⟨' | '⟩' | '‖' | '⊗' | '⊙' | '∘' | '×' | '∞' => {
                        Tok::Math(ch)
                    }
                    _ => {
                        return Err(self.err(
                            format!("unexpected character '{ch}' outside a string"),
                            start,
                        ));
                    }
                };
                self.push(tok, start);
            }
            _ => self.lex_punct(start, b)?,
        }
        Ok(())
    }

    fn lex_word(&mut self, start: usize) -> Result<(), LexError> {
        while self.pos < self.src.len() {
            let ch = self.src[self.pos..]
                .chars()
                .next()
                .expect("position remains on a UTF-8 boundary");
            let accepted = if self.pos == start {
                ch == '_' || is_xid_start(ch)
            } else {
                ch == '_' || is_xid_continue(ch)
            };
            if !accepted {
                break;
            }
            self.pos += ch.len_utf8();
        }
        let word = &self.src[start..self.pos];
        // String-prefix forms bind only when the quote is immediately adjacent
        // (either quote character): f/sql/re plus raw r and the rf/fr combos.
        if let Some(quote @ (b'"' | b'\'')) = self.peek() {
            match word {
                "f" => {
                    let s = self.lex_string(start, quote, false)?;
                    self.push(Tok::FStr(s, false), start);
                    return Ok(());
                }
                // Raw f-string (Python `rf`/`fr`): backslashes stay literal;
                // `{expr}` interpolation still applies and `{{`/`}}` spell
                // literal braces.
                "rf" | "fr" => {
                    let s = self.lex_string(start, quote, true)?;
                    self.push(Tok::FStr(s, true), start);
                    return Ok(());
                }
                // Raw string (Python `r"..."`): no escape processing; a
                // backslash before the delimiter keeps both characters.
                "r" => {
                    let s = self.lex_string(start, quote, true)?;
                    self.push(Tok::Str(s), start);
                    return Ok(());
                }
                "sql" => {
                    let s = self.lex_string(start, quote, false)?;
                    self.push(Tok::SqlStr(s), start);
                    return Ok(());
                }
                // Regex literals are raw (Python's `r"\d+"` habit built in):
                // the pattern text reaches the regex engine untouched.
                "re" => {
                    let s = self.lex_string(start, quote, true)?;
                    self.push(Tok::ReStr(s), start);
                    return Ok(());
                }
                _ => {}
            }
        }
        match Kw::from_str(word) {
            Some(kw) => self.push(Tok::Kw(kw), start),
            None => self.push(Tok::Ident(word.to_string()), start),
        }
        Ok(())
    }

    /// Lexes a string body starting at the opening quote (`"` or `'`;
    /// self.pos points at it). Non-raw bodies resolve escapes (see the match
    /// below — a Python-oriented set; unknown escapes are loud errors, never
    /// silently kept); raw bodies keep every byte, with a backslash escaping
    /// only the delimiter for termination purposes (both characters kept,
    /// Python's raw-string rule). `{`/`}` are left untouched for f-string
    /// interpolation splitting in the parser. Triple-quoted bodies
    /// (`"""…"""`/`'''…'''`) are raw and may span lines.
    fn lex_string(&mut self, err_start: usize, quote: u8, raw: bool) -> Result<String, LexError> {
        debug_assert_eq!(self.peek(), Some(quote));
        if self.peek2() == Some(quote) && self.peek3() == Some(quote) {
            return self.lex_triple_string(err_start, quote);
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            match self.bump() {
                None => return Err(self.err("unterminated string literal", err_start)),
                Some(b) if b == quote => break,
                Some(b'\n') => {
                    return Err(self.err("newline inside string literal", err_start));
                }
                Some(b'\\') if raw => {
                    // Raw: the backslash is literal; it additionally keeps a
                    // following delimiter from terminating the string.
                    out.push('\\');
                    if self.peek() == Some(quote) {
                        out.push(quote as char);
                        self.pos += 1;
                    }
                }
                Some(b'\\') => match self.bump() {
                    Some(b'n') => out.push('\n'),
                    Some(b't') => out.push('\t'),
                    Some(b'r') => out.push('\r'),
                    Some(b'\\') => out.push('\\'),
                    Some(b'"') => out.push('"'),
                    Some(b'\'') => out.push('\''),
                    Some(b'0') => out.push('\0'),
                    Some(b'a') => out.push('\x07'),
                    Some(b'b') => out.push('\x08'),
                    Some(b'f') => out.push('\x0C'),
                    Some(b'v') => out.push('\x0B'),
                    Some(b'x') => out.push(self.hex_escape(2, err_start)?),
                    Some(b'u') => out.push(self.hex_escape(4, err_start)?),
                    Some(b'U') => out.push(self.hex_escape(8, err_start)?),
                    // Escaped physical newline: line continuation — the
                    // string keeps flowing on the next source line with
                    // nothing inserted (Python's `\<newline>`).
                    Some(b'\n') => {}
                    Some(b'\r') => {
                        if self.peek() == Some(b'\n') {
                            self.pos += 1;
                        }
                    }
                    Some(b'{') => out.push_str("\\{"), // literal brace in f-strings
                    Some(b'}') => out.push_str("\\}"),
                    Some(c) => {
                        return Err(self.err(
                            format!("unknown escape sequence '\\{}'", c as char),
                            err_start,
                        ))
                    }
                    None => return Err(self.err("unterminated string literal", err_start)),
                },
                Some(c) if c < 0x80 => out.push(c as char),
                Some(c) => {
                    // Re-decode the UTF-8 sequence starting at c.
                    let seq_start = self.pos - 1;
                    let width = utf8_width(c);
                    let end = seq_start + width;
                    if end > self.bytes.len() {
                        return Err(self.err("invalid UTF-8 in string literal", err_start));
                    }
                    match std::str::from_utf8(&self.bytes[seq_start..end]) {
                        Ok(s) => {
                            out.push_str(s);
                            self.pos = end;
                        }
                        Err(_) => {
                            return Err(self.err("invalid UTF-8 in string literal", err_start))
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// `\xHH` / `\uXXXX` / `\UXXXXXXXX`: exactly `count` hex digits naming a
    /// Unicode scalar value; anything else is a loud error.
    fn hex_escape(&mut self, count: usize, err_start: usize) -> Result<char, LexError> {
        let mut value: u32 = 0;
        for _ in 0..count {
            let digit = match self.bump() {
                None => return Err(self.err("unterminated string literal", err_start)),
                Some(b) => match (b as char).to_digit(16) {
                    Some(d) if b.is_ascii_hexdigit() => d,
                    _ => {
                        return Err(self.err(
                            format!("escape sequence expects exactly {count} hex digits"),
                            err_start,
                        ))
                    }
                },
            };
            value = value * 16 + digit;
        }
        char::from_u32(value).ok_or_else(|| {
            self.err(
                format!("escape sequence names invalid Unicode scalar U+{value:04X}"),
                err_start,
            )
        })
    }

    /// Raw multi-line body between `"""`/`'''` fences; no escape processing.
    fn lex_triple_string(&mut self, err_start: usize, quote: u8) -> Result<String, LexError> {
        self.pos += 3;
        let body_start = self.pos;
        loop {
            match self.peek() {
                None => return Err(self.err("unterminated triple-quoted string", err_start)),
                Some(b)
                    if b == quote && self.peek2() == Some(quote) && self.peek3() == Some(quote) =>
                {
                    let body = self.src[body_start..self.pos].to_string();
                    self.pos += 3;
                    return Ok(body);
                }
                Some(_) => {
                    self.pos += 1;
                }
            }
        }
    }

    fn lex_number(&mut self, start: usize) -> Result<(), LexError> {
        let mut is_float = false;
        while let Some(b) = self.peek() {
            match b {
                b'0'..=b'9' | b'_' => {
                    self.pos += 1;
                }
                b'.' => {
                    // A dot is part of the number only if a digit follows
                    // (so `x[0].id` and `1..2` stay method/range syntax).
                    if !is_float && self.peek2().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                        is_float = true;
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                b'e' | b'E' => {
                    let next = self.peek2();
                    let after = self.peek3();
                    let exp_ok = match next {
                        Some(d) if d.is_ascii_digit() => true,
                        Some(b'+') | Some(b'-') => {
                            after.map(|c| c.is_ascii_digit()).unwrap_or(false)
                        }
                        _ => false,
                    };
                    if exp_ok {
                        is_float = true;
                        self.pos += 2;
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        let raw: String = self.src[start..self.pos].replace('_', "");
        if is_float {
            let v: f64 = raw
                .parse()
                .map_err(|_| self.err(format!("invalid float literal '{raw}'"), start))?;
            self.push(Tok::Float(v, raw), start);
        } else {
            if raw.len() > MAX_INTEGER_DECIMAL_DIGITS {
                return Err(self.err(
                    format!(
                        "integer literal exceeds the {MAX_INTEGER_DECIMAL_DIGITS}-digit exact-integer limit"
                    ),
                    start,
                ));
            }
            match raw.parse::<i64>() {
                Ok(value) => self.push(Tok::Int(value), start),
                Err(_) => self.push(Tok::BigInt(raw), start),
            }
        }
        Ok(())
    }

    fn lex_punct(&mut self, start: usize, b: u8) -> Result<(), LexError> {
        let two = self.peek2();
        let tok = match (b, two) {
            (b'|', Some(b'>')) => {
                self.pos += 2;
                Tok::TapPipe
            }
            (b'~', Some(b'<')) if self.peek3() == Some(b'=') => {
                self.pos += 3;
                Tok::SemLe
            }
            (b'~', Some(b'>')) if self.peek3() == Some(b'=') => {
                self.pos += 3;
                Tok::SemGe
            }
            (b'~', Some(b'!')) if self.peek3() == Some(b'=') => {
                self.pos += 3;
                Tok::SemNe
            }
            (b'~', Some(b'=')) => {
                self.pos += 2;
                Tok::SimEq
            }
            (b'~', Some(b'<')) => {
                self.pos += 2;
                Tok::SemLt
            }
            (b'~', Some(b'>')) => {
                self.pos += 2;
                Tok::SemGt
            }
            (b'~', Some(b'+')) => {
                self.pos += 2;
                Tok::SemAdd
            }
            (b'~', Some(b'-')) => {
                self.pos += 2;
                Tok::SemSub
            }
            (b'=', Some(b'=')) => {
                self.pos += 2;
                Tok::Eq
            }
            (b'=', Some(b'>')) => {
                self.pos += 2;
                Tok::FatArrow
            }
            (b'!', Some(b'=')) => {
                self.pos += 2;
                Tok::NotEq
            }
            (b'<', Some(b'=')) => {
                self.pos += 2;
                Tok::LtEq
            }
            (b'>', Some(b'=')) => {
                self.pos += 2;
                Tok::GtEq
            }
            (b'<', Some(b'<')) => {
                self.pos += 2;
                Tok::Shl
            }
            (b'>', Some(b'>')) => {
                self.pos += 2;
                Tok::Shr
            }
            (b'*', Some(b'*')) => {
                self.pos += 2;
                Tok::StarStar
            }
            (b'/', Some(b'/')) => {
                self.pos += 2;
                Tok::SlashSlash
            }
            (b'-', Some(b'>')) => {
                self.pos += 2;
                Tok::Arrow
            }
            (b'.', Some(b'.')) if self.peek3() == Some(b'.') => {
                self.pos += 3;
                Tok::Ellipsis
            }
            _ => {
                self.pos += 1;
                match b {
                    b'(' => {
                        self.bracket_depth += 1;
                        Tok::LParen
                    }
                    b')' => {
                        self.bracket_depth = self.bracket_depth.saturating_sub(1);
                        Tok::RParen
                    }
                    b'[' => {
                        self.bracket_depth += 1;
                        Tok::LBracket
                    }
                    b']' => {
                        self.bracket_depth = self.bracket_depth.saturating_sub(1);
                        Tok::RBracket
                    }
                    b'{' => {
                        self.bracket_depth += 1;
                        Tok::LBrace
                    }
                    b'}' => {
                        self.bracket_depth = self.bracket_depth.saturating_sub(1);
                        Tok::RBrace
                    }
                    b',' => Tok::Comma,
                    b':' => Tok::Colon,
                    b';' => Tok::Semi,
                    b'.' => Tok::Dot,
                    b'@' => Tok::At,
                    b'=' => Tok::Assign,
                    b'<' => Tok::Lt,
                    b'>' => Tok::Gt,
                    b'+' => Tok::Plus,
                    b'-' => Tok::Minus,
                    b'*' => Tok::Star,
                    b'/' => Tok::Slash,
                    b'%' => Tok::Percent,
                    b'&' => Tok::Amp,
                    b'|' => Tok::Pipe,
                    b'^' => Tok::Caret,
                    b'!' => Tok::Bang,
                    b'?' => Tok::Question,
                    b'~' => Tok::Tilde,
                    _ => {
                        return Err(
                            self.err(format!("unexpected character '{}'", b as char), start)
                        );
                    }
                }
            }
        };
        self.push(tok, start);
        Ok(())
    }
}

fn utf8_width(first: u8) -> usize {
    if first >= 0xF0 {
        4
    } else if first >= 0xE0 {
        3
    } else {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<Tok> {
        lex(src).unwrap().into_iter().map(|t| t.tok).collect()
    }

    #[test]
    fn indentation_basic() {
        let toks = kinds("def f() -> int !{}:\n    return 1\n");
        assert!(toks.contains(&Tok::Indent));
        assert!(toks.contains(&Tok::Dedent));
    }

    #[test]
    fn operators() {
        let toks = kinds("a ~= b |> c => d -> e != f // 2\n");
        assert!(toks.contains(&Tok::SimEq));
        assert!(toks.contains(&Tok::TapPipe));
        assert!(toks.contains(&Tok::FatArrow));
        assert!(toks.contains(&Tok::Arrow));
        assert!(toks.contains(&Tok::NotEq));
        assert!(toks.contains(&Tok::SlashSlash));
    }

    #[test]
    fn numbers_with_separators() {
        let toks = kinds("x = 100_000 + 604800.0\n");
        assert!(toks.contains(&Tok::Int(100_000)));
        assert!(toks.contains(&Tok::Float(604800.0, "604800.0".into())));
    }

    #[test]
    fn integers_promote_without_truncation_and_are_bounded() {
        let toks = kinds("x = 9223372036854775808\n");
        assert!(toks.contains(&Tok::BigInt("9223372036854775808".into())));
        let oversized = format!("x = {}\n", "9".repeat(MAX_INTEGER_DECIMAL_DIGITS + 1));
        assert!(lex(&oversized)
            .unwrap_err()
            .message
            .contains("exact-integer limit"));
    }

    #[test]
    fn fstring_prefix_binds_adjacent_only() {
        let toks = kinds("f\"hi {name}\"\n");
        assert!(matches!(toks[0], Tok::FStr(_, false)));
        let toks = kinds("f (1)\n");
        assert!(matches!(&toks[0], Tok::Ident(i) if i == "f"));
    }

    #[test]
    fn bracket_joining_suppresses_newline() {
        let toks = kinds("g(\n  a,\n  b,\n)\n");
        let newlines = toks.iter().filter(|t| **t == Tok::Newline).count();
        assert_eq!(newlines, 1);
    }

    #[test]
    fn method_call_on_int_index() {
        // `candidates[0].score` — the dot must not fuse into a float.
        let toks = kinds("candidates[0].score\n");
        assert!(toks.contains(&Tok::Int(0)));
        assert!(toks.contains(&Tok::Dot));
    }

    #[test]
    fn source_and_token_limits_fail_loudly() {
        let oversized = "x".repeat(MAX_SOURCE_BYTES + 1);
        assert!(lex(&oversized)
            .unwrap_err()
            .message
            .contains("byte lexer limit"));

        let token_heavy = "x ".repeat(MAX_TOKENS + 1);
        assert!(lex(&token_heavy)
            .unwrap_err()
            .message
            .contains("token lexer limit"));
    }
}
