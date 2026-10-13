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
//! precedence is: **registered Sema provider (definitive) → native candle model
//! → built-in default**. A faulty or invalid registered provider fails typed;
//! it never silently widens authority by selecting a native fallback.

use crate::errors::Flow;
use crate::interp::Interp;
use crate::value::Value;

impl Interp {
    /// If a provider is registered for `cap` (and not already running — the
    /// re-entrancy guard), call it with `args` and return its result. `None`
    /// means "no provider (or guarded re-entry); fall through to the backend".
    pub(crate) fn dispatch_provider(
        &mut self,
        cap: &str,
        args: Vec<Value>,
    ) -> Result<Option<Value>, String> {
        if self.complete_provider_boundary && !self.active_providers.is_empty() {
            let delegated = cap == "generate"
                && self.active_providers.contains("judge.bounded")
                && !self.active_providers.contains("generate")
                && self
                    .complete_verifier_turn
                    .as_ref()
                    .is_some_and(|turn| turn.in_delegate);
            if !delegated {
                if let Some(turn) = self.complete_verifier_turn.as_mut() {
                    turn.failure =
                        Some("bounded verifier attempted an unreserved nested capability".into());
                }
                return Err("ModelResourceError: complete provider attempted an unreserved nested capability".into());
            }
        }
        if self.active_providers.contains(cap) {
            return Ok(None); // a provider called its own capability → use the default
        }
        let Some((fn_name, module)) = self.capability_providers.get(cap).cloned() else {
            return Ok(None);
        };
        let fnval = match self.menv(&module).get(&fn_name) {
            Some(Value::Fn(f)) => f,
            _ => {
                return Err(format!(
                    "ModelProviderError: provider for {cap:?} is not callable"
                ))
            }
        };
        self.active_providers.insert(cap.to_string());
        let result = self.call_provider_fn(&fnval, args);
        self.active_providers.remove(cap);
        match result {
            Ok(v) => Ok(Some(v)),
            Err(Flow::Error(e)) => {
                self.journal.record(
                    "capability.provider_failed",
                    &[
                        ("cap", cap.to_string()),
                        ("error", format!("{}: {}", e.kind(), e.message())),
                    ],
                );
                Err(format!(
                    "ModelProviderError: capability provider for {cap:?} failed ({}: {})",
                    e.kind(),
                    e.message()
                ))
            }
            Err(_) => Err(format!(
                "ModelProviderError: capability provider for {cap:?} attempted invalid control flow"
            )),
        }
    }

    /// Provider result → embedding vector (accepts list/tensor of numbers).
    pub(crate) fn provider_embed(&mut self, text: &str) -> Result<Option<Vec<f64>>, String> {
        let Some(v) = self.dispatch_provider("embed", vec![Value::str(text)])? else {
            return Ok(None);
        };
        let result = crate::tensor::coerce_tensor(&v)
            .ok()
            .filter(|tensor| tensor.shape.len() == 1)
            .and_then(|tensor| tensor.f64s().map(<[f64]>::to_vec));
        if result.is_none() {
            let detail = format!(
                "embed provider must return a rank-one f64 tensor/list, got {}",
                v.type_name()
            );
            self.journal.record(
                "capability.provider_invalid",
                &[("cap", "embed".into()), ("error", detail.clone())],
            );
            return Err(format!("ModelProviderError: {detail}"));
        }
        Ok(result)
    }

    /// Provider result → text (for generate/transcribe/caption/ocr/vqa).
    pub(crate) fn provider_text(
        &mut self,
        cap: &str,
        args: Vec<Value>,
    ) -> Result<Option<String>, String> {
        let Some(value) = self.dispatch_provider(cap, args)? else {
            return Ok(None);
        };
        let Value::Str(text) = value else {
            let detail = format!("{cap} provider must return str, got {}", value.type_name());
            self.journal.record(
                "capability.provider_invalid",
                &[("cap", cap.to_string()), ("error", detail.clone())],
            );
            return Err(format!("ModelProviderError: {detail}"));
        };
        Ok(Some((*text).clone()))
    }
}
