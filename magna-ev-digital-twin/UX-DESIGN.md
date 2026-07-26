# CircuitFrame Lab — UI/UX and Web Experience Design

**Status:** interactive prototype exists; sourced-exterior reconstruction, whole-vehicle refinement, visual, performance, and accessibility gates remain open.  
**Product:** the CircuitFrame EV digital twin defined by `SPECIFICATION.md`.  
**Primary audience:** Magna vehicle engineering, advanced engineering, virtual development, manufacturing engineering, and executive stakeholders.  
**Single job:** make one complete, desirable electric vehicle understandable as a designed object, a causal physical system, a Sema program, and a robot-buildable product.

## 1. Experience thesis

The car is the interface.

Do not open with cards, charts, chat, or a file tree. Open with the finished vehicle at full scale on a bright engineering stage. Every interaction changes the way the same canonical vehicle is revealed:

- the body becomes translucent rather than being replaced by another model;
- a section plane exposes material, conductor, battery, and chassis layers in place;
- current, torque, heat, force, pressure, and velocity animate from causal Sema state;
- the timeline restores the exact vehicle, equation, model, field, and evidence frame;
- assembly runs backward from the finished car to explain how every part and process feature arrived;
- the Sema view connects visible behavior to source, equations, contracts, adaptive decisions, and solver ownership.

The memorable moment is not a generic AI command. It is a single continuous transformation:

> finished premium car → translucent structure → energized CircuitFrame → moving physical twin → aerodynamic field → robot assembly → Sema causal proof.

## 2. Product name and visual point of view

Use **CircuitFrame Lab** as the unbranded working product name until Phase 0 approves customer branding. The vehicle remains `circuitframe_gt_01`.

The visual world is a **daylight wind tunnel crossed with a body-in-white metrology bay**:

- diffuse pearl-white environment and controlled reflections reveal surface quality;
- pressed aluminium, satin polymer, dark glass, copper, and high-voltage orange come from the car's actual material language;
- interface chrome is quiet and technical so the vehicle remains dominant;
- quantitative fields use scientific color maps, not brand gradients;
- evidence and fidelity are part of the instrument surface, not warning banners added later.

This deliberately avoids the common near-black “AI cockpit” with neon cards. The one aesthetic risk is the bright reflective stage: harder to execute, but more specific to automotive design review and more effective at proving exterior quality.

## 3. Experience principles

1. **One car, every view.** No decorative hero model separate from the engineering model.
2. **Spatial continuity.** Keep pose, camera target, selection, and time stable while switching domains.
3. **Reveal before explain.** Let the selected physical object lead; text and metrics explain it in context.
4. **One field at a time.** Pressure, velocity, temperature, voltage, current, stress, and uncertainty never compete in one rainbow overlay.
5. **Evidence is visible.** Every state says live, reduced, surrogate, governing-solver, derived, illustrative, unknown, or excluded.
6. **Sema is observable.** Show active equations, terms, contracts, model lifecycle, residuals, and reasons—not a Sema logo over an opaque simulation.
7. **Agents propose; the system proves.** Candidate changes appear as previews with deterministic gate results and explicit commit authority.
8. **Automation is counted honestly.** Robot-validated, assisted, manual, failed, and unknown operations all remain visible.
9. **Presentation and engineering share state.** Presentation mode reduces density; it does not use different data or hide uncertainty.
10. **The first vertical fixes interfaces.** Refine the interaction and data contracts on one real causal slice before adding whole-vehicle breadth.
11. **Compare one reconstruction.** Conventional / CircuitFrame is an always-visible configuration toggle over shared canonical identities, not two independently modeled cars.

## 4. Application modes

The left mode rail names physical questions rather than internal software modules:

| Mode | Question answered | Primary visual |
| --- | --- | --- |
| **Form** | Is this a desirable, credible premium vehicle? | finished exterior/interior, materials, stance, lighting |
| **Structure** | What is the complete physical architecture? | translucent shell, section ribbon, isolated/exploded systems |
| **Circuit** | How are power, data, sensing, protection, and PCBs connected? | 3D nets, panel layers, ports, current/signal flow |
| **Motion** | How does control become force and vehicle movement? | drive state, tires/suspension, torque/energy/thermal flow |
| **Flow** | How does air interact with this exact configuration? | pressure/shear, velocity, streamlines, wake, forces |
| **Build** | Can robots create and assemble it, and what still needs people? | operation sequence, cell/robot replay, automation ledger |
| **Sema** | Which program, equations, models, contracts, and evidence own the state? | source/equation trace, adaptive lifecycle, residuals, ownership |
| **Evidence** | What is proven, missing, stale, or exportable? | artifact lineage, validation matrix, export bundle |

