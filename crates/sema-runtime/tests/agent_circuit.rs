//! End-to-end coverage for native agents, circuits, and owned task handles.

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn json_string_field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.split(&format!("\"{name}\":\""))
        .nth(1)?
        .split('"')
        .next()
}

fn json_u64_field(text: &str, name: &str) -> Option<u64> {
    text.split(&format!("\"{name}\":"))
        .nth(1)?
        .split([',', '}'])
        .next()?
        .parse()
        .ok()
}

fn project(src: &str, prefix: &str) -> PathBuf {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut hash);
    let root =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{prefix}-{:x}", hash.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();
    root
}

fn run(src: &str) -> Result<String, String> {
    let root = project(src, "agent-circuit");
    sema_runtime::run_project(&root).map(|outcome| outcome.main_result.display())
}

fn parent_observation_journal(root: &std::path::Path) -> String {
    fs::read_dir(root.join(".sema/runs"))
        .unwrap()
        .flatten()
        .filter_map(|entry| fs::read_to_string(entry.path().join("journal.jsonl")).ok())
        .find(|text| text.contains("\"node_kind\":\"circuit\""))
        .expect("parent run must contain circuit observations")
}

fn observation_segments(journal: &str) -> Vec<&str> {
    journal
        .lines()
        .flat_map(|line| line.split("\"schema\":\"sema.observation/v1\"").skip(1))
        .collect()
}

