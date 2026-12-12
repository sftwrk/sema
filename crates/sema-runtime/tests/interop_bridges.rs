//! Real cross-language `bridge` execution (§5.10): a bridge-exposed def runs the
//! actual Python / TypeScript / C behind the boundary, not a synthesized value.
//! Each test is gated on the foreign toolchain being installed, so a machine
//! without python3 / node / cc skips rather than fails.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use sha2::{Digest, Sha256};

mod common;

fn tool_present(bin: &str, arg: &str) -> bool {
    Command::new(bin)
        .arg(arg)
        .output()
        .map(|o| o.status.success() || !o.stdout.is_empty())
        .unwrap_or(false)
}

fn proj(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = common::fixture_root("interop").join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    for (path, content) in files {
        let p = root.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }
    root
}

fn run(root: &PathBuf) -> String {
    // Strict: any unavailable/synthesized bridge becomes a hard error, so a green
    // run proves the real foreign path executed.
    std::env::set_var("SEMA_STRICT", "1");
    sema_runtime::run_project(root)
        .map(|o| o.main_result.display())
        .unwrap_or_else(|e| panic!("{e}"))
}

fn run_value(root: &PathBuf) -> sema_runtime::Value {
    std::env::set_var("SEMA_STRICT", "1");
    sema_runtime::run_project(root)
        .map(|outcome| outcome.main_result)
        .unwrap_or_else(|error| panic!("{error}"))
}

fn run_err(root: &PathBuf) -> String {
    std::env::set_var("SEMA_STRICT", "1");
    match sema_runtime::run_project(root) {
        Ok(_) => panic!("expected bridge run to fail"),
        Err(error) => error,
    }
}

fn load_err(root: &PathBuf) -> String {
    match sema_runtime::Session::load(root) {
        Ok(session) => {
            session.close().unwrap();
            panic!("expected bridge load to fail")
        }
        Err(error) => error,
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn failed_run_journals(root: &PathBuf) -> String {
    fs::read_dir(root.join(".sema/runs"))
        .unwrap()
        .flatten()
        .filter_map(|entry| fs::read_to_string(entry.path().join("journal.jsonl")).ok())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(unix)]
fn compile_dylib(source: &PathBuf, output: &PathBuf) -> bool {
    let mut command = Command::new("cc");
    command.arg("-O2").arg("-fPIC");
    #[cfg(target_os = "macos")]
    {
        let arch = if std::env::consts::ARCH == "aarch64" {
            "arm64"
        } else {
            std::env::consts::ARCH
        };
        command.arg("-dynamiclib").arg("-arch").arg(arch);
    }
    #[cfg(not(target_os = "macos"))]
    command.arg("-shared");
    command.arg("-o").arg(output).arg(source);
    command
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(unix)]
fn file_sha256(path: &PathBuf) -> String {
    let mut hasher = Sha256::new();
    hasher.update(fs::read(path).unwrap());
    format!("{:x}", hasher.finalize())
}

#[test]
fn python_inline_bridge_runs_real() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping python_inline_bridge_runs_real: no python3");
        return;
    }
    let main = "bridge python.isolated calc:\n\
\x20   expose def double_it(n: int) -> int !{ffi.call}:\n\
\x20       ensure result >= 0\n\
\x20   begin python\n\
\x20       def double_it(n):\n\
\x20           return n * 2 + 1\n\
\x20   end python\n\n\
def main() -> int !{ffi.call}:\n\
\x20   return calc.double_it(21)\n";
    let root = proj("py_inline", &[("src/main.sema", main)]);
    // 21*2+1 == 43 comes only from the real inline Python body.
    assert_eq!(run(&root), "43");
}

#[test]
fn identically_named_bridges_remain_bound_to_their_modules() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping duplicate bridge identity test: no python3");
        return;
    }
    let left = "pub bridge python.isolated calc:\n    expose def value() -> int !{ffi.call}:\n        pass\n    begin python\n        def value():\n            return 10\n    end python\n";
    let right = "pub bridge python.isolated calc:\n    expose def value() -> int !{ffi.call}:\n        pass\n    begin python\n        def value():\n            return 32\n    end python\n";
    let main = "import left as left_module\nimport right as right_module\n\ndef main() -> int !{ffi.call}:\n    return left_module.calc.value() + right_module.calc.value()\n";
    let root = proj(
        "module_bridge_identity",
        &[
            ("src/main.sema", main),
            ("src/left.sema", left),
            ("src/right.sema", right),
        ],
    );
    assert_eq!(run(&root), "42");
}

#[test]
fn c_bridge_rejects_source_and_prebuilt_ambiguity_at_load() {
    let extension = std::env::consts::DLL_EXTENSION;
    for (name, source) in [
        (
            "from",
            format!(
                "bridge c.abi ambiguous from \"foreign/value.c\":\n    link \"foreign/value.{extension}\" sha256=\"{}\"\n    expose def value(n: f64) -> f64 !{{ffi.call}}:\n        symbol \"value\"\n\ndef main() -> f64 !{{ffi.call}}:\n    return ambiguous.value(1.0)\n",
                "0".repeat(64)
            ),
        ),
        (
            "inline",
            format!(
                "bridge c.abi ambiguous:\n    link \"foreign/value.{extension}\" sha256=\"{}\"\n    expose def value(n: f64) -> f64 !{{ffi.call}}:\n        symbol \"value\"\n    begin c\n        double value(double n) {{ return n; }}\n    end c\n\ndef main() -> f64 !{{ffi.call}}:\n    return ambiguous.value(1.0)\n",
                "0".repeat(64)
            ),
        ),
    ] {
        let root = proj(
            &format!("c_ambiguous_{name}"),
            &[("src/main.sema", &source), ("foreign/value.c", "")],
        );
        let error = run_err(&root);
        assert!(
            error.contains("cannot combine executable source with `link`"),
            "{name}: {error}"
        );
    }
}

