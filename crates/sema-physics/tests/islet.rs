//! Islet network: 1200 IOM2 β-cells on a seeded §3.1 contact graph with
//! gap-junction coupling on V (science spec §3.2, §12.2).

mod common;

use std::time::Instant;

use common::*;
use sema_physics::network::{Method, Network};
use sema_physics::Engine;

const C_M: f64 = 5300e-15; // F (IOM2 C_m = 5300 fF)

/// Heterogeneous islet: J_GK,i = J_GK(G)·ξ_i, ξ ~ N(1, 0.3) clipped to
/// [0.2, 2.5]; g_ij ~ N(g_mean, g_sd) pS truncated at 0; every cell starts
/// from `y0` with V and n jittered so uncoupled cells start out of phase.
fn islet_network(
    count: usize,
    sphere_r: f64,
    g_mean_ps: f64,
    g_sd_ps: f64,
    seed: u64,
    y0: &[f64],
) -> (Network, Islet) {
    let geo = islet(count, sphere_r, 9.0, seed);
    let mut rng = Rng(seed ^ 0xA5A5_5A5A);
    let jgk: Vec<f64> = (0..count)
        .map(|_| JGK_11 * (1.0 + 0.3 * rng.normal()).clamp(0.2, 2.5))
        .collect();
    let mut net = network(count, &jgk, Method::Heun, 0.25);
    for (j, value) in y0.iter().enumerate() {
        net.set_state(j, &[*value]).unwrap();
    }
    let v0: Vec<f64> = (0..count)
        .map(|_| y0[0] - 10.0 + 20.0 * rng.uniform())
        .collect();
    let n0: Vec<f64> = (0..count)
        .map(|_| (y0[1] + 0.05 * (rng.uniform() - 0.5)).max(0.0))
        .collect();
    net.set_state(0, &v0).unwrap();
    net.set_state(1, &n0).unwrap();
    if g_mean_ps > 0.0 {
        let g: Vec<f64> = geo
            .edges
            .iter()
            .map(|_| (g_mean_ps + g_sd_ps * rng.normal()).max(0.0) * 1e-12)
            .collect();
        net.couple(0, 0, &geo.edges, &g, &[C_M]).unwrap();
    }
    (net, geo)
}

/// Mean |V_i − V_j| over contact edges, time-averaged over `seconds` after
/// `warm` seconds (1 ms samples), and the fraction of samples with a
/// depolarised (V > −40 mV) cell.
fn edge_dispersion(net: &mut Network, edges: &[(u32, u32)], warm: f64, seconds: f64) -> (f64, f64) {
    let n = net.meta().count;
    net.step((warm / 0.25e-3) as u64);
    let samples = (seconds / 1e-3) as usize;
    let (mut dispersion, mut active) = (0.0, 0.0);
    for _ in 0..samples {
        net.step(4);
        let y = net.state();
        dispersion += edges
            .iter()
            .map(|(i, j)| (y[*i as usize * 20] - y[*j as usize * 20]).abs())
            .sum::<f64>()
            / edges.len() as f64;
        active += (0..n).filter(|i| y[i * 20] > -40.0).count() as f64 / n as f64;
    }
    (dispersion / samples as f64, active / samples as f64)
}

/// Short qualitative check: gap junctions synchronise the membrane
/// potential. A 150-cell cluster in its active phase, with heterogeneous
/// metabolism and V jittered by ±10 mV, keeps firing asynchronously when
/// uncoupled; coupled at the spec's g = 30 ± 20 pS its contacts converge to a
/// common depolarised plateau (weak coupling synchronises the burst, not the
/// individual spikes — Sherman & Rinzel 1991), so the V difference across
/// contacts collapses.
#[test]
fn coupling_synchronises_neighbouring_cells() {
    // One cell run from the spec initial state into its second active phase
    // (which starts at ≈153 s); every cluster cell starts from that state.
    let mut seed_cell = network(1, &[JGK_11], Method::Heun, 0.25);
    seed_cell.step((165.0 / 0.25e-3) as u64);
    let active = seed_cell.state().to_vec();
    let (mut uncoupled, geo) = islet_network(150, 40.0, 0.0, 0.0, 7, &active);
    let (mut coupled, _) = islet_network(150, 40.0, 30.0, 20.0, 7, &active);
    let mean_degree = 2.0 * geo.edges.len() as f64 / 150.0;
    let (d0, a0) = edge_dispersion(&mut uncoupled, &geo.edges, 2.0, 6.0);
    let (d1, a1) = edge_dispersion(&mut coupled, &geo.edges, 2.0, 6.0);
    println!(
        "150 cells, mean degree {mean_degree:.1}: mean |dV| across contacts uncoupled {d0:.2} mV (depolarised {:.0}%), coupled {d1:.2} mV (depolarised {:.0}%)",
        a0 * 100.0,
        a1 * 100.0
    );
    assert!(d0 > 5.0, "uncoupled cells fire asynchronously: {d0} mV");
    assert!(
        d1 < 0.4 * d0,
        "coupling must synchronise V: {d0} -> {d1} mV"
    );
    assert!(
        a1 > 0.5,
        "the coupled cluster stays in its active (depolarised) phase"
    );
}

