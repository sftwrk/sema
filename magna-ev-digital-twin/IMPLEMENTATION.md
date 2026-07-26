# CircuitFrame EV Digital Twin — Implementation Plan

**Status:** executable open-profile vertical with attributed exterior, source-gated FreeCAD/OCCT mechanical assembly, a solved panel-method aerodynamic field, a pin-level printed-circuit design with DC nodal analysis, and an assembly-derived mass/joint/thermal model; final production and engineering evidence gates remain open.  
**Inputs:** `REQUIREMENTS.md`, `RESEARCH.md`, `SPECIFICATION.md`, `ARCHITECTURE.md`, `UX-DESIGN.md`, and `references/IMAGE-MANIFEST.md`.

## Implementation checkpoint — 2026-07-24 — solver cutover

The three placeholder subsystems were replaced with real solves. Nothing in this
checkpoint is a governing CFD, FEA, EMC, or transient circuit simulation, and no
claim of OEM, homologation, or wind-tunnel correlation is made.

**Aerodynamics — `src/aero.sema` (new).** A 240-panel closed body is lofted from
21 cosine-clustered superelliptic stations and solved as a 3D constant-strength
source-panel (Hess–Smith) problem with an image ground plane, exploiting mirror
symmetry to two 120×120 dense systems inside `equation` blocks. Because the
Neumann problem is linear in the freestream direction, two unit modes (`+x`,
`+y`) span every wind speed and yaw exactly, so the basis is built once (538 ms)
and each evaluation is O(panels) with no matrix work (15 ms). Potential flow
alone gives zero drag, so the closure is explicit and labelled: three Stratford
(1959) separation walks, a Kirchhoff constant-pressure wake at a base-pressure
coefficient of −(0.20 + 0.80·|sin β|), a turbulent flat-plate skin-friction term,
and a calibrated wheel/underbody increment. `C_d(0°) = 0.230` by calibration;
`C_d(20°) = 0.286`, `C_d(45°) = 0.334`, `C_y(20°) = 0.320`. The discrete
d'Alembert violation is exported as its own diagnostic rather than folded into
`C_d`. Panel source strengths are published so the browser advects smoke through
the same solved singularity field that produced the reported forces.

**Printed circuits — `src/pcb.sema` (new).** Four reconstructed boards
(BMS slave, front zone controller, HV junction, and the structural sill
conductor panel) carry 64 components, 260 pins, 84 pin-level nets, 176 routed
traces with polylines and 230 vias over declared layer stackups. Each board is
solved by DC modified nodal analysis (`solve(G, i)`), sized against IPC-2221
(`A = (I / (k·ΔT^0.44))^(1/0.725)`), and gated against IEC 60664-1 creepage at
800 V. Totals: 69.8 W copper loss, 239 mV peak conductor drop, KCL residual
≤ 2.3e-12 A, and one deliberately marginal trace (`fzc-out1-s1`, 2.35 mm drawn
against 2.443 mm required at 3.1 A) so the check visibly has teeth. Netlists are
generated from the data in KiCad flat form.

**Assembly — `src/assembly.sema` (new).** 196 ports, 94 mates, 119 joints, 38
placements, 7 load paths and an 8-node coolant network. Mass, centre of gravity
and the inertia tensor are summed from the part placements with the
parallel-axis theorem (2108.2 kg, CG 0.527 m, `I_zz` 3346 kg·m², front mass
fraction 0.497, closure residual exactly 0), and `physics.sema` now consumes
those instead of the five literals it used to carry. Corner mobility is checked
by Grübler/Kutzbach, port termination is computed rather than asserted, and
static load-path equilibrium closes to 1.8e-12 N.

**Dynamics — `src/physics.sema` (rewritten).** `ControlInput` now carries
`wind_mps` and `wind_yaw_deg`; the old `crosswind_mps` and the
`speed / |V_apparent|` factor that made a parked car report exactly zero drag
are gone, which is what made a wind tunnel impossible before. Aerodynamic loads
come from the panel solve in body axes; the four independent thermal nodes were
replaced by the coupled coolant network; the yaw rate is now bounded by tire
grip rather than a flat ±3 rad/s. Two reduced-order surrogates are least-squares
fitted to the panel solve at startup and scored against it every step; the calm
surrogate carries 50.4 % held-out drag error outside its 8° window against the
candidate's 0.78 %, which is what now drives the model-adaptation lifecycle.

**Service and viewer.** `GET /api/sema/aero/basis`, `POST /api/sema/tunnel`,
`GET /api/sema/pcb` and `GET /api/sema/assembly` were added; every expensive
solve is cached at start-up. The viewer gained a full-bleed wind-tunnel mode
with a turntable yaw dial, a 0–60 m/s wind slider, smoke streaklines and sprite
puffs advected through the solved field, a fixed-scale surface-`C_p` overlay, and
a data panel whose every row carries the backend's own `solved` / `correlated` /
`exact` / `numerical` provenance tag. Measured: 240 panels, 8760 advected
particles, 104–123 fps across all eight modes, 28.6 ms median `/step` latency
against the 50 ms 20 Hz budget in a debug build.

**Evidence.** `sema check` clean, `sema run` clean, `SEMA_STRICT=1 sema assure
--grade silver` 56/56, viewer `tsc --noEmit` clean, 11/11 flow-field unit tests
including one asserting that released smoke is deflected around the body and
never passes through it.

## Implementation checkpoint — 2026-07-22