Modes are not numbered because engineers may enter anywhere. The guided executive journey orders them through the bottom causal rail.

### 4.1 Conventional / CircuitFrame comparator

The top bar contains a two-state configuration control:

- **Conventional** renders the canonical reconstructed Model Y–class assembly,
  including sourced exterior surfaces and evidence-aware reconstructed
  harnesses, connectors, clips, ECUs, and manufacturing sequence.
- **CircuitFrame** preserves every unchanged reconstructed part and overlays the
  admitted delta: removed harness segments, structural/flexible conductors,
  PCBs, insulation, shielding, protection, terminations, process features, and
  remaining cable exceptions.

Switching configuration preserves camera, selection, section plane, time, and
mode. Changed items receive added/removed/modified status and source/evidence
links. Missing details may be completed as explicit bounded engineering
reconstructions. They must be labeled `derived` or `engineered_assumption`,
carry uncertainty and source basis, and never imply OEM-exact geometry. The
rights-compatible sourced exterior is now the presentation hero; the procedural shell remains hidden and excluded from the evidence-labelled reconstruction export.


## 5. Shell and spatial layout

### 5.1 Desktop presentation, 16:9

```text
┌ CircuitFrame GT-01 · rev 7 ─── LIVE REDUCED MODEL ───── 100 km/h · 0° yaw ┐
│┌ mode rail ┐                                                  ┌ inspector ┐│
││ Form      │                                                  │ selected  ││
││ Structure │       FULL-BLEED VEHICLE / FIELD STAGE           │ live      ││
││ Circuit   │                                                  │ physics   ││
││ Motion    │       section ribbon crosses the car             │ evidence  ││
││ Flow      │                                                  │ links     ││
││ Build     │                                                  │ actions   ││
││ Sema      │                                                  │           ││
││ Evidence  │                                                  │           ││
│└───────────┘                                                  └───────────┘│
│ causal rail ─ controls ─ model transition ─ frame age ─ evidence ─ compare │
└─────────────────────────────────────────────────────────────────────────────┘
```

- Top bar: configuration/revision, runtime state, active operating condition, global search, presentation/workbench toggle.
- Left rail: icon plus persistent text; collapses only in presentation mode.
- Vehicle stage: minimum 70% of the visible area in presentation mode.
- Right inspector: contextual, pinnable, comparison-capable, never a generic dashboard.
- Bottom **Causal Rail**: physical time or assembly sequence, controls, events, model transitions, and frame/evidence state.

### 5.2 Engineering workbench

```text
┌ project / configuration / scenario / run / revision / capability status ──┐
│ modes │ 3D + field stage                          │ entity / equation tabs │
│       │                                           │ ┌ live term values ┐   │
│       │                                           │ ├ contracts/gates ┤   │
│       │                                           │ ├ evidence/lineage┤   │
│       │                                           │ └ artifacts/jobs ┘   │
├───────┴───────────────────────────────────────────┴────────────────────────┤
│ Causal Rail: controls | plots | events | adaptive transitions | residuals │
└────────────────────────────────────────────────────────────────────────────┘
```

Panels may collapse; the vehicle stage never falls below the minimum useful pick/section area. Engineering mode can pin two entities or two revisions for direct comparison.

### 5.3 Thirteen-inch laptop

- Mode rail reduces to icons with accessible tooltips.
- Inspector becomes a 38–45% overlay drawer.
- Causal Rail has one active track plus a track chooser.
- The viewport remains directly manipulable; no nested horizontal scrolling.

### 5.4 Mobile

Mobile is a guided, read-only story:

- vertically sequenced Form → Structure → Circuit → Motion → Flow → Build → Sema cards;
- a constrained orbit/section interaction for the selected scene;
- no CAD edits, model commits, dense process graph, or full code editor;
- all fidelity/evidence labels retained.

## 6. Signature interaction — the Section Ribbon

The Section Ribbon is a thin, luminous but physically restrained plane that moves along the vehicle's longitudinal, lateral, or vertical axis.

As it crosses geometry, it reveals a synchronized stack:

1. exterior coating and body panel;
2. substrate and joining features;
3. conductor/dielectric/coating layers where present;
4. conventional cable/busbar exceptions;
5. underlying battery, thermal, chassis, motor, suspension, and cabin components;
6. live scalar/vector state at the cut;
7. the manufacturing operation that created or installed each feature.

### Interaction

- Drag the ribbon directly, use a precision slider, or choose a canonical datum.
- Hover shows the next layer without changing selection.
- Click pins the cross-section and opens the layer stack in the inspector.
- `Trace source` follows the selected conductor to protection/source.
- `Trace load` follows it to controller/actuator/load.
- `Show build step` jumps to the operation that created the layer or joint.
- `Show Sema owner` opens the owning entity/model/equation span.

### Truth rules

- Cross-sections come from the sourced exterior, public reference geometry, or
  a labeled reconstructed artifact with method, uncertainty, and applicability.
- Visually exaggerated trace thickness is identified as such while canonical dimensions remain in the probe.
- The ribbon may show engineered reconstructed layers, but cannot infer an
  electrical net from geometric contact; every net remains explicitly defined.
- A gap may be completed only through a visible bounded assumption record.

## 7. Domain experiences

### 7.1 Form — premium vehicle first

The opening frame proves the demo deserves attention:

- three-quarter front view at realistic eye height;
- slow one-time camera settle, then no ambient orbit;
- pearl paint, controlled panel reflections, dark glass, detailed lamps, wheel/tire material separation, believable shut lines and stance;
- minimal copy: vehicle name, revision, evidence state, `Reveal structure`;
- no KPI cards over the body.

Presentation actions: `Reveal structure`, `Run drive`, `Guided story`. Engineering actions remain behind Workbench mode.

### 7.2 Structure — complete system atlas

The vehicle stays in place while the shell becomes translucent. A **System Atlas** filters canonical part groups:

- body and closures;
- battery and charging;
- drive units and power electronics;
- suspension, steering, brakes, wheels and tires;
- thermal and HVAC;
- HV, LV, data, sensors and actuators;
- cabin, restraints, lighting and auxiliaries;
- fasteners, seals, joints and service devices;
- manufacturing-created features.

Selecting a system dims, rather than removes, context. `Isolate` is explicit. `Explode` follows deterministic assembly relations and remains reversible.

The inspector shows part identity, revision, material, mass-property source, interfaces, BOM/MBOM, assembly operation, service path, model role, fidelity, and evidence.

### 7.3 Circuit — vehicle, panel, PCB, and net continuity

Circuit mode has semantic levels rather than arbitrary zoom:

```text
vehicle network → zone → conductor/panel → PCB → component/port
```

- High voltage: safety orange, reserved exclusively for HV state and hardware.
- Low voltage power: blue.
- Data/control: violet.
- Sensor/reference: cyan.
- Bond/shield/chassis reference: neutral graphite with a distinct pattern.
- Unknown/unclassified: hatched grey, never a plausible color.

A source-to-load trace highlights only the selected path; other nets remain contextual. Animated flow encodes canonical direction and bounded magnitude. The inspector separates schematic topology, physical route, live behavior, and manufacturing method.

PCB detail stops at supplied board/component/net fidelity. Proprietary IC internals remain opaque and visibly declared.

### 7.4 Motion — instantiate and drive

The fixed car becomes a live twin on a restrained proving-ground plane. The camera follows the vehicle only when the user starts the scenario.

Controls:

- start/pause/reset pinned scenario;
- throttle/brake/steering inputs where the scenario permits;
- speed and road/air operating condition;
- select replay, live reduced model, or an available qualified profile;
- inject one bounded fault in engineering mode.

Visuals:

- tire contact and suspension travel;
- torque path from controller to inverter, motor, driveline, and wheel;
- battery current/SoC and component heat;
- aerodynamic force vector at center of pressure;
- center of gravity/inertia reference;
- energy/power residual.

The stage never turns into a racing game. Controls exist to expose causal physical state.

### 7.5 Flow — quantitative wind tunnel

Flow mode offers one active field and optional geometry aids:

- surface pressure coefficient;
- wall shear;
- velocity magnitude slice;
- streamlines seeded by a declared set;
- coherent/vortical structures;
- wake plane;
- force and moment resultants;
- uncertainty or surrogate-error field.

The legend is always visible: quantity, SI unit, range, color map, vehicle speed, yaw, geometry revision, solver/ROM, run id, and fidelity. Use perceptually uniform sequential maps such as Viridis/Cividis and a balanced diverging map for signed pressure; do not use an unqualified rainbow merely because the references are colorful.

