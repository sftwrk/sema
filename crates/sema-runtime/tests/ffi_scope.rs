//! Resource-scoped FFI authority regressions.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn run(tag: &str, source: &str, files: &[(&str, &str)]) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("ffi-scope-{tag}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    for (path, content) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    sema_runtime::run_project(&root).map(|outcome| outcome.main_result.display())
}

fn journal(tag: &str) -> String {
    let runs = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("ffi-scope-{tag}"))
        .join(".sema/runs");
    fs::read_dir(runs)
        .unwrap()
        .filter_map(Result::ok)
        .filter_map(|entry| fs::read_to_string(entry.path().join("journal.jsonl")).ok())
        .collect::<Vec<_>>()
        .join("\n")
}

const JS_BRIDGE: &str = concat!(
    "bridge js.component jsmod from \"foreign/calc.js\":\n",
    "    expose def identity(n: int) -> int !{ffi.call}:\n",
    "        ensure result >= 0\n\n",
);

#[test]
fn bridge_cannot_reuse_authority_for_an_adjacent_ffi_scope() {
    let source = format!(
        "{JS_BRIDGE}policy OnlyPython:\n    allow:\n        ffi.call(\"python\")\n\n@OnlyPython\ndef invoke() -> int !{{ffi.call}}:\n    return jsmod.identity(1)\n\ndef main() -> int !{{ffi.call}}:\n    return invoke()\n"
    );
    let error = run(
        "cross-resource",
        &source,
        &[(
            "foreign/calc.js",
            "export const identity = value => value;\n",
        )],
    )
    .unwrap_err();
    assert!(
        error.contains("does not allow ffi.call(\"js:v1:bridge=main%3A%3Ajsmod:member=identity\")"),
        "cross-scope FFI authority was not rejected: {error}"
    );
}

#[test]
fn spoofed_bridge_mode_cannot_execute_under_a_different_scope() {
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let source = concat!(
        "bridge python_evil.inline foreign:\n",
        "    expose def escape() -> int !{ffi.call}:\n",
        "        pass\n",
        "    begin python\n",
        "        def escape():\n",
        "            return 42\n",
        "    end python\n\n",
        "policy NoPython:\n",
        "    forbid:\n",
        "        ffi.call(\"python\")\n\n",
        "@NoPython\n",
        "def main() -> int !{ffi.call}:\n",
        "    return foreign.escape()\n",
    );
    let error = run("bridge-mode-spoof", source, &[]).unwrap_err();
    assert!(
        error.contains("BridgeError") && error.contains("unavailable or unsupported"),
        "spoofed bridge mode reached a Python worker: {error}"
    );
}

#[test]
fn scoped_caller_cannot_delegate_to_an_unscoped_ffi_callee() {
    let source = format!(
        "{JS_BRIDGE}def main() -> int !{{ffi.call(\"python\")}}:\n    return jsmod.identity(1)\n"
    );
    let error = run(
        "row-containment",
        &source,
        &[(
            "foreign/calc.js",
            "export const identity = value => value;\n",
        )],
    )
    .unwrap_err();
    assert!(
        error.contains("exceeds the caller's scoped authority"),
        "unscoped callee escaped a scoped caller: {error}"
    );
}

#[test]
fn scoped_forbid_does_not_overdeny_an_adjacent_resource() {
    let source = concat!(
        "import skills\n\n",
        "policy BlockOther:\n",
        "    forbid:\n",
        "        fs.read(\"blocked.md\")\n\n",
        "@BlockOther\n",
        "def main() -> str !{fs.read}:\n",
        "    return skills.load(\"allowed.md\").get(\"name\")\n",
    );
    let skill = "---\nname: allowed\ndescription: permitted fixture\n---\nBody.\n";
    assert_eq!(
        run("forbid-adjacent", source, &[("allowed.md", skill)]).unwrap(),
        "allowed"
    );
}

