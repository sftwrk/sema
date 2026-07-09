//! Sema ↔ Python bridge (LANGUAGE §5.44) — a persistent in-process worker.
//!
//! A single long-lived Python process (started lazily, reused across all calls)
//! speaks a tiny JSON-lines protocol. Values marshal as JSON; anything not
//! JSON-serializable (a NumPy array, a class instance, a module) is kept in the
//! worker's object registry and returned to Sema as an **object handle**. Those
//! handles dispatch natively: `obj.attr` and `obj.method(args)` on a Python
//! object route back to the worker, so Python classes/types are usable from Sema
//! seamlessly (Sema source):
//!
//! ```text
//! np = python.import("numpy")
//! a  = np.array([1, 2, 3])
//! total = a.sum()            # -> 6, all through one warm Python process
//! ```
//!
//! The worker is chosen by `config python.bin` → `$SEMA_PYTHON` → `python3`
//! (point it at a `.sema` env managed by `sema add`, which installs via uv).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::rc::Rc;

use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::{StructVal, Value};

const WORKER_SRC: &str = r#"
import sys, json, importlib
# The protocol owns real stdout; any print() from imported code goes to stderr so
# it can never corrupt the JSON channel (robustness, §5.40).
_out = sys.stdout
sys.stdout = sys.stderr
_objs = {}
_next = [1]
# Loaded bridge modules (python.inline file / python.isolated inline source),
# keyed by a stable id so a module's top level executes exactly once.
_mods = {}
def reg(o):
    i = _next[0]; _next[0] += 1; _objs[i] = o
    r = repr(o)
    return {"obj": {"__pyobj__": i, "repr": r[:200], "type": type(o).__name__}}
def to_native(o):
    # numpy / torch SCALARS -> plain Python so they marshal as values. Arrays
    # stay handles so their methods (.sum(), .mean(), ...) dispatch natively;
    # call .tolist() explicitly to get a Sema list.
    t = type(o).__module__
    if t and (t.startswith("numpy") or t.startswith("torch")):
        if hasattr(o, "item") and getattr(o, "ndim", 1) == 0:
            try: return o.item()
            except Exception: pass
    return o
def marshal(o):
    o = to_native(o)
    try:
        json.dumps(o); return {"value": o}
    except (TypeError, ValueError):
        return reg(o)
def resolve(x):
    if isinstance(x, dict) and "__pyobj__" in x:
        return _objs[x["__pyobj__"]]
    if isinstance(x, list):
        return [resolve(v) for v in x]
    if isinstance(x, dict):
        return {k: resolve(v) for k, v in x.items()}
    return x
def handle(msg):
    op = msg["op"]
    if op == "import":
        return marshal(importlib.import_module(msg["module"]))
    if op == "getattr":
        return marshal(getattr(_objs[msg["handle"]], msg["name"]))
    if op == "call":
        f = _objs[msg["handle"]]
        args = resolve(msg.get("args", []))
        kwargs = resolve(msg.get("kwargs", {}))
        return marshal(f(*args, **kwargs))
    if op == "target":
        m = importlib.import_module(msg["module"])
        f = getattr(m, msg["name"])
        args = resolve(msg.get("args", []))
        kwargs = resolve(msg.get("kwargs", {}))
        return marshal(f(*args, **kwargs))
    if op == "defmodule":
        # Execute a bridge module's source once, under its own namespace.
        mid = msg["id"]
        if mid not in _mods:
            ns = {"__name__": "sema_bridge_" + str(len(_mods))}
            exec(msg["code"], ns)
            _mods[mid] = ns
        return {"value": None}
    if op == "modcall":
        ns = _mods[msg["id"]]
        f = ns[msg["name"]]
        args = resolve(msg.get("args", []))
        kwargs = resolve(msg.get("kwargs", {}))
        return marshal(f(*args, **kwargs))
    if op == "str":
        return {"value": str(_objs[msg["handle"]])}
    if op == "free":
        _objs.pop(msg.get("handle"), None); return {"value": None}
    return {"error": "unknown op " + op}
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    try:
        resp = handle(json.loads(line))
    except Exception as e:
        resp = {"error": type(e).__name__ + ": " + str(e)}
    _out.write(json.dumps(resp) + "\n"); _out.flush()
"#;

/// The long-lived Python worker.
pub struct PyWorker {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    reader: BufReader<std::process::ChildStdout>,
}

