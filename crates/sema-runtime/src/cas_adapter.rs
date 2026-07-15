//! Bounded external CAS adapter backed by the pinned CPython/SymPy oracle.
//!
//! The worker parses a deliberately small mathematical expression grammar into
//! SymPy objects without `eval`, `sympify`, attribute access, imports, or user
//! code execution. Results are typed, immutable, digest-bound, and explicitly
//! unverified: the external CAS is a producer, never a proof checker.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::pybridge::process_limits::{ChildError, ChildErrorKind, FramedChild, WorkerLimits};
use crate::value::{StructVal, Value};

const CAS_RESULT_SCHEMA: &str = "sema.cas-result/v1";
const CAS_SOURCE_BYTES_MAX: usize = 64 * 1024;
const CAS_REQUEST_BYTES_MAX: usize = 256 * 1024;
const CAS_RESPONSE_BYTES_MAX: usize = 1024 * 1024;
const CAS_MEMORY_BYTES_MAX: u64 = 512 * 1024 * 1024;
const CAS_WORKER_LIMITS: WorkerLimits = WorkerLimits {
    request_bytes: CAS_REQUEST_BYTES_MAX,
    response_bytes: CAS_RESPONSE_BYTES_MAX,
    stderr_bytes: 64 * 1024,
    timeout: Duration::from_secs(15),
    memory_bytes: Some(CAS_MEMORY_BYTES_MAX),
};

const CAS_WORKER_SOURCE: &str = r#"
import ast
import json
import math
import sys

_REQUIRED_PYTHON = (3, 12, 12)
_REQUIRED_SYMPY = "1.14.0"
_MAX_AST_NODES = 10000
_MAX_AST_DEPTH = 128
_MAX_INTEGER_BITS = 16384
_MAX_SERIES_ORDER = 64

try:
    import sympy as sp
except Exception as exc:
    sp = None
    _INIT_ERROR = ["CasUnavailable", "cannot import pinned SymPy: " + str(exc)[:512]]
else:
    if sys.implementation.name != "cpython" or sys.version_info[:3] != _REQUIRED_PYTHON:
        _INIT_ERROR = ["CasUnsupportedVersion", "CAS requires CPython 3.12.12"]
    elif sp.__version__ != _REQUIRED_SYMPY:
        _INIT_ERROR = ["CasUnsupportedVersion", "CAS requires SymPy 1.14.0"]
    else:
        _INIT_ERROR = None

if sp is not None:
    _FUNCTIONS = {
        "Abs": sp.Abs,
        "Eq": sp.Eq,
        "Float": sp.Float,
        "Integer": sp.Integer,
        "Le": sp.Le,
        "Lt": sp.Lt,
        "Matrix": sp.ImmutableMatrix,
        "Max": sp.Max,
        "Min": sp.Min,
        "Ne": sp.Ne,
        "Rational": sp.Rational,
        "acos": sp.acos,
        "acosh": sp.acosh,
        "airyai": sp.airyai,
        "airybi": sp.airybi,
        "asin": sp.asin,
        "asinh": sp.asinh,
        "atan": sp.atan,
        "atan2": sp.atan2,
        "atanh": sp.atanh,
        "besselj": sp.besselj,
        "bessely": sp.bessely,
        "beta": sp.beta,
        "binomial": sp.binomial,
        "ceiling": sp.ceiling,
        "cos": sp.cos,
        "cosh": sp.cosh,
        "digamma": sp.digamma,
        "erf": sp.erf,
        "erfc": sp.erfc,
        "exp": sp.exp,
        "factorial": sp.factorial,
        "floor": sp.floor,
        "gamma": sp.gamma,
        "hermite": sp.hermite,
        "laguerre": sp.laguerre,
        "legendre": sp.legendre,
        "log": sp.log,
        "polygamma": sp.polygamma,
        "sign": sp.sign,
        "sin": sp.sin,
        "sinh": sp.sinh,
        "sqrt": sp.sqrt,
        "tan": sp.tan,
        "tanh": sp.tanh,
        "zeta": sp.zeta,
    }
    _CONSTANTS = {
        "Catalan": sp.Catalan,
        "E": sp.E,
        "EulerGamma": sp.EulerGamma,
        "I": sp.I,
        "false": sp.false,
        "nan": sp.nan,
        "oo": sp.oo,
        "pi": sp.pi,
        "true": sp.true,
        "zoo": sp.zoo,
    }


