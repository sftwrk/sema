//! Consumer-visible D168 boundaries, including real external-effect evidence.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(source: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "semantic-boundaries-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}
fn run(root: &Path, vm: bool) -> Result<String, String> {
    sema_runtime::run_project_vm(root, vm).map(|outcome| outcome.main_result.display())
}
fn check_clean(root: &Path) {
    let diagnostics = sema_runtime::check::check_project(root).unwrap();
    assert!(
        diagnostics.is_empty(),
        "{:?}",
        diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}
fn circuit_id(root: &Path) -> String {
    sema_runtime::list_circuit_runs(root)
        .unwrap()
        .pop()
        .unwrap()
}
const MUTATING_AGENT: &str = r#"@provides("agent.execute")
def execute(packet: dict[str, any]) -> str !{fs.write}:
    fs.append("effect.txt", "x")
    return str(1 // 0)
model backend = model("backend")
agent worker(input: str) -> str by backend:
    sem "Return the supplied value"
    budget model_calls=1
"#;

#[test]
fn append_then_error_retains_uncertainty_across_failure_restart_and_resume() {
    for vm in [false, true] {
        for supervised in [false, true] {
            let body = if supervised {
                "    supervise attempt:\n        restart limit=2\n        fallback \"unsafe\"\n        return worker(\"one\")\n"
            } else {
                "    return worker(\"one\")\n"
            };
            let source = format!("{MUTATING_AGENT}circuit owner() -> str !{{model.invoke}}:\n    budget agent_calls=3\n{body}def main() -> str !{{model.invoke}}:\n    return owner()\n");
            let root = project(&source);
            check_clean(&root);
            let first = run(&root, vm).unwrap_err();
            if supervised {
                assert!(first.contains("NeedsReconciliation"), "{first}");
            }
            assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
            let id = circuit_id(&root);
            let dir = root.join(".sema/runs").join(&id);
            assert!(fs::read_dir(dir.join("memos"))
                .unwrap()
                .flatten()
                .any(|entry| entry.path().extension().is_some_and(|ext| ext == "started")));
            let resumed = sema_runtime::resume_circuit_project(&root, &id)
                .err()
                .unwrap();
            assert!(resumed.contains("NeedsReconciliation"), "{resumed}");
            assert_eq!(
                fs::read_to_string(root.join("effect.txt")).unwrap(),
                "x",
                "resume/restart must not append twice"
            );
            assert!(fs::read_to_string(dir.join("state.json"))
                .unwrap()
                .contains("\"agent_calls\":1"));
        }
    }
}

const COMPLETED_AGENT: &str = r#"@provides("agent.execute")
def execute(packet: dict[str, any]) -> str !{fs.write}:
    fs.append("effect.txt", "x")
    return packet["inputs"]["input"]
model backend = model("backend")
agent worker(input: str = "one") -> str by backend:
    sem "Return the supplied value"
    budget model_calls=1
circuit owner() -> str !{model.invoke, fs.read}:
    budget agent_calls=1
    value = worker()
    divisor = int(fs.read("switch.txt"))
    ignored = 1 // divisor
    return value
def main() -> str !{model.invoke, fs.read}:
    return owner()
"#;
#[test]
fn failed_reentry_reuses_completed_mutations_and_restored_spend_after_comment_edits() {
    let root = project(COMPLETED_AGENT);
    fs::write(root.join("switch.txt"), "0").unwrap();
    check_clean(&root);
    assert!(run(&root, false).unwrap_err().contains("DivisionByZero"));
    let id = circuit_id(&root);
    let edited = COMPLETED_AGENT
        .replace(
            "    sem \"Return the supplied value\"",
            "    # comment inside the agent\n    sem \"Return the supplied value\"",
        )
        .replace(
            "    value = worker()",
            "    # comment at the callsite\n    value = worker() # trailing comment",
        );
    fs::write(root.join("src/main.sema"), edited).unwrap();
    fs::write(root.join("switch.txt"), "1").unwrap();
    assert_eq!(
        sema_runtime::resume_circuit_project(&root, &id)
            .unwrap()
            .main_result
            .display(),
        "one"
    );
    assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
    let state = sema_runtime::show_circuit_run(&root, &id).unwrap();
    assert!(
        state.contains("\"agent_calls\":1"),
        "memo reuse spends nothing new: {state}"
    );
    assert!(sema_runtime::resume_circuit_project(&root, &id)
        .err()
        .unwrap()
        .contains("terminal"));
}

#[test]
fn changed_and_legacy_semantics_reject_before_entrypoint_effects() {
    for legacy in [false, true] {
        let source = COMPLETED_AGENT.replace("def main() -> str !{model.invoke, fs.read}:\n    return owner()", "def main() -> str !{model.invoke, fs.read, fs.write}:\n    fs.append(\"entry.txt\", \"e\")\n    return owner()");
        let root = project(&source);
        fs::write(root.join("switch.txt"), "0").unwrap();
        run(&root, false).unwrap_err();
        let id = circuit_id(&root);
        if legacy {
            let path = root.join(".sema/runs").join(&id).join("state.json");
            let state = fs::read_to_string(&path)
                .unwrap()
                .replace("sema.replay/v4", "sema.replay/v3");
            fs::write(path, state).unwrap();
        } else {
            fs::write(
                root.join("src/main.sema"),
                source.replace("Return the supplied value", "Different model semantics"),
            )
            .unwrap();
        }
        let error = sema_runtime::resume_circuit_project(&root, &id)
            .err()
            .unwrap();
        assert!(error.contains("NeedsReconciliation"), "{error}");
        assert_eq!(fs::read_to_string(root.join("entry.txt")).unwrap(), "e");
        assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
    }
}

#[test]
fn changed_mutating_slot_input_cannot_escape_prior_start_or_completion() {
    for completed in [false, true] {
        let provider = if completed {
            COMPLETED_AGENT
        } else {
            MUTATING_AGENT
        };
        let prefix = provider.split("circuit owner").next().unwrap();
        let source = format!("{prefix}circuit owner() -> str !{{model.invoke, fs.read}}:\n    value = worker(fs.read(\"input.txt\"))\n    ignored = 1 // int(fs.read(\"switch.txt\"))\n    return value\ndef main() -> str !{{model.invoke, fs.read}}:\n    return owner()\n");
        let root = project(&source);
        fs::write(root.join("input.txt"), "one").unwrap();
        fs::write(root.join("switch.txt"), "0").unwrap();
        run(&root, false).unwrap_err();
        let id = circuit_id(&root);
        fs::write(root.join("input.txt"), "different").unwrap();
        fs::write(root.join("switch.txt"), "1").unwrap();
        let error = sema_runtime::resume_circuit_project(&root, &id)
            .err()
            .unwrap();
        assert!(error.contains("NeedsReconciliation"), "{error}");
        assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
    }
}

#[test]
fn callable_owners_drain_in_creation_order_before_return_and_rejoins_are_memoized() {
    let source = r#"def work(label: str) -> int !{fs.write}:
    fs.append("order.txt", label)
    return 7
def owner() -> any !{fs.write, agent.spawn}:
    first = spawn work("a")
    second = spawn work("b")
    return first
def main() -> any !{fs.write, fs.read, agent.spawn}:
    task = owner()
    return [task.status(), task.join()?, task.join()?, fs.read("order.txt")]
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "[\"complete\", 7, 7, \"ab\"]");
    }
}

#[test]
fn unobserved_child_failure_and_owner_failure_cancel_pending_mutations() {
    for own_failure in [false, true] {
        let tail = if own_failure {
            "    ignored = 1 // 0\n"
        } else {
            ""
        };
        let source = format!("def bad() -> int !{{}}:\n    return 1 // 0\ndef write() -> int !{{fs.write}}:\n    fs.append(\"unexpected.txt\", \"x\")\n    return 1\ndef main() -> int !{{fs.write, agent.spawn}}:\n    first = spawn bad()\n    second = spawn write()\n{tail}    return 9\n");
        for vm in [false, true] {
            let root = project(&source);
            let error = run(&root, vm).unwrap_err();
            assert!(
                error.contains(if own_failure {
                    "DivisionByZero"
                } else {
                    "TaskError"
                }),
                "{error}"
            );
            assert!(!root.join("unexpected.txt").exists());
        }
    }
}

#[test]
fn observed_handled_errors_preserve_typed_cause_fields_without_exit_rethrow() {
    let source = r#"def work() -> str !{model.invoke}:
    return generate("bounded")
def main() -> any !{model.invoke, agent.spawn}:
    mut tasks = []
    with budget(model_calls=0):
        tasks = [spawn work()]
    expect value = tasks[0].join():
        return "wrong"
    except TaskError as error:
        return [error.cause.kind, error.cause.dimension, error.cause.limit, tasks[0].status()]
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(
            run(&root, vm).unwrap(),
            "[\"BudgetExceeded\", \"model_calls\", 0, \"failed\"]"
        );
    }
}

#[test]
fn deferred_tasks_meet_spawner_and_joiner_policy_authority() {
    for captured in [false, true] {
        let work = if captured {
            "    with policy(ReadOnly):\n        task = spawn write()\n    expect value = task.join():\n        return \"wrong\"\n    except TaskError as error:\n        return error.cause.kind\n"
        } else {
            "    task = spawn write()\n    with policy(ReadOnly):\n        expect value = task.join():\n            return \"wrong\"\n        except TaskError as error:\n            return error.cause.kind\n"
        };
        let source = format!("policy ReadOnly:\n    forbid fs.write\ndef write() -> int !{{fs.write}}:\n    fs.write(\"unexpected.txt\", \"x\")\n    return 1\ndef main() -> str !{{fs.write, agent.spawn}}:\n{work}");
        for vm in [false, true] {
            let root = project(&source);
            check_clean(&root);
            assert_eq!(run(&root, vm).unwrap(), "Denied");
            assert!(!root.join("unexpected.txt").exists());
        }
    }
}

#[test]
fn cancellation_and_zero_argument_task_methods_never_start_pending_work() {
    let source = r#"def write() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 1
def main() -> any !{fs.write, agent.spawn}:
    task = spawn write()
    cancelled = task.cancel()
    expect value = task.join():
        return "wrong"
    except TaskError as error:
        return [cancelled, task.status(), error.cause.kind, str(task.join()) == str(task.join())]
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(
            run(&root, vm).unwrap(),
            "[true, \"cancelled\", \"TaskCancelled\", true]"
        );
        assert!(!root.join("unexpected.txt").exists());
        for method in ["join", "status", "cancel", "await"] {
            let source = format!("def work() -> int !{{}}:\n    return 3\ndef main() -> any !{{agent.spawn}}:\n    task = spawn work()\n    return task.{method}(1)\n");
            let root = project(&source);
            let diags = sema_runtime::check::check_project(&root).unwrap();
            assert!(
                diags.iter().any(|d| d.message.contains("Task")),
                "{:?}",
                diags.iter().map(|d| &d.message).collect::<Vec<_>>()
            );
            assert!(run(&root, vm).is_err());
        }
    }
}

