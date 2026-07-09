//! `sema dap` / semad (LANGUAGE §5.48) — a Debug Adapter Protocol server so VS
//! Code (or any DAP client) can debug Sema: line breakpoints, step over / in /
//! out, call stack, locals, and expression evaluation in the selected frame.
//!
//! Single-threaded and re-entrant: the interpreter runs on the main thread; when
//! it hits a breakpoint or a step target, `exec_stmt` calls `dap_pause`, which
//! answers DAP requests over the same stdio until a resume command. Values and
//! frames come from the live interpreter, and `evaluate` reuses the real
//! evaluator — so what you inspect is exactly what runs.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Stdin, Write};
use std::path::PathBuf;

use sema_core::span::{SourceMap, Span};

use crate::env::Env;
use crate::interp::{Ctx, Interp};

#[derive(Clone, Copy, PartialEq)]
enum StepMode {
    Run,
    Over,
    In,
    Out,
}

struct DbgFrame {
    name: String,
    module: String,
    line: u32,
    env: Env,
}

/// All debugger state, hung off the interpreter while a DAP session is live.
pub struct DebugState {
    breakpoints: BTreeMap<PathBuf, BTreeSet<u32>>,
    frames: Vec<DbgFrame>,
    maps: BTreeMap<String, SourceMap>,
    step: StepMode,
    stop_depth: usize,
    run_dir: PathBuf,
    seq: i64,
    reader: BufReader<Stdin>,
    stopped: bool,
    terminated: bool,
}

// ---- minimal JSON (no serde dep in the runtime hot path) ------------------

