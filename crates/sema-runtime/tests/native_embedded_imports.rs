//! Consumer regressions for the combined embedded/native import surface.
use sema_runtime::{check::check_project, run_project_vm};
use std::{fs, path::Path};

fn project(source: &str, capture: bool) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("src")).unwrap();
    fs::write(root.path().join("src/main.sema"), source).unwrap();
    fs::write(
        root.path().join("sema.toml"),
        format!("[engine]\ndeterministic = true\n[journal]\nsource_capture = {capture}\n"),
    )
    .unwrap();
    root
}
fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
fn errors(root: &Path) -> Vec<String> {
    check_project(root)
        .unwrap()
        .into_iter()
        .filter(|d| d.severity == sema_runtime::check::Severity::Error)
        .map(|d| d.message)
        .collect()
}
fn succeeds(source: &str, expected: &str) {
    succeeds_with_bytecode(source, expected, &[]);
}
fn succeeds_with_bytecode(source: &str, expected: &str, bytecode_functions: &[&str]) {
    for vm in [false, true] {
        let root = project(source, false);
        assert!(
            errors(root.path()).is_empty(),
            "{}",
            errors(root.path()).join("\n")
        );
        let result =
            run_project_vm(root.path(), vm).unwrap_or_else(|e| panic!("vm={vm}: {e}\n{source}"));
        assert_eq!(result.main_result.display(), expected, "vm={vm}\n{source}");
        if vm {
            assert!(
                result.execution_coverage.bytecode_calls > 0,
                "requested VM must execute consumer bytecode"
            );
            for name in bytecode_functions {
                let coverage = result
                    .execution_coverage
                    .functions
                    .iter()
                    .find(|coverage| coverage.module == "main" && coverage.function == *name)
                    .unwrap_or_else(|| panic!("missing execution coverage for {name}"));
                assert!(
                    coverage.bytecode_calls > 0,
                    "{name} did not execute its codec call in bytecode: {coverage:?}"
                );
                assert_eq!(
                    coverage.vm_fallback_calls, 0,
                    "{name} fell back: {coverage:?}"
                );
            }
        }
    }
}

#[test]
fn imported_aliases_preserve_exact_public_json_values_and_reserved_user_keys() {
    for (imports, encoder, decoder) in [
        ("import json", "json.dumps", "json.loads"),
        ("import json as j", "j.stringify", "j.loads"),
        ("import std.json as j", "j.dumps", "j.decode"),
        (
            "from json import dumps as pack, loads as unpack",
            "pack",
            "unpack",
        ),
        (
            "from std.json import stringify as pack, loads as unpack",
            "pack",
            "unpack",
        ),
        (
            "import json\nj = json\npack = j.dumps\nunpack = j.loads",
            "pack",
            "unpack",
        ),
    ] {
        let source = format!(
            r#"{imports}
import math
def encode_payload(value: any) -> str !{{}}:
    return {encoder}(value)
def decode_payload(text: str) -> any !{{}}:
    return {decoder}(text)
def main() -> bool !{{}}:
    original = {{
        "reserved": {{"$sema.codec": 3, "$sema.type": "user", "$sema.value": [1, true, None]}},
        "escaped": "quote\" backslash\\ newline\n snowman ☃",
        "exact": [9223372036854775808, QQ(1, 3), -0.0, 1.0],
        "scientific": [complex(-2.0, -0.0), interval(-1.0, 2.0), decimal("1.25")],
        "keys": {{true: "bool", 1: "integer", QQ(1, 10): "rational", 0.1: "binary", (2, true): "tuple", Some(3): "enum"}},
    }}
    encoded = encode_payload(original)
    decoded = decode_payload(encoded)
    check decoded == original
    check decoded["keys"][true] == "bool"
    check decoded["keys"][1] == "integer"
    check decoded["keys"][QQ(1, 10)] == "rational"
    check decoded["keys"][0.1] == "binary"
    check decoded["keys"][(2, true)] == "tuple"
    check decoded["keys"][Some(3)] == "enum"
    check encode_payload(decoded) == encoded
    check encode_payload("a\n\"\\") == "\"a\\n\\\"\\\\\""
    return true
"#
        );
        // The rich literal's construction may require the interpreter; the
        // actual encoding and decoding of that same value must cross bytecode.
        succeeds_with_bytecode(&source, "true", &["encode_payload", "decode_payload"]);
    }
}

