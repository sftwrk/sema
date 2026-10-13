//! Pure source guidance. Correctness, name resolution, and execution remain owned
//! by the compiler. Heuristic advice is never an enforcement failure.
//!
//! Code lines count distinct lexer-token start lines, excluding layout, foreign
//! text, and nested callable definitions. Complexity is one plus branches,
//! loops, guarded/non-default match alternatives, handlers, conditional
//! expressions, comprehensions and short-circuit boolean operators. Nested
//! functions (and lambda expressions) do not inflate their enclosing callable.

use std::collections::{BTreeMap, BTreeSet};

use sema_core::ast::*;
use sema_core::lexer::lex;
use sema_core::span::Span;
use sema_core::token::{Kw, Tok, Token};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LintSeverity {
    Warning,
    Advice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RulePhase {
    Static,
    Dynamic,
}

#[derive(Debug, Clone, Copy)]
pub struct Rule {
    pub code: &'static str,
    pub category: &'static str,
    pub summary: &'static str,
    pub default_severity: LintSeverity,
    pub fixable: bool,
    pub phase: RulePhase,
}

pub fn rules() -> &'static [Rule] {
    RULES
}

const RULES: &[Rule] = &[
    Rule {
        code: "DOC001",
        category: "documentation",
        summary: "Missing substantive module documentation header",
        default_severity: LintSeverity::Warning,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "DOC002",
        category: "documentation",
        summary: "Public nontrivial or complex callable lacks documentation",
        default_severity: LintSeverity::Warning,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "DOC003",
        category: "documentation",
        summary: "Complex callable lacks an explanatory body comment",
        default_severity: LintSeverity::Warning,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "CPL001",
        category: "maintainability",
        summary: "Callable exceeds cyclomatic complexity threshold",
        default_severity: LintSeverity::Warning,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "CPL002",
        category: "maintainability",
        summary: "Callable exceeds code-line threshold",
        default_severity: LintSeverity::Warning,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "CPL003",
        category: "maintainability",
        summary: "Callable exceeds parameter-count threshold",
        default_severity: LintSeverity::Warning,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "DES001",
        category: "design",
        summary: "Recurring comparison or match string discriminant",
        default_severity: LintSeverity::Advice,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "DES002",
        category: "design",
        summary: "Observer-named iterable directly broadcasts callbacks",
        default_severity: LintSeverity::Advice,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "PERF001",
        category: "performance",
        summary: "List or string is reconstructed inside a loop",
        default_severity: LintSeverity::Advice,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "EFF001",
        category: "authority",
        summary: "Application callable declares wildcard authority",
        default_severity: LintSeverity::Advice,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "FMT001",
        category: "format",
        summary: "Trailing whitespace outside literals and comments",
        default_severity: LintSeverity::Warning,
        fixable: true,
        phase: RulePhase::Static,
    },
    Rule {
        code: "LINT001",
        category: "configuration",
        summary: "Malformed, unknown, or reasonless narrow suppression",
        default_severity: LintSeverity::Warning,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "UNU001",
        category: "unused",
        summary: "Imported binding has no canonical static read",
        default_severity: LintSeverity::Advice,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "UNU002",
        category: "unused",
        summary: "Local or parameter binding has no canonical static read",
        default_severity: LintSeverity::Advice,
        fixable: false,
        phase: RulePhase::Static,
    },
    Rule {
        code: "RUN001",
        category: "runtime",
        summary: "Frequent VM-requested tree-walker fallback dispatch attempts",
        default_severity: LintSeverity::Advice,
        fixable: false,
        phase: RulePhase::Dynamic,
    },
    Rule {
        code: "RUN002",
        category: "runtime",
        summary: "Repeated model-backed callable dispatch attempts",
        default_severity: LintSeverity::Advice,
        fixable: false,
        phase: RulePhase::Dynamic,
    },
    Rule {
        code: "RUN003",
        category: "runtime",
        summary: "Repeated foreign callable dispatch attempts",
        default_severity: LintSeverity::Advice,
        fixable: false,
        phase: RulePhase::Dynamic,
    },
];

