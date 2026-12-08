//! Native signature registry consistency (release contract §W3: "runtime
//! dispatch is not sufficient language support" — and the registry is not
//! sufficient either unless it provably matches the dispatch tables).
//!
//! Direction 1 (registry → runtime): every `Runtime` row's canonical example
//! dispatches successfully in a scratch session, under the exact spelling the
//! row documents (`math.<name>` or the free builtin).
//!
//! Direction 2 (runtime → registry): the names the runtime actually serves
//! under the `math.` namespace — enumerated from the dispatch tables
//! themselves via `runtime_math_dispatch_names` — are exactly the registry's
//! math rows. A new dispatch arm without a registry row (or vice versa) fails
//! here, loudly.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::LazyLock;

use sema_runtime::native_registry::{self, Availability, MemberKind, NativeModule};

mod common;

/// Interpreter the operator authorized for the pinned-SymPy CAS rows.
fn pinned_python() -> Option<PathBuf> {
    static PYTHON: LazyLock<Option<PathBuf>> =
        LazyLock::new(|| common::oracle_python_or_explain(None, &["sympy"]).map(PathBuf::from));
    PYTHON.clone()
}

fn project(source: &str, module: NativeModule) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("src")).unwrap();
    fs::write(root.path().join("src/main.sema"), source).unwrap();
    let mut config = "[engine]\ndeterministic = true\n[heal]\napply = \"live\"\n".to_string();
    if let Some(python) = pinned_python() {
        let escaped = python
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        config.push_str(&format!("[python]\nbin = \"{escaped}\"\n"));
    }
    if module == NativeModule::Namespace("db.") {
        config.push_str("[db]\npath = \"fixture.sqlite\"\n");
    }
    fs::write(root.path().join("sema.toml"), config).unwrap();
    let input = match module {
        NativeModule::Namespace("json.") => "{\"x\":1}",
        NativeModule::Namespace("toml.") => "x = 1\n",
        NativeModule::Namespace("yaml.") => "x: 1\n",
        NativeModule::Namespace("csv.") => "x,y\n1,2\n",
        _ => "x\n",
    };
    fs::write(root.path().join("x"), input).unwrap();
    fs::write(root.path().join("data.json"), "[1,2]").unwrap();
    fs::write(root.path().join("file.txt"), "evidence").unwrap();
    fs::write(root.path().join("audio.wav"), b"RIFF").unwrap();
    fs::write(root.path().join("image.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    fs::create_dir_all(root.path().join("skills")).unwrap();
    fs::write(
        root.path().join("skills/probe.md"),
        "---\nname: probe\ndescription: Exact evidence\n---\nKeep exact evidence.\n",
    )
    .unwrap();
    fs::write(root.path().join("one-shot.sh"), r#"while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{}}' ;;
    *'"method":"tools/list"'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"probe","description":"test"}]}}' ;;
    *'"method":"tools/call"'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"ok":true}}' ;;
  esac
done
"#).unwrap();
    if module == NativeModule::Namespace("db.") {
        let db = rusqlite::Connection::open(root.path().join("fixture.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE x(x TEXT); INSERT INTO x VALUES ('evidence');")
            .unwrap();
    }
    root
}

fn run_program(source: &str) -> Result<String, String> {
    let root = project(source, NativeModule::Builtin);
    sema_runtime::run_project(root.path()).map(|outcome| outcome.main_result.display())
}

/// Evaluate one expression with the native stdlib modules imported and the
/// given effect row. `kernel_probe` is an f64-lane fixture equation for rows
/// that take one (`math.kernel`).
fn run_expression(expression: &str, effects: &[&str]) -> Result<String, String> {
    let row = effects.join(", ");
    run_program(&format!(
        "import math\nimport lean\nimport smt\nimport cas\nimport latex\nimport python\n\nequation kernel_probe(x: f64) -> f64:\n    return x * x + 1.0\n\ndef main() -> any !{{{row}}}:\n    return {expression}\n"
    ))
}

const CONTEXT_DECLARATIONS: &str = r#"import math
import lean
import smt
import cas
import latex
import python
import physics
import skills
import mcp
import http
import io
import tools
import stream
from std.agents import AgentSpec, AgentEnvelope, Budget
model model_value = model("registry-fixture")
struct RegistryValue:
    value: int
protocol RegistryProtocol:
    start: str -> done
    done: str -> close
equation kernel_probe(x: f64) -> f64:
    return x * x + 1.0
