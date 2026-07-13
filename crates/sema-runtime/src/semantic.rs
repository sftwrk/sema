//! Semantic operations + processing pipeline (LANGUAGE §5.30). The `~` sigil
//! and the `semantic` namespace lower to `semantic_op`, which runs the native
//! pipeline: pre-processors transform the query → deterministic mock inference
//! → post-processors transform/validate the output → bounded self-repair on a
//! failed validation. This is the SymbolicAI primitive surface made first-party;
//! the deterministic engine (explicit `[engine] deterministic` opt-in) stands in, so
//! the *mechanics* (dispatch, hooks, validation-repair) are real and testable.

use sema_core::span::Span;

use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{Ctx, Interp, SemPipeline};
use crate::util;
use crate::value::*;

/// Maximum self-repair rounds when a post-processor rejects the output.
const MAX_REPAIR: usize = 3;
const SEMANTIC_VALUE_LIMITS: ValueRenderLimits = ValueRenderLimits {
    bytes: 1024 * 1024,
    depth: 128,
    nodes: 100_000,
};

impl Interp {
    /// Run a semantic operation through the active pipeline. `op` names the
    /// primitive (select/filter/rank/...); `subject` is the data; `query` is
    /// the natural-language instruction; `args` are extra operands.
    pub fn semantic_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        subject: Value,
        query: Value,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        // 1. Pre-processors transform the query (e.g. transcribe audio → text).
        let mut query = query;
        let pres: Vec<Value> = self.pipelines.iter().flat_map(|p| p.pre.clone()).collect();
        for pre in pres {
            query = self.call_value(ctx, &pre, vec![query.clone()], Vec::new(), span)?;
        }
        let query_str = match semantic_flat(&query) {
            Ok(text) => text,
            Err(error) => {
                return self.err_at(
                    ctx,
                    span,
                    "SemanticInputError",
                    &format!("semantic query is not representable: {error}"),
                )
            }
        };

        // 1b. Coercion protocol: values whose type opts in via `sem_text` are
        //     represented by that text; everything else (numbers, plain
        //     collections) passes through unchanged (§5.30).
        let mut subject = self.maybe_coerce(ctx, subject)?;
        let mut args = args;
        for a in args.iter_mut() {
            *a = self.maybe_coerce(ctx, a.clone())?;
        }
        if let Err(error) = semantic_flat(&subject) {
            return self.err_at(
                ctx,
                span,
                "SemanticInputError",
                &format!("semantic subject is not representable: {error}"),
            );
        }
        for arg in &args {
            if let Err(error) = semantic_flat(arg) {
                return self.err_at(
                    ctx,
                    span,
                    "SemanticInputError",
                    &format!("semantic argument is not representable: {error}"),
                );
            }
        }
        let _ = &mut subject;
        let logic_truth = match op {
            "logic_and" | "logic_or" | "logic_xor" => Some((
                self.checked_truth(ctx, span, &subject)?,
                match args.first() {
                    Some(value) => self.checked_truth(ctx, span, value)?,
                    None => false,
                },
            )),
            "logic_not" => Some((self.checked_truth(ctx, span, &subject)?, false)),
            _ => None,
        };