#[test]
fn source_wrappers_keep_keyword_contracts_including_stored_module_values() {
    succeeds(
        r#"import json as j
from std.json import encode, decode
def main() -> bool !{}:
    stored = j
    pack = stored.encode
    unpack = stored.decode
    check encode(value={"x": 2}) == "{\"x\":2}"
    check decode(text="{\"x\":2}")["x"] == 2
    check unpack(text=pack(value={"x": 3}))["x"] == 3
    named_pack = encode
    named_unpack = decode
    check named_unpack(text=named_pack(value={"x": 4}))["x"] == 4
    return true
"#,
        "true",
    );
}

#[test]
fn imported_file_aliases_read_real_confined_payloads_and_preserve_error_kinds() {
    for alias in ["parse", "read", "items"] {
        for stored in [false, true] {
            let binding = if stored {
                format!("    load = j.{alias}\n")
            } else {
                String::new()
            };
            let callee = if stored {
                "load".to_string()
            } else {
                format!("j.{alias}")
            };
            for vm in [false, true] {
                for (path, contents, expected) in [
                    (
                        "data/value.json",
                        Some("{\"n\":7,\"items\":[true,null,\"exact\"]}"),
                        None,
                    ),
                    ("data/malformed.json", Some("{bad"), Some("JsonError")),
                    ("data/missing.json", None, Some("IoError")),
                    ("data-adjacent/blocked.json", Some("{bad"), Some("Denied")),
                ] {
                    let source = format!("import std.json as j\npolicy Data:\n    allow:\n        fs.read(\"data/**\")\n@Data\ndef main() -> any !{{fs.read}}:\n{binding}    return {callee}(\"{path}\")\n");
                    let root = project(&source, false);
                    if let Some(contents) = contents {
                        write(root.path(), path, contents);
                    }
                    let result = run_project_vm(root.path(), vm);
                    match expected {
                        None => assert_eq!(
                            sema_runtime::encode_json(&result.unwrap().main_result).unwrap(),
                            "{\"items\":[true,null,\"exact\"],\"n\":7}",
                            "{alias} stored={stored} vm={vm}"
                        ),
                        Some(kind) => {
                            let error = result.err().expect("file operation must fail");
                            assert!(
                                error.contains(kind),
                                "{alias} stored={stored} vm={vm}: {error}"
                            );
                            assert!(
                                !error.contains("AttributeError"),
                                "native alias was not exposed: {error}"
                            );
                        }
                    }
                }
                let pure = format!("from json import {alias} as load\ndef main() -> any !{{}}:\n    stored = load\n    return stored(\"data/value.json\")\n");
                let root = project(&pure, false);
                write(root.path(), "data/value.json", "{\"n\":7}");
                assert!(
                    errors(root.path()).iter().any(|e| e.contains("fs.read")),
                    "missing static effect demand for {alias}"
                );
                let error = run_project_vm(root.path(), vm)
                    .err()
                    .expect("pure frame must deny file read");
                assert!(error.contains("Denied"), "{alias} vm={vm}: {error}");
            }
        }
    }
}

#[test]
fn supplemental_native_contracts_survive_named_and_stored_imports() {
    for operation in ["dumps", "stringify", "loads", "parse", "items"] {
        for args in ["", "\"{}\", 2", "\"{}\", indent=2", "value=\"{}\""] {
            for prefix in [
                format!("import json\nf = json.{operation}"),
                format!("from std.json import {operation} as f"),
            ] {
                let source = format!("{prefix}\ndef main() -> any !{{fs.read}}:\n    stored = f\n    return stored({args})\n");
                for vm in [false, true] {
                    let root = project(&source, false);
                    let findings = errors(root.path());
                    assert!(
                        findings.iter().any(|e| e.contains(operation)),
                        "no native contract diagnostic: {source}\n{findings:?}"
                    );
                    let error = run_project_vm(root.path(), vm)
                        .err()
                        .expect("invalid native call must fail");
                    assert!(error.contains("TypeError"), "{source} vm={vm}: {error}");
                    assert!(!error.contains("AttributeError"), "{error}");
                }
            }
        }
    }
}

