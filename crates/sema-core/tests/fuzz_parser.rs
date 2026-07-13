//! Deterministic, seeded, bounded fuzz gate for the sema-core lexer + parser
//! (production-readiness §W7 "sanitizer/fuzz/panic failures").
//!
//! This is NOT cargo-fuzz: it is a plain integration test that runs a fixed,
//! reproducible corpus in normal CI time. Three generator families feed it:
//!
//!   1. byte-level mutations of real example sources harvested at test time
//!      from `examples/**` (at most [`HARVEST_MAX`] files, stride-picked from
//!      the sorted listing so the selection is content-independent);
//!   2. a grammar-aware random program generator steering into the parser's
//!      documented ceilings: nesting near the 256-frame recursion limit, long
//!      tokens near the lexer's 4300-digit / 250k-token / 8 MiB ceilings,
//!      unicode confusables, and mixed indentation;
//!   3. a fixed boundary set asserting the exact ceiling errors.
//!
//! Invariants per input: the lexer/parser NEVER unwinds (a caught panic fails
//! the gate), always returns `Ok` or a typed error, and every error message is
//! non-empty and bounded. Valid inputs are parsed twice and their AST debug
//! digests must be identical (round-trip stability; there is no printer).
//!
//! Determinism: all randomness flows from [`BASE_SEED`] through SplitMix64
//! (Steele et al., "Fast Splittable Pseudorandom Number Generators"). Each
//! lane derives its own stream as `BASE_SEED ^ LANE_TAG`, so lanes are stable
//! under reordering. Any panic found is minimized by bisection and reported
//! as an escaped reproducer string.

use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::time::Instant;

use sema_core::{lexer, parser};

/// Root seed for the whole gate. Documented so a failure is reproducible:
/// "SEMA" in ASCII (0x53454D41) with a wave-1 revision tag.
const BASE_SEED: u64 = 0x53454D41_00010001;

/// Per-lane stream tags (xor-folded into BASE_SEED).
const LANE_MUTATION: u64 = 0x01;
const LANE_GRAMMAR: u64 = 0x02;
const LANE_INDENT: u64 = 0x03;

/// Case volumes, tuned so the whole test binary stays well under the ~4 min
/// gate budget in a dev-profile `cargo test` run (measured ~5s wall on an
/// M-class laptop at these volumes; the corpus is cheap because most inputs
/// are a few KiB).
const MUTATION_CASES: usize = 60_000;
const GRAMMAR_CASES: usize = 45_000;
const INDENT_CASES: usize = 8_000;

/// Ceiling on any error message the lexer/parser reports. Messages embed at
/// most a token excerpt and fixed prose; anything larger is a defect (an
/// unbounded error would let adversarial input amplify into logs).
const MAX_ERROR_BYTES: usize = 16 * 1024;

/// Byte cap for mutated inputs so duplication/splice mutations cannot grow a
/// case beyond CI-friendly cost (the 8 MiB source ceiling has its own lane).
const MUTATED_INPUT_CAP: usize = 256 * 1024;