/// Queryable explanations; rule-specific diagnostics add measured evidence.
pub fn rule_help(code: &str) -> Option<&'static str> {
    Some(match code {
        "DOC001" => "Use an initial substantive comment, docstring, or sem descriptor. Standard exempts single trivial declarations; strict requires a header for every nonempty module.",
        "DOC002" => "Use a sem descriptor or signature-preamble docstring for complex or nontrivial public callables. Strict requires every implemented public callable to be documented; abstract signature-only declarations have no documentation body.",
        "DOC003" => "A callable body exceeding any maintainability threshold needs a substantive body comment. Abstract signature-only declarations are exempt. This checks presence, not explanatory quality.",
        "CPL001" => "Complexity is one plus control-flow decisions and short-circuit and/or operations, excluding nested callables. Default maximum: 10.",
        "CPL002" => "Count distinct lexer-token start lines, excluding layout, foreign text and nested definitions. Default maximum: 60.",
        "CPL003" => "Count all declared parameters including variadics. Default maximum: 6.",
        "DES001" => "A repeated string in equality/inequality comparisons or match patterns may deserve a constant or enum. Default recurrence threshold: 3. Equal text does not prove equal meaning.",
        "DES002" => "Direct invocation of each element of an observer/listener/subscriber/callback-named iterable suggests event/subscriber/emit design review, not an automatic rewrite.",
        "PERF001" => "List or string literal addition back into the same binding inside a loop suggests reconstruction. Review append/join alternatives and alias semantics; syntax is not a measured bottleneck.",
        "EFF001" => "Review explicit wildcard capability rows on application callables. Generic and function-typed combinators are exempt. Do not remove required authority or safety checks.",
        "FMT001" => "Only trailing layout whitespace outside comments, literals and foreign text is fixable. Fixes must preserve the complete lexer token stream.",
        "LINT001" => "Suppress only exact codes on one physical line with '# sema: ignore[CODE,...] -- reason'. A reason needs two words and eight alphanumeric characters. This rule cannot be suppressed.",
        "UNU001" => "Complete canonical binding facts report no static read of this imported binding. Review module-import side effects and external consumers before manual removal; no automatic deletion or purity inference is safe.",
        "UNU002" => "Complete canonical binding facts report no static read of this local or parameter. Review initializer side effects, callable contracts, and external consumers before manual removal; no automatic deletion or purity inference is safe.",
        "RUN001" => "After an explicitly requested run, review actual VM-requested tree-walker fallback dispatch counts and interpreter_only_reason. Never remove contracts or safety to force bytecode. Counts are not latency.",
        "RUN002" => "After an explicitly requested run, review repeated model-backed callable dispatch attempts for semantics-preserving batching or caching. Counts do not establish network requests, latency, or duplicate work.",
        "RUN003" => "After an explicitly requested run, review repeated foreign callable dispatch attempts for semantics-preserving batching or caching and authority. Counts do not establish network requests, latency, or duplicate work.",
        _ => return None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintEdit {
    pub span: Span,
    pub replacement: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintFix {
    pub title: String,
    pub edits: Vec<LintEdit>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintDiagnostic {
    pub code: &'static str,
    pub message: String,
    pub span: Span,
    pub severity: LintSeverity,
    pub help: Option<String>,
    pub fix: Option<LintFix>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingKind {
    Import,
    Local,
    Parameter,
}

/// Facts from the canonical graph for this exact source snapshot. `complete`
/// means its binding/use analysis is authoritative, including scope identity;
/// this module never derives uses by scanning identifier text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingUseFact {
    pub name: String,
    pub span: Span,
    pub kind: BindingKind,
    pub read: bool,
    pub public: bool,
    pub complete: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentationProfile {
    Standard,
    Strict,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LintPreset {
    Standard,
    Strict,
    Minimal,
}

#[derive(Debug, Clone)]
pub struct LintOptions {
    pub enabled: bool,
    pub enforce: bool,
    /// None selects the preset; Some([]) explicitly selects no ordinary rules.
    pub select: Option<Vec<String>>,
    pub ignore: Vec<String>,
    pub preset: LintPreset,
    pub documentation_profile: DocumentationProfile,
    pub max_complexity: usize,
    pub max_function_lines: usize,
    pub max_parameters: usize,
    pub repeated_strings: usize,
    pub runtime_call_threshold: usize,
}

impl Default for LintOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            enforce: false,
            select: None,
            ignore: Vec::new(),
            preset: LintPreset::Standard,
            documentation_profile: DocumentationProfile::Standard,
            max_complexity: 10,
            max_function_lines: 60,
            max_parameters: 6,
            repeated_strings: 3,
            runtime_call_threshold: 100,
        }
    }
}

impl LintOptions {
    /// Parse a complete project manifest. Only the [lint] table is interpreted;
    /// other project keys remain owned by their existing manifest parser.
    pub fn from_toml(source: &str) -> Result<Self, String> {
        // Display includes an original source excerpt, which can expose secrets
        // elsewhere in the manifest. Keep only the parser's message and range.
        let root = source
            .parse::<toml::Table>()
            .map_err(|error| match error.span() {
                Some(span) => format!(
                    "invalid TOML at bytes {}..{}: {}",
                    span.start,
                    span.end,
                    error.message()
                ),
                None => format!("invalid TOML: {}", error.message()),
            })?;
        match root.get("lint") {
            None => Ok(Self::default()),
            Some(value) => Self::from_table(value.as_table().ok_or("[lint] must be a table")?),
        }
    }

    pub fn from_table(table: &toml::Table) -> Result<Self, String> {
        let mut out = Self::default();
        if let Some(value) = table.get("preset") {
            out.preset = match value.as_str() {
                Some("standard") => LintPreset::Standard,
                Some("strict") => LintPreset::Strict,
                Some("minimal") => LintPreset::Minimal,
                _ => return Err("lint.preset must be standard, strict, or minimal".into()),
            };
            if out.preset == LintPreset::Strict {
                out.documentation_profile = DocumentationProfile::Strict;
            }
        }
        for (key, value) in table {
            match key.as_str() {
                "preset" => {}
                "enabled" => out.enabled = boolean(key, value)?,
                "enforce" => out.enforce = boolean(key, value)?,
                "select" => out.select = Some(codes(key, value)?),
                "ignore" => out.ignore = codes(key, value)?,
                "documentation_profile" => {
                    out.documentation_profile = match value.as_str() {
                        Some("standard") => DocumentationProfile::Standard,
                        Some("strict") => DocumentationProfile::Strict,
                        _ => {
                            return Err(
                                "lint.documentation_profile must be standard or strict".into()
                            )
                        }
                    }
                }
                "max_complexity" => out.max_complexity = threshold(key, value, 1)?,
                "max_function_lines" => out.max_function_lines = threshold(key, value, 1)?,
                "max_parameters" => out.max_parameters = threshold(key, value, 1)?,
                "repeated_strings" => out.repeated_strings = threshold(key, value, 2)?,
                "runtime_call_threshold" => out.runtime_call_threshold = threshold(key, value, 1)?,
                _ => return Err(format!("unknown lint option '{key}'")),
            }
        }
        out.validate()?;
        Ok(out)
    }

    pub fn validate(&self) -> Result<(), String> {
        for (name, value, minimum) in [
            ("max_complexity", self.max_complexity, 1),
            ("max_function_lines", self.max_function_lines, 1),
            ("max_parameters", self.max_parameters, 1),
            ("repeated_strings", self.repeated_strings, 2),
            ("runtime_call_threshold", self.runtime_call_threshold, 1),
        ] {
            if !(minimum..=1_000_000).contains(&value) {
                return Err(format!("lint.{name} must be between {minimum} and 1000000"));
            }
        }
        for code in self.select.iter().flatten().chain(&self.ignore) {
            if !RULES.iter().any(|rule| rule.code == code) {
                return Err(format!("unknown lint code '{code}'"));
            }
        }
        if self.ignore.iter().any(|code| code == "LINT001") {
            return Err(
                "LINT001 cannot be ignored: malformed suppressions must remain visible".into(),
            );
        }
        Ok(())
    }

    pub fn selected(&self, code: &str) -> bool {
        if !self.enabled {
            return false;
        }
        if code == "LINT001" {
            return true;
        }
        if !RULES.iter().any(|rule| rule.code == code) {
            return false;
        }
        let selected = match &self.select {
            Some(codes) => codes.iter().any(|candidate| candidate == code),
            None => self.preset != LintPreset::Minimal || code == "FMT001",
        };
        selected && !self.ignore.iter().any(|candidate| candidate == code)
    }

    /// Advice never becomes a measured failure. Enforcement applies to selected
    /// warnings only and never replaces the compiler's fatal diagnostics.
    pub fn enforces(&self, diagnostic: &LintDiagnostic) -> bool {
        self.enforce
            && self.selected(diagnostic.code)
            && diagnostic.severity == LintSeverity::Warning
    }
}

fn boolean(key: &str, value: &toml::Value) -> Result<bool, String> {
    value
        .as_bool()
        .ok_or_else(|| format!("lint.{key} must be a boolean"))
}
fn threshold(key: &str, value: &toml::Value, minimum: i64) -> Result<usize, String> {
    match value.as_integer() {
        Some(number) if (minimum..=1_000_000).contains(&number) => Ok(number as usize),
        _ => Err(format!(
            "lint.{key} must be an integer between {minimum} and 1000000"
        )),
    }
}
fn codes(key: &str, value: &toml::Value) -> Result<Vec<String>, String> {
    value
        .as_array()
        .ok_or_else(|| format!("lint.{key} must be an array of exact rule codes"))?
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("lint.{key} must contain only string rule codes"))
        })
        .collect()
}

