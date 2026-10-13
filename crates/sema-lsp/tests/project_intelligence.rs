//! Consumer regressions: real framed stdio and the shipped index command.
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "sema intelligence #😀 {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("sema.toml"), "").unwrap();
        Self(fs::canonicalize(root).unwrap())
    }
    fn put(&self, path: &str, text: &str) -> String {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        uri(&path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn uri(path: &Path) -> String {
    url::Url::from_file_path(path).unwrap().to_string()
}
fn point(text: &str, needle: &str, n: usize) -> Value {
    let byte = text
        .match_indices(needle)
        .nth(n)
        .unwrap_or_else(|| panic!("missing {needle} occurrence {n}"))
        .0;
    let prefix = &text[..byte];
    json!({"line":prefix.bytes().filter(|b|*b==b'\n').count(),"character":prefix.rsplit('\n').next().unwrap().encode_utf16().count()})
}
struct Client {
    child: Child,
    input: ChildStdin,
    output: mpsc::Receiver<Value>,
    next: u64,
}
impl Client {
    fn new(root: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sema-lsp"))
            .arg("--stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, output) = mpsc::channel();
        std::thread::spawn(move || loop {
            let mut header = Vec::new();
            let mut byte = [0];
            while !header.ends_with(b"\r\n\r\n") {
                if header.len() > 4096 || stdout.read_exact(&mut byte).is_err() {
                    return;
                }
                header.push(byte[0]);
            }
            let Some(length) = std::str::from_utf8(&header).ok().and_then(|s| {
                s.lines()
                    .find_map(|l| l.strip_prefix("Content-Length:"))
                    .and_then(|s| s.trim().parse::<usize>().ok())
            }) else {
                return;
            };
            let mut body = vec![0; length];
            if stdout.read_exact(&mut body).is_err() {
                return;
            }
            let Ok(message) = serde_json::from_slice(&body) else {
                return;
            };
            if tx.send(message).is_err() {
                return;
            }
        });
        let mut c = Self {
            child,
            input,
            output,
            next: 0,
        };
        let result = c.request(
            "initialize",
            json!({"workspaceFolders":[{"uri":uri(root),"name":"fixture"}]}),
        );
        assert_eq!(result["capabilities"]["definitionProvider"], true);
        assert_eq!(result["capabilities"]["positionEncoding"], "utf-16");
        c
    }
    fn send(&mut self, message: Value) {
        let body = message.to_string();
        write!(self.input, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.input.flush().unwrap();
    }
    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}));
    }
    fn raw(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            let message = self
                .output
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("bounded LSP response");
            if message["id"] == id {
                return message;
            }
        }
    }
    fn request(&mut self, method: &str, params: Value) -> Value {
        let response = self.raw(method, params);
        assert!(response.get("error").is_none(), "{method}: {response}");
        response["result"].clone()
    }
    fn query(&mut self, method: &str, uri: &str, text: &str, needle: &str, n: usize) -> Value {
        self.request(method,json!({"textDocument":{"uri":uri},"position":point(text,needle,n),"context":{"includeDeclaration":true}}))
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        self.notify("exit", Value::Null);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn assert_location(value: &Value, uri: &str, text: &str, needle: &str, n: usize) {
    assert!(
        value
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["uri"] == uri && l["range"]["start"] == point(text, needle, n)),
        "expected {uri} {needle}: {value}"
    );
}

#[test]
fn cross_module_closed_file_navigation_and_scopes() {
    let f = Fixture::new();
    let lib="pub def helper(value: int) -> int !{}:\n    return value\n\npub struct Box:\n    value: int\n";
    let lib_uri = f.put("src/nested/library.sema", lib);
    f.put(
        "src/exported.sema",
        "pub from nested.library import helper as renamed\npub import nested.library as space\n",
    );
    let duplicate="def helper(value: int) -> int !{}:\n    return value + 1\ndef other() -> int !{}:\n    return helper(2)\n";
    let duplicate_uri = f.put("src/duplicate.sema", duplicate);
    let main="from exported import renamed as chosen, space\nfrom nested.library import Box\n\ndef caller(value: int) -> int !{}:\n    local = chosen(value)\n    return space.helper(local)\n\ndef shadow(helper: int) -> int !{}:\n    return helper\n\ndef typed(box: Box) -> int !{}:\n    return box.value\n\ndef unicode() -> any !{}:\n    return (\"😀\", chosen(1))\n";
    let main_uri = f.put("src/main.sema", main);
    let mut c = Client::new(&f.0);
    assert_location(
        &c.query("textDocument/definition", &main_uri, main, "chosen", 1),
        &lib_uri,
        lib,
        "helper",
        0,
    );
    assert_location(
        &c.query(
            "textDocument/definition",
            &main_uri,
            main,
            "helper(local)",
            0,
        ),
        &lib_uri,
        lib,
        "helper",
        0,
    );
    assert_location(
        &c.query(
            "textDocument/definition",
            &duplicate_uri,
            duplicate,
            "helper(2)",
            0,
        ),
        &duplicate_uri,
        duplicate,
        "helper",
        0,
    );
    assert_location(
        &c.query("textDocument/definition", &main_uri, main, "helper\n", 0),
        &main_uri,
        main,
        "helper: int",
        0,
    );
    assert_location(
        &c.query("textDocument/definition", &main_uri, main, "chosen(1)", 0),
        &lib_uri,
        lib,
        "helper",
        0,
    );
    let refs = c.query("textDocument/references", &lib_uri, lib, "helper", 0);
    assert!(refs
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["uri"] == main_uri));
    assert!(!refs
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["uri"] == duplicate_uri));
    assert_location(
        &c.query(
            "textDocument/typeDefinition",
            &main_uri,
            main,
            "box.value",
            0,
        ),
        &lib_uri,
        lib,
        "Box",
        0,
    );
    assert_location(
        &c.query("textDocument/definition", &main_uri, main, "value\n", 0),
        &lib_uri,
        lib,
        "value: int",
        1,
    );
    let signature = c.query("textDocument/signatureHelp", &main_uri, main, "value)\n", 0);
    assert!(signature["signatures"][0]["label"]
        .as_str()
        .unwrap()
        .contains("helper(value: int)"));
    let hierarchy = c.query(
        "textDocument/prepareCallHierarchy",
        &lib_uri,
        lib,
        "helper",
        0,
    );
    let incoming = c.request("callHierarchy/incomingCalls", json!({"item":hierarchy[0]}));
    assert!(incoming
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["from"]["name"] == "caller"));
    let hover = c.query("textDocument/hover", &main_uri, main, "chosen", 1);
    assert!(hover["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("Inferred effects"));
    let symbols = c.request("workspace/symbol", json!({"query":"helper"}));
    assert!(symbols
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["location"]["uri"] == duplicate_uri));
    assert_eq!(
        c.raw("sema/notImplemented", json!({}))["error"]["code"],
        -32601
    );
}