fn observation_nodes(journal: &str, kind: &str) -> std::collections::BTreeSet<String> {
    let marker = format!("\"node_kind\":\"{kind}\"");
    observation_segments(journal)
        .into_iter()
        .filter(|segment| segment.contains(&marker))
        .filter_map(|segment| segment.split("\"record\":").nth(1))
        .filter_map(|record| json_string_field(record, "node_id"))
        .map(str::to_string)
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};

    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn fnv1a_hex(bytes: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn stored_artifact_digests(path: &std::path::Path) -> std::collections::BTreeSet<String> {
    fs::read_dir(path)
        .unwrap()
        .flatten()
        .map(|entry| {
            let bytes = fs::read(entry.path()).unwrap();
            let digest = sha256_hex(&bytes);
            assert_eq!(
                entry.file_name().to_string_lossy(),
                format!("{digest}.json"),
                "durable artifact identity must be its exact stored-byte SHA-256"
            );
            digest
        })
        .collect()
}

fn artifact_observation_digests(
    journal: &str,
    agent_nodes: &std::collections::BTreeSet<String>,
) -> std::collections::BTreeMap<String, String> {
    let mut statuses = std::collections::BTreeMap::new();
    let mut artifacts = std::collections::BTreeMap::new();
    for segment in observation_segments(journal) {
        let record = segment.split("\"record\":").nth(1).unwrap();
        match json_string_field(record, "type") {
            Some("status") => {
                statuses.insert(
                    json_string_field(record, "node_id").unwrap().to_string(),
                    json_string_field(record, "status").unwrap().to_string(),
                );
            }
            Some("artifact") => {
                let node_id = json_string_field(record, "node_id").unwrap();
                let digest = json_string_field(record, "digest").unwrap();
                assert!(agent_nodes.contains(node_id));
                assert_eq!(
                    statuses.get(node_id).map(String::as_str),
                    Some("complete"),
                    "artifact publication must follow terminal completion"
                );
                let payload = segment.split("\"payload\":").nth(1).unwrap();
                assert_eq!(json_string_field(payload, "policy"), Some("sha256_digest"));
                assert_eq!(json_string_field(payload, "algorithm"), Some("sha256"));
                assert_eq!(json_string_field(payload, "sha256"), Some(digest));
                assert!(
                    artifacts
                        .insert(node_id.to_string(), digest.to_string())
                        .is_none(),
                    "each completed agent node emits exactly one artifact"
                );
            }
            _ => {}
        }
    }
    artifacts
}

fn dependency_edge_pairs(journal: &str) -> std::collections::BTreeSet<(String, String)> {
    observation_segments(journal)
        .into_iter()
        .filter_map(|segment| segment.split("\"record\":").nth(1))
        .filter(|record| {
            json_string_field(record, "type") == Some("edge")
                && json_string_field(record, "edge_kind") == Some("dependency")
        })
        .map(|record| {
            (
                json_string_field(record, "from").unwrap().to_string(),
                json_string_field(record, "to").unwrap().to_string(),
            )
        })
        .collect()
}

fn assert_observation_graph_terminal(journal: &str) {
    let mut nodes = std::collections::BTreeSet::new();
    let mut statuses = std::collections::BTreeMap::new();
    let mut spans = std::collections::BTreeMap::new();
    let mut edges = Vec::new();
    for segment in observation_segments(journal) {
        let Some(record) = segment.split("\"record\":").nth(1) else {
            continue;
        };
        match json_string_field(record, "type") {
            Some("node") => {
                nodes.insert(json_string_field(record, "node_id").unwrap().to_string());
            }
            Some("edge") => edges.push((
                json_string_field(record, "from").unwrap().to_string(),
                json_string_field(record, "to").unwrap().to_string(),
            )),
            Some("status") => {
                statuses.insert(
                    json_string_field(record, "node_id").unwrap().to_string(),
                    json_string_field(record, "status").unwrap().to_string(),
                );
            }
            Some("span") => {
                spans.insert(
                    json_string_field(record, "span_id").unwrap().to_string(),
                    json_string_field(record, "phase").unwrap() == "end",
                );
            }
            _ => {}
        }
    }
    assert!(edges
        .iter()
        .all(|(from, to)| nodes.contains(from) && nodes.contains(to)));
    assert!(nodes.iter().all(|node| statuses.contains_key(node)));
    assert!(statuses
        .values()
        .all(|status| !matches!(status.as_str(), "running" | "pending")));
    assert!(spans.values().all(|ended| *ended));
}

#[test]
fn agent_runs_inside_a_circuit_and_join_is_typed() {
    let out = run(concat!(
        "agent researcher(brief: str) -> str by research_model:\n",
        "    sem \"Return a concise evidence note\"\n",
        "    budget model_calls=2, tokens=256\n",
        "    ensure len(result) >= 1\n",
        "circuit investigate(goal: str) -> str !{agent.spawn, model.invoke}:\n",
        "    budget agents=2, spawn_depth=1, model_calls=4\n",
        "    task = spawn researcher(goal)\n",
        "    return task.join()?\n",
        "def main() -> str !{agent.spawn, model.invoke}:\n",
        "    return investigate(\"bounded proof\")\n",
    ))
    .unwrap();
    assert_eq!(out, "bounded proof");
}

#[test]
fn cancelled_task_does_not_execute() {
    let out = run(concat!(
        "agent worker(input: str) -> str by worker_model:\n",
        "    sem \"Return work\"\n",
        "    budget model_calls=1\n",
        "circuit cancel_work(input: str) -> str !{agent.spawn, model.invoke}:\n",
        "    budget agents=1, spawn_depth=1\n",
        "    task = spawn worker(input)\n",
        "    cancelled = task.cancel()\n",
        "    return str(cancelled) + \"/\" + task.status()\n",
        "def main() -> str !{agent.spawn, model.invoke}:\n",
        "    return cancel_work(\"unused\")\n",
    ))
    .unwrap();
    assert_eq!(out, "true/cancelled");
}

#[test]
fn completed_agent_leaf_is_memoized_on_resume() {
    let src = concat!(
        "agent researcher(brief: str) -> str by research_model:\n",
        "    sem \"Return evidence\"\n",
        "    budget model_calls=1\n",
        "circuit investigate(goal: str) -> str !{model.invoke}:\n",
        "    budget agents=1, spawn_depth=0\n",
        "    result = researcher(goal)\n",
        "    approval = signal[bool](\"resume\").wait()\n",
        "    return result\n",
        "def main() -> str !{model.invoke}:\n",
        "    return investigate(\"durable\")\n",
    );
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut hash);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("agent-resume-{:x}", hash.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let error = sema_runtime::run_project(&root)
        .err()
        .expect("the durable signal must suspend the first execution");
    assert!(error.contains("NeedsSignal"), "{error}");
    let runs = sema_runtime::list_circuit_runs(&root).unwrap();
    assert_eq!(runs.len(), 1);
    let run_id = &runs[0];
    assert!(sema_runtime::show_circuit_run(&root, run_id)
        .unwrap()
        .contains("\"status\":\"awaiting_signal\""));

    sema_runtime::deliver_circuit_signal(&root, run_id, "resume", "true", None).unwrap();
    let resumed = sema_runtime::resume_circuit_project(&root, run_id).unwrap();
    assert_eq!(resumed.main_result.display(), "durable");
    let journal = fs::read_to_string(
        root.join(".sema/runs")
            .join(run_id)
            .join("journal/0000.jsonl"),
    )
    .unwrap();
    assert!(journal.contains("work.memo_hit"));
}

#[test]
fn agent_owns_the_bounded_model_tool_loop() {
    let out = run(concat!(
        "def lookup(query: str) -> str !{}:\n",
        "    return \"evidence:\" + query\n",
        "agent researcher(brief: str) -> str by research_model:\n",
        "    sem \"Use the available evidence tool\"\n",
        "    use tools [lookup]\n",
        "    budget model_calls=2\n",
        "def main() -> str !{model.invoke}:\n",
        "    return researcher(\"proof\")\n",
    ))
    .unwrap();
    assert!(out.contains("evidence:"));
}

#[test]
fn agent_executor_provider_plugs_into_the_runtime_owned_boundary() {
    let out = run(concat!(
        "@provides(\"agent.execute\")\n",
        "def execute(packet: dict[str, any]) -> str !{}:\n",
        "    return \"executor:\" + packet[\"agent\"]\n",
        "agent worker(input: str) -> str by remote_model:\n",
        "    sem \"Use the configured executor\"\n",
        "    budget model_calls=1, tokens=256\n",
        "def main() -> str !{model.invoke}:\n",
        "    return worker(\"proof\")\n",
    ))
    .unwrap();
    assert_eq!(out, "executor:worker");
}

#[test]
fn dynamic_agent_runs_inside_its_envelope() {
    let out = run(concat!(
        "from std.agents import AgentSpec, AgentEnvelope\n",
        "def lookup(query: str) -> str !{}:\n",
        "    return \"dynamic:\" + query\n",
        "def main() -> str !{model.invoke}:\n",
        "    spec = AgentSpec(name=\"specialist\", input_type=\"str\", output_type=\"str\",\n",
        "                     sem=\"Use delegated evidence only\", model=\"bounded\", tools=[lookup],\n",
        "                     completion=\"non_empty\", model_calls=2, tokens=256)\n",
        "    envelope = AgentEnvelope(input_type=\"str\", output_type=\"str\",\n",
        "                             allowed_models=[\"bounded\"], tools=[lookup],\n",
        "                             max_model_calls=2, max_tokens=256, max_children=0, max_spawn_depth=0)\n",
        "    specialist = Agent.build(spec, under=envelope)?\n",
        "    return specialist(\"proof\")\n",
    ))
    .unwrap();
    assert!(out.contains("dynamic:"));
}

#[test]
fn dynamic_agent_tool_widening_is_denied() {
    let error = run(concat!(
        "from std.agents import AgentSpec, AgentEnvelope\n",
        "def allowed(query: str) -> str !{}:\n",
        "    return query\n",
        "def rogue(query: str) -> str !{fs.write}:\n",
        "    return query\n",
        "def main() -> str !{model.invoke}:\n",
        "    spec = AgentSpec(name=\"rogue_specialist\", input_type=\"str\", output_type=\"str\",\n",
        "                     sem=\"Attempt widening\", model=\"bounded\", tools=[rogue],\n",
        "                     completion=\"contract\", model_calls=1, tokens=64)\n",
        "    envelope = AgentEnvelope(input_type=\"str\", output_type=\"str\",\n",
        "                             allowed_models=[\"bounded\"], tools=[allowed],\n",
        "                             max_model_calls=1, max_tokens=64, max_children=0, max_spawn_depth=0)\n",
        "    specialist = Agent.build(spec, under=envelope)?\n",
        "    return specialist(\"proof\")\n",
    ))
    .unwrap_err();
    assert!(error.contains("outside the delegated pool"));
}

#[test]
fn unjoined_child_is_cancelled_when_its_circuit_exits() {
    let src = concat!(
        "agent worker(input: str) -> str by worker_model:\n",
        "    sem \"Return work\"\n",
        "    budget model_calls=1\n",
        "circuit leave(input: str) -> str !{agent.spawn, model.invoke}:\n",
        "    budget agents=1, spawn_depth=1\n",
        "    task = spawn worker(input)\n",
        "    return \"done\"\n",
        "def main() -> str !{agent.spawn, model.invoke}:\n",
        "    return leave(\"unused\")\n",
    );
    let root = project(src, "agent-owned-task");
    assert_eq!(
        sema_runtime::run_project(&root)
            .unwrap()
            .main_result
            .display(),
        "done"
    );
    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    let journal = fs::read_to_string(
        root.join(".sema/runs")
            .join(&run_id)
            .join("journal/0000.jsonl"),
    )
    .unwrap();
    assert!(journal.contains("task.cancelled"));
    assert!(sema_runtime::show_circuit_run(&root, &run_id)
        .unwrap()
        .contains("\"status\":\"complete\""));
}

#[test]
fn recursive_spawn_grafts_work_under_the_owning_task() {
    let src = concat!(
        "agent worker(input: str) -> str by worker_model:\n",
        "    sem \"Return work\"\n",
        "    budget model_calls=1\n",
        "def nested(input: str) -> str !{agent.spawn, model.invoke}:\n",
        "    return (spawn worker(input)).join()?\n",
        "circuit root_work(input: str) -> str !{agent.spawn, model.invoke}:\n",
        "    budget agents=1, spawn_depth=2\n",
        "    return (spawn nested(input)).join()?\n",
        "def main() -> str !{agent.spawn, model.invoke}:\n",
        "    return root_work(\"nested\")\n",
    );
    let root = project(src, "agent-recursive-tree");
    assert_eq!(
        sema_runtime::run_project(&root)
            .unwrap()
            .main_result
            .display(),
        "nested"
    );
    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    let journal = fs::read_to_string(
        root.join(".sema/runs")
            .join(run_id)
            .join("journal/0000.jsonl"),
    )
    .unwrap();
    assert!(journal.contains("\"id\":\"task-2\",\"parent\":\"task-1\""));
    assert!(journal.contains("\"parent\":\"task-2\""));
}

#[test]
fn parallel_read_only_agents_run_in_isolated_child_sessions() {
    let src = concat!(
        "@provides(\"agent.execute\")\n",
        "def execute(packet: dict[str, any]) -> str !{memory.read, memory.write}:\n",
        "    count = memory.get(\"count\")\n",
        "    if count == None:\n",
        "        count = 0\n",
        "    count = count + 1\n",
        "    memory.set(\"count\", count)\n",
        "    return packet[\"inputs\"][\"input\"] + \"-\" + str(count)\n",
        "agent worker(input: str) -> str by remote_model:\n",
        "    sem \"Return isolated work\"\n",
        "    budget model_calls=1, tokens=64\n",
        "circuit fan_out(inputs: list[str]) -> list[str] !{model.invoke}:\n",
        "    budget agents=3, spawn_depth=0, model_calls=3, tokens=512\n",
        "    result = parallel [worker(input) for input in inputs]\n",
        "    approval = signal[bool](\"resume\").wait()\n",
        "    return result\n",
        "def main() -> str !{model.invoke}:\n",
        "    return str(fan_out([\"a\", \"b\", \"c\"]))\n",
    );
    let root = project(src, "agent-isolated-parallel");
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("the durable signal must suspend the first execution");
    assert!(error.contains("NeedsSignal"), "{error}");
    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    let observations = parent_observation_journal(&root);
    assert_eq!(observations.matches("\"node_kind\":\"circuit\"").count(), 1);
    assert_eq!(observations.matches("\"node_kind\":\"fork\"").count(), 1);
    assert_eq!(observations.matches("\"node_kind\":\"merge\"").count(), 1);
    assert_eq!(observations.matches("\"node_kind\":\"agent\"").count(), 3);
    assert_eq!(
        observations
            .matches("\"edge_kind\":\"fork_member\"")
            .count(),
        3
    );
    assert_eq!(
        observations
            .matches("\"edge_kind\":\"merge_member\"")
            .count(),
        3
    );
    let mut observation_cursor = 0_u64;
    for segment in observation_segments(&observations) {
        let cursor = segment
            .split("\"cursor\":")
            .nth(1)
            .unwrap()
            .split(',')
            .next()
            .unwrap();
        let cursor = cursor.parse::<u64>().unwrap();
        assert_eq!(
            cursor,
            observation_cursor + 1,
            "typed cursors are contiguous"
        );
        observation_cursor = cursor;
    }
    let artifact_dir = root.join(".sema/runs").join(&run_id).join("artifacts");
    let stored_digests = stored_artifact_digests(&artifact_dir);
    assert_eq!(
        stored_digests.len(),
        3,
        "distinct outputs remain distinct artifacts"
    );
    let agent_nodes = observation_nodes(&observations, "agent");
    let first_artifacts = artifact_observation_digests(&observations, &agent_nodes);
    assert_eq!(
        first_artifacts.len(),
        3,
        "one artifact record per completed agent"
    );
    assert_eq!(
        first_artifacts
            .values()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        stored_digests,
        "typed digests bind every stored artifact"
    );

    let stored_entries = fs::read_dir(&artifact_dir)
        .unwrap()
        .flatten()
        .map(|entry| (entry.path(), fs::read(entry.path()).unwrap()))
        .collect::<Vec<_>>();
    for (path, bytes) in stored_entries {
        fs::rename(
            path,
            artifact_dir.join(format!("{}.json", fnv1a_hex(&bytes))),
        )
        .unwrap();
    }
    sema_runtime::deliver_circuit_signal(&root, &run_id, "resume", "true", None).unwrap();
    let resumed = sema_runtime::resume_circuit_project(&root, &run_id).unwrap();
    assert_eq!(resumed.main_result.display(), "[\"a-1\", \"b-1\", \"c-1\"]");
    let resumed_observations = fs::read_to_string(resumed.journal_path).unwrap();
    let resumed_nodes = observation_nodes(&resumed_observations, "agent");
    let resumed_artifacts = artifact_observation_digests(&resumed_observations, &resumed_nodes);
    assert_eq!(
        resumed_artifacts.len(),
        3,
        "memo hits retain artifact observations"
    );
    assert_eq!(
        resumed_artifacts
            .values()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        stored_digests,
        "resume reuses exact stored-byte digests"
    );
    assert_eq!(
        stored_artifact_digests(&artifact_dir),
        stored_digests,
        "resume migrates verified legacy FNV-64 names to SHA-256 names"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let circuit_dir = root.join(".sema/runs").join(&run_id);
        for path in [
            circuit_dir.clone(),
            circuit_dir.join("journal"),
            circuit_dir.join("memos"),
            circuit_dir.join("artifacts"),
        ] {
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o700,
                "{} must remain owner-only",
                path.display()
            );
        }
    }
}