The runnable implementation lives in `sema/examples/magna-ev-digital-twin/`.
It includes a pure Sema automotive domain and explicitly incomplete
major-assembly ledger, bounded natural-to-formal circuit authoring, fixed 20 Hz
coupled longitudinal/lateral/yaw and tire/load-transfer dynamics,
equivalent-circuit battery and lumped component thermal states, a validity-
bounded adaptive aerodynamic lifecycle with computed reduced analytic holdout,
conductor candidate logic, configuration-specific E/E/process deltas, scripted
robot/process replay, and a native Sema HTTP service. The presentation path
loads deterministic hero/medium/compact GLB LODs derived from the attributed
CC BY 4.0 Model Y community mesh. Front and rear badge regions are removed and
replaced with neutral surfaces; final legal review remains open. A separately
source-gated FreeCAD 1.1.1/Open CASCADE reconstruction contributes 737 named
features across structure, battery, driveline, running gear, steering, thermal,
power electronics, physically represented electrical routing, interior, and
assembly robot systems. Its checked-in FCStd and STEP masters generate three
verified browser LODs. The browser parses only same-origin GLB bytes whose
SHA-256 matches both the mechanical manifest and the live Sema descriptor;
failure remains visible and no procedural fallback is substituted. Conventional
and CircuitFrame conductors are configuration-exclusive CAD geometry with named
endpoints and connectors; routing, dimensions, materials, packaging, shielding,
bend radius, fastening, and mechanism geometry remain declared engineering
assumptions rather than OEM manufacturing authority.
Generation boolean-cuts four source-aligned wheelhouses from the structural
floor, constrains the battery tray/modules and longitudinal sills between axle
clearance planes, and uses the attributed tires' full measured radial and
axial bounds. It fails when any protected structure, battery, electrical,
power-electronics, thermal, or interior solid—or any routed cable, coolant
line, CircuitFrame conductor, terminal, mounted controller, or declared
occupant volume—intersects a wheel envelope. The visible stage ground is
derived from attributed tire bounds and omitted from internal cutaway modes.
The BMS, rear zone controller, and onboard charger occupy separate rear
service volumes in the generated assembly.
These are deterministic reconstruction consistency checks, not certified
vehicle packaging validation.

The live engineering views expose axle reactions, friction utilization,
apparent-wind pressure/drag/lift/side force, Sema-owned Reynolds number,
shedding frequency, turbulence intensity, wake velocity deficit, and
recirculation length, battery terminal voltage/current/loss, regenerative
power, and battery/motor/inverter/tire temperatures. The browser fits flow to
81 longitudinal stations extracted from the attributed body, applies
profile-normal deflection ahead of and around the envelope, starts wake
shedding aft of it, and reports residual body penetrations.
SoC boundaries deny empty-pack
traction and full-pack regeneration, malformed controls fail typed, stale
steps cannot cross reset/profile generations, and the live frame survives
status hydration and evidence export. A 15-case qualification matrix separates
four executable reduced checks from external structural, crash, REESS, EMC,
durability, manufacturing, and governance work. Required ports are explicitly
not inventoried, robot feasibility remains unknown, and no governing CFD,
structural FEA, crash, or 3D thermal result is claimed.

The pinned ENNOID-BMS comparator is indexed separately from the canonical
vehicle. An explicit disjoint checkout produced a verified six-sheet inventory:
321 symbol records / 319 unique references, 15 IC references, 742 wire
segments, 153 junctions, and 52 named labels. Cortex retains only metadata and
digests while artifact-level redistribution review is open. The locally
generated inventory does not infer pin-to-net validity and is neither rendered
into the vehicle nor included as canonical BOM/GLB design content.

Verified commands:

```text
cd sema
cargo run -q -p sema-cli -- check examples/magna-ev-digital-twin
cargo run -q -p sema-cli -- assure examples/magna-ev-digital-twin --grade silver
cargo run -q -p sema-cli -- run examples/magna-ev-digital-twin -- --live

cd examples/magna-ev-digital-twin/viewer
npm run assets:build
npm run assets:references -- --source-root /absolute/path/to/ENNOID-BMS
npm run assets:cad:check
npm run assets:cad
npm run build
npm run dev
```

`npm run assets:build` requires the locally acquired, ignored source binary at
`assets/sources/printables-model-1111101/tesla-model-y.stl`; the builder pins
the approved source-manifest digest and identity, confines the declared path,
verifies source size/triangle count/SHA-256, measures and reconciles every STL
bound, and emits a byte-reproducible manifest. Normal viewer execution consumes
the generated public GLBs and manifest and does not require the 80 MB source
STL; the browser rejects a loaded GLB whose bytes do not match the live
Sema-owned descriptor.

`npm run assets:cad:check` verifies the optional FreeCAD console and Assimp
authoring toolchain. `npm run assets:cad` rebuilds the named FCStd and STEP
engineering masters plus hero/medium/compact GLBs and their manifest. Normal
viewer builds consume the checked-in artifacts and do not require FreeCAD.
The reconstruction supports visual system architecture, picking, sectioning,
assembly sequencing, kinematic animation, and exchange demonstration; it is
not certified design geometry, PMI, tooling, crash, fatigue, thermal, NVH, or
homologation authority.

`npm run assets:references -- --source-root /absolute/path/to/ENNOID-BMS`
deterministically builds an ignored local
`assets/sources/ennoid-bms-daf72c9/electrical-inventory.json` only from an
explicit, disjoint checkout at the pinned commit. The builder rejects an
in-repository root and every path, size, or SHA-256 mismatch. Cortex retains
only source metadata/digests because artifact-level redistribution review is
open. The resulting inventory remains a research comparator, not an 800 V
CircuitFrame design.