def _fail(kind, message):
    raise ValueError(kind + "\0" + message)


def _identifier(value, label):
    if not isinstance(value, str) or not value.isidentifier() or not value.isascii():
        _fail("CasParseError", label + " must be an ASCII identifier")
    if value.startswith("_") or len(value) > 64:
        _fail("CasParseError", label + " is outside the identifier profile")
    return value


def _source(value, label):
    if not isinstance(value, str):
        _fail("CasProtocolError", label + " must be text")
    if len(value.encode("utf-8")) > 65536:
        _fail("ResourceLimit", label + " exceeds 65536 bytes")
    return value


class _Builder:
    def __init__(self):
        self.remaining = _MAX_AST_NODES
        self.symbols = {}

    def build(self, node, depth=0):
        if depth > _MAX_AST_DEPTH:
            _fail("ResourceLimit", "CAS expression exceeds AST depth 128")
        self.remaining -= 1
        if self.remaining < 0:
            _fail("ResourceLimit", "CAS expression exceeds 10000 AST nodes")

        if isinstance(node, ast.Constant):
            value = node.value
            if isinstance(value, bool):
                return sp.true if value else sp.false
            if isinstance(value, int):
                if value.bit_length() > _MAX_INTEGER_BITS:
                    _fail("ResourceLimit", "CAS integer exceeds 16384 bits")
                return sp.Integer(value)
            if isinstance(value, float) and math.isfinite(value):
                return sp.Float(repr(value))
            _fail("CasParseError", "only finite numeric and boolean literals are allowed")

        if isinstance(node, ast.Name):
            name = _identifier(node.id, "symbol")
            if name in _CONSTANTS:
                return _CONSTANTS[name]
            if name in _FUNCTIONS:
                _fail("CasParseError", "function names must be called")
            if name not in self.symbols:
                self.symbols[name] = sp.Symbol(name)
            return self.symbols[name]

        if isinstance(node, ast.List):
            return [self.build(item, depth + 1) for item in node.elts]
        if isinstance(node, ast.Tuple):
            return tuple(self.build(item, depth + 1) for item in node.elts)

        if isinstance(node, ast.UnaryOp):
            value = self.build(node.operand, depth + 1)
            if isinstance(node.op, ast.UAdd):
                return value
            if isinstance(node.op, ast.USub):
                return sp.Mul(sp.Integer(-1), value, evaluate=False)
            if isinstance(node.op, ast.Not):
                return sp.Not(value, evaluate=False)
            _fail("CasParseError", "unsupported unary operator")

        if isinstance(node, ast.BinOp):
            left = self.build(node.left, depth + 1)
            right = self.build(node.right, depth + 1)
            if isinstance(node.op, ast.Add):
                return sp.Add(left, right, evaluate=False)
            if isinstance(node.op, ast.Sub):
                return sp.Add(left, sp.Mul(-1, right, evaluate=False), evaluate=False)
            if isinstance(node.op, ast.Mult):
                return sp.Mul(left, right, evaluate=False)
            if isinstance(node.op, ast.Div):
                return sp.Mul(left, sp.Pow(right, -1, evaluate=False), evaluate=False)
            if isinstance(node.op, ast.Pow):
                return sp.Pow(left, right, evaluate=False)
            if isinstance(node.op, ast.Mod):
                return sp.Mod(left, right, evaluate=False)
            _fail("CasParseError", "unsupported binary operator")

        if isinstance(node, ast.BoolOp):
            values = [self.build(item, depth + 1) for item in node.values]
            if isinstance(node.op, ast.And):
                return sp.And(*values, evaluate=False)
            if isinstance(node.op, ast.Or):
                return sp.Or(*values, evaluate=False)
            _fail("CasParseError", "unsupported boolean operator")

        if isinstance(node, ast.Compare):
            if len(node.ops) != 1 or len(node.comparators) != 1:
                _fail("CasParseError", "comparison chains are not supported")
            left = self.build(node.left, depth + 1)
            right = self.build(node.comparators[0], depth + 1)
            op = node.ops[0]
            if isinstance(op, ast.Eq):
                return sp.Eq(left, right, evaluate=False)
            if isinstance(op, ast.NotEq):
                return sp.Ne(left, right, evaluate=False)
            if isinstance(op, ast.Lt):
                return sp.Lt(left, right, evaluate=False)
            if isinstance(op, ast.LtE):
                return sp.Le(left, right, evaluate=False)
            if isinstance(op, ast.Gt):
                return sp.Gt(left, right, evaluate=False)
            if isinstance(op, ast.GtE):
                return sp.Ge(left, right, evaluate=False)
            _fail("CasParseError", "unsupported comparison operator")

        if isinstance(node, ast.Call):
            if not isinstance(node.func, ast.Name) or node.keywords:
                _fail("CasParseError", "CAS calls require a direct allowlisted name and no keywords")
            name = _identifier(node.func.id, "function")
            function = _FUNCTIONS.get(name)
            if function is None:
                _fail("CasParseError", "CAS function is not allowlisted: " + name)
            if len(node.args) > 16:
                _fail("ResourceLimit", "CAS call exceeds 16 arguments")
            return function(*[self.build(arg, depth + 1) for arg in node.args])

        _fail("CasParseError", "unsupported CAS syntax: " + type(node).__name__)


