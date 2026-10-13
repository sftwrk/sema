use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

fn project(tag: &str, source: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "sema-dap-{tag}-{}-{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn write_request(stdin: &mut ChildStdin, json: &str) {
    write!(stdin, "Content-Length: {}\r\n\r\n{json}", json.len()).unwrap();
    stdin.flush().unwrap();
}

fn read_frame(reader: &mut impl BufRead) -> Result<String, String> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader
            .read_line(&mut line)
            .map_err(|error| error.to_string())?
            == 0
        {
            return Err("DAP stdout closed".into());
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| format!("unframed DAP stdout: {line}"))?;
        if name.eq_ignore_ascii_case("Content-Length") {
            length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|error| error.to_string())?,
            );
        }
    }
    let length = length.ok_or_else(|| "missing DAP Content-Length".to_string())?;
    let mut body = vec![0; length];
    reader
        .read_exact(&mut body)
        .map_err(|error| error.to_string())?;
    String::from_utf8(body).map_err(|error| error.to_string())
}

fn launch() -> (Child, ChildStdin, Receiver<Result<String, String>>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sema"))
        .arg("dap")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let frame = read_frame(&mut reader);
            let done = frame.is_err();
            if sender.send(frame).is_err() || done {
                break;
            }
        }
    });
    (child, stdin, receiver)
}