        // 2. Inference (real embed seam for similar/cluster/dedup, else the
        //    deterministic lexical engine) + post-processing + validation, with a
        //    bounded repair loop feeding the rejection reason back in.
        let posts: Vec<Value> = self.pipelines.iter().flat_map(|p| p.post.clone()).collect();
        let mut round = 0usize;
        let mut feedback = String::new();
        loop {
            let seed_query = if feedback.is_empty() {
                query_str.clone()
            } else {
                format!("{query_str} [repair: {feedback}]")
            };
            let mut out =
                self.infer_semantic(ctx, op, &subject, &seed_query, &args, logic_truth)?;

            // Post-processors transform the output; a returned Error means the
            // output was rejected (grammar/contract/validator) → repair.
            let mut rejected: Option<String> = None;
            for post in &posts {
                let r = self.call_value(ctx, post, vec![out.clone()], Vec::new(), span)?;
                match &r {
                    Value::Error(e) => {
                        rejected = Some(e.message.clone());
                        break;
                    }
                    // A post may unwrap an `Ok(v)`; carry the inner value.
                    Value::Enum(en) if en.enum_name == "Result" && en.variant == "Ok" => {
                        out = en.payload.first().cloned().unwrap_or(Value::None);
                    }
                    Value::Enum(en) if en.enum_name == "Result" && en.variant == "Err" => {
                        rejected = Some(en.payload.first().map(Value::text).unwrap_or_default());
                        break;
                    }
                    _ => out = r,
                }
            }

            self.journal
                .record_semantic_op(op, &query_str, round, rejected.is_some());

            match rejected {
                None => return Ok(out),
                Some(reason) => {
                    round += 1;
                    if round > MAX_REPAIR {
                        return Err(Flow::Error(RtError::new(
                            "RepairExhausted",
                            format!("semantic {op}() output rejected after {MAX_REPAIR} repair rounds: {reason}"),
                        )));
                    }
                    feedback = reason;
                }
            }
        }
    }

    /// Single-linkage clustering over pairwise cosine of the real embeddings —
    /// an `@provides("embed")` provider or a configured model, else the built-in
    /// grounded embedder, the same seam `~=` uses (identical text → 1.0). Returns
    /// groups of original indices in first-seen order (members in original
    /// order), deterministic given the embedder (design ⑧).
    fn cluster_items(
        &mut self,
        ctx: &Ctx,
        items: &[Value],
        threshold: f64,
    ) -> ExecResult<Vec<Vec<usize>>> {
        let n = items.len();
        let mut embs: Vec<Vec<f64>> = Vec::with_capacity(n);
        for it in items {
            embs.push(self.sem_embedding(ctx, it)?);
        }
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(parent: &mut [usize], mut x: usize) -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]]; // path compression
                x = parent[x];
            }
            x
        }
        for i in 0..n {
            for j in (i + 1)..n {
                if cosine(&embs[i], &embs[j]) >= threshold {
                    let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                    if ri != rj {
                        parent[ri] = rj;
                    }
                }
            }
        }
        let mut order: Vec<usize> = Vec::new();
        let mut groups: std::collections::BTreeMap<usize, Vec<usize>> =
            std::collections::BTreeMap::new();
        for i in 0..n {
            let r = find(&mut parent, i);
            groups.entry(r).or_default().push(i);
            if !order.contains(&r) {
                order.push(r);
            }
        }
        Ok(order.into_iter().map(|r| groups[&r].clone()).collect())
    }

    /// Inference for a semantic primitive. Embedding-backed ops (`similar`,
    /// `cluster`, `dedup`) resolve through the real embed seam (provider /
    /// configured model / built-in grounded embedder); the rest are deterministic
    /// lexical heuristics (stable, journaled, meaning-shaped). Never fabricated.
    fn infer_semantic(
        &mut self,
        ctx: &Ctx,
        op: &str,
        subject: &Value,
        query: &str,
        args: &[Value],
        logic_truth: Option<(bool, bool)>,
    ) -> ExecResult<Value> {
        let items = as_items(subject);
        let ql = query.to_lowercase();
        Ok(match op {
            "select" => {
                if items.is_empty() {
                    return Ok(Value::None);
                }
                let idx = select_index(&items, &ql);
                items.get(idx).cloned().unwrap_or(Value::None)
            }
            "filter" => {
                // Keep elements whose stable affinity with the query is high.
                let kept: Vec<Value> = items
                    .into_iter()
                    .filter(|it| affinity(it, &ql) >= 0.5)
                    .collect();
                Value::list(kept)
            }
            "rank" => {
                let mut scored: Vec<(f64, Value)> = items
                    .into_iter()
                    .map(|it| (affinity(&it, &ql), it))
                    .collect();
                scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
                Value::list(scored.into_iter().map(|(_, v)| v).collect())
            }
            "map" => {
                let out: Vec<Value> = items
                    .into_iter()
                    .map(|it| Value::str(format!("{query}: {}", short(&it))))
                    .collect();
                Value::list(out)
            }
            "unique" => {
                let mut out: Vec<Value> = Vec::new();
                for it in items {
                    if !out.iter().any(|x| x.eq_val(&it)) {
                        out.push(it);
                    }
                }
                Value::list(out)
            }
            // Group items by similarity (single-linkage over `~=`); returns a list
            // of groups, first-seen order preserved (§5.30, design ⑧).
            "cluster" => {
                let threshold = args.first().and_then(|v| v.as_f64()).unwrap_or(0.9);
                let groups = self.cluster_items(ctx, &items, threshold)?;
                Value::list(
                    groups
                        .into_iter()
                        .map(|g| Value::list(g.into_iter().map(|i| items[i].clone()).collect()))
                        .collect(),
                )
            }
            // Semantic de-duplication: one representative (the first member) per
            // similarity group. `unique` is exact-match; `dedup` is near-match.
            "dedup" => {
                let threshold = args.first().and_then(|v| v.as_f64()).unwrap_or(0.9);
                let groups = self.cluster_items(ctx, &items, threshold)?;
                Value::list(groups.into_iter().map(|g| items[g[0]].clone()).collect())
            }
            "classify" | "choose" => {
                // Pick from the provided option set by stable affinity.
                let opts = args.first().map(as_items).unwrap_or_default();
                if opts.is_empty() {
                    return Ok(Value::str(query.to_string()));
                }
                let idx = (util::fnv1a(format!("{query}|{}", flat(subject)).as_bytes()) as usize)
                    % opts.len();
                opts.get(idx).cloned().unwrap_or(Value::None)
            }
            "summarize" => Value::str(format!(
                "summary({}): {}",
                ql.chars().take(40).collect::<String>(),
                short(subject)
            )),
            "translate" => {
                let to = args.first().map(Value::text).unwrap_or_else(|| "en".into());
                Value::str(format!("[{to}] {}", flat(subject)))
            }
            "extract" => Value::str(format!(
                "extracted<{}>: {}",
                ql.chars().take(40).collect::<String>(),
                short(subject)
            )),
            "correct" => subject.clone(),
            "combine" => {
                let other = args.first().map(Value::text).unwrap_or_default();
                Value::str(format!("{} {}", flat(subject), other).trim().to_string())
            }
            "compare_lt" | "compare_gt" | "compare_le" | "compare_ge" | "compare_ne" => {
                let other = args.first().cloned().unwrap_or(Value::None);
                let (a, b) = (flat(subject), flat(&other));
                let (lt, eq) = match (subject.as_f64(), other.as_f64()) {
                    (Some(x), Some(y)) => (x < y, x == y),
                    _ => (a < b, a == b),
                };
                Value::Bool(match op {
                    "compare_lt" => lt,
                    "compare_gt" => !lt && !eq,
                    "compare_le" => lt || eq,
                    "compare_ge" => !lt || eq,
                    _ => !eq, // compare_ne
                })
            }
            "remove" => {
                let other = args.first().map(flat).unwrap_or_default();
                Value::str(
                    flat(subject)
                        .replace(&other, "")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                )
            }
            "member" => {
                // Is `subject` semantically a member of the collection `args[0]`?
                let coll = args.first().map(as_items).unwrap_or_default();
                let target = flat(subject).to_lowercase();
                let hit = coll.iter().any(|it| affinity(it, &target) >= 0.55);
                Value::Bool(hit)
            }
            "logic_and" | "logic_or" | "logic_xor" => {
                // Semantic (LLM-judged) logic — deterministic proxy over truthiness.
                let (a, b) = logic_truth.expect("semantic logic truth values were precomputed");
                Value::Bool(match op {
                    "logic_and" => a && b,
                    "logic_or" => a || b,
                    _ => a ^ b,
                })
            }
            "logic_not" => Value::Bool(
                !logic_truth
                    .expect("semantic logic truth values were precomputed")
                    .0,
            ),
            "query" => Value::str(format!(
                "answer({}): {}",
                ql.chars().take(40).collect::<String>(),
                short(subject)
            )),
            "similar" => {
                let other = args.first().cloned().unwrap_or(Value::None);
                Value::Sim(self.semantic_similarity(ctx, subject, &other)?)
            }
            _ => Value::str(format!("{op}({query})")),
        })
    }
}

