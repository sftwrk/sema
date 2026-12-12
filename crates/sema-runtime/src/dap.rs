//! `sema dap` / semad (LANGUAGE §5.48) — a Debug Adapter Protocol server so VS
//! Code (or any DAP client) can debug Sema: line breakpoints, step over / in /
//! out, call stack, locals, and expression evaluation in the selected frame.
//!
//! Single-threaded and re-entrant: the interpreter runs on the main thread; when
//! it hits a breakpoint or a step target, `exec_stmt` calls `dap_pause`, which
//! answers DAP requests over the same stdio until a resume command. Frames come
//! from the live interpreter; locals are redacted and `evaluate` admits only a
//! conservative side-effect-free subset before reusing the real evaluator.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc::{self, Receiver, TryRecvError},
    Arc, Mutex,
};
use std::thread;

use sema_core::ast::{
    BinOp, DeclKind, Directive, Expr, ExprKind, FStringPart, Lit, Stmt, StmtKind, UnaryOp,
};
use sema_core::span::{SourceMap, Span};

use crate::env::Env;
use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::value::Value;

const MAX_DAP_CONTENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_DAP_HEADER_BYTES: usize = 16 * 1024;
const MAX_DAP_HEADER_LINE_BYTES: usize = 8 * 1024;
const MAX_DAP_JSON_DEPTH: usize = 128;
const MAX_DAP_SOURCE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_DAP_QUEUED_REQUESTS: usize = 64;
const MAX_DAP_REQUESTS_PER_POLL: usize = MAX_DAP_QUEUED_REQUESTS;
const MAX_DAP_BOOTSTRAP_OUTPUT_BYTES: usize = 512 * 1024;
const MAX_DAP_BOOTSTRAP_OUTPUT_CHUNKS: usize = 1024;
// The bounded channel can hold 64 messages while its sole consumer has one
// dequeued-but-not-yet-accounted message and its sole producer has one reserved
// send blocked on capacity.
const MAX_DAP_PENDING_INPUTS: usize = MAX_DAP_QUEUED_REQUESTS + 2;
const DAP_INPUT_CLOSED: usize = 1 << (usize::BITS - 1);
const DAP_INPUT_PENDING_MASK: usize = DAP_INPUT_CLOSED - 1;

#[derive(Clone, Copy, PartialEq)]
enum StepMode {
    Run,
    Over,
    In,
    Out,
}

#[derive(Clone, Copy, PartialEq)]
enum Handshake {
    Initialize,
    Launch,
    Configure,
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
    module_paths: BTreeMap<String, PathBuf>,
    step: StepMode,
    stop_depth: usize,
    run_dir: PathBuf,
    seq: i64,
    inbox: Receiver<Result<Option<J>, String>>,
    input_signal: Arc<DapInputSignal>,
    stopped: bool,
    terminated: bool,
    cancelled: bool,
    protocol_error: Option<String>,
}

struct DebugBootstrapState {
    output: Vec<(String, String)>,
    bytes: usize,
    error: Option<String>,
    seq: i64,
    inbox: Option<Receiver<Result<Option<J>, String>>>,
    cancelled: bool,
}

struct DebugBootstrapParts {
    output: Vec<(String, String)>,
    error: Option<String>,
    seq: i64,
    inbox: Receiver<Result<Option<J>, String>>,
    input_signal: Arc<DapInputSignal>,
    cancelled: bool,
}

#[derive(Default)]
struct DapInputSignal {
    state: AtomicUsize,
}

impl DapInputSignal {
    fn reserve(&self) -> bool {
        self.state
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                let pending = state & DAP_INPUT_PENDING_MASK;
                (state & DAP_INPUT_CLOSED == 0 && pending < MAX_DAP_PENDING_INPUTS)
                    .then_some(state + 1)
            })
            .is_ok()
    }

    fn consume(&self) {
        let consumed = self
            .state
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                (state & DAP_INPUT_PENDING_MASK > 0).then_some(state - 1)
            });
        assert!(consumed.is_ok(), "DAP input pending counter underflow");
    }

    fn mark_closed(&self) {
        self.state.fetch_or(DAP_INPUT_CLOSED, Ordering::Release);
    }

    fn should_poll(&self) -> bool {
        self.state.load(Ordering::Acquire) != 0
    }

    #[cfg(test)]
    fn pending(&self) -> usize {
        self.state.load(Ordering::Acquire) & DAP_INPUT_PENDING_MASK
    }
}

struct DapInputReaderGuard(Arc<DapInputSignal>);

impl Drop for DapInputReaderGuard {
    fn drop(&mut self) {
        self.0.mark_closed();
    }
}

/// Shared, bounded DAP transport installed before decorators and module-level
/// statements execute. The server retains a clone so cancellation and framed
/// output remain observable even when project loading returns an error.
#[derive(Clone)]
pub(crate) struct DebugBootstrap {
    state: Arc<Mutex<DebugBootstrapState>>,
    input_signal: Arc<DapInputSignal>,
}

impl Default for DebugBootstrap {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(DebugBootstrapState {
                output: Vec::new(),
                bytes: 0,
                error: None,
                seq: 0,
                inbox: None,
                cancelled: false,
            })),
            input_signal: Arc::new(DapInputSignal::default()),
        }
    }
}

impl DebugBootstrap {
    fn controlled(
        seq: i64,
        inbox: Receiver<Result<Option<J>, String>>,
        input_signal: Arc<DapInputSignal>,
    ) -> Self {
        let mut bootstrap = Self::default();
        bootstrap.input_signal = input_signal;
        {
            let mut state = bootstrap.state.lock().unwrap();
            state.seq = seq;
            state.inbox = Some(inbox);
        }
        bootstrap
    }

