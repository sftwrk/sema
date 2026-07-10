//! Sema ↔ JavaScript/TypeScript bridge for `js.component` declarative bridges
//! (§5.10). A single long-lived Node process (started lazily, reused across all
//! calls) speaks the same JSON-lines protocol as the Python worker: it
//! dynamic-imports the bridge's `.ts`/`.js` file and calls the exported function
//! with JSON-marshaled args. Node ≥23 strips TypeScript types natively, so a
//! `.ts` source runs with no build step.
//!
//! The interpreter is chosen by `config node.bin` → `$SEMA_NODE` → `node`.

use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interop::{marshal_json_args, BridgeOutcome, BridgeTarget};
use crate::interp::{Ctx, Interp};
use crate::pybridge::process_limits::{ChildError, FramedChild, DEFAULT_WORKER_LIMITS};
use crate::value::Value;

/// The Node driver: an ESM script (run via `node --input-type=module -e`) that
/// imports bridge modules on demand and dispatches calls, one JSON line at a time.
const DRIVER_SRC: &str = r#"
import { createInterface } from 'node:readline';
import { pathToFileURL } from 'node:url';
const protocolWrite = process.stdout.write.bind(process.stdout);
process.stdout.write = (...args) => process.stderr.write(...args);
const nativeParse = JSON.parse.bind(JSON);
const nativeStringify = JSON.stringify.bind(JSON);
const mods = new Map();
const codecKeys = new Set(['$sema.codec', '$sema.type', '$sema.value']);
const maxJsonBytes = 8 * 1024 * 1024;
const maxJsonDepth = 128;
const maxJsonMembers = 100_000;
const maxJsonStringBytes = 1024 * 1024;
const maxIntegerDecimalDigits = 4933;
const maxExactIntegerBits = 16384;
const rationalBrand = Symbol.for('sema.rational');
class CodecLimitError extends Error { constructor(message) { super(message); this.name = 'CodecLimitError'; } }
class CodecValueError extends Error { constructor(message) { super(message); this.name = 'CodecValueError'; } }
const byteLength = value => Buffer.byteLength(value, 'utf8');
function checkString(value) {
  if (byteLength(value) > maxJsonStringBytes) {
    throw new CodecLimitError('JSON string exceeds the 1048576-byte string limit');
  }
}
function descend(depth) {
  depth += 1;
  if (depth > maxJsonDepth) throw new CodecLimitError('JSON nesting exceeds the 128-level limit');
  return depth;
}
function addMembers(state, count) {
  state.members += count;
  if (state.members > maxJsonMembers) {
    throw new CodecLimitError('JSON document exceeds the 100000-member limit');
  }
}
function addBytes(state, count) {
  state.bytes += count;
  if (state.bytes > maxJsonBytes) {
    throw new CodecLimitError('encoded JSON exceeds the 8388608-byte document limit');
  }
}
function stringJsonBytes(value) { return byteLength(nativeStringify(value)); }
function validateJson(value, depth = 0, state = { members: 0, bytes: 0 }) {
  if (value === null) { addBytes(state, 4); return; }
  if (typeof value === 'boolean') { addBytes(state, value ? 4 : 5); return; }
  if (typeof value === 'string') { checkString(value); addBytes(state, stringJsonBytes(value)); return; }
  if (typeof value === 'number') {
    if (!Number.isFinite(value)) throw new CodecValueError('non-finite raw JSON number');
    addBytes(state, nativeStringify(value).length);
    return;
  }
  if (typeof value !== 'object') throw new CodecValueError(typeof value + ' is not JSON-serializable');
  const childDepth = descend(depth);
  if (Array.isArray(value)) {
    addMembers(state, value.length);
    addBytes(state, 2 + Math.max(0, value.length - 1));
    for (const item of value) validateJson(item, childDepth, state);
    return;
  }
  const keys = Object.keys(value);
  addMembers(state, keys.length);
  addBytes(state, 2 + Math.max(0, keys.length - 1));
  for (const key of keys) {
    checkString(key);
    addBytes(state, stringJsonBytes(key) + 1);
    validateJson(value[key], childDepth, state);
  }
}
const envelope = (type, value) => ({ '$sema.codec': 1, '$sema.type': type, '$sema.value': value });
function canonicalInteger(value, label) {
  if (typeof value !== 'string') throw new Error('Sema ' + label + ' must be a decimal string');
  const negative = value.startsWith('-');
  const digits = negative ? value.slice(1) : value;
  if (!digits.length || (digits.length > 1 && digits.startsWith('0')) || (negative && digits === '0')) {
    throw new Error('Sema ' + label + ' must use canonical decimal notation');
  }
  for (const digit of digits) {
    if (digit < '0' || digit > '9') throw new Error('invalid Sema ' + label);
  }
  if (digits.length > maxIntegerDecimalDigits) {
    throw new CodecLimitError(label + ' exceeds the 4933-digit exact-integer limit');
  }
  const integer = BigInt(value);
  const magnitude = integer < 0n ? -integer : integer;
  if (magnitude.toString(2).length > maxExactIntegerBits) {
    throw new CodecLimitError(label + ' exceeds the 16384-bit exact-integer limit');
  }
  return integer;
}
function bigintGcd(left, right) {
  left = left < 0n ? -left : left;
  while (right) [left, right] = [right, left % right];
  return left;
}
function makeRational(numerator, denominator) {
  const value = Object.create(null);
  Object.defineProperties(value, {
    numerator: { value: numerator, enumerable: true },
    denominator: { value: denominator, enumerable: true },
  });
  Object.defineProperty(value, rationalBrand, { value: true });
  return Object.freeze(value);
}
function objectFrom(entries) {
  const out = {};
  for (const [key, value] of entries) {
    Object.defineProperty(out, key, { value, enumerable: true, writable: true, configurable: true });
  }
  return out;
}
function decode(value) {
  if (Array.isArray(value)) return value.map(decode);
  if (value === null || typeof value !== 'object') return value;
  const keys = Object.keys(value);
  const reserved = keys.filter(key => key.startsWith('$sema.'));
  if (!reserved.length) return objectFrom(keys.map(key => [key, decode(value[key])]));
  const unknown = reserved.find(key => !codecKeys.has(key));
  if (unknown) throw new Error('unknown reserved Sema JSON tag ' + unknown);
  if (keys.length !== 3 || keys.some(key => !codecKeys.has(key))) {
    throw new Error('malformed Sema JSON codec envelope');
  }
  const version = value['$sema.codec'];
  const type = value['$sema.type'];
  const payload = value['$sema.value'];
  if (!Number.isInteger(version)) throw new Error('Sema JSON codec version must be an integer');
  if (version === 2 && type === 'map') {
    throw new TypeError('typed Sema maps cannot cross the JavaScript bridge without a canonical-key wrapper');
  }
  if (version !== 1) throw new Error('unsupported Sema JSON codec version ' + version);
  if (typeof type !== 'string') throw new Error('Sema JSON codec type must be a string');
  if (type === 'float') {
    if (typeof payload !== 'string') throw new Error('Sema float codec payload must be a string');
    if (payload === 'nan') return NaN;
    if (payload === '+infinity') return Infinity;
    if (payload === '-infinity') return -Infinity;
    let number;
    try { number = nativeParse(payload); } catch { throw new Error('invalid finite Sema float codec payload'); }
    if (typeof number !== 'number' || !Number.isFinite(number) || !['.', 'e', 'E'].some(c => payload.includes(c))) {
      throw new Error('invalid finite Sema float codec payload');
    }
    return number;
  }
  if (type === 'int') {
    return canonicalInteger(payload, 'int codec payload');
  }
  if (type === 'rational') {
    if (payload === null || typeof payload !== 'object' || Array.isArray(payload)) {
      throw new Error('Sema rational codec payload must be an object');
    }
    const payloadKeys = Object.keys(payload);
    if (payloadKeys.length !== 2 || !payloadKeys.includes('numerator') || !payloadKeys.includes('denominator')) {
      throw new Error('Sema rational codec payload must contain only numerator and denominator');
    }
    const numerator = canonicalInteger(payload.numerator, 'rational codec numerator');
    const denominator = canonicalInteger(payload.denominator, 'rational codec denominator');
    if (denominator <= 0n) throw new Error('Sema rational codec denominator must be positive');
    if (bigintGcd(numerator, denominator) !== 1n) {
      throw new Error('Sema rational codec payload must be canonical and reduced');
    }
    return makeRational(numerator, denominator);
  }
  if (type === 'dict') {
    if (!Array.isArray(payload)) throw new Error('Sema dict codec payload must be an array');
    const seen = new Set();
    const entries = payload.map((pair, index) => {
      if (!Array.isArray(pair) || pair.length !== 2) throw new Error('invalid Sema dict codec entry ' + index);
      if (typeof pair[0] !== 'string') throw new Error('Sema dict codec key must be a string');
      if (seen.has(pair[0])) throw new Error('duplicate Sema dict codec key ' + pair[0]);
      seen.add(pair[0]);
      return [pair[0], decode(pair[1])];
    });
    return objectFrom(entries);
  }
  throw new Error('unknown Sema JSON codec type ' + type);
}
function encode(value, seen = new Set(), depth = 0, state = { members: 0 }) {
  if (value === null || typeof value === 'boolean') return value;
  if (typeof value === 'string') { checkString(value); return value; }
  if (typeof value === 'number') {
    let payload;
    if (Number.isNaN(value)) payload = 'nan';
    else if (value === Infinity) payload = '+infinity';
    else if (value === -Infinity) payload = '-infinity';
    else if (Object.is(value, -0)) payload = '-0.0';
    else {
      payload = String(value);
      if (!['.', 'e', 'E'].some(c => payload.includes(c))) payload += '.0';
    }
    return envelope('float', payload);
  }
  if (typeof value === 'bigint') {
    const decimal = value.toString();
    canonicalInteger(decimal, 'int codec payload');
    return envelope('int', decimal);
  }
  if (value !== null && typeof value === 'object' && value[rationalBrand] === true) {
    if (!Object.isFrozen(value) || Object.keys(value).length !== 2 ||
        typeof value.numerator !== 'bigint' || typeof value.denominator !== 'bigint') {
      throw new CodecValueError('invalid branded Sema rational value');
    }
    const numerator = canonicalInteger(value.numerator.toString(), 'rational codec numerator');
    const denominator = canonicalInteger(value.denominator.toString(), 'rational codec denominator');
    if (denominator <= 0n || bigintGcd(numerator, denominator) !== 1n) {
      throw new CodecValueError('branded Sema rational value is not canonical');
    }
    return envelope('rational', { numerator: numerator.toString(), denominator: denominator.toString() });
  }
  if (typeof value !== 'object') throw new CodecValueError(typeof value + ' is not JSON-serializable');
  if (value instanceof Map) {
    throw new CodecValueError('JavaScript Map cannot cross the Sema bridge without a canonical-key wrapper');
  }
  if (seen.has(value)) throw new CodecValueError('cyclic value is not JSON-serializable');
  const childDepth = descend(depth);
  seen.add(value);
  let out;
  if (Array.isArray(value)) {
    addMembers(state, value.length);
    out = value.map(item => encode(item, seen, childDepth, state));
  } else {
    const symbols = Object.getOwnPropertySymbols(value).filter(symbol =>
      Object.prototype.propertyIsEnumerable.call(value, symbol));
    if (symbols.length) throw new CodecValueError('symbol object keys are not JSON-serializable');
    const keys = Object.keys(value);
    addMembers(state, keys.length);
    for (const key of keys) checkString(key);
    const entries = keys.map(key => [key, encode(value[key], seen, childDepth, state)]);
    out = entries.some(([key]) => key.startsWith('$sema.'))
      ? envelope('dict', entries)
      : objectFrom(entries);
  }
  seen.delete(value);
  return out;
}
function appendJson(value, chunks) {
  if (value === null || typeof value !== 'object') {
    chunks.push(nativeStringify(value));
  } else if (Array.isArray(value)) {
    chunks.push('[');
    value.forEach((item, index) => {
      if (index) chunks.push(',');
      appendJson(item, chunks);
    });
    chunks.push(']');
  } else {
    chunks.push('{');
    Object.keys(value).forEach((key, index) => {
      if (index) chunks.push(',');
      chunks.push(nativeStringify(key), ':');
      appendJson(value[key], chunks);
    });
    chunks.push('}');
  }
}
function serializeJson(value) {
  const chunks = [];
  appendJson(value, chunks);
  return chunks.join('');
}
function responseLine(resp) {
  try {
    validateJson(resp);
    return serializeJson(resp);
  } catch (error) {
    const message = (error.name || 'Error') + ': ' + (error.message || String(error));
    return '{"error":' + nativeStringify(message) + '}';
  }
}
const rl = createInterface({ input: process.stdin });
for await (const line of rl) {
  let resp;
  try {
    if (byteLength(line) > maxJsonBytes) {
      throw new CodecLimitError('JSON document exceeds the 8388608-byte limit');
    }
    const s = line.trim();
    if (!s) continue;
    const raw = nativeParse(s);
    validateJson(raw);
    const msg = decode(raw);
    if (msg.op === 'defmodule') {
      if (!mods.has(msg.id)) mods.set(msg.id, await import(pathToFileURL(msg.path).href));
      resp = { value: null };
    } else if (msg.op === 'modcall') {
      const m = mods.get(msg.id);
      let fn = m && (m[msg.name] ?? (m.default && m.default[msg.name]));
      if (typeof fn !== 'function') throw new Error('no exported function ' + msg.name);
      const r = await fn(...(msg.args || []));
      const encoded = encode(r === undefined ? null : r);
      validateJson(encoded);
      resp = { value: encoded };
    } else {
      resp = { error: 'unknown op ' + msg.op };
    }
  } catch (e) {
    resp = { error: (e && e.name ? e.name + ': ' : '') + (e && e.message ? e.message : String(e)) };
  }
  protocolWrite(responseLine(resp) + '\n');
}
"#;