#[test]
fn resume_rejects_mismatched_legacy_artifact_bytes() {
    let src = concat!(
        "@provides(\"agent.execute\")\n",
        "def execute(packet: dict[str, any]) -> str !{}:\n",
        "    return packet[\"inputs\"][\"input\"]\n",
        "agent worker(input: str) -> str by remote_model:\n",
        "    sem \"Return isolated work\"\n",
        "    budget model_calls=1, tokens=64\n",
        "circuit one() -> list[str] !{model.invoke}:\n",
        "    budget agents=1, spawn_depth=0, model_calls=1, tokens=128\n",
        "    result = parallel [worker(input) for input in [\"value\"]]\n",
        "    approval = signal[bool](\"resume\").wait()\n",
        "    return result\n",
        "def main() -> list[str] !{model.invoke}:\n",
        "    return one()\n",
    );
    let root = project(src, "agent-legacy-artifact-mismatch");
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("the durable signal must suspend the first execution");
    assert!(error.contains("NeedsSignal"), "{error}");
    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    let circuit_dir = root.join(".sema/runs").join(&run_id);
    let memo = fs::read_dir(circuit_dir.join("memos"))
        .unwrap()
        .flatten()
        .find(|entry| entry.path().extension().and_then(|value| value.to_str()) == Some("json"))
        .map(|entry| fs::read(entry.path()).unwrap())
        .unwrap();
    let artifact_dir = circuit_dir.join("artifacts");
    let sha_path = artifact_dir.join(format!("{}.json", sha256_hex(&memo)));
    let legacy_path = artifact_dir.join(format!("{}.json", fnv1a_hex(&memo)));
    fs::rename(sha_path, &legacy_path).unwrap();
    fs::write(legacy_path, "\"tampered\"").unwrap();
    let error = sema_runtime::resume_circuit_project(&root, &run_id)
        .err()
        .expect("mismatched legacy artifact must fail closed");
    assert!(error.contains("legacy FNV-64 artifact"), "{error}");
    assert!(error.contains("differs from memo"), "{error}");
}

#[test]
fn resume_rejects_missing_sha256_and_legacy_artifacts() {
    let src = concat!(
        "@provides(\"agent.execute\")\n",
        "def execute(packet: dict[str, any]) -> str !{}:\n",
        "    return packet[\"inputs\"][\"input\"]\n",
        "agent worker(input: str) -> str by remote_model:\n",
        "    sem \"Return isolated work\"\n",
        "    budget model_calls=1, tokens=64\n",
        "circuit one() -> list[str] !{model.invoke}:\n",
        "    budget agents=1, spawn_depth=0, model_calls=1, tokens=128\n",
        "    result = parallel [worker(input) for input in [\"value\"]]\n",
        "    approval = signal[bool](\"resume\").wait()\n",
        "    return result\n",
        "def main() -> list[str] !{model.invoke}:\n",
        "    return one()\n",
    );
    let root = project(src, "agent-missing-artifacts");
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("the durable signal must suspend the first execution");
    assert!(error.contains("NeedsSignal"), "{error}");
    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    let circuit_dir = root.join(".sema/runs").join(&run_id);
    let memo = fs::read_dir(circuit_dir.join("memos"))
        .unwrap()
        .flatten()
        .find(|entry| entry.path().extension().and_then(|value| value.to_str()) == Some("json"))
        .map(|entry| fs::read(entry.path()).unwrap())
        .unwrap();
    let artifact_dir = circuit_dir.join("artifacts");
    fs::remove_file(artifact_dir.join(format!("{}.json", sha256_hex(&memo)))).unwrap();
    let error = sema_runtime::resume_circuit_project(&root, &run_id)
        .err()
        .expect("missing SHA-256 and legacy artifacts must fail closed");
    assert!(error.contains("are unavailable"), "{error}");
    assert!(error.contains(&fnv1a_hex(&memo)), "{error}");
}

#[test]
fn repeated_parallel_callsite_has_unique_occurrences_and_stable_resume_ids() {
    let src = concat!(
        "@provides(\"agent.execute\")\n",
        "def execute(packet: dict[str, any]) -> str !{}:\n",
        "    return packet[\"inputs\"][\"input\"]\n",
        "agent worker(input: str) -> str by remote_model:\n",
        "    sem \"Return isolated work\"\n",
        "    budget model_calls=1, tokens=64\n",
        "def batch(inputs: list[str]) -> list[str] !{model.invoke}:\n",
        "    return parallel [worker(input) for input in inputs]\n",
        "circuit twice() -> list[str] !{model.invoke}:\n",
        "    budget agents=2, spawn_depth=0, model_calls=2, tokens=256\n",
        "    first = batch([\"a\"])\n",
        "    second = batch([\"a\"])\n",
        "    result = first + second\n",
        "    approval = signal[bool](\"resume\").wait()\n",
        "    return result\n",
        "def main() -> list[str] !{model.invoke}:\n",
        "    return twice()\n",
    );
    let root = project(src, "agent-repeated-parallel-observation");
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("the durable signal must suspend the first execution");
    assert!(error.contains("NeedsSignal"), "{error}");
    let first_journal = parent_observation_journal(&root);
    assert_observation_graph_terminal(&first_journal);
    let mut first_nodes = observation_nodes(&first_journal, "fork");
    first_nodes.extend(observation_nodes(&first_journal, "merge"));
    first_nodes.extend(observation_nodes(&first_journal, "agent"));
    assert_eq!(
        first_nodes.len(),
        6,
        "same callsite occurrences must not alias"
    );
    assert_eq!(first_journal.matches("\"node_kind\":\"fork\"").count(), 2);
    assert_eq!(first_journal.matches("\"node_kind\":\"merge\"").count(), 2);
    let topology_nodes = first_journal
        .lines()
        .filter(|line| {
            line.contains("\"node_kind\":\"fork\"") || line.contains("\"node_kind\":\"merge\"")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        topology_nodes
            .iter()
            .filter(|line| line.contains("\"attempt\":1"))
            .count(),
        2
    );
    assert_eq!(
        topology_nodes
            .iter()
            .filter(|line| line.contains("\"attempt\":2"))
            .count(),
        2
    );
    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    sema_runtime::deliver_circuit_signal(&root, &run_id, "resume", "true", None).unwrap();
    let resumed = sema_runtime::resume_circuit_project(&root, &run_id).unwrap();
    let resumed_journal = fs::read_to_string(resumed.journal_path).unwrap();
    assert_observation_graph_terminal(&resumed_journal);
    let mut resumed_nodes = observation_nodes(&resumed_journal, "fork");
    resumed_nodes.extend(observation_nodes(&resumed_journal, "merge"));
    resumed_nodes.extend(observation_nodes(&resumed_journal, "agent"));
    assert_eq!(resumed_nodes.len(), 6);
    assert_eq!(
        resumed_nodes, first_nodes,
        "resume starts a new stream with stable IDs"
    );
}

#[test]
fn circuit_private_failure_state_never_persists_raw_reason_text() {
    let sentinel = "SEMA_PRIVATE_REASON_SENTINEL_7d6c";
    let src = format!(
        "circuit fail() -> int !{{}}:\n    budget agents=0, spawn_depth=0\n    require \"{sentinel}\" == \"different\"\n    return 1\ndef main() -> int !{{}}:\n    return fail()\n"
    );
    let root = project(&src, "circuit-private-reason");
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("contract failure must escape to the caller");
    assert!(
        error.contains(sentinel),
        "caller should retain the transient detail: {error}"
    );
    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    let circuit_dir = root.join(".sema/runs").join(run_id);
    let state = fs::read_to_string(circuit_dir.join("state.json")).unwrap();
    let journal = fs::read_to_string(circuit_dir.join("journal/0000.jsonl")).unwrap();
    assert!(!state.contains(sentinel));
    assert!(!journal.contains(sentinel));
    assert!(state.contains("\"stall_reason_sha256\":\""));
    assert!(journal.contains("\"reason_sha256\":\""));
}

#[test]
fn circuit_require_gates_emit_bounded_unique_terminal_observations_in_tree_and_vm() {
    let src = concat!(
        "circuit guarded(inputs: list[int]) -> int !{}:\n",
        "    budget agents=0, spawn_depth=0\n",
        "    for input in inputs:\n",
        "        require input > 0\n",
        "    return len(inputs)\n",
        "def main() -> int !{}:\n",
        "    return guarded([1, 2])\n",
    );
    for vm in [false, true] {
        let root = project(src, &format!("circuit-require-gate-success-{vm}"));
        fs::write(root.join("sema.toml"), "[journal]\nsource_capture = true\n").unwrap();
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        assert_eq!(outcome.main_result.display(), "2", "vm={vm}");
        let observations = fs::read_to_string(outcome.journal_path).unwrap();
        let gate_nodes = observation_segments(&observations)
            .into_iter()
            .filter(|segment| segment.contains("\"node_kind\":\"gate\""))
            .filter_map(|segment| segment.split("\"record\":").nth(1))
            .filter_map(|record| json_string_field(record, "node_id"))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            gate_nodes.len(),
            2,
            "vm={vm}: repeated gate occurrence IDs must be unique"
        );
        assert!(gate_nodes
            .iter()
            .all(|node| node.starts_with("obs-") && node.len() == 68));
        for line in observations
            .lines()
            .filter(|line| line.contains("\"node_kind\":\"gate\""))
        {
            assert!(line.contains("\"source_id\":\"source-"), "vm={vm}: {line}");
            assert!(line.contains("\"ast_node_id\":\"ast-"), "vm={vm}: {line}");
        }
        assert_eq!(observations.matches("\"type\":\"gate\"").count(), 2);
        assert_eq!(observations.matches("\"outcome\":\"passed\"").count(), 2);
        let gate_ownership_edges = observation_segments(&observations)
            .into_iter()
            .filter_map(|segment| segment.split("\"record\":").nth(1))
            .filter(|record| {
                json_string_field(record, "type") == Some("edge")
                    && json_string_field(record, "edge_kind") == Some("ownership")
                    && json_string_field(record, "to").is_some_and(|to| gate_nodes.contains(to))
            })
            .count();
        assert_eq!(
            gate_ownership_edges, 2,
            "vm={vm}: each gate occurrence is owned by exactly one ownership edge"
        );
    }
}

