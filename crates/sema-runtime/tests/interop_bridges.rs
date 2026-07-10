//! Real cross-language `bridge` execution (§5.10): a bridge-exposed def runs the
//! actual Python / TypeScript / C behind the boundary, not a synthesized value.
//! Each test is gated on the foreign toolchain being installed, so a machine
//! without python3 / node / cc skips rather than fails.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use sha2::{Digest, Sha256};

fn tool_present(bin: &str, arg: &str) -> bool {
    Command::new(bin)
        .arg(arg)
        .output()
        .map(|o| o.status.success() || !o.stdout.is_empty())
        .unwrap_or(false)
}

fn proj(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("interop_{name}"));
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
    assert!(
        error.contains("outside the signed 64-bit ABI range"),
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
    let root = proj("c_mixed_rejected", &[("src/main.sema", main)]);
    assert!(run_err(&root).contains("mixed vector, f64, and i64 parameters are forbidden"));
}

#[test]
fn c_abi_rejects_typed_maps_before_loading_or_stringifying() {
    let main = "bridge c.abi typed from \"foreign/missing.c\":\n\
\x20   expose def invalid(value: dict[int, str]) -> i64 !{ffi.call}:\n\
\x20       symbol \"invalid\"\n\n\
def main() -> i64 !{ffi.call}:\n\
\x20   return typed.invalid({1: \"value\"})\n";
    let root = proj("c_typed_map_rejected", &[("src/main.sema", main)]);
    let error = run_err(&root);
    assert!(
        error.contains("CAbiError") && error.contains("unsupported C ABI parameter type"),
        "{error}"
    );
}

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

#[cfg(unix)]
#[test]
fn c_abi_does_not_trust_legacy_native_cache_path() {
    use std::os::unix::fs::symlink;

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
    fs::create_dir_all(root.join(".sema")).unwrap();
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