const RESOURCE: &str = r#"struct Resource:
    label: str
    def release() -> None !{fs.write}:
        fs.append("released.txt", self.label)
        return None
"#;
#[test]
fn scoped_release_runs_on_normal_return_break_continue_and_error_in_reverse_order() {
    for exit in ["return 7", "ignored = 1 // 0"] {
        let source = format!("{RESOURCE}def main() -> int !{{fs.write}}:\n    with Resource(label=\"a\") as outer:\n        with Resource(label=\"b\") as inner:\n            {exit}\n    return 9\n");
        for vm in [false, true] {
            let root = project(&source);
            check_clean(&root);
            let result = run(&root, vm);
            if exit.starts_with("return") {
                assert_eq!(result.unwrap(), "7");
            } else {
                assert!(result.unwrap_err().contains("DivisionByZero"));
            }
            assert_eq!(fs::read_to_string(root.join("released.txt")).unwrap(), "ba");
        }
    }
    let source = format!("{RESOURCE}def main() -> int !{{fs.write}}:\n    for value in [1, 2]:\n        with Resource(label=str(value)):\n            if value == 1:\n                continue\n            break\n    return 7\n");
    for vm in [false, true] {
        let root = project(&source);
        assert_eq!(run(&root, vm).unwrap(), "7");
        assert_eq!(fs::read_to_string(root.join("released.txt")).unwrap(), "12");
    }
}

#[test]
fn failed_acquisition_does_not_release_and_cleanup_failure_preserves_original_cause() {
    let failing_resource = r#"struct Resource:
    def release() -> None !{}:
        ignored = 1 // 0
        return None
"#;
    for vm in [false, true] {
        let source = format!("{failing_resource}def main() -> any !{{}}:\n    expect ok = true:\n        with Resource():\n            ensure false\n    except ContractViolation as error:\n        return [error.kind, error.release_error.kind]\n    return \"wrong\"\n");
        let root = project(&source);
        assert_eq!(
            run(&root, vm).unwrap(),
            "[\"ContractViolation\", \"DivisionByZero\"]"
        );
        let source = format!(
            "{failing_resource}def main() -> any !{{}}:\n    with Resource():\n        return 7\n"
        );
        assert!(run(&project(&source), vm)
            .unwrap_err()
            .contains("ReleaseError"));
        let source = format!("{RESOURCE}def acquire() -> Resource !{{}}:\n    ignored = 1 // 0\n    return Resource(label=\"x\")\ndef main() -> int !{{fs.write}}:\n    with acquire():\n        return 7\n    return 9\n");
        let root = project(&source);
        assert!(run(&root, vm).unwrap_err().contains("DivisionByZero"));
        assert!(!root.join("released.txt").exists());
        assert!(run(
            &project("def main() -> int !{}:\n    with 42 as number:\n        return number\n"),
            vm
        )
        .unwrap_err()
        .contains("Scoped.release"));
    }
}

#[test]
fn fallback_returns_once_and_loop_exhaustion_is_typed_with_break_preserved() {
    let source = "def backup() -> int !{fs.write}:\n    fs.append(\"fallback.txt\", \"x\")\n    return 42\ndef main() -> int !{fs.write}:\n    supervise work:\n        restart limit=1\n        fallback backup()\n        ignored = 1 // 0\n    return 9\n";
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "42");
        assert_eq!(fs::read_to_string(root.join("fallback.txt")).unwrap(), "x");
        let source = "def main() -> any !{}:\n    expect ok = true:\n        loop until false max_iters 2:\n            pass\n    except LoopExhausted as error:\n        return [error.limit, error.iterations]\n    return 9\n";
        assert_eq!(run(&project(source), vm).unwrap(), "[2, 2]");
        for cap in ["-1", "1.5", "\"invalid\""] {
            let source = format!("def main() -> int !{{}}:\n    loop until false max_iters {cap}:\n        pass\n    return 9\n");
            assert!(run(&project(&source), vm)
                .unwrap_err()
                .contains("TypeError"));
        }
        assert_eq!(run(&project("def main() -> int !{}:\n    loop until false max_iters 1:\n        break\n    return 7\n"), vm).unwrap(), "7");
    }
}

fn check_contains(root: &Path, needle: &str) {
    let diagnostics = sema_runtime::check::check_project(root).unwrap();
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains(needle)),
        "expected {needle}: {:?}",
        diagnostics
            .iter()
            .map(|diagnostic| &diagnostic.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn effectful_defaults_are_admitted_before_append_and_completed_defaults_never_reexecute() {
    for fail_default in [false, true] {
        let result = if fail_default {
            "str(1 // 0)"
        } else {
            "\"bound\""
        };
        let source = format!(
            r#"def acquire() -> str !{{fs.write}}:
    fs.append("default.txt", "x")
    return {result}
@provides("agent.execute")
def execute(packet: dict[str, any]) -> str !{{}}:
    return packet["inputs"]["input"]
model backend = model("backend")
agent worker(input: str = acquire()) -> str by backend:
    sem "Use the acquired input"
    budget model_calls=1
circuit owner() -> str !{{model.invoke, fs.read, fs.write}}:
    budget agent_calls=3
    value = worker()
    ignored = 1 // int(fs.read("switch.txt"))
    return value
def main() -> str !{{model.invoke, fs.read, fs.write}}:
    return owner()
"#
        );
        for vm in [false, true] {
            let root = project(&source);
            fs::write(root.join("switch.txt"), "0").unwrap();
            check_clean(&root);
            run(&root, vm).unwrap_err();
            let id = circuit_id(&root);
            fs::write(root.join("switch.txt"), "1").unwrap();
            let resumed = sema_runtime::resume_circuit_project(&root, &id);
            if fail_default {
                assert!(resumed.err().unwrap().contains("NeedsReconciliation"));
            } else {
                assert_eq!(resumed.unwrap().main_result.display(), "bound");
            }
            assert_eq!(fs::read_to_string(root.join("default.txt")).unwrap(), "x");
            assert!(fs::read_dir(root.join(".sema/runs").join(id).join("calls"))
                .unwrap()
                .next()
                .is_some());
        }
    }
}

#[test]
fn default_work_is_inside_the_agent_budget_before_provider_work() {
    let source = r#"@provides("generate")
def provider(prompt: str, max_tokens: int) -> str !{fs.write}:
    fs.append("unexpected.txt", "x")
    return "value"
model backend = model("backend")
agent worker(input: str = generate("default")) -> str by backend:
    sem "Return input"
    budget model_calls=0
circuit owner() -> str !{model.invoke}:
    return worker()
def main() -> str !{model.invoke}:
    return owner()
"#;
    for vm in [false, true] {
        let root = project(source);
        assert!(run(&root, vm).unwrap_err().contains("BudgetExceeded"));
        assert!(!root.join("unexpected.txt").exists());
    }
}

#[test]
fn task_parent_identity_survives_a_completed_provider_that_consumed_task_ids() {
    let source = r#"def incidental() -> int !{}:
    return 1
@provides("agent.execute")
def provider(packet: dict[str, any]) -> str !{fs.write, agent.spawn}:
    if packet["agent"] == "warm":
        child = spawn incidental()
        ignored = child.join()?
        return "warm"
    fs.append("mutation.txt", "x")
    return str(1 // 0)
model backend = model("backend")
agent warm(input: str) -> str by backend:
    sem "Complete a sibling"
    budget model_calls=1
agent mutate(input: str) -> str by backend:
    sem "Perform the mutation"
    budget model_calls=1
circuit owner() -> str !{model.invoke, agent.spawn}:
    budget agent_calls=4, spawn_depth=3
    first = warm("first")
    child = spawn mutate("second")
    return child.join()?
def main() -> str !{model.invoke, agent.spawn}:
    return owner()
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        run(&root, vm).unwrap_err();
        let id = circuit_id(&root);
        assert_eq!(fs::read_to_string(root.join("mutation.txt")).unwrap(), "x");
        let resumed = sema_runtime::resume_circuit_project(&root, &id)
            .err()
            .unwrap();
        assert!(resumed.contains("without verified completion"), "{resumed}");
        assert_eq!(fs::read_to_string(root.join("mutation.txt")).unwrap(), "x");
    }
}

#[test]
fn logical_newlines_are_semantic_while_comment_lines_are_not() {
    let source = r#"def value() -> any !{}:
    return
    -1
@provides("agent.execute")
def provider(packet: dict[str, any]) -> str !{}:
    return str(value())
model backend = model("backend")
agent worker(input: str) -> str by backend:
    sem "Use value"
    budget model_calls=1
circuit owner() -> str !{model.invoke}:
    result = worker("input")
    ready = signal[bool]("ready").wait()
    return result
def main() -> str !{model.invoke, fs.write}:
    fs.append("entry.txt", "x")
    return owner()
"#;
    let root = project(source);
    assert!(run(&root, false).unwrap_err().contains("NeedsSignal"));
    let id = circuit_id(&root);
    fs::write(
        root.join("src/main.sema"),
        source.replace("    return\n    -1", "    return -1"),
    )
    .unwrap();
    let error = sema_runtime::resume_circuit_project(&root, &id)
        .err()
        .unwrap();
    assert!(error.contains("NeedsReconciliation"), "{error}");
    assert_eq!(fs::read_to_string(root.join("entry.txt")).unwrap(), "x");
}

#[test]
fn changed_model_configuration_rejects_before_entrypoint_effects() {
    let source = COMPLETED_AGENT.replace("def main() -> str !{model.invoke, fs.read}:\n    return owner()",
        "def main() -> str !{model.invoke, fs.read, fs.write}:\n    fs.append(\"entry.txt\", \"x\")\n    return owner()");
    let root = project(&source);
    fs::write(root.join("switch.txt"), "0").unwrap();
    run(&root, false).unwrap_err();
    let id = circuit_id(&root);
    fs::write(
        root.join("sema.toml"),
        "[engine]\ndeterministic = true\nseed = 777\n",
    )
    .unwrap();
    assert!(sema_runtime::resume_circuit_project(&root, &id)
        .err()
        .unwrap()
        .contains("NeedsReconciliation"));
    assert_eq!(fs::read_to_string(root.join("entry.txt")).unwrap(), "x");
}

#[test]
fn nested_function_policy_is_retained_by_its_spawned_work() {
    let source = r#"policy ReadOnly:
    forbid fs.write
def work() -> int !{fs.write}:
    fs.write("unexpected.txt", "x")
    return 1
def make() -> any !{fs.write, agent.spawn}:
    with policy(ReadOnly):
        def closure() -> any !{fs.write, agent.spawn}:
            return spawn work()
        return closure
def main() -> str !{fs.write, agent.spawn}:
    fn = make()
    expect value = fn():
        return "wrong"
    except Denied as error:
        return error.kind
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "Denied");
        assert!(!root.join("unexpected.txt").exists());
    }
}

