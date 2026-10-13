//! `import physics` end to end (docs/PHYSICS.md): the Sema fixture project
//! (tests/fixtures/physics) in the tree-walker and the VM, boundary errors
//! (dimensions, stability, kernels), `sema check` kernel reporting, and a
//! binary frame served by `http.serve` as a raw `bytes` body.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/physics")
}

/// A fresh project under the target tmp dir: the fixture's `model.sema` plus
/// the given `main.sema` (so run journals never land in the source tree).
fn project(main: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("physics-module")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::copy(fixture().join("sema.toml"), root.join("sema.toml")).unwrap();
    fs::copy(
        fixture().join("src/model.sema"),
        root.join("src/model.sema"),
    )
    .unwrap();
    fs::write(root.join("src/main.sema"), main).unwrap();
    root
}

/// A top-level scalar of the displayed result dict (`{"k": v, ...}`), with
/// string quotes stripped.
fn get(out: &str, key: &str) -> String {
    let pat = format!("\"{key}\": ");
    let at = out
        .find(&pat)
        .unwrap_or_else(|| panic!("no key {key} in {out}"))
        + pat.len();
    let rest = &out[at..];
    let end = rest.find([',', '}']).unwrap_or(rest.len());
    rest[..end].trim().trim_matches('"').to_string()
}

fn num(out: &str, key: &str) -> f64 {
    get(out, key)
        .parse()
        .unwrap_or_else(|_| panic!("{key} is not a number in {out}"))
}

fn run(root: &Path, vm: bool) -> Result<String, String> {
    sema_runtime::run_project_vm(root, vm).map(|o| o.main_result.display())
}

#[test]
fn fixture_project_drives_network_field_snapshots_in_tree_and_vm() {
    let main = fs::read_to_string(fixture().join("src/main.sema")).unwrap();
    for vm in [false, true] {
        let out = run(&project(&main), vm).unwrap_or_else(|e| panic!("vm={vm}: {e}"));
        assert_eq!(get(&out, "kind"), "network", "{out}");
        assert_eq!(get(&out, "count"), "8");
        assert_eq!(get(&out, "channels"), "5");
        assert_eq!(get(&out, "v_unit"), "mV");
        // 200 steps + advance(10 ms) at dt = 50 µs = 200 more.
        assert_eq!(get(&out, "advanced"), "200");
        assert_eq!(num(&out, "steps"), 400.0);
        // couple applies immediately while idle (step 0); set_input(at=5ms)
        // is journaled too.
        assert_eq!(get(&out, "journal"), "2");
        assert_eq!(get(&out, "applied_step"), "0");
        assert_eq!(get(&out, "running"), "running");
        assert_eq!(get(&out, "status"), "idle");
        assert_eq!(get(&out, "bundle_frames"), "2");
        assert_eq!(get(&out, "field_kind"), "field");
        assert_eq!(get(&out, "source"), "0");
        assert_eq!(get(&out, "centre_above_corner"), "true");
        assert_eq!(get(&out, "same_frame"), "true");
        let residual = num(&out, "residual");
        assert!(
            residual.abs() < 1e-24,
            "field conservation residual {residual} mol"
        );
        let mean = num(&out, "plane_mean_mM");
        assert!((4.0..6.0).contains(&mean), "plane mean {mean} mM");
        assert!(num(&out, "frame_bytes") > 64.0);
        assert!(num(&out, "v_max").is_finite());
    }
}