struct Comment<'a> {
    span: Span,
    text: &'a str,
    line: usize,
    standalone: bool,
    indent: usize,
}
struct Source<'a> {
    text: &'a str,
    tokens: Vec<Token>,
    comments: Vec<Comment<'a>>,
    lines: Vec<usize>,
}

#[derive(Clone, Copy)]
enum CallableBody<'a> {
    Block(&'a [Stmt]),
    Expression(&'a Expr),
    Absent,
}

struct NestedScope {
    span: Span,
    header_end: u32,
    block_indent: Option<usize>,
}
impl NestedScope {
    fn owns_comment(&self, comment: &Comment<'_>) -> bool {
        contains(self.span, comment.span.start)
            && self.block_indent.map_or(true, |indent| {
                comment.span.start < self.header_end
                    || !comment.standalone
                    || comment.indent > indent
            })
    }
}

impl<'a> Source<'a> {
    fn new(text: &'a str) -> Result<Self, String> {
        let tokens =
            lex(text).map_err(|e| format!("cannot lint unlexable source: {}", e.message))?;
        let mut lines = vec![0];
        lines.extend(
            text.bytes()
                .enumerate()
                .filter_map(|(i, b)| (b == b'\n').then_some(i + 1)),
        );
        // The existing lexer is the authority on every quoted/foreign span. A
        // '#' outside those tokens is a Sema comment, never a new quote parser.
        let mut comments = Vec::new();
        let mut token_index = 0;
        for (line, &start) in lines.iter().enumerate() {
            let end = lines.get(line + 1).copied().unwrap_or(text.len());
            let bytes = text.as_bytes();
            let mut pos = start;
            while pos < end {
                while token_index < tokens.len() && tokens[token_index].span.end as usize <= pos {
                    token_index += 1;
                }
                if let Some(token) = tokens.get(token_index) {
                    if token.span.start as usize <= pos && protected(&token.tok) {
                        pos = (token.span.end as usize).min(end);
                        continue;
                    }
                }
                if bytes[pos] == b'#' {
                    let finish = text[pos..end].trim_end_matches(['\n', '\r']).len() + pos;
                    let prefix = &text[start..pos];
                    comments.push(Comment {
                        span: Span::new(pos as u32, finish as u32),
                        text: &text[pos + 1..finish],
                        line,
                        standalone: prefix.trim().is_empty(),
                        indent: prefix.len(),
                    });
                    break;
                }
                pos += 1;
            }
        }
        Ok(Self {
            text,
            tokens,
            comments,
            lines,
        })
    }

    fn line(&self, offset: u32) -> usize {
        self.lines
            .partition_point(|&start| start <= offset as usize)
            .saturating_sub(1)
    }

    fn indentation(&self, offset: u32) -> usize {
        self.text[self.lines[self.line(offset)]..offset as usize]
            .bytes()
            .take_while(|byte| *byte == b' ' || *byte == b'\t')
            .count()
    }

    fn body_start(&self, span: Span, body: CallableBody<'_>) -> Option<u32> {
        let first_body = match body {
            CallableBody::Block(body) => body
                .first()
                .map_or(span.end, |statement| statement.span.start),
            CallableBody::Expression(body) => body.span.start,
            CallableBody::Absent => return None,
        };
        let header = &self.tokens[self
            .tokens
            .partition_point(|token| token.span.start < span.start)
            ..self
                .tokens
                .partition_point(|token| token.span.start < first_body)];
        let boundary = header.iter().rev().find(|token| match body {
            CallableBody::Block(_) => matches!(token.tok, Tok::Newline),
            CallableBody::Expression(_) => matches!(token.tok, Tok::FatArrow | Tok::Colon),
            CallableBody::Absent => false,
        });
        Some(boundary.map_or(first_body, |token| token.span.end))
    }

    fn block_scope(&self, span: Span, body: &[Stmt]) -> NestedScope {
        NestedScope {
            span,
            header_end: self
                .body_start(span, CallableBody::Block(body))
                .unwrap_or(span.end),
            block_indent: Some(self.indentation(span.start)),
        }
    }

    fn synthetic_head<'b>(&self, body: &'b [Stmt]) -> Option<(&'b FnDef, &'b [Stmt])> {
        let (first, rest) = body.split_first()?;
        let StmtKind::Def(head) = &first.kind else {
            return None;
        };
        if !head.sig_only || head.name != "__head" {
            return None;
        }
        // The parser's suite/transition records contain no authored `def`
        // token. Do not confuse a real signature named __head with a marker.
        let authored = self.tokens[self
            .tokens
            .partition_point(|token| token.span.start < head.span.start)..]
            .iter()
            .take_while(|token| token.span.start < head.span.end)
            .any(|token| matches!(token.tok, Tok::Kw(Kw::Def)));
        (!authored).then_some((head, rest))
    }

    fn code_lines(&self, span: Span, nested: &[NestedScope]) -> usize {
        let mut last = None;
        let mut count = 0;
        for token in &self.tokens[self.tokens.partition_point(|t| t.span.start < span.start)..] {
            if token.span.start >= span.end {
                break;
            }
            if layout(&token.tok)
                || matches!(token.tok, Tok::ForeignText(..))
                || nested
                    .iter()
                    .any(|scope| contains(scope.span, token.span.start))
            {
                continue;
            }
            let line = self.line(token.span.start);
            if last != Some(line) {
                count += 1;
                last = Some(line);
            }
        }
        count
    }
}

