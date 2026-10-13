//! Regressions for the physics review (2026-10-10): panic-safe pool, fallible
//! commands, wall-bounded driver chunks, engine groups, particle placement
//! and integrator fixes, checked size arithmetic.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use sema_core::ast::DeclKind;
use sema_core::math_ast::EquationDef;
use sema_kernel::Kernel;
use sema_physics::field::{Field, FieldSpec};
use sema_physics::frame::{self, Channel, ChannelData, EngineKind, Frame};
use sema_physics::particles::{
    Auto, Bound, BoundFn, Cutoff, Dynamics, ExternalSpec, Geometry, PairSpec, Particles,
    ParticlesSpec, PlaceRule, Region, Species, Wall,
};
use sema_physics::pool::Pool;
use sema_physics::{Command, Engine, Group, PhysicsError, Runner};

const SRC: &str = r#"
equation push(x: f64, t: f64, c: f64) -> f64:
    return -c * x * t

equation lj(r: f64, eps: f64, sigma: f64) -> f64:
    return 4.0 * eps * ((sigma / r) ^ 12 - (sigma / r) ^ 6)
"#;

fn defs() -> BTreeMap<String, Rc<EquationDef>> {
    let module = sema_core::parser::parse(SRC).expect("source parses");
    module
        .decls
        .into_iter()
        .filter_map(|d| match d.kind {
            DeclKind::Equation(eq) => Some((eq.name.clone(), Rc::new(*eq))),
            _ => None,
        })
        .collect()
}

fn bind(def: &Rc<EquationDef>, k: Kernel, auto: &[Auto], fixed: &[(&str, f64)]) -> BoundFn {
    let names: Vec<String> = def.params.iter().map(|p| p.name.clone()).collect();
    let fixed: Vec<(String, f64)> = fixed.iter().map(|(n, v)| (n.to_string(), *v)).collect();
    let bound = Bound::new("test", &def.name, &names, auto, &fixed, &[]).expect("binds");
    BoundFn {
        f: k.scalar_fn().expect("scalar"),
        bound,
    }
}

fn kernel(
    defs: &BTreeMap<String, Rc<EquationDef>>,
    name: &str,
    auto: &[Auto],
    fixed: &[(&str, f64)],
) -> BoundFn {
    let none = |_: &str| None;
    bind(
        &defs[name],
        Kernel::compile_def(&defs[name], &none).expect("kernel-able"),
        auto,
        fixed,
    )
}

fn derived(
    defs: &BTreeMap<String, Rc<EquationDef>>,
    name: &str,
    var: &str,
    auto: &[Auto],
    fixed: &[(&str, f64)],
) -> BoundFn {
    let none = |_: &str| None;
    let (def, k) = sema_kernel::derive_def(&defs[name], var, &none).expect("derivable");
    bind(&def, k, auto, fixed)
}

fn particles(geometry: Geometry, dynamics: Dynamics, stride: u64) -> Particles {
    Particles::new(ParticlesSpec {
        geometry,
        wall: Wall::Reflect,
        dynamics,
        seed: 3,
        frame_unit: "nm".into(),
        frame_unit_m: 1e-9,
        stride,
        inputs: Vec::new(),
    })
    .expect("engine")
}

fn species(name: &str, radius: f64, mass: f64) -> Species {
    Species {
        name: name.into(),
        radius,
        diffusion: 1e-12,
        mass,
        charge: 0.0,
    }
}

fn brownian() -> Dynamics {
    Dynamics::Brownian {
        temperature: 310.0,
        dt: 1e-9,
    }
}

fn field(dt: f64) -> Field {
    Field::new(FieldSpec {
        shape: [6, 6, 6],
        spacing: 4e-6,
        origin: [0.0; 3],
        species: vec![("g".into(), 1e-10)],
        initial: vec![1.0],
        dt,
    })
    .unwrap()
}

