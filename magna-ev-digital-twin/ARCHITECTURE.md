# CircuitFrame EV Digital Twin — Architecture

**Status:** executable prototype architecture; attributed community-exterior ingestion is implemented, while source-resolved internals and final engineering evidence remain open.  
**Normative inputs:** `SPECIFICATION.md` and `UX-DESIGN.md`.  
**Evidence basis:** `RESEARCH.md`.

## 1. Architecture decision

Sema is the canonical **vehicle meaning, orchestration, policy, and evidence plane**. Existing CAD, CAE, circuit, dynamics, battery, manufacturing, and robotics tools remain authoritative only for their bounded artifacts or numerical kernels. OpenUSD composes the large scene; glTF/GLB serves optimized web geometry; the viewer is a projection and control client.

This follows the strongest biological-computer pattern without copying its domain implementation:

- reuse stable identities, typed contracts, effect-gated adapters, durable circuits, causal observations, evidence classes, prepare–validate–commit, and thin viewers;
- do not reuse molecular types, scientific claims, monolithic entrypoint growth, backend-specific result fields, or scene assumptions;
- do not add Sema grammar at project start. Vehicle, net, part, operation, FMU, study, and artifact concepts are library/domain types;
- keep one concern per module and one owner per physical term, state variable, identity, and artifact authority.

## 2. System context

```mermaid
flowchart LR
  I[Design intent / configuration request] --> SC[Sema construction circuit]
  SC --> VG[Canonical vehicle + artifact graph]
  VG --> CAD[CAD / PLM adapters]
  VG --> EE[E/E + circuit adapters]
  VG --> CO[SSP/FMI co-simulation orchestrator]
  VG --> MF[Manufacturing / robot adapters]
  CAD --> AR[Artifact registry + evidence ledger]
  EE --> AR
  CO --> AR
  MF --> AR
  CO --> DY[Vehicle dynamics]
  CO --> BA[Battery / powertrain / thermal]
  CO --> AE[Aero ROM or governing CFD job]
  DY --> OB[Causal observation stream]
  BA --> OB
  AE --> OB
  AR --> OB
  OB --> RR[Rerun / Sema debugger]
  OB --> WEB[Three.js web experience]
  WEB --> REQ[Typed pick / edit / run / export request]
  REQ --> SC
```

No arrow returns from a renderer directly to canonical state. A camera move, picked part, dragged package, route edit, or agent proposal becomes a typed request and enters validation.

## 3. Five architectural planes

### 3.1 Sema semantic and control plane

Sema owns:

- configuration, revision, part, interface, net, signal, operation, study, run, and artifact identities;
- product/manufacturing/service breakdowns and cross-references;
- typed units, frames, clocks, topology, constraints, and invariants;
- physical-term and state-variable ownership;
- model/backend capability requirements and profile selection;
- evidence classes, assumptions, validity regions, uncertainty, and claim policy;
- candidate lifecycle and prepare–validate–commit;
- bounded agents, circuits, job orchestration, approvals, and audit;
- canonical observation and export manifests.

The domain core should be `!{}`-pure. CAD/CAE execution, native plugins, file/network access, job submission, and exports stay in narrow effectful modules.

### 3.2 Product-definition and authoring plane

The authoritative sources are selected per customer profile:

- native CAD/PLM or validated B-rep for manufacturing geometry;
- ECAD/E/E source for boards, nets, components, connectors, and harness/panel topology;
- MBOM/BOP/process source for parts, operations, stations, resources, tooling, and release state;
- requirement/safety source for controlled engineering obligations and sign-off.

Sema indexes and validates these sources; it does not silently replace their native semantics. Every import declares which fields survived and which became `unknown`.

The reconstruction stack is a controlled modeling input. Every sourced or
reconstructed part, property, interface, and process-created feature resolves
to a `SourceRecord` or bounded `AssumptionRecord` containing provider, source
artifact/revision, license/use scope, digest, factory/SOP/date/pack
applicability, derivation method, representation/fidelity, uncertainty, and
permitted render/simulation/export uses. Missing details may be engineered from
public references and constraints, but the result remains `derived` or
`engineered_assumption`; no claim can elevate it to OEM-exact or
production-validated.