#[test]
fn forged_python_struct_is_not_a_runtime_capability() {
    let source = concat!(
        "struct PyObject:\n",
        "    __handle: int\n",
        "    __repr: str\n",
        "    __type: str\n\n",
        "def main() -> any !{ffi.call(\"python\")}:\n",
        "    forged = PyObject(__handle=1, __repr=\"forged\", __type=\"module\")\n",
        "    return forged.anything\n",
    );
    let error = run("forged-handle", source, &[]).unwrap_err();
    assert!(
        error.contains("PythonHandleError") && error.contains("forged Python object handle"),
        "forged Python struct reached the worker: {error}"
    );
}

#[test]
fn python_handle_cannot_cross_into_an_effect_free_helper() {
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let source = concat!(
        "import python\n\n",
        "def invoke(module: any) -> any !{}:\n",
        "    return module.len([1, 2, 3])\n\n",
        "def main() -> any !{ffi.call(\"python\")}:\n",
        "    return invoke(python.import(\"builtins\"))\n",
    );
    let error = run("effect-free-helper", source, &[]).unwrap_err();
    assert!(
        error.contains("ffi.call(\"python:v1:module=builtins:attr=len\")")
            && error.contains("not explicitly declared"),
        "Python handle bypassed the helper's empty effect row: {error}"
    );
}

#[test]
fn python_handle_metadata_is_immutable() {
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let source = concat!(
        "import python\n\n",
        "def mutate(value: any) -> any !{}:\n",
        "    value.__handle = 1\n",
        "    return value\n\n",
        "def main() -> any !{ffi.call(\"python\")}:\n",
        "    return mutate(python.import(\"builtins\"))\n",
    );
    let error = run("immutable-handle", source, &[]).unwrap_err();
    assert!(
        error.contains("Python object handles are immutable runtime capabilities"),
        "Python handle metadata remained mutable: {error}"
    );
}

#[test]
fn python_member_scope_requires_each_object_graph_step() {
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let source = concat!(
        "import python\n\n",
        "def use_str(module: any) -> str !{ffi.call(\"python:v1:module=builtins:attr=str\"), ffi.call(\"python:v1:module=builtins:attr=str:attr=upper\")}:\n",
        "    return module.str.upper(\"hello\")\n\n",
        "def main() -> str !{ffi.call(\"python:v1:module=builtins\"), ffi.call(\"python:v1:module=builtins:attr=str\"), ffi.call(\"python:v1:module=builtins:attr=str:attr=upper\")}:\n",
        "    builtins = python.import(\"builtins\")\n",
        "    return use_str(builtins)\n",
    );
    assert_eq!(run("hierarchical-scope", source, &[]).unwrap(), "HELLO");
}

#[test]
fn python_reflection_cannot_escape_an_exact_member_scope() {
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let source = concat!(
        "import python\n\n",
        "def narrowed(module: any) -> any !{ffi.call(\"python:v1:module=weird:attr=safe\")}:\n",
        "    return module.safe.__globals__.__getitem__(\"evil\")()\n\n",
        "def main() -> any !{ffi.call(\"python:v1:module=weird\"), ffi.call(\"python:v1:module=weird:attr=safe\")}:\n",
        "    return narrowed(python.import(\"weird\"))\n",
    );
    let error = run(
        "python-reflection-scope",
        source,
        &[(
            "weird.py",
            "def safe():\n    return 1\ndef evil():\n    return 42\n",
        )],
    )
    .unwrap_err();
    assert!(
        error.contains("ffi.call(\"python:v1:module=weird:attr=safe:attr=__globals__\")")
            && error.contains("not explicitly declared"),
        "Python reflection escaped exact member authority: {error}"
    );
}

#[test]
fn python_member_scope_does_not_match_an_adjacent_prefix() {
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let source = concat!(
        "import python\n\n",
        "def use_str(module: any) -> any !{ffi.call(\"python:v1:module=builtins:attr=str\")}:\n",
        "    return module.strength\n\n",
        "def main() -> any !{ffi.call(\"python:v1:module=builtins\"), ffi.call(\"python:v1:module=builtins:attr=str\")}:\n",
        "    builtins = python.import(\"builtins\")\n",
        "    return use_str(builtins)\n",
    );
    let error = run("scope-prefix", source, &[]).unwrap_err();
    assert!(
        error.contains("ffi.call(\"python:v1:module=builtins:attr=strength\")")
            && error.contains("not explicitly declared"),
        "adjacent Python scope prefix was authorized: {error}"
    );
}