/// Documented lexer/parser ceilings this gate asserts (mirrors
/// `lexer::MAX_SOURCE_BYTES`/`MAX_TOKENS` and `parser::MAX_PARSE_DEPTH`,
/// which are private; the *error strings* are the public contract).
const SOURCE_BYTE_CEILING: usize = 8 * 1024 * 1024;
const TOKEN_CEILING: usize = 250_000;
const INT_DIGIT_CEILING: usize = sema_core::lexer::MAX_INTEGER_DECIMAL_DIGITS;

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

    /// Uniform-ish value in `0..n` (`n > 0`); modulo bias is irrelevant here.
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
// Invariant checking + failure collection + panic minimization.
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
    /// Run one input through the full pipeline (lex via parse) and assert the
    /// no-panic / typed-error / bounded-message invariants.
    fn check(&mut self, label: &str, src: &str) {
        self.cases += 1;
        match parse_outcome(src) {
            Outcome::Ok => self.ok += 1,
            Outcome::TypedError(message) => {
                self.typed_errors += 1;
                self.max_error_bytes = self.max_error_bytes.max(message.len());
                if message.is_empty() {
                    self.failures.push(format!(
                        "{label}: EMPTY error message for {:?}",
                        excerpt(src)
                    ));
                } else if message.len() > MAX_ERROR_BYTES {
                    self.failures.push(format!(
                        "{label}: error message of {} bytes exceeds the {MAX_ERROR_BYTES}-byte bound for {:?}",
                        message.len(),
                        excerpt(src)
                    ));
                }
            }
            Outcome::Panic(panic_message) => {
                let minimized = minimize_panic(src);
                self.failures.push(format!(
                    "{label}: PANIC `{panic_message}` — minimized reproducer ({} bytes): {:?}",
                    minimized.len(),
                    minimized
                ));
            }
        }
    }

    /// Parse a source twice and require identical AST digests. When
    /// `require_valid` is set (the pristine harvested corpus), a parse
    /// failure is itself a gate failure — the round-trip invariant must not
    /// pass vacuously on an unparseable corpus.
    fn check_round_trip(&mut self, label: &str, src: &str, require_valid: bool) {
        match (parse_digest(src), parse_digest(src)) {
            (Some(a), Some(b)) => {
                self.round_trips += 1;
                if a != b {
                    self.failures.push(format!(
                        "{label}: parse is not deterministic (digest {a:#x} != {b:#x}) for {:?}",
                        excerpt(src)
                    ));
                }
            }
            _ if require_valid => {
                self.failures.push(format!(
                    "{label}: valid-corpus source failed to parse; round-trip coverage lost"
                ));
            }
            _ => {}
        }
    }

    fn finish(self, lane: &str, started: Instant) -> (usize, usize, Vec<String>) {
        println!(
            "fuzz_parser/{lane}: cases={} ok={} typed_errors={} round_trips={} max_error_bytes={} elapsed={:.2?} seed={BASE_SEED:#x}",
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

enum Outcome {
    Ok,
    TypedError(String),
    Panic(String),
}

fn parse_outcome(src: &str) -> Outcome {
    match panic::catch_unwind(AssertUnwindSafe(|| parser::parse(src))) {
        Ok(Ok(_)) => Outcome::Ok,
        Ok(Err(error)) => Outcome::TypedError(error.message),
        Err(payload) => Outcome::Panic(panic_text(payload)),
    }
}

fn parse_digest(src: &str) -> Option<u64> {
    let module = parser::parse(src).ok()?;
    let mut hasher = DefaultHasher::new();
    hasher.write(format!("{module:?}").as_bytes());
    Some(hasher.finish())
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

/// Bisection minimizer: repeatedly delete chunks (halving chunk size) while
/// the input still panics. Deterministic and bounded (no RNG, capped probes).
fn minimize_panic(src: &str) -> String {
    let still_panics =
        |s: &str| panic::catch_unwind(AssertUnwindSafe(|| parser::parse(s))).is_err();
    // Silence the default hook during probing so the gate does not spew
    // hundreds of backtraces; restore afterwards for normal test reporting.
    let previous = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let mut best: Vec<u8> = src.as_bytes().to_vec();
    let mut chunk = (best.len() / 2).max(1);
    let mut probes = 0usize;
    while chunk >= 1 && probes < 4_000 {
        let mut offset = 0usize;
        let mut shrunk = false;
        while offset < best.len() && probes < 4_000 {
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
        "fuzz_parser/{lane}: {} invariant failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

// ---------------------------------------------------------------------------
// Corpus harvest: at most HARVEST_MAX real example files, stride-picked.
// ---------------------------------------------------------------------------

const HARVEST_MAX: usize = 10;

/// Example trees concurrently owned by sibling wave-1 lanes; excluded so this
/// gate stays deterministic while they edit (everything else is stable).
const EXCLUDED_EXAMPLE_DIRS: &[&str] = &[
    "langgraph-orchestrator-worker",
    "quarks-workflow-engine",
    "os-simulator-world-model",
];

fn harvest_examples() -> Vec<(String, String)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut files = Vec::new();
    collect_sema_files(&root, &mut files);
    files.sort();
    assert!(
        files.len() >= HARVEST_MAX,
        "expected a rich example corpus, found only {} files",
        files.len()
    );
    // Stride pick: content-independent, spans the whole sorted listing.
    (0..HARVEST_MAX)
        .map(|i| {
            let path = &files[i * files.len() / HARVEST_MAX];
            let text = std::fs::read_to_string(path)
                .unwrap_or_else(|error| panic!("harvest {}: {error}", path.display()));
            (path.display().to_string(), text)
        })
        .collect()
}

fn collect_sema_files(dir: &PathBuf, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("dir entry").path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if !EXCLUDED_EXAMPLE_DIRS.contains(&name) {
                collect_sema_files(&path, out);
            }
        } else if name.ends_with(".sema") {
            out.push(path);
        }
    }
}

// ---------------------------------------------------------------------------
// Byte-level mutation engine.
// ---------------------------------------------------------------------------

/// Unicode confusables and format controls the generator plants in code
/// positions: Cyrillic/Greek lookalikes, fullwidth operators, zero-width and
/// bidi controls, exotic line separators, and a BOM.
const CONFUSABLES: &[&str] = &[
    "а", "е", "і", "о", "р", "с", "у", "х", "ν", "ｅ", "＝", "：", "（", "）", "．", "\u{00A0}",
    "\u{200B}", "\u{200E}", "\u{202E}", "\u{2028}", "\u{2029}", "\u{FEFF}", "𝕩", "🧠",
];

fn mutate(rng: &mut Rng, base: &[u8], donor: &[u8]) -> String {
    let mut bytes = base.to_vec();
    let ops = rng.range(1, 9);
    for _ in 0..ops {
        if bytes.is_empty() {
            bytes.extend_from_slice(b"x");
        }
        match rng.below(10) {
            // Bit flip.
            0 => {
                let pos = rng.below(bytes.len());
                bytes[pos] ^= 1 << rng.below(8);
            }
            // Random byte substitution.
            1 => {
                let pos = rng.below(bytes.len());
                bytes[pos] = rng.next_u64() as u8;
            }
            // Delete a small range.
            2 => {
                let start = rng.below(bytes.len());
                let end = (start + rng.range(1, 64)).min(bytes.len());
                bytes.drain(start..end);
            }
            // Duplicate a range in place (bounded by the input cap).
            3 => {
                let start = rng.below(bytes.len());
                let end = (start + rng.range(1, 256)).min(bytes.len());
                if bytes.len() + (end - start) <= MUTATED_INPUT_CAP {
                    let slice = bytes[start..end].to_vec();
                    let at = rng.below(bytes.len());
                    bytes.splice(at..at, slice);
                }
            }
            // Insert random ASCII-biased noise.
            4 => {
                let at = rng.below(bytes.len());
                let n = rng.range(1, 16);
                let noise: Vec<u8> = (0..n)
                    .map(|_| {
                        if rng.chance(3, 4) {
                            b' ' + (rng.next_u64() % 95) as u8
                        } else {
                            rng.next_u64() as u8
                        }
                    })
                    .collect();
                bytes.splice(at..at, noise);
            }
            // Insert a unicode confusable / format control.
            5 => {
                let at = rng.below(bytes.len());
                let c = *rng.pick(CONFUSABLES);
                bytes.splice(at..at, c.as_bytes().to_vec());
            }
            // Splice a slice from the donor file.
            6 => {
                if !donor.is_empty() {
                    let start = rng.below(donor.len());
                    let end = (start + rng.range(1, 512)).min(donor.len());
                    if bytes.len() + (end - start) <= MUTATED_INPUT_CAP {
                        let at = rng.below(bytes.len());
                        bytes.splice(at..at, donor[start..end].to_vec());
                    }
                }
            }
            // Truncate the tail.
            7 => {
                let keep = rng.below(bytes.len());
                bytes.truncate(keep);
            }
            // Indentation attack: retab a random line start.
            8 => {
                if let Some(nl) = find_nth_newline(&bytes, rng.next_u64()) {
                    let insert: &[u8] = *rng.pick(&[
                        b"\t".as_slice(),
                        b"    ".as_slice(),
                        b" \t ".as_slice(),
                        b"\t\t".as_slice(),
                    ]);
                    bytes.splice(nl + 1..nl + 1, insert.to_vec());
                }
            }
            // Structural token damage: kill a colon / bracket.
            _ => {
                let targets: Vec<usize> = bytes
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| matches!(**b, b':' | b'(' | b')' | b'[' | b']' | b'"'))
                    .map(|(i, _)| i)
                    .collect();
                if !targets.is_empty() {
                    let pos = targets[rng.below(targets.len())];
                    bytes[pos] = *rng.pick(&[b' ', b';', b'.', b',', 0xFF]);
                }
            }
        }
    }
    bytes.truncate(MUTATED_INPUT_CAP);
    String::from_utf8_lossy(&bytes).into_owned()
}

fn find_nth_newline(bytes: &[u8], salt: u64) -> Option<usize> {
    let newlines: Vec<usize> = bytes
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == b'\n')
        .map(|(i, _)| i)
        .collect();
    if newlines.is_empty() {
        None
    } else {
        Some(newlines[(salt % newlines.len() as u64) as usize])
    }
}

// ---------------------------------------------------------------------------
// Grammar-aware program generator.
// ---------------------------------------------------------------------------

fn gen_expr(rng: &mut Rng, depth: usize, out: &mut String) {
    if depth == 0 {
        match rng.below(6) {
            0 => out.push_str(&format!("{}", rng.below(1_000_000))),
            1 => out.push_str(&format!("{}.{}", rng.below(1000), rng.below(1000))),
            2 => {
                out.push('"');
                for _ in 0..rng.below(12) {
                    out.push((b'a' + rng.below(26) as u8) as char);
                }
                out.push('"');
            }
            3 => out.push_str(*rng.pick(&["True", "False", "None"])),
            4 => out.push_str(&format!("v{}", rng.below(8))),
            _ => out.push_str(&format!("1_000_{:03}", rng.below(1000))),
        }
        return;
    }
    match rng.below(9) {
        0 => {
            out.push('(');
            gen_expr(rng, depth - 1, out);
            out.push(')');
        }
        1 => {
            gen_expr(rng, depth - 1, out);
            out.push_str(*rng.pick(&[
                " + ", " - ", " * ", " / ", " % ", " ** ", " == ", " != ", " < ", " and ", " or ",
            ]));
            gen_expr(rng, depth - 1, out);
        }
        2 => {
            out.push('[');
            for i in 0..rng.below(4) {
                if i > 0 {
                    out.push_str(", ");
                }
                gen_expr(rng, depth - 1, out);
            }
            out.push(']');
        }
        3 => {
            out.push('{');
            for i in 0..rng.below(3) {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push('"');
                out.push((b'a' + rng.below(26) as u8) as char);
                out.push_str("\": ");
                gen_expr(rng, depth - 1, out);
            }
            out.push('}');
        }
        4 => {
            out.push_str("not ");
            gen_expr(rng, depth - 1, out);
        }
        5 => {
            out.push('-');
            gen_expr(rng, depth - 1, out);
        }
        6 => {
            out.push_str(&format!("f{}(", rng.below(4)));
            for i in 0..rng.below(3) {
                if i > 0 {
                    out.push_str(", ");
                }
                gen_expr(rng, depth - 1, out);
            }
            out.push(')');
        }
        7 => {
            out.push_str("f\"text {");
            gen_expr(rng, depth - 1, out);
            out.push_str("} tail\"");
        }
        _ => {
            gen_expr(rng, depth - 1, out);
            out.push_str(&format!("[{}]", rng.below(4)));
        }
    }
}

fn gen_block(rng: &mut Rng, indent: usize, depth: usize, out: &mut String) {
    let pad = "    ".repeat(indent);
    let statements = rng.range(1, 4);
    for _ in 0..statements {
        match rng.below(7) {
            0 if depth > 0 => {
                out.push_str(&pad);
                out.push_str("if ");
                gen_expr(rng, 2, out);
                out.push_str(":\n");
                gen_block(rng, indent + 1, depth - 1, out);
                if rng.chance(1, 2) {
                    out.push_str(&pad);
                    out.push_str("else:\n");
                    gen_block(rng, indent + 1, depth - 1, out);
                }
            }
            1 if depth > 0 => {
                out.push_str(&pad);
                out.push_str(&format!(
                    "for v{} in range(0, {}):\n",
                    rng.below(8),
                    rng.below(9) + 1
                ));
                gen_block(rng, indent + 1, depth - 1, out);
            }
            2 if depth > 0 => {
                out.push_str(&pad);
                out.push_str("while ");
                gen_expr(rng, 2, out);
                out.push_str(":\n");
                gen_block(rng, indent + 1, depth - 1, out);
            }
            3 => {
                out.push_str(&pad);
                out.push_str(&format!("mut v{} = ", rng.below(8)));
                gen_expr(rng, 3.min(depth + 1), out);
                out.push('\n');
            }
            4 => {
                out.push_str(&pad);
                out.push_str("return ");
                gen_expr(rng, 2, out);
                out.push('\n');
            }
            _ => {
                out.push_str(&pad);
                out.push_str(&format!("v{} = ", rng.below(8)));
                gen_expr(rng, 2, out);
                out.push('\n');
            }
        }
    }
}

/// A plain, usually-valid program: defs with nested statements/expressions.
fn gen_program(rng: &mut Rng) -> String {
    let mut out = String::new();
    if rng.chance(1, 8) {
        out.push_str("\"\"\"module docstring\"\"\"\n");
    }
    let defs = rng.range(1, 4);
    for d in 0..defs {
        let params = match rng.below(3) {
            0 => String::new(),
            1 => "value: int".to_string(),
            _ => "value: int, name: str".to_string(),
        };
        let ret = *rng.pick(&["int", "str", "float", "bool", "None", "list[int]"]);
        out.push_str(&format!("def f{d}({params}) -> {ret}:\n"));
        let block_depth = rng.below(3);
        gen_block(rng, 1, block_depth, &mut out);
    }
    out
}

/// Adversarial variants layered on top of the plain generator.
fn gen_adversarial(rng: &mut Rng, case: usize) -> String {
    match case % 6 {
        // Nesting straddling the 256-frame parser ceiling.
        0 => {
            let depth = rng.range(200, 320);
            match rng.below(5) {
                0 => format!(
                    "def main() -> int:\n    return {}1{}\n",
                    "(".repeat(depth),
                    ")".repeat(depth)
                ),
                1 => format!("def main() -> int:\n    return {}1\n", "-".repeat(depth)),
                2 => format!(
                    "def main(value: {}) -> int:\n    return 1\n",
                    "list[".repeat(depth).to_string() + "int" + &"]".repeat(depth)
                ),
                3 => format!(
                    "def main() -> int:\n    return {}\n",
                    vec!["2"; depth].join(" ** ")
                ),
                _ => format!("x = {}{}{}\n", "[".repeat(depth), "1", "]".repeat(depth)),
            }
        }
        // Long tokens near the lexer ceilings.
        1 => {
            let n = rng.range(INT_DIGIT_CEILING - 10, INT_DIGIT_CEILING + 10);
            match rng.below(4) {
                0 => format!("x = {}\n", "9".repeat(n)),
                1 => format!("x = 1{}\n", "_000".repeat(n / 4)),
                2 => format!("x = 1.{}\n", "9".repeat(n)),
                _ => format!("{} = 1\n", "x".repeat(rng.range(1_000, 60_000))),
            }
        }
        // Unicode confusables in code positions.
        2 => {
            let mut program = gen_program(rng);
            for _ in 0..rng.range(1, 6) {
                let at = rng.below(program.len().max(1));
                let mut boundary = at.min(program.len());
                while boundary > 0 && !program.is_char_boundary(boundary) {
                    boundary -= 1;
                }
                program.insert_str(boundary, *rng.pick(CONFUSABLES));
            }
            program
        }
        // Mixed indentation ladders.
        3 => {
            let mut out = String::from("def main() -> int:\n");
            let indents = ["    ", "\t", "  ", " \t", "\t ", "        ", " "];
            for i in 0..rng.range(2, 12) {
                out.push_str(*rng.pick(&indents));
                out.push_str(&format!("v{i} = {i}\n"));
            }
            out.push_str("    return 0\n");
            out
        }
        // Bracket joining and stray brackets across lines.
        4 => {
            let mut out = String::from("x = [\n");
            for i in 0..rng.range(1, 8) {
                out.push_str(&format!("    {i},\n"));
            }
            if rng.chance(3, 4) {
                out.push_str("]\n");
            }
            if rng.chance(1, 3) {
                out.push_str(&")".repeat(rng.range(1, 5)));
                out.push('\n');
            }
            out
        }
        // Strings, f-strings, and escapes.
        _ => {
            let inner = match rng.below(4) {
                0 => "\\n\\t\\\"".repeat(rng.range(1, 40)),
                1 => "{".repeat(rng.range(1, 24)),
                2 => "\u{202E}payload\u{200B}".repeat(rng.range(1, 12)),
                _ => "x".repeat(rng.range(1, 4_000)),
            };
            match rng.below(3) {
                0 => format!("x = \"{inner}\"\n"),
                1 => format!("x = f\"{inner}\"\n"),
                _ => format!("x = f\"head {{v{}}} {inner}\"\n", rng.below(4)),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Lanes.
// ---------------------------------------------------------------------------

#[test]
fn mutation_fuzz_examples_never_panic() {
    let started = Instant::now();
    let corpus = harvest_examples();
    let mut rng = Rng::new(BASE_SEED ^ LANE_MUTATION);
    let mut stats = LaneStats::default();

    // Round-trip sanity on the pristine harvested corpus first: parse twice,
    // digests must match (also proves the harvest itself is parseable today —
    // tolerated to fail typed, never to panic).
    for (path, text) in &corpus {
        stats.check(&format!("harvest {path}"), text);
        stats.check_round_trip(&format!("harvest {path}"), text, true);
    }

    for case in 0..MUTATION_CASES {
        let base = &corpus[rng.below(corpus.len())];
        let donor = &corpus[rng.below(corpus.len())];
        let mutated = mutate(&mut rng, base.1.as_bytes(), donor.1.as_bytes());
        stats.check(&format!("mutation#{case} of {}", base.0), &mutated);
    }

    let (_cases, round_trips, failures) = stats.finish("mutation", started);
    assert!(
        round_trips >= HARVEST_MAX,
        "expected round-trip coverage on all {HARVEST_MAX} harvested files, got {round_trips}"
    );
    assert_no_failures("mutation", failures);
}

#[test]
fn grammar_fuzz_near_ceilings_never_panics() {
    let started = Instant::now();
    let mut rng = Rng::new(BASE_SEED ^ LANE_GRAMMAR);
    let mut stats = LaneStats::default();

    for case in 0..GRAMMAR_CASES {
        // Two thirds adversarial, one third plain valid programs which are
        // also round-trip checked (parse twice → identical digests).
        if case % 3 == 0 {
            let program = gen_program(&mut rng);
            stats.check(&format!("grammar#{case} plain"), &program);
            stats.check_round_trip(&format!("grammar#{case} plain"), &program, false);
        } else {
            let program = gen_adversarial(&mut rng, case);
            stats.check(&format!("grammar#{case} adversarial"), &program);
        }
    }

    let (_cases, round_trips, failures) = stats.finish("grammar", started);
    // The plain sub-lane must actually produce parseable programs, or the
    // grammar round-trip invariant would pass vacuously.
    assert!(
        round_trips >= GRAMMAR_CASES / 6,
        "grammar generator validity collapsed: only {round_trips} of ~{} plain programs parsed",
        GRAMMAR_CASES / 3
    );
    assert_no_failures("grammar", failures);
}

#[test]
fn indentation_fuzz_never_panics() {
    let started = Instant::now();
    let mut rng = Rng::new(BASE_SEED ^ LANE_INDENT);
    let mut stats = LaneStats::default();

    let fragments = [
        "if v0:",
        "else:",
        "for i in range(0, 3):",
        "while v0:",
        "return 1",
        "v0 = 1",
        "def g() -> int:",
        "pass",
    ];
    let indents = [
        "", " ", "  ", "    ", "\t", "\t\t", " \t", "\t ", "        ",
    ];
    for case in 0..INDENT_CASES {
        let mut program = String::from("def main() -> int:\n");
        for _ in 0..rng.range(2, 16) {
            program.push_str(*rng.pick(&indents));
            program.push_str(*rng.pick(&fragments));
            program.push('\n');
        }
        stats.check(&format!("indent#{case}"), &program);
    }

    let (_cases, _round_trips, failures) = stats.finish("indent", started);
    assert_no_failures("indent", failures);
}

#[test]
fn ceilings_reject_loudly_before_unbounded_work() {
    let started = Instant::now();
    let mut stats = LaneStats::default();
    let mut checked = 0usize;

    // Byte ceiling: one byte over must fail with the *entry-guard* error
    // (proving rejection happens before any tokenization), exactly at the
    // ceiling must lex.
    let over = "#".repeat(SOURCE_BYTE_CEILING + 1);
    checked += 1;
    match lexer::lex(&over) {
        Ok(_) => stats.failures.push("byte ceiling: 8MiB+1 lexed".into()),
        Err(error) => {
            assert!(
                error
                    .message
                    .contains(&format!("{SOURCE_BYTE_CEILING}-byte")),
                "byte ceiling error should name the limit: {}",
                error.message
            );
        }
    }
    let exact = format!("{}\n", "#".repeat(SOURCE_BYTE_CEILING - 1));
    checked += 1;
    assert!(
        lexer::lex(&exact).is_ok(),
        "a source of exactly {SOURCE_BYTE_CEILING} bytes must lex"
    );
    drop(over);
    drop(exact);

    // Token ceiling: the lexer must stop at the documented token count, not
    // scale allocation with input size.
    let storm = "x ".repeat(TOKEN_CEILING + 1);
    checked += 1;
    match lexer::lex(&storm) {
        Ok(_) => stats
            .failures
            .push("token ceiling: 250k+1 tokens lexed".into()),
        Err(error) => assert!(
            error.message.contains(&format!("{TOKEN_CEILING}-token")),
            "token ceiling error should name the limit: {}",
            error.message
        ),
    }
    drop(storm);

    // Integer-digit ceiling: exact passes, one over fails loudly.
    let max_int = format!("x = {}\n", "9".repeat(INT_DIGIT_CEILING));
    checked += 1;
    assert!(
        parser::parse(&max_int).is_ok(),
        "an integer of exactly {INT_DIGIT_CEILING} digits must parse"
    );
    let over_int = format!("x = {}\n", "9".repeat(INT_DIGIT_CEILING + 1));
    checked += 1;
    match parser::parse(&over_int) {
        Ok(_) => stats
            .failures
            .push("digit ceiling: 4301-digit int parsed".into()),
        Err(error) => assert!(
            error
                .message
                .contains(&format!("{INT_DIGIT_CEILING}-digit")),
            "digit ceiling error should name the limit: {}",
            error.message
        ),
    }

    // Parser recursion ceiling: shallow nesting parses, 300-deep trips the
    // documented frame limit (never a stack overflow — an overflow would
    // abort the process, not return).
    let shallow = format!(
        "def main() -> int:\n    return {}1{}\n",
        "(".repeat(16),
        ")".repeat(16)
    );
    checked += 1;
    assert!(
        parser::parse(&shallow).is_ok(),
        "16-deep nesting must parse"
    );
    let deep = format!("def main() -> int:\n    return {}1\n", "-".repeat(300));
    checked += 1;
    match parser::parse(&deep) {
        Ok(_) => stats
            .failures
            .push("depth ceiling: 300-deep nesting parsed".into()),
        Err(error) => assert!(
            error.message.contains("parse nesting exceeds"),
            "depth ceiling error should name the frame limit: {}",
            error.message
        ),
    }

    stats.cases = checked;
    let (_cases, _round_trips, failures) = stats.finish("ceilings", started);
    assert_no_failures("ceilings", failures);
}