fn protected(token: &Tok) -> bool {
    matches!(
        token,
        Tok::Str(_) | Tok::FStr(..) | Tok::SqlStr(_) | Tok::ReStr(_) | Tok::ForeignText(..)
    )
}
fn layout(token: &Tok) -> bool {
    matches!(token, Tok::Newline | Tok::Indent | Tok::Dedent | Tok::Eof)
}
fn contains(span: Span, offset: u32) -> bool {
    span.start <= offset && offset < span.end
}
fn intersects(left: Span, right: Span) -> bool {
    left.start < right.end && right.start < left.end
}
fn substantive(text: &str) -> bool {
    text.split_whitespace().count() >= 2
        && text.chars().filter(|c| c.is_alphanumeric()).count() >= 8
}
fn tool_comment(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with('!')
        || text.starts_with("sema:")
        || text.starts_with("coding:")
        || text.starts_with("coding=")
        || text.starts_with("-*- coding")
        || text.starts_with("noqa")
        || text.starts_with("fmt:")
        || text.starts_with("ruff:")
        || text.starts_with("type:")
        || text.starts_with("pylint:")
        || text.starts_with("mypy:")
}

fn diagnostic(code: &'static str, span: Span, message: String, help: &str) -> LintDiagnostic {
    let rule = RULES
        .iter()
        .find(|rule| rule.code == code)
        .expect("internal lint rule must be registered");
    LintDiagnostic {
        code,
        span,
        message,
        severity: rule.default_severity,
        help: Some(help.into()),
        fix: None,
    }
}

/// Analyze an already parsed module. This never executes code, consults the
/// filesystem, resolves names, or reads environment variables. Invalid options
/// are reported as LINT001 rather than silently accepting unknown configuration.
pub fn lint_module(source: &str, module: &Module, options: &LintOptions) -> Vec<LintDiagnostic> {
    lint_module_with_facts(source, module, options, &[])
}

/// Analyze source and authoritative binding-use facts through one rule registry,
/// configuration filter, suppression pass, and deterministic diagnostic ordering.
pub fn lint_module_with_facts(
    source: &str,
    module: &Module,
    options: &LintOptions,
    facts: &[BindingUseFact],
) -> Vec<LintDiagnostic> {
    if let Err(error) = options.validate() {
        return vec![diagnostic(
            "LINT001",
            Span::new(0, 0),
            error,
            "Correct the [lint] configuration before analysis.",
        )];
    }
    if !options.enabled {
        return Vec::new();
    }
    let source = match Source::new(source) {
        Ok(source) => source,
        Err(error) => {
            return vec![diagnostic(
                "LINT001",
                Span::new(0, 0),
                error,
                "Use the parser's current source snapshot for lint analysis.",
            )]
        }
    };
    let mut engine = Engine {
        source: &source,
        options,
        diagnostics: Vec::new(),
        discriminants: BTreeMap::new(),
        nontrivial: false,
    };
    for declaration in &module.decls {
        engine.declaration(declaration);
    }
    if options.selected("DOC001")
        && !module.decls.is_empty()
        && (options.documentation_profile == DocumentationProfile::Strict
            || module.decls.len() > 1
            || engine.nontrivial)
        && !module_documented(&source, module)
    {
        let start = source
            .tokens
            .iter()
            .find(|token| !layout(&token.tok))
            .map_or(0, |token| token.span.start);
        engine.push("DOC001", Span::new(start, start), "Module lacks a substantive documentation header".into(),
            "Describe this module's responsibility in an initial docstring, sem descriptor, or substantive header comment. Tool directives and shebangs are not documentation.");
    }
    if options.selected("DES001") {
        for (value, spans) in &mut engine.discriminants {
            // The parser can desugar comparison chains by sharing source
            // expressions. Count written occurrences, not cloned AST nodes.
            spans.sort_unstable_by_key(|span| (span.start, span.end));
            spans.dedup();
            if spans.len() >= options.repeated_strings {
                engine.diagnostics.push(diagnostic("DES001", spans[0], format!("String discriminant {value:?} recurs {} times in comparisons or match patterns (threshold {})", spans.len(), options.repeated_strings),
                    "Consider a named constant or domain enum if these occurrences share one meaning. Matching text alone does not prove a shared domain; no automatic conversion is safe."));
            }
        }
    }
    for fact in facts {
        if fact.complete && !fact.read && !fact.public && !fact.name.starts_with('_') {
            let (code, kind) = match fact.kind {
                BindingKind::Import => ("UNU001", "Imported"),
                BindingKind::Local => ("UNU002", "Local"),
                BindingKind::Parameter => ("UNU002", "Parameter"),
            };
            engine.push(code, fact.span, format!("{kind} binding '{}' has no static read in the complete canonical binding analysis", fact.name),
                rule_help(code).expect("canonical binding rule is registered"));
        }
    }
    whitespace(&source, options, &mut engine.diagnostics);
    suppressions(&source, &mut engine.diagnostics);
    engine
        .diagnostics
        .sort_by_key(|item| (item.span.start, item.span.end, item.code));
    engine.diagnostics
}

fn module_documented(source: &Source<'_>, module: &Module) -> bool {
    if let Some(Decl {
        kind: DeclKind::Stmt(statement),
        ..
    }) = module.decls.first()
    {
        match &statement.kind {
            StmtKind::Sem { target: None, text }
            | StmtKind::Expr(Expr {
                kind: ExprKind::Lit(Lit::Str(text)),
                ..
            }) if substantive(text) => return true,
            _ => {}
        }
    }
    let first_code = source
        .tokens
        .iter()
        .find(|token| !layout(&token.tok))
        .map_or(source.text.len() as u32, |token| token.span.start);
    let mut header = String::new();
    for comment in &source.comments {
        if comment.span.start >= first_code {
            break;
        }
        if !tool_comment(comment.text) {
            header.push_str(comment.text);
            header.push(' ');
        }
    }
    substantive(&header)
}
fn document_statement(statement: &Stmt) -> bool {
    match &statement.kind {
        StmtKind::Sem { target: None, text } => !text.trim().is_empty(),
        StmtKind::Expr(Expr {
            kind: ExprKind::Lit(Lit::Str(text)),
            ..
        }) => !text.trim().is_empty(),
        _ => false,
    }
}
fn callable_documented(body: &[Stmt]) -> bool {
    callable_signature_preamble(body)
        .iter()
        .any(document_statement)
}