`Change condition` checks the active model's validity envelope. Inside the envelope, a qualified ROM/surrogate may update. Outside it, the UI offers `Queue governing CFD` or returns `Unknown`; it never reuses the nearest beautiful field silently.

### 7.6 Build — assembly rewind and robot proof

Build mode begins with the finished vehicle and rewinds to its operation graph. Users can switch between:

- product sequence;
- station/cell sequence;
- selected part's installation history;
- conventional, zonal, and CircuitFrame comparison.

Each operation card shows:

- consumed parts and process-created features;
- station, robot/human, tool, fixture and datum;
- reach/collision/trajectory evidence;
- joining/deposition/sealing/test parameters;
- expected cycle time and uncertainty;
- automation class: robot-validated, assisted, manual, failed, or unknown;
- rework and service implications.

A trajectory only receives the robot-validated mark when matching simulator evidence is loaded. A cinematic path without evidence is labeled `illustrative replay`.

The primary outcome is an honest automation ledger, not a celebratory 100% dial.

### 7.7 Sema — source-to-physics cockpit

Sema mode makes the programming language the causal center of the demonstration.

#### Three synchronized panes

1. **Program** — active Sema module, selected source span, contracts and policy. Read-only in presentation mode.
2. **Equation trace** — symbolic equation/term graph, live evaluated term values, units, residuals, constraints, and owner backend.
3. **Adaptive lifecycle** — residual regime, active/candidate models, validation status, dwell/hysteresis gates, evidence, and transition reason.

Picking a motor, battery module, conductor, body surface, airflow region, suspension link, or robot operation highlights the corresponding Sema entity and model ownership. Scrubbing the Causal Rail restores the exact source/model/parameter versions and term values for that frame.

#### Adaptive differential dynamics story

Use the real `std.adaptive_dynamics` concepts:

```text
stable
  → regime suspected
  → regime shifted
  → parameter refit or structural candidate
  → held-out validation + invariant checks
  → dwell/hysteresis gate
  → activate, reject, or safe_unknown
```

The UI displays `ModelLifecycle`, `AdaptationMode`, `RegimeStatus`, `ValidationStatus`, residual score/window, candidate training versus validation error, invariant violations, and the final `ModelTransition` reason.

An effective showcase is a change in speed/yaw or thermal/electrical regime:

- the active reduced model's residual rises;
- Sema marks the regime suspected/shifted;
- a candidate parameterization or model is proposed;
- held-out evidence and invariants either admit it or force `safe_unknown`;
- the vehicle/field view and equation trace switch together only after commit.

Do not animate a model switch unless this lifecycle really executed. A blocked switch is equally valuable because it demonstrates Sema's restraint.

#### Editing path

- First vertical: read-only source and equation trace with active-line highlighting.
- Full workbench: CodeMirror 6 backed by the existing Sema LSP/checker surface; edit creates a candidate only.
- `Check candidate` runs syntax/type/unit/contracts.
- `Assure candidate` runs the declared Silver evidence path.
- `Preview` uses a distinct visual revision.
- `Commit` remains disabled until required deterministic and approval gates pass.

No handwritten browser parser may become a second Sema grammar. Syntax, diagnostics, symbol identity, and code spans must derive from the language toolchain.

### 7.8 Evidence — artifact graph and handoff

Evidence mode answers four questions:

- What is canonical?
- What produced this value or visual?
- What remains unknown or invalidated?
- What can be exported safely?

Show a focused lineage around the selected entity/result, not the entire artifact graph at once. The export drawer lists CAD/B-rep, OpenUSD, glTF, FMI/SSP, BOM/MBOM/BOP, E/E/VSS, solver, and Sema evidence artifacts with authority, version, digest, license, fidelity, and loss report.

## 8. Causal Rail

The bottom rail is the shared temporal spine.

Tracks:

- physical time and controls;
- vehicle state;
- battery/power/thermal state;
- equations and residuals;
- adaptive model transitions;
- CFD/result availability;
- assembly operations and robot trajectories;
- candidate/revision commits;
- evidence and failures.

Only compatible clocks share one scale. Switching from drive time to manufacturing sequence changes the rail header and units visibly. A display frame never masquerades as a solver step.

Events use shapes as well as color:

- circle — observation;
- diamond — physical/control event;
- split diamond — candidate proposal;
- shield — validation gate;
- filled shield — commit/activation;
- octagon — blocked/failed;
- hollow marker — unknown/inconclusive.

## 9. Agent interaction

Do not lead with an empty chat box. The agent works from the selected object and a bounded action:

- `Reduce manual terminations`;
- `Reduce conductor mass`;
- `Improve service access`;
- `Reduce pressure drag in this region`;
- `Compare conventional and CircuitFrame routes`.

The candidate drawer shows:

1. objective and protected constraints;
2. changed parts/nets/operations/models;
3. visual geometry/topology diff;
4. required studies and current evidence;
5. Pareto tradeoffs;
6. failed and pending gates;
7. `Reject`, `Keep as candidate`, or gated `Commit`.

Natural-language rationale remains secondary to deterministic changes and evidence.

## 10. Design system

### 10.1 Color tokens

| Token | Value | Use |
| --- | --- | --- |
| `stage` | `#F3F2ED` | daylight environment and canvas surround |
| `ceramic` | `#E7E5DF` | primary panels and selected shell |
| `aluminium` | `#A7ADB0` | passive structure and borders |
| `ink` | `#111315` | primary type and deep glass |
| `muted` | `#5F676A` | secondary text |
| `line` | `#C9CCCA` | metrology hairlines and dividers |
| `hv` | `#F36C21` | high-voltage hardware/state only |
| `lv` | `#2676D9` | low-voltage power |
| `signal` | `#7654D6` | data/control networks |
| `flow` | `#18BFD0` | non-quantitative flow affordance only |
| `valid` | `#147D64` | passed evidence |
| `warn` | `#A66A00` | bounded warning/inconclusive |
| `failed` | `#B5333E` | failed/invalid |
| `unknown` | `#6E6675` | unknown/excluded |

Scientific fields use their own named color maps and legends. Status and physical-domain colors must never share meaning accidentally.

### 10.2 Typography

- **Display:** Saira Semi Condensed, restrained to vehicle name, mode title and presentation chapter.
- **Interface/body:** Instrument Sans; Inter Variable is the repository-proven fallback and may be the vertical-slice baseline.
- **Telemetry/code:** IBM Plex Mono with tabular numerals; system monospace fallback.

Self-host approved font files. No remote font dependency. Verify licenses before bundling.

### 10.3 Geometry and spacing

- 8 px base spacing; 4 px only inside dense telemetry rows.
- 1 px metrology lines, 2 px active edge.
- 2–4 px radius for instrument controls; 10–12 px only for large drawers/dialogs.
- Minimum 44 px pointer target.
- Shadows are rare; panels separate through tone, line and backdrop, not stacked floating cards.
- Numeric tables align decimals and units; units never hide in tooltips.

### 10.4 Motion

- 140–180 ms for control feedback.
- 280–420 ms for panel/mode transitions.
- 900–1,400 ms for the one-time Form → Structure reveal.
- Camera and explode motion use critically damped paths with no overshoot.
- Live animation comes from physical state; no decorative particle drift.
- Reduced-motion mode replaces camera/explode tween with dissolve/step and pauses nonessential flow animation.

## 11. Component architecture

Build domain-specific composition from small stable primitives:

- `AppShell`;
- `ModeRail`;
- `VehicleStage`;
- `StageOverlay`;
- `SectionRibbon`;
- `SystemAtlas`;
- `ContextInspector`;
- `EntityHeader`;
- `FidelityBadge`;
- `EvidenceState`;
- `QuantityLegend`;
- `PhysicsLens`;
- `EquationTrace`;
- `AdaptiveLifecycle`;
- `CausalRail`;
- `AssemblySequencer`;
- `AutomationLedger`;
- `CandidateDrawer`;
- `ArtifactLineage`;
- `ExportDrawer`;
- `CapabilityFault`.

Avoid a universal “Card” abstraction that hides semantics. A quantity legend, evidence gate, operation, and candidate are different instruments.

## 12. Client state and data contracts

### 12.1 State ownership

| State | Owner | Examples |
| --- | --- | --- |
| canonical engineering state | Sema/server | configuration, model, equations, simulation, evidence, operations |
| remote cache | TanStack Query | entity details, manifests, jobs, export status |
| live stream | Sema observation client | bounded canonical frames and transition events |
| URL/share state | router | mode, configuration, selected entity, scenario, time/frame |
| ephemeral UI | React/local store | hover, drawer state, camera gesture, pinned comparison |
| render projection | Three.js scene controller | GPU buffers, LOD, culling, interpolation, section plane |

