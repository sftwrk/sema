//! End-to-end contracts for the bounded `sema.service/v1` client transport.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value as JsonValue};

static NEXT_PROJECT: AtomicU64 = AtomicU64::new(0);
const PROTOCOL: &str = "sema.service/v1";

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(label: &str, endpoint: &str, method: &str, main_body: &str) -> Self {
        let source =
            format!("{method}\n\ndef main() -> int !{{net.connect(\"ranker\")}}:\n{main_body}\n");
        Self::from_source_with_config(
            label,
            &source,
            &format!("[endpoints]\nranker = {endpoint:?}\n"),
        )
    }

    fn from_source(label: &str, source: &str) -> Self {
        Self::from_source_with_config(label, source, "")
    }

    fn from_source_with_config(label: &str, source: &str, config: &str) -> Self {
        let unique = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("service-{label}-{}-{unique}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/main.sema"), source).unwrap();
        fs::write(root.join("sema.toml"), config).unwrap();
        Self { root }
    }

    fn run(&self, vm: bool) -> Result<String, String> {
        sema_runtime::run_project_vm(&self.root, vm).map(|outcome| outcome.main_result.display())
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[derive(Debug)]
struct Request {
    path: String,
    body: JsonValue,
}

fn serve<F>(expected: usize, mut respond: F) -> (String, JoinHandle<Vec<Request>>)
where
    F: FnMut(usize, &Request) -> (u16, JsonValue) + Send + 'static,
{
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut requests = Vec::with_capacity(expected);
        while requests.len() < expected && Instant::now() < deadline {
            let (mut stream, _) = match listener.accept() {
                Ok(connection) => connection,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1));
                    continue;
                }
                Err(error) => panic!("accept service request: {error}"),
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let request = read_request(&mut stream);
            let (status, body) = respond(requests.len(), &request);
            write_response(&mut stream, status, &body);
            requests.push(request);
        }
        assert_eq!(requests.len(), expected, "service request count");
        requests
    });
    (endpoint, handle)
}

fn read_request(stream: &mut TcpStream) -> Request {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    reader.read_line(&mut request_line).unwrap();
    let path = request_line
        .split_whitespace()
        .nth(1)
        .expect("HTTP request path")
        .to_string();
    let mut content_length = None;
    let mut headers_ended = false;
    let mut header_bytes = request_line.len();
    for _ in 0..64 {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        header_bytes += line.len();
        assert!(header_bytes <= 64 * 1024, "bounded HTTP headers");
        if line == "\r\n" {
            headers_ended = true;
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = Some(value.trim().parse::<usize>().unwrap());
            }
        }
    }
    assert!(headers_ended, "HTTP headers must terminate");
    let content_length = content_length.expect("Content-Length header");
    assert!(content_length <= 1024 * 1024, "bounded service request");
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body).unwrap();
    Request {
        path,
        body: serde_json::from_slice(&body).unwrap(),
    }
}

fn write_response(stream: &mut TcpStream, status: u16, body: &JsonValue) {
    let body = serde_json::to_vec(body).unwrap();
    let reason = match status {
        200 => "OK",
        503 => "Service Unavailable",
        _ => "Error",
    };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(&body).unwrap();
    stream.flush().unwrap();
}

fn ok(body: JsonValue) -> (u16, JsonValue) {
    (200, body)
}

fn handshake(request: &Request, schema_sha256: JsonValue) -> JsonValue {
    assert_eq!(request.path, "/__sema/handshake");
    assert_eq!(request.body["protocol"], PROTOCOL);
    assert_eq!(request.body["service"], "Ranker");
    json!({
        "accepted": true,
        "protocol": PROTOCOL,
        "service": "Ranker",
        "schema_sha256": schema_sha256,
    })
}

fn success(request: &Request, result: JsonValue) -> JsonValue {
    assert_eq!(request.path, "/__sema/call");
    assert_eq!(request.body["protocol"], PROTOCOL);
    assert_eq!(request.body["service"], "Ranker");
    assert_eq!(request.body["method"], "score");
    json!({
        "protocol": PROTOCOL,
        "service": "Ranker",
        "schema_sha256": request.body["schema_sha256"],
        "correlation_id": request.body["correlation_id"],
        "result": result,
    })
}

fn scalar_service(idempotent: bool) -> String {
    let decorator = if idempotent { "    @idempotent\n" } else { "" };
    format!(
        "service Ranker at endpoints.ranker:\n{decorator}    def score(value: int) -> int\n    budget deadline=\"1s\", retries=1"
    )
}

#[test]
fn typed_service_round_trips_once_per_call_and_handshakes_once_per_run() {
    let declaration = concat!(
        "struct Candidate:\n",
        "    score: int\n\n",
        "service Ranker at endpoints.ranker:\n",
        "    @idempotent\n",
        "    def score(candidate: Candidate) -> Candidate\n",
        "    budget deadline=\"1s\", retries=1"
    );
    let mut schema_digests = Vec::new();
    for vm in [false, true] {
        let (endpoint, server) = serve(3, |index, request| match index {
            0 => ok(handshake(request, request.body["schema_sha256"].clone())),
            _ => ok(success(
                request,
                request.body["arguments"]["candidate"].clone(),
            )),
        });
        let project = Project::new(
            "round-trip",
            &endpoint,
            declaration,
            concat!(
                "    left = Ranker.score(Candidate(score=20))\n",
                "    right = Ranker.score(Candidate(score=22))\n",
                "    return left.score + right.score"
            ),
        );
        assert_eq!(project.run(vm).unwrap(), "42");
        let requests = server.join().unwrap();
        assert_eq!(requests[1].body["correlation_id"], "Ranker:score:1");
        assert_eq!(requests[2].body["correlation_id"], "Ranker:score:2");
        assert_eq!(
            requests[0].body["schema_sha256"],
            requests[1].body["schema_sha256"]
        );
        let digest = requests[0].body["schema_sha256"].as_str().unwrap();
        assert_eq!(digest.len(), 64);
        assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
        schema_digests.push(digest.to_string());
    }
    assert_eq!(schema_digests[0], schema_digests[1]);
}