#[test]
fn boundary_errors_are_typed() {
    let cases = [
        // dt is a duration: a length is a DimensionError naming the argument.
        ("physics.network(rhs=fhn, count=2, state=[0.0, 0.0], params={\"a\": 0.7, \"b\": 0.8, \"eps\": 0.08, \"i_ext\": 0.5}, dt=1um)", "DimensionError", "dt must be a"),
        ("physics.network(rhs=fhn, count=2, state=[0.0, 0.0], params={\"a\": 0.7}, dt=1ms)", "ValueError", "params is missing"),
        ("physics.network(rhs=fhn, count=2, state=[0.0, 0.0, 1.0], params={\"a\": 0.7, \"b\": 0.8, \"eps\": 0.08, \"i_ext\": 0.5}, dt=1ms)", "ShapeError", "state must hold 2"),
        ("physics.network(rhs=fhn, count=2, state=[0.0, 0.0], params={\"a\": 0.7, \"b\": 0.8, \"eps\": 0.08, \"i_ext\": 0.5}, dt=1ms, method=\"euler\")", "ValueError", "heun"),
        ("physics.network(rhs=not_kernel, count=1, state=[0.0], params={}, dt=1ms)", "KernelError", "kernel-able"),
        // FTCS stability: dx²/(6D) = 16e-12/(6·1e-9) = 2.67 ms < 3 ms.
        ("physics.field(shape=[4, 4, 4], spacing=4um, species={\"g\": Quantity(1.0e-9, \"m^2/s\")}, dt=3ms)", "StabilityError", "dx²/(6D)"),
        ("physics.field(shape=[4, 4, 4], spacing=4um, species={\"g\": 1.0e-9}, dt=1ms)", "DimensionError", "diffusion coefficient"),
        ("make_network(2).couple(\"v\", [[0, 1]], 50pS, 10pS)", "DimensionError", "capacitance"),
        ("make_network(2).couple(\"v\", [[0, 2]], 50pS, 10pF)", "ValueError", "outside 0..2"),
        ("make_network(2).set_input(\"nope\", 1.0)", "ValueError", "no input/parameter `nope`"),
        ("make_network(2).snapshot([\"nope\"])", "ValueError", "no channel `nope`"),
        ("make_network(2).frobnicate()", "AttributeError", "frobnicate"),
        ("physics.decode(\"text\")", "TypeError", "expects bytes"),
    ];
    for (expr, kind, needle) in cases {
        let main = format!(
            "import physics\nfrom model import fhn, make_network\n\nequation not_kernel(t: f64, y: Vec[f64]) -> any:\n    return [Σ_{{i ∈ 0..4}} y[0]^i]\n\ndef main() -> any !{{}}:\n    return {expr}\n"
        );
        let err = run(&project(&main), false).expect_err(expr);
        assert!(err.contains(kind) && err.contains(needle), "{expr}: {err}");
    }
}

#[test]
fn sema_check_reports_non_kernel_rhs_statically() {
    let main = "import physics\n\nequation not_kernel(t: f64, y: Vec[f64]) -> any:\n    return [Σ_{i ∈ 0..4} y[0]^i]\n\ndef main() -> any !{}:\n    return physics.network(rhs=not_kernel, count=1, state=[0.0], params={}, dt=1ms)\n";
    let diags = sema_runtime::check::check_project(&project(main)).unwrap();
    assert!(
        diags.iter().any(|d| d
            .message
            .contains("KernelError: `physics.network` requires a kernel-able equation")),
        "{:?}",
        diags.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn fetch(port: u16, path: &str) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(mut s) => {
                s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
                write!(
                    s,
                    "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
                let mut buf = Vec::new();
                s.read_to_end(&mut buf).unwrap();
                return buf;
            }
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => panic!("server did not come up: {e}"),
        }
    }
}

fn split_response(resp: &[u8]) -> (String, Vec<u8>) {
    let at = resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("header end");
    (
        String::from_utf8_lossy(&resp[..at]).to_string(),
        resp[at + 4..].to_vec(),
    )
}