fn jstr(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// A tiny JSON value reader — enough to parse DAP requests.
mod json {
    #[derive(Debug, Clone)]
    pub enum J {
        Null,
        Bool(bool),
        Num(f64),
        Str(String),
        Arr(Vec<J>),
        Obj(Vec<(String, J)>),
    }
    impl J {
        pub fn get(&self, k: &str) -> Option<&J> {
            if let J::Obj(m) = self {
                m.iter().find(|(kk, _)| kk == k).map(|(_, v)| v)
            } else {
                None
            }
        }
        pub fn s(&self) -> Option<&str> {
            if let J::Str(s) = self {
                Some(s)
            } else {
                None
            }
        }
        pub fn i(&self) -> Option<i64> {
            if let J::Num(n) = self {
                Some(*n as i64)
            } else {
                None
            }
        }
        pub fn b(&self) -> bool {
            matches!(self, J::Bool(true))
        }
        pub fn arr(&self) -> &[J] {
            if let J::Arr(a) = self {
                a
            } else {
                &[]
            }
        }
    }
    pub fn parse(s: &str) -> Option<J> {
        let b = s.as_bytes();
        let mut i = 0;
        let v = val(b, &mut i)?;
        Some(v)
    }
    fn ws(b: &[u8], i: &mut usize) {
        while *i < b.len() && (b[*i] as char).is_whitespace() {
            *i += 1;
        }
    }
    fn val(b: &[u8], i: &mut usize) -> Option<J> {
        ws(b, i);
        match b.get(*i)? {
            b'{' => obj(b, i),
            b'[' => arr(b, i),
            b'"' => str_(b, i).map(J::Str),
            b't' => {
                *i += 4;
                Some(J::Bool(true))
            }
            b'f' => {
                *i += 5;
                Some(J::Bool(false))
            }
            b'n' => {
                *i += 4;
                Some(J::Null)
            }
            _ => num(b, i),
        }
    }
    fn obj(b: &[u8], i: &mut usize) -> Option<J> {
        *i += 1;
        let mut m = Vec::new();
        loop {
            ws(b, i);
            if b.get(*i) == Some(&b'}') {
                *i += 1;
                break;
            }
            let k = str_(b, i)?;
            ws(b, i);
            if b.get(*i) != Some(&b':') {
                return None;
            }
            *i += 1;
            let v = val(b, i)?;
            m.push((k, v));
            ws(b, i);
            if b.get(*i) == Some(&b',') {
                *i += 1;
            }
        }
        Some(J::Obj(m))
    }
    fn arr(b: &[u8], i: &mut usize) -> Option<J> {
        *i += 1;
        let mut a = Vec::new();
        loop {
            ws(b, i);
            if b.get(*i) == Some(&b']') {
                *i += 1;
                break;
            }
            a.push(val(b, i)?);
            ws(b, i);
            if b.get(*i) == Some(&b',') {
                *i += 1;
            }
        }
        Some(J::Arr(a))
    }
    fn str_(b: &[u8], i: &mut usize) -> Option<String> {
        if b.get(*i) != Some(&b'"') {
            return None;
        }
        *i += 1;
        let mut s = String::new();
        while let Some(&c) = b.get(*i) {
            *i += 1;
            match c {
                b'"' => return Some(s),
                b'\\' => {
                    let e = *b.get(*i)?;
                    *i += 1;
                    match e {
                        b'n' => s.push('\n'),
                        b'r' => s.push('\r'),
                        b't' => s.push('\t'),
                        b'"' => s.push('"'),
                        b'\\' => s.push('\\'),
                        b'/' => s.push('/'),
                        b'u' => {
                            let hex = std::str::from_utf8(&b[*i..*i + 4]).ok()?;
                            let cp = u32::from_str_radix(hex, 16).ok()?;
                            *i += 4;
                            s.push(char::from_u32(cp).unwrap_or('?'));
                        }
                        _ => s.push(e as char),
                    }
                }
                c => s.push(c as char),
            }
        }
        None
    }
    fn num(b: &[u8], i: &mut usize) -> Option<J> {
        let start = *i;
        while *i < b.len() && matches!(b[*i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') {
            *i += 1;
        }
        std::str::from_utf8(&b[start..*i]).ok()?.parse::<f64>().ok().map(J::Num)
    }
}

use json::J;

fn read_message(reader: &mut BufReader<Stdin>) -> Option<J> {
    // DAP framing: `Content-Length: N\r\n\r\n` then N bytes of JSON.
    let mut len = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let t = line.trim_end();
        if t.is_empty() {
            break;
        }
        if let Some(n) = t.strip_prefix("Content-Length:") {
            len = n.trim().parse().ok()?;
        }
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).ok()?;
    json::parse(std::str::from_utf8(&buf).ok()?)
}

fn send(seq: &mut i64, body: &str) {
    *seq += 1;
    let msg = format!("{{\"seq\":{seq},{body}}}", seq = *seq, body = body);
    let out = std::io::stdout();
    let mut h = out.lock();
    let _ = write!(h, "Content-Length: {}\r\n\r\n{}", msg.len(), msg);
    let _ = h.flush();
}

fn respond(seq: &mut i64, req: &J, success: bool, body: &str) {
    let rq = req.get("seq").and_then(|v| v.i()).unwrap_or(0);
    let cmd = req.get("command").and_then(|v| v.s()).unwrap_or("");
    let b = if body.is_empty() { String::new() } else { format!(",\"body\":{{{body}}}") };
    send(
        seq,
        &format!("\"type\":\"response\",\"request_seq\":{rq},\"success\":{success},\"command\":{}{}", jstr(cmd), b),
    );
}

fn event(seq: &mut i64, name: &str, body: &str) {
    let b = if body.is_empty() { String::new() } else { format!(",\"body\":{{{body}}}") };
    send(seq, &format!("\"type\":\"event\",\"event\":{}{}", jstr(name), b));
}

// ---- the server -----------------------------------------------------------

/// Run the DAP server on stdio until the client disconnects.
pub fn run_dap() -> Result<(), String> {
    let mut reader = BufReader::new(std::io::stdin());
    let mut seq = 0i64;
    let mut breakpoints: BTreeMap<PathBuf, BTreeSet<u32>> = BTreeMap::new();
    let mut program: Option<PathBuf> = None;
    let mut stop_on_entry = false;

    // Handshake / configuration phase — until `configurationDone` (or `launch`
    // when the client skips configuration).
    loop {
        let Some(req) = read_message(&mut reader) else {
            return Ok(());
        };
        let cmd = req.get("command").and_then(|v| v.s()).unwrap_or("").to_string();
        match cmd.as_str() {
            "initialize" => {
                respond(
                    &mut seq,
                    &req,
                    true,
                    "\"supportsConfigurationDoneRequest\":true,\"supportsEvaluateForHovers\":true",
                );
                event(&mut seq, "initialized", "");
            }
            "launch" => {
                let args = req.get("arguments");
                program = args.and_then(|a| a.get("program")).and_then(|v| v.s()).map(PathBuf::from);
                stop_on_entry = args.and_then(|a| a.get("stopOnEntry")).map(|v| v.b()).unwrap_or(false);
                respond(&mut seq, &req, true, "");
            }
            "setBreakpoints" => {
                let args = req.get("arguments");
                let path = args.and_then(|a| a.get("source")).and_then(|s| s.get("path")).and_then(|v| v.s()).map(canon);
                let lines: Vec<i64> = args
                    .and_then(|a| a.get("breakpoints"))
                    .map(|bps| bps.arr().iter().filter_map(|b| b.get("line").and_then(|v| v.i())).collect())
                    .unwrap_or_default();
                let mut verified = String::from("\"breakpoints\":[");
                if let Some(p) = path {
                    let set: BTreeSet<u32> = lines.iter().map(|l| *l as u32).collect();
                    for (i, l) in lines.iter().enumerate() {
                        if i > 0 {
                            verified.push(',');
                        }
                        verified.push_str(&format!("{{\"verified\":true,\"line\":{l}}}"));
                    }
                    breakpoints.insert(p, set);
                }
                verified.push(']');
                respond(&mut seq, &req, true, &verified);
            }
            "setExceptionBreakpoints" => respond(&mut seq, &req, true, "\"breakpoints\":[]"),
            "threads" => respond(&mut seq, &req, true, "\"threads\":[{\"id\":1,\"name\":\"main\"}]"),
            "configurationDone" => {
                respond(&mut seq, &req, true, "");
                break;
            }
            "disconnect" | "terminate" => {
                respond(&mut seq, &req, true, "");
                return Ok(());
            }
            _ => respond(&mut seq, &req, true, ""),
        }
    }

    let Some(dir) = program else {
        event(&mut seq, "output", "\"category\":\"stderr\",\"output\":\"no program specified\\n\"");
        event(&mut seq, "terminated", "");
        return Ok(());
    };

    // Build the interpreter and install the debugger.
    let mut interp = match Interp::load(&dir) {
        Ok(i) => i,
        Err(e) => {
            event(&mut seq, "output", &format!("\"category\":\"stderr\",\"output\":{}", jstr(&format!("load error: {e}\n"))));
            event(&mut seq, "terminated", "");
            return Ok(());
        }
    };
    interp.dbg = Some(DebugState {
        breakpoints,
        frames: Vec::new(),
        maps: BTreeMap::new(),
        step: if stop_on_entry { StepMode::In } else { StepMode::Run },
        stop_depth: 0,
        run_dir: canon(dir.to_string_lossy().as_ref()),
        seq,
        reader,
        stopped: false,
        terminated: false,
    });

    // Run main(); the exec_stmt hook drives pauses.
    let main_env = interp.module_envs.get("main").cloned();
    if let Some(env) = main_env {
        if let Some(main_fn) = env.get("main") {
            let ctx = interp.ctx("main");
            let _ = interp.call_value(&ctx, &main_fn, Vec::new(), Vec::new(), Span::dummy());
        }
    }

    // Teardown: flush terminated/exited and drain until disconnect.
    let mut st = interp.dbg.take().unwrap();
    if !st.terminated {
        event(&mut st.seq, "output", "\"category\":\"stdout\",\"output\":\"program exited\\n\"");
        event(&mut st.seq, "exited", "\"exitCode\":0");
        event(&mut st.seq, "terminated", "");
    }
    while let Some(req) = read_message(&mut st.reader) {
        let cmd = req.get("command").and_then(|v| v.s()).unwrap_or("");
        respond(&mut st.seq, &req, true, "");
        if cmd == "disconnect" {
            break;
        }
    }
    Ok(())
}

fn canon(p: &str) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p))
}

