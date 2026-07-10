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
use std::rc::Rc;

use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::{StructVal, Value};

#[path = "process_limits.rs"]
pub(crate) mod process_limits;

use process_limits::{ChildError, FramedChild, DEFAULT_WORKER_LIMITS};

const WORKER_SRC: &str = r#"
import sys, json, importlib, math
from fractions import Fraction
_json_loads = json.loads
_json_dumps = json.dumps
# The protocol owns real stdout; any print() from imported code goes to stderr so
# it can never corrupt the JSON channel (robustness, §5.40).
_out = sys.stdout
sys.stdout = sys.stderr
_objs = {}
_next = [1]
# Loaded bridge modules (python.inline file / python.isolated inline source),
# keyed by a stable id so a module's top level executes exactly once.
_mods = {}
_codec_keys = {"$sema.codec", "$sema.type", "$sema.value"}
_max_json_bytes = 8 * 1024 * 1024
_max_json_depth = 128
_max_json_members = 100_000
_max_json_string_bytes = 1024 * 1024
_max_integer_decimal_digits = 4933
_max_exact_integer_bits = 16384
if hasattr(sys, "set_int_max_str_digits"):
    sys.set_int_max_str_digits(_max_integer_decimal_digits)
class CodecLimitError(ValueError): pass
class CodecValueError(ValueError): pass
class UnsupportedValue(TypeError): pass
def check_string(value):
    if len(value.encode("utf-8")) > _max_json_string_bytes:
        raise CodecLimitError("JSON string exceeds the 1048576-byte string limit")
def descend(depth):
    depth += 1
    if depth > _max_json_depth:
        raise CodecLimitError("JSON nesting exceeds the 128-level limit")
    return depth
def add_members(state, count):
    state[0] += count
    if state[0] > _max_json_members:
        raise CodecLimitError("JSON document exceeds the 100000-member limit")
def add_bytes(state, count):
    state[1] += count
    if state[1] > _max_json_bytes:
        raise CodecLimitError("encoded JSON exceeds the 8388608-byte document limit")
def string_json_bytes(value):
    return len(_json_dumps(value, ensure_ascii=False).encode("utf-8"))
def validate_json(value, depth=0, state=None):
    if state is None: state = [0, 0]
    if value is None:
        add_bytes(state, 4); return
    if type(value) is bool:
        add_bytes(state, 4 if value else 5); return
    if type(value) is str:
        check_string(value); add_bytes(state, string_json_bytes(value)); return
    if type(value) is int:
        if value < -(1 << 63) or value >= (1 << 63):
            raise CodecValueError("integer is outside Sema i64")
        add_bytes(state, len(str(value)))
        return
    if type(value) is float:
        if not math.isfinite(value): raise CodecValueError("non-finite raw JSON number")
        add_bytes(state, len(_json_dumps(value, allow_nan=False)))
        return
    child_depth = descend(depth)
    if isinstance(value, list):
        add_members(state, len(value))
        add_bytes(state, 2 + max(0, len(value) - 1))
        for item in value: validate_json(item, child_depth, state)
        return
    if isinstance(value, dict):
        add_members(state, len(value))
        add_bytes(state, 2 + max(0, len(value) - 1))
        for key, item in value.items():
            check_string(key)
            add_bytes(state, string_json_bytes(key) + 1)
            validate_json(item, child_depth, state)
        return
    raise UnsupportedValue(type(value).__name__ + " is not JSON-serializable")
def unique_object(pairs):
    out = {}
    for key, value in pairs:
        if key in out: raise ValueError("duplicate JSON object key " + key)
        out[key] = value
    return out
def reject_constant(value):
    raise ValueError("non-standard JSON number " + value)
def envelope(kind, value):
    return {"$sema.codec": 1, "$sema.type": kind, "$sema.value": value}
