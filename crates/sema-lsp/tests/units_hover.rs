//! Scripted LSP session over the real `sema-lsp` binary: units of measure
//! (LANGUAGE §5.55). Hovering a quantity literal shows its magnitude and the
//! unit table's description, hovering the unit string of `Quantity(…, "u")` /
//! `.to("u")` / `.value_in("u")` describes that unit, hovering a
//! `Quantity[…]` annotation shows its dimension, and every literal form is
//! one `number` semantic token.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use sema_core::units;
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

const URI: &str = "file:///units.sema";

const SOURCE: &str = "def flux(d: Quantity[m^2/s], k: Quantity[M^-1*s^-1]) -> Quantity[J]:
    width = 2.5nm
    area = 2m^2
    rate = 1s^-1
    diffusivity = Quantity(1.0, \"m^2/s\")
    shown = width.to(\"angstrom\")
    raw = width.value_in(\"nm\")
    label = \"nm\"
    conc = 3µM
    return d
";

/// (line, byte column) of the first occurrence of `needle` in `SOURCE`; the
/// server reads hover positions on these ASCII-prefixed lines the same way.
fn position_of(needle: &str) -> (u32, u32) {
    SOURCE
        .lines()
        .enumerate()
        .find_map(|(line, text)| text.find(needle).map(|col| (line as u32, col as u32)))
        .unwrap_or_else(|| panic!("{needle} not in source"))
}

struct Session {
    child: Child,
    stdin: ChildStdin,
    receiver: Receiver<Value>,
    next_id: i64,
}

impl Session {
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        send(
            &mut self.stdin,
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        );
        response(&self.receiver, id)
    }

    /// Hover text at `offset` bytes into the first occurrence of `needle`.
    fn hover(&mut self, needle: &str, offset: u32) -> Value {
        let (line, col) = position_of(needle);
        self.request(
            "textDocument/hover",
            json!({
                "textDocument": {"uri": URI},
                "position": {"line": line, "character": col + offset},
            }),
        )
    }

    fn hover_text(&mut self, needle: &str, offset: u32) -> String {
        let result = self.hover(needle, offset);
        result["contents"]["value"]
            .as_str()
            .unwrap_or_else(|| panic!("hover on {needle}: {result}"))
            .to_string()
    }
}

#[test]
fn unit_hovers_and_quantity_tokens() {
    let (child, mut stdin, receiver) = launch();
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {}}),
    );
    let init = response(&receiver, 0);
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
            "textDocument": {"uri": URI, "languageId": "sema", "version": 1, "text": SOURCE}
        }}),
    );
    let mut session = Session {
        child,
        stdin,
        receiver,
        next_id: 0,
    };

    // Quantity literal: magnitude + the unit table's description, ranged
    // over the whole literal.
    assert_eq!(
        session.hover_text("2.5nm", 1),
        "2.5 nm — nanometre = 1e-9 m (length)"
    );
    let result = session.hover("2.5nm", 0);
    let (line, col) = position_of("2.5nm");
    assert_eq!(
        result["range"]["start"],
        json!({"line": line, "character": col})
    );
    assert_eq!(
        result["range"]["end"],
        json!({"line": line, "character": col + 5})
    );
    assert_eq!(
        session.hover_text("2m^2", 3),
        format!("2 {}", units::describe("m^2").unwrap())
    );
    assert_eq!(
        session.hover_text("1s^-1", 0),
        format!("1 {}", units::describe("s^-1").unwrap())
    );
    assert_eq!(
        session.hover_text("3µM", 0),
        format!("3 {}", units::describe("µM").unwrap())
    );

    // Unit strings of the constructor and the conversion methods.
    assert_eq!(
        session.hover_text("\"m^2/s\"", 2),
        units::describe("m^2/s").unwrap()
    );
    assert_eq!(
        session.hover_text("\"angstrom\"", 1),
        units::describe("angstrom").unwrap()
    );
    assert_eq!(
        session.hover_text("\"nm\")", 1),
        units::describe("nm").unwrap()
    );
    // A plain string that merely spells a unit is not a unit argument.
    let label = session.hover("label = \"nm\"", 9);
    let label = label["contents"]["value"].as_str().unwrap_or_default();
    assert!(!label.contains("nanometre"), "plain string: {label}");

    // `Quantity[…]` annotations show their dimension.
    let diffusivity = session.hover_text("m^2/s]", 2);
    assert_eq!(
        diffusivity,
        format!(
            "`Quantity[m^2/s]` — {}",
            units::describe_dims(units::dims_of("m^2/s").unwrap())
        )
    );
    let rate_constant = session.hover_text("M^-1*s^-1", 0);
    assert_eq!(
        rate_constant,
        format!(
            "`Quantity[M^-1*s^-1]` — {}",
            units::describe_dims(units::dims_of("M^-1*s^-1").unwrap())
        )
    );
    assert_eq!(
        session.hover_text("Quantity[J]", 0),
        format!(
            "`Quantity[J]` — {}",
            units::describe_dims(units::dims_of("J").unwrap())
        )
    );

    // Every literal form is one `number` semantic token spanning magnitude
    // and unit (UTF-16 lengths).
    let number = init["capabilities"]["semanticTokensProvider"]["legend"]["tokenTypes"]
        .as_array()
        .expect("legend advertised")
        .iter()
        .position(|ty| ty == "number")
        .expect("number in legend") as u32;
    let data: Vec<u32> = session.request(
        "textDocument/semanticTokens/full",
        json!({"textDocument": {"uri": URI}}),
    )["data"]
        .as_array()
        .expect("token data")
        .iter()
        .map(|value| value.as_u64().unwrap() as u32)
        .collect();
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
    for literal in ["2.5nm", "2m^2", "1s^-1", "3µM"] {
        let (line, col) = position_of(literal);
        let length = literal.encode_utf16().count() as u32;
        assert!(
            tokens.contains(&(line, col, length, number)),
            "{literal} must be one number token: {tokens:?}"
        );
    }

    session.request("shutdown", Value::Null);
    send(
        &mut session.stdin,
        json!({"jsonrpc": "2.0", "method": "exit", "params": Value::Null}),
    );
    let status = session.child.wait().expect("lsp exit");
    assert!(status.success());
}