#[test]
fn javascript_dependency_free_syntax_is_accepted_at_load() {
    for (name, extension, source) in [
        (
            "member_named_import",
            "mjs",
            "const obj = { import() { return 1; } }; export function value() { return obj.import(); }",
        ),
        (
            "object_key_named_import",
            "mjs",
            "export function value() { return ({ import: 1 }).import; }",
        ),
        (
            "regex_literal",
            "mjs",
            "const keyword = /import/; const markers = /\\/\\*import\\*\\//; export function value() { return keyword.test('import') && markers.test('/*import*/') ? 1 : 0; }",
        ),
        (
            "typescript_property_named_import",
            "ts",
            "interface Box { import: number } const box: Box = { import: 1 }; export function value(): number { return box.import; }",
        ),
        (
            "local_export_list",
            "mjs",
            "function value() { return 1; } export { value };",
        ),
        (
            "comments_strings_and_template_text",
            "mjs",
            "// import './comment.mjs'\n/* export { value } from './comment.mjs' */\nconst quoted = \"import('./string.mjs')\"; const templated = `export * from './template.mjs'`; export function value() { return quoted.length + templated.length; }",
        ),
    ] {
        let foreign_path = format!("foreign/module.{extension}");
        let main = format!(
            "bridge js.component module from \"{foreign_path}\":\n    expose def value() -> int !{{ffi.call}}:\n        pass\n\ndef main() -> int !{{ffi.call}}:\n    return module.value()\n"
        );
        let root = proj(
            &format!("js_dependency_free_{name}"),
            &[("src/main.sema", &main), (&foreign_path, source)],
        );
        let session = sema_runtime::Session::load(&root)
            .unwrap_or_else(|error| panic!("dependency-free syntax rejected ({name}): {error}"));
        session.close().unwrap();
    }
}

#[test]
fn javascript_dependencies_are_rejected_before_worker_launch() {
    for (name, extension, source) in [
        (
            "side_effect_import",
            "mjs",
            "import './external.mjs'; export function value() { return 1; }",
        ),
        (
            "default_import",
            "mjs",
            "import dependency from './external.mjs'; export function value() { return dependency; }",
        ),
        (
            "named_import",
            "mjs",
            "import { dependency as value } from './external.mjs'; export { value };",
        ),
        (
            "dynamic_import",
            "mjs",
            "export function value() { return import('./external.mjs'); }",
        ),
        (
            "comment_separated_dynamic_import",
            "mjs",
            "export function value() { return import /* dependency */ ('./external.mjs'); }",
        ),
        (
            "dynamic_import_after_semicolon",
            "mjs",
            "const seed = 1; import('./external.mjs'); export function value() { return seed; }",
        ),
        (
            "dynamic_import_at_block_start",
            "mjs",
            "export function value() { import('./external.mjs'); return 1; }",
        ),
        (
            "star_reexport",
            "mjs",
            "export * from './external.mjs';",
        ),
        (
            "named_reexport",
            "mjs",
            "export { value } from './external.mjs';",
        ),
        (
            "comment_separated_reexport",
            "mjs",
            "export /* dependency */ { value } /* source */ from './external.mjs';",
        ),
        (
            "typescript_import_type",
            "ts",
            "import type { Value } from './external.ts'; export function value(): number { return 1; }",
        ),
        (
            "typescript_import_equals",
            "ts",
            "import dependency = require('./external.cjs'); export function value(): number { return dependency; }",
        ),
        (
            "typescript_type_reexport",
            "ts",
            "export type { Value } from './external.ts';",
        ),
    ] {
        let foreign_path = format!("foreign/module.{extension}");
        let main = format!(
            "bridge js.component module from \"{foreign_path}\":\n    expose def value() -> int !{{ffi.call}}:\n        pass\n\ndef main() -> int !{{ffi.call}}:\n    return module.value()\n"
        );
        let root = proj(
            &format!("js_dependency_{name}"),
            &[
                ("src/main.sema", &main),
                (&foreign_path, source),
                (
                    "sema.toml",
                    "[node]\nbin = \"/sema-test/dependency-scanner-must-not-start-node\"\n",
                ),
            ],
        );
        let error = run_err(&root);
        assert!(
            error.contains("external module dependencies are disabled"),
            "dependency reached worker startup ({name}): {error}"
        );
    }
}

#[test]
fn c_file_reading_directive_bypasses_fail_during_load() {
    let main = "bridge c.abi native from \"foreign/native.c\":\n    expose def value() -> f64 !{ffi.call}:\n        symbol \"value\"\n\ndef main() -> f64 !{ffi.call}:\n    return native.value()\n";
    for (name, source) in [
        (
            "string_comment_marker",
            "const char *marker = \"/*\";\n#include \"/tmp/external.h\"\ndouble value(void) { return 1.0; }\n",
        ),
        (
            "character_comment_marker",
            "const int marker = '/*';\n#include \"../external.h\"\ndouble value(void) { return 1.0; }\n",
        ),
        (
            "embed",
            "#embed \"/tmp/external.bin\"\ndouble value(void) { return 1.0; }\n",
        ),
    ] {
        let root = proj(
            &format!("c_directive_bypass_{name}"),
            &[("src/main.sema", main), ("foreign/native.c", source)],
        );
        let error = load_err(&root);
        assert!(
            error.contains("BridgePathError")
                || error.contains("forbidden")
                || error.contains("not supported")
                || error.contains("project-relative path"),
            "{name}: {error}"
        );
    }

    let source = "const char *marker = \"/* harmless */\";\ndouble value(void) { return marker[0] == '/' ? 1.0 : 0.0; }\n";
    let root = proj(
        "c_comment_marker_string",
        &[("src/main.sema", main), ("foreign/native.c", source)],
    );
    let session = sema_runtime::Session::load(&root).unwrap();
    session.close().unwrap();
}

