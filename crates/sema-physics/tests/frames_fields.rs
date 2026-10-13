//! Frame round trip (reference decoder), FTCS field conservation and analytic
//! diffusion, coupling-only network dynamics, and the background runner's
//! determinism.

mod common;

use std::time::Duration;

use sema_physics::field::{self, Field, FieldSpec};
use sema_physics::frame::{self, event_kind, Channel, ChannelData, EngineKind, Event, Frame};
use sema_physics::network::{self, Method, Network, NetworkSpec};
use sema_physics::{Command, Engine, Runner};

fn sample_frame() -> Frame {
    Frame {
        kind: EngineKind::Network,
        frame_id: 7,
        step: 123_456_789_012,
        t: 30.864_197_253,
        dt_keyframe: 1.0 / 30.0,
        count: 3,
        meta: vec![("dt".into(), 2.5e-4), ("time_unit_seconds".into(), 1e-3)],
        channels: vec![
            Channel {
                name: "v".into(),
                unit: "mV".into(),
                shape: vec![3],
                data: ChannelData::F32(vec![-45.5, -21.0, f32::MIN_POSITIVE]),
            },
            Channel {
                name: "pos".into(),
                unit: "um".into(),
                shape: vec![3, 3],
                data: ChannelData::F32((0..9).map(|x| x as f32 * 0.5).collect()),
            },
            Channel {
                name: "code".into(),
                unit: String::new(),
                shape: vec![3],
                data: ChannelData::U8(vec![1, 2, 255]),
            },
            Channel {
                name: "species".into(),
                unit: String::new(),
                shape: vec![3],
                data: ChannelData::U16(vec![0, 65535, 9]),
            },
            Channel {
                name: "id".into(),
                unit: String::new(),
                shape: vec![3],
                data: ChannelData::U32(vec![0, 1, u32::MAX]),
            },
            Channel {
                name: "exact".into(),
                unit: "s".into(),
                shape: vec![1],
                data: ChannelData::F64(vec![std::f64::consts::PI]),
            },
        ],
        events: vec![Event {
            t: 30.5,
            kind: event_kind::COMMAND,
            a: 3,
            b: 9,
            pos: [1.0, -2.0, 3.5],
            payload: [0.25, -0.5],
        }],
        schema_hash: 0,
    }
}

#[test]
fn frame_round_trips_through_the_reference_decoder() {
    let f = sample_frame();
    let bytes = f.encode().unwrap();
    assert_eq!(bytes.len() % 8, 0, "frames are 8-byte aligned");
    assert_eq!(&bytes[0..4], b"SEPF");
    let back = frame::decode(&bytes).unwrap();
    assert_eq!(back.schema_hash, f.compute_schema_hash());
    assert_eq!(
        Frame {
            schema_hash: 0,
            ..back.clone()
        },
        f
    );
    // Channel payloads are 8-byte aligned (typed-array views need it).
    for c in &back.channels {
        let _ = c;
    }
    // Shape changes keep the schema; a renamed channel changes it.
    let mut g = f.clone();
    g.channels[0].shape = vec![2];
    g.channels[0].data = ChannelData::F32(vec![1.0, 2.0]);
    assert_eq!(g.compute_schema_hash(), f.compute_schema_hash());
    g.channels[0].name = "V".into();
    assert_ne!(g.compute_schema_hash(), f.compute_schema_hash());
    // Corruption is detected.
    let mut bad = bytes.clone();
    bad[0] = b'X';
    assert!(frame::decode(&bad).is_err());
    assert!(frame::decode(&bytes[..bytes.len() - 8]).is_err());
    // Bundles: frames back to back after a 16-byte header.
    let f2 = Frame {
        frame_id: 8,
        events: vec![],
        ..f.clone()
    }
    .encode()
    .unwrap();
    let both = frame::bundle(&[&bytes, &f2]).unwrap();
    assert_eq!(&both[0..4], b"SEPM");
    let frames = frame::decode_bundle(&both).unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].frame_id, 7);
    assert_eq!(frames[1].frame_id, 8);
    assert_eq!(frame::decode_bundle(&bytes).unwrap().len(), 1);
}