/// `http.serve` answers with the frame bytes verbatim, both from a native
/// response dict and from `std.web`'s `raw` builder; the body decodes with
/// the reference decoder.
#[test]
fn http_serves_binary_frames_without_base64() {
    let port = free_port();
    let main = format!(
        "import physics\nimport http\nfrom model import make_network, make_field, chain_edges\nfrom std.web import router, get, serve, raw\n\n\
         def frames(req: dict) -> any !{{}}:\n    net = make_network(8)\n    net.couple(\"v\", chain_edges(8), 50pS, 10pF)\n    net.step(100)\n    field = make_field()\n    field.step(10)\n    return raw(200, \"application/x-sema-frames\", physics.bundle([net.snapshot([\"v\", \"drive_integral\"]), field.snapshot(stride=2)]))\n\n\
         def main() -> any !{{net.listen, net.connect, model.invoke, model.embed, fs.read, clock.read, observe.record, ffi.call, env.read}}:\n    app = router()\n    get(app, \"/frames\", frames)\n    serve(app, {port})\n    return 0\n"
    );
    let root = project(&main);
    std::thread::spawn(move || {
        let _ = sema_runtime::run_project_vm(&root, false);
    });
    let (head, body) = split_response(&fetch(port, "/frames"));
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(
        head.to_ascii_lowercase()
            .contains("content-type: application/x-sema-frames"),
        "{head}"
    );
    assert!(
        head.contains(&format!("Content-Length: {}", body.len()))
            || head
                .to_ascii_lowercase()
                .contains(&format!("content-length: {}", body.len())),
        "{head}"
    );
    let frames = sema_physics::frame::decode_bundle(&body).expect("bundle decodes");
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].kind, sema_physics::EngineKind::Network);
    assert_eq!(frames[0].step, 100);
    assert_eq!(frames[0].channel("v").unwrap().shape, vec![8]);
    assert_eq!(frames[1].kind, sema_physics::EngineKind::Field);
    assert_eq!(frames[1].channel("glucose").unwrap().shape, vec![4, 4, 4]);
}

fn main_with(body: &str, row: &str) -> String {
    format!("import physics\nimport clock\nfrom model import fhn, make_network, make_field, chain_edges\n\ndef main() -> any !{{{row}}}:\n{body}")
}

#[test]
fn finite_field_source_amounts_are_additive_dimension_checked_and_journaled() {
    let body = "    f = make_field()\n    s = f.source(\"glucose\", Quantity(0.0, \"mol/s\"), voxels=[[1, 1, 1]])\n    for _ in range(100):\n        f.add_source_amount(s, Quantity(1.6e-18, \"mol\"))\n    pre = f.observe()\n    ensure pre[\"pending_commands\"] == 0.0\n    ensure pre[\"sources\"] == 1.0\n    f.step(1)\n    first = f.observe()\n    f.step(100)\n    last = f.observe()\n    ensure first[\"source_amount.glucose\"] == last[\"source_amount.glucose\"]\n    ensure last[\"pending_source_amount.glucose\"] == 0.0\n    return {\"delivered\": last[\"source_amount.glucose\"], \"pending\": pre[\"pending_source_amount.glucose\"], \"journal\": len(f.journal())}\n";
    for vm in [false, true] {
        let out =
            run(&project(&main_with(body, "")), vm).unwrap_or_else(|e| panic!("vm={vm}: {e}"));
        assert_eq!(num(&out, "delivered"), num(&out, "pending"));
        assert_eq!(num(&out, "journal"), 101.0);
        for (amount, error) in [
            ("1um", "DimensionError"),
            ("Quantity(-1.0, \"mol\")", "ValueError"),
        ] {
            let bad = format!("    f = make_field()\n    s = f.source(\"glucose\", Quantity(0.0, \"mol/s\"), voxels=[[1, 1, 1]])\n    f.add_source_amount(s, {amount})\n    return 0\n");
            let err = run(&project(&main_with(&bad, "")), vm).unwrap_err();
            assert!(err.contains(error), "{err}");
        }
    }
}