#[test]
fn imported_codec_failures_are_never_values_or_durable_envelopes() {
    let malformed = [
        "{bad".to_string(),
        "{\"a\":1,\"a\":2}".to_string(),
        "{\"$sema.unknown\":1}".to_string(),
        "{\"$sema.codec\":1,\"$sema.type\":\"float\"}".to_string(),
        "{\"$sema.codec\":3,\"$sema.type\":\"struct\",\"$sema.value\":{\"type\":\"Forged\",\"fields\":{}}}".to_string(),
        format!("{}0{}", "[".repeat(130), "]".repeat(130)),
    ];
    for text in malformed {
        let literal = sema_runtime::encode_json(&sema_runtime::Value::str(&text)).unwrap();
        let source = format!("from json import loads\ndef main() -> any !{{}}:\n    decode = loads\n    return decode({literal})\n");
        for vm in [false, true] {
            let root = project(&source, false);
            let error = run_project_vm(root.path(), vm)
                .err()
                .expect("invalid input must fail");
            assert!(error.contains("JsonError"), "vm={vm}: {error}");
        }
    }
    for value in ["bytes([1])", "j.dumps"] {
        let source =
            format!("import json as j\ndef main() -> any !{{}}:\n    return j.dumps({value})\n");
        for vm in [false, true] {
            let root = project(&source, false);
            let error = run_project_vm(root.path(), vm)
                .err()
                .expect("unsupported value must fail");
            assert!(error.contains("JsonError"), "vm={vm}: {error}");
        }
    }
}

#[test]
fn unknown_imported_members_are_not_synthesized() {
    for source in [
        "import json as j\ndef main() -> any !{}:\n    return j.dumpz({})\n",
        "import json\ndef main() -> any !{}:\n    j = json\n    return j.dumpz({})\n",
    ] {
        for vm in [false, true] {
            let root = project(source, false);
            assert!(errors(root.path()).iter().any(|e| e.contains("dumpz")));
            let error = run_project_vm(root.path(), vm)
                .err()
                .expect("unknown member must fail");
            assert!(
                error.contains("AttributeError") && error.contains("dumpz"),
                "{error}"
            );
        }
    }
}

#[test]
fn project_and_installed_modules_never_gain_native_exports() {
    for installed in [false, true] {
        for vm in [false, true] {
            for (body, expected) in [
                ("return json.own()", None),
                ("return json.dumps({})", Some("AttributeError")),
            ] {
                let import = if installed {
                    "import vendor.json as json"
                } else {
                    "import json"
                };
                let root = project(
                    &format!("{import}\ndef main() -> any !{{}}:\n    {body}\n"),
                    false,
                );
                let path = if installed {
                    ".sema/packages/vendor/src/json.sema"
                } else {
                    "src/json.sema"
                };
                if installed {
                    fs::create_dir_all(root.path().join(".sema")).unwrap();
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        fs::set_permissions(
                            root.path().join(".sema"),
                            fs::Permissions::from_mode(0o700),
                        )
                        .unwrap();
                    }
                }
                write(
                    root.path(),
                    path,
                    "pub def own() -> int !{}:\n    return 37\n",
                );
                let result = run_project_vm(root.path(), vm);
                if let Some(kind) = expected {
                    assert!(result.err().unwrap().contains(kind));
                } else {
                    assert_eq!(result.unwrap().main_result.display(), "37");
                }
            }
            let imports: &[&str] = if installed {
                &["from vendor.json import dumps"]
            } else {
                &["from json import dumps", "from std.json import dumps"]
            };
            for import in imports {
                let root = project(
                    &format!("{import}\ndef main() -> any !{{}}:\n    return 0\n"),
                    false,
                );
                let path = if installed {
                    ".sema/packages/vendor/src/json.sema"
                } else {
                    "src/json.sema"
                };
                if installed {
                    fs::create_dir_all(root.path().join(".sema")).unwrap();
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        fs::set_permissions(
                            root.path().join(".sema"),
                            fs::Permissions::from_mode(0o700),
                        )
                        .unwrap();
                    }
                }
                write(
                    root.path(),
                    path,
                    "def dumps(value: any) -> str !{}:\n    return \"private\"\n",
                );
                assert!(
                    errors(root.path())
                        .iter()
                        .any(|e| e.contains("module-private")),
                    "private shadow must stay private"
                );
                let error = run_project_vm(root.path(), vm)
                    .err()
                    .expect("private import must fail");
                assert!(error.contains("module-private"), "{error}");
            }
        }
    }
}

