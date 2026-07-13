//! General staged-code admission and the stricter Code[Agent] envelope path.

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn run(src: &str) -> Result<String, String> {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut hash);
    let root =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("staged-code-{:x}", hash.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();
    sema_runtime::run_project(&root).map(|outcome| outcome.main_result.display())
}

#[test]
fn admitted_function_runs_under_code_exec() {
    let output = run(concat!(
        "def main() -> int !{code.exec(\"math-sandbox\")}:\n",
        "    source = \"\"\"def increment(value: int) -> int !{}:\n",
        "    return value + 1\n",
        "\"\"\"\n",
        "    staged = compile(source, sandbox=\"math-sandbox\")?\n",
        "    return staged.run(41)\n",
    ))
    .unwrap();
    assert_eq!(output, "42");
}

#[test]
fn staged_execution_requires_the_declared_sandbox() {
    let error = run(concat!(
        "def main() -> int !{code.exec(\"other-sandbox\")}:\n",
        "    source = \"\"\"def identity(value: int) -> int !{}:\n",
        "    return value\n",
        "\"\"\"\n",
        "    staged = compile(source, sandbox=\"math-sandbox\")?\n",
        "    return staged.run(1)\n",
    ))
    .unwrap_err();
    assert!(error.contains("code.exec(\"math-sandbox\") is not explicitly declared"));
}

#[test]
fn staged_execution_requires_code_exec() {
    let error = run(concat!(
        "def main() -> int !{}:\n",
        "    source = \"\"\"def identity(value: int) -> int !{}:\n",
        "    return value\n",
        "\"\"\"\n",
        "    staged = compile(source)?\n",
        "    return staged.run(1)\n",
    ))
    .unwrap_err();
    assert!(error.contains("code.exec(\"staged-sandbox\") is not explicitly declared"));
}

#[test]
fn admission_rejects_untyped_and_wildcard_functions() {
    for source in [
        "def loose(value) -> int !{}:\n    return 1\n",
        "def wide(value: int) -> int !{*}:\n    return value\n",
    ] {
        let program = format!(
            "def main() -> str !{{}}:\n    candidate = compile({source:?})\n    return candidate.name\n"
        );
        assert_eq!(run(&program).unwrap(), "Err");
    }
}

#[test]
fn staged_agent_runs_only_inside_its_envelope() {
    let output = run(concat!(
        "from std.agents import AgentEnvelope\n",
        "def main() -> str !{code.exec(\"agent-sandbox\"), agent.spawn, model.invoke}:\n",
        "    source = \"agent specialist(input: str) -> str by bounded:\\n    sem \\\"Return bounded work\\\"\\n    budget model_calls=1, tokens=64\\n\"\n",
        "    envelope = AgentEnvelope(input_type=\"str\", output_type=\"str\", allowed_models=[\"bounded\"], tools=[], max_model_calls=1, max_tokens=64, max_children=0, max_spawn_depth=0)\n",
        "    staged = compile(source, under=envelope)?\n",
        "    return staged.run(\"proof\")\n",
    ))
    .unwrap();
    assert_eq!(output, "proof");
}

#[test]
fn staged_agent_admission_requires_an_envelope() {
    let output = run(concat!(
        "def main() -> str !{}:\n",
        "    source = \"agent specialist(input: str) -> str by bounded:\\n    sem \\\"Return bounded work\\\"\\n    budget model_calls=1\\n\"\n",
        "    return compile(source).name\n",
    ))
    .unwrap();
    assert_eq!(output, "Err");
}

#[test]
fn staged_agent_execution_also_requires_spawn_authority() {
    let error = run(concat!(
        "from std.agents import AgentEnvelope\n",
        "def main() -> str !{code.exec(\"agent-sandbox\"), model.invoke}:\n",
        "    source = \"agent specialist(input: str) -> str by bounded:\\n    sem \\\"Return bounded work\\\"\\n    budget model_calls=1\\n\"\n",
        "    envelope = AgentEnvelope(input_type=\"str\", output_type=\"str\", allowed_models=[\"bounded\"], tools=[], max_model_calls=1, max_tokens=64, max_children=0, max_spawn_depth=0)\n",
        "    staged = compile(source, under=envelope)?\n",
        "    return staged.run(\"proof\")\n",
    ))
    .unwrap_err();
    assert!(error.contains("effect agent.spawn is not declared"));
}
