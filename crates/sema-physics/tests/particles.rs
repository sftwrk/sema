//! B1 particles: forces from symbolic derivatives, Brownian/Langevin/Verlet
//! statistics, Doi reactions against Erban–Chapman, Markov states, motor
//! tracks, determinism across thread counts and the background driver, and
//! the frame round trip (docs/PHYSICS.md §5).

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use sema_core::ast::DeclKind;
use sema_core::math_ast::EquationDef;
use sema_kernel::Kernel;
use sema_physics::frame::{self, EngineKind};
use sema_physics::particles::{
    self, particle_event, Auto, Bound, BoundFn, ChainSpec, Cutoff, Direction, Dynamics, Geometry,
    Guard, PairSpec, Particles, ParticlesSpec, PlaceRule, Placement, Rate, ReactionKind,
    ReactionSpec, Species, TrackSpec, TransitionSpec, Wall, K_B,
};
use sema_physics::{Engine, Runner};

const SRC: &str = r#"
equation lj(r: f64, eps: f64, sigma: f64) -> f64:
    return 4.0 * eps * ((sigma / r) ^ 12 - (sigma / r) ^ 6)

equation wca(r: f64, eps: f64, radius_a: f64, radius_b: f64) -> f64:
    s := (radius_a + radius_b) / 2.0 ^ (1.0 / 6.0)
    return 4.0 * eps * ((s / r) ^ 12 - (s / r) ^ 6)

equation hill_rate(c: f64) -> f64:
    return 50.0 * c
"#;

struct Eqs {
    defs: BTreeMap<String, Rc<EquationDef>>,
    table: BTreeMap<String, Rc<sema_math::FuncVal>>,
}

fn eqs() -> Eqs {
    let module = sema_core::parser::parse(SRC).expect("source parses");
    let mut defs = BTreeMap::new();
    for d in module.decls {
        if let DeclKind::Equation(eq) = d.kind {
            defs.insert(eq.name.clone(), Rc::new(*eq));
        }
    }
    let table = defs
        .iter()
        .map(|(n, d)| (n.clone(), sema_math::func_val(d)))
        .collect();
    Eqs { defs, table }
}

impl Eqs {
    fn bound(&self, name: &str, auto: &[Auto], fixed: &[(&str, f64)], inputs: &[&str]) -> BoundFn {
        let resolve = |n: &str| self.table.get(n).cloned();
        let def = &self.defs[name];
        let k = Kernel::compile_def(def, &resolve).expect("kernel-able");
        self.bind(def, k, auto, fixed, inputs)
    }

    fn derived(&self, name: &str, var: &str, auto: &[Auto], fixed: &[(&str, f64)]) -> BoundFn {
        let resolve = |n: &str| self.table.get(n).cloned();
        let (def, k) = sema_kernel::derive_def(&self.defs[name], var, &resolve).expect("derivable");
        self.bind(&def, k, auto, fixed, &[])
    }

    fn bind(
        &self,
        def: &Rc<EquationDef>,
        k: Kernel,
        auto: &[Auto],
        fixed: &[(&str, f64)],
        inputs: &[&str],
    ) -> BoundFn {
        let names: Vec<String> = def.params.iter().map(|p| p.name.clone()).collect();
        let fixed: Vec<(String, f64)> = fixed.iter().map(|(n, v)| (n.to_string(), *v)).collect();
        let inputs: Vec<String> = inputs.iter().map(|s| s.to_string()).collect();
        let bound = Bound::new("test", &def.name, &names, auto, &fixed, &inputs).expect("binds");
        BoundFn {
            f: k.scalar_fn().expect("scalar"),
            bound,
        }
    }

    /// LJ pair (ε, σ) with a cutoff and energy shift.
    fn lj_pair(&self, a: u16, b: u16, eps: f64, sigma: f64, cutoff: f64) -> PairSpec {
        let auto = [Auto::R];
        let fixed = [("eps", eps), ("sigma", sigma)];
        PairSpec {
            a: vec![a],
            b: vec![b],
            energy: self.bound("lj", &auto, &fixed, &[]),
            force: self.derived("lj", "r", &auto, &fixed),
            cutoff: Cutoff::Distance(cutoff),
            shift: true,
        }
    }

    /// WCA with σ_ij = (R_i + R_j)/2^(1/6), cutoff R_i + R_j (science-spec §5.4).
    fn wca_pair(&self, a: Vec<u16>, b: Vec<u16>, eps: f64) -> PairSpec {
        let auto = [Auto::R, Auto::RadiusA, Auto::RadiusB];
        let fixed = [("eps", eps)];
        PairSpec {
            a,
            b,
            energy: self.bound("wca", &auto, &fixed, &[]),
            force: self.derived("wca", "r", &auto, &fixed),
            cutoff: Cutoff::Contact,
            shift: true,
        }
    }
}

fn engine(geometry: Geometry, dynamics: Dynamics, seed: u64) -> Particles {
    Particles::new(ParticlesSpec {
        geometry,
        wall: Wall::Reflect,
        dynamics,
        seed,
        frame_unit: "nm".into(),
        frame_unit_m: 1e-9,
        stride: 1,
        inputs: Vec::new(),
    })
    .expect("engine")
}

fn species(name: &str, radius: f64, diffusion: f64, mass: f64) -> Species {
    Species {
        name: name.into(),
        radius,
        diffusion,
        mass,
        charge: 0.0,
    }
}

fn obs(p: &Particles, key: &str) -> f64 {
    p.observe()
        .into_iter()
        .find(|(k, _)| k == key)
        .unwrap_or_else(|| panic!("no observable {key}"))
        .1
}