fn published_diagnostics(receiver: &Receiver<Value>, uri: &str) -> Value {
    for _ in 0..32 {
        let message = receiver
            .recv_timeout(Duration::from_secs(20))
            .expect("timed out waiting for syntax diagnostics");
        if message["method"] == "textDocument/publishDiagnostics" && message["params"]["uri"] == uri
        {
            return message["params"]["diagnostics"].clone();
        }
    }
    panic!("syntax diagnostics were not published within 32 messages");
}

#[test]
fn mutable_loop_and_amount_literals_clear_diagnostics_after_live_edits() {
    let source = "struct TransportState:\n    coarse: Quantity[mol]\n    fine: Quantity[mol]\n    time: Quantity[s]\n\npub def initial_transport() -> TransportState !{}:\n    return TransportState(coarse=1nmol, fine=0mol, time=0s)\n\npub def count_rows(lines: list[str]) -> int !{}:\n    mut source_row = 0\n    for line in lines:\n        source_row += 1\n    return source_row\n";
    let uri = "file:///current-syntax.sema";
    let (mut child, mut stdin, receiver) = launch();
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}),
    );
    response(&receiver, 0);
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{
            "textDocument":{"uri":uri,"languageId":"sema","version":1,"text":source}
        }}),
    );
    assert_eq!(published_diagnostics(&receiver, uri), json!([]));

    let invalid = source.replace("source_row += 1", "source_row +=");
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{
            "textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":invalid}]
        }}),
    );
    let errors = published_diagnostics(&receiver, uri);
    assert!(errors
        .as_array()
        .unwrap()
        .iter()
        .any(|error| error["severity"] == 1));

    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{
            "textDocument":{"uri":uri,"version":3},"contentChanges":[{"text":source}]
        }}),
    );
    assert_eq!(published_diagnostics(&receiver, uri), json!([]));
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":1,"method":"shutdown","params":null}),
    );
    response(&receiver, 1);
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","method":"exit","params":null}),
    );
    assert!(child.wait().expect("lsp exit").success());
}