/// Attach a pipeline for the dynamic extent of a `with pipeline(...)` block.
impl Interp {
    pub fn push_pipeline(&mut self, p: SemPipeline) {
        self.pipelines.push(p);
    }
    pub fn pop_pipeline(&mut self) {
        self.pipelines.pop();
    }

    // ---- semantic coercion protocol (§5.30) --------------------------
    //
    // Types decide how they represent themselves for semantic operations by
    // implementing `sem_text(self) -> str` and/or `embed(self) -> Embedding`.
    // Text-shaped ops (`~+`, `~-`, filter, ...) use `sem_text`; similarity/
    // comparison (`~=`) uses `embed`. Absent an impl, the runtime falls back to
    // canonical flattening (§3.2) / the default embedder.

    /// Coerce a value to its opted-in semantic text form (a Struct defining
    /// `sem_text`); all other values pass through unchanged so numeric and
    /// collection operands keep their shape.
    fn maybe_coerce(&mut self, ctx: &Ctx, v: Value) -> ExecResult<Value> {
        if let Value::Struct(s) = &v {
            if self
                .methods
                .get(&s.ty)
                .map_or(false, |m| m.contains_key("sem_text"))
            {
                return Ok(Value::str(self.sem_text(ctx, &v)?));
            }
        }
        Ok(v)
    }