Three.js never subscribes to arbitrary React renders at frame cadence. A dedicated scene controller consumes immutable manifest/frame deltas and exposes bounded selection/performance snapshots through `useSyncExternalStore` or an equivalent narrow adapter.

### 12.2 Vertical-slice interface set

Freeze these interfaces before whole-vehicle expansion:

- `VehicleSceneManifestV1` — layers, LODs, canonical entity mappings, materials, bounds, digests;
- `VehicleObservationV1` — ids/versions/clocks, transforms, physical/electrical/thermal state, residuals, fidelity;
- `EntityInspectionV1` — part, interfaces, nets, model/equation owner, operation, evidence, artifacts;
- `PhysicsFieldRefV1` — quantity, units, range, map, geometry/condition/model/run, binary slices, validity;
- `EquationTraceV1` — source span, equation/parameter versions, term values, units, residuals, constraints, owner;
- `AdaptiveTransitionV1` — lifecycle/regime/adaptation/status, candidate metrics, dwell/hysteresis, reason, evidence;
- `AssemblyStepV1` — operation, parts/features, resources, trajectory, clock, automation class, evidence;
- `CandidatePreviewV1` — base revision, bounded delta, objectives, constraints, affected artifacts, gate results;
- `EvidenceSummaryV1` — class, assumptions, validity, uncertainty, positive/negative evidence, provenance;
- `CapabilityStatusV1` — available versus qualified profiles and typed blockers.

Large geometry and fields remain digest-addressed binary assets. JSON carries bounded control/metadata, not hot-loop arrays.

## 13. Proven web and engineering stack

Reuse current repository and industry interfaces before adding dependencies.

| Concern | Selected approach | Why |
| --- | --- | --- |
| Application shell | React 19 + TypeScript + Vite | already used and locked in `control/plane/package.json`; mature component, build and browser tooling |
| Routing/shareable state | React Router | already present; enables deep links to configuration/mode/entity/frame |
| Remote state/jobs | TanStack Query | already present; cache, cancellation, invalidation and typed failure paths |
| 3D presentation | direct Three.js scene controller | already proven in the biological viewer; predictable GPU lifetime and no React render loop at frame cadence |
| Browser baseline | WebGL2 | existing qualified path; widest stable support |
| Optional renderer | Three.js WebGPU profile | qualify separately; never required for baseline or silently selected |
| Runtime geometry | glTF/GLB with Meshopt and KTX2/BasisU where qualified | standardized web delivery and existing Three loaders |
| Scene composition | OpenUSD outside the browser | mature large-scene composition; converted to web assets before delivery |
| CAD authority | selected native CAD/B-rep with STEP/JT adapter | browser meshes never become manufacturing geometry |
| Live transport | HTTP for queries/mutations/assets plus bounded WebSocket observation stream | mature, inspectable, supports binary frame payloads and backpressure |
| Source view/edit | existing CodeMirror 6 component pattern; Sema LSP/check/assure bridge for full workbench | avoids Monaco duplication and avoids a second Sema parser |
| Engineering timeline | same canonical stream to Rerun; focused web rail for the demo | reuse proven scientific debugging rather than rebuild every engineering plot |
| CFD preparation | governing solver/ParaView or VTK pipeline outside browser; compact fields/streamlines in Three.js | no browser CFD solver or second mesh-processing stack |
| Dynamics/battery/E/E | Project Chrono, PyBaMM, circuit engine and FMI/SSP behind Sema | mature bounded kernels; Sema retains semantics/evidence |
| Robot evidence | Isaac Sim open profile; Tecnomatix enterprise adapter | reuse robot/cell simulation rather than animate feasibility by hand |
| Accessibility | semantic HTML, existing `useReducedMotion`, ErrorBoundary, Modal, Toast patterns | reuse repository behavior and browser primitives |
| Verification | TypeScript, Vitest for pure UI behavior, Playwright/browser profiling for the real journey | existing repository stack; final proof remains the driven experience |
| Observability | existing OpenTelemetry browser pattern with content-safe metrics | measure latency/failure without exporting customer geometry or values |

### Do not adopt initially