#[test]
fn identical_source_copy_is_still_a_user_shadow_and_capture_does_not_change_api() {
    for capture in [false, true] {
        for vm in [false, true] {
            let source =
                "import json\ndef main() -> str !{}:\n    return json.dumps({\"ok\":true})\n";
            let root = project(source, capture);
            assert_eq!(
                run_project_vm(root.path(), vm)
                    .unwrap()
                    .main_result
                    .display(),
                "{\"ok\":true}"
            );
            write(
                root.path(),
                "src/json.sema",
                sema_runtime::loader::embedded_source("json").unwrap(),
            );
            let error = run_project_vm(root.path(), vm)
                .err()
                .expect("copied source is not embedded origin");
            assert!(
                error.contains("AttributeError"),
                "capture={capture} vm={vm}: {error}"
            );
            // A successful source-wrapper call must produce readable replay
            // evidence with File origin, even for canonical embedded bytes.
            write(root.path(), "src/main.sema",
                "import json\ndef main() -> str !{}:\n    return json.encode(value={\"ok\":true})\n");
            let outcome = run_project_vm(root.path(), vm).unwrap();
            assert_eq!(outcome.main_result.display(), "{\"ok\":true}");
            if capture {
                if let Some(journal) = outcome.journal_path() {
                    let run_dir = journal.parent().unwrap();
                    let index = fs::read_to_string(run_dir.join("sources/index.json")).unwrap();
                    let sema_runtime::Value::Dict(index) =
                        sema_runtime::parse_json(&index).unwrap()
                    else {
                        panic!("source index object");
                    };
                    let sema_runtime::Value::List(sources) =
                        index.borrow().get("sources").unwrap().clone()
                    else {
                        panic!("source entries");
                    };
                    let origin = sources
                        .borrow()
                        .iter()
                        .find_map(|entry| {
                            let sema_runtime::Value::Dict(entry) = entry else {
                                return None;
                            };
                            let entry = entry.borrow();
                            (entry.get("module_id")?.display() == "json")
                                .then(|| entry.get("origin").unwrap().display())
                        })
                        .expect("captured json source");
                    assert_eq!(origin, "file");
                    let digest = sema_runtime::run_evidence_digest(run_dir).unwrap();
                    assert!(digest.source_set_digest.is_some());
                }
            }
        }
    }
}

#[test]
fn imported_native_return_inference_and_lexical_shadows_use_actual_values() {
    succeeds("from json import dumps\ndef pack(value: any):\n    saved = dumps\n    return saved(value)\ndef main() -> str !{}:\n    return pack({\"n\":1})\n", "{\"n\":1}");
    for source in [
        "from json import dumps\ndef main() -> int !{}:\n    saved = dumps\n    return saved({})\n",
        "import std.json as j\ndef main() -> int !{}:\n    m = j\n    f = m.dumps\n    return f({})\n",
    ] {
        let root = project(source, false);
        assert!(errors(root.path()).iter().any(|e| e.contains("str") && e.contains("int")), "native return type lost: {}", errors(root.path()).join("\n"));
    }
    succeeds("import json\ndef use(json: dict[str, int]) -> int !{}:\n    return len(json.keys())\ndef main() -> int !{}:\n    json = {\"k\":1}\n    return use(json)\n", "1");
}

