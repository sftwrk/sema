//! Model scheduler (§5.50): generate_batch distributes prompts and returns
//! order-preserving results. Local-only path (default) is deterministic on the
//! mock; distribution + remote round-trip verified on-device with a live endpoint.

use std::fs;

mod common;

#[test]
fn generate_batch_is_order_preserving() {
    let root = common::fixture_root("schedbatch");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{model.invoke}:\n    r = generate_batch([\"alpha\", \"beta\", \"gamma\"], 8)\n    return str(len(r)) + \"|\" + r[0] + \"|\" + r[2]\n",
    )
    .unwrap();
    let out = sema_runtime::run_project(&root)
        .unwrap()
        .main_result
        .display();
    assert!(out.starts_with("3|"), "{out}");
    assert!(out.contains("alpha"), "{out}");
    assert!(out.contains("gamma"), "{out}");
}

#[test]
fn explicit_remote_failure_fails_the_whole_batch() {
    let root = common::fixture_root("schedbatch-remote-failure");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("sema.toml"),
        "[scheduler]\nendpoints = \"file:///etc/passwd\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{model.invoke, net.connect}:\n    return str(generate_batch([\"local\", \"remote\"], 8))\n",
    )
    .unwrap();
    let error = match sema_runtime::run_project(&root) {
        Ok(_) => panic!("invalid remote endpoint unexpectedly succeeded"),
        Err(error) => error,
    };
    assert!(error.contains("RemoteModelConfigError"), "{error}");
    assert!(!error.contains("[remote "), "{error}");
}

#[test]
fn remote_scheduler_requires_declared_network_authority() {
    let root = common::fixture_root("schedbatch-net-authority");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("sema.toml"),
        "[scheduler]\nendpoints = \"http://127.0.0.1:9/v1/chat/completions\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{model.invoke}:\n    return str(generate_batch([\"local\", \"remote\"], 8))\n",
    )
    .unwrap();
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("network effect denied");
    assert!(error.contains("Denied"), "{error}");
    assert!(error.contains("net.connect"), "{error}");
}

#[test]
fn batch_budget_is_checked_before_any_local_call() {
    let root = common::fixture_root("schedbatch-budget");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{model.invoke}:\n    with budget(model_calls=1) as b:\n        return str(generate_batch([\"one\", \"two\"], 8))\n",
    )
    .unwrap();
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("batch exceeds budget");
    // The whole two-call batch is pre-flighted: refused before the first call.
    assert!(
        error.contains(
            "BudgetExceeded: with budget(...) budget `model_calls=1` exhausted before this model call: 0 already spent"
        ),
        "{error}"
    );
}

#[test]
fn scheduler_fanout_and_item_counts_are_bounded() {
    let root = common::fixture_root("schedbatch-fanout-bound");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    let endpoints = (0..17)
        .map(|index| format!("https://host{index}.example/v1"))
        .collect::<Vec<_>>()
        .join(",");
    fs::write(
        root.join("sema.toml"),
        format!("[scheduler]\nendpoints = \"{endpoints}\"\n"),
    )
    .unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{model.invoke, net.connect}:\n    return str(generate_batch([\"x\"], 1))\n",
    )
    .unwrap();
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("fanout rejected");
    assert!(error.contains("RemoteModelResourceError"), "{error}");

    let root = common::fixture_root("schedbatch-item-bound");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    let prompts = std::iter::repeat_n("\"x\"", 1025)
        .collect::<Vec<_>>()
        .join(",");
    fs::write(
        root.join("src/main.sema"),
        format!(
            "def main() -> str !{{model.invoke}}:\n    return str(generate_batch([{prompts}], 1))\n"
        ),
    )
    .unwrap();
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("item count rejected");
    assert!(error.contains("RemoteModelResourceError"), "{error}");
}

#[test]
fn endpoint_policy_is_checked_before_remote_io() {
    let root = common::fixture_root("schedbatch-endpoint-policy");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("sema.toml"),
        "[scheduler]\nendpoints = \"https://evil.example/v1\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src/main.sema"),
        "policy OnlyAllowed:\n    allow:\n        model.invoke\n        net.connect(\"allowed.example\")\n\n@OnlyAllowed\ndef main() -> str !{model.invoke, net.connect}:\n    return str(generate_batch([\"local\", \"remote\"], 8))\n",
    )
    .unwrap();
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("endpoint denied");
    assert!(error.contains("Denied"), "{error}");
    assert!(error.contains("allowed.example"), "{error}");
}