def _expression(source):
    try:
        root = ast.parse(_source(source, "source").replace("^", "**"), mode="eval")
    except (SyntaxError, ValueError) as exc:
        _fail("CasParseError", "invalid CAS expression: " + str(exc)[:256])
    return _Builder().build(root.body)


def _symbol(value, label="variable"):
    return sp.Symbol(_identifier(value, label))


def _operate(request):
    if _INIT_ERROR is not None:
        _fail(_INIT_ERROR[0], _INIT_ERROR[1])
    if not isinstance(request, dict) or set(request) != {"operation", "arguments"}:
        _fail("CasProtocolError", "request fields do not match sema.cas-request/v1")
    operation = request["operation"]
    arguments = request["arguments"]
    if not isinstance(operation, str) or not isinstance(arguments, list):
        _fail("CasProtocolError", "operation must be text and arguments must be a list")

    source = _expression(arguments[0])
    if operation == "simplify":
        return sp.simplify(source)
    if operation == "expand":
        return sp.expand(source)
    if operation == "factor":
        return sp.factor(source)
    if operation == "cancel":
        return sp.cancel(source)
    if operation == "together":
        return sp.together(source)

    variable = _symbol(arguments[1])
    if operation == "differentiate":
        return sp.diff(source, variable)
    if operation == "integrate":
        return sp.integrate(source, variable)
    if operation == "solve":
        return sp.solve(source, variable)
    if operation == "apart":
        return sp.apart(source, variable)
    if operation == "collect":
        return sp.collect(source, variable)
    if operation == "limit":
        return sp.limit(source, variable, _expression(arguments[2]))
    if operation == "substitute":
        return source.subs(variable, _expression(arguments[2]))
    if operation == "laplace_transform":
        return sp.laplace_transform(source, variable, _symbol(arguments[2], "target variable"))
    if operation == "inverse_laplace_transform":
        return sp.inverse_laplace_transform(source, variable, _symbol(arguments[2], "target variable"))
    if operation == "fourier_transform":
        return sp.fourier_transform(source, variable, _symbol(arguments[2], "target variable"))
    if operation == "inverse_fourier_transform":
        return sp.inverse_fourier_transform(source, variable, _symbol(arguments[2], "target variable"))
    if operation == "series":
        order = arguments[3]
        if not isinstance(order, int) or isinstance(order, bool) or not 1 <= order <= _MAX_SERIES_ORDER:
            _fail("DomainError", "series order must be an integer in 1..64")
        return sp.series(source, variable, _expression(arguments[2]), order)
    if operation == "summation":
        return sp.summation(source, (variable, _expression(arguments[2]), _expression(arguments[3])))
    if operation == "product":
        return sp.product(source, (variable, _expression(arguments[2]), _expression(arguments[3])))
    _fail("CasProtocolError", "unknown CAS operation")


def _free_symbols(value, depth=0):
    if depth > 32:
        _fail("ResourceLimit", "CAS result container exceeds depth 32")
    symbols = getattr(value, "free_symbols", None)
    if symbols is not None:
        return set(symbols)
    if isinstance(value, dict):
        output = set()
        for key, item in value.items():
            output.update(_free_symbols(key, depth + 1))
            output.update(_free_symbols(item, depth + 1))
        return output
    if isinstance(value, (list, tuple, set)):
        output = set()
        for item in value:
            output.update(_free_symbols(item, depth + 1))
        return output
    return set()