equation physics_rhs(t: f64, y: Vec[f64]) -> Vec[f64]:
    return [0.0 - y[0]]
equation network_rhs(t: f64, y: Vec[f64], drive: f64) -> Vec[f64]:
    return [drive - y[0]]
equation pair_energy(r: f64) -> f64:
    return r * r
equation external_energy(x: f64, y: f64, z: f64) -> f64:
    return x * x + y * y + z * z
equation drift_velocity(x: f64, y: f64, z: f64, t: f64) -> Vec[f64]:
    return [0.0, 0.0, 0.0]
def task_work() -> int !{}:
    return 7
def patch_target() -> int !{}:
    return 1
@provides("transcribe")
def transcript(path: str) -> str !{}:
    return "transcript:" + path
@provides("caption")
def caption_provider(path: str) -> str !{}:
    return "caption:" + path
@provides("ocr")
def ocr_provider(path: str) -> str !{}:
    return "ocr:" + path
@provides("vqa")
def vqa_provider(path: str, question: str) -> str !{}:
    return question + ":" + path
"#;

fn receiver_setup(module: NativeModule, name: &str) -> String {
    match module {
        NativeModule::Receiver("str.") => "    str_value = \" x A \"\n".into(),
        NativeModule::Receiver("list.") => "    list_value = [\"x\", \"z\"]\n".into(),
        NativeModule::Receiver("dict.") => "    dict_value = {\"x\": 1}\n".into(),
        NativeModule::Receiver("Task.") => "    task_value = spawn task_work()\n".into(),
        NativeModule::Receiver("Code.") => "    code_value = compile(\"def staged() -> int !{}:\\n    return 7\\n\")?\n".into(),
        NativeModule::Receiver("StructType.") => "    structtype_value = RegistryValue\n".into(),
        NativeModule::Namespace("mcp.") if name == "close" => "    mcp_session = mcp.connect(\"/bin/sh one-shot.sh\")\n".into(),
        NativeModule::Namespace("Agent.") => "    spec = AgentSpec(name=\"registry_worker\", input_type=\"str\", output_type=\"str\", sem=\"Return exact evidence\", model=\"bounded\", tools=[], completion=\"contract\", budget=Budget(model_calls=1, tokens=64, agent_calls=0, spawn_depth=0))\n    envelope = AgentEnvelope(input_type=\"str\", output_type=\"str\", allowed_models=[\"bounded\"], tools=[], budget=Budget(model_calls=1, tokens=64, agent_calls=0, spawn_depth=0))\n".into(),
        NativeModule::Receiver(receiver) if receiver.starts_with("physics.") => {
            let mut setup = String::from(r#"    particles_value = physics.particles(box=physics.sphere(10nm), dynamics=physics.brownian(310K, 1ns), inputs={"drive": 0.0})
    particles_value.species("A", 1nm, diffusion=Quantity(1e-12, "m^2/s"))
    particles_value.species("B", 1nm, diffusion=Quantity(1e-12, "m^2/s"))
    particles_value.species("C", 1nm, diffusion=Quantity(1e-12, "m^2/s"))
    network_value = physics.network(rhs=network_rhs, count=2, state=[0.0], params={"drive": 0.0}, names=["v"], dt=1ns)
    field_value = physics.field(shape=[2, 2, 2], spacing=1nm, species={"A": Quantity(1e-12, "m^2/s")}, dt=1ns)
    group_value = physics.group({"p": particles_value, "n": network_value, "f": field_value}, dt_sync=1ns)
"#);
            match (receiver, name) {
                ("physics.network.", "set_coupling") => setup.push_str("    network_value.couple(\"v\", [[0, 1]], 1pS, 1pF)\n"),
                ("physics.field.", "set_dirichlet") => setup.push_str("    field_value.dirichlet(\"A\", 1mM, voxels=[[0, 0, 0]])\n"),
                ("physics.field.", "set_source" | "add_source_amount") => setup.push_str("    field_value.source(\"A\", Quantity(0.0, \"mol/s\"), voxels=[[0, 0, 0]])\n"),
                ("physics.particles.", "supply") => setup.push_str("    particles_value.states(\"A\", [\"ready\", \"active\"], [(\"ready\", \"active\", Quantity(1.0, \"s^-1\"))])\n"),
                _ => {}
            }
            setup
        }
        NativeModule::Namespace("physics.") => "    particles_value = physics.particles(box=physics.sphere(10nm), dynamics=physics.brownian(310K, 1ns))\n    frame_value = particles_value.snapshot()\n".into(),
        _ => String::new(),
    }
}

fn run_contextual(
    signature: &native_registry::NativeSignature,
    vm: bool,
) -> Result<String, String> {
    if signature.module == NativeModule::Receiver("Signal.") {
        return run_signal(signature, vm);
    }
    if signature.module == NativeModule::Namespace("net.") {
        return run_network(signature, vm);
    }
    if signature.module == NativeModule::Namespace("http.") {
        return run_http_server(signature, vm);
    }
    let mut effects = signature.effects.to_vec();
    if signature.module == NativeModule::Receiver("Task.") {
        effects.push("agent.spawn");
    }
    let invocation = if signature.module == NativeModule::Math
        && signature.name == "kernel_batch_f32"
        && !sema_kernel::metal_f32::available()
    {
        // Unsupported platforms/deviceless hosts must reject, never return CPU data.
        format!("    expect result = {}:\n        ensure false\n    except KernelError:\n        return \"Metal unavailable\"\n", signature.example)
    } else {
        format!("    return {}\n", signature.example)
    };
    let source = format!(
        "{CONTEXT_DECLARATIONS}\ndef main() -> any !{{{}}}:\n{}{invocation}",
        effects.join(", "),
        receiver_setup(signature.module, signature.name)
    );
    let root = project(&source, signature.module);
    sema_runtime::run_project_vm(root.path(), vm).map(|outcome| outcome.main_result.display())
}

fn run_signal(signature: &native_registry::NativeSignature, vm: bool) -> Result<String, String> {
    let source = format!("{CONTEXT_DECLARATIONS}\ncircuit wait_for_input() -> int !{{}}:\n    signal_value = signal[int](\"approval\")\n    return {}\ndef main() -> int !{{}}:\n    return wait_for_input()\n", signature.example);
    let root = project(&source, signature.module);
    let error = sema_runtime::run_project_vm(root.path(), vm)
        .err()
        .ok_or("signal did not suspend")?;
    if !error.contains("NeedsSignal") {
        return Err(error);
    }
    let runs = sema_runtime::list_circuit_runs(root.path())?;
    if runs.len() != 1 {
        return Err(format!("expected one pending circuit, got {}", runs.len()));
    }
    sema_runtime::deliver_circuit_signal(root.path(), &runs[0], "approval", "7", None)?;
    let value = sema_runtime::resume_circuit_project(root.path(), &runs[0])?
        .main_result
        .display();
    if value != "7" {
        return Err(format!("delivered signal did not round-trip: {value}"));
    }
    Ok(value)
}

/// A nonblocking loopback listener and its address; panics when the host
/// cannot provide one, so setup faults never read as dispatch failures.
fn loopback_listener() -> (std::net::TcpListener, std::net::SocketAddr) {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    (listener, address)
}

fn run_network(signature: &native_registry::NativeSignature, vm: bool) -> Result<String, String> {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};
    let (listener, address) = loopback_listener();
    let is_connect = signature.name == "connect";
    let is_head = signature.name == "head";
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    if is_connect {
                        return Ok::<(), String>(());
                    }
                    stream
                        .set_read_timeout(Some(Duration::from_secs(1)))
                        .map_err(|error| error.to_string())?;
                    stream
                        .set_write_timeout(Some(Duration::from_secs(1)))
                        .map_err(|error| error.to_string())?;
                    let mut request = Vec::new();
                    let mut chunk = [0; 1024];
                    while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                        let count = stream.read(&mut chunk).map_err(|error| error.to_string())?;
                        if count == 0 {
                            return Err("HTTP client closed before headers".into());
                        }
                        request.extend_from_slice(&chunk[..count]);
                        if request.len() > 8192 {
                            return Err("HTTP headers exceeded fixture bound".into());
                        }
                    }
                    let response: &[u8] = if is_head {
                        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    } else {
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                    };
                    stream
                        .write_all(response)
                        .map_err(|error| error.to_string())?;
                    return Ok(());
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(error) => return Err(error.to_string()),
            }
        }
    });
    let source = format!("{CONTEXT_DECLARATIONS}\ndef main() -> any !{{net.connect}}:\n    net_target = \"{address}\"\n    net_url = \"http://{address}/\"\n    return {}\n", signature.example);
    let root = project(&source, signature.module);
    let result =
        sema_runtime::run_project_vm(root.path(), vm).map(|outcome| outcome.main_result.display());
    server
        .join()
        .map_err(|_| "loopback server panicked".to_string())??;
    let value = result?;
    let valid = if is_connect {
        value == "true"
    } else if is_head {
        value.is_empty()
    } else if matches!(signature.name, "fetch" | "request") {
        value.contains("200") && value.contains("\"ok\"")
    } else {
        value == "ok"
    };
    if !valid {
        return Err(format!("unexpected real loopback response: {value}"));
    }
    Ok(value)
}

