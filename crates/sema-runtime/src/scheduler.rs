//! Model request scheduler (LANGUAGE §5.50) — batching + distribution for model
//! calls, managed automatically so the programmer never wires threads or queues.
//!
//! By default a model has **one warm instance** and requests run on it (the
//! interpreter is single-threaded; a local candle model is not `Send`). When the
//! program submits *many* requests at once (`generate_batch`, or a `parallel` map
//! of model calls), the scheduler distributes them across the configured
//! **resources**: the local instance plus any remote API `endpoints`. Remote
//! resources are genuinely I/O-bound, so their shares are dispatched **concurrently
//! across OS threads** (the payloads are plain strings — `Send`), while the local
//! share runs on the main thread. Results merge back in submission order.
//!
//! Config (`sema.toml`, all optional):
//! ```text
//! [scheduler]
//! endpoints = "https://api.example/v1/chat/completions,https://b/v1/..."  # remote resources
//! max_batch = 16          # cap requests coalesced per flush (the ms-window knob)
//! ```
//! Experts override; everyone else gets automatic batching + distribution for free.

use std::io::Read;
use std::thread;
use std::time::Duration;

use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::Ctx;
use crate::interp::Interp;
use crate::value::Value;

const MAX_REMOTE_ENDPOINTS: usize = 8;
const MAX_BATCH_ITEMS: usize = 32;
const MAX_FLUSH_ITEMS: usize = 32;
const MAX_REMOTE_RESPONSE_BYTES: usize = 256 * 1024;
const REMOTE_TIMEOUT: Duration = Duration::from_secs(5);

/// Round-robin partition of `n` item indices across `k` resources. Resource `r`
/// gets indices r, r+k, r+2k, … — deterministic and order-recoverable.
pub fn partition(n: usize, k: usize) -> Vec<Vec<usize>> {
    let k = k.max(1);
    let mut buckets = vec![Vec::new(); k];
    for i in 0..n {
        buckets[i % k].push(i);
    }
    buckets
}