/// The long-lived Node worker.
pub struct JsWorker {
    worker: FramedChild,
}

impl JsWorker {
    fn start(
        root: &std::path::Path,
        program: &str,
        args: &[String],
    ) -> Result<JsWorker, ChildError> {
        FramedChild::spawn(root, program, args, "node", DEFAULT_WORKER_LIMITS)
            .map(|worker| JsWorker { worker })
    }

    fn request(&mut self, json: &str) -> Result<Value, ChildError> {
        let line = self.worker.request(json)?;
        let resp = match crate::json::parse(&line) {
            Ok(response) => response,
            Err(error) => {
                return Err(self.worker.abort(ChildError::protocol(format!(
                    "invalid node worker JSON: {error}"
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
        }
        Err(self.worker.abort(ChildError::protocol(
            "node worker response has no value or error field",
        )))
    }
}

impl Interp {
    /// Lazily start the Node worker; `Err(reason)` if `node` can't be spawned.
    fn ensure_js(&mut self) -> Result<(), String> {
        if self.js.is_some() {
            return Ok(());
        }
        let bin = self
            .config
            .values
            .get("node.bin")
            .cloned()
            .or_else(|| std::env::var("SEMA_NODE").ok())
            .unwrap_or_else(|| "node".to_string());
        let (program, args) = self.sandbox_command(
            bin,
            vec![
                "--input-type=module".to_string(),
                "-e".to_string(),
                DRIVER_SRC.to_string(),
            ],
        )?;
        let w = JsWorker::start(&self.root, &program, &args).map_err(|error| error.to_string())?;
        self.js = Some(w);
        Ok(())
    }

    fn js_request(&mut self, ctx: &Ctx, json: &str, span: Span) -> ExecResult<Value> {
        let res = self.js.as_mut().unwrap().request(json);
        match res {
            Ok(v) => Ok(v),
            Err(error) => {
                let terminal = error.is_terminal();
                let class = error.bridge_class("JsError");
                if terminal {
                    self.js.take();
                    self.bridge_loaded.clear();
                }
                self.err_at(ctx, span, class, &error.to_string())
            }
        }
    }

    /// Run a `js.component` bridge export against the real persistent Node worker.
    pub(crate) fn js_bridge_call(
        &mut self,
        ctx: &Ctx,
        target: &BridgeTarget,
        name: &str,
        params: &[Value],
        span: Span,
    ) -> BridgeOutcome {
        let Some(rel) = &target.from else {
            return BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "BridgeError",
                &format!("js bridge {name}: no `from` source file"),
            ));
        };
        let path = self.root.join(rel);
        if !path.exists() {
            return BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "BridgeError",
                &format!("js bridge source not found: {rel}"),
            ));
        }

        if let Err(e) = self.ensure_js() {
            if self.governed() {
                return BridgeOutcome::Error(self.flow_err(ctx, span, "GovernanceError", &e));
            }
            return BridgeOutcome::Unavailable(e);
        }
        self.journal.record(
            "bridge.call",
            &[("lang", "js".into()), ("fn", name.to_string())],
        );

        // Node resolves the import against its own cwd (the project dir), so pass
        // a canonical absolute path.
        let abs = std::fs::canonicalize(&path)
            .unwrap_or(path)
            .to_string_lossy()
            .to_string();
        if self.bridge_loaded.insert(target.cache_id.clone()) {
            let req = format!(
                "{{\"op\":\"defmodule\",\"id\":\"{}\",\"path\":\"{}\"}}",
                crate::json::escape(&target.cache_id),
                crate::json::escape(&abs)
            );
            if let Err(f) = self.js_request(ctx, &req, span) {
                self.bridge_loaded.remove(&target.cache_id);
                return BridgeOutcome::Error(f);
            }
        }
        let encoded_args = match marshal_json_args(params) {
            Ok(encoded) => encoded,
            Err(error) => {
                return BridgeOutcome::Error(self.flow_err(ctx, span, "JsonError", &error))
            }
        };
        let req = format!(
            "{{\"op\":\"modcall\",\"id\":\"{}\",\"name\":\"{}\",\"args\":{}}}",
            crate::json::escape(&target.cache_id),
            crate::json::escape(name),
            encoded_args
        );
        match self.js_request(ctx, &req, span) {
            Ok(v) => BridgeOutcome::Value(v),
            Err(f) => BridgeOutcome::Error(f),
        }
    }
}

#[cfg(test)]
mod codec_limit_tests {
    use std::path::Path;
    use std::process::Command;

