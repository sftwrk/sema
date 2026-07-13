//! Deterministic, seeded, bounded fuzz gate for the sema-runtime structured
//! decoders (production-readiness §W7 "sanitizer/fuzz/panic failures"):
//! JSON (`parse_json_with_limits` / `encode_json`), the YAML config subset
//! (reached through its public surface — the `yaml.decode` stdlib call inside
//! a loaded project `Session`), and `sema.toml` config parsing (reached
//! through `Session::load` on temp projects, the same path the CLI takes).
//!
//! This is NOT cargo-fuzz: it is a plain integration test running a fixed,
//! reproducible corpus in normal CI time. Lanes:
//!
//!   1. random + mutated JSON documents at high volume under tightened
//!      `JsonLimits` (so every limit branch is exercised cheaply), plus an
//!      encode→parse→encode fixpoint check on everything that parses;
//!   2. a small fixed boundary set at the published DEFAULT limits
//!      (8 MiB docs / depth 128 / 100k members / 1 MiB strings) — kept tiny
//!      because near-limit documents dominate memory/time;
//!   3. random YAML config documents through one `Session`, with a fixed
//!      rejection set proving anchors/aliases/tags/merge-keys/tabs/multi-doc
//!      error loudly (never a silent partial parse);
//!   4. mutated + structured `sema.toml` documents against the config
//!      ceilings (256 KiB file / 1024 entries / depth 8 / 64 KiB strings).
//!
//! Invariants per input: the decoder NEVER unwinds (a caught panic fails the
//! gate), always returns Ok or a typed error, and error messages are
//! non-empty and bounded. Any panic found is minimized by bisection.
//!
//! Determinism: all randomness flows from [`BASE_SEED`] through SplitMix64;
//! each lane derives its stream as `BASE_SEED ^ LANE_TAG`.

use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::Instant;

use sema_runtime::{encode_json, parse_json_with_limits, JsonLimits, Session};

/// Root seed, documented for reproducibility: "SEMA" (0x53454D41) + runtime
/// gate revision tag.
const BASE_SEED: u64 = 0x53454D41_00020001;

const LANE_JSON_GEN: u64 = 0x11;
const LANE_JSON_MUT: u64 = 0x12;
const LANE_YAML: u64 = 0x13;
const LANE_TOML: u64 = 0x14;

/// Case volumes, tuned to keep this binary comfortably inside the ~4 min
/// gate budget in a dev-profile run (the randomized majority is tiny; the
/// near-limit boundary documents are a small fixed set).
const JSON_GEN_CASES: usize = 30_000;
const JSON_MUT_CASES: usize = 12_000;
const YAML_CASES: usize = 4_000;
const TOML_CASES: usize = 400;

/// Published default JSON limits (mirrors `sema_runtime::json::DEFAULT_LIMITS`).
const JSON_BYTES_CEILING: usize = 8 * 1024 * 1024;
const JSON_DEPTH_CEILING: usize = 128;
const JSON_MEMBERS_CEILING: usize = 100_000;
const JSON_STRING_CEILING: usize = 1024 * 1024;

/// Tightened limits for the high-volume lane: same code paths, cheap inputs.
const TIGHT: JsonLimits = JsonLimits {
    bytes: 64 * 1024,
    depth: 16,
    members: 512,
    string_bytes: 1024,
};

/// Published `sema.toml` ceilings (mirrors `config.rs`, pinned by
/// `config_confinement.rs`): 256 KiB file, 1024 entries, nesting 8,
/// 64 KiB strings.
const TOML_FILE_CEILING: usize = 256 * 1024;
const TOML_ENTRY_CEILING: usize = 1024;
const TOML_STRING_CEILING: usize = 64 * 1024;

/// Bound on any decoder error message (unbounded errors would let
/// adversarial input amplify into logs/journals).
const MAX_ERROR_BYTES: usize = 16 * 1024;

