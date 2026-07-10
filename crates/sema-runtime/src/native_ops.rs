//! Real implementations of the effect namespaces (§3.6) — `path`, `fs`, `env`,
//! `memory`, `proc`, `net`, `code`, `ui`. These replace the tier-0 stubs that
//! journaled an effect and returned a default; each now performs the actual
//! operation with the Rust standard library (zero external deps). The effect is
//! still journaled for observability, and policy gating happens at the function
//! entry (`check_effects`) plus, for `net`, per-endpoint (`check_endpoint`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::Value;

fn s(args: &[Value], i: usize) -> String {
    args.get(i).map(|v| v.display()).unwrap_or_default()
}

fn dict(pairs: Vec<(&str, Value)>) -> Value {
    let mut m = BTreeMap::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v);
    }
    Value::Dict(Rc::new(RefCell::new(m)))
}

/// The dict at argument `i`, if present (for HTTP option bags).
fn dict_at(args: &[Value], i: usize) -> Option<Rc<RefCell<BTreeMap<String, Value>>>> {
    match args.get(i) {
        Some(Value::Dict(d)) => Some(d.clone()),
        _ => None,
    }
}

/// The list at argument `i` as owned values (for db bind parameters).
fn list_at(args: &[Value], i: usize) -> Vec<Value> {
    match args.get(i) {
        Some(Value::List(l)) => l.borrow().clone(),
        _ => Vec::new(),
    }
}

/// Map a Sema value to a SQLite bind value.
fn to_sql(v: &Value) -> rusqlite::types::Value {
    use rusqlite::types::Value as Sv;
    match v {
        Value::None => Sv::Null,
        Value::Bool(b) => Sv::Integer(*b as i64),
        Value::Int(i) => Sv::Integer(*i),
        Value::Float(f) => Sv::Real(*f),
        other => Sv::Text(other.display()),
    }
}

/// Map a SQLite column value back to a Sema value.
fn from_sql(v: rusqlite::types::ValueRef) -> Value {
    use rusqlite::types::ValueRef as Vr;
    match v {
        Vr::Null => Value::None,
        Vr::Integer(i) => Value::Int(i),
        Vr::Real(f) => Value::Float(f),
        Vr::Text(t) => Value::str(String::from_utf8_lossy(t).to_string()),
        Vr::Blob(b) => Value::str(String::from_utf8_lossy(b).to_string()),
    }
}