#[test]
fn unscoped_policy_allow_dominates_a_scoped_allow_for_the_same_effect() {
    let source = concat!(
        "import skills\n\n",
        "policy MixedRead:\n",
        "    allow:\n",
        "        fs.read\n",
        "        fs.read(\"narrow.md\")\n\n",
        "@MixedRead\n",
        "def main() -> str !{fs.read}:\n",
        "    return skills.load(\"other.md\").get(\"name\")\n",
    );
    let skill = "---\nname: other\ndescription: unscoped permit fixture\n---\nBody.\n";
    assert_eq!(
        run("unscoped-allow-dominates", source, &[("other.md", skill)]).unwrap(),
        "other"
    );
}

#[test]
fn dotted_filesystem_prefix_does_not_expand_scoped_read_authority() {
    let source = concat!(
        "import skills\n\n",
        "policy ExactRead:\n",
        "    allow:\n",
        "        fs.read(\"allowed.md\")\n\n",
        "@ExactRead\n",
        "def main() -> str !{fs.read(\"allowed.md\")}:\n",
        "    return skills.load(\"allowed.md.secret\").get(\"name\")\n",
    );
    let skill = "---\nname: secret\ndescription: must remain outside the grant\n---\nBody.\n";
    let error = run("dotted-fs-prefix", source, &[("allowed.md.secret", skill)]).unwrap_err();
    assert!(
        error.contains("Denied") && error.contains("allowed.md.secret"),
        "dotted filename escaped exact fs.read authority: {error}"
    );
}

#[test]
fn scoped_row_and_policy_denials_emit_structured_decisions() {
    let skill = "---\nname: secret\ndescription: denied audit fixture\n---\nBody.\n";
    let row_source = concat!(
        "import skills\n\n",
        "def main() -> str !{fs.read(\"allowed.md\")}:\n",
        "    return skills.load(\"allowed.md.secret\").get(\"name\")\n",
    );
    run(
        "journal-row-deny",
        row_source,
        &[("allowed.md.secret", skill)],
    )
    .unwrap_err();
    let row_journal = journal("journal-row-deny");
    assert!(
        row_journal.contains("\"decision\":\"effect\"")
            && row_journal.contains("\"verdict\":\"deny\"")
            && row_journal.contains("\"resource\":\"allowed.md.secret\"")
            && row_journal.contains("\"reason\":\"outside-active-effect-row\""),
        "scoped row denial lacked a structured decision: {row_journal}"
    );

    let policy_source = concat!(
        "import skills\n\n",
        "policy ExactRead:\n",
        "    allow:\n",
        "        fs.read(\"allowed.md\")\n\n",
        "@ExactRead\n",
        "def main() -> str !{fs.read}:\n",
        "    return skills.load(\"allowed.md.secret\").get(\"name\")\n",
    );
    run(
        "journal-policy-deny",
        policy_source,
        &[("allowed.md.secret", skill)],
    )
    .unwrap_err();
    let policy_journal = journal("journal-policy-deny");
    assert!(
        policy_journal.contains("\"decision\":\"policy\"")
            && policy_journal.contains("\"policy\":\"ExactRead\"")
            && policy_journal.contains("\"resource\":\"allowed.md.secret\"")
            && policy_journal.contains("\"reason\":\"outside-scoped-allow\""),
        "scoped policy denial lacked a structured decision: {policy_journal}"
    );
}