fn configure(stdin: &mut ChildStdin, receiver: &Receiver<Result<String, String>>, root: &PathBuf) {
    write_request(
        stdin,
        r#"{"seq":1,"type":"request","command":"initialize","arguments":{}}"#,
    );
    let initialize = receive_until(receiver, r#""command":"initialize""#);
    assert_eq!(initialize.len(), 1, "initialized must follow launch");
    write_request(
        stdin,
        &format!(
            r#"{{"seq":2,"type":"request","command":"launch","arguments":{{"program":"{}"}}}}"#,
            root.to_string_lossy()
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
        ),
    );
    let initialized = receive_until(receiver, r#""event":"initialized""#);
    assert_eq!(
        initialized.len(),
        1,
        "launch response must wait for configuration"
    );
    let source = root.join("src/main.sema");
    write_request(
        stdin,
        &format!(
            r#"{{"seq":3,"type":"request","command":"setBreakpoints","arguments":{{"source":{{"path":"{}"}},"breakpoints":[]}}}}"#,
            source
                .to_string_lossy()
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
        ),
    );
    let breakpoints = receive_until(receiver, r#""command":"setBreakpoints""#);
    assert_eq!(breakpoints.len(), 1);
    assert!(breakpoints[0].contains(r#""breakpoints":[]"#));
    write_request(
        stdin,
        r#"{"seq":4,"type":"request","command":"configurationDone","arguments":{}}"#,
    );
    let configured = receive_until(receiver, r#""command":"configurationDone""#);
    assert_eq!(configured.len(), 1);
    let launch = receive_until(receiver, r#""command":"launch""#);
    assert_eq!(launch.len(), 1);
}

fn receive_until(receiver: &Receiver<Result<String, String>>, needle: &str) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut frames = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let frame = receiver
            .recv_timeout(remaining)
            .unwrap_or_else(|error| panic!("timed out waiting for {needle}: {error}"))
            .unwrap_or_else(|error| panic!("invalid DAP output: {error}"));
        let found = frame.contains(needle);
        frames.push(frame);
        if found {
            return frames;
        }
    }
}

fn wait(mut child: Child) -> ExitStatus {
    // Liveness budget, not a latency assertion: parallel test binaries and
    // concurrent builds can starve a freshly-spawned adapter, so the deadline
    // is generous while the fast path returns as soon as the process exits.
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    panic!("DAP process did not exit");
}

/// `configure` with explicit breakpoints and extra launch arguments (e.g.
/// `,"stopOnEntry":true`); returns the setBreakpoints response frame.
fn configure_session(
    stdin: &mut ChildStdin,
    receiver: &Receiver<Result<String, String>>,
    root: &PathBuf,
    launch_extra: &str,
    breakpoints_json: &str,
) -> String {
    write_request(
        stdin,
        r#"{"seq":1,"type":"request","command":"initialize","arguments":{}}"#,
    );
    receive_until(receiver, r#""command":"initialize""#);
    write_request(
        stdin,
        &format!(
            r#"{{"seq":2,"type":"request","command":"launch","arguments":{{"program":"{}"{launch_extra}}}}}"#,
            root.to_string_lossy()
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
        ),
    );
    receive_until(receiver, r#""event":"initialized""#);
    let source = root.join("src/main.sema");
    write_request(
        stdin,
        &format!(
            r#"{{"seq":3,"type":"request","command":"setBreakpoints","arguments":{{"source":{{"path":"{}"}},"breakpoints":{breakpoints_json}}}}}"#,
            source
                .to_string_lossy()
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
        ),
    );
    let breakpoints = receive_until(receiver, r#""command":"setBreakpoints""#);
    write_request(
        stdin,
        r#"{"seq":4,"type":"request","command":"configurationDone","arguments":{}}"#,
    );
    receive_until(receiver, r#""command":"configurationDone""#);
    breakpoints.last().unwrap().clone()
}

#[test]
fn attach_fails_closed_without_starting_or_mutating_a_program() {
    let root = project(
        "attach-rejected",
        "fs.write(\"top-level-sentinel.txt\", \"bad\")\n\ndef main() -> None !{fs.write}:\n    fs.write(\"main-sentinel.txt\", \"bad\")\n",
    );
    let (child, mut stdin, receiver) = launch();
    write_request(
        &mut stdin,
        r#"{"seq":1,"type":"request","command":"initialize","arguments":{}}"#,
    );
    receive_until(&receiver, r#""command":"initialize""#);
    write_request(
        &mut stdin,
        &format!(
            r#"{{"seq":2,"type":"request","command":"attach","arguments":{{"program":"{}"}}}}"#,
            root.to_string_lossy()
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
        ),
    );
    let attach = receive_until(&receiver, r#""command":"attach""#);
    assert!(
        attach.last().unwrap().contains(r#""success":false"#),
        "unexpected attach response: {attach:?}"
    );
    assert!(
        attach.last().unwrap().contains("DAP attach is unavailable"),
        "unexpected attach response: {attach:?}"
    );
    assert!(!attach
        .iter()
        .any(|frame| frame.contains(r#""event":"initialized""#)));
    write_request(
        &mut stdin,
        r#"{"seq":3,"type":"request","command":"disconnect","arguments":{}}"#,
    );
    receive_until(&receiver, r#""command":"disconnect""#);
    assert!(wait(child).success());
    assert!(!root.join("top-level-sentinel.txt").exists());
    assert!(!root.join("main-sentinel.txt").exists());
    assert!(
        !root.join(".sema").exists(),
        "rejected attach created run state"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn program_output_stays_inside_dap_frames() {
    let root = project(
        "output-π",
        "def main() -> None !{observe.record}:\n    print(\"hello from debuggee\")\n",
    );
    let (child, mut stdin, receiver) = launch();
    configure(&mut stdin, &receiver, &root);
    let mut frames = receive_until(&receiver, "hello from debuggee");
    frames.extend(receive_until(&receiver, r#""event":"terminated""#));
    assert!(frames
        .iter()
        .any(|frame| frame.contains(r#""event":"output""#)));
    write_request(
        &mut stdin,
        r#"{"seq":5,"type":"request","command":"disconnect","arguments":{}}"#,
    );
    assert!(wait(child).success());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn module_load_output_stays_inside_dap_frames() {
    let root = project(
        "load-output",
        "import io\n\nprint(\"hello from module load\")\nio.eprint(\"error from module load\")\n\ndef main() -> None !{}:\n    pass\n",
    );
    let (child, mut stdin, receiver) = launch();
    configure(&mut stdin, &receiver, &root);
    let mut frames = receive_until(&receiver, "hello from module load");
    frames.extend(receive_until(&receiver, "error from module load"));
    frames.extend(receive_until(&receiver, r#""event":"terminated""#));
    assert!(frames.iter().any(|frame| {
        frame.contains(r#""event":"output""#) && frame.contains("hello from module load")
    }));
    assert!(frames.iter().any(|frame| {
        frame.contains(r#""category":"stderr""#) && frame.contains("error from module load")
    }));
    write_request(
        &mut stdin,
        r#"{"seq":5,"type":"request","command":"disconnect","arguments":{}}"#,
    );
    assert!(wait(child).success());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn terminate_cancels_running_program_before_effect() {
    let root = project(
        "cancel",
        "def main() -> None !{fs.write}:\n    i = 0\n    while i < 100000000:\n        i = i + 1\n    fs.write(\"sentinel.txt\", \"bad\")\n",
    );
    let (child, mut stdin, receiver) = launch();
    configure(&mut stdin, &receiver, &root);
    write_request(
        &mut stdin,
        r#"{"seq":5,"type":"request","command":"terminate","arguments":{}}"#,
    );
    let frames = receive_until(&receiver, r#""event":"terminated""#);
    assert!(frames
        .iter()
        .any(|frame| frame.contains(r#""exitCode":130"#)));
    assert!(!root.join("sentinel.txt").exists());
    assert!(wait(child).success());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn terminate_and_pause_control_bounded_load_time_execution() {
    let top_level = project(
        "cancel-top-level",
        "def spin() -> int !{}:\n    i = 0\n    while i < 100000000:\n        i = i + 1\n    return i\n\nspin()\n\ndef main() -> None !{}:\n    pass\n",
    );
    let (child, mut stdin, receiver) = launch();
    configure(&mut stdin, &receiver, &top_level);
    write_request(
        &mut stdin,
        r#"{"seq":5,"type":"request","command":"pause","arguments":{}}"#,
    );
    let pause = receive_until(&receiver, r#""command":"pause""#);
    assert!(
        pause.last().unwrap().contains(r#""success":true"#),
        "unexpected pause response: {pause:?}"
    );
    receive_until(&receiver, r#""event":"stopped""#);
    // Stepping during a load-time pause is a loud error, not a silent resume.
    write_request(
        &mut stdin,
        r#"{"seq":51,"type":"request","command":"next","arguments":{}}"#,
    );
    let step = receive_until(&receiver, r#""command":"next""#);
    let rejection = step.last().unwrap();
    assert!(
        rejection.contains(r#""success":false"#)
            && rejection.contains("stepping is unavailable while the program is loading"),
        "bootstrap-pause stepping must fail loudly: {rejection}"
    );
    write_request(
        &mut stdin,
        r#"{"seq":6,"type":"request","command":"continue","arguments":{}}"#,
    );
    receive_until(&receiver, r#""command":"continue""#);
    write_request(
        &mut stdin,
        r#"{"seq":7,"type":"request","command":"terminate","arguments":{}}"#,
    );
    let frames = receive_until(&receiver, r#""event":"terminated""#);
    assert!(frames
        .iter()
        .any(|frame| frame.contains(r#""exitCode":130"#)));
    assert!(wait(child).success());
    fs::remove_dir_all(top_level).unwrap();

    let decorator = project(
        "cancel-decorator",
        "def spin() -> int !{}:\n    i = 0\n    while i < 100000000:\n        i = i + 1\n    return i\n\ndef wrap(fn, args, marker) -> any !{}:\n    return call(fn, args)\n\n@wrap(spin())\ndef decorated() -> None !{}:\n    pass\n\ndef main() -> None !{}:\n    pass\n",
    );
    let (child, mut stdin, receiver) = launch();
    configure(&mut stdin, &receiver, &decorator);
    write_request(
        &mut stdin,
        r#"{"seq":5,"type":"request","command":"terminate","arguments":{}}"#,
    );
    let frames = receive_until(&receiver, r#""event":"terminated""#);
    assert!(frames
        .iter()
        .any(|frame| frame.contains(r#""exitCode":130"#)));
    assert!(wait(child).success());
    fs::remove_dir_all(decorator).unwrap();
}

#[cfg(unix)]
#[test]
fn arbitrary_breakpoint_fifo_is_rejected_without_being_opened() {
    let root = project("breakpoint-source", "def main() -> None !{}:\n    pass\n");
    let fifo = root.with_extension("fifo");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let (child, mut stdin, receiver) = launch();
    write_request(
        &mut stdin,
        r#"{"seq":1,"type":"request","command":"initialize","arguments":{}}"#,
    );
    receive_until(&receiver, r#""command":"initialize""#);
    write_request(
        &mut stdin,
        &format!(
            r#"{{"seq":2,"type":"request","command":"launch","arguments":{{"program":"{}"}}}}"#,
            root.to_string_lossy()
        ),
    );
    receive_until(&receiver, r#""event":"initialized""#);
    write_request(
        &mut stdin,
        &format!(
            r#"{{"seq":3,"type":"request","command":"setBreakpoints","arguments":{{"source":{{"path":"{}"}},"breakpoints":[{{"line":1}}]}}}}"#,
            fifo.to_string_lossy()
        ),
    );
    let response = receive_until(&receiver, r#""command":"setBreakpoints""#);
    assert!(response.last().unwrap().contains(r#""verified":false"#));
    write_request(
        &mut stdin,
        r#"{"seq":4,"type":"request","command":"terminate","arguments":{}}"#,
    );
    assert!(wait(child).success());
    fs::remove_file(fifo).unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn closed_protocol_stdout_fails_the_adapter() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sema"))
        .arg("dap")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    drop(child.stdout.take().unwrap());
    let mut stdin = child.stdin.take().unwrap();
    write_request(
        &mut stdin,
        r#"{"seq":1,"type":"request","command":"initialize","arguments":{}}"#,
    );
    drop(stdin);
    assert!(!wait(child).success());
}

#[test]
fn breakpoint_hit_drives_stack_scopes_variables_evaluate_and_steps() {
    let root = project(
        "interactive",
        "def add(a: int, b: int) -> int !{}:\n    total = a + b\n    return total\n\ndef main() -> None !{observe.record}:\n    x = 1\n    y = add(x, 2)\n    print(y)\n",
    );
    let (child, mut stdin, receiver) = launch();
    let response = configure_session(&mut stdin, &receiver, &root, "", r#"[{"line":7}]"#);
    assert!(
        response.contains(r#""verified":true,"line":7"#),
        "breakpoint on a call statement must verify: {response}"
    );
    receive_until(&receiver, r#""command":"launch""#);
    receive_until(&receiver, r#""reason":"breakpoint""#);

    write_request(
        &mut stdin,
        r#"{"seq":10,"type":"request","command":"stackTrace","arguments":{}}"#,
    );
    let stack = receive_until(&receiver, r#""command":"stackTrace""#);
    let top = stack.last().unwrap();
    assert!(
        top.contains(r#""name":"main""#) && top.contains(r#""line":7"#),
        "stack must report main at the breakpoint line: {top}"
    );

    write_request(
        &mut stdin,
        r#"{"seq":11,"type":"request","command":"scopes","arguments":{"frameId":0}}"#,
    );
    let scopes = receive_until(&receiver, r#""command":"scopes""#);
    assert!(scopes.last().unwrap().contains(r#""name":"Locals""#));

    write_request(
        &mut stdin,
        r#"{"seq":12,"type":"request","command":"variables","arguments":{"variablesReference":1}}"#,
    );
    let variables = receive_until(&receiver, r#""command":"variables""#);
    let locals = variables.last().unwrap();
    assert!(
        locals.contains(r#""name":"x""#) && locals.contains("<redacted:int>"),
        "Locals must list x with a redacted summary: {locals}"
    );

    write_request(
        &mut stdin,
        r#"{"seq":13,"type":"request","command":"evaluate","arguments":{"expression":"x + 1","frameId":0}}"#,
    );
    let evaluate = receive_until(&receiver, r#""command":"evaluate""#);
    let result = evaluate.last().unwrap();
    assert!(
        result.contains(r#""success":true"#) && result.contains(r#""type":"int""#),
        "pure evaluate in the selected frame must succeed: {result}"
    );

    write_request(
        &mut stdin,
        r#"{"seq":14,"type":"request","command":"stepIn","arguments":{}}"#,
    );
    receive_until(&receiver, r#""reason":"step""#);
    write_request(
        &mut stdin,
        r#"{"seq":15,"type":"request","command":"stackTrace","arguments":{}}"#,
    );
    let stack = receive_until(&receiver, r#""command":"stackTrace""#);
    let inner = stack.last().unwrap();
    assert!(
        inner.contains(r#""name":"add""#) && inner.contains(r#""line":2"#),
        "stepIn must land on the callee's first statement: {inner}"
    );

    write_request(
        &mut stdin,
        r#"{"seq":16,"type":"request","command":"next","arguments":{}}"#,
    );
    receive_until(&receiver, r#""reason":"step""#);
    write_request(
        &mut stdin,
        r#"{"seq":17,"type":"request","command":"stackTrace","arguments":{}}"#,
    );
    let stack = receive_until(&receiver, r#""command":"stackTrace""#);
    assert!(
        stack.last().unwrap().contains(r#""line":3"#),
        "next must advance one statement: {}",
        stack.last().unwrap()
    );

    write_request(
        &mut stdin,
        r#"{"seq":18,"type":"request","command":"stepOut","arguments":{}}"#,
    );
    receive_until(&receiver, r#""reason":"step""#);
    write_request(
        &mut stdin,
        r#"{"seq":19,"type":"request","command":"stackTrace","arguments":{}}"#,
    );
    let stack = receive_until(&receiver, r#""command":"stackTrace""#);
    let outer = stack.last().unwrap();
    assert!(
        outer.contains(r#""name":"main""#) && outer.contains(r#""line":8"#),
        "stepOut must return to the caller: {outer}"
    );

    write_request(
        &mut stdin,
        r#"{"seq":20,"type":"request","command":"continue","arguments":{}}"#,
    );
    let frames = receive_until(&receiver, r#""event":"terminated""#);
    assert!(frames.iter().any(|f| f.contains(r#""exitCode":0"#)));
    write_request(
        &mut stdin,
        r#"{"seq":90,"type":"request","command":"disconnect","arguments":{}}"#,
    );
    let goodbye = receive_until(&receiver, r#""command":"disconnect""#);
    assert!(goodbye.last().unwrap().contains(r#""success":true"#));
    assert!(wait(child).success());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn stop_on_entry_pauses_before_the_first_statement() {
    let root = project(
        "stop-on-entry",
        "def main() -> None !{observe.record}:\n    x = 1\n    print(x)\n",
    );
    let (child, mut stdin, receiver) = launch();
    configure_session(&mut stdin, &receiver, &root, r#","stopOnEntry":true"#, "[]");
    receive_until(&receiver, r#""command":"launch""#);
    let stopped = receive_until(&receiver, r#""event":"stopped""#);
    assert!(
        !stopped.iter().any(|f| f.contains(r#""event":"output""#)),
        "stopOnEntry must pause before program output: {stopped:?}"
    );
    write_request(
        &mut stdin,
        r#"{"seq":10,"type":"request","command":"stackTrace","arguments":{}}"#,
    );
    let stack = receive_until(&receiver, r#""command":"stackTrace""#);
    let top = stack.last().unwrap();
    assert!(
        top.contains(r#""name":"main""#) && top.contains(r#""line":2"#),
        "entry stop must be main's first statement: {top}"
    );
    write_request(
        &mut stdin,
        r#"{"seq":11,"type":"request","command":"continue","arguments":{}}"#,
    );
    let frames = receive_until(&receiver, r#""event":"terminated""#);
    assert!(frames.iter().any(|f| f.contains(r#""exitCode":0"#)));
    write_request(
        &mut stdin,
        r#"{"seq":90,"type":"request","command":"disconnect","arguments":{}}"#,
    );
    let goodbye = receive_until(&receiver, r#""command":"disconnect""#);
    assert!(goodbye.last().unwrap().contains(r#""success":true"#));
    assert!(wait(child).success());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn unhittable_and_conditional_breakpoints_are_unverified_with_reasons() {
    let root = project(
        "unverified",
        "top = 1\n\n# comment\ndef main() -> None !{observe.record}:\n    y = top\n    print(y)\n",
    );
    let (child, mut stdin, receiver) = launch();
    let response = configure_session(
        &mut stdin,
        &receiver,
        &root,
        "",
        r#"[{"line":1},{"line":2},{"line":3},{"line":5,"condition":"y > 0"},{"line":99}]"#,
    );
    assert!(
        response.contains(r#""verified":false,"line":1,"message":"line runs at module load"#),
        "top-level line must be honestly unverified: {response}"
    );
    for line in [2, 3] {
        assert!(
            response.contains(&format!(
                r#""verified":false,"line":{line},"message":"line has no debuggable statement""#
            )),
            "blank/comment line {line} must be unverified: {response}"
        );
    }
    assert!(
        response.contains(
            r#""verified":false,"line":5,"message":"conditional breakpoints are not supported""#
        ),
        "a condition field must be rejected loudly, never silently ignored: {response}"
    );
    assert!(
        response.contains(r#""verified":false,"line":99,"message":"source line not found""#),
        "out-of-range line must stay unverified: {response}"
    );
    let frames = receive_until(&receiver, r#""event":"terminated""#);
    assert!(frames.iter().any(|f| f.contains(r#""exitCode":0"#)));
    write_request(
        &mut stdin,
        r#"{"seq":90,"type":"request","command":"disconnect","arguments":{}}"#,
    );
    let goodbye = receive_until(&receiver, r#""command":"disconnect""#);
    assert!(goodbye.last().unwrap().contains(r#""success":true"#));
    assert!(wait(child).success());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn breakpoint_statement_pauses_only_when_its_pure_guard_holds() {
    let root = project(
        "breakpoint-stmt",
        "def main() -> None !{observe.record}:\n    x = 1\n    breakpoint when x == 1\n    breakpoint when x == 2\n    print(x)\n",
    );
    let (child, mut stdin, receiver) = launch();
    configure_session(&mut stdin, &receiver, &root, "", "[]");
    receive_until(&receiver, r#""command":"launch""#);
    receive_until(&receiver, r#""reason":"breakpoint""#);
    write_request(
        &mut stdin,
        r#"{"seq":10,"type":"request","command":"stackTrace","arguments":{}}"#,
    );
    let stack = receive_until(&receiver, r#""command":"stackTrace""#);
    assert!(
        stack.last().unwrap().contains(r#""line":3"#),
        "the breakpoint statement must report its own line: {}",
        stack.last().unwrap()
    );
    write_request(
        &mut stdin,
        r#"{"seq":11,"type":"request","command":"continue","arguments":{}}"#,
    );
    let frames = receive_until(&receiver, r#""event":"terminated""#);
    // The second `breakpoint when x == 2` guard is false: no further stop.
    assert_eq!(
        frames
            .iter()
            .filter(|f| f.contains(r#""event":"stopped""#))
            .count(),
        0,
        "a false guard must not pause: {frames:?}"
    );
    assert!(frames.iter().any(|f| f.contains(r#""exitCode":0"#)));
    write_request(
        &mut stdin,
        r#"{"seq":90,"type":"request","command":"disconnect","arguments":{}}"#,
    );
    let goodbye = receive_until(&receiver, r#""command":"disconnect""#);
    assert!(goodbye.last().unwrap().contains(r#""success":true"#));
    assert!(wait(child).success());
    fs::remove_dir_all(root).unwrap();
}