impl PyWorker {
    fn start(root: &std::path::Path, program: &str, args: &[String]) -> Result<PyWorker, String> {
        let mut child = std::process::Command::new(program)
            .args(args)
            .current_dir(root)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn python worker ({program}): {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        Ok(PyWorker { child, stdin, reader: BufReader::new(stdout) })
    }

    fn request(&mut self, json: &str) -> Result<Value, String> {
        writeln!(self.stdin, "{json}").map_err(|e| e.to_string())?;
        self.stdin.flush().ok();
        let mut line = String::new();
        if self.reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Err("python worker closed".into());
        }
        let resp = crate::json::parse(line.trim()).map_err(|e| format!("bad worker response: {e}"))?;
        if let Value::Dict(d) = &resp {
            let d = d.borrow();
            if let Some(e) = d.get("error") {
                return Err(e.display());
            }
            if let Some(v) = d.get("value") {
                return Ok(v.clone());
            }
            if let Some(Value::Dict(o)) = d.get("obj") {
                let o = o.borrow();
                let h = o.get("__pyobj__").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64;
                let repr = o.get("repr").map(|v| v.display()).unwrap_or_default();
                let ty = o.get("type").map(|v| v.display()).unwrap_or_default();
                return Ok(pyobj(h, &repr, &ty));
            }
        }
        Ok(Value::None)
    }
}

impl Drop for PyWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Build a Sema value representing a Python object handle.
pub(crate) fn pyobj(handle: i64, repr: &str, ty: &str) -> Value {
    let mut fields = BTreeMap::new();
    fields.insert("__handle".to_string(), Value::Int(handle));
    fields.insert("__repr".to_string(), Value::str(repr.to_string()));
    fields.insert("__type".to_string(), Value::str(ty.to_string()));
    Value::Struct(Rc::new(StructVal { ty: "PyObject".to_string(), fields: RefCell::new(fields) }))
}

pub(crate) fn is_pyobj(v: &Value) -> bool {
    matches!(v, Value::Struct(s) if s.ty == "PyObject")
}

fn pyobj_handle(v: &Value) -> Option<i64> {
    match v {
        Value::Struct(s) if s.ty == "PyObject" => s.fields.borrow().get("__handle").and_then(|h| h.as_f64()).map(|f| f as i64),
        _ => None,
    }
}