#[test]
fn frame_channel_offsets_are_aligned() {
    let bytes = sample_frame().encode().unwrap();
    // Walk the table by hand: header, meta, then channel descriptors.
    let channels = u16::from_le_bytes([bytes[52], bytes[53]]) as usize;
    let metas = u16::from_le_bytes([bytes[54], bytes[55]]) as usize;
    let mut pos = 64;
    for _ in 0..metas {
        pos += 1 + bytes[pos] as usize + 8;
    }
    for _ in 0..channels {
        pos += 1 + bytes[pos] as usize; // name
        pos += 1 + bytes[pos] as usize; // unit
        let rank = bytes[pos + 1] as usize;
        pos += 2 + 4 * rank;
        let offset = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap());
        assert_eq!(offset % 8, 0);
        pos += 8;
    }
}

fn box_field(n: usize, d: f64, dt: f64) -> Field {
    Field::new(FieldSpec {
        shape: [n, n, n],
        spacing: 4e-6,
        origin: [0.0; 3],
        species: vec![("g".into(), d)],
        initial: vec![0.0],
        dt,
    })
    .unwrap()
}

#[test]
fn finite_source_amounts_add_without_progress_and_deliver_exactly_once() {
    let mut f = box_field(4, 0.0, 2e-3);
    f.add_source(7, 0, vec![0, 1], 0.0).unwrap();
    for _ in 0..1000 {
        f.add_source_amount(7, 1.6e-18).unwrap();
    }
    let before: std::collections::BTreeMap<_, _> = f.observe().into_iter().collect();
    let credited = before["pending_source_amount.g"];
    assert_eq!(before["source_amount.g"], 0.0);
    assert_eq!(before["sources"], 1.0);
    f.step(1);
    let first: std::collections::BTreeMap<_, _> = f.observe().into_iter().collect();
    assert_eq!(first["source_amount.g"], credited);
    assert_eq!(first["pending_source_amount.g"], 0.0);
    f.step(10_000);
    let after: std::collections::BTreeMap<_, _> = f.observe().into_iter().collect();
    assert_eq!(
        after["source_amount.g"], credited,
        "request gap cannot repeat delivery"
    );
    assert!(after["residual.g"].abs() <= credited * 1e-12);
    assert!(f.add_source_amount(7, -1.0).is_err());
    assert!(f.add_source_amount(7, f64::INFINITY).is_err());
    assert!(f.add_source_amount(8, 1.0).is_err());
    f.add_source_amount(7, f64::MAX).unwrap();
    assert!(f.add_source_amount(7, f64::MAX).is_err());
}

/// Closed box, no sources: Σ c·V is conserved to 1e-12 relative.
#[test]
fn ftcs_closed_box_conserves_mass() {
    let n = 24;
    let mut f = box_field(n, 1e-9, 2e-3);
    let m = f.meta().clone();
    // A lumpy initial profile.
    let mut rng = common::Rng(11);
    let init: Vec<f64> = (0..m.voxels()).map(|_| rng.uniform() * 10.0).collect();
    f.set_concentration(0, &init).unwrap();
    let before = f.amount(0);
    f.step(2000);
    let after = f.amount(0);
    let rel = ((after - before) / before).abs();
    println!("closed box: amount {before:e} -> {after:e} mol, relative change {rel:e}");
    assert!(rel < 1e-12, "relative mass change {rel}");
    assert!(f.residual(0).abs() < 1e-12 * before);
    // The field relaxes toward its mean.
    let c = f.concentration(0);
    let mean = c.iter().sum::<f64>() / c.len() as f64;
    let spread = c.iter().map(|x| (x - mean).abs()).fold(0.0f64, f64::max);
    assert!(spread < 2.0, "spread {spread}");
}

/// A point mass spreads with variance 2·D·t per axis (exact for the
/// discrete FTCS random walk away from the walls).
#[test]
fn ftcs_gaussian_variance_grows_as_2dt() {
    let n = 61; // half-width 120 µm = 6σ at the end: no wall reflection
    let d = 5e-10;
    let dt = 4e-3; // a = D dt/dx² = 0.125 ≤ 1/6
    let mut f = box_field(n, d, dt);
    let m = f.meta().clone();
    let mut init = vec![0.0; m.voxels()];
    let mid = n / 2;
    init[m.index(mid, mid, mid)] = 1000.0;
    f.set_concentration(0, &init).unwrap();
    let steps = 100;
    f.step(steps);
    let t = steps as f64 * dt;
    let c = f.concentration(0);
    let total: f64 = c.iter().sum();
    for axis in 0..3 {
        let mut mean = 0.0;
        let mut second = 0.0;
        for i in 0..n {
            for j in 0..n {
                for k in 0..n {
                    let x = [i, j, k][axis] as f64 * m.spacing;
                    let w = c[m.index(i, j, k)] / total;
                    mean += w * x;
                    second += w * x * x;
                }
            }
        }
        let var = second - mean * mean;
        let expect = 2.0 * d * t;
        let rel = (var - expect).abs() / expect;
        println!("axis {axis}: variance {var:e} m², 2Dt = {expect:e} m², relative error {rel:e}");
        assert!(rel < 1e-6, "axis {axis} variance off by {rel}");
    }
}