impl Interp {
    /// Push a debug frame for a function call (§5.48).
    pub(crate) fn dbg_push(&mut self, name: &str, module: &str, env: &Env) {
        if let Some(st) = self.dbg.as_mut() {
            st.frames.push(DbgFrame { name: name.to_string(), module: module.to_string(), line: 0, env: env.clone() });
        }
    }

    pub(crate) fn dbg_pop(&mut self) {
        if let Some(st) = self.dbg.as_mut() {
            st.frames.pop();
        }
    }

    /// Debug hook, called before each statement. Updates the current frame line
    /// and pauses on a breakpoint or a step target.
    pub(crate) fn dbg_step(&mut self, module: &str, span: Span) {
        // Clone the module source first (separate field) so the `dbg` borrow is
        // exclusive below.
        let src = self.sources.get(module).cloned();
        let (at_bp, at_step) = {
            let Some(st) = self.dbg.as_mut() else { return };
            if !st.maps.contains_key(module) {
                st.maps.insert(module.to_string(), SourceMap::new(&src.unwrap_or_default()));
            }
            let line = st.maps.get(module).map(|m| m.locate(span.start).0).unwrap_or(0);
            if let Some(f) = st.frames.last_mut() {
                f.line = line;
            }
            let depth = st.frames.len();
            let file = st.module_path(module);
            let at_bp = st.breakpoints.get(&file).map(|s| s.contains(&line)).unwrap_or(false);
            let at_step = match st.step {
                StepMode::Run => false,
                StepMode::In => true,
                StepMode::Over => depth <= st.stop_depth,
                StepMode::Out => depth < st.stop_depth,
            };
            (at_bp, at_step)
        };
        if at_bp || at_step {
            let reason = if at_bp { "breakpoint" } else { "step" };
            self.dap_pause(reason);
        }
    }

