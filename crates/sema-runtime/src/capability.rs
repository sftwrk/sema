//! User-defined capability providers (LANGUAGE §5.52). A Sema function tagged
//! `@provides("<cap>")` becomes the implementation of a model capability —
//! `embed`, `generate`, `transcribe`, `caption`, `ocr`, `vqa` — overriding the
//! default backend. Because the provider is an ordinary Sema function, it can
//! wrap anything without reimplementing it in Rust:
//!
//! ```sema
//! @provides("embed")
//! def my_embed(text: str) -> list[f64] !{proc.run}:
//!     return python.call("sentence_transformers", "encode", [text])   # Python
//!
//! @provides("generate")
//! def my_llm(prompt: str, max_tokens: int) -> str !{net.connect}:
//!     return http.post(endpoints.llm, prompt).text                    # remote API
//! ```
//!
//! The config-registry seams (§5.43) consult the provider registry FIRST, so the
//! precedence is: **Sema provider → native candle model → built-in default**.

use crate::errors::Flow;
use crate::interp::Interp;
use crate::value::Value;

impl Interp {
    /// If a provider is registered for `cap` (and not already running — the
    /// re-entrancy guard), call it with `args` and return its result. `None`
    /// means "no provider; fall through to the default backend".
    pub(crate) fn dispatch_provider(&mut self, cap: &str, args: Vec<Value>) -> Option<Value> {
        if self.active_providers.contains(cap) {
            return None; // a provider called its own capability → use the default
        }
        let (fn_name, module) = self.capability_providers.get(cap)?.clone();
        let fnval = match self.menv(&module).get(&fn_name) {
            Some(Value::Fn(f)) => f,
            _ => return None,
        };
        self.active_providers.insert(cap.to_string());
        let result = self.call_provider_fn(&fnval, args);
        self.active_providers.remove(cap);
        match result {
            Ok(v) => Some(v),
            Err(Flow::Error(e)) => {
                // A provider that faults degrades to the default backend, loudly.
                self.journal.record(
                    "capability.provider_failed",
                    &[
                        ("cap", cap.to_string()),
                        ("error", format!("{}: {}", e.kind(), e.message())),
                    ],
                );
                let warning = format!("[sema:warn] capability provider for '{cap}' failed ({}: {}); using the default backend\n", e.kind(), e.message());
                if !self.dbg_output("stderr", &warning) {
                    eprint!("{warning}");
                }
                None
            }
            Err(_) => None,
        }
    }

    /// Provider result → embedding vector (accepts list/tensor of numbers).
    pub(crate) fn provider_embed(&mut self, text: &str) -> Option<Vec<f64>> {
        let v = self.dispatch_provider("embed", vec![Value::str(text)])?;
        let tensor = crate::tensor::coerce_tensor(&v).ok()?;
        (tensor.shape.len() == 1).then(|| tensor.data.clone())
    }

    /// Provider result → text (for generate/transcribe/caption/ocr/vqa).
    pub(crate) fn provider_text(&mut self, cap: &str, args: Vec<Value>) -> Option<String> {
        self.dispatch_provider(cap, args).map(|v| v.text())
    }
}