#[test]
fn ftcs_stability_limit_is_enforced() {
    let err = Field::new(FieldSpec {
        shape: [4, 4, 4],
        spacing: 4e-6,
        origin: [0.0; 3],
        species: vec![("glucose".into(), 1e-9)],
        initial: vec![5.0],
        dt: 3e-3, // dx²/(6D) = 2.67 ms
    })
    .err()
    .unwrap();
    assert_eq!(err.kind, "StabilityError");
    assert!(err.message.contains("dx²/(6D)"), "{}", err.message);
}

/// A Dirichlet region's value can follow a changing boundary (plasma
/// concentration) without accumulating regions; the jump is booked as
/// exchange so the conservation residual stays at rounding level.
#[test]
fn dirichlet_value_updates_in_place_and_stays_conservative() {
    let mut f = box_field(6, 1e-9, 2e-3);
    let corner = vec![0u32, 1, 2];
    f.add_dirichlet(7, 0, corner.clone(), 5.0).unwrap();
    f.step(10);
    for k in 0..50 {
        f.set_dirichlet_value(7, 5.0 + 0.1 * k as f64).unwrap();
        f.step(1);
    }
    for v in &corner {
        assert_eq!(f.concentration(0)[*v as usize], 5.0 + 0.1 * 49.0);
    }
    let obs: std::collections::BTreeMap<String, f64> = f.observe().into_iter().collect();
    assert_eq!(obs["dirichlet_regions"], 1.0);
    assert!(
        obs["residual.g"].abs() <= 1e-12 * f.amount(0),
        "residual {}",
        obs["residual.g"]
    );
    assert_eq!(
        f.set_dirichlet_value(8, 1.0).unwrap_err().kind,
        "ValueError"
    );
}

/// Sources, Dirichlet voxels and the conservation ledger; sample/slice/frame.
#[test]
fn field_sources_dirichlet_sampling_and_frames() {
    let mut f = box_field(10, 1e-9, 2e-3);
    let m = f.meta().clone();
    let centre = m.voxel_at([20e-6, 20e-6, 20e-6]).unwrap();
    f.add_source(1, 0, vec![centre as u32], 1e-18).unwrap(); // 1 amol/s
    let wall: Vec<u32> = (0..10)
        .flat_map(|j| (0..10).map(move |k| (j * 10 + k) as u32))
        .collect(); // i = 0 plane
    f.add_dirichlet(0, 0, wall, 0.0).unwrap();
    f.step(500);
    let added = 1e-18 * 500.0 * 2e-3;
    let obs: std::collections::BTreeMap<String, f64> = f.observe().into_iter().collect();
    assert!((obs["source_amount.g"] - added).abs() < 1e-30);
    assert!(
        f.residual(0).abs() < 1e-12 * added,
        "residual {}",
        f.residual(0)
    );
    assert!(
        obs["dirichlet_exchange.g"] < 0.0,
        "the absorbing wall removed material"
    );
    let runner = Runner::new(f);
    let p = runner.latest();
    let s = field::sample(&p.data, "g", &[[20e-6, 20e-6, 20e-6], [2e-6, 2e-6, 2e-6]]).unwrap();
    assert!(s[0] > s[1], "{s:?}");
    assert!(field::sample(&p.data, "g", &[[1.0, 0.0, 0.0]]).is_err());
    let (slab, shape) = field::slice(&p.data, "g", 0, 5).unwrap();
    assert_eq!(shape, [10, 10]);
    assert_eq!(slab.len(), 100);
    let fr = field::frame(
        &p,
        &["g".into(), "mask".into()],
        2,
        0,
        0.0,
        runner.take_events(),
    )
    .unwrap();
    let back = frame::decode(&fr.encode().unwrap()).unwrap();
    assert_eq!(back.channel("g").unwrap().shape, vec![5, 5, 5]);
    assert_eq!(back.channel("mask").unwrap().data.to_f64()[0], 1.0);
    assert_eq!(back.meta("stride"), Some(2.0));
}