/// Per-cell burst onsets (c crossing `up` µM after dropping below `down`).
fn burst_onsets(net: &mut Network, seconds: f64, up: f64, down: f64) -> Vec<Vec<f64>> {
    let n = net.meta().count;
    let mut armed = vec![false; n];
    let mut onsets = vec![Vec::new(); n];
    let chunks = (seconds / 1e-3) as u64;
    for _ in 0..chunks {
        net.step(4);
        let t = net.time();
        let y = net.state();
        for i in 0..n {
            let c = y[i * 20 + 2];
            if c < down {
                armed[i] = true;
            } else if armed[i] && c >= up {
                armed[i] = false;
                onsets[i].push(t);
            }
        }
    }
    onsets
}

/// Benninger's wave speed for one collective event: distance between the
/// centroids of the earliest and latest 10 % of cells to start bursting,
/// divided by their mean onset-time difference.
fn wave_speed(pos: &[[f64; 3]], onset: &[f64]) -> (f64, f64) {
    let mut order: Vec<usize> = (0..onset.len()).collect();
    order.sort_by(|a, b| onset[*a].partial_cmp(&onset[*b]).unwrap());
    let k = (onset.len() / 10).max(1);
    let centroid = |ids: &[usize]| -> ([f64; 3], f64) {
        let mut c = [0.0; 3];
        let mut t = 0.0;
        for i in ids {
            for a in 0..3 {
                c[a] += pos[*i][a] / ids.len() as f64;
            }
            t += onset[*i] / ids.len() as f64;
        }
        (c, t)
    };
    let (c0, t0) = centroid(&order[..k]);
    let (c1, t1) = centroid(&order[order.len() - k..]);
    let d = (0..3).map(|a| (c1[a] - c0[a]).powi(2)).sum::<f64>().sqrt();
    (d / (t1 - t0), t1 - t0)
}

/// Full islet (1200 cells, 75 µm sphere, g = 30 ± 20 pS): performance in
/// sim-seconds per wall-second and the Ca²⁺ wave speed of the second
/// collective burst (the first is set by the shared initial state).
/// Spec target 40–150 µm/s (Benninger 2008: 69 µm/s; §12.2 prototype
/// 78 µm/s). Long: run with `--ignored --nocapture`.
#[test]
#[ignore]
fn islet_1200_cells_wave_and_performance() {
    let (mut net, geo) = islet_network(1200, 75.0, 30.0, 20.0, 2026, &Y0);
    let degree = 2.0 * geo.edges.len() as f64 / 1200.0;
    println!(
        "islet: 1200 cells, {} contacts, mean degree {degree:.2}, pool workers {}",
        geo.edges.len(),
        sema_physics::pool::POOL.workers()
    );
    let start = Instant::now();
    net.step(20_000); // 5 s
    let wall = start.elapsed().as_secs_f64();
    println!("performance: 5 s simulated in {wall:.2} s wall = {:.2}x real time ({:.1} ns per cell-step)", 5.0 / wall, wall / (20_000.0 * 1200.0) * 1e9);
    let seconds = 900.0;
    let start = Instant::now();
    let onsets = burst_onsets(&mut net, seconds, 0.12, 0.09);
    println!(
        "ran {seconds} s in {:.0} s wall",
        start.elapsed().as_secs_f64()
    );
    // Second collective event: each cell's first onset after 250 s.
    let mut onset = Vec::new();
    let mut pos = Vec::new();
    for (i, list) in onsets.iter().enumerate() {
        if let Some(t) = list.iter().find(|t| **t > 250.0) {
            onset.push(*t);
            pos.push(geo.pos[i]);
        }
    }
    let participating = onset.len() as f64 / 1200.0;
    let (speed, spread) = wave_speed(&pos, &onset);
    println!(
        "wave: {:.0}% of cells burst in the event; earliest→latest 10% onset spread {spread:.2} s; speed {speed:.0} um/s",
        participating * 100.0
    );
    assert!(
        participating > 0.8,
        "most cells must join the collective burst"
    );
    assert!(speed.is_finite() && speed > 0.0);
}

#[test]
fn islet_geometry_follows_the_contact_rule() {
    let geo = islet(1200, 75.0, 9.0, 2026);
    let degree = 2.0 * geo.edges.len() as f64 / 1200.0;
    assert!(geo
        .pos
        .iter()
        .all(|p| p.iter().map(|x| x * x).sum::<f64>() <= 75.0 * 75.0));
    assert!((6.0..=14.0).contains(&degree), "mean degree {degree}");
}

/// 1200 cells × 20 states, Heun 0.25 ms: sim-seconds per wall-second
/// (spec target ≥ 2×). Run with `--release --ignored --nocapture`.
#[test]
#[ignore]
fn islet_1200_cells_performance() {
    let (mut net, _) = islet_network(1200, 75.0, 30.0, 20.0, 2026, &Y0);
    net.step(400); // warm the pool and caches
    for parts in [1usize, 4, 8, 12] {
        net.set_partitions(Some(parts));
        let start = Instant::now();
        net.step(8_000); // 2 s
        let wall = start.elapsed().as_secs_f64();
        println!(
            "partitions {parts:2}: 2 s simulated in {wall:.3} s wall = {:.2}x real time ({:.1} ns per cell-step)",
            2.0 / wall,
            wall / (8_000.0 * 1200.0) * 1e9
        );
    }
}