#[test]
fn inline_typescript_uses_the_admitted_erasable_dialect() {
    if !tool_present("node", "--version") {
        eprintln!("skipping inline TypeScript bridge: no node");
        return;
    }
    let main = "bridge js.component typed:\n    expose def increment(value: int) -> int !{ffi.call}:\n        pass\n    begin ts\n        export function increment(value: number): number { return value + 1; }\n    end ts\n\ndef main() -> int !{ffi.call}:\n    return typed.increment(41)\n";
    let root = proj("inline_typescript", &[("src/main.sema", main)]);
    assert_eq!(run(&root), "42");
}

#[test]
fn python_bridge_round_trips_arbitrary_precision_ints() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping Python BigInt round trip: no python3");
        return;
    }
    let main = "bridge python.isolated exact:\n\
\x20   expose def bump(n: int) -> int !{ffi.call}:\n\
\x20       pass\n\
\x20   begin python\n\
\x20       def bump(n):\n\
\x20           return n + 10000000000000000000000000000000000000000\n\
\x20   end python\n\n\
def main() -> int !{ffi.call}:\n\
\x20   return exact.bump(9223372036854775808)\n";
    let root = proj("py_bigint", &[("src/main.sema", main)]);
    assert_eq!(run(&root), "10000000000000000000009223372036854775808");
}

#[test]
fn python_bridge_round_trips_computed_int_near_the_runtime_bit_ceiling() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping Python near-ceiling BigInt round trip: no python3");
        return;
    }
    let main = "bridge python.isolated exact:\n\
\x20   expose def echo(n: int) -> int !{ffi.call}:\n\
\x20       pass\n\
\x20   begin python\n\
\x20       def echo(n):\n\
\x20           return n\n\
\x20   end python\n\n\
def main() -> bool !{ffi.call}:\n\
\x20   value = 2 ** 16000\n\
\x20   return exact.echo(value) == value\n";
    let root = proj("py_bigint_near_ceiling", &[("src/main.sema", main)]);
    assert_eq!(run(&root), "true");
}

#[test]
fn python_file_bridge_runs_real() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping python_file_bridge_runs_real: no python3");
        return;
    }
    let py = "def shout(s):\n    return s.upper() + '!!'\n";
    let main = "bridge python.inline textmod from \"foreign/text.py\":\n\
\x20   expose def shout(s: str) -> str !{ffi.call}:\n\
\x20       ensure len(result) > 0\n\n\
def main() -> str !{ffi.call}:\n\
\x20   return textmod.shout(\"hi\")\n";
    let root = proj(
        "py_file",
        &[("src/main.sema", main), ("foreign/text.py", py)],
    );
    assert_eq!(run(&root), "HI!!");
}

#[test]
fn python_file_bridge_receives_project_relative_file_metadata() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping Python file metadata bridge test: no python3");
        return;
    }
    let python = "from pathlib import Path\n\ndef source_path():\n    return Path(__file__).resolve().relative_to(Path.cwd()).as_posix()\n";
    let main = "bridge python.inline source from \"foreign/source.py\":\n\
\x20   expose def source_path() -> str !{ffi.call}:\n\
\x20       ensure len(result) > 0\n\n\
def main() -> str !{ffi.call}:\n\
\x20   return source.source_path()\n";
    let root = proj(
        "python_file_metadata",
        &[("src/main.sema", main), ("foreign/source.py", python)],
    );
    assert_eq!(run(&root), "foreign/source.py");
}

#[test]
fn file_bridge_executes_the_load_time_snapshot_after_source_replacement() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping bridge snapshot replacement: no python3");
        return;
    }
    let main = "bridge python.inline source from \"foreign/source.py\":\n\
\x20   expose def current() -> str !{ffi.call}:\n\
\x20       pass\n\n\
def invoke(_input: str) -> str !{ffi.call}:\n\
\x20   return source.current()\n";
    let root = proj(
        "py_snapshot_replacement",
        &[
            ("src/main.sema", main),
            ("foreign/source.py", "def current():\n    return 'before'\n"),
        ],
    );
    let mut session = sema_runtime::Session::load(&root).unwrap();
    fs::write(
        root.join("foreign/source.py"),
        "def current():\n    return 'after'\n",
    )
    .unwrap();
    assert_eq!(
        session.call_str("main", "invoke", "ignored").unwrap(),
        "before"
    );
    session.close().unwrap();
}

#[test]
fn invalid_bridge_arguments_fail_before_python_module_execution() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping pre-dispatch Python validation: no python3");
        return;
    }
    let main = "bridge python.isolated guarded from \"foreign/guarded.py\":\n    expose def consume(value: any) -> int !{ffi.call}:\n        pass\n\ndef payload() -> int:\n    return 0\n\ndef main() -> int !{ffi.call}:\n    return guarded.consume(payload)\n";
    let python = "from pathlib import Path\nPath('foreign-worker-started').write_text('started')\ndef consume(_value):\n    return 1\n";
    let root = proj(
        "python_pre_dispatch_validation",
        &[("src/main.sema", main), ("foreign/guarded.py", python)],
    );
    let error = run_err(&root);
    assert!(
        error.contains("function") || error.contains("serial"),
        "unexpected validation error: {error}"
    );
    assert!(
        !root.join("foreign-worker-started").exists(),
        "Python module top-level executed before argument validation"
    );
}

#[test]
fn python_bridge_rejects_incompatible_scalar_and_list_returns() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping strict Python bridge coercion: no python3");
        return;
    }
    let main = "bridge python.isolated bad:\n\
\x20   expose def wrong_int() -> int !{ffi.call}:\n\
\x20       pass\n\
\x20   expose def wrong_list() -> list[int] !{ffi.call}:\n\
\x20       pass\n\
\x20   begin python\n\
\x20       def wrong_int():\n\
\x20           return 'not-an-int'\n\
\x20       def wrong_list():\n\
\x20           return 7\n\
\x20   end python\n\n\
def main() -> int !{ffi.call}:\n\
\x20   return bad.wrong_int()\n";
    let root = proj("py_strict_scalar", &[("src/main.sema", main)]);
    let error = run_err(&root);
    assert!(error.contains("BridgeTypeError"), "{error}");
    assert!(error.contains("exact integral int"), "{error}");

    let list_main = main.replace("return bad.wrong_int()", "return len(bad.wrong_list())");
    let root = proj("py_strict_list", &[("src/main.sema", &list_main)]);
    let error = run_err(&root);
    assert!(error.contains("BridgeTypeError"), "{error}");
    assert!(error.contains("expected list"), "{error}");
}