impl Interp {
    /// The configured remote endpoints (comma-separated), empty if none.
    fn remote_endpoints(&self) -> Result<Vec<String>, String> {
        let endpoints: Vec<String> = self
            .config
            .values
            .get("scheduler.endpoints")
            .map(|s| {
                s.split(',')
                    .map(|e| e.trim().to_string())
                    .filter(|e| !e.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        if endpoints.len() > MAX_REMOTE_ENDPOINTS {
            return Err(format!(
                "RemoteModelResourceError: {} endpoints exceed the maximum {MAX_REMOTE_ENDPOINTS}",
                endpoints.len()
            ));
        }
        for endpoint in &endpoints {
            validate_remote_endpoint(endpoint)?;
        }
        Ok(endpoints)
    }

    fn max_batch(&self) -> usize {
        self.config
            .values
            .get("scheduler.max_batch")
            .and_then(|s| s.parse().ok())
            .filter(|&n: &usize| n > 0)
            .map(|n| n.min(MAX_FLUSH_ITEMS))
            .unwrap_or(MAX_FLUSH_ITEMS)
    }

    /// Generate completions for a batch of prompts, distributing across resources
    /// (§5.50). Order-preserving. Local share runs on the warm instance; each
    /// remote endpoint's share runs on its own thread, concurrently.
    pub(crate) fn generate_batch(
        &mut self,
        ctx: &Ctx,
        span: Span,
        prompts: &[String],
        max_tokens: usize,
    ) -> ExecResult<Vec<String>> {
        if prompts.is_empty() {
            return Ok(Vec::new());
        }
        if prompts.len() > MAX_BATCH_ITEMS {
            return self.err_at(
                ctx,
                span,
                "RemoteModelResourceError",
                &format!(
                    "batch has {} items; maximum is {MAX_BATCH_ITEMS}",
                    prompts.len()
                ),
            );
        }
        crate::prelude::authorize_configured_model(self, ctx, span, "generate", "generate")?;
        self.preflight_batch_budget(ctx, span, prompts, max_tokens)?;
        let endpoints = match self.remote_endpoints() {
            Ok(endpoints) => endpoints,
            Err(error) => return self.model_err_at(ctx, span, &error),
        };
        if !endpoints.is_empty() {
            self.check_effect_op(ctx, span, "net.connect")?;
            for endpoint in &endpoints {
                self.check_endpoint(ctx, endpoint, span)?;
            }
        }
        // Resource 0 is always the local instance; 1.. are remote endpoints.
        let k = 1 + endpoints.len();
        let cap = self.max_batch();

        let mut out = vec![String::new(); prompts.len()];
        // Process in coalescing chunks of at most `max_batch` (the ms-window knob):
        // each chunk is a flush distributed across resources.
        for chunk_start in (0..prompts.len()).step_by(cap.min(prompts.len()).max(1)) {
            let chunk_end = (chunk_start + cap).min(prompts.len());
            let idxs: Vec<usize> = (chunk_start..chunk_end).collect();
            let buckets = partition(idxs.len(), k);

            // Spawn a thread per remote resource for its share (concurrent I/O).
            let mut handles = Vec::new();
            for (r, ep) in endpoints.iter().enumerate() {
                let bucket = &buckets[r + 1];
                let jobs: Vec<(usize, String)> = bucket
                    .iter()
                    .map(|&bi| (idxs[bi], prompts[idxs[bi]].clone()))
                    .collect();
                if jobs.is_empty() {
                    continue;
                }
                let assigned = jobs.iter().map(|(index, _)| *index).collect::<Vec<_>>();
                let ep = ep.clone();
                let worker_endpoint = ep.clone();
                handles.push((
                    ep,
                    assigned,
                    thread::spawn(move || {
                        let mut results = Vec::new();
                        for (index, prompt) in jobs {
                            let result = std::panic::catch_unwind(|| {
                                remote_generate(&worker_endpoint, &prompt, max_tokens)
                            })
                            .unwrap_or_else(|_| {
                                Err("RemoteModelRequestError: remote request panicked".to_string())
                            });
                            let failed = result.is_err();
                            results.push((index, result));
                            if failed {
                                break;
                            }
                        }
                        results
                    }),
                ));
            }

            // The local share runs on the main thread (warm instance) meanwhile.
            let mut local_error = None;
            for &bi in &buckets[0] {
                let gi = idxs[bi];
                let prompt = prompts[gi].clone();
                match self.agent_generate(&prompt, max_tokens, || {
                    crate::prelude::deterministic_completion(&prompt)
                }) {
                    Ok(text) => out[gi] = text,
                    Err(error) => {
                        local_error = Some(error);
                        break;
                    }
                }
            }

            // Collect remote results.
            let mut remote_error = None;
            for (endpoint, assigned, handle) in handles {
                match handle.join() {
                    Ok(results) => {
                        for (index, result) in results {
                            self.record_model_usage(
                                &prompts[index],
                                result.as_deref().unwrap_or(""),
                            );
                            self.journal.decision(
                                "model.invoke",
                                &[
                                    ("model", endpoint.clone()),
                                    ("mode", "remote-batch".to_string()),
                                    (
                                        "verdict",
                                        if result.is_ok() { "ok" } else { "error" }.to_string(),
                                    ),
                                    ("max_tokens", max_tokens.to_string()),
                                    (
                                        "prompt_preview",
                                        crate::interp::preview(&prompts[index], 96),
                                    ),
                                    (
                                        "output_preview",
                                        result
                                            .as_deref()
                                            .map(|text| crate::interp::preview(text, 96))
                                            .unwrap_or_default(),
                                    ),
                                ],
                            );
                            match result {
                                Ok(text) => out[index] = text,
                                Err(error) if remote_error.is_none() => remote_error = Some(error),
                                Err(_) => {}
                            }
                        }
                    }
                    Err(_) => {
                        let error = "RemoteModelRequestError: remote worker panicked".to_string();
                        for index in assigned {
                            self.record_model_usage(&prompts[index], "");
                            self.journal.decision(
                                "model.invoke",
                                &[
                                    ("model", endpoint.clone()),
                                    ("mode", "remote-batch".to_string()),
                                    ("verdict", "error".to_string()),
                                    ("accounting", "conservative-assigned-share".to_string()),
                                    ("max_tokens", max_tokens.to_string()),
                                    (
                                        "prompt_preview",
                                        crate::interp::preview(&prompts[index], 96),
                                    ),
                                    ("error", error.clone()),
                                ],
                            );
                        }
                        if remote_error.is_none() {
                            remote_error = Some(error);
                        }
                    }
                }
            }
            if let Some(error) = local_error {
                return self.model_err_at(ctx, span, &error);
            }
            if let Some(error) = remote_error {
                for endpoint in &endpoints {
                    self.journal.decision(
                        "model.invoke",
                        &[
                            ("verdict", "error".to_string()),
                            ("mode", "remote-batch".to_string()),
                            ("endpoint", endpoint.clone()),
                            ("error", error.clone()),
                        ],
                    );
                }
                return self.model_err_at(ctx, span, &error);
            }
        }
        Ok(out)
    }

    fn preflight_batch_budget(
        &self,
        ctx: &Ctx,
        span: Span,
        prompts: &[String],
        max_tokens: usize,
    ) -> ExecResult<()> {
        let requested_calls = prompts.len() as i64;
        let prompt_tokens = prompts
            .iter()
            .map(|prompt| prompt.split_whitespace().count() as i64)
            .sum::<i64>();
        let completion_tokens = (max_tokens as i64).saturating_mul(requested_calls);
        for budget in &self.budget_stack {
            let fields = budget.acc.fields.borrow();
            let spent_calls = fields
                .get("total_calls")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as i64;
            let spent_tokens = fields
                .get("total_tokens")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as i64;
            if budget
                .cap_calls
                .is_some_and(|cap| spent_calls.saturating_add(requested_calls) > cap)
            {
                return self.err_at(
                    ctx,
                    span,
                    "BudgetExceeded",
                    "batch call budget would be exceeded before dispatch",
                );
            }
            if budget.cap_tokens.is_some_and(|cap| {
                spent_tokens
                    .saturating_add(prompt_tokens)
                    .saturating_add(completion_tokens)
                    > cap
            }) {
                return self.err_at(
                    ctx,
                    span,
                    "BudgetExceeded",
                    "batch token budget would be exceeded before dispatch",
                );
            }
        }
        Ok(())
    }
}

/// One bounded in-process request to an authorized OpenAI-compatible endpoint.
/// The whole batch fails if any explicit remote request or response fails;
/// errors never masquerade as assistant text.
fn remote_generate(endpoint: &str, prompt: &str, max_tokens: usize) -> Result<String, String> {
    let esc = json_string(prompt);
    let body = format!(
        "{{\"messages\":[{{\"role\":\"user\",\"content\":\"{esc}\"}}],\"max_tokens\":{max_tokens}}}"
    );
    let agent = ureq::AgentBuilder::new()
        .timeout(REMOTE_TIMEOUT)
        .redirects(0)
        .build();
    let response = agent
        .post(endpoint)
        .set("Content-Type", "application/json")
        .send_string(&body)
        .map_err(|error| format!("RemoteModelRequestError: {endpoint}: {error}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take((MAX_REMOTE_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("RemoteModelRequestError: read {endpoint}: {error}"))?;
    if bytes.len() > MAX_REMOTE_RESPONSE_BYTES {
        return Err(format!(
            "RemoteModelResourceError: {endpoint} response exceeds {MAX_REMOTE_RESPONSE_BYTES} bytes"
        ));
    }
    let response = String::from_utf8(bytes).map_err(|error| {
        format!("RemoteModelParseError: {endpoint} returned non-UTF-8: {error}")
    })?;
    extract_content(&response)
        .map_err(|error| format!("RemoteModelParseError: {endpoint}: {error}"))
}

fn validate_remote_endpoint(endpoint: &str) -> Result<(), String> {
    if endpoint.len() > 2048
        || endpoint
            .chars()
            .any(|character| character.is_ascii_control() || character.is_ascii_whitespace())
    {
        return Err(format!(
            "RemoteModelConfigError: invalid remote endpoint {endpoint:?}"
        ));
    }
    let parsed = url::Url::parse(endpoint).map_err(|error| {
        format!("RemoteModelConfigError: invalid remote endpoint {endpoint:?}: {error}")
    })?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(format!(
            "RemoteModelConfigError: endpoint must be an unauthenticated http(s) URL: {endpoint:?}"
        ));
    }
    Ok(())
}

fn json_string(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\u{0008}' => escaped.push_str("\\b"),
            '\u{000c}' => escaped.push_str("\\f"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            character if character <= '\u{001f}' => {
                use std::fmt::Write;
                let _ = write!(escaped, "\\u{:04x}", character as u32);
            }
            character => escaped.push(character),
        }
    }
    escaped
}

/// Strict bounded extraction of one OpenAI-compatible assistant message.
fn extract_content(response: &str) -> Result<String, String> {
    let limits = crate::json::JsonLimits {
        bytes: MAX_REMOTE_RESPONSE_BYTES,
        depth: 32,
        members: 1024,
        string_bytes: MAX_REMOTE_RESPONSE_BYTES,
    };
    let Value::Dict(root) = crate::json::parse_with_limits(response, limits)? else {
        return Err("response root must be an object".into());
    };
    let root = root.borrow();
    if root.get("error").is_some() {
        return Err("response contains an error object".into());
    }
    let Some(Value::List(choices)) = root.get("choices") else {
        return Err("response choices must be an array".into());
    };
    let choices = choices.borrow();
    if choices.len() != 1 {
        return Err("response must contain exactly one choice".into());
    }
    let Value::Dict(choice) = &choices[0] else {
        return Err("choice must be an object".into());
    };
    let choice = choice.borrow();
    match choice.get("finish_reason") {
        Some(Value::Str(reason)) if reason.as_ref() == "stop" => {}
        Some(Value::None) => {
            return Err("choice.finish_reason null is nonterminal".into());
        }
        Some(Value::Str(reason)) => {
            return Err(format!(
                "choice.finish_reason {reason:?} is truncated or rejected"
            ));
        }
        _ => return Err("choice.finish_reason must be terminal \"stop\"".into()),
    }
    let Some(Value::Dict(message)) = choice.get("message") else {
        return Err("choice.message must be an object".into());
    };
    let message = message.borrow();
    match message.get("role") {
        Some(Value::Str(role)) if role.as_ref() == "assistant" => {}
        _ => return Err("choice.message.role must be \"assistant\"".into()),
    }
    let Some(Value::Str(content)) = message.get("content") else {
        return Err("choice.message.content must be a string".into());
    };
    Ok(content.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partition_round_robins() {
        let b = partition(5, 2);
        assert_eq!(b[0], vec![0, 2, 4]);
        assert_eq!(b[1], vec![1, 3]);
        // single resource → everything in bucket 0
        assert_eq!(partition(3, 1)[0], vec![0, 1, 2]);
        // more resources than items
        let b = partition(2, 4);
        assert_eq!(b[0], vec![0]);
        assert_eq!(b[1], vec![1]);
        assert!(b[2].is_empty());
    }

    #[test]
    fn extract_openai_content() {
        let resp = r#"{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"hello world"}}]}"#;
        assert_eq!(extract_content(resp).as_deref(), Ok("hello world"));
        for invalid in [
            r#"{"choices":[]}"#,
            r#"{"choices":[{"message":{"content":"a"}},{"message":{"content":"b"}}]}"#,
            r#"{"error":{"message":"denied"},"choices":[{"message":{"content":"a"}}]}"#,
            r#"{"choices":[{"message":{"content":1}}]}"#,
            r#"{"choices":[{"message":{"content":"a","content":"b"}}]}"#,
            r#"{"choices":[{"message":{"content":"unterminated}}]}"#,
            r#"{"choices":[{"finish_reason":"length","message":{"role":"assistant","content":"a"}}]}"#,
            r#"{"choices":[{"finish_reason":"content_filter","message":{"role":"assistant","content":"a"}}]}"#,
            r#"{"choices":[{"finish_reason":null,"message":{"role":"assistant","content":"a"}}]}"#,
            r#"{"choices":[{"finish_reason":"stop","message":{"role":"user","content":"a"}}]}"#,
            "garbage",
        ] {
            assert!(extract_content(invalid).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn endpoint_validation_rejects_local_schemes_and_option_shapes() {
        for endpoint in [
            "file:///etc/passwd",
            "--config=/tmp/curlrc",
            "ftp://host/x",
            "https://user@example.test/x",
            "https://example.test/x\nheader",
        ] {
            assert!(
                validate_remote_endpoint(endpoint).is_err(),
                "accepted {endpoint}"
            );
        }
        assert!(validate_remote_endpoint("https://api.example/v1/chat").is_ok());
    }

    #[test]
    fn request_string_encoding_handles_controls_and_unicode() {
        assert_eq!(json_string("a\r\t\0😀"), "a\\r\\t\\u0000😀");
    }
}
