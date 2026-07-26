//! Minimal LSP server over stdio: diagnostics (lex/parse), hover (`sem`
//! descriptors + signatures), completion (keywords + document symbols),
//! and documentSymbol. Spawned by editors as `sema-lsp` or `sema lsp --stdio`.

use std::collections::HashMap;
use std::io::{Read, Write};

use serde_json::{json, Value};

use sema_core::ast::{
    Decl, DeclKind, Directive, ExprKind, Lit, Module, StmtKind, SuiteKind, TypeKind,
};
use sema_core::lexer;
use sema_core::parser;
use sema_core::span::{SourceMap, Span};
use sema_core::token::{Kw, Tok, Token};

/// Run the stdio LSP server loop until the client sends `exit`.
pub fn run() {
    let mut server = Server::default();
    server.run();
}

#[derive(Default)]
struct Server {
    docs: HashMap<String, String>,
}

impl Server {
    fn run(&mut self) {
        let stdin = std::io::stdin();
        let mut reader = stdin.lock();
        loop {
            let msg = match read_message(&mut reader) {
                Some(m) => m,
                None => break,
            };
            let method = msg["method"].as_str().unwrap_or("").to_string();
            let id = msg.get("id").cloned();
            match method.as_str() {
                "initialize" => {
                    self.reply(id, initialize_result());
                }
                "initialized" => {}
                "shutdown" => self.reply(id, Value::Null),
                "exit" => break,
                "textDocument/didOpen" => {
                    let uri = msg["params"]["textDocument"]["uri"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    let text = msg["params"]["textDocument"]["text"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    self.docs.insert(uri.clone(), text);
                    self.publish_diagnostics(&uri);
                }
                "textDocument/didChange" => {
                    let uri = msg["params"]["textDocument"]["uri"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    // Full-sync: the last content change carries the text.
                    if let Some(changes) = msg["params"]["contentChanges"].as_array() {
                        if let Some(last) = changes.last() {
                            if let Some(t) = last["text"].as_str() {
                                self.docs.insert(uri.clone(), t.to_string());
                            }
                        }
                    }
                    self.publish_diagnostics(&uri);
                }
                "textDocument/didClose" => {
                    let uri = msg["params"]["textDocument"]["uri"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    self.docs.remove(&uri);
                }
                "textDocument/hover" => {
                    let r = self.hover(&msg["params"]);
                    self.reply(id, r);
                }
                "textDocument/completion" => {
                    let r = self.completion(&msg["params"]);
                    self.reply(id, r);
                }
                "textDocument/documentSymbol" => {
                    let r = self.document_symbols(&msg["params"]);
                    self.reply(id, r);
                }
                "textDocument/semanticTokens/full" => {
                    let r = self.semantic_tokens(&msg["params"]);
                    self.reply(id, r);
                }
                _ => {
                    if id.is_some() {
                        self.reply(id, Value::Null);
                    }
                }
            }
        }
    }

    fn reply(&self, id: Option<Value>, result: Value) {
        let Some(id) = id else { return };
        send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn notify(&self, method: &str, params: Value) {
        send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn publish_diagnostics(&self, uri: &str) {
        let Some(src) = self.docs.get(uri) else {
            return;
        };
        let map = SourceMap::new(src);
        let diagnostics = match parser::parse(src) {
            Ok(_) => Vec::new(),
            Err(e) => vec![diagnostic(&map, e.span, &e.message)],
        };
        self.notify(
            "textDocument/publishDiagnostics",
            json!({"uri": uri, "diagnostics": diagnostics}),
        );
    }

    fn doc_and_module(&self, params: &Value) -> Option<(&String, Module)> {
        let uri = params["textDocument"]["uri"].as_str()?;
        let src = self.docs.get(uri)?;
        let module = parser::parse(src).ok()?;
        Some((src, module))
    }

    fn hover(&self, params: &Value) -> Value {
        let Some((src, module)) = self.doc_and_module(params) else {
            return Value::Null;
        };
        let map = SourceMap::new(src);
        let offset = position_to_offset(src, params["position"].clone());
        for decl in &module.decls {
            if !span_contains(decl.span, offset) {
                continue;
            }
            if let Some(text) = hover_text(decl) {
                let (sl, sc) = map.locate(decl.span.start);
                let (el, ec) = map.locate(decl.span.end);
                return json!({
                    "contents": {"kind": "markdown", "value": text},
                    "range": range_json(sl, sc, el, ec),
                });
            }
        }
        Value::Null
    }

    fn completion(&self, params: &Value) -> Value {
        if let Some(items) = self.native_member_completion(params) {
            return json!(items);
        }
        if let Some(items) = self.config_field_completion(params) {
            return json!(items);
        }
        const KEYWORDS: &[&str] = &[
            "def",
            "agent",
            "circuit",
            "struct",
            "enum",
            "trait",
            "impl",
            "match",
            "case",
            "with",
            "expect",
            "except",
            "return",
            "yield",
            "if",
            "elif",
            "else",
            "while",
            "for",
            "in",
            "break",
            "continue",
            "and",
            "or",
            "not",
            "xor",
            "bitnot",
            "is",
            "lambda",
            "true",
            "false",
            "mut",
            "import",
            "from",
            "as",
            "pass",
            "require",
            "ensure",
            "check",
            "invariant",
            "repair",
            "where",
            "use",
            "sem",
            "budget",
            "simulate",
            "by",
            "stream",
            "policy",
            "attach",
            "allow",
            "deny",
            "forbid",
            "examples",
            "justification",
            "monitor",
            "supervise",
            "heal",
            "restart",
            "fallback",
            "lane",
            "rollout",
            "on",
            "event",
            "subscriber",
            "emit",
            "template",
            "role",
            "text",
            "context",
            "model",
            "equation",
            "theorem",
            "assure",
            "test",
            "service",
            "worker",
            "collector",
            "container",
            "component",
            "provide",
            "inject",
            "expose",
            "handle",
            "transition",
            "config",
            "args",
            "protocol",
            "law",
            "bridge",
            "parallel",
            "spawn",
            "scope",
            "validate",
            "when",
            "solve",
            "differential",
            "symbol",
            "breakpoint",
            "operator",
            "native",
            "ported",
            "pub",
            "loop",
            "until",
            "max_iters",
        ];
        let mut items: Vec<Value> = KEYWORDS
            .iter()
            .map(|k| json!({"label": k, "kind": 14}))
            .collect();
        if let Some((_, module)) = self.doc_and_module(params) {
            for decl in &module.decls {
                if let Some((name, kind)) = symbol_of(decl) {
                    items.push(json!({"label": name, "kind": kind}));
                }
            }
        }
        // Registry-backed ambient builtins. The runtime-owned routing predicate
        // keeps completion exactly aligned with static checking.
        for signature in sema_runtime::native_registry::members(
            sema_runtime::native_registry::NativeModule::Builtin,
        )
        .filter(|signature| {
            sema_runtime::native_registry::is_statically_routed_builtin(signature.name)
        }) {
            items.push(json!({
                "label": signature.name,
                "kind": 4, // Constructor
                "detail": signature.signature(),
                "documentation": signature.doc,
            }));
        }
        // Equation operators are ambient inside the math sublanguage. Their
        // registry detail makes callback and evidence contracts discoverable;
        // `sema check` still rejects their use through `math.<name>`.
        for signature in sema_runtime::native_registry::members(
            sema_runtime::native_registry::NativeModule::Equation,
        ) {
            items.push(json!({
                "label": signature.name,
                "kind": 3, // Function
                "detail": signature.signature(),
                "documentation": signature.doc,
            }));
        }
        json!(items)
    }

    /// Native-module member completion comes from the authoritative signature
    /// registry when the document imports the namespace unaliased and the
    /// cursor follows its top-level member prefix.
    fn native_member_completion(&self, params: &Value) -> Option<Vec<Value>> {
        use sema_runtime::native_registry::{self, MemberKind, NativeModule};
        let uri = params["textDocument"]["uri"].as_str()?;
        let src = self.docs.get(uri)?;
        let offset = position_to_offset(src, params["position"].clone()) as usize;
        let (head, segs) = member_chain_before(src, offset)?;
        let module = match head.as_str() {
            "math" => NativeModule::Math,
            "lean" => NativeModule::Lean,
            "smt" => NativeModule::Smt,
            "cas" => NativeModule::Cas,
            "latex" => NativeModule::Latex,
            _ => return None,
        };
        if !segs.is_empty() {
            return None;
        }
        // Same bar as the static checker: an explicit unaliased import.
        if !src
            .lines()
            .any(|line| line.trim() == format!("import {head}"))
        {
            return None;
        }
        let items: Vec<Value> = native_registry::members(module)
            .map(|signature| {
                json!({
                    "label": signature.name,
                    "kind": if signature.kind == MemberKind::Constant { 21 } else { 3 },
                    "detail": signature.signature(),
                    "documentation": signature.doc,
                })
            })
            .collect();
        Some(items)
    }

    fn document_symbols(&self, params: &Value) -> Value {
        let Some((src, module)) = self.doc_and_module(params) else {
            return json!([]);
        };
        let map = SourceMap::new(src);
        let mut out = Vec::new();
        for decl in &module.decls {
            if let Some((name, kind)) = symbol_of(decl) {
                let (sl, sc) = map.locate(decl.span.start);
                let (el, ec) = map.locate(decl.span.end);
                out.push(json!({
                    "name": name,
                    "kind": symbol_kind(kind),
                    "range": range_json(sl, sc, el, ec),
                    "selectionRange": range_json(sl, sc, sl, sc),
                }));
            }
        }
        json!(out)
    }

    /// Design-time IntelliSense for a dynamic `config` (§5.15): when the cursor
    /// follows a `<var>.<seg>.…` chain and `<var>` is (or, for a sole config,
    /// plausibly is) a config instance, read the config's declared YAML/JSON
    /// `source` file and offer the keys at the typed dot-path.
    fn config_field_completion(&self, params: &Value) -> Option<Vec<Value>> {
        let uri = params["textDocument"]["uri"].as_str()?;
        let src = self.docs.get(uri)?;
        let offset = position_to_offset(src, params["position"].clone()) as usize;
        let (head, segs) = member_chain_before(src, offset)?;
        let root = project_root(uri)?;
        let configs = scan_config_sources(&root);
        if configs.is_empty() {
            return None;
        }
        // The doc often does NOT parse mid-edit (the trailing `x.` is a syntax
        // error), so parsing is best-effort: on failure we still fall back to the
        // sole config in the project.
        let module = parser::parse(src).ok();
        let cfg_name = module
            .as_ref()
            .and_then(|m| resolve_config_var(m, &head, &configs))
            .or_else(|| {
                // Fallback (doc unparseable mid-edit, or the var is a local like
                // `cfg = load_config()`): a SOLE project config — but only for a
                // config-ish variable name, so we never offer config keys after an
                // unrelated `x.`/`response.` chain.
                if configs.len() != 1 {
                    return None;
                }
                let (name, _) = configs.iter().next()?;
                let h = head.to_ascii_lowercase();
                let ok = matches!(h.as_str(), "cfg" | "config" | "conf" | "settings")
                    || h == name.to_ascii_lowercase()
                    || h.ends_with("config")
                    || h.ends_with("cfg");
                if ok {
                    Some(name.clone())
                } else {
                    None
                }
            })?;
        let text = std::fs::read_to_string(configs.get(&cfg_name)?).ok()?;
        let tree = parse_config_keys(&text);
        let node = walk_keys(&tree, &segs)?;
        let items: Vec<Value> = node
            .children
            .keys()
            .map(|k| json!({"label": k, "kind": 5, "detail": format!("{cfg_name} config")}))
            .collect();
        if items.is_empty() {
            None
        } else {
            Some(items)
        }
    }

    /// `textDocument/semanticTokens/full` — a bounded, layout-aware pass over
    /// the REAL lexer's token stream. Emits only what the TextMate grammar
    /// cannot resolve exactly (declaration names, signature parameters,
    /// effect-row capabilities, decorators); strings, keywords, and numbers
    /// are deliberately left to the grammar so its finer escape/interpolation
    /// scopes are never overridden by a flat semantic token. Positions and
    /// lengths are UTF-16 code units (the LSP default encoding) — Sema
    /// sources legitimately carry Unicode math, so byte columns would drift.
    fn semantic_tokens(&self, params: &Value) -> Value {
        let Some(uri) = params["textDocument"]["uri"].as_str() else {
            return Value::Null;
        };
        let Some(src) = self.docs.get(uri) else {
            return Value::Null;
        };
        let Ok(tokens) = lexer::lex(src) else {
            // A document that does not lex gets diagnostics, not tokens.
            return json!({"data": []});
        };
        let spans = semantic_spans(&tokens);
        json!({"data": encode_semantic_tokens(src, spans)})
    }
}

/// A nested key tree extracted from a YAML/JSON config source (keys only).
#[derive(Default)]
struct KeyNode {
    children: std::collections::BTreeMap<String, KeyNode>,
}

/// The `head.seg.seg.` member chain immediately before the cursor, if any:
/// (head ident, fully-typed intermediate segments). The partial segment after
/// the last dot is dropped — the client filters completions by it.
fn member_chain_before(src: &str, offset: usize) -> Option<(String, Vec<String>)> {
    let end = offset.min(src.len());
    let line_start = src[..end].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let prefix = &src[line_start..end];
    let run: String = prefix
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.')
        .collect();
    let tok: String = run.chars().rev().collect();
    if !tok.contains('.') {
        return None;
    }
    let parts: Vec<&str> = tok.split('.').collect();
    let head = parts[0];
    if head.is_empty()
        || !head
            .chars()
            .next()
            .map(|c| c.is_alphabetic() || c == '_')
            .unwrap_or(false)
    {
        return None;
    }
    let segs = parts[1..parts.len() - 1]
        .iter()
        .map(|s| s.to_string())
        .collect();
    Some((head.to_string(), segs))
}

/// Walk up from the edited file to the project root (the dir with `sema.toml`).
fn project_root(uri: &str) -> Option<std::path::PathBuf> {
    let path = uri.strip_prefix("file://").unwrap_or(uri);
    let mut dir = std::path::Path::new(path).parent();
    while let Some(d) = dir {
        if d.join("sema.toml").is_file() {
            return Some(d.to_path_buf());
        }
        dir = d.parent();
    }
    None
}

/// Scan `root/src` (recursively) for `config` declarations, mapping each config
/// type name to its first declared YAML/JSON file source (resolved under root).
fn scan_config_sources(
    root: &std::path::Path,
) -> std::collections::HashMap<String, std::path::PathBuf> {
    let mut out = std::collections::HashMap::new();
    let mut stack = vec![root.join("src")];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().map(|x| x == "sema").unwrap_or(false) {
                let Ok(text) = std::fs::read_to_string(&p) else {
                    continue;
                };
                let Ok(module) = parser::parse(&text) else {
                    continue;
                };
                for decl in &module.decls {
                    if let DeclKind::Suite(s) = &decl.kind {
                        if s.kw == SuiteKind::Config {
                            if let Some(rel) = config_source_path(&s.body) {
                                out.insert(s.name.clone(), root.join(rel));
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// The first `source yaml|json "<path>"` literal in a config body.
fn config_source_path(body: &[sema_core::ast::Stmt]) -> Option<String> {
    for stmt in body {
        if let StmtKind::Directive { name, args, .. } = &stmt.kind {
            if name == &Directive::Source {
                let kind = match args.first().map(|e| &e.kind) {
                    Some(ExprKind::Name(n)) => n.as_str(),
                    _ => "",
                };
                if (kind == "yaml" || kind == "json") && args.len() >= 2 {
                    if let ExprKind::Lit(Lit::Str(p)) = &args[1].kind {
                        return Some(p.clone());
                    }
                }
            }
        }
    }
    None
}

/// Resolve a variable to a config type via a function parameter typed as a config.
fn resolve_config_var(
    module: &Module,
    head: &str,
    configs: &std::collections::HashMap<String, std::path::PathBuf>,
) -> Option<String> {
    for decl in &module.decls {
        let DeclKind::Def(f) = &decl.kind else {
            continue;
        };
        for p in &f.params {
            if p.name == head {
                if let Some(n) = p.ty.as_ref().and_then(type_name) {
                    if configs.contains_key(&n) {
                        return Some(n);
                    }
                }
            }
        }
    }
    None
}

fn type_name(t: &sema_core::ast::Type) -> Option<String> {
    match &t.kind {
        TypeKind::Named { path, .. } => path.last().cloned(),
        _ => None,
    }
}

fn parse_config_keys(text: &str) -> KeyNode {
    if text.trim_start().starts_with('{') {
        parse_json_keys(text)
    } else {
        parse_yaml_keys(text)
    }
}

fn node_at<'a>(root: &'a mut KeyNode, path: &[String]) -> &'a mut KeyNode {
    let mut cur = root;
    for k in path {
        cur = cur.children.entry(k.clone()).or_default();
    }
    cur
}

/// Indentation-based YAML key-tree scan (keys only; list items/values ignored).
fn parse_yaml_keys(text: &str) -> KeyNode {
    let mut root = KeyNode::default();
    let mut path: Vec<String> = Vec::new();
    let mut indents: Vec<usize> = Vec::new();
    for raw in text.lines() {
        let line = strip_yaml_comment(raw);
        if line.trim().is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim_start();
        if trimmed.starts_with('-') {
            continue;
        }
        let Some(colon) = trimmed.find(':') else {
            continue;
        };
        let key = trimmed[..colon]
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .to_string();
        if key.is_empty() {
            continue;
        }
        while indents.last().map(|&i| i >= indent).unwrap_or(false) {
            indents.pop();
            path.pop();
        }
        node_at(&mut root, &path)
            .children
            .entry(key.clone())
            .or_default();
        path.push(key);
        indents.push(indent);
    }
    root
}

fn strip_yaml_comment(line: &str) -> &str {
    if line.trim_start().starts_with('#') {
        return "";
    }
    match line.find(" #") {
        Some(i) => &line[..i],
        None => line,
    }
}

/// Minimal JSON object-key-tree scan (brace/quote aware; keys only).
fn parse_json_keys(text: &str) -> KeyNode {
    let mut root = KeyNode::default();
    let mut path: Vec<String> = Vec::new();
    let bytes = text.as_bytes();
    let mut pending: Option<String> = None;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] as char {
            '"' => {
                let (s, ni) = read_json_string(bytes, i);
                pending = Some(s);
                i = ni;
                continue;
            }
            ':' => {
                if let Some(k) = pending.take() {
                    node_at(&mut root, &path)
                        .children
                        .entry(k.clone())
                        .or_default();
                    let mut j = i + 1;
                    while j < bytes.len() && (bytes[j] as char).is_whitespace() {
                        j += 1;
                    }
                    if j < bytes.len() && bytes[j] as char == '{' {
                        path.push(k);
                        i = j + 1;
                        continue;
                    }
                }
            }
            '}' => {
                path.pop();
            }
            _ => {}
        }
        i += 1;
    }
    root
}

fn read_json_string(bytes: &[u8], start: usize) -> (String, usize) {
    let mut i = start + 1;
    let mut s = String::new();
    while i < bytes.len() {
        let c = bytes[i] as char;
        if c == '\\' && i + 1 < bytes.len() {
            s.push(bytes[i + 1] as char);
            i += 2;
            continue;
        }
        if c == '"' {
            i += 1;
            break;
        }
        s.push(c);
        i += 1;
    }
    (s, i)
}

fn walk_keys<'a>(tree: &'a KeyNode, segs: &[String]) -> Option<&'a KeyNode> {
    let mut cur = tree;
    for s in segs {
        cur = cur.children.get(s)?;
    }
    Some(cur)
}

/// (name, LSP CompletionItemKind) for a declaration.
fn symbol_of(decl: &Decl) -> Option<(String, u32)> {
    Some(match &decl.kind {
        DeclKind::Def(d) => (d.name.clone(), 3), // Function
        DeclKind::Agent(a) => (a.callable.name.clone(), 3),
        DeclKind::Circuit(c) => (c.callable.name.clone(), 3),
        DeclKind::Struct(s) => (s.name.clone(), 22), // Struct
        DeclKind::Enum(e) => (e.name.clone(), 13),   // Enum
        DeclKind::Trait(t) => (t.name.clone(), 8),   // Interface
        DeclKind::Model { name, .. } => (name.clone(), 6), // Variable-ish
        DeclKind::Suite(s) => (s.name.clone(), 7),   // Class-ish
        DeclKind::Provide(d) => (d.name.clone(), 3),
        DeclKind::Operator(o) => (format!("operator {}", o.op), 24),
        DeclKind::Bridge(b) => (b.name.clone(), 9), // Module
        DeclKind::Test { name, .. } => (format!("test {name}"), 3),
        DeclKind::Equation(eq) => (eq.name.clone(), 3), // Function
        // Constant-ish (14): a theorem names a fixed proposition, not a callable.
        DeclKind::Theorem(theorem) => (theorem.name.clone(), 14),
        _ => return None,
    })
}

/// Maps CompletionItemKind-ish codes onto DocumentSymbol kinds.
fn symbol_kind(completion_kind: u32) -> u32 {
    match completion_kind {
        3 => 12,  // Function
        22 => 23, // Struct
        13 => 10, // Enum
        8 => 11,  // Interface
        9 => 2,   // Module
        24 => 25, // Operator
        _ => 13,  // Variable
    }
}

fn hover_text(decl: &Decl) -> Option<String> {
    match &decl.kind {
        DeclKind::Def(d) => {
            let sem = d.body.iter().find_map(|s| match &s.kind {
                StmtKind::Sem { text, .. } => Some(text.clone()),
                _ => None,
            });
            let params: Vec<String> = d
                .params
                .iter()
                .map(|p| p.name.clone())
                .collect();
            let mut text = format!("```sema\ndef {}({})\n```", d.name, params.join(", "));
            if let Some(s) = sem {
                text.push_str(&format!("\n\n*{s}*"));
            }
            Some(text)
        }
        DeclKind::Agent(a) => Some(format!(
            "```sema\nagent {}({})\n```\n\nTyped bounded model actor; effects are derived from its model and tools.",
            a.callable.name,
            a.callable.params.iter().map(|p| p.name.clone()).collect::<Vec<_>>().join(", ")
        )),
        DeclKind::Circuit(c) => Some(format!(
            "```sema\ncircuit {}({})\n```\n\nDurable resumable orchestration.",
            c.callable.name,
            c.callable.params.iter().map(|p| p.name.clone()).collect::<Vec<_>>().join(", ")
        )),
        DeclKind::Struct(s) => {
            let sem = s.items.iter().find_map(|st| match &st.kind {
                StmtKind::Sem { text, .. } => Some(text.clone()),
                _ => None,
            });
            let mut text = format!(
                "```sema\nstruct {}\n```\n\nFields: {}",
                s.name,
                s.fields
                    .iter()
                    .map(|f| f.name.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            if let Some(sm) = sem {
                text.push_str(&format!("\n\n*{sm}*"));
            }
            Some(text)
        }
        DeclKind::Suite(s) => Some(format!("```sema\n{} {}\n```", s.kw, s.name)),
        _ => None,
    }
}

fn diagnostic(map: &SourceMap, span: Span, message: &str) -> Value {
    let (sl, sc) = map.locate(span.start);
    let (el, ec) = map.locate(span.end.max(span.start + 1));
    json!({
        "range": range_json(sl, sc, el, ec),
        "severity": 1,
        "source": "sema",
        "message": message,
    })
}

fn range_json(sl: u32, sc: u32, el: u32, ec: u32) -> Value {
    // LSP is 0-based; SourceMap is 1-based.
    json!({
        "start": {"line": sl - 1, "character": sc - 1},
        "end": {"line": el - 1, "character": ec - 1},
    })
}

fn position_to_offset(src: &str, pos: Value) -> u32 {
    let line = pos["line"].as_u64().unwrap_or(0) as usize;
    let character = pos["character"].as_u64().unwrap_or(0) as usize;
    let mut offset = 0usize;
    for (i, l) in src.split('\n').enumerate() {
        if i == line {
            return (offset + character.min(l.len())) as u32;
        }
        offset += l.len() + 1;
    }
    offset as u32
}

fn span_contains(span: Span, offset: u32) -> bool {
    offset >= span.start && offset < span.end.max(span.start + 1)
}

/// Semantic-token legend (LSP 3.16 standard names, so stock themes style
/// them): the indices below are the `tokenTypes` positions.
const SEMANTIC_TOKEN_TYPES: &[&str] = &[
    "function",  // 0 — def/provide/agent/circuit/equation names
    "struct",    // 1 — struct names
    "enum",      // 2 — enum names
    "interface", // 3 — trait names
    "type",      // 4 — impl targets + suite (policy/monitor/…) names
    "parameter", // 5 — signature parameter names
    "namespace", // 6 — effect-row capability segments (!{fs.read, …})
    "decorator", // 7 — @name decorators
];

const SEM_FUNCTION: u32 = 0;
const SEM_STRUCT: u32 = 1;
const SEM_ENUM: u32 = 2;
const SEM_INTERFACE: u32 = 3;
const SEM_TYPE: u32 = 4;
const SEM_PARAMETER: u32 = 5;
const SEM_NAMESPACE: u32 = 6;
const SEM_DECORATOR: u32 = 7;

/// Soft suite keywords whose following identifier names a type-like
/// declaration (`policy Gate:`); gated on line-start position so ordinary
/// expressions using these words are never mislabeled.
const SEM_SUITE_WORDS: &[&str] = &[
    "policy",
    "monitor",
    "collector",
    "protocol",
    "template",
    "context",
    "config",
    "container",
    "component",
    "service",
    "worker",
    "event",
    "subscriber",
    "model",
];

/// Layout-aware single pass over the lexer's token stream collecting
/// (span, token-type) pairs for the legend above. Soft-keyword forms only
/// bind at line start (after NEWLINE/INDENT/DEDENT), mirroring the parser's
/// statement-position rule, so this never fires inside expressions.
fn semantic_spans(tokens: &[Token]) -> Vec<(Span, u32)> {
    let mut spans: Vec<(Span, u32)> = Vec::new();
    let mut line_start = true;
    let mut i = 0;
    while i < tokens.len() {
        let token = &tokens[i];
        let at_line_start = line_start;
        let is_layout = matches!(token.tok, Tok::Newline | Tok::Indent | Tok::Dedent);
        match &token.tok {
            Tok::At => {
                if let Some(next) = tokens.get(i + 1) {
                    if matches!(next.tok, Tok::Ident(_)) {
                        spans.push((next.span, SEM_DECORATOR));
                    }
                }
            }
            Tok::Kw(Kw::Def) => {
                if let Some(next) = tokens.get(i + 1) {
                    if matches!(next.tok, Tok::Ident(_)) {
                        spans.push((next.span, SEM_FUNCTION));
                        mark_parameters(tokens, i + 2, &mut spans);
                    }
                }
            }
            Tok::Kw(Kw::Struct) => mark_next_ident(tokens, i, SEM_STRUCT, &mut spans),
            Tok::Kw(Kw::Enum) => mark_next_ident(tokens, i, SEM_ENUM, &mut spans),
            Tok::Kw(Kw::Impl) => {
                // `impl Type:` / `impl Trait for Type:` — every named segment
                // up to the colon is type-like.
                let mut j = i + 1;
                while let Some(next) = tokens.get(j) {
                    match &next.tok {
                        Tok::Ident(_) => spans.push((next.span, SEM_TYPE)),
                        Tok::Colon | Tok::Newline => break,
                        _ => {}
                    }
                    j += 1;
                }
            }
            // Effect row `!{cap.op, …}`: capability path segments.
            Tok::Bang if matches!(tokens.get(i + 1).map(|t| &t.tok), Some(Tok::LBrace)) => {
                let mut j = i + 2;
                while let Some(next) = tokens.get(j) {
                    match &next.tok {
                        Tok::Ident(_) => spans.push((next.span, SEM_NAMESPACE)),
                        Tok::RBrace | Tok::Newline => break,
                        _ => {}
                    }
                    j += 1;
                }
            }
            Tok::Ident(word) if at_line_start => match word.as_str() {
                "trait" => mark_next_ident(tokens, i, SEM_INTERFACE, &mut spans),
                "agent" | "circuit" | "provide" | "equation" => {
                    if let Some(next) = tokens.get(i + 1) {
                        if matches!(next.tok, Tok::Ident(_)) {
                            spans.push((next.span, SEM_FUNCTION));
                            mark_parameters(tokens, i + 2, &mut spans);
                        }
                    }
                }
                word if SEM_SUITE_WORDS.contains(&word) => {
                    mark_next_ident(tokens, i, SEM_TYPE, &mut spans);
                }
                _ => {}
            },
            _ => {}
        }
        line_start = is_layout;
        i += 1;
    }
    spans
}

fn mark_next_ident(tokens: &[Token], i: usize, ty: u32, spans: &mut Vec<(Span, u32)>) {
    if let Some(next) = tokens.get(i + 1) {
        if matches!(next.tok, Tok::Ident(_)) {
            spans.push((next.span, ty));
        }
    }
}

/// Mark parameter names in the `(…)` group starting at `start` (if it is one):
/// an identifier directly followed by `:` at group depth 1, plus the bare
/// `*args` / `**kwargs` forms.
fn mark_parameters(tokens: &[Token], start: usize, spans: &mut Vec<(Span, u32)>) {
    // Skip generic type parameters `[T, U: Ord]` between name and `(`.
    let mut i = start;
    if matches!(tokens.get(i).map(|t| &t.tok), Some(Tok::LBracket)) {
        let mut depth = 0usize;
        while let Some(token) = tokens.get(i) {
            match token.tok {
                Tok::LBracket => depth += 1,
                Tok::RBracket => {
                    depth -= 1;
                    if depth == 0 {
                        i += 1;
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
    if !matches!(tokens.get(i).map(|t| &t.tok), Some(Tok::LParen)) {
        return;
    }
    let mut depth = 0usize;
    while let Some(token) = tokens.get(i) {
        match &token.tok {
            Tok::LParen | Tok::LBracket | Tok::LBrace => depth += 1,
            Tok::RParen | Tok::RBracket | Tok::RBrace => {
                depth -= 1;
                if depth == 0 {
                    return;
                }
            }
            Tok::Ident(_) if depth == 1 => {
                let named = matches!(tokens.get(i + 1).map(|t| &t.tok), Some(Tok::Colon));
                let starred = matches!(
                    tokens.get(i.wrapping_sub(1)).map(|t| &t.tok),
                    Some(Tok::Star | Tok::StarStar)
                );
                if named || starred {
                    spans.push((token.span, SEM_PARAMETER));
                }
            }
            _ => {}
        }
        i += 1;
    }
}

fn utf16_len(text: &str) -> u32 {
    text.chars().map(|c| c.len_utf16() as u32).sum()
}

/// Relative-encode (line, col, len, type, modifiers) quintuples per the LSP
/// semantic-token wire format, in UTF-16 code units.
fn encode_semantic_tokens(src: &str, mut spans: Vec<(Span, u32)>) -> Vec<u32> {
    spans.sort_by_key(|(span, _)| span.start);
    spans.dedup_by_key(|(span, _)| span.start);
    let map = SourceMap::new(src);
    let lines: Vec<&str> = src.split('\n').collect();
    let mut data = Vec::with_capacity(spans.len() * 5);
    let (mut prev_line, mut prev_col) = (0u32, 0u32);
    for (span, ty) in spans {
        let (line1, byte_col1) = map.locate(span.start);
        let line0 = line1 - 1;
        let Some(line_text) = lines.get(line0 as usize) else {
            continue;
        };
        let byte_col0 = (byte_col1 as usize - 1).min(line_text.len());
        let col = utf16_len(&line_text[..byte_col0]);
        let text = &src[span.start as usize..(span.end as usize).min(src.len())];
        let length = utf16_len(text);
        let (delta_line, delta_col) = if line0 == prev_line {
            (0, col - prev_col)
        } else {
            (line0 - prev_line, col)
        };
        data.extend([delta_line, delta_col, length, ty, 0]);
        prev_line = line0;
        prev_col = col;
    }
    data
}

fn initialize_result() -> Value {
    json!({
        "capabilities": {
            "textDocumentSync": 1, // full
            "hoverProvider": true,
            "completionProvider": {"triggerCharacters": ["."]},
            "documentSymbolProvider": true,
            "semanticTokensProvider": {
                "legend": {"tokenTypes": SEMANTIC_TOKEN_TYPES, "tokenModifiers": []},
                "full": true,
            },
        },
        "serverInfo": {"name": "sema-lsp", "version": env!("CARGO_PKG_VERSION")},
    })
}

fn send(v: &Value) {
    let body = v.to_string();
    let mut stdout = std::io::stdout().lock();
    let _ = write!(stdout, "Content-Length: {}\r\n\r\n{}", body.len(), body);
    let _ = stdout.flush();
}

fn read_message<R: Read>(reader: &mut R) -> Option<Value> {
    // Parse `Content-Length: N\r\n...\r\n\r\n<body>` framing byte-by-byte.
    let mut header = Vec::new();
    let mut buf = [0u8; 1];
    loop {
        if reader.read_exact(&mut buf).is_err() {
            return None;
        }
        header.push(buf[0]);
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
        if header.len() > 16 * 1024 {
            return None;
        }
    }
    let text = String::from_utf8_lossy(&header);
    let len: usize = text
        .lines()
        .find_map(|l| l.strip_prefix("Content-Length:"))
        .and_then(|v| v.trim().parse().ok())?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_token_positions_are_utf16_not_bytes() {
        // `🚀` is 4 UTF-8 bytes but 2 UTF-16 code units; `π` is 2 bytes / 1
        // unit. A span after them must report UTF-16 columns and lengths.
        let src = "π🚀 = mid\n";
        let start = src.find("mid").unwrap() as u32;
        let span = Span {
            start,
            end: start + 3,
        };
        let data = encode_semantic_tokens(src, vec![(span, SEM_FUNCTION)]);
        // Byte column would be 9 (2 + 4 + 3); UTF-16 column is 1 + 2 + 3 = 6.
        assert_eq!(data, vec![0, 6, 3, SEM_FUNCTION, 0]);

        // A marked span containing a non-BMP char reports UTF-16 length.
        let src = "x🚀y = 1\n";
        let span = Span { start: 0, end: 6 }; // bytes of `x🚀y`
        let data = encode_semantic_tokens(src, vec![(span, SEM_TYPE)]);
        assert_eq!(data, vec![0, 0, 4, SEM_TYPE, 0]);
    }
}