#[test]
#[ignore = "isolated child for the non-returning HTTP server canonical example"]
fn registry_http_server_child() {
    let root = std::env::var_os("SEMA_REGISTRY_HTTP_ROOT").expect("isolated server fixture root");
    let vm = std::env::var_os("SEMA_REGISTRY_HTTP_VM").is_some();
    sema_runtime::run_project_vm(std::path::Path::new(&root), vm).unwrap();
}

/// This test executable, which hosts the isolated HTTP server child.
fn test_binary() -> PathBuf {
    std::env::current_exe().unwrap()
}

/// The child's stderr, which every caller configures as piped.
fn piped_stderr(child: &mut std::process::Child) -> std::process::ChildStderr {
    child.stderr.take().unwrap()
}

fn run_http_server(
    signature: &native_registry::NativeSignature,
    vm: bool,
) -> Result<String, String> {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Command, Stdio};
    use std::time::Duration;
    let source = format!(
        "{CONTEXT_DECLARATIONS}\ndef main() -> any !{{net.listen}}:\n    return {}\n",
        signature.example
    );
    let root = project(&source, signature.module);
    let mut command = Command::new(test_binary());
    command
        .args([
            "--exact",
            "registry_http_server_child",
            "--ignored",
            "--nocapture",
        ])
        .env("SEMA_REGISTRY_HTTP_ROOT", root.path())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if vm {
        command.env("SEMA_REGISTRY_HTTP_VM", "1");
    } else {
        command.env_remove("SEMA_REGISTRY_HTTP_VM");
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let stderr = piped_stderr(&mut child);
    let (sender, receiver) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else {
                break;
            };
            if let Some(address) = line.strip_prefix("[sema] http.serve listening on http://") {
                let _ = sender.send(address.trim().to_string());
                break;
            }
        }
    });
    let result = (|| {
        let address = receiver
            .recv_timeout(Duration::from_secs(10))
            .map_err(|error| format!("HTTP readiness: {error}"))?;
        let mut stream =
            std::net::TcpStream::connect(&address).map_err(|error| error.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .map_err(|error| error.to_string())?;
        stream
            .write_all(b"GET / HTTP/1.0\r\n\r\n")
            .map_err(|error| error.to_string())?;
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .map_err(|error| error.to_string())?;
        if !response.starts_with("HTTP/1.1 200") || !response.ends_with("\r\n\r\nok") {
            return Err(response);
        }
        Ok(response)
    })();
    let _ = child.kill();
    let _ = child.wait();
    let _ = reader.join();
    result
}