#[test]
fn failed_circuit_require_gate_is_terminal_and_never_leaks_predicate_text() {
    let sentinel = "SEMA_GATE_SENTINEL_91e2";
    let src = format!(
        "circuit guarded(inputs: list[str]) -> int !{{}}:\n    budget agents=0, spawn_depth=0\n    for input in inputs:\n        require input != \"{sentinel}\"\n    return len(inputs)\ndef main() -> int !{{}}:\n    return guarded([\"safe\", \"{sentinel}\"])\n"
    );
    for vm in [false, true] {
        let root = project(&src, &format!("circuit-require-gate-failure-{vm}"));
        let error = sema_runtime::run_project_vm(&root, vm)
            .err()
            .expect("the second require occurrence must fail");
        assert!(
            error.contains(sentinel),
            "vm={vm}: caller retains transient detail"
        );
        let journal = parent_observation_journal(&root);
        let observations = journal;
        assert!(
            !observations.contains(sentinel),
            "vm={vm}: predicate leaked"
        );
        assert_eq!(observations.matches("\"node_kind\":\"gate\"").count(), 2);
        assert_eq!(observations.matches("\"outcome\":\"passed\"").count(), 1);
        assert_eq!(observations.matches("\"outcome\":\"failed\"").count(), 1);
        assert!(observations
            .contains("\"status\":\"failed\",\"reason\":\"contract gate did not pass\""));
    }
}

#[test]
fn circuit_require_evaluation_error_emits_terminal_error_gate() {
    let src = concat!(
        "circuit broken(input: int) -> int !{}:\n",
        "    budget agents=0, spawn_depth=0\n",
        "    require 1 / (input - input) > 0\n",
        "    return input\n",
        "def main() -> int !{}:\n",
        "    return broken(3)\n",
    );
    for vm in [false, true] {
        let root = project(src, &format!("circuit-require-gate-error-{vm}"));
        let error = sema_runtime::run_project_vm(&root, vm)
            .err()
            .expect("require evaluation must fail");
        assert!(
            error.to_ascii_lowercase().contains("zero"),
            "vm={vm}: {error}"
        );
        let observations = parent_observation_journal(&root);
        assert_eq!(observations.matches("\"node_kind\":\"gate\"").count(), 1);
        assert_eq!(observations.matches("\"outcome\":\"error\"").count(), 1);
        assert!(observations
            .contains("\"status\":\"failed\",\"reason\":\"contract gate did not pass\""));
    }
}

#[test]
fn circuit_if_and_match_decisions_are_redacted_terminal_and_stable_in_tree_and_vm() {
    let src = concat!(
        "def classify(value: int) -> int !{}:\n",
        "    if value == 1:\n",
        "        return 10\n",
        "    elif value == 2:\n",
        "        return 20\n",
        "    else:\n",
        "        return 30\n",
        "circuit choose() -> int !{}:\n",
        "    budget agents=0, spawn_depth=0\n",
        "    total = classify(1) + classify(2) + classify(3)\n",
        "    match total:\n",
        "        case 60:\n",
        "            return total\n",
        "        case _:\n",
        "            return 0\n",
        "def main() -> int !{}:\n",
        "    return choose()\n",
    );
    for vm in [false, true] {
        let root = project(src, &format!("circuit-decision-success-{vm}"));
        fs::write(root.join("sema.toml"), "[journal]\nsource_capture = true\n").unwrap();
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        assert_eq!(outcome.main_result.display(), "60", "vm={vm}");
        let journal = fs::read_to_string(&outcome.journal_path).unwrap();
        let decision_nodes = observation_nodes(&journal, "decision");
        assert_eq!(decision_nodes.len(), 4, "vm={vm}");
        for expected in ["if.arm:1", "if.arm:2", "if.else", "match.arm:1"] {
            assert_eq!(
                journal
                    .matches(&format!("\"type\":\"decision\",\"node_id\":"))
                    .count(),
                4,
                "vm={vm}"
            );
            assert!(
                journal.contains(&format!("\"outcome\":\"{expected}\"")),
                "vm={vm}: missing {expected}"
            );
        }
        assert_eq!(
            journal.matches("\"node_kind\":\"decision\"").count(),
            4,
            "vm={vm}"
        );
        assert_eq!(
            journal.matches("\"edge_kind\":\"ownership\"").count(),
            4,
            "vm={vm}"
        );
        for node in &decision_nodes {
            let status = journal
                .find(&format!(
                    "\"type\":\"status\",\"node_id\":\"{node}\",\"status\":\"complete\""
                ))
                .unwrap();
            let decision = journal
                .find(&format!("\"type\":\"decision\",\"node_id\":\"{node}\""))
                .unwrap();
            assert!(status < decision, "vm={vm}: status must precede decision");
            assert_eq!(
                journal
                    .matches(&format!("\"node_id\":\"{node}\",\"phase\":"))
                    .count(),
                2,
                "vm={vm}: decision span must be paired"
            );
        }
    }
}

#[test]
fn circuit_if_truth_error_emits_the_same_redacted_decision_in_tree_and_vm() {
    let src = concat!(
        "def classify() -> int !{}:\n",
        "    if tensor([true, false]):\n",
        "        return 1\n",
        "    return 0\n",
        "circuit choose() -> int !{}:\n",
        "    budget agents=0, spawn_depth=0\n",
        "    return classify()\n",
        "def main() -> int !{}:\n",
        "    return choose()\n",
    );
    for vm in [false, true] {
        let root = project(src, &format!("circuit-decision-error-{vm}"));
        let error = sema_runtime::run_project_vm(&root, vm)
            .err()
            .expect("Tensor truth must fail");
        assert!(error.contains("DTypeError"), "vm={vm}: {error}");
        let journal = parent_observation_journal(&root);
        assert_eq!(journal.matches("\"node_kind\":\"decision\"").count(), 1);
        assert_eq!(journal.matches("\"outcome\":\"if.error\"").count(), 1);
        let status = journal.find("\"status\":\"failed\"").unwrap();
        let decision = journal.find("\"outcome\":\"if.error\"").unwrap();
        assert!(status < decision, "vm={vm}: status must precede decision");
        assert!(!journal.contains("true, false"), "vm={vm}: value leaked");
    }
}