    use super::{JsWorker, DRIVER_SRC};

    #[test]
    fn javascript_worker_rejects_over_limit_input_documents() {
        if Command::new("node").arg("--version").output().is_err() {
            return;
        }
        let args = vec![
            "--input-type=module".to_string(),
            "-e".to_string(),
            DRIVER_SRC.to_string(),
        ];
        let mut worker = JsWorker::start(Path::new(env!("CARGO_MANIFEST_DIR")), "node", &args)
            .expect("start JavaScript codec worker");
        let mut allowed_nested = "null".to_string();
        for _ in 0..127 {
            allowed_nested = format!("[{allowed_nested}]");
        }
        let allowed_members = vec!["null"; 99_998].join(",");
        let allowed_string = "x".repeat(1024 * 1024);
        for request in [
            format!(r#"{{"op":"unknown","value":{allowed_nested}}}"#),
            format!(r#"{{"op":"unknown","value":[{allowed_members}]}}"#),
            format!(r#"{{"op":"unknown","value":"{allowed_string}"}}"#),
        ] {
            let error = worker
                .request(&request)
                .err()
                .expect("unknown operation must fail after valid decoding");
            assert!(error.to_string().contains("unknown op unknown"), "{error}");
        }
        let mut nested = "null".to_string();
        for _ in 0..128 {
            nested = format!("[{nested}]");
        }
        let members = vec!["null"; 100_000].join(",");
        let string = "x".repeat(1024 * 1024 + 1);
        let cases = [
            (
                format!(r#"{{"op":"unknown","value":{nested}}}"#),
                "JSON nesting exceeds the 128-level limit",
            ),
            (
                format!(r#"{{"op":"unknown","value":[{members}]}}"#),
                "JSON document exceeds the 100000-member limit",
            ),
            (
                format!(r#"{{"op":"unknown","value":"{string}"}}"#),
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