def _response(request):
    try:
        value = _operate(request)
        return {
            "ok": True,
            "output": sp.sstr(value),
            "canonical": sp.srepr(value),
            "latex": sp.latex(value),
            "result_kind": type(value).__name__,
            "free_symbols": sorted(str(symbol) for symbol in _free_symbols(value)),
            "producer": "sympy",
            "producer_version": sp.__version__,
        }
    except MemoryError:
        return {"ok": False, "error_type": "ResourceLimit", "message": "CAS worker exhausted its bounded memory"}
    except Exception as exc:
        text = str(exc)
        if "\0" in text:
            kind, message = text.split("\0", 1)
        else:
            kind, message = "CasError", text
        return {"ok": False, "error_type": kind[:64], "message": message[:1024]}


for _line in sys.stdin:
    try:
        _request = json.loads(_line)
        _answer = _response(_request)
    except Exception as _exc:
        _answer = {"ok": False, "error_type": "CasProtocolError", "message": str(_exc)[:1024]}
    sys.stdout.write(json.dumps(_answer, ensure_ascii=False, separators=(",", ":")) + "\n")
    sys.stdout.flush()
"#;

pub(crate) struct CasWorker {
    child: FramedChild,
}

impl CasWorker {
    fn start(
        root: &std::path::Path,
        program: &str,
        args: &[String],
        scratch: Option<std::path::PathBuf>,
    ) -> Result<Self, ChildError> {
        Ok(Self {
            child: FramedChild::spawn(
                root,
                program,
                args,
                "CAS worker",
                CAS_WORKER_LIMITS,
                scratch,
            )?,
        })
    }

    fn scratch_path(&self) -> Option<&std::path::Path> {
        self.child.scratch_path()
    }

    fn request(&mut self, request: &str) -> Result<String, ChildError> {
        self.child.request(request)
    }
}

impl Interp {
    pub(crate) fn cas_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        let expected = cas_arity(op).ok_or_else(|| {
            crate::errors::Flow::Error(crate::errors::RtError::new(
                "NameError",
                format!(
                    "unknown operation 'cas.{op}' [{}]",
                    self.locate(&ctx.module, span)
                ),
            ))
        })?;
        if args.len() != expected || !kwargs.is_empty() {
            return self.err_at(
                ctx,
                span,
                "ShapeError",
                &format!(
                    "cas.{op} expects exactly {expected} positional argument(s) and no keywords, got {} positional and {} keyword argument(s)",
                    args.len(),
                    kwargs.len()
                ),
            );
        }
        let request = self.cas_request(ctx, op, &args, span)?;

        // Authorize the exact configured executable spelling before path lookup,
        // sandbox probing, process creation, or the worker's SymPy import.
        let python = self
            .config
            .values
            .get("python.bin")
            .cloned()
            .or_else(|| std::env::var("SEMA_PYTHON").ok())
            .unwrap_or_else(|| "python3".to_string());
        self.check_effect_op_scoped_resource(ctx, span, "proc.run", &python, &python)?;
        if self.cas.is_none() {
            let command = self
                .sandbox_command(
                    python,
                    vec![
                        "-I".to_string(),
                        "-u".to_string(),
                        "-c".to_string(),
                        CAS_WORKER_SOURCE.to_string(),
                    ],
                )
                .map_err(|message| {
                    crate::errors::Flow::Error(crate::errors::RtError::new(
                        "CasUnavailable",
                        format!("{message} [{}]", self.locate(&ctx.module, span)),
                    ))
                })?;
            let scratch = command.scratch.clone();
            let worker =
                CasWorker::start(&self.root, &command.program, &command.argv, command.scratch);
            let worker = match worker {
                Ok(worker) => worker,
                Err(error) => {
                    self.release_sandbox_scratch(scratch.as_deref());
                    return Err(crate::errors::Flow::Error(crate::errors::RtError::new(
                        cas_child_error_kind(&error),
                        format!("{error} [{}]", self.locate(&ctx.module, span)),
                    )));
                }
            };
            self.cas = Some(worker);
        }