#[test]
fn wca_force_is_minus_du_dr_and_matches_finite_differences() {
    let e = eqs();
    let (eps, sigma) = (4.28e-21, 4.45e-9);
    let u = e.bound("lj", &[Auto::R], &[("eps", eps), ("sigma", sigma)], &[]);
    let du = e.derived("lj", "r", &[Auto::R], &[("eps", eps), ("sigma", sigma)]);
    let at = |f: &BoundFn, r: f64| {
        f.eval(&particles::Env {
            r,
            ..Default::default()
        })
    };
    for k in 0..40 {
        let r = sigma * (0.9 + 0.05 * k as f64);
        let h = r * 1e-6;
        let fd = (at(&u, r + h) - at(&u, r - h)) / (2.0 * h);
        let sym = at(&du, r);
        let exact = -24.0 * eps / r * (2.0 * (sigma / r).powi(12) - (sigma / r).powi(6));
        assert!(
            (sym - fd).abs() <= 1e-6 * sym.abs().max(eps / sigma),
            "r={r}: symbolic {sym} vs finite difference {fd}"
        );
        assert!(
            (sym - exact).abs() <= 1e-12 * exact.abs().max(eps / sigma),
            "r={r}: symbolic {sym} vs closed form {exact}"
        );
    }
    // In the engine: two WCA particles along x, equal and opposite forces
    // F = -dU/dr; zero beyond the contact cutoff R_a + R_b.
    let radius = 2.5e-9;
    let mut p = engine(
        Geometry::Periodic([50e-9; 3]),
        Dynamics::Brownian {
            temperature: 310.0,
            dt: 1e-12,
        },
        1,
    );
    let s = p
        .add_species(species("crowder", radius, 1e-10, 0.0))
        .unwrap();
    p.add_pair(e.wca_pair(vec![s], vec![s], eps)).unwrap();
    let rc = 2.0 * radius;
    let wsig = rc / 2f64.powf(1.0 / 6.0);
    for r in [0.92 * rc, 0.97 * rc, 0.999 * rc, 1.01 * rc] {
        p.remove(&p.ids().to_vec());
        p.place(
            s,
            PlaceRule::Positions(vec![[10e-9, 20e-9, 20e-9], [10e-9 + r, 20e-9, 20e-9]]),
            2,
            None,
            None,
        )
        .unwrap();
        p.compute_forces();
        let f = p.forces();
        let expect = if r < rc {
            24.0 * eps / r * (2.0 * (wsig / r).powi(12) - (wsig / r).powi(6))
        } else {
            0.0
        };
        // Particle 0 sits at smaller x: repulsion pushes it toward −x.
        assert!(
            (f[0][0] + expect).abs() <= 1e-9 * expect.abs().max(1e-30),
            "r={r}: {} vs {}",
            f[0][0],
            -expect
        );
        assert_eq!(f[0][0], -f[1][0]);
        assert_eq!(f[0][1], 0.0);
    }
    // Shifted energy is continuous at the cutoff (0 just inside).
    p.remove(&p.ids().to_vec());
    p.place(
        s,
        PlaceRule::Positions(vec![
            [10e-9, 20e-9, 20e-9],
            [10e-9 + rc * (1.0 - 1e-9), 20e-9, 20e-9],
        ]),
        2,
        None,
        None,
    )
    .unwrap();
    assert!(obs(&p, "potential_energy").abs() < 1e-12 * eps);
}

#[test]
fn free_diffusion_msd_is_6dt() {
    let d = 1.0e-10;
    let dt = 1.0e-9;
    let mut p = engine(
        Geometry::Periodic([1e-6; 3]),
        Dynamics::Brownian {
            temperature: 310.0,
            dt,
        },
        7,
    );
    let s = p.add_species(species("tracer", 0.0, d, 0.0)).unwrap();
    p.place(s, PlaceRule::Random, 6000, None, None).unwrap();
    p.step(400);
    let t = 400.0 * dt;
    let msd = obs(&p, "msd.tracer");
    let rel = msd / (6.0 * d * t) - 1.0;
    println!("free diffusion: MSD / 6Dt - 1 = {:+.2} %", 100.0 * rel);
    // Relative standard error sqrt(2/(3N)) = 1.05 %.
    assert!(
        rel.abs() < 0.04,
        "MSD {msd:e} vs 6Dt {:e} ({:+.2} %)",
        6.0 * d * t,
        100.0 * rel
    );
}

#[test]
fn langevin_baoab_equipartition_in_a_wca_fluid() {
    let e = eqs();
    // Reduced LJ units expressed in SI numbers: σ = 1 m, ε = kT = 1 J, m = 1 kg.
    let t_k = 1.0 / K_B;
    let l = 10.0;
    let mut p = engine(
        Geometry::Periodic([l; 3]),
        Dynamics::Langevin {
            temperature: t_k,
            friction: 1.0,
            dt: 0.005,
        },
        11,
    );
    let s = p.add_species(species("bead", 0.5, 0.0, 1.0)).unwrap();
    p.add_pair(e.lj_pair(s, s, 1.0, 1.0, 2f64.powf(1.0 / 6.0)))
        .unwrap();
    p.place(s, PlaceRule::Lattice, 500, None, None).unwrap();
    p.step(1000);
    let mut sum = 0.0;
    let samples = 200;
    for _ in 0..samples {
        p.step(10);
        sum += obs(&p, "temperature");
    }
    let ratio = sum / samples as f64 / t_k;
    println!("Langevin BAOAB: <T_kin>/T = {ratio:.4}");
    assert!(
        (ratio - 1.0).abs() < 0.03,
        "Langevin kinetic temperature / target = {ratio}"
    );
}

#[test]
fn verlet_conserves_energy_in_an_lj_fluid() {
    let e = eqs();
    let t_k = 1.0 / K_B;
    let l = 10.0;
    let n = 500;
    let mut p = engine(
        Geometry::Periodic([l; 3]),
        Dynamics::Verlet { dt: 0.002 },
        3,
    );
    let s = p.add_species(species("atom", 0.5, 0.0, 1.0)).unwrap();
    p.add_pair(e.lj_pair(s, s, 1.0, 1.0, 2.5)).unwrap();
    p.place(s, PlaceRule::Lattice, n, None, Some(t_k)).unwrap();
    let p0 = obs(&p, "momentum");
    let mut worst: f64 = 0.0;
    for _ in 0..100 {
        p.step(20);
        worst = worst.max(obs(&p, "residual.energy").abs());
    }
    let per_particle = worst / n as f64;
    println!("Verlet NVE: max |E - E0| / N = {per_particle:.2e} eps over 2000 steps");
    // Truncated-and-shifted LJ (force jump at 2.5σ), dt = 0.002 τ, 2000 steps.
    assert!(per_particle < 2e-3, "max |ΔE|/N = {per_particle:e} ε");
    assert!(obs(&p, "kinetic_energy") > 0.0);
    assert!((obs(&p, "momentum") - p0).abs() < 1e-9, "momentum drift");
}

