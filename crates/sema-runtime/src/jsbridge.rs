//! Sema ↔ JavaScript/TypeScript bridge for `js.component` declarative bridges
//! (§5.10). A single long-lived Node process (started lazily, reused across all
//! calls) speaks the same JSON-lines protocol as the Python worker: it
//! dynamic-imports the bridge's `.ts`/`.js` file and calls the exported function
//! with JSON-marshaled args. Node ≥23 strips TypeScript types natively, so a
//! `.ts` source runs with no build step.
//!
//! The interpreter is chosen by `config node.bin` → `$SEMA_NODE` → `node`.

use std::io::{BufRead, BufReader, Write};

use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interop::{marshal_json_args, BridgeOutcome, BridgeTarget};
use crate::interp::{Ctx, Interp};
use crate::value::Value;

/// The Node driver: an ESM script (run via `node --input-type=module -e`) that
/// imports bridge modules on demand and dispatches calls, one JSON line at a time.
const DRIVER_SRC: &str = r#"
import { createInterface } from 'node:readline';
import { pathToFileURL } from 'node:url';
const mods = new Map();
const rl = createInterface({ input: process.stdin });
for await (const line of rl) {
  const s = line.trim();
  if (!s) continue;
  let resp;
  try {
    const msg = JSON.parse(s);
    if (msg.op === 'defmodule') {
      if (!mods.has(msg.id)) mods.set(msg.id, await import(pathToFileURL(msg.path).href));
      resp = { value: null };
    } else if (msg.op === 'modcall') {
      const m = mods.get(msg.id);
      let fn = m && (m[msg.name] ?? (m.default && m.default[msg.name]));
      if (typeof fn !== 'function') throw new Error('no exported function ' + msg.name);
      const r = await fn(...(msg.args || []));
      resp = { value: r === undefined ? null : r };
    } else {
      resp = { error: 'unknown op ' + msg.op };
    }
  } catch (e) {
    resp = { error: (e && e.name ? e.name + ': ' : '') + (e && e.message ? e.message : String(e)) };
  }
  process.stdout.write(JSON.stringify(resp) + '\n');
}
"#;

/// The long-lived Node worker.
pub struct JsWorker {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    reader: BufReader<std::process::ChildStdout>,
}

impl JsWorker {
    fn start(root: &std::path::Path, program: &str, args: &[String]) -> Result<JsWorker, String> {
        let mut child = std::process::Command::new(program)
            .args(args)
            .current_dir(root)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn node worker ({program}): {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        Ok(JsWorker { child, stdin, reader: BufReader::new(stdout) })
    }

    fn request(&mut self, json: &str) -> Result<Value, String> {
        writeln!(self.stdin, "{json}").map_err(|e| e.to_string())?;
        self.stdin.flush().ok();
        let mut line = String::new();
        if self.reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Err("node worker closed".into());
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
        }
        Ok(Value::None)
    }
}

impl Drop for JsWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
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
            vec!["--input-type=module".to_string(), "-e".to_string(), DRIVER_SRC.to_string()],
        );
        let w = JsWorker::start(&self.root, &program, &args)?;
        self.js = Some(w);
        Ok(())
    }

    fn js_request(&mut self, ctx: &Ctx, json: &str, span: Span) -> ExecResult<Value> {
        let res = self.js.as_mut().unwrap().request(json);
        match res {
            Ok(v) => Ok(v),
            Err(e) => self.err_at(ctx, span, "JsError", &e),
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
            return BridgeOutcome::Error(self.flow_err(ctx, span, "BridgeError", &format!("js bridge {name}: no `from` source file")));
        };
        let path = self.root.join(rel);
        if !path.exists() {
            return BridgeOutcome::Error(self.flow_err(ctx, span, "BridgeError", &format!("js bridge source not found: {rel}")));
        }

        if let Err(e) = self.ensure_js() {
            return BridgeOutcome::Unavailable(e);
        }
        self.journal.record("bridge.call", &[("lang", "js".into()), ("fn", name.to_string())]);

        // Node resolves the import against its own cwd (the project dir), so pass
        // a canonical absolute path.
        let abs = std::fs::canonicalize(&path).unwrap_or(path).to_string_lossy().to_string();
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
        let req = format!(
            "{{\"op\":\"modcall\",\"id\":\"{}\",\"name\":\"{}\",\"args\":{}}}",
            crate::json::escape(&target.cache_id),
            crate::json::escape(name),
            marshal_json_args(params)
        );
        match self.js_request(ctx, &req, span) {
            Ok(v) => BridgeOutcome::Value(v),
            Err(f) => BridgeOutcome::Error(f),
        }
    }
}