        let response = self.cas.as_mut().unwrap().request(&request);
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                if error.is_terminal() {
                    let scratch = self
                        .cas
                        .as_ref()
                        .and_then(CasWorker::scratch_path)
                        .map(std::path::Path::to_path_buf);
                    self.cas.take();
                    self.release_sandbox_scratch(scratch.as_deref());
                }
                return self.err_at(ctx, span, cas_child_error_kind(&error), &error.to_string());
            }
        };
        let result = decode_cas_response(op, &request, &response).map_err(|(kind, message)| {
            crate::errors::Flow::Error(crate::errors::RtError::new(
                kind,
                format!("{message} [{}]", self.locate(&ctx.module, span)),
            ))
        })?;
        self.authenticate_cas_evidence(&result);
        Ok(result)
    }

    fn cas_request(&self, ctx: &Ctx, op: &str, args: &[Value], span: Span) -> ExecResult<String> {
        let mut encoded_args = Vec::with_capacity(args.len());
        for (index, argument) in args.iter().enumerate() {
            if op == "series" && index == 3 {
                let Value::Int(order) = argument else {
                    return self.err_at(ctx, span, "DTypeError", "cas.series order must be int");
                };
                encoded_args.push(Value::Int(*order));
                continue;
            }
            let Value::Str(text) = argument else {
                return self.err_at(
                    ctx,
                    span,
                    "DTypeError",
                    &format!("argument {} of cas.{op} must be str", index + 1),
                );
            };
            if text.len() > CAS_SOURCE_BYTES_MAX {
                return self.err_at(
                    ctx,
                    span,
                    "ResourceLimit",
                    &format!(
                        "argument {} of cas.{op} exceeds {CAS_SOURCE_BYTES_MAX} bytes",
                        index + 1
                    ),
                );
            }
            encoded_args.push(Value::str(text.as_str()));
        }
        let request = Value::dict(BTreeMap::from([
            ("operation".into(), Value::str(op)),
            ("arguments".into(), Value::list(encoded_args)),
        ]));
        crate::json::try_to_json(&request).map_err(|error| {
            crate::errors::Flow::Error(crate::errors::RtError::new(
                "CasProtocolError",
                format!(
                    "cannot encode CAS request: {error} [{}]",
                    self.locate(&ctx.module, span)
                ),
            ))
        })
    }

    fn authenticate_cas_evidence(&mut self, result: &Value) {
        let Value::Struct(result) = result else {
            return;
        };
        self.cas_evidence
            .insert(Rc::as_ptr(result) as usize, Rc::downgrade(result));
    }

    pub(crate) fn is_cas_evidence(&self, value: &Rc<StructVal>) -> bool {
        self.cas_evidence
            .get(&(Rc::as_ptr(value) as usize))
            .and_then(std::rc::Weak::upgrade)
            .is_some_and(|registered| Rc::ptr_eq(&registered, value))
    }
}

fn cas_arity(op: &str) -> Option<usize> {
    match op {
        "simplify" | "expand" | "factor" | "cancel" | "together" => Some(1),
        "differentiate" | "integrate" | "solve" | "apart" | "collect" => Some(2),
        "limit"
        | "substitute"
        | "laplace_transform"
        | "inverse_laplace_transform"
        | "fourier_transform"
        | "inverse_fourier_transform" => Some(3),
        "series" | "summation" | "product" => Some(4),
        _ => None,
    }
}

fn cas_child_error_kind(error: &ChildError) -> &'static str {
    match error.kind {
        ChildErrorKind::Spawn => "CasUnavailable",
        ChildErrorKind::RequestTooLarge
        | ChildErrorKind::ResponseTooLarge
        | ChildErrorKind::Timeout
        | ChildErrorKind::MemoryTooLarge
        | ChildErrorKind::ScratchTooLarge
        | ChildErrorKind::OutputTooLarge(_) => "ResourceLimit",
        ChildErrorKind::MissingNewline
        | ChildErrorKind::Closed
        | ChildErrorKind::Io
        | ChildErrorKind::Protocol
        | ChildErrorKind::Remote => "CasWorkerError",
    }
}

