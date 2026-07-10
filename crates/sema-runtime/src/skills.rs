//! Native skills + MCP (LANGUAGE §5.39).
//!
//! Skills and tools are first-class, with a tiny surface and full back-compat:
//!
//! - `skills.load(path)` / `skills.dir(path)` — load Markdown skills (YAML
//!   frontmatter + body, the de-facto format) as plain dicts. No new syntax.
//! - `skills.context([...])` — merge skills into one instruction block to inject
//!   into a model/prompt context.
//! - `skills.register(model, [...])` — attach skills to a model value's context.
//! - `mcp.tools(command)` — connect to an MCP server (stdio JSON-RPC), return its
//!   tool list; `mcp.call(command, tool, args)` — invoke one tool.
//! - `mcp.as_skills(command)` — expose an MCP server's tools *as skills*, so MCP
//!   and Markdown skills register through the exact same path.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::rc::Rc;

use sema_core::span::Span;

use crate::dict::DictVal;
use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::{ModelVal, Value};

/// Parse a Markdown skill: `---\n key: value ...\n---\n body`. Returns a dict
/// {name, description, instructions, source, <frontmatter keys...>}.
fn parse_skill(source: &str, text: &str) -> Value {
    let mut map: BTreeMap<String, Value> = BTreeMap::new();
    let (front, body) = split_frontmatter(text);
    for (k, v) in front {
        map.insert(k, Value::str(v));
    }
    map.entry("name".into())
        .or_insert_with(|| Value::str(default_name(source)));
    map.entry("description".into())
        .or_insert_with(|| Value::str(String::new()));
    map.insert("instructions".into(), Value::str(body.trim().to_string()));
    map.insert("source".into(), Value::str(source.to_string()));
    Value::dict(map)
}

fn default_name(source: &str) -> String {
    std::path::Path::new(source)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "skill".to_string())
}

fn split_frontmatter(text: &str) -> (Vec<(String, String)>, String) {
    let t = text.trim_start();
    if let Some(rest) = t.strip_prefix("---") {
        if let Some(end) = rest.find("\n---") {
            let front = &rest[..end];
            let body = &rest[end + 4..];
            let mut pairs = Vec::new();
            for line in front.lines() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if let Some((k, v)) = line.split_once(':') {
                    pairs.push((k.trim().to_string(), v.trim().trim_matches('"').to_string()));
                }
            }
            return (pairs, body.to_string());
        }
    }
    (Vec::new(), text.to_string())
}

/// Render a list of skill dicts into one instruction block for a model context.
fn skills_context(skills: &[Value]) -> String {
    let mut out = String::from("# Available skills\n");
    for s in skills {
        if let Value::Dict(d) = s {
            let d = d.borrow();
            let name = d.get("name").map(Value::text).unwrap_or_default();
            let desc = d.get("description").map(Value::text).unwrap_or_default();
            let instr = d.get("instructions").map(Value::text).unwrap_or_default();
            out.push_str(&format!("\n## {name}\n{desc}\n\n{instr}\n"));
        }
    }
    out
}

fn as_list(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::List(l)) => l.borrow().clone(),
        Some(other) => vec![other.clone()],
        None => Vec::new(),
    }
}