#[test]
fn snapshot_stream_identity_is_explicit_optional_and_bounded() {
    let body = "    n = make_network(2)\n    f = make_field()\n    p = physics.particles(box=physics.periodic(10nm, 10nm, 10nm), dynamics=physics.brownian(310K, 1ns), seed=1)\n    p.species(\"a\", 1nm, diffusion=Quantity(1e-10, \"m^2/s\"))\n    p.place(\"a\", 1)\n    old = physics.decode(n.snapshot())[0]\n    ensure not old[\"meta\"].contains(\"stream_id\")\n    frames = physics.decode(physics.bundle([f.snapshot(stream_id=40), p.snapshot(stream_id=3, entity_id=17, generation=5), n.snapshot(stream_id=4)]))\n    ensure [x[\"meta\"][\"stream_id\"] for x in frames] == [40.0, 3.0, 4.0]\n    ensure frames[1][\"meta\"][\"entity_id\"] == 17.0 and frames[1][\"meta\"][\"generation\"] == 5.0\n    ensure old[\"schema_hash\"] != frames[2][\"schema_hash\"]\n    return {\"streams\": len(frames)}\n";
    for vm in [false, true] {
        let out =
            run(&project(&main_with(body, "")), vm).unwrap_or_else(|e| panic!("vm={vm}: {e}"));
        assert_eq!(num(&out, "streams"), 3.0);
        for name in ["stream_id", "entity_id", "generation"] {
            for id in ["-1", "4294967296"] {
                let bad =
                    format!("    n = make_network(1)\n    n.snapshot({name}={id})\n    return 0\n");
                assert!(run(&project(&main_with(&bad, "")), vm)
                    .unwrap_err()
                    .contains("ValueError"));
            }
        }
    }
}

#[test]
fn reflective_internal_sphere_dispatch_is_dimension_checked_in_tree_and_vm() {
    let body = "    p = physics.particles(box=physics.sphere(5um), dynamics=physics.brownian(310K, 10ms), seed=37, frame_unit=\"um\")\n    p.species(\"granule\", 150nm, diffusion=Quantity(1e-14, \"m^2/s\"))\n    p.exclude_sphere(\"granule\", [0um, 0um, 0um], 2um)\n    p.place(\"granule\", 100)\n    p.step(100)\n    positions = p.read(\"position\")\n    for i in range(100):\n        radius2 = sum([positions[i][k] * positions[i][k] for k in range(3)])\n        ensure radius2 >= 2.15 * 2.15 - 1e-12\n    return {\"particles\": p.observe()[\"particles\"]}\n";
    for vm in [false, true] {
        let out =
            run(&project(&main_with(body, "")), vm).unwrap_or_else(|e| panic!("vm={vm}: {e}"));
        assert_eq!(num(&out, "particles"), 100.0);
        let bad = "    p = physics.particles(box=physics.sphere(5um), dynamics=physics.brownian(310K, 10ms))\n    p.species(\"a\", 150nm, diffusion=Quantity(1e-14, \"m^2/s\"))\n    p.exclude_sphere(\"a\", [0um, 0um, 0um], 2s)\n    return 0\n";
        assert!(run(&project(&main_with(bad, "")), vm)
            .unwrap_err()
            .contains("DimensionError"));
    }
}

