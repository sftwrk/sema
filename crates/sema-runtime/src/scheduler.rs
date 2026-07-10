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

use std::thread;

use crate::interp::Interp;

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
    fn remote_endpoints(&self) -> Vec<String> {
        self.config
            .values
            .get("scheduler.endpoints")
            .map(|s| {
                s.split(',')
                    .map(|e| e.trim().to_string())
                    .filter(|e| !e.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn max_batch(&self) -> usize {
        self.config
            .values
            .get("scheduler.max_batch")
            .and_then(|s| s.parse().ok())
            .filter(|&n: &usize| n > 0)
            .unwrap_or(usize::MAX)
    }

    /// Generate completions for a batch of prompts, distributing across resources
    /// (§5.50). Order-preserving. Local share runs on the warm instance; each
    /// remote endpoint's share runs on its own thread, concurrently.
    pub(crate) fn generate_batch(&mut self, prompts: &[String], max_tokens: usize) -> Vec<String> {
        if prompts.is_empty() {
            return Vec::new();
        }
        let endpoints = self.remote_endpoints();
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
                let ep = ep.clone();
                handles.push(thread::spawn(move || {
                    jobs.into_iter()
                        .map(|(gi, p)| (gi, remote_generate(&ep, &p, max_tokens)))
                        .collect::<Vec<_>>()
                }));
            }

            // The local share runs on the main thread (warm instance) meanwhile.
            for &bi in &buckets[0] {
                let gi = idxs[bi];
                let prompt = prompts[gi].clone();
                out[gi] = self.agent_generate(&prompt, max_tokens, || {
                    crate::prelude::mock_completion(&prompt)
                });
            }

            // Collect remote results.
            for h in handles {
                if let Ok(results) = h.join() {
                    for (gi, text) in results {
                        out[gi] = text;
                    }
                }
            }
        }
        out
    }
}

/// One remote generation via an OpenAI-compatible chat-completions endpoint, using
/// `curl` (no HTTP dependency). Returns the assistant message text, or a labelled
/// error string on failure (never panics — §5.40). This runs off the main thread.
fn remote_generate(endpoint: &str, prompt: &str, max_tokens: usize) -> String {
    let esc = prompt
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    let body = format!(
        "{{\"messages\":[{{\"role\":\"user\",\"content\":\"{esc}\"}}],\"max_tokens\":{max_tokens}}}"
    );
    let out = std::process::Command::new("curl")
        .args([
            "-s",
            "-X",
            "POST",
            endpoint,
            "-H",
            "Content-Type: application/json",
            "-d",
            &body,
        ])
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let resp = String::from_utf8_lossy(&o.stdout);
            extract_content(&resp)
                .unwrap_or_else(|| format!("[remote {endpoint}: unparseable response]"))
        }
        _ => format!("[remote {endpoint}: request failed]"),
    }
}

/// Minimal extraction of the assistant text from an OpenAI-style response
/// (`choices[0].message.content`), dependency-free.
fn extract_content(resp: &str) -> Option<String> {
    let key = "\"content\"";
    let pos = resp.find(key)?;
    let after = &resp[pos + key.len()..];
    let colon = after.find(':')?;
    let rest = after[colon + 1..].trim_start();
    let rest = rest.strip_prefix('"')?;
    // Read until the unescaped closing quote.
    let mut s = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n') => s.push('\n'),
                Some('t') => s.push('\t'),
                Some('"') => s.push('"'),
                Some('\\') => s.push('\\'),
                Some(other) => s.push(other),
                None => break,
            },
            '"' => return Some(s),
            other => s.push(other),
        }
    }
    Some(s)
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
        let resp = r#"{"choices":[{"message":{"role":"assistant","content":"hello world"}}]}"#;
        assert_eq!(extract_content(resp).as_deref(), Some("hello world"));
        assert_eq!(extract_content("garbage"), None);
    }
}