#[test]
fn python_bridge_rejects_missing_struct_fields() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping strict Python bridge struct coercion: no python3");
        return;
    }
    let main = "struct Person:\n\
\x20   name: str\n\
\x20   age: int\n\n\
bridge python.isolated people:\n\
\x20   expose def person() -> Person !{ffi.call}:\n\
\x20       pass\n\
\x20   begin python\n\
\x20       def person():\n\
\x20           return {'name': 'Ada'}\n\
\x20   end python\n\n\
def main() -> int !{ffi.call}:\n\
\x20   return people.person().age\n";
    let root = proj("py_missing_struct", &[("src/main.sema", main)]);
    let error = run_err(&root);
    assert!(error.contains("BridgeTypeError"), "{error}");
    assert!(error.contains("missing required field `age`"), "{error}");
}

#[test]
fn python_bridge_round_trips_nested_codec_values_and_reserved_keys() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping Python codec round trip: no python3");
        return;
    }
    let main = "bridge python.isolated codec:\n\
\x20   expose def echo(value: dict[str, any]) -> dict[str, any] !{ffi.call}:\n\
\x20       pass\n\
\x20   begin python\n\
\x20       def echo(value):\n\
\x20           return value\n\
\x20   end python\n\n\
def main() -> dict[str, any] !{ffi.call}:\n\
\x20   return codec.echo({\"$sema.type\": 1.0, \"nested\": {\"$sema.value\": -0.0}})\n";
    let root = proj("py_codec_round_trip", &[("src/main.sema", main)]);
    let sema_runtime::Value::Dict(values) = run_value(&root) else {
        panic!("expected dictionary result");
    };
    let values = values.borrow();
    assert!(
        matches!(values.get("$sema.type"), Some(sema_runtime::Value::Float(value)) if value.to_bits() == 1.0f64.to_bits())
    );
    let Some(sema_runtime::Value::Dict(nested)) = values.get("nested") else {
        panic!("expected nested dictionary");
    };
    assert!(
        matches!(nested.borrow().get("$sema.value"), Some(sema_runtime::Value::Float(value)) if value.to_bits() == (-0.0f64).to_bits())
    );
}

#[test]
fn python_bridge_fails_loudly_for_over_limit_and_cyclic_returns() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping Python codec limit tests: no python3");
        return;
    }
    let cases = [
        (
            "depth",
            "list[any]",
            "        def oversized():\n            value = None\n            for _ in range(129): value = [value]\n            return value\n",
            "CodecLimitError: JSON nesting exceeds the 128-level limit",
        ),
        (
            "members",
            "list[any]",
            "        def oversized():\n            return [None] * 100001\n",
            "CodecLimitError: JSON document exceeds the 100000-member limit",
        ),
        (
            "string",
            "str",
            "        def oversized():\n            return 'x' * (1024 * 1024 + 1)\n",
            "CodecLimitError: JSON string exceeds the 1048576-byte string limit",
        ),
        (
            "document",
            "list[any]",
            "        def oversized():\n            return ['x' * 100] * 99999\n",
            "CodecLimitError: encoded JSON exceeds the 8388608-byte document limit",
        ),
        (
            "cycle",
            "list[any]",
            "        def oversized():\n            value = []\n            value.append(value)\n            return value\n",
            "CodecValueError: cyclic value is not JSON-serializable",
        ),
    ];
    for (name, return_type, body, expected) in cases {
        let main = format!(
            "bridge python.isolated limits:\n    expose def oversized() -> {return_type} !{{ffi.call}}:\n        pass\n    begin python\n{body}    end python\n\ndef main() -> {return_type} !{{ffi.call}}:\n    return limits.oversized()\n"
        );
        let root = proj(
            &format!("py_codec_limit_{name}"),
            &[("src/main.sema", &main)],
        );
        let error = run_err(&root);
        assert!(error.contains(expected), "{name}: {error}");
        assert!(!error.contains("BridgeTypeError"), "{name}: {error}");
        assert!(!error.contains("PyObject"), "{name}: {error}");
    }
}

#[test]
fn js_component_bridge_runs_real() {
    if !tool_present("node", "--version") {
        eprintln!("skipping js_component_bridge_runs_real: no node");
        return;
    }
    let ts = "export function triple(n: number): number { return n * 3; }\n";
    let main = "bridge js.component jsmod from \"foreign/calc.ts\":\n\
\x20   expose def triple(n: int) -> int !{ffi.call}:\n\
\x20       ensure result >= 0\n\n\
def main() -> int !{ffi.call}:\n\
\x20   return jsmod.triple(14)\n";
    let root = proj(
        "js_component",
        &[("src/main.sema", main), ("foreign/calc.ts", ts)],
    );
    // 14*3 == 42 comes only from the real TypeScript body.
    assert_eq!(run(&root), "42");
}

