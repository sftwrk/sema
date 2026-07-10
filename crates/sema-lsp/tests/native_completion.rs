//! Scripted LSP session over the real `sema-lsp` binary (stdio framing):
//! `math.` completions must come from the native signature registry (release
//! contract §W3) with signature `detail` and one-line `documentation`, and
//! must not fire without an `import math`.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{json, Value};

fn launch() -> (Child, ChildStdin, Receiver<Value>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sema-lsp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sema-lsp");
    let stdin = child.stdin.take().expect("lsp stdin");
    let mut stdout = child.stdout.take().expect("lsp stdout");
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        while let Some(message) = read_message(&mut stdout) {
            if sender.send(message).is_err() {
                break;
            }
        }
    });
    (child, stdin, receiver)
}

/// Parse one `Content-Length: N\r\n\r\n<body>` frame.
fn read_message(reader: &mut impl Read) -> Option<Value> {
    let mut header = Vec::new();
    let mut byte = [0u8; 1];
    while !header.ends_with(b"\r\n\r\n") {
        if header.len() > 4096 {
            return None;
        }
        reader.read_exact(&mut byte).ok()?;
        header.push(byte[0]);
    }
    let length: usize = std::str::from_utf8(&header)
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length:"))
        .and_then(|value| value.trim().parse().ok())?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn send(stdin: &mut ChildStdin, message: Value) {
    let body = message.to_string();
    write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    stdin.flush().unwrap();
}

/// Wait for the response with this request id, skipping notifications.
fn response(receiver: &Receiver<Value>, id: i64) -> Value {
    loop {
        let message = receiver
            .recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|_| panic!("timed out waiting for response {id}"));
        if message["id"].as_i64() == Some(id) {
            return message["result"].clone();
        }
    }
}

fn open_doc(stdin: &mut ChildStdin, uri: &str, text: &str) {
    send(
        stdin,
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": uri, "text": text}},
        }),
    );
}

fn complete(stdin: &mut ChildStdin, id: i64, uri: &str, line: u32, character: u32) {
    send(
        stdin,
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character},
            },
        }),
    );
}

#[test]
fn math_completions_come_from_the_registry() {
    let (mut child, mut stdin, receiver) = launch();
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    response(&receiver, 1);

    // Cursor right after `math.` in a document that imports math.
    let uri = "file:///native-completion/src/main.sema";
    let text = "import math\n\ndef main() -> any !{}:\n    x = math.\n    return x\n";
    open_doc(&mut stdin, uri, text);
    complete(&mut stdin, 2, uri, 3, 13);
    let items = response(&receiver, 2);
    let items = items.as_array().expect("completion items array");

    let math_members = sema_runtime::native_registry::members(
        sema_runtime::native_registry::NativeModule::Math,
    )
    .count();
    assert_eq!(
        items.len(),
        math_members,
        "expected exactly the registry's math rows"
    );

    let sqrt = items
        .iter()
        .find(|item| item["label"] == "sqrt")
        .expect("sqrt item");
    assert_eq!(sqrt["detail"], "math.sqrt(x) -> float | Tensor");
    assert_eq!(sqrt["documentation"], "Square root.");
    assert_eq!(sqrt["kind"], 3, "functions use CompletionItemKind.Function");

    let pi = items
        .iter()
        .find(|item| item["label"] == "pi")
        .expect("pi item");
    assert_eq!(pi["detail"], "math.pi: float");
    assert_eq!(pi["kind"], 21, "constants use CompletionItemKind.Constant");

    let atan2 = items
        .iter()
        .find(|item| item["label"] == "atan2")
        .expect("atan2 item");
    assert_eq!(atan2["detail"], "math.atan2(y, x) -> float | Tensor");

    // Without `import math` the member completion must not fire: the generic
    // keyword/symbol list comes back instead (no registry `sqrt` item).
    let unimported = "def main() -> any !{}:\n    x = math.\n    return x\n";
    let uri2 = "file:///native-completion/src/other.sema";
    open_doc(&mut stdin, uri2, unimported);
    complete(&mut stdin, 3, uri2, 1, 13);
    let fallback = response(&receiver, 3);
    let fallback = fallback.as_array().expect("fallback items array");
    assert!(
        fallback.iter().any(|item| item["label"] == "def"),
        "fallback should be the keyword list"
    );
    assert!(
        !fallback.iter().any(|item| item["label"] == "sqrt"),
        "registry items must not leak without the import"
    );

    // The ambient rational constructors ride the general completion list.
    assert!(
        fallback
            .iter()
            .any(|item| item["label"] == "QQ"
                && item["detail"] == "QQ(value, denominator?) -> rational"),
        "QQ constructor missing from general completions"
    );

    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 9, "method": "shutdown", "params": {}}),
    );
    response(&receiver, 9);
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "method": "exit", "params": {}}),
    );
    let status = child.wait().expect("lsp exit");
    assert!(status.success(), "sema-lsp exited with {status}");
}