#[test]
fn imported_monitors_follow_aliases_stored_functions_and_not_same_named_siblings() {
    for (import, target, call) in [
        ("from a import observed as selected", "selected", "selected"),
        (
            "import a as selected",
            "selected.observed",
            "selected.observed",
        ),
        (
            "from exports import alias as selected",
            "selected",
            "selected",
        ),
    ] {
        let source = format!(
            r#"{import}
import b
monitor watch on {target}:
    capture result
    test conformal_martingale(alpha=0.01)
    on undecided:
        memory.set("observed", "yes")
def main() -> any !{{memory.read, memory.write}}:
    b.observed()
    before = memory.get("observed")
    stored = {call}
    stored()
    return [before, memory.get("observed")]
"#
        );
        for vm in [false, true] {
            let root = project(&source);
            fs::write(
                root.join("src/a.sema"),
                "pub def observed() -> None !{}:\n    return None\n",
            )
            .unwrap();
            fs::write(
                root.join("src/b.sema"),
                "pub def observed() -> None !{}:\n    return None\n",
            )
            .unwrap();
            fs::write(
                root.join("src/exports.sema"),
                "pub from a import observed as alias\n",
            )
            .unwrap();
            check_clean(&root);
            assert_eq!(run(&root, vm).unwrap(), "[None, \"yes\"]");
        }
    }
}

#[test]
fn equal_monitor_names_keep_distinct_declarations_and_reaction_modules() {
    let source = "import a\nimport b\ndef main() -> any !{memory.read, memory.write}:\n    a.observed()\n    b.observed()\n    return [memory.get(\"a\"), memory.get(\"b\")]\n";
    for vm in [false, true] {
        let root = project(source);
        for module in ["a", "b"] {
            fs::write(
                root.join(format!("src/{module}.sema")),
                format!(
                    r#"NAME = "{module}"
pub def observed() -> None !{{}}:
    return None
monitor watch on observed:
    capture result
    test conformal_martingale(alpha=0.01)
    on undecided:
        memory.set(NAME, NAME)
"#
                ),
            )
            .unwrap();
        }
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "[\"a\", \"b\"]");
    }
}

#[test]
fn invalid_imported_monitor_targets_reject_before_top_level_effects() {
    for (target, needle) in [
        ("lib.missing", "missing"),
        ("lib.private", "private"),
        ("lib.Record", "callable"),
        ("lib", "namespace"),
        ("lib.visible.missing", "member"),
    ] {
        let root = project(&format!("import lib\nmonitor watch on {target}:\n    capture result\n    test conformal_martingale(alpha=0.01)\nfs.write(\"unexpected.txt\", \"x\")\ndef main() -> None !{{}}:\n    return None\n"));
        fs::write(root.join("src/lib.sema"), "pub def visible() -> None !{}:\n    return None\ndef private() -> None !{}:\n    return None\npub struct Record:\n    value: int\n").unwrap();
        check_contains(&root, needle);
        assert!(run(&root, false).unwrap_err().contains(needle));
        assert!(!root.join("unexpected.txt").exists());
    }
}

#[test]
fn context_source_gate_precedes_slots_and_transition_effects() {
    let source = r#"def record(value: str) -> str !{fs.write}:
    fs.append("unexpected.txt", value)
    return value
context Stage:
    state idle | done
    slot output = record("slot")
    transition done -> idle on go(message):
        replace slot output = record(message)
@provides("generate")
def provider(prompt: str, max_tokens: int) -> str !{}:
    return "\"ok\""
model backend = model("backend")
simulate def action(text: str) -> str !{model.invoke, fs.write} by backend:
    sem "Use the context"
    use context Stage.go(text)
    budget model_calls=1
def main() -> str !{model.invoke, fs.write}:
    return action("transition")
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert!(run(&root, vm).unwrap_err().contains("ProtocolViolation"));
        assert!(!root.join("unexpected.txt").exists());
    }
}

#[test]
fn context_formals_receive_evaluated_caller_arguments_in_the_context_module() {
    let source = r#"def record(message: str) -> bool !{fs.write}:
    fs.append("context.txt", message)
    return true
context Stage:
    state idle | done
    slot output = ""
    transition idle -> done on go(message):
        replace slot output = message
        ensure self.slot_output == message
        ensure record(message)
@provides("generate")
def provider(prompt: str, max_tokens: int) -> str !{}:
    return "\"ok\""
model backend = model("backend")
simulate def action(input: str) -> str !{model.invoke, fs.write} by backend:
    sem "Use the context"
    use context Stage.go(message=input)
    budget model_calls=1
def main() -> str !{model.invoke, fs.write}:
    return action("bound")
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "ok");
        assert_eq!(
            fs::read_to_string(root.join("context.txt")).unwrap(),
            "bound"
        );
    }
}

#[test]
fn parallel_stream_is_rejected_in_bodies_defaults_fields_and_nested_expressions() {
    for source in [
        "def main() -> any !{}:\n    return parallel stream [1, 2] map x => x\n",
        "def unused() -> any !{}:\n    return parallel stream [1, 2] filter x => true\ndef main() -> None !{}:\n    return None\n",
        "def unused(value: any = parallel stream [1, 2] map x => x) -> any !{}:\n    return value\ndef main() -> None !{}:\n    return None\n",
        "struct Record:\n    value: any = parallel stream [1, 2] map x => x\ndef main() -> None !{}:\n    return None\n",
        "def main() -> any !{}:\n    return [parallel stream [1, 2] map x => x]\n",
    ] {
        let root = project(source);
        check_contains(&root, "parallel stream");
        for vm in [false, true] { assert!(run(&root, vm).unwrap_err().contains("parallel stream")); }
    }
    let root = project("def iterable() -> list[int] !{fs.write}:\n    fs.write(\"unexpected.txt\", \"x\")\n    return [1]\ndef main() -> any !{fs.write}:\n    return parallel stream iterable() map x => x\n");
    assert!(run(&root, false).unwrap_err().contains("parallel stream"));
    assert!(!root.join("unexpected.txt").exists());
}

#[test]
fn resolver_checks_agent_and_bridge_sema_expressions_without_foreign_name_laundering() {
    for source in [
        "model backend = model(\"backend\")\nagent worker(input: str = unknown_default) -> str by backend:\n    sem \"Work\"\n    budget model_calls=1\n",
        "model backend = model(\"backend\")\nagent worker(input: str) -> str by backend:\n    sem \"Work\"\n    use tools [unknown_tool]\n    budget model_calls=1\n",
        "bridge python.isolated calc:\n    expose def value(input: int = unknown_default) -> int !{ffi.call}:\n        ensure result > unknown_contract\n    begin python\n        def value(input):\n            return foreign_only + input\n    end python\n",
        "def main() -> any !{}:\n    correlation invented=unknown_reference\n    return invented\n",
    ] {
        let root = project(source);
        check_contains(&root, "undefined");
    }
    let root = project("bridge python.isolated calc:\n    expose def value(input: int) -> int !{ffi.call}:\n        ensure result >= 0\n    begin python\n        def value(input):\n            return foreign_only + input\n    end python\ndef main() -> None !{}:\n    return None\n");
    check_clean(&root);
}

#[test]
fn inferred_imported_tool_rows_require_caller_authority_and_preserve_scopes() {
    for (import, tool) in [
        ("from tools import write as selected", "selected"),
        ("import tools as selected", "selected.write"),
    ] {
        let source = format!("{import}\nmodel backend = model(\"backend\")\nagent worker(input: str) -> str by backend:\n    sem \"Use the tool\"\n    use tools [{tool}]\n    budget model_calls=1\n@provides(\"agent.execute\")\ndef provider(packet: dict[str, any]) -> str !{{}}:\n    return \"ok\"\ndef main() -> str !{{model.invoke}}:\n    return worker(\"input\")\n");
        let root = project(&source);
        fs::write(root.join("src/tools.sema"), "def edge(value: str) -> str !{fs.write(\"allowed/**\")}:\n    fs.write(\"allowed/out.txt\", value)\n    return value\npub def write(value: str) -> str:\n    return edge(value)\n").unwrap();
        check_contains(&root, "fs.write");
        assert!(run(&root, false).unwrap_err().contains("Denied"));
        assert!(!root.join("allowed/out.txt").exists());
    }
}

#[test]
fn math_scope_resolves_sequential_values_local_capture_binders_and_quoted_symbols() {
    let source = r#"equation scoped(x: int) -> any:
    n := x + 1
    local(y) := y + n
    return [local(2), Σ_{i ∈ 0..3} (x + i), diff("x"^2, "x")]
def main() -> any !{}:
    return scoped(3)
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        let result = run(&root, vm).unwrap();
        assert!(result.starts_with("[6, 12,"), "{result}");
        assert!(result.contains("x"), "{result}");
    }
    for source in [
        "equation bad(x: int) -> any:\n    first := later + x\n    later := 1\n    return first\n",
        "equation bad() -> any:\n    local(x) := x + 1\n    return x\n",
        "equation bad() -> any:\n    value := Σ_{i ∈ 0..3} i\n    return i\n",
        "equation bad() -> any:\n    return sym(unquoted)\n",
    ] {
        check_contains(&project(source), "undefined mathematical name");
    }
}

#[test]
fn imported_equations_use_their_defining_module_in_interpreter_and_native_kernel() {
    for annotation in ["int", "f64"] {
        let source = format!("from a import observed as left\nfrom b import observed as right\nequation combined(x: {annotation}) -> any:\n    return [left(x), right(x)]\ndef main() -> any !{{}}:\n    return combined(1)\n");
        for vm in [false, true] {
            let root = project(&source);
            for (module, amount) in [("a", 1), ("b", 100)] {
                fs::write(root.join(format!("src/{module}.sema")), format!("equation helper(x: {annotation}) -> {annotation}:\n    return x + {amount}\npub equation observed(x: {annotation}) -> {annotation}:\n    return helper(x)\n")).unwrap();
            }
            check_clean(&root);
            let expected = if annotation == "f64" {
                "[2.0, 101.0]"
            } else {
                "[2, 101]"
            };
            assert_eq!(run(&root, vm).unwrap(), expected);
        }
    }
}

#[test]
fn published_di_model_provider_snippet_executes_real_configuration_and_injection() {
    let document = include_str!("../../../docs/LANGUAGE.md");
    let section = document
        .split("### 5.15 Native configuration and dependency injection")
        .nth(1)
        .unwrap();
    let source = section
        .split("```sema\n")
        .nth(1)
        .unwrap()
        .split("```")
        .next()
        .unwrap();
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        let value = run(&root, vm).unwrap();
        assert!(
            value.contains("\"model_id\": \"configured-writer\""),
            "{value}"
        );
        assert!(
            value.contains("\"checkpoint_dir\": \"state/checkpoints\""),
            "{value}"
        );
        assert!(value.contains("\"max_tokens\": 4096"), "{value}");
        assert!(value.contains("\"tenant\": \"demo\""), "{value}");
    }
}

#[test]
fn lambda_policy_is_reapplied_before_its_owned_spawn_is_drained() {
    let source = r#"policy ReadOnly:
    forbid fs.write
def work() -> int !{fs.write}:
    fs.write("unexpected.txt", "x")
    return 1
def make() -> any !{fs.write, agent.spawn}:
    with policy(ReadOnly):
        return lambda: spawn work()
def main() -> str !{fs.write, agent.spawn}:
    fn = make()
    expect value = fn():
        return "wrong"
    except TaskError as error:
        return error.cause.kind
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "Denied");
        assert!(!root.join("unexpected.txt").exists());
    }
}

