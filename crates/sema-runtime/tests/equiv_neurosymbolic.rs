//! Equivalence tests for the neurosymbolic port (examples/neurosymbolic-port).
//!
//! Each pattern has two implementations: the faithful stdlib-only Python
//! reference oracle under `reference/*.py` (run under the operator-named
//! `SEMA_PYTHON` to produce `reference/golden/*.txt`), and the Sema port
//! whose `main()` emits the same `key=value` vector. These tests run the Sema
//! project and assert its output matches the committed golden — proving the two
//! are equivalent on the deterministic cores (belief math, usage accounting,
//! provenance rewriting, budget arithmetic). LLM verbs are non-deterministic in
//! both systems and are out of scope for exact equivalence.
//!
//! Regenerate goldens after editing a reference:
//!   examples/neurosymbolic-port/reference/regen_golden.sh

use std::collections::BTreeMap;
use std::path::PathBuf;

mod common;

fn port_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/neurosymbolic-port")
}

/// Run a Sema port project and return its `main()` string result.
fn run_sema(project: &str) -> String {
    let root = port_dir().join(project);
    sema_runtime::run_project(&root)
        .map(|o| o.main_result.display())
        .unwrap_or_else(|e| panic!("sema run {project}: {e}"))
}

/// Parse a `key=payload` block; payload is one or more comma-separated fields.
fn parse_kv(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut m = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (k, v) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("bad line: {line:?}"));
        let fields = v.split(',').map(|s| s.trim().to_string()).collect();
        m.insert(k.trim().to_string(), fields);
    }
    m
}

/// A pair of fields is equal if both parse as floats within 1e-6, else exactly.
fn field_eq(a: &str, b: &str) -> bool {
    match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) => (x - y).abs() < 1e-6,
        _ => a == b,
    }
}

fn assert_equiv(project: &str, golden_file: &str) {
    let sema = parse_kv(&run_sema(project));
    let golden_path = port_dir().join("reference/golden").join(golden_file);
    let golden_text = std::fs::read_to_string(&golden_path)
        .unwrap_or_else(|e| panic!("read golden {golden_file}: {e}"));
    let golden = parse_kv(&golden_text);

    let sk: Vec<_> = sema.keys().collect();
    let gk: Vec<_> = golden.keys().collect();
    assert_eq!(sk, gk, "{project}: key set differs (sema vs golden)");

    for (k, g) in &golden {
        let s = &sema[k];
        assert_eq!(
            s.len(),
            g.len(),
            "{project}.{k}: field count {} vs golden {}",
            s.len(),
            g.len()
        );
        for (a, b) in s.iter().zip(g) {
            assert!(field_eq(a, b), "{project}.{k}: sema {a:?} != golden {b:?}");
        }
    }
}

#[test]
fn equiv_belief() {
    // ⑤ belief — Beta-Bernoulli posterior vs the reference confidence tracker.
    assert_equiv("belief", "belief.txt");
}

#[test]
fn equiv_provenance() {
    // ⑥ provenance — citation id mapping + rewrite vs the reference helpers.
    assert_equiv("provenance", "provenance.txt");
}

#[test]
fn equiv_usage() {
    // ① usage — usage-record accumulation + estimate_cost vs the reference.
    assert_equiv("usage", "usage.txt");
}

#[test]
fn equiv_budget() {
    // ② budget — loop budget_consumed arithmetic vs the reference.
    assert_equiv("budget", "budget.txt");
}

#[test]
fn equiv_cache() {
    // ③ cache — memoize decorator vs the reference pickle memo (results + misses).
    assert_equiv("cache", "cache.txt");
}

#[test]
fn equiv_loop() {
    // ④ loop — loop_until combinator + belief vs the reference loop termination.
    assert_equiv("loop", "loop.txt");
}

#[test]
fn equiv_document() {
    // ⑦ typed document IR + deterministic render vs the reference report assembly.
    assert_equiv("document", "document.txt");
}

#[test]
fn equiv_purify() {
    // ⑧ purify — deterministic citation-union + renumber core of the dedup routine.
    assert_equiv("purify", "purify.txt");
}

#[test]
fn dedup_verb_behaves() {
    // ⑧ native semantic.cluster / semantic.dedup (Sema behavioral: identical text
    // groups, distinct stays separate — the clustering backend is deterministic).
    let out = parse_kv(&run_sema("dedup"));
    assert_eq!(
        out["dedup_len"],
        vec!["2"],
        "dedup collapses cat/dog duplicates to 2"
    );
    assert_eq!(out["group_count"], vec!["2"], "two similarity groups");
    assert_eq!(out["group0_size"], vec!["3"], "three cats cluster");
    assert_eq!(out["group1_size"], vec!["2"], "two dogs cluster");
}

#[test]
fn disk_cache_persists_across_runs() {
    // ③ cross-run — std.cache.memoize_disk persists results under .sema/cache/, so
    // a second process reuses them (the body runs once across both runs).
    use std::fs;
    let root = common::fixture_root("diskcache");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    let src = "from std.cache import memoize_disk\n\
def work(x: int) -> int !{fs.read, fs.write}:\n\
\x20   n = 0\n\
\x20   if fs.exists(\"runs.txt\"):\n\
\x20       n = int(fs.read(\"runs.txt\"))\n\
\x20   fs.write(\"runs.txt\", str(n + 1))\n\
\x20   return x * 10\n\
def main() -> str !{fs.read, fs.write}:\n\
\x20   r = memoize_disk(work, [7])\n\
\x20   return \"result=\" + str(r) + \"\\nbody_runs=\" + str(int(fs.read(\"runs.txt\")))\n";
    fs::write(root.join("src/main.sema"), src).unwrap();
    let run = || {
        sema_runtime::run_project(&root)
            .map(|o| o.main_result.display())
            .unwrap()
    };
    let _first = run();
    let second = parse_kv(&run());
    assert_eq!(second["result"], vec!["70"], "cached result returned");
    assert_eq!(
        second["body_runs"],
        vec!["1"],
        "body runs once across both runs (disk cache hit)"
    );
}

#[test]
fn meter_and_budget_scopes() {
    // ① ambient usage meter + ② budget scope (Sema behavioral, not a Python
    // golden — the accumulation math is proven equivalent in `usage/`; here we
    // prove the scope wiring: model calls attribute to the enclosing meter, and
    // the budget cap raises BudgetExceeded).
    let out = parse_kv(&run_sema("meter"));
    assert_eq!(
        out["calls"],
        vec!["2"],
        "meter should count both generate calls"
    );
    assert_eq!(
        out["prompt_tokens"],
        vec!["6"],
        "meter should sum prompt tokens (ceil(16/4) + ceil(7/4) bytes-based tokens)"
    );
    assert_eq!(
        out["budget_raised"],
        vec!["1"],
        "budget(model_calls=1) should raise before the 2nd call"
    );
}
