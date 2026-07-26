//! Pinned LangGraph parity for the orchestrator-worker example.
//!
//! The Python oracle (`examples/langgraph-orchestrator-worker/reference/
//! oracle.py`) imports and executes `langgraph==1.2.9` + `langchain-core==
//! 1.4.9`: reducer-backed state, dynamic `Send` dispatch, `InMemorySaver`
//! checkpoints, node caching, one retried worker with its failed write rolled
//! back, a typed approval `interrupt()`/`Command(resume=..)` flow, and
//! replay/fork from a historical checkpoint. This test executes that oracle
//! under the interpreter an operator names, executes the Sema fixture across
//! the same scenario matrix, and compares canonical final state, canonical
//! worker event sequences, and counters.
//!
//! There is no compiled-in interpreter path: an unconfigured machine SKIPS
//! with a printed cause, a configured-but-unusable interpreter FAILS loudly
//! naming itself and the Python error, and `SEMA_REQUIRE_PYTHON_PARITY=1`
//! refuses the skip. See `tests/common/mod.rs`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sema_runtime::{encode_json, parse_json, Value};

#[macro_use]
mod common;

const SOURCE: &str = include_str!("../../../examples/langgraph-orchestrator-worker/src/main.sema");
const CONFIG: &str = include_str!("../../../examples/langgraph-orchestrator-worker/sema.toml");
const PINNED_LANGGRAPH: &str = "1.2.9";
const PINNED_LANGCHAIN_CORE: &str = "1.4.9";
const TOPIC: &str = "Reliable agent workflows";
const FLAKY_SECTION: usize = 1;
// --- fixture constants mirrored from src/main.sema and reference/oracle.py --

fn plan_sections(count: usize, forked: bool) -> Vec<String> {
    if count == 3 {
        let middle = if forked { "Results" } else { "Methods" };
        return vec![
            format!("Context: {TOPIC}"),
            format!("{middle}: {TOPIC}"),
            format!("Risks: {TOPIC}"),
        ];
    }
    (0..count).map(|i| format!("Part {i}: {TOPIC}")).collect()
}

// --- project scaffolding -----------------------------------------------------

fn project(scenario: &str) -> PathBuf {
    let source = SOURCE.replace(
        "SCENARIO = \"matrix00\"",
        &format!("SCENARIO = \"{scenario}\""),
    );
    assert_eq!(
        source.len(),
        SOURCE.len(),
        "scenario spellings keep spans stable"
    );
    let root = common::fixture_root("langgraph-parity");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    fs::write(root.join("sema.toml"), CONFIG).unwrap();
    root
}

fn swap_scenario(root: &Path, from: &str, to: &str) {
    let path = root.join("src/main.sema");
    let text = fs::read_to_string(&path).unwrap();
    let swapped = text.replace(
        &format!("SCENARIO = \"{from}\""),
        &format!("SCENARIO = \"{to}\""),
    );
    assert_ne!(swapped, text, "scenario `{from}` present");
    assert_eq!(swapped.len(), text.len(), "spans stay stable");
    fs::write(path, swapped).unwrap();
}

fn fork_plan(root: &Path) {
    let path = root.join("src/main.sema");
    let text = fs::read_to_string(&path).unwrap();
    let forked = text.replace("\"Methods: \" + topic", "\"Results: \" + topic");
    assert_ne!(forked, text, "plan edit applies");
    assert_eq!(forked.len(), text.len(), "spans stay stable");
    fs::write(path, forked).unwrap();
}

// --- oracle ------------------------------------------------------------------

/// Area override naming this gate's interpreter; falls back to `SEMA_PYTHON`.
const LANGGRAPH_PYTHON_VAR: &str = "SEMA_LANGGRAPH_PYTHON";