#[test]
fn doi_rate_inverts_erban_chapman_eq31() {
    let (d, rho) = (2.0e-10, 3.0e-9);
    for frac in [1e-6, 0.01, 0.3, 0.9, 0.999] {
        let k = frac * 4.0 * std::f64::consts::PI * d * rho;
        let lambda = particles::doi_lambda(k, d, rho).unwrap();
        // Eq. 31 written out.
        let analytic = 4.0
            * std::f64::consts::PI
            * d
            * (rho - (d / lambda).sqrt() * (rho * (lambda / d).sqrt()).tanh());
        assert!(
            (analytic / k - 1.0).abs() < 1e-9,
            "frac {frac}: λ = {lambda:e}, k(λ) = {analytic:e} vs {k:e}"
        );
        assert!((particles::doi_k_on(lambda, d, rho) / k - 1.0).abs() < 1e-9);
    }
    // Science spec §5.4: k_on = 1e8 /M/s, ρ = 3 nm, D = 2 × 2.16e-10 → λ.
    let k = 1.0e8 * 1e-3 / particles::N_A;
    let lambda = particles::doi_lambda(k, 4.32e-10, 3.0e-9).unwrap();
    assert!(lambda > 0.0 && lambda < 1e9, "λ = {lambda:e}");
    assert!(
        particles::doi_lambda(1.0, d, rho).is_err(),
        "above the Smoluchowski limit"
    );
}

fn fuse(name: &str, a: u16, b: u16, product: u16, rate: f64, radius: f64) -> ReactionSpec {
    ReactionSpec {
        name: name.into(),
        kind: ReactionKind::Fuse {
            a,
            b,
            product,
            radius,
        },
        rate,
    }
}

#[test]
fn doi_bimolecular_rate_reproduces_k_on() {
    let (da, db, rho) = (1.0e-10, 1.0e-10, 2.0e-9);
    let k_on = 0.3 * 4.0 * std::f64::consts::PI * (da + db) * rho;
    let lambda = particles::doi_lambda(k_on, da + db, rho).unwrap();
    let dt = 0.05 / lambda;
    let l = 300e-9;
    let mut p = engine(
        Geometry::Periodic([l; 3]),
        Dynamics::Brownian {
            temperature: 310.0,
            dt,
        },
        5,
    );
    let a = p.add_species(species("A", 0.0, da, 0.0)).unwrap();
    let b = p.add_species(species("B", 0.0, db, 0.0)).unwrap();
    let c = p.add_species(species("C", 0.0, 1e-10, 0.0)).unwrap();
    p.add_reaction(fuse("ab", a, b, c, lambda, rho)).unwrap();
    p.place(a, PlaceRule::Random, 10_000, None, None).unwrap();
    p.place(b, PlaceRule::Random, 10_000, None, None).unwrap();
    // Skip the initial transient (≫ ρ²/D), then integrate N_A N_B / V dt.
    p.step(100);
    let v = l * l * l;
    let ev0 = obs(&p, "reactions.ab");
    let mut exposure = 0.0;
    let mut prev = obs(&p, "count.A") * obs(&p, "count.B") / v;
    for _ in 0..100 {
        p.step(10);
        let now = obs(&p, "count.A") * obs(&p, "count.B") / v;
        exposure += 0.5 * (prev + now) * 10.0 * dt;
        prev = now;
    }
    let events = obs(&p, "reactions.ab") - ev0;
    let k_est = events / exposure;
    let rel = k_est / k_on - 1.0;
    println!(
        "Doi: measured k / k_on - 1 = {:+.2} % ({events} events)",
        100.0 * rel
    );
    assert!(events > 1500.0, "too few events: {events}");
    // Statistical 1/sqrt(events) ≈ 2–3 %, plus O(sqrt(D dt)/ρ) discretisation.
    assert!(
        rel.abs() < 0.08,
        "measured k = {k_est:e} m³/s vs k_on {k_on:e} ({:+.1} %, {events} events)",
        100.0 * rel
    );
}

#[test]
fn reversible_dimerisation_reaches_kd() {
    let (d, rho) = (1.0e-10, 2.0e-9);
    let lambda = particles::doi_lambda(
        0.3 * 4.0 * std::f64::consts::PI * 2.0 * d * rho,
        2.0 * d,
        rho,
    )
    .unwrap();
    let dt = 0.05 / lambda;
    let l = 150e-9;
    let v = l * l * l;
    let v_rho = 4.0 / 3.0 * std::f64::consts::PI * rho.powi(3);
    let n0 = 600.0;
    // Target K_d·V = 300 particles: half the monomers dimerised at equilibrium.
    let kdv = 300.0;
    let mu = kdv / v * lambda * v_rho;
    let mut p = engine(
        Geometry::Periodic([l; 3]),
        Dynamics::Brownian {
            temperature: 310.0,
            dt,
        },
        9,
    );
    let a = p.add_species(species("A", 0.0, d, 0.0)).unwrap();
    let b = p.add_species(species("B", 0.0, d, 0.0)).unwrap();
    let c = p.add_species(species("C", 0.0, d, 0.0)).unwrap();
    p.add_reaction(fuse("bind", a, b, c, lambda, rho)).unwrap();
    p.add_reaction(ReactionSpec {
        name: "unbind".into(),
        kind: ReactionKind::Split {
            c,
            products: vec![a, b],
            separation: rho,
            placement: Placement::Uniform,
        },
        rate: mu,
    })
    .unwrap();
    p.add_conserved("monomers".into(), vec![(a, 1.0), (c, 1.0)])
        .unwrap();
    p.place(a, PlaceRule::Random, n0 as usize, None, None)
        .unwrap();
    p.place(b, PlaceRule::Random, n0 as usize, None, None)
        .unwrap();
    // Relaxation time ~ 1/(2 k [A] + μ) ≈ 1e4 steps here.
    p.step(40_000);
    let mut sum = 0.0;
    let samples = 400;
    for _ in 0..samples {
        p.step(100);
        sum += obs(&p, "count.C");
        assert_eq!(obs(&p, "residual.monomers"), 0.0);
    }
    let nc = sum / samples as f64;
    // Discrete-time detailed balance: K_d V = p_split / (p_fuse V_ρ) · V.
    let kdv_dt = -(-mu * dt).exp_m1() / (-(-lambda * dt).exp_m1() * v_rho) * v;
    // x² / (n0 − x) = K_d V with x free monomers.
    let x = 0.5 * (-kdv_dt + (kdv_dt * kdv_dt + 4.0 * kdv_dt * n0).sqrt());
    let expect = n0 - x;
    let rel = nc / expect - 1.0;
    println!(
        "reversible dimerisation: <n_C> = {nc:.1} vs {expect:.1} from K_d ({:+.2} %)",
        100.0 * rel
    );
    assert!(
        rel.abs() < 0.06,
        "<n_C> = {nc:.1} vs {expect:.1} from K_d ({:+.1} %)",
        100.0 * rel
    );
}

