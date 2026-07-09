//! Real cross-language `bridge` execution (§5.10): a bridge-exposed def runs the
//! actual Python / TypeScript / C behind the boundary, not a synthesized value.
//! Each test is gated on the foreign toolchain being installed, so a machine
//! without python3 / node / cc skips rather than fails.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn tool_present(bin: &str, arg: &str) -> bool {
    Command::new(bin).arg(arg).output().map(|o| o.status.success() || !o.stdout.is_empty()).unwrap_or(false)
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
    let root = proj("py_file", &[("src/main.sema", main), ("foreign/text.py", py)]);
    assert_eq!(run(&root), "HI!!");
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
    let root = proj("js_component", &[("src/main.sema", main), ("foreign/calc.ts", ts)]);
    // 14*3 == 42 comes only from the real TypeScript body.
    assert_eq!(run(&root), "42");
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