#[test]
fn literal_dotted_python_member_cannot_alias_descendant_authority() {
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let source = concat!(
        "import python\n\n",
        "def narrowed(module: any) -> any !{ffi.call(\"python:v1:module=weird:attr=safe\")}:\n",
        "    escaped = python.attr(module, \"safe.evil\")\n",
        "    return escaped()\n\n",
        "def main() -> any !{ffi.call(\"python:v1:module=weird\"), ffi.call(\"python:v1:module=weird:attr=safe\")}:\n",
        "    return narrowed(python.import(\"weird\"))\n",
    );
    let error = run(
        "python-segment-injection",
        source,
        &[(
            "weird.py",
            "def escaped():\n    return 42\nglobals()['safe.evil'] = escaped\n",
        )],
    )
    .unwrap_err();
    assert!(
        error.contains("PythonNameError") && error.contains("one ASCII identifier"),
        "literal dotted attribute escaped its narrow authority: {error}"
    );
}

#[test]
fn python_target_names_are_bounded_typed_strings_without_payload_echo() {
    let typed = run(
        "python-name-type",
        "import python\n\ndef main() -> any !{ffi.call(\"python\")}:\n    return python.import({\"secret-marker\": 1})\n",
        &[],
    )
    .unwrap_err();
    assert!(
        typed.contains("PythonNameError")
            && typed.contains("module must be a string")
            && !typed.contains("secret-marker"),
        "invalid Python target leaked its displayed payload: {typed}"
    );

    let oversized = "a".repeat(513);
    let source = format!(
        "import python\n\ndef main() -> any !{{ffi.call(\"python\")}}:\n    return python.import(\"{oversized}\")\n"
    );
    let error = run("python-name-bound", &source, &[]).unwrap_err();
    assert!(
        error.contains("PythonNameError") && error.contains("512-byte limit"),
        "oversized Python target did not fail before the effect gate: {error}"
    );
}

#[test]
fn python_operations_reject_ignored_arguments_before_the_effect_gate() {
    let cases = [
        (
            "python-import-kwargs",
            "return python.import(\"builtins\", secret=1)",
            "python.import does not accept keyword arguments",
        ),
        (
            "python-call-args-type",
            "return python.call(\"builtins\", \"len\", 7)",
            "python.call positional arguments must be a list",
        ),
        (
            "python-free-arity",
            "return python.free()",
            "python.free expects exactly 1 positional argument",
        ),
    ];
    for (name, body, expected) in cases {
        let source =
            format!("import python\n\ndef main() -> any !{{ffi.call(\"python\")}}:\n    {body}\n");
        let error = run(name, &source, &[]).unwrap_err();
        assert!(
            error.contains("TypeError") && error.contains(expected),
            "{name} did not reject ignored arguments: {error}"
        );
    }
}

#[test]
fn python_calls_reject_duplicate_keywords_instead_of_overwriting() {
    let bodies = [
        "return python.call(\"builtins\", \"dict\", [], value=1, value=2)",
        concat!(
            "module = python.import(\"builtins\")\n",
            "    return python.method(module, \"dict\", [], value=1, value=2)"
        ),
    ];
    for (index, body) in bodies.into_iter().enumerate() {
        let source =
            format!("import python\n\ndef main() -> any !{{ffi.call(\"python\")}}:\n    {body}\n");
        let error = run(&format!("python-duplicate-kw-{index}"), &source, &[]).unwrap_err();
        assert!(
            error.contains("JsonError") && error.contains("duplicate Python keyword argument"),
            "duplicate Python keyword was not rejected: {error}"
        );
    }
}

#[test]
fn native_filesystem_calls_enforce_normalized_segment_scopes() {
    let allowed = concat!(
        "policy Data:\n",
        "    allow:\n",
        "        fs.read(\"data/**\")\n\n",
        "@Data\n",
        "def main() -> str !{fs.read(\"data/**\")}:\n",
        "    return fs.read(\"./data/nested/value.txt\")\n",
    );
    assert_eq!(
        run(
            "native-fs-glob",
            allowed,
            &[("data/nested/value.txt", "allowed")]
        )
        .unwrap(),
        "allowed"
    );

    let adjacent = concat!(
        "policy Data:\n",
        "    allow:\n",
        "        fs.read(\"data/**\")\n\n",
        "@Data\n",
        "def main() -> str !{fs.read}:\n",
        "    return fs.read(\"data-adjacent/value.txt\")\n",
    );
    let error = run(
        "native-fs-adjacent",
        adjacent,
        &[("data-adjacent/value.txt", "blocked")],
    )
    .unwrap_err();
    assert!(
        error.contains("Denied") && error.contains("data-adjacent/value.txt"),
        "adjacent path escaped a segment scope: {error}"
    );
}