#[test]
fn js_bridge_round_trips_nested_codec_values_and_reserved_keys() {
    if !tool_present("node", "--version") {
        eprintln!("skipping JavaScript codec round trip: no node");
        return;
    }
    let js = "export function echo(value) { return value; }\n";
    let main = "bridge js.component codec from \"foreign/codec.mjs\":\n\
\x20   expose def echo(value: dict[str, any]) -> dict[str, any] !{ffi.call}:\n\
\x20       pass\n\n\
def main() -> dict[str, any] !{ffi.call}:\n\
\x20   return codec.echo({\"$sema.codec\": 1.0, \"nested\": {\"$sema.value\": -0.0}})\n";
    let root = proj(
        "js_codec_round_trip",
        &[("src/main.sema", main), ("foreign/codec.mjs", js)],
    );
    let sema_runtime::Value::Dict(values) = run_value(&root) else {
        panic!("expected dictionary result");
    };
    let values = values.borrow();
    assert!(
        matches!(values.get("$sema.codec"), Some(sema_runtime::Value::Float(value)) if value.to_bits() == 1.0f64.to_bits())
    );
    let Some(sema_runtime::Value::Dict(nested)) = values.get("nested") else {
        panic!("expected nested dictionary");
    };
    assert!(
        matches!(nested.borrow().get("$sema.value"), Some(sema_runtime::Value::Float(value)) if value.to_bits() == (-0.0f64).to_bits())
    );
}

#[test]
fn javascript_bridge_round_trips_arbitrary_precision_ints() {
    if !tool_present("node", "--version") {
        eprintln!("skipping JavaScript BigInt round trip: no node");
        return;
    }
    let js = "export function bump(value) { return value + 10000000000000000000000000000000000000000n; }\n";
    let main = "bridge js.component exact from \"foreign/exact.mjs\":\n\
\x20   expose def bump(n: int) -> int !{ffi.call}:\n\
\x20       pass\n\n\
def main() -> int !{ffi.call}:\n\
\x20   return exact.bump(9223372036854775808)\n";
    let root = proj(
        "js_bigint",
        &[("src/main.sema", main), ("foreign/exact.mjs", js)],
    );
    assert_eq!(run(&root), "10000000000000000000009223372036854775808");
}

#[test]
fn python_bridge_rejects_typed_maps_in_both_directions() {
    if !tool_present("python3", "--version") {
        eprintln!("skipping Python typed-map rejection: no python3");
        return;
    }
    let main = "bridge python.isolated maps:\n\
\x20   expose def echo(value: any) -> any !{ffi.call}:\n\
\x20       pass\n\
\x20   expose def produce() -> any !{ffi.call}:\n\
\x20       pass\n\
\x20   begin python\n\
\x20       def echo(value): return value\n\
\x20       def produce(): return {1: 'numeric'}\n\
\x20   end python\n\n\
def main() -> any !{ffi.call}:\n\
\x20   return maps.echo({1: \"typed\"})\n";
    let root = proj("py_typed_map_outbound", &[("src/main.sema", main)]);
    let error = run_err(&root);
    assert!(
        error.contains("typed Sema maps cannot cross the Python bridge"),
        "{error}"
    );

    let main = main.replace("return maps.echo({1: \"typed\"})", "return maps.produce()");
    let root = proj("py_typed_map_inbound", &[("src/main.sema", &main)]);
    let error = run_err(&root);
    assert!(
        error.contains("JSON object keys must be strings"),
        "{error}"
    );
}

#[test]
fn javascript_bridge_rejects_typed_maps_in_both_directions() {
    if !tool_present("node", "--version") {
        eprintln!("skipping JavaScript typed-map rejection: no node");
        return;
    }
    let js = "export const echo = value => value;\nexport const produce = () => new Map([[1, 'numeric']]);\n";
    let main = "bridge js.component maps from \"foreign/maps.mjs\":\n\
\x20   expose def echo(value: any) -> any !{ffi.call}:\n\
\x20       pass\n\
\x20   expose def produce() -> any !{ffi.call}:\n\
\x20       pass\n\n\
def main() -> any !{ffi.call}:\n\
\x20   return maps.echo({1: \"typed\"})\n";
    let root = proj(
        "js_typed_map_outbound",
        &[("src/main.sema", main), ("foreign/maps.mjs", js)],
    );
    let error = run_err(&root);
    assert!(
        error.contains("typed Sema maps cannot cross the JavaScript bridge"),
        "{error}"
    );

    let main = main.replace("return maps.echo({1: \"typed\"})", "return maps.produce()");
    let root = proj(
        "js_typed_map_inbound",
        &[("src/main.sema", &main), ("foreign/maps.mjs", js)],
    );
    let error = run_err(&root);
    assert!(
        error.contains("JavaScript Map cannot cross the Sema bridge"),
        "{error}"
    );
}