#[test]
fn identical_monomer_reverse_calibration_preserves_stoichiometry_and_kd() {
    let (d, rho) = (1.0e-10, 2.0e-9);
    let lambda = particles::doi_lambda(
        0.3 * 4.0 * std::f64::consts::PI * 2.0 * d * rho,
        2.0 * d,
        rho,
    )
    .unwrap();
    let dt = 0.05 / lambda;
    let l: f64 = 150e-9;
    let v = l.powi(3);
    let vr = 4.0 / 3.0 * std::f64::consts::PI * rho.powi(3);
    let (n0, kdv) = (1200.0, 300.0);
    // Every identical pair is visited once; Kd V = 2 p_split V/(p_fuse Vr).
    let probability = 0.5 * kdv / v * -(-lambda * dt).exp_m1() * vr;
    let mu = -(-probability).ln_1p() / dt;
    let mut p = engine(
        Geometry::Periodic([l; 3]),
        Dynamics::Brownian {
            temperature: 310.0,
            dt,
        },
        19,
    );
    let a = p.add_species(species("monomer", 0.0, d, 0.0)).unwrap();
    let b = p.add_species(species("dimer", 0.0, d, 0.0)).unwrap();
    p.add_reaction(fuse("associate", a, a, b, lambda, rho))
        .unwrap();
    p.add_reaction(ReactionSpec {
        name: "dissociate".into(),
        kind: ReactionKind::Split {
            c: b,
            products: vec![a, a],
            separation: rho,
            placement: Placement::Uniform,
        },
        rate: mu,
    })
    .unwrap();
    p.add_conserved("insulin".into(), vec![(a, 1.0), (b, 2.0)])
        .unwrap();
    p.place(a, PlaceRule::Random, n0 as usize, None, None)
        .unwrap();
    p.step(40_000);
    let mut sum = 0.0;
    for _ in 0..400 {
        p.step(100);
        sum += obs(&p, "count.dimer");
        assert_eq!(obs(&p, "conserved.insulin"), n0);
        assert_eq!(obs(&p, "residual.insulin"), 0.0);
    }
    let free = (-kdv + (kdv * kdv + 8.0 * kdv * n0).sqrt()) / 4.0;
    let expected = (n0 - free) / 2.0;
    let measured = sum / 400.0;
    assert!(
        (measured / expected - 1.0).abs() < 0.06,
        "identical-pair equilibrium {measured} vs {expected}"
    );
}

#[test]
fn reflective_nucleus_excludes_granule_surfaces_and_is_partition_independent() {
    let make = |parts| {
        let mut p = engine(
            Geometry::Sphere(5e-6),
            Dynamics::Brownian {
                temperature: 310.15,
                dt: 0.01,
            },
            37,
        );
        let a = p
            .add_species(species("granule", 150e-9, 1e-14, 0.0))
            .unwrap();
        p.exclude_sphere(vec![a], [0.0; 3], 2e-6).unwrap();
        assert!(p
            .place(a, PlaceRule::Positions(vec![[0.0; 3]]), 1, None, None)
            .is_err());
        p.place(a, PlaceRule::Random, 500, None, None).unwrap();
        p.set_partitions(Some(parts));
        p
    };
    let mut one = make(1);
    let mut four = make(4);
    for _ in 0..100 {
        one.checked_step(10).unwrap();
        four.checked_step(10).unwrap();
        for (a, b) in one.positions().iter().zip(four.positions()) {
            assert_eq!(a.map(f64::to_bits), b.map(f64::to_bits));
            let r = a.iter().map(|x| x * x).sum::<f64>().sqrt();
            assert!(
                r >= 2.15e-6 * (1.0 - 32.0 * f64::EPSILON),
                "granule entered nucleus: {r}"
            );
            assert!(r <= 4.85e-6 * (1.0 + 32.0 * f64::EPSILON));
        }
    }
    assert_eq!(one.len(), 500);
}

