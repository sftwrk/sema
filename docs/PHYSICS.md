# `import physics` — native physics engines

Normative for the `physics` native module (decisions **D160** and **D161**, review decision D-9 Part B;
LANGUAGE §5.35). Implementation: `crates/sema-physics` (engines, pure Rust + rayon) and
`crates/sema-runtime/src/physics.rs` (the Sema boundary). Equations are compiled by
`crates/sema-kernel` (LANGUAGE §5.28 "Native kernels", D159).

Sema states the **law** (an f64-lane `equation`: a right-hand side, an output rate) and
the **model** (parameters with units, couplings, sources, conservation checks). The engine
owns the **schedule** (integration loop, partitions, threads). The schedule never changes
meaning: a kernel evaluates bit-identically interpreted or compiled, and every engine here
is bit-reproducible for a given initial state and command journal, independent of the
thread count.

Status (2026-10-10): **B1 particles (D161), B2 networks and B3 fields are implemented;
engine groups (`physics.group`, D162) share one simulated clock.**

**Argument boundary (D169).** Constructor and handle-method contracts are reflected
from the same native registry used by the checker, runtime, docs and LSP. Existing
`method_kw` and particle accepted-name data are shared, not copied into another schema.
Unknown/duplicate keywords, positional/keyword rebinding and missing/excess arguments
are rejected before runner commands, stepping or background start, including stored
method aliases. This covers `reaction_placement(policy)`, `add_source_amount`,
snapshot stream/entity/generation selectors and exclusion methods. `unit`/point-unit,
timing and other documented options retain their actual operation-specific meaning;
an energy wall is required for wall energy options. A `place` call cannot supply a
count (positionally or by keyword) together with explicit positions.

## 1. Common rules (contract Part B, as built)

1. **Units at the boundary.** Every dimensional argument is a `Quantity` and is
   dimension-checked where it enters (`DimensionError` names the argument and the
   expected dimension). Engines store numbers in a documented unit system: particles and
   fields in SI (m, s, J, kg, K; mol/m³, mol/s); networks in the unit system of their kernel (`time_unit=`, and
   `units={param: "unit"}` for quantity parameters — a quantity parameter without a
   declared unit is a `DimensionError`, never a silent SI guess). A dimensionless ratio
   (`1ms / 1s`) collapses to a plain number (§5.55) and is accepted where a ratio is
   expected (`run(rate)`).
2. **Opaque handles.** `physics.particles(...)` / `physics.network(...)` /
   `physics.field(...)` return a handle (`type_name` `physics.particles` /
   `physics.network` / `physics.field`). The engine is `Send` and lives
   behind a `Runner` (mutex + double buffer + command queue); the Sema value stays on the
   interpreter thread. Dropping the handle stops its background thread.
3. **Stepping.** `h.step(n=1)` and `h.advance(duration)` run synchronously in whole steps
   (`advance` takes `round(duration / dt)` steps and returns that count). Both are a
   `PhysicsError` while the background driver runs.
4. **Background run.** `h.run(rate)` starts (or retargets) a driver thread that advances
   simulated time at `rate` simulated seconds per wall second, in whole steps, in chunks of
   about 4 ms of wall time. A chunk advances in sub-chunks sized from the cost just
   measured (starting at one step each chunk, growing at most 2× per sub-chunk) and ends
   once its wall budget is used or the mode leaves running, so `pause()`/`stop()`/`observe()`
   and commands wait about one chunk even right after `run()` or after a change that made
   steps costlier. `h.pause()` suspends it at the next step boundary (and waits
   for that boundary); `h.stop()` joins the thread; `h.status()` is `"idle"`, `"running"`,
   `"paused"`, `"grouped"` (driven by a running `physics.group`, §1.9) or `"failed"` (a step
   panicked — an engine bug; the engine refuses further use with a `PhysicsError` instead of
   wedging). When the engine cannot keep up, the driver runs flat out; if it falls
   more than 250 ms of wall time behind it re-anchors its clock instead of trying to catch
   up (`observe()["lag_resets"]` counts this, `achieved_rate` reports the real rate).
5. **Snapshots never block.** The driver publishes a copy of the engine state at most
   every 10 ms (and after every synchronous call, `pause` and `stop`) into a double
   buffer. `h.snapshot(...)`, `h.read(...)`, `f.sample(...)` and `f.slice(...)` read the
   latest published state: an `Arc` clone under a short lock, never waiting for the step
   in flight.
6. **Commands.** Every mutation (`couple`, `set_input`, `set_state`, `dirichlet`,
   `source`, `set_source`, `add_source_amount`, particle `place`/`add`/`remove`) is validated synchronously at the call (typed errors at the
   call site), then queued and applied **between steps**. Without `at=`, a command applies
   at the next boundary (immediately while the engine is idle or paused); with
   `at=<time>` it applies at the first boundary whose simulated time is `>= at` (half-step
   tolerance). Each application is journaled with its sequence number, label, requested
   time, and the simulated time and step it landed on (`h.journal()`: dicts with `seq`,
   `label`, `at`, `time`, `step`, `error`), and emits a `COMMAND` event in the next frame.
   Commands are fallible where they land: one whose precondition no longer holds (e.g. a
   queued `place` that no longer fits) changes nothing, is journaled with its `error`
   message, sets `b = 1` on its `COMMAND` event and counts in
   `observe()["failed_commands"]` — it never aborts the program or the driver. Everything
   static is checked at the call instead: a `set_dirichlet`/`set_source`/`set_coupling`
   whose id was created with a later `at=` and would land before that creation is a
   `ValueError` ("cannot be changed at t = …"); a queued `place`/`add` validates explicit
   positions (finite, inside the box for the species radius), the count limit and the
   temperature at the call. Particle configuration methods (`species`, `pair`,
   `fuse`, `states`, …) are fallible commands applied synchronously at the current boundary
   (`Runner::command_now`): journaled only on success, an error while running.
7. **Determinism.** A trajectory is a function of the initial state and the
   (step, command) sequence in the journal. The driver only advances whole steps, so a
   background run paused at step *k* is bit-identical to `step(k)` with the same
   commands; commands given `at=` land on the same step regardless of wall timing. Wall
   timing only decides *which* published state a snapshot sees — so `run()` is the one
   wall-clock-dependent operation (its frames carry the exact `step` and `t`).
8. **Observables.** `h.observe()` returns a dict of floats: the common `time` (s),
   `steps`, `wall_ms_per_step`, `achieved_rate`, `lag_resets`, `pending_commands`,
   `failed_commands`, `dropped_events`, plus engine physics (§3, §4, §5.8). The engine's
   time, step and conservation ledger are read at **one instant** under its lock;
   `observe()` may wait for work in flight, whereas `snapshot()` reads published state.
   Conservation contracts are checked in Sema (`ensure`/`check` over `observe()` values),
   not hidden in the engine.