The product graph contains two configurations over shared reconstructed
identities: `conventional` preserves the canonical reconstructed assembly and
harness, while `circuitframe` applies an explicit delta of removed harness
segments, added panel conductors, PCBs, insulation/protection, terminations,
unavoidable cable exceptions, and changed manufacturing operations. Unchanged
parts reference the same canonical revision and geometry digest in both
configurations. The UI toggle is therefore a configuration comparison, never a
swap between unrelated scene models.


### 3.3 Numerical and simulation plane

Pinned engines own bounded kernels:

- multibody/vehicle dynamics and tire/contact;
- battery electrochemistry/reduced models;
- motor/inverter and circuit equations;
- thermal/fluids;
- external aerodynamics and reduced-order/surrogate models;
- structural analysis;
- robot path, cell, and process simulation.

Hot-loop arrays stay inside the engine or cross through bounded typed binary memory. Sema receives macro-step state, diagnostics, residuals, manifests, and typed failures—not per-element JSON at solver cadence.

### 3.4 Artifact, evidence, and observation plane

A content-addressed registry binds every source and result to the exact configuration and tool profile. One causal observation envelope supplies Sema debugging, Rerun, recordings, and web projections.

### 3.5 Experience and presentation plane

The web application owns:

- progressive scene streaming and GPU resource management;
- LOD, culling, tessellation already authorized by the scene manifest, shading, sectioning, field rendering, interpolation, and deterministic exploded transforms;
- camera, selection, presentation timeline, accessibility, and request submission;
- visible fidelity, evidence, stale-state, and failure status.

It never owns canonical geometry, physics, connectivity, feasibility, evidence promotion, or committed state.

## 4. Canonical identity and artifact graph

The root aggregate is `VehicleConfigurationRevision`. It points to one immutable graph version.

```text
VehicleConfigurationRevision
├── ProductBreakdown
│   ├── PartDefinition
│   ├── PartInstance
│   └── PhysicalInterface
├── ElectricalArchitecture
│   ├── ElectricalComponent / Port
│   ├── Net / Signal
│   └── ConductorSegment / StructuralElectronicPanel
├── BehaviorArchitecture
│   ├── ModelInstance
│   ├── StateVariable
│   └── CouplingPort / Clock
├── ManufacturingPlan
│   ├── AssemblyOperation
│   ├── Resource / Robot / Tool / Fixture
│   └── Inspection / Rework / ServiceOperation
├── StudySet
│   └── SolverStudy / Run / Result
└── ArtifactGraph
    └── ArtifactRef / Derivation / EvidenceRecord
```

### 4.1 Identity rules

- IDs are stable opaque strings, never array indexes, scene paths, CAD labels, or database row positions.
- A `PartDefinitionId` identifies shared design intent; `PartInstanceId` identifies one installed occurrence.
- A tool-native identifier is an alias under a named adapter/profile, not canonical identity.
- Every derived artifact records source artifact ids/digests and transformation profile.
- Scene prim paths and glTF node indexes are projections mapped back to canonical ids.
- An immutable revision is replaced only by a new revision plus a typed derivation/commit edge.

### 4.2 Coordinate, unit, and clock rules

Every geometry or field carries:

- coordinate-frame id, parent frame, origin, basis, handedness, length unit, and transform convention;
- quantity kind, SI-compatible unit, dtype, shape, and bounds;
- physical time, solver-local step, co-simulation macro tick, observation sequence, display frame, and wall timestamp where relevant.

Adapters must reject ambiguous scale, left/right-handed conversion, missing unit, mismatched clock, and unsupported transform semantics.

## 5. Core conceptual types

These are Sema library/domain types, not language keywords.

### 5.1 Product structure

`PartDefinition` contains classification, revision, material specification, nominal mass properties, geometry authorities, interface templates, required analyses, source/license, and lifecycle state.

`PartInstance` contains canonical id, definition id, parent assembly, transform, installed options, zone, assigned operations, service accessibility, and instance-specific provenance.