/// A `set_*` that would land before its region's timed create is a
/// `ValueError` at the call (it used to panic the interpreter or the driver
/// thread at `apply`); at or after the create it works.
#[test]
fn set_before_timed_create_is_rejected_at_the_call() {
    let early = [
        "    f = make_field()\n    d = f.dirichlet(\"glucose\", 5mM, voxels=[[0, 0, 0]], at=10ms)\n    f.set_dirichlet(d, 1mM, at=2ms)\n    return 0\n",
        "    f = make_field()\n    d = f.dirichlet(\"glucose\", 5mM, voxels=[[0, 0, 0]], at=10ms)\n    f.set_dirichlet(d, 1mM)\n    return 0\n",
        "    f = make_field()\n    s = f.source(\"glucose\", Quantity(1.0e-18, \"mol/s\"), voxels=[[1, 1, 1]], at=10ms)\n    f.set_source(s, Quantity(2.0e-18, \"mol/s\"))\n    return 0\n",
        "    n = make_network(4)\n    c = n.couple(\"v\", chain_edges(4), 50pS, 10pF, at=1ms)\n    n.set_coupling(c, 0.5)\n    return 0\n",
    ];
    for body in early {
        for vm in [false, true] {
            let err = run(&project(&main_with(body, "")), vm).expect_err(body);
            assert!(
                err.contains("ValueError") && err.contains("cannot be changed"),
                "vm={vm} {body}: {err}"
            );
        }
    }
    let ok = "    f = make_field()\n    d = f.dirichlet(\"glucose\", 5mM, voxels=[[0, 0, 0]], at=10ms)\n    f.set_dirichlet(d, 1mM, at=10ms)\n    f.step(5)\n    f.set_dirichlet(d, 2mM, at=16ms)\n    f.step(5)\n    f.set_dirichlet(d, 3mM)\n    j = f.journal()\n    return {\"journal\": len(j), \"errors\": len([e for e in j if e[\"error\"] != None]), \"held\": f.sample(\"glucose\", [[2um, 2um, 2um]])[0]}\n";
    for vm in [false, true] {
        let out = run(&project(&main_with(ok, "")), vm).unwrap_or_else(|e| panic!("vm={vm}: {e}"));
        assert_eq!(get(&out, "journal"), "4", "{out}");
        assert_eq!(get(&out, "errors"), "0", "{out}");
        assert!((num(&out, "held") - 3.0).abs() < 1e-9, "{out}");
    }
}

/// Zero-state networks and absurd sizes are `ValueError`s before stepping or
/// allocation (they divided by zero / aborted on capacity overflow).
#[test]
fn degenerate_and_huge_engines_are_value_errors() {
    let cases = [
        ("physics.network(rhs=empty, count=1, state=[], params={\"k\": 1.0}, dt=1ms)", "at least one state"),
        ("physics.network(rhs=fhn, count=4611686018427387904, state=[0.0, 0.0], params={\"a\": 0.7, \"b\": 0.8, \"eps\": 0.08, \"i_ext\": 0.5}, dt=1ms)", "size limit"),
        ("physics.network(rhs=fhn, count=100000000000, state=[0.0, 0.0], params={\"a\": 0.7, \"b\": 0.8, \"eps\": 0.08, \"i_ext\": 0.5}, dt=1ms)", "size limit"),
        ("physics.field(shape=[1000, 1000, 200], spacing=4um, species={\"g\": Quantity(1.0e-10, \"m^2/s\")}, dt=1ms)", "size limit"),
    ];
    for (expr, needle) in cases {
        let main = format!(
            "import physics\nfrom model import fhn\n\nequation empty(t: f64, y: Vec[f64], k: f64) -> any:\n    return []\n\ndef main() -> any !{{}}:\n    return {expr}\n"
        );
        let err = run(&project(&main), false).expect_err(expr);
        assert!(
            err.contains("ValueError") && err.contains(needle),
            "{expr}: {err}"
        );
    }
}

/// `set_input` converts a Quantity with the construction-time `units={...}`
/// entry (and `set_state` with `state_units`), no `unit=` repeat needed.
#[test]
fn set_input_reuses_construction_units() {
    let body = "    n = physics.network(rhs=fhn, count=2, state=[-1.0, 1.0], params={\"a\": 0.7, \"b\": 0.8, \"eps\": 0.08, \"i_ext\": Quantity(0.5, \"nA\")}, units={\"i_ext\": \"nA\"}, dt=50us, time_unit=\"ms\", names=[\"v\", \"w\"], state_units=[\"mV\", \"\"])\n    n.set_input(\"i_ext\", Quantity(1500.0, \"pA\"))\n    n.set_state(\"v\", Quantity(-0.07, \"V\"))\n    return {\"i_ext\": n.read(\"i_ext\")[0], \"v\": n.read(\"v\")[0]}\n";
    for vm in [false, true] {
        let out =
            run(&project(&main_with(body, "")), vm).unwrap_or_else(|e| panic!("vm={vm}: {e}"));
        assert!((num(&out, "i_ext") - 1.5).abs() < 1e-6, "{out}");
        assert!((num(&out, "v") + 70.0).abs() < 1e-4, "{out}");
    }
}