- React Three Fiber: it adds another scene lifecycle without solving a current problem; direct Three is already proven locally.
- A large generic design system: it would fight the automotive instrument identity. Use accessible primitives and project tokens.
- Monaco: CodeMirror 6 and Sema's own language services cover the need at lower bundle/lifecycle cost.
- Browser OpenUSD/CAD/CFD/FEA solvers: preprocess or run them in qualified native services.
- A second client state framework: Sema/server, TanStack Query, URL state, local React state, and the scene controller already have clear ownership.
- Custom charting for full engineering analysis: use Rerun and established engineering artifacts; add one proven lightweight plotting library only if the focused Causal Rail cannot meet measured needs.

Versions are pinned from the repository lockfiles at implementation start. Upgrade is a separate compatibility decision, not part of the concept.

## 14. First vertical slice — `circuitframe_ui_vertical_v1`

The first slice is intentionally complete across interfaces and intentionally narrow in vehicle breadth.

### 14.1 Physical content

- one attributed CC BY Model Y exterior and coherent reconstructed skateboard context;
- one canonical floor/side-sill structural-electronics panel;
- one source/protection boundary;
- one zone-controller PCB with representative components/ports;
- one low-voltage/data path and one HV battery → protection → inverter → motor → wheel path;
- one battery pack, one drive unit, one wheel/suspension corner and declared simplified context;
- one fixed driving scenario;
- one governing/precomputed aero case plus one admitted reduced response or an explicit unavailable state;
- one six-to-ten-step robot placement/join/test/seal sequence;
- one Sema adaptive transition that really activates, rejects, or returns `safe_unknown`.

Everything outside the slice remains visibly `context`, `illustrative`, `unknown`, or `excluded`. The exterior can be presentation quality; it cannot imply complete internals.

### 14.2 UI content

The vertical implements the complete shell and these connected actions:

1. Form: reveal the finished vehicle.
2. Structure: drag the Section Ribbon through the selected panel and powertrain context.
3. Circuit: trace source → protection → panel/PCB → inverter/motor/load.
4. Motion: run/pause/scrub the fixed drive scenario.
5. Flow: inspect one pressure/velocity/streamline result with a truthful legend.
6. Build: replay the selected panel/controller assembly and show automation evidence.
7. Sema: pick the same entities and inspect active source/equations/terms/adaptive decision.
8. Evidence: inspect lineage and export the slice manifest.

### 14.3 Architecture purpose

The slice must refine and then freeze:

- identity mapping CAD/B-rep → USD/glTF → scene pick → Sema entity;
- observation, field, equation, adaptive transition, operation and evidence schemas;
- live/backpressure/reconnect behavior;
- direct Three scene-controller boundary;
- React/query/router state ownership;
- section/explode/selection semantics;
- fidelity and unknown-state language;
- progressive asset partitioning and browser budgets;
- Sema edit/check/assure/preview/commit interface, even if editing remains read-only in the first slice.

Do not add the rest of the vehicle until this boundary survives user and performance evaluation without an architecture rewrite.

### 14.4 Refinement loop

```text
build one real causal slice
  → drive the eight-step journey in browser
  → observe executive and engineer task failures
  → inspect frame/pick/load/reconnect/fidelity evidence
  → repair interaction or contract at the source
  → rerun direct backend and browser proof
  → freeze V1 interfaces
  → expand subsystem breadth
```

The loop is bounded to the named tasks and acceptance metrics. Visual taste changes may adjust tokens/layout; identity, authority, clock, evidence, and commit invariants cannot be waived by preference testing.

### 14.5 Vertical acceptance

- A first-time viewer identifies configuration, live/precomputed status, and selected entity without instruction.
- An engineer traces battery energy/control to wheel response and sees units, owner, time and evidence at each hop.
- The Section Ribbon resolves canonical material/conductor layers and the creating assembly operation.
- Motion is caused by the pinned live/replayed model, not a detached animation.
- Flow mode identifies exact geometry, condition, run, quantity, unit and fidelity.
- Build mode distinguishes validated trajectory from illustrative replay and counts manual/unknown work.
- Sema mode explains one real adaptive decision through residual, candidate, validation, invariant, dwell/hysteresis and transition reason.
- Sema, Rerun and web selection agree on entity, state version, physical time and evidence.
- Form → Evidence completes at the declared 60 fps/30 fps floor, 20 Hz observation and 100 ms p95 pick/control profile or remains red with measured evidence.
- Keyboard, reduced motion, non-color status and 200% zoom complete the same slice.
- Viewer loss or stale/corrupt data never changes canonical simulation state.

## 15. Expansion after the vertical

