//! Immutable source capture policy + deterministic replay evidence (§W1).
//!
//! Covers the re-land acceptance list: capture-off tree parity (zero
//! artifacts), explicit config/env opt-in with stdlib lineage and recomputed
//! content IDs, assurance-mutant zero capture, capture-scoped bounds
//! preflight rejection, creation-time permission modes, staged-byte tamper
//! detection, and replay digest equality/divergence.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sha2::{Digest, Sha256};

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Serializes tests in this file: one test mutates `SEMA_DEBUG_SOURCE`, which
/// every project load reads.
static ENV_GUARD: Mutex<()> = Mutex::new(());
/// Poison-tolerant acquisition: one failing test must not cascade poison
/// errors into every later test in the binary.
fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    ENV_GUARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const DETERMINISTIC_MAIN: &str = "def main() -> int:\n    check 1 + 1 == 2\n    return 2\n";

/// A greeting whose body one run rewrites through `code.hotpatch`, persisting
/// a durable patch that later loads replay from the ledger.
const PATCHING_MAIN: &str = "\
def greeting(tag: str) -> str !{}:
    return \"v1\"
def main() -> None !{code.patch}:
    if greeting(\"\") == \"v1\":
        code.hotpatch(\"def greeting(tag: str) -> str:\\n    return \\\"v2\\\"\")
";

fn project(label: &str, config: Option<&str>, main: &str) -> PathBuf {
    let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("debug-source-capture")
        .join(format!("{label}-{unique}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), main).unwrap();
    if let Some(config) = config {
        fs::write(root.join("sema.toml"), config).unwrap();
    }
    root
}

fn run(root: &Path) -> PathBuf {
    let outcome = sema_runtime::run_project(root).expect("run");
    outcome.journal_path.parent().unwrap().to_path_buf()
}

/// Relative paths of every file under one run directory.
fn tree(run_dir: &Path) -> BTreeSet<String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeSet<String>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                out.insert(path.strip_prefix(base).unwrap().display().to_string());
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(run_dir, run_dir, &mut out);
    out
}

/// Mask only the run-scoped volatile fields — run identity, wall clock, and
/// the hash chain seeded by them. Every remaining byte must match exactly.
fn masked_volatile(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    'scan: while !rest.is_empty() {
        for field in ["run_id", "started_at", "time", "ts", "prev", "hash"] {
            let marker = format!("\"{field}\":");
            if let Some(value) = rest.strip_prefix(marker.as_str()) {
                out.push_str(&marker);
                out.push('#');
                rest = if let Some(string_value) = value.strip_prefix('"') {
                    &string_value[string_value.find('"').expect("closing quote") + 1..]
                } else {
                    &value[value.find([',', '}']).expect("value delimiter")..]
                };
                continue 'scan;
            }
        }
        let mut chars = rest.chars();
        out.push(chars.next().unwrap());
        rest = chars.as_str();
    }
    out
}

#[test]
fn capture_off_default_and_explicit_false_produce_identical_artifact_trees() {
    let _guard = env_lock();
    // Same project root A/B: run once with no config at all, then flip only
    // `source_capture = false`. The project identity stays fixed, so byte
    // parity must hold everywhere except run id, wall clock, and hash chain.
    let root = project("off", None, DETERMINISTIC_MAIN);
    let default_run = run(&root);
    fs::write(root.join("sema.toml"), "[journal]\nsource_capture = false\n").unwrap();
    let disabled_run = run(&root);
    let default_tree = tree(&default_run);
    assert_eq!(default_tree, tree(&disabled_run), "no capture-shaped drift");
    assert_eq!(
        default_tree,
        BTreeSet::from(["journal.jsonl".to_string(), "manifest.json".to_string()]),
        "zero source artifacts when capture is off"
    );
    for file in ["journal.jsonl", "manifest.json"] {
        let default_bytes = fs::read_to_string(default_run.join(file)).unwrap();
        // Zero capture work: no snapshot, provenance, or capture vocabulary
        // appears anywhere in the artifacts when the opt-in is absent.
        assert!(
            !default_bytes.contains("source") && !default_bytes.contains("capture"),
            "{file} mentions capture machinery: {default_bytes}"
        );
        assert_eq!(
            masked_volatile(&default_bytes),
            masked_volatile(&fs::read_to_string(disabled_run.join(file)).unwrap()),
            "{file} byte parity (default vs explicit false)"
        );
    }
}

/// Extract `"name":"value"` string fields per index entry, in order.
fn index_entries(index: &str) -> Vec<(String, String, String, String)> {
    index
        .split("{\"source_id\":\"")
        .skip(1)
        .map(|entry| {
            let field = |name: &str| -> String {
                let marker = format!("\"{name}\":\"");
                let start = entry.find(&marker).unwrap() + marker.len();
                entry[start..entry[start..].find('"').unwrap() + start].to_string()
            };
            (
                entry[..entry.find('"').unwrap()].to_string(),
                field("module_id"),
                field("origin"),
                field("sha256"),
            )
        })
        .collect()
}

/// Content digest and source id are recomputable from the pinned bytes alone.
fn assert_recomputable(run_dir: &Path, source_id: &str, module_id: &str, sha256: &str) {
    let content = fs::read(run_dir.join(format!("sources/{source_id}.sema"))).unwrap();
    let digest = Sha256::digest(&content);
    let hex = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(hex, sha256, "{module_id} content digest");
    // Source IDs are content-derived: recompute from (module_id, bytes).
    let mut identity = Sha256::new();
    identity.update(b"sema.source-id/v1\0");
    identity.update(module_id.as_bytes());
    identity.update([0]);
    identity.update(&content);
    let expected = format!(
        "source-{}",
        identity
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    assert_eq!(expected, source_id, "{module_id} identity");
}

#[test]
fn opt_in_capture_records_stdlib_lineage_with_recomputable_identities() {
    let _guard = env_lock();
    let root = project(
        "opt-in",
        Some("[journal]\nsource_capture = true\n"),
        DETERMINISTIC_MAIN,
    );
    let run_dir = run(&root);
    let index = fs::read_to_string(run_dir.join("sources/index.json")).unwrap();
    let entries = index_entries(&index);
    assert!(entries.len() >= 12, "main + 11 stdlib modules");
    let mut saw = (false, false);
    for (source_id, module_id, origin, sha256) in &entries {
        match origin.as_str() {
            "file" => saw.0 = true,
            "stdlib" => saw.1 = true,
            other => panic!("unexpected origin {other:?} without patches"),
        }
        assert_recomputable(&run_dir, source_id, module_id, sha256);
    }
    assert!(saw.0 && saw.1, "both file and stdlib origins recorded");
    let manifest = fs::read_to_string(run_dir.join("manifest.json")).unwrap();
    assert!(manifest.contains("\"schema\":\"sema.source-snapshot/v2\""));

    // The validated read path accepts the pinned run end to end.
    let digest = sema_runtime::run_evidence_digest(&run_dir).unwrap();
    assert!(digest.source_set_digest.is_some());
    assert!(digest.event_count >= 2, "run.start .. run.end");
}

#[test]
fn opt_in_capture_pins_applied_patch_overlays_with_recomputable_identities() {
    let _guard = env_lock();
    let root = project(
        "patch-lineage",
        Some(concat!(
            "[heal]\napply = \"persistent\"\n",
            "[journal]\nlevel = \"audit\"\nsource_capture = true\n",
        )),
        PATCHING_MAIN,
    );
    // Run 1 persists the hotpatch; its own capture predates the overlay.
    run(&root);
    // Run 2 replays the ledger at load, so the pinned lineage is the effective
    // program: base file/stdlib text plus one `patch:<id>` overlay entry.
    let run_dir = run(&root);
    let index = fs::read_to_string(run_dir.join("sources/index.json")).unwrap();
    let entries = index_entries(&index);
    let mut origins = BTreeSet::new();
    for (source_id, module_id, origin, sha256) in &entries {
        origins.insert(origin.split(':').next().unwrap().to_string());
        assert_recomputable(&run_dir, source_id, module_id, sha256);
    }
    assert_eq!(
        origins,
        BTreeSet::from([
            "file".to_string(),
            "stdlib".to_string(),
            "patch".to_string()
        ]),
        "effective-code lineage covers base files, stdlib, and applied patches"
    );
    let (source_id, module_id, _, _) = entries
        .iter()
        .find(|(_, _, origin, _)| origin.starts_with("patch:p0001-"))
        .expect("applied patch overlay entry");
    assert!(
        module_id.starts_with("main@p0001-"),
        "overlay label: {module_id}"
    );
    let overlay = fs::read_to_string(run_dir.join(format!("sources/{source_id}.sema"))).unwrap();
    assert!(overlay.contains("\"v2\""), "pinned overlay is the patched body");
    // Provenance pins the replayed patch lineage and validation accepts it.
    let manifest = fs::read_to_string(run_dir.join("manifest.json")).unwrap();
    assert!(manifest.contains("\"patch_ids\":[\"p0001-"), "{manifest}");
    sema_runtime::run_evidence_digest(&run_dir).expect("patched run validates");
}

#[test]
fn child_sessions_never_capture_even_when_the_parent_opts_in() {
    let _guard = env_lock();
    let root = project(
        "children",
        Some("[scheduler]\nmax_agent_parallel = 2\n[journal]\nsource_capture = true\n"),
        concat!(
            "@provides(\"agent.execute\")\n",
            "def execute(packet: dict[str, any]) -> str !{}:\n",
            "    return \"done\"\n",
            "agent worker(input: str) -> str by remote_model:\n",
            "    sem \"Return isolated work\"\n",
            "    budget model_calls=1, tokens=64\n",
            "circuit fan_out(inputs: list[str]) -> list[str] !{model.invoke}:\n",
            "    budget agents=2, spawn_depth=0, model_calls=2, tokens=256\n",
            "    return parallel [worker(input) for input in inputs]\n",
            "def main() -> str !{model.invoke}:\n",
            "    return str(fan_out([\"a\", \"b\"]))\n",
        ),
    );
    let parent_run = run(&root);
    assert!(
        parent_run.join("sources/index.json").is_file(),
        "the opted-in parent captures"
    );
    let mut children = 0;
    for entry in fs::read_dir(root.join(".sema/runs")).unwrap().flatten() {
        let run_dir = entry.path();
        let manifest_path = run_dir.join("manifest.json");
        // Compare by run id: the outcome path may traverse symlinks (macOS
        // `/tmp`) that `read_dir` never resolves.
        if run_dir.file_name() == parent_run.file_name() || !manifest_path.is_file() {
            continue;
        }
        let manifest = fs::read_to_string(&manifest_path).unwrap();
        assert!(
            manifest.contains("\"parent_run_id\""),
            "unexpected root-shaped run: {manifest}"
        );
        children += 1;
        assert!(
            !manifest.contains("\"source_snapshot\""),
            "child session captured sources: {manifest}"
        );
        assert!(!run_dir.join("sources").exists());
    }
    assert_eq!(children, 2, "both isolated child sessions ran");
}

#[test]
fn env_opt_in_enables_capture_and_bad_values_fail_closed() {
    let _guard = env_lock();
    let root = project("env-opt-in", None, DETERMINISTIC_MAIN);
    std::env::set_var("SEMA_DEBUG_SOURCE", "1");
    let run_dir = run(&root);
    std::env::remove_var("SEMA_DEBUG_SOURCE");
    assert!(run_dir.join("sources/index.json").is_file());
    assert!(fs::read_to_string(run_dir.join("manifest.json"))
        .unwrap()
        .contains("\"source_snapshot\""));

    // Unsupported values are loud errors, never a silent no-op.
    let bad = project("env-bad", None, DETERMINISTIC_MAIN);
    std::env::set_var("SEMA_DEBUG_SOURCE", "yes");
    let error = sema_runtime::run_project(&bad).err().expect("bad env value");
    std::env::remove_var("SEMA_DEBUG_SOURCE");
    assert!(error.contains("SEMA_DEBUG_SOURCE"), "{error}");

    // "0" behaves exactly like unset.
    let off = project("env-off", None, DETERMINISTIC_MAIN);
    std::env::set_var("SEMA_DEBUG_SOURCE", "0");
    let run_dir = run(&off);
    std::env::remove_var("SEMA_DEBUG_SOURCE");
    assert!(!run_dir.join("sources").exists());
}

#[test]
fn assurance_mutants_never_capture_even_with_opt_in() {
    let _guard = env_lock();
    let root = project(
        "mutants",
        Some("[journal]\nsource_capture = true\n"),
        concat!(
            "def add(a: int, b: int) -> int !{}:\n    return a + b\n",
            "def main() -> int !{}:\n    return add(1, 2)\n",
            "test \"add\":\n    check add(1, 2) == 3\n",
        ),
    );
    let report = sema_runtime::run_assure(&root, "gold").expect("assure gold");
    assert!(report.mutation.is_some(), "gold grade ran mutants");
    let runs_dir = root.join(".sema/runs");
    let mut run_dirs = 0;
    for entry in fs::read_dir(&runs_dir).unwrap().flatten() {
        let run_dir = entry.path();
        if !run_dir.is_dir() {
            continue;
        }
        run_dirs += 1;
        let manifest = fs::read_to_string(run_dir.join("manifest.json")).unwrap();
        assert!(
            !manifest.contains("\"source_snapshot\""),
            "assurance interpreter captured sources: {}",
            run_dir.display()
        );
        assert!(!run_dir.join("sources").exists());
    }
    assert!(run_dirs >= 2, "suite plus at least one mutant: {run_dirs}");
}

#[test]
fn capture_bounds_are_preflighted_and_scoped_to_the_opt_in() {
    let _guard = env_lock();
    // 1,020 project modules load fine, but with 11 embedded stdlib modules the
    // snapshot exceeds its 1,024-entry cap during preflight.
    let build = |label: &str, config: Option<&str>| {
        let root = project(label, config, "def main() -> int:\n    return 1\n");
        for index in 0..1_019 {
            fs::write(
                root.join(format!("src/mod_{index:04}.sema")),
                format!("def helper_{index}() -> int:\n    return {index}\n"),
            )
            .unwrap();
        }
        root
    };
    let bounded = build("bounds-on", Some("[journal]\nsource_capture = true\n"));
    let error = sema_runtime::run_project(&bounded)
        .err()
        .expect("bounded capture load");
    assert!(error.contains("1024-module limit"), "{error}");
    // The failed load still published loud evidence — without any sources.
    let failure_run = fs::read_dir(bounded.join(".sema/runs"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.is_dir())
        .expect("failure evidence run dir");
    assert!(fs::read_to_string(failure_run.join("journal.jsonl"))
        .unwrap()
        .contains("\"kind\":\"load.error\""));
    assert!(!failure_run.join("sources").exists());

    // The identical project without the opt-in runs: the bound is capture work.
    let unbounded = build("bounds-off", None);
    sema_runtime::run_project(&unbounded).expect("capture-off run");
}

#[cfg(unix)]
#[test]
fn capture_artifacts_keep_their_creation_time_private_modes() {
    use std::os::unix::fs::PermissionsExt;

    let _guard = env_lock();
    let root = project(
        "modes",
        Some("[journal]\nsource_capture = true\n"),
        DETERMINISTIC_MAIN,
    );
    let run_dir = run(&root);
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&run_dir), 0o700, "run dir");
    assert_eq!(mode(&run_dir.join("sources")), 0o700, "sources dir");
    for file in ["manifest.json", "journal.jsonl", "sources/index.json"] {
        assert_eq!(mode(&run_dir.join(file)), 0o600, "{file}");
    }
    for entry in fs::read_dir(run_dir.join("sources")).unwrap().flatten() {
        assert_eq!(mode(&entry.path()) & 0o077, 0, "{:?}", entry.path());
    }
}

#[test]
fn tampering_with_pinned_bytes_is_a_typed_validation_failure() {
    let _guard = env_lock();
    let root = project(
        "tamper",
        Some("[journal]\nsource_capture = true\n"),
        DETERMINISTIC_MAIN,
    );
    let run_dir = run(&root);
    sema_runtime::run_evidence_digest(&run_dir).expect("pristine run validates");

    // Flip one byte of one pinned source (same length, fresh content).
    let source_path = fs::read_dir(run_dir.join("sources"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.extension().is_some_and(|extension| extension == "sema")
                && fs::read_to_string(path)
                    .is_ok_and(|content| content.contains("check 1 + 1 == 2"))
        })
        .expect("captured main module");
    let pristine = fs::read(&source_path).unwrap();
    let mut tampered = pristine.clone();
    let position = tampered
        .iter()
        .position(|byte| *byte == b'2')
        .expect("digit byte");
    tampered[position] = b'3';
    fs::write(&source_path, &tampered).unwrap();
    let error = sema_runtime::run_evidence_digest(&run_dir).unwrap_err();
    assert!(
        error.contains("source.content_changed") || error.contains("pinned SHA-256"),
        "typed tamper failure, got: {error}"
    );

    // Restore and re-validate, then tamper with the index instead.
    fs::write(&source_path, &pristine).unwrap();
    sema_runtime::run_evidence_digest(&run_dir).expect("restored run validates");
    let index_path = run_dir.join("sources/index.json");
    let index = fs::read(&index_path).unwrap();
    let mut broken = index.clone();
    let position = broken
        .iter()
        .position(|byte| *byte == b':')
        .expect("index byte");
    broken[position] = b';';
    fs::write(&index_path, &broken).unwrap();
    let error = sema_runtime::run_evidence_digest(&run_dir).unwrap_err();
    assert!(
        error.contains("source.content_changed") || error.contains("pinned SHA-256"),
        "typed index tamper failure, got: {error}"
    );
}

#[test]
fn replay_digests_match_across_reruns_and_diverge_on_source_change() {
    let _guard = env_lock();
    let root = project(
        "replay",
        Some("[journal]\nsource_capture = true\n"),
        DETERMINISTIC_MAIN,
    );
    let first = sema_runtime::run_evidence_digest(&run(&root)).unwrap();
    let second = sema_runtime::run_evidence_digest(&run(&root)).unwrap();
    assert_eq!(first.digest, second.digest, "same-seed replay digest");
    assert_eq!(first.event_count, second.event_count);
    assert_eq!(first.source_set_digest, second.source_set_digest);

    // The public comparison API: baseline vs a fresh re-execution.
    let baseline_dir = sema_runtime::latest_debug_run(&root).unwrap();
    let comparison = sema_runtime::replay_project_against(&root, &baseline_dir).unwrap();
    assert!(comparison.matches(), "deterministic replay matches");

    // A source modification (journaled `check` expression changes AND the
    // pinned source-set digest changes) must diverge.
    fs::write(
        root.join("src/main.sema"),
        "def main() -> int:\n    check 2 + 0 == 2\n    return 2\n",
    )
    .unwrap();
    let comparison = sema_runtime::replay_project_against(&root, &baseline_dir).unwrap();
    assert!(!comparison.matches(), "modified source must diverge");
    assert_ne!(
        comparison.baseline.source_set_digest, comparison.replay.source_set_digest,
        "content-derived source set diverges"
    );
}