/// `physics.group`: one clock for a network and a field. Synchronous steps
/// are lock-step; a background run keeps every member at the same time and
/// members report `"grouped"` while it runs.
#[test]
fn engine_group_drives_members_on_one_clock() {
    let body = "    net = make_network(4)\n    field = make_field()\n    g = physics.group({\"net\": net, \"field\": field}, dt_sync=2ms)\n    g.step(5)\n    a = g.advance(10ms)\n    s1 = net.observe()[\"steps\"]\n    s2 = field.observe()[\"steps\"]\n    g.run(0.2)\n    st = g.status()\n    member = net.status()\n    clock.sleep(80ms)\n    g.pause()\n    o = g.observe()\n    g.stop()\n    return {\"advanced\": a, \"net_steps\": s1, \"field_steps\": s2, \"status\": st, \"member\": member, \"skew\": o[\"skew\"], \"t_net\": o[\"time.net\"], \"t_field\": o[\"time.field\"], \"after\": net.status(), \"members\": len(g.members())}\n";
    let out =
        run(&project(&main_with(body, "clock.sleep")), false).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(get(&out, "advanced"), "5", "{out}");
    assert_eq!(num(&out, "net_steps"), 400.0, "{out}");
    assert_eq!(num(&out, "field_steps"), 10.0, "{out}");
    assert_eq!(get(&out, "status"), "running");
    assert_eq!(get(&out, "member"), "grouped");
    assert_eq!(num(&out, "skew"), 0.0, "{out}");
    assert!(num(&out, "t_net") > 0.02, "{out}");
    assert_eq!(get(&out, "after"), "idle");
    assert_eq!(get(&out, "members"), "2");
    let bad = "    net = make_network(4)\n    return physics.group([net], dt_sync=75us)\n";
    let err = run(&project(&main_with(bad, "")), false).expect_err("dt_sync");
    assert!(
        err.contains("ValueError") && err.contains("whole multiple"),
        "{err}"
    );
}

/// Members created together report exactly zero skew even when a member's
/// unit-converted dt is not exactly representable (50 us in ms units): group
/// times come from whole sync intervals, not each member's rounded float clock.
#[test]
fn lock_stepped_group_members_report_exactly_zero_skew() {
    let body = "    net = make_network(4)\n    field = make_field()\n    g = physics.group({\"net\": net, \"field\": field}, dt_sync=2ms)\n    g.advance(100ms)\n    o = g.observe()\n    return {\"skew\": o[\"skew\"], \"same\": o[\"time.net\"] == o[\"time.field\"]}\n";
    for vm in [false, true] {
        let out =
            run(&project(&main_with(body, "")), vm).unwrap_or_else(|e| panic!("vm={vm}: {e}"));
        assert_eq!(num(&out, "skew"), 0.0, "vm={vm}: {out}");
        assert_eq!(get(&out, "same"), "true", "vm={vm}: {out}");
    }
}

/// A queued `add` with a position outside the box, and a negative
/// placement temperature, fail at the call like the immediate forms.
#[test]
fn queued_placements_validate_at_the_call() {
    let cases = [
        ("    sim = physics.particles(box=physics.sphere(50nm), dynamics=physics.brownian(310K, 1ns), seed=1)\n    sim.species(\"a\", 1nm, diffusion=Quantity(1.0e-10, \"m^2/s\"))\n    sim.add(\"a\", [[200nm, 0nm, 0nm]], at=2ns)\n    return 0\n", "outside the sphere box"),
        ("    sim = physics.particles(box=physics.periodic(100nm, 100nm, 100nm), dynamics=physics.langevin(310K, Quantity(1.0e9, \"1/s\"), 1ps), seed=1)\n    sim.species(\"a\", 1nm, mass=Quantity(1.0e-20, \"kg\"))\n    sim.place(\"a\", 3, temperature=Quantity(-10.0, \"K\"), at=2ps)\n    return 0\n", "temperature must be finite and non-negative"),
    ];
    for (body, needle) in cases {
        let err = run(&project(&main_with(body, "")), false).expect_err(body);
        assert!(
            err.contains("ValueError") && err.contains(needle),
            "{body}: {err}"
        );
    }
}