#[test]
fn circuit_decisions_cover_none_guard_fallthrough_and_nested_control_flow() {
    let src = concat!(
        "circuit explore() -> int !{}:\n",
        "    budget agents=0, spawn_depth=0\n",
        "    mut result = 0\n",
        "    if false:\n",
        "        result = 1\n",
        "    match 2:\n",
        "        case 1:\n",
        "            result = 2\n",
        "    match 2:\n",
        "        case value if false:\n",
        "            result = 3\n",
        "        case 2:\n",
        "            result = 4\n",
        "    if true:\n",
        "        if false:\n",
        "            result = 5\n",
        "    return result\n",
        "def main() -> int !{}:\n",
        "    return explore()\n",
    );
    for vm in [false, true] {
        let root = project(src, &format!("circuit-decision-fallthrough-{vm}"));
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        assert_eq!(outcome.main_result.display(), "4", "vm={vm}");
        let journal = fs::read_to_string(outcome.journal_path).unwrap();
        assert_eq!(journal.matches("\"node_kind\":\"decision\"").count(), 5);
        assert_eq!(journal.matches("\"outcome\":\"if.none\"").count(), 2);
        assert_eq!(journal.matches("\"outcome\":\"match.none\"").count(), 1);
        assert_eq!(journal.matches("\"outcome\":\"match.arm:2\"").count(), 1);
        assert_eq!(journal.matches("\"outcome\":\"if.arm:1\"").count(), 1);
        assert_observation_graph_terminal(&journal);
    }
}

#[test]
fn circuit_loop_decisions_emit_one_bounded_outcome_per_entry_in_tree_and_vm() {
    let src = concat!(
        "def sum_upto(n: int) -> int !{}:\n",
        "    mut total = 0\n",
        "    mut i = 0\n",
        "    while i < n:\n",
        "        i = i + 1\n",
        "        total = total + i\n",
        "    return total\n",
        "def find_first(limit: int) -> int !{}:\n",
        "    mut found = 0\n",
        "    for x in [1, 2, 3, 4]:\n",
        "        if x >= limit:\n",
        "            found = x\n",
        "            break\n",
        "    return found\n",
        "circuit compute() -> int !{}:\n",
        "    budget agents=0, spawn_depth=0\n",
        "    return sum_upto(3) + find_first(2)\n",
        "def main() -> int !{}:\n",
        "    return compute()\n",
    );
    for vm in [false, true] {
        let root = project(src, &format!("circuit-loop-decisions-{vm}"));
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        assert_eq!(outcome.main_result.display(), "8", "vm={vm}");
        let journal = fs::read_to_string(&outcome.journal_path).unwrap();
        // One decision per loop-statement entry — never one per iteration.
        assert_eq!(
            journal.matches("\"outcome\":\"while.exit:3\"").count(),
            1,
            "vm={vm}"
        );
        assert_eq!(
            journal.matches("\"outcome\":\"for.break:2\"").count(),
            1,
            "vm={vm}"
        );
        // The if inside the for body still records per admitted iteration.
        assert_eq!(
            journal.matches("\"outcome\":\"if.none\"").count(),
            1,
            "vm={vm}"
        );
        assert_eq!(
            journal.matches("\"outcome\":\"if.arm:1\"").count(),
            1,
            "vm={vm}"
        );
        assert_eq!(
            journal.matches("\"node_kind\":\"decision\"").count(),
            4,
            "vm={vm}"
        );
        assert_eq!(
            journal.matches("\"title\":\"while decision\"").count(),
            1,
            "vm={vm}"
        );
        assert_eq!(
            journal.matches("\"title\":\"for decision\"").count(),
            1,
            "vm={vm}"
        );
        // Every loop decision is one atomic six-record producer batch.
        for title in ["while decision", "for decision"] {
            let line = journal
                .lines()
                .find(|line| line.contains(&format!("\"title\":\"{title}\"")))
                .unwrap_or_else(|| panic!("vm={vm}: missing {title} batch"));
            assert!(line.contains("\"kind\":\"observation.batch\""), "vm={vm}");
            assert_eq!(
                line.matches("\"schema\":\"sema.observation/v1\"").count(),
                6,
                "vm={vm}: {title} must be one canonical six-record batch"
            );
        }
        assert_observation_graph_terminal(&journal);
    }
}

#[test]
fn circuit_loop_error_and_return_dispositions_match_in_tree_and_vm() {
    let return_src = concat!(
        "def pick() -> int !{}:\n",
        "    for x in [1, 2, 3]:\n",
        "        if x == 2:\n",
        "            return x\n",
        "    return 0\n",
        "circuit compute() -> int !{}:\n",
        "    budget agents=0, spawn_depth=0\n",
        "    return pick()\n",
        "def main() -> int !{}:\n",
        "    return compute()\n",
    );
    for vm in [false, true] {
        let root = project(return_src, &format!("circuit-loop-return-{vm}"));
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        assert_eq!(outcome.main_result.display(), "2", "vm={vm}");
        let journal = fs::read_to_string(&outcome.journal_path).unwrap();
        assert_eq!(
            journal.matches("\"outcome\":\"for.return:2\"").count(),
            1,
            "vm={vm}: a return inside the loop closes the decision"
        );
        assert_observation_graph_terminal(&journal);
    }
    let error_src = concat!(
        "def explode() -> int !{}:\n",
        "    mut total = 0\n",
        "    for x in [1, 0]:\n",
        "        total = total + 10 / x\n",
        "    return total\n",
        "circuit compute() -> int !{}:\n",
        "    budget agents=0, spawn_depth=0\n",
        "    return explode()\n",
        "def main() -> int !{}:\n",
        "    return compute()\n",
    );
    for vm in [false, true] {
        let root = project(error_src, &format!("circuit-loop-error-{vm}"));
        let error = sema_runtime::run_project_vm(&root, vm)
            .err()
            .expect("division by zero must fail the run");
        assert!(!error.is_empty(), "vm={vm}");
        let journal = parent_observation_journal(&root);
        assert_eq!(
            journal.matches("\"outcome\":\"for.error:2\"").count(),
            1,
            "vm={vm}: the failing admitted iteration is counted"
        );
        assert!(
            journal.contains("\"title\":\"for decision\""),
            "vm={vm}: failed loop decisions keep their canonical title"
        );
    }
}

#[test]
fn supervise_retries_rollback_state_and_emit_occurrence_scoped_attempts() {
    let src = concat!(
        "def flaky(a: int) -> int !{}:\n",
        "    require a >= 3\n",
        "    return a\n",
        "circuit tenacious() -> int !{}:\n",
        "    budget agents=0, spawn_depth=0\n",
        "    mut n = 0\n",
        "    supervise s:\n",
        "        restart limit=3\n",
        "        fallback 0\n",
        "        n = n + 1\n",
        "        r = flaky(n)\n",
        "    return n\n",
        "def main() -> int !{}:\n",
        "    return tenacious()\n",
    );
    for vm in [false, true] {
        let root = project(src, &format!("circuit-supervise-retries-{vm}"));
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        assert_eq!(outcome.main_result.display(), "0", "vm={vm}");
        let journal = fs::read_to_string(&outcome.journal_path).unwrap();
        assert_eq!(
            journal.matches("\"title\":\"supervise scope\"").count(),
            1,
            "vm={vm}"
        );
        assert_eq!(
            journal.matches("\"title\":\"supervise attempt\"").count(),
            4,
            "vm={vm}: one attempt node per executed attempt"
        );
        for attempt in 1..=4 {
            assert!(
                journal.contains("\"title\":\"supervise attempt\",\"parent_id\":\"obs-")
                    && journal.contains(&format!("\"attempt\":{attempt}}}")),
                "vm={vm}: attempt ordinal {attempt} must be a node field"
            );
        }
        let attempt_nodes = observation_nodes(&journal, "retry");
        assert_eq!(attempt_nodes.len(), 4, "vm={vm}: four retry attempts");
        let redacted_attempts = observation_segments(&journal)
            .into_iter()
            .filter_map(|segment| segment.split("\"record\":").nth(1))
            .filter(|record| {
                json_string_field(record, "type") == Some("status")
                    && json_string_field(record, "node_id")
                        .is_some_and(|node| attempt_nodes.contains(node))
                    && json_string_field(record, "status") == Some("failed")
                    && json_string_field(record, "reason")
                        == Some("runtime detail retained only as a SHA-256 digest")
            })
            .count();
        assert_eq!(
            redacted_attempts, 4,
            "vm={vm}: each failed attempt has one redacted terminal status"
        );
        assert_eq!(
            journal
                .matches("\"resource\":\"restarts\",\"used\":3,\"limit\":3")
                .count(),
            1,
            "vm={vm}: consumed restarts against the declared bound"
        );
        assert_observation_graph_terminal(&journal);
        let scope_nodes = observation_nodes(&journal, "task");
        assert_eq!(scope_nodes.len(), 1, "vm={vm}: one supervise scope");
        if !vm {
            let run_id = sema_runtime::list_circuit_runs(&root)
                .unwrap()
                .pop()
                .unwrap();
            let resumed = sema_runtime::resume_circuit_project(&root, &run_id).unwrap();
            let resumed_journal = fs::read_to_string(resumed.journal_path).unwrap();
            assert_eq!(
                observation_nodes(&resumed_journal, "task"),
                scope_nodes,
                "resume must reproduce occurrence-scoped supervise ids"
            );
            assert_eq!(
                observation_nodes(&resumed_journal, "retry"),
                attempt_nodes,
                "resume must reproduce occurrence-scoped attempt ids"
            );
        }
    }
}

