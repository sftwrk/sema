//! Adversarial integration coverage for bounded foreign/process execution.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::Duration;

mod common;

fn project(name: &str, main: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = common::fixture_root("bounded").join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), main).unwrap();
    for (path, content) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    root
}

fn run(root: &PathBuf) -> Result<String, String> {
    sema_runtime::run_project(root).map(|outcome| outcome.main_result.display())
}

fn python_present() -> bool {
    Command::new("python3")
        .arg("-c")
        .arg("")
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn node_present() -> bool {
    Command::new("node")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[test]
fn noisy_python_bridge_print_does_not_deadlock_protocol_stdout() {
    if !python_present() {
        return;
    }
    let main = "bridge python.inline noisy from \"foreign/noisy.py\":\n\
\x20   expose def answer() -> int !{ffi.call}:\n\
\x20       ensure result == 42\n\n\
def main() -> int !{ffi.call}:\n\
\x20   return noisy.answer()\n";
    let python = "def answer():\n    print('x' * 1048576)\n    return 42\n";
    let root = project("noisy-python", main, &[("foreign/noisy.py", python)]);
    assert_eq!(run(&root).unwrap(), "42");
}

#[test]
fn noisy_js_console_does_not_corrupt_protocol_stdout() {
    if !node_present() {
        return;
    }
    let main = "bridge js.component noisy from \"foreign/noisy.js\":\n\
\x20   expose def answer() -> int !{ffi.call}:\n\
\x20       ensure result == 42\n\n\
def main() -> int !{ffi.call}:\n\
\x20   return noisy.answer()\n";
    let javascript = "export function answer() { console.log('x'.repeat(1048576)); return 42; }\n";
    let root = project(
        "noisy-javascript",
        main,
        &[("foreign/noisy.js", javascript)],
    );
    assert_eq!(run(&root).unwrap(), "42");
}

#[test]
fn proc_and_code_output_limits_surface_typed_errors() {
    if !python_present() {
        return;
    }
    let proc_main = "def main() -> None !{proc.run}:\n\
\x20   proc.run(\"python3\", [\"-c\", \"print('x' * 9000000)\"])\n";
    let proc_error = run(&project("proc-output", proc_main, &[])).unwrap_err();
    assert!(proc_error.contains("ProcOutputTooLarge"), "{proc_error}");

    let code_main = "def main() -> None !{code.exec}:\n\
\x20   code.exec(\"python3 -c \\\"print('x' * 9000000)\\\"\")\n";
    let code_error = run(&project("code-output", code_main, &[])).unwrap_err();
    assert!(code_error.contains("CodeOutputTooLarge"), "{code_error}");
}

#[test]
fn malformed_read_json_returns_typed_error_value() {
    let main = "def main() -> any !{fs.read}:\n\
\x20   return fs.read_json(\"bad.json\")\n";
    let result = run(&project("bad-json", main, &[("bad.json", "{bad")])).unwrap();
    assert!(result.contains("JsonError"), "{result}");
    assert!(result.contains("bad.json"), "{result}");
}

/// A `?` whose `Err` cannot fit the declared return type must surface the CAUSE, not the shape.
///
/// `?` hands the `Err` back as the function result, so the declared-return check used to see only
/// a mismatch and report "expected Artifact object, got Result" — naming neither the failure nor
/// the file. The distinction from the test above is deliberate and is the whole point: a returned
/// error value is data the function meant to produce, a propagated one is a failure it could not
/// handle, and only the second may be re-raised.
#[test]
fn propagated_err_surfaces_the_cause_not_the_return_shape() {
    let main = "struct Artifact:\n\
\x20   path: str\n\
\n\
def build() -> Artifact !{fs.read}:\n\
\x20   text = fs.read_text(\"missing.txt\")?\n\
\x20   return Artifact(path=text)\n\
\n\
def main() -> any !{fs.read}:\n\
\x20   return build()\n";
    let error = run(&project("propagated-err", main, &[])).unwrap_err();
    assert!(error.contains("missing.txt"), "must name the file: {error}");
    assert!(
        !error.contains("got Result"),
        "must not report the shape instead of the cause: {error}"
    );
}

#[test]
fn json_namespace_never_turns_parse_or_io_failures_into_none() {
    let decode = "def main() -> any !{}:\n    return json.decode(\"{bad\")\n";
    let error = run(&project("json-decode", decode, &[])).unwrap_err();
    assert!(error.contains("JsonError"), "{error}");

    let read = "def main() -> any !{fs.read}:\n    return json.read(\"missing.json\")\n";
    let error = run(&project("json-read", read, &[])).unwrap_err();
    assert!(error.contains("IoError"), "{error}");
    assert!(error.contains("missing.json"), "{error}");
}

#[test]
fn redirect_option_is_rejected_before_network_access() {
    for (name, count) in [("positive", "1"), ("negative", "-1")] {
        let main = format!(
            "def main() -> any !{{net.connect}}:\n    return net.fetch(\"http://127.0.0.1:9\", {{\"redirects\": {count}}})\n"
        );
        let error = run(&project(&format!("redirect-option-{name}"), &main, &[])).unwrap_err();
        assert!(error.contains("RedirectPolicyError"), "{error}");
    }
}

#[test]
fn default_http_agent_does_not_follow_redirect() {
    let destination = TcpListener::bind("127.0.0.1:0").unwrap();
    destination.set_nonblocking(true).unwrap();
    let destination_url = format!("http://{}", destination.local_addr().unwrap());
    let redirect = TcpListener::bind("127.0.0.1:0").unwrap();
    let redirect_url = format!("http://{}", redirect.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut socket, _) = redirect.accept().unwrap();
        let mut request = [0u8; 1024];
        let _ = socket.read(&mut request);
        write!(
            socket,
            "HTTP/1.1 302 Found\r\nLocation: {destination_url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
    });
    let main =
        format!("def main() -> str !{{net.connect}}:\n    return net.get(\"{redirect_url}\")\n");
    assert_eq!(run(&project("redirect-default", &main, &[])).unwrap(), "");
    server.join().unwrap();
    thread::sleep(Duration::from_millis(50));
    assert!(
        destination.accept().is_err(),
        "redirect destination was contacted"
    );
}