Once V1 interfaces pass, expand without replacing the shell:

1. **Complete product structure:** body, closures, glazing, interior/restraints, chassis, suspension/steering/brakes, wheels/tires, thermal/HVAC, lighting, auxiliaries, fasteners, seals and service devices.
2. **Complete electrical architecture:** every declared HV/LV/data/sensor/actuator net, panel, conductor, connector, protection, controller, PCB boundary and explicit exclusion.
3. **Full dynamic composition:** admitted vehicle, battery, motor/inverter, electrical, thermal and aero models under FMI/SSP or matching adapters.
4. **Full high-fidelity evidence:** governing CFD and selected structural/thermal cases with qualified ROMs and OOD refusal.
5. **Complete manufacturing graph:** every part/process feature, operation, station, tool, fixture, robot/manual/unknown class, inspection, rework and service path.
6. **Agentic design loop:** bounded panel/zone alternatives first, then independently admitted patterns across the vehicle.
7. **Engineering handoff:** reconcile CAD/scene, BOM/MBOM/BOP, E/E/VSS, FMI/SSP, solver and evidence artifacts.

Each expansion adds data packs and mode depth through frozen interfaces. A subsystem requiring a contract change returns to the vertical-slice review rather than adding an undocumented parallel convention.

## 16. Empty, loading, stale and failure states

- **Asset loading:** show coarse canonical silhouette and named layer progress; never an unrelated spinner over a blank page.
- **Solver job running:** retain last accepted result, label it stale for the new revision, and show exact queued condition/profile.
- **Field unavailable:** keep vehicle visible; state which study/model is absent and offer the permitted next action.
- **Surrogate OOD:** remove the technical field, retain operating context, show validity breach and `Queue governing CFD` if authorized.
- **Sema candidate blocked:** keep canonical state; show the failed contract/evidence and selected safe action.
- **Observation reconnect:** freeze at the last frame with age increasing; never interpolate indefinitely.
- **Unsupported renderer:** load the non-3D system/evidence view and explain the qualified browser path.
- **Unknown component:** render its supplied geometry neutrally with explicit unknown model/interface status; do not invent internals.

## 17. Accessibility and input

- All controls reachable in logical keyboard order with visible focus.
- Mode, fidelity, status and field meaning never depend on color alone.
- Every canvas action has a list/inspector equivalent.
- Selected 3D entity is announced by canonical name and state; rapid live values use opt-in announcements, not a noisy live region.
- Section and timeline controls support keys and direct numeric entry.
- Quantity legends meet contrast requirements and expose textual min/max/current values.
- Presentation narration and videos include captions/transcripts.
- Reduced motion removes nonessential camera/field animation while retaining state changes.
- At 200% zoom, vehicle stage, active control and selected evidence remain reachable without two-dimensional page scrolling.

## 18. Measurement and acceptance

### Experience

- Users can distinguish live reduced, surrogate, governing-solver, derived and illustrative states.
- Executive journey completes without opening an engineering-only panel.
- Engineering journey reaches source artifact/equation/operation from a picked entity in at most three explicit actions.
- No mode loses selection, revision or causal time without stating why.
- Originality and exterior quality pass design review against the intent—not geometry—of the supplied references.

### Runtime

- Measure frame p50/p95/p99, pick and control latency, source-frame age, dropped/coalesced frames, GPU/CPU memory, uploads, layer load, shader compilation and device loss.
- Baseline remains WebGL2; WebGPU is a separate evidence profile.
- Progressive exterior interaction does not await detailed fasteners, PCB, CFD, or factory layers.
- Observation and display cadence remain distinct and visible.

### Truthfulness

- Every visual primitive and quantity maps to identity, source frame/artifact, fidelity and evidence.
- No browser-derived physical value returns to Sema as canonical state.
- No animated conductor, streamline, robot path or equation switch receives an evidence class it did not earn.
- Missing capability fails visibly without a silent substitute.

## 19. Non-goals

- a generic digital-twin dashboard;
- a racing game;
- a browser CAD/CFD/FEA/robot solver;
- a chat-first agent shell;
- a second Sema compiler, parser, equation engine or model lifecycle in TypeScript;
- a cinematic car unrelated to the engineering configuration;
- simultaneous display of every field and metric;
- hiding conventional wires, connectors, manual operations or unknowns to make the concept look complete;
- implementing whole-vehicle breadth before the first vertical freezes the UI, architecture and interfaces.