9. **Engine groups.** `g = physics.group(members, dt_sync=None)` advances several engines
   on **one** simulated clock with one driver. `members` is a list of handles (named by
   kind — `network`, `field`, `particles` — suffixed with their list index when a kind
   repeats) or a dict `{name: handle}`. `dt_sync` (a time Quantity; default the largest
   member `dt`) must be a whole multiple of every member's `dt` (else `ValueError`); one
   **sync interval** advances member *i* by `dt_sync / dt_i` whole steps, members in order.
   Methods: `g.step(n=1)` (n intervals, synchronously), `g.advance(duration)` (`round(duration
   / dt_sync)` intervals; returns the count), `g.run(rate)`, `g.pause()`, `g.stop()`,
   `g.status()` (`"idle"`/`"running"`/`"paused"`/`"failed"`), `g.observe()` and
   `g.members()` (`{name: handle}`). `observe()` reports `intervals`, `dt_sync`, `time`
   (earliest member time), `skew` (latest − earliest member time; 0 for members created
   together), `achieved_rate`, `wall_ms_per_interval`, `lag_resets`, `members`, and per
   member `time.<name>` and `steps.<name>`. The background driver is §1.4's with the
   interval as its unit: it never splits an interval, so members stay lock-stepped at any
   rate, and when the work per interval exceeds the wall budget the **whole group slows
   uniformly** (`achieved_rate` < `rate`) instead of members drifting apart. While the
   group runs, members report `"grouped"`, their own `step`/`advance`/`run`/`pause`/`stop`
   are `PhysicsError`s, and their commands queue for the next member boundary (so `at=`
   still lands on an exact step); `g.pause()` hands them back paused, `g.stop()` idle.
   Running needs every member idle or paused (not running on its own, not in another
   running group). **Determinism:** a group run paused after *k* intervals leaves every
   member bit-identical to advancing it `k · dt_sync / dt_i` steps synchronously with the
   same commands (tested). Members may still be stepped alone while the group is idle or
   paused; the group then reports the resulting `skew`.
   Pause/resume retains bounded sub-interval clock progress (at most one sync interval),
   excluding time held paused. Frequent pause/read/resume snapshots therefore cannot starve
   the shared clock before its next interval becomes due; `stop()` resets that fraction.
   Scheduling lag excludes one normally due whole interval: low rates whose
   `dt_sync / rate` exceeds 250 ms are not overload by themselves. Lag re-anchors to
   the actual completed interval clock. Standalone drivers recheck sampled mode/rate
   under their advancement lock before stepping, so pause/group handoff is quiescent.
10. **Size limits.** Engines are bounded before anything is allocated: a network holds at
   most 2²⁷ values in `count × (states + parameters)`, a field at most 2²⁷ in
   `voxels × (species + 1)`, a particle engine at most 2²⁴ particles (`place`/`add` beyond it,
   including queued ones, is checked at the call). The products use checked arithmetic, so
   an absurd size is a `ValueError` naming the limit — never an abort or a runaway
   allocation. A network needs at least one state (an rhs returning `[]` is a `ValueError`).

Errors: `TypeError` (argument kinds/keywords), `DimensionError`, `UnitError`,
`ValueError`, `ShapeError`, `DTypeError`, `KernelError` (equation outside the kernel
fragment), `StabilityError` (FTCS), `PhysicsError` (engine state, frame decoding),
`AttributeError` (unknown method).

## 2. Module functions

| Member | Signature | Result |
|---|---|---|
| `physics.particles` | keyword-only, §5 | particle handle |
| `physics.periodic` / `physics.sphere` / `physics.slab` | §5.1 | box description (dict) |
| `physics.brownian` / `physics.langevin` / `physics.verlet` | §5.1 | dynamics description (dict) |
| `physics.doi_rate(k_on, d_a, d_b, radius)` | §5.3 | `Quantity[1/s]` (Erban–Chapman Eq. 31 solved for λ) |
| `physics.doi_k_on(rate, d_a, d_b, radius)` | §5.3 | `Quantity[m³/s]` |
| `physics.network` | keyword-only, §3 | network handle |
| `physics.field` | keyword-only, §4 | field handle |
| `physics.decode(data: bytes)` | one frame or a bundle | `list[dict]`, one per frame (§6.4) |
| `physics.bundle(frames: list[bytes])` | encoded frames | `bytes` multi-frame container (§6.3) |
| `physics.group(members, dt_sync=None)` | list or dict of engine handles; `dt_sync` time | group handle (`physics.group`, §1.9) |

Common handle methods: `step(n=1)`, `advance(duration)`, `run(rate)`, `pause()`,
`stop()`, `status()`, `snapshot(...)`, `observe()`, `journal()`.

All engine `snapshot` methods accept optional `stream_id=<u32>`, `entity_id=<u32>`
and `generation=<u32>`. Each supplied selector is written to the ordinary SEPF v1
metadata table as an exactly represented f64. Applications define/export the stream
mapping and entity/generation scope; consumers MUST NOT infer identity from frame order,
engine kind, shape or particle count. Omitting selectors preserves the previous
metadata/schema and protocol behavior.

## 3. B2 — `physics.network` (coupled-cell ODEs)

```sema
import physics

net = physics.network(
    rhs=iom2,                       # equation f(t: f64, y: Vec[f64], p1: f64, ...) -> list
    count=1200,                     # cells
    state=y0,                       # [S] (broadcast), [N, S] tensor/list, or flat N·S
    params={"j_gk": per_cell, "g_kca": 150.0, ...},   # every rhs parameter, by name
    method="heun",                  # "heun" (explicit RK2) | "rk4"
    dt=0.25ms,                      # Quantity[time]
    time_unit="ms",                 # the unit of t and of d/dt in the kernel
    names=["v", "n", ...],          # state channel names (default y0..y{S-1})
    state_units=["mV", "", ...],    # channel units carried in frames
    units={"g_kca": "pS"},          # engine unit for any parameter given as a Quantity
    outputs=iom2_fusion,            # optional g(t, y, q...) -> list; q ⊆ params by name
    output_names=["fusion"],
    output_units=["1/ms"],
)
```

- **Kernel.** `rhs` must be a kernel-able f64-lane equation `f(t: f64, y: Vec[f64],
  p...: f64)` returning a list of S derivatives; it is compiled once through
  `sema-kernel` (`Kernel::rhs_fn`). `sema check` reports a non-kernel-able `rhs=`/
  `outputs=` statically (`KernelError: \`physics.network\` requires a kernel-able
  equation; …`, the `kernel_check` consumer `physics.network`). The engine passes `t` in
  `time_unit` and every parameter as the plain number given (or the Quantity converted to
  its `units=` entry); the kernel's derivatives are per `time_unit`.
- **Per-cell heterogeneity.** A parameter given as one number/Quantity is shared; a list
  or tensor of length `count` is per cell.