The implemented profile is intentionally not the final
`engineering_demo_complete` claim. Original OEM manufacturing CAD, revision-
controlled JT/product data, OpenUSD composition, governing CFD execution and
held-out ROM evidence, structural/crash and homologation evidence, full robot
feasibility, supplier internals, receiving-tool reconciliation, and Magna pilot
approval remain blocked or unvalidated. The browser labels those limits and
permits only attributed presentation, reduced simulation, evidence-manifest
export, and an evidence-labelled reconstruction GLB; it does not promote those
artifacts as engineering authority.


## Evidence-aware reconstruction cutover — 2026-07-22

The owner rejected a generic procedural vehicle and then explicitly approved a
production-EV reconstruction from online STL/mesh, circuits, blueprints, public
service sources, and engineered gap completion. This latest clarification
supersedes the earlier licensed-donor-only block.

The target research profile is Model Y SOP3, Berlin, non-structural pack
(2022-01-06 through 2024-05-06). The selected exterior input is Spark Models'
CC BY 4.0 Printables remix of SueRoger's Model Y mesh: 80,393,184 bytes and
1,607,862 triangles, SHA-256
`aaf8a0da316b913b4559bcaa84f5a8cb9ae3e306b1297ee5d6e53b0c9ce0561b`.
It is a community reference and is not certified to that production revision.
Tesla's public SOP3 Electrical Reference and 2020–2024 collision/service/parts
material provide topology, component, structural, dimensional, and operation
evidence. Missing internals may be reconstructed, but every result must retain
source basis, method, uncertainty, and `derived` or `engineered_assumption`
fidelity. The demo must not claim Tesla endorsement, OEM CAD equivalence,
homologation, production validation, or exactness for unseen details.

## 1. Working contract

A type, CAD render, scripted animation, backend import, agent response, or successful build does not complete a phase. Completion requires the positive and negative evidence declared here on a pinned configuration, tool, platform, and tolerance profile.

The target remains the full user request: a premium reconstructed Model Y–class EV whose declared parts, interfaces, wiring/circuits, dynamics, fields, manufacturing operations, 3D representations, and exports form one causal digital twin. The plan reaches that target through evidence-gated verticals; it does not relabel an exterior shell or subsystem mock-up as the final reconstruction.

### 1.1 Phase states

- `not_started` — no real artifact;
- `implemented_unvalidated` — real code/data exists, but required evidence is absent or insufficient;
- `validated` — all phase gates pass for the declared profile;
- `blocked` — a required asset, engine, license, reference, hardware profile, or reviewer is unavailable.

Only `validated` completes a phase. A blocked phase remains visible. Later independent work may continue, but no claim may depend on a placeholder, fake solver, guessed CAD semantics, or silent fallback.

### 1.2 Mandatory implementation discipline

- Sema owns domain meaning, invariants, orchestration, policies, evidence, and causal observations.
- Mature engines own bounded kernels; adapters are smaller than the engine API.
- No new Sema keyword is proposed at project start.
- No per-step JSON on a numerical hot path.
- No viewer-side canonical computation.
- No agent direct-write path to committed state.
- Every exported or rendered item links to canonical identity and source digest.
- Every loop/job/cache/output has a hard bound.
- Every positive gate has at least one plausible negative case.

## 2. Readiness and dependencies

### 2.1 Reusable repository capability

| Need | Existing pattern to reuse |
| --- | --- |
| Sema package and Silver assurance | `sema/examples/biological-computer/sema.toml` and modular `.sema` packages |
| Typed domain/invariant model | structs, enums, contracts, effects, `std.quantities`, `std.epistemic` |
| Governed long work | Sema circuits, journals, replay/debug, bounded foreign calls |
| Evidence-gated native profiles | biological backend/profile/result pattern |
| Causal live frames | biological `api.sema`, `live.sema`, observation and viewer pattern |
| Browser 3D | pinned Three.js/Vite pattern and measured scene preparation |
| Native/web engineering timeline | Rerun projection discipline |

Reuse is conceptual and selective. The automotive project must not import molecular schemas or duplicate the biological example's current oversized entrypoint/viewer files.

### 2.2 New capability required

- automotive quantities, frames, product structure, materials, interfaces, and completeness ledger;
- authoritative geometry and representation-derivation contracts;
- canonical E/E topology, structural-electronics layer stack, route geometry, signals, and fault model;
- manufacturing operation/resource/robot/tool/fixture graph;
- FMI/SSP model and co-simulation contracts;
- CAD, scene, dynamics, battery, circuit, aero, and robot adapters;
- multi-representation identity preservation and export reconciliation;
- progressive whole-vehicle scene/field streaming;
- automotive safety, license, confidentiality, and claim policies;
- CC BY exterior geometry, source/assumption ledger, and rights/attribution manifest;
- independent reference data for each promoted simulation claim.

### 2.3 Tool qualification before dependency adoption

For each engine/library/tool, record exact version, license, supported host, API/CLI boundary, expected artifacts, deterministic/statistical behavior, resource needs, security surface, direct oracle, typed failures, and export limitations. “Open source,” “industry standard,” “installed,” or “supports GPU” is not qualification.

The initial candidates are Open CASCADE, OpenUSD, glTF/Three.js, Project Chrono, PyBaMM, a SPICE-compatible solver, OpenFOAM, Isaac Sim, FMI 3.0, SSP 2.0, and VSS. Enterprise candidates remain adapter contracts until licenses and approved APIs are confirmed.

## 3. Phase plan

