//! Runtime for previously-partial suite constructs (§5.9/§5.12/§5.16):
//! monitor drift (conformal test martingale), protocol session-type transitions,
//! and collector buffering + export.

use std::fs;
use std::path::PathBuf;

mod common;

fn proj(src: &str) -> PathBuf {
    let root = common::fixture_root("suites");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    root
}

fn run(src: &str) -> String {
    let root = proj(src);
    sema_runtime::run_project(&root)
        .map(|o| o.main_result.display())
        .unwrap_or_else(|e| panic!("{e}"))
}

// --- protocol (§5.12) ------------------------------------------------------

#[test]
fn protocol_legal_then_illegal_transition() {
    let src = "protocol Chat:\n\
\x20   greeting: str -> answering\n\
\x20   answering: str -> answering | done\n\
\x20   done: str -> close\n\n\
def main() -> str !{}:\n\
\x20   mut s = protocol.open(\"Chat\")\n\
\x20   s = protocol.step(s, \"answering\")\n\
\x20   s = protocol.step(s, \"done\")\n\
\x20   ok = protocol.state(s) == \"done\" and protocol.can(s, \"close\")\n\
\x20   expect protocol.step(s, \"answering\"):\n\
\x20       return \"reached\"\n\
\x20   except ProtocolViolation as e:\n\
\x20       return \"legal=\" + str(ok) + \" rejected_illegal=true\"\n";
    assert_eq!(run(src), "legal=true rejected_illegal=true");
}

// --- collector (§5.16) -----------------------------------------------------

#[test]
fn collector_ring_and_set_and_export() {
    let src = "collector M:\n\
\x20   loss: f64 mode series retention ring(3)\n\
\x20   label: str mode set\n\
\x20   gauge: f64 mode last\n\
\x20   capped: f64 mode series retention limit(2)\n\
\x20   export local\n\n\
def push(x: f64) -> f64 !{}:\n\
\x20   x |> M.gauge()\n\
\x20   x |> M.capped()\n\
\x20   return x |> M.loss()\n\n\
def main() -> str !{}:\n\
\x20   for v in [1.0, 2.0, 3.0, 4.0, 5.0]:\n\
\x20       push(v)\n\
\x20   \"a\" |> M.label()\n\
\x20   \"a\" |> M.label()\n\
\x20   \"b\" |> M.label()\n\
\x20   return \"done\"\n";
    let root = proj(src);
    sema_runtime::run_project(&root).unwrap();
    let doc =
        fs::read_to_string(root.join(".sema/collectors/M.json")).expect("export file written");
    // ring(3) keeps the last three; set de-duplicates.
    assert!(
        doc.contains("\"values\":[3.0,4.0,5.0]"),
        "loss ring(3): {doc}"
    );
    assert!(
        doc.contains("\"values\":[\"a\",\"b\"]"),
        "label set dedup: {doc}"
    );
    assert!(
        doc.contains("\"export\":\"local\""),
        "export dest recorded: {doc}"
    );
    // `last` keeps only the newest value.
    assert!(
        doc.contains("\"gauge\":{\"count\":1,\"dropped\":0,\"mode\":\"last\",\"values\":[5.0]}"),
        "gauge last: {doc}"
    );
    // `limit(2)` refuses taps past 2 and counts them.
    assert!(
        doc.contains(
            "\"capped\":{\"count\":2,\"dropped\":3,\"mode\":\"series\",\"values\":[1.0,2.0]}"
        ),
        "capped limit(2): {doc}"
    );
}

#[test]
fn collector_export_other_than_local_is_rejected() {
    for export in ["export local path=\"out/m.json\"", "export wandb"] {
        let src = format!(
            "collector M:\n    loss: f64\n    {export}\n\ndef main() -> str !{{}}:\n    return \"done\"\n"
        );
        let root = proj(&src);
        let err = sema_runtime::run_project(&root)
            .err()
            .expect("rejected at load");
        assert!(
            err.to_string()
                .contains("the implemented collector export is `export local`"),
            "{err}"
        );
    }
}

// --- monitor drift (§5.9) --------------------------------------------------

fn monitor_src(second_loop_count: i32) -> String {
    format!(
        "def observed(x: int) -> int !{{memory.write}}:\n\
\x20   return x\n\n\
monitor obs on observed:\n\
\x20   test conformal_martingale(alpha=0.01)\n\
\x20   on drifted:\n\
\x20       memory.set(\"drifted\", true)\n\n\
def main() -> str !{{memory.read, memory.write}}:\n\
\x20   memory.set(\"drifted\", false)\n\
\x20   mut i = 0\n\
\x20   loop until i >= 25:\n\
\x20       observed(0)\n\
\x20       i = i + 1\n\
\x20   mut j = 0\n\
\x20   loop until j >= {second_loop_count}:\n\
\x20       observed(100)\n\
\x20       j = j + 1\n\
\x20   return str(memory.get(\"drifted\"))\n"
    )
}

#[test]
fn monitor_detects_distribution_shift() {
    // 25 stable observations, then a clear shift → drift fires `on drifted:`.
    assert_eq!(run(&monitor_src(10)), "true");
}

#[test]
fn monitor_no_false_positive_on_stable_stream() {
    // A constant stream must not drift.
    let src = "def observed(x: int) -> int !{memory.write}:\n\
\x20   return x\n\n\
monitor obs on observed:\n\
\x20   test conformal_martingale(alpha=0.01)\n\
\x20   on drifted:\n\
\x20       memory.set(\"drifted\", true)\n\n\
def main() -> str !{memory.read, memory.write}:\n\
\x20   memory.set(\"drifted\", false)\n\
\x20   mut i = 0\n\
\x20   loop until i >= 40:\n\
\x20       observed(7)\n\
\x20       i = i + 1\n\
\x20   return str(memory.get(\"drifted\"))\n";
    assert_eq!(run(src), "false");
}