    /// The textual representation of a value for semantic text ops.
    pub(crate) fn sem_text(&mut self, ctx: &Ctx, v: &Value) -> ExecResult<String> {
        if let Value::Struct(s) = v {
            if self
                .methods
                .get(&s.ty)
                .map_or(false, |m| m.contains_key("sem_text"))
            {
                let out = self.call_struct_method(ctx, v.clone(), "sem_text")?;
                return Ok(out.text());
            }
        }
        semantic_flat(v).map_err(|error| {
            Flow::Error(RtError::new(
                "SemanticInputError",
                format!("semantic value is not representable: {error}"),
            ))
        })
    }

    /// The vector representation of a value for semantic similarity/ordering —
    /// a type's `embed` if it defines one (e.g. an Image embedding a picture
    /// through a vision model), else the default embedder over `sem_text`.
    pub(crate) fn sem_embedding(&mut self, ctx: &Ctx, v: &Value) -> ExecResult<Vec<f64>> {
        if let Value::Embedding(e) = v {
            return Ok((**e).clone());
        }
        if let Value::Struct(s) = v {
            if self
                .methods
                .get(&s.ty)
                .map_or(false, |m| m.contains_key("embed"))
            {
                let out = self.call_struct_method(ctx, v.clone(), "embed")?;
                return Ok(embed_to_vec(&out));
            }
        }
        let text = self.sem_text(ctx, v)?;
        crate::prelude::authorize_configured_model(self, ctx, Span::dummy(), "embed", "embed")?;
        match self.embed_seam(&text) {
            Ok(embedding) => Ok(embedding),
            Err(error) => self.model_err_at(ctx, Span::dummy(), &error),
        }
    }

    /// Coercion-aware semantic similarity: cosine of the two embeddings. This is
    /// what `~=` computes, so `img1 ~= img2` is a real vector comparison once
    /// `Image` defines `embed` (§5.30).
    pub(crate) fn semantic_similarity(
        &mut self,
        ctx: &Ctx,
        a: &Value,
        b: &Value,
    ) -> ExecResult<f64> {
        let (ea, eb) = (self.sem_embedding(ctx, a)?, self.sem_embedding(ctx, b)?);
        let score = cosine(&ea, &eb);
        self.journal.record(
            "semantic.op",
            &[
                ("op", "similar".to_string()),
                ("score", format!("{score:.3}")),
            ],
        );
        Ok(score)
    }