## Phase 0 — Owner decisions, rights, and baseline lock

### Deliverables

- approve the working title and branding boundary;
- select the original vehicle-asset route and secure rights for geometry, materials, fonts, and references;
- define `engineering_demo_complete` granularity and permitted opaque supplier components;
- select first CAD/B-rep authority and open/enterprise tool profiles;
- select target presentation hardware, browser, OS, and deployment profile;
- freeze the first vehicle dimensions/configuration intent without presenting illustrative values as engineering facts;
- select the first structural-electronics region and conventional/zonal comparison;
- select direct oracles and evidence sources for circuit, dynamics, battery, aero, and robot checks;
- designate vehicle, E/E, manufacturing, safety/homologation, security, and design reviewers;
- treat the current image manifest as the owner-approved planning/design reference and preserve original binaries with checksums if later supplied.

### Exit gate

Every item in `SPECIFICATION.md` §20 has an owner decision, named decision owner, or explicit deferred status with blocked dependent phases. No production geometry, commercial tool, or confidential data enters the project without a rights/data classification.

## Phase 1 — Pure Sema automotive domain and evidence core

### Deliverables

Implement bounded modules for:

- identities, revisions, frames, clocks, quantities, and digests;
- part definitions/instances, product/manufacturing/service breakdowns, materials, and mass roll-up;
- physical interfaces and typed ports;
- electrical components, nets, signals, conductor segments, panel layer stacks, zones, and topology alternatives;
- model instances, state variables, coupling ports, ownership ledger, and study intents;
- assembly operations, resources, robots, tools, fixtures, inspection, and automation classes;
- artifact graph, derivation edges, evidence records, result classes, completeness ledger, and claim policy;
- candidate propose/validate/commit lifecycle;
- canonical observation and export-manifest schemas.

### Constraints

- no native engine calls;
- no new language syntax;
- no generated vehicle data hardcoded as source types;
- explicit maximum counts for parts, interfaces, nets, segments, operations, studies, artifacts, and evidence;
- canonical ids never equal array indexes or tool paths.

### Exit gate

`sema check` is warning-free. Strict execution and Silver assurance demonstrate:

- unique canonical identity and valid parent graphs;
- no product/manufacturing/service orphan;
- compatible port/net topology and no accidental conductive overlap;
- one active owner per physical term/state variable;
- mass/material roll-up and unit/frame/clock safety;
- blocked invalid configuration transitions;
- explicit unknown/excluded state propagation;
- immutable artifact derivation and stale-evidence detection;
- rejected candidate leaves committed revision unchanged.

Negative fixtures include duplicate ids, assembly cycle, dangling required port, illegal voltage-domain connection, ambiguous unit/frame, double-owned force/loss, unbounded collection, tampered digest, and stale evidence attachment.

## Phase 2 — Reconstructed vehicle geometry and representation pipeline

### Deliverables

- the selected CC BY Model Y exterior, normalized and attributed for presentation and project use;
- derived reconstruction geometry for the declared mechanical, interior, E/E, and manufacturing scope, with explicit non-CAD authority;
- canonical whole-vehicle assembly skeleton covering every subsystem in `CF-003`;
- initial part definitions/instances, materials, mass-property sources, interfaces, and rights metadata;
- CAD validation adapter for units, hierarchy, solids/shell intent, identities, transforms, materials, mass properties, interference, and clearance;
- OpenUSD engineering scene composition;
- purpose-built glTF/GLB exterior, cutaway, subsystem, and detailed LODs;
- identity-preserving scene manifest and progressive asset layers;
- deterministic section/explode metadata;
- geometry export round-trip probe for the selected CAD/STEP profile.

### Exit gate

- design review accepts silhouette, stance, surface reflection behavior, lamps, glazing, shut lines, wheels, interior visibility, and originality;
- every rendered canonical node resolves to a part instance and source geometry digest;
- source and converted assembly counts/transforms/bounds/materials reconcile within frozen tolerances;
- invalid solids, scale/handedness errors, duplicate nodes, lost ids, mass drift, forbidden interference, corrupt glTF/USD, oversized assets, and unlicensed sources fail typed;
- the browser loads the exterior progressively and can section/isolate/explode without changing canonical transforms;
- round-trip report names preserved and lost AP242/native fields; no unsupported PMI claim remains.

This phase may reach `visual_concept` and establish the system skeleton. It does not claim `engineering_demo_complete`.

## Phase 3 — CircuitFrame electrical and assembly vertical

The first executable product hypothesis is one selected panel/zone connected from a source/protection boundary through conductor layers to a zone controller and representative loads. It includes the conventional/zonal baseline and one robot-created/assembled alternative.

The first UI/architecture refinement, `circuitframe_ui_vertical_v1` in `UX-DESIGN.md` §14, begins here. It carries the real panel/zone path through Form, Structure, Circuit, Motion, Flow, Build, Sema, and Evidence using source-proven Phase 3 state plus pinned drive/flow replay artifacts; unavailable later-domain evidence fails visibly. Phases 4–5 fill the same interfaces with qualified live and governing results before the UI expands to whole-vehicle breadth.

### Deliverables