    /// The re-entrant pause loop: emit `stopped`, then answer DAP requests until
    /// the client resumes.
    fn dap_pause(&mut self, reason: &str) {
        {
            let st = self.dbg.as_mut().unwrap();
            st.stopped = true;
            event(&mut st.seq, "stopped", &format!("\"reason\":{},\"threadId\":1,\"allThreadsStopped\":true", jstr(reason)));
        }
        loop {
            let req = {
                let st = self.dbg.as_mut().unwrap();
                match read_message(&mut st.reader) {
                    Some(r) => r,
                    None => {
                        st.terminated = true;
                        return;
                    }
                }
            };
            let cmd = req.get("command").and_then(|v| v.s()).unwrap_or("").to_string();
            match cmd.as_str() {
                "threads" => {
                    let st = self.dbg.as_mut().unwrap();
                    respond(&mut st.seq, &req, true, "\"threads\":[{\"id\":1,\"name\":\"main\"}]");
                }
                "stackTrace" => self.dap_stack_trace(&req),
                "scopes" => self.dap_scopes(&req),
                "variables" => self.dap_variables(&req),
                "evaluate" => self.dap_evaluate(&req),
                "setBreakpoints" => {
                    // Allow updating breakpoints while paused.
                    self.dap_set_breakpoints(&req);
                }
                "continue" => {
                    let st = self.dbg.as_mut().unwrap();
                    st.step = StepMode::Run;
                    respond(&mut st.seq, &req, true, "\"allThreadsContinued\":true");
                    return;
                }
                "next" => {
                    let st = self.dbg.as_mut().unwrap();
                    st.step = StepMode::Over;
                    st.stop_depth = st.frames.len();
                    respond(&mut st.seq, &req, true, "");
                    return;
                }
                "stepIn" => {
                    let st = self.dbg.as_mut().unwrap();
                    st.step = StepMode::In;
                    respond(&mut st.seq, &req, true, "");
                    return;
                }
                "stepOut" => {
                    let st = self.dbg.as_mut().unwrap();
                    st.step = StepMode::Out;
                    st.stop_depth = st.frames.len();
                    respond(&mut st.seq, &req, true, "");
                    return;
                }
                "disconnect" | "terminate" => {
                    let st = self.dbg.as_mut().unwrap();
                    st.terminated = true;
                    respond(&mut st.seq, &req, true, "");
                    return;
                }
                _ => {
                    let st = self.dbg.as_mut().unwrap();
                    respond(&mut st.seq, &req, true, "");
                }
            }
        }
    }

    fn dap_set_breakpoints(&mut self, req: &J) {
        let args = req.get("arguments");
        let path = args.and_then(|a| a.get("source")).and_then(|s| s.get("path")).and_then(|v| v.s()).map(canon);
        let lines: Vec<i64> = args
            .and_then(|a| a.get("breakpoints"))
            .map(|bps| bps.arr().iter().filter_map(|b| b.get("line").and_then(|v| v.i())).collect())
            .unwrap_or_default();
        let mut verified = String::from("\"breakpoints\":[");
        for (i, l) in lines.iter().enumerate() {
            if i > 0 {
                verified.push(',');
            }
            verified.push_str(&format!("{{\"verified\":true,\"line\":{l}}}"));
        }
        verified.push(']');
        let st = self.dbg.as_mut().unwrap();
        if let Some(p) = path {
            st.breakpoints.insert(p, lines.iter().map(|l| *l as u32).collect());
        }
        respond(&mut st.seq, req, true, &verified);
    }