#[derive(Default)]
struct Metrics {
    decisions: usize,
    nested: Vec<NestedScope>,
}
struct Engine<'a, 's> {
    source: &'a Source<'s>,
    options: &'a LintOptions,
    diagnostics: Vec<LintDiagnostic>,
    discriminants: BTreeMap<&'a str, Vec<Span>>,
    nontrivial: bool,
}
impl<'a> Engine<'a, '_> {
    fn push(&mut self, code: &'static str, span: Span, message: String, help: &str) {
        if self.options.selected(code) {
            self.diagnostics.push(diagnostic(code, span, message, help));
        }
    }

    fn declaration(&mut self, declaration: &'a Decl) {
        let mut metrics = Metrics::default();
        match &declaration.kind {
            DeclKind::Def(def) | DeclKind::Provide(def, _) => self.callable(def),
            DeclKind::Agent(agent) => self.callable(&agent.callable),
            DeclKind::Circuit(circuit) => self.callable(&circuit.callable),
            DeclKind::Struct(item) => self.block(&item.items, 0, &mut metrics),
            DeclKind::Enum(item) => self.block(&item.items, 0, &mut metrics),
            DeclKind::Impl(item) => self.block(&item.items, 0, &mut metrics),
            DeclKind::Bridge(item) => self.block(&item.items, 0, &mut metrics),
            DeclKind::Trait(item) | DeclKind::Suite(item) => self.signature_block(
                &item.name,
                declaration.span,
                item.pub_,
                &item.body,
                0,
                &mut metrics,
            ),
            DeclKind::Test { body, .. } => self.block(body, 0, &mut metrics),
            DeclKind::Operator(item) => {
                self.block(&item.body, 0, &mut metrics);
                self.callable_findings(
                    &format!("operator {}", item.op),
                    declaration.span,
                    false,
                    &item.params,
                    &item.effects,
                    CallableBody::Block(&item.body),
                    &metrics,
                    false,
                );
            }
            DeclKind::Stmt(statement) => self.statement(statement, 0, &mut metrics),
            DeclKind::Model { args, .. } => self.args(args, 0, &mut metrics),
            // Equation/theorem bodies are a distinct proof language, not
            // application control flow. Their own compiler owns its semantics.
            DeclKind::Import { .. }
            | DeclKind::Assure { .. }
            | DeclKind::PolicyAttach { .. }
            | DeclKind::Equation(_)
            | DeclKind::Theorem(_) => {}
        }
    }

    fn signature_block(
        &mut self,
        name: &str,
        span: Span,
        public: bool,
        body: &'a [Stmt],
        loops: usize,
        enclosing: &mut Metrics,
    ) {
        if let Some((head, body)) = self.source.synthetic_head(body) {
            enclosing.nested.push(self.source.block_scope(span, body));
            let mut signature = Metrics::default();
            for parameter in &head.params {
                if let Some(default) = &parameter.default {
                    self.expression(default, 0, &mut signature);
                }
            }
            let mut metrics = Metrics::default();
            self.block(body, 0, &mut metrics);
            self.callable_findings(
                name,
                span,
                public,
                &head.params,
                &head.effects,
                CallableBody::Block(body),
                &metrics,
                head.params
                    .iter()
                    .any(|param| param.ty.as_ref().is_some_and(function_type)),
            );
        } else {
            self.block(body, loops, enclosing);
        }
    }

    fn callable(&mut self, def: &'a FnDef) {
        let mut metrics = Metrics::default();
        // Defaults and decorators execute outside the function body: discover
        // their design patterns without inflating the function's complexity.
        let mut signature = Metrics::default();
        for parameter in &def.params {
            if let Some(default) = &parameter.default {
                self.expression(default, 0, &mut signature);
            }
        }
        for decorator in &def.decorators {
            if let Some(args) = &decorator.args {
                self.args(args, 0, &mut signature);
            }
        }
        self.block(&def.body, 0, &mut metrics);
        let body = if def.sig_only {
            CallableBody::Absent
        } else {
            CallableBody::Block(&def.body)
        };
        self.callable_findings(
            &def.name,
            def.span,
            def.pub_,
            &def.params,
            &def.effects,
            body,
            &metrics,
            !def.type_params.is_empty()
                || def
                    .params
                    .iter()
                    .any(|param| param.ty.as_ref().is_some_and(function_type)),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn callable_findings(
        &mut self,
        name: &str,
        span: Span,
        public: bool,
        params: &[Param],
        effects: &EffectRow,
        body: CallableBody<'_>,
        metrics: &Metrics,
        generic: bool,
    ) {
        let complexity = metrics.decisions + 1;
        let lines = self.source.code_lines(span, &metrics.nested);
        let complex = complexity > self.options.max_complexity
            || lines > self.options.max_function_lines
            || params.len() > self.options.max_parameters;
        let nontrivial = complexity > 1 || lines > 5 || params.len() > 3;
        self.nontrivial |= nontrivial;
        if complexity > self.options.max_complexity {
            self.push("CPL001", span, format!("Callable '{name}' has cyclomatic complexity {complexity} (maximum {})", self.options.max_complexity), "Split independent decisions into named operations; preserve contracts and effect boundaries. Nested callables are measured separately.");
        }
        if lines > self.options.max_function_lines {
            self.push("CPL002", span, format!("Callable '{name}' has {lines} code lines (maximum {})", self.options.max_function_lines), "Split cohesive responsibilities. Code lines count lexer-token start lines, excluding layout, foreign text, and nested definitions.");
        }
        if params.len() > self.options.max_parameters {
            self.push("CPL003", span, format!("Callable '{name}' has {} parameters (maximum {})", params.len(), self.options.max_parameters), "Consider a named domain record for genuinely related inputs; do not hide unrelated parameters in an untyped bag.");
        }
        let documented = match body {
            CallableBody::Block(body) => callable_documented(body),
            CallableBody::Expression(_) => false,
            CallableBody::Absent => true,
        };
        if (complex
            || public
                && (nontrivial
                    || self.options.documentation_profile == DocumentationProfile::Strict))
            && !documented
        {
            self.push("DOC002", span, format!("Callable '{name}' lacks a sem descriptor or leading docstring"), "Document purpose, contracts, and relevant effects with a sem descriptor or a genuine signature-preamble docstring; do not add placeholder boilerplate.");
        }
        let indent = self.source.indentation(span.start);
        let header_end = self.source.body_start(span, body);
        if complex
            && header_end.is_some_and(|header_end| {
                !self.source.comments.iter().any(|comment| {
                    comment.span.start >= header_end
                        && contains(span, comment.span.start)
                        && (matches!(body, CallableBody::Expression(_))
                            || !comment.standalone
                            || comment.indent > indent)
                        && !metrics
                            .nested
                            .iter()
                            .any(|nested| nested.owns_comment(comment))
                        && !tool_comment(comment.text)
                        && substantive(comment.text)
                })
            })
        {
            self.push("DOC003", span, format!("Complex callable '{name}' has no substantive explanatory body comment"), "Explain a non-obvious decision or invariant. This rule checks structural comment presence, not quality or correctness; documentation descriptors do not replace body explanations.");
        }
        if let EffectRow::Wildcard(authority_span) = effects {
            if !generic {
                self.push("EFF001", *authority_span, format!("Callable '{name}' explicitly declares wildcard authority !{{*}}"), "Review and enumerate the capabilities this application callable actually needs. Generic or function-typed higher-order combinators are exempt; never remove required authority merely to silence guidance.");
            }
        }
    }

    fn block(&mut self, block: &'a [Stmt], loops: usize, metrics: &mut Metrics) {
        for statement in block {
            self.statement(statement, loops, metrics);
        }
    }

    fn statement(&mut self, statement: &'a Stmt, loops: usize, metrics: &mut Metrics) {
        match &statement.kind {
            StmtKind::Def(def) => {
                metrics
                    .nested
                    .push(self.source.block_scope(def.span, &def.body));
                self.callable(def);
            }
            StmtKind::Expr(expr)
            | StmtKind::Yield(expr)
            | StmtKind::Require(expr)
            | StmtKind::Ensure(expr)
            | StmtKind::Invariant(expr)
            | StmtKind::Check(expr) => self.expression(expr, loops, metrics),
            StmtKind::Assign { target, value, .. } => {
                if loops > 0 {
                    if let (
                        AssignTarget::Name(name),
                        ExprKind::Binary {
                            op: BinOp::Add,
                            left,
                            right,
                        },
                    ) = (target, &value.kind)
                    {
                        let reconstructs = matches!(&left.kind, ExprKind::Name(old) if old == name)
                            && matches!(
                                &right.kind,
                                ExprKind::List(_) | ExprKind::Lit(Lit::Str(_))
                            )
                            || matches!(&right.kind, ExprKind::Name(old) if old == name)
                                && matches!(
                                    &left.kind,
                                    ExprKind::List(_) | ExprKind::Lit(Lit::Str(_))
                                );
                        if reconstructs {
                            self.push("PERF001", statement.span, format!("Binding '{name}' is reconstructed with list/string addition inside a loop"), "Consider accumulating and joining strings, or an appropriate list operation after reviewing aliasing and ordering. This syntax suggests allocation, not a measured bottleneck; mutation is not an automatic safe replacement.");
                        }
                    }
                }
                if let AssignTarget::Expr(expr) = target {
                    self.expression(expr, loops, metrics);
                }
                self.expression(value, loops, metrics);
            }
            StmtKind::Return(value) => {
                if let Some(expr) = value {
                    self.expression(expr, loops, metrics);
                }
            }
            StmtKind::If { arms, else_ } => {
                metrics.decisions += arms.len();
                for (condition, body) in arms {
                    self.expression(condition, loops, metrics);
                    self.block(body, loops, metrics);
                }
                if let Some(body) = else_ {
                    self.block(body, loops, metrics);
                }
            }
            StmtKind::While { cond, body } => {
                metrics.decisions += 1;
                self.expression(cond, loops, metrics);
                self.block(body, loops + 1, metrics);
            }
            StmtKind::LoopUntil {
                cond,
                max_iters,
                body,
            } => {
                metrics.decisions += 1;
                self.expression(cond, loops, metrics);
                if let Some(expr) = max_iters {
                    self.expression(expr, loops, metrics);
                }
                self.block(body, loops + 1, metrics);
            }
            StmtKind::For {
                pattern,
                iter,
                body,
            } => {
                metrics.decisions += 1;
                if observer_broadcast(pattern, iter, body) {
                    self.push("DES002", statement.span, "Loop directly invokes each callback from an observer/listener/subscriber-named iterable".into(), "If this is application event broadcasting, consider an event with subscribers and emit. Naming and call shape are heuristic evidence only; preserve ordering, results, errors, and delivery semantics before changing it.");
                }
                self.expression(iter, loops, metrics);
                self.block(body, loops + 1, metrics);
            }
            StmtKind::Match { scrutinee, arms } => {
                self.expression(scrutinee, loops, metrics);
                for arm in arms {
                    if !matches!(
                        arm.pattern.kind,
                        PatternKind::Wildcard | PatternKind::Bind(_)
                    ) {
                        metrics.decisions += 1;
                    }
                    self.pattern(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        metrics.decisions += 1;
                        self.expression(guard, loops, metrics);
                    }
                    self.block(&arm.body, loops, metrics);
                }
            }
            StmtKind::With { head, body } => {
                let value = match head {
                    WithHead::Policy(value)
                    | WithHead::Bind { value, .. }
                    | WithHead::Expr { value, .. } => value,
                };
                self.expression(value, loops, metrics);
                self.block(body, loops, metrics);
            }
            StmtKind::Expect {
                head,
                body,
                excepts,
            } => {
                let value = match head {
                    ExpectHead::Bind { value, .. } | ExpectHead::Expr(value) => value,
                };
                self.expression(value, loops, metrics);
                self.block(body, loops, metrics);
                metrics.decisions += excepts.len();
                for arm in excepts {
                    self.block(&arm.body, loops, metrics);
                }
            }
            StmtKind::Emit { args, .. } => self.args(args, loops, metrics),
            StmtKind::Breakpoint { when } => {
                if let Some(value) = when {
                    self.expression(value, loops, metrics);
                }
            }
            StmtKind::Field(field) => {
                if let Some(expr) = &field.default {
                    self.expression(expr, loops, metrics);
                }
                if let Some(expr) = &field.where_ {
                    self.expression(expr, loops, metrics);
                }
            }
            StmtKind::Directive {
                name,
                args,
                kwargs,
                body,
            } => {
                for expr in args {
                    self.expression(expr, loops, metrics);
                }
                for (_, expr) in kwargs {
                    self.expression(expr, loops, metrics);
                }
                if let Some(body) = body {
                    self.signature_block(
                        name.as_str(),
                        statement.span,
                        false,
                        body,
                        loops,
                        metrics,
                    );
                }
            }
            StmtKind::Pass
            | StmtKind::Break
            | StmtKind::Continue
            | StmtKind::Sem { .. }
            | StmtKind::Foreign { .. }
            | StmtKind::EquationBlock(_) => {}
        }
    }

    fn pattern(&mut self, pattern: &'a Pattern) {
        match &pattern.kind {
            PatternKind::Literal(Lit::Str(value)) => self.discriminant(value, pattern.span),
            PatternKind::Ctor { args, fields, .. } => {
                for item in args {
                    self.pattern(item);
                }
                for (_, item) in fields {
                    self.pattern(item);
                }
            }
            PatternKind::Tuple(items) | PatternKind::Or(items) => {
                for item in items {
                    self.pattern(item);
                }
            }
            _ => {}
        }
    }

    fn discriminant(&mut self, value: &'a str, span: Span) {
        if self.options.selected("DES001") && !value.is_empty() {
            self.discriminants.entry(value).or_default().push(span);
        }
    }
    fn args(&mut self, args: &'a CallArgs, loops: usize, metrics: &mut Metrics) {
        for expr in &args.args {
            self.expression(expr, loops, metrics);
        }
        for (_, expr) in &args.kwargs {
            self.expression(expr, loops, metrics);
        }
    }
    fn expression(&mut self, expr: &'a Expr, loops: usize, metrics: &mut Metrics) {
        match &expr.kind {
            ExprKind::Binary { op, left, right } => {
                if matches!(op, BinOp::And | BinOp::Or) {
                    metrics.decisions += 1;
                }
                if matches!(op, BinOp::Eq | BinOp::NotEq) {
                    if let ExprKind::Lit(Lit::Str(value)) = &left.kind {
                        if !matches!(right.kind, ExprKind::Lit(_)) {
                            self.discriminant(value, left.span);
                        }
                    }
                    if let ExprKind::Lit(Lit::Str(value)) = &right.kind {
                        if !matches!(left.kind, ExprKind::Lit(_)) {
                            self.discriminant(value, right.span);
                        }
                    }
                }
                self.expression(left, loops, metrics);
                self.expression(right, loops, metrics);
            }
            ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
                for item in items {
                    self.expression(item, loops, metrics);
                }
            }
            ExprKind::Dict(items) => {
                for (key, value) in items {
                    self.expression(key, loops, metrics);
                    self.expression(value, loops, metrics);
                }
            }
            ExprKind::Attr { obj, .. } => self.expression(obj, loops, metrics),
            ExprKind::Index { obj, index } => {
                self.expression(obj, loops, metrics);
                self.expression(index, loops, metrics);
            }
            ExprKind::SemIndex { obj, query } => {
                self.expression(obj, loops, metrics);
                self.expression(query, loops, metrics);
            }
            ExprKind::Slice {
                obj,
                start,
                stop,
                step,
            } => {
                self.expression(obj, loops, metrics);
                for value in [start, stop, step].into_iter().flatten() {
                    self.expression(value, loops, metrics);
                }
            }
            ExprKind::Call { func, args } => {
                self.expression(func, loops, metrics);
                self.args(args, loops, metrics);
            }
            ExprKind::Unary { expr, .. }
            | ExprKind::Try(expr)
            | ExprKind::Spawn(expr)
            | ExprKind::Spread(expr)
            | ExprKind::ParallelComprehension(expr) => self.expression(expr, loops, metrics),
            ExprKind::Sim { left, right, with } => {
                self.expression(left, loops, metrics);
                self.expression(right, loops, metrics);
                for (_, value) in with {
                    self.expression(value, loops, metrics);
                }
            }
            ExprKind::Tap { value, sink } => {
                self.expression(value, loops, metrics);
                self.expression(sink, loops, metrics);
            }
            ExprKind::Cond { then, cond, else_ } => {
                metrics.decisions += 1;
                for value in [then, cond, else_] {
                    self.expression(value, loops, metrics);
                }
            }
            ExprKind::Is { value, .. } => self.expression(value, loops, metrics),
            ExprKind::Lambda { params, body } => {
                metrics.nested.push(NestedScope {
                    span: expr.span,
                    header_end: expr.span.start,
                    block_indent: None,
                });
                let mut nested = Metrics::default();
                self.expression(body, 0, &mut nested);
                self.callable_findings(
                    "<lambda>",
                    expr.span,
                    false,
                    params,
                    &EffectRow::Inferred,
                    CallableBody::Expression(body),
                    &nested,
                    true,
                );
            }
            ExprKind::Parallel {
                iterable,
                init,
                lambda,
                opts,
                ..
            } => {
                self.expression(iterable, loops, metrics);
                if let Some(value) = init {
                    self.expression(value, loops, metrics);
                }
                self.expression(lambda, loops, metrics);
                for (_, value) in opts {
                    self.expression(value, loops, metrics);
                }
            }
            ExprKind::Comprehension {
                key,
                value,
                iter,
                cond,
                ..
            } => {
                metrics.decisions += 1;
                self.expression(iter, loops, metrics);
                self.expression(key, loops + 1, metrics);
                if let Some(value) = value {
                    self.expression(value, loops + 1, metrics);
                }
                if let Some(cond) = cond {
                    metrics.decisions += 1;
                    self.expression(cond, loops + 1, metrics);
                }
            }
            ExprKind::Validate { value, body } => {
                self.expression(value, loops, metrics);
                self.block(body, loops, metrics);
            }
            ExprKind::Semantics(args) => self.args(args, loops, metrics),
            ExprKind::FString(parts) => {
                for part in parts {
                    if let FStringPart::Expr { expr, .. } = part {
                        self.expression(expr, loops, metrics);
                    }
                }
            }
            ExprKind::Lit(_)
            | ExprKind::Name(_)
            | ExprKind::SqlString(_)
            | ExprKind::Inject { .. } => {}
        }
    }
}