#[test]
fn markov_first_order_decay_matches_exp() {
    let e = eqs();
    let dt = 1e-3;
    let mut p = Particles::new(ParticlesSpec {
        geometry: Geometry::Sphere(10e-6),
        wall: Wall::Reflect,
        dynamics: Dynamics::Brownian {
            temperature: 310.0,
            dt,
        },
        seed: 21,
        frame_unit: "um".into(),
        frame_unit_m: 1e-6,
        stride: 1,
        inputs: vec![("c".into(), 2.0)],
    })
    .unwrap();
    let s = p.add_species(species("granule", 0.0, 0.0, 0.0)).unwrap();
    // k = 50 c = 100 /s from the input `c`, a → b; b → c guarded to the
    // membrane (no particle is within 1 nm of it here).
    let rate = e.bound(
        "hill_rate",
        &[Auto::X, Auto::Y, Auto::Z, Auto::Membrane, Auto::T],
        &[],
        &["c"],
    );
    p.add_states(ChainSpec {
        species: vec![s],
        names: vec!["a".into(), "b".into(), "c".into()],
        transitions: vec![
            TransitionSpec {
                from: 0,
                to: 1,
                rate: Rate::Equation(rate),
                guard: Guard::default(),
            },
            TransitionSpec {
                from: 1,
                to: 2,
                rate: Rate::Constant(1e6),
                guard: Guard {
                    membrane: Some(1e-9),
                    site: None,
                },
            },
        ],
        initial: 0,
        immobile: vec![false; 3],
    })
    .unwrap();
    let n = 20_000;
    p.place(
        s,
        PlaceRule::Random,
        n,
        Some(particles::Region::Ball {
            centre: [0.0; 3],
            radius: 5e-6,
        }),
        None,
    )
    .unwrap();
    p.step(10);
    let frac = obs(&p, "count.granule.a") / n as f64;
    let expect = (-100.0f64 * 10.0 * dt).exp();
    let sd = (expect * (1.0 - expect) / n as f64).sqrt();
    println!("Markov decay: fraction {frac:.4} vs exp(-kt) {expect:.4} (sd {sd:.4})");
    assert!(
        (frac - expect).abs() < 4.0 * sd,
        "fraction {frac} vs exp(-kt) {expect}"
    );
    assert_eq!(obs(&p, "count.granule.c"), 0.0, "membrane guard");
    // The input drives the rate: c = 0 stops the decay.
    p.set_input(0, 0.0);
    let before = obs(&p, "count.granule.a");
    p.step(10);
    assert_eq!(obs(&p, "count.granule.a"), before);
}

/// A fast two-stage chain must make both jumps within one transport step:
/// P(C,t) = 1 - exp(-kt)(1 + kt), not zero as a one-jump scheme produces.
#[test]
fn markov_fast_chain_matches_its_continuous_time_distribution() {
    let dt = 0.01;
    let k = 1000.0;
    let mut p = engine(
        Geometry::Periodic([1e-6; 3]),
        Dynamics::Brownian {
            temperature: 310.0,
            dt,
        },
        17,
    );
    let s = p.add_species(species("probe", 0.0, 0.0, 0.0)).unwrap();
    p.add_states(ChainSpec {
        species: vec![s],
        names: vec!["a".into(), "b".into(), "c".into()],
        transitions: vec![
            TransitionSpec {
                from: 0,
                to: 1,
                rate: Rate::Constant(k),
                guard: Guard::default(),
            },
            TransitionSpec {
                from: 1,
                to: 2,
                rate: Rate::Constant(k),
                guard: Guard::default(),
            },
        ],
        initial: 0,
        immobile: vec![false; 3],
    })
    .unwrap();
    let n = 12_000;
    p.place(s, PlaceRule::Random, n, None, None).unwrap();
    let mut events = Vec::new();
    p.take_events(&mut events);
    events.clear();
    p.checked_step(1).unwrap();
    let expected = 1.0 - (-k * dt).exp() * (1.0 + k * dt);
    let actual = obs(&p, "count.probe.c") / n as f64;
    let sd = (expected * (1.0 - expected) / n as f64).sqrt();
    assert!(
        (actual - expected).abs() <= 4.0 * sd,
        "{actual} vs analytic {expected}"
    );
    assert_eq!(
        obs(&p, "count.probe.a") + obs(&p, "count.probe.b") + obs(&p, "count.probe.c"),
        n as f64
    );
    p.take_events(&mut events);
    let mut last_time = BTreeMap::new();
    for event in events {
        assert_eq!(event.kind, particle_event::TRANSITION);
        assert!(
            event.t >= 0.0 && event.t < dt,
            "event time {} outside its step",
            event.t
        );
        if let Some(previous) = last_time.insert(event.a, event.t) {
            assert!(
                event.t >= previous,
                "particle transitions must be chronological"
            );
        }
    }
}

/// A pathological cyclic rate law fails with a bounded typed numerical
/// error. It cannot silently truncate the chain or wedge a driver.
#[test]
fn markov_work_exhaustion_is_a_typed_runner_failure() {
    let mut p = engine(
        Geometry::Periodic([1e-6; 3]),
        Dynamics::Brownian {
            temperature: 310.0,
            dt: 0.01,
        },
        9,
    );
    let s = p.add_species(species("probe", 0.0, 0.0, 0.0)).unwrap();
    p.add_states(ChainSpec {
        species: vec![s],
        names: vec!["a".into(), "b".into()],
        transitions: vec![
            TransitionSpec {
                from: 0,
                to: 1,
                rate: Rate::Constant(1e20),
                guard: Guard::default(),
            },
            TransitionSpec {
                from: 1,
                to: 0,
                rate: Rate::Constant(1e20),
                guard: Guard::default(),
            },
        ],
        initial: 0,
        immobile: vec![false; 2],
    })
    .unwrap();
    p.place(s, PlaceRule::Random, 1, None, None).unwrap();
    let runner = Runner::new(p);
    let error = runner.step(1).unwrap_err();
    assert_eq!(error.kind, "PhysicsError");
    assert!(error.message.contains("work limit"));
    assert_eq!(runner.status(), "failed");
    assert!(runner.step(1).is_err());
}

#[test]
fn motors_move_along_tracks_at_speed() {
    let dt = 1e-3;
    let speed = 1.0e-6;
    let mut p = engine(
        Geometry::Sphere(5e-6),
        Dynamics::Brownian {
            temperature: 310.0,
            dt,
        },
        2,
    );
    let s = p.add_species(species("granule", 150e-9, 0.0, 0.0)).unwrap();
    p.add_tracks(TrackSpec {
        polylines: vec![vec![[-4e-6, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 3e-6, 0.0]]],
        species: vec![s],
        speed,
        on_rate: 1e9,
        off_rate: 0.0,
        capture: 100e-9,
        direction: Direction::Plus,
    })
    .unwrap();
    p.place(
        s,
        PlaceRule::Positions(vec![[-3e-6, 50e-9, 0.0]]),
        1,
        None,
        None,
    )
    .unwrap();
    p.step(1); // attaches in the post-step phase
    assert_eq!(obs(&p, "attached.granule"), 1.0);
    let x0 = p.positions()[0];
    p.step(1000); // 1 µm along +x
    let x1 = p.positions()[0];
    let moved = x1[0] - x0[0];
    assert!(
        (moved - speed * 1000.0 * dt).abs() < 1e-12,
        "moved {moved:e} m"
    );
    assert!((x1[1] - x0[1]).abs() < 1e-15);
    // 3 µm more reaches the corner at the origin and turns to +y.
    p.step(3000);
    p.step(1000);
    let x2 = p.positions()[0];
    assert!(
        x2[1] - x0[1] > 0.9e-6,
        "turned onto the second segment: {x2:?}"
    );
    // Run off the end of the track (total length 7 µm): it detaches there (and,
    // with this huge on-rate, re-attaches and runs off again each step).
    p.step(3000);
    assert!(obs(&p, "tracks.0.detaches") >= 1.0);
    let end = p.positions()[0];
    // The particle started 50 nm off the track and keeps that offset.
    assert!(
        (end[1] - 3.05e-6).abs() < 1e-12 && end[0].abs() < 1e-12,
        "parked at the plus end: {end:?}"
    );
}

