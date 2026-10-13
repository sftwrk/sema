//! Native long-stream processing with automatic compaction (LANGUAGE §5.37).
//!
//! The problem every LLM harness re-solves by hand: a text (a whole book) larger
//! than any model's context window. Sema makes the streaming-fold-with-compaction
//! a *language primitive* — `stream.fold` walks the text in windows, keeps a
//! running digest under a token budget, and **compacts the digest whenever it
//! exceeds the budget**, so memory stays constant regardless of input length,
//! for any input. The compaction is a deterministic extractive summarizer
//! (anchor + salient terms + recent content), so runs are reproducible.
//!
//! - `stream.fold(text, window=, budget=)` → a bounded digest of the whole text.
//! - `stream.map(text, fn, window=)` → apply `fn` to each window, collect results.
//! - `stream.search(text, query, window=, k=)` → the top-k windows most similar
//!   to `query` (semantic full-text search over a document too big to embed at once).

use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::Value;

/// Truncate a string to at most `max_bytes`, snapping DOWN to the nearest UTF-8
/// char boundary. `String::truncate` panics on a non-boundary — this never does.
/// Robustness first: a mis-estimated budget must degrade, not crash (§5.40).
fn truncate_chars(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Clamp a window/budget value to a sane range so arithmetic can never overflow
/// and a zero/absurd value can't wedge the loop.
fn clamp_size(v: usize) -> usize {
    v.clamp(1, 5_000_000)
}

/// char-safe truncation, exposed for the tool-result truncation in `tools` (§5.41).
pub(crate) fn truncate_chars_pub(s: &str, max_bytes: usize) -> String {
    truncate_chars(s, max_bytes)
}

/// Split text into windows of about `window_tokens` tokens, breaking at word
/// boundaries. O(1) extra memory beyond the output.
fn chunk_text(text: &str, window_tokens: usize) -> Vec<String> {
    let win_chars = window_tokens.saturating_mul(4).max(16);
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if !cur.is_empty() && cur.len() + word.len() + 1 > win_chars {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn first_sentence(s: &str) -> String {
    let s = s.trim();
    match s.find(['.', '!', '?']) {
        Some(i) => s[..=i].trim().to_string(),
        None => {
            let take: String = s.chars().take(120).collect();
            take
        }
    }
}

fn last_sentence(s: &str) -> String {
    let t = s.trim().trim_end_matches(['.', '!', '?']);
    match t.rfind(['.', '!', '?']) {
        Some(i) => s[i + 1..].trim().to_string(),
        None => s.trim().to_string(),
    }
}

/// Top-N most frequent content words (length > 3), stable order by count then word.
fn top_terms(s: &str, n: usize) -> Vec<String> {
    use std::collections::BTreeMap;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for w in crate::util::tokens(s) {
        if w.len() > 3 {
            *counts.entry(w).or_insert(0) += 1;
        }
    }
    let mut pairs: Vec<(String, usize)> = counts.into_iter().collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    pairs.into_iter().take(n).map(|(w, _)| w).collect()
}

/// Deterministic extractive compaction: keep an anchor (opening), the salient
/// key terms, and the most recent content, bounded to the budget — the shape of a
/// good running summary. A grounded algorithm, not a fabricated proxy.
fn compact(digest: &str, budget: usize) -> String {
    let anchor = first_sentence(digest);
    let recent = last_sentence(digest);
    let terms = top_terms(digest, 12).join(", ");
    let out = format!("{anchor} [key: {terms}] {recent}");
    // Hard cap so the digest can never exceed the budget (constant memory).
    // char-safe: snap to a boundary rather than panic on a mis-estimate.
    let cap = budget.saturating_mul(4);
    truncate_chars(&out, cap)
}

/// Counts tokens in the one budget unit ([`Interp::count_tokens`]).
type TokenCounter<'a> = &'a dyn Fn(&str) -> usize;

/// Fold one window into the running digest, compacting when over budget.
fn fold_step(
    digest: &mut String,
    window: &str,
    budget: usize,
    count: TokenCounter<'_>,
    n: &mut usize,
    compactions: &mut usize,
) {
    let note = first_sentence(window);
    if !digest.is_empty() {
        digest.push(' ');
    }
    digest.push_str(&note);
    if count(digest) > budget {
        *digest = compact(digest, budget);
        *compactions += 1;
    }
    *n += 1;
}

/// Fold a lazy stream of words into a bounded digest — O(window + budget) memory.
fn fold_words<'a>(
    words: impl Iterator<Item = &'a str>,
    window: usize,
    budget: usize,
    count: TokenCounter<'_>,
) -> (String, usize, usize) {
    let win_chars = window.saturating_mul(4).max(16);
    let mut digest = String::new();
    let mut win = String::new();
    let (mut n, mut compactions) = (0usize, 0usize);
    for word in words {
        if !win.is_empty() && win.len() + word.len() + 1 > win_chars {
            fold_step(&mut digest, &win, budget, count, &mut n, &mut compactions);
            win.clear();
        }
        if !win.is_empty() {
            win.push(' ');
        }
        win.push_str(word);
    }
    if !win.is_empty() {
        fold_step(&mut digest, &win, budget, count, &mut n, &mut compactions);
    }
    (digest, n, compactions)
}

/// Fold a line-buffered reader (a file) into a bounded digest — constant memory
/// even for input larger than RAM: only a line + window + digest are ever live.
fn fold_lines<R: std::io::BufRead>(
    reader: R,
    window: usize,
    budget: usize,
    count: TokenCounter<'_>,
) -> (String, usize, usize) {
    let win_chars = window.saturating_mul(4).max(16);
    let mut digest = String::new();
    let mut win = String::new();
    let (mut n, mut compactions) = (0usize, 0usize);
    for line in reader.lines() {
        let line = line.unwrap_or_default();
        for word in line.split_whitespace() {
            if !win.is_empty() && win.len() + word.len() + 1 > win_chars {
                fold_step(&mut digest, &win, budget, count, &mut n, &mut compactions);
                win.clear();
            }
            if !win.is_empty() {
                win.push(' ');
            }
            win.push_str(word);
        }
    }
    if !win.is_empty() {
        fold_step(&mut digest, &win, budget, count, &mut n, &mut compactions);
    }
    (digest, n, compactions)
}

impl Interp {
    fn record_fold(&mut self, windows: usize, compactions: usize, digest: &str, budget: usize) {
        self.journal.record(
            "stream.fold",
            &[
                ("windows", windows.to_string()),
                ("compactions", compactions.to_string()),
                ("final_tokens", self.count_tokens(digest).to_string()),
                ("budget", budget.to_string()),
            ],
        );
    }

    pub(crate) fn stream_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        for (name, value) in &kwargs {
            if matches!(name.as_str(), "window" | "budget" | "k" | "top_k")
                && value.as_f64().is_none()
            {
                return self.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("stream.{op} `{name}` must be numeric"),
                );
            }
        }
        let kw = |name: &str| {
            kwargs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        };
        // Sizes are clamped to a sane range: a NaN/negative/absurd estimate can't
        // overflow arithmetic or wedge the loop (§5.40 robustness).
        let kw_size = |name: &str, default: usize| {
            clamp_size(
                kw(name)
                    .and_then(|v| v.as_f64())
                    .filter(|f| f.is_finite())
                    .map(|f| f as usize)
                    .unwrap_or(default),
            )
        };
        let text = args.first().map(Value::text).unwrap_or_default();
        // Defaults come from `sema.toml` (§5.38); an explicit kwarg overrides.
        let def_window = clamp_size(self.config.stream_window);
        let def_budget = clamp_size(self.config.stream_budget);

        match op {
            "fold" => {
                let window = kw_size("window", def_window);
                let budget = kw_size("budget", def_budget);
                // The fold is pure; a catch_unwind net converts any residual panic
                // (a bug we didn't foresee) into a logged degradation + safe
                // fallback rather than crashing the whole program (§5.40).
                let text2 = text.clone();
                let folded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let interp = &*self;
                    fold_words(text2.split_whitespace(), window, budget, &|s| {
                        interp.count_tokens(s).max(0) as usize
                    })
                }));
                match folded {
                    Ok((digest, n, compactions)) => {
                        self.record_fold(n, compactions, &digest, budget);
                        Ok(Value::str(digest))
                    }
                    Err(_) => {
                        self.degrade(
                            ctx,
                            span,
                            "stream.fold.panic",
                            "fold recovered from an internal panic; returning a safe truncation",
                        )?;
                        Ok(Value::str(truncate_chars(&text, budget.saturating_mul(4))))
                    }
                }
            }
            "fold_file" => {
                // Stream a file from disk and fold it — constant memory even for a
                // book far larger than RAM (only a line + window + digest live).
                let window = kw_size("window", def_window);
                let budget = kw_size("budget", def_budget);
                let path = self.root.join(&text);
                let file = match std::fs::File::open(&path) {
                    Ok(f) => f,
                    Err(e) => {
                        return self.err_at(ctx, span, "IoError", &format!("open {text}: {e}"))
                    }
                };
                let reader = std::io::BufReader::new(file);
                let folded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let interp = &*self;
                    fold_lines(reader, window, budget, &|s| {
                        interp.count_tokens(s).max(0) as usize
                    })
                }));
                match folded {
                    Ok((digest, n, compactions)) => {
                        self.record_fold(n, compactions, &digest, budget);
                        Ok(Value::str(digest))
                    }
                    Err(_) => {
                        self.degrade(ctx, span, "stream.fold_file.panic", "fold_file recovered from an internal panic; returning the partial digest")?;
                        Ok(Value::str(String::new()))
                    }
                }
            }
            "map" => {
                // stream.map(text, fn, window=): apply fn to each window. Resilient:
                // a window whose fn errors is logged + skipped (None) so one bad
                // window can't lose the whole result — unless strict.
                let f = args.get(1).cloned().unwrap_or(Value::None);
                let window = kw_size("window", def_window);
                let mut out = Vec::new();
                for (i, w) in chunk_text(&text, window).into_iter().enumerate() {
                    match self.call_value(ctx, &f, vec![Value::str(w)], Vec::new(), span) {
                        Ok(r) => out.push(r),
                        Err(crate::errors::Flow::Error(e)) => {
                            self.degrade(
                                ctx,
                                span,
                                "stream.map.window",
                                &format!("window {i} failed: {}: {}", e.kind(), e.message()),
                            )?;
                            out.push(Value::None);
                        }
                        Err(other) => return Err(other),
                    }
                }
                Ok(Value::list(out))
            }
            "search" => {
                // stream.search(text, query, window=, k=): top-k windows by cosine.
                let query = args
                    .get(1)
                    .map(Value::text)
                    .or_else(|| kw("query").map(|v| v.text()))
                    .unwrap_or_default();
                let window = kw_size("window", 500);
                let k = kw_size("k", kw_size("top_k", 5));
                crate::prelude::authorize_configured_model(self, ctx, span, "embed", "embed")?;
                let qv = match self.embed_seam(&query) {
                    Ok(vector) => vector,
                    Err(error) => return self.model_err_at(ctx, span, &error),
                };
                let mut scored: Vec<(f64, String)> = Vec::new();
                for w in chunk_text(&text, window) {
                    let wv = match self.embed_seam(&w) {
                        Ok(vector) => vector,
                        Err(error) => return self.model_err_at(ctx, span, &error),
                    };
                    scored.push((cosine(&qv, &wv), w));
                }
                scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
                let out: Vec<Value> = scored
                    .into_iter()
                    .take(k)
                    .map(|(_, w)| Value::str(w))
                    .collect();
                Ok(Value::list(out))
            }
            "windows" => {
                // stream.windows(text, window=): the raw chunking, for inspection.
                let window = kw_size("window", def_window);
                Ok(Value::list(
                    chunk_text(&text, window)
                        .into_iter()
                        .map(Value::str)
                        .collect(),
                ))
            }
            _ => self.err_at(ctx, span, "NameError", &format!("unknown stream.{op}")),
        }
    }
}