#[test]
fn dynamic_metal_batch_cannot_read_timings_from_a_pure_row() {
    let source = r#"import math
equation identity(x: f64) -> f64:
    return x
def main() -> int !{}:
    operations = {"run": math.kernel_batch_f32}
    mut rejected = false
    expect result = operations["run"](identity, [[0.25]]):
        pass
    except Denied:
        rejected = true
    ensure rejected
    return 19
"#;
    for vm in [false, true] {
        let root = project(source, NativeModule::Math);
        let result =
            sema_runtime::run_project_vm(root.path(), vm).expect("typed clock denial is handled");
        assert_eq!(result.main_result.display(), "19");
    }
}

#[test]
fn every_runtime_row_dispatches_via_its_canonical_example() {
    let mut failures = Vec::new();
    let cas_available = pinned_python().is_some();
    let require_cas = std::env::var("SEMA_REQUIRE_SCIENCE_ORACLES")
        .ok()
        .as_deref()
        == Some("1");
    for signature in native_registry::all() {
        if signature.availability != Availability::Runtime {
            continue;
        }
        if signature.module == NativeModule::Cas && !cas_available {
            if require_cas {
                failures.push(format!(
                    "{}: required pinned CPython 3.12.12 / SymPy 1.14.0 is unavailable",
                    signature.qualified_name()
                ));
            }
            continue;
        }
        for vm in [false, true] {
            if let Err(error) = run_contextual(signature, vm) {
                failures.push(format!(
                    "{} (vm={vm}, example `{}`): {error}",
                    signature.qualified_name(),
                    signature.example
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} registry row(s) do not dispatch at runtime:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn registry_math_rows_are_exactly_the_runtime_dispatch_surface() {
    let dispatch: BTreeSet<&str> = native_registry::runtime_math_dispatch_names()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let registry: BTreeSet<&str> = native_registry::members(NativeModule::Math)
        .map(|signature| signature.name)
        .collect();
    let undocumented: Vec<&&str> = dispatch.difference(&registry).collect();
    let phantom: Vec<&&str> = registry.difference(&dispatch).collect();
    assert!(
        undocumented.is_empty() && phantom.is_empty(),
        "math dispatch/registry drift — dispatched but unregistered: {undocumented:?}; \
         registered but not dispatched: {phantom:?}"
    );
}

#[test]
fn rational_constructor_rows_are_exactly_the_runtime_spellings() {
    let dispatch: BTreeSet<&str> = native_registry::runtime_rational_constructor_names()
        .iter()
        .copied()
        .collect();
    let registry: BTreeSet<&str> = native_registry::members(NativeModule::Builtin)
        .filter(|signature| signature.family == "rational")
        .map(|signature| signature.name)
        .collect();
    assert_eq!(
        dispatch, registry,
        "rational constructor spellings drifted between dispatch and registry"
    );
}

#[test]
fn every_builtin_row_names_a_registered_prelude_builtin() {
    for signature in native_registry::members(NativeModule::Builtin) {
        assert!(
            native_registry::is_free_builtin_name(signature.name),
            "registry row `{}` is not a prelude builtin",
            signature.name
        );
    }
}

#[test]
fn equation_rows_dispatch_inside_equation_blocks() {
    for signature in native_registry::members(NativeModule::Equation) {
        assert_eq!(signature.availability, Availability::EquationOnly);
        let source = format!(
            "equation ode_rhs(t, y) -> any:\n    return [0 - y[0]]\n\nequation dae_residual_system(t, y, ydot) -> any:\n    return [ydot[0] + y[0], y[1] - y[0]^2]\n\nequation optimization_objective(point) -> any:\n    return (point[0] - 1.5)^2 + 2 * (point[1] + 0.5)^2\n\nequation scalar_field(point) -> any:\n    return point[0]^2 + point[1]^2 + point[2]^2\n\nequation vector_field(point) -> any:\n    return [0 - point[1], point[0], point[2]]\n\nequation discrete_update(state) -> any:\n    return [0.5 * state[0] + 1.0]\n\ndef main() -> any !{{}}:\n    x = 2.0\n    y = 3.0\n    equation:\n        result := {}\n    return result\n",
            signature.example
        );
        let rendered = run_program(&source).unwrap_or_else(|error| {
            panic!(
                "equation row `{}` (example `{}`) failed: {error}",
                signature.name, signature.example
            )
        });
        assert_ne!(
            rendered, "None",
            "equation row `{}` produced no runtime value",
            signature.name,
        );
    }
}

#[test]
fn constants_resolve_as_attribute_reads_not_calls() {
    for signature in native_registry::members(NativeModule::Math) {
        if signature.kind != MemberKind::Constant {
            continue;
        }
        // Reading the constant succeeds (direction 1 covers the value read);
        // calling it must fail loudly, never silently succeed.
        let called = run_expression(&format!("math.{}()", signature.name), &[]);
        assert!(
            called.is_err(),
            "calling constant `math.{}` should fail, got {called:?}",
            signature.name
        );
    }
}

#[test]
fn unknown_members_and_wrong_arity_fail_loudly() {
    // Unknown member: typed NameError, not a silent no-op or stub.
    let unknown = run_expression("math.frobnicate(1.0)", &[]);
    assert!(
        unknown.is_err(),
        "unknown math member must fail: {unknown:?}"
    );
    assert!(
        unknown
            .as_ref()
            .unwrap_err()
            .contains("unknown math.frobnicate"),
        "{unknown:?}"
    );
    // Wrong arity on a registered row: typed TypeError.
    let arity = run_expression("math.atan2(1.0)", &[]);
    assert!(arity.is_err(), "wrong arity must fail: {arity:?}");
    // Rejected keywords on a registered row: typed TypeError.
    let keyword = run_expression("math.sqrt(4.0, precision=8)", &[]);
    assert!(keyword.is_err(), "rejected keyword must fail: {keyword:?}");
}