- **Integrators.** Heun: `k1 = F(t, y)`, `ỹ = y + dt k1`, `k2 = F(t + dt, ỹ)`,
  `y += dt/2 (k1 + k2)`. RK4: classical. `F` is the kernel plus all couplings, evaluated
  for every cell at the same stage state, so coupling is exact per stage (no lagged halo).
- **Outputs.** The optional output kernel is evaluated at every stage; channel `<name>`
  is its value at the snapshot state and `<name>_integral` its time integral with the
  integrator's own quadrature (Heun: trapezoid; RK4: Simpson weights), in
  `output_unit·time_unit` — e.g. the cumulative fused-granule count from the fusion rate.

| Method | Signature (units) | Effect |
|---|---|---|
| `couple` | `(state: str \| int, edges, conductance, capacitance, unit=None, at=None) -> int` | add `-Σ_j (g_ij / C_i)(Y_i[s] − Y_j[s])` to `dY_i[s]/dt`; returns the coupling id |
| `set_coupling` | `(id: int, scale: float ≥ 0, at=None)` | scale that coupling's installed conductances (absolute, not cumulative; 0 uncouples), e.g. a gap-junction blocker |
| `set_input` | `(name: str, value, unit=None, at=None)` | replace parameter `name` (scalar or per cell); a Quantity converts to `unit=`, else to the construction-time `units={name: …}` entry |
| `set_state` | `(name: str, value, unit=None, at=None)` | replace state `name` (scalar or per cell); a Quantity converts to `unit=`, else to that state's `state_units` entry |
| `read` | `(channel: str) -> Tensor[N]` | channel values from the latest published state |
| `snapshot` | `(channels: list[str] = all states) -> bytes` | binary frame (§6) |

`couple`: `edges` is an `[E, 2]` tensor or a list of `[i, j]` pairs, **undirected** (each
pair couples both cells; listing both directions doubles the conductance); self edges and
out-of-range cells are `ValueError`. `conductance` is one conductance Quantity, a list of
them (one per edge), or a tensor/list of numbers with `unit="pS"`; `capacitance` is one
capacitance Quantity or one per cell. The coefficient `g_ij / C_i` is formed in SI (1/s)
and converted to 1/`time_unit` — gap junctions `C_m dV_i/dt = −I_ion − Σ g_ij (V_i − V_j)`.
Each cell's coupling sum runs over its neighbours in ascending index order.

Channels: every state name, every parameter name, every output name and
`<output>_integral`, and `id` (u32). States/parameters/outputs export as f32.

Network observables: `cells`, `states`, `dt` (s), `couplings`, `threads`,
`mean.<state>`, `total.<output>_integral` (sequential fixed-order sums).

**Threading.** Each integrator stage is one sweep over cells on a persistent lock-step
worker pool (`crates/sema-physics/src/pool.rs`): fixed contiguous partitions, workers
spin ~200 µs between sweeps and then park, the calling thread runs partition 0. The pool
size is `SEMA_PHYSICS_THREADS` (default: available parallelism capped at 8, because the
slowest core paces a lock-step sweep). Populations under 64 cells run on the calling
thread. Partitions write disjoint rows from read-only stage inputs and there are no
cross-cell reductions inside a step, so results are **bit-identical for every thread
count and partition** (tested for 1, 2, 3 and 8 partitions).

## 4. B3 — `physics.field` (explicit FTCS diffusion)

```sema
field = physics.field(
    shape=[50, 50, 50],             # voxels
    spacing=4um,                    # voxel edge, Quantity[length]
    species={"glucose": Quantity(4.4e-10, "m^2/s"), "insulin": Quantity(0.8e-10, "m^2/s")},
    dt=2ms,                         # Quantity[time]
    initial={"glucose": 11.1mM},    # uniform start, Quantity[concentration]; default 0
    origin=[-100um, -100um, -100um],  # corner of voxel (0, 0, 0); default 0
)
```

- Concentrations are SI mol/m³ (= mM) at voxel centres `origin + (i + ½, j + ½, k + ½)·dx`;
  flat index `(i·ny + j)·nz + k`.
- Scheme: `c' = c + D dt/dx² Σ_{existing neighbours} (c_n − c)` — the 7-point Laplacian
  in flux form with closed (zero-flux) box walls, so `Σ c·V` is conserved exactly up to
  rounding. Explicit FTCS requires `dt ≤ dx²/(6D)` for every species; a larger `dt` is a
  `StabilityError` naming the species and both numbers.
- Per step and species: diffusion (parallel over x-slabs on rayon; each voxel reads only
  the previous field), then sources in insertion order, then Dirichlet voxels reset.

| Method | Signature (units) | Effect |
|---|---|---|
| `dirichlet` | `(species, value: concentration, mask= \| voxels= \| point= \| points=, point_unit=None, at=None) -> int` | hold those voxels at `value` after every step (e.g. capillary voxels at plasma concentration); returns the region id |
| `set_dirichlet` | `(id: int, value: concentration, at=None)` | change a region's held value in place (a boundary that follows plasma concentration); the jump is booked as Dirichlet exchange |
| `source` | `(species, rate: amount/time, mask= \| voxels= \| point= \| points=, …, at=None) -> int` | add `rate` (mol/s; negative = sink) spread evenly over the voxels; returns the source id |
| `set_source` | `(id: int, rate: amount/time, at=None)` | change a source's rate |
| `add_source_amount` | `(id: int, amount: amount, at=None)` | add finite non-negative inventory to an existing source; delivered once at the next field step after command landing, evenly over its voxels; repeated credits add, never replace |
| `sample` | `(species, points, point_unit=None, unit="mM") -> Tensor[P]` | trilinear interpolation between voxel centres (points outside the box: `ValueError`) |
| `slice` | `(species, axis: 0..2, index, unit="mM") -> Tensor[rows, cols]` | one voxel plane; rows/cols are the remaining axes in order |
| `snapshot` | `(channels = all species, stride=1) -> bytes` | `stride³` block-averaged f32 3-D channels; `"mask"` = u8 Dirichlet union |

Voxel selections: `mask=` a bool tensor of the field shape, `voxels=` `[[i, j, k], …]`,
`point=`/`points=` length quantities (or numbers with `point_unit=`) selecting the voxels
that contain them — exactly one form per call.

Field observables per species: `amount.<s>` (mol), `initial_amount.<s>`,
`source_amount.<s>` (∫ sources), `dirichlet_exchange.<s>` (amount the Dirichlet resets
added/removed), `residual.<s>` = amount − initial − sources − exchange (zero up to
rounding: the conservation contract to check in Sema), `min.<s>`, `max.<s>`; plus
`voxels`, `dt`, `sources`, `dirichlet_regions`, `threads`.
`pending_source_amount.<s>` is the finite inventory on source sites not yet delivered (mol).
Finite credits do not change held source rates or create sources/reset commands; `source_amount`
books their actual delivery, and subsequent steps cannot repeat it. Inventory remains pending
while paused. Amount must be finite/non-negative; inventory overflow fails the command.