def canonical_integer(value, label):
    if not isinstance(value, str): raise ValueError("Sema " + label + " must be a decimal string")
    if len(value.removeprefix("-")) > _max_integer_decimal_digits: raise CodecLimitError(label + " exceeds the 4933-digit exact-integer limit")
    try: number = int(value)
    except ValueError: raise ValueError("invalid Sema " + label)
    if str(number) != value: raise ValueError("Sema " + label + " must use canonical decimal notation")
    if number.bit_length() > _max_exact_integer_bits: raise CodecLimitError(label + " exceeds the 16384-bit exact-integer limit")
    return number
def decode(value):
    if isinstance(value, list): return [decode(item) for item in value]
    if not isinstance(value, dict): return value
    reserved = [key for key in value if key.startswith("$sema.")]
    if not reserved: return {key: decode(item) for key, item in value.items()}
    unknown = [key for key in reserved if key not in _codec_keys]
    if unknown: raise ValueError("unknown reserved Sema JSON tag " + unknown[0])
    if set(value) != _codec_keys: raise ValueError("malformed Sema JSON codec envelope")
    version, kind, payload = value["$sema.codec"], value["$sema.type"], value["$sema.value"]
    if type(version) is not int: raise ValueError("Sema JSON codec version must be an integer")
    if version == 2 and kind == "map":
        raise TypeError("typed Sema maps cannot cross the Python bridge because Python dict merges Bool and numeric keys")
    if version != 1: raise ValueError("unsupported Sema JSON codec version " + str(version))
    if not isinstance(kind, str): raise ValueError("Sema JSON codec type must be a string")
    if kind == "float":
        if not isinstance(payload, str): raise ValueError("Sema float codec payload must be a string")
        if payload == "nan": return float("nan")
        if payload == "+infinity": return float("inf")
        if payload == "-infinity": return float("-inf")
        try: number = _json_loads(payload, parse_constant=reject_constant)
        except (TypeError, ValueError, json.JSONDecodeError): raise ValueError("invalid finite Sema float codec payload")
        if type(number) is not float or not math.isfinite(number):
            raise ValueError("invalid finite Sema float codec payload")
        return number
    if kind == "int":
        return canonical_integer(payload, "int codec payload")
    if kind == "rational":
        if not isinstance(payload, dict) or set(payload) != {"numerator", "denominator"}:
            raise ValueError("Sema rational codec payload must contain only numerator and denominator")
        numerator = canonical_integer(payload["numerator"], "rational codec numerator")
        denominator = canonical_integer(payload["denominator"], "rational codec denominator")
        if denominator <= 0: raise ValueError("Sema rational codec denominator must be positive")
        result = Fraction(numerator, denominator)
        if result.numerator != numerator or result.denominator != denominator:
            raise ValueError("Sema rational codec payload must be canonical and reduced")
        return result
    if kind == "dict":
        if not isinstance(payload, list): raise ValueError("Sema dict codec payload must be an array")
        out = {}
        for index, pair in enumerate(payload):
            if not isinstance(pair, list) or len(pair) != 2: raise ValueError("invalid Sema dict codec entry " + str(index))
            key, item = pair
            if not isinstance(key, str): raise ValueError("Sema dict codec key must be a string")
            if key in out: raise ValueError("duplicate Sema dict codec key " + key)
            out[key] = decode(item)
        return out
    raise ValueError("unknown Sema JSON codec type " + kind)