/// A panicking partition no longer kills its worker or leaves the barrier
/// waiting: the panic re-raises on the caller and the pool keeps working.
#[test]
fn pool_survives_panicking_partitions() {
    let pool = Pool::new(4);
    for bad in [0usize, 2] {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pool.run(&|k| {
                if k == bad {
                    panic!("partition {k} fails");
                }
            })
        }));
        assert!(
            result.is_err(),
            "partition {bad}'s panic reaches the caller"
        );
    }
    let hits = AtomicUsize::new(0);
    pool.run(&|_| {
        hits.fetch_add(1, Ordering::Relaxed);
    });
    assert_eq!(
        hits.load(Ordering::Relaxed),
        4,
        "every worker still runs its partition"
    );
}

/// A queued command that fails when it lands is journaled with its error
/// (it used to `.expect()` and abort the interpreter or kill the driver).
#[test]
fn failing_command_is_journaled_not_panicking() {
    let runner = Runner::new(field(1e-3));
    runner
        .command(Command {
            at: Some(5e-3),
            label: "set_dirichlet 0".into(),
            apply: Box::new(|f: &mut Field| f.set_dirichlet_value(0, 1.0)),
        })
        .unwrap();
    runner.step(10).unwrap();
    let journal = runner.journal();
    assert_eq!(journal.len(), 1);
    assert!(
        journal[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("no Dirichlet region 0")),
        "{journal:?}"
    );
    let obs: BTreeMap<String, f64> = runner.observe().into_iter().collect();
    assert_eq!(obs["failed_commands"], 1.0);
    assert_eq!(obs["pending_commands"], 0.0);
    runner.step(1).unwrap();
}

/// An engine that costs ~100 µs per 1 µs step.
struct Slow {
    steps: u64,
}

impl Engine for Slow {
    type Published = ();
    const KIND: EngineKind = EngineKind::Field;
    fn dt(&self) -> f64 {
        1e-6
    }
    fn time(&self) -> f64 {
        self.steps as f64 * 1e-6
    }
    fn steps(&self) -> u64 {
        self.steps
    }
    fn step(&mut self, n: u64) {
        for _ in 0..n {
            let t = Instant::now();
            while t.elapsed() < Duration::from_micros(100) {
                std::hint::spin_loop();
            }
            self.steps += 1;
        }
    }
    fn publish(&self, _into: &mut ()) {}
    fn observe(&self) -> Vec<(String, f64)> {
        Vec::new()
    }
}

/// The first chunk after `run()` has no timing; it used to run the whole
/// backlog (minutes) under the engine lock. Chunks are now wall-bounded.
#[test]
fn driver_chunks_are_wall_bounded() {
    let runner = Runner::new(Slow { steps: 0 });
    runner.run(1000.0).unwrap();
    std::thread::sleep(Duration::from_millis(60));
    let start = Instant::now();
    runner.pause().unwrap();
    let waited = start.elapsed();
    assert!(
        waited < Duration::from_millis(40),
        "pause() waited {waited:?}"
    );
    assert!(runner.latest().step > 0);
    runner.stop().unwrap();
}

/// Group members advance on one clock: a background group run paused after
/// k intervals equals advancing each member k·dt_sync/dt synchronously.
#[test]
fn group_run_is_lock_step_and_deterministic() {
    let make = || {
        let a = Runner::new(field(1e-3));
        let b = Runner::new(field(5e-4));
        a.command(Command {
            at: Some(4e-3),
            label: "set_concentration".into(),
            apply: Box::new(|f: &mut Field| f.set_concentration(0, &vec![2.0; 216])),
        })
        .unwrap();
        (a, b)
    };
    let (a, b) = make();
    let group = Group::new(
        vec![("a".into(), a.member()), ("b".into(), b.member())],
        Some(2e-3),
    )
    .unwrap();
    assert!(
        Group::new(vec![("a".into(), a.member())], Some(1.5e-3)).is_err(),
        "dt_sync must be a multiple of dt"
    );
    group.run(0.5).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(a.status(), "grouped");
    assert!(a.step(1).is_err() && a.run(1.0).is_err());
    group.pause();
    assert_eq!(a.status(), "paused");
    let obs: BTreeMap<String, f64> = group.observe().into_iter().collect();
    let k = obs["intervals"] as u64;
    assert!(k > 5, "{obs:?}");
    assert_eq!(obs["skew"], 0.0);
    assert_eq!(a.latest().step, 2 * k);
    assert_eq!(b.latest().step, 4 * k);
    let (sa, sb) = make();
    sa.step(2 * k).unwrap();
    sb.step(4 * k).unwrap();
    assert!(a.latest().data.c[0]
        .iter()
        .zip(&sa.latest().data.c[0])
        .all(|(x, y)| x.to_bits() == y.to_bits()));
    assert!(b.latest().data.c[0]
        .iter()
        .zip(&sb.latest().data.c[0])
        .all(|(x, y)| x.to_bits() == y.to_bits()));
    assert_eq!(a.journal()[0].step, sa.journal()[0].step);
    // Synchronous group steps stay lock-step too.
    group.step(3).unwrap();
    assert_eq!(a.latest().step, 2 * k + 6);
    assert_eq!(b.latest().step, 4 * k + 12);
    group.stop();
    a.step(1).unwrap();
}