## 5. B1 — `physics.particles` (Brownian, Langevin and Verlet particles)

```sema
import physics

# WCA from the species radii (science-spec §5.4): σ = (R_a + R_b)/2^(1/6), cutoff R_a + R_b.
pub equation wca(r: f64, eps: f64, radius_a: f64, radius_b: f64) -> f64:
    s := (radius_a + radius_b) / 2.0 ^ (1.0 / 6.0)
    return 4.0 * eps * ((s / r) ^ 12 - (s / r) ^ 6)

sim = physics.particles(
    box=physics.periodic(190nm, 190nm, 190nm),   # | physics.sphere(r, wall=…) | physics.slab(lx, ly, lz, wall=…)
    dynamics=physics.brownian(310K, 1.5ns),      # | physics.langevin(T, friction, dt) | physics.verlet(dt)
    seed=7,
    frame_unit="nm",                             # unit of positions in frames and read()
    stride=10,                                   # keyframe every 10 steps (or output_interval=15ns)
    inputs={"ca": 0.1},                          # engine inputs for rate/drift/external kernels
)
sim.species("monomer", 1.5nm, diffusion=Quantity(7.5e-11, "m^2/s"))
sim.species("dimer", 2.0nm, diffusion=Quantity(5.6e-11, "m^2/s"))
sim.pair("*", "*", energy=wca, params={"eps": Quantity(4.28e-21, "J")}, cutoff="contact")
lam = physics.doi_rate(Quantity(1.0e8, "1/(M*s)"), Quantity(7.5e-11, "m^2/s"), Quantity(7.5e-11, "m^2/s"), 3nm)
sim.fuse("monomer", "monomer", "dimer", lam, 3nm)
sim.split("dimer", ["monomer", "monomer"], Quantity(530.0, "1/s"), 3nm)   # see "Detailed balance"
sim.conserve("insulin", {"monomer": 1, "dimer": 2})
sim.place("monomer", 2000)                       # seeded random sequential addition
sim.run(1us / 1s)
```

**Unit system.** The engine is SI throughout: positions m, time s, energies J, masses kg,
temperature K, charge C, rates 1/s. Kernels receive SI numbers — the pair distance `r` in m,
energies returned in J — and every Quantity argument is converted to SI at the boundary
(`DimensionError` names the argument). Plain numbers in `params={…}` are passed unchanged.
Frames and `read()` give positions in `frame_unit` (default `"nm"`) and velocities in
`frame_unit/s`.

### 5.1 Boxes and dynamics

| Constructor | Geometry |
|---|---|
| `physics.periodic(lx, ly, lz)` | `[0, Lx) × [0, Ly) × [0, Lz)`, periodic, minimum image; no membrane |
| `physics.sphere(radius, wall="reflect")` | centred at the origin; the surface is the **membrane** |
| `physics.slab(lx, ly, lz, wall="reflect")` | periodic in x, y; `z ∈ [0, Lz]`; the plane `z = 0` is the **membrane**, `z = Lz` a second wall |

Walls: `"reflect"` mirrors the particle *surface* at the boundary (centre within `R − a` of
the sphere centre; `a ≤ z ≤ Lz − a`), flipping the normal velocity for inertial dynamics.
`wall=<equation U(h, …)>` adds a wall energy of the surface gap `h` (m; `R − |x| − a`,
`z − a`, `Lz − z − a`) with `wall_params={…}`, `wall_cutoff=` (applied while `h < cutoff`)
and `wall_shift=True` (`U − U(cutoff)`); its force `−dU/dh` along the wall normal comes
from the symbolic derivative, and reflection stays on as a containment guard. The engine
also supplies `radius` (the particle radius, m) to a wall kernel that names it.

| Dynamics | Update per step (D = species diffusion, m = species mass) |
|---|---|
| `physics.brownian(temperature, dt)` | Euler–Maruyama `x += (D/kT) F dt + sqrt(2 D dt) ξ` (+ drift and motor terms) |
| `physics.langevin(temperature, friction, dt)` | BAOAB: `v += F/m dt/2`, `x += v dt/2`, `v = e^{−γdt} v + sqrt((1 − e^{−2γdt}) kT/m) ξ`, `x += v dt/2`, forces, `v += F/m dt/2` |
| `physics.verlet(dt)` | NVE velocity Verlet |

Inertial integrators evaluate the post-drift forces (at `x_{n+1}`) at time `t_{n+1}`, so a
time-dependent external field or input enters the second half-kick on time (velocity
Verlet is exact for a force linear in `t`).

Brownian particles have no physical velocity: frames carry none (choose `stride` so that
one keyframe ≤ one displayed frame; visual-spec §6.7). Inertial frames carry velocities for
Hermite playout.

### 5.2 Methods

Configuration methods apply synchronously at the current step boundary (journaled; typed
errors at the call). They need the engine idle or paused and no queued `at=` commands
(`PhysicsError` otherwise). `place`/`add`/`remove`/`set_input` may be queued with `at=` or
while running.

| Method | Signature (units) | Effect |
|---|---|---|
| `species` | `(name, radius: length, diffusion=m²/s, mass=kg, charge=C) -> int` | declare a species; returns its `u16` code. `diffusion` is required for brownian dynamics, `mass` for inertial |
| `exclude_sphere` | `(species, center, radius: length, point_unit=None)` | one internal reflecting sphere in a Brownian sphere box; granule surface, not centre, is excluded; configuration-only |
| `pair` | `(a, b, energy=U(r, …), params={…}, cutoff=length \| "contact", shift=True)` | pair energy between species `a` and `b` (a name, a list, or `"*"`); force `−dU/dr` from the symbolic derivative; `"contact"` = `R_a + R_b` per species pair; `shift` subtracts `U(cutoff)` from the energy |
| `external` | `(species, energy=U(x, y, z, …), params={…})` | an external field; force `−∇U` from the symbolic derivatives by x, y, z |
| `drift` | `(species, velocity=v(x, y, z, …) -> [vx, vy, vz], params={…})` | deterministic velocity (m/s) added to brownian steps |
| `tracks` | `(polylines, speed, on_rate, off_rate, species, capture, direction="plus", point_unit=None) -> int` | motor transport along polylines (§5.5) |
| `fuse` | `(a, b, product, rate: 1/s, radius: length, name=None) -> int` | Doi `A + B → C` |
| `split` | `(c, products: list, rate: 1/s, separation: length, placement="uniform", name=None) -> int` | `C → P1 + P2 (+ …)` |
| `convert` | `(a, b, rate: 1/s, name=None) -> int` | `A → B` |
| `reaction_placement` | `(policy="ideal" \| "nonoverlap")` | choose unchanged ideal proposals or one-shot global nonoverlap rejection for all reactions; configuration-only |
| `states` | `(species, names, transitions=[(from, to, rate[, guard])], initial=None, immobile=[…])` | per-particle Markov chain (§5.4) |
| `supply` | `(species, state, rate: 1/s, source=None, guard=None)` | zero-order supply into `state` |
| `sites` | `(name, points, point_unit=None) -> int` | a named point set for guards |
| `conserve` | `(name, weights={species: w})` | observable `conserved.<name>` and `residual.<name>` |
| `place` | `(species, count, rule="random" \| "lattice", region=None, temperature=None, at=None) -> list[int]` or `(species, positions=…)` | add particles (§5.6) |
| `add` | `(species, positions, point_unit=None, at=None) -> list[int]` | add particles at explicit positions |
| `remove` | `(ids, at=None) -> int` | remove particles by id |
| `set_input` | `(name, value, unit=None, at=None)` | set an engine input |
| `read` | `(channel, unit=None) -> Tensor` | `position`/`velocity` `[N, 3]` (frame unit, or `unit=`), `species`, `state`, `id`, `attached` `[N]` |
| `snapshot` | `(channels=None) -> bytes` | binary frame (§6); default `position`, (`velocity`), `species`, `state`, `id` |

