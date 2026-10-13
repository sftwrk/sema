#![allow(dead_code)]
//! Shared helpers: the IOM2 + CWS08 fixture compiled from Sema source, the
//! seeded islet geometry of science-spec §3.1, and trace measurements.

use std::collections::BTreeMap;
use std::rc::Rc;

use sema_core::ast::DeclKind;
use sema_kernel::{Kernel, RhsFn};
use sema_physics::network::{Method, Network, NetworkSpec, OutputKernel};

pub const IOM2_SRC: &str = include_str!("../fixtures/iom2.sema");

pub const STATE_NAMES: [&str; 20] = [
    "v", "n", "c", "c_er", "c_m", "adp", "f6p", "fbp", "adp_m", "nadh_m", "psi_m", "c_md", "n1",
    "n2", "n3", "n4", "n5", "n6", "nf", "nr",
];

/// Initial state (science spec §4.3/§4.4; drive.py `y0`).
pub const Y0: [f64; 20] = [
    -45.0, 0.0, 0.1, 320.0, 1.0, 970.0, 14.0, 84.0, 14200.0, 4150.0, 170.0, 0.1, 14.71, 0.612,
    0.008, 0.0, 24.54, 218.02, 0.003, 0.51,
];

/// J_GK at 11.1 mM (µM/ms) and the glucokinase curve of §4.3.
pub const JGK_11: f64 = 1.0e-3;
pub fn jgk_max() -> f64 {
    let (s, nh) = (8.0f64, 1.7f64);
    JGK_11 / (11.1f64.powf(nh) / (s.powf(nh) + 11.1f64.powf(nh)))
}
pub fn j_gk(g_mm: f64) -> f64 {
    let (s, nh) = (8.0f64, 1.7f64);
    jgk_max() * g_mm.powf(nh) / (s.powf(nh) + g_mm.powf(nh))
}
/// `(rhs, fusion)` compiled from the Sema fixture.
pub fn iom2_kernels() -> (RhsFn, RhsFn) {
    let module = sema_core::parser::parse(IOM2_SRC).expect("fixture parses");
    let mut defs = BTreeMap::new();
    for d in module.decls {
        if let DeclKind::Equation(eq) = d.kind {
            defs.insert(eq.name.clone(), Rc::new(*eq));
        }
    }
    let table: BTreeMap<String, Rc<sema_math::FuncVal>> = defs
        .iter()
        .map(|(n, d)| (n.clone(), sema_math::func_val(d)))
        .collect();
    let resolve = |n: &str| table.get(n).cloned();
    let rhs = Kernel::compile_def(&defs["iom2"], &resolve).expect("iom2 is kernel-able");
    let fusion =
        Kernel::compile_def(&defs["iom2_fusion"], &resolve).expect("fusion is kernel-able");
    (
        rhs.rhs_fn(20, 5).expect("rhs layout"),
        fusion.rhs_fn(20, 0).expect("fusion layout"),
    )
}

pub const PARAM_NAMES: [&str; 5] = ["j_gk", "g_kca", "v_pdh", "amp", "s_md"];

/// Per-cell parameter row at J_GK (spec configuration `0 1.573 5`).
pub fn params_row(jgk: f64) -> [f64; 5] {
    let jmax = jgk_max();
    [jgk, 150.0, 0.4, 1.573 * jgk / jmax, 5.0]
}

pub fn network(count: usize, jgk: &[f64], method: Method, dt_ms: f64) -> Network {
    let (rhs, fusion) = iom2_kernels();
    let mut state = Vec::with_capacity(count * 20);
    let mut params = Vec::with_capacity(count * 5);
    for i in 0..count {
        state.extend_from_slice(&Y0);
        params.extend_from_slice(&params_row(jgk[if jgk.len() == 1 { 0 } else { i }]));
    }
    Network::new(NetworkSpec {
        rhs,
        count,
        state_names: STATE_NAMES.iter().map(|s| s.to_string()).collect(),
        state_units: vec![String::new(); 20],
        state,
        param_names: PARAM_NAMES.iter().map(|s| s.to_string()).collect(),
        params,
        method,
        dt: dt_ms,
        time_unit: "ms".into(),
        time_unit_seconds: 1e-3,
        output: Some(OutputKernel {
            f: fusion,
            names: vec!["fusion".into()],
            units: vec!["1/ms".into()],
            param_index: vec![],
        }),
    })
    .expect("network builds")
}