/// A crowded sphere with WCA, reactions, Markov states and tracks.
fn busy_engine(e: &Eqs, seed: u64) -> Particles {
    let dt = 1e-3;
    let mut p = Particles::new(ParticlesSpec {
        geometry: Geometry::Sphere(4e-6),
        wall: Wall::Reflect,
        dynamics: Dynamics::Brownian {
            temperature: 310.0,
            dt,
        },
        seed,
        frame_unit: "nm".into(),
        frame_unit_m: 1e-9,
        stride: 1,
        inputs: vec![("c".into(), 1.0)],
    })
    .unwrap();
    let g = p
        .add_species(species("granule", 150e-9, 1e-14, 0.0))
        .unwrap();
    let m = p.add_species(species("mono", 20e-9, 1e-12, 0.0)).unwrap();
    let d = p
        .add_species(species("dimer", 25e-9, 0.7e-12, 0.0))
        .unwrap();
    p.add_pair(e.wca_pair(vec![g, m, d], vec![g, m, d], 1.0 * K_B * 310.0))
        .unwrap();
    p.add_reaction(fuse("dimerise", m, m, d, 50.0, 60e-9))
        .unwrap();
    p.add_reaction(ReactionSpec {
        name: "dissociate".into(),
        kind: ReactionKind::Split {
            c: d,
            products: vec![m, m],
            separation: 60e-9,
            placement: Placement::Uniform,
        },
        rate: 5.0,
    })
    .unwrap();
    let rate = e.bound(
        "hill_rate",
        &[Auto::X, Auto::Y, Auto::Z, Auto::Membrane, Auto::T],
        &[],
        &["c"],
    );
    p.add_states(ChainSpec {
        species: vec![g],
        names: vec!["reserve".into(), "docked".into()],
        transitions: vec![
            TransitionSpec {
                from: 0,
                to: 1,
                rate: Rate::Equation(rate),
                guard: Guard {
                    membrane: Some(400e-9),
                    site: None,
                },
            },
            TransitionSpec {
                from: 1,
                to: 0,
                rate: Rate::Constant(2.0),
                guard: Guard::default(),
            },
        ],
        initial: 0,
        immobile: vec![false, true],
    })
    .unwrap();
    p.add_tracks(TrackSpec {
        polylines: (0..8)
            .map(|k| {
                let a = k as f64 * 0.785;
                vec![
                    [0.0, 0.0, 0.0],
                    [3.5e-6 * a.cos(), 3.5e-6 * a.sin(), 0.5e-6],
                ]
            })
            .collect(),
        species: vec![g],
        speed: 1e-6,
        on_rate: 2.0,
        off_rate: 1.0,
        capture: 300e-9,
        direction: Direction::Both,
    })
    .unwrap();
    p.place(g, PlaceRule::Random, 600, None, None).unwrap();
    p.place(m, PlaceRule::Random, 1500, None, None).unwrap();
    p
}

fn fingerprint(p: &Particles) -> Vec<u64> {
    let mut v: Vec<u64> = p
        .positions()
        .iter()
        .flat_map(|x| x.map(f64::to_bits))
        .collect();
    v.extend(p.ids().iter().map(|x| *x as u64));
    v.extend(p.species_codes().iter().map(|x| *x as u64));
    v.extend(p.states().iter().map(|x| *x as u64));
    v
}

#[test]
fn deterministic_across_thread_counts_and_the_background_driver() {
    let e = eqs();
    let mut reference = None;
    for parts in [Some(1), Some(3), None] {
        let mut p = busy_engine(&e, 42);
        p.set_partitions(parts);
        p.step(300);
        let f = fingerprint(&p);
        assert!(
            obs(&p, "reactions.dimerise") > 0.0
                && obs(&p, "transitions.granule.reserve->docked") > 0.0
        );
        match &reference {
            None => reference = Some(f),
            Some(r) => assert!(*r == f, "partitions {parts:?} diverged"),
        }
    }
    // Background run paused at step k == step(k).
    let runner = Runner::new(busy_engine(&e, 42));
    runner.run(1.0).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    runner.pause().unwrap();
    let k = runner.latest().step;
    assert!(k > 0, "the driver advanced");
    let mut sync = busy_engine(&e, 42);
    sync.step(k);
    let bg = runner.with_engine(|p| fingerprint(p));
    assert!(
        bg == fingerprint(&sync),
        "background run diverged from step({k})"
    );
}