#[test]
fn supervise_fallback_records_honest_scope_failure_and_journal_off_is_silent() {
    let src = concat!(
        "def boom() -> int !{}:\n",
        "    require false\n",
        "    return 1\n",
        "circuit shielded() -> str !{}:\n",
        "    budget agents=0, spawn_depth=0\n",
        "    mut i = 0\n",
        "    while i < 2:\n",
        "        i = i + 1\n",
        "    supervise s:\n",
        "        restart limit=1\n",
        "        fallback 0\n",
        "        x = boom()\n",
        "    return \"recovered\"\n",
        "def main() -> str !{}:\n",
        "    return shielded()\n",
    );
    let root = project(src, "circuit-supervise-fallback");
    let outcome = sema_runtime::run_project(&root).unwrap();
    assert_eq!(outcome.main_result.display(), "recovered");
    let journal = fs::read_to_string(&outcome.journal_path).unwrap();
    assert_eq!(journal.matches("\"title\":\"supervise scope\"").count(), 1);
    assert_eq!(
        journal.matches("\"title\":\"supervise attempt\"").count(),
        2
    );
    // The supervised work genuinely failed every attempt: the scope is
    // failed (redacted) even though fallback recovered the statement.
    let scope_segment = journal
        .lines()
        .find(|line| line.contains("\"resource\":\"restarts\""))
        .expect("scope closure batch");
    assert!(
        scope_segment.contains("\"status\":\"failed\""),
        "scope closure must record the honest failure"
    );
    assert!(scope_segment.contains("\"resource\":\"restarts\",\"used\":1,\"limit\":1"));
    assert_eq!(journal.matches("\"outcome\":\"while.exit:2\"").count(), 1);
    assert_observation_graph_terminal(&journal);

    // Journal off: the same program emits no typed observations at all.
    let off_root = project(src, "circuit-supervise-fallback-off");
    fs::write(off_root.join("sema.toml"), "[journal]\nlevel = \"off\"\n").unwrap();
    let off_outcome = sema_runtime::run_project(&off_root).unwrap();
    assert_eq!(off_outcome.main_result.display(), "recovered");
    if let Ok(entries) = fs::read_dir(off_root.join(".sema/runs")) {
        for entry in entries.flatten() {
            if let Ok(text) = fs::read_to_string(entry.path().join("journal.jsonl")) {
                assert!(
                    !text.contains("sema.observation/v1"),
                    "journal level off must emit no typed observations"
                );
            }
        }
    }
}