fn function_type(ty: &Type) -> bool {
    match &ty.kind {
        TypeKind::Fn { .. } => true,
        TypeKind::Union(items) | TypeKind::Tuple(items) => items.iter().any(function_type),
        TypeKind::Named { args, .. } => args.iter().any(function_type),
        TypeKind::None => false,
    }
}
fn observer_broadcast(pattern: &Pattern, iterable: &Expr, body: &[Stmt]) -> bool {
    let PatternKind::Bind(binding) = &pattern.kind else {
        return false;
    };
    let name = match &iterable.kind {
        ExprKind::Name(name) | ExprKind::Attr { name, .. } => name,
        _ => return false,
    };
    if !name.split('_').any(|part| {
        matches!(
            part,
            "observers" | "listeners" | "subscribers" | "callbacks"
        )
    }) {
        return false;
    }
    matches!(body, [Stmt { kind: StmtKind::Expr(Expr { kind: ExprKind::Call { func, .. }, .. }), .. }]
        if matches!(&func.kind, ExprKind::Name(name) if name == binding))
}

fn whitespace(source: &Source<'_>, options: &LintOptions, diagnostics: &mut Vec<LintDiagnostic>) {
    if !options.selected("FMT001") {
        return;
    }
    let mut token_index = 0;
    let mut comment_index = 0;
    for (index, &start) in source.lines.iter().enumerate() {
        let mut end = source
            .lines
            .get(index + 1)
            .copied()
            .unwrap_or(source.text.len());
        if source.text.as_bytes().get(end.wrapping_sub(1)) == Some(&b'\n') {
            end -= 1;
        }
        if source.text.as_bytes().get(end.wrapping_sub(1)) == Some(&b'\r') {
            end -= 1;
        }
        let mut trim = end;
        while trim > start && matches!(source.text.as_bytes()[trim - 1], b' ' | b'\t') {
            trim -= 1;
        }
        if trim == end {
            continue;
        }
        let span = Span::new(trim as u32, end as u32);
        while token_index < source.tokens.len() && source.tokens[token_index].span.end <= span.start
        {
            token_index += 1;
        }
        while comment_index < source.comments.len()
            && source.comments[comment_index].span.end <= span.start
        {
            comment_index += 1;
        }
        if source.tokens[token_index..]
            .iter()
            .take_while(|token| token.span.start < span.end)
            .any(|token| protected(&token.tok) && intersects(token.span, span))
            || source
                .comments
                .get(comment_index)
                .is_some_and(|comment| intersects(comment.span, span))
        {
            continue;
        }
        let mut item = diagnostic("FMT001", span, "Trailing whitespace outside literal and comment content".into(), "Remove only trailing layout whitespace. Applying fixes re-lexes and requires identical semantic and layout tokens.");
        item.fix = Some(LintFix {
            title: "Remove trailing whitespace".into(),
            edits: vec![LintEdit {
                span,
                replacement: String::new(),
            }],
        });
        diagnostics.push(item);
    }
}

