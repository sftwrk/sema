//! The `trace` keyword (§5.48): a caught error yields a self-repair packet with
//! the error, call frames, and reflected interfaces (signatures + docstrings).

use std::fs;
use std::path::PathBuf;

#[test]
fn trace_packet_has_reflection() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("trcpkt");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def parse_port(raw: str) -> int !{}:\n    \"\"\"Parse a TCP port from text.\"\"\"\n    require raw.isdigit()\n    return to_int(raw)\n\ndef main() -> str !{}:\n    expect port = parse_port(\"bad\"):\n        return \"ok\"\n    except ContractViolation as e:\n        t = trace(e)\n        return t.markdown\n",
    )
    .unwrap();
    let out = sema_runtime::run_project(&root).expect("project runs");
    let md = out.main_result.display();
    assert!(
        md.contains("ContractViolation"),
        "packet names the error: {md}"
    );
    assert!(
        md.contains("Interfaces (reflected)"),
        "packet has reflection: {md}"
    );
    assert!(md.contains("parse_port"), "packet reflects the frame: {md}");
    assert!(
        md.contains("Parse a TCP port"),
        "packet includes the docstring: {md}"
    );
}