fn decode_cas_response(
    operation: &str,
    request: &str,
    response: &str,
) -> Result<Value, (&'static str, String)> {
    let mut fields = crate::json::parse_object_with_limits(
        response,
        crate::json::JsonLimits {
            bytes: CAS_RESPONSE_BYTES_MAX,
            depth: 64,
            members: 100_000,
            string_bytes: CAS_RESPONSE_BYTES_MAX,
        },
    )
    .map_err(|error| ("CasProtocolError", format!("invalid CAS response: {error}")))?;
    let ok = take_bool(&mut fields, "ok")?;
    if !ok {
        let kind = take_text(&mut fields, "error_type")?;
        let message = take_text(&mut fields, "message")?;
        if !fields.is_empty() {
            return Err((
                "CasProtocolError",
                "CAS error response contains unknown fields".into(),
            ));
        }
        let kind = match kind.as_str() {
            "CasUnavailable" => "CasUnavailable",
            "CasUnsupportedVersion" => "CasUnsupportedVersion",
            "CasParseError" => "CasParseError",
            "CasProtocolError" => "CasProtocolError",
            "ResourceLimit" => "ResourceLimit",
            "DomainError" => "DomainError",
            _ => "CasError",
        };
        return Err((kind, message));
    }

    let output = take_text(&mut fields, "output")?;
    let canonical = take_text(&mut fields, "canonical")?;
    let latex = take_text(&mut fields, "latex")?;
    let result_kind = take_text(&mut fields, "result_kind")?;
    let producer = take_text(&mut fields, "producer")?;
    let producer_version = take_text(&mut fields, "producer_version")?;
    let free_symbols = take_text_list(&mut fields, "free_symbols")?;
    if producer != "sympy" || producer_version != "1.14.0" {
        return Err((
            "CasProtocolError",
            "CAS worker producer identity is not the pinned SymPy 1.14.0".into(),
        ));
    }
    if !fields.is_empty() {
        return Err((
            "CasProtocolError",
            "CAS success response contains unknown fields".into(),
        ));
    }

    let result = Value::Struct(Rc::new(StructVal {
        ty: "CasResult".into(),
        fields: RefCell::new(BTreeMap::from([
            ("schema".into(), Value::str(CAS_RESULT_SCHEMA)),
            ("version".into(), Value::Int(1)),
            ("status".into(), Value::str("unverified")),
            ("verified".into(), Value::Bool(false)),
            ("accepted".into(), Value::Bool(false)),
            ("operation".into(), Value::str(operation)),
            (
                "input_sha256".into(),
                Value::str(crate::util::sha256_hex(request.as_bytes())),
            ),
            ("output".into(), Value::str(output)),
            ("canonical".into(), Value::str(canonical)),
            ("latex".into(), Value::str(latex)),
            ("result_kind".into(), Value::str(result_kind)),
            (
                "free_symbols".into(),
                Value::tuple(free_symbols.into_iter().map(Value::str).collect()),
            ),
            ("producer".into(), Value::str(producer)),
            ("producer_version".into(), Value::str(producer_version)),
            (
                "reason".into(),
                Value::str(
                    "external CAS output is unverified producer evidence; validate it independently before relying on a mathematical claim",
                ),
            ),
        ])),
    }));
    Ok(result)
}

fn take_bool(
    fields: &mut BTreeMap<String, Value>,
    name: &str,
) -> Result<bool, (&'static str, String)> {
    match fields.remove(name) {
        Some(Value::Bool(value)) => Ok(value),
        _ => Err((
            "CasProtocolError",
            format!("CAS response field `{name}` must be bool"),
        )),
    }
}

fn take_text(
    fields: &mut BTreeMap<String, Value>,
    name: &str,
) -> Result<String, (&'static str, String)> {
    match fields.remove(name) {
        Some(Value::Str(value)) => Ok(value.to_string()),
        _ => Err((
            "CasProtocolError",
            format!("CAS response field `{name}` must be str"),
        )),
    }
}

fn take_text_list(
    fields: &mut BTreeMap<String, Value>,
    name: &str,
) -> Result<Vec<String>, (&'static str, String)> {
    let Some(Value::List(values)) = fields.remove(name) else {
        return Err((
            "CasProtocolError",
            format!("CAS response field `{name}` must be list[str]"),
        ));
    };
    let values = values.borrow();
    if values.len() > 4096 {
        return Err((
            "ResourceLimit",
            "CAS response exceeds 4096 free symbols".into(),
        ));
    }
    values
        .iter()
        .map(|value| match value {
            Value::Str(value) if value.len() <= 256 => Ok(value.to_string()),
            _ => Err((
                "CasProtocolError",
                format!("CAS response field `{name}` must contain bounded strings"),
            )),
        })
        .collect()
}