/// The variable that selected the bound interpreter, asked of the same
/// resolver that chose it so a failure cites the operator's actual decision
/// rather than re-deriving the precedence rule here.
fn selecting_var() -> &'static str {
    match common::oracle_python(Some(LANGGRAPH_PYTHON_VAR)) {
        common::OracleChoice::Configured { variable, .. } => variable,
        // Callers only run after `oracle_or_skip!` bound an interpreter.
        common::OracleChoice::Unconfigured { .. } => unreachable!("interpreter already bound"),
    }
}

/// Execute the pinned LangGraph oracle under the one authorized interpreter.
///
/// An unavailable pin is never a reason to look elsewhere: the operator named
/// this interpreter, so a failure here means *it* is unusable and the gate
/// must say so rather than silently degrade.
fn oracle_document(python: &Path) -> Value {
    let oracle = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/langgraph-orchestrator-worker/reference/oracle.py");
    let origin = common::oracle_origin(python.as_os_str(), selecting_var());
    let output = Command::new(python)
        .arg(&oracle)
        .output()
        .unwrap_or_else(|error| panic!("LangGraph oracle spawn failed: {origin}: {error}"));
    if output.status.success() {
        let stdout = String::from_utf8(output.stdout).expect("oracle emits UTF-8");
        return parse_json(stdout.trim()).expect("oracle emits canonical JSON");
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("ModuleNotFoundError")
        || stderr.contains("No module named")
        || stderr.contains("pinned oracle mismatch")
    {
        panic!(
            "oracle interpreter lacks pinned langgraph=={PINNED_LANGGRAPH} \
             langchain-core=={PINNED_LANGCHAIN_CORE}: {origin}\n{stderr}"
        );
    }
    panic!("LangGraph oracle failed: {origin}\n{stderr}");
}

// --- canonical-value helpers ---------------------------------------------------

fn field(value: &Value, key: &str) -> Value {
    match value {
        Value::Dict(dict) => dict
            .borrow()
            .get(key)
            .cloned()
            .unwrap_or_else(|| panic!("missing field `{key}`")),
        other => panic!("expected dict with `{key}`, got {}", other.type_name()),
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::Str(text) => text.as_str().to_string(),
        other => panic!("expected string, got {}", other.type_name()),
    }
}

/// One canonical encoder for both sides: parse -> encode gives compact,
/// key-sorted JSON regardless of the producer's formatting.
fn canon(value: &Value) -> String {
    encode_json(value).expect("canonical JSON encodes")
}

// --- Sema-side canonical derivation -------------------------------------------

#[derive(Debug, Default)]
struct Segment {
    executed: Vec<String>,
    failed: Vec<String>,
    reused: Vec<String>,
    finished: String,
}

/// Split the run journal into per-process segments (fresh run, then one per
/// resume) and classify every agent leaf in each segment.
fn journal_segments(root: &Path, run_id: &str) -> Vec<Segment> {
    let journal_dir = root.join(".sema/runs").join(run_id).join("journal");
    let mut files: Vec<_> = fs::read_dir(&journal_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    files.sort();
    let mut lines = String::new();
    for file in files {
        lines.push_str(&fs::read_to_string(file).unwrap());
    }
    let mut segments: Vec<Segment> = Vec::new();
    for line in lines.lines() {
        let event = parse_json(line).expect("journal line is JSON");
        let kind = text(&field(&event, "kind"));
        match kind.as_str() {
            "circuit.started" => segments.push(Segment::default()),
            "work.started" => {
                let segment = segments.last_mut().expect("started inside a run");
                segment.executed.push(text(&field(&event, "key")));
            }
            "work.failed" => {
                let segment = segments.last_mut().expect("failure inside a run");
                let key = text(&field(&event, "key"));
                segment.executed.retain(|started| started != &key);
                segment.failed.push(key);
            }
            "work.memo_hit" => {
                let segment = segments.last_mut().expect("memo hit inside a run");
                segment.reused.push(text(&field(&event, "key")));
            }
            "circuit.finished" => {
                let segment = segments.last_mut().expect("finish inside a run");
                segment.finished = text(&field(&event, "status"));
            }
            _ => {}
        }
    }
    segments
}

/// Resolve a completed leaf's section index through its durable memo value.
fn section_of(root: &Path, run_id: &str, key: &str, plan: &[String]) -> usize {
    let memo = root
        .join(".sema/runs")
        .join(run_id)
        .join("memos")
        .join(format!("{key}.json"));
    let value = parse_json(fs::read_to_string(&memo).unwrap().trim())
        .unwrap_or_else(|error| panic!("memo {key} parses: {error}"));
    let drafted = text(&value);
    plan.iter()
        .position(|section| format!("drafted:{section}") == drafted)
        .unwrap_or_else(|| panic!("memo `{drafted}` maps to a planned section"))
}

/// Canonical event sequence for one Sema run segment, in the shared
/// vocabulary: plan marker, per-section worker outcomes sorted by
/// (section, attempt), join marker, optional approval marker.
fn sema_events(
    root: &Path,
    run_id: &str,
    segment: &Segment,
    plan: &[String],
    approval: Option<(&str, &str)>,
) -> String {
    assert_eq!(segment.finished, "complete", "circuit run completes");
    let mut workers: Vec<(usize, u64, String)> = Vec::new();
    for key in &segment.reused {
        let section = section_of(root, run_id, key, plan);
        workers.push((
            section,
            0,
            format!(
            "{{\"attempt\":0,\"outcome\":\"reused\",\"phase\":\"worker\",\"section\":{section}}}"
        ),
        ));
    }
    let failed_sections: Vec<usize> = segment.failed.iter().map(|_| FLAKY_SECTION).collect();
    for section in &failed_sections {
        workers.push((
            *section,
            1,
            format!(
            "{{\"attempt\":1,\"outcome\":\"failed\",\"phase\":\"worker\",\"section\":{section}}}"
        ),
        ));
    }
    for key in &segment.executed {
        let section = section_of(root, run_id, key, plan);
        let attempt = 1 + failed_sections
            .iter()
            .filter(|failed| **failed == section)
            .count() as u64;
        workers.push((section, attempt, format!(
            "{{\"attempt\":{attempt},\"outcome\":\"executed\",\"phase\":\"worker\",\"section\":{section}}}"
        )));
    }
    workers.sort();
    let mut events = Vec::new();
    events.push(format!("{{\"count\":{},\"phase\":\"plan\"}}", plan.len()));
    events.extend(workers.into_iter().map(|(_, _, event)| event));
    events.push(format!("{{\"count\":{},\"phase\":\"join\"}}", plan.len()));
    if let Some((action, summary)) = approval {
        events.push(format!(
            "{{\"action\":\"{action}\",\"phase\":\"approval\",\"summary\":\"{summary}\"}}"
        ));
    }
    format!("[{}]", events.join(","))
}

// --- comparison ----------------------------------------------------------------

fn oracle_scenario(oracle: &Value, name: &str) -> Value {
    field(&field(oracle, "scenarios"), name)
}

/// Compare one Sema run against one oracle scenario: canonical final state,
/// counters, and the canonical event sequence.
#[allow(clippy::too_many_arguments)]
fn assert_parity(
    label: &str,
    oracle: &Value,
    scenario: &str,
    sema_record: &Value,
    root: &Path,
    run_id: &str,
    segment: &Segment,
    plan: &[String],
    approval: Option<(&str, &str)>,
) {
    let upstream = oracle_scenario(oracle, scenario);
    assert_eq!(
        canon(&field(&upstream, "final")),
        canon(&field(sema_record, "final")),
        "{label}: canonical final state"
    );
    assert_eq!(
        canon(&field(&upstream, "counters")),
        canon(&field(sema_record, "counters")),
        "{label}: canonical counters"
    );
    let expected_events = canon(&field(&upstream, "events"));
    let actual_events = canon(
        &parse_json(&sema_events(root, run_id, segment, plan, approval))
            .expect("sema events encode"),
    );
    assert_eq!(expected_events, actual_events, "{label}: canonical events");
}

fn run_record(root: &Path) -> Value {
    let outcome = sema_runtime::run_project(root).unwrap();
    parse_json(&outcome.main_result.display()).expect("fixture emits canonical JSON")
}

fn fork_record(root: &Path, run_id: &str) -> (Value, String) {
    let before = sema_runtime::list_circuit_runs(root)
        .unwrap()
        .into_iter()
        .collect::<BTreeSet<_>>();
    let checkpoint = sema_runtime::list_circuit_checkpoints(root, run_id)
        .unwrap()
        .pop()
        .expect("completed circuit publishes a checkpoint");
    let outcome = sema_runtime::fork_circuit_project(root, run_id, &checkpoint.key).unwrap();
    let after = sema_runtime::list_circuit_runs(root)
        .unwrap()
        .into_iter()
        .collect::<BTreeSet<_>>();
    let mut added = after.difference(&before);
    let forked_run_id = added
        .next()
        .expect("fork publishes one circuit run")
        .clone();
    assert!(
        added.next().is_none(),
        "fork publishes exactly one circuit run"
    );
    (
        parse_json(&outcome.main_result.display()).expect("fixture emits canonical JSON"),
        forked_run_id,
    )
}

fn only_run(root: &Path) -> String {
    let mut runs = sema_runtime::list_circuit_runs(root).unwrap();
    assert_eq!(
        runs.len(),
        1,
        "single-scenario processes own one circuit run"
    );
    runs.pop().unwrap()
}

fn manifest_field(text: &str, name: &str) -> Option<String> {
    let prefix = format!("\"{name}\":\"");
    let value = text.get(text.find(&prefix)? + prefix.len()..)?;
    Some(value.get(..value.find('"')?)?.to_string())
}

fn manifests(root: &Path) -> Vec<String> {
    fs::read_dir(root.join(".sema/runs"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path().join("manifest.json"))
        .filter(|path| path.is_file())
        .map(|path| fs::read_to_string(path).unwrap())
        .collect()
}

// --- the gate --------------------------------------------------------------------

#[test]
fn pinned_langgraph_oracle_and_sema_circuits_agree() {
    // `&[]` modules: reference/oracle.py self-reports its pinned-package
    // state, so the preflight only has to prove the interpreter runs at all.
    let python = PathBuf::from(oracle_or_skip!(Some(LANGGRAPH_PYTHON_VAR), &[]));
    let oracle = oracle_document(&python);

    // The oracle must have EXECUTED the pinned upstream, not modeled it.
    let meta = field(&oracle, "oracle");
    assert_eq!(text(&field(&meta, "framework")), "langgraph");
    assert!(
        matches!(field(&meta, "executes_langgraph"), Value::Bool(true)),
        "oracle executes LangGraph"
    );
    assert_eq!(
        text(&field(&meta, "langgraph")),
        PINNED_LANGGRAPH,
        "pinned langgraph version"
    );
    assert_eq!(
        text(&field(&meta, "langchain_core")),
        PINNED_LANGCHAIN_CORE,
        "pinned langchain-core version"
    );

    // Fan-out parity at 1/3/16/64 dynamic workers.
    for count in [1usize, 3, 16, 64] {
        let scenario = format!("fanout{count:02}");
        let root = project(&scenario);
        let record = run_record(&root);
        let run_id = only_run(&root);
        let plan = plan_sections(count, false);
        let segments = journal_segments(&root, &run_id);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].executed.len(), count);
        assert!(segments[0].failed.is_empty() && segments[0].reused.is_empty());
        assert_parity(
            &scenario,
            &oracle,
            &format!("fanout_{count}"),
            &record,
            &root,
            &run_id,
            &segments[0],
            &plan,
            None,
        );
    }

    // Retry with rollback: the flaky worker fails once (typed contract
    // violation), the failed leaf commits nothing, and the retry write is the
    // only entry for that section.
    let root = project("retry000");
    let record = run_record(&root);
    let run_id = only_run(&root);
    let plan = plan_sections(3, false);
    let segments = journal_segments(&root, &run_id);
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0].failed.len(), 1, "exactly one failed attempt");
    assert_eq!(segments[0].executed.len(), 3, "three successful writes");
    let failed_key = &segments[0].failed[0];
    assert!(
        !root
            .join(".sema/runs")
            .join(&run_id)
            .join("memos")
            .join(format!("{failed_key}.json"))
            .exists(),
        "failed attempt's write rolled back (no memo committed)"
    );
    assert_parity(
        "retry000",
        &oracle,
        "retry_rollback",
        &record,
        &root,
        &run_id,
        &segments[0],
        &plan,
        None,
    );

    // Replay and selective fork use the immutable terminal run's final
    // checkpoint. Each replay gets a fresh durable identity while seeding the
    // completed source memos.
    let root = project("fanout03");
    let fresh = run_record(&root);
    let run_id = only_run(&root);
    let plan = plan_sections(3, false);
    {
        let segments = journal_segments(&root, &run_id);
        assert_parity(
            "fanout03/fresh",
            &oracle,
            "fanout_3",
            &fresh,
            &root,
            &run_id,
            &segments[0],
            &plan,
            None,
        );
    }
    let root_manifest_children = manifests(&root)
        .iter()
        .filter_map(|manifest| manifest_field(manifest, "track_id"))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        root_manifest_children.len(),
        3,
        "parallel workers keep distinct durable identities"
    );

    let (replay, replay_run_id) = fork_record(&root, &run_id);
    {
        let segments = journal_segments(&root, &replay_run_id);
        assert_eq!(segments.len(), 1);
        assert!(
            segments[0].executed.is_empty(),
            "replay executes no workers"
        );
        assert_eq!(segments[0].reused.len(), 3);
        assert_parity(
            "replay",
            &oracle,
            "replay",
            &replay,
            &root,
            &replay_run_id,
            &segments[0],
            &plan,
            None,
        );
    }

    fork_plan(&root);
    let (forked, forked_run_id) = fork_record(&root, &run_id);
    {
        let plan = plan_sections(3, true);
        let segments = journal_segments(&root, &forked_run_id);
        assert_eq!(segments.len(), 1);
        assert_eq!(
            segments[0].executed.len(),
            1,
            "only the modified section re-executes"
        );
        assert_eq!(segments[0].reused.len(), 2);
        assert_parity(
            "fork",
            &oracle,
            "fork_selective",
            &forked,
            &root,
            &forked_run_id,
            &segments[0],
            &plan,
            None,
        );
    }

    // Typed approval parity: phase one returns a typed pending outcome. Phase
    // two forks the immutable terminal checkpoint with the decision as typed
    // input and reuses every worker leaf.
    let root = project("approve0");
    let request = run_record(&root);
    let run_id = only_run(&root);
    let upstream_request = oracle_scenario(&oracle, "approval_request");
    let summary = text(&field(
        &field(&upstream_request, "interrupt_payload"),
        "summary",
    ));
    assert_eq!(
        canon(&field(&request, "interrupt")),
        canon(&field(&upstream_request, "interrupt_payload")),
        "typed interrupt payload"
    );
    {
        let segments = journal_segments(&root, &run_id);
        assert_eq!(segments.len(), 1);
        assert_parity(
            "approval/request",
            &oracle,
            "approval_request",
            &request,
            &root,
            &run_id,
            &segments[0],
            &plan,
            Some(("requested", &summary)),
        );
    }
    swap_scenario(&root, "approve0", "approve1");
    let (resumed, resumed_run_id) = fork_record(&root, &run_id);
    {
        let segments = journal_segments(&root, &resumed_run_id);
        assert_eq!(segments.len(), 1);
        assert!(
            segments[0].executed.is_empty(),
            "approval fork executes no workers"
        );
        assert_eq!(segments[0].reused.len(), 3);
        assert_parity(
            "approval/resume",
            &oracle,
            "approval_resume",
            &resumed,
            &root,
            &resumed_run_id,
            &segments[0],
            &plan,
            Some(("resumed", &summary)),
        );
    }
}