fn coupling_only_network(count: usize, method: Method) -> Network {
    let src = "equation zero(t: f64, y: Vec[f64], k: f64) -> any:\n    return [0.0 * y[0], k * 0.0 * y[1]]\n";
    let module = sema_core::parser::parse(src).unwrap();
    let sema_core::ast::DeclKind::Equation(eq) = &module.decls[0].kind else {
        panic!()
    };
    let def = std::rc::Rc::new((**eq).clone());
    let k = sema_kernel::Kernel::compile_def(&def, &|_: &str| None).unwrap();
    Network::new(NetworkSpec {
        rhs: k.rhs_fn(2, 1).unwrap(),
        count,
        state_names: vec!["v".into(), "w".into()],
        state_units: vec!["mV".into(), String::new()],
        state: (0..count).flat_map(|i| [i as f64 * 10.0, 1.0]).collect(),
        param_names: vec!["k".into()],
        params: vec![1.0; count],
        method,
        dt: 0.01,
        time_unit: "ms".into(),
        time_unit_seconds: 1e-3,
        output: None,
    })
    .unwrap()
}

/// Coupling alone: two cells relax as V0 − V1 ∝ exp(−2 g/C t); the mean is
/// conserved; RK4 matches the exponential to high order.
#[test]
fn gap_junction_coupling_matches_the_analytic_relaxation() {
    for method in [Method::Heun, Method::Rk4] {
        let mut net = coupling_only_network(2, method);
        // g/C = 100 pS / 10 pF = 10 /s = 0.01 /ms.
        net.couple(0, 0, &[(0, 1)], &[100e-12], &[10e-12]).unwrap();
        net.step(10_000); // 100 ms
        let y = net.state();
        let diff = y[0] - y[2];
        let expect = -10.0 * (-2.0 * 0.01 * 100.0f64).exp();
        let tol = if method == Method::Rk4 { 1e-10 } else { 1e-6 };
        assert!(
            (diff - expect).abs() < tol,
            "{method:?}: {diff} vs {expect}"
        );
        assert!((y[0] + y[2] - 10.0).abs() < 1e-12, "mean conserved");
        assert_eq!(y[1], 1.0, "uncoupled state untouched");
    }
    assert!(Network::check_coupling(
        coupling_only_network(2, Method::Heun).meta(),
        0,
        &[(0, 0)],
        &[1.0],
        &[1.0]
    )
    .is_err());
}

/// `set_coupling_scale` rescales conductances absolutely (not cumulatively):
/// at scale 0.5 the relaxation rate halves; scale 0 uncouples.
#[test]
fn coupling_scale_changes_the_relaxation_rate() {
    let mut net = coupling_only_network(2, Method::Rk4);
    net.couple(4, 0, &[(0, 1)], &[100e-12], &[10e-12]).unwrap();
    net.set_coupling_scale(4, 2.0).unwrap();
    net.set_coupling_scale(4, 0.5).unwrap();
    net.step(10_000); // 100 ms at g/C = 0.005 /ms
    let y = net.state();
    let expect = -10.0 * (-2.0 * 0.005 * 100.0f64).exp();
    assert!(
        (y[0] - y[2] - expect).abs() < 1e-10,
        "{} vs {expect}",
        y[0] - y[2]
    );
    net.set_coupling_scale(4, 0.0).unwrap();
    let before = net.state()[0] - net.state()[2];
    net.step(1000);
    assert_eq!(net.state()[0] - net.state()[2], before, "scale 0 uncouples");
    assert!(net.set_coupling_scale(5, 1.0).is_err());
    assert!(net.set_coupling_scale(4, -1.0).is_err());
    assert!(
        net.couple(4, 0, &[(0, 1)], &[1e-12], &[1e-12]).is_err(),
        "duplicate id rejected"
    );
}