- approved panel geometry, substrate/material stack, conductors, dielectric/coating, terminals, test points, local controller/PCB, loads, and service split;
- full canonical net/pin/port mapping and 3D route/layer geometry;
- compiled circuit model with normal, load-step, open, short/overcurrent, isolation-loss, and overtemperature cases;
- direct solver invocation and Sema-mediated adapter on identical inputs;
- electrical/thermal result mapping to nets, components, and conductor geometry;
- bounded process graph for conductor formation/placement, insulation/cure, component placement, termination/joining, continuity/isolation test, sealing, and service removal;
- one robot/cell/tool/fixture model and validated operation trajectory where the selected simulator supports it;
- comparable conventional, zonal, and CircuitFrame metrics.
- complete vertical UI shell and mode routing over the same selected identities, with later-domain capability/unavailable states explicit;
- V1 scene, observation, inspection, field, equation, adaptive-transition, assembly, candidate, evidence, and capability interfaces from `UX-DESIGN.md` §12.

### Exit gate

- exact topology/component/parameter/input identity between direct and Sema-mediated runs;
- direct parity for voltage/current/loss/protection state within frozen same-profile tolerances;
- all required ports terminate; no traction-current use of body/chassis occurs without an approved explicit interface;
- current density, voltage drop, temperature, isolation, strain/keep-out, service, and process constraints either pass or block the candidate visibly;
- robot claim passes matching reach/collision/tool/fixture/trajectory checks; otherwise automation class remains `unknown` or `manual`;
- the viewer traces canonical current/signal state and section-ribbon layers from the same frame;
- negative cases leave committed panel and vehicle revision unchanged.
- the eight-mode vertical journey, stale/corrupt/OOD behavior, viewer isolation, accessibility, and measured browser profile pass `UX-DESIGN.md` §14.5 before the interfaces freeze.

No whole-vehicle zero-harness or zero-human claim is available from this phase.

## Phase 4 — Live drive co-simulation vertical

### Deliverables

- pinned Project Chrono/Chrono::Vehicle or selected dynamics model;
- pinned battery model/study and admitted reduced runtime representation;
- bounded inverter/motor and auxiliary electrical models;
- selected aero coefficient model for the initial state, explicitly not a field claim;
- FMI 3.0 component exports where supported and one SSP 2.0 composition;
- Sema ownership/coupling manifest and bounded multirate scheduler;
- acceleration, braking, constant-speed energy, steering, limit, and one electrical-fault scenario;
- causal observation stream, checkpoint/replay, direct-engine comparison, and resource measurements;
- live control path to the web viewer.

### Exit gate

- direct and Sema-mediated engine profiles agree under frozen same-profile tolerances;
- positions/velocities, torque, battery power/energy, electrical demand, heat/loss, and aero load reconcile within declared residuals;
- exact step/macro-tick/time accounting and deterministic or explicitly statistical replay class;
- control input changes subsequent canonical state; disabling the viewer leaves solver output equivalent;
- incompatible FMU, unit/clock mismatch, double-owned term, stale port, non-finite state, missed deadline, device/backend loss, and resource exhaustion fail typed with checkpoint recovery;
- the qualified profile meets observation/control targets or remains `implemented_unvalidated` with measured shortfall.

## Phase 5 — Governing aero and multi-physics evidence

### Deliverables

- one pinned full-vehicle external-aero case for the approved geometry and operating condition;
- OpenFOAM direct case plus Sema job/result adapter, or a separately approved governing solver;
- geometry cleanup, domain/mesh/boundary/turbulence/wheel/ground definitions, convergence and mesh-sensitivity evidence;
- surface pressure/shear, velocity, streamline, coherent-structure/wake, force/moment, and uncertainty artifacts;
- identity mapping from mesh/results to canonical surfaces/volumes;
- a reduced-order/surrogate path with preregistered domain, locked split, held-out comparison, OOD behavior, and measured inference profile;
- selected thermal and structural studies for the CircuitFrame panel and critical packaging interfaces;
- field streaming and unit-aware probes.

### Exit gate

- governing solver adapter matches direct invocation and artifacts by digest/declared numeric tolerance;
- convergence, conservation/residual, mesh-sensitivity, force integration, and operating-condition checks pass;
- surrogate/ROM passes held-out integral and field-error gates inside its domain and refuses stress-OOD cases;
- the three reference-inspired aero modes render at the requested quality with quantity/unit/range/condition/solver/fidelity visible;
- decorative fields, unconverged cases, geometry mismatch, wrong operating condition, and OOD results cannot receive technical/correlated status;
- high-fidelity execution is asynchronous and never blocks the browser render loop.

Crash, durability, full-vehicle EMC, and homologation remain explicit later evidence programs unless Phase 0 brings qualified tools/data/reviewers into scope.

## Phase 6 — Whole-vehicle engineering-demo completeness

This phase closes the gap between subsystem verticals and the user's requested complete car.

### Deliverables

- complete product-breakdown structure at the approved granularity;
- geometry/metadata for every in-scope part instance;
- full declared HV/LV/data/sensor/actuator topology with all required nets, ports, protections, connectors/terminations, conductors, panels, PCBs, controllers, and opaque supplier boundaries;
- full mechanical, thermal, fluid, control, and service interface graph;
- mass/material/energy roll-ups and packaging/clearance ledger;
- BOM, MBOM, service structure, operation assignment, model role, evidence status, and export mapping for every part;
- explicit exclusions for every out-of-granularity internal or unavailable supplier detail;
- completeness dashboard computed from the graph, not a manually entered percentage.

### Exit gate

- 100% reconciliation required by `SPECIFICATION.md` §17 gate 1;
- no unexplained geometry, unassigned part, missing BOM quantity, dangling required port, unowned interface, absent operation, orphan artifact, or hidden unknown;
- all roll-ups close within declared tolerances;
- opening any part from the scene reaches its product, E/E, model, operation, service, and evidence records;
- removing or revising a part invalidates exactly the dependent nets, operations, studies, scenes, and exports predicted by the artifact graph;
- browser progressive loading proves that completeness does not require loading every detailed asset before interaction.