impl Interp {
    pub(crate) fn skills_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        match op {
            "load" => {
                let rel = args.first().map(Value::text).unwrap_or_default();
                let path = self.root.join(&rel);
                match std::fs::read_to_string(&path) {
                    Ok(text) => Ok(parse_skill(&rel, &text)),
                    Err(e) => self.err_at(ctx, span, "IoError", &format!("load skill {rel}: {e}")),
                }
            }
            "dir" => {
                let rel = args.first().map(Value::text).unwrap_or_default();
                let dir = self.root.join(&rel);
                let mut out = Vec::new();
                if let Ok(entries) = std::fs::read_dir(&dir) {
                    let mut paths: Vec<_> =
                        entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
                    paths.sort();
                    for p in paths {
                        if p.extension().map(|e| e == "md").unwrap_or(false) {
                            if let Ok(text) = std::fs::read_to_string(&p) {
                                let src = p
                                    .strip_prefix(&self.root)
                                    .unwrap_or(&p)
                                    .to_string_lossy()
                                    .to_string();
                                out.push(parse_skill(&src, &text));
                            }
                        }
                    }
                }
                Ok(Value::list(out))
            }
            "context" => Ok(Value::str(skills_context(&as_list(args.first())))),
            "register" => {
                // skills.register(model, skills) — attach the merged context to a
                // model value so its invocations carry the skills.
                let model = args.first().cloned().unwrap_or(Value::None);
                let skills = as_list(args.get(1));
                let context = skills_context(&skills);
                if let Value::Model(m) = &model {
                    let mut cfg = match &*m.config.borrow() {
                        Some(Value::Dict(d)) => d.borrow().clone(),
                        _ => DictVal::new(),
                    };
                    cfg.try_insert_string("skills_context".into(), Value::str(context))
                        .expect("model skills config is within dictionary limits");
                    cfg.try_insert_string("skills_count".into(), Value::Int(skills.len() as i64))
                        .expect("model skills config is within dictionary limits");
                    let new = ModelVal {
                        name: m.name.clone(),
                        id: m.id.clone(),
                        role: m.role.clone(),
                        config: RefCell::new(Some(Value::Dict(Rc::new(RefCell::new(cfg))))),
                    };
                    return Ok(Value::Model(Rc::new(new)));
                }
                Ok(model)
            }
            _ => self.err_at(ctx, span, "NameError", &format!("unknown skills.{op}")),
        }
    }

    fn mcp_session_mut(&mut self, id: usize) -> Option<&mut McpSession> {
        self.mcp_sessions.get_mut(id).and_then(|s| s.as_mut())
    }

    pub(crate) fn mcp_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        match op {
            "tools" => {
                // Session handle (Int) → reuse the open connection; else one-shot.
                if let Some(Value::Int(id)) = args.first() {
                    let id = *id as usize;
                    return match self.mcp_session_mut(id).map(|s| s.tools()) {
                        Some(Ok(t)) => Ok(t),
                        Some(Err(e)) => self.err_at(ctx, span, "McpError", &e),
                        None => self.err_at(
                            ctx,
                            span,
                            "McpError",
                            &format!("no open MCP session #{id}"),
                        ),
                    };
                }
                let cmd = args.first().map(Value::text).unwrap_or_default();
                match mcp_list_tools(&self.root, &cmd) {
                    Ok(tools) => Ok(tools),
                    Err(e) => self.err_at(ctx, span, "McpError", &e),
                }
            }
            "connect" => {
                // Open a persistent session; return its handle id (§5.42).
                let cmd = args.first().map(Value::text).unwrap_or_default();
                match McpSession::connect(&self.root, &cmd) {
                    Ok(s) => {
                        let id = self.mcp_sessions.len();
                        self.mcp_sessions.push(Some(s));
                        Ok(Value::Int(id as i64))
                    }
                    Err(e) => self.err_at(ctx, span, "McpError", &format!("connect {cmd}: {e}")),
                }
            }
            "close" => {
                if let Some(Value::Int(id)) = args.first() {
                    let id = *id as usize;
                    if let Some(slot) = self.mcp_sessions.get_mut(id) {
                        if let Some(s) = slot.take() {
                            s.close();
                        }
                    }
                }
                Ok(Value::None)
            }
            "call" => {
                // Session handle (Int) → reuse; else one-shot spawn (back-compat).
                if let Some(Value::Int(id)) = args.first() {
                    let id = *id as usize;
                    let tool = args.get(1).map(Value::text).unwrap_or_default();
                    let arg_json = match encode_mcp_args(args.get(2)) {
                        Ok(encoded) => encoded,
                        Err(error) => return self.err_at(ctx, span, "JsonError", &error),
                    };
                    return match self.mcp_session_mut(id).map(|s| s.call(&tool, &arg_json)) {
                        Some(Ok(v)) => Ok(v),
                        Some(Err(e)) => self.err_at(ctx, span, "McpError", &e),
                        None => self.err_at(
                            ctx,
                            span,
                            "McpError",
                            &format!("no open MCP session #{id}"),
                        ),
                    };
                }
                let cmd = args.first().map(Value::text).unwrap_or_default();
                let tool = args.get(1).map(Value::text).unwrap_or_default();
                let arg_json = match encode_mcp_args(args.get(2)) {
                    Ok(encoded) => encoded,
                    Err(error) => return self.err_at(ctx, span, "JsonError", &error),
                };
                match mcp_call_tool(&self.root, &cmd, &tool, &arg_json) {
                    Ok(v) => Ok(v),
                    Err(e) => self.err_at(ctx, span, "McpError", &e),
                }
            }
            "as_skills" => {
                // Expose an MCP server's tools as skill dicts, so they register
                // through the same skills.register path (uniform surface).
                let cmd = args.first().map(Value::text).unwrap_or_default();
                let tools = mcp_list_tools(&self.root, &cmd).map_err(|e| {
                    crate::errors::Flow::Error(crate::errors::RtError::new("McpError", &e))
                })?;
                let mut out = Vec::new();
                if let Value::List(items) = &tools {
                    for t in items.borrow().iter() {
                        if let Value::Dict(d) = t {
                            let d = d.borrow();
                            let name = d.get("name").map(Value::text).unwrap_or_default();
                            let desc = d.get("description").map(Value::text).unwrap_or_default();
                            let mut m: BTreeMap<String, Value> = BTreeMap::new();
                            m.insert("name".into(), Value::str(format!("mcp:{name}")));
                            m.insert("description".into(), Value::str(desc.clone()));
                            m.insert(
                                "instructions".into(),
                                Value::str(format!("MCP tool `{name}` ({cmd}): {desc}")),
                            );
                            m.insert("source".into(), Value::str(format!("mcp://{cmd}")));
                            out.push(Value::dict(m));
                        }
                    }
                }
                Ok(Value::list(out))
            }
            _ => self.err_at(ctx, span, "NameError", &format!("unknown mcp.{op}")),
        }
    }
}