`PhysicalInterface` contains two or more endpoints, interface kind, mating/attachment rule, geometry or port reference, assembly/disassembly direction, tolerance/clearance, owner, and status.

### 5.2 Geometry and materials

`GeometryArtifact` declares authority (`native_cad`, `brep_exchange`, `usd_scene`, `gltf_render`, `solver_mesh`, `field_grid`), tool/profile, part mapping, unit/frame, topology summary, mass/area/volume, digest, and fidelity.

`MaterialStack` declares substrate, conductor, dielectric, coating, adhesive, corrosion/ingress assumptions, thermal/electrical/mechanical properties, source, validity, and uncertainty. Properties cannot be copied between processes or temperatures without an applicability edge.

### 5.3 Electrical architecture

`ElectricalComponent` exposes typed ports and a bounded behavioral model reference. `Net` binds compatible ports and intended function. `ConductorSegment` provides physical route and electrical/thermal/manufacturing properties.

`StructuralElectronicPanel` is a part or process-created feature containing:

- substrate geometry and material;
- conductor/dielectric/coating layer stack;
- printed, placed, plated, welded, bonded, or conventional connection features;
- terminals, vias, component lands, local controllers, and test points;
- voltage/current/signal classes, shielding, isolation, redundancy, repair boundary, and source evidence;
- strain, temperature, current-density, corrosion, ingress, crash-zone, EMC, and process limits.

A graph invariant forbids an untyped conductive overlap from becoming a net. Another forbids the body/chassis from acting as a traction conductor or required return unless an explicit reviewed interface permits it.

### 5.4 Behavior and co-simulation

`ModelInstance` binds a semantic function to an engine artifact or FMU. `StateVariable` has one owner. `CouplingPort` defines direction, unit, clock, interpolation/hold, latency/staleness limit, and fail behavior.

`PhysicalTermOwnership` prevents double ownership, for example:

| Quantity or term | Initial owner |
| --- | --- |
| body/wheel/suspension poses and contact | vehicle-dynamics model |
| requested/achieved axle torque | control + motor/inverter model at explicit interface |
| battery voltage/current/SoC and cell loss | battery model |
| net current/voltage/protection state | circuit model |
| component heat generation | producing electrical/mechanical model |
| coolant/air temperature transport | thermal model |
| aero force/moment | selected aero coefficient/ROM/governing model |
| display interpolation | viewer, explicitly non-canonical |

### 5.5 Manufacturing

`AssemblyOperation` declares consumed parts/features, created joints/features, predecessor ids, station, resource, robot, tool, fixture, grasp/datums, approach/retreat, parameters, inspection, rework, cycle time, feasibility evidence, and automation class.

`AutomationClass` is `robot_validated`, `assisted`, `manual`, `unknown`, or `not_applicable`. Promotion to `robot_validated` requires matching robot/cell/tool/fixture/trajectory evidence.

### 5.6 Studies, results, and claims

`SolverStudy` declares objective, exact input revision, operating condition, model/mesh, boundary conditions, engine/profile, resources, stop conditions, outputs, oracle, and acceptance thresholds.

`EvidenceRecord` binds an observed result to assumptions, validity, uncertainty, positive and negative checks, artifact digests, reviewer/authority where required, and one evidence class. Agent prose and UI state cannot modify it.

## 6. Versioned artifact graph

Every file is a node with a semantic role and digest. Derivation edges are typed:

- `authored_from`;
- `converted_from`;
- `meshed_from`;
- `simulated_from`;
- `reduced_from`;
- `calibrated_from`;
- `rendered_from`;
- `exported_from`;
- `correlated_with`;
- `supersedes`.

The graph must answer:

1. Which CAD revision produced this surface pressure field?
2. Which netlist and conductor geometry produced this voltage drop?
3. Which battery/model revision powered this driving frame?
4. Which parts and trajectories produced this automation score?
5. Which source artifacts and transformations produced this rendered triangle?
6. What breaks if a part, material, route, or solver profile changes?

A stale derivation remains inspectable but cannot attach to the new active configuration as current evidence.

## 7. CAD-to-scene pipeline