fn suppression_codes(text: &str) -> Result<Vec<&str>, String> {
    let rest = text
        .strip_prefix("sema: ignore[")
        .ok_or("expected '# sema: ignore[CODE,...] -- reason'")?;
    let (list, tail) = rest
        .split_once(']')
        .ok_or("suppression is missing closing ']' ")?;
    let reason = tail
        .trim_start()
        .strip_prefix("--")
        .ok_or("suppression requires '-- reason'")?
        .trim();
    if !substantive(reason) {
        return Err(
            "suppression reason must contain at least two words and eight alphanumeric characters"
                .into(),
        );
    }
    let mut codes = Vec::new();
    for code in list.split(',').map(str::trim) {
        if code == "LINT001" {
            return Err("LINT001 cannot be suppressed".into());
        }
        let rule = RULES
            .iter()
            .find(|rule| rule.code == code)
            .ok_or_else(|| format!("unknown suppression code '{code}'"))?;
        if rule.phase == RulePhase::Dynamic {
            return Err(format!("dynamic rule '{code}' must be selected or ignored in [lint], not a source-line suppression"));
        }
        if codes.contains(&code) {
            return Err(format!("duplicate suppression code '{code}'"));
        }
        codes.push(code);
    }
    Ok(codes)
}

fn suppressions(source: &Source<'_>, diagnostics: &mut Vec<LintDiagnostic>) {
    let mut suppressed: BTreeMap<usize, BTreeSet<&str>> = BTreeMap::new();
    let mut errors = Vec::new();
    for comment in &source.comments {
        let text = comment.text.trim();
        if !(text.starts_with("sema:") && text[5..].trim_start().starts_with("ignore")) {
            continue;
        }
        match suppression_codes(text) {
            Ok(codes) => {
                // Inline suppressions cover only this physical line. Standalone
                // suppressions cover only the immediately following physical
                // code line, never a whole file, function, or descendant block.
                let line = comment.line + usize::from(comment.standalone);
                let has_code = source.tokens.iter().any(|token| !layout(&token.tok) && source.line(token.span.start) == line);
                if !has_code {
                    errors.push(diagnostic("LINT001", comment.span, "Suppression does not target an immediate code line".into(), "Put the directive inline or directly before the diagnostic's starting line; blank lines are not skipped."));
                } else { suppressed.entry(line).or_default().extend(codes); }
            },
            Err(error) => errors.push(diagnostic("LINT001", comment.span, error, "Use '# sema: ignore[CODE,...] -- specific reason'. Only exact registered codes and one physical target line are permitted.")),
        }
    }
    diagnostics.retain(|item| {
        item.code == "LINT001"
            || !suppressed
                .get(&source.line(item.span.start))
                .is_some_and(|codes| codes.contains(item.code))
    });
    diagnostics.extend(errors);
}