#[test]
fn frames_round_trip_with_events_and_keyframe_stride() {
    let e = eqs();
    let mut p = busy_engine(&e, 1);
    p.add_species(species("probe", 0.0, 1e-12, 0.0)).unwrap();
    let runner = Runner::new(p);
    runner.step(200).unwrap();
    let latest = runner.latest();
    let events = runner.take_events();
    assert!(events.iter().any(|ev| ev.kind == particle_event::FUSE));
    assert!(events
        .iter()
        .any(|ev| ev.kind == particle_event::TRANSITION));
    assert!(events.iter().any(|ev| ev.kind == particle_event::ADD));
    let f = particles::frame(&latest.data, &[], 0, 0.0, events.clone()).unwrap();
    let bytes = f.encode().unwrap();
    let back = frame::decode(&bytes).unwrap();
    assert_eq!(back.kind, EngineKind::Particles);
    assert_eq!(back.events.len(), events.len());
    let n = latest.data.id.len();
    let pos = back.channel("position").unwrap();
    assert_eq!(pos.shape, vec![n as u32, 3]);
    assert_eq!(pos.unit, "nm");
    assert_eq!(
        back.channel("species").unwrap().data.dtype(),
        frame::DType::U16
    );
    assert_eq!(
        back.channel("state").unwrap().data.dtype(),
        frame::DType::U8
    );
    assert_eq!(back.channel("id").unwrap().data.dtype(), frame::DType::U32);
    assert!(
        back.channel("velocity").is_none(),
        "brownian frames carry no velocity"
    );
    assert_eq!(back.meta("species.granule"), Some(0.0));
    assert_eq!(back.meta("state.granule.docked"), Some(1.0));
    let fuse_ev = back
        .events
        .iter()
        .find(|ev| ev.kind == particle_event::FUSE)
        .unwrap();
    assert_eq!(fuse_ev.payload[0], 2.0, "product species code (dimer)");
    // Keyframe stride: the published state stays on stride multiples.
    let mut q = Particles::new(ParticlesSpec {
        geometry: Geometry::Periodic([1e-6; 3]),
        wall: Wall::Reflect,
        dynamics: Dynamics::Langevin {
            temperature: 310.0,
            friction: 1e12,
            dt: 1e-12,
        },
        seed: 4,
        frame_unit: "nm".into(),
        frame_unit_m: 1e-9,
        stride: 5,
        inputs: Vec::new(),
    })
    .unwrap();
    let s = q.add_species(species("x", 1e-9, 0.0, 1e-24)).unwrap();
    q.place(s, PlaceRule::Random, 10, None, None).unwrap();
    q.step(7);
    let mut pubd = Default::default();
    q.publish(&mut pubd);
    assert_eq!(pubd.step, 5);
    let fr = particles::frame(&pubd, &[], 1, 0.0, Vec::new()).unwrap();
    let back = frame::decode(&fr.encode().unwrap()).unwrap();
    assert_eq!(back.step, 5);
    assert_eq!(back.meta("stride"), Some(5.0));
    assert_eq!(
        back.channel("velocity").unwrap().shape,
        vec![10, 3],
        "inertial frames carry velocities for Hermite playout"
    );
}

fn bd_rate(n: usize, steps: u64) -> (f64, f64) {
    let e = eqs();
    // Science spec §5.4 / §12.3: WCA spheres R = 2.5 nm, φ = 0.2, η = 2 mPa·s.
    let r = 2.5e-9;
    let kt = K_B * 310.0;
    let d = kt / (6.0 * std::f64::consts::PI * 1.38e-3 * r);
    let sigma = 2.0 * r / 2f64.powf(1.0 / 6.0);
    let dt = (0.1 * sigma).powi(2) / (2.0 * d);
    let l = (n as f64 * 4.0 / 3.0 * std::f64::consts::PI * r.powi(3) / 0.2).cbrt();
    let mut p = engine(
        Geometry::Periodic([l; 3]),
        Dynamics::Brownian {
            temperature: 310.0,
            dt,
        },
        3,
    );
    let s = p.add_species(species("crowder", r, d, 0.0)).unwrap();
    p.add_pair(e.wca_pair(vec![s], vec![s], kt)).unwrap();
    p.place(s, PlaceRule::Random, n, None, None).unwrap();
    p.step(20);
    let t0 = Instant::now();
    p.step(steps);
    let wall = t0.elapsed().as_secs_f64();
    (steps as f64 / wall, wall * 1e9 / (steps as f64 * n as f64))
}

#[test]
#[ignore = "performance: cargo test --release -p sema-physics --test particles -- --ignored --nocapture"]
fn perf_wca_brownian_dynamics() {
    for n in [20_000, 30_000] {
        let (rate, ns) = bd_rate(n, 600);
        println!("WCA BD N={n}: {rate:.0} steps/s, {ns:.1} ns per particle-step");
    }
}

#[test]
#[ignore = "performance: cargo test --release -p sema-physics --test particles -- --ignored --nocapture"]
fn perf_granules_with_tracks_and_markov() {
    let e = eqs();
    let dt = 10e-3;
    let mut p = Particles::new(ParticlesSpec {
        geometry: Geometry::Sphere(6.5e-6),
        wall: Wall::Reflect,
        dynamics: Dynamics::Brownian {
            temperature: 310.0,
            dt,
        },
        seed: 8,
        frame_unit: "um".into(),
        frame_unit_m: 1e-6,
        stride: 1,
        inputs: vec![("c".into(), 0.2)],
    })
    .unwrap();
    let kt = K_B * 310.0;
    let codes: Vec<u16> = [("fast", 1e-14), ("mid", 1e-15), ("slow", 1e-16)]
        .iter()
        .map(|(n, d)| p.add_species(species(n, 150e-9, *d, 0.0)).unwrap())
        .collect();
    p.add_pair(e.wca_pair(codes.clone(), codes.clone(), kt))
        .unwrap();
    let rate = e.bound(
        "hill_rate",
        &[Auto::X, Auto::Y, Auto::Z, Auto::Membrane, Auto::T],
        &[],
        &["c"],
    );
    p.add_states(ChainSpec {
        species: codes.clone(),
        names: vec!["reserve".into(), "docked".into(), "primed".into()],
        transitions: vec![
            TransitionSpec {
                from: 0,
                to: 1,
                rate: Rate::Constant(0.01),
                guard: Guard {
                    membrane: Some(50e-9),
                    site: None,
                },
            },
            TransitionSpec {
                from: 1,
                to: 2,
                rate: Rate::Equation(rate),
                guard: Guard::default(),
            },
            TransitionSpec {
                from: 2,
                to: 1,
                rate: Rate::Constant(1.0),
                guard: Guard::default(),
            },
        ],
        initial: 0,
        immobile: vec![false, true, true],
    })
    .unwrap();
    p.add_tracks(TrackSpec {
        polylines: (0..100)
            .map(|k| {
                let a = k as f64 * 0.0628;
                let b = (k as f64 * 0.37).sin();
                vec![
                    [0.0, 0.0, 0.0],
                    [
                        6e-6 * a.cos() * b.cos(),
                        6e-6 * a.sin() * b.cos(),
                        6e-6 * b.sin(),
                    ],
                ]
            })
            .collect(),
        species: codes.clone(),
        speed: 1e-6,
        on_rate: 0.1,
        off_rate: 1.25,
        capture: 300e-9,
        direction: Direction::Both,
    })
    .unwrap();
    for (k, c) in codes.iter().enumerate() {
        p.place(*c, PlaceRule::Random, [3000, 4000, 3000][k], None, None)
            .unwrap();
    }
    p.step(10);
    let t0 = Instant::now();
    let steps = 300;
    p.step(steps);
    let wall = t0.elapsed().as_secs_f64();
    println!(
        "granules N=10000 (WCA + 100 tracks + 3-state Markov): {:.0} steps/s ({:.2}x real time at dt = 10 ms), attached {}",
        steps as f64 / wall,
        steps as f64 * dt / wall,
        obs(&p, "attached.fast") + obs(&p, "attached.mid") + obs(&p, "attached.slow")
    );
}