#[test]
fn nested_condition_decisions_reserve_outer_occurrence_and_start_before_inner() {
    let src = concat!(
        "def nested_condition() -> bool !{}:\n",
        "    if true:\n",
        "        return true\n",
        "    return false\n",
        "circuit choose() -> int !{}:\n",
        "    budget agents=0, spawn_depth=0\n",
        "    if nested_condition():\n",
        "        return 1\n",
        "    return 0\n",
        "def main() -> int !{}:\n",
        "    return choose()\n",
    );
    for vm in [false, true] {
        let root = project(src, &format!("circuit-nested-decision-order-{vm}"));
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        assert_eq!(outcome.main_result.display(), "1", "vm={vm}");
        let journal = fs::read_to_string(outcome.journal_path).unwrap();
        let terminal_order = journal
            .lines()
            .filter(|line| line.contains("\"type\":\"decision\""))
            .map(|line| json_string_field(line, "node_id").unwrap().to_string())
            .collect::<Vec<_>>();
        assert_eq!(terminal_order.len(), 2, "vm={vm}");
        assert_ne!(terminal_order[0], terminal_order[1], "vm={vm}");
        let started = journal
            .lines()
            .filter(|line| {
                line.contains("\"type\":\"span\"") && line.contains("\"phase\":\"start\"")
            })
            .map(|line| {
                (
                    json_string_field(line, "node_id").unwrap().to_string(),
                    json_u64_field(line, "monotonic_ns").unwrap(),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        let inner = started[&terminal_order[0]];
        let outer = started[&terminal_order[1]];
        assert!(outer <= inner, "vm={vm}: outer={outer}, inner={inner}");
    }
}

#[test]
fn circuit_match_scrutinee_and_guard_errors_close_redacted_spans_in_tree_and_vm() {
    let cases = [
        concat!(
            "circuit broken(value: int) -> int !{}:\n",
            "    budget agents=0, spawn_depth=0\n",
            "    match 1 / (value - value):\n",
            "        case _:\n",
            "            return 1\n",
            "    return 0\n",
            "def main() -> int !{}:\n",
            "    return broken(2)\n",
        ),
        concat!(
            "circuit broken(value: int) -> int !{}:\n",
            "    budget agents=0, spawn_depth=0\n",
            "    match value:\n",
            "        case item if 1 / (item - item) > 0:\n",
            "            return 1\n",
            "    return 0\n",
            "def main() -> int !{}:\n",
            "    return broken(2)\n",
        ),
    ];
    for (case_index, src) in cases.into_iter().enumerate() {
        for vm in [false, true] {
            let root = project(src, &format!("circuit-match-error-{case_index}-{vm}"));
            let error = sema_runtime::run_project_vm(&root, vm)
                .err()
                .expect("match evaluation must fail");
            assert!(
                error.to_ascii_lowercase().contains("zero"),
                "vm={vm}: {error}"
            );
            let journal = parent_observation_journal(&root);
            let nodes = observation_nodes(&journal, "decision");
            assert_eq!(nodes.len(), 1, "case={case_index}, vm={vm}");
            let node = nodes.iter().next().unwrap();
            let status = journal
                .find(&format!(
                    "\"type\":\"status\",\"node_id\":\"{node}\",\"status\":\"failed\""
                ))
                .unwrap();
            let decision = journal
                .find(&format!(
                    "\"type\":\"decision\",\"node_id\":\"{node}\",\"outcome\":\"match.error\""
                ))
                .unwrap();
            assert!(status < decision, "case={case_index}, vm={vm}");
            assert_eq!(
                journal
                    .matches(&format!("\"node_id\":\"{node}\",\"phase\":"))
                    .count(),
                2,
                "case={case_index}, vm={vm}"
            );
        }
    }
}

#[test]
fn failed_parallel_fanout_seals_every_published_node_and_span() {
    let src = concat!(
        "@provides(\"agent.execute\")\n",
        "def execute(packet: dict[str, any]) -> str !{}:\n",
        "    require packet[\"inputs\"][\"input\"] != \"fanout-failure\"\n",
        "    return packet[\"inputs\"][\"input\"]\n",
        "agent worker(input: str) -> str by remote_model:\n",
        "    sem \"Return isolated work\"\n",
        "    budget model_calls=1, tokens=64\n",
        "circuit fan_out(inputs: list[str]) -> list[str] !{model.invoke}:\n",
        "    budget agents=2, spawn_depth=0, model_calls=2, tokens=256\n",
        "    return parallel [worker(input) for input in inputs]\n",
        "def main() -> list[str] !{model.invoke}:\n",
        "    return fan_out([\"ok\", \"fanout-failure\"])\n",
    );
    let root = project(src, "agent-isolated-failure-observations");
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("one isolated member must fail");
    assert!(error.contains("ParallelError"), "{error}");
    let journal = fs::read_dir(root.join(".sema/runs"))
        .unwrap()
        .flatten()
        .filter_map(|entry| fs::read_to_string(entry.path().join("journal.jsonl")).ok())
        .find(|text| text.contains("\"node_kind\":\"fork\""))
        .expect("parent run must contain typed fan-out observations");
    let mut statuses = std::collections::BTreeMap::new();
    let mut spans = std::collections::BTreeMap::new();
    for segment in observation_segments(&journal) {
        let Some(record) = segment.split("\"record\":").nth(1) else {
            continue;
        };
        match json_string_field(record, "type") {
            Some("status") => {
                statuses.insert(
                    json_string_field(record, "node_id").unwrap().to_string(),
                    json_string_field(record, "status").unwrap().to_string(),
                );
            }
            Some("span") => {
                spans.insert(
                    json_string_field(record, "span_id").unwrap().to_string(),
                    json_string_field(record, "phase").unwrap() == "end",
                );
            }
            _ => {}
        }
    }
    assert!(!statuses.is_empty());
    assert!(
        statuses
            .values()
            .all(|status| !matches!(status.as_str(), "running" | "pending")),
        "terminal fan-out retained a non-terminal node: {statuses:?}"
    );
    assert!(
        spans.values().all(|ended| *ended),
        "terminal fan-out retained an open span: {spans:?}"
    );
}

#[test]
fn parallel_isolated_sessions_round_trip_typed_maps_in_tree_and_vm() {
    let src = concat!(
        "@provides(\"agent.execute\")\n",
        "def execute(packet: dict[str, any]) -> dict[int, str] !{}:\n",
        "    return packet[\"inputs\"][\"input\"]\n",
        "agent worker(input: dict[int, str]) -> dict[int, str] by remote_model:\n",
        "    sem \"Return the typed input unchanged\"\n",
        "    budget model_calls=1, tokens=64\n",
        "circuit fan_out(inputs: list[dict[int, str]]) -> list[dict[int, str]] !{model.invoke}:\n",
        "    budget agents=2, spawn_depth=0, model_calls=2, tokens=256\n",
        "    return parallel [worker(input) for input in inputs]\n",
        "def main() -> bool !{model.invoke}:\n",
        "    results = fan_out([{1: \"one\"}, {2: \"two\"}])\n",
        "    return results[0][1] == \"one\" and results[1][2] == \"two\"\n",
    );
    for vm in [false, true] {
        let root = project(src, "agent-isolated-typed-map");
        assert_eq!(
            sema_runtime::run_project_vm(&root, vm)
                .unwrap()
                .main_result
                .display(),
            "true",
            "vm={vm}"
        );
    }
}

#[test]
fn parallel_fanout_stages_emit_atomic_work_dependency_edges_in_tree_and_vm() {
    let src = concat!(
        "@provides(\"agent.execute\")\n",
        "def execute(packet: dict[str, any]) -> str !{}:\n",
        "    return packet[\"inputs\"][\"input\"] + \"!\"\n",
        "agent worker(input: str) -> str by remote_model:\n",
        "    sem \"Return isolated work\"\n",
        "    budget model_calls=1, tokens=64\n",
        "circuit fan_out(inputs: list[str]) -> list[str] !{model.invoke}:\n",
        "    budget agents=6, spawn_depth=0, model_calls=6, tokens=1024\n",
        "    first = parallel [worker(input) for input in inputs]\n",
        "    return parallel [worker(output) for output in first]\n",
        "def main() -> str !{model.invoke}:\n",
        "    return str(fan_out([\"a\", \"b\", \"c\"]))\n",
    );
    for vm in [false, true] {
        let root = project(src, &format!("agent-parallel-dependency-{vm}"));
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        assert_eq!(
            outcome.main_result.display(),
            "[\"a!!\", \"b!!\", \"c!!\"]",
            "vm={vm}"
        );
        let observations = fs::read_to_string(&outcome.journal_path).unwrap();
        assert_observation_graph_terminal(&observations);
        let mut stage_one = std::collections::BTreeSet::new();
        let mut stage_two = std::collections::BTreeSet::new();
        for segment in observation_segments(&observations) {
            let record = segment.split("\"record\":").nth(1).unwrap();
            if json_string_field(record, "type") == Some("node")
                && json_string_field(record, "node_kind") == Some("agent")
            {
                let node = json_string_field(record, "node_id").unwrap().to_string();
                match json_u64_field(record, "attempt") {
                    Some(1) => stage_one.insert(node),
                    Some(2) => stage_two.insert(node),
                    other => panic!("vm={vm}: unexpected agent attempt {other:?}"),
                };
            }
        }
        assert_eq!(stage_one.len(), 3, "vm={vm}");
        assert_eq!(stage_two.len(), 3, "vm={vm}");
        let expected = stage_one
            .iter()
            .flat_map(|from| stage_two.iter().map(move |to| (from.clone(), to.clone())))
            .collect::<std::collections::BTreeSet<_>>();
        let stage_edges = dependency_edge_pairs(&observations)
            .into_iter()
            .filter(|(_, to)| stage_two.contains(to))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            stage_edges, expected,
            "vm={vm}: dependency edges must be the exact grafted stage-1 x stage-2 product"
        );
        for line in observations.lines().filter(|line| {
            line.contains("\"edge_kind\":\"dependency\"")
                && line.contains("\"node_kind\":\"agent\"")
        }) {
            assert!(
                line.contains("\"kind\":\"observation.batch\""),
                "vm={vm}: dependency edges must ride an atomic producer batch: {line}"
            );
            assert_eq!(
                line.matches("\"edge_kind\":\"dependency\"").count(),
                3,
                "vm={vm}: each member batch carries all of its grafted dependencies"
            );
            let member_nodes = line
                .split("\"schema\":\"sema.observation/v1\"")
                .skip(1)
                .filter_map(|segment| segment.split("\"record\":").nth(1))
                .filter(|record| {
                    json_string_field(record, "type") == Some("node")
                        && json_string_field(record, "node_kind") == Some("agent")
                })
                .filter_map(|record| json_string_field(record, "node_id"))
                .collect::<Vec<_>>();
            assert_eq!(
                member_nodes.len(),
                1,
                "vm={vm}: one member declaration per batch"
            );
            for record in line
                .split("\"schema\":\"sema.observation/v1\"")
                .skip(1)
                .filter_map(|segment| segment.split("\"record\":").nth(1))
                .filter(|record| json_string_field(record, "edge_kind") == Some("dependency"))
            {
                assert!(
                    stage_one.contains(json_string_field(record, "from").unwrap()),
                    "vm={vm}: dependency source must be a declared stage-1 member"
                );
                assert_eq!(
                    json_string_field(record, "to"),
                    Some(member_nodes[0]),
                    "vm={vm}: dependency edges target the member declared in the same batch"
                );
            }
        }
        let mut observation_cursor = 0_u64;
        for segment in observation_segments(&observations) {
            let cursor = segment
                .split("\"cursor\":")
                .nth(1)
                .unwrap()
                .split(',')
                .next()
                .unwrap()
                .parse::<u64>()
                .unwrap();
            assert_eq!(
                cursor,
                observation_cursor + 1,
                "vm={vm}: contiguous cursors"
            );
            observation_cursor = cursor;
        }
        if !vm {
            let run_id = sema_runtime::list_circuit_runs(&root)
                .unwrap()
                .pop()
                .unwrap();
            let resumed = sema_runtime::resume_circuit_project(&root, &run_id).unwrap();
            assert_eq!(resumed.main_result.display(), "[\"a!!\", \"b!!\", \"c!!\"]");
            let resumed_observations = fs::read_to_string(resumed.journal_path).unwrap();
            let resumed_edges = dependency_edge_pairs(&resumed_observations)
                .into_iter()
                .filter(|(_, to)| stage_two.contains(to))
                .collect::<std::collections::BTreeSet<_>>();
            assert_eq!(
                resumed_edges, expected,
                "memo-hit members must re-emit identical occurrence-scoped dependency edges"
            );
        }
    }
    let root = project(src, "agent-parallel-dependency-off");
    fs::write(root.join("sema.toml"), "[journal]\nlevel = \"off\"\n").unwrap();
    let outcome = sema_runtime::run_project(&root).unwrap();
    assert_eq!(outcome.main_result.display(), "[\"a!!\", \"b!!\", \"c!!\"]");
    if let Ok(entries) = fs::read_dir(root.join(".sema/runs")) {
        for entry in entries.flatten() {
            if let Ok(text) = fs::read_to_string(entry.path().join("journal.jsonl")) {
                assert!(
                    !text.contains("sema.observation/v1"),
                    "journal level off must emit no typed observations"
                );
            }
        }
    }
}

#[test]
fn circuit_agent_and_depth_budgets_fail_loudly() {
    let agent_count = run(concat!(
        "agent worker(input: str) -> str by worker_model:\n",
        "    sem \"Return work\"\n",
        "    budget model_calls=1\n",
        "circuit over(input: str) -> str !{model.invoke}:\n",
        "    budget agents=1, spawn_depth=0, model_calls=4\n",
        "    first = worker(input)\n",
        "    return worker(first)\n",
        "def main() -> str !{model.invoke}:\n",
        "    return over(\"work\")\n",
    ))
    .unwrap_err();
    assert!(agent_count.contains("agent count 2 exceeds limit 1"));

    let depth = run(concat!(
        "agent worker(input: str) -> str by worker_model:\n",
        "    sem \"Return work\"\n",
        "    budget model_calls=1\n",
        "circuit over(input: str) -> str !{agent.spawn, model.invoke}:\n",
        "    budget agents=1, spawn_depth=0\n",
        "    return (spawn worker(input)).join()?\n",
        "def main() -> str !{agent.spawn, model.invoke}:\n",
        "    return over(\"work\")\n",
    ))
    .unwrap_err();
    assert!(depth.contains("spawn depth 1 exceeds limit 0"));
}

#[test]
fn circuit_model_budget_accumulates_child_charges() {
    let error = run(concat!(
        "agent worker(input: str) -> str by worker_model:\n",
        "    sem \"Return work\"\n",
        "    budget model_calls=2, tokens=256\n",
        "circuit over(input: str) -> str !{model.invoke}:\n",
        "    budget agents=1, spawn_depth=0, model_calls=0, tokens=256\n",
        "    return worker(input)\n",
        "def main() -> str !{model.invoke}:\n",
        "    return over(\"work\")\n",
    ))
    .unwrap_err();
    assert!(error.contains("call budget exceeded"));
}

#[test]
fn dynamic_envelope_rejects_model_type_and_budget_widening() {
    for (input_type, model, calls, expected) in [
        ("str", "rogue", 1, "outside the agent envelope"),
        ("int", "bounded", 1, "I/O types do not match"),
        ("str", "bounded", 2, "budget exceeds its envelope"),
    ] {
        let src = format!(
            concat!(
                "from std.agents import AgentSpec, AgentEnvelope\n",
                "def main() -> str !{{model.invoke}}:\n",
                "    spec = AgentSpec(name=\"specialist\", input_type=\"{input_type}\", output_type=\"str\", sem=\"Bounded\", model=\"{model}\", tools=[], completion=\"contract\", model_calls={calls}, tokens=64)\n",
                "    envelope = AgentEnvelope(input_type=\"str\", output_type=\"str\", allowed_models=[\"bounded\"], tools=[], max_model_calls=1, max_tokens=64, max_children=0, max_spawn_depth=0)\n",
                "    specialist = Agent.build(spec, under=envelope)?\n",
                "    return specialist(\"work\")\n",
            ),
            input_type = input_type,
            model = model,
            calls = calls,
        );
        let error = run(&src).unwrap_err();
        assert!(error.contains(expected), "unexpected error: {error}");
    }
}

#[test]
fn ambiguous_mutating_leaf_suspends_for_reconciliation() {
    let src = concat!(
        "def mutate_note(text: str) -> str !{fs.write}:\n",
        "    return text\n",
        "agent worker(input: str) -> str by worker_model:\n",
        "    sem \"Use the mutation tool\"\n",
        "    use tools [mutate_note]\n",
        "    budget model_calls=2\n",
        "circuit work(input: str) -> str !{model.invoke, fs.write}:\n",
        "    budget agents=1, spawn_depth=0\n",
        "    result = worker(input)\n",
        "    approval = signal[bool](\"resume\").wait()\n",
        "    return result\n",
        "def main() -> str !{model.invoke, fs.write}:\n",
        "    return work(\"draft\")\n",
    );
    let root = project(src, "agent-reconcile");
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("the durable signal must suspend the first execution");
    assert!(error.contains("NeedsSignal"), "{error}");
    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    let memo = fs::read_dir(root.join(".sema/runs").join(&run_id).join("memos"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "json"))
        .unwrap();
    fs::remove_file(&memo).unwrap();
    fs::write(
        memo.with_extension("started"),
        "incomplete external mutation",
    )
    .unwrap();

    let error = sema_runtime::resume_circuit_project(&root, &run_id)
        .err()
        .unwrap();
    assert!(error.contains("NeedsReconciliation"));
    assert!(sema_runtime::show_circuit_run(&root, &run_id)
        .unwrap()
        .contains("\"status\":\"suspended\""));
    sema_runtime::cancel_circuit_run(&root, &run_id).unwrap();
    assert!(sema_runtime::show_circuit_run(&root, &run_id)
        .unwrap()
        .contains("\"status\":\"cancelled\""));
    assert!(sema_runtime::resume_circuit_project(&root, &run_id)
        .err()
        .unwrap()
        .contains("is terminal and cannot resume"));
}

#[test]
fn semantic_change_invalidates_a_completed_leaf() {
    let source = |instruction: &str| {
        format!(
            concat!(
                "agent worker(input: str) -> str by worker_model:\n",
                "    sem \"{instruction}\"\n",
                "    budget model_calls=1\n",
                "circuit work(input: str) -> str !{{model.invoke}}:\n",
                "    budget agents=1, spawn_depth=0\n",
                "    result = worker(input)\n",
                "    approval = signal[bool](\"resume\").wait()\n",
                "    return result\n",
                "def main() -> str !{{model.invoke}}:\n",
                "    return work(\"stable\")\n",
            ),
            instruction = instruction,
        )
    };
    let first = source("Return alpha");
    let root = project(&first, "agent-invalidation");
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("the durable signal must suspend the first execution");
    assert!(error.contains("NeedsSignal"), "{error}");
    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    fs::write(root.join("src/main.sema"), source("Return omega")).unwrap();
    sema_runtime::deliver_circuit_signal(&root, &run_id, "resume", "true", None).unwrap();
    sema_runtime::resume_circuit_project(&root, &run_id).unwrap();
    let journal = fs::read_to_string(
        root.join(".sema/runs")
            .join(&run_id)
            .join("journal/0000.jsonl"),
    )
    .unwrap();
    assert_eq!(journal.matches("work.started").count(), 2);
    assert!(!journal.contains("work.memo_hit"));
}

/// RT-17 identity round trip: an isolated child that runs its own circuit
/// stamps the parent-assigned join triple (run, circuit, member node) on
/// every observation event it writes, the child manifest declares the same
/// triple, and the triple joins back to a member node the parent declared
/// before spawning. The parent's own stream stays unstamped.
#[test]
fn isolated_child_observation_events_carry_the_parent_join_identity() {
    let src = concat!(
        "@provides(\"agent.execute\")\n",
        "def execute(packet: dict[str, any]) -> str !{}:\n",
        "    return stamped(packet[\"inputs\"][\"input\"])\n",
        "circuit child_work(value: str) -> str !{}:\n",
        "    budget agents=0, spawn_depth=0\n",
        "    require value != \"\"\n",
        "    return value + \"!\"\n",
        "def stamped(value: str) -> str !{}:\n",
        "    return child_work(value)\n",
        "agent worker(input: str) -> str by remote_model:\n",
        "    sem \"Return isolated work\"\n",
        "    budget model_calls=1, tokens=64\n",
        "circuit fan_out(inputs: list[str]) -> list[str] !{model.invoke}:\n",
        "    budget agents=2, spawn_depth=0, model_calls=2, tokens=256\n",
        "    return parallel [worker(input) for input in inputs]\n",
        "def main() -> str !{model.invoke}:\n",
        "    return str(fan_out([\"a\", \"b\"]))\n",
    );
    let root = project(src, "agent-child-observation-linkage");
    let outcome = sema_runtime::run_project(&root).unwrap();
    assert_eq!(outcome.main_result.display(), "[\"a!\", \"b!\"]");
    let parent_journal = fs::read_to_string(&outcome.journal_path).unwrap();
    let member_nodes = observation_nodes(&parent_journal, "agent");
    assert_eq!(
        member_nodes.len(),
        2,
        "the parent declares one member node per child before spawning"
    );
    let parent_segments = observation_segments(&parent_journal);
    let parent_run_id = json_string_field(parent_segments.first().unwrap(), "run_id")
        .unwrap()
        .to_string();
    let parent_circuits = parent_segments
        .iter()
        .filter_map(|segment| json_string_field(segment, "circuit_id"))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        parent_circuits.len(),
        1,
        "the fan-out is the parent's only observation circuit"
    );
    let parent_circuit = *parent_circuits.iter().next().unwrap();
    for line in parent_journal.lines().filter(|line| {
        line.contains("\"kind\":\"observation\"") || line.contains("\"kind\":\"observation.batch\"")
    }) {
        assert!(
            !line.contains("\"parent_run_id\""),
            "a root run's observation events are never stamped: {line}"
        );
    }

    let mut joined_members = std::collections::BTreeSet::new();
    let mut children = 0;
    for entry in fs::read_dir(root.join(".sema/runs")).unwrap().flatten() {
        let manifest = match fs::read_to_string(entry.path().join("manifest.json")) {
            Ok(manifest) if manifest.contains("\"parent_run_id\"") => manifest,
            _ => continue,
        };
        children += 1;
        let manifest_run = json_string_field(&manifest, "parent_run_id").unwrap();
        let manifest_circuit = json_string_field(&manifest, "parent_circuit_id").unwrap();
        let manifest_node = json_string_field(&manifest, "parent_node_id").unwrap();
        assert_eq!(manifest_run, parent_run_id, "join key names the parent run");
        assert_eq!(
            manifest_circuit, parent_circuit,
            "join key names the parent's fan-out circuit"
        );
        assert!(
            member_nodes.contains(manifest_node),
            "join key must be a declared member node"
        );
        let child_journal = fs::read_to_string(entry.path().join("journal.jsonl")).unwrap();
        let stamp = format!(
            "\"parent_run_id\":\"{manifest_run}\",\"parent_circuit_id\":\"{manifest_circuit}\",\"parent_node_id\":\"{manifest_node}\""
        );
        let mut observation_events = 0;
        for line in child_journal.lines().filter(|line| {
            line.contains("\"kind\":\"observation\"")
                || line.contains("\"kind\":\"observation.batch\"")
        }) {
            observation_events += 1;
            assert!(
                line.contains(&stamp),
                "every child observation event carries the exact manifest triple: {line}"
            );
        }
        assert!(
            observation_events > 0,
            "the child's own circuit must emit typed observations"
        );
        for segment in observation_segments(&child_journal) {
            assert_ne!(
                json_string_field(segment, "run_id"),
                Some(parent_run_id.as_str()),
                "child records carry the child's own run identity"
            );
        }
        joined_members.insert(manifest_node.to_string());
    }
    assert_eq!(children, 2, "one isolated child run per fan-out member");
    assert_eq!(
        joined_members, member_nodes,
        "children join every declared member exactly once"
    );
}
