//! Scripted LSP session over the real `sema-lsp` binary: the server must
//! advertise a standard-legend semanticTokensProvider and answer
//! `textDocument/semanticTokens/full` with correctly relative-encoded UTF-16
//! tokens for declaration names, parameters, effect-row capabilities, suite
//! names, and decorators — and must NOT emit tokens for strings/keywords
//! (those belong to the TextMate grammar's finer scopes).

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

/// Decode the LSP relative quintuples into absolute (line, col, len, type).
fn decode(data: &[Value]) -> Vec<(u32, u32, u32, u32)> {
    let numbers: Vec<u32> = data
        .iter()
        .map(|value| value.as_u64().expect("token integer") as u32)
        .collect();
    assert_eq!(numbers.len() % 5, 0, "token data must be quintuples");
    let mut out = Vec::new();
    let (mut line, mut col) = (0u32, 0u32);
    for chunk in numbers.chunks(5) {
        if chunk[0] > 0 {
            line += chunk[0];
            col = chunk[1];
        } else {
            col += chunk[1];
        }
        out.push((line, col, chunk[2], chunk[3]));
    }
    out
}

const SOURCE: &str = "@cached\ndef add(a: int, b: int) -> int !{fs.read, model.invoke}:\n    return a + b\n\nstruct Point:\n    x: int\n\ntrait Shape:\n    def area(self) -> f64\n\npolicy Gate:\n    allow:\n        net.connect(\"api.internal:443\")\n\ndef greet(name: str) -> str !{}:\n    return f\"hi {name} \\n\"\n";

#[test]
fn semantic_tokens_cover_declarations_without_touching_strings() {
    let (mut child, mut stdin, receiver) = launch();
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let init = response(&receiver, 1);
    let legend = &init["capabilities"]["semanticTokensProvider"]["legend"]["tokenTypes"];
    let types: Vec<&str> = legend
        .as_array()
        .expect("legend advertised")
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    // Standard LSP names only, so stock themes style them.
    for expected in [
        "function",
        "struct",
        "enum",
        "interface",
        "type",
        "parameter",
        "namespace",
        "decorator",
    ] {
        assert!(types.contains(&expected), "legend must contain {expected}");
    }
    assert!(
        init["capabilities"]["semanticTokensProvider"]["full"]
            .as_bool()
            .unwrap_or(false),
        "full-document tokens must be advertised"
    );

    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
            "textDocument": {"uri": "file:///t.sema", "languageId": "sema", "version": 1, "text": SOURCE}
        }}),
    );
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 2, "method": "textDocument/semanticTokens/full", "params": {
            "textDocument": {"uri": "file:///t.sema"}
        }}),
    );
    let result = response(&receiver, 2);
    let tokens = decode(result["data"].as_array().expect("token data"));

    let ty = |name: &str| types.iter().position(|t| *t == name).unwrap() as u32;
    let line_of = |needle: &str| {
        SOURCE
            .lines()
            .position(|line| line.contains(needle))
            .unwrap() as u32
    };

    // Decorator, function name, parameters, effect-row capabilities.
    assert!(tokens.contains(&(0, 1, 6, ty("decorator"))), "@cached");
    let def_line = line_of("def add");
    assert!(tokens.contains(&(def_line, 4, 3, ty("function"))), "add");
    assert!(tokens.contains(&(def_line, 8, 1, ty("parameter"))), "a");
    assert!(tokens.contains(&(def_line, 16, 1, ty("parameter"))), "b");
    let row_col = SOURCE
        .lines()
        .nth(def_line as usize)
        .unwrap()
        .find("fs")
        .unwrap() as u32;
    assert!(
        tokens.contains(&(def_line, row_col, 2, ty("namespace"))),
        "fs capability"
    );

    // Type-like declarations.
    assert!(
        tokens.contains(&(line_of("struct Point"), 7, 5, ty("struct"))),
        "Point"
    );
    assert!(
        tokens.contains(&(line_of("trait Shape"), 6, 5, ty("interface"))),
        "Shape"
    );
    assert!(
        tokens.contains(&(line_of("policy Gate"), 7, 4, ty("type"))),
        "Gate"
    );

    // Strings and keywords stay with the TextMate grammar: no token may
    // start inside the f-string literal on the greet line.
    let greet_return = line_of("return f\"hi");
    let fstring_col = SOURCE
        .lines()
        .nth(greet_return as usize)
        .unwrap()
        .find("f\"")
        .unwrap() as u32;
    assert!(
        tokens
            .iter()
            .all(|(line, col, _, _)| *line != greet_return || *col < fstring_col),
        "no semantic token may override the string's grammar scopes"
    );

    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": Value::Null}),
    );
    response(&receiver, 3);
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "method": "exit", "params": Value::Null}),
    );
    let status = child.wait().expect("lsp exit");
    assert!(status.success());
}
