//! Token model. Sema is soft-keyword-heavy: only words that can never be
//! expression identifiers are hard keywords; everything else lexes as `Ident`
//! and is matched contextually by the parser (LANGUAGE.md §2, §6).

use crate::span::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kw {
    Def,
    If,
    Elif,
    Else,
    While,
    For,
    In,
    Break,
    Continue,
    Return,
    Pass,
    Match,
    Case,
    From,
    Import,
    As,
    And,
    Or,
    Not,
    With,
    Mut,
    Struct,
    Enum,
    Impl,
    True,
    False,
    Yield,
}

impl Kw {
    pub fn from_str(s: &str) -> Option<Kw> {
        Some(match s {
            "def" => Kw::Def,
            "if" => Kw::If,
            "elif" => Kw::Elif,
            "else" => Kw::Else,
            "while" => Kw::While,
            "for" => Kw::For,
            "in" => Kw::In,
            "break" => Kw::Break,
            "continue" => Kw::Continue,
            "return" => Kw::Return,
            "pass" => Kw::Pass,
            "match" => Kw::Match,
            "case" => Kw::Case,
            "from" => Kw::From,
            "import" => Kw::Import,
            "as" => Kw::As,
            "and" => Kw::And,
            "or" => Kw::Or,
            "not" => Kw::Not,
            "with" => Kw::With,
            "mut" => Kw::Mut,
            "struct" => Kw::Struct,
            "enum" => Kw::Enum,
            "impl" => Kw::Impl,
            "true" => Kw::True,
            "false" => Kw::False,
            "yield" => Kw::Yield,
            _ => return None,
        })
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Kw::Def => "def",
            Kw::If => "if",
            Kw::Elif => "elif",
            Kw::Else => "else",
            Kw::While => "while",
            Kw::For => "for",
            Kw::In => "in",
            Kw::Break => "break",
            Kw::Continue => "continue",
            Kw::Return => "return",
            Kw::Pass => "pass",
            Kw::Match => "match",
            Kw::Case => "case",
            Kw::From => "from",
            Kw::Import => "import",
            Kw::As => "as",
            Kw::And => "and",
            Kw::Or => "or",
            Kw::Not => "not",
            Kw::With => "with",
            Kw::Mut => "mut",
            Kw::Struct => "struct",
            Kw::Enum => "enum",
            Kw::Impl => "impl",
            Kw::True => "true",
            Kw::False => "false",
            Kw::Yield => "yield",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    // Layout
    Newline,
    Indent,
    Dedent,
    Eof,

    // Words and literals
    Kw(Kw),
    Ident(String),
    Int(i64),
    /// Decimal integer outside the i64 fast path. Kept as canonical decimal
    /// text until runtime construction so the parser never truncates it.
    BigInt(String),
    /// Float literal value plus its canonical source text (underscores
    /// stripped). Ordinary code consumes the IEEE value; `equation` blocks
    /// consume the text to construct an exact rational (LANGUAGE §5.28), so
    /// the lexer must never be the place where decimal exactness is lost.
    Float(f64, String),
    /// Quantity literal `250ms` / `1.5s`: a numeric literal immediately
    /// followed by a registered literal unit symbol (LANGUAGE §5.55). Carries
    /// the magnitude in that unit and the unit symbol; it means
    /// `Quantity(magnitude, "unit")`.
    Quantity(f64, String),
    Str(String),
    /// f"..." / rf"..." — body with escapes resolved (raw form: untouched)
    /// except `{`/`}` interpolation, which the parser splits and sub-parses.
    /// The flag is true for the raw (`rf`/`fr`) form, where backslashes are
    /// literal and `{{`/`}}` are the only literal-brace spellings.
    FStr(String, bool),
    /// sql"..." — escape-resolved body, parsed as a typed SQL template downstream.
    SqlStr(String),
    /// re"..." — raw regex pattern literal (no escape processing, so `\d+`
    /// reaches the regex engine untouched; match patterns, LANGUAGE §5.13).
    ReStr(String),
    /// Raw foreign source between `begin <lang>` and `end <lang>` lines
    /// inside bridge declarations (INTEROP.md §1.1). Value is (lang, text).
    ForeignText(String, String),

    // Punctuation / operators
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Semi,
    Dot,
    At,
    Assign, // =
    Eq,     // ==
    NotEq,  // !=
    Lt,     // <
    LtEq,   // <=
    Gt,     // >
    GtEq,   // >=
    Plus,
    Minus,
    Star,
    StarStar, // ** (power; also `**kwargs` marker in params)
    Slash,
    SlashSlash, // // (floor division)
    Percent,
    Amp,      // &
    Pipe,     // |
    Caret,    // ^
    Shl,      // <<
    Shr,      // >>
    SimEq,    // ~=
    Tilde,    // ~ (semantic sigil, e.g. `~[ query ]`, `~in`)
    SemLt,    // ~< (semantic ordering)
    SemGt,    // ~>
    SemLe,    // ~<=
    SemGe,    // ~>=
    SemNe,    // ~!=
    SemAdd,   // ~+ (semantic combine)
    SemSub,   // ~- (semantic remove)
    TapPipe,  // |>
    FatArrow, // =>
    Arrow,    // ->
    Bang,     // !
    Question, // ?
    Ellipsis, // ...
    // Augmented assignment (statement position only; the parser desugars
    // `target op= e` to `target = target op e`, LANGUAGE §3.8).
    PlusAssign,       // +=
    MinusAssign,      // -=
    StarAssign,       // *=
    SlashAssign,      // /=
    SlashSlashAssign, // //=
    PercentAssign,    // %=
    /// Unicode mathematical symbol (equation blocks, LANGUAGE §5.28).
    /// Normalized: ∑→Σ, ∏→Π. ≤/≥/≠ lex as LtEq/GtEq/NotEq instead.
    Math(char),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
}

impl Token {
    pub fn is_ident(&self, s: &str) -> bool {
        matches!(&self.tok, Tok::Ident(i) if i == s)
    }
}