/// kernel_check: a `.pair` call on an imported module is a module function,
/// not a particle method; equations resolve per module, so a same-named
/// equation in another module never stands in.
#[test]
fn kernel_check_has_no_cross_module_false_positives() {
    let main = "import physics\nimport helper\n\nequation series(r: f64) -> f64:\n    return Σ_{i ∈ 0..4} r^i\n\nequation decay(t: f64, y: Vec[f64], k: f64) -> any:\n    return [-k * y[0]]\n\ndef main() -> any !{}:\n    helper.pair(energy=series)\n    return physics.network(rhs=decay, count=1, state=[1.0], params={\"k\": 1.0}, dt=1ms)\n";
    let root = project(main);
    fs::write(
        root.join("src/helper.sema"),
        "pub def pair(energy: any) -> any !{}:\n    return energy\n",
    )
    .unwrap();
    fs::write(
        root.join("src/zz_helper.sema"),
        "pub equation decay(x: f64) -> f64:\n    return Σ_{i ∈ 0..4} x^i\n",
    )
    .unwrap();
    let diags = sema_runtime::check::check_project(&root).unwrap();
    let kernel: Vec<&String> = diags
        .iter()
        .map(|d| &d.message)
        .filter(|m| m.contains("KernelError"))
        .collect();
    assert!(kernel.is_empty(), "{kernel:?}");
    // The genuine case still reports: a local non-kernel rhs.
    let bad = "import physics\nfrom zz_helper import decay\n\ndef main() -> any !{}:\n    return physics.network(rhs=decay, count=1, state=[1.0], params={}, dt=1ms)\n";
    let root = project(bad);
    fs::write(
        root.join("src/zz_helper.sema"),
        "pub equation decay(x: f64) -> f64:\n    return Σ_{i ∈ 0..4} x^i\n",
    )
    .unwrap();
    let diags = sema_runtime::check::check_project(&root).unwrap();
    assert!(
        diags
            .iter()
            .any(|d| d.message.contains("KernelError: `physics.network`")),
        "{:?}",
        diags.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

#[test]
fn interacting_reaction_placement_is_explicit_and_rejection_is_atomic() {
    let main = r#"
import physics
def main() -> dict !{}:
    sim = physics.particles(box=physics.periodic(120nm,120nm,120nm), dynamics=physics.brownian(310K,0.01ns))
    sim.species("dimer",2.01nm,diffusion=Quantity(0.0,"m^2/s"))
    sim.species("monomer",1.52nm,diffusion=Quantity(0.0,"m^2/s"))
    sim.reaction_placement(policy="nonoverlap")
    sim.split("dimer",["monomer","monomer"],Quantity(1.0e12,"1/s"),1nm,name="blocked")
    sim.conserve("insulin",{"dimer":2,"monomer":1})
    sim.place("dimer",positions=[[60nm,60nm,60nm]])
    before = list(sim.read("id"))
    sim.step()
    o = sim.observe()
    return {"count":o["particles"],"rejected":o["reaction_rejections.blocked"],"reacted":o["reactions.blocked"],"inventory":o["conserved.insulin"],"same_ids":list(sim.read("id"))==before}
"#;
    for vm in [false, true] {
        let out = run(&project(main), vm).unwrap_or_else(|e| panic!("vm={vm}: {e}"));
        assert_eq!(num(&out, "count"), 1.0);
        assert_eq!(num(&out, "rejected"), 1.0);
        assert_eq!(num(&out, "reacted"), 0.0);
        assert_eq!(num(&out, "inventory"), 2.0);
        assert_eq!(get(&out, "same_ids"), "true");
    }
}
