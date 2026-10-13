//! Actual CLI governance boundary: callable/default entry cannot clear taint.
#[cfg(unix)]
#[test]
fn deferred_execution_meets_main_and_default_evaluation_taint() {
    use std::fs;
    use std::process::Command;
    let executable = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|directory| directory.join("true"))
        .find(|path| path.is_file())
        .expect("the Unix true executable is available")
        .canonicalize()
        .unwrap();
    let executable = executable
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let sources = [
        r#"@provides("generate")
def provider(prompt: str, max_tokens: int) -> str !{}:
    return "untrusted"
def main() -> any !{model.invoke, agent.spawn, proc.run, observe.record}:
    mut command = "trusted"
    task = spawn proc.run("__EXECUTABLE__", [command])
    command = generate("input")
    outcome = task.join()
    print(outcome)
    return outcome
"#,
        r#"@provides("generate")
def provider(prompt: str, max_tokens: int) -> str !{}:
    return "untrusted"
def owner(child: any = spawn proc.run("__EXECUTABLE__"), marker: str = generate("input")) -> any !{agent.spawn, proc.run, model.invoke}:
    return child.join()
def main() -> any !{model.invoke, agent.spawn, proc.run, observe.record}:
    outcome = owner()
    print(outcome)
    return outcome
"#,
    ];
    for (index, source) in sources.into_iter().enumerate() {
        let root = std::env::temp_dir().join(format!(
            "sema-join-taint-{}-{}-{index}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();
        fs::write(root.join("posture.json"), r#"{"version":1,"posture":"bounded","policies":[{"id":"bounded","role":"user","capabilities":["sema.effect.model","sema.effect.agent.spawn","sema.effect.exec"],"approvalRequired":[],"deniedCommands":[]}]}"#).unwrap();
        fs::write(
            root.join("src/main.sema"),
            source.replace("__EXECUTABLE__", &executable),
        )
        .unwrap();
        for vm in [false, true] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_sema"));
            command
                .arg("run")
                .arg(&root)
                .arg("--policy-snapshot")
                .arg(root.join("posture.json"));
            if vm {
                command.arg("--vm");
            }
            let output = command.output().unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{stdout}\n{stderr}");
            assert!(
                stdout.contains("Denied") && stdout.contains("untrusted"),
                "{stdout}\n{stderr}"
            );
            assert!(
                !stdout.contains("Ok("),
                "a process result proves the sink gate was bypassed: {stdout}"
            );
        }
    }
}