def encode(value, seen=None, depth=0, state=None):
    value = to_native(value)
    if value is None or type(value) is bool: return value
    if type(value) is str:
        check_string(value); return value
    if type(value) is Fraction:
        numerator, denominator = value.numerator, value.denominator
        if numerator.bit_length() > _max_exact_integer_bits or denominator.bit_length() > _max_exact_integer_bits:
            raise CodecLimitError("rational component exceeds the 16384-bit exact-integer limit")
        return envelope("rational", {"numerator": str(numerator), "denominator": str(denominator)})
    if type(value) is int:
        if -(1 << 63) <= value < (1 << 63): return value
        decimal = str(value)
        if len(decimal.removeprefix("-")) > _max_integer_decimal_digits: raise CodecLimitError("integer exceeds the 4933-digit exact-integer limit")
        if value.bit_length() > _max_exact_integer_bits: raise CodecLimitError("integer exceeds the 16384-bit exact-integer limit")
        return envelope("int", decimal)
    if type(value) is float:
        if math.isnan(value): payload = "nan"
        elif math.isinf(value): payload = "+infinity" if value > 0 else "-infinity"
        else: payload = repr(value)
        return envelope("float", payload)
    if seen is None: seen = set()
    if state is None: state = [0]
    identity = id(value)
    if identity in seen: raise CodecValueError("cyclic value is not JSON-serializable")
    child_depth = descend(depth)
    if isinstance(value, (list, tuple)):
        add_members(state, len(value))
        seen.add(identity)
        try: out = [encode(item, seen, child_depth, state) for item in value]
        finally: seen.remove(identity)
        return out
    if isinstance(value, dict):
        if any(not isinstance(key, str) for key in value): raise CodecValueError("JSON object keys must be strings")
        add_members(state, len(value))
        for key in value: check_string(key)
        seen.add(identity)
        try:
            if any(key.startswith("$sema.") for key in value):
                out = envelope("dict", [[key, encode(item, seen, child_depth, state)] for key, item in value.items()])
            else:
                out = {key: encode(item, seen, child_depth, state) for key, item in value.items()}
        finally: seen.remove(identity)
        return out
    raise UnsupportedValue(type(value).__name__ + " is not JSON-serializable")
def reg(o):
    i = _next[0]; _next[0] += 1; _objs[i] = o
    r = repr(o)
    if len(r) > 200: r = r[:197] + "..."
    return {"obj": {"__pyobj__": i, "repr": r, "type": type(o).__name__}}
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
        encoded = encode(o)
    except UnsupportedValue:
        return reg(o)
    validate_json(encoded)
    return {"value": encoded}
def resolve(x):
    if isinstance(x, dict) and set(x) == {"__pyobj__"} and type(x["__pyobj__"]) is int:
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
def dump_response(resp):
    try:
        validate_json(resp)
        return _json_dumps(resp, allow_nan=False, ensure_ascii=False, separators=(",", ":"))
    except (TypeError, ValueError, OverflowError, UnicodeError) as error:
        return _json_dumps({"error": type(error).__name__ + ": " + str(error)}, separators=(",", ":"))
for line in sys.stdin:
    line = line.rstrip("\r\n")
    if not line.strip(): continue
    try:
        if len(line.encode("utf-8")) > _max_json_bytes:
            raise CodecLimitError("JSON document exceeds the 8388608-byte limit")
        raw = _json_loads(line, object_pairs_hook=unique_object, parse_constant=reject_constant)
        validate_json(raw)
        resp = handle(decode(raw))
    except Exception as e:
        resp = {"error": type(e).__name__ + ": " + str(e)}
    _out.write(dump_response(resp) + "\n"); _out.flush()
"#;

/// The long-lived Python worker.
pub struct PyWorker {
    worker: FramedChild,
}

impl PyWorker {
    fn start(
        root: &std::path::Path,
        program: &str,
        args: &[String],
    ) -> Result<PyWorker, ChildError> {
        FramedChild::spawn(root, program, args, "python", DEFAULT_WORKER_LIMITS)
            .map(|worker| PyWorker { worker })
    }

