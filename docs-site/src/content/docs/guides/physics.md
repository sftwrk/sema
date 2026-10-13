---
title: Physics Engines
description: Drive native particle simulations, coupled-cell networks and diffusion fields from Sema with `import physics` — equations as the law, engines as the schedule, background stepping, and binary snapshot frames.
---

`import physics` runs native simulation engines next to your Sema program. You write the
**law** as an f64-lane `equation` (a right-hand side, an output rate) and the **model** in
Sema (parameters with units, couplings, sources, conservation checks); the engine owns the
integration loop and the threads. The normative reference is `docs/PHYSICS.md` (D160,
D161).

## Particles: Brownian dynamics with reactions

**Complete executable project — [`guides-physics-1`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture.

```sema
import physics

# You write the energy; the engine derives the force -dU/dr symbolically and owns the
# cutoff and shift. radius_a/radius_b are supplied per species pair (SI: m, J).
pub equation wca(r: f64, eps: f64, radius_a: f64, radius_b: f64) -> f64:
    s := (radius_a + radius_b) / 2.0 ^ (1.0 / 6.0)
    return 4.0 * eps * ((s / r) ^ 12 - (s / r) ^ 6)

def simulation() -> any !{}:
    sim = physics.particles(box=physics.periodic(60nm, 60nm, 60nm),
        dynamics=physics.brownian(310K, 1ns), seed=7, frame_unit="nm", stride=2)
    sim.species("monomer", 1.5nm, diffusion=Quantity(2.16e-10, "m^2/s"))
    sim.species("dimer", 2.0nm, diffusion=Quantity(1.63e-10, "m^2/s"))
    sim.pair("*", "*", energy=wca, params={"eps": Quantity(4.28e-21, "J")}, cutoff="contact")
    lam = physics.doi_rate(Quantity(1.0e8, "1/(M*s)"), Quantity(2.16e-10, "m^2/s"),
        Quantity(2.16e-10, "m^2/s"), 3nm)                  # Erban–Chapman Eq. 31 → λ
    sim.fuse("monomer", "monomer", "dimer", lam, 3nm)
    sim.split("dimer", ["monomer", "monomer"], Quantity(5.0e5, "1/s"), 3nm)
    sim.conserve("insulin", {"monomer": 1, "dimer": 2})
    sim.place("monomer", 400)                              # random sequential addition
    sim.step(50)
    return sim.observe()["residual.insulin"]               # 0: reactions conserve it

def main() -> None !{observe.record}:
    value = simulation()
    ensure value == 0.0
    print("insulin residual: 0")
```

- Dynamics: `physics.brownian(T, dt)` (overdamped), `physics.langevin(T, friction, dt)`
  (BAOAB) or `physics.verlet(dt)` (NVE). Boxes: `physics.periodic`, `physics.sphere`
  and `physics.slab` (whose surface / `z = 0` plane is the membrane).
- `states(species, names, transitions=[(from, to, rate[, guard])])` gives every particle a
  Markov state; a rate is a Quantity or an equation of `x`, `y`, `z`, `membrane`, `t` and
  engine inputs (`set_input`). Guards like `{"membrane": 10nm}` or `{"site": "channels",
  "within": 150nm}` restrict where a transition may happen; `supply(...)` adds a
  zero-order flux; `tracks(...)` moves particles along polylines at motor speed.
- Frames carry positions (frame unit), species, state and id, velocities for inertial
  dynamics, and reaction/transition/motor events with timestamps. Every run is
  bit-identical for any thread count.

State chains use event-time integration: multiple jumps can occur in one transport
step, and each event carries its sampled timestamp. Inputs and spatial guards are
held at the step boundary; reduce `dt` to resolve rapidly changing fields.
Invalid rates or excessive event work fail explicitly rather than silently skipping
transitions. See the limits and approximation rule in `docs/PHYSICS.md` §5.4 (D164).

## A coupled-cell network

**Complete executable project — [`guides-physics-2`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture.

```sema
import physics

pub equation fhn(t: f64, y: Vec[f64], a: f64, b: f64, eps: f64, i_ext: f64) -> any:
    v := y[0]
    w := y[1]
    return [v - v * v * v / 3.0 - w + i_ext, eps * (v + a - b * w)]

pub equation fhn_drive(t: f64, y: Vec[f64]) -> any:
    return [max(y[0], 0.0)]

def simulation() -> any !{}:
    net = physics.network(rhs=fhn, count=8, state=[-1.0, 1.0],
        params={"a": 0.7, "b": 0.8, "eps": 0.08, "i_ext": tensor([0.3 + 0.05 * i for i in range(8)])},
        method="rk4", dt=50us, time_unit="ms", names=["v", "w"],
        outputs=fhn_drive, output_names=["drive"])
    net.couple("v", [[i, i + 1] for i in range(7)], 50pS, 10pF)   # gap junctions
    net.set_input("i_ext", 0.5, at=5ms)                           # queued, journaled
    net.step(200)
    frame = net.snapshot(["v", "drive_integral"])                 # bytes
    return physics.decode(frame)[0]["step"]

def main() -> None !{observe.record}:
    value = simulation()
    ensure value == 200
    print("network step: 200")
```

- `rhs` must be kernel-able (all parameters `f64`, one `y: Vec[f64]`); it compiles once and
  `sema check` reports a non-kernel-able equation at the call.
- Parameters are shared (one value) or per cell (a list/tensor of `count` values). A
  `Quantity` parameter needs its kernel unit: `units={"g_kca": "pS"}`.
- `couple(state, edges, conductance, capacitance)` adds `-(g_ij / C_i)(V_i − V_j)` to the
  state's derivative for every undirected edge.

## A diffusion field

**Complete executable project — [`guides-physics-3`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture.

```sema
import physics

def main() -> None !{observe.record}:
    field = physics.field(shape=[50, 50, 50], spacing=4um,
        species={"glucose": Quantity(4.4e-10, "m^2/s")}, dt=2ms, initial={"glucose": 11.1mM})
    src = field.source("glucose", Quantity(1.0e-18, "mol/s"), point=[100um, 100um, 100um])
    field.dirichlet("glucose", 11.1mM, voxels=[[0, 0, 0]])
    field.advance(1s)
    c = field.sample("glucose", [[100um, 100um, 100um]])               # mM
    residual = field.observe()["residual.glucose"]                      # conservation ledger
    ensure abs(residual) < 1e-12
    print("field conservation accepted")
```

A `dt` above `dx²/(6D)` is a `StabilityError`.

## Real time and snapshots

`h.run(rate)` advances simulated time at `rate` simulated seconds per wall second on a
background thread (`net.run(1ms / 1s)`); `pause()` and `stop()` halt it. `snapshot(...)`
never waits for the stepping thread: it encodes the latest published state as one binary
frame (a `bytes` value). Commands issued while running are applied between steps and
journaled with their simulated time (`h.journal()`); an explicit `at=` makes them land on
the same step in every run.

Serve frames directly — no base64:

**Named real-context fragment — not standalone.** Compose with the complete [`guides-physics-group-response`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json) source, configuration and inputs.

```sema
from std.web import router, get, serve, raw

def frames(req: dict) -> any !{}:
    return raw(200, "application/x-sema-frames", physics.bundle([net.snapshot(), field.snapshot(stride=2)]))
```

The frame layout (64-byte header, metadata, channel table, 8-byte-aligned payloads,
events) and the `SEPM` multi-frame container are specified in `docs/PHYSICS.md` §6.

## Several engines on one clock

A network and a field coupled by your program must sit at the same simulated time.
`physics.group` advances them with one driver in sync intervals of `dt_sync` (a whole
multiple of every member's `dt`), so they stay lock-stepped at any rate — under load the
whole group slows (`observe()["achieved_rate"]`) instead of drifting apart:

**Named real-context fragment — not standalone.** Compose with the complete [`guides-physics-group-response`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json) source, configuration and inputs.

```sema
    g = physics.group({"islet": net, "tissue": field}, dt_sync=2ms)
    g.run(1.0)                      # one simulated second per wall second
    clock.sleep(100ms)              # wait without polling the clock (!{clock.sleep})
    o = g.observe()                 # o["time.islet"] == o["time.tissue"], o["skew"] == 0
    g.pause()
```

While the group runs, members report `"grouped"`; their commands (`set_input`,
`set_source`, …) still land between steps, on an exact step with `at=`. A paused group
leaves every member bit-identical to stepping it synchronously.