/// JSON-marshal a Sema value for the worker; a PyObject becomes `{"__pyobj__":id}`.
fn marshal(v: &Value) -> String {
    match v {
        Value::Struct(s) if s.ty == "PyObject" => {
            let h = s.fields.borrow().get("__handle").and_then(|x| x.as_f64()).unwrap_or(0.0) as i64;
            format!("{{\"__pyobj__\":{h}}}")
        }
        Value::None => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => {
            if f.is_finite() {
                f.to_string()
            } else {
                "null".into()
            }
        }
        Value::Str(s) => format!("\"{}\"", crate::json::escape(s)),
        Value::List(items) => {
            let parts: Vec<String> = items.borrow().iter().map(marshal).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Tuple(items) => {
            let parts: Vec<String> = items.iter().map(marshal).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Dict(d) => {
            let parts: Vec<String> = d.borrow().iter().map(|(k, v)| format!("\"{}\":{}", crate::json::escape(k), marshal(v))).collect();
            format!("{{{}}}", parts.join(","))
        }
        other => format!("\"{}\"", crate::json::escape(&other.display())),
    }
}

fn marshal_args(args: &[Value]) -> String {
    let parts: Vec<String> = args.iter().map(marshal).collect();
    format!("[{}]", parts.join(","))
}

fn marshal_kwargs(kwargs: &[(String, Value)]) -> String {
    let parts: Vec<String> = kwargs.iter().map(|(k, v)| format!("\"{}\":{}", crate::json::escape(k), marshal(v))).collect();
    format!("{{{}}}", parts.join(","))
}

impl Interp {
    /// Lazily start the Python worker. Returns `Err(reason)` when the interpreter
    /// binary can't be spawned (used by the bridge layer to report a missing
    /// toolchain distinctly from a Python exception).
    pub(crate) fn ensure_py(&mut self) -> Result<(), String> {
        if self.py.is_some() {
            return Ok(());
        }
        let bin = self
            .config
            .values
            .get("python.bin")
            .cloned()
            .or_else(|| std::env::var("SEMA_PYTHON").ok())
            .unwrap_or_else(|| "python3".to_string());
        let (program, args) = self.sandbox_command(bin, vec!["-c".to_string(), WORKER_SRC.to_string()]);
        let w = PyWorker::start(&self.root, &program, &args)?;
        self.py = Some(w);
        Ok(())
    }

    /// Ensure the worker is running (lazy start), then run a request.
    pub(crate) fn py_request(&mut self, ctx: &Ctx, json: &str, span: Span) -> ExecResult<Value> {
        if let Err(e) = self.ensure_py() {
            return self.err_at(ctx, span, "PythonError", &e);
        }
        let res = self.py.as_mut().unwrap().request(json);
        match res {
            Ok(v) => Ok(v),
            Err(e) => self.err_at(ctx, span, "PythonError", &e),
        }
    }

    /// `obj.attr` on a Python object (called from eval_attr).
    pub(crate) fn py_getattr(&mut self, ctx: &Ctx, obj: &Value, name: &str, span: Span) -> ExecResult<Value> {
        let h = pyobj_handle(obj).unwrap_or(0);
        self.py_request(ctx, &format!("{{\"op\":\"getattr\",\"handle\":{h},\"name\":\"{}\"}}", crate::json::escape(name)), span)
    }

    /// Call a Python object handle (called from call_value).
    pub(crate) fn py_call_obj(&mut self, ctx: &Ctx, obj: &Value, args: Vec<Value>, kwargs: Vec<(String, Value)>, span: Span) -> ExecResult<Value> {
        let h = pyobj_handle(obj).unwrap_or(0);
        let req = format!("{{\"op\":\"call\",\"handle\":{h},\"args\":{},\"kwargs\":{}}}", marshal_args(&args), marshal_kwargs(&kwargs));
        self.py_request(ctx, &req, span)
    }

    pub(crate) fn python_op(&mut self, ctx: &Ctx, op: &str, args: Vec<Value>, kwargs: Vec<(String, Value)>, span: Span) -> ExecResult<Value> {
        match op {
            "import" => {
                let module = args.first().map(|v| v.display()).unwrap_or_default();
                self.journal.record("python.import", &[("module", module.clone())]);
                self.py_request(ctx, &format!("{{\"op\":\"import\",\"module\":\"{}\"}}", crate::json::escape(&module)), span)
            }
            // python.call("module", "func", [args]) — one-shot convenience.
            "call" => {
                let module = args.first().map(|v| v.display()).unwrap_or_default();
                let func = args.get(1).map(|v| v.display()).unwrap_or_default();
                let call_args = match args.get(2) {
                    Some(Value::List(l)) => l.borrow().clone(),
                    _ => Vec::new(),
                };
                self.journal.record("python.call", &[("module", module.clone()), ("func", func.clone())]);
                let req = format!(
                    "{{\"op\":\"target\",\"module\":\"{}\",\"name\":\"{}\",\"args\":{},\"kwargs\":{}}}",
                    crate::json::escape(&module),
                    crate::json::escape(&func),
                    marshal_args(&call_args),
                    marshal_kwargs(&kwargs)
                );
                self.py_request(ctx, &req, span)
            }
            "method" => {
                // python.method(obj, "name", [args]) — explicit form.
                let obj = args.first().cloned().unwrap_or(Value::None);
                let name = args.get(1).map(|v| v.display()).unwrap_or_default();
                let m_args = match args.get(2) {
                    Some(Value::List(l)) => l.borrow().clone(),
                    _ => Vec::new(),
                };
                let bound = self.py_getattr(ctx, &obj, &name, span)?;
                self.py_call_obj(ctx, &bound, m_args, Vec::new(), span)
            }
            "attr" => {
                let obj = args.first().cloned().unwrap_or(Value::None);
                let name = args.get(1).map(|v| v.display()).unwrap_or_default();
                self.py_getattr(ctx, &obj, &name, span)
            }
            "str" => {
                let h = pyobj_handle(args.first().unwrap_or(&Value::None)).unwrap_or(0);
                self.py_request(ctx, &format!("{{\"op\":\"str\",\"handle\":{h}}}"), span)
            }
            "free" => {
                if let Some(h) = args.first().and_then(pyobj_handle) {
                    let _ = self.py_request(ctx, &format!("{{\"op\":\"free\",\"handle\":{h}}}"), span);
                }
                Ok(Value::None)
            }
            _ => self.err_at(ctx, span, "NameError", &format!("unknown python.{op}")),
        }
    }
}