    fn request(&mut self, json: &str) -> Result<Value, ChildError> {
        let line = self.worker.request(json)?;
        let resp = match crate::json::parse(&line) {
            Ok(response) => response,
            Err(error) => {
                return Err(self.worker.abort(ChildError::protocol(format!(
                    "invalid python worker JSON: {error}"
                ))))
            }
        };
        if let Value::Dict(d) = &resp {
            let d = d.borrow();
            if let Some(e) = d.get("error") {
                return Err(ChildError::remote(e.display()));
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
        Err(self.worker.abort(ChildError::protocol(
            "python worker response has no value, object, or error field",
        )))
    }
}

/// Build a Sema value representing a Python object handle.
pub(crate) fn pyobj(handle: i64, repr: &str, ty: &str) -> Value {
    let mut fields = BTreeMap::new();
    fields.insert("__handle".to_string(), Value::Int(handle));
    fields.insert("__repr".to_string(), Value::str(repr.to_string()));
    fields.insert("__type".to_string(), Value::str(ty.to_string()));
    Value::Struct(Rc::new(StructVal {
        ty: "PyObject".to_string(),
        fields: RefCell::new(fields),
    }))
}

pub(crate) fn is_pyobj(v: &Value) -> bool {
    matches!(v, Value::Struct(s) if s.ty == "PyObject")
}

fn pyobj_handle(v: &Value) -> Option<i64> {
    match v {
        Value::Struct(s) if s.ty == "PyObject" => s
            .fields
            .borrow()
            .get("__handle")
            .and_then(|h| h.as_f64())
            .map(|f| f as i64),
        _ => None,
    }
}

/// JSON-marshal a Sema value for the worker; a PyObject becomes `{"__pyobj__":id}`.
fn marshal(value: &Value) -> Result<String, String> {
    crate::json::try_to_json_with(value, crate::json::DEFAULT_LIMITS, &mut |nested| {
        pyobj_handle(nested).map(|handle| {
            let mut fields = BTreeMap::new();
            fields.insert("__pyobj__".to_string(), Value::Int(handle));
            Value::dict(fields)
        })
    })
    .map_err(|error| error.to_string())
}

fn marshal_args(args: &[Value]) -> Result<String, String> {
    marshal(&Value::list(args.to_vec()))
}

fn marshal_kwargs(kwargs: &[(String, Value)]) -> Result<String, String> {
    let map = kwargs.iter().cloned().collect::<BTreeMap<_, _>>();
    marshal(&Value::dict(map))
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
        let (program, args) =
            self.sandbox_command(bin, vec!["-c".to_string(), WORKER_SRC.to_string()])?;
        let w = PyWorker::start(&self.root, &program, &args).map_err(|error| error.to_string())?;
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
            Err(error) => {
                let terminal = error.is_terminal();
                let class = error.bridge_class("PythonError");
                if terminal {
                    self.py.take();
                    self.bridge_loaded.clear();
                }
                self.err_at(ctx, span, class, &error.to_string())
            }
        }
    }

    /// `obj.attr` on a Python object (called from eval_attr).
    pub(crate) fn py_getattr(
        &mut self,
        ctx: &Ctx,
        obj: &Value,
        name: &str,
        span: Span,
    ) -> ExecResult<Value> {
        let h = pyobj_handle(obj).unwrap_or(0);
        self.py_request(
            ctx,
            &format!(
                "{{\"op\":\"getattr\",\"handle\":{h},\"name\":\"{}\"}}",
                crate::json::escape(name)
            ),
            span,
        )
    }

    /// Call a Python object handle (called from call_value).
    pub(crate) fn py_call_obj(
        &mut self,
        ctx: &Ctx,
        obj: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        let h = pyobj_handle(obj).unwrap_or(0);
        let encoded_args = match marshal_args(&args) {
            Ok(encoded) => encoded,
            Err(error) => return self.err_at(ctx, span, "JsonError", &error),
        };
        let encoded_kwargs = match marshal_kwargs(&kwargs) {
            Ok(encoded) => encoded,
            Err(error) => return self.err_at(ctx, span, "JsonError", &error),
        };
        let req = format!(
            "{{\"op\":\"call\",\"handle\":{h},\"args\":{},\"kwargs\":{}}}",
            encoded_args, encoded_kwargs
        );
        self.py_request(ctx, &req, span)
    }