/// Run a SELECT and return each row as a dict of column→value.
fn query_rows(
    conn: &rusqlite::Connection,
    sql: &str,
    binds: &[rusqlite::types::Value],
) -> Result<Value, String> {
    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let rows = stmt
        .query_map(rusqlite::params_from_iter(binds.iter()), |row| {
            let mut m = BTreeMap::new();
            for (i, name) in cols.iter().enumerate() {
                m.insert(name.clone(), from_sql(row.get_ref(i)?));
            }
            Ok(Value::Dict(Rc::new(RefCell::new(m))))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(Value::list(out))
}

/// Lexically normalize a path (resolve `.` and `..` without touching the disk).
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn jail_path(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return Err(format!("absolute path is outside the project root: {rel}"));
    }
    let root = normalize(root);
    let full = normalize(&root.join(rel_path));
    if !full.starts_with(&root) {
        return Err(format!("path escapes the project root: {rel}"));
    }
    Ok(full)
}

/// Last path segment of a command / executable path (both separators).
fn cmd_basename(s: &str) -> String {
    s.rsplit(['/', '\\']).next().unwrap_or(s).to_string()
}

/// Danger-floor: writes to governance/audit state are forbidden under any posture
/// (agent-harness/sema-governance-integration.md §3A). Matches a project-relative
/// path against protected prefixes.
fn protected_write_reason(rel: &str) -> Option<String> {
    let norm = rel.replace('\\', "/");
    let norm = norm.trim_start_matches("./");
    for prot in [
        ".git",
        ".agents",
        ".codex",
        ".claude",
        ".sema/journal.jsonl",
        ".sema/.policy-version-floor",
    ] {
        if norm == prot
            || norm.starts_with(&format!("{prot}/"))
            || norm.contains(&format!("/{prot}/"))
            || norm.ends_with(&format!("/{prot}"))
        {
            return Some(format!(
                "danger floor: writes under '{prot}' are forbidden (governance/audit state)"
            ));
        }
    }
    None
}

impl Interp {
    pub(crate) fn project_path(&self, rel: &str) -> Result<PathBuf, String> {
        jail_path(&self.root, rel)
    }

    /// Deny a subprocess whose program (or `sh -c` first token) is on the active
    /// posture's command denylist. Empty denylist (ungoverned) => always None.
    pub(crate) fn denied_command_reason(&self, program: &str, argv: &[String]) -> Option<String> {
        if self.root_denied_commands.is_empty() {
            return None;
        }
        let mut candidates = vec![cmd_basename(program)];
        if matches!(
            cmd_basename(program).as_str(),
            "sh" | "bash" | "zsh" | "dash"
        ) {
            if let Some(pos) = argv.iter().position(|a| a == "-c") {
                if let Some(cmd) = argv.get(pos + 1) {
                    if let Some(tok) = cmd.split_whitespace().next() {
                        candidates.push(cmd_basename(tok));
                    }
                }
            }
        }
        for c in &candidates {
            if self.root_denied_commands.iter().any(|d| d == c) {
                return Some(format!(
                    "command '{c}' is denied by the active Cortex posture"
                ));
            }
        }
        None
    }

    // --- path: pure path algebra (§3.6) --------------------------------------
    pub(crate) fn path_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        match op {
            "join" => {
                let mut p = PathBuf::new();
                for a in &args {
                    p.push(a.display());
                }
                Ok(Value::str(p.to_string_lossy().to_string()))
            }
            "basename" | "name" | "file_name" => {
                let p = s(&args, 0);
                Ok(Value::str(
                    Path::new(&p)
                        .file_name()
                        .map(|x| x.to_string_lossy().to_string())
                        .unwrap_or_default(),
                ))
            }
            "dirname" | "parent" => {
                let p = s(&args, 0);
                Ok(Value::str(
                    Path::new(&p)
                        .parent()
                        .map(|x| x.to_string_lossy().to_string())
                        .unwrap_or_default(),
                ))
            }
            "extension" | "ext" => {
                let p = s(&args, 0);
                Ok(Value::str(
                    Path::new(&p)
                        .extension()
                        .map(|x| x.to_string_lossy().to_string())
                        .unwrap_or_default(),
                ))
            }
            "stem" | "file_stem" => {
                let p = s(&args, 0);
                Ok(Value::str(
                    Path::new(&p)
                        .file_stem()
                        .map(|x| x.to_string_lossy().to_string())
                        .unwrap_or_default(),
                ))
            }
            "with_extension" => {
                let p = s(&args, 0);
                let ext = s(&args, 1);
                Ok(Value::str(
                    Path::new(&p)
                        .with_extension(ext)
                        .to_string_lossy()
                        .to_string(),
                ))
            }
            "is_absolute" => Ok(Value::Bool(Path::new(&s(&args, 0)).is_absolute())),
            "is_relative" => Ok(Value::Bool(!Path::new(&s(&args, 0)).is_absolute())),
            "normalize" => Ok(Value::str(
                normalize(Path::new(&s(&args, 0)))
                    .to_string_lossy()
                    .to_string(),
            )),
            "components" | "split" => {
                let p = s(&args, 0);
                let parts: Vec<Value> = Path::new(&p)
                    .components()
                    .map(|c| Value::str(c.as_os_str().to_string_lossy().to_string()))
                    .collect();
                Ok(Value::list(parts))
            }
            "exists" => {
                let rel = s(&args, 0);
                let full = match self.project_path(&rel) {
                    Ok(path) => path,
                    Err(e) => return self.err_at(ctx, span, "Denied", &e),
                };
                Ok(Value::Bool(full.exists()))
            }
            // Security predicates kept from the original surface.
            "is_relative_to" => {
                let p = s(&args, 0);
                let base = s(&args, 1);
                Ok(Value::Bool(p.starts_with(&base) && !p.contains("..")))
            }
            "contains_parent_ref" => {
                let p = s(&args, 0);
                Ok(Value::Bool(p.split(['/', '\\']).any(|seg| seg == "..")))
            }
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'path.{op}'"),
            ),
        }
    }

    // --- fs: real filesystem, rooted at the project (§3.6) -------------------
    pub(crate) fn fs_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        self.journal.record("effect", &[("op", format!("fs.{op}"))]);
        let rel = s(&args, 0);
        let full = match self.project_path(&rel) {
            Ok(path) => path,
            Err(e) => return self.err_at(ctx, span, "Denied", &e),
        };
        if self.governed() {
            let is_write = matches!(
                op,
                "write"
                    | "write_text"
                    | "write_bytes"
                    | "append"
                    | "remove"
                    | "delete"
                    | "mkdir"
                    | "copy"
                    | "move"
                    | "rename"
                    | "touch"
            );
            let target = match op {
                "copy" | "move" | "rename" => s(&args, 1),
                _ => rel.clone(),
            };
            if is_write {
                if let Some(reason) = protected_write_reason(&target) {
                    return self.err_at(ctx, span, "Denied", &reason);
                }
            }
        }
        match op {
            "read" | "read_text" => match std::fs::read_to_string(&full) {
                Ok(t) => Ok(Value::str(t)),
                Err(e) => Ok(Value::err(Value::error(
                    "IoError",
                    format!("fs.read {rel}: {e}"),
                ))),
            },
            "write" | "write_text" => {
                let content = s(&args, 1);
                if let Some(p) = full.parent() {
                    let _ = std::fs::create_dir_all(p);
                }
                match std::fs::write(&full, content) {
                    Ok(()) => Ok(Value::ok(Value::None)),
                    Err(e) => Ok(Value::err(Value::error(
                        "IoError",
                        format!("fs.write {rel}: {e}"),
                    ))),
                }
            }
            "append" => {
                use std::io::Write as _;
                if let Some(p) = full.parent() {
                    let _ = std::fs::create_dir_all(p);
                }
                let r = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&full)
                    .and_then(|mut f| f.write_all(s(&args, 1).as_bytes()));
                match r {
                    Ok(()) => Ok(Value::ok(Value::None)),
                    Err(e) => Ok(Value::err(Value::error(
                        "IoError",
                        format!("fs.append {rel}: {e}"),
                    ))),
                }
            }
            "exists" => Ok(Value::Bool(full.exists())),
            "is_dir" => Ok(Value::Bool(full.is_dir())),
            "is_file" => Ok(Value::Bool(full.is_file())),
            "list" => match std::fs::read_dir(&full) {
                Ok(rd) => Ok(Value::list(
                    rd.flatten()
                        .map(|e| Value::str(e.file_name().to_string_lossy().to_string()))
                        .collect(),
                )),
                Err(e) => Ok(Value::err(Value::error(
                    "IoError",
                    format!("fs.list {rel}: {e}"),
                ))),
            },
            "remove" | "delete" => {
                let r = if full.is_dir() {
                    std::fs::remove_dir_all(&full)
                } else {
                    std::fs::remove_file(&full)
                };
                match r {
                    Ok(()) => Ok(Value::ok(Value::None)),
                    Err(e) => Ok(Value::err(Value::error(
                        "IoError",
                        format!("fs.remove {rel}: {e}"),
                    ))),
                }
            }
            "mkdir" => match std::fs::create_dir_all(&full) {
                Ok(()) => Ok(Value::ok(Value::None)),
                Err(e) => Ok(Value::err(Value::error(
                    "IoError",
                    format!("fs.mkdir {rel}: {e}"),
                ))),
            },
            "copy" => {
                let dst_rel = s(&args, 1);
                let dst = match self.project_path(&dst_rel) {
                    Ok(path) => path,
                    Err(e) => return self.err_at(ctx, span, "Denied", &e),
                };
                if let Some(p) = dst.parent() {
                    let _ = std::fs::create_dir_all(p);
                }
                match std::fs::copy(&full, &dst) {
                    Ok(_) => Ok(Value::ok(Value::None)),
                    Err(e) => Ok(Value::err(Value::error(
                        "IoError",
                        format!("fs.copy {rel}: {e}"),
                    ))),
                }
            }
            "move" | "rename" => {
                let dst_rel = s(&args, 1);
                let dst = match self.project_path(&dst_rel) {
                    Ok(path) => path,
                    Err(e) => return self.err_at(ctx, span, "Denied", &e),
                };
                if let Some(p) = dst.parent() {
                    let _ = std::fs::create_dir_all(p);
                }
                match std::fs::rename(&full, &dst) {
                    Ok(()) => Ok(Value::ok(Value::None)),
                    Err(e) => Ok(Value::err(Value::error(
                        "IoError",
                        format!("fs.move {rel}: {e}"),
                    ))),
                }
            }
            "read_json" => match std::fs::read_to_string(&full) {
                Ok(t) => Ok(crate::json::parse(&t).unwrap_or(Value::None)),
                Err(e) => Ok(Value::err(Value::error(
                    "IoError",
                    format!("fs.read_json {rel}: {e}"),
                ))),
            },
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'fs.{op}'"),
            ),
        }
    }

    // --- env: real process environment (§3.6) --------------------------------
    pub(crate) fn env_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        self.journal
            .record("effect", &[("op", format!("env.{op}"))]);
        match op {
            "var" | "get" | "read" => {
                let key = s(&args, 0);
                Ok(std::env::var(&key).map(Value::str).unwrap_or(Value::None))
            }
            "has" => Ok(Value::Bool(std::env::var(s(&args, 0)).is_ok())),
            "set" => {
                std::env::set_var(s(&args, 0), s(&args, 1));
                Ok(Value::None)
            }
            "unset" => {
                std::env::remove_var(s(&args, 0));
                Ok(Value::None)
            }
            "all" => Ok(dict(
                std::env::vars()
                    .map(|(k, v)| (k, v))
                    .collect::<Vec<_>>()
                    .iter()
                    .map(|(k, v)| (k.as_str(), Value::str(v.clone())))
                    .collect(),
            )),
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'env.{op}'"),
            ),
        }
    }

    // --- memory: real in-process key/value store (§3.6) ----------------------
    pub(crate) fn memory_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        match op {
            "set" | "put" | "store" | "retain" => {
                let key = s(&args, 0);
                let val = args.get(1).cloned().unwrap_or(Value::None);
                self.memory.insert(key, val);
                Ok(Value::None)
            }
            "get" | "recall" | "query" => Ok(self
                .memory
                .get(&s(&args, 0))
                .cloned()
                .unwrap_or(Value::None)),
            "has" => Ok(Value::Bool(self.memory.contains_key(&s(&args, 0)))),
            "delete" | "remove" | "forget" => {
                self.memory.remove(&s(&args, 0));
                Ok(Value::None)
            }
            "keys" | "list" => Ok(Value::list(
                self.memory.keys().map(|k| Value::str(k.clone())).collect(),
            )),
            "clear" => {
                self.memory.clear();
                Ok(Value::None)
            }
            "search" => {
                let needle = s(&args, 0).to_lowercase();
                let hits: Vec<Value> = self
                    .memory
                    .iter()
                    .filter(|(k, v)| {
                        k.to_lowercase().contains(&needle)
                            || v.display().to_lowercase().contains(&needle)
                    })
                    .map(|(k, _)| Value::str(k.clone()))
                    .collect();
                Ok(Value::list(hits))
            }
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'memory.{op}'"),
            ),
        }
    }

    // --- proc: real subprocess execution, policy-gated at fn entry (§3.6) -----
    pub(crate) fn proc_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        self.journal
            .record("effect", &[("op", format!("proc.{op}"))]);
        let (program, argv): (String, Vec<String>) = match op {
            "run" | "spawn" | "exec" => {
                let prog = s(&args, 0);
                let argv = match args.get(1) {
                    Some(Value::List(l)) => l.borrow().iter().map(|v| v.display()).collect(),
                    Some(other) => vec![other.display()],
                    None => Vec::new(),
                };
                (prog, argv)
            }
            "shell" => ("sh".to_string(), vec!["-c".to_string(), s(&args, 0)]),
            _ => {
                return self.err_at(
                    ctx,
                    span,
                    "NameError",
                    &format!("unknown operation 'proc.{op}'"),
                )
            }
        };
        if let Some(reason) = self.denied_command_reason(&program, &argv) {
            return self.err_at(ctx, span, "Denied", &reason);
        }
        let (program, argv) = self.sandbox_command(program, argv);
        match std::process::Command::new(&program).args(&argv).output() {
            Ok(out) => Ok(dict(vec![
                (
                    "stdout",
                    Value::str(String::from_utf8_lossy(&out.stdout).to_string()),
                ),
                (
                    "stderr",
                    Value::str(String::from_utf8_lossy(&out.stderr).to_string()),
                ),
                ("code", Value::Int(out.status.code().unwrap_or(-1) as i64)),
            ])),
            Err(e) => self.err_at(
                ctx,
                span,
                "ProcError",
                &format!("proc.{op} '{program}': {e}"),
            ),
        }
    }

    // --- net: real HTTP(S) via ureq, with full request control (§3.6) --------
    // Simple forms return the response body; `request`/`fetch` return the full
    // `{status, headers, body}`. Every form accepts an options dict exposing all
    // the HTTP knobs: `headers`, `bearer`/`auth`, `query`, `timeout_ms`, `body`.
    pub(crate) fn net_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        self.journal
            .record("effect", &[("op", format!("net.{op}"))]);
        match op {
            "connect" => {
                let target = s(&args, 0);
                self.check_endpoint(ctx, &target, span)?;
                let addr = target
                    .strip_prefix("https://")
                    .or_else(|| target.strip_prefix("http://"))
                    .unwrap_or(&target);
                let hostport = addr.split('/').next().unwrap_or(addr);
                let hostport = if hostport.contains(':') {
                    hostport.to_string()
                } else {
                    format!("{hostport}:80")
                };
                use std::net::ToSocketAddrs;
                let ok = hostport
                    .to_socket_addrs()
                    .ok()
                    .and_then(|mut it| it.next())
                    .map(|sa| {
                        std::net::TcpStream::connect_timeout(&sa, std::time::Duration::from_secs(5))
                            .is_ok()
                    })
                    .unwrap_or(false);
                Ok(Value::Bool(ok))
            }
            "get" | "delete" | "head" => {
                let url = s(&args, 0);
                self.check_endpoint(ctx, &url, span)?;
                self.http(
                    ctx,
                    &op.to_uppercase(),
                    &url,
                    None,
                    dict_at(&args, 1),
                    false,
                    span,
                )
            }
            "post" | "put" | "patch" => {
                let url = s(&args, 0);
                self.check_endpoint(ctx, &url, span)?;
                self.http(
                    ctx,
                    &op.to_uppercase(),
                    &url,
                    Some(s(&args, 1)),
                    dict_at(&args, 2),
                    false,
                    span,
                )
            }
            // Full control + full response. `request({url, method, ...})` or
            // `fetch(url, {...})`.
            "request" | "fetch" => {
                let (url, opts) = if op == "request" {
                    let opts = dict_at(&args, 0);
                    let url = opts
                        .as_ref()
                        .and_then(|o| o.borrow().get("url").map(|v| v.display()))
                        .unwrap_or_default();
                    (url, opts)
                } else {
                    (s(&args, 0), dict_at(&args, 1))
                };
                let method = opts
                    .as_ref()
                    .and_then(|o| o.borrow().get("method").map(|v| v.display().to_uppercase()))
                    .unwrap_or_else(|| "GET".to_string());
                self.check_endpoint(ctx, &url, span)?;
                self.http(ctx, &method, &url, None, opts, true, span)
            }
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'net.{op}'"),
            ),
        }
    }

    /// Real HTTP(S) via ureq (rustls-backed — `https://` needs no system TLS).
    /// `opts` exposes every knob: `headers` (dict), `bearer` (token) / `auth`
    /// (raw Authorization), `query` (dict), `timeout_ms`, and `body`. When `full`,
    /// returns `{status, headers, body}`; otherwise just the body string. A 4xx/
    /// 5xx still returns its body; a transport failure raises `NetError`.
    fn http(
        &mut self,
        ctx: &Ctx,
        method: &str,
        url: &str,
        mut body: Option<String>,
        opts: Option<Rc<RefCell<BTreeMap<String, Value>>>>,
        full: bool,
        span: Span,
    ) -> ExecResult<Value> {
        // Connection-level knobs (retries/backoff/redirect limit) are read once;
        // per-request headers/query are re-applied on each attempt below.
        let (retries, backoff_ms, redirects) = match &opts {
            Some(o) => {
                let o = o.borrow();
                let num = |k: &str| o.get(k).and_then(|v| v.as_f64());
                (
                    num("retries").unwrap_or(0.0) as u32,
                    num("retry_backoff_ms").unwrap_or(0.0) as u64,
                    num("redirects").map(|n| n as u32),
                )
            }
            None => (0, 0, None),
        };
        if body.is_none() {
            if let Some(o) = &opts {
                body = o.borrow().get("body").map(|v| v.display());
            }
        }
        // A per-call agent carries the redirect policy (default: follow up to 5).
        let agent = match redirects {
            Some(n) => ureq::builder().redirects(n).build(),
            None => ureq::builder().build(),
        };
        let mut attempt = 0u32;
        let r = loop {
            let mut req = agent
                .request(method, url)
                .set("Content-Type", "application/json");
            if let Some(o) = &opts {
                let o = o.borrow();
                if let Some(Value::Dict(h)) = o.get("headers") {
                    for (k, v) in h.borrow().iter() {
                        req = req.set(k, &v.display());
                    }
                }
                if let Some(b) = o.get("bearer") {
                    req = req.set("Authorization", &format!("Bearer {}", b.display()));
                }
                if let Some(a) = o.get("auth") {
                    req = req.set("Authorization", &a.display());
                }
                if let Some(Value::Dict(q)) = o.get("query") {
                    for (k, v) in q.borrow().iter() {
                        req = req.query(k, &v.display());
                    }
                }
                if let Some(ms) = o.get("timeout_ms").and_then(|v| v.as_f64()) {
                    req = req.timeout(std::time::Duration::from_millis(ms as u64));
                }
            }
            let resp = match &body {
                Some(b) => req.send_string(b),
                None => req.call(),
            };
            match resp {
                Ok(r) => break r,
                // An HTTP error status carries a body — return it, do not retry.
                Err(ureq::Error::Status(_code, r)) => break r,
                // A transport failure is retried up to `retries` times (backoff scales
                // linearly with the attempt), then surfaced.
                Err(e) => {
                    if attempt < retries {
                        attempt += 1;
                        if backoff_ms > 0 {
                            std::thread::sleep(std::time::Duration::from_millis(
                                backoff_ms * attempt as u64,
                            ));
                        }
                        continue;
                    }
                    return self.err_at(
                        ctx,
                        span,
                        "NetError",
                        &format!("{method} {url} (after {} attempt(s)): {e}", attempt + 1),
                    );
                }
            }
        };
        if !full {
            return Ok(Value::str(r.into_string().unwrap_or_default()));
        }
        let status = r.status() as i64;
        let mut headers = BTreeMap::new();
        for name in r.headers_names() {
            if let Some(v) = r.header(&name) {
                headers.insert(name.clone(), Value::str(v.to_string()));
            }
        }
        let body_str = r.into_string().unwrap_or_default();
        Ok(dict(vec![
            ("status", Value::Int(status)),
            ("headers", Value::Dict(Rc::new(RefCell::new(headers)))),
            ("body", Value::str(body_str)),
        ]))
    }

    // --- code: execution + patching (policy-gated at fn entry; §3.6) ----------
    pub(crate) fn code_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        self.journal
            .record("effect", &[("op", format!("code.{op}"))]);
        match op {
            // Execute a shell command line (the `code.exec` capability).
            "exec" => {
                let cmdline = s(&args, 0);
                if let Some(reason) =
                    self.denied_command_reason("sh", &["-c".to_string(), cmdline.clone()])
                {
                    return self.err_at(ctx, span, "Denied", &reason);
                }
                let (shprog, shargv) =
                    self.sandbox_command("sh".to_string(), vec!["-c".to_string(), cmdline.clone()]);
                match std::process::Command::new(&shprog).args(&shargv).output() {
                    Ok(out) => Ok(dict(vec![
                        (
                            "stdout",
                            Value::str(String::from_utf8_lossy(&out.stdout).to_string()),
                        ),
                        (
                            "stderr",
                            Value::str(String::from_utf8_lossy(&out.stderr).to_string()),
                        ),
                        ("code", Value::Int(out.status.code().unwrap_or(-1) as i64)),
                    ])),
                    Err(e) => self.err_at(ctx, span, "CodeError", &format!("code.exec: {e}")),
                }
            }
            // Patch a file by literal find/replace: `code.patch(path, find, replace)`.
            "patch" => {
                let rel = s(&args, 0);
                if self.governed() {
                    if let Some(reason) = protected_write_reason(&rel) {
                        return self.err_at(ctx, span, "Denied", &reason);
                    }
                }
                let find = s(&args, 1);
                let replace = s(&args, 2);
                let full = match self.project_path(&rel) {
                    Ok(path) => path,
                    Err(e) => return self.err_at(ctx, span, "Denied", &e),
                };
                match std::fs::read_to_string(&full) {
                    Ok(text) => {
                        let n = text.matches(&find).count();
                        let patched = text.replace(&find, &replace);
                        match std::fs::write(&full, patched) {
                            Ok(()) => Ok(Value::Int(n as i64)),
                            Err(e) => self.err_at(
                                ctx,
                                span,
                                "IoError",
                                &format!("code.patch write {rel}: {e}"),
                            ),
                        }
                    }
                    Err(e) => {
                        self.err_at(ctx, span, "IoError", &format!("code.patch read {rel}: {e}"))
                    }
                }
            }
            // Model-backed code generation routes through the generate seam (§5.43).
            "gen" => {
                let prompt = s(&args, 0);
                let text = self
                    .agent_generate(&prompt, 512, || format!("// (no model) generate: {prompt}"));
                Ok(Value::str(text))
            }
            // LIVE hot-patch of the running program (§5.11 frontier): reparse
            // `source` and swap the named functions/methods in the running
            // interpreter, so the next call executes the rewritten code. Gated by
            // the live-patch switch — denied (and journaled) when off.
            "hotpatch" | "reload" => {
                let source = s(&args, 0);
                if !self.live_patch_enabled() {
                    self.journal.decision(
                        "hotpatch",
                        &[
                            ("verdict", "denied".to_string()),
                            (
                                "reason",
                                "live patching disabled ([heal] apply != \"live\")".to_string(),
                            ),
                        ],
                    );
                    return self.err_at(
                        ctx,
                        span,
                        "Denied",
                        "runtime hot-patching is disabled; set [heal] apply = \"live\" (or SEMA_HEAL_LIVE=1) to allow live code changes",
                    );
                }
                let module = ctx.module.clone();
                match self.apply_live_patch(&module, &source, "code.hotpatch") {
                    Ok(n) => {
                        let mode = self.heal_mode().label();
                        self.journal.modification(
                            "code.hotpatch",
                            &[
                                ("module", module),
                                ("functions", n.to_string()),
                                ("status", "applied".to_string()),
                                ("mode", mode.to_string()),
                            ],
                        );
                        Ok(Value::Int(n))
                    }
                    Err(e) => self.err_at(ctx, span, "CodeError", &format!("code.hotpatch: {e}")),
                }
            }
            // Durably revert the persistent patch overlay (§5.11): the next load
            // runs the base source. Returns the number of patches deactivated.
            "revert" => {
                if !self.live_patch_enabled() {
                    return self.err_at(
                        ctx,
                        span,
                        "Denied",
                        "live patching is disabled; nothing to revert",
                    );
                }
                Ok(Value::Int(self.revert_patches()))
            }
            // The active durable patch ids (`code.patches()` — inspection).
            "patches" => Ok(Value::list(
                self.active_patch_ids()
                    .into_iter()
                    .map(Value::str)
                    .collect(),
            )),
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'code.{op}'"),
            ),
        }
    }

    // --- clock: deterministic `now` + real wall time (§3.6) ------------------
    pub(crate) fn clock_op(&mut self, ctx: &Ctx, op: &str, span: Span) -> ExecResult<Value> {
        let real_ms = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64() * 1000.0)
                .unwrap_or(0.0)
        };
        match op {
            // Deterministic clock (hermetic runs + VM/interpreter parity): a fixed
            // epoch, like a seeded RNG. Real wall time is `wall_*`/`mono_ms`.
            "now" | "now_epoch_s" | "epoch_s" | "epoch" => {
                Ok(Value::Int(crate::interp::FIXED_EPOCH))
            }
            "now_ms" | "epoch_ms" => Ok(Value::Int(crate::interp::FIXED_EPOCH * 1000)),
            // Real wall clock.
            "wall_s" | "wall_now" => Ok(Value::Int((real_ms() / 1000.0) as i64)),
            "wall_ms" | "mono_ms" => Ok(Value::Float(real_ms())),
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'clock.{op}'"),
            ),
        }
    }

    // --- db: pluggable SQL backend, embedded SQLite by default (§3.6) --------
    // A `@provides("db")` Sema function replaces the backend entirely (Postgres,
    // MySQL, a REST DB — anything reachable from Sema); `[db] path` points the
    // built-in SQLite at a different file. Otherwise an embedded SQLite database
    // at `<root>/.sema/db.sqlite`.
    pub(crate) fn db_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        self.journal.record("effect", &[("op", format!("db.{op}"))]);
        // Normalize every operation to `(sql, params)` so both the built-in and a
        // user backend see one uniform shape.
        let (sql, params): (String, Vec<Value>) = match op {
            "exec" | "write" | "run" | "query" | "read" | "select" => {
                (s(&args, 0), list_at(&args, 1))
            }
            "count" => (format!("SELECT COUNT(*) FROM {}", s(&args, 0)), Vec::new()),
            "clear" => (format!("DELETE FROM {}", s(&args, 0)), Vec::new()),
            "drop" => (format!("DROP TABLE IF EXISTS {}", s(&args, 0)), Vec::new()),
            "insert" => match args.get(1) {
                Some(Value::Dict(d)) => {
                    let d = d.borrow();
                    let cols: Vec<String> = d.keys().cloned().collect();
                    let placeholders = vec!["?"; cols.len()].join(", ");
                    let sql = format!(
                        "INSERT INTO {} ({}) VALUES ({})",
                        s(&args, 0),
                        cols.join(", "),
                        placeholders
                    );
                    (sql, d.values().cloned().collect())
                }
                _ => {
                    return self.err_at(
                        ctx,
                        span,
                        "DbError",
                        "db.insert(table, row): row must be a dict of column=value",
                    )
                }
            },
            _ => {
                return self.err_at(
                    ctx,
                    span,
                    "NameError",
                    &format!("unknown operation 'db.{op}'"),
                )
            }
        };

        // A registered backend (§5.52) handles it: `def backend(op, sql, params)`.
        if let Some(r) = self.dispatch_provider(
            "db",
            vec![
                Value::str(op),
                Value::str(sql.clone()),
                Value::list(params.clone()),
            ],
        ) {
            return Ok(r);
        }

        // Built-in embedded SQLite.
        if let Err(e) = self.ensure_db() {
            return self.err_at(ctx, span, "DbError", &format!("open db: {e}"));
        }
        let binds: Vec<rusqlite::types::Value> = params.iter().map(to_sql).collect();
        let conn = self.db_conn.as_ref().unwrap();
        let out: Result<Value, String> = match op {
            "query" | "read" | "select" => query_rows(conn, &sql, &binds),
            "count" => conn
                .query_row(&sql, [], |r| r.get::<_, i64>(0))
                .map(Value::Int)
                .map_err(|e| e.to_string()),
            "drop" => conn
                .execute(&sql, [])
                .map(|_| Value::None)
                .map_err(|e| e.to_string()),
            _ => conn
                .execute(&sql, rusqlite::params_from_iter(binds.iter()))
                .map(|n| Value::Int(n as i64))
                .map_err(|e| e.to_string()),
        };
        out.or_else(|e| self.err_at(ctx, span, "DbError", &e))
    }

    /// Open the built-in SQLite database lazily. Location precedence: `[db] url`
    /// (a `sqlite://…`/`:memory:`/path DSN), then `[db] path`, then the default
    /// `<root>/.sema/db.sqlite`. A non-SQLite server DSN (`postgres://…`) is not
    /// the built-in engine — it needs a `@provides("db")` backend, so this errors
    /// with a pointer rather than silently doing the wrong thing.
    fn ensure_db(&mut self) -> Result<(), String> {
        if self.db_conn.is_some() {
            return Ok(());
        }
        // Resolve a SQLite target (`:memory:` or a file path) from the DSN/config.
        let target: String = if let Some(url) = self.config.values.get("db.url") {
            let u = url.trim();
            if let Some(rest) = u.strip_prefix("sqlite://") {
                rest.to_string()
            } else if u == ":memory:" {
                ":memory:".to_string()
            } else if u.contains("://") {
                return Err(format!(
                    "db url '{u}' requires a @provides(\"db\") backend (LANGUAGE §3.6); the built-in engine is SQLite"
                ));
            } else {
                u.to_string()
            }
        } else if let Some(p) = self.config.values.get("db.path") {
            p.clone()
        } else {
            ".sema/db.sqlite".to_string()
        };
        let conn = if target == ":memory:" || target.is_empty() {
            rusqlite::Connection::open_in_memory().map_err(|e| e.to_string())?
        } else {
            let pb = jail_path(&self.root, &target)?;
            if let Some(dir) = pb.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            rusqlite::Connection::open(&pb).map_err(|e| e.to_string())?
        };
        self.db_conn = Some(conn);
        Ok(())
    }

    // --- ui: real terminal I/O (§3.6) ----------------------------------------
    pub(crate) fn ui_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        let text = args
            .iter()
            .map(|v| v.display())
            .collect::<Vec<_>>()
            .join(" ");
        match op {
            "render" | "show" | "print" | "display" | "update" => {
                println!("{text}");
                Ok(Value::None)
            }
            "notify" | "alert" => {
                eprintln!("{text}");
                Ok(Value::None)
            }
            "prompt" | "input" => {
                use std::io::Write as _;
                print!("{text}");
                let _ = std::io::stdout().flush();
                let mut line = String::new();
                let _ = std::io::stdin().read_line(&mut line);
                Ok(Value::str(line.trim_end().to_string()))
            }
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'ui.{op}'"),
            ),
        }
    }
}