#[test]
fn overlays_lifecycle_rename_and_invalid_source_drop_edges() {
    let f = Fixture::new();
    let library = "pub def target() -> int !{}:\n    return 1\n";
    let library_uri = f.put("src/library.sema", library);
    let main="from library import target\ndef caller(input: int) -> int !{}:\n    local = input\n    return target() + local\n";
    let main_uri = f.put("src/main.sema", main);
    let mut c = Client::new(&f.0);
    c.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":main_uri,"text":main,"version":7}}),
    );
    let rename=c.request("textDocument/rename",json!({"textDocument":{"uri":main_uri},"position":point(main,"local",0),"newName":"renamed_local"}));
    assert_eq!(rename["documentChanges"][0]["textDocument"]["version"], 7);
    assert_eq!(
        rename["documentChanges"][0]["edits"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(c.raw("textDocument/rename",json!({"textDocument":{"uri":main_uri},"position":point(main,"local",0),"newName":"input"})).get("error").is_some());
    c.notify("textDocument/didChange",json!({"textDocument":{"uri":main_uri,"version":8},"contentChanges":[{"text":"def broken(:\n"}]}));
    let graph = c.request(
        "sema/projectGraph",
        json!({"textDocument":{"uri":main_uri}}),
    );
    assert_eq!(graph["complete"], false);
    assert!(!graph["edges"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["uri"] == main_uri && e["kind"] == "calls"));
    assert!(graph["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["uri"] == main_uri && d["message"].as_str().unwrap().contains("parse")));
    c.notify(
        "textDocument/didClose",
        json!({"textDocument":{"uri":main_uri}}),
    );
    assert_location(
        &c.query("textDocument/definition", &main_uri, main, "target()", 0),
        &library_uri,
        library,
        "target",
        0,
    );
    fs::remove_file(f.0.join("src/library.sema")).unwrap();
    c.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes":[{"uri":library_uri,"type":3}]}),
    );
    assert!(c
        .query("textDocument/definition", &main_uri, main, "target()", 0)
        .as_array()
        .unwrap()
        .is_empty());
    f.put("src/library.sema", library);
    c.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes":[{"uri":library_uri,"type":1}]}),
    );
    assert_location(
        &c.query("textDocument/definition", &main_uri, main, "target()", 0),
        &library_uri,
        library,
        "target",
        0,
    );
    let future_uri = uri(&f.0.join("src/future.sema"));
    c.notify("textDocument/didOpen",json!({"textDocument":{"uri":future_uri,"version":1,"text":"def unsaved() -> int !{}:\n    return 3\n"}}));
    assert!(c
        .request("workspace/symbol", json!({"query":"unsaved"}))
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["location"]["uri"] == future_uri));
    c.notify(
        "textDocument/didClose",
        json!({"textDocument":{"uri":future_uri}}),
    );
    assert!(c
        .request("workspace/symbol", json!({"query":"unsaved"}))
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn cli_packages_resources_effects_and_no_execution() {
    let f = Fixture::new();
    f.put(
        ".sema/packages/pkg/src/deep/tools.sema",
        "pub def installed(x: int) -> int !{}:\n    return x\n",
    );
    let unused = f.put(
        ".sema/packages/pkg/src/unused.sema",
        "this deliberately does not parse (((\n",
    );
    let source=concat!(
        "from pkg.tools import installed\nfrom std.units import k_B\n",
        "config Settings:\n    source json \"missing-settings.json\"\n",
        "@provides(\"fs.read\")\ndef source_provider(path: str) -> str !{fs.write}:\n    fs.write(\"MUST-NOT-PROVIDER\", path)\n    return \"provider\"\n",
        "def effectful() -> str:\n    return fs.read(\"later.txt\")\n",
        "def unknown(callback) -> any:\n    return callback()\n",
        "def use() -> int !{}:\n    return installed(1)\n",
        "fs.read(\"provider-input\")\nfs.write(\"MUST-NOT-EXIST\", \"executed\")\nproc.run(\"touch MUST-NOT-PROC\")\n",
    );
    let main_uri = f.put("src/main.sema", source);
    let output = Command::new(env!("CARGO_BIN_EXE_sema-lsp"))
        .arg("index")
        .arg(&f.0)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(1),
        "required-resource errors must fail the CLI gate while retaining JSON"
    );
    let graph: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(graph["schema"], "sema.project-graph/v1");
    assert_eq!(
        graph["complete"], true,
        "compiler errors do not imply missing index coverage"
    );
    assert!(graph["modules"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["name"] == "pkg.deep.tools" && m["indexed"] == true));
    assert!(graph["modules"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["uri"] == unused && m["indexed"] == false));
    let package_resource = graph["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["kind"] == "module-source" && r["message"].as_str().unwrap().contains("pkg.tools")
        })
        .unwrap();
    assert_eq!(
        package_resource["path"],
        ".sema/packages/pkg/src/deep/tools.sema"
    );
    let virtual_resource = graph["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["kind"] == "module-source" && r["message"].as_str().unwrap().contains("std.units")
        })
        .unwrap();
    assert!(
        virtual_resource.get("path").is_none(),
        "logical imports are not filesystem paths"
    );
    assert!(!graph["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["message"].as_str().unwrap().contains("pkg.tools")));
    let effectful = graph["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "effectful")
        .unwrap();
    assert_eq!(effectful["effectStatus"], "known");
    assert!(effectful["inferredEffects"]
        .as_array()
        .unwrap()
        .contains(&json!("fs.read")));
    let unknown = graph["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "unknown" && s["uri"] == main_uri)
        .unwrap();
    assert_eq!(unknown["effectStatus"], "unknown");
    assert!(graph["resources"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["path"] == "missing-settings.json"
            && r["required"] == true
            && r["status"] == "missing"));
    assert!(graph["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["severity"] == 2 && d["message"].as_str().unwrap().contains("later.txt")));
    assert!(!f.0.join("MUST-NOT-EXIST").exists());
    assert!(!f.0.join("MUST-NOT-PROC").exists());
    assert!(!f.0.join(".sema/runs").exists());
    assert!(!f.0.join("MUST-NOT-PROVIDER").exists());
    let checks = sema_runtime::check::check_project(&f.0).unwrap();
    assert!(
        !checks.iter().any(|d| d.message.contains("pkg.tools")),
        "installed imports disagree: {:?}",
        checks.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    assert!(!f.0.join("MUST-NOT-EXIST").exists());
    let mut c = Client::new(&f.0);
    let definition = c.query("textDocument/definition", &main_uri, source, "k_B", 0);
    let std_uri = definition[0]["uri"].as_str().expect("stdlib definition");
    assert!(std_uri.starts_with("sema:stdlib/"));
    let embedded = c.request("sema/source", json!({"uri":std_uri}));
    assert!(embedded["text"].as_str().unwrap().contains("k_B"));
    let installed = c.query(
        "textDocument/definition",
        &main_uri,
        source,
        "installed(1)",
        0,
    );
    assert!(installed[0]["uri"]
        .as_str()
        .unwrap()
        .contains("deep/tools.sema"));
    assert!(!f.0.join("MUST-NOT-EXIST").exists());
    assert!(!f.0.join("MUST-NOT-PROVIDER").exists());
}

#[test]
fn types_implementations_math_fstrings_and_nested_projects() {
    let f = Fixture::new();
    let source="trait Count:\n    def count(self) -> int\nstruct Item:\n    value: int\nimpl Count for Item:\n    def count(self) -> int !{}:\n        return self.value\ndef caller(item: Item) -> int !{}:\n    return item.count()\nequation sum(x: int) -> int:\n    local := x + 1\n    return local\ndef interpolation(value: int) -> str !{}:\n    return f\"prefix \\n {value}\"\n";
    let main_uri = f.put("src/main.sema", source);
    f.put("nested/sema.toml", "");
    let nested_uri = f.put(
        "nested/src/main.sema",
        "def caller() -> int !{}:\n    return 42\n",
    );
    let mut c = Client::new(&f.0);
    let implementations = c.query("textDocument/implementation", &main_uri, source, "Count", 0);
    assert_location(&implementations, &main_uri, source, "Item:", 1);
    assert_location(
        &c.query("textDocument/definition", &main_uri, source, "count()", 0),
        &main_uri,
        source,
        "count(self)",
        1,
    );
    assert_location(
        &c.query("textDocument/definition", &main_uri, source, "local\n", 0),
        &main_uri,
        source,
        "local :=",
        0,
    );
    let graph = c.request("sema/projectGraph", json!({}));
    assert!(graph["projects"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["uri"] == uri(&f.0.join("nested"))));
    assert_location(
        &c.query("textDocument/definition", &main_uri, source, "value}", 0),
        &main_uri,
        source,
        "value: int",
        1,
    );
    assert!(!graph["unresolved"]
        .as_array()
        .unwrap()
        .iter()
        .any(|u| u["name"] == "<interpolation>"));
    let refs = c.query("textDocument/references", &main_uri, source, "caller", 0);
    assert!(!refs
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["uri"] == nested_uri));
    let rename=c.request("textDocument/rename",json!({"textDocument":{"uri":main_uri},"position":point(source,"value: int",1),"newName":"interpolated_value"}));
    assert!(rename["documentChanges"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|d| d["edits"].as_array().unwrap())
        .any(|edit| edit["range"]["start"] == point(source, "value}", 0)));
}

#[test]
fn interpolation_references_and_rename_edit_only_real_expressions() {
    let f = Fixture::new();
    let source = concat!(
        "def render(value: int) -> str !{}:\n",
        "    plain = \"{value}\"\n",
        "    escaped = f\"\\{value\\} {{value}}\"\n",
        "    a = f\"😀\\n\\u03bb {value}\"\n",
        "    b = rf\"\\n{value}\"\n",
        "    c = f\"{f'{value}'}\"\n",
        "    return f\"{\\u0076alue}\"\n",
    );
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    for needle in ["value}\"", "value}'", "\\u0076alue"] {
        let occurrence = if needle == "value}\"" { 1 } else { 0 };
        assert_location(
            &c.query(
                "textDocument/definition",
                &main_uri,
                source,
                needle,
                occurrence,
            ),
            &main_uri,
            source,
            "value: int",
            0,
        );
    }
    let refs = c.query(
        "textDocument/references",
        &main_uri,
        source,
        "value: int",
        0,
    );
    let plain = point(source, "value}", 0);
    let escaped = point(source, "value\\}", 0);
    assert!(!refs
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["range"]["start"] == plain || r["range"]["start"] == escaped));
    let edit=c.request("textDocument/rename",json!({"textDocument":{"uri":main_uri},"position":point(source,"value: int",0),"newName":"rendered_value"}));
    let edits = edit["documentChanges"][0]["edits"].as_array().unwrap();
    for needle in ["value: int", "\\u0076alue", "value}'"] {
        assert!(
            edits
                .iter()
                .any(|e| e["range"]["start"] == point(source, needle, 0)),
            "missing edit {needle}: {edit}"
        );
    }
    assert!(!edits
        .iter()
        .any(|e| e["range"]["start"] == plain || e["range"]["start"] == escaped));
}

#[test]
fn augmented_assignment_retains_exact_binding_identity() {
    let f = Fixture::new();
    let source =
        "def accumulate() -> int !{}:\n    mut total = 0\n    total += 2\n    return total\n";
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    assert_location(
        &c.query("textDocument/definition", &main_uri, source, "total +=", 0),
        &main_uri,
        source,
        "total =",
        0,
    );
    let refs = c.query("textDocument/references", &main_uri, source, "total =", 0);
    assert!(refs
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["range"]["start"] == point(source, "total +=", 0)));
    let graph = c.request("sema/projectGraph", json!({}));
    assert!(!graph["limitations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s.as_str().unwrap().contains("Unmapped declaration")));
}

#[test]
fn regex_with_and_lambda_frames_follow_runtime_bindings() {
    let f = Fixture::new();
    let source = concat!(
        "def helper(x: int) -> int !{}:\n    return x\n",
        "def capture(value: str) -> str !{}:\n",
        "    match value:\n        case re\"^(?P<value>.*)$\":\n            return value\n",
        "def frames() -> any !{}:\n",
        "    with resource:\n        hidden = 1\n",
        "    closure = (x: int) => helper(x)\n",
        "    return hidden\n",
    );
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    assert_location(
        &c.query("textDocument/definition", &main_uri, source, "value\n", 0),
        &main_uri,
        source,
        "value>.*",
        0,
    );
    assert!(c
        .query("textDocument/definition", &main_uri, source, "hidden\n", 0)
        .as_array()
        .unwrap()
        .is_empty());
    let hierarchy = c.query(
        "textDocument/prepareCallHierarchy",
        &main_uri,
        source,
        "helper",
        0,
    );
    let incoming = c.request("callHierarchy/incomingCalls", json!({"item":hierarchy[0]}));
    assert!(incoming
        .as_array()
        .unwrap()
        .iter()
        .any(|call| call["from"]["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("<lambda:"))));
    assert!(!incoming
        .as_array()
        .unwrap()
        .iter()
        .any(|call| call["from"]["name"] == "frames"));
}

#[test]
fn oversized_open_buffer_set_fails_visibly_instead_of_serving_stale_edges() {
    let f = Fixture::new();
    f.put("src/main.sema", "def main() -> int !{}:\n    return 1\n");
    let mut c = Client::new(&f.0);
    let text = "#".to_owned() + &"x".repeat(5 * 1024 * 1024 - 2) + "\n";
    for name in ["first", "second"] {
        c.notify("textDocument/didOpen",json!({"textDocument":{"uri":uri(&f.0.join(format!("src/{name}.sema"))),"text":text,"version":1}}));
    }
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        let message = c
            .output
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("visible resource-limit failure");
        if message["method"] == "window/logMessage" {
            assert_eq!(message["params"]["type"], 1);
            assert!(message["params"]["message"]
                .as_str()
                .unwrap()
                .contains("bounded source catalog"));
            break;
        }
    }
}

#[test]
fn member_cursor_cannot_rename_its_receiver() {
    let f = Fixture::new();
    let source =
        "struct Item:\n    value: int\ndef read(item: Item) -> int !{}:\n    return item.value\n";
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    let params = json!({"textDocument":{"uri":main_uri},"position":point(source,"value\n",0),"newName":"renamed"});
    assert!(c
        .raw("textDocument/prepareRename", params.clone())
        .get("error")
        .is_some());
    assert!(c.raw("textDocument/rename", params).get("error").is_some());
}

#[test]
fn rename_cannot_capture_ambient_namespace_uses() {
    let f = Fixture::new();
    let source="def read() -> int !{fs.read}:\n    local = 1\n    text = fs.read(\"input\")\n    return local\n";
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    assert!(c.raw("textDocument/rename",json!({"textDocument":{"uri":main_uri},"position":point(source,"local =",0),"newName":"fs"})).get("error").is_some());
}

#[test]
fn decorator_names_are_references_and_rename_sites() {
    let f = Fixture::new();
    let source="def Guard(fn, args) -> any !{}:\n    return fn(args)\n@Guard\ndef wrapped() -> int !{}:\n    return 1\n";
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    let refs = c.query("textDocument/references", &main_uri, source, "Guard", 0);
    assert!(refs
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["range"]["start"] == point(source, "Guard\ndef", 0)));
    let edits=c.request("textDocument/rename",json!({"textDocument":{"uri":main_uri},"position":point(source,"Guard",0),"newName":"RenamedGuard"}));
    assert!(edits["documentChanges"][0]["edits"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["range"]["start"] == point(source, "Guard\ndef", 0)));
}

#[test]
fn parameter_rename_includes_only_proven_callee_keyword_labels() {
    let f = Fixture::new();
    let source="def helper(value: int) -> int !{}:\n    return value\ndef other(value: int) -> int !{}:\n    return value\ndef caller() -> int !{}:\n    return helper(value=1) + other(value=2)\n";
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    assert_location(
        &c.query("textDocument/definition", &main_uri, source, "value=1", 0),
        &main_uri,
        source,
        "value: int",
        0,
    );
    let edits=c.request("textDocument/rename",json!({"textDocument":{"uri":main_uri},"position":point(source,"value: int",0),"newName":"renamed_parameter_for_test"}));
    let changes = edits["documentChanges"][0]["edits"].as_array().unwrap();
    assert!(changes
        .iter()
        .any(|e| e["range"]["start"] == point(source, "value=1", 0)));
    assert!(!changes
        .iter()
        .any(|e| e["range"]["start"] == point(source, "value=2", 0)));
    let mut applied = source.to_owned();
    let mut replacements = Vec::new();
    for edit in changes {
        let location = &edit["range"];
        let byte = |p: &Value| {
            source
                .split_inclusive('\n')
                .take(p["line"].as_u64().unwrap() as usize)
                .map(str::len)
                .sum::<usize>()
                + p["character"].as_u64().unwrap() as usize
        };
        replacements.push((byte(&location["start"]), byte(&location["end"])));
    }
    replacements.sort_by(|a, b| b.0.cmp(&a.0));
    for (start, end) in replacements {
        applied.replace_range(start..end, "renamed_parameter_for_test");
    }
    f.put("src/main.sema", &applied);
    let diagnostics = sema_runtime::check::check_project(&f.0).unwrap();
    assert!(
        !diagnostics
            .iter()
            .any(|d| d.severity == sema_runtime::check::Severity::Error),
        "{:?}",
        diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

#[test]
fn dynamic_calls_never_become_exact_hierarchy_callees() {
    let f = Fixture::new();
    let source = "def invoke(callback) -> any:\n    return callback()\n";
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    let items = c.query(
        "textDocument/prepareCallHierarchy",
        &main_uri,
        source,
        "invoke",
        0,
    );
    let calls = c.request("callHierarchy/outgoingCalls", json!({"item":items[0]}));
    assert!(
        calls.as_array().unwrap().is_empty(),
        "dynamic callback acquired an invented callee: {calls}"
    );
}

#[test]
fn multiply_assigned_receivers_have_no_last_assignment_type_guess() {
    let f = Fixture::new();
    let source="struct A:\n    def method(self) -> int !{}:\n        return 1\nstruct B:\n    def method(self) -> int !{}:\n        return 2\ndef invoke() -> int !{}:\n    mut item = A()\n    before = item.method()\n    item = B()\n    return item.method()\n";
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    assert!(c
        .query("textDocument/definition", &main_uri, source, "method()", 0)
        .as_array()
        .unwrap()
        .is_empty());
    assert!(c
        .query("textDocument/definition", &main_uri, source, "method()", 1)
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn injected_component_members_have_real_definition_reference_and_call_edges() {
    let f = Fixture::new();
    let component = r#"pub config Settings:
    prefix: str = "ledger"
pub component LedgerRuntime:
    inject:
        cfg: Settings
    def statement(self, suffix: str) -> str !{}:
        return cfg.prefix + suffix
    def implicit(suffix: str = self.cfg.prefix) -> str !{}:
        return self.statement(suffix)
"#;
    let component_uri = f.put("src/component.sema", component);
    let main = r#"from component import LedgerRuntime
def main() -> str !{}:
    runtime = inject LedgerRuntime
    first = runtime.statement("one")
    second = runtime.implicit()
    return first + second + runtime.cfg.prefix
"#;
    let main_uri = f.put("src/main.sema", main);
    let mut c = Client::new(&f.0);
    assert_location(
        &c.query(
            "textDocument/definition",
            &main_uri,
            main,
            "statement(\"one\")",
            0,
        ),
        &component_uri,
        component,
        "statement(self",
        0,
    );
    assert_location(
        &c.query("textDocument/definition", &main_uri, main, "implicit()", 0),
        &component_uri,
        component,
        "implicit(suffix",
        0,
    );
    assert_location(
        &c.query("textDocument/definition", &main_uri, main, "cfg.prefix", 0),
        &component_uri,
        component,
        "cfg: Settings",
        0,
    );
    assert_location(
        &c.query(
            "textDocument/definition",
            &component_uri,
            component,
            "cfg.prefix",
            1,
        ),
        &component_uri,
        component,
        "cfg: Settings",
        0,
    );
    assert_location(
        &c.query(
            "textDocument/definition",
            &component_uri,
            component,
            "statement(suffix)",
            0,
        ),
        &component_uri,
        component,
        "statement(self",
        0,
    );
    assert_location(
        &c.query(
            "textDocument/typeDefinition",
            &main_uri,
            main,
            "runtime.statement",
            0,
        ),
        &component_uri,
        component,
        "LedgerRuntime:",
        0,
    );
    let refs = c.query(
        "textDocument/references",
        &component_uri,
        component,
        "statement(self",
        0,
    );
    assert_location(&refs, &main_uri, main, "statement(\"one\")", 0);
    assert_location(&refs, &component_uri, component, "statement(suffix)", 0);
    let fields = c.query(
        "textDocument/references",
        &component_uri,
        component,
        "cfg: Settings",
        0,
    );
    assert_location(&fields, &main_uri, main, "cfg.prefix", 0);
    assert_location(&fields, &component_uri, component, "cfg.prefix", 0);
    assert_location(&fields, &component_uri, component, "cfg.prefix", 1);
    let signature = c.query("textDocument/signatureHelp", &main_uri, main, "\"one\"", 0);
    assert_eq!(
        signature["signatures"][0]["parameters"],
        json!([{"label":"suffix"}])
    );
    let items = c.query(
        "textDocument/prepareCallHierarchy",
        &main_uri,
        main,
        "main()",
        0,
    );
    let outgoing = c.request("callHierarchy/outgoingCalls", json!({"item":items[0]}));
    let mut methods: Vec<_> = outgoing
        .as_array()
        .unwrap()
        .iter()
        .filter(|call| call["to"]["uri"] == component_uri)
        .map(|call| call["to"]["name"].as_str().unwrap())
        .collect();
    methods.sort();
    assert_eq!(methods, ["implicit", "statement"]);
    let implicit = c.query(
        "textDocument/prepareCallHierarchy",
        &component_uri,
        component,
        "implicit(suffix",
        0,
    );
    let outgoing = c.request("callHierarchy/outgoingCalls", json!({"item":implicit[0]}));
    assert_eq!(outgoing.as_array().unwrap().len(), 1);
    assert_eq!(outgoing[0]["to"]["name"], "statement");
    let receiver = c.query(
        "textDocument/definition",
        &component_uri,
        component,
        "self.cfg",
        0,
    );
    assert!(
        receiver.as_array().unwrap().is_empty(),
        "implicit self has no invented declaration span"
    );
}

#[test]
fn injected_receiver_shadowing_and_ambiguity_never_guess_component_edges() {
    let f = Fixture::new();
    let source = r#"component LedgerRuntime:
    def statement() -> int !{}:
        return 1
    def shadow() -> int !{}:
        def nested(self: Other) -> int !{}:
            return self.statement()
        return nested(inject Other)
    def rebound() -> int !{}:
        mut self = inject Other
        return self.statement()
component Other:
    def statement() -> int !{}:
        return 2
def ambiguous() -> int !{}:
    mut runtime = inject LedgerRuntime
    before = runtime.statement()
    runtime = inject Other
    after = runtime.statement()
    runtime = inject LedgerRuntime
    return runtime.statement()
def erased() -> int !{}:
    mut runtime = inject LedgerRuntime
    runtime = 1
    return runtime.statement()
def shadow(runtime) -> int !{}:
    return runtime.statement()
def exact() -> int !{}:
    runtime = inject LedgerRuntime
    return runtime.statement()
"#;
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    // Both nested parameters and local assignments shadow implicit self.
    assert_location(
        &c.query(
            "textDocument/definition",
            &main_uri,
            source,
            "statement()",
            1,
        ),
        &main_uri,
        source,
        "statement()",
        3,
    );
    assert_location(
        &c.query(
            "textDocument/definition",
            &main_uri,
            source,
            "statement()",
            2,
        ),
        &main_uri,
        source,
        "statement()",
        3,
    );
    for occurrence in 4..9 {
        assert!(c
            .query(
                "textDocument/definition",
                &main_uri,
                source,
                "statement()",
                occurrence
            )
            .as_array()
            .unwrap()
            .is_empty());
    }
    assert_location(
        &c.query(
            "textDocument/definition",
            &main_uri,
            source,
            "statement()",
            9,
        ),
        &main_uri,
        source,
        "statement()",
        0,
    );
    let refs = c.query(
        "textDocument/references",
        &main_uri,
        source,
        "statement()",
        0,
    );
    assert_location(&refs, &main_uri, source, "statement()", 9);
    for occurrence in 1..9 {
        assert!(!refs
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["range"]["start"] == point(source, "statement()", occurrence)));
    }
}

#[test]
fn new_project_recovers_empty_workspace_discovery_failure() {
    let f = Fixture::new();
    fs::remove_file(f.0.join("sema.toml")).unwrap();
    let mut c = Client::new(&f.0);
    let manifest = f.put("child/sema.toml", "");
    f.put(
        "child/src/main.sema",
        "def child() -> int !{}:\n    return 1\n",
    );
    c.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes":[{"uri":manifest,"type":1}]}),
    );
    let graph = c.request(
        "sema/projectGraph",
        json!({"rootUri":uri(&f.0),"refresh":true}),
    );
    assert_eq!(
        graph["complete"], true,
        "recovered workspace retained an obsolete failure: {}",
        graph["diagnostics"]
    );
}

#[test]
fn explicit_graph_refresh_reads_closed_file_changes() {
    let f = Fixture::new();
    f.put(
        "src/main.sema",
        "def original() -> int !{}:\n    return 1\n",
    );
    let mut c = Client::new(&f.0);
    c.request("sema/projectGraph", json!({"rootUri":uri(&f.0)}));
    f.put(
        "src/main.sema",
        "def replacement() -> int !{}:\n    return 2\n",
    );
    let graph = c.request(
        "sema/projectGraph",
        json!({"rootUri":uri(&f.0),"refresh":true}),
    );
    assert!(graph["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["name"] == "replacement"));
    assert!(!graph["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["name"] == "original"));
}

#[test]
fn optional_protocol_fields_are_omitted_and_symbol_selections_are_exact() {
    let f = Fixture::new();
    let source="def helper(value: int) -> int !{}:\n    return value\ndef caller() -> int !{}:\n    return helper(1)\n";
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    let signature = c.query("textDocument/signatureHelp", &main_uri, source, "1)", 0);
    assert!(signature["signatures"][0].get("documentation").is_none());
    let symbols = c.request(
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":main_uri}}),
    );
    assert!(symbols.as_array().unwrap().iter().any(
        |s| s["name"] == "helper" && s["selectionRange"]["start"] == point(source, "helper", 0)
    ));
}

#[test]
fn virtual_sources_retain_requesting_project_context() {
    let f = Fixture::new();
    let source = "from std.units import k_B\ndef constant() -> any !{}:\n    return k_B\n";
    f.put("a/sema.toml", "");
    let a = f.put("a/src/main.sema", source);
    f.put("b/sema.toml", "");
    let b = f.put("b/src/main.sema", source);
    let mut c = Client::new(&f.0);
    let a_definition = c.query("textDocument/definition", &a, source, "k_B", 1);
    let b_definition = c.query("textDocument/definition", &b, source, "k_B", 1);
    let a_uri = a_definition[0]["uri"].as_str().unwrap();
    let b_uri = b_definition[0]["uri"].as_str().unwrap();
    assert_ne!(
        a_uri, b_uri,
        "shared virtual URI silently loses its requesting project"
    );
    let references=c.request("textDocument/references",json!({"textDocument":{"uri":b_uri},"position":b_definition[0]["range"]["start"],"context":{"includeDeclaration":false}}));
    assert!(references.as_array().unwrap().iter().any(|r| r["uri"] == b));
    assert!(!references.as_array().unwrap().iter().any(|r| r["uri"] == a));
    assert!(c.request("sema/source", json!({"uri":b_uri}))["text"]
        .as_str()
        .unwrap()
        .contains("k_B"));
}

#[test]
fn lint_uses_canonical_bindings_enforces_only_warnings_and_fixes_current_source() {
    let f = Fixture::new();
    f.put(
        "sema.toml",
        "[lint]\nenforce = true\nselect = [\"FMT001\", \"UNU001\", \"UNU002\"]\n",
    );
    f.put(
        "src/library.sema",
        "pub def imported() -> int !{}:\n    return 1\n",
    );
    let source="from library import imported\ndef main(unused: int) -> int !{}:\n    local = 1   \n    text = \"kept  \"\n    return 0\nfs.write(\"MUST-NOT-LINT-EXECUTE\", \"bad\")\n";
    let main_uri = f.put("src/main.sema", source);
    let graph = sema_lsp::index_project(&f.0).unwrap();
    assert!(graph["lintDiagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["code"] == "UNU001" && d["message"].as_str().unwrap().contains("imported")));
    assert!(graph["lintDiagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["code"] == "UNU002" && d["message"].as_str().unwrap().contains("unused")));
    assert!(sema_runtime::check::check_project(&f.0)
        .unwrap()
        .iter()
        .any(
            |d| d.severity == sema_runtime::check::Severity::Error && d.message.contains("FMT001")
        ));
    let before = sema_lsp::lint_project(&f.0, false, None, None, false).unwrap();
    assert_eq!(before["valid"], false);
    let after = sema_lsp::lint_project(&f.0, true, None, None, false).unwrap();
    assert_eq!(after["valid"], true, "{after}");
    assert!(after["fixedFiles"]
        .as_array()
        .unwrap()
        .contains(&json!(main_uri)));
    let text = fs::read_to_string(f.0.join("src/main.sema")).unwrap();
    assert!(text.contains("local = 1\n"));
    assert!(text.contains("\"kept  \""));
    assert!(!after["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["code"] == "FMT001"));
    assert!(after["notEvaluatedRules"]
        .as_array()
        .unwrap()
        .contains(&json!("RUN001")));
    assert!(!f.0.join("MUST-NOT-LINT-EXECUTE").exists());
    f.put(
        "sema.toml",
        "[lint]\nenabled = false\nselect = [\"FMT001\"]\n",
    );
    f.put("src/main.sema", "def f() -> int !{}:\n    return 1   \n");
    assert!(sema_lsp::index_project(&f.0).unwrap()["lintDiagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(
        sema_lsp::lint_project(&f.0, false, None, None, false).unwrap()["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "FMT001")
    );
    f.put(
        "sema.toml",
        "[lint]\nselect = [\"FMT001\"]\nignore = [\"FMT001\"]\n",
    );
    assert!(
        sema_lsp::lint_project(&f.0, false, None, None, false).unwrap()["diagnostics"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        sema_lsp::lint_project(&f.0, false, None, Some(&[]), false).unwrap()["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "FMT001")
    );
}

#[test]
fn lint_code_actions_are_versioned_and_reject_stale_or_disabled_guidance() {
    let f = Fixture::new();
    f.put("sema.toml", "[lint]\nselect = [\"FMT001\"]\n");
    let source = "def f() -> int !{}:\n    return 1   \n";
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    c.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":main_uri,"text":source,"version":1}}),
    );
    let graph = c.request(
        "sema/projectGraph",
        json!({"textDocument":{"uri":main_uri}}),
    );
    let finding = graph["lintDiagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "FMT001")
        .unwrap()
        .clone();
    let params = json!({"textDocument":{"uri":main_uri},"range":finding["range"],"context":{"diagnostics":[finding]}});
    let actions = c.request("textDocument/codeAction", params.clone());
    assert_eq!(
        actions[0]["edit"]["documentChanges"][0]["textDocument"]["version"],
        1
    );
    c.notify("textDocument/didChange",json!({"textDocument":{"uri":main_uri,"version":2},"contentChanges":[{"text":source.replace("return 1","return 2")}]}));
    assert!(c
        .request("textDocument/codeAction", params)
        .as_array()
        .unwrap()
        .is_empty());
    let current = c.request(
        "sema/projectGraph",
        json!({"textDocument":{"uri":main_uri}}),
    );
    let finding = current["lintDiagnostics"][0].clone();
    let params = json!({"textDocument":{"uri":main_uri},"range":finding["range"],"context":{"diagnostics":[finding]}});
    assert!(!c
        .request("textDocument/codeAction", params.clone())
        .as_array()
        .unwrap()
        .is_empty());
    c.notify(
        "workspace/didChangeConfiguration",
        json!({"settings":{"sema":{"lint":{"enabled":false}}}}),
    );
    assert!(c
        .request("textDocument/codeAction", params)
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        fs::read_to_string(f.0.join("src/main.sema")).unwrap(),
        source,
        "LSP must never write its proposed fix"
    );
}

#[test]
fn unused_package_and_native_sources_are_readable_without_parsing_or_execution() {
    let f = Fixture::new();
    f.put("src/main.sema", "def main() -> int !{}:\n    return 1\n");
    let invalid = "deliberately invalid (((\nfs.write(\"MUST-NOT-SOURCE-EXECUTE\", \"bad\")\n";
    let installed_uri = f.put(".sema/packages/pkg/src/unused.sema", invalid);
    let graph = sema_lsp::index_project(&f.0).unwrap();
    let native = graph["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "native/math")
        .unwrap();
    assert_eq!(native["indexed"], false);
    assert!(
        sema_lsp::source_project(&f.0, native["uri"].as_str().unwrap()).unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("math.sqrt(x)")
    );
    assert_eq!(
        sema_lsp::source_project(&f.0, &installed_uri).unwrap()["text"],
        invalid
    );
    assert!(sema_lsp::source_project(&f.0, &uri(&f.0.join("sema.toml"))).is_err());
    assert!(!f.0.join("MUST-NOT-SOURCE-EXECUTE").exists());
    let native_uri = native["uri"].as_str().unwrap();
    let text = sema_lsp::source_project(&f.0, native_uri).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut client = Client::new(&f.0);
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":native_uri,"text":text,"version":1}}),
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let message = client
            .output
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if message["method"] == "textDocument/publishDiagnostics"
            && message["params"]["uri"] == native_uri
        {
            assert!(
                message["params"]["diagnostics"]
                    .as_array()
                    .unwrap()
                    .is_empty(),
                "reflected declarations are not executable module bodies: {message}"
            );
            break;
        }
    }
}

#[test]
fn display_preferences_cannot_hide_project_enforced_lint_errors() {
    let f = Fixture::new();
    f.put(
        "sema.toml",
        "[lint]\nenforce = true\nselect = [\"FMT001\"]\n",
    );
    let source = "def f() -> int !{}:\n    return 1   \n";
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    c.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":main_uri,"text":source,"version":1}}),
    );
    let graph = c.request(
        "sema/projectGraph",
        json!({"textDocument":{"uri":main_uri}}),
    );
    let finding = graph["lintDiagnostics"][0].clone();
    c.notify(
        "workspace/didChangeConfiguration",
        json!({"settings":{"sema":{"lint":{"enabled":false}}}}),
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let message = c
            .output
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if message["method"] == "textDocument/publishDiagnostics"
            && message["params"]["uri"] == main_uri
        {
            assert!(message["params"]["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["code"] == "FMT001" && d["severity"] == 1));
            break;
        }
    }
    assert!(!c.request("textDocument/codeAction",json!({"textDocument":{"uri":main_uri},"range":finding["range"],"context":{"diagnostics":[finding]}})).as_array().unwrap().is_empty());
    f.put("sema.toml", "[lint]\nignore = [\"NOT_A_RULE\"]\n");
    let invalid = sema_lsp::lint_project(&f.0, false, None, None, false).unwrap();
    assert_eq!(invalid["complete"], false);
    assert!(invalid["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["code"] == "LINT001"));
}

#[test]
fn parameter_rename_rejects_first_class_keyword_consumers() {
    let f = Fixture::new();
    let source="def helper(value: int) -> int !{}:\n    return value\ndef invoke(callback) -> any:\n    return callback(value=1)\ndef caller() -> any:\n    return invoke(helper)\n";
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    let response=c.raw("textDocument/rename",json!({"textDocument":{"uri":main_uri},"position":point(source,"value: int",0),"newName":"different"}));
    assert!(
        response["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("escapes direct-call analysis")),
        "{response}"
    );
}

#[test]
fn symbolic_decorator_arguments_are_not_lexical_references() {
    let f = Fixture::new();
    let source = "gold = 1\n@assure(gold)\ndef f() -> int !{}:\n    return 1\n";
    let main_uri = f.put("src/main.sema", source);
    let mut c = Client::new(&f.0);
    assert!(c
        .query("textDocument/definition", &main_uri, source, "gold)", 0)
        .as_array()
        .unwrap()
        .is_empty());
    let rename=c.request("textDocument/rename",json!({"textDocument":{"uri":main_uri},"position":point(source,"gold =",0),"newName":"renamed_gold"}));
    assert!(!rename["documentChanges"][0]["edits"]
        .as_array()
        .unwrap()
        .iter()
        .any(|edit| edit["range"]["start"] == point(source, "gold)", 0)));
}

#[test]
fn workspace_invalid_lint_settings_prevent_every_fix_write() {
    let f = Fixture::new();
    let original = "def main() -> int !{}:\n    return 1   \n";
    f.put("src/main.sema", original);
    f.put("bad/sema.toml", "[lint]\nignore = [\"NOT_A_RULE\"]\n");
    f.put("bad/src/main.sema", "pass\n");
    let report = sema_lsp::lint_project(&f.0, true, None, None, false).unwrap();
    assert_eq!(report["complete"], false);
    assert_eq!(
        fs::read_to_string(f.0.join("src/main.sema")).unwrap(),
        original,
        "invalid workspace settings must fail before writes"
    );
    assert!(report["fixedFiles"].as_array().unwrap().is_empty());
}

#[test]
fn default_argument_calls_belong_to_the_declaring_callable() {
    let f = Fixture::new();
    let source="def default_value() -> int !{}:\n    return 1\ndef helper(value: int = default_value()) -> int !{}:\n    return value\n";
    let main_uri = f.put("src/main.sema", source);
    let mut client = Client::new(&f.0);
    let item = client.query(
        "textDocument/prepareCallHierarchy",
        &main_uri,
        source,
        "helper",
        0,
    );
    let calls = client.request("callHierarchy/outgoingCalls", json!({"item":item[0]}));
    assert!(calls
        .as_array()
        .unwrap()
        .iter()
        .any(|call| call["to"]["name"] == "default_value"));
}

#[test]
fn non_file_configuration_sources_never_become_missing_file_paths() {
    let f = Fixture::new();
    f.put("src/main.sema","args Inputs:\n    config: str = \"settings.yaml\"\nconfig Settings:\n    source env prefix \"FINOPS_\"\n    source cli Inputs\n    source yaml Inputs.config optional\n    source json \"missing.json\"\n    source toml \"optional.toml\" optional\n");
    let graph = sema_lsp::index_project(&f.0).unwrap();
    let resources = graph["resources"].as_array().unwrap();
    assert!(resources.iter().any(|r| r["kind"] == "config-environment"
        && r["status"] == "external"
        && r.get("path").is_none()));
    assert!(resources.iter().any(|r| r["kind"] == "config-input"
        && r["status"] == "dynamic"
        && r.get("path").is_none()));
    assert!(!resources.iter().any(|r| r["path"] == "FINOPS_"));
    assert!(graph["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["code"] == "resource-missing"
            && d["message"].as_str().unwrap().contains("missing.json")));
    assert!(!graph["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["code"] == "resource-missing"
            && (d["message"].as_str().unwrap().contains("FINOPS_")
                || d["message"].as_str().unwrap().contains("optional.toml"))));
}

#[test]
fn lint_fix_preserves_runtime_private_directory_admission() {
    let f = Fixture::new();
    f.put("src/main.sema", "def main() -> int !{}:\n    return 7   \n");
    let report = sema_lsp::lint_project(&f.0, true, Some(&["FMT001".into()]), None, false).unwrap();
    assert_eq!(report["valid"], true);
    assert!(!report["recoveryFiles"].as_array().unwrap().is_empty());
    let result = sema_runtime::run_project(&f.0).expect(
        "formatter-created recovery directories must remain admissible to the real runtime",
    );
    assert!(matches!(result.main_result, sema_runtime::Value::Int(7)));
}

#[test]
fn native_namespace_sharing_project_name_keeps_runtime_fallback_identity() {
    let f = Fixture::new();
    f.put("physics/sema.toml", "");
    f.put(
        "physics/src/main.sema",
        "import physics\ndef main() -> int !{}:\n    return 1\n",
    );
    let graph = sema_lsp::index_project(&f.0.join("physics")).unwrap();
    assert_eq!(
        graph["complete"], true,
        "native fallback uses the written leaf, not a stripped project prefix"
    );
    assert!(!graph["unresolved"]
        .as_array()
        .unwrap()
        .iter()
        .any(|u| u["name"] == "physics"));
}

#[test]
fn policy_examples_are_not_runtime_file_inputs() {
    let f = Fixture::new();
    let source="policy Gate:\n    allow fs.read(\"config/**\")\n    examples:\n        allow:\n            fs.read(\"config/**\")\npolicy attach Gate\ndef actual_read() -> str !{fs.read}:\n    return fs.read(\"config/**\")\n";
    let main_uri = f.put("src/main.sema", source);
    let graph = sema_lsp::index_project(&f.0).unwrap();
    let reads: Vec<_> = graph["resources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "file-input")
        .collect();
    assert!(!reads.is_empty());
    assert!(
        reads.iter().all(|r| r["range"]["start"]["line"] == 7),
        "authority examples were mistaken for execution: {reads:?}"
    );
    let mut client = Client::new(&f.0);
    assert_location(
        &client.query("textDocument/definition", &main_uri, source, "Gate\ndef", 0),
        &main_uri,
        source,
        "Gate:",
        0,
    );
}

#[test]
fn component_defaults_reference_injected_fields_before_later_parameter_and_body_shadows() {
    let f = Fixture::new();
    let source = r#"config Settings:
    prefix: str = "injected"
config Other:
    marker: int = 7
component Renderer:
    inject:
        cfg: Settings
    def render(text: str = cfg.prefix, cfg: Other = Other, suffix: int = cfg.marker) -> str !{}:
        return text + str(suffix)
    def explicit(self, text: str = self.cfg.prefix, cfg: Other = Other) -> str !{}:
        return text + str(cfg.marker)
    def body_shadow(text: str = cfg.prefix) -> str !{}:
        cfg: Other = inject Other
        return text + str(cfg.marker)
    def untyped_shadow(text: str = cfg.prefix) -> str !{}:
        cfg = Other
        return text + str(cfg.marker)
def main() -> str !{}:
    runtime = inject Renderer
    ensure runtime.render() == "injected7"
    ensure runtime.explicit() == "injected7"
    ensure runtime.body_shadow() == "injected7"
    return runtime.untyped_shadow()
"#;
    let main_uri = f.put("src/main.sema", source);
    let diagnostics = sema_runtime::check::check_project(&f.0).unwrap();
    assert!(
        diagnostics.is_empty(),
        "{:?}",
        diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    for vm in [false, true] {
        assert_eq!(
            sema_runtime::run_project_vm(&f.0, vm)
                .unwrap()
                .main_result
                .display(),
            "injected7"
        );
    }
    let mut c = Client::new(&f.0);
    for occurrence in 0..4 {
        assert_location(
            &c.query(
                "textDocument/definition",
                &main_uri,
                source,
                "cfg.prefix",
                occurrence,
            ),
            &main_uri,
            source,
            "cfg: Settings",
            0,
        );
        assert_location(
            &c.query(
                "textDocument/definition",
                &main_uri,
                source,
                "prefix",
                occurrence + 1,
            ),
            &main_uri,
            source,
            "prefix: str",
            0,
        );
    }
    assert_location(
        &c.query(
            "textDocument/definition",
            &main_uri,
            source,
            "cfg.marker",
            0,
        ),
        &main_uri,
        source,
        "cfg: Other",
        0,
    );
    assert_location(
        &c.query(
            "textDocument/definition",
            &main_uri,
            source,
            "cfg.marker",
            1,
        ),
        &main_uri,
        source,
        "cfg: Other",
        1,
    );
    assert_location(
        &c.query(
            "textDocument/definition",
            &main_uri,
            source,
            "cfg.marker",
            2,
        ),
        &main_uri,
        source,
        "cfg: Other",
        2,
    );
    for occurrence in 0..3 {
        assert_location(
            &c.query(
                "textDocument/definition",
                &main_uri,
                source,
                "marker",
                occurrence + 1,
            ),
            &main_uri,
            source,
            "marker: int",
            0,
        );
    }
    // An unannotated value-name alias is not a proven nominal receiver. It
    // still shadows the injected field, without borrowing that field's type.
    assert_location(
        &c.query(
            "textDocument/definition",
            &main_uri,
            source,
            "cfg.marker",
            3,
        ),
        &main_uri,
        source,
        "cfg = Other",
        0,
    );
    assert!(c
        .query("textDocument/definition", &main_uri, source, "marker", 4)
        .as_array()
        .unwrap()
        .is_empty());
    let refs = c.query(
        "textDocument/references",
        &main_uri,
        source,
        "cfg: Settings",
        0,
    );
    for occurrence in 0..4 {
        assert_location(&refs, &main_uri, source, "cfg.prefix", occurrence);
    }
    for occurrence in 0..4 {
        assert!(!refs
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["range"]["start"] == point(source, "cfg.marker", occurrence)));
    }
    let parameter_refs = c.query(
        "textDocument/references",
        &main_uri,
        source,
        "cfg: Other",
        0,
    );
    assert_location(&parameter_refs, &main_uri, source, "cfg.marker", 0);
    assert!(!parameter_refs
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["range"]["start"] == point(source, "cfg.prefix", 0)));
}
