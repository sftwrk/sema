//! Minimal LSP server over stdio: diagnostics (lex/parse), hover (`sem`
//! descriptors + signatures), completion (keywords + document symbols),
//! and documentSymbol. Spawned by editors as `sema-lsp` or `sema lsp --stdio`.

use std::collections::HashMap;
use std::io::{Read, Write};

use serde_json::{json, Value};

use sema_core::ast::{Decl, DeclKind, Module, StmtKind};
use sema_core::parser;
use sema_core::span::{SourceMap, Span};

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
            "mut",
            "import",
            "from",
            "pass",
            "require",
            "ensure",
            "check",
            "invariant",
            "sem",
            "budget",
            "simulate",
            "stream",
            "policy",
            "monitor",
            "supervise",
            "event",
            "subscriber",
            "emit",
            "template",
            "model",
            "assure",
            "test",
            "service",
            "worker",
            "collector",
            "container",
            "component",
            "provide",
            "inject",
            "config",
            "args",
            "protocol",
            "bridge",
            "parallel",
            "spawn",
            "scope",
            "validate",
            "semantics",
            "breakpoint",
            "operator",
            "native",
            "ported",
            "pub",
            "loop",
            "until",
            "max_iters",
            "meter",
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
        json!(items)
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

fn initialize_result() -> Value {
    json!({
        "capabilities": {
            "textDocumentSync": 1, // full
            "hoverProvider": true,
            "completionProvider": {"triggerCharacters": ["."]},
            "documentSymbolProvider": true,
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