#[test]
fn interacting_reaction_trials_conserve_on_rejection_and_realised_splits_are_stable() {
    let equations = eqs();
    for dt in [1e-11, 5e-12] {
        let mut p = engine(
            Geometry::Periodic([120e-9; 3]),
            Dynamics::Brownian {
                temperature: 310.15,
                dt,
            },
            20261011,
        );
        let m = p
            .add_species(species("monomer", 1.52e-9, 2.16e-10, 0.0))
            .unwrap();
        let d = p
            .add_species(species("dimer", 2.01e-9, 1.63e-10, 0.0))
            .unwrap();
        let h = p
            .add_species(species("hexamer", 2.82e-9, 1.17e-10, 0.0))
            .unwrap();
        let c = p
            .add_species(species("crowder", 2.5e-9, 6.49e-11, 0.0))
            .unwrap();
        p.add_pair(equations.wca_pair(vec![m, d, h, c], vec![m, d, h, c], K_B * 310.15))
            .unwrap();
        p.reaction_placement(true);
        // Conditional-event stress, not a production kinetic rate. Every fired
        // proposal has one geometry only, including crowded and 3-product trials.
        for (name, parent, products, separation, placement) in [
            ("dissociation", d, vec![m, m], 6.08e-9, Placement::Uniform),
            ("dissolution", h, vec![d, d, d], 12e-9, Placement::Shell),
        ] {
            p.add_reaction(ReactionSpec {
                name: name.into(),
                rate: 1e12,
                kind: ReactionKind::Split {
                    c: parent,
                    products,
                    separation,
                    placement,
                },
            })
            .unwrap();
        }
        p.add_conserved("insulin".into(), vec![(m, 1.0), (d, 2.0), (h, 6.0)])
            .unwrap();
        p.place(c, PlaceRule::Random, 2640, None, None).unwrap();
        p.place(d, PlaceRule::Random, 200, None, None).unwrap();
        p.place(h, PlaceRule::Random, 20, None, None).unwrap();
        p.checked_step((50e-9 / dt).round() as u64).unwrap();
        let energy = obs(&p, "potential_energy");
        let ratio = obs(&p, "msd.monomer") / (6.0 * 2.16e-10 * 50e-9);
        assert!(obs(&p, "reactions.dissociation") > 100.0);
        assert!(obs(&p, "reactions.dissolution") > 0.0);
        assert!(obs(&p, "reaction_rejections.dissociation") > 0.0);
        assert!(obs(&p, "reaction_rejections.dissolution") > 0.0);
        assert_eq!(obs(&p, "conserved.insulin"), 520.0);
        assert_eq!(obs(&p, "residual.insulin"), 0.0);
        assert!(
            energy.is_finite() && energy < 520.0 * K_B * 310.15,
            "energy {energy:e}"
        );
        assert!(ratio > 0.0 && ratio < 1.5, "MSD/free ratio {ratio}");
        assert!(p
            .positions()
            .iter()
            .flatten()
            .all(|x| x.is_finite() && *x >= 0.0 && *x < 120e-9));
        eprintln!("realised reaction dt={dt:e}, E={energy:e} J, MSD/6Dt={ratio}, reactions={}, rejects={}",
            obs(&p, "reactions.dissociation"), obs(&p, "reaction_rejections.dissociation"));
    }

    let mut p = engine(
        Geometry::Periodic([120e-9; 3]),
        Dynamics::Brownian {
            temperature: 310.15,
            dt: 1e-11,
        },
        4,
    );
    let m = p
        .add_species(species("monomer", 1.52e-9, 0.0, 0.0))
        .unwrap();
    let d = p.add_species(species("dimer", 2.01e-9, 0.0, 0.0)).unwrap();
    let c = p.add_species(species("crowder", 2.5e-9, 0.0, 0.0)).unwrap();
    p.reaction_placement(true);
    p.add_reaction(ReactionSpec {
        name: "blocked_fuse".into(),
        rate: 1e12,
        kind: ReactionKind::Fuse {
            a: m,
            b: m,
            product: d,
            radius: 6.08e-9,
        },
    })
    .unwrap();
    p.place(
        m,
        PlaceRule::Positions(vec![[58e-9, 60e-9, 60e-9], [62e-9, 60e-9, 60e-9]]),
        2,
        None,
        None,
    )
    .unwrap();
    p.place(
        c,
        PlaceRule::Positions(vec![[60e-9, 64e-9, 60e-9]]),
        1,
        None,
        None,
    )
    .unwrap();
    let before = fingerprint(&p);
    p.checked_step(1).unwrap();
    assert_eq!(
        fingerprint(&p),
        before,
        "rejected fusion changes no id, state, pose or inventory"
    );
    assert_eq!(obs(&p, "reactions.blocked_fuse"), 0.0);
    assert_eq!(obs(&p, "reaction_rejections.blocked_fuse"), 1.0);
}