Only after this gate may the configuration display `engineering_demo_complete`.

## Phase 7 — Full manufacturing and robotic-production twin

### Deliverables

- full bounded BOP from initial body/substrate through conductor integration, module/PCB placement, joining, test, sealing, closures, coating/paint, calibration, and end-of-line verification;
- stations, robots, tools, fixtures, grippers, conveyors/transport, safety/interlock zones, consumables, inspections, rework, service, and process-created features;
- operation precedence and line balance;
- validated trajectories for every operation claimed robot-feasible;
- multi-robot collision/deadlock/timing analysis where applicable;
- conventional/zonal/CircuitFrame manufacturing comparison;
- visible automation ledger with robot, assisted, manual, unknown, and failed counts/reasons;
- synchronized full assembly replay using validated operation/trajectory artifacts.

### Exit gate

- every in-scope part and process feature is consumed/created and inspected by a declared operation;
- all claimed robot operations pass the selected direct simulator on matching cell/tool/fixture/trajectory revisions;
- no hidden human placement, plugging, cable dressing, seal application, inspection, rework, paint, calibration, or service operation;
- reach, singularity, collision, payload, speed/acceleration, tool clearance, tolerance, synchronization, and cycle-time checks pass for claimed operations;
- failed or unsupported operations stay manual/unknown and reduce the automation score;
- full sequence replays from canonical operation state at the qualified viewer profile.

The measured result may falsify complete automation. That is a successful research outcome if evidence is honest.

## Phase 8 — Agentic design and automation optimization

### Deliverables

- typed `DesignIntent`, objectives, constraints, variables, bounds, approval policy, stop conditions, and budget;
- candidate builder for the first panel/zone and later approved regions;
- deterministic geometry, electrical, manufacturing, service, and study preflight;
- bounded multi-objective search producing a Pareto set;
- surrogate screening followed by governing checks for promoted candidates;
- proposal/rejection/commit lineage and human review surface;
- one end-to-end candidate that either improves a metric without waived constraints or fails with an intelligible causal reason;
- bounded extension path from one validated region to composed whole-vehicle alternatives.

### Exit gate

- the agent cannot exceed variable/resource/tool authority or mutate committed state;
- identical accepted intent/inputs build the same candidate artifact graph;
- invalid geometry/net/material/process and out-of-domain surrogate candidates fail before promotion;
- objective values derive from registered evidence, not model prose;
- Pareto comparison preserves safety/service/aesthetic tradeoffs and negative evidence;
- rejected/failed proposals remain replayable; accepted commit creates a new immutable revision;
- prompt injection in imported text, fabricated material data, waived safety constraint, solver spoof, excessive candidate fan-out, and stale-result promotion are rejected.

## Phase 9 — Premium web experience and presentation mode

UI work begins with the Phase 2–3 vertical against frozen schemas and the refinement loop in `UX-DESIGN.md` §14. Phase 9 does not replace that shell; it completes and qualifies it against the integrated whole-vehicle state.

### Deliverables

- bright premium inspection-stage art direction and interaction system from `UX-DESIGN.md` §§2–10;
- full-bleed live car, mode rail, contextual inspector, causal timeline, and presentation/engineering modes;
- surface-to-translucent CircuitFrame reveal and movable section ribbon;
- finished, cutaway, isolated, exploded, E/E, drive, aero, thermal, build, and export modes over one configuration;
- progressive LOD/layer streaming, GPU budgeting, deterministic picking, field rendering, and state interpolation;
- visible fidelity/evidence/staleness/failure labels;
- keyboard, screen-reader, reduced-motion, non-color status, captions, and non-3D fallback;
- scripted five-minute journey and operator reset/recovery.

### Exit gate

- browser-driven verification completes every step in `SPECIFICATION.md` §18 on the qualified hardware/browser;
- 60 fps target, 30 fps floor, p95 frame/pick/control latency, memory, upload, scene-load, and source-frame-age profiles are measured and pass frozen limits;
- each pick resolves to the same canonical id/state/time/evidence shown in Sema/Rerun;
- corrupted/stale/missing assets, WebGPU loss, WebGL2 fallback, no 3D, slow network, reduced motion, and keyboard-only use remain truthful and usable;
- exterior quality passes design review and reference-mode coverage without copying source vehicle geometry;
- disabling the viewer has no effect on simulation or evidence.

## Phase 10 — Export and engineering handoff

### Deliverables

- versioned export bundle and manifest;
- selected native/STEP AP242 and/or JT geometry paths;
- OpenUSD and glTF/GLB scene paths;
- FMI 3.0 FMUs and SSP 2.0 composition;
- BOM/MBOM/BOP/process JSON/CSV and PLM mapping;
- E/E netlist, conductor/panel topology, VSS catalog, optional approved AUTOSAR mapping;
- solver inputs/results and evidence manifest;
- authority/loss/license/confidentiality metadata;
- validation-tool open/import and cross-artifact reconciliation reports.

### Exit gate

- every artifact digest/schema/version/authority is valid;
- part quantities/ids/transforms, net endpoints, FMU variables, operation references, and study inputs reconcile;
- selected receiving tools open/import the artifacts and report preserved/lost semantics;
- glTF cannot be mistaken for CAD, USD cannot be mistaken for released PLM, and illustrative fields cannot be mistaken for solver output;
- tampered, incomplete, stale, unlicensed, confidential, path-traversal, oversized, or unsupported exports fail policy without partial release.