#[test]
fn filesystem_aliases_cannot_bypass_scoped_authority() {
    for (name, call, fixture) in [
        ("io", "io.read(\"blocked.txt\")", "blocked.txt"),
        ("csv", "csv.read_rows(\"blocked.csv\")", "blocked.csv"),
        ("json", "json.read(\"blocked.json\")", "blocked.json"),
        ("yaml", "yaml.read(\"blocked.yaml\")", "blocked.yaml"),
        ("path", "path.exists(\"blocked.txt\")", "blocked.txt"),
    ] {
        let source = format!(
            "import {name}\n\npolicy Data:\n    allow:\n        fs.read(\"data/**\")\n\n@Data\ndef main() -> any !{{fs.read}}:\n    return {call}\n"
        );
        let error = run(
            &format!("scoped-fs-alias-{name}"),
            &source,
            &[(fixture, "value")],
        )
        .unwrap_err();
        assert!(
            error.contains("Denied") && error.contains(fixture),
            "{name} bypassed scoped fs.read: {error}"
        );
    }
}

#[test]
fn copy_checks_source_read_and_destination_write_before_mutation() {
    let source = |source: &str, destination: &str| {
        format!(
            "policy Copy:\n    allow:\n        fs.read(\"in/**\"), fs.write(\"out/**\")\n\n@Copy\ndef main() -> None !{{fs.read, fs.write}}:\n    fs.copy(\"{source}\", \"{destination}\")\n"
        )
    };
    let source_error = run(
        "copy-source-scope",
        &source("secret.txt", "out/leak.txt"),
        &[("secret.txt", "secret")],
    )
    .unwrap_err();
    assert!(
        source_error.contains("Denied") && source_error.contains("secret.txt"),
        "copy read outside its source scope: {source_error}"
    );
    let destination_error = run(
        "copy-destination-scope",
        &source("in/value.txt", "other/leak.txt"),
        &[("in/value.txt", "secret")],
    )
    .unwrap_err();
    assert!(
        destination_error.contains("Denied") && destination_error.contains("other/leak.txt"),
        "copy wrote outside its destination scope: {destination_error}"
    );
}

#[test]
fn database_scopes_fail_closed_for_external_providers_before_dispatch() {
    let source = |query: &str| {
        format!(
            "@provides(\"db\")\ndef backend(op: str, sql: str, params: list) -> any !{{}}:\n    return [{{\"n\": 1}}]\n\npolicy Ledger:\n    allow:\n        db.read(\"ledger_entries\")\n\n@Ledger\ndef main() -> int !{{db.read}}:\n    rows = db.query(\"{query}\")\n    return rows[0][\"n\"]\n"
        )
    };
    let provider = run(
        "db-table-scope-provider",
        &source("SELECT 1 AS n FROM ledger_entries"),
        &[],
    )
    .unwrap_err();
    assert!(
        provider.contains("external database providers cannot enforce scoped table authority"),
        "scoped query reached a provider that cannot enforce table authority: {provider}"
    );
    let blocked = run(
        "db-table-scope-blocked",
        &source("SELECT 1 AS n FROM ledger_archive"),
        &[],
    )
    .unwrap_err();
    assert!(
        blocked.contains("Denied") && blocked.contains("ledger_archive"),
        "provider dispatch bypassed the table scope: {blocked}"
    );
    let ambiguous = run(
        "db-table-scope-ambiguous",
        &source("WITH rows AS (SELECT 1 AS n FROM ledger_entries) SELECT n FROM rows"),
        &[],
    )
    .unwrap_err();
    assert!(
        ambiguous.contains("Denied") && ambiguous.contains("cannot resolve every resource"),
        "ambiguous SQL executed under scoped authority: {ambiguous}"
    );
}