    fn record(&mut self, category: &str, output: &str) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.error.is_some() {
            return;
        }
        let coalesces = state
            .output
            .last()
            .map(|(last, _)| last == category)
            .unwrap_or(false);
        let extra_bytes = output.len() + if coalesces { 0 } else { category.len() };
        let too_many_chunks = !coalesces && state.output.len() >= MAX_DAP_BOOTSTRAP_OUTPUT_CHUNKS;
        let too_many_bytes = state
            .bytes
            .checked_add(extra_bytes)
            .map(|bytes| bytes > MAX_DAP_BOOTSTRAP_OUTPUT_BYTES)
            .unwrap_or(true);
        if too_many_chunks || too_many_bytes {
            state.output.clear();
            state.bytes = 0;
            state.error = Some(format!(
                "debug load output exceeded its {}-byte or {}-chunk limit",
                MAX_DAP_BOOTSTRAP_OUTPUT_BYTES, MAX_DAP_BOOTSTRAP_OUTPUT_CHUNKS
            ));
            return;
        }
        if coalesces {
            state.output.last_mut().unwrap().1.push_str(output);
        } else {
            state
                .output
                .push((category.to_string(), output.to_string()));
        }
        state.bytes += extra_bytes;
    }

    fn check(&self) -> Result<(), String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "debug bootstrap state is poisoned".to_string())?;
        match &state.error {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    fn take_parts(&self) -> Result<DebugBootstrapParts, String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "debug bootstrap state is poisoned".to_string())?;
        let inbox = state
            .inbox
            .take()
            .ok_or_else(|| "debug bootstrap input was already taken".to_string())?;
        Ok(DebugBootstrapParts {
            output: std::mem::take(&mut state.output),
            error: state.error.take(),
            seq: state.seq,
            inbox,
            input_signal: self.input_signal.clone(),
            cancelled: state.cancelled,
        })
    }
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
        Num(String),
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
                n.parse().ok()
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
        let v = val(b, &mut i, 0)?;
        ws(b, &mut i);
        (i == b.len()).then_some(v)
    }
    fn ws(b: &[u8], i: &mut usize) {
        while *i < b.len() && matches!(b[*i], b' ' | b'\n' | b'\r' | b'\t') {
            *i += 1;
        }
    }
    fn val(b: &[u8], i: &mut usize, depth: usize) -> Option<J> {
        if depth > super::MAX_DAP_JSON_DEPTH {
            return None;
        }
        ws(b, i);
        match b.get(*i)? {
            b'{' => obj(b, i, depth + 1),
            b'[' => arr(b, i, depth + 1),
            b'"' => str_(b, i).map(J::Str),
            b't' => {
                (b.get(*i..*i + 4)? == b"true").then_some(())?;
                *i += 4;
                Some(J::Bool(true))
            }
            b'f' => {
                (b.get(*i..*i + 5)? == b"false").then_some(())?;
                *i += 5;
                Some(J::Bool(false))
            }
            b'n' => {
                (b.get(*i..*i + 4)? == b"null").then_some(())?;
                *i += 4;
                Some(J::Null)
            }
            _ => num(b, i),
        }
    }
    fn obj(b: &[u8], i: &mut usize, depth: usize) -> Option<J> {
        *i += 1;
        let mut m = Vec::new();
        ws(b, i);
        if b.get(*i) == Some(&b'}') {
            *i += 1;
            return Some(J::Obj(m));
        }
        loop {
            ws(b, i);
            let k = str_(b, i)?;
            ws(b, i);
            if b.get(*i) != Some(&b':') {
                return None;
            }
            *i += 1;
            let v = val(b, i, depth)?;
            m.push((k, v));
            ws(b, i);
            match b.get(*i) {
                Some(b'}') => {
                    *i += 1;
                    return Some(J::Obj(m));
                }
                Some(b',') => {
                    *i += 1;
                    ws(b, i);
                    if b.get(*i) == Some(&b'}') {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }
    fn arr(b: &[u8], i: &mut usize, depth: usize) -> Option<J> {
        *i += 1;
        let mut a = Vec::new();
        ws(b, i);
        if b.get(*i) == Some(&b']') {
            *i += 1;
            return Some(J::Arr(a));
        }
        loop {
            ws(b, i);
            a.push(val(b, i, depth)?);
            ws(b, i);
            match b.get(*i) {
                Some(b']') => {
                    *i += 1;
                    return Some(J::Arr(a));
                }
                Some(b',') => {
                    *i += 1;
                    ws(b, i);
                    if b.get(*i) == Some(&b']') {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }
    fn str_(b: &[u8], i: &mut usize) -> Option<String> {
        if b.get(*i) != Some(&b'"') {
            return None;
        }
        *i += 1;
        let mut s = String::new();
        let mut raw_start = *i;
        while let Some(&c) = b.get(*i) {
            match c {
                b'"' => {
                    s.push_str(std::str::from_utf8(b.get(raw_start..*i)?).ok()?);
                    *i += 1;
                    return Some(s);
                }
                b'\\' => {
                    s.push_str(std::str::from_utf8(b.get(raw_start..*i)?).ok()?);
                    *i += 1;
                    let e = *b.get(*i)?;
                    *i += 1;
                    match e {
                        b'b' => s.push('\u{0008}'),
                        b'f' => s.push('\u{000c}'),
                        b'n' => s.push('\n'),
                        b'r' => s.push('\r'),
                        b't' => s.push('\t'),
                        b'"' => s.push('"'),
                        b'\\' => s.push('\\'),
                        b'/' => s.push('/'),
                        b'u' => s.push(read_unicode_escape(b, i)?),
                        _ => return None,
                    }
                    raw_start = *i;
                }
                0x00..=0x1f => return None,
                _ => *i += 1,
            }
        }
        None
    }
    fn read_unicode_escape(b: &[u8], i: &mut usize) -> Option<char> {
        let first = read_hex4(b, i)?;
        let codepoint = match first {
            0xd800..=0xdbff => {
                if b.get(*i..*i + 2)? != b"\\u" {
                    return None;
                }
                *i += 2;
                let second = read_hex4(b, i)?;
                if !(0xdc00..=0xdfff).contains(&second) {
                    return None;
                }
                0x10000 + (((first as u32 - 0xd800) << 10) | (second as u32 - 0xdc00))
            }
            0xdc00..=0xdfff => return None,
            _ => first as u32,
        };
        char::from_u32(codepoint)
    }
    fn read_hex4(b: &[u8], i: &mut usize) -> Option<u16> {
        let hex = std::str::from_utf8(b.get(*i..*i + 4)?).ok()?;
        let value = u16::from_str_radix(hex, 16).ok()?;
        *i += 4;
        Some(value)
    }
    fn num(b: &[u8], i: &mut usize) -> Option<J> {
        let start = *i;
        if b.get(*i) == Some(&b'-') {
            *i += 1;
        }
        match b.get(*i) {
            Some(b'0') => *i += 1,
            Some(b'1'..=b'9') => {
                *i += 1;
                while matches!(b.get(*i), Some(b'0'..=b'9')) {
                    *i += 1;
                }
            }
            _ => return None,
        }
        if b.get(*i) == Some(&b'.') {
            *i += 1;
            let fraction_start = *i;
            while matches!(b.get(*i), Some(b'0'..=b'9')) {
                *i += 1;
            }
            if *i == fraction_start {
                return None;
            }
        }
        if matches!(b.get(*i), Some(b'e' | b'E')) {
            *i += 1;
            if matches!(b.get(*i), Some(b'+' | b'-')) {
                *i += 1;
            }
            let exponent_start = *i;
            while matches!(b.get(*i), Some(b'0'..=b'9')) {
                *i += 1;
            }
            if *i == exponent_start {
                return None;
            }
        }
        Some(J::Num(std::str::from_utf8(b.get(start..*i)?).ok()?.into()))
    }
}

use json::J;

fn read_message<R: BufRead>(reader: &mut R) -> Result<Option<J>, String> {
    // DAP framing: `Content-Length: N\r\n\r\n` then N bytes of JSON.
    let mut content_length = None;
    let mut header_bytes = 0usize;
    loop {
        let mut line = String::new();
        let read = (&mut *reader)
            .take((MAX_DAP_HEADER_LINE_BYTES + 1) as u64)
            .read_line(&mut line)
            .map_err(|e| format!("failed to read DAP header: {e}"))?;
        if read == 0 {
            return if header_bytes == 0 {
                Ok(None)
            } else {
                Err("unexpected EOF in DAP headers".to_string())
            };
        }
        if read > MAX_DAP_HEADER_LINE_BYTES {
            return Err(format!(
                "DAP header line exceeds {MAX_DAP_HEADER_LINE_BYTES} bytes"
            ));
        }
        header_bytes = header_bytes
            .checked_add(read)
            .ok_or_else(|| "DAP header size overflow".to_string())?;
        if header_bytes > MAX_DAP_HEADER_BYTES {
            return Err(format!("DAP headers exceed {MAX_DAP_HEADER_BYTES} bytes"));
        }
        let t = line.trim_end_matches(['\r', '\n']);
        if t.is_empty() {
            break;
        }
        let (name, value) = t
            .split_once(':')
            .ok_or_else(|| "malformed DAP header".to_string())?;
        if name.eq_ignore_ascii_case("Content-Length") {
            if content_length.is_some() {
                return Err("duplicate DAP Content-Length header".to_string());
            }
            let len = value
                .trim()
                .parse::<usize>()
                .map_err(|_| "invalid DAP Content-Length".to_string())?;
            if len == 0 {
                return Err("DAP Content-Length must be positive".to_string());
            }
            if len > MAX_DAP_CONTENT_BYTES {
                return Err(format!("DAP message exceeds {MAX_DAP_CONTENT_BYTES} bytes"));
            }
            content_length = Some(len);
        }
    }
    let len = content_length.ok_or_else(|| "missing DAP Content-Length header".to_string())?;
    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .map_err(|e| format!("failed to read {len}-byte DAP payload: {e}"))?;
    let text = std::str::from_utf8(&buf).map_err(|_| "DAP payload is not UTF-8".to_string())?;
    json::parse(text)
        .map(Some)
        .ok_or_else(|| "DAP payload is not valid JSON".to_string())
}

fn enqueue_input(
    sender: &mpsc::SyncSender<Result<Option<J>, String>>,
    signal: &DapInputSignal,
    message: Result<Option<J>, String>,
) -> bool {
    if !signal.reserve() {
        return false;
    }
    if sender.send(message).is_ok() {
        true
    } else {
        signal.consume();
        false
    }
}

fn try_receive_message(
    inbox: &Receiver<Result<Option<J>, String>>,
    signal: &DapInputSignal,
) -> Result<Result<Option<J>, String>, TryRecvError> {
    let message = inbox.try_recv();
    if message.is_ok() {
        signal.consume();
    }
    message
}

fn receive_message(
    inbox: &Receiver<Result<Option<J>, String>>,
    signal: &DapInputSignal,
) -> Result<Option<J>, String> {
    let message = inbox
        .recv()
        .map_err(|_| "DAP input channel closed".to_string())?;
    signal.consume();
    message
}

fn write_frame(writer: &mut impl Write, message: &str) -> Result<(), String> {
    write!(writer, "Content-Length: {}\r\n\r\n{message}", message.len())
        .map_err(|error| format!("failed to write DAP stdout: {error}"))?;
    writer
        .flush()
        .map_err(|error| format!("failed to flush DAP stdout: {error}"))
}

fn send(seq: &mut i64, body: &str) -> Result<(), String> {
    let next_seq = seq
        .checked_add(1)
        .ok_or_else(|| "DAP sequence number overflow".to_string())?;
    let message = format!("{{\"seq\":{next_seq},{body}}}");
    let out = std::io::stdout();
    let mut h = out.lock();
    write_frame(&mut h, &message)?;
    *seq = next_seq;
    Ok(())
}

fn respond(seq: &mut i64, req: &J, success: bool, body: &str) -> Result<(), String> {
    let rq = req.get("seq").and_then(|v| v.i()).unwrap_or(0);
    let cmd = req.get("command").and_then(|v| v.s()).unwrap_or("");
    let b = if body.is_empty() {
        String::new()
    } else {
        format!(",\"body\":{{{body}}}")
    };
    send(
        seq,
        &format!(
            "\"type\":\"response\",\"request_seq\":{rq},\"success\":{success},\"command\":{}{}",
            jstr(cmd),
            b
        ),
    )
}

fn respond_error(seq: &mut i64, req: &J, message: &str) -> Result<(), String> {
    send(seq, &error_response(req, message))
}

fn error_response(req: &J, message: &str) -> String {
    let rq = req.get("seq").and_then(|v| v.i()).unwrap_or(0);
    let cmd = req.get("command").and_then(|v| v.s()).unwrap_or("");
    format!(
        "\"type\":\"response\",\"request_seq\":{rq},\"success\":false,\"command\":{},\"message\":{}",
        jstr(cmd),
        jstr(message)
    )
}

fn reject_unsupported(seq: &mut i64, req: &J) -> Result<(), String> {
    let cmd = req.get("command").and_then(|v| v.s()).unwrap_or("");
    let message = if cmd.is_empty() {
        "missing DAP command".to_string()
    } else {
        format!("unsupported DAP request: {cmd}")
    };
    respond_error(seq, req, &message)
}

/// One requested source breakpoint: the line plus the first unsupported field
/// the client attached. `condition`/`hitCondition`/`logMessage` are rejected
/// loudly (`verified:false` + message) instead of being installed as lying
/// unconditional breakpoints — the capability is not advertised, so a
/// conformant client never sends them, and a non-conformant one hears the truth.
struct BreakpointSpec {
    line: i64,
    unsupported: Option<&'static str>,
}

fn breakpoint_specs(args: Option<&J>) -> Vec<BreakpointSpec> {
    args.and_then(|a| a.get("breakpoints"))
        .map(|bps| {
            bps.arr()
                .iter()
                .filter_map(|b| {
                    let line = b.get("line").and_then(|v| v.i())?;
                    let unsupported = [
                        ("condition", "conditional breakpoints are not supported"),
                        ("hitCondition", "hit-count breakpoints are not supported"),
                        ("logMessage", "log points are not supported"),
                    ]
                    .iter()
                    .find(|(field, _)| {
                        b.get(field)
                            .is_some_and(|v| v.s().is_none_or(|s| !s.trim().is_empty()))
                    })
                    .map(|(_, message)| *message);
                    Some(BreakpointSpec { line, unsupported })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Statement start-lines the per-statement debug hook can actually reach,
/// split from lines that execute only during module load. A breakpoint is
/// verified ONLY on a reachable statement line — verifying a blank/comment,
/// non-statement, or top-level line would install a breakpoint that silently
/// never fires (§3.6 no-silent-no-op, applied to the protocol edge).
struct ExecutableLines {
    debuggable: BTreeSet<u32>,
    top_level: BTreeSet<u32>,
}

fn executable_lines(source: &str) -> Result<ExecutableLines, ()> {
    let module = sema_core::parser::parse(source).map_err(|_| ())?;
    let map = SourceMap::new(source);
    let mut out = ExecutableLines {
        debuggable: BTreeSet::new(),
        top_level: BTreeSet::new(),
    };
    for decl in &module.decls {
        match &decl.kind {
            // A `simulate def` body is declarative (model-implemented) and a
            // signature-only / `from`-imported def has no interpreter body —
            // neither executes as stepped statements.
            DeclKind::Def(f) | DeclKind::Provide(f, _)
                if !f.simulate && !f.sig_only && f.from.is_none() =>
            {
                stmt_lines(&f.body, &map, true, &mut out);
            }
            DeclKind::Agent(a) => stmt_lines(&a.callable.body, &map, true, &mut out),
            DeclKind::Circuit(c) => stmt_lines(&c.callable.body, &map, true, &mut out),
            // Ordinary `operator` bodies run under the stepping hook; a
            // `simulate operator` body is model-implemented and never executes
            // as statements. `test` blocks run only inside `assure` and bridge
            // defs run in foreign workers — neither executes under a DAP
            // launch, so their lines stay unverified.
            DeclKind::Operator(op) if !op.simulate => {
                stmt_lines(&op.body, &map, true, &mut out);
            }
            DeclKind::Struct(s) => suite_def_lines(&s.items, &map, &mut out),
            DeclKind::Enum(e) => suite_def_lines(&e.items, &map, &mut out),
            DeclKind::Impl(i) => suite_def_lines(&i.items, &map, &mut out),
            DeclKind::Trait(t) => suite_def_lines(&t.body, &map, &mut out),
            DeclKind::Suite(s) => suite_def_lines(&s.body, &map, &mut out),
            DeclKind::Stmt(stmt) => {
                stmt_lines(std::slice::from_ref(stmt), &map, false, &mut out);
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Collect every statement start-line in `block`, recursively. `in_callable`
/// decides the target set: function-body statements are debuggable; top-level
/// statements (and their nested blocks) run at module load. A nested `def`'s
/// body is always debuggable — the closure runs under the stepping hook.
fn stmt_lines(block: &[Stmt], map: &SourceMap, in_callable: bool, out: &mut ExecutableLines) {
    stmt_lines_ctx(block, map, in_callable, false, out)
}

fn stmt_lines_ctx(
    block: &[Stmt],
    map: &SourceMap,
    in_callable: bool,
    in_supervise: bool,
    out: &mut ExecutableLines,
) {
    for stmt in block {
        // Supervise config clauses are stripped from the executed work
        // (calls.rs exec_supervise) and heal-gauntlet bodies are evaluated
        // outside the statement hook — no line in them can ever fire, so
        // verifying a breakpoint there would lie (§3.6 no-silent-no-op).
        if in_supervise {
            if let StmtKind::Directive { name, .. } = &stmt.kind {
                if matches!(
                    name,
                    Directive::Restart | Directive::Fallback | Directive::Heal
                ) {
                    continue;
                }
            }
        }
        let line = map.locate(stmt.span.start).0;
        if in_callable {
            out.debuggable.insert(line);
        } else {
            out.top_level.insert(line);
        }
        match &stmt.kind {
            StmtKind::Def(f) if !f.simulate && !f.sig_only && f.from.is_none() => {
                stmt_lines_ctx(&f.body, map, true, false, out)
            }
            StmtKind::If { arms, else_ } => {
                for (_, body) in arms {
                    stmt_lines_ctx(body, map, in_callable, in_supervise, out);
                }
                if let Some(body) = else_ {
                    stmt_lines_ctx(body, map, in_callable, in_supervise, out);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => {
                stmt_lines_ctx(body, map, in_callable, in_supervise, out)
            }
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    stmt_lines_ctx(&arm.body, map, in_callable, in_supervise, out);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                stmt_lines_ctx(body, map, in_callable, in_supervise, out);
                for arm in excepts {
                    stmt_lines_ctx(&arm.body, map, in_callable, in_supervise, out);
                }
            }
            StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } => stmt_lines_ctx(
                body,
                map,
                in_callable,
                in_supervise || name == &Directive::Supervise,
                out,
            ),
            _ => {}
        }
    }
}

/// Suite/type bodies (struct/enum/impl/trait/policy/…) hold declarations, not
/// executed statements — only the `def`s embedded in them run under the
/// debugger, so only their bodies contribute debuggable lines.
fn suite_def_lines(block: &[Stmt], map: &SourceMap, out: &mut ExecutableLines) {
    for stmt in block {
        match &stmt.kind {
            StmtKind::Def(f) if !f.simulate && !f.sig_only && f.from.is_none() => {
                stmt_lines(&f.body, map, true, out)
            }
            StmtKind::Directive {
                body: Some(body), ..
            } => suite_def_lines(body, map, out),
            _ => {}
        }
    }
}

fn breakpoint_result(path: Option<&PathBuf>, specs: &[BreakpointSpec]) -> (String, BTreeSet<u32>) {
    let source = path.and_then(|path| {
        let file = std::fs::File::open(path).ok()?;
        if file.metadata().ok()?.len() > MAX_DAP_SOURCE_BYTES {
            return None;
        }
        let mut source = String::new();
        file.take(MAX_DAP_SOURCE_BYTES + 1)
            .read_to_string(&mut source)
            .ok()?;
        (source.len() as u64 <= MAX_DAP_SOURCE_BYTES).then_some(source)
    });
    let source_lines = source.as_ref().map(|s| s.lines().count()).unwrap_or(0);
    let executable = source.as_deref().map(executable_lines);
    let mut body = String::from("\"breakpoints\":[");
    let mut accepted = BTreeSet::new();
    for (index, spec) in specs.iter().enumerate() {
        if index > 0 {
            body.push(',');
        }
        let line = spec.line;
        let failure = if let Some(message) = spec.unsupported {
            Some(message)
        } else if line <= 0 || (line as usize) > source_lines {
            Some("source line not found")
        } else {
            match &executable {
                None => Some("source line not found"),
                Some(Err(())) => Some("source does not parse"),
                Some(Ok(lines)) => {
                    let line = line as u32;
                    if lines.debuggable.contains(&line) {
                        None
                    } else if lines.top_level.contains(&line) {
                        Some("line runs at module load, before the debugger can pause; set the breakpoint inside a function")
                    } else {
                        Some("line has no debuggable statement")
                    }
                }
            }
        };
        match failure {
            None => {
                accepted.insert(line as u32);
                body.push_str(&format!("{{\"verified\":true,\"line\":{line}}}"));
            }
            Some(message) => body.push_str(&format!(
                "{{\"verified\":false,\"line\":{line},\"message\":{}}}",
                jstr(message)
            )),
        }
    }
    body.push(']');
    (body, accepted)
}

fn resolve_project_source(
    program: Option<&PathBuf>,
    requested: Option<&PathBuf>,
) -> Option<PathBuf> {
    let (Some(program), Some(requested)) = (program, requested) else {
        return None;
    };
    let canonical_root = std::fs::canonicalize(program).ok()?;
    crate::loader::discover_project_modules(program, false)
        .ok()?
        .into_iter()
        .find_map(|(_, known)| {
            if &known == requested {
                return Some(known);
            }
            let relative = known.strip_prefix(&canonical_root).ok()?;
            (&program.join(relative) == requested).then_some(known)
        })
}

fn event(seq: &mut i64, name: &str, body: &str) -> Result<(), String> {
    let b = if body.is_empty() {
        String::new()
    } else {
        format!(",\"body\":{{{body}}}")
    };
    send(
        seq,
        &format!("\"type\":\"event\",\"event\":{}{}", jstr(name), b),
    )
}

fn debug_write(st: &mut DebugState, result: Result<(), String>) -> ExecResult<()> {
    if let Err(error) = result {
        st.terminated = true;
        st.cancelled = true;
        st.protocol_error = Some(error);
        return Err(Flow::Error(RtError::new(
            "DebugProtocolError",
            "failed to write DAP output",
        )));
    }
    Ok(())
}

fn debug_respond(st: &mut DebugState, req: &J, success: bool, body: &str) -> ExecResult<()> {
    let result = respond(&mut st.seq, req, success, body);
    debug_write(st, result)
}

fn debug_respond_error(st: &mut DebugState, req: &J, message: &str) -> ExecResult<()> {
    let result = respond_error(&mut st.seq, req, message);
    debug_write(st, result)
}

fn debug_reject_unsupported(st: &mut DebugState, req: &J) -> ExecResult<()> {
    let result = reject_unsupported(&mut st.seq, req);
    debug_write(st, result)
}

fn debug_event(st: &mut DebugState, name: &str, body: &str) -> ExecResult<()> {
    let result = event(&mut st.seq, name, body);
    debug_write(st, result)
}

impl DebugBootstrap {
    fn protocol_error(&self, error: String, message: &str) -> Flow {
        if let Ok(mut state) = self.state.lock() {
            state.error = Some(error);
        }
        Flow::Error(RtError::new("DebugProtocolError", message))
    }

    fn respond(&self, req: &J, success: bool, body: &str) -> ExecResult<()> {
        let mut state = self.state.lock().map_err(|_| {
            Flow::Error(RtError::new(
                "DebugProtocolError",
                "debug bootstrap state is poisoned",
            ))
        })?;
        let result = respond(&mut state.seq, req, success, body);
        drop(state);
        result.map_err(|error| self.protocol_error(error, "failed to write DAP output"))
    }

    fn respond_error(&self, req: &J, message: &str) -> ExecResult<()> {
        let mut state = self.state.lock().map_err(|_| {
            Flow::Error(RtError::new(
                "DebugProtocolError",
                "debug bootstrap state is poisoned",
            ))
        })?;
        let result = respond_error(&mut state.seq, req, message);
        drop(state);
        result.map_err(|error| self.protocol_error(error, "failed to write DAP output"))
    }

    fn event(&self, name: &str, body: &str) -> ExecResult<()> {
        let mut state = self.state.lock().map_err(|_| {
            Flow::Error(RtError::new(
                "DebugProtocolError",
                "debug bootstrap state is poisoned",
            ))
        })?;
        let result = event(&mut state.seq, name, body);
        drop(state);
        result.map_err(|error| self.protocol_error(error, "failed to write DAP output"))
    }

    fn try_receive(&self) -> Result<Result<Option<J>, String>, TryRecvError> {
        let state = self.state.lock().map_err(|_| TryRecvError::Disconnected)?;
        let Some(inbox) = &state.inbox else {
            return Err(TryRecvError::Empty);
        };
        try_receive_message(inbox, &self.input_signal)
    }

    fn receive(&self) -> Result<Option<J>, String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "debug bootstrap state is poisoned".to_string())?;
        let inbox = state
            .inbox
            .as_ref()
            .ok_or_else(|| "debug bootstrap input is unavailable".to_string())?;
        receive_message(inbox, &self.input_signal)
    }

    fn cancel(&self, req: &J) -> ExecResult<()> {
        self.respond(req, true, "")?;
        if let Ok(mut state) = self.state.lock() {
            state.cancelled = true;
        }
        Err(Flow::Error(RtError::new(
            "DebugCancelled",
            "debug session cancelled during program load",
        )))
    }

    fn pause(&self, req: &J) -> ExecResult<()> {
        self.respond(req, true, "")?;
        self.event(
            "stopped",
            "\"reason\":\"pause\",\"threadId\":1,\"allThreadsStopped\":true",
        )?;
        loop {
            let request = match self.receive() {
                Ok(Some(request)) => request,
                Ok(None) => {
                    return Err(self.protocol_error(
                        "DAP input closed while the program was loading".to_string(),
                        "DAP input closed while the program was loading",
                    ));
                }
                Err(error) => {
                    return Err(self.protocol_error(error, "invalid DAP input"));
                }
            };
            match request
                .get("command")
                .and_then(|value| value.s())
                .unwrap_or("")
            {
                "terminate" | "disconnect" => return self.cancel(&request),
                "continue" => {
                    self.respond(&request, true, "")?;
                    return Ok(());
                }
                // Stepping has no meaning while module top-level code loads:
                // answering success and resuming wholesale would be a silent
                // lie, so the request errors and the program stays paused.
                "next" | "stepIn" | "stepOut" => self.respond_error(
                    &request,
                    "stepping is unavailable while the program is loading; continue, or terminate",
                )?,
                "threads" => {
                    self.respond(&request, true, "\"threads\":[{\"id\":1,\"name\":\"main\"}]")?
                }
                "pause" => self.respond_error(&request, "debuggee is already paused")?,
                _ => self.respond_error(&request, "program is still loading")?,
            }
        }
    }

    fn poll(&self) -> ExecResult<bool> {
        if !self.input_signal.should_poll() {
            return Ok(false);
        }
        for _ in 0..MAX_DAP_REQUESTS_PER_POLL {
            let request = match self.try_receive() {
                Ok(Ok(Some(request))) => request,
                Ok(Ok(None)) | Err(TryRecvError::Disconnected) => {
                    return Err(self.protocol_error(
                        "DAP input closed while the program was loading".to_string(),
                        "DAP input closed while the program was loading",
                    ));
                }
                Ok(Err(error)) => {
                    return Err(self.protocol_error(error, "invalid DAP input"));
                }
                Err(TryRecvError::Empty) => return Ok(false),
            };
            match request
                .get("command")
                .and_then(|value| value.s())
                .unwrap_or("")
            {
                "terminate" | "disconnect" => return self.cancel(&request).map(|_| false),
                "pause" => {
                    self.pause(&request)?;
                    return Ok(false);
                }
                "threads" => {
                    self.respond(&request, true, "\"threads\":[{\"id\":1,\"name\":\"main\"}]")?
                }
                _ => self.respond_error(&request, "program is still loading")?,
            }
        }
        Ok(false)
    }
}

fn keep_first_error(slot: &mut Option<String>, result: Result<(), String>) {
    if slot.is_none() {
        *slot = result.err();
    }
}

fn debuggee_outcome(result: &ExecResult<Value>) -> (i64, Option<String>) {
    match result {
        Ok(_) => (0, None),
        Err(Flow::Error(error)) if error.kind() == "DebugCancelled" => (130, None),
        Err(Flow::Error(error)) => (
            1,
            Some(format!(
                "program failed: {} (details redacted)\n",
                error.kind()
            )),
        ),
        Err(_) => (
            1,
            Some("program failed: invalid top-level control flow\n".to_string()),
        ),
    }
}

fn redacted_summary(value: &Value) -> String {
    format!("<redacted:{}>", value.type_name())
}

fn is_debug_numeric(expr: &Expr, env: &Env) -> bool {
    match &expr.kind {
        ExprKind::Lit(Lit::Int(_) | Lit::BigInt(_) | Lit::Float(_)) => true,
        ExprKind::Name(name) => {
            matches!(
                env.get(name),
                Some(Value::Int(_) | Value::BigInt(_) | Value::Float(_))
            )
        }
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr,
        } => is_debug_numeric(expr, env),
        ExprKind::Binary { op, left, right }
            if matches!(
                op,
                BinOp::Add
                    | BinOp::Sub
                    | BinOp::Mul
                    | BinOp::Div
                    | BinOp::FloorDiv
                    | BinOp::Mod
                    | BinOp::Pow
                    | BinOp::BitOr
                    | BinOp::BitXor
                    | BinOp::BitAnd
                    | BinOp::Shl
                    | BinOp::Shr
            ) =>
        {
            is_debug_numeric(left, env) && is_debug_numeric(right, env)
        }
        _ => false,
    }
}

fn is_debug_pure(expr: &Expr, env: &Env) -> bool {
    match &expr.kind {
        ExprKind::Lit(_) | ExprKind::Name(_) | ExprKind::SqlString(_) => true,
        ExprKind::FString(parts) => parts.iter().all(|part| match part {
            FStringPart::Lit(_) => true,
            FStringPart::Expr { expr, .. } => is_debug_pure(expr, env),
        }),
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
            items.iter().all(|item| is_debug_pure(item, env))
        }
        ExprKind::Dict(items) => items
            .iter()
            .all(|(key, value)| is_debug_pure(key, env) && is_debug_pure(value, env)),
        ExprKind::Index { obj, index } => is_debug_pure(obj, env) && is_debug_pure(index, env),
        ExprKind::Slice {
            obj,
            start,
            stop,
            step,
        } => {
            is_debug_pure(obj, env)
                && start.as_deref().is_none_or(|expr| is_debug_pure(expr, env))
                && stop.as_deref().is_none_or(|expr| is_debug_pure(expr, env))
                && step.as_deref().is_none_or(|expr| is_debug_pure(expr, env))
        }
        ExprKind::Unary { op, expr } => *op != UnaryOp::SemNot && is_debug_pure(expr, env),
        ExprKind::Binary { op, left, right } => {
            let semantic = matches!(
                op,
                BinOp::SemLt
                    | BinOp::SemGt
                    | BinOp::SemLe
                    | BinOp::SemGe
                    | BinOp::SemNe
                    | BinOp::SemIn
                    | BinOp::SemAdd
                    | BinOp::SemSub
                    | BinOp::SemAnd
                    | BinOp::SemOr
                    | BinOp::SemXor
            );
            let dispatches = matches!(
                op,
                BinOp::Add
                    | BinOp::Sub
                    | BinOp::Mul
                    | BinOp::Div
                    | BinOp::FloorDiv
                    | BinOp::Mod
                    | BinOp::Pow
                    | BinOp::BitOr
                    | BinOp::BitXor
                    | BinOp::BitAnd
                    | BinOp::Shl
                    | BinOp::Shr
            );
            !semantic
                && if dispatches {
                    is_debug_numeric(left, env) && is_debug_numeric(right, env)
                } else {
                    is_debug_pure(left, env) && is_debug_pure(right, env)
                }
        }
        ExprKind::Cond { then, cond, else_ } => {
            is_debug_pure(then, env) && is_debug_pure(cond, env) && is_debug_pure(else_, env)
        }
        ExprKind::Is { value, .. } | ExprKind::Spread(value) => is_debug_pure(value, env),
        ExprKind::Attr { .. }
        | ExprKind::Call { .. }
        | ExprKind::Sim { .. }
        | ExprKind::Tap { .. }
        | ExprKind::Try(_)
        | ExprKind::Lambda { .. }
        | ExprKind::Parallel { .. }
        | ExprKind::ParallelComprehension(_)
        | ExprKind::Comprehension { .. }
        | ExprKind::Spawn(_)
        | ExprKind::Validate { .. }
        | ExprKind::Semantics(_)
        | ExprKind::Inject { .. }
        | ExprKind::SemIndex { .. } => false,
    }
}

// ---- the server -----------------------------------------------------------

/// Run the DAP server on stdio until the client disconnects.
pub fn run_dap() -> Result<(), String> {
    let mut reader = BufReader::new(std::io::stdin());
    let mut seq = 0i64;
    let mut breakpoints: BTreeMap<PathBuf, BTreeSet<u32>> = BTreeMap::new();
    let mut program: Option<PathBuf> = None;
    let mut start_request: Option<J> = None;
    let mut stop_on_entry = false;
    let mut handshake = Handshake::Initialize;

    // DAP sequencing: initialize -> launch -> initialized event ->
    // configuration requests -> configurationDone.
    loop {
        let req = match read_message(&mut reader) {
            Ok(Some(req)) => req,
            Ok(None) => return Ok(()),
            Err(error) => return Err(format!("DAP protocol error: {error}")),
        };
        let cmd = req
            .get("command")
            .and_then(|v| v.s())
            .unwrap_or("")
            .to_string();
        match cmd.as_str() {
            "initialize" if handshake == Handshake::Initialize => {
                respond(
                    &mut seq,
                    &req,
                    true,
                    "\"supportsConfigurationDoneRequest\":true,\"supportsEvaluateForHovers\":false,\"supportsTerminateRequest\":true",
                )?;
                handshake = Handshake::Launch;
            }
            "attach" if handshake == Handshake::Launch => {
                respond_error(
                    &mut seq,
                    &req,
                    "DAP attach is unavailable: use launch or the token-protected read-only web inspector",
                )?;
            }
            "launch" if handshake == Handshake::Launch => {
                let args = req.get("arguments");
                program = args
                    .and_then(|a| a.get("program"))
                    .and_then(|v| v.s())
                    .map(PathBuf::from);
                stop_on_entry = args
                    .and_then(|a| a.get("stopOnEntry"))
                    .map(|v| v.b())
                    .unwrap_or(false);
                start_request = Some(req);
                event(&mut seq, "initialized", "")?;
                handshake = Handshake::Configure;
            }
            "setBreakpoints" if handshake == Handshake::Configure => {
                let args = req.get("arguments");
                let requested = args
                    .and_then(|a| a.get("source"))
                    .and_then(|s| s.get("path"))
                    .and_then(|v| v.s())
                    .map(PathBuf::from);
                let specs = breakpoint_specs(args);
                let path = resolve_project_source(program.as_ref(), requested.as_ref());
                let (body, accepted) = breakpoint_result(path.as_ref(), &specs);
                if let Some(path) = path {
                    breakpoints.insert(path, accepted);
                }
                respond(&mut seq, &req, true, &body)?;
            }
            "setExceptionBreakpoints" if handshake == Handshake::Configure => {
                respond(&mut seq, &req, true, "\"breakpoints\":[]")?;
            }
            "threads" => respond(
                &mut seq,
                &req,
                true,
                "\"threads\":[{\"id\":1,\"name\":\"main\"}]",
            )?,
            "configurationDone" if handshake == Handshake::Configure => {
                respond(&mut seq, &req, true, "")?;
                break;
            }
            "disconnect" | "terminate" => {
                respond(&mut seq, &req, true, "")?;
                return Ok(());
            }
            "initialize"
            | "launch"
            | "attach"
            | "setBreakpoints"
            | "setExceptionBreakpoints"
            | "configurationDone" => {
                respond_error(&mut seq, &req, "DAP request is out of sequence")?;
            }
            _ => reject_unsupported(&mut seq, &req)?,
        }
    }

    let start_request = start_request
        .take()
        .ok_or_else(|| "DAP start request missing after configuration".to_string())?;
    let Some(dir) = program else {
        respond_error(&mut seq, &start_request, "no program specified")?;
        event(
            &mut seq,
            "output",
            "\"category\":\"stderr\",\"output\":\"no program specified\\n\"",
        )?;
        event(&mut seq, "exited", "\"exitCode\":1")?;
        event(&mut seq, "terminated", "")?;
        return Err("no debug program specified".to_string());
    };

    // Start framed input before loading: decorator arguments and top-level code
    // execute inside `load_for_debug` and must observe control requests.
    respond(&mut seq, &start_request, true, "")?;
    let (sender, inbox) = mpsc::sync_channel(MAX_DAP_QUEUED_REQUESTS);
    let input_signal = Arc::new(DapInputSignal::default());
    let reader_signal = input_signal.clone();
    thread::spawn(move || {
        let _closed = DapInputReaderGuard(reader_signal.clone());
        loop {
            let message = read_message(&mut reader);
            let terminal = !matches!(message, Ok(Some(_)));
            if !enqueue_input(&sender, &reader_signal, message) || terminal {
                break;
            }
        }
    });
    let bootstrap = DebugBootstrap::controlled(seq, inbox, input_signal);
    let load_result = Interp::load_for_debug(&dir, bootstrap.clone());
    let DebugBootstrapParts {
        output,
        error: bootstrap_error,
        seq: bootstrap_seq,
        inbox,
        input_signal,
        cancelled,
    } = bootstrap.take_parts()?;
    seq = bootstrap_seq;
    for (category, output) in output {
        event(
            &mut seq,
            "output",
            &format!(
                "\"category\":{},\"output\":{}",
                jstr(&category),
                jstr(&output)
            ),
        )?;
    }
    if cancelled {
        event(
            &mut seq,
            "output",
            "\"category\":\"stdout\",\"output\":\"program cancelled\\n\"",
        )?;
        event(&mut seq, "exited", "\"exitCode\":130")?;
        event(&mut seq, "terminated", "")?;
        return Ok(());
    }
    let mut interp = match load_result {
        Ok(interp) if bootstrap_error.is_none() => interp,
        Ok(_) | Err(_) => {
            event(
                &mut seq,
                "output",
                "\"category\":\"stderr\",\"output\":\"program load failed (details redacted)\\n\"",
            )?;
            event(&mut seq, "exited", "\"exitCode\":1")?;
            event(&mut seq, "terminated", "")?;
            return Err("debug program load failed".to_string());
        }
    };
    interp.debug_bootstrap = None;
    // The VM has no statement-level debug hooks yet; use the reference
    // interpreter so breakpoints, cancellation, and line events are truthful.
    interp.use_vm = false;
    interp.dbg = Some(DebugState {
        breakpoints,
        frames: Vec::new(),
        maps: BTreeMap::new(),
        module_paths: interp.source_paths.clone(),
        step: if stop_on_entry {
            StepMode::In
        } else {
            StepMode::Run
        },
        stop_depth: 0,
        run_dir: canon(dir.to_string_lossy().as_ref()),
        seq,
        inbox,
        input_signal,
        stopped: false,
        terminated: false,
        cancelled: false,
        protocol_error: None,
    });
    // Run main(); the exec_stmt hook drives pauses.
    let main_fn = interp
        .module_envs
        .get("main")
        .and_then(|env| env.get("main"));
    let load_control = interp.dap_poll_running();
    let program_result = match (load_control, main_fn) {
        (Err(flow), _) => Err(flow),
        (Ok(_), Some(main_fn)) => {
            let ctx = interp.ctx("main");
            interp.call_value(&ctx, &main_fn, Vec::new(), Vec::new(), Span::dummy())
        }
        (Ok(_), None) => Err(Flow::Error(RtError::new(
            "EntryPointError",
            "main module has no main function",
        ))),
    };

    // Teardown: close the run evidence, emit termination, then drain until disconnect.
    let (mut exit_code, mut failure) = debuggee_outcome(&program_result);
    let outcome = if exit_code == 0 {
        "ok"
    } else if exit_code == 130 {
        "cancelled"
    } else {
        "error"
    };
    let journal_error = interp.journal.finish(outcome).err();
    if journal_error.is_some() {
        exit_code = 1;
        failure = Some("audit journal finalization failed (details redacted)\n".to_string());
    }
    let Some(mut st) = interp.dbg.take() else {
        return Err("DAP protocol error: debugger state was lost during the run".into());
    };
    let mut protocol_error = st.protocol_error.take();
    if let Some(message) = failure {
        keep_first_error(
            &mut protocol_error,
            event(
                &mut st.seq,
                "output",
                &format!("\"category\":\"stderr\",\"output\":{}", jstr(&message)),
            ),
        );
    } else {
        let message = if exit_code == 130 {
            "program cancelled\n"
        } else {
            "program exited\n"
        };
        keep_first_error(
            &mut protocol_error,
            event(
                &mut st.seq,
                "output",
                &format!("\"category\":\"stdout\",\"output\":{}", jstr(message)),
            ),
        );
    }
    keep_first_error(
        &mut protocol_error,
        event(&mut st.seq, "exited", &format!("\"exitCode\":{exit_code}")),
    );
    keep_first_error(&mut protocol_error, event(&mut st.seq, "terminated", ""));
    if protocol_error.is_some() {
        st.terminated = true;
    }
    while !st.terminated {
        let req = match receive_message(&st.inbox, &st.input_signal) {
            Ok(Some(req)) => req,
            Ok(None) => break,
            Err(error) => return Err(format!("DAP protocol error: {error}")),
        };
        match req.get("command").and_then(|v| v.s()).unwrap_or("") {
            "disconnect" | "terminate" => {
                respond(&mut st.seq, &req, true, "")?;
                st.terminated = true;
            }
            _ => reject_unsupported(&mut st.seq, &req)?,
        }
    }
    if let Some(error) = protocol_error {
        return Err(format!("DAP protocol error: {error}"));
    }
    if let Some(error) = journal_error {
        return Err(format!("DAP journal error: {error}"));
    }
    Ok(())
}

fn canon(p: &str) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p))
}

impl Interp {
    pub(crate) fn debug_protocol_active(&self) -> bool {
        self.dbg.is_some() || self.debug_bootstrap.is_some()
    }

    pub(crate) fn check_debug_bootstrap(&mut self) -> Result<(), String> {
        let Some(bootstrap) = self.debug_bootstrap.clone() else {
            return Ok(());
        };
        bootstrap.poll().map_err(|flow| match flow {
            Flow::Error(error) => format!("{}: {}", error.kind(), error.message()),
            _ => "debug bootstrap produced invalid control flow".to_string(),
        })?;
        bootstrap.check()
    }

    pub(crate) fn dbg_output(&mut self, category: &str, output: &str) -> bool {
        if self.suppress_program_output {
            return true;
        }
        if let Some(st) = self.dbg.as_mut() {
            let result = event(
                &mut st.seq,
                "output",
                &format!(
                    "\"category\":{},\"output\":{}",
                    jstr(category),
                    jstr(output)
                ),
            );
            if let Err(error) = result {
                st.terminated = true;
                st.cancelled = true;
                st.protocol_error = Some(error);
            }
            return true;
        }
        if let Some(bootstrap) = self.debug_bootstrap.as_mut() {
            bootstrap.record(category, output);
            return true;
        }
        false
    }

    fn dap_poll_running(&mut self) -> ExecResult<bool> {
        if self.dbg.is_none() {
            return match self.debug_bootstrap.clone() {
                Some(bootstrap) => bootstrap.poll(),
                None => Ok(false),
            };
        }
        if !self
            .dbg
            .as_ref()
            .is_some_and(|state| state.input_signal.should_poll())
        {
            return Ok(false);
        }
        for _ in 0..MAX_DAP_REQUESTS_PER_POLL {
            let message = {
                let Some(st) = self.dbg.as_ref() else {
                    return Ok(false);
                };
                if st.protocol_error.is_some() {
                    return Err(Flow::Error(RtError::new(
                        "DebugProtocolError",
                        "failed to write DAP output",
                    )));
                }
                try_receive_message(&st.inbox, &st.input_signal)
            };
            let req = match message {
                Ok(Ok(Some(req))) => req,
                Ok(Ok(None)) | Err(TryRecvError::Disconnected) => {
                    let st = self.dbg.as_mut().unwrap();
                    st.terminated = true;
                    st.cancelled = true;
                    st.protocol_error =
                        Some("DAP input closed while the program was running".into());
                    return Err(Flow::Error(RtError::new(
                        "DebugProtocolError",
                        "DAP input closed while the program was running",
                    )));
                }
                Ok(Err(error)) => {
                    let st = self.dbg.as_mut().unwrap();
                    st.terminated = true;
                    st.cancelled = true;
                    st.protocol_error = Some(error);
                    return Err(Flow::Error(RtError::new(
                        "DebugProtocolError",
                        "invalid DAP input",
                    )));
                }
                Err(TryRecvError::Empty) => return Ok(false),
            };
            match req.get("command").and_then(|value| value.s()).unwrap_or("") {
                "terminate" | "disconnect" => {
                    let st = self.dbg.as_mut().unwrap();
                    debug_respond(st, &req, true, "")?;
                    st.terminated = true;
                    st.cancelled = true;
                    return Err(Flow::Error(RtError::new(
                        "DebugCancelled",
                        "debug session cancelled",
                    )));
                }
                "pause" => {
                    let st = self.dbg.as_mut().unwrap();
                    debug_respond(st, &req, true, "")?;
                    return Ok(true);
                }
                "threads" => {
                    let st = self.dbg.as_mut().unwrap();
                    debug_respond(st, &req, true, "\"threads\":[{\"id\":1,\"name\":\"main\"}]")?;
                }
                "setBreakpoints" => self.dap_set_breakpoints(&req)?,
                _ => {
                    let st = self.dbg.as_mut().unwrap();
                    debug_respond_error(st, &req, "debuggee is running")?;
                }
            }
        }
        Ok(false)
    }

    /// Push a debug frame for a function call (§5.48).
    pub(crate) fn dbg_push(&mut self, name: &str, module: &str, env: &Env) {
        if let Some(st) = self.dbg.as_mut() {
            st.frames.push(DbgFrame {
                name: name.to_string(),
                module: module.to_string(),
                line: 0,
                env: env.clone(),
            });
        }
    }

    pub(crate) fn dbg_pop(&mut self) {
        if let Some(st) = self.dbg.as_mut() {
            st.frames.pop();
        }
    }

    /// Debug hook, called before each statement. Updates the current frame line
    /// and pauses on a breakpoint or a step target.
    pub(crate) fn dbg_step(&mut self, module: &str, span: Span) -> ExecResult<()> {
        let pause_requested = self.dap_poll_running()?;
        let Some(st) = self.dbg.as_ref() else {
            return Ok(());
        };
        if st.cancelled {
            return Err(Flow::Error(RtError::new(
                "DebugCancelled",
                "debug session cancelled",
            )));
        }
        if !pause_requested
            && st.step == StepMode::Run
            && st.breakpoints.values().all(BTreeSet::is_empty)
        {
            return Ok(());
        }
        // Clone the module source first (separate field) so the `dbg` borrow is
        // exclusive below.
        let src = self.sources.get(module).cloned();
        let (at_bp, at_step) = {
            let Some(st) = self.dbg.as_mut() else {
                return Ok(());
            };
            if !st.maps.contains_key(module) {
                st.maps
                    .insert(module.to_string(), SourceMap::new(&src.unwrap_or_default()));
            }
            let line = st
                .maps
                .get(module)
                .map(|m| m.locate(span.start).0)
                .unwrap_or(0);
            if let Some(f) = st.frames.last_mut() {
                f.line = line;
            }
            let depth = st.frames.len();
            let file = st.module_path(module);
            let at_bp = st
                .breakpoints
                .get(&file)
                .map(|s| s.contains(&line))
                .unwrap_or(false);
            let at_step = match st.step {
                StepMode::Run => false,
                StepMode::In => true,
                StepMode::Over => depth <= st.stop_depth,
                StepMode::Out => depth < st.stop_depth,
            };
            (at_bp, at_step)
        };
        if at_bp || at_step || pause_requested {
            let reason = if at_bp {
                "breakpoint"
            } else if pause_requested {
                "pause"
            } else {
                "step"
            };
            self.dap_pause(reason)?;
        }
        Ok(())
    }

    /// Update the innermost frame's line for `span` (the same mapping
    /// `dbg_step` maintains) so a stop initiated outside the step hook
    /// reports an exact source position.
    fn dbg_touch_line(&mut self, module: &str, span: Span) {
        let src = self.sources.get(module).cloned();
        if let Some(st) = self.dbg.as_mut() {
            if !st.maps.contains_key(module) {
                st.maps
                    .insert(module.to_string(), SourceMap::new(&src.unwrap_or_default()));
            }
            let line = st
                .maps
                .get(module)
                .map(|m| m.locate(span.start).0)
                .unwrap_or(0);
            if let Some(f) = st.frames.last_mut() {
                f.line = line;
            }
        }
    }

    /// `breakpoint [when guard]` (§5.26/§5.48): with a DAP session attached,
    /// pause with reason `breakpoint`. The optional guard must pass the same
    /// side-effect-free allowlist as debug `evaluate` — a breakpoint check must
    /// never mutate the program it observes — and is decided through the checked
    /// truth boundary. Without a debugger the statement is the documented no-op
    /// (JavaScript `debugger;` semantics).
    pub(crate) fn exec_breakpoint_stmt(
        &mut self,
        ctx: &Ctx,
        when: Option<&Expr>,
        span: Span,
    ) -> ExecResult<()> {
        if self.dbg.is_none() {
            return Ok(());
        }
        if let Some(guard) = when {
            if !is_debug_pure(guard, &ctx.env) {
                return self.err_at(
                    ctx,
                    span,
                    "DebugUnsupported",
                    "a `breakpoint when` guard must be side-effect-free under the debugger: calls, mutation, attribute access, and effectful syntax are rejected",
                );
            }
            let value = self.eval(ctx, guard)?;
            if !self.checked_truth(ctx, span, &value)? {
                return Ok(());
            }
        }
        self.dbg_touch_line(&ctx.module, span);
        self.dap_pause("breakpoint")
    }

    /// The re-entrant pause loop: emit `stopped`, then answer DAP requests until
    /// the client resumes.
    fn dap_pause(&mut self, reason: &str) -> ExecResult<()> {
        {
            let st = self.dbg.as_mut().unwrap();
            st.stopped = true;
            debug_event(
                st,
                "stopped",
                &format!(
                    "\"reason\":{},\"threadId\":1,\"allThreadsStopped\":true",
                    jstr(reason)
                ),
            )?;
        }
        loop {
            let req = {
                let st = self.dbg.as_mut().unwrap();
                match receive_message(&st.inbox, &st.input_signal) {
                    Ok(Some(req)) => req,
                    Ok(None) => {
                        st.terminated = true;
                        st.cancelled = true;
                        st.protocol_error =
                            Some("DAP input closed while the program was paused".to_string());
                        return Err(Flow::Error(RtError::new(
                            "DebugProtocolError",
                            "DAP input closed while the program was paused",
                        )));
                    }
                    Err(error) => {
                        st.terminated = true;
                        st.cancelled = true;
                        st.protocol_error = Some(error);
                        return Err(Flow::Error(RtError::new(
                            "DebugProtocolError",
                            "invalid DAP input",
                        )));
                    }
                }
            };
            let cmd = req
                .get("command")
                .and_then(|v| v.s())
                .unwrap_or("")
                .to_string();
            match cmd.as_str() {
                "threads" => {
                    let st = self.dbg.as_mut().unwrap();
                    debug_respond(st, &req, true, "\"threads\":[{\"id\":1,\"name\":\"main\"}]")?;
                }
                "stackTrace" => self.dap_stack_trace(&req)?,
                "scopes" => self.dap_scopes(&req)?,
                "variables" => self.dap_variables(&req)?,
                "evaluate" => self.dap_evaluate(&req)?,
                "setBreakpoints" => {
                    // Allow updating breakpoints while paused.
                    self.dap_set_breakpoints(&req)?;
                }
                "continue" => {
                    let st = self.dbg.as_mut().unwrap();
                    st.step = StepMode::Run;
                    st.stopped = false;
                    debug_respond(st, &req, true, "\"allThreadsContinued\":true")?;
                    return Ok(());
                }
                "next" => {
                    let st = self.dbg.as_mut().unwrap();
                    st.step = StepMode::Over;
                    st.stop_depth = st.frames.len();
                    st.stopped = false;
                    debug_respond(st, &req, true, "")?;
                    return Ok(());
                }
                "stepIn" => {
                    let st = self.dbg.as_mut().unwrap();
                    st.step = StepMode::In;
                    st.stopped = false;
                    debug_respond(st, &req, true, "")?;
                    return Ok(());
                }
                "stepOut" => {
                    let st = self.dbg.as_mut().unwrap();
                    st.step = StepMode::Out;
                    st.stop_depth = st.frames.len();
                    st.stopped = false;
                    debug_respond(st, &req, true, "")?;
                    return Ok(());
                }
                "disconnect" | "terminate" => {
                    let st = self.dbg.as_mut().unwrap();
                    st.terminated = true;
                    st.cancelled = true;
                    debug_respond(st, &req, true, "")?;
                    return Err(Flow::Error(RtError::new(
                        "DebugCancelled",
                        "debug session cancelled",
                    )));
                }
                _ => {
                    let st = self.dbg.as_mut().unwrap();
                    debug_reject_unsupported(st, &req)?;
                }
            }
        }
    }

    fn dap_set_breakpoints(&mut self, req: &J) -> ExecResult<()> {
        let args = req.get("arguments");
        let requested = args
            .and_then(|a| a.get("source"))
            .and_then(|s| s.get("path"))
            .and_then(|v| v.s())
            .map(PathBuf::from);
        let specs = breakpoint_specs(args);
        let path = requested.and_then(|requested| {
            self.dbg
                .as_ref()
                .unwrap()
                .module_paths
                .values()
                .find(|module_path| **module_path == requested)
                .cloned()
        });
        let (body, accepted) = breakpoint_result(path.as_ref(), &specs);
        let st = self.dbg.as_mut().unwrap();
        if let Some(path) = path {
            st.breakpoints.insert(path, accepted);
        }
        debug_respond(st, req, true, &body)
    }

    fn dap_stack_trace(&mut self, req: &J) -> ExecResult<()> {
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
        debug_respond(st, req, true, &frames)
    }

    fn dap_scopes(&mut self, req: &J) -> ExecResult<()> {
        let frame_id = req
            .get("arguments")
            .and_then(|a| a.get("frameId"))
            .and_then(|v| v.i())
            .unwrap_or(-1);
        let frame_exists = frame_id >= 0
            && self
                .dbg
                .as_ref()
                .is_some_and(|st| st.frames.get(frame_id as usize).is_some());
        if !frame_exists {
            let st = self.dbg.as_mut().unwrap();
            return debug_respond_error(st, req, "unknown DAP frameId");
        }
        // variablesReference = frameId + 1 (reserve 0 as "none").
        let vref = frame_id + 1;
        let st = self.dbg.as_mut().unwrap();
        debug_respond(
            st,
            req,
            true,
            &format!("\"scopes\":[{{\"name\":\"Locals\",\"variablesReference\":{vref},\"expensive\":false}}]"),
        )
    }

    fn dap_variables(&mut self, req: &J) -> ExecResult<()> {
        let vref = req
            .get("arguments")
            .and_then(|a| a.get("variablesReference"))
            .and_then(|v| v.i())
            .unwrap_or(0);
        if vref <= 0 {
            let st = self.dbg.as_mut().unwrap();
            return debug_respond_error(st, req, "unknown DAP variablesReference");
        }
        let idx = (vref - 1) as usize;
        let st = self.dbg.as_ref().unwrap();
        let Some(frame) = st.frames.get(idx) else {
            let st = self.dbg.as_mut().unwrap();
            return debug_respond_error(st, req, "unknown DAP variablesReference");
        };
        let vars = frame.env.locals();
        let mut body = String::from("\"variables\":[");
        for (i, (name, val)) in vars.iter().enumerate() {
            if i > 0 {
                body.push(',');
            }
            body.push_str(&format!(
                "{{\"name\":{},\"value\":{},\"type\":{},\"variablesReference\":0}}",
                jstr(name),
                jstr(&redacted_summary(val)),
                jstr(&val.type_name())
            ));
        }
        body.push(']');
        let st = self.dbg.as_mut().unwrap();
        debug_respond(st, req, true, &body)
    }

    fn dap_evaluate(&mut self, req: &J) -> ExecResult<()> {
        let expr = req
            .get("arguments")
            .and_then(|a| a.get("expression"))
            .and_then(|v| v.s())
            .unwrap_or("")
            .to_string();
        let requested_frame = req
            .get("arguments")
            .and_then(|a| a.get("frameId"))
            .and_then(|v| v.i());
        let (module, env) = {
            let st = self.dbg.as_ref().unwrap();
            let frame_id = requested_frame.unwrap_or(st.frames.len() as i64 - 1);
            let Some(frame) = usize::try_from(frame_id)
                .ok()
                .and_then(|id| st.frames.get(id))
            else {
                let st = self.dbg.as_mut().unwrap();
                return debug_respond_error(st, req, "unknown DAP frameId");
            };
            (frame.module.clone(), frame.env.clone())
        };
        let module_ast = match sema_core::parser::parse(&expr) {
            Ok(module_ast) => module_ast,
            Err(_) => {
                let st = self.dbg.as_mut().unwrap();
                return debug_respond_error(st, req, "debug expression did not parse");
            }
        };
        let expression = match module_ast.decls.as_slice() {
            [sema_core::ast::Decl {
                kind:
                    sema_core::ast::DeclKind::Stmt(sema_core::ast::Stmt {
                        kind: sema_core::ast::StmtKind::Expr(expression),
                        ..
                    }),
                ..
            }] => expression,
            _ => {
                let st = self.dbg.as_mut().unwrap();
                return debug_respond_error(
                    st,
                    req,
                    "debug evaluate accepts exactly one expression",
                );
            }
        };
        if !is_debug_pure(expression, &env) {
            let st = self.dbg.as_mut().unwrap();
            return debug_respond_error(
                st,
                req,
                "debug evaluate rejects calls, mutation, attribute access, and effectful syntax",
            );
        }
        let ctx = Ctx { module, env };
        let value = match self.eval(&ctx, expression) {
            Ok(value) => value,
            Err(Flow::Error(error)) => {
                let st = self.dbg.as_mut().unwrap();
                return debug_respond_error(
                    st,
                    req,
                    &format!(
                        "debug evaluation failed with {} (details redacted)",
                        error.kind()
                    ),
                );
            }
            Err(_) => {
                let st = self.dbg.as_mut().unwrap();
                return debug_respond_error(st, req, "debug evaluation produced control flow");
            }
        };
        let st = self.dbg.as_mut().unwrap();
        debug_respond(
            st,
            req,
            true,
            &format!(
                "\"result\":{},\"type\":{},\"variablesReference\":0",
                jstr(&redacted_summary(&value)),
                jstr(&value.type_name())
            ),
        )
    }
}

impl DebugState {
    fn module_path(&self, module: &str) -> PathBuf {
        self.module_paths
            .get(module)
            .cloned()
            .unwrap_or_else(|| self.run_dir.join("src").join(format!("{module}.sema")))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{Cursor, Error};

    use super::*;

    fn frame(payload: &str) -> Vec<u8> {
        format!("Content-Length: {}\r\n\r\n{payload}", payload.len()).into_bytes()
    }

    fn parse_expression(source: &str) -> Expr {
        let module = sema_core::parser::parse(source).unwrap();
        match &module.decls[0].kind {
            sema_core::ast::DeclKind::Stmt(sema_core::ast::Stmt {
                kind: sema_core::ast::StmtKind::Expr(expression),
                ..
            }) => expression.clone(),
            _ => panic!("expected expression: {source}"),
        }
    }

    #[test]
    fn debug_load_rejects_top_level_c_before_linking() {
        let root = std::env::temp_dir().join(format!(
            "sema-debug-load-c-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("foreign")).unwrap();
        fs::write(
            root.join("foreign/missing.c"),
            "double identity(double value) { return value; }\n",
        )
        .unwrap();
        fs::write(
            root.join("src/main.sema"),
            "bridge c.abi cmath from \"foreign/missing.c\":\n    expose def identity(value: f64) -> f64 !{ffi.call}:\n        symbol \"identity\"\n\ncmath.identity(1.0)\n\ndef main() -> None !{}:\n    pass\n",
        )
        .unwrap();
        let error = match Interp::load_for_debug(&root, DebugBootstrap::default()) {
            Ok(_) => panic!("debug load unexpectedly executed an in-process C bridge"),
            Err(error) => error,
        };
        let journal = fs::read_dir(root.join(".sema/runs"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| fs::read_to_string(entry.path().join("journal.jsonl")).ok())
            .collect::<Vec<_>>()
            .join("\n");
        let _ = fs::remove_dir_all(root);
        assert!(error.contains("DebugUnsupported"), "{error}");
        assert!(!journal.contains("\"kind\":\"bridge.c.discover\""));
        assert!(!journal.contains("\"kind\":\"bridge.compile\""));
        assert!(!journal.contains("\"kind\":\"extern.call\""));
    }

    #[test]
    fn debug_load_output_is_bounded() {
        let mut bootstrap = DebugBootstrap::default();
        bootstrap.record("stdout", &"x".repeat(MAX_DAP_BOOTSTRAP_OUTPUT_BYTES + 1));
        assert!(bootstrap.check().is_err());
        assert!(bootstrap.state.lock().unwrap().output.is_empty());
    }

    #[test]
    fn reads_a_bounded_dap_frame() {
        let mut input = Cursor::new(frame(r#"{"seq":7,"command":"threads"}"#));
        let request = read_message(&mut input).unwrap().unwrap();
        assert_eq!(request.get("seq").and_then(J::i), Some(7));
        assert_eq!(request.get("command").and_then(J::s), Some("threads"));
    }

    #[test]
    fn pending_input_fast_path_drains_queued_control_exactly() {
        let signal = DapInputSignal::default();
        let (sender, inbox) = mpsc::sync_channel(2);
        assert!(!signal.should_poll());
        let request = json::parse(r#"{"seq":8,"command":"pause"}"#).unwrap();
        assert!(enqueue_input(&sender, &signal, Ok(Some(request))));
        assert!(signal.should_poll());
        assert_eq!(signal.pending(), 1);

        let received = try_receive_message(&inbox, &signal)
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(received.get("command").and_then(J::s), Some("pause"));
        assert_eq!(signal.pending(), 0);
        assert!(!signal.should_poll());
    }

    #[test]
    fn pending_input_surfaces_eof_and_protocol_error_without_stale_counts() {
        let signal = DapInputSignal::default();
        let (sender, inbox) = mpsc::sync_channel(2);
        assert!(enqueue_input(&sender, &signal, Ok(None)));
        assert!(receive_message(&inbox, &signal).unwrap().is_none());
        assert_eq!(signal.pending(), 0);

        assert!(enqueue_input(
            &sender,
            &signal,
            Err("malformed frame".to_string())
        ));
        assert_eq!(
            receive_message(&inbox, &signal).unwrap_err(),
            "malformed frame"
        );
        assert_eq!(signal.pending(), 0);
    }

    #[test]
    fn reader_exit_wakes_the_fast_path_even_without_a_terminal_message() {
        let signal = Arc::new(DapInputSignal::default());
        let (sender, inbox) = mpsc::sync_channel(1);
        let guard = DapInputReaderGuard(signal.clone());
        drop(sender);
        drop(guard);

        assert!(signal.should_poll());
        assert!(matches!(
            try_receive_message(&inbox, &signal),
            Err(TryRecvError::Disconnected)
        ));
        assert_eq!(signal.pending(), 0);
    }

    #[test]
    fn pending_counter_is_bounded_and_preserves_reservation_before_enqueue() {
        let signal = DapInputSignal::default();
        for _ in 0..MAX_DAP_PENDING_INPUTS {
            assert!(signal.reserve());
        }
        assert!(!signal.reserve());
        assert_eq!(signal.pending(), MAX_DAP_PENDING_INPUTS);
        for _ in 0..MAX_DAP_PENDING_INPUTS {
            signal.consume();
        }
        assert_eq!(signal.pending(), 0);

        let (sender, inbox) = mpsc::sync_channel(1);
        assert!(signal.reserve());
        assert!(matches!(
            try_receive_message(&inbox, &signal),
            Err(TryRecvError::Empty)
        ));
        assert_eq!(signal.pending(), 1);
        sender.send(Ok(None)).unwrap();
        assert!(try_receive_message(&inbox, &signal)
            .unwrap()
            .unwrap()
            .is_none());
        assert_eq!(signal.pending(), 0);
    }

    #[test]
    fn failed_enqueue_releases_its_pending_reservation() {
        let signal = DapInputSignal::default();
        let (sender, inbox) = mpsc::sync_channel(1);
        drop(inbox);
        assert!(!enqueue_input(&sender, &signal, Ok(None)));
        assert_eq!(signal.pending(), 0);
        assert!(!signal.should_poll());
    }

    #[test]
    fn rejects_oversized_content_before_reading_a_payload() {
        let header = format!("Content-Length: {}\r\n\r\n", MAX_DAP_CONTENT_BYTES + 1);
        let error = read_message(&mut Cursor::new(header)).unwrap_err();
        assert!(error.contains("exceeds"));
    }

    #[test]
    fn rejects_malformed_and_truncated_frames_loudly() {
        for input in [
            b"Content-Length: nope\r\n\r\n".as_slice(),
            b"Other: 1\r\n\r\n{}".as_slice(),
            b"Content-Length: 3\r\nContent-Length: 3\r\n\r\n{}".as_slice(),
            b"Content-Length: 3\r\n\r\n{}".as_slice(),
            b"Content-Length: 4\r\n\r\ntruX".as_slice(),
        ] {
            assert!(read_message(&mut Cursor::new(input)).is_err());
        }
    }

    #[test]
    fn rejects_trailing_json_and_truncated_unicode_without_panicking() {
        for payload in [r#"{} garbage"#, r#"{"x":"\u1"}"#] {
            assert!(read_message(&mut Cursor::new(frame(payload))).is_err());
        }
    }

    #[test]
    fn parses_utf8_and_utf16_surrogate_pairs_exactly() {
        let request = json::parse(r#"{"text":"Grüße 😀 \ud83d\ude80"}"#).unwrap();
        assert_eq!(request.get("text").and_then(J::s), Some("Grüße 😀 🚀"));
        for payload in [
            r#"{"x":"\ud800"}"#,
            r#"{"x":"\udc00"}"#,
            r#"{"x":"\ud800\u0041"}"#,
            r#"{"x":"\x"}"#,
            "{\"x\":\"line\nbreak\"}",
        ] {
            assert!(json::parse(payload).is_none(), "accepted {payload:?}");
        }
    }

    #[test]
    fn requires_json_commas_and_number_grammar() {
        for payload in ["0", "-0", "12", "-12", "1.5", "1e2", "-1.2E-3"] {
            assert!(json::parse(payload).is_some(), "rejected {payload}");
        }
        for payload in [
            "+1",
            "01",
            "-01",
            ".5",
            "1.",
            "1e",
            "1e+",
            "--1",
            r#"{"a":1 "b":2}"#,
            r#"{"a":1,}"#,
            "[1 2]",
            "[1,]",
            "\u{a0}0",
        ] {
            assert!(json::parse(payload).is_none(), "accepted {payload:?}");
        }
    }

    #[test]
    fn rejects_excessive_json_nesting() {
        let payload = format!(
            "{}0{}",
            "[".repeat(MAX_DAP_JSON_DEPTH + 1),
            "]".repeat(MAX_DAP_JSON_DEPTH + 1)
        );
        assert!(read_message(&mut Cursor::new(frame(&payload))).is_err());
    }

    #[test]
    fn unsupported_response_is_unsuccessful_and_useful() {
        let request = json::parse(r#"{"seq":4,"command":"danger"}"#).unwrap();
        let response = error_response(&request, "unsupported DAP request: danger");
        assert!(response.contains(r#""success":false"#));
        assert!(response.contains("unsupported DAP request: danger"));
    }

    #[test]
    fn debug_evaluate_accepts_numeric_reads_but_rejects_effects() {
        let env = Env::new();
        env.declare("number", Value::Int(8));
        assert!(is_debug_pure(&parse_expression("number // 2"), &env));
        for source in ["danger()", "object.field", "1 ~+ 2"] {
            assert!(!is_debug_pure(&parse_expression(source), &env));
        }
    }

    #[test]
    fn debugger_summaries_and_failures_do_not_expose_payloads() {
        let sensitive = "sentinel-private-payload";
        assert!(!redacted_summary(&Value::str(sensitive)).contains(sensitive));
        let failure = Err(Flow::Error(RtError::with_evidence(
            "ProofFailure",
            sensitive,
            vec![Value::str(sensitive)],
        )));
        let (exit_code, output) = debuggee_outcome(&failure);
        assert_eq!(exit_code, 1);
        assert!(!output.unwrap().contains(sensitive));
    }

    #[test]
    fn debug_cancellation_has_a_nonzero_exit_code() {
        let cancelled = Err(Flow::Error(RtError::new("DebugCancelled", "cancelled")));
        assert_eq!(debuggee_outcome(&cancelled), (130, None));
    }

    #[test]
    fn frame_write_and_flush_failures_are_returned() {
        struct BrokenWrite;
        impl Write for BrokenWrite {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(Error::other("write sentinel"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        struct BrokenFlush;
        impl Write for BrokenFlush {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Err(Error::other("flush sentinel"))
            }
        }

        assert!(write_frame(&mut BrokenWrite, "{}")
            .unwrap_err()
            .contains("write sentinel"));
        assert!(write_frame(&mut BrokenFlush, "{}")
            .unwrap_err()
            .contains("flush sentinel"));
    }

    #[test]
    fn executable_lines_classify_bodies_toplevel_and_inert_lines() {
        let source = concat!(
            "top = 1\n",                        // 1: top-level
            "\n",                               // 2: blank
            "# comment\n",                      // 3: comment
            "def main() -> None !{}:\n",        // 4: signature
            "    mut x = top\n",                // 5: debuggable
            "    if x > 0:\n",                  // 6: debuggable
            "        mut x = x - 1\n",          // 7: debuggable (nested)
            "\n",                               // 8: blank
            "test \"never runs under dap\":\n", // 9: assure-only
            "    ensure top == 1\n",            // 10: assure-only
        );
        let lines = executable_lines(source).expect("source parses");
        assert!(lines.top_level.contains(&1));
        for line in [5, 6, 7] {
            assert!(lines.debuggable.contains(&line), "line {line} debuggable");
        }
        for line in [2, 3, 4, 9, 10] {
            assert!(
                !lines.debuggable.contains(&line) && !lines.top_level.contains(&line),
                "line {line} must be inert"
            );
        }
    }

    #[test]
    fn supervise_config_and_heal_lines_are_not_debuggable() {
        // Config clauses are stripped from the executed work and heal-gauntlet
        // bodies run outside the statement hook — verifying breakpoints there
        // would lie. Work statements (incl. the return) stay debuggable.
        let source = concat!(
            "def robust(x: int) -> int !{code.patch}:\n", // 1
            "    supervise cycle:\n",                     // 2: directive
            "        restart limit=2\n",                  // 3: config — dead
            "        fallback 0\n",                       // 4: config — dead
            "        heal attempts=1:\n",                 // 5: heal — dead
            "            require true\n",                 // 6: heal body — dead
            "        return x + 1\n",                     // 7: work — debuggable
            "    return 0\n",                             // 8: debuggable
        );
        let lines = executable_lines(source).expect("source parses");
        for line in [3u32, 4, 5, 6] {
            assert!(
                !lines.debuggable.contains(&line),
                "line {line} can never fire and must not verify"
            );
        }
        for line in [2u32, 7, 8] {
            assert!(lines.debuggable.contains(&line), "line {line} debuggable");
        }
    }

    #[test]
    fn breakpoint_specs_reject_conditional_fields_loudly() {
        let request = json::parse(
            r#"{"breakpoints":[{"line":5},{"line":6,"condition":"x > 1"},{"line":7,"hitCondition":"3"},{"line":8,"logMessage":"hi"}]}"#,
        )
        .unwrap();
        let specs = breakpoint_specs(Some(&request));
        assert_eq!(specs.len(), 4);
        assert!(specs[0].unsupported.is_none());
        assert_eq!(
            specs[1].unsupported,
            Some("conditional breakpoints are not supported")
        );
        assert_eq!(
            specs[2].unsupported,
            Some("hit-count breakpoints are not supported")
        );
        assert_eq!(specs[3].unsupported, Some("log points are not supported"));
    }
}
