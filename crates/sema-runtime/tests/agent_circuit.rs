//! End-to-end coverage for native agents, circuits, and owned task handles.

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn project(src: &str, prefix: &str) -> PathBuf {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut hash);
    let root =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{prefix}-{:x}", hash.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    root
}

fn run(src: &str) -> Result<String, String> {
    let root = project(src, "agent-circuit");
    sema_runtime::run_project(&root).map(|outcome| outcome.main_result.display())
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
        "    return researcher(goal)\n",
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

    sema_runtime::run_project(&root).unwrap();
    let runs = sema_runtime::list_circuit_runs(&root).unwrap();
    assert_eq!(runs.len(), 1);
    let run_id = &runs[0];
    assert!(sema_runtime::show_circuit_run(&root, run_id)
        .unwrap()
        .contains("\"status\":\"complete\""));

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
        "    return str(count)\n",
        "agent worker(input: str) -> str by remote_model:\n",
        "    sem \"Return isolated work\"\n",
        "    budget model_calls=1, tokens=64\n",
        "circuit fan_out(inputs: list[str]) -> list[str] !{model.invoke}:\n",
        "    budget agents=3, spawn_depth=0, model_calls=3, tokens=512\n",
        "    return parallel [worker(input) for input in inputs]\n",
        "def main() -> str !{model.invoke}:\n",
        "    return str(fan_out([\"a\", \"b\", \"c\"]))\n",
    );
    let root = project(src, "agent-isolated-parallel");
    assert_eq!(
        sema_runtime::run_project(&root)
            .unwrap()
            .main_result
            .display(),
        "[\"1\", \"1\", \"1\"]"
    );
    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        fs::read_dir(root.join(".sema/runs").join(run_id).join("artifacts"))
            .unwrap()
            .flatten()
            .count(),
        1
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
        "    return worker(input)\n",
        "def main() -> str !{model.invoke, fs.write}:\n",
        "    return work(\"draft\")\n",
    );
    let root = project(src, "agent-reconcile");
    sema_runtime::run_project(&root).unwrap();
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
        .contains("is cancelled"));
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
                "    return worker(input)\n",
                "def main() -> str !{{model.invoke}}:\n",
                "    return work(\"stable\")\n",
            ),
            instruction = instruction,
        )
    };
    let first = source("Return alpha");
    let root = project(&first, "agent-invalidation");
    sema_runtime::run_project(&root).unwrap();
    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    fs::write(root.join("src/main.sema"), source("Return omega")).unwrap();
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