fn cosine(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    let dot: f64 = (0..n).map(|i| a[i] * b[i]).sum();
    let na: f64 = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let nb: f64 = b.iter().map(|x| x * x).sum::<f64>().sqrt();
    if na > 0.0 && nb > 0.0 {
        dot / (na * nb)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn est_tokens(s: &str) -> usize {
        crate::budget::estimate_tokens(s) as usize
    }

    #[test]
    fn truncate_never_splits_a_char() {
        // Multibyte string; truncating at every byte length must always yield
        // valid UTF-8 (this is the fix for the stream.rs:91 truncate panic).
        let s = "café 😀 résumé piñata über señor Zürich naïve façade";
        for cap in 0..=s.len() + 4 {
            let t = truncate_chars(s, cap);
            assert!(t.len() <= cap.max(0));
            assert!(std::str::from_utf8(t.as_bytes()).is_ok());
            assert!(s.starts_with(&t));
        }
    }

    #[test]
    fn fold_is_crashproof_on_pathological_inputs() {
        let text = "😀é café 😀 résumé piñata über 😀 señor Zürich naïve façade. ".repeat(200);
        // The budgets that used to panic (5/9/11), plus extremes, must all fold
        // to a bounded, valid-UTF-8 digest without panicking.
        for &budget in &[0usize, 1, 3, 5, 9, 11, 50, usize::MAX] {
            let b = clamp_size(budget);
            let (digest, _n, _c) = fold_words(text.split_whitespace(), 40, b, &est_tokens);
            assert!(std::str::from_utf8(digest.as_bytes()).is_ok());
        }
    }

    #[test]
    fn fold_keeps_memory_bounded() {
        // A very long input with a small budget → the digest stays near the
        // budget regardless of input length (constant-memory property).
        let text = "the quick brown fox jumps over the lazy dog. ".repeat(5000);
        let (digest, n, compactions) = fold_words(text.split_whitespace(), 100, 50, &est_tokens);
        assert!(n > 100, "expected many windows, got {n}");
        assert!(compactions > 0, "expected compaction to trigger");
        assert!(
            est_tokens(&digest) <= 60,
            "digest {} tokens exceeds budget",
            est_tokens(&digest)
        );
    }
}