#[test]
fn parameter_selected_tools_are_bound_once_and_act_with_their_real_authority() {
    let source = r#"def other(value: str) -> str !{net.connect}:
    return value
def tool(value: str) -> str !{fs.write}:
    fs.append("tool.txt", value)
    return value
@provides("agent.execute")
def provider(packet: dict[str, any]) -> str !{fs.write}:
    return tool(packet["inputs"]["input"])
model backend = model("backend")
agent worker(input: str, index: int) -> str by backend:
    sem "Use the selected tool"
    use tools [[other, tool][index]]
    budget model_calls=1
def main() -> str !{model.invoke, fs.write}:
    return worker("acted", 1)
"#;
    for vm in [false, true] {
        let root = project(source);
        assert_eq!(run(&root, vm).unwrap(), "acted");
        assert_eq!(fs::read_to_string(root.join("tool.txt")).unwrap(), "acted");
    }
    let durable = source.replace("def main() -> str !{model.invoke, fs.write}:\n    return worker(\"acted\", 1)",
        "circuit owner() -> str !{model.invoke, fs.write}:\n    return worker(\"acted\", 1)\ndef main() -> str !{model.invoke, fs.write}:\n    return owner()");
    let root = project(&durable);
    let error = run(&root, false).unwrap_err();
    assert!(error.contains("durable tool selection"), "{error}");
    assert!(!root.join("tool.txt").exists());
}

#[test]
fn wildcard_and_custom_tool_authority_cannot_be_inferred_as_pure() {
    for authority in [
        "*",
        "vendor.action",
        "net.connect",
        "ffi.call",
        "event.emit",
        "memory.write",
    ] {
        let source = format!("def tool(value: str) -> str !{{{authority}}}:\n    return value\n@provides(\"agent.execute\")\ndef provider(packet: dict[str, any]) -> str !{{fs.write}}:\n    fs.append(\"unexpected.txt\", \"x\")\n    return \"ok\"\nmodel backend = model(\"backend\")\nagent worker(input: str) -> str by backend:\n    sem \"Use delegated authority\"\n    use tools [tool]\n    budget model_calls=1\ndef main() -> str !{{model.invoke}}:\n    return worker(\"input\")\n");
        let root = project(&source);
        check_contains(&root, if authority == "*" { "*" } else { authority });
        assert!(run(&root, false).unwrap_err().contains("Denied"));
        assert!(!root.join("unexpected.txt").exists());
    }
}

#[test]
fn context_formal_types_defaults_and_argument_conflicts_are_checked() {
    let base = r#"context Stage:
    state idle | done
    slot output = 0
    transition idle -> done on go(amount: int = 2):
        replace slot output = amount
        ensure amount == 2
@provides("generate")
def provider(prompt: str, max_tokens: int) -> str !{}:
    return "\"ok\""
model backend = model("backend")
simulate def action() -> str !{model.invoke} by backend:
    sem "Use context default"
    use context Stage.go()
    budget model_calls=1
def main() -> str !{model.invoke}:
    return action()
"#;
    for vm in [false, true] {
        let root = project(base);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "ok");
        for call in [
            "Stage.go(2, amount=2)",
            "Stage.go(unknown=2)",
            "Stage.go(\"wrong\")",
        ] {
            let root = project(&base.replace("Stage.go()", call));
            assert!(run(&root, vm).unwrap_err().contains("TypeError"));
        }
    }
}

#[test]
fn changed_dynamic_tool_closure_capture_cannot_reuse_a_completed_mutation() {
    let source = r#"from std.agents import AgentSpec, AgentEnvelope, Budget
def make(prefix: str) -> any !{}:
    def selected(input: str) -> str !{}:
        return prefix + input
    return selected
@provides("agent.execute")
def provider(packet: dict[str, any]) -> str !{fs.write}:
    fs.append("effect.txt", "x")
    return packet["inputs"]["input"]
def build(selected: any) -> any !{}:
    spec = AgentSpec(name="dynamic", input_type="str", output_type="str", sem="Use the selected pool",
                     model="bounded", tools=[selected], completion="contract",
                     budget=Budget(model_calls=1, tokens=128, agent_calls=0, spawn_depth=0))
    envelope = AgentEnvelope(input_type="str", output_type="str", allowed_models=["bounded"],
                             tools=[selected], budget=Budget(model_calls=1, tokens=128, agent_calls=0, spawn_depth=0))
    return Agent.build(spec, under=envelope)?
circuit owner(actor: any) -> str !{model.invoke, fs.read}:
    result = actor("input")
    ignored = 1 // int(fs.read("switch.txt"))
    return result
def main() -> str !{model.invoke, fs.read}:
    selected = make(fs.read("capture.txt"))
    return owner(build(selected))
"#;
    let root = project(source);
    fs::write(root.join("capture.txt"), "first").unwrap();
    fs::write(root.join("switch.txt"), "0").unwrap();
    run(&root, false).unwrap_err();
    let id = circuit_id(&root);
    fs::write(root.join("capture.txt"), "changed").unwrap();
    fs::write(root.join("switch.txt"), "1").unwrap();
    let error = sema_runtime::resume_circuit_project(&root, &id)
        .err()
        .unwrap();
    assert!(error.contains("NeedsReconciliation"), "{error}");
    assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
}

#[test]
fn changed_effective_policy_does_not_launder_a_completed_mutating_output() {
    let source = COMPLETED_AGENT.replace("circuit owner() -> str !{model.invoke, fs.read}:\n    budget agent_calls=1\n    value = worker()",
        "policy Open:\n    justification \"Explicit local authority\"\npolicy ReadOnly:\n    forbid fs.write\ncircuit owner() -> str !{model.invoke, fs.read}:\n    budget agent_calls=1\n    mut chosen = Open\n    if fs.read(\"policy.txt\") == \"read\":\n        chosen = ReadOnly\n    mut value = \"\"\n    with policy(chosen):\n        value = worker()");
    let root = project(&source);
    fs::write(root.join("policy.txt"), "open").unwrap();
    fs::write(root.join("switch.txt"), "0").unwrap();
    run(&root, false).unwrap_err();
    let id = circuit_id(&root);
    fs::write(root.join("policy.txt"), "read").unwrap();
    fs::write(root.join("switch.txt"), "1").unwrap();
    let error = sema_runtime::resume_circuit_project(&root, &id)
        .err()
        .unwrap();
    assert!(error.contains("NeedsReconciliation"), "{error}");
    assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
}

#[test]
fn completed_call_pins_output_against_coherent_memo_and_artifact_replacement() {
    use sha2::{Digest, Sha256};
    let root = project(COMPLETED_AGENT);
    fs::write(root.join("switch.txt"), "0").unwrap();
    run(&root, false).unwrap_err();
    let id = circuit_id(&root);
    let dir = root.join(".sema/runs").join(&id);
    let memo = fs::read_dir(dir.join("memos"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .unwrap();
    let forged = "\"forged\"";
    let digest = format!("{:x}", Sha256::digest(forged.as_bytes()));
    fs::write(&memo, forged).unwrap();
    fs::write(dir.join("artifacts").join(format!("{digest}.json")), forged).unwrap();
    fs::write(root.join("switch.txt"), "1").unwrap();
    let error = sema_runtime::resume_circuit_project(&root, &id)
        .err()
        .unwrap();
    assert!(error.contains("NeedsReconciliation"), "{error}");
    assert!(error.contains("committed artifact identity"), "{error}");
    assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
}

#[test]
fn changed_effective_model_configuration_cannot_reuse_completed_mutations() {
    let source = COMPLETED_AGENT.replace("model backend = model(\"backend\")",
        "model base = model(\"backend\")\nbackend = base.with({\"temperature\": float(fs.read(\"model.txt\"))})");
    let root = project(&source);
    fs::write(root.join("model.txt"), "0.2").unwrap();
    fs::write(root.join("switch.txt"), "0").unwrap();
    run(&root, false).unwrap_err();
    let id = circuit_id(&root);
    fs::write(root.join("model.txt"), "0.8").unwrap();
    fs::write(root.join("switch.txt"), "1").unwrap();
    let error = sema_runtime::resume_circuit_project(&root, &id)
        .err()
        .unwrap();
    assert!(error.contains("NeedsReconciliation"), "{error}");
    assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
}

#[test]
fn changed_global_default_binding_cannot_reuse_a_completed_mutation() {
    let source = COMPLETED_AGENT.replace(
        "agent worker(input: str = \"one\")",
        "default_input = fs.read(\"input.txt\")\nagent worker(input: str = default_input)",
    );
    let root = project(&source);
    fs::write(root.join("input.txt"), "one").unwrap();
    fs::write(root.join("switch.txt"), "0").unwrap();
    run(&root, false).unwrap_err();
    let id = circuit_id(&root);
    fs::write(root.join("input.txt"), "different").unwrap();
    fs::write(root.join("switch.txt"), "1").unwrap();
    let error = sema_runtime::resume_circuit_project(&root, &id)
        .err()
        .unwrap();
    assert!(error.contains("NeedsReconciliation"), "{error}");
    assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
}

#[test]
fn durable_namespace_helpers_use_real_schema_policy_model_and_default_identities() {
    let source = COMPLETED_AGENT
        .replace(
            "@provides(\"agent.execute\")",
            "import helpers as helpers\n@provides(\"agent.execute\")",
        )
        .replace(
            "return packet[\"inputs\"][\"input\"]",
            "return helpers.wrap(packet[\"inputs\"][\"input\"])",
        );
    let root = project(&source);
    fs::write(
        root.join("src/helpers.sema"),
        r#"suffix = fs.read("suffix.txt")
policy ReadOnly:
    forbid fs.write
model identity = model("scope-model")
pub struct Response:
    text: str
    tail: str = suffix
pub def wrap(input: str) -> str !{}:
    with policy(ReadOnly):
        value = Response(text=input)
        return identity.id + "-" + value.text + value.tail
"#,
    )
    .unwrap();
    fs::write(root.join("suffix.txt"), "!").unwrap();
    fs::write(root.join("switch.txt"), "0").unwrap();
    check_clean(&root);
    assert!(run(&root, false).unwrap_err().contains("DivisionByZero"));
    let id = circuit_id(&root);
    fs::write(root.join("switch.txt"), "1").unwrap();
    fs::write(root.join("suffix.txt"), "?").unwrap();
    let error = sema_runtime::resume_circuit_project(&root, &id)
        .err()
        .unwrap();
    assert!(error.contains("NeedsReconciliation"), "{error}");
    assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
}

#[test]
fn failed_default_binding_cancels_the_callees_owned_default_task() {
    let source = r###"def write() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 1

def owner(task: any = spawn write(), divisor: int = 1 // 0) -> None !{fs.write, agent.spawn}:
    return None

def main() -> str !{fs.write, agent.spawn}:
    expect value = owner():
        return "wrong"
    except DivisionByZero:
        return "handled"
"###;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "handled");
        assert!(!root.join("unexpected.txt").exists());
    }
}

#[test]
fn failed_propagation_cancels_scope_and_compatible_result_callable_children() {
    let sources = [
        r###"def write() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 1

def main() -> any !{fs.read, fs.write, agent.spawn}:
    scope:
        pending = spawn write()
        raw = fs.read_text("missing.txt")?
    return raw
"###,
        r#"def write() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 1
def owner() -> Result[int, IoError] !{fs.read, fs.write, agent.spawn}:
    child = spawn write()
    value = fs.read_text("missing.txt")?
    return Ok(1)
def main() -> any !{fs.read, fs.write, agent.spawn}:
    return owner()
"#,
    ];
    for source in sources {
        for vm in [false, true] {
            let root = project(source);
            check_clean(&root);
            let outcome = run(&root, vm);
            assert!(format!("{outcome:?}").contains("IoError"));
            assert!(!root.join("unexpected.txt").exists());
        }
    }
}

#[test]
fn nested_type_changes_do_not_reuse_a_completed_mutating_leaf() {
    let source = r###"@provides("agent.execute")
def execute(packet: dict[str, any]) -> str !{fs.write}:
    fs.append("effect.txt", "x")
    return str(packet["inputs"]["input"][0])

model backend = model("backend")
agent worker(input: list[any]) -> str by backend:
    sem "Return the supplied nested value"
    budget model_calls=1

circuit owner() -> str !{model.invoke, fs.read}:
    budget agent_calls=1
    input = [(1, 2)] if fs.read("flag.txt") == "tuple" else [[1, 2]]
    value = worker(input)
    ignored = 1 // int(fs.read("switch.txt"))
    return value

def main() -> str !{model.invoke, fs.read}:
    return owner()
"###;
    for vm in [false, true] {
        let root = project(source);
        fs::write(root.join("flag.txt"), "tuple").unwrap();
        fs::write(root.join("switch.txt"), "0").unwrap();
        check_clean(&root);
        run(&root, vm).unwrap_err();
        let id = circuit_id(&root);
        fs::write(root.join("flag.txt"), "list").unwrap();
        fs::write(root.join("switch.txt"), "1").unwrap();
        let error = sema_runtime::resume_circuit_project(&root, &id)
            .err()
            .expect("resume must fail");
        assert!(error.contains("NeedsReconciliation"), "{error}");
        assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
    }
}

#[test]
fn supervision_recovers_child_failure_discovered_during_return() {
    let source = r###"def bad() -> int !{}:
    return 1 // 0
def main() -> int !{agent.spawn}:
    supervise work:
        restart limit=1
        fallback 42
        child = spawn bad()
        return 9
"###;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "42");
    }
}

#[test]
fn release_failure_preserves_propagated_io_error_and_cleanup_cause() {
    let source = r###"struct Lease:
    def release() -> None !{}:
        ignored = 1 // 0
        return None
def body() -> str !{fs.read}:
    with Lease():
        return fs.read_text("missing.txt")?
def main() -> any !{fs.read}:
    expect value = body():
        return "unexpected"
    except IoError as original:
        return [original.kind, original.release_error.kind]
"###;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "[\"IoError\", \"DivisionByZero\"]");
    }
}

