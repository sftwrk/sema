//! IOM2 + CWS08 written as Sema equations (tests/fixtures/iom2.sema), run by
//! the B2 network engine, against science-spec §4.6 (11.1 mM, Heun,
//! dt = 0.25 ms) and §3.2/§12.2 (islet wave).

mod common;

use common::*;
use sema_physics::network::{Method, Network};
use sema_physics::Engine;

/// Single-cell trace sampled every `every` steps: (t s, V mV, c µM).
fn single_cell_trace(seconds: f64, every: u64) -> (Vec<f64>, Vec<f64>, Vec<f64>, Network) {
    let mut net = network(1, &[JGK_11], Method::Heun, 0.25);
    let steps = (seconds / 0.25e-3) as u64;
    let n = (steps / every) as usize;
    let (mut t, mut v, mut c) = (
        Vec::with_capacity(n),
        Vec::with_capacity(n),
        Vec::with_capacity(n),
    );
    for _ in 0..steps / every {
        net.step(every);
        t.push(net.time());
        v.push(net.state()[0]);
        c.push(net.state()[2]);
    }
    (t, v, c, net)
}

fn moving_average(x: &[f64], w: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(x.len());
    let mut acc = 0.0;
    for k in 0..x.len() {
        acc += x[k];
        if k >= w {
            acc -= x[k - w];
        }
        out.push(acc / (k + 1).min(w) as f64);
    }
    out
}

pub struct CellNumbers {
    pub period_s: f64,
    pub spike_interval_ms: f64,
    pub spike_median_ms: f64,
    pub v_peak: f64,
    pub periods: usize,
    pub ca_min: f64,
    pub ca_max: f64,
    pub fusion_per_min: f64,
}

/// Measure the spec observables on a 2400 s run (first 600 s discarded).
fn measure() -> CellNumbers {
    let every = 4; // 1 ms samples
    let (t, v, c, net) = single_cell_trace(2400.0, every);
    let skip = t.iter().position(|x| *x >= 600.0).unwrap();
    let (t, v, c) = (&t[skip..], &v[skip..], &c[skip..]);
    // Slow oscillation: 20 s moving average of c, crossings of its mid level.
    let slow = moving_average(c, 20_000);
    let (lo, hi) = slow[20_000..]
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
    let mid = 0.5 * (lo + hi);
    let ups = up_crossings(t, &slow, mid, 0.1 * (hi - lo));
    let intervals: Vec<f64> = ups.windows(2).map(|w| w[1] - w[0]).collect();
    // Spikes: V up-crossings of -40 mV (5 mV hysteresis); intervals < 2 s are
    // within one active phase. The spec's "256 ms (≈ 4 Hz)" is the mean
    // interval (= 1 / mean in-burst frequency); the median is reported too.
    let spikes = up_crossings(t, v, -40.0, 5.0);
    let isi: Vec<f64> = spikes
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|d| *d < 2.0)
        .collect();
    let (ca_min, ca_max) = c
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
    let v_peak = v.iter().cloned().fold(f64::MIN, f64::max);
    let fusion = net.output_integrals()[0];
    CellNumbers {
        period_s: median(intervals.clone()),
        periods: intervals.len(),
        spike_interval_ms: 1e3 * isi.iter().sum::<f64>() / isi.len() as f64,
        spike_median_ms: 1e3 * median(isi),
        v_peak,
        ca_min,
        ca_max,
        fusion_per_min: fusion / (net.time() / 60.0),
    }
}

/// Science-spec §4.6 at 11.1 mM: slow Ca²⁺ period 386 s (Heun, dt 0.25 ms:
/// 384–390 s), spike interval 256 ms, spike peak −21 mV, Ca²⁺
/// 0.060–0.198 µM; ±10 % bands.
#[test]
fn single_cell_iom2_matches_science_spec_bands() {
    let m = measure();
    println!(
        "IOM2 11.1 mM: period {:.1} s over {} periods; spike interval mean {:.0} ms (median {:.0}); peak {:.1} mV; Ca {:.3}..{:.3} uM; fusion {:.2} granules/min (incl. transient)",
        m.period_s, m.periods, m.spike_interval_ms, m.spike_median_ms, m.v_peak, m.ca_min, m.ca_max, m.fusion_per_min
    );
    assert!(
        m.periods >= 3,
        "need at least 3 slow periods, got {}",
        m.periods
    );
    assert!(
        (384.0 * 0.9..=390.0 * 1.1).contains(&m.period_s),
        "slow period {} s",
        m.period_s
    );
    assert!(
        (256.0 * 0.9..=256.0 * 1.1).contains(&m.spike_interval_ms),
        "spike interval {} ms",
        m.spike_interval_ms
    );
    assert!(
        (-21.0 * 1.1..=-21.0 * 0.9).contains(&m.v_peak),
        "spike peak {} mV",
        m.v_peak
    );
    assert!(
        (0.060 * 0.9..=0.060 * 1.1).contains(&m.ca_min),
        "Ca min {}",
        m.ca_min
    );
    assert!(
        (0.198 * 0.9..=0.198 * 1.1).contains(&m.ca_max),
        "Ca max {}",
        m.ca_max
    );
}