```text
approved native CAD / B-rep
  -> validate units, solids, hierarchy, identities, materials, mass properties
  -> register immutable engineering artifact
  -> compose engineering OpenUSD stage with canonical id metadata
  -> generate purpose-specific tessellations and LODs
  -> generate glTF/GLB + compressed textures/materials
  -> validate node/part mappings, bounds, normals, materials, digests
  -> publish progressive scene manifest
```

Rules:

- conversion never overwrites the source;
- tolerances and simplification budgets are profile-specific;
- fasteners, wiring, interior, field volumes, and factory cells can stream as separate layers;
- visual conductor thickness may be exaggerated only as a `derived_visual` property while probes show canonical dimensions;
- exploded transforms, transparency, section caps, and outlines are viewer projections;
- section ribbon material/conductor layers come from canonical stack geometry or a labeled derived cross-section, never painted textures posing as engineering data.

## 8. Dynamic co-simulation architecture

### 8.1 Composition

FMI 3.0 is the component exchange boundary where supported; SSP 2.0 packages the composition, parameterization, connections, and associated 3D/material artifacts. Direct adapters are allowed where an engine cannot expose a fit-for-purpose FMU, but must implement the same semantic contract.

Initial composition:

```text
driver/control inputs
  -> supervisory controller / zonal E/E
  -> circuit + inverter/motor behavior
  -> axle torque
  -> vehicle dynamics + road/tire/contact
  -> wheel/body state

battery model <-> electrical demand
thermal model <-> component losses and limits
aero model -> force/moment as function of state/condition
```

### 8.2 Scheduler

The Sema circuit:

1. freezes a configuration and model manifest;
2. validates coupling units, causality, ownership, clocks, initial conditions, and resource bounds;
3. creates engine instances;
4. negotiates an explicit macro-step and per-model micro-step schedule;
5. advances to the next synchronization barrier;
6. checks numerical status, conservation/residuals, event/limit transitions, and stale ports;
7. atomically publishes a canonical frame or aborts/restores the last checkpoint;
8. terminates at scenario bound, policy stop, failure, or user cancellation.

No viewer refresh drives the scheduler. A dropped display frame cannot skip a physical integration step.

### 8.3 Reduced and high-fidelity states

A high-fidelity result becomes a runtime ROM/surrogate only through:

```text
preregister domain and observables
  -> generate governing-solver cases
  -> split calibration / validation / stress-OOD sets
  -> train or identify reduced model
  -> lock parameters
  -> verify held-out field/integral error and invariants
  -> measure latency/resources/failure
  -> register validity envelope
  -> activate only within envelope
```

Outside the envelope, the system queues a governing solve or returns `unknown`. Nearest-neighbor reuse without a validity decision is forbidden.

## 9. Electrical and connectivity execution

The canonical electrical graph compiles to two complementary views:

1. **topology/semantics:** zones, networks, signals, ports, protection, service, redundancy, conductor geometry, and VSS mapping;
2. **behavior:** a bounded circuit/network model (for the open profile, a SPICE-compatible or purpose-built validated nodal model) plus FMU/controller models.

Compilation verifies compatible port types, unique required ownership, voltage domain, protection, isolation, route/length, and model availability. Solver output maps voltage/current/loss/fault state back to component, net, conductor segment, and scene geometry.

Detailed PCB simulation remains board/component/net-level unless a supplied model justifies deeper fidelity. Unsupported proprietary internals are explicit opaque components, not guessed schematics.

## 10. Manufacturing and robot simulation architecture

The manufacturing graph derives from the same product revision:

```text
product + interfaces + process-created features
  -> candidate operation precedence graph
  -> resource/tool/fixture assignment
  -> grasp + datum + approach generation
  -> robot/cell trajectory planning
  -> reach/collision/dynamics/process checks
  -> cycle-time and synchronization analysis
  -> in-line inspection and rework coverage
  -> validated BOP/trajectory evidence
  -> viewer replay projection
```

The open demonstrator profile may use Isaac Sim/OpenUSD for cell visualization and robotics evidence available through its APIs. The enterprise profile targets Tecnomatix Process Simulate for approved industrial validation. These profiles are not assumed equivalent; each requires direct execution evidence and result mapping.