#[test]
fn local_math_callback_retains_sibling_scope_across_top_level_invocation() {
    let source = r###"equation invoke(f, x) -> any:
    return f(x)
equation outer(n) -> any:
    helper(x) := x + 1
    local(x) := helper(x) + n
    return invoke(local, 2)
def main() -> any !{}:
    return outer(3)
"###;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "6");
    }
}

#[test]
fn context_selects_the_initial_source_and_event_not_the_first_event() {
    let source = r###"context Stage:
    state idle | done
    slot output = 0
    transition done -> idle on go():
        replace slot output = 1
    transition idle -> done on go():
        replace slot output = 2
        ensure self.slot_output == 2
@provides("generate")
def provider(prompt: str, max_tokens: int) -> str !{}:
    return "\"ok\""
model backend = model("backend")
simulate def action() -> str !{model.invoke} by backend:
    sem "Use context"
    use context Stage.go()
    budget model_calls=1
def main() -> str !{model.invoke}:
    return action()
"###;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "ok");
    }
}

#[test]
fn imported_monitor_meets_callee_and_declaration_module_policies() {
    for vm in [false, true] {
        let root = project(
            r###"import lib
def main() -> any !{fs.write}:
    return lib.observed()
"###,
        );
        fs::write(
            root.join("src/lib.sema"),
            r###"policy NoWrites:
    forbid fs.write
policy attach NoWrites
pub def observed() -> None !{}:
    return None
monitor watch on observed:
    capture result
    test conformal_martingale(alpha=0.01)
    on undecided:
        fs.append("unexpected.txt", "x")
"###,
        )
        .unwrap();
        check_clean(&root);
        let error = run(&root, vm).unwrap_err();
        assert!(
            error.contains("NoWrites") && error.contains("Denied"),
            "{error}"
        );
        assert!(!root.join("unexpected.txt").exists());
    }
}

#[test]
fn resolved_homonym_declared_authority_is_not_replaced_by_pure_body() {
    let root = project(
        r###"import a
import b
def main() -> any !{}:
    return a.wrapper()
"###,
    );
    fs::write(
        root.join("src/a.sema"),
        r###"def helper() -> int !{fs.write}:
    return 1
pub def wrapper() -> int:
    return helper()
"###,
    )
    .unwrap();
    fs::write(
        root.join("src/b.sema"),
        r###"pub def helper() -> int !{}:
    return 2
"###,
    )
    .unwrap();
    check_contains(&root, "fs.write");
}

#[test]
fn wrapped_reconciliation_bypasses_restart_fallback_and_suspends_circuit() {
    for vm in [false, true] {
        let root = project(
            r###"@provides("agent.execute")
def execute(packet: dict[str, any]) -> str !{fs.write}:
    fs.append("effect.txt", "x")
    return str(1 // 0)
model backend = model("backend")
agent worker(input: str) -> str by backend:
    sem "Return input"
    budget model_calls=1
circuit owner() -> str !{model.invoke, agent.spawn}:
    budget agent_calls=3
    supervise work:
        restart limit=1
        fallback "unsafe"
        child = spawn worker("one")
    return "done"
def main() -> str !{model.invoke, agent.spawn, observe.record}:
    value = owner()
    print(value)
    return value
"###,
        );
        check_clean(&root);
        let error = run(&root, vm).unwrap_err();
        assert!(error.contains("NeedsReconciliation"), "{error}");
        assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
        let id = circuit_id(&root);
        assert!(
            fs::read_to_string(root.join(".sema/runs").join(id).join("state.json"))
                .unwrap()
                .contains("\"status\":\"suspended\"")
        );
    }
}

#[test]
fn a_second_owner_failure_cannot_hide_an_observed_suspended_child() {
    for vm in [false, true] {
        let root = project(
            r###"@provides("agent.execute")
def execute(packet: dict[str, any]) -> str !{fs.write}:
    fs.append("effect.txt", "x")
    return str(1 // 0)
model backend = model("backend")
agent worker(input: str) -> str by backend:
    sem "Return input"
    budget model_calls=1
circuit owner() -> str !{model.invoke, agent.spawn}:
    budget agent_calls=3
    supervise work:
        restart limit=1
        fallback "unsafe"
        child = spawn worker("one")
        observed = child.join()
        ignored = 1 // 0
    return "done"
def main() -> str !{model.invoke, agent.spawn, observe.record}:
    value = owner()
    print(value)
    return value
"###,
        );
        check_clean(&root);
        run(&root, vm).unwrap_err();
        assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
        let id = circuit_id(&root);
        assert!(
            fs::read_to_string(root.join(".sema/runs").join(id).join("state.json"))
                .unwrap()
                .contains("\"status\":\"suspended\"")
        );
    }
}

#[test]
fn imported_effectful_default_uses_ordinary_durable_admission_once() {
    for vm in [false, true] {
        let root = project(
            r###"from lib import worker
circuit owner() -> any !{model.invoke, fs.write}:
    budget agent_calls=2, model_calls=2
    return parallel [worker(x) for x in ["one"]]
def main() -> any !{model.invoke, fs.write}:
    return owner()
"###,
        );
        fs::write(
            root.join("src/lib.sema"),
            r###"def acquire() -> int !{fs.write}:
    fs.append("effect.txt", "x")
    return 1 // 0
@provides("agent.execute")
def provider(packet: dict[str, any]) -> str !{}:
    return packet["inputs"]["input"]
model backend = model("backend")
pub agent worker(input: str, extra: int = acquire()) -> str by backend:
    sem "Return input"
    budget model_calls=1
"###,
        )
        .unwrap();
        check_clean(&root);
        run(&root, vm).unwrap_err();
        let id = circuit_id(&root);
        let error = sema_runtime::resume_circuit_project(&root, &id)
            .err()
            .expect("resume must fail");
        assert!(error.contains("NeedsReconciliation"), "{error}");
        assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
    }
}

#[test]
fn failed_isolated_workers_settle_real_generation_and_agent_spend() {
    for vm in [false, true] {
        let root = project(
            r###"@provides("generate")
def provider(prompt: str, max_tokens: int) -> str !{memory.write}:
    memory.set("called", true)
    return "\"ok\""
model backend = model("backend")
agent worker(input: str) -> str by backend:
    sem "Return ok"
    ensure result != "ok"
    budget model_calls=1
circuit owner() -> str !{model.invoke}:
    budget agent_calls=1, model_calls=1
    expect first = parallel [worker(x) for x in ["one"]]:
        pass
    except ParallelError:
        pass
    expect second = parallel [worker(x) for x in ["two"]]:
        pass
    except ParallelError:
        pass
    return "done"
def main() -> str !{model.invoke, observe.record}:
    result = owner()
    print(result)
    return result
"###,
        );
        check_clean(&root);
        let error = run(&root, vm).unwrap_err();
        assert!(error.contains("BudgetExceeded"), "{error}");
        let id = circuit_id(&root);
        let state =
            fs::read_to_string(root.join(".sema/runs").join(&id).join("state.json")).unwrap();
        assert!(
            state.contains("\"model_calls\":1") && state.contains("\"agent_calls\":1"),
            "{state}"
        );
        let generations = fs::read_dir(root.join(".sema/runs"))
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("run-"))
            .map(|entry| fs::read_to_string(entry.path().join("journal.jsonl")).unwrap())
            .map(|journal| {
                journal
                    .lines()
                    .filter(|line| {
                        line.contains("\"kind\":\"decision\"")
                            && line.contains("\"decision\":\"model.invoke\"")
                            && line.contains("\"verdict\":\"ok\"")
                    })
                    .count()
            })
            .sum::<usize>();
        assert_eq!(
            generations, 1,
            "one actual generation, not two caught failures"
        );
        let resumed = sema_runtime::resume_circuit_project(&root, &id)
            .err()
            .expect("resume must fail");
        assert!(
            resumed.contains("BudgetExceeded") || resumed.contains("NeedsReconciliation"),
            "{resumed}"
        );
    }
}

#[test]
fn memo_artifacts_preserve_struct_and_nested_tuple_types() {
    let source = r###"struct Packet:
    value: list[any]
@provides("agent.execute")
def execute(packet: dict[str, any]) -> any !{fs.write}:
    fs.append("effect.txt", "x")
    return packet["inputs"]["input"]
model backend = model("backend")
agent worker(input: any) -> any by backend:
    sem "Return the typed input"
    budget model_calls=1
circuit owner() -> any !{model.invoke, fs.read}:
    value = worker(Packet(value=[(1, 2)]))
    ignored = 1 // int(fs.read("switch.txt"))
    return str(value.value[0])
def main() -> any !{model.invoke, fs.read}:
    return owner()
"###;
    for vm in [false, true] {
        let root = project(source);
        fs::write(root.join("switch.txt"), "0").unwrap();
        check_clean(&root);
        run(&root, vm).unwrap_err();
        let id = circuit_id(&root);
        fs::write(root.join("switch.txt"), "1").unwrap();
        let result = sema_runtime::resume_circuit_project(&root, &id).unwrap();
        assert_eq!(result.main_result.display(), "(1, 2)");
        assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
    }
}

#[test]
fn isolated_transport_preserves_struct_tuple_and_native_csr_values() {
    let source = r###"struct Packet:
    value: list[any]
@provides("agent.execute")
def execute(packet: dict[str, any]) -> any !{}:
    return packet["inputs"]["input"]
model backend = model("backend")
agent worker(input: any) -> any by backend:
    sem "Return the typed input"
    budget model_calls=1
circuit owner() -> any !{model.invoke}:
    budget agent_calls=2
    inputs = [Packet(value=[(1, 2)]), sparse(2, 2, [0, 0, 1], [0, 1, 1], [1.0, 2.0, 4.0])]
    values = parallel [worker(input) for input in inputs]
    dense = list(sparse_matmul(values[1], [1.0, 1.0]))
    ensure dense == [3.0, 4.0]
    return [str(values[0].value[0]), dense]
def main() -> any !{model.invoke}:
    return owner()
"###;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        let result = run(&root, vm).unwrap();
        assert!(result.contains("(1, 2)"), "{result}");
        // The source's hard contract independently checks the exact CSR product.
    }
}