`place`/`add`/`remove` return the new ids / the removed count when they apply immediately,
and `None` when queued (a queued placement that cannot fit counts in
`observe()["place_failures"]` and is journaled with its error, §1.6; everything static —
explicit positions, the count limit, `temperature` — is checked at the call).

**Engine-supplied kernel parameters** (bound by name; every other parameter comes from
`params={…}` or, for rate/drift/external kernels, from an engine input of that name — an
unbound parameter is a `ValueError` naming it):

| Kernel | Engine-supplied names |
|---|---|
| pair energy | `r` (required), `radius_a`, `radius_b`, `charge_a`, `charge_b` (of the two species) |
| wall energy | `h` (required), `radius` |
| external energy, drift velocity | `x`, `y`, `z`, `t` (+ inputs) |
| transition rate | `x`, `y`, `z`, `membrane` (surface gap to the membrane, m), `t` (+ inputs) |

`sema check` validates the equations passed as `energy=`/`velocity=` to any `.pair`,
`.external` or `.drift` call on a non-module receiver (`helper.pair(...)` with `helper` an
imported module is a module function and is not checked) and `wall=` of
`physics.sphere`/`physics.slab` (the `kernel_check` consumers `.pair`, `.external`,
`.drift`, `physics.sphere`, `physics.slab`). Equation names resolve per module — local
declarations, then explicit `from <module> import` names — both for the argument and for
inlining, so a same-named equation in another module never stands in.
Transition-rate equations are checked when `states(...)` runs.

### 5.3 Reactions (Doi scheme, ReaDDy semantics)