The automation score is computed from the canonical operation graph, never from animation duration or agent judgment.

## 11. Agentic engineering circuits

### 11.1 Configuration construction

```text
describe bounded intent
  -> parse typed DesignIntent
  -> retrieve approved parts/material/process/model sources
  -> propose configuration/topology/sequence delta
  -> deterministic construction
  -> geometry/net/unit/resource preflight
  -> generate affected studies
  -> run independent checks and solvers
  -> compare Pareto objectives and negative evidence
  -> human/engineering approval where required
  -> atomic commit or rejection
```

### 11.2 CircuitFrame discovery loop

The first research loop is deliberately narrow: optimize one selected side-sill/floor/door/roof structural-electronics region and its zone controller, not the entire vehicle at once.

Candidate variables may include zone placement, conductor segmentation, route, layer stack, termination/joint choice, module location, access direction, robot/tool assignment, and service split. Protected constraints include required connectivity, isolation, voltage drop/loss, temperature, strain, EMC review flags, crash keep-out, water/corrosion protection, redundancy, serviceability, process capability, and geometry clearance.

The loop is bounded by candidate count, solver budget, wall time, storage, and iteration count. It stops on accepted target, no feasible improvement, evidence conflict, out-of-domain model, failed checks, or required review. The later whole-vehicle optimizer composes only independently admitted subsystem patterns.

## 12. Canonical observation envelope

`sema.vehicle-observation/v1` should contain:

- configuration/revision, scenario/run, state, model, parameter, equation, artifact-graph, and evidence-manifest versions;
- physical time, solver steps, co-simulation tick, observation sequence, wall time, and causal input prefix;
- transforms and velocities by canonical entity;
- control inputs and active limits;
- battery, powertrain, circuit, dynamics, thermal, and aero state with units and owners;
- net/conductor values and fault/protection state;
- solver diagnostics, residuals, convergence, resource use, and stale status;
- active field references and operating conditions;
- manufacturing operation/robot/trajectory state where replaying a process;
- changed entities/terms since the prior frame;
- fidelity and evidence class for every projection payload;
- canonical checkpoint and artifact links.

Large geometry, arrays, meshes, and fields live in immutable binary artifacts referenced by digest and bounded slice descriptors. The frame does not duplicate them.

## 13. Viewer architecture

### 13.1 Rendering stack

- direct Three.js on the WebGL2 baseline, with WebGPU as a separately qualified optional profile;
- OpenUSD conversion happens outside the browser; glTF/GLB and typed field buffers are browser inputs;
- GPU picking or bounded id buffers map to canonical entity ids;
- instancing for repeated fasteners/components, hierarchical LOD, frustum/occlusion culling, texture/mesh compression, and progressive layer loading;
- workers for decompression/parsing; renderer thread remains presentation-only;
- Rerun remains the engineering timeline/debug reference where it fits, sharing the same observation identity.

### 13.2 UI composition

```text
┌ modes ─┬──────────────── vehicle inspection stage ───────────────┬ inspector ┐
│ Form      │                                                         │ identity  │
│ Structure │        movable section ribbon / selected system         │ live data │
│ Circuit   │                                                         │ evidence  │
│ Motion    │                                                         │ artifacts │
│ Flow      │                                                         │ actions   │
│ Build     │                                                         │           │
│ Sema      │                                                         │           │
│ Evidence  │                                                         │           │
├───────────┴─────────────────────────────────────────────────────────┴───────────┤
│ Causal Rail · controls · operating condition · fidelity · frame age            │
└──────────────────────────────────────────────────────────────────────────────┘
```

The car remains spatially stable while modes change. This reduces cognitive reset and proves that every view describes one configuration.

### 13.3 Request path

```text
pick -> EntityId -> inspect immutable canonical data
camera/section/explode -> bounded visual projection request
edit/move/route -> candidate configuration delta -> validate -> commit/reject
run -> scenario request -> preflight -> durable co-simulation circuit
new CFD/robot study -> asynchronous job -> verify -> register -> activate
export -> policy/license/completeness gate -> versioned bundle
```

## 14. API boundary

A thin live service may expose a stable `/api/sema/vehicle` surface:

- `GET /status` — active configuration/run/frame and degraded state;
- `GET /capabilities` — installed and qualified profiles, not mere availability;
- `GET /configuration/:id` — bounded product/connection summary;
- `GET /entity/:id` — typed inspect payload;
- `GET /scene/manifest` — progressive layer/LOD/artifact manifest;
- `GET /observations` or bounded stream — canonical frames;
- `POST /scenario/start|control|stop` — optimistic concurrency on state version;
- `POST /candidate` — create typed preview;
- `POST /candidate/:id/validate|commit|reject` — transactional lifecycle;
- `POST /studies` — submit bounded solver/manufacturing job;
- `POST /exports` — policy-gated bundle job;
- `GET /jobs/:id` — durable status and evidence links.

Mutating requests carry expected configuration/state versions, idempotency keys, bounds, and actor context. Conflicts fail with current version; validation errors are typed; binary assets use immutable digest-addressed URLs.

## 15. Tool profiles

### 15.1 Open demonstrator profile

| Capability | Candidate | Boundary |
| --- | --- | --- |
| B-rep/assembly exchange | Open CASCADE Technology plus approved authored CAD | geometry validation/conversion; AP242 fields qualified explicitly |
| Scene composition | OpenUSD | composed engineering/robot scene |
| Browser | Three.js + glTF/GLB | presentation only |
| Vehicle dynamics | Project Chrono / Chrono::Vehicle | multibody and vehicle kernel |
| Battery | PyBaMM, then reduced FMU | battery study and admitted runtime model |
| Electrical | SPICE-compatible engine or validated nodal kernel | bounded nets/components/faults |
| Aero | OpenFOAM | governing cases; ROM/surrogate admitted separately |
| Robotics | Isaac Sim | OpenUSD cell and robot profile |
| Co-simulation | FMI 3.0 + SSP 2.0 | model/system exchange |
| Signals | COVESA VSS | semantic signal taxonomy |

Each candidate still requires version, license, platform, API, oracle, resource, security, and failure qualification.

### 15.2 Enterprise adapter profile

- Siemens NX/Solid Edge/Designcenter/Teamcenter or Magna-approved CAD/PLM;
- Tecnomatix Process Simulate for approved manufacturing/robot evidence;
- approved vehicle-dynamics, battery, E/E, CFD, structural, safety, and requirements tools;
- STEP AP242/JT/native interfaces only to the degree licensed and round-trip verified;
- AUTOSAR and enterprise signal/process mappings only through approved schemas.

The open and enterprise profiles must share Sema domain contracts but retain separate evidence. Passing the open profile never asserts commercial-tool parity.

## 16. Proposed project structure

Implementation belongs under `sema/examples/magna-ev-digital-twin/`; planning remains under `sema/magna-ev-digital-twin/`.

```text
examples/magna-ev-digital-twin/
├── sema.toml
├── profiles/
│   ├── vehicle.toml
│   ├── electrical.toml
│   ├── dynamics.toml
│   ├── aero.toml
│   └── manufacturing.toml
├── src/
│   ├── identity.sema          # ids, revisions, frames, clocks
│   ├── quantities.sema        # automotive units and bounded conversions
│   ├── products.sema          # parts, instances, breakdowns, materials
│   ├── interfaces.sema        # mechanical/electrical/thermal/fluid/service ports
│   ├── geometry.sema          # artifact authority and geometry validation contracts
│   ├── electrical.sema        # components, nets, conductors, panels, signals
│   ├── behavior.sema          # models, variables, coupling and ownership
│   ├── manufacturing.sema     # operations, resources, robots, process graph
│   ├── studies.sema           # solver intents, jobs, operating conditions
│   ├── evidence.sema          # assumptions, validity, results, claims
│   ├── observations.sema      # canonical causal frame schema
│   ├── candidates.sema        # propose/validate/commit lifecycle
│   ├── policies.sema          # safety, resource, license, export policy
│   ├── orchestration.sema     # bounded durable circuits
│   ├── exports.sema           # bundle and reconciliation contracts
│   ├── api.sema               # live service contract
│   └── main.sema              # CLI routing only
├── foreign/
│   ├── cad/                   # narrow conversion/validation adapter
│   ├── dynamics/              # Chrono/FMI adapter
│   ├── battery/               # PyBaMM/FMI adapter
│   ├── electrical/            # circuit adapter
│   ├── aero/                  # OpenFOAM job/result adapter
│   ├── robotics/              # Isaac/enterprise adapter boundary
│   └── scene/                 # USD/glTF preparation
├── viewer/
│   ├── package.json
│   ├── index.html
│   ├── src/
│   │   ├── main.tsx
│   │   ├── App.tsx
│   │   ├── scene/
│   │   │   ├── VehicleSceneController.ts
│   │   │   ├── manifests.ts
│   │   │   ├── fields.ts
│   │   │   └── selection.ts
│   │   ├── features/              # Form/Structure/Circuit/Motion/Flow/Build/Sema/Evidence
│   │   ├── components/            # stable UI instruments from UX-DESIGN.md §11
│   │   ├── workers/               # bounded asset/field decode and parsing
│   │   ├── lib/
│   │   │   ├── api.ts
│   │   │   ├── observations.ts
│   │   │   └── sema-language.ts
│   │   └── styles/
│   └── public/
└── runs/                           # ignored/generated evidence by profile
```