/// SplitMix64: a tiny seeded generator for test geometry.
pub struct Rng(pub u64);
impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn normal(&mut self) -> f64 {
        let (u1, u2) = (self.uniform().max(1e-300), self.uniform());
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

pub struct Islet {
    /// Centres, µm.
    pub pos: Vec<[f64; 3]>,
    /// Radii, µm.
    pub radius: Vec<f64>,
    pub edges: Vec<(u32, u32)>,
}

/// Science-spec §3.1 geometry: Poisson-disc (dart throwing, minimum centre
/// distance `d_min`) inside a sphere of `sphere_r` µm, radii U(6.5, 9) µm,
/// contact edge when `d_ij < 1.05 (R_i + R_j)`.
pub fn islet(count: usize, sphere_r: f64, d_min: f64, seed: u64) -> Islet {
    let mut rng = Rng(seed);
    let mut pos: Vec<[f64; 3]> = Vec::with_capacity(count);
    let cell = d_min;
    let dim = (2.0 * sphere_r / cell).ceil() as usize + 1;
    let mut grid: Vec<Vec<u32>> = vec![Vec::new(); dim * dim * dim];
    let key =
        |p: &[f64; 3]| -> [usize; 3] { [0, 1, 2].map(|a| ((p[a] + sphere_r) / cell) as usize) };
    let mut attempts = 0u64;
    while pos.len() < count {
        attempts += 1;
        assert!(
            attempts < 50_000_000,
            "Poisson-disc could not place {count} cells (placed {})",
            pos.len()
        );
        let p = [0, 1, 2].map(|_| (rng.uniform() * 2.0 - 1.0) * sphere_r);
        if p.iter().map(|x| x * x).sum::<f64>() > sphere_r * sphere_r {
            continue;
        }
        let k = key(&p);
        let mut ok = true;
        'scan: for di in k[0].saturating_sub(1)..=(k[0] + 1).min(dim - 1) {
            for dj in k[1].saturating_sub(1)..=(k[1] + 1).min(dim - 1) {
                for dk in k[2].saturating_sub(1)..=(k[2] + 1).min(dim - 1) {
                    for &q in &grid[(di * dim + dj) * dim + dk] {
                        let q = pos[q as usize];
                        let d2: f64 = (0..3).map(|a| (p[a] - q[a]).powi(2)).sum();
                        if d2 < d_min * d_min {
                            ok = false;
                            break 'scan;
                        }
                    }
                }
            }
        }
        if ok {
            grid[(k[0] * dim + k[1]) * dim + k[2]].push(pos.len() as u32);
            pos.push(p);
        }
    }
    let radius: Vec<f64> = (0..count).map(|_| 6.5 + 2.5 * rng.uniform()).collect();
    let mut edges = Vec::new();
    for i in 0..count {
        for j in i + 1..count {
            let d = (0..3)
                .map(|a| (pos[i][a] - pos[j][a]).powi(2))
                .sum::<f64>()
                .sqrt();
            if d < 1.05 * (radius[i] + radius[j]) {
                edges.push((i as u32, j as u32));
            }
        }
    }
    Islet { pos, radius, edges }
}

/// Times (s) of upward crossings of `level` with hysteresis `band`.
pub fn up_crossings(t: &[f64], x: &[f64], level: f64, band: f64) -> Vec<f64> {
    let mut out = Vec::new();
    let mut armed = x.first().is_some_and(|x0| *x0 < level - band);
    for k in 1..x.len() {
        if !armed && x[k] < level - band {
            armed = true;
        }
        if armed && x[k - 1] < level && x[k] >= level {
            let f = (level - x[k - 1]) / (x[k] - x[k - 1]);
            out.push(t[k - 1] + f * (t[k] - t[k - 1]));
            armed = false;
        }
    }
    out
}

pub fn median(mut v: Vec<f64>) -> f64 {
    assert!(!v.is_empty(), "median of nothing");
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}