Per step, every pair `(i, j)` of a `fuse` reaction's educt species closer than `radius`
reacts with probability `1 − e^{−λ dt}`; `split`/`convert` fire per particle with `1 −
e^{−k dt}`. All candidates of a step (from the positions after the move) are resolved in the
order of a random priority drawn from their own stream; a particle takes part in at most one
reaction per step. Keep `λ dt ≲ 0.1` (ReaDDy's rule) — `λ dt` is the per-step probability.

- **Fusion** places the product at the (minimum-image) midpoint; the A educt **keeps its
  id** and becomes the product; the B educt is removed. Inertial dynamics: the product gets
  the mass-weighted mean velocity.
- **Fission** with two products places them at `x ± r/2 · u` (random unit `u`): `placement=
  "uniform"` draws `r = separation · U^{1/3}` (relative vector uniform in the ball — the
  iPRD-DB detailed-balance placement for a reverse `fuse` of radius `separation`),
  `"shell"` uses `r = separation`. More than two products sit at `separation/2` along
  independent random directions. The parent keeps its id as the first product; the others
  get new ids. Products inherit the parent velocity.
- **Detailed balance.** For distinct, non-interacting products, `fuse(A, B, C, λ, ρ)` +
  `split(C, [A, B], μ, ρ, placement="uniform")` has equilibrium `K_d = [A][B]/[C] =
  μ / (λ · 4/3 π ρ³)` (number densities; finite-step `K_d =
  (1 − e^{−μdt}) / ((1 − e^{−λdt}) V_ρ)`). For a target `K_d`, set `μ = K_d λ V_ρ`.
  **Identical products** visit each unordered pair once: `2A ⇌ C` instead has
  `K_d = [A]²/[C] = 2μ/(λ V_ρ)` (finite-step: twice the probability ratio).
  For the convention `d[C]/dt = k_on[A]² − k_off[C]`, calibrate `doi_rate(2 k_on, …)`
  and reverse probability `p_split = K_d V_ρ p_fuse / 2`. In either convention the
  macroscopic `k_off = K_d k_on` is not the microscopic split attempt rate.
  **Not implemented:** the iPRD-DB Metropolis correction for interaction energies
  inside the reaction volume; with WCA between products detailed balance is approximate.
  `reaction_placement("nonoverlap")` keeps the same uniform-ball/shell proposal
  and the same attempt hazard, then tests the COMPLETE product configuration
  against product-product and surviving-neighbour surface contacts (minimum
  image), box/exclusion containment and finite installed pair energy/force.
  Fusion tests its midpoint product excluding both educts; split excludes only
  its parent; conversion tests its new radius. Previously consumed particles
  are absent, and earlier accepted products participate in later tests.
  A failed trial changes no ids, species, states, attachments, positions,
  velocities, event stream, inventory or realised-reaction count. It increments
  `reaction_rejections.<name>`; there is **one draw, no reroll until acceptance**.
  The reverse convention remains the original uniform ball (or declared shell);
  rejection is not conditioned/renormalised to the allowed shell volume.
  Consequently accepted interacting forward/reverse rates and equilibrium Kd
  are **approximate and uncalibrated**, not the ideal finite-step formula or
  an iPRD-DB/Metropolis detailed-balance implementation. This numerical placement
  guard prevents injecting WCA overlap; it does not prove subsequent Euler
  transport is stable, which needs equal-duration timestep/MSD/energy tests.
  Default `"ideal"` retains existing ideal-gas reaction behavior exactly.
- A species change resets the particle's state to its chain's initial state, its MSD
  displacement and any motor attachment.

`physics.doi_rate(k_on, d_a, d_b, radius) -> Quantity[1/s]` solves Erban & Chapman (2009)
Eq. 31, `k = 4π(D_a + D_b)[ρ − sqrt((D_a + D_b)/λ) tanh(ρ sqrt(λ/(D_a + D_b)))]`, for `λ`
(bisection on `κ = ρ sqrt(λ/D)`, 200 halvings). `k_on` is a per-pair rate constant (m³/s)
or a molar one (`1/(M*s)`, divided by N_A). `k_on ≥ 4π(D_a + D_b)ρ` (the Smoluchowski limit)
is a `ValueError`. `physics.doi_k_on(rate, d_a, d_b, radius) -> Quantity[m³/s]` is the
forward formula.

### 5.4 Discrete states (Markov), guards and supply

`states(species, names, transitions, initial=names[0], immobile=[…])` gives every particle
of the listed species a `u8` state. A Gillespie event-time integrator samples each
waiting time from the total outgoing rate, chooses transition `j` with probability
`k_j / Σk`, and repeats for the remaining part of the transport step. Fast chains can
make multiple jumps; transition events carry the sampled time within that step.
Positions, guards, input values and equation-rate time are frozen at the step boundary,
so integration is exact for that piecewise-constant generator, not for continuously
changing spatial or input fields. Reduce the transport step to resolve such changes.
A rate is a Quantity (1/s) or an equation of the engine-supplied names and inputs;
negative/non-finite rates fail with a typed error rather than being silently clamped.
Work is bounded to 4096 jumps per particle and 1,000,000 jumps per transport step;
exhaustion marks the engine failed with `PhysicsError` and a timestep/rate diagnostic.
States listed in `immobile` do not move, receive no drift and do not attach to tracks.

A **guard** (4th tuple element, or `supply(guard=…)`) is a dict: `{"membrane": d}` allows
the transition only within surface gap `d` of the membrane; `{"site": name, "within": r}`
only within centre distance `r` of a point of the site set `name`; both may be combined.
Guards cover the docking (≤ 10 nm from the plasma membrane) and microdomain (≤ 150 nm from
one of 600 channel sites) constraints of science-spec §4.7. Site lookups use a hash grid of
cell size `within`.

`supply(species, state, rate, source=names[0], guard=None)` moves `n ~ Poisson(rate·dt)`
particles per step from `source` to `state`, chosen uniformly among the eligible ones (in
`source`, satisfying the guard); a shortfall counts in `supply_unmet.<species>.<state>`.

### 5.5 Transport

`tracks(polylines, speed, on_rate, off_rate, species, capture, direction)`: each step a
free, mobile particle attaches with probability `1 − e^{−on_rate·dt}` to the nearest point
of the nearest polyline within `capture` (if any); an attached particle moves
`speed · dt` along the local tangent per step on top of its Brownian displacement (never
past either end), detaches with probability `1 − e^{−off_rate·dt}` per step, and detaches at
the end of the track. `direction`: `"plus"` (toward the last point), `"minus"`, `"both"`
(random per attachment). The particle is not snapped to the track. Polylines are lists of
points (length quantities) or `[K, 3]` tensors with `point_unit=`. `drift` and `tracks` are
brownian-only.

`exclude_sphere` implements an internal hard boundary without increasing a soft
potential's epsilon. It uses radial endpoint reflection at the transport step and
updates the actual displacement; this is a reflected Euler approximation, not an
exact continuous reflected-Brownian path. Initial and subsequent placements cannot
enter it. The selected sphere must leave a nonempty shell; an existing particle inside,
inertial dynamics, a second sphere, non-spherical boxes or species-changing reactions
are typed errors. Markov labels and motors remain supported. Roundoff is allowed only
at 32 machine epsilons; unresolved large steps fail rather than penetrating silently.

### 5.6 Placement

`place(species, count, rule="random")` is seeded random sequential addition: uniform
candidates in the box (or `region={"center": p, "radius": r}` / `{"lo": p, "hi": q}`)
rejected while the particle would overlap any other (centre distance `< a_i + a_j`, also for
a point particle `a_i = 0` against existing finite particles), up to
100 000 attempts per particle; failure is a `ValueError` and adds nothing. A region may
cross a periodic boundary: containment is tested on the unwrapped candidate, which is then
wrapped into the box.
`rule="lattice"` fills the region with a simple cubic lattice (shrinking the spacing until
`count` sites fit). `positions=` places explicitly (wrapped on periodic axes; outside the
box is a `ValueError`). Inertial particles get Maxwell–Boltzmann velocities at
`temperature=` (default: the Langevin temperature; Verlet: zero). Each new particle emits
an `ADD` event.

### 5.7 Frames, events and keyframes

Frame kind 1. Channels: `position` f32 `[N, 3]` (frame unit), `velocity` f32 `[N, 3]`
(`frame_unit/s`, inertial only), `species` u16, `state` u8, `id` u32, `attached` u8 (1 on a
track). Metadata: `dt` (s), `stride`, `keyframe_interval` (s), `frame_unit_m`, `box` (1
periodic, 2 sphere, 3 slab), `box_x`/`box_y`/`box_z` (frame unit; sphere: radius in
`box_x`), `inertial`, `temperature` (K), and per species `species.<name>` (code),
`radius.<name>` (frame unit), `state.<species>.<state>` (code).

**Keyframes.** With `stride = s > 1` the published state is the one at the last step that is
a multiple of `s`, refreshed by every placement, removal or input change in between (so a
`place` is never hidden behind an older keyframe); the frame's `step`/`t` are that
keyframe's. Species, state and input names always resolve against the live description.

**Authoritative held reads.** `particles.read(channel)` queries only that live native
channel when the runner is idle or paused, independently of `stride`. After a realised
reaction between visual keyframes, held `id`, `species`, and `position` therefore describe
the same current particle population as `observe()`; consumed parent ancestry cannot be
used for molecular/atomic selection (a split may preserve an id but changes its species).
It neither steps the engine nor copies/refreshes a
full visual state. While running or group-driven, `read` retains the published-keyframe
contract. `snapshot` always retains the visual keyframe/stride contract, including while
held. Pause/hold the owning epoch before issuing several ancestry/pose channel queries.
Events still stream with their
own timestamps (they may be later than the keyframe; clients fire them when playback crosses
`t`).

Particle event kinds (event `pos` in the frame unit):

| Kind | Name | `a` | `b` | payload |
|---|---|---|---|---|
| 256 | `ADD` | id | species | — |
| 257 | `REMOVE` | id | species | — |
| 258 | `FUSE` | surviving id (now the product) | consumed id | `[product species, reaction index]` |
| 259 | `SPLIT` | parent id (now the first product) | new id | `[its species, reaction index]` (one event per extra product) |
| 260 | `CONVERT` | id | new species | `[old species, reaction index]` |
| 261 | `TRANSITION` | id | species | `[from state, to state]` |
| 262 | `SUPPLY` | id | species | `[from state, to state]` |
| 263 | `ATTACH` | id | track index | `[arc position (frame unit), direction ±1]` |
| 264 | `DETACH` | id | track index | `[arc position (frame unit), reason: 0 off-rate, 1 track end]` |

### 5.8 Observables

`particles`, `species`, `dt`, `volume` (m³), `stride`, `threads`, `place_failures`,
`remove_missing`; per species `count.<s>`, `msd.<s>` (mean squared displacement since each
particle's insertion or last species change, m²; unwrapped across periodic boundaries),
`count.<s>.<state>`, `attached.<s>` (with tracks); `kinetic_energy`, `potential_energy`
(shifted pair + external + wall energies), `total_energy` (J); inertial: `temperature`
(`2 KE / (3 N k_B)`), `momentum.x/y/z`, `momentum`; Verlet: `residual.energy` (total energy
minus its value at the first step after the last configuration or particle change);
`reactions.<name>`, `transitions.<species>.<from>-><to>`, `supply.<s>.<state>`,
`reaction_rejections.<name>` (rejected one-shot product proposals), `supply_unmet.<s>.<state>`, `tracks.<k>.attaches`/`.detaches`, `conserved.<name>` (`Σ w ·
count`), `residual.<name>` (its change minus the weighted net `place`/`add`/`remove` flux
since `conserve` — zero when the reactions conserve it), `input.<name>`.

### 5.9 Schedule, threading and determinism

Per step: forces (pair forces over a cell list rebuilt every step — cell edge `max(largest
cutoff or fuse radius, (V/N)^{1/3})`; each particle sums its own pair forces in cell order,
no Newton-3 sharing; then externals and walls), the integrator, then sequentially in
particle order: motors, reactions, Markov transitions, supply. Force and integration sweeps
run on the persistent lock-step pool (§3 Threading) over fixed contiguous particle ranges
(below 512 particles on the calling thread). Every random number comes from a SplitMix64
stream keyed by `(seed, particle id — or the id pair for fusion candidates —, step,
purpose)`, where a per-reaction or per-track-system purpose carries its index in the high
bits (`purpose << 32 | index`), so no two purposes share a stream; no draw depends on the thread count, partition or particle order; reductions
(observables, energies) are sequential. Trajectories are **bit-identical for every thread
count** and for a background run paused at step *k* vs `step(k)` (tested). The interaction
range must not exceed half a periodic box length.

## 6. Binary frame format (version 1)

Everything is little-endian. A frame is a multiple of 8 bytes; channel payloads and the
event table start on 8-byte boundaries so a client can map them with typed-array views.

### 6.1 Header (64 bytes)

| Offset | Type | Field |
|---|---|---|
| 0 | u32 | magic `0x46504553` (`"SEPF"`) |
| 4 | u16 | version = 1 |
| 6 | u8 | engine kind: 1 particles, 2 network, 3 field |
| 7 | u8 | flags (0) |
| 8 | u64 | schema hash |
| 16 | u32 | frame id (per handle, increments per `snapshot`) |
| 20 | u32 | total frame length in bytes |
| 24 | u64 | step |
| 32 | f64 | simulated time, s |
| 40 | f64 | `dt_keyframe`: simulated s since this handle's previous snapshot (0 for the first) |
| 48 | u32 | entity count (cells; export voxels for fields) |
| 52 | u16 | channel count C |
| 54 | u16 | metadata count M |
| 56 | u32 | event count E |
| 60 | u32 | byte offset of the event table |

### 6.2 Tables and payloads

Immediately after the header: **M metadata entries** `name_len u8 · name (UTF-8) · value
f64`, then **C channel descriptors** `name_len u8 · name · unit_len u8 · unit · dtype u8 ·
rank u8 · shape u32×rank · offset u32 · byte_length u32`, then zero padding to 8 bytes,
then each channel payload at its `offset` (padded to 8), then the event table.

dtype codes: 1 u8, 2 u16, 3 u32, 4 f32, 5 f64. Shapes: `[N]` per-entity scalars,
`[N, 3]` vectors, `[nx, ny, nz]` fields (x-major, `(i·ny + j)·nz + k`).

Events (40 bytes each): `t f64 (s) · kind u16 · reserved u16 · a u32 · b u32 · pos f32×3 ·
payload f32×2`. Kind 1 = `COMMAND` (a = command sequence number, b = 1 when the command
failed where it landed, §1.6); engine-specific kinds
start at 256 (particles: §5.7). Events are those recorded since the handle's previous snapshot (at most
65 536 kept; older ones are dropped and counted in `observe()["dropped_events"]`).

Metadata written today — particles: §5.7; network: `dt` (s), `time_unit_seconds`, `states`; field:
`origin_x`, `origin_y`, `origin_z` (m), `spacing` (export spacing = voxel edge × stride,
m), `voxel_spacing` (m), `stride`, `dt` (s).

**Schema hash:** the first 8 bytes, read little-endian, of SHA-256 over the engine-kind
byte, then for each metadata entry `"m" · name · 0x00`, then for each channel `"c" · name ·
0x00 · unit · 0x00 · dtype · rank`. Shapes and values are excluded, so the hash identifies
the layout a client can cache decoders for.

### 6.3 Multi-frame container

`physics.bundle([f1, f2, …])` → a 16-byte header `magic u32 0x4D504553 ("SEPM") ·
version u16 = 1 · reserved u16 · frame count u32 · total length u32`, followed by the
frames back to back, each padded to 8 bytes. A reader walks frames by each frame's
`total_len` rounded up to 8. One HTTP response can carry the frames of several engines
for one coupled instant.

### 6.4 Reference decoder

`crates/sema-physics/src/frame.rs` (`decode`, `decode_bundle`) is the reference decoder;
`tests/frames_fields.rs` round-trips every dtype, rank, metadata and events, checks
alignment, schema-hash stability and corruption detection. `physics.decode(bytes)`
exposes it to Sema as a list of dicts `{kind, frame_id, step, t, dt_keyframe, count,
schema_hash (hex str), meta: {name: float}, channels: {name: {unit, dtype, shape, values:
Tensor}}, events: [{t, kind, a, b, pos, payload}]}`.

## 7. Serving frames over HTTP

A frame is a Sema `bytes` value (§3.1). `http.serve` handlers may return a dict whose
`body` is `bytes` (sent verbatim; `content_type` defaults to `application/octet-stream`)
or a bare `bytes` value (200, octet-stream); `std.web` has `raw(status, content_type,
data: bytes)`. No base64 round trip. `bytes` is a full sequence (index, slice, iterate, `+`,
`==`, `fs.read_bytes`/`write_bytes`; LANGUAGE.md §3.1 "Bytes", D163).

```sema
from std.web import router, get, serve, raw

def frames(req: dict) -> any !{}:
    return raw(200, "application/x-sema-frames", physics.bundle([net.snapshot(["v", "c"]), field.snapshot(stride=2)]))
```

## 8. Validation and performance (2026-10-10, Apple M3 Max)

IOM2 + CWS08 (science-spec §4.2–4.4) is written as Sema equations in
`crates/sema-physics/tests/fixtures/iom2.sema` (20 states; ms/mV/pS/µM) and run by the
network engine (`tests/iom2.rs`, `tests/islet.rs`):

| Observable (11.1 mM, Heun, dt 0.25 ms) | Measured | Spec §4.6 | Band (±10 %) |
|---|---|---|---|
| slow Ca²⁺ period (median of 3, 600–2400 s) | 387.4 s | 384–390 s | pass |
| spike interval in active phase (mean) | 257 ms (median 219 ms) | 256 ms | pass |
| spike peak | −20.9 mV | −21 mV | pass |
| Ca²⁺ range | 0.060–0.198 µM | 0.060–0.198 µM | pass |

The spec's "256 ms median (≈ 4 Hz)" matches the **mean** in-burst interval; the median of
the same intervals is 219 ms (the in-burst rate slows from ~8 Hz to ~2.5 Hz across an
active phase).

Islet (science-spec §3.1–3.2): 1200 cells, Poisson-disc centres (minimum distance 9 µm)
in a 75 µm sphere, radii U(6.5, 9) µm, contact if `d < 1.05 (R_i + R_j)` → 5741 contacts,
mean degree 9.6; J_GK·ξ with ξ ~ N(1, 0.3) clipped [0.2, 2.5]; g ~ N(30, 20) pS truncated
at 0; C_m 5.3 pF; seed 2026.

- Synchrony (short test, 150 cells, active phase, V jittered ±10 mV): mean |ΔV| across
  contacts 11.0 mV uncoupled → 1.2 mV coupled; weak coupling synchronises the burst
  plateau rather than individual spikes (two identical cells at 30 pS spike in
  anti-phase; at 300 pS in phase — Sherman–Rinzel behaviour).
- Wave (long test, `--ignored`): the second collective burst recruits 100 % of cells;
  Benninger speed (earliest/latest 10 % centroid distance ÷ onset difference) =
  **235 µm/s** at g = 30 ± 20 pS — above the spec's 40–150 µm/s target. The spec's 78 µm/s
  came from a 6-neighbour cubic lattice with the JTB_18a electrical module; this contact
  graph has 9.6 neighbours on average. Fitting g to 69 µm/s on this geometry
  (science-spec §3.2 "fit g_ij by simulation") is calibration work for the showcase.
- Performance (1200 cells × 20 states, Heun 0.25 ms, kernel + output kernel per stage):
  **4.5× real time** with 8 pool workers (46 ns per cell-step wall), 2.8× with 4, 1.2× on
  one core (174 ns per cell-step). Spec target ≥ 2×.

Fields (`tests/frames_fields.rs`): closed 24³ box, lumpy initial profile, 2000 steps —
relative mass change 2.8×10⁻¹⁵ (contract 10⁻¹²); point mass in a 61³ box after 100 steps:
variance per axis = 2Dt to 6.9×10⁻⁹ relative; the stability limit, sources, Dirichlet
exchange ledger (residual < 10⁻¹² of the source amount), sampling, slices and frames are
covered.

Particles (`crates/sema-physics/tests/particles.rs`; statistics from one seeded run each):

| Check | Setup | Result | Band |
|---|---|---|---|
| WCA/LJ force = −dU/dr | symbolic derivative vs central differences and the closed form, 40 radii; engine pair force, equal and opposite, zero past contact | ≤ 1e-6 (FD), ≤ 1e-12 (closed form) | pass |
| free diffusion | 6000 tracers, D = 1e-10 m²/s, 400 × 1 ns | MSD/6Dt − 1 = +1.6 % (σ ≈ 1.05 %) | ±4 % |
| Langevin BAOAB equipartition | 500 WCA beads, ρσ³ = 0.5, γ = 1/τ, dt = 0.005 τ | ⟨T_kin⟩/T = 0.989 | ±3 % |
| Verlet NVE | 500 LJ atoms (cutoff 2.5σ, shifted), dt = 0.002 τ, 2000 steps | max \|E − E₀\|/N = 1.5×10⁻⁴ ε; momentum drift < 1e-9 | 2×10⁻³ ε |
| `doi_rate` | Eq. 31 inverted and re-evaluated, k/k_max = 1e-6 … 0.999 | relative error < 1e-9 | pass |
| Doi bimolecular rate | 10⁴ A + 10⁴ B, ρ = 2 nm, k = 0.3 k_Smol, λdt = 0.05, periodic 300 nm | measured k / k_on − 1 = +0.8 % (2637 events) | ±8 % |
| reversible dimerisation | A + B ⇌ C, uniform fission placement, K_d·V = 300 | ⟨n_C⟩ = 294.5 vs 297.5 (−1.0 %) | ±6 % |
| Markov decay | 20 000 particles, k = 50·c(input) = 100/s, 10 ms | 0.3649 vs e⁻¹ = 0.3679 (σ = 0.0034); membrane guard holds | 4σ |
| motor transport | straight + bent polyline, D = 0, 1 µm/s | displacement = v·t to 1e-12 m; turns at the corner; stops at the plus end | exact |
| determinism | WCA + reactions + Markov + tracks, 2100 particles | bit-identical for 1, 3, 8 partitions and background `run`→`pause` at step k vs `step(k)` | exact |
| frames | round trip with FUSE/TRANSITION/ADD events; stride-5 keyframe; inertial velocities | pass | — |

Performance (release, `-- --ignored --test-threads=1`, 8 pool workers): WCA Brownian dynamics
at φ = 0.2, R = 2.5 nm (science-spec §5.4/§12.3) — **907 steps/s at N = 2×10⁴ (55 ns per
particle-step) and 503–562 steps/s at N = 3×10⁴ (59–66 ns)**; spec target ≥ 300 steps/s at
3×10⁴ (numba prototype: 478 steps/s at 2×10⁴). One worker: 133 / 89 steps/s. Granules
(science-spec §4.7): 10⁴ WCA granules (three mobility species), 100 tracks, a 3-state Markov
chain with an input-driven rate, dt = 10 ms — **1527 steps/s (15× real time)**; spec budget
100 steps/s.

## 9. Not yet implemented

- Particles: the iPRD-DB Metropolis correction for interacting reaction products (§5.3);
  per-state Markov sub-stepping (science-spec §4.7 steps the ~50 near-membrane granules at
  0.25 ms — here every particle uses the engine `dt`; run a separate engine or a smaller
  `dt`); rotational degrees of freedom/orientations; per-particle (rather than per-species)
  diffusion coefficients (use one species per mobility class); Verlet-list skins (the cell
  list is rebuilt every step); configuration changes while running.
- Field↔network coupling is done in Sema (read snapshot → compute → `set_input` /
  `set_source`) at the coupling rate; there is no in-engine cross-engine coupling.
- Frames are pulled per request; there is no WebSocket push transport.