#[test]
fn constructor_and_parse_share_field_refinements_and_typed_failure_payloads() {
    let source = r#"struct Settings:
    amount: Quantity[mol] = 2mol sem "Nonnegative amount" where value >= 0mol
    shape: list[int] = [2, 3] where len(value) == 2 and value[0] >= 2 and value[1] >= 2
def main() -> any !{}:
    mut rejected = false
    expect invalid = Settings(amount=1mol, shape=[1, 1]):
        pass
    except ContractViolation as failure:
        ensure failure.field_path == "Settings.shape"
        ensure failure.raw_value == [1, 1]
        ensure failure.normalized_value == [1, 1]
        ensure failure.blame == "caller"
        rejected = true
    ensure rejected
    mut parse_rejected = false
    expect invalid = Settings.parse({"amount": 2mol, "shape": [1, 1]}):
        pass
    except ContractViolation as failure:
        ensure failure.field_path == "Settings.shape"
        ensure failure.blame == "wire"
        parse_rejected = true
    ensure parse_rejected
    valid = Settings()
    ensure valid.shape == [2, 3]
    return valid.amount.value_in("mol")
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "2.0");
    }
}

#[test]
fn decorated_default_acquisition_owns_failure_and_success_tasks() {
    let common = r#"def write() -> int !{fs.write}:
    fs.append("effect.txt", "x")
    return 1
def forward(fn, args) -> any !{fs.write, agent.spawn}:
    return call(fn, args)
"#;
    for vm in [false, true] {
        let failed = project(&format!("{common}@forward\ndef owner(task: any = spawn write(), divisor: int = 1 // 0) -> None !{{fs.write, agent.spawn}}:\n    return None\ndef main() -> str !{{fs.write, agent.spawn}}:\n    expect value = owner():\n        return \"wrong\"\n    except DivisionByZero:\n        return \"handled\"\n"));
        check_clean(&failed);
        assert_eq!(run(&failed, vm).unwrap(), "handled");
        assert!(!failed.join("effect.txt").exists());
        let success = project(&format!("{common}@forward\ndef owner(task: any = spawn write()) -> any !{{fs.write, agent.spawn}}:\n    return task\ndef main() -> any !{{fs.write, agent.spawn}}:\n    task = owner()\n    ensure task.status() == \"complete\"\n    return task.join()?\n"));
        check_clean(&success);
        assert_eq!(run(&success, vm).unwrap(), "1");
        assert_eq!(fs::read_to_string(success.join("effect.txt")).unwrap(), "x");
    }
}

#[test]
fn isolated_eligibility_does_not_execute_unadmitted_tool_selectors() {
    for budget in [0, 1] {
        for vm in [false, true] {
            let root = project(&format!(
                r#"def tool(value: str) -> str !{{}}:
    return value
def select() -> any !{{fs.write}}:
    fs.append("selector.txt", "x")
    return tool
@provides("agent.execute")
def execute(packet: dict[str, any]) -> str !{{fs.write}}:
    fs.append("provider.txt", "x")
    return "ok"
model backend = model("backend")
agent worker(input: str) -> str by backend:
    sem "Use selected tool"
    use tools [select()]
    budget model_calls=1
circuit owner() -> list[str] !{{model.invoke, fs.write}}:
    budget agent_calls={budget}
    return parallel [worker(value) for value in ["a"]]
def main() -> any !{{model.invoke, fs.write}}:
    return owner()
"#
            ));
            check_clean(&root);
            let error = run(&root, vm).unwrap_err();
            assert!(
                error.contains("durable tool selection") || error.contains("BudgetExceeded"),
                "{error}"
            );
            assert!(!root.join("selector.txt").exists());
            assert!(!root.join("provider.txt").exists());
        }
    }
}

#[test]
fn parallel_operation_error_policies_cannot_suppress_signal_suspension() {
    for policy in ["skip", "collect", "fail_fast"] {
        for supervised in [false, true] {
            for vm in [false, true] {
                let body = if supervised {
                    format!("    supervise work:\n        restart limit=1\n        fallback 42\n        waiting = parallel [1] map value => signal[bool](\"ready\").wait() on_error {policy}\n    return 9\n")
                } else {
                    format!("    waiting = parallel [1] map value => signal[bool](\"ready\").wait() on_error {policy}\n    return 42\n")
                };
                let root = project(&format!("circuit owner() -> int !{{}}:\n{body}def main() -> int !{{}}:\n    return owner()\n"));
                check_clean(&root);
                let error = run(&root, vm).unwrap_err();
                assert!(
                    error.contains("NeedsSignal"),
                    "{policy}, supervised={supervised}, vm={vm}: {error}"
                );
                let ids = sema_runtime::list_circuit_runs(&root).unwrap();
                assert_eq!(ids.len(), 1);
                assert!(sema_runtime::show_circuit_run(&root, &ids[0])
                    .unwrap()
                    .contains("\"status\":\"awaiting_signal\""));
            }
        }
    }
}

#[test]
fn parallel_operation_policies_preserve_reconciliation_and_exactly_once_effects() {
    for (operation, policies) in [
        ("map", &["skip", "collect", "fail_fast"][..]),
        ("filter", &["skip", "fail_fast"][..]),
    ] {
        for policy in policies {
            for supervised in [false, true] {
                for vm in [false, true] {
                    // First invocation creates a real uncertain mutating leaf.
                    // Reentry then wraps NeedsReconciliation in the child owner.
                    let invoke = "def invoke(value: str) -> bool !{model.invoke, agent.spawn}:\n    child = spawn worker(value)\n    return true\n";
                    let expression = format!("waiting = parallel [\"one\"] {operation} value => invoke(value) on_error {policy}");
                    let body = if supervised {
                        format!("    supervise work:\n        restart limit=1\n        fallback 42\n        {expression}\n    ignored = 1 // 0\n    return 9\n")
                    } else {
                        format!("    {expression}\n    ignored = 1 // 0\n    return 42\n")
                    };
                    let root = project(&format!("{MUTATING_AGENT}{invoke}circuit owner() -> int !{{model.invoke, agent.spawn}}:\n    budget agent_calls=3\n{body}def main() -> int !{{model.invoke, agent.spawn}}:\n    return owner()\n"));
                    check_clean(&root);
                    let error = run(&root, vm).unwrap_err();
                    assert!(
                        error.contains("DivisionByZero")
                            || error.contains("ModelProviderError")
                            || error.contains("NeedsReconciliation"),
                        "{operation}/{policy}/{supervised}/{vm}: {error}"
                    );
                    assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
                    let id = circuit_id(&root);
                    let error = sema_runtime::resume_circuit_project(&root, &id)
                        .err()
                        .unwrap();
                    assert!(error.contains("NeedsReconciliation"), "{error}");
                    assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "x");
                    assert!(sema_runtime::show_circuit_run(&root, &id)
                        .unwrap()
                        .contains("\"status\":\"suspended\""));
                }
            }
        }
    }
}

#[test]
fn parallel_filter_collect_is_rejected_before_effects() {
    let root = project("def predicate(value: int) -> bool !{fs.write}:\n    fs.append(\"effect.txt\", \"x\")\n    return true\ndef main() -> any !{fs.write}:\n    return parallel [1] filter value => predicate(value) on_error collect\n");
    let diagnostics = sema_runtime::check::check_project(&root).unwrap();
    assert!(diagnostics.iter().any(|diagnostic| diagnostic.severity
        == sema_runtime::check::Severity::Error
        && diagnostic.message.contains("applies to `map` only")));
    for vm in [false, true] {
        let error = run(&root, vm).unwrap_err();
        assert!(error.contains("applies to `map` only"), "{error}");
        assert!(!root.join("effect.txt").exists());
    }
}

#[test]
fn oversized_public_session_error_does_not_unwind_the_host() {
    let root = project("def fail(input: any) -> float !{}:\n    return float(\"x\" * 1048577)\n");
    let mut session = sema_runtime::Session::load(&root).unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        session.call_json("main", "fail", "null")
    }))
    .expect("a language error must not unwind into the embedding host");
    let error = result.unwrap_err();
    assert!(
        error.starts_with("ValueError:"),
        "{:?}",
        &error[..error.len().min(100)]
    );
    assert!(
        error.len() > 1048576,
        "public diagnostic must not be silently truncated"
    );
    session.close().unwrap();
}

