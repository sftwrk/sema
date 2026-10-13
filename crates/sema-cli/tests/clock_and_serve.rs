//! `clock.sleep` waits without polling (one journaled effect per call), a
//! clock-polling loop journals one `clock.read` record instead of one per
//! read, and `http.serve`'s listening line means the socket accepts
//! connections (it reports the bound address, so port 0 works).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn project(name: &str, main: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("clock-serve-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("sema.toml"),
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n"),
    )
    .unwrap();
    std::fs::write(root.join("src/main.sema"), main).unwrap();
    root
}

fn journal(root: &PathBuf) -> String {
    let runs = root.join(".sema/runs");
    let run = std::fs::read_dir(&runs)
        .unwrap()
        .next()
        .expect("a run")
        .unwrap()
        .path();
    std::fs::read_to_string(run.join("journal.jsonl")).unwrap()
}

#[test]
fn clock_sleep_waits_and_clock_polling_is_journaled_once() {
    let root = project(
        "clk",
        "import clock\n\ndef main() -> any !{clock.read, clock.sleep, observe.record}:\n    t0 = clock.mono_ms()\n    mut n = 0\n    while clock.mono_ms() - t0 < 200.0:\n        n = n + 1\n    clock.sleep(60ms)\n    clock.sleep(Quantity(0.04, \"s\"))\n    waited = clock.mono_ms() - t0\n    print(n > 100 and waited >= 300.0)\n    return 0\n",
    );
    let start = Instant::now();
    let out = Command::new(env!("CARGO_BIN_EXE_sema"))
        .arg("run")
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("true"));
    assert!(start.elapsed() >= Duration::from_millis(300));
    let journal = journal(&root);
    // Call-site effect records (the `"fn"`-tagged ones are the row declared
    // at function entry).
    let reads = journal.matches("\"path\":\"clock.read\",\"prev\"").count();
    let sleeps = journal.matches("\"path\":\"clock.sleep\",\"prev\"").count();
    assert_eq!(sleeps, 2, "one clock.sleep effect per call");
    assert!(
        reads <= 3,
        "a polling loop is one clock.read record per run of reads, got {reads}"
    );
    assert!(
        journal.len() < 64 * 1024,
        "journal is {} bytes",
        journal.len()
    );
    // Typed errors: a plain number and a non-time quantity.
    for (arg, kind) in [
        ("1", "TypeError"),
        ("3m", "DimensionError"),
        ("Quantity(-1.0, \"s\")", "ValueError"),
    ] {
        let root = project("clkbad", &format!("import clock\n\ndef main() -> any !{{clock.sleep}}:\n    clock.sleep({arg})\n    return 0\n"));
        let out = Command::new(env!("CARGO_BIN_EXE_sema"))
            .arg("run")
            .arg(&root)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(kind),
            "{arg}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn http_serve_listening_line_means_accepting() {
    let root = project("srv", "import http\n\ndef main() -> any !{net.listen}:\n    http.serve(0, req => {\"status\": 200, \"body\": \"ok\"})\n    return 0\n");
    let mut child = Command::new(env!("CARGO_BIN_EXE_sema"))
        .arg("run")
        .arg(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = BufReader::new(child.stderr.take().unwrap());
    let mut address = None;
    for line in stderr.lines() {
        let line = line.unwrap();
        if let Some(rest) = line.strip_prefix("[sema] http.serve listening on http://") {
            address = Some(rest.trim().to_string());
            break;
        }
    }
    let address = address.expect("listening line");
    assert!(
        !address.ends_with(":0"),
        "reports the bound port, got {address}"
    );
    // Connect immediately after the line: never refused.
    let mut stream = TcpStream::connect(&address).expect("accepts as soon as the line is printed");
    stream.write_all(b"GET / HTTP/1.0\r\n\r\n").unwrap();
    let mut response = String::new();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let _ = stream.read_to_string(&mut response);
    let _ = child.kill();
    let _ = child.wait();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
}