#[test]
fn user_shadow_contracts_are_not_replaced_by_native_rows() {
    for vm in [false, true] {
        let root = project(
            "import json\ndef main() -> str !{}:\n    return json.dumps(value=4, indent=2)\n",
            false,
        );
        write(
            root.path(),
            "src/json.sema",
            "pub def dumps(value: int, indent: int) -> str !{}:\n    return str(value + indent)\n",
        );
        assert!(errors(root.path()).is_empty(), "{:?}", errors(root.path()));
        assert!(sema_runtime::check::check_file(&root.path().join("src/main.sema")).is_empty());
        assert_eq!(
            run_project_vm(root.path(), vm)
                .unwrap()
                .main_result
                .display(),
            "6"
        );
    }
}

#[test]
fn stored_source_read_keeps_its_pathname_keyword() {
    for vm in [false, true] {
        let root = project("from json import read\ndef main() -> any !{fs.read}:\n    saved = read\n    return saved(pathname=\"data/value.json\")\n", false);
        write(root.path(), "data/value.json", "{\"n\":7}");
        assert!(errors(root.path()).is_empty(), "{:?}", errors(root.path()));
        assert_eq!(
            sema_runtime::encode_json(&run_project_vm(root.path(), vm).unwrap().main_result)
                .unwrap(),
            "{\"n\":7}"
        );
    }
}

#[test]
fn imported_source_identity_survives_omitted_rows_and_inferred_consumer_returns() {
    // Exported returns remain explicit as required by the language. The provider
    // row and the consumer helper's row/return are inferred, not made pure.
    let provider = "pub def load() -> str:\n    return fs.read_text(\"data/value.txt\")?\n";
    for vm in [false, true] {
        for binding in ["from helper import load\n", "import helper\n"] {
            let target = if binding.starts_with("from") {
                "load"
            } else {
                "helper.load"
            };
            let consumer = format!("{binding}def inferred():\n    saved = {target}\n    again = saved\n    return again()\ndef main() -> int !{{}}:\n    return inferred()\n");
            let root = project(&consumer, false);
            write(root.path(), "src/helper.sema", provider);
            write(root.path(), "data/value.txt", "source identity");
            let findings = errors(root.path());
            let row = inferred_row(root.path(), "inferred")
                .expect("actual provider dependency must resolve");
            assert!(
                row.contains("fs.read"),
                "lost actual provider dependency: {row:?}"
            );
            assert!(
                findings
                    .iter()
                    .any(|error| error.contains("fs.read") && error.contains("undeclared")),
                "lost inferred source effect: {findings:?}"
            );
            assert!(
                findings
                    .iter()
                    .any(|error| error.contains("str") && error.contains("int")),
                "lost inferred consumer return: {findings:?}"
            );
            let denied = run_project_vm(root.path(), vm)
                .err()
                .expect("pure caller must deny the inferred filesystem operation");
            assert!(denied.contains("Denied"), "vm={vm}: {denied}");

            let admitted = format!("{binding}def inferred():\n    saved = {target}\n    again = saved\n    return again()\ndef main() -> str !{{fs.read}}:\n    return inferred()\n");
            write(root.path(), "src/main.sema", &admitted);
            assert_eq!(
                run_project_vm(root.path(), vm)
                    .unwrap()
                    .main_result
                    .display(),
                "source identity"
            );
        }
    }
}

fn inferred_row(root: &Path, function: &str) -> Option<std::collections::BTreeSet<String>> {
    let catalog =
        sema_runtime::loader::static_catalog(root, &Default::default(), &mut Default::default())
            .unwrap();
    let main = catalog
        .sources
        .iter()
        .find(|source| source.name == "main")
        .unwrap();
    let start = main
        .module
        .as_deref()
        .expect("parsed consumer")
        .decls
        .iter()
        .find_map(|decl| {
            let sema_core::ast::DeclKind::Def(def) = &decl.kind else {
                return None;
            };
            (def.name == function).then_some(def.span.start)
        })
        .expect("consumer function");
    let analysis = sema_runtime::check::analyze_catalog(&catalog).unwrap();
    analysis.effects.get("main").unwrap().get(&start).cloned()
}