/// Bit-identical results for 1 thread and many threads.
#[test]
fn network_is_bit_identical_across_partition_counts() {
    let run = |parts: usize| -> Vec<f64> {
        let jgk: Vec<f64> = (0..300)
            .map(|i| common::JGK_11 * (0.7 + 0.002 * i as f64))
            .collect();
        let mut net = common::network(300, &jgk, Method::Heun, 0.25);
        net.set_partitions(Some(parts));
        let edges: Vec<(u32, u32)> = (0..299).map(|i| (i, i + 1)).collect();
        net.couple(0, 0, &edges, &[30e-12], &[5300e-15]).unwrap();
        net.step(2000);
        net.state().to_vec()
    };
    let a = run(1);
    for parts in [2, 3, 8] {
        let b = run(parts);
        assert!(
            a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()),
            "{parts} partitions differ"
        );
    }
}

/// The background driver advances whole steps; a run paused at step k is
/// bit-identical to a synchronous advance of k steps, and commands with an
/// explicit `at` land on the same step either way.
#[test]
fn background_run_is_deterministic_and_journals_commands() {
    let make = || {
        let jgk = vec![common::JGK_11; 20];
        let runner = Runner::new(common::network(20, &jgk, Method::Heun, 0.25));
        runner
            .command(Command {
                at: Some(0.05),
                label: "set_input j_gk".into(),
                apply: Box::new(|net: &mut Network| net.set_param(0, &[2.0e-3])),
            })
            .unwrap();
        runner
    };
    let background = make();
    background.run(2.0).unwrap(); // 2 simulated seconds per wall second
    std::thread::sleep(Duration::from_millis(300));
    background.pause().unwrap();
    assert_eq!(background.status(), "paused");
    let steps = background.latest().step;
    assert!(steps > 400, "the driver advanced {steps} steps");
    let obs: std::collections::BTreeMap<String, f64> = background.observe().into_iter().collect();
    assert!(obs["wall_ms_per_step"] > 0.0);
    let sync = make();
    sync.step(steps).unwrap();
    let a = background.latest();
    let b = sync.latest();
    assert_eq!(a.step, b.step);
    assert!(a
        .data
        .y
        .iter()
        .zip(&b.data.y)
        .all(|(x, y)| x.to_bits() == y.to_bits()));
    let ja = background.journal();
    let jb = sync.journal();
    assert_eq!(ja.len(), 1);
    assert_eq!(
        ja[0].step, 200,
        "applied at the first boundary with t >= 50 ms"
    );
    assert_eq!(ja[0].step, jb[0].step);
    let events = background.take_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, event_kind::COMMAND);
    // step() is refused while running; stop() joins the thread.
    background.run(1.0).unwrap();
    assert!(background.step(1).is_err());
    background.stop().unwrap();
    assert_eq!(background.status(), "idle");
    background.step(1).unwrap();
    // Snapshot frames decode.
    let p = background.latest();
    let fr = network::frame(
        &p,
        &[
            "v".into(),
            "fusion".into(),
            "fusion_integral".into(),
            "j_gk".into(),
            "id".into(),
        ],
        1,
        0.0,
        vec![],
    )
    .unwrap();
    let back = frame::decode(&fr.encode().unwrap()).unwrap();
    assert_eq!(back.count, 20);
    assert_eq!(
        back.channel("j_gk").unwrap().data.to_f64()[0],
        2.0e-3f32 as f64
    );
    assert!(network::frame(&p, &["nope".into()], 1, 0.0, vec![]).is_err());
}

/// `observe()` reports one instant while the driver runs: with a constant
/// source, `source_amount` equals rate × time from the same dict (it used to
/// pair the published time with the live engine's ledger).
#[test]
fn observe_reports_one_instant_while_running() {
    let mut f = box_field(8, 1e-9, 2e-3);
    let centre = f.meta().voxel_at([16e-6, 16e-6, 16e-6]).unwrap();
    let rate = 1e-18; // mol/s
    f.add_source(1, 0, vec![centre as u32], rate).unwrap();
    let runner = Runner::new(f);
    runner.run(5.0).unwrap();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(7));
        let obs: std::collections::BTreeMap<String, f64> = runner.observe().into_iter().collect();
        let expected = rate * obs["time"];
        assert!(
            (obs["source_amount.g"] - expected).abs() <= 1e-9 * expected.max(rate * 2e-3),
            "source_amount {} vs rate·time {expected} at t = {}",
            obs["source_amount.g"],
            obs["time"]
        );
    }
    runner.stop().unwrap();
}