Generated CAD, solver cases/results, scene assets, caches, and run records must not become handwritten source modules.

## 17. Reuse and isolation from the biological example

### Reuse

- Sema package/assurance conventions;
- result/evidence lifecycle and typed failures;
- canonical frame plus thin Rerun/web projection discipline;
- live API concurrency and causal frame concepts;
- native-profile selection based on evidence rather than hardware label;
- viewer measurement patterns, digest verification, accessibility, and fail-closed unknown scales.

### Do not copy

- molecular entity/result schemas;
- backend-specific main-flow orchestration;
- scene assets or styling;
- a single oversized `main.sema` or `main.ts` architecture;
- scientific status or evidence from biological runs;
- assumptions that Three.js scene preparation is an engineering CAD converter.

Shared code is extracted only after two real consumers prove a stable, domain-neutral contract. Premature “digital twin framework” abstraction is prohibited.

## 18. Security and governance boundaries

- Treat CAD, STEP/JT, USD, glTF, archives, textures, meshes, FMUs, native plugins, solver decks, model weights, and supplier files as untrusted inputs until validated.
- Hash and size-bound every artifact; restrict extraction paths, decompressed size/count, parser resources, subprocess arguments, output directories, network, and execution time.
- Run native tools and FMUs under explicit policy/capability profiles; availability is not authorization.
- Separate public demo assets from confidential/internal variants at storage, API, cache, telemetry, and export boundaries.
- Never place secrets, license keys, customer geometry, proprietary model parameters, or signed results into browser bundles or repository source.
- Safety-relevant candidate activation and production/export actions require named human authority even if all automated checks pass.

## 19. Architecture invariants

1. Sema is the single canonical owner of vehicle meaning, policy, lineage, and evidence state.
2. Native authoring tools retain authority for their declared source artifacts; Sema never fabricates unsupported semantics.
3. Every physical term and state variable has exactly one active owner.
4. Every required interface terminates or carries an explicit exclusion/unknown state.
5. Every rendered canonical primitive resolves to a canonical identity and source artifact.
6. CAD/B-rep, USD, glTF, solver mesh, and field assets are distinct representations with typed derivations.
7. Viewer state cannot mutate engineering state or promote evidence.
8. Agent proposals have no authority before deterministic validation and commit.
9. A surrogate cannot execute outside its admitted validity envelope.
10. A replayed robot animation is not feasibility evidence without matching trajectory/cell/tool artifacts.
11. Physical, solver, co-simulation, observation, display, and wall clocks never alias.
12. Missing engines, licenses, data, convergence, hardware, or review fail typed; no fallback is silent.
13. The automation score counts manual and unknown operations; none may be hidden.
14. Export preserves authority and loss information; a web mesh never becomes manufacturing CAD.
15. “Validated” is specific to configuration, scenario, profile, observable, tolerance, and evidence—not a property of the whole vehicle.