    pub(crate) fn python_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        match op {
            "import" => {
                let module = args.first().map(|v| v.display()).unwrap_or_default();
                self.journal
                    .record("python.import", &[("module", module.clone())]);
                self.py_request(
                    ctx,
                    &format!(
                        "{{\"op\":\"import\",\"module\":\"{}\"}}",
                        crate::json::escape(&module)
                    ),
                    span,
                )
            }
            // python.call("module", "func", [args]) — one-shot convenience.
            "call" => {
                let module = args.first().map(|v| v.display()).unwrap_or_default();
                let func = args.get(1).map(|v| v.display()).unwrap_or_default();
                let call_args = match args.get(2) {
                    Some(Value::List(l)) => l.borrow().clone(),
                    _ => Vec::new(),
                };
                self.journal.record(
                    "python.call",
                    &[("module", module.clone()), ("func", func.clone())],
                );
                let encoded_args = match marshal_args(&call_args) {
                    Ok(encoded) => encoded,
                    Err(error) => return self.err_at(ctx, span, "JsonError", &error),
                };
                let encoded_kwargs = match marshal_kwargs(&kwargs) {
                    Ok(encoded) => encoded,
                    Err(error) => return self.err_at(ctx, span, "JsonError", &error),
                };
                let req = format!(
                    "{{\"op\":\"target\",\"module\":\"{}\",\"name\":\"{}\",\"args\":{},\"kwargs\":{}}}",
                    crate::json::escape(&module),
                    crate::json::escape(&func),
                    encoded_args,
                    encoded_kwargs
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
                    let _ =
                        self.py_request(ctx, &format!("{{\"op\":\"free\",\"handle\":{h}}}"), span);
                }
                Ok(Value::None)
            }
            _ => self.err_at(ctx, span, "NameError", &format!("unknown python.{op}")),
        }
    }
}

#[cfg(test)]
mod codec_limit_tests {
    use std::path::Path;
    use std::process::Command;

    use super::{PyWorker, WORKER_SRC};

    #[test]
    fn python_worker_rejects_over_limit_input_documents() {
        if Command::new("python3").arg("--version").output().is_err() {
            return;
        }
        let args = vec!["-c".to_string(), WORKER_SRC.to_string()];
        let mut worker = PyWorker::start(Path::new(env!("CARGO_MANIFEST_DIR")), "python3", &args)
            .expect("start Python codec worker");
        let mut allowed_nested = "null".to_string();
        for _ in 0..127 {
            allowed_nested = format!("[{allowed_nested}]");
        }
        let allowed_members = vec!["null"; 99_998].join(",");
        let allowed_string = "x".repeat(1024 * 1024);
        for request in [
            format!(r#"{{"op":"free","value":{allowed_nested}}}"#),
            format!(r#"{{"op":"free","value":[{allowed_members}]}}"#),
            format!(r#"{{"op":"free","value":"{allowed_string}"}}"#),
        ] {
            worker.request(&request).expect("at-limit input must pass");
        }
        let mut nested = "null".to_string();
        for _ in 0..128 {
            nested = format!("[{nested}]");
        }
        let members = vec!["null"; 100_000].join(",");
        let string = "x".repeat(1024 * 1024 + 1);
        let cases = [
            (
                format!(r#"{{"op":"free","value":{nested}}}"#),
                "JSON nesting exceeds the 128-level limit",
            ),
            (
                format!(r#"{{"op":"free","value":[{members}]}}"#),
                "JSON document exceeds the 100000-member limit",
            ),
            (
                format!(r#"{{"op":"free","value":"{string}"}}"#),
                "JSON string exceeds the 1048576-byte string limit",
            ),
        ];
        for (request, expected) in cases {
            let error = worker
                .request(&request)
                .err()
                .expect("over-limit input must fail");
            assert!(error.to_string().contains("CodecLimitError"), "{error}");
            assert!(error.to_string().contains(expected), "{error}");
        }
        let oversized = " ".repeat(8 * 1024 * 1024 + 1);
        let error = worker
            .request(&oversized)
            .err()
            .expect("over-limit frame must fail");
        assert!(
            error.to_string().contains("limit is 8388608 bytes"),
            "{error}"
        );
    }
}