#[test]
fn unresolved_external_source_never_borrows_a_local_or_global_homonym_row() {
    for local in [false, true] {
        for effectful in [false, true] {
            let homonym = if effectful {
                "def saved() -> str !{fs.read}:\n    return fs.read_text(\"never-called.txt\")?\n"
            } else {
                "def saved() -> str !{}:\n    return \"unrelated\"\n"
            };
            let source = format!("assure silver\nfrom std.epistemic import decide as imported\n{}def consumer(value: any, guarantee: any) -> any:\n    saved = imported\n    return saved(value, guarantee, 0, 1.0, 1.0)\ndef main() -> None !{{}}:\n    return None\n",
                if local { homonym } else { "" });
            let root = project(&source, false);
            if !local {
                write(root.path(), "src/unrelated.sema", homonym);
            }
            // std.epistemic is an actual imported source provider, but its omitted
            // row is outside the project's inference graph, not the local `saved`.
            assert_eq!(
                inferred_row(root.path(), "consumer"),
                None,
                "local={local} effectful={effectful}"
            );
            let findings = errors(root.path());
            assert!(
                findings
                    .iter()
                    .any(|error| error.contains("consumer") && error.contains("cannot determine")),
                "unknown provider must retain the silver annotation gate: {findings:?}"
            );
        }
    }
}

#[test]
fn manifestless_single_file_check_shares_embedded_origin_and_shadow_precedence() {
    for vm in [false, true] {
        for (import, call) in [
            ("import json", "json.dumps({\"n\":7})"),
            ("import std.json as j", "j.dumps({\"n\":7})"),
            ("from json import dumps", "dumps({\"n\":7})"),
            ("from std.json import dumps as pack", "pack({\"n\":7})"),
        ] {
            let source = format!("{import}\ndef main() -> str !{{}}:\n    return {call}\n");
            let root = project(&source, false);
            fs::remove_file(root.path().join("sema.toml")).unwrap();
            let findings = sema_runtime::check::check_file(&root.path().join("src/main.sema"));
            assert!(
                findings.is_empty(),
                "{:?}",
                findings
                    .iter()
                    .map(|finding| &finding.message)
                    .collect::<Vec<_>>()
            );
            assert!(errors(root.path()).is_empty());
            assert_eq!(
                run_project_vm(root.path(), vm)
                    .unwrap()
                    .main_result
                    .display(),
                "{\"n\":7}"
            );
        }
        let root = project("from json import parse\ndef main() -> any !{}:\n    return parse(\"data/value.json\")\n", false);
        fs::remove_file(root.path().join("sema.toml")).unwrap();
        write(root.path(), "data/value.json", "{\"n\":7}");
        let findings = sema_runtime::check::check_file(&root.path().join("src/main.sema"));
        assert!(findings
            .iter()
            .any(|finding| finding.message.contains("fs.read")));
        assert!(run_project_vm(root.path(), vm)
            .err()
            .unwrap()
            .contains("Denied"));

        let source =
            "from json import dumps\ndef main() -> str !{}:\n    return dumps(value=4, indent=2)\n";
        write(root.path(), "src/main.sema", source);
        write(
            root.path(),
            "src/json.sema",
            "pub def dumps(value: int, indent: int) -> str !{}:\n    return str(value + indent)\n",
        );
        assert!(sema_runtime::check::check_file(&root.path().join("src/main.sema")).is_empty());
        assert!(errors(root.path()).is_empty());
        assert_eq!(
            run_project_vm(root.path(), vm)
                .unwrap()
                .main_result
                .display(),
            "6"
        );
    }
}

#[test]
fn unavailable_single_file_provenance_is_not_proof_of_a_missing_native_export() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("standalone.sema");
    fs::write(
        &path,
        "from json import dumps\ndef main() -> str !{}:\n    return dumps({})\n",
    )
    .unwrap();
    let findings = sema_runtime::check::check_file(&path);
    assert!(
        findings.is_empty(),
        "{:?}",
        findings
            .iter()
            .map(|finding| &finding.message)
            .collect::<Vec<_>>()
    );
}