#[test]
fn frequent_group_pause_reads_preserve_partial_clock_progress() {
    let a = Runner::new(field(1e-3));
    let b = Runner::new(field(2e-3));
    let group = Group::new(
        vec![("a".into(), a.member()), ("b".into(), b.member())],
        Some(0.1),
    )
    .unwrap();
    // Every running segment is shorter than dt_sync/rate. Losing the
    // fractional interval on each read would prevent all progress.
    for _ in 0..25 {
        group.run(1.0).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        group.pause();
        assert_eq!(
            group.observe().into_iter().collect::<BTreeMap<_, _>>()["skew"],
            0.0
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let before: BTreeMap<_, _> = group.observe().into_iter().collect();
    assert!(before["intervals"] >= 3.0, "{before:?}");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        group.observe().into_iter().collect::<BTreeMap<_, _>>()["intervals"],
        before["intervals"]
    );
    group.run(1.0).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    group.pause();
    let after: BTreeMap<_, _> = group.observe().into_iter().collect();
    assert!(
        after["intervals"] <= before["intervals"] + 1.0,
        "paused wall time must not become a catch-up backlog"
    );
    group.stop();
}

#[test]
fn low_rate_group_quantization_is_not_lag() {
    let a = Runner::new(field(0.001));
    let b = Runner::new(field(0.002));
    let group = Group::new(
        vec![("a".into(), a.member()), ("b".into(), b.member())],
        Some(0.1),
    )
    .unwrap();
    let start = Instant::now();
    group.run(0.25).unwrap();
    std::thread::sleep(Duration::from_millis(2450));
    group.pause();
    let elapsed = start.elapsed().as_secs_f64();
    let obs: BTreeMap<_, _> = group.observe().into_iter().collect();
    assert!(
        (obs["time"] - elapsed * 0.25).abs() < 0.12,
        "normal interval quantization: {obs:?}, wall={elapsed}"
    );
    assert_eq!(
        obs["lag_resets"], 0.0,
        "normally due 400 ms wall intervals are not overload"
    );
    assert_eq!(obs["skew"], 0.0);
    group.stop();
}

#[test]
fn accelerated_standalone_handoff_stays_quiescent() {
    let a = Runner::new(field(0.001));
    let b = Runner::new(field(0.001));
    let group = Group::new(
        vec![("a".into(), a.member()), ("b".into(), b.member())],
        Some(0.01),
    )
    .unwrap();
    for _ in 0..100 {
        a.run(1000.0).unwrap();
        std::thread::sleep(Duration::from_micros(150));
        a.pause().unwrap();
        let origins = [a.latest().time, b.latest().time];
        group.run(10.0).unwrap();
        std::thread::sleep(Duration::from_millis(2));
        group.pause();
        let elapsed = [a.latest().time - origins[0], b.latest().time - origins[1]];
        assert!(
            (elapsed[0] - elapsed[1]).abs() < 1e-10,
            "standalone work escaped the paused handoff: {elapsed:?}"
        );
    }
    group.stop();
    a.stop().unwrap();
}

/// With a keyframe stride, names resolve against the live description and
/// placements show up immediately (the keyframe was captured only at stride
/// boundaries, so a `place` between them was invisible).
#[test]
fn stride_keyframe_tracks_configuration() {
    let runner = Runner::new(particles(Geometry::Periodic([100e-9; 3]), brownian(), 10));
    runner
        .command_now("species a".into(), |e| {
            e.add_species(species("a", 1e-9, 0.0))
        })
        .unwrap();
    runner
        .command_now("place a 5".into(), |e| {
            e.place(0, PlaceRule::Random, 5, None, None)
        })
        .unwrap();
    runner.step(3).unwrap();
    let latest = runner.latest();
    assert!(latest
        .data
        .meta
        .as_ref()
        .unwrap()
        .species_index("a")
        .is_ok());
    assert_eq!(latest.data.pos.len(), 5);
    runner
        .command_now("place a 5".into(), |e| {
            e.place(0, PlaceRule::Random, 5, None, None)
        })
        .unwrap();
    assert_eq!(runner.latest().data.pos.len(), 10);
}

#[test]
fn held_live_channels_follow_realised_reactions_between_production_keyframes() {
    use sema_physics::particles::{channel_values, Placement, ReactionKind, ReactionSpec};
    let runner = Runner::new(particles(Geometry::Periodic([100e-9; 3]), brownian(), 10));
    runner
        .command_now("configure dimer dissociation".into(), |engine| {
            let monomer = engine.add_species(species("monomer", 1e-9, 0.0))?;
            let dimer = engine.add_species(species("dimer", 2e-9, 0.0))?;
            engine.add_reaction(ReactionSpec {
                name: "dissociate".into(),
                rate: 1e12,
                kind: ReactionKind::Split {
                    c: dimer,
                    products: vec![monomer, monomer],
                    separation: 4e-9,
                    placement: Placement::Uniform,
                },
            })?;
            engine.place(dimer, PlaceRule::Random, 1, None, None)?;
            Ok(())
        })
        .unwrap();
    let keyframe = runner.latest();
    let old_ids = channel_values(&keyframe.data, "id").unwrap().0;
    assert_eq!(
        channel_values(&keyframe.data, "species").unwrap().0,
        vec![1.0]
    );
    runner.step(1).unwrap();
    let stats = runner.observe();
    assert_eq!(
        stats
            .iter()
            .find(|(key, _)| key == "count.dimer")
            .unwrap()
            .1,
        0.0
    );
    assert_eq!(
        runner.latest().data.step,
        0,
        "step 1 is not a production stride-10 keyframe"
    );
    assert_eq!(
        channel_values(&runner.latest().data, "id").unwrap().0,
        old_ids
    );
    let (ids, shape, _) = runner
        .read_idle(|engine| engine.read_channel("id"))
        .unwrap()
        .unwrap();
    let species = runner
        .read_idle(|engine| engine.read_channel("species"))
        .unwrap()
        .unwrap()
        .0;
    let positions = runner
        .read_idle(|engine| engine.read_channel("position"))
        .unwrap()
        .unwrap();
    assert_eq!(shape, vec![2]);
    assert_eq!(species, vec![0.0, 0.0]);
    assert!(
        !ids.iter()
            .zip(&species)
            .any(|(id, species)| old_ids.contains(id) && *species == 1.0),
        "the consumed dimer ancestry cannot remain exposed"
    );
    assert_eq!(positions.1, vec![2, 3]);
    assert_eq!(positions.0.len(), 6);
    assert!(positions.0.iter().all(|value| value.is_finite()));
    assert_eq!(
        runner.latest().data.step,
        0,
        "channel queries do not advance or refresh the visual keyframe"
    );
    let member = runner.member();
    let paused = member.join().unwrap();
    assert!(
        runner
            .read_idle(|engine| engine.read_channel("id"))
            .is_none(),
        "grouped reads retain published semantics"
    );
    member.release(paused);
    runner.pause().unwrap();
    assert_eq!(
        runner
            .read_idle(|engine| engine.read_channel("id"))
            .unwrap()
            .unwrap()
            .0,
        ids
    );
}

/// Velocity Verlet with F = c·t (from U = −c·x·t) integrates v = c t²/2
/// exactly (trapezoid on a linear force); forces at x_{n+1} used to be
/// evaluated at t_n, lagging a full step.
#[test]
fn verlet_time_dependent_force_is_not_a_step_late() {
    let d = defs();
    let c = 1.0;
    let auto = [Auto::X, Auto::T];
    let mut p = particles(
        Geometry::Periodic([1.0; 3]),
        Dynamics::Verlet { dt: 1e-3 },
        1,
    );
    p.add_species(species("m", 0.0, 1.0)).unwrap();
    p.add_external(ExternalSpec {
        species: vec![0],
        energy: kernel(&d, "push", &auto, &[("c", c)]),
        grad: [
            Some(derived(&d, "push", "x", &auto, &[("c", c)])),
            None,
            None,
        ],
    })
    .unwrap();
    p.place(
        0,
        PlaceRule::Positions(vec![[0.5, 0.5, 0.5]]),
        1,
        None,
        None,
    )
    .unwrap();
    for n in 1..=4u32 {
        p.step(1);
        let t = f64::from(n) * 1e-3;
        let v = p.velocities()[0][0];
        assert!(
            (v - c * t * t / 2.0).abs() < 1e-15,
            "step {n}: v = {v:e}, exact {:e}",
            c * t * t / 2.0
        );
    }
}

/// Negative or non-finite temperatures are rejected (they gave NaN velocities).
#[test]
fn place_rejects_negative_temperature() {
    let mut p = particles(
        Geometry::Periodic([100e-9; 3]),
        Dynamics::Langevin {
            temperature: 310.0,
            friction: 1e9,
            dt: 1e-12,
        },
        1,
    );
    p.add_species(species("a", 1e-9, 1e-20)).unwrap();
    let e = p
        .place(0, PlaceRule::Random, 3, None, Some(-10.0))
        .unwrap_err();
    assert_eq!(e.kind, "ValueError");
    assert!(p
        .place(0, PlaceRule::Random, 3, None, Some(f64::NAN))
        .is_err());
    assert_eq!(p.positions().len(), 0);
    assert!(p.meta().check_place(0, None, 3, Some(-1.0)).is_err());
}

/// Point particles (radius 0) are rejected inside existing finite particles.
#[test]
fn point_particles_avoid_existing_particles() {
    let mut p = particles(Geometry::Periodic([100e-9; 3]), brownian(), 1);
    p.add_species(species("big", 30e-9, 0.0)).unwrap();
    p.add_species(species("tracer", 0.0, 0.0)).unwrap();
    p.place(0, PlaceRule::Positions(vec![[50e-9; 3]]), 1, None, None)
        .unwrap();
    p.place(1, PlaceRule::Random, 200, None, None).unwrap();
    let big = p.positions()[0];
    for q in &p.positions()[1..] {
        let d: f64 = (0..3).map(|k| (q[k] - big[k]).powi(2)).sum::<f64>().sqrt();
        assert!(d >= 30e-9, "tracer at {d:e} m inside the big particle");
    }
}

/// A placement region crossing a periodic boundary keeps its wrapped part.
#[test]
fn periodic_regions_wrap() {
    let l = 100e-9;
    let mut p = particles(Geometry::Periodic([l; 3]), brownian(), 1);
    p.add_species(species("a", 0.0, 0.0)).unwrap();
    p.place(
        0,
        PlaceRule::Random,
        400,
        Some(Region::Ball {
            centre: [0.0; 3],
            radius: 20e-9,
        }),
        None,
    )
    .unwrap();
    let mut octants = [0usize; 8];
    for q in p.positions() {
        let o = (0..3).fold(0, |acc, k| acc * 2 + usize::from(q[k] > l / 2.0));
        octants[o] += 1;
    }
    assert!(octants.iter().all(|n| *n > 0), "octants {octants:?}");
    p.place(
        0,
        PlaceRule::Random,
        10,
        Some(Region::Aabb {
            lo: [-30e-9; 3],
            hi: [-10e-9; 3],
        }),
        None,
    )
    .unwrap();
    assert_eq!(p.positions().len(), 410);
}

/// Explicit positions are validated by the static check used at the call
/// for queued `add` (finite, inside the box for the radius).
#[test]
fn explicit_positions_validate_statically() {
    let mut p = particles(Geometry::Sphere(50e-9), brownian(), 1);
    p.add_species(species("a", 1e-9, 0.0)).unwrap();
    let meta = p.meta().clone();
    let e = meta
        .check_place(0, Some(&[[200e-9, 0.0, 0.0]]), 1, None)
        .unwrap_err();
    assert!(
        e.message.contains("outside the sphere box"),
        "{}",
        e.message
    );
    assert!(meta
        .check_place(0, Some(&[[f64::NAN, 0.0, 0.0]]), 1, None)
        .is_err());
    assert!(meta
        .check_place(0, None, sema_physics::MAX_PARTICLES + 1, None)
        .is_err());
    assert!(meta
        .check_place(0, Some(&[[10e-9, 0.0, 0.0]]), 1, None)
        .is_ok());
}

/// An extreme-aspect box gives ~1e10 cells per axis before the cap loop: the
/// cell-count product is checked instead of overflowing.
#[test]
fn flat_box_cell_grid_does_not_overflow() {
    let d = defs();
    let mut p = particles(Geometry::Periodic([1.0, 1.0, 1e-30]), brownian(), 1);
    p.add_species(species("a", 0.0, 0.0)).unwrap();
    let auto = [Auto::R];
    let fixed = [("eps", 1e-21), ("sigma", 1e-32)];
    p.add_pair(PairSpec {
        a: vec![0],
        b: vec![0],
        energy: kernel(&d, "lj", &auto, &fixed),
        force: derived(&d, "lj", "r", &auto, &fixed),
        cutoff: Cutoff::Distance(4e-31),
        shift: true,
    })
    .unwrap();
    p.place(0, PlaceRule::Random, 2, None, None).unwrap();
    p.step(1);
    assert_eq!(p.positions().len(), 2);
}

/// A crafted channel shape whose element count overflows u64 is a
/// `FrameError`, not an arithmetic panic (or a wrapped length check).
#[test]
fn frame_decoder_rejects_overflowing_shapes() {
    let f = Frame {
        kind: EngineKind::Field,
        frame_id: 0,
        step: 0,
        t: 0.0,
        dt_keyframe: 0.0,
        count: 1,
        meta: Vec::new(),
        channels: vec![Channel {
            name: "c".into(),
            unit: String::new(),
            shape: vec![1, 1, 1],
            data: ChannelData::U8(vec![7]),
        }],
        events: Vec::new(),
        schema_hash: 0,
    };
    let mut bytes = f.encode().unwrap();
    let pattern: Vec<u8> = [1u32, 1, 1].iter().flat_map(|d| d.to_le_bytes()).collect();
    let at = bytes
        .windows(12)
        .position(|w| w == pattern.as_slice())
        .expect("shape bytes");
    for k in 0..3 {
        bytes[at + 4 * k..at + 4 * k + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    let e = frame::decode(&bytes).unwrap_err();
    assert!(e.0.contains("bytes for shape"), "{}", e.0);
    let mut bad = f.clone();
    bad.channels[0].shape = vec![u32::MAX; 3];
    assert!(bad.encode().is_err());
}

/// Size caps: an absurd field is a `ValueError` before allocation.
#[test]
fn field_size_is_capped() {
    let e = Field::new(FieldSpec {
        shape: [1000, 1000, 200],
        spacing: 1e-6,
        origin: [0.0; 3],
        species: vec![("g".into(), 1e-10)],
        initial: vec![0.0],
        dt: 1e-3,
    })
    .err()
    .expect("rejected");
    assert_eq!(
        e,
        PhysicsError {
            kind: "ValueError",
            message: e.message.clone()
        }
    );
    assert!(e.message.contains("size limit"), "{}", e.message);
    assert!(sema_physics::check_size("x", usize::MAX, 2, sema_physics::MAX_STATE_VALUES).is_err());
}