fn encode_mcp_args(value: Option<&Value>) -> Result<String, String> {
    value.map_or_else(
        || Ok("{}".to_string()),
        |value| {
            crate::value::reject_rational_boundary(value, "MCP JSON-RPC")?;
            crate::value::reject_typed_map_boundary(value, "MCP JSON-RPC")?;
            crate::json::try_to_json(value).map_err(|error| error.to_string())
        },
    )
}

// ---- minimal MCP stdio JSON-RPC client ------------------------------------

fn spawn(root: &std::path::Path, cmd: &str) -> Result<std::process::Child, String> {
    let parts: Vec<&str> = cmd.split_whitespace().collect();
    let (prog, rest) = parts.split_first().ok_or("empty mcp command")?;
    std::process::Command::new(prog)
        .args(rest)
        .current_dir(root) // relative script paths resolve against the project
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("spawn {prog}: {e}"))
}

/// Run the MCP initialize handshake and return the parsed result of `method`.
fn mcp_rpc(root: &std::path::Path, cmd: &str, method: &str, params: &str) -> Result<Value, String> {
    let mut child = spawn(root, cmd)?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let mut reader = BufReader::new(stdout);

    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"sema","version":"0.1"}}}"#;
    let call = format!(r#"{{"jsonrpc":"2.0","id":2,"method":"{method}","params":{params}}}"#);
    writeln!(stdin, "{init}").map_err(|e| e.to_string())?;
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .map_err(|e| e.to_string())?;
    writeln!(stdin, "{call}").map_err(|e| e.to_string())?;
    stdin.flush().ok();

    // Read line-delimited JSON responses until we see id==2.
    let mut result = Value::None;
    let mut line = String::new();
    for _ in 0..64 {
        line.clear();
        if reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(v) = crate::json::parse(trimmed) {
            if let Value::Dict(d) = &v {
                let is_target = d.borrow().get("id").and_then(|i| i.as_f64()) == Some(2.0);
                if is_target {
                    result = d.borrow().get("result").cloned().unwrap_or(Value::None);
                    break;
                }
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    crate::value::reject_rational_boundary(&result, "MCP JSON-RPC")?;
    crate::value::reject_typed_map_boundary(&result, "MCP JSON-RPC")?;
    Ok(result)
}

fn mcp_list_tools(root: &std::path::Path, cmd: &str) -> Result<Value, String> {
    let result = mcp_rpc(root, cmd, "tools/list", "{}")?;
    if let Value::Dict(d) = &result {
        if let Some(tools) = d.borrow().get("tools") {
            return Ok(tools.clone());
        }
    }
    Ok(Value::list(Vec::new()))
}

fn mcp_call_tool(
    root: &std::path::Path,
    cmd: &str,
    tool: &str,
    arg_json: &str,
) -> Result<Value, String> {
    let params = format!(r#"{{"name":"{tool}","arguments":{arg_json}}}"#);
    mcp_rpc(root, cmd, "tools/call", &params)
}

// ---- persistent MCP session (§5.42) ---------------------------------------

/// A live MCP server connection kept open across many `tools/call`s — no
/// per-call spawn. Held in the interpreter's session registry; the child is
/// killed on `close` (or when the registry drops at program end).
pub struct McpSession {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    reader: BufReader<std::process::ChildStdout>,
    next_id: u64,
}

impl McpSession {
    /// Spawn a server, run the initialize handshake, and return the session.
    pub fn connect(root: &std::path::Path, cmd: &str) -> Result<McpSession, String> {
        let mut child = spawn(root, cmd)?;
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let mut reader = BufReader::new(stdout);
        let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"sema","version":"0.1"}}}"#;
        writeln!(stdin, "{init}").map_err(|e| e.to_string())?;
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
        )
        .map_err(|e| e.to_string())?;
        stdin.flush().ok();
        read_result(&mut reader, 1)?; // consume the initialize response
        Ok(McpSession {
            child,
            stdin,
            reader,
            next_id: 2,
        })
    }

    fn rpc(&mut self, method: &str, params: &str) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        writeln!(
            self.stdin,
            r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#
        )
        .map_err(|e| e.to_string())?;
        self.stdin.flush().ok();
        read_result(&mut self.reader, id)
    }

    pub fn tools(&mut self) -> Result<Value, String> {
        let result = self.rpc("tools/list", "{}")?;
        if let Value::Dict(d) = &result {
            if let Some(tools) = d.borrow().get("tools") {
                return Ok(tools.clone());
            }
        }
        Ok(Value::list(Vec::new()))
    }

    pub fn call(&mut self, tool: &str, arg_json: &str) -> Result<Value, String> {
        let params = format!(r#"{{"name":"{tool}","arguments":{arg_json}}}"#);
        self.rpc("tools/call", &params)
    }

    pub fn close(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Read line-delimited JSON-RPC responses until the one matching `id`.
fn read_result<R: BufRead>(reader: &mut R, id: u64) -> Result<Value, String> {
    let mut line = String::new();
    for _ in 0..1024 {
        line.clear();
        if reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Err("mcp server closed the stream".into());
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(Value::Dict(d)) = crate::json::parse(trimmed) {
            if d.borrow().get("id").and_then(|i| i.as_f64()) == Some(id as f64) {
                let result = d.borrow().get("result").cloned().unwrap_or(Value::None);
                crate::value::reject_rational_boundary(&result, "MCP JSON-RPC")?;
                crate::value::reject_typed_map_boundary(&result, "MCP JSON-RPC")?;
                return Ok(result);
            }
        }
    }
    Err("no matching MCP response".into())
}

#[cfg(test)]
mod tests {
    use num_bigint::BigInt;

    use super::*;

    #[test]
    fn mcp_json_rpc_rejects_outbound_and_inbound_rationals() {
        let rational = Value::rational(BigInt::from(1), BigInt::from(2)).unwrap();
        let outbound = Value::dict(BTreeMap::from([("value".to_string(), rational)]));
        let error = encode_mcp_args(Some(&outbound)).unwrap_err();
        assert!(
            error.contains("does not understand exact rational"),
            "{error}"
        );

        let response = b"{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"$sema.codec\":1,\"$sema.type\":\"rational\",\"$sema.value\":{\"numerator\":\"1\",\"denominator\":\"2\"}}}\n";
        let error = read_result(&mut &response[..], 7).unwrap_err();
        assert!(
            error.contains("does not understand exact rational"),
            "{error}"
        );

        let mut typed = crate::dict::DictVal::new();
        typed
            .try_insert(Value::Int(1), Value::str("value"))
            .unwrap();
        let typed = Value::Dict(Rc::new(RefCell::new(typed)));
        let error = encode_mcp_args(Some(&typed)).unwrap_err();
        assert!(error.contains("string-keyed"), "{error}");

        let response = b"{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"$sema.codec\":2,\"$sema.type\":\"map\",\"$sema.value\":[[[\"int\",1],\"value\"]]}}\n";
        let error = read_result(&mut &response[..], 7).unwrap_err();
        assert!(error.contains("string-keyed"), "{error}");
    }
}