// ---------------------------------------------------------------------------
// Deterministic RNG (SplitMix64) — std-only, no dev-dependencies.
// ---------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.below(hi.saturating_sub(lo).max(1))
    }

    fn chance(&mut self, num: u64, den: u64) -> bool {
        self.next_u64() % den < num
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

// ---------------------------------------------------------------------------
// Shared invariant bookkeeping + bisection minimizer.
// ---------------------------------------------------------------------------

#[derive(Default)]
struct LaneStats {
    cases: usize,
    ok: usize,
    typed_errors: usize,
    round_trips: usize,
    max_error_bytes: usize,
    failures: Vec<String>,
}

impl LaneStats {
    /// Assert the shared invariants on one decode outcome. `run` returns
    /// `Ok(())` for accepted input and `Err(message)` for a typed rejection;
    /// an unwind is a gate failure, minimized via `minimize` when provided.
    fn check<R, M>(&mut self, label: &str, input: &str, run: R, minimize: Option<&M>)
    where
        R: FnOnce() -> Result<(), String>,
        M: Fn(&str) -> bool,
    {
        self.cases += 1;
        match panic::catch_unwind(AssertUnwindSafe(run)) {
            Ok(Ok(())) => self.ok += 1,
            Ok(Err(message)) => {
                self.typed_errors += 1;
                self.max_error_bytes = self.max_error_bytes.max(message.len());
                if message.is_empty() {
                    self.failures.push(format!(
                        "{label}: EMPTY error message for {:?}",
                        excerpt(input)
                    ));
                } else if message.len() > MAX_ERROR_BYTES {
                    self.failures.push(format!(
                        "{label}: error message of {} bytes exceeds the {MAX_ERROR_BYTES}-byte bound for {:?}",
                        message.len(),
                        excerpt(input)
                    ));
                }
            }
            Err(payload) => {
                let reproducer = match minimize {
                    Some(predicate) => minimize_panic(input, predicate),
                    None => input.to_string(),
                };
                self.failures.push(format!(
                    "{label}: PANIC `{}` — minimized reproducer ({} bytes): {:?}",
                    panic_text(payload),
                    reproducer.len(),
                    reproducer
                ));
            }
        }
    }

    fn finish(self, lane: &str, started: Instant) -> (usize, usize, Vec<String>) {
        println!(
            "fuzz_gate/{lane}: cases={} ok={} typed_errors={} round_trips={} max_error_bytes={} elapsed={:.2?} seed={BASE_SEED:#x}",
            self.cases,
            self.ok,
            self.typed_errors,
            self.round_trips,
            self.max_error_bytes,
            started.elapsed()
        );
        (self.cases, self.round_trips, self.failures)
    }
}

fn panic_text(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

fn excerpt(src: &str) -> String {
    if src.len() <= 160 {
        src.to_string()
    } else {
        let mut end = 160;
        while !src.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…[{} bytes total]", &src[..end], src.len())
    }
}

/// Bisection minimizer: delete chunks (halving chunk size) while the panic
/// predicate holds. Deterministic and bounded.
fn minimize_panic(input: &str, still_panics: &dyn Fn(&str) -> bool) -> String {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let mut best: Vec<u8> = input.as_bytes().to_vec();
    let mut chunk = (best.len() / 2).max(1);
    let mut probes = 0usize;
    while chunk >= 1 && probes < 2_000 {
        let mut offset = 0usize;
        let mut shrunk = false;
        while offset < best.len() && probes < 2_000 {
            let end = (offset + chunk).min(best.len());
            let mut candidate = Vec::with_capacity(best.len());
            candidate.extend_from_slice(&best[..offset]);
            candidate.extend_from_slice(&best[end..]);
            let text = String::from_utf8_lossy(&candidate).into_owned();
            probes += 1;
            if still_panics(&text) {
                best = text.into_bytes();
                shrunk = true;
            } else {
                offset = end;
            }
        }
        if !shrunk {
            if chunk == 1 {
                break;
            }
            chunk /= 2;
        }
    }
    panic::set_hook(previous);
    String::from_utf8_lossy(&best).into_owned()
}

fn assert_no_failures(lane: &str, failures: Vec<String>) {
    assert!(
        failures.is_empty(),
        "fuzz_gate/{lane}: {} invariant failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

// ---------------------------------------------------------------------------
// JSON generator + mutation engine.
// ---------------------------------------------------------------------------

fn gen_json_value(rng: &mut Rng, depth: usize, out: &mut String) {
    if depth == 0 || rng.chance(2, 5) {
        match rng.below(8) {
            0 => out.push_str(&format!("{}", rng.next_u64() as i64 % 1_000_000)),
            1 => out.push_str(*rng.pick(&["true", "false", "null"])),
            2 => out.push_str(&format!(
                "{}.{}e{}{}",
                rng.below(1000),
                rng.below(10_000),
                if rng.chance(1, 2) { "-" } else { "+" },
                rng.below(340)
            )),
            3 => {
                // Occasionally malformed numbers to drive the error paths.
                out.push_str(*rng.pick(&[
                    "01", "1.", ".5", "+1", "0x10", "NaN", "Infinity", "-", "1e", "--1", "1e999",
                ]));
            }
            4 => gen_json_string(rng, out),
            5 => out.push_str(&format!("-{}", rng.below(1_000_000_000))),
            6 => out.push_str(&format!("{}", rng.below(10))),
            _ => {
                // Digit storms near the exact-integer envelope.
                out.push('1');
                for _ in 0..rng.range(1, 40) {
                    out.push((b'0' + rng.below(10) as u8) as char);
                }
            }
        }
        return;
    }
    match rng.below(2) {
        0 => {
            out.push('[');
            let items = rng.below(5);
            for i in 0..items {
                if i > 0 {
                    out.push(',');
                }
                if rng.chance(1, 6) {
                    out.push(' ');
                }
                gen_json_value(rng, depth - 1, out);
            }
            out.push(']');
        }
        _ => {
            out.push('{');
            let members = rng.below(4);
            for i in 0..members {
                if i > 0 {
                    out.push(',');
                }
                if rng.chance(1, 10) {
                    // Reserved namespace probes: malformed `$sema.*` envelopes
                    // must fail typed, never become user dictionaries.
                    out.push_str(*rng.pick(&[
                        "\"$sema.codec\":1",
                        "\"$sema.codec\":99",
                        "\"$sema.type\":\"integer\"",
                        "\"$sema.value\":\"12\"",
                        "\"$sema.unknown\":true",
                    ]));
                } else {
                    gen_json_string(rng, out);
                    out.push(':');
                    gen_json_value(rng, depth - 1, out);
                }
            }
            out.push('}');
        }
    }
}

fn gen_json_string(rng: &mut Rng, out: &mut String) {
    out.push('"');
    for _ in 0..rng.below(14) {
        match rng.below(12) {
            0 => out.push_str("\\n"),
            1 => out.push_str("\\t"),
            2 => out.push_str("\\\\"),
            3 => out.push_str("\\\""),
            4 => out.push_str("\\u0041"),
            5 => out.push_str("\\ud83d\\ude00"),
            // Broken escapes: lone/inverted surrogates, bad digits, bare '\'.
            6 => out.push_str(*rng.pick(&["\\ud800", "\\udc00x", "\\u12g4", "\\q", "\\u00"])),
            7 => out.push('\u{00e9}'),
            8 => out.push('\u{1F9E0}'),
            _ => out.push((b'a' + rng.below(26) as u8) as char),
        }
    }
    out.push('"');
}

/// Whole-document generator: a value plus occasional whitespace, trailing
/// garbage, or truncation damage.
fn gen_json_doc(rng: &mut Rng) -> String {
    let mut doc = String::new();
    if rng.chance(1, 8) {
        doc.push_str("  \t\n ");
    }
    let depth = rng.range(0, 12);
    gen_json_value(rng, depth, &mut doc);
    match rng.below(10) {
        0 => doc.push_str(" \n\t"),
        1 => doc.push_str("garbage"),
        2 => doc.push(','),
        3 => {
            let keep = rng.below(doc.len().max(1));
            let mut end = keep.min(doc.len());
            while end > 0 && !doc.is_char_boundary(end) {
                end -= 1;
            }
            doc.truncate(end);
        }
        _ => {}
    }
    doc
}

/// Byte-level mutation (bounded), shared by the JSON/YAML/TOML mutation lanes.
fn mutate_bytes(rng: &mut Rng, base: &[u8], cap: usize) -> String {
    let mut bytes = base.to_vec();
    for _ in 0..rng.range(1, 8) {
        if bytes.is_empty() {
            bytes.push(b'x');
        }
        match rng.below(7) {
            0 => {
                let pos = rng.below(bytes.len());
                bytes[pos] ^= 1 << rng.below(8);
            }
            1 => {
                let pos = rng.below(bytes.len());
                bytes[pos] = rng.next_u64() as u8;
            }
            2 => {
                let start = rng.below(bytes.len());
                let end = (start + rng.range(1, 32)).min(bytes.len());
                bytes.drain(start..end);
            }
            3 => {
                let start = rng.below(bytes.len());
                let end = (start + rng.range(1, 128)).min(bytes.len());
                if bytes.len() + (end - start) <= cap {
                    let slice = bytes[start..end].to_vec();
                    let at = rng.below(bytes.len());
                    bytes.splice(at..at, slice);
                }
            }
            4 => {
                let at = rng.below(bytes.len());
                let n = rng.range(1, 8);
                let noise: Vec<u8> = (0..n).map(|_| rng.next_u64() as u8).collect();
                bytes.splice(at..at, noise);
            }
            5 => {
                let keep = rng.below(bytes.len());
                bytes.truncate(keep);
            }
            _ => {
                let targets: Vec<usize> = bytes
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| matches!(**b, b'{' | b'}' | b'[' | b']' | b'"' | b':' | b','))
                    .map(|(i, _)| i)
                    .collect();
                if !targets.is_empty() {
                    let pos = targets[rng.below(targets.len())];
                    bytes[pos] = *rng.pick(&[b' ', b'\\', b'0', 0xF0, b'"']);
                }
            }
        }
    }
    bytes.truncate(cap);
    String::from_utf8_lossy(&bytes).into_owned()
}

fn json_panic_predicate(input: &str) -> bool {
    panic::catch_unwind(AssertUnwindSafe(|| {
        let _ = parse_json_with_limits(input, TIGHT);
        let _ = sema_runtime::parse_json(input);
    }))
    .is_err()
}

// ---------------------------------------------------------------------------
// JSON lanes.
// ---------------------------------------------------------------------------

#[test]
fn json_fuzz_generated_documents_never_panic() {
    let started = Instant::now();
    let mut rng = Rng::new(BASE_SEED ^ LANE_JSON_GEN);
    let mut stats = LaneStats::default();
    let minimize = json_panic_predicate;

    for case in 0..JSON_GEN_CASES {
        let doc = gen_json_doc(&mut rng);
        // Alternate limit profiles: tight limits exercise every ceiling
        // branch at volume; defaults exercise the production profile.
        let limits = if case % 2 == 0 {
            TIGHT
        } else {
            JsonLimits {
                bytes: JSON_BYTES_CEILING,
                depth: JSON_DEPTH_CEILING,
                members: JSON_MEMBERS_CEILING,
                string_bytes: JSON_STRING_CEILING,
            }
        };
        let mut parsed = None;
        stats.check(
            &format!("json-gen#{case}"),
            &doc,
            || match parse_json_with_limits(&doc, limits) {
                Ok(value) => {
                    parsed = Some(value);
                    Ok(())
                }
                Err(error) => Err(error),
            },
            Some(&minimize),
        );
        // Encode→parse→encode fixpoint: everything the parser accepts must
        // encode, re-parse, and re-encode to the identical document.
        if let Some(value) = parsed {
            match encode_json(&value) {
                Ok(first) => match parse_json_with_limits(&first, limits) {
                    Ok(again) => match encode_json(&again) {
                        Ok(second) if second == first => stats.round_trips += 1,
                        Ok(second) => stats.failures.push(format!(
                            "json-gen#{case}: encode fixpoint diverged:\n  first:  {}\n  second: {}",
                            excerpt(&first),
                            excerpt(&second)
                        )),
                        Err(error) => stats.failures.push(format!(
                            "json-gen#{case}: re-encode failed: {error} for {}",
                            excerpt(&first)
                        )),
                    },
                    Err(error) => stats.failures.push(format!(
                        "json-gen#{case}: encoder emitted unparseable JSON: {error} for {}",
                        excerpt(&first)
                    )),
                },
                Err(error) => stats.failures.push(format!(
                    "json-gen#{case}: parsed value failed to encode: {error} for input {}",
                    excerpt(&doc)
                )),
            }
        }
    }

    let (_cases, round_trips, failures) = stats.finish("json-gen", started);
    assert!(
        round_trips >= JSON_GEN_CASES / 10,
        "JSON round-trip coverage collapsed: {round_trips} fixpoints"
    );
    assert_no_failures("json-gen", failures);
}

#[test]
fn json_fuzz_mutated_documents_never_panic() {
    let started = Instant::now();
    let mut rng = Rng::new(BASE_SEED ^ LANE_JSON_MUT);
    let mut stats = LaneStats::default();
    let minimize = json_panic_predicate;

    // Seed pool: structured documents worth damaging (envelopes included).
    let seeds: Vec<String> = vec![
        r#"{"a":[1,2,3],"b":{"c":"text","d":[true,false,null]},"e":1.5e10}"#.into(),
        r#"{"$sema.codec":1,"$sema.type":"integer","$sema.value":"123456789012345678901234567890"}"#.into(),
        r#"{"$sema.codec":1,"$sema.type":"rational","$sema.value":{"num":"1","den":"3"}}"#.into(),
        r#"{"$sema.codec":1,"$sema.type":"float","$sema.value":"nan"}"#.into(),
        r#"[{"k":"\u0041\ud83d\ude00","v":-0.5},[],{},"\n\t\\"]"#.into(),
        format!(r#"{{"long":"{}"}}"#, "x".repeat(900)),
    ];

    for case in 0..JSON_MUT_CASES {
        let base = rng.pick(&seeds).clone();
        let doc = mutate_bytes(&mut rng, base.as_bytes(), 32 * 1024);
        stats.check(
            &format!("json-mut#{case}"),
            &doc,
            || parse_json_with_limits(&doc, TIGHT).map(|_| ()),
            Some(&minimize),
        );
    }

    let (_cases, _round_trips, failures) = stats.finish("json-mut", started);
    assert_no_failures("json-mut", failures);
}

#[test]
fn json_default_limit_boundaries_reject_loudly() {
    let started = Instant::now();
    let mut stats = LaneStats::default();

    // Byte ceiling: rejection happens on `src.len()` BEFORE any parsing or
    // allocation proportional to the document (whitespace padding keeps the
    // accepted case cheap too).
    let exact = format!("1{}", " ".repeat(JSON_BYTES_CEILING - 1));
    let over = format!("1{}", " ".repeat(JSON_BYTES_CEILING));
    let cases: Vec<(&str, String, Option<&str>)> = vec![
        ("bytes-exact", exact, None),
        ("bytes-over", over, Some("8388608-byte")),
        (
            "depth-exact",
            format!(
                "{}1{}",
                "[".repeat(JSON_DEPTH_CEILING),
                "]".repeat(JSON_DEPTH_CEILING)
            ),
            None,
        ),
        (
            "depth-over",
            format!(
                "{}1{}",
                "[".repeat(JSON_DEPTH_CEILING + 1),
                "]".repeat(JSON_DEPTH_CEILING + 1)
            ),
            Some("128-level"),
        ),
        (
            "members-exact",
            format!("[{}]", vec!["0"; JSON_MEMBERS_CEILING].join(",")),
            None,
        ),
        (
            "members-over",
            format!("[{}]", vec!["0"; JSON_MEMBERS_CEILING + 1].join(",")),
            Some("100000-member"),
        ),
        (
            "string-exact",
            format!("\"{}\"", "s".repeat(JSON_STRING_CEILING)),
            None,
        ),
        (
            "string-over",
            format!("\"{}\"", "s".repeat(JSON_STRING_CEILING + 1)),
            Some("1048576-byte"),
        ),
        ("nonfinite-overflow", "1e309".to_string(), Some("")),
        ("leading-zero", "01".to_string(), Some("")),
        (
            "duplicate-key",
            r#"{"k":1,"k":2}"#.to_string(),
            Some("duplicate"),
        ),
        (
            "reserved-envelope",
            r#"{"$sema.codec":1}"#.to_string(),
            Some("codec envelope"),
        ),
    ];

    for (name, doc, expect_error) in &cases {
        stats.check(
            &format!("json-boundary/{name}"),
            doc,
            || {
                let result = sema_runtime::parse_json(doc).map(|_| ());
                match (result, expect_error) {
                    (Ok(()), None) => Ok(()),
                    (Ok(()), Some(_)) =>

                        panic!("json-boundary/{name}: accepted input that must be rejected"),
                    (Err(error), Some(needle)) => {
                        assert!(
                            error.contains(needle),
                            "json-boundary/{name}: error should mention {needle:?}: {error}"
                        );
                        Err(error)
                    }
                    (Err(error), None) => {
                        panic!("json-boundary/{name}: rejected a document at the published limit: {error}")
                    }
                }
            },
            None::<&fn(&str) -> bool>,
        );
    }

    let (_cases, _round_trips, failures) = stats.finish("json-boundary", started);
    assert_no_failures("json-boundary", failures);
}

// ---------------------------------------------------------------------------
// YAML via the public stdlib surface (`yaml.decode` inside one Session).
// ---------------------------------------------------------------------------

fn temp_root(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("fuzz-gate")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).expect("create temp project");
    root
}

/// One loaded project whose exported `fuzz_yaml` wraps `yaml.decode` in an
/// expect/except so every host call returns "ok" or "err:<message>" — typed
/// rejections stay in-band and never mark the session failed.
fn yaml_session(name: &str) -> (Session, PathBuf) {
    let root = temp_root(name);
    std::fs::write(
        root.join("src/main.sema"),
        concat!(
            "def fuzz_yaml(payload: str) -> str !{}:\n",
            "    expect v = yaml.decode(payload):\n",
            "        return \"ok\"\n",
            "    except ConfigError as e:\n",
            "        return \"err:\" + e.message\n",
        ),
    )
    .expect("write yaml wrapper");
    let session = Session::load(&root).expect("load yaml wrapper project");
    (session, root)
}

fn gen_yaml_doc(rng: &mut Rng) -> String {
    let mut out = String::new();
    if rng.chance(1, 10) {
        out.push_str("---\n");
    }
    let lines = rng.range(1, 14);
    let mut indent = 0usize;
    for i in 0..lines {
        match rng.below(12) {
            0 => {
                indent = (indent + 2).min(12);
            }
            1 => {
                indent = indent.saturating_sub(2);
            }
            _ => {}
        }
        let pad = " ".repeat(indent);
        match rng.below(10) {
            0 => out.push_str(&format!("{pad}key{i}: {}\n", rng.below(1000))),
            1 => out.push_str(&format!("{pad}key{i}: \"quoted {} text\"\n", rng.below(10))),
            2 => out.push_str(&format!("{pad}- item{}\n", rng.below(100))),
            3 => out.push_str(&format!("{pad}key{i}: [1, {}, three]\n", rng.below(50))),
            4 => out.push_str(&format!("{pad}key{i}: {{a: 1, b: {}}}\n", rng.below(9))),
            5 => out.push_str(&format!(
                "{pad}key{i}: |{}\n{pad}  literal text\n",
                if rng.chance(1, 2) { "-" } else { "" }
            )),
            6 => out.push_str(&format!("{pad}key{i}: # comment only\n")),
            7 => out.push_str(&format!("{pad}key{i}:\n")),
            8 => out.push_str(&format!(
                "{pad}key{i}: {}\n",
                *rng.pick(&[
                    "true",
                    "false",
                    "null",
                    "~",
                    "3.14",
                    "-7",
                    "0x10",
                    "plain text",
                    "'single'"
                ])
            )),
            _ => {
                // Adversarial content: unsupported constructs, stray
                // punctuation, unicode, tabs (all must reject loudly or
                // parse — never hang or panic).
                out.push_str(&format!(
                    "{pad}{}\n",
                    *rng.pick(&[
                        "a: &anchor 1",
                        "b: *alias",
                        "c: !tag value",
                        "<<: merge",
                        "\tkey: tab-indent",
                        "d: [unclosed",
                        "e: {unclosed: 1",
                        "f: \"unterminated",
                        "---",
                        "…",
                        "key with spaces: значение",
                        ": bare colon",
                        "- - - nested seq",
                    ])
                ));
            }
        }
    }
    out
}

/// Drive one payload through the session wrapper, mapping the wrapper's
/// in-band protocol onto the shared invariants.
fn yaml_case(
    stats: &mut LaneStats,
    session: &mut Session,
    label: &str,
    payload: &str,
) -> Option<String> {
    stats.cases += 1;
    let result = panic::catch_unwind(AssertUnwindSafe(|| {
        session.call_str("main", "fuzz_yaml", payload)
    }));
    match result {
        Ok(Ok(reply)) if reply == "ok" => {
            stats.ok += 1;
            Some(reply)
        }
        Ok(Ok(reply)) if reply.starts_with("err:") => {
            let message = &reply[4..];
            stats.typed_errors += 1;
            stats.max_error_bytes = stats.max_error_bytes.max(message.len());
            if message.is_empty() {
                stats.failures.push(format!(
                    "{label}: EMPTY yaml error for {:?}",
                    excerpt(payload)
                ));
            } else if message.len() > MAX_ERROR_BYTES {
                stats.failures.push(format!(
                    "{label}: yaml error of {} bytes exceeds the {MAX_ERROR_BYTES}-byte bound",
                    message.len()
                ));
            }
            Some(reply)
        }
        Ok(Ok(other)) => {
            stats
                .failures
                .push(format!("{label}: unexpected wrapper reply {other:?}"));
            None
        }
        Ok(Err(error)) => {
            // Errors escaping the wrapper are NOT ConfigError-typed yaml
            // rejections — the decode surfaced the wrong error kind.
            stats.failures.push(format!(
                "{label}: non-ConfigError escaped the wrapper: {error} for {:?}",
                excerpt(payload)
            ));
            None
        }
        Err(payload_any) => {
            stats.failures.push(format!(
                "{label}: PANIC `{}` in yaml.decode for {:?}",
                panic_text(payload_any),
                excerpt(payload)
            ));
            None
        }
    }
}

#[test]
fn yaml_fuzz_via_session_never_panics() {
    let started = Instant::now();
    let mut rng = Rng::new(BASE_SEED ^ LANE_YAML);
    let (mut session, _root) = yaml_session("yaml-fuzz");
    let mut stats = LaneStats::default();

    for case in 0..YAML_CASES {
        let doc = if case % 4 == 0 {
            // Mutations of a well-formed config document.
            let seed = "server:\n  host: localhost\n  port: 8080\nfeatures:\n  - alpha\n  - beta\nlimits:\n  depth: 4\n  ratio: 0.5\n";
            mutate_bytes(&mut rng, seed.as_bytes(), 8 * 1024)
        } else {
            gen_yaml_doc(&mut rng)
        };
        yaml_case(&mut stats, &mut session, &format!("yaml#{case}"), &doc);
    }

    let (_cases, _round_trips, failures) = stats.finish("yaml", started);
    assert_no_failures("yaml", failures);
}

#[test]
fn yaml_unsupported_constructs_reject_loudly() {
    let started = Instant::now();
    let (mut session, _root) = yaml_session("yaml-reject");
    let mut stats = LaneStats::default();

    // Every unsupported YAML feature must produce a loud typed rejection
    // whose message names the construct — never a silent partial parse.
    let rejections: &[(&str, &str, &str)] = &[
        ("anchor", "a: &anchor 1\n", "anchors"),
        ("alias", "a: *alias\n", "aliases"),
        ("tag", "a: !tag 1\n", "tags"),
        ("merge-key", "a: <<inherit\n", "merge"),
        ("tab-indent", "a:\n\tb: 1\n", "tab in indentation"),
        ("multi-doc", "---\na: 1\n---\nb: 2\n", "multiple documents"),
        ("seq-anchor", "- &anchor item\n", "anchors"),
        ("seq-alias", "- *ref\n", "aliases"),
        ("flow-anchor", "a: [&x, 1]\n", "anchors"),
        ("key-anchor", "&a: 1\n", "anchors"),
        ("merge-key-pos", "<<: base\n", "merge"),
    ];
    for (name, doc, needle) in rejections {
        let label = format!("yaml-reject/{name}");
        if let Some(reply) = yaml_case(&mut stats, &mut session, &label, doc) {
            if !(reply.starts_with("err:") && reply.contains(needle)) {
                stats.failures.push(format!(
                    "{label}: expected loud rejection mentioning {needle:?}, got {reply:?}"
                ));
            }
        }
    }

    // Accepted-subset regression guards: these must parse.
    for (name, doc) in &[
        ("block-map", "a: 1\nb:\n  c: text\n"),
        ("block-seq", "- 1\n- two\n- [3, 4]\n"),
        ("block-scalar", "a: |\n  line one\n  line two\n"),
        ("flow", "a: {b: [1, 2], c: {d: e}}\n"),
        ("comments", "# top\na: 1 # inline\n"),
        ("single-doc-marker", "---\na: 1\n"),
    ] {
        let label = format!("yaml-accept/{name}");
        if let Some(reply) = yaml_case(&mut stats, &mut session, &label, doc) {
            if reply != "ok" {
                stats.failures.push(format!(
                    "{label}: documented-subset document rejected: {reply:?}"
                ));
            }
        }
    }

    // Bounded-execution probe: deeply nested flow collections on one line
    // must fail (or succeed) WITHOUT exhausting the stack. This is the
    // recursion-heavy corner of the flow parser.
    for depth in [64usize, 512, 4_096, 65_536] {
        let doc = format!("a: {}1{}\n", "[".repeat(depth), "]".repeat(depth));
        yaml_case(
            &mut stats,
            &mut session,
            &format!("yaml-deep-flow/{depth}"),
            &doc,
        );
    }

    let (_cases, _round_trips, failures) = stats.finish("yaml-reject", started);
    assert_no_failures("yaml-reject", failures);
}

// ---------------------------------------------------------------------------
// sema.toml config fuzz via Session::load on temp projects.
// ---------------------------------------------------------------------------

const TOML_TEMPLATE: &str = concat!(
    "[package]\n",
    "name = \"fuzz\"\n",
    "version = \"0.1.0\"\n",
    "[journal]\n",
    "level = \"audit\"\n",
    "source_snapshot = true\n",
    "retention_days = 186\n",
    "[heal]\n",
    "apply = \"staged\"\n",
    "[limits]\n",
    "max_iters = 40\n",
    "ratio = 0.25\n",
    "[notes]\n",
    "text = \"hello \\u0041 world\"\n",
    "quoted = 'literal \\ text'\n",
);

fn gen_toml_doc(rng: &mut Rng) -> String {
    let mut out = String::new();
    let sections = [
        "package",
        "journal",
        "heal",
        "future",
        "limits",
        "a.b.c",
        "a.b.c.d.e.f.g",
    ];
    let keys = [
        "level",
        "apply",
        "retention_days",
        "source_snapshot",
        "name",
        "value",
        "x",
    ];
    let values = [
        "\"audit\"",
        "\"staged\"",
        "\"none\"",
        "true",
        "false",
        "186",
        "-1",
        "0.5",
        "1e3",
        "\"\\u0041\"",
        "\"\\q\"",
        "'literal'",
        "bare",
        "\"unterminated",
        "9999999999999999999999",
    ];
    for _ in 0..rng.range(1, 8) {
        if rng.chance(2, 3) {
            out.push_str(&format!("[{}]\n", rng.pick(&sections)));
        }
        for _ in 0..rng.range(1, 5) {
            let key = *rng.pick(&keys);
            let value = *rng.pick(&values);
            match rng.below(12) {
                0 => out.push_str(&format!("{key} {value}\n")),
                1 => out.push_str(&format!("{key} = \n")),
                2 => out.push_str(&format!("{key} == {value}\n")),
                3 => out.push_str(&format!("  {key} = {value} # comment\n")),
                _ => out.push_str(&format!("{key} = {value}\n")),
            }
        }
        if rng.chance(1, 6) {
            out.push_str("# comment line\n");
        }
    }
    out
}

/// Load a project whose sema.toml is `config`; map the loader outcome onto
/// the shared invariants (Ok load or a typed, bounded error — never a panic).
fn toml_case(stats: &mut LaneStats, label: &str, dir: &Path, config: &str) {
    std::fs::create_dir_all(dir.join("src")).expect("create toml case dir");
    std::fs::write(
        dir.join("src/main.sema"),
        "def main() -> str !{}:\n    return \"ok\"\n",
    )
    .expect("write main");
    std::fs::write(dir.join("sema.toml"), config).expect("write config");
    stats.check(
        label,
        config,
        || match Session::load(dir) {
            Ok(_session) => Ok(()),
            Err(error) => Err(error),
        },
        None::<&fn(&str) -> bool>,
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn toml_config_fuzz_never_panics_and_ceilings_hold() {
    let started = Instant::now();
    let mut rng = Rng::new(BASE_SEED ^ LANE_TOML);
    let root = temp_root("toml");
    let mut stats = LaneStats::default();

    for case in 0..TOML_CASES {
        let config = if case % 3 == 0 {
            mutate_bytes(&mut rng, TOML_TEMPLATE.as_bytes(), 8 * 1024)
        } else {
            gen_toml_doc(&mut rng)
        };
        toml_case(
            &mut stats,
            &format!("toml#{case}"),
            &root.join(format!("case-{case}")),
            &config,
        );
    }

    // Published ceiling boundary set (mirrors config_confinement.rs, which
    // pins the exact messages; here we prove the fuzz surface hits them and
    // nothing panics). Positive controls sit safely inside each ceiling.
    let entries_over = (0..TOML_ENTRY_CEILING + 1)
        .map(|index| format!("key{index} = {index}\n"))
        .collect::<String>();
    let entries_under = (0..TOML_ENTRY_CEILING - 24)
        .map(|index| format!("key{index} = {index}\n"))
        .collect::<String>();
    let boundaries: Vec<(&str, String, Option<&str>)> = vec![
        ("entries-over", entries_over, Some("maximum 1024 entries")),
        ("entries-under", entries_under, None),
        (
            "nesting-over",
            "[a.b.c.d.e.f.g.h.i]\nvalue = 1\n".to_string(),
            Some("maximum nesting depth 8"),
        ),
        (
            "nesting-under",
            "[a.b.c.d.e.f.g]\nvalue = 1\n".to_string(),
            None,
        ),
        (
            "string-over",
            format!(
                "[notes]\nvalue = \"{}\"\n",
                "x".repeat(TOML_STRING_CEILING + 1)
            ),
            Some("exceeds maximum 65536 bytes"),
        ),
        (
            "string-under",
            format!(
                "[notes]\nvalue = \"{}\"\n",
                "x".repeat(TOML_STRING_CEILING - 1024)
            ),
            None,
        ),
        (
            "file-over",
            format!("# {}\n", "x".repeat(TOML_FILE_CEILING + 1)),
            Some("exceeds 262144 bytes"),
        ),
        (
            "security-typo",
            "[journal]\nretension_days = 186\n".to_string(),
            Some("unknown security-critical"),
        ),
        (
            "duplicate-key",
            "[journal]\nlevel = \"audit\"\nlevel = \"off\"\n".to_string(),
            Some("duplicate key"),
        ),
    ];
    for (name, config, expect_error) in &boundaries {
        let label = format!("toml-boundary/{name}");
        let dir = root.join(format!("boundary-{name}"));
        std::fs::create_dir_all(dir.join("src")).expect("create boundary dir");
        std::fs::write(
            dir.join("src/main.sema"),
            "def main() -> str !{}:\n    return \"ok\"\n",
        )
        .expect("write main");
        std::fs::write(dir.join("sema.toml"), config).expect("write config");
        stats.cases += 1;
        match (Session::load(&dir), expect_error) {
            (Ok(_), None) => stats.ok += 1,
            (Ok(_), Some(needle)) => stats.failures.push(format!(
                "{label}: config beyond the ceiling loaded (expected error mentioning {needle:?})"
            )),
            (Err(error), Some(needle)) => {
                stats.typed_errors += 1;
                if !error.contains(needle) {
                    stats.failures.push(format!(
                        "{label}: ceiling error should mention {needle:?}: {error}"
                    ));
                }
            }
            (Err(error), None) => stats
                .failures
                .push(format!("{label}: in-ceiling config rejected: {error}")),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    let (_cases, _round_trips, failures) = stats.finish("toml", started);
    assert_no_failures("toml", failures);
}
