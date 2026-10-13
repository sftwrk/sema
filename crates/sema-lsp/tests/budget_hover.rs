//! Scripted LSP session over the real `sema-lsp` binary: hovering a key of a
//! `budget` clause shows the budget vocabulary's own hover text (LANGUAGE
//! §5.54 Budgets), completion offers every budget key, and quantity literals
//! (`90s`, §5.55) get a `number` semantic token spanning magnitude and unit.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use sema_core::budget::BudgetKey;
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

fn hover(
    stdin: &mut ChildStdin,
    receiver: &Receiver<Value>,
    id: i64,
    line: u32,
    character: u32,
) -> Value {
    send(
        stdin,
        json!({"jsonrpc": "2.0", "id": id, "method": "textDocument/hover", "params": {
            "textDocument": {"uri": URI},
            "position": {"line": line, "character": character},
        }}),
    );
    response(receiver, id)
}

const URI: &str = "file:///budget.sema";

const SOURCE: &str = "model drafter = model(\"drafter-model\")\n\nagent researcher(topic: str) -> str by drafter:\n    sem \"Research one topic\"\n    budget model_calls=4, tokens=4096, time=90s\n";

/// (line, column) of the first occurrence of `needle` in `SOURCE`.
fn position_of(needle: &str) -> (u32, u32) {
    SOURCE
        .lines()
        .enumerate()
        .find_map(|(line, text)| text.find(needle).map(|col| (line as u32, col as u32)))
        .unwrap_or_else(|| panic!("{needle} not in source"))
}

#[test]
fn budget_keys_hover_complete_and_quantities_are_numbers() {
    let (mut child, mut stdin, receiver) = launch();
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let init = response(&receiver, 1);
    let types: Vec<String> = init["capabilities"]["semanticTokensProvider"]["legend"]["tokenTypes"]
        .as_array()
        .expect("legend advertised")
        .iter()
        .map(|value| value.as_str().unwrap().to_string())
        .collect();
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
            "textDocument": {"uri": URI, "languageId": "sema", "version": 1, "text": SOURCE}
        }}),
    );

    // Hovering inside `tokens` shows BudgetKey::Tokens' hover text, ranged
    // over the key itself.
    let (line, col) = position_of("tokens=");
    let result = hover(&mut stdin, &receiver, 2, line, col + 2);
    assert_eq!(
        result["contents"]["value"].as_str(),
        Some(BudgetKey::Tokens.hover().as_str()),
        "budget key hover: {result}"
    );
    assert_eq!(
        result["range"]["start"],
        json!({"line": line, "character": col})
    );
    assert_eq!(
        result["range"]["end"],
        json!({"line": line, "character": col + "tokens".len() as u32})
    );

    // `time` documents its duration value.
    let (line, col) = position_of("time=");
    let result = hover(&mut stdin, &receiver, 3, line, col);
    let text = result["contents"]["value"].as_str().unwrap_or_default();
    assert_eq!(text, BudgetKey::Time.hover(), "time hover: {result}");
    assert!(text.contains("duration"), "time takes a duration: {text}");

    // Off the keys (on the value) the hover falls back to the declaration.
    let (line, col) = position_of("4096");
    let result = hover(&mut stdin, &receiver, 4, line, col);
    let text = result["contents"]["value"].as_str().unwrap_or_default();
    assert!(
        text.contains("agent researcher"),
        "declaration hover: {result}"
    );

    // Completion offers every budget key with its hover as documentation.
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 5, "method": "textDocument/completion", "params": {
            "textDocument": {"uri": URI},
            "position": {"line": 4, "character": 11},
        }}),
    );
    let items = response(&receiver, 5);
    let items = items.as_array().expect("completion items");
    for key in BudgetKey::ALL {
        let item = items
            .iter()
            .find(|item| item["label"] == key.as_str() && item["detail"] == "budget key")
            .unwrap_or_else(|| panic!("completion must offer budget key {key}"));
        assert_eq!(
            item["documentation"]["value"].as_str(),
            Some(key.hover().as_str())
        );
    }
    assert!(
        items.iter().any(|item| item["label"] == "timeout"),
        "bridge `timeout` directive is a completion keyword"
    );
    assert!(
        !items.iter().any(|item| item["label"] == "timeout_ms"),
        "the retired `timeout_ms` spelling is not offered"
    );

    // `90s` is one `number` semantic token covering magnitude and unit.
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 6, "method": "textDocument/semanticTokens/full", "params": {
            "textDocument": {"uri": URI}
        }}),
    );
    let data: Vec<u32> = response(&receiver, 6)["data"]
        .as_array()
        .expect("token data")
        .iter()
        .map(|value| value.as_u64().unwrap() as u32)
        .collect();
    let number = types
        .iter()
        .position(|ty| ty == "number")
        .expect("number in legend") as u32;
    let (mut line, mut col) = (0u32, 0u32);
    let mut tokens = Vec::new();
    for chunk in data.chunks(5) {
        if chunk[0] > 0 {
            line += chunk[0];
            col = chunk[1];
        } else {
            col += chunk[1];
        }
        tokens.push((line, col, chunk[2], chunk[3]));
    }
    let (quantity_line, quantity_col) = position_of("90s");
    assert!(
        tokens.contains(&(quantity_line, quantity_col, 3, number)),
        "90s must be one number token: {tokens:?}"
    );
    let (plain_line, plain_col) = position_of("4096");
    assert!(
        !tokens
            .iter()
            .any(|(l, c, _, _)| *l == plain_line && *c == plain_col),
        "plain numbers stay with the TextMate grammar"
    );

    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 7, "method": "shutdown", "params": Value::Null}),
    );
    response(&receiver, 7);
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "method": "exit", "params": Value::Null}),
    );
    let status = child.wait().expect("lsp exit");
    assert!(status.success());
}