## Phase 11 — Enterprise adapter and Magna pilot qualification

### Deliverables

- approved Magna/customer tool and data map;
- native CAD/PLM, Tecnomatix, and selected CAE adapter qualification where access exists;
- same-configuration open/enterprise result comparison without assuming equivalence;
- selected physical correlation for one CircuitFrame coupon/panel, one electrical case, one vehicle-dynamics maneuver, one aero case, one battery duty cycle, and one robot operation as available;
- safety, cybersecurity, confidentiality, operations, support, rollback, and data-retention review;
- final executive narrative with evidence-qualified claims and unresolved risk register.

### Exit gate

An engineering pilot proceeds only if responsible reviewers accept the configuration scope, rights, data handling, tool evidence, physical correlation, safety boundaries, and claim language. Otherwise the result remains a validated demo on its narrower declared profile.

## 4. First executable vertical

The first vertical intentionally crosses every plane with a small real slice:

```text
original vehicle scene shell
  + one canonical body/floor panel
  + one source/protection boundary
  + one zone controller PCB
  + two representative loads
  + conventional route and CircuitFrame route
  + one robot placement/join/test/seal sequence
  + one live battery-current -> motor-torque -> wheel-state chain
  + one causal browser frame and pick path
  + one export/evidence manifest
```

It must prove:

1. stable identities from CAD/B-rep through USD/glTF, E/E, process, observation, and export;
2. direct circuit/dynamics adapter parity;
3. one real robot feasibility result or an honest typed block;
4. prepare–validate–commit for a route/topology candidate;
5. visible current/state and section layers driven by canonical frames;
6. viewer failure cannot change engineering output;
7. export manifest reconciles every slice artifact.

It does **not** satisfy the final completeness or full autonomous-line gates.

## 5. Adapter contracts

### 5.1 Common lifecycle

Every native adapter should expose the smallest fit-for-purpose form of:

- `probe_capability(profile)`;
- `load_manifest(manifest)`;
- `validate_inputs(request, bounds)`;
- `build_or_import(request)`;
- `run_or_step(request)`;
- `snapshot(fields)`;
- `checkpoint/restore` where supported;
- `export(request)` where authoritative;
- `diagnostics()`;
- `close()`.

Every operation returns canonical input/output versions, tool/profile identity, artifact digests, units/frames/clocks, diagnostics, resource use, evidence eligibility, and typed failure.

### 5.2 Failure taxonomy

At minimum: unavailable tool/license/profile, unsupported format/feature, malformed or oversized input, unit/frame mismatch, identity loss, invalid geometry/topology, missing parameter/model, non-finite state, non-convergence, timeout/cancel, process collision/unreachable, out-of-domain surrogate, stale/tampered artifact, export loss, policy denied, and partial output.

Partial output is quarantined and cannot become current evidence.

## 6. Verification matrix

| Layer | Positive evidence | Required negative evidence |
| --- | --- | --- |
| Domain | valid bounded vehicle graph and roll-ups | duplicate/orphan/cycle, overflow, dangling port, double owner |
| Geometry | CAD/scene identity and mass/transform reconciliation | scale/handedness error, invalid solid, lost id, corrupt/oversized scene |
| E/E | direct circuit parity, complete topology, normal/fault cases | short/open/isolation loss, wrong domain, hidden chassis path |
| Co-simulation | direct same-profile parity, time/energy residuals | clock/unit mismatch, stale coupling, non-finite state, checkpoint failure |
| Battery/powertrain | pinned duty cycle and limit transitions | unavailable parameter, OOD condition, energy imbalance |
| Aero | converged governing case and held-out ROM error | wrong geometry/condition, unconverged case, OOD surrogate |
| Structural/thermal | pinned load/thermal case and mapped fields | bad material, mesh mismatch, limit violation |
| Manufacturing | full operation coverage and direct robot checks | unreachable/collision/tool mismatch, hidden manual/unknown work |
| Agent | bounded reproducible candidate lifecycle | prompt injection, waived invariant, fabricated property, excessive fan-out |
| Observation | Sema/Rerun/web identity/time parity | stale/mismatched frame, viewer-derived canonical value |
| Performance | declared scene/model/hardware profile | different LOD/model/tolerance or hidden preloading |
| Export | receiving-tool import and cross-artifact reconciliation | semantic loss hidden, tamper, stale/confidential/unlicensed artifact |
| Safety/claims | named evidence/gap and authority | unsupported compliant/safe/production/autonomous label |

## 7. Performance report contract

Every qualified report includes:

- hardware, OS, browser, GPU/driver, tool/runtime/compiler versions and digests;
- configuration, scene layers/LODs, part/primitive counts, texture/geometry bytes;
- model, mesh, parameters, tolerances, operating condition, and evidence class;
- solver step/macro-step/observation/display cadences;
- p50/p95/p99 frame, pick, control, adapter, solver, and stream latency;
- throughput, CPU/GPU memory, upload/transfer bytes, cache, and zero-copy status;
- dropped/coalesced/interpolated frames and canonical frame age;
- numerical/conservation/error metrics at the same fidelity;
- initial/progressive load behavior and failure/recovery behavior.

A beauty capture does not satisfy interactive performance. A lower-fidelity scene or looser solver tolerance cannot be compared as an implementation speedup without being labeled a different profile.

## 8. Workstream dependencies

After Phase 1 freezes the domain, artifact, observation, and API contracts, these lanes may proceed in parallel and integrate only through those contracts:

- original CAD/product structure and scene conversion;
- E/E/structural-electronics and circuit adapter;
- dynamics/battery/FMI co-simulation;
- CFD/ROM evidence pipeline;
- manufacturing/robot cell and operation graph;
- web scene/interaction shell using bounded synthetic contract fixtures.

Whole-vehicle completeness depends on CAD plus E/E/process integration. The final viewer depends on admitted artifacts from every lane. The agentic optimizer depends on deterministic builders and checks. Enterprise qualification depends on the open contract and approved customer access.

## 9. Risk register

| Risk | Consequence | Required response |
| --- | --- | --- |
| “Chassis as PCB” interpreted literally | unsafe/unserviceable architecture | insulated structural panels plus conventional exceptions and explicit chassis rules |
| Attractive mesh mistaken for complete car | false demo claim | graph-derived completeness and visible exclusions |
| No legally usable original CAD asset | project cannot meet visual/engineering goal | Phase 0 rights gate and commissioned/approved asset route |
| Commercial tool/API unavailable | blocked enterprise promise | open profile first; explicit typed enterprise block |
| CAD conversion loses identity/PMI | invalid downstream handoff | representation graph, round-trip tests, loss reports |
| All-part scope overwhelms browser | unusable experience | semantic layers, LOD, instancing, progressive streaming, fixed budgets |
| Per-step cross-language serialization | missed real-time target | keep hot loops native; bulk state at macro/observation cadence |
| Co-simulation double counts or destabilizes | plausible but wrong dynamics | ownership ledger, clock/unit contracts, residual and direct-parity gates |
| Surrogate produces beautiful wrong CFD | misleading evidence | held-out field/integral gates, OOD refusal, governing job path |
| Robot animation hides infeasible work | false automation claim | operation coverage and matching direct trajectory evidence |
| Agent optimizes away safety/service | dangerous candidate | protected invariants and Pareto review; no scalar-only promotion |
| “Zero humans” becomes predetermined | research bias | measured manual/unknown ledger; falsification accepted |
| Structural conductor is hard to repair/recycle | poor lifecycle outcome | service split, diagnostics, replacement/repair and end-of-life operations |
| EMC/crash/corrosion constraints lack models | invalid production inference | visible gaps; reviewer and later evidence gate |
| Supplier internals unavailable | unexplained incompleteness | explicit opaque component contracts and approved granularity |
| Monolithic Sema/UI files emerge | unmaintainable system | architecture module boundaries and thin entrypoints |
| Viewer computes canonical state | divergent twins | immutable observation contract and differential disable-viewer check |
| Proprietary data leaks to web/export | legal/security incident | data classes, separate stores/bundles, policy-gated exports, content-safe telemetry |
| Demo depends on fragile remote solver | presentation failure | pinned golden replay plus clearly labeled live/on-demand path |
| Reference images are missing | incomplete source record | retain manifest; reacquire binaries before design-signoff |

## 10. Decision record

- **D1:** Use Sema as semantic/control/evidence authority, not as replacement CAD/CAE.
- **D2:** Use one canonical vehicle/artifact graph and one causal observation envelope.
- **D3:** Treat CAD/B-rep, OpenUSD, glTF, solver meshes, and fields as distinct typed representations.
- **D4:** Keep the body electrically passive by default; model insulated conductor systems and explicit bonding/return exceptions.
- **D5:** Compare conventional, zonal, and CircuitFrame alternatives rather than assuming the proposed topology wins.
- **D6:** Define real time per loop; high-fidelity solvers remain asynchronous unless measured otherwise.
- **D7:** Use FMI 3.0/SSP 2.0 where fit; preserve direct adapters behind the same semantic ports.
- **D8:** Use OpenUSD for scene composition and glTF/GLB for browser delivery, never as manufacturing CAD authority.
- **D9:** Start with an open demonstrator profile and separate enterprise evidence.
- **D10:** Use an attributed CC BY Model Y exterior plus pinned public references and explicit bounded reconstruction records.
- **D11:** Prove one panel/zone vertical before whole-vehicle structural electronics.
- **D12:** Reach full declared whole-vehicle completeness before using the final completeness label.
- **D13:** Count manual and unknown operations; never erase them from the automation score.
- **D14:** Let agents propose bounded candidates; deterministic validators and named reviewers control commit.
- **D15:** Preserve Pareto tradeoffs across safety, serviceability, automation, mass, energy, cost, and aesthetics.
- **D16:** Make the section ribbon the signature interface connecting appearance, physical layers, function, and manufacturing.
- **D17:** Reuse biological-computer contracts/patterns only where domain-neutral; do not copy its monoliths or molecular semantics.
- **D18:** Add no Sema keyword until two independent workloads prove a checker-visible invariant cannot be expressed as a library contract.
- **D19:** Treat every compliance/safety status as evidence/gap tracking until authorized reviewers sign it.
- **D20:** Preserve a deterministic golden replay for presentation while labeling live, reduced, surrogate, precomputed, and unavailable states distinctly.

## 11. Planning completion criteria

Planning is complete when:

- every user-requested capability maps to a phase and acceptance gate;
- the feasibility correction to the conductive-chassis concept is explicit;
- the first vertical and final whole-vehicle completeness contract are both unambiguous;
- Sema, CAD/PLM, scene, solver, robot, viewer, and export ownership boundaries are fixed;
- real-time contracts and high-fidelity limitations are measurable;
- visual direction and golden journey are specific enough for design execution;
- rights, safety, evidence, commercial-tool, and implementation blockers are visible; later receipt of original image binaries is optional provenance work, not a planning blocker;
- the owner accepts the plan and first-vertical direction before implementation starts.
