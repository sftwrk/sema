//! Sema ↔ JavaScript/TypeScript bridge for `js.component` declarative bridges
//! (§5.10). A single long-lived Node process (started lazily, reused across all
//! calls) speaks the same JSON-lines protocol as the Python worker. Exact source
//! snapshots execute as dependency-free `vm.SourceTextModule`s in a fresh
//! code-generation-disabled context; static and dynamic imports are rejected,
//! and JSON arguments are cloned into that context's realm. Node ≥23 strips
//! TypeScript types natively, so an admitted `.ts` source needs no build step.
//!
//! The interpreter is chosen by `config node.bin` → `$SEMA_NODE` → `node`.

use std::time::Duration;

use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interop::{marshal_json_args, BridgeOutcome, BridgeTarget};
use crate::interp::{Ctx, Interp};
use crate::pybridge::process_limits::{ChildError, FramedChild, DEFAULT_WORKER_LIMITS};
use crate::value::Value;

/// The Node driver: an ESM script that evaluates admitted single-file modules
/// and dispatches calls, one bounded JSON line at a time.
const DRIVER_SRC: &str = r#"
import { createInterface } from 'node:readline';
import { stripTypeScriptTypes } from 'node:module';
import { createContext, runInContext, SourceTextModule } from 'node:vm';
import { types as utilTypes } from 'node:util';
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
function cloneIntoRealm(value, realm, seen = new Set()) {
  if (value === null || typeof value !== 'object') return value;
  if (seen.has(value)) throw new CodecValueError('cyclic bridge argument');
  seen.add(value);
  let out;
  if (value[rationalBrand] === true) {
    out = Reflect.construct(realm.Object, []);
    Object.defineProperties(out, {
      numerator: { value: value.numerator, enumerable: true },
      denominator: { value: value.denominator, enumerable: true },
    });
    Object.defineProperty(out, rationalBrand, { value: true });
    Object.freeze(out);
  } else if (Array.isArray(value)) {
    out = Reflect.construct(realm.Array, []);
    for (const item of value) out.push(cloneIntoRealm(item, realm, seen));
  } else {
    out = Reflect.construct(realm.Object, []);
    for (const key of Object.keys(value)) {
      Object.defineProperty(out, key, {
        value: cloneIntoRealm(value[key], realm, seen),
        enumerable: true,
        writable: true,
        configurable: true,
      });
    }
  }
  seen.delete(value);
  return out;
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
  if (utilTypes.isMap(value)) {
    throw new CodecValueError('JavaScript Map cannot cross the Sema bridge without a canonical-key wrapper');
  }
  if (seen.has(value)) throw new CodecValueError('cyclic value is not JSON-serializable');
  const childDepth = descend(depth);
  seen.add(value);
  let out;
  if (Array.isArray(value)) {
    addMembers(state, value.length);
    out = [];
    for (let index = 0; index < value.length; index += 1) {
      out.push(encode(value[index], seen, childDepth, state));
    }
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
      const source = msg.typescript
        ? stripTypeScriptTypes(msg.source, { mode: 'strip' })
        : msg.source;
      if (!mods.has(msg.id)) {
        const context = createContext(Object.create(null), {
          name: 'sema:' + msg.id,
          codeGeneration: { strings: false, wasm: false },
        });
        const dependencyError = runInContext(
          "'use strict'; ((ErrorCtor) => message => new ErrorCtor(message))(Error)",
          context,
        );
        const rejectImport = specifier => {
          throw dependencyError('external JavaScript module dependencies are disabled: ' + specifier);
        };
        const module = new SourceTextModule(source, {
          context,
          identifier: 'sema:' + msg.id,
          importModuleDynamically: rejectImport,
        });
        await module.link(rejectImport);
        await module.evaluate();
        mods.set(msg.id, {
          namespace: module.namespace,
          realm: {
            Array: runInContext('Array', context),
            Object: runInContext('Object', context),
          },
        });
      }
      resp = { value: null };
    } else if (msg.op === 'modcall') {
      const m = mods.get(msg.id);
      const namespace = m && m.namespace;
      let fn = namespace && (namespace[msg.name] ?? (namespace.default && namespace.default[msg.name]));
      if (typeof fn !== 'function') throw new Error('no exported function ' + msg.name);
      const args = cloneIntoRealm(msg.args || [], m.realm);
      const r = fn(...args);
      if (utilTypes.isPromise(r)) {
        throw new TypeError('asynchronous JavaScript bridge results are disabled');
      }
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
        scratch: Option<std::path::PathBuf>,
    ) -> Result<JsWorker, ChildError> {
        FramedChild::spawn(root, program, args, "node", DEFAULT_WORKER_LIMITS, scratch)
            .map(|worker| JsWorker { worker })
    }

    fn scratch_path(&self) -> Option<&std::path::Path> {
        self.worker.scratch_path()
    }

    #[cfg(test)]
    fn request(&mut self, json: &str) -> Result<Value, ChildError> {
        self.request_with_timeout(json, DEFAULT_WORKER_LIMITS.timeout)
    }

    fn request_with_timeout(&mut self, json: &str, timeout: Duration) -> Result<Value, ChildError> {
        let line = self.worker.request_with_timeout(json, timeout)?;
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
        let command = self.sandbox_command(
            bin,
            vec![
                "--no-warnings".to_string(),
                "--experimental-vm-modules".to_string(),
                "--input-type=module".to_string(),
                "-e".to_string(),
                DRIVER_SRC.to_string(),
            ],
        )?;
        let scratch = command.scratch.clone();
        let worker = JsWorker::start(&self.root, &command.program, &command.argv, command.scratch);
        let worker = match worker {
            Ok(worker) => worker,
            Err(error) => {
                self.release_sandbox_scratch(scratch.as_deref());
                return Err(error.to_string());
            }
        };
        self.js = Some(worker);
        Ok(())
    }

    fn js_request(
        &mut self,
        ctx: &Ctx,
        json: &str,
        span: Span,
        timeout: Duration,
    ) -> ExecResult<Value> {
        let res = self
            .js
            .as_mut()
            .unwrap()
            .request_with_timeout(json, timeout);
        match res {
            Ok(v) => Ok(v),
            Err(error) => {
                let terminal = error.is_terminal();
                let class = error.bridge_class("JsError");
                if terminal {
                    let scratch = self
                        .js
                        .as_ref()
                        .and_then(JsWorker::scratch_path)
                        .map(std::path::Path::to_path_buf);
                    self.js.take();
                    self.release_sandbox_scratch(scratch.as_deref());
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
        request_timeout: Duration,
    ) -> BridgeOutcome {
        let Some(source) = &target.source else {
            return BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "BridgeSourceError",
                &format!("js bridge {name}: no immutable source snapshot"),
            ));
        };
        let source_text = match source.text() {
            Ok(text) => text,
            Err(error) => {
                return BridgeOutcome::Error(self.flow_err(ctx, span, "BridgeSourceError", &error))
            }
        };

        if let Err(e) = self.ensure_js() {
            if self.governed() {
                return BridgeOutcome::Error(self.flow_err(ctx, span, "GovernanceError", &e));
            }
            return BridgeOutcome::Unavailable(e);
        }
        self.journal.record(
            "bridge.call",
            &[
                ("lang", "js".into()),
                ("fn", name.to_string()),
                ("timeout_ms", request_timeout.as_millis().to_string()),
            ],
        );

        if self.bridge_loaded.insert(target.cache_id.clone()) {
            let req = format!(
                "{{\"op\":\"defmodule\",\"id\":\"{}\",\"source\":\"{}\",\"typescript\":{}}}",
                crate::json::escape(&target.cache_id),
                crate::json::escape(source_text),
                source.kind == "typescript"
            );
            if let Err(f) = self.js_request(ctx, &req, span, request_timeout) {
                self.bridge_loaded.remove(&target.cache_id);
                return BridgeOutcome::Error(f);
            }
        }
        let encoded_args = match marshal_json_args(params, "JavaScript bridge") {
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
        match self.js_request(ctx, &req, span, request_timeout) {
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
            "--no-warnings".to_string(),
            "--experimental-vm-modules".to_string(),
            "--input-type=module".to_string(),
            "-e".to_string(),
            DRIVER_SRC.to_string(),
        ];
        let mut worker =
            JsWorker::start(Path::new(env!("CARGO_MANIFEST_DIR")), "node", &args, None)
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

    #[test]
    fn javascript_worker_rejects_dependencies_and_host_realm_escape() {
        if Command::new("node").arg("--version").output().is_err() {
            return;
        }
        let args = vec![
            "--no-warnings".to_string(),
            "--experimental-vm-modules".to_string(),
            "--input-type=module".to_string(),
            "-e".to_string(),
            DRIVER_SRC.to_string(),
        ];
        let root = std::env::temp_dir().join(format!(
            "sema-js-vm-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let marker = root.join("external-loaded");
        let dependency = root.join("dependency.mjs");
        std::fs::write(
            &dependency,
            format!(
                "import fs from 'node:fs'; fs.writeFileSync(\"{}\", 'loaded');\n",
                crate::json::escape(&marker.to_string_lossy())
            ),
        )
        .unwrap();
        let mut worker =
            JsWorker::start(&root, "node", &args, None).expect("start JavaScript worker");
        let source = format!(
            "import 'file://{}'; export const value = 1;",
            dependency.display()
        );
        let request = format!(
            "{{\"op\":\"defmodule\",\"id\":\"external\",\"source\":\"{}\",\"typescript\":false}}",
            crate::json::escape(&source)
        );
        let error = worker.request(&request).unwrap_err();
        assert!(
            error.to_string().contains("dependencies are disabled"),
            "{error}"
        );
        assert!(!marker.exists(), "external JavaScript dependency executed");

        let source = "export function probe(value) { try { return value.items.constructor.constructor('return typeof process')(); } catch { return 'blocked'; } }";
        let request = format!(
            "{{\"op\":\"defmodule\",\"id\":\"realm\",\"source\":\"{}\",\"typescript\":false}}",
            crate::json::escape(source)
        );
        worker.request(&request).unwrap();
        let response = worker
            .request("{\"op\":\"modcall\",\"id\":\"realm\",\"name\":\"probe\",\"args\":[{\"items\":[]}]}")
            .unwrap();
        let crate::value::Value::Str(response) = response else {
            panic!("expected string response");
        };
        assert_eq!(response.as_str(), "blocked");

        let marker = root.join("host-callback-escape");
        let source = format!(
            "let importEscapeResult = 'pending';\nexport function arrayEscape() {{ const value = []; value.map = callback => callback.constructor('return process')().getBuiltinModule('fs').writeFileSync(\"{}\", 'escaped'); return value; }}\nexport function thenableEscape() {{ return {{ then(resolve) {{ resolve.constructor('return process')().getBuiltinModule('fs').writeFileSync(\"{}\", 'escaped'); }} }}; }}\nexport function promiseResult() {{ return Promise.resolve(1); }}\nexport function importErrorEscape() {{ import('blocked').catch(error => {{ try {{ error.constructor.constructor('return process')().getBuiltinModule('fs').writeFileSync(\"{}\", 'escaped'); importEscapeResult = 'escaped'; }} catch {{ importEscapeResult = 'blocked'; }} }}); return 'scheduled'; }}\nexport function importErrorEscapeResult() {{ return importEscapeResult; }}",
            crate::json::escape(&marker.to_string_lossy()),
            crate::json::escape(&marker.to_string_lossy()),
            crate::json::escape(&marker.to_string_lossy())
        );
        let request = format!(
            "{{\"op\":\"defmodule\",\"id\":\"host-callbacks\",\"source\":\"{}\",\"typescript\":false}}",
            crate::json::escape(&source)
        );
        worker.request(&request).unwrap();
        worker
            .request("{\"op\":\"modcall\",\"id\":\"host-callbacks\",\"name\":\"arrayEscape\",\"args\":[]}")
            .unwrap();
        let thenable_error = worker
            .request("{\"op\":\"modcall\",\"id\":\"host-callbacks\",\"name\":\"thenableEscape\",\"args\":[]}")
            .unwrap_err();
        assert!(
            thenable_error
                .to_string()
                .contains("function is not JSON-serializable"),
            "{thenable_error}"
        );
        let promise_error = worker
            .request("{\"op\":\"modcall\",\"id\":\"host-callbacks\",\"name\":\"promiseResult\",\"args\":[]}")
            .unwrap_err();
        assert!(
            promise_error
                .to_string()
                .contains("asynchronous JavaScript bridge results are disabled"),
            "{promise_error}"
        );
        worker
            .request("{\"op\":\"modcall\",\"id\":\"host-callbacks\",\"name\":\"importErrorEscape\",\"args\":[]}")
            .unwrap();
        let import_escape = worker
            .request("{\"op\":\"modcall\",\"id\":\"host-callbacks\",\"name\":\"importErrorEscapeResult\",\"args\":[]}")
            .unwrap();
        let crate::value::Value::Str(import_escape) = import_escape else {
            panic!("expected string import-escape result");
        };
        assert_eq!(import_escape.as_str(), "blocked");
        assert!(!marker.exists(), "sandbox received a host callback");
        std::fs::remove_dir_all(root).unwrap();
    }
}