#[test]
fn schema_mismatch_fails_before_any_call() {
    let (endpoint, server) = serve(1, |_, request| {
        ok(handshake(request, json!("0".repeat(64))))
    });
    let project = Project::new(
        "schema-mismatch",
        &endpoint,
        &scalar_service(false),
        "    return Ranker.score(42)",
    );
    let error = project.run(false).unwrap_err();
    assert!(error.contains("ServiceVersionSkew"), "{error}");
    server.join().unwrap();
}

#[test]
fn only_idempotent_calls_retry_transient_transport_failures() {
    let (endpoint, server) = serve(3, |index, request| match index {
        0 => ok(handshake(request, request.body["schema_sha256"].clone())),
        1 => (503, json!({})),
        _ => (200, success(request, json!(42))),
    });
    let project = Project::new(
        "idempotent-retry",
        &endpoint,
        &scalar_service(true),
        "    return Ranker.score(42)",
    );
    assert_eq!(project.run(false).unwrap(), "42");
    server.join().unwrap();

    let (endpoint, server) = serve(2, |index, request| match index {
        0 => ok(handshake(request, request.body["schema_sha256"].clone())),
        _ => (503, json!({})),
    });
    let project = Project::new(
        "at-most-once",
        &endpoint,
        &scalar_service(false),
        "    return Ranker.score(42)",
    );
    let error = project.run(false).unwrap_err();
    assert!(error.contains("ServiceUnavailable"), "{error}");
    server.join().unwrap();
}

#[test]
fn remote_errors_and_invalid_results_fail_typed() {
    let (endpoint, server) = serve(2, |index, request| {
        if index == 0 {
            return ok(handshake(request, request.body["schema_sha256"].clone()));
        }
        (
            200,
            json!({
                "protocol": PROTOCOL,
                "service": "Ranker",
                "schema_sha256": request.body["schema_sha256"],
                "correlation_id": request.body["correlation_id"],
                "error": {
                    "kind": "NotFound",
                    "message": "candidate is absent",
                    "blame": "callee",
                    "origin": "ranker.sema:7",
                    "journal_ref": "peer:9",
                    "evidence": [],
                },
            }),
        )
    });
    let project = Project::new(
        "remote-error",
        &endpoint,
        &scalar_service(false),
        "    return Ranker.score(42)",
    );
    let error = project.run(false).unwrap_err();
    assert!(error.contains("Remote(NotFound)"), "{error}");
    assert!(error.contains("candidate is absent"), "{error}");
    server.join().unwrap();

    let (endpoint, server) = serve(2, |index, request| match index {
        0 => ok(handshake(request, request.body["schema_sha256"].clone())),
        _ => (200, success(request, json!("not an int"))),
    });
    let project = Project::new(
        "invalid-result",
        &endpoint,
        &scalar_service(false),
        "    return Ranker.score(42)",
    );
    let error = project.run(false).unwrap_err();
    assert!(error.contains("ServiceDecodeError"), "{error}");
    server.join().unwrap();
}

#[test]
fn local_container_dispatch_needs_no_endpoint_or_network_effect() {
    let source = r#"
struct Candidate:
    score: int

service Ranker at endpoints.ranker:
    def score(candidate: Candidate) -> int

impl Ranker:
    def score(candidate: Candidate) -> int !{}:
        return candidate.score + 1

container Local:
    bind Ranker = local

def main() -> int !{}:
    with Local:
        return Ranker.score(Candidate(score=41))
"#;
    for vm in [false, true] {
        let project = Project::from_source("local", source);
        assert_eq!(project.run(vm).unwrap(), "42");
    }
}

#[test]
fn local_service_calls_require_the_implementation_effect_row() {
    let project = Project::from_source(
        "local-effect",
        r#"
service Ranker at endpoints.ranker:
    def score(value: int) -> int

impl Ranker:
    def score(value: int) -> int !{fs.read}:
        return value

container Local:
    bind Ranker = local

def main() -> int !{}:
    with Local:
        return Ranker.score(42)
"#,
    );
    let error = project.run(false).unwrap_err();
    assert!(error.contains("fs.read"), "{error}");
    assert!(error.contains("not declared"), "{error}");
}

#[test]
fn local_service_implementation_must_match_the_interface() {
    let project = Project::from_source(
        "local-mismatch",
        r#"
service Ranker at endpoints.ranker:
    def score(value: int) -> int

impl Ranker:
    def score(value: str) -> int !{}:
        return 42

def main() -> int !{}:
    return 0
"#,
    );
    let error = project.run(false).unwrap_err();
    assert!(error.contains("ServiceImplementationError"), "{error}");
    assert!(error.contains("does not match interface"), "{error}");
}