#[test]
fn symbolic_local_sibling_derivatives_keep_defining_scope() {
    for global in ["", "equation helper(x: f64) -> f64:\n    return 100 * x\n"] {
        let source = format!("{global}equation energy(r: f64) -> f64:\n    helper(x) := x^2\n    local(x) := helper(x)\n    return local(r)\nequation force(r: f64) -> f64:\n    du := diff(energy, \"r\")\n    return du(r)\ndef main() -> any !{{}}:\n    return [energy(3.0), force(3.0)]\n");
        for vm in [false, true] {
            let root = project(&source);
            check_clean(&root);
            assert_eq!(run(&root, vm).unwrap(), "[9.0, 6.0]");
        }
    }
}

#[test]
fn native_particle_force_uses_the_lexical_sibling_energy_derivative() {
    let source = r#"import physics
equation helper(x: f64) -> f64:
    return 100 * x
equation energy(x: f64, y: f64, z: f64) -> f64:
    helper(value) := value^2
    local(value) := helper(value)
    return local(x)
def main() -> any !{}:
    particles = physics.particles(box=physics.periodic(100m, 100m, 100m), dynamics=physics.verlet(10ms))
    particles.species("A", 1m, mass=1kg)
    particles.external("A", energy=energy)
    particles.place("A", positions=[[3m, 0m, 0m]])
    particles.step(1)
    position = list(particles.read("position", unit="m"))
    ensure abs(position[0] - 2.9997) < 1.0e-12
    return position
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        let value = run(&root, vm).unwrap();
        assert!(
            value.starts_with("[2.9997,") && value.ends_with("0.0, 0.0]"),
            "{value}"
        );
    }
}

#[test]
fn nested_tuple_annotations_preserve_mutations_without_hiding_real_conversions() {
    let source = r#"enum Axis:
    x
struct Word:
    sites: list[tuple[int, Axis]]
struct Term:
    word: Word
    value: interval
def append_term(terms: list[Term]) -> None !{}:
    terms.append(Term(word=Word(sites=[(0, Axis.x)]), value=interval(1.0)))
def update_term(terms: list[Term]) -> None !{}:
    terms[0].value = interval(3.0)
def converted(items: list[tuple[f64]]) -> list[tuple[f64]] !{}:
    items[0] = (items[0][0] + 0.5,)
    items.append((2.0,))
    return items
def main() -> int !{}:
    terms = []
    append_term(terms)
    append_term(terms)
    update_term(terms)
    ensure len(terms) == 2
    ensure terms[0].value.lo == 3.0 and terms[0].value.hi == 3.0
    original = [(1,)]
    promoted = converted(original)
    ensure len(original) == 1 and original[0][0] == 1
    ensure len(promoted) == 2 and promoted[0][0] == 1.5
    return len(terms) + len(promoted)
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "4");
    }
}

const COMPONENT_CONTRACT: &str = r#"pub config Settings:
    paths:
        root: str = "ledger"
    count: int = 7
model writer_base = model("component-writer")
provide writer_model(cfg: Settings) -> Model lifetime singleton:
    return writer_base
def local(value: str) -> str !{}:
    return "defined:" + value
def explicit_args(fn, args) -> any !{}:
    ensure len(args) == 1
    return "<" + call(fn, args) + ">"
pub component LedgerRuntime:
    lifetime singleton
    inject:
        cfg: Settings
        writer: Model named "writer"
    def explicit(self, suffix: str = cfg.paths.root) -> str !{}:
        return local(self.cfg.paths.root + "/" + suffix)
    def implicit(suffix: str) -> str !{}:
        return local(cfg.paths.root + "/" + suffix)
    @explicit_args
    def decorated(self, suffix: str) -> str !{}:
        return self.implicit(suffix)
    @explicit_args
    def decorated_implicit(suffix: str) -> str !{}:
        return self.explicit(suffix)
    def write(self, value: str) -> str !{fs.write}:
        fs.append("component-effect.txt", value)
        return value
    def inferred(value: str) -> str:
        return self.write(value)
pub container App:
    config Settings
    bind Model named "writer" = writer_model(Settings)
    bind LedgerRuntime
"#;

fn component_project(main: &str) -> PathBuf {
    let root = project(&format!("from component import LedgerRuntime, App\n{main}"));
    fs::write(root.join("src/component.sema"), COMPONENT_CONTRACT).unwrap();
    root
}

#[test]
fn component_receivers_preserve_arguments_module_scope_injection_and_singletons() {
    use sema_runtime::Value;
    use std::rc::Rc;
    for vm in [false, true] {
        let root = component_project(
            r#"def local(value: str) -> str !{}:
    return "wrong-module"
@App
def main() -> any !{fs.write}:
    runtime = inject LedgerRuntime
    again = inject LedgerRuntime
    bound = runtime.explicit
    alias = bound
    outputs = [runtime.explicit(), runtime.explicit("pos"), runtime.explicit(suffix="kw"), alias(suffix="bound"), runtime.implicit("user"), runtime.decorated("decorated"), runtime.decorated_implicit(suffix="implicit"), runtime.inferred("written")]
    return (outputs, runtime, again, runtime.writer, again.writer, runtime.cfg.paths.root)
"#,
        );
        check_clean(&root);
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        let Value::Tuple(values) = outcome.main_result else {
            panic!("component contract tuple")
        };
        let Value::List(outputs) = &values[0] else {
            panic!("method outputs")
        };
        assert_eq!(
            outputs
                .borrow()
                .iter()
                .map(Value::display)
                .collect::<Vec<_>>(),
            [
                "defined:ledger/ledger",
                "defined:ledger/pos",
                "defined:ledger/kw",
                "defined:ledger/bound",
                "defined:ledger/user",
                "<defined:ledger/decorated>",
                "<defined:ledger/implicit>",
                "written"
            ]
        );
        let (Value::Struct(first), Value::Struct(second)) = (&values[1], &values[2]) else {
            panic!("native components")
        };
        assert!(
            Rc::ptr_eq(first, second),
            "repeated native injection must retain the same receiver"
        );
        let (Value::Model(first), Value::Model(second)) = (&values[3], &values[4]) else {
            panic!("native model dependencies")
        };
        assert!(
            Rc::ptr_eq(first, second),
            "qualified provider must retain its singleton"
        );
        assert_eq!(values[5].display(), "ledger");
        assert_eq!(
            fs::read_to_string(root.join("component-effect.txt")).unwrap(),
            "written"
        );
    }
}

#[test]
fn component_argument_and_member_errors_reject_before_method_effects() {
    for (call, kind) in [
        ("runtime.write()", "TypeError"),
        ("runtime.write(1)", "TypeError"),
        ("runtime.write(\"a\", \"b\")", "TypeError"),
        ("runtime.write(\"a\", value=\"b\")", "TypeError"),
        ("runtime.write(unknown=\"a\")", "TypeError"),
        ("runtime.write(self=runtime, value=\"a\")", "TypeError"),
        ("runtime.missing()", "AttributeError"),
        ("runtime.cfg.paths.missing", "AttributeError"),
        ("bound()", "TypeError"),
        ("bound(value=1)", "TypeError"),
    ] {
        for vm in [false, true] {
            let root = component_project(&format!("@App\ndef main() -> str !{{fs.write}}:\n    runtime = inject LedgerRuntime\n    bound = runtime.write\n    expect {call}:\n        return \"unexpected-success\"\n    except {kind} as error:\n        return error.kind\n"));
            let diagnostics = sema_runtime::check::check_project(&root).unwrap();
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.severity == sema_runtime::check::Severity::Error
                        && d.file.ends_with("main.sema")
                        && d.line == 6),
                "expected rejection at the bad consumer: {call}: {:?}",
                diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
            );
            assert_eq!(run(&root, vm).unwrap(), kind, "{call}");
            assert!(
                !root.join("component-effect.txt").exists(),
                "bad arguments must not enter the method"
            );
        }
    }
}

#[test]
fn component_known_types_returns_and_inferred_effects_are_checked() {
    for statement in [
        "return runtime.cfg.count",
        "return runtime.explicit(7)",
        "return runtime.inferred(\"forbidden\")",
        "bound = runtime.inferred\n    return bound(\"forbidden\")",
        "return LedgerRuntime()",
    ] {
        let root = component_project(&format!(
            "@App\ndef main() -> str !{{}}:\n    runtime = inject LedgerRuntime\n    {statement}\n"
        ));
        let diagnostics = sema_runtime::check::check_project(&root).unwrap();
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == sema_runtime::check::Severity::Error
                    && d.file.ends_with("main.sema")
                    && d.line >= 5),
            "consumer must reject {statement}: {:?}",
            diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
        );
        assert!(!root.join("component-effect.txt").exists());
    }
    for bad_return in [
        "cfg.count",
        "self.cfg.paths.missing",
        "misspelled.paths.root",
    ] {
        let root = component_project(
            "@App\ndef main() -> str !{}:\n    return (inject LedgerRuntime).explicit()\n",
        );
        let source = COMPONENT_CONTRACT.replace(
            "return local(self.cfg.paths.root + \"/\" + suffix)",
            &format!("return {bad_return}"),
        );
        fs::write(root.join("src/component.sema"), &source).unwrap();
        let return_line = source
            .lines()
            .position(|line| line == format!("        return {bad_return}"))
            .unwrap()
            + 1;
        let diagnostics = sema_runtime::check::check_project(&root).unwrap();
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == sema_runtime::check::Severity::Error
                    && d.file.ends_with("component.sema")
                    && d.line as usize == return_line),
            "{bad_return}: {:?}",
            diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
        );
    }
    let root = component_project("def main() -> str !{}:\n    return cfg.paths.root\n");
    let diagnostics = sema_runtime::check::check_project(&root).unwrap();
    assert!(
        diagnostics
            .iter()
            .any(|d| d.severity == sema_runtime::check::Severity::Error
                && d.file.ends_with("main.sema")
                && d.line == 3),
        "injected fields must not leak to callers: {:?}",
        diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

#[test]
fn component_dispatch_preserves_dependency_and_policy_admission() {
    for vm in [false, true] {
        let root = component_project(
            r#"policy ReadOnly:
    forbid fs.write
@App
def main() -> str !{fs.write}:
    runtime = inject LedgerRuntime
    with policy(ReadOnly):
        expect runtime.write("forbidden"):
            return "unexpected-success"
        except Denied as error:
            return error.kind
"#,
        );
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "Denied");
        assert!(!root.join("component-effect.txt").exists());

        let root = component_project(
            r#"@App
def main() -> str !{}:
    expect runtime = inject LedgerRuntime:
        return "unexpected-success"
    except InjectionError as error:
        return error.kind
"#,
        );
        fs::write(
            root.join("src/component.sema"),
            COMPONENT_CONTRACT.replace(
                "writer: Model named \"writer\"",
                "writer: Model named \"missing\"",
            ),
        )
        .unwrap();
        assert_eq!(run(&root, vm).unwrap(), "InjectionError");
        assert!(!root.join("component-effect.txt").exists());
    }
}