    /// Call a zero-arg instance method — used by the coercion protocol. The
    /// caller guarantees the method exists.
    fn call_struct_method(&mut self, _ctx: &Ctx, recv: Value, method: &str) -> ExecResult<Value> {
        let Value::Struct(s) = &recv else {
            return Ok(recv);
        };
        let (def, module) = self
            .methods
            .get(&s.ty)
            .and_then(|m| m.get(method))
            .cloned()
            .unwrap();
        self.call_instance(recv.clone(), def, module, Vec::new(), Vec::new())
    }
}

fn embed_to_vec(v: &Value) -> Vec<f64> {
    match v {
        Value::Embedding(e) => (**e).clone(),
        Value::List(items) => items.borrow().iter().filter_map(|x| x.as_f64()).collect(),
        _ => Vec::new(),
    }
}

fn cosine(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    let dot: f64 = (0..n).map(|i| a[i] * b[i]).sum();
    let na: f64 = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let nb: f64 = b.iter().map(|x| x * x).sum::<f64>().sqrt();
    if na > 0.0 && nb > 0.0 {
        (dot / (na * nb)).clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

// --- helpers ---------------------------------------------------------------

fn as_items(v: &Value) -> Vec<Value> {
    match v {
        Value::List(l) => l.borrow().clone(),
        Value::Tuple(t) => t.to_vec(),
        Value::Dict(d) => d.borrow().values().cloned().collect(),
        Value::Str(s) => s.split_whitespace().map(Value::str).collect(),
        other => vec![other.clone()],
    }
}

fn flat(v: &Value) -> String {
    semantic_flat(v).expect("semantic inputs are validated before inference")
}

fn semantic_flat(v: &Value) -> Result<String, ValueRenderError> {
    let mut s = String::new();
    v.try_flat_text_with_limits(&mut s, SEMANTIC_VALUE_LIMITS)?;
    Ok(s.trim().to_string())
}

fn short(v: &Value) -> String {
    let f = flat(v);
    f.chars().take(80).collect()
}

/// Stable [0,1] deterministic lexical affinity between an element and a query
/// (token overlap + hash jitter) — a grounded heuristic, not a fabricated band.
fn affinity(item: &Value, query: &str) -> f64 {
    let jac = util::jaccard(&flat(item), query);
    let jitter = util::hash_unit(&format!("{}|{query}", flat(item)));
    (0.35 * jac + 0.65 * jitter).clamp(0.0, 1.0)
}

/// Deterministic "select the best element for this query" heuristic. Honors the
/// common superlatives numerically; otherwise stable affinity.
fn select_index(items: &[Value], ql: &str) -> usize {
    let wants_max = [
        "largest", "biggest", "highest", "most", "oldest", "max", "top", "greatest",
    ]
    .iter()
    .any(|w| ql.contains(w));
    let wants_min = [
        "smallest", "lowest", "least", "youngest", "min", "cheapest", "shortest",
    ]
    .iter()
    .any(|w| ql.contains(w));
    if wants_max || wants_min {
        let mut best = 0usize;
        let mut best_key = numeric_key(&items[0]);
        for (i, it) in items.iter().enumerate() {
            let k = numeric_key(it);
            if (wants_max && k > best_key) || (wants_min && k < best_key) {
                best = i;
                best_key = k;
            }
        }
        return best;
    }
    // Otherwise pick the element with the highest affinity to the query.
    let mut best = 0usize;
    let mut best_a = -1.0;
    for (i, it) in items.iter().enumerate() {
        let a = affinity(it, ql);
        if a > best_a {
            best = i;
            best_a = a;
        }
    }
    best
}

/// A numeric magnitude for an element: its own number, else a struct's first
/// numeric field, else text length — enough for deterministic superlatives.
fn numeric_key(v: &Value) -> f64 {
    if let Some(n) = v.as_f64() {
        return n;
    }
    if let Value::Struct(s) = v {
        for (_, fv) in s.fields.borrow().iter() {
            if let Some(n) = fv.as_f64() {
                return n;
            }
        }
    }
    flat(v).len() as f64
}