/// Apply only registered FMT001 deletions, validate every range, preserve all
/// comments/literal/foreign bytes, and require the complete lexer token stream
/// (including INDENT/DEDENT/NEWLINE) to remain identical. No documentation,
/// effects, aliases, or literal content can be synthesized or rewritten here.
pub fn apply_safe_fixes(source: &str, diagnostics: &[LintDiagnostic]) -> Result<String, String> {
    let snapshot = Source::new(source)?;
    let mut allowed = Vec::new();
    let options = LintOptions {
        select: Some(vec!["FMT001".into()]),
        ..LintOptions::default()
    };
    whitespace(&snapshot, &options, &mut allowed);
    let allowed: BTreeSet<(u32, u32)> = allowed
        .iter()
        .map(|item| (item.span.start, item.span.end))
        .collect();
    let mut edits = Vec::new();
    for item in diagnostics {
        if let Some(fix) = &item.fix {
            if item.code != "FMT001" {
                return Err(format!("{} has no registered safe fix", item.code));
            }
            for edit in &fix.edits {
                let start = edit.span.start as usize;
                let end = edit.span.end as usize;
                if start >= end
                    || end > source.len()
                    || !source.is_char_boundary(start)
                    || !source.is_char_boundary(end)
                {
                    return Err("invalid or non-UTF-8-aligned lint fix range".into());
                }
                if !edit.replacement.is_empty()
                    || !allowed.contains(&(edit.span.start, edit.span.end))
                {
                    return Err("fix is not a current trailing-whitespace deletion outside protected content".into());
                }
                edits.push(edit);
            }
        }
    }
    edits.sort_by_key(|edit| (edit.span.start, edit.span.end));
    if edits
        .windows(2)
        .any(|pair| pair[0].span.end > pair[1].span.start)
    {
        return Err("overlapping lint fixes".into());
    }
    if edits.is_empty() {
        return Ok(source.to_owned());
    }
    let mut result = String::with_capacity(source.len());
    let mut cursor = 0;
    for edit in edits {
        result.push_str(&source[cursor..edit.span.start as usize]);
        cursor = edit.span.end as usize;
    }
    result.push_str(&source[cursor..]);
    let after =
        lex(&result).map_err(|error| format!("lint fix failed lexing: {}", error.message))?;
    if snapshot.tokens.len() != after.len()
        || !snapshot
            .tokens
            .iter()
            .zip(&after)
            .all(|(before, after)| before.tok == after.tok)
    {
        return Err("lint fix changed semantic or layout tokens".into());
    }
    Ok(result)
}