#[test]
fn component_effect_rows_deny_direct_and_extracted_calls_before_writes() {
    for call in ["runtime.inferred(\"forbidden\")", "bound(\"forbidden\")"] {
        for vm in [false, true] {
            let root = component_project(&format!("@App\ndef main() -> str !{{}}:\n    runtime = inject LedgerRuntime\n    bound = runtime.inferred\n    expect {call}:\n        return \"unexpected-success\"\n    except Denied as error:\n        return error.kind\n"));
            let diagnostics = sema_runtime::check::check_project(&root).unwrap();
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.severity == sema_runtime::check::Severity::Error
                        && d.file.ends_with("main.sema")
                        && d.line == 6),
                "{call}: {:?}",
                diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
            );
            assert_eq!(run(&root, vm).unwrap(), "Denied");
            assert!(!root.join("component-effect.txt").exists());
        }
    }
}

#[test]
fn component_defaults_and_method_rows_are_checked_in_receiver_scope() {
    for (from, to, failing_line) in [
        (
            "suffix: str = cfg.paths.root",
            "suffix: str = cfg.paths.absent",
            "    def explicit(self, suffix: str = cfg.paths.absent) -> str !{}:",
        ),
        (
            "def write(self, value: str) -> str !{fs.write}",
            "def write(self, value: str) -> str !{}",
            "        fs.append(\"component-effect.txt\", value)",
        ),
    ] {
        let root = component_project(
            "@App\ndef main() -> str !{}:\n    return (inject LedgerRuntime).explicit()\n",
        );
        let source = COMPONENT_CONTRACT.replace(from, to);
        fs::write(root.join("src/component.sema"), &source).unwrap();
        let line = source
            .lines()
            .position(|line| line == failing_line)
            .unwrap()
            + 1;
        let diagnostics = sema_runtime::check::check_project(&root).unwrap();
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == sema_runtime::check::Severity::Error
                    && d.file.ends_with("component.sema")
                    && d.line as usize == line),
            "{to}: {:?}",
            diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
        );
    }
}

#[test]
fn component_injected_parameters_are_optional_but_explicit_overrides_win() {
    let source = r#"struct Settings:
    prefix: str
provide defaults() -> Settings lifetime singleton:
    return Settings("injected:")
component Renderer:
    @inject(Settings)
    def implicit(value: str, cfg: Settings) -> str !{}:
        return cfg.prefix + value
    @inject(cfg: Settings)
    def explicit(self, value: str, cfg: Settings) -> str !{}:
        return cfg.prefix + value
container App:
    bind Settings = defaults()
    bind Renderer
@App
def main() -> str !{}:
    runtime = inject Renderer
    implicit = runtime.implicit
    explicit = runtime.explicit
    override = Settings("override:")
    ensure runtime.implicit("direct") == "injected:direct"
    ensure runtime.explicit("direct") == "injected:direct"
    ensure implicit("bound") == "injected:bound"
    ensure explicit(value="bound") == "injected:bound"
    ensure runtime.implicit("positional", override) == "override:positional"
    ensure runtime.explicit("positional", override) == "override:positional"
    ensure implicit(value="keyword", cfg=override) == "override:keyword"
    return explicit("keyword", cfg=override)
"#;
    for vm in [false, true] {
        let root = project(source);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "override:keyword");
        let (definitions, main) = source.split_once("@App\n").unwrap();
        let definitions = definitions
            .replace("struct Settings:", "pub struct Settings:")
            .replace("component Renderer:", "pub component Renderer:")
            .replace("container App:", "pub container App:");
        let caller = format!(
            "from dependencies import Renderer, App, override_settings\n@App\n{}",
            main.replace(
                "override = Settings(\"override:\")",
                "override = override_settings()"
            )
        );
        let root = project(&caller);
        fs::write(root.join("src/dependencies.sema"), format!("{definitions}\npub def override_settings() -> Settings !{{}}:\n    return Settings(\"override:\")\n")).unwrap();
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "override:keyword");
    }
    let root = project(&source.replace(
        "return explicit(\"keyword\", cfg=override)",
        "return explicit()",
    ));
    let line = source
        .lines()
        .position(|line| line.starts_with("    return explicit("))
        .unwrap()
        + 1;
    let diagnostics = sema_runtime::check::check_project(&root).unwrap();
    assert!(
        diagnostics
            .iter()
            .any(|d| d.severity == sema_runtime::check::Severity::Error && d.line as usize == line),
        "the real user argument remains required: {:?}",
        diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

#[test]
fn component_defaults_see_injected_fields_before_later_parameters_shadow_them() {
    for receiver in ["", "self, "] {
        let source = format!(
            r#"config Settings:
    prefix: str = "injected:"
config Other:
    marker: int = 7
component Renderer:
    inject:
        cfg: Settings
    def render({receiver}text: str = cfg.prefix, cfg: Other = Other, suffix: str = text) -> str !{{}}:
        return text + suffix + str(cfg.marker)
def main() -> str !{{}}:
    runtime = inject Renderer
    bound = runtime.render
    ensure runtime.render() == "injected:injected:7"
    ensure bound(text="override:") == "override:override:7"
    return bound()
"#
        );
        for vm in [false, true] {
            let root = project(&source);
            check_clean(&root);
            assert_eq!(run(&root, vm).unwrap(), "injected:injected:7");
        }
        let root = project(&source.replace("cfg.prefix", "cfg.absent"));
        let diagnostics = sema_runtime::check::check_project(&root).unwrap();
        assert!(
            diagnostics
                .iter()
                .any(|d| d.severity == sema_runtime::check::Severity::Error && d.line == 8),
            "the earlier default still checks the injected field type: {:?}",
            diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
        );
    }
}

const MERGED_COMPONENT_METHODS: &str = r#"component Choices:
    def left(value: str = "L") -> str !{}:
        return value
    def right(value: str = "R") -> str !{}:
        return value
def branch(flag: bool) -> str !{}:
    runtime = inject Choices
    mut bound = runtime.left
    if flag:
        bound = runtime.left
    else:
        bound = runtime.right
    alias = bound
    return bound() + bound(value="K") + alias()
def looped(count: int) -> str !{}:
    runtime = inject Choices
    mut bound = runtime.left
    for index in range(0, count):
        bound = runtime.right
    alias = bound
    return bound() + bound(value="K") + alias()
def main() -> str !{}:
    ensure branch(true) == "LKL"
    ensure branch(false) == "RKR"
    ensure looped(0) == "LKL"
    return looped(1)
"#;

#[test]
fn component_merged_methods_do_not_invent_required_arguments_or_lose_known_types() {
    for vm in [false, true] {
        let root = project(MERGED_COMPONENT_METHODS);
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "RKR");
    }
    for replacement in ["return bound(7)", "return alias(7)"] {
        let source = MERGED_COMPONENT_METHODS
            .replace("return bound() + bound(value=\"K\") + alias()", replacement);
        let root = project(&source);
        let diagnostics = sema_runtime::check::check_project(&root).unwrap();
        let bad_lines: Vec<_> = source
            .lines()
            .enumerate()
            .filter_map(|(index, line)| (line.trim() == replacement).then_some(index + 1))
            .collect();
        for line in bad_lines {
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.severity == sema_runtime::check::Severity::Error
                        && d.line as usize == line),
                "merged positional types are still known at {line}: {:?}",
                diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn component_merged_methods_retain_effect_demand_after_defaults_are_erased() {
    for merge in [
        "if flag:\n        bound = runtime.left\n    else:\n        bound = runtime.right",
        "for index in range(0, 1):\n        bound = runtime.right",
    ] {
        let source = format!(
            r#"component Choices:
    def left(value: str = "L") -> str !{{fs.write}}:
        fs.append("merged-effect.txt", value)
        return value
    def right(value: str = "R") -> str !{{fs.write}}:
        fs.append("merged-effect.txt", value)
        return value
def choose(flag: bool) -> str !{{}}:
    runtime = inject Choices
    mut bound = runtime.left
    {merge}
    alias = bound
    return alias(value="forbidden")
def main() -> str !{{}}:
    expect choose(true):
        return "unexpected-success"
    except Denied as error:
        return error.kind
"#
        );
        let line = source
            .lines()
            .position(|line| line == "    return alias(value=\"forbidden\")")
            .unwrap()
            + 1;
        for vm in [false, true] {
            let root = project(&source);
            let diagnostics = sema_runtime::check::check_project(&root).unwrap();
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.severity == sema_runtime::check::Severity::Error
                        && d.line as usize == line),
                "merged effects are not erased: {:?}",
                diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
            );
            assert_eq!(run(&root, vm).unwrap(), "Denied");
            assert!(!root.join("merged-effect.txt").exists());
        }
    }
}

#[test]
fn component_config_and_args_names_do_not_hide_shadowing_callable_contracts() {
    for suite in [
        "component Runner:\n    lifetime singleton\n",
        "config Runner:\n    value: str = \"config\"\n",
        "args Runner:\n    value: str = option(\"--value\", default=\"args\")\n",
    ] {
        let prefix = format!("{suite}def write(value: str) -> str !{{fs.write}}:\n    fs.append(\"shadow-effect.txt\", value)\n    return value\n");
        for vm in [false, true] {
            let root = project(&format!("{prefix}def main() -> str !{{fs.write}}:\n    Runner = write\n    return Runner(\"allowed\")\n"));
            check_clean(&root);
            assert_eq!(run(&root, vm).unwrap(), "allowed");
            assert_eq!(
                fs::read_to_string(root.join("shadow-effect.txt")).unwrap(),
                "allowed"
            );
            for (row, argument, kind) in [
                ("", "\"forbidden\"", "Denied"),
                ("fs.write", "7", "TypeError"),
            ] {
                let source = format!("{prefix}def main() -> str !{{{row}}}:\n    Runner = write\n    expect Runner({argument}):\n        return \"unexpected-success\"\n    except {kind} as error:\n        return error.kind\n");
                let line = source
                    .lines()
                    .position(|line| line.starts_with("    expect Runner("))
                    .unwrap()
                    + 1;
                let root = project(&source);
                let diagnostics = sema_runtime::check::check_project(&root).unwrap();
                assert!(
                    diagnostics
                        .iter()
                        .any(|d| d.severity == sema_runtime::check::Severity::Error
                            && d.line as usize == line),
                    "{suite}: {:?}",
                    diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
                );
                assert_eq!(run(&root, vm).unwrap(), kind);
                assert!(!root.join("shadow-effect.txt").exists());
            }
        }
    }
}

#[test]
fn component_parameter_injection_uses_dependency_bindings_and_explicit_overrides() {
    for vm in [false, true] {
        let root = project(
            r#"from dependencies import Renderer, replacement
def main() -> str !{}:
    runtime = inject Renderer
    explicit = replacement()
    ensure runtime.render(cfg=explicit) == "override"
    expect runtime.render():
        return "unexpected-success"
    except InjectionError as error:
        return error.kind
"#,
        );
        fs::write(
            root.join("src/dependencies.sema"),
            r#"struct Dependency:
    label: str
pub def replacement() -> Dependency !{}:
    return Dependency("override")
pub component Renderer:
    @inject(Dependency)
    def render(self, cfg: Dependency) -> str !{}:
        return cfg.label
"#,
        )
        .unwrap();
        check_clean(&root);
        assert_eq!(run(&root, vm).unwrap(), "InjectionError");
    }
}