#[test]
fn javascript_bridge_fails_loudly_for_over_limit_returns() {
    if !tool_present("node", "--version") {
        eprintln!("skipping JavaScript codec limit tests: no node");
        return;
    }
    let cases = [
        (
            "depth",
            "list[any]",
            "export function oversized() { let value = null; for (let i = 0; i < 129; i++) value = [value]; return value; }\n",
            "CodecLimitError: JSON nesting exceeds the 128-level limit",
        ),
        (
            "members",
            "list[any]",
            "export function oversized() { return Array(100001).fill(null); }\n",
            "CodecLimitError: JSON document exceeds the 100000-member limit",
        ),
        (
            "string",
            "str",
            "export function oversized() { return 'x'.repeat(1024 * 1024 + 1); }\n",
            "CodecLimitError: JSON string exceeds the 1048576-byte string limit",
        ),
        (
            "document",
            "list[any]",
            "export function oversized() { return Array(99999).fill('x'.repeat(100)); }\n",
            "CodecLimitError: encoded JSON exceeds the 8388608-byte document limit",
        ),
        (
            "cycle",
            "list[any]",
            "export function oversized() { const value = []; value.push(value); return value; }\n",
            "CodecValueError: cyclic value is not JSON-serializable",
        ),
    ];
    for (name, return_type, js, expected) in cases {
        let main = format!(
            "bridge js.component limits from \"foreign/limits.mjs\":\n    expose def oversized() -> {return_type} !{{ffi.call}}:\n        pass\n\ndef main() -> {return_type} !{{ffi.call}}:\n    return limits.oversized()\n"
        );
        let root = proj(
            &format!("js_codec_limit_{name}"),
            &[("src/main.sema", &main), ("foreign/limits.mjs", js)],
        );
        let error = run_err(&root);
        assert!(error.contains(expected), "{name}: {error}");
        assert!(!error.contains("BridgeTypeError"), "{name}: {error}");
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn c_abi_bridge_runs_real() {
    if !tool_present("cc", "--version") {
        eprintln!("skipping c_abi_bridge_runs_real: no cc");
        return;
    }
    let c = "double add_scalars(double a, double b) { return a + b; }\n";
    let main = "bridge c.abi cmath from \"foreign/calc.c\":\n\
\x20   expose def add_scalars(a: f64, b: f64) -> f64 !{ffi.call}:\n\
\x20       symbol \"add_scalars\"\n\
\x20       ensure result >= 0.0\n\n\
def main() -> f64 !{ffi.call}:\n\
\x20   return cmath.add_scalars(19.5, 22.5)\n";
    let root = proj("c_abi", &[("src/main.sema", main), ("foreign/calc.c", c)]);
    // 19.5 + 22.5 == 42.0 comes only from the compiled+loaded C symbol.
    assert_eq!(run(&root), "42.0");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn c_abi_session_executes_the_load_time_local_header_snapshot() {
    if !tool_present("cc", "--version") {
        eprintln!("skipping immutable C header snapshot: no cc");
        return;
    }
    let c = "#include \"value.h\"\ndouble value(double input) { return input + OFFSET; }\n";
    let main = "bridge c.abi native from \"foreign/value.c\":\n    expose def value(input: f64) -> f64 !{ffi.call}:\n        symbol \"value\"\n\ndef invoke(_input: str) -> str !{ffi.call}:\n    return str(native.value(42.0))\n";
    let root = proj(
        "c_header_snapshot",
        &[
            ("src/main.sema", main),
            ("foreign/value.c", c),
            ("foreign/value.h", "#define OFFSET 0.25\n"),
        ],
    );
    std::env::set_var("SEMA_STRICT", "1");
    let mut session = sema_runtime::Session::load(&root).unwrap();
    fs::write(root.join("foreign/value.h"), "#define OFFSET 100.0\n").unwrap();
    assert_eq!(
        session.call_str("main", "invoke", "ignored").unwrap(),
        "42.25"
    );
    session.close().unwrap();
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn c_abi_reuses_library_only_in_memory() {
    if !tool_present("cc", "--version") {
        eprintln!("skipping c_abi_reuses_library_only_in_memory: no cc");
        return;
    }
    let c = "double identity(double value) { return value; }\n";
    let main = "bridge c.abi cmath from \"foreign/calc.c\":\n\
\x20   expose def identity(value: f64) -> f64 !{ffi.call}:\n\
\x20       symbol \"identity\"\n\n\
def main() -> f64 !{ffi.call}:\n\
\x20   return cmath.identity(19.5) + cmath.identity(22.5)\n";
    let root = proj(
        "c_memory_reuse",
        &[("src/main.sema", main), ("foreign/calc.c", c)],
    );
    std::env::set_var("SEMA_STRICT", "1");
    let outcome = sema_runtime::run_project(&root).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(outcome.main_result.display(), "42.0");
    let journal = fs::read_to_string(outcome.journal_path).unwrap();
    assert_eq!(journal.matches("\"kind\":\"bridge.compile\"").count(), 1);
    assert!(!root.join(".sema/native").exists());
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn c_abi_vector_f32_return_runs_exact_trampoline() {
    if !tool_present("cc", "--version") {
        eprintln!("skipping c_abi_vector_f32_return_runs_exact_trampoline: no cc");
        return;
    }
    let c = "#include <stddef.h>\nfloat dot_f32(const float *left, const float *right, size_t len) { float out = 0.0f; for (size_t i = 0; i < len; i++) out += left[i] * right[i]; return out; }\n";
    let main = "bridge c.abi vectors from \"foreign/vector.c\":\n\
\x20   expose def dot_f32(left: list[f32], right: list[f32]) -> f32 !{ffi.call}:\n\
\x20       symbol \"dot_f32\"\n\n\
def main() -> f32 !{ffi.call}:\n\
\x20   return vectors.dot_f32([1.25, 2.5, 3.0], [2.0, 1.0, 0.5])\n";
    let root = proj(
        "c_vector_f32",
        &[("src/main.sema", main), ("foreign/vector.c", c)],
    );
    assert_eq!(run(&root), "6.5");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn c_abi_vector_f64_return_runs_exact_trampoline() {
    if !tool_present("cc", "--version") {
        eprintln!("skipping c_abi_vector_f64_return_runs_exact_trampoline: no cc");
        return;
    }
    let c = "#include <stddef.h>\ndouble dot_f64(const float *left, const float *right, size_t len) { double out = 0.0; for (size_t i = 0; i < len; i++) out += (double)left[i] * (double)right[i]; return out; }\n";
    let main = "bridge c.abi vectors from \"foreign/vector.c\":\n\
\x20   expose def dot_f64(left: list[f32], right: list[f32]) -> f64 !{ffi.call}:\n\
\x20       symbol \"dot_f64\"\n\n\
def main() -> f64 !{ffi.call}:\n\
\x20   return vectors.dot_f64([1.0, 2.0, 3.0], [3.0, 2.0, 1.0])\n";
    let root = proj(
        "c_vector_f64",
        &[("src/main.sema", main), ("foreign/vector.c", c)],
    );
    assert_eq!(run(&root), "10.0");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn c_abi_embedding_uses_rank_one_tensor_representation() {
    if !tool_present("cc", "--version") {
        eprintln!("skipping c_abi_embedding_uses_rank_one_tensor_representation: no cc");
        return;
    }
    let c = "#include <stddef.h>\nfloat vector_len(const float *values, size_t len) { (void)values; return (float)len; }\n";
    let main = "bridge c.abi vectors from \"foreign/vector.c\":\n\
\x20   expose def vector_len(values: Embedding) -> f32 !{ffi.call}:\n\
\x20       symbol \"vector_len\"\n\n\
def main() -> f32 !{ffi.call, model.embed}:\n\
\x20   return vectors.vector_len(embed(\"declaration driven ABI\"))\n";
    let root = proj(
        "c_embedding_tensor",
        &[("src/main.sema", main), ("foreign/vector.c", c)],
    );
    assert_eq!(run(&root), "16.0");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn c_abi_i64_never_round_trips_through_f64() {
    if !tool_present("cc", "--version") {
        eprintln!("skipping c_abi_i64_never_round_trips_through_f64: no cc");
        return;
    }
    let c = "#include <stdint.h>\nint64_t add_i64(int64_t left, int64_t right) { return left + right; }\n";
    let main = "bridge c.abi integers from \"foreign/integer.c\":\n\
\x20   expose def add_i64(left: i64, right: i64) -> i64 !{ffi.call}:\n\
\x20       symbol \"add_i64\"\n\n\
def main() -> i64 !{ffi.call}:\n\
\x20   return integers.add_i64(9007199254740993, 7)\n";
    let root = proj(
        "c_i64",
        &[("src/main.sema", main), ("foreign/integer.c", c)],
    );
    assert_eq!(run(&root), "9007199254741000");
}

#[test]
fn c_abi_i64_rejects_arbitrary_precision_values_outside_abi_range() {
    if !tool_present("cc", "--version") {
        eprintln!("skipping C i64 BigInt narrowing test: no cc");
        return;
    }
    let c = "#include <stdint.h>\nint64_t identity_i64(int64_t value) { return value; }\n";
    let main = "bridge c.abi integers from \"foreign/integer.c\":\n\
\x20   expose def identity_i64(value: i64) -> i64 !{ffi.call}:\n\
\x20       symbol \"identity_i64\"\n\n\
def main() -> i64 !{ffi.call}:\n\
\x20   return integers.identity_i64(9223372036854775808)\n";
    let root = proj(
        "c_i64_bigint_rejected",
        &[("src/main.sema", main), ("foreign/integer.c", c)],
    );
    let error = run_err(&root);
    assert!(error.contains("TypeError"), "{error}");
    assert!(
        error.contains("argument 'value' for identity_i64()")
            && error.contains("outside the i64 range"),
        "{error}"
    );
}

#[test]
fn c_abi_rejects_mixed_signature_before_loading() {
    let main = "bridge c.abi mixed from \"foreign/missing.c\":\n\
\x20   expose def invalid(values: list[f32], scale: f64) -> f64 !{ffi.call}:\n\
\x20       symbol \"invalid\"\n\n\
def main() -> f64 !{ffi.call}:\n\
\x20   return mixed.invalid([1.0], 2.0)\n";
    let root = proj(
        "c_mixed_rejected",
        &[
            ("src/main.sema", main),
            ("foreign/missing.c", "int unused;\n"),
        ],
    );
    assert!(run_err(&root).contains("mixed vector, f64, and i64 parameters are forbidden"));
}

#[test]
fn c_abi_rejects_typed_maps_before_loading_or_stringifying() {
    let main = "bridge c.abi typed from \"foreign/missing.c\":\n\
\x20   expose def invalid(value: dict[int, str]) -> i64 !{ffi.call}:\n\
\x20       symbol \"invalid\"\n\n\
def main() -> i64 !{ffi.call}:\n\
\x20   return typed.invalid({1: \"value\"})\n";
    let root = proj(
        "c_typed_map_rejected",
        &[
            ("src/main.sema", main),
            ("foreign/missing.c", "int unused;\n"),
        ],
    );
    let error = run_err(&root);
    assert!(
        error.contains("BridgeArgumentError") && error.contains("unsupported C ABI parameter type"),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn c_abi_signed_prebuilt_loads_from_verified_private_bytes() {
    if !tool_present("cc", "--version") {
        eprintln!("skipping c_abi_signed_prebuilt_loads_from_verified_private_bytes: no cc");
        return;
    }
    let extension = std::env::consts::DLL_EXTENSION;
    let source_rel = "foreign/prebuilt.c";
    let library_rel = format!("foreign/prebuilt.{extension}");
    let root = proj(
        "c_prebuilt_signed",
        &[
            ("src/main.sema", "def main() -> f64:\n    return 0.0\n"),
            (
                source_rel,
                "double verified(double value) { return value + 0.25; }\n",
            ),
        ],
    );
    let source = root.join(source_rel);
    let library = root.join(&library_rel);
    assert!(compile_dylib(&source, &library));
    fs::remove_file(source).unwrap();
    let digest = file_sha256(&library);
    let main = format!(
        "bridge c.abi prebuilt:\n    link \"{library_rel}\" sha256=\"{digest}\"\n    expose def verified(value: f64) -> f64 !{{ffi.call}}:\n        symbol \"verified\"\n\ndef main() -> f64 !{{ffi.call}}:\n    return prebuilt.verified(42.0)\n"
    );
    fs::write(root.join("src/main.sema"), main).unwrap();
    assert_eq!(run(&root), "42.25");
}

#[cfg(unix)]
#[test]
fn c_abi_prebuilt_session_executes_the_load_time_snapshot() {
    if !tool_present("cc", "--version") {
        eprintln!("skipping immutable prebuilt snapshot test: no cc");
        return;
    }
    let extension = std::env::consts::DLL_EXTENSION;
    let source_rel = "foreign/session.c";
    let library_rel = format!("foreign/session.{extension}");
    let root = proj(
        "c_prebuilt_session_snapshot",
        &[
            ("src/main.sema", "def placeholder() -> int:\n    return 0\n"),
            (
                source_rel,
                "double verified(double value) { return value + 0.25; }\n",
            ),
        ],
    );
    let source = root.join(source_rel);
    let library = root.join(&library_rel);
    assert!(compile_dylib(&source, &library));
    fs::remove_file(source).unwrap();
    let digest = file_sha256(&library);
    fs::write(
        root.join("src/main.sema"),
        format!(
            "bridge c.abi prebuilt:\n    link \"{library_rel}\" sha256=\"{digest}\"\n    expose def verified(value: f64) -> f64 !{{ffi.call}}:\n        symbol \"verified\"\n\ndef invoke(_input: str) -> str !{{ffi.call}}:\n    return str(prebuilt.verified(42.0))\n"
        ),
    )
    .unwrap();
    std::env::set_var("SEMA_STRICT", "1");
    let mut session = sema_runtime::Session::load(&root).unwrap();
    fs::write(&library, b"replaced after load").unwrap();
    assert_eq!(
        session.call_str("main", "invoke", "ignored").unwrap(),
        "42.25"
    );
    session.close().unwrap();
}

#[test]
fn c_abi_unsigned_prebuilt_is_rejected_before_dlopen() {
    let extension = std::env::consts::DLL_EXTENSION;
    let library_rel = format!("foreign/unsigned.{extension}");
    let main = format!(
        "bridge c.abi prebuilt:\n    link \"{library_rel}\"\n    expose def invalid(value: f64) -> f64 !{{ffi.call}}:\n        symbol \"invalid\"\n\ndef main() -> f64 !{{ffi.call}}:\n    return prebuilt.invalid(1.0)\n"
    );
    let root = proj(
        "c_prebuilt_unsigned",
        &[("src/main.sema", &main), (&library_rel, "not-a-library")],
    );
    assert!(run_err(&root).contains("prebuilt C libraries require an explicit sha256"));
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
#[test]
fn c_abi_source_fails_closed_on_unqualified_unix_platforms() {
    let source_main = "bridge c.abi native from \"foreign/value.c\":\n    expose def value(input: f64) -> f64 !{ffi.call}:\n        symbol \"value\"\n\ndef main() -> f64 !{ffi.call}:\n    return native.value(42.0)\n";
    let source_root = proj(
        "c_unqualified_source",
        &[
            ("src/main.sema", source_main),
            (
                "foreign/value.c",
                "double value(double input) { return input; }\n",
            ),
        ],
    );
    let source_error = run_err(&source_root);
    assert!(
        source_error.contains("C source compilation is qualified only on macOS and Linux"),
        "{source_error}"
    );
    let source_journal = failed_run_journals(&source_root);
    assert!(!source_journal.contains("\"kind\":\"bridge.c.discover\""));
    assert!(!source_journal.contains("\"kind\":\"bridge.compile\""));
    assert!(!source_journal.contains("\"kind\":\"extern.call\""));
}

#[cfg(windows)]
#[test]
fn c_abi_source_and_prebuilt_fail_closed_on_windows() {
    let source_main = "bridge c.abi native from \"foreign/value.c\":\n    expose def value(input: f64) -> f64 !{ffi.call}:\n        symbol \"value\"\n\ndef main() -> f64 !{ffi.call}:\n    return native.value(42.0)\n";
    let source_root = proj(
        "c_windows_source",
        &[
            ("src/main.sema", source_main),
            (
                "foreign/value.c",
                "double value(double input) { return input; }\n",
            ),
        ],
    );
    let source_error = run_err(&source_root);
    assert!(source_error.contains("C ABI execution is disabled on Windows"));
    let source_journal = failed_run_journals(&source_root);
    assert!(!source_journal.contains("\"kind\":\"bridge.c.discover\""));
    assert!(!source_journal.contains("\"kind\":\"extern.call\""));

    let bytes = b"not-a-loadable-library";
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = format!("{:x}", hasher.finalize());
    let extension = std::env::consts::DLL_EXTENSION;
    let library_rel = format!("foreign/prebuilt.{extension}");
    let prebuilt_main = format!(
        "bridge c.abi prebuilt:\n    link \"{library_rel}\" sha256=\"{digest}\"\n    expose def value(input: f64) -> f64 !{{ffi.call}}:\n        symbol \"value\"\n\ndef main() -> f64 !{{ffi.call}}:\n    return prebuilt.value(42.0)\n"
    );
    let prebuilt_root = proj(
        "c_windows_prebuilt",
        &[
            ("src/main.sema", &prebuilt_main),
            (&library_rel, std::str::from_utf8(bytes).unwrap()),
        ],
    );
    let prebuilt_error = run_err(&prebuilt_root);
    assert!(
        prebuilt_error.contains("C ABI execution is disabled on Windows"),
        "{prebuilt_error}"
    );
    assert!(!prebuilt_error.contains("dlopen"), "{prebuilt_error}");
    let prebuilt_journal = failed_run_journals(&prebuilt_root);
    assert!(!prebuilt_journal.contains("\"kind\":\"extern.call\""));
    assert!(!prebuilt_journal.contains("\"kind\":\"bridge.call\""));
}

#[cfg(unix)]
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn c_abi_does_not_trust_legacy_native_cache_path() {
    use std::os::unix::fs::{symlink, DirBuilderExt};

    if !tool_present("cc", "--version") {
        eprintln!("skipping c_abi_does_not_trust_legacy_native_cache_path: no cc");
        return;
    }
    let c = "double identity(double value) { return value; }\n";
    let main = "bridge c.abi cacheproof from \"foreign/cacheproof.c\":\n\
\x20   expose def identity(value: f64) -> f64 !{ffi.call}:\n\
\x20       symbol \"identity\"\n\n\
def main() -> f64 !{ffi.call}:\n\
\x20   return cacheproof.identity(42.5)\n";
    let root = proj(
        "c_legacy_cache_ignored",
        &[("src/main.sema", main), ("foreign/cacheproof.c", c)],
    );
    let outside = root.with_extension("native-cache-trap");
    let _ = fs::remove_dir_all(&outside);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(root.join(".sema"))
        .unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("corrupt.dylib"), b"not a library").unwrap();
    symlink(&outside, root.join(".sema/native")).unwrap();
    assert_eq!(run(&root), "42.5");
    assert_eq!(
        fs::read(outside.join("corrupt.dylib")).unwrap(),
        b"not a library"
    );
    fs::remove_dir_all(outside).unwrap();
}