    fn dap_stack_trace(&mut self, req: &J) {
        let st = self.dbg.as_ref().unwrap();
        // Innermost first (DAP convention). frameId = index.
        let mut frames = String::from("\"stackFrames\":[");
        for (i, f) in st.frames.iter().enumerate().rev() {
            if i != st.frames.len() - 1 {
                frames.push(',');
            }
            let path = st.module_path(&f.module);
            frames.push_str(&format!(
                "{{\"id\":{i},\"name\":{},\"line\":{},\"column\":1,\"source\":{{\"path\":{}}}}}",
                jstr(&f.name),
                f.line,
                jstr(&path.to_string_lossy())
            ));
        }
        frames.push_str(&format!("],\"totalFrames\":{}", st.frames.len()));
        let st = self.dbg.as_mut().unwrap();
        respond(&mut st.seq, req, true, &frames);
    }

    fn dap_scopes(&mut self, req: &J) {
        let frame_id = req.get("arguments").and_then(|a| a.get("frameId")).and_then(|v| v.i()).unwrap_or(0);
        // variablesReference = frameId + 1 (reserve 0 as "none").
        let vref = frame_id + 1;
        let st = self.dbg.as_mut().unwrap();
        respond(
            &mut st.seq,
            req,
            true,
            &format!("\"scopes\":[{{\"name\":\"Locals\",\"variablesReference\":{vref},\"expensive\":false}}]"),
        );
    }

    fn dap_variables(&mut self, req: &J) {
        let vref = req.get("arguments").and_then(|a| a.get("variablesReference")).and_then(|v| v.i()).unwrap_or(0);
        let idx = (vref - 1).max(0) as usize;
        let st = self.dbg.as_ref().unwrap();
        let vars = st.frames.get(idx).map(|f| f.env.locals()).unwrap_or_default();
        let mut body = String::from("\"variables\":[");
        for (i, (name, val)) in vars.iter().enumerate() {
            if i > 0 {
                body.push(',');
            }
            body.push_str(&format!(
                "{{\"name\":{},\"value\":{},\"type\":{},\"variablesReference\":0}}",
                jstr(name),
                jstr(&val.display()),
                jstr(&val.type_name())
            ));
        }
        body.push(']');
        let st = self.dbg.as_mut().unwrap();
        respond(&mut st.seq, req, true, &body);
    }

    fn dap_evaluate(&mut self, req: &J) {
        let expr = req.get("arguments").and_then(|a| a.get("expression")).and_then(|v| v.s()).unwrap_or("").to_string();
        let frame_id = req.get("arguments").and_then(|a| a.get("frameId")).and_then(|v| v.i()).unwrap_or(0) as usize;
        let (module, env) = {
            let st = self.dbg.as_ref().unwrap();
            match st.frames.get(frame_id) {
                Some(f) => (f.module.clone(), f.env.clone()),
                None => (String::from("main"), Env::new()),
            }
        };
        // Parse the expression as a one-line module and evaluate it in the frame.
        let result = match sema_core::parser::parse(&expr) {
            Ok(m) => {
                let ctx = Ctx { module, env };
                match m.decls.first() {
                    Some(sema_core::ast::Decl { kind: sema_core::ast::DeclKind::Stmt(sema_core::ast::Stmt { kind: sema_core::ast::StmtKind::Expr(e), .. }), .. }) => {
                        match self.eval(&ctx, e) {
                            Ok(v) => v.display(),
                            Err(_) => "<error>".to_string(),
                        }
                    }
                    _ => "<not an expression>".to_string(),
                }
            }
            Err(_) => "<parse error>".to_string(),
        };
        let st = self.dbg.as_mut().unwrap();
        respond(&mut st.seq, req, true, &format!("\"result\":{},\"variablesReference\":0", jstr(&result)));
    }
}

impl DebugState {
    fn module_path(&self, module: &str) -> PathBuf {
        canon(&self.run_dir.join("src").join(format!("{module}.sema")).to_string_lossy())
    }
}
