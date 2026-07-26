# CircuitFrame EV Digital Twin — Product and Engineering Specification

**Status:** evidence-aware Model Y reconstruction approved; attributed community-exterior ingestion is implemented, while source-resolved internals and final engineering evidence remain open.  
**Audience:** Magna Austria vehicle engineering, advanced engineering, virtual development, manufacturing engineering, and executive stakeholders.  
**Source:** the user brief in `REQUIREMENTS.md`, image intent in `references/IMAGE-MANIFEST.md`, and evidence in `RESEARCH.md`.
**Experience design:** `UX-DESIGN.md` turns these requirements into the web interaction, component, data-contract, framework, and first-vertical design.

This specification uses **must** for a demo exit gate, **should** for a strong default, and **may** for optional capability. It does not claim Magna or Tesla sponsorship, OEM CAD equivalence, production feasibility, safety compliance, homologation, or exactness for reconstructed details.

## 1. Product thesis

Build one evidence-aware reconstruction of a premium production electric vehicle as a connected product-and-production digital twin. Preserve a reconstructed conventional configuration and derive a CircuitFrame configuration from the same identities, changing only explicitly modeled electrical routing, panel, PCB, protection, joining, and process features. The experience must let a viewer move continuously from the photoreal finished vehicle to the complete declared architecture, energize the car, drive a declared scenario, inspect live state, reveal aerodynamic evidence, replay a robot assembly sequence, and export the linked reconstruction package.

The research hypothesis is sharper than “automate a conventional factory”:

> If the vehicle is redesigned around zonal electronics, structural electronic panels, accessible datum features, robot-compatible joining, and serviceable modules, how much manual harness and final-assembly work can be removed without violating electrical, thermal, EMC, crash, corrosion, ingress, repair, recycling, or functional-safety constraints?

The system must compare designs and measure the answer. It must not hardcode “zero people” as a success result.

## 2. Reality corrections that are part of the brief

1. **The body is not one energized PCB.** Conductive body metal cannot silently become the universal power, signal, or return path. The credible concept uses insulated conductor layers, flat/flexible circuits, printed short links, busbars, local controllers, conventional shielded conductors where required, and explicit chassis bonding/grounding rules.
2. **Visual completeness is not engineering completeness.** A beautiful mesh, exploded animation, or glowing trace proves no connectivity, manufacturability, or physical behavior.
3. **The browser is not the high-fidelity solver.** Production CFD, FEA/crash, battery electrochemistry, EMC, and robot planning run in qualified tools. The browser renders canonical live state, reduced models, qualified surrogates, or precomputed evidence with an explicit fidelity label.
4. **Real time has named contracts.** Viewer refresh, control response, reduced-model execution, canonical state publication, surrogate inference, and offline solver turnaround are separate metrics.
5. **A digital demo is not homologation.** Encoded requirements and passing simulations are review evidence, not certification or production release.
6. **Sema is the semantic and evidence authority, not a replacement CAD/CAE suite.** Mature tools retain ownership of their bounded kernels and native artifacts.

## 3. Goals

### G1 — Premium reconstructed vehicle presence

Reconstruct one legally usable Tesla Model Y–class vehicle from a rights-compatible exterior mesh, factory/SOP/date-pinned public Tesla references, and explicit engineered gap completion. The selected research profile targets Model Y SOP3, Berlin, non-structural pack (2022-01-06 through 2024-05-06). The exterior source is not revision-certified, so every mismatch or inferred detail remains visible in provenance. Remove Tesla logos and do not imply OEM endorsement.

### G2 — One canonical connected vehicle

Represent body, chassis, battery, powertrain, E/E, thermal, interior, closures, glazing, lighting, wheels/tires, suspension, steering, braking, fasteners, seals, interfaces, and manufacturing operations as one versioned configuration with stable identities.

### G3 — CircuitFrame research vehicle

Model and compare conventional harness, zonal harness, protected flat/flexible conductors, structural-electronics panels, printed local interconnects, and conventional busbar/shielded-cable exceptions. Make every net, termination, isolation boundary, current path, data link, and safety exception inspectable.

### G4 — Robot-first product architecture

Design assembly access, datums, grasp points, joining direction, tool clearance, in-line testing, sealing, coating, and replacement around autonomous cells. Quantify collision, reach, cycle time, tool changes, manual operations, and reasons a human remains required.

### G5 — Executable driving twin

Instantiate the selected configuration into a bounded vehicle-dynamics, powertrain, battery, E/E, and thermal co-simulation. Inputs must produce causal state changes rather than a prerecorded dashboard animation.

### G6 — Multi-physics evidence

Bind dynamics, aerodynamic, battery, thermal, structural, electrical, and manufacturing results to the exact geometry/configuration, operating condition, solver profile, inputs, and evidence class that produced them.

### G7 — Agentic but governed engineering

Use agents to propose bounded topology, packaging, conductor, and assembly alternatives; deterministic tools and contracts must validate every candidate before activation. The system must preserve rejected candidates and reasons.

### G8 — Engineering interoperability

Export linked CAD/scene, behavior, electrical, BOM, assembly/process, solver, and evidence artifacts without pretending that one file format can represent all of them.

### G9 — Executive clarity

The first five minutes must tell a coherent story: desirable car → hidden architecture → energized function → dynamic proof → aero evidence → autonomous build → exportable engineering record.

## 4. Audience and principal user journeys

- **Executive/partner:** understand the thesis, evidence status, quantified automation result, and next pilot decision without navigating a CAE tool.
- **Vehicle architect:** inspect subsystem ownership, interfaces, mass, packaging, assumptions, and configuration changes.
- **E/E engineer:** trace power/data from source through zones, conductors, protection, endpoints, faults, and service isolation.
- **Manufacturing engineer:** replay sequence, inspect operation precedence, reach, collision, tooling, in-line verification, cycle time, and manual exceptions.
- **Simulation engineer:** inspect solver provenance, boundary conditions, mesh/model versions, convergence, uncertainty, and direct-oracle comparison.
- **Designer:** review exterior/interior quality while preserving engineering identity across presentation LODs.

## 5. Canonical demonstration vehicle

The initial named configuration is `circuitframe_gt_01`:

- original five-door premium fastback/crossover proportions;
- fully electric skateboard architecture;
- underfloor battery and front/rear drive-unit packaging as configurable choices;
- declared high-voltage traction and low-voltage auxiliary networks;
- four-zone E/E baseline plus a conventional-harness comparison;
- selected structural-electronics panels with insulated conductor layers, local controllers, service boundaries, and conventional safety-critical cable/busbar exceptions;
- robot-oriented body/closure/module joining and in-line electrical test sequence;
- one premium light-stage material/finish configuration and one engineering cutaway configuration.

All dimensions, voltages, powers, capacities, masses, drag values, ranges, and cycle times begin as `illustrative` until a versioned model and evidence promote them. The working configuration name is not a production model name.

## 6. Completeness contract

A model must declare one level; the UI must display it.

| Level | Meaning | Permitted claim |
| --- | --- | --- |
| `visual_concept` | Exterior/interior presentation geometry; incomplete systems allowed | Design visualization only |
| `system_connected` | Every required subsystem exists; all declared interfaces, ports, nets, flows, and control signals terminate or have an explicit exclusion | Connected architecture demo |
| `engineering_demo_complete` | All in-scope part instances have geometry/metadata, BOM membership, material/mass source, interfaces, assembly operation, service path, and linked simulation role; all gates in §17 pass | Complete for the declared demo granularity |
| `manufacturing_release_candidate` | Native CAD/PMI/tolerances, validated processes, supplier/part release, safety cases, compliance evidence, and production sign-off | Outside this demo until separately approved |

The final demo must reach `engineering_demo_complete` for `circuitframe_gt_01`. It must never label itself production-complete or homologated.

“Every part” means every item in the declared product-breakdown structure at the demo granularity. Semiconductor die internals, proprietary supplier internals, material microstructure, and fastener subfeatures are opaque only when represented by an explicit qualified component model and exclusion record. There may be no unexplained geometry, unowned interface, dangling required port, unassigned part, or invisible assembly operation.

## 7. Product and configuration requirements

- **CF-001:** Every run must identify configuration, revision, scenario, run, state, artifact graph, and evidence manifest versions.
- **CF-002:** `PartDefinition` and `PartInstance` must be distinct; repeated instances must share definition identity without losing instance transform, serial, zone, or operation identity.
- **CF-003:** The product-breakdown structure must include body-in-white, closures, glazing, exterior, interior/restraints, lighting, chassis, suspension, steering, brakes, wheels/tires, drive units, inverters, battery, charge system, thermal/HVAC, HV/LV E/E, controllers, sensors, trim, seals, fasteners, fluids, labels, and service/safety devices or explicit exclusions.
- **CF-004:** Every part instance must declare parent assembly, transform, material, mass-property source, geometry artifact, interfaces, BOM item, lifecycle state, and provenance.
- **CF-005:** Every interface must be typed as mechanical joint, datum, electrical power, electrical signal, network, thermal, fluid, optical/wireless, software, or service access.
- **CF-006:** Product, manufacturing, and service breakdowns must cross-reference the same canonical part identities.
- **CF-007:** Configuration deltas must be transactional and preserve prior revisions; a candidate cannot mutate the active vehicle until validation commits it.
- **CF-008:** Dimensions, units, coordinate frames, handedness, clocks, and tolerances must be explicit at every tool boundary.
- **CF-009:** A subsystem omitted for demo scope must have owner, reason, affected claims, and visible `unknown` or `excluded` state.
- **CF-010:** Mass, center of gravity, material totals, cost placeholders, and energy capacity must reconcile from children to whole vehicle within declared tolerances.

## 8. Geometry, CAD, and scene requirements

- **GE-001:** Manufacturing geometry must originate as parametric/native CAD or a validated B-rep, never from the browser mesh.
- **GE-002:** CAD assemblies must preserve stable part identities, hierarchy, names, materials, transforms, assembly constraints, and available PMI.
- **GE-003:** Geometry validation must check invalid solids, open shells where solids are required, self-intersection, duplicate parts, impossible thickness, interference, required clearances, and mass-property drift.
- **GE-004:** The render pipeline must derive OpenUSD and glTF/GLB LODs from the approved geometry revision and preserve `PartInstanceId` through every representation.
- **GE-005:** OpenUSD is the composed scene/manufacturing-twin layer; it must not be presented as the authoritative CAD B-rep.
- **GE-006:** glTF/GLB is the optimized browser-delivery layer; it must not be used to regenerate manufacturing geometry.
- **GE-007:** Each part must support assembled, isolated, exploded, translucent-shell, system-highlight, and section-cut projection where geometrically meaningful.
- **GE-008:** Exploded transforms must be deterministic, collision-aware, reversible, and visual-only unless committed through the engineering edit path.
- **GE-009:** Original Class-A-like exterior surfaces and PBR materials must pass a design review for silhouette, stance, reflections, gaps, lamps, glazing, wheels, and interior visibility.
- **GE-010:** The project must retain a rights/license manifest for every geometry, material, texture, HDRI, font, and reference asset.

## 9. Electrical, electronic, and structural-electronics requirements

- **EE-001:** The electrical model must contain sources, rails, protection, contactors, service disconnects, conductors, connectors/terminations, zones, ECUs, sensors, actuators, loads, buses, and grounded/bonded elements at declared granularity.
- **EE-002:** Every required pin/port must connect to exactly the permitted number and type of nets or carry an explicit unused/excluded state.
- **EE-003:** A conductor segment must declare endpoints, path geometry, conductor/insulator material, cross-section, length, resistance/impedance model, voltage/current class, temperature limit, shielding, redundancy, isolation, zone, and manufacturing method.
- **EE-004:** A `StructuralElectronicPanel` must declare substrate, conductive layers, dielectric/barrier layers, vias/joints, terminals, coatings, bend/strain limits, environmental protection, replaceable boundary, and inspection/test method.
- **EE-005:** The chassis/body may not silently carry traction power or safety-critical return current. Every bonding, shielding, reference, or return use must be explicit and reviewed.
- **EE-006:** High-voltage, low-voltage, data, sensing, and RF/antenna paths must remain typed and visually distinguishable.
- **EE-007:** Conventional cables, shielded pairs, optical links, busbars, and connectors remain valid where current, isolation, EMC, crash, service, or supplier constraints defeat printing or embedding.
- **EE-008:** PCB views must preserve board, component, connector, functional-block, and net identity. Supplier chips may remain opaque components; the UI may not invent die-level circuits.
- **EE-009:** The system must compute or import continuity, voltage drop, current, loss, protection state, isolation state, and selected fault response for the active network.
- **EE-010:** Fault injection must be bounded and typed: open, short, overcurrent, isolation loss, overtemperature, communication loss, and controller unavailable.
- **EE-011:** VSS-compatible signal semantics should cover externally observable vehicle state; project-specific extensions must be namespaced and versioned.
- **EE-012:** AUTOSAR mappings may be exported when an approved enterprise profile is available; no unsupported AUTOSAR-compliance claim is permitted.
- **EE-013:** Conventional, zonal, and CircuitFrame alternatives must be comparable on conductor mass/length, connector count, termination count, estimated loss, manual operations, service operations, and unresolved safety constraints.

## 10. Battery, powertrain, dynamics, and thermal requirements

- **DY-001:** The vehicle-dynamics model must include body mass/inertia, suspension, steering, tires, brakes, driveline, actuators, road/contact, aerodynamic loads, and driver/control inputs at declared fidelity.
- **DY-002:** Battery state must include at least state of charge, terminal voltage/current, power, selected temperatures, limits, and provenance of the active reduced or high-fidelity model.
- **DY-003:** Drive units/inverters must expose torque request, achieved torque, speed, electrical power, mechanical power, losses, and limiting state at declared fidelity.
- **DY-004:** Energy and power must reconcile across battery, inverter, motor, auxiliaries, thermal loads, regenerative braking, and vehicle motion within a declared residual.
- **DY-005:** Thermal paths must connect heat sources, coolant/air loops, heat exchangers, cabin/HVAC loads, and limits at the chosen granularity.
- **DY-006:** The interactive driving model must execute causally from controls; prerecorded wheel rotation or dashboard numbers cannot satisfy the gate.
- **DY-007:** Physical time, integration step, controller tick, co-simulation macro step, observation time, display frame, and wall time must remain distinct.
- **DY-008:** Each co-simulation variable must have owner, unit, causality, clock, interpolation/hold rule, validity, and stale-data behavior.
- **DY-009:** A solver may own a physical quantity or term only once. Coupling must not double-count aerodynamic drag, tire forces, heat, electrical loss, or control logic.
- **DY-010:** The first drive evidence must include acceleration/braking, constant-speed energy use, steering response, and one fault/limit transition under pinned initial conditions.

## 11. Aerodynamics, structures, and high-fidelity studies

- **MP-001:** Every CFD result must identify geometry revision, ride height, wheel treatment, domain, mesh, turbulence model, boundary conditions, speed, yaw, convergence evidence, solver/version, and output digest.
- **MP-002:** Surface pressure, wall shear, velocity, streamlines, vortical structures, drag/lift coefficients, and uncertainty must be separately labeled; decorative flow must use `illustrative` fidelity.
- **MP-003:** Interactive aero may use a qualified reduced model or surrogate only inside its validated geometry/condition envelope and must expose nearest validation distance or equivalent OOD status.
- **MP-004:** New out-of-envelope geometry or conditions must submit an asynchronous solver job or return `unknown`; they cannot reuse the nearest attractive field silently.
- **MP-005:** Structural analyses must bind load case, contacts/joints, material cards, mesh, boundary conditions, solver, convergence, and safety-factor interpretation to the exact part revision.
- **MP-006:** Crash, durability, EMC, corrosion, ingress, and thermal-runaway visuals must remain `illustrative` or `unknown` until a qualified study exists; the demo does not imply certification.
- **MP-007:** High-fidelity field assets must map back to canonical part/surface/volume identities and support unit-aware probes.

## 12. Manufacturing and robotic-assembly requirements

- **MF-001:** Every in-scope part must be consumed by at least one bounded `AssemblyOperation`; consumables and process-created features must also be represented.
- **MF-002:** The process graph must encode precedence, station, resource, robot, tool, fixture, grasp, datum, approach/retreat, joining parameters, inspection, rework, and expected cycle time.
- **MF-003:** The candidate CircuitFrame sequence must cover substrate/body formation, conductor deposition or placement, insulation/cure, module/PCB placement, joints/terminations, in-line continuity/isolation test, sealing/encapsulation, closure/panel installation, coating/paint, calibration, and end-of-line test where applicable.
- **MF-004:** Robot paths must be checked for reach, singularity, self/environment collision, payload, speed/acceleration, tool clearance, cable management, part stability, and operation tolerances in a qualified simulator.
- **MF-005:** Multi-robot operations must model shared space, interlocks, handoffs, deadlock, and collision-free timing.
- **MF-006:** A visual assembly animation may replay validated trajectories but cannot be labeled robot-feasible unless the trajectory, cell, tool, fixture, and collision evidence match.
- **MF-007:** The automation score must report total operations, robot-validated operations, assisted operations, manual operations, unknown operations, cycle-time contribution, and reason codes.
- **MF-008:** No operation may disappear to achieve a 100% score. Unmodeled fastening, sealing, inspection, cable routing, paint, calibration, rework, or service work remains visible as `unknown`.
- **MF-009:** The system must compare the conventional and CircuitFrame process variants on operation count, manual touches, connector/termination count, path/cycle time, tooling, energy, scrap/rework assumptions, and unresolved risks.
- **MF-010:** Serviceability must be treated as a manufacturing constraint: diagnostics, isolation, module replacement, damaged-conductor repair, panel removal, and end-of-life separation must have explicit operations.

## 13. Agentic design and discovery requirements

- **AG-001:** An agent must operate on a bounded `DesignIntent` containing objectives, variables, constraints, protected invariants, allowed tools, resource budget, iteration limit, stop conditions, and approval policy.
- **AG-002:** Agents may propose geometry parameters, zone placement, conductor topology, material/process choice, module packaging, and operation sequence; they may not directly release or activate them.
- **AG-003:** Candidate construction must be deterministic from the accepted proposal and pinned inputs; invalid geometry, nets, units, constraints, or resources fail before solver execution.
- **AG-004:** Every candidate follows `propose → build → preflight → simulate → verify → compare → approve/reject → commit`.
- **AG-005:** The optimizer must preserve a Pareto set rather than collapse safety, mass, cost, automation, energy, serviceability, and aesthetics into an unexplained scalar.
- **AG-006:** Surrogate ranking cannot replace validation of a promoted candidate with the governing solver/profile.
- **AG-007:** Every proposal, rejection, solver result, review, and commit must retain lineage and causal input prefix.
- **AG-008:** A language model's explanation or confidence cannot promote evidence class, waive a constraint, invent a material property, or authorize a safety-relevant change.
- **AG-009:** “Novel in this bounded search,” “potentially patentable,” “simulation-correlated,” and “production-feasible” are distinct claims; only the first is available without external review.

## 14. Visualization and interaction requirements

- **UX-001:** One selected configuration must drive exterior, cutaway, exploded, circuit, dynamics, aero, thermal, robot, BOM, and export views; separate decorative cars are prohibited.
- **UX-002:** The signature interaction is a movable **section ribbon** that travels through the car. It reveals, in the same spatial frame, material stack, conductor layers, current/signal flow, thermal state, underlying parts, and the operation that created each feature.
- **UX-003:** The opening hero must be the live vehicle, not a dashboard or marketing carousel. A single action transitions the finished surface into the translucent CircuitFrame architecture.
- **UX-004:** View modes must include finished exterior, translucent shell, subsystem isolation, deterministic exploded assembly, E/E trace, energized drive, aero streamlines/field slices, thermal field, and robot cell replay.
- **UX-005:** Picking any canonical item must reveal identity, definition/revision, material/mass, interfaces, nets/signals, owning models, live values, assembly/service operations, assumptions, evidence class, and linked artifacts.
- **UX-006:** Fidelity is always visible as `canonical`, `derived`, `interpolated`, `illustrative`, `unknown`, or `excluded`; visual polish cannot hide status.
- **UX-007:** CFD legends must show quantity, SI unit, range, operating condition, frame/result id, solver/surrogate, and fidelity.
- **UX-008:** Circuit flow animation must derive from canonical current/signal state and preserve direction, magnitude scale, and timestamp. Decorative pulses must be labeled illustrative.
- **UX-009:** Timeline scrubbing must restore vehicle state, controls, equations/model versions, fields, operations, and evidence to one causal frame.
- **UX-010:** Edits occur in a visually distinct preview and commit only after validation; rejected edits leave canonical state unchanged.
- **UX-011:** A presentation mode must hide engineering density without dropping fidelity labels; an engineering mode must expose provenance, residuals, bounds, and failures.
- **UX-012:** Keyboard navigation, visible focus, screen-reader labels for controls/status, captions/transcripts, non-color status encodings, reduced-motion behavior, and a non-3D data fallback are required.
- **UX-013:** The viewer must distinguish sourced, derived, literature-calibrated, and engineered-assumption content. Missing details may be reconstructed with bounded assumptions, but may not be presented as OEM-exact or production-validated.
- **UX-014:** The design must remain usable from a 13-inch laptop through a large presentation display; mobile may provide a guided read-only story rather than full engineering controls.

### 14.1 Visual design direction

The interface should feel like a premium daylight wind tunnel and body-in-white inspection bay, not a generic black “AI dashboard.”

- **Palette:** Ceramic Pearl `#E7E5DF`, Pressed Aluminum `#A7ADB0`, Carbon Ink `#111315`, High-Voltage Orange `#F36C21`, Flow Cyan `#18BFD0`, Pressure Magenta `#E54887`.
- **Typography:** a licensed condensed engineering display face (initial candidate: Saira Semi Condensed), a calm UI text face (Instrument Sans), and a tabular telemetry face (IBM Plex Mono); exact font files require license review.
- **Layout:** full-bleed vehicle stage; slim left mode rail; right contextual inspector; bottom causal timeline; evidence/status integrated into the viewport rather than detached KPI cards.
- **Motion:** one orchestrated transformation—surface → translucent body → conductor/material layers—plus physically meaningful part/field motion. Avoid ambient floating widgets and decorative particle noise.
- **Aesthetic risk:** use a predominantly bright, reflective inspection environment for the hero rather than the expected dark cyberpunk scene. Dark mode remains optional for engineering work.

## 15. Interoperability and export requirements

- **EX-001:** Export must be a versioned bundle, not a single “universal” file.
- **EX-002:** The bundle must include, where supported, STEP AP242 and/or JT engineering geometry, native CAD/PLM references, OpenUSD scene, glTF/GLB browser assets, FMI 3.0 FMUs, SSP 2.0 system structure, BOM/MBOM/process graph, E/E netlist, VSS catalog, solver artifacts, and Sema evidence manifest.
- **EX-003:** Each exported artifact must identify configuration/revision, schema/version, units/frames, source digest, generator/tool version, license, fidelity, and evidence class.
- **EX-004:** Round-trip tests must prove the fields actually preserved by each selected CAD/PLM adapter. Unsupported PMI, constraints, attributes, or identities must be reported, not assumed.
- **EX-005:** BOM quantities, part identities, transforms, net endpoints, FMU variables, and process references must reconcile across exports.
- **EX-006:** A receiving tool must be able to determine which artifact is authoritative for geometry, behavior, scene, electrical topology, manufacturing process, and evidence.
- **EX-007:** Export policy must exclude unlicensed assets, confidential supplier data, and unapproved safety/security artifacts.

## 16. Evidence, performance, reliability, and safety requirements

- **EV-001:** Result classes are `validated`, `correlated`, `calibrated`, `exploratory`, `illustrative`, `unknown`, `invalid`, and `failed`; only deterministic gates promote them.
- **EV-002:** Every result must expose assumptions, validity region, uncertainty/error, operating conditions, source configuration, solver/model/version, hardware profile where relevant, and artifact hashes.
- **EV-003:** Direct use of a pinned backend on the same inputs/profile is the adapter oracle. Cross-tool or experimental correlation is recorded separately.
- **EV-004:** Missing license, engine, model, dataset, hardware, convergence, reference, or safety approval produces typed blocked/unknown state; there is no silent fallback.
- **EV-005:** All loops, job queues, scene caches, part counts, output sizes, solver steps, agent candidates, and retries must have explicit bounds.
- **EV-006:** High-fidelity jobs must be isolated, cancellable, checkpointed where supported, resource-preflighted, and recoverable without promoting partial output.
- **EV-007:** Native/project-owned kernels use bulk typed buffers; per-step JSON or object reconstruction across language boundaries is prohibited.
- **EV-008:** Browser rendering must not calculate canonical physics, electrical state, evidence class, model selection, or assembly feasibility.
- **EV-009:** Qualified desktop presentation target: 60 fps at the declared hero scene with 95% of measured frames at or below 16.7 ms, never below 30 fps during the scripted journey; pick/inspect response at most 100 ms p95; control-to-visible-state at most 100 ms p95 when the local reduced model is active.
- **EV-010:** Canonical observation publication targets at least 20 Hz for interactive driving; display interpolation to 60 Hz must expose bounding source-frame ids and age.
- **EV-011:** Asset streaming must be progressive and bounded by an explicit scene/profile manifest. Initial exterior interaction should not wait for every fastener, field, or manufacturing cell asset.
- **EV-012:** Reduced/surrogate evaluation must publish p50/p95 latency, throughput, memory, transfer volume, error against held-out governing-solver cases, and OOD behavior on each qualified profile.
- **EV-013:** Security review must cover untrusted CAD/mesh/archive parsing, solver/job command construction, path traversal, decompression bombs, native plugins, model files, export access, and denial-of-service bounds.
- **EV-014:** Safety and compliance views may track ISO 6469, UNECE R100, ISO 26262, ISO/SAE 21434, EMC, crash, ingress, corrosion, service, and recycling evidence, but must say `not assessed`, `gap`, or `evidence linked`; never `compliant` without authorized sign-off.
- **EV-015:** The demo must support deterministic replay of one golden journey and a visible degraded path for missing high-fidelity results, stale state, unsupported browser graphics, and solver failure.

## 17. Final demo acceptance gates

The requested demo is complete only when all gates pass for the declared configuration and hardware profile:

1. **Identity/completeness:** 100% of in-scope part instances reconcile across product structure, geometry, BOM, interfaces, assembly operations, scene, and evidence graph; every exclusion is visible.
2. **Geometry:** approved original exterior/interior; valid authoritative geometry; no unexplained interference; browser LODs preserve identity and material intent.
3. **Connectivity:** every required E/E, thermal, fluid, mechanical, control, and service port terminates or has an approved exclusion; no unexplained required dangling nets.
4. **Electrical:** pinned normal and fault scenarios pass continuity, isolation, protection, load, loss, and residual gates at declared fidelity.
5. **Driving:** the instantiated vehicle responds causally in a pinned acceleration/braking/steering/energy scenario; power/energy and clock residuals remain within declared bounds.
6. **Aerodynamics:** at least one pinned governing CFD case and one held-out surrogate/ROM comparison are linked; the three requested streamline/field styles render with truthful legends.
7. **Manufacturing:** every part/process feature maps to an operation; one full sequence replays; all claimed robot operations pass reach/collision/tool/timing checks; manual and unknown operations remain counted.
8. **Agentic variant:** one bounded CircuitFrame alternative is proposed, validated/rejected or committed with causal evidence, and compared against the conventional/zonal baseline without waived constraints.
9. **Exports:** the bundle passes schema/digest checks and identity/count reconciliation; the selected STEP/JT, USD, glTF, FMI/SSP, BOM/process, E/E, and evidence artifacts open in their declared validation tools.
10. **Experience:** the five-minute hero journey works end to end, meets the qualified viewer profile, remains accessible, and never loses visible fidelity/evidence status.
11. **Negative evidence:** malformed geometry, dangling critical net, electrical isolation loss, solver non-convergence, out-of-domain aero query, robot collision, stale frame, tampered artifact, and denied export each fail visibly and leave committed state unchanged.
12. **Claim discipline:** no screen, export, or presentation calls the concept production-feasible, homologated, safe, fully autonomous, or validated beyond the evidence actually present.

## 18. Golden five-minute journey

1. **Reveal:** `circuitframe_gt_01` rotates on the bright inspection stage; finish, gaps, glazing, lamps, wheels, and stance read as a premium real car.
2. **See through it:** move the section ribbon; the shell becomes translucent and exposes battery, chassis, suspension, motors, thermal loops, zones, conductors, PCBs, seals, fasteners, and service boundaries.
3. **Trace it:** select accelerator input; trace signal through controller/zone, torque command, inverter, motor, wheel force, and battery current with live values and evidence badges.
4. **Drive it:** run the pinned acceleration/braking/steering scenario; scrub time and inspect energy flow, temperatures, limits, and equations/model versions.
5. **Shape the air:** hold the selected operating condition and reveal surface pressure, coherent structures, streamlines, wake, drag/lift, solver provenance, and surrogate validity.
6. **Build it:** explode to assembly order, then enter the robot cell; replay conductor placement, module assembly, test, seal, close, coat/paint, and end-of-line verification. Show the measured manual/unknown remainder.
7. **Challenge it:** ask the agent to reduce manual terminations under unchanged safety/service constraints; preview the candidate, show a failed gate or accepted improvement, and preserve the rationale.
8. **Hand it off:** export the versioned engineering bundle and open the manifest showing geometry, BOM, netlist, FMUs, process, solver, and evidence identities.

## 19. Explicit non-goals

- unlicensed copying, hidden-provenance reconstruction, or presenting engineered gap completion as Tesla/OEM-exact;
- replacing NX, Solid Edge, Teamcenter, Tecnomatix, OpenFOAM, commercial CAE, or supplier tools;
- transistor-level simulation of all electronics, molecular simulation of materials, or browser execution of full-order CFD/crash/EMC;
- promising one-pass physical printing of an entire finished vehicle before process evidence exists;
- hiding conventional connectors/cables where they remain the safe or serviceable choice;
- claiming patentability, production release, homologation, functional safety, cybersecurity compliance, or zero-human assembly from the demo;
- allowing an agent, renderer, or surrogate to bypass deterministic engineering gates.

## 20. Owner decisions before implementation

The plan can start with the open-tool profile, but an engineering pilot requires these decisions:

1. approved working name and whether Magna branding may appear;
2. reconstruction input route: selected CC BY exterior mesh, Model Y SOP3 Berlin electrical references, 2020–2024 collision/service/parts sources, and explicit bounded engineering assumptions for unresolved details; a later licensed teardown pack may replace assumptions without changing canonical identities;
3. first CAD/PLM authority and available APIs/licenses;
4. allowed commercial CAE/manufacturing tools versus the open profile;
5. target market/vehicle category and responsible safety/homologation reviewers;
6. exact whole-vehicle completeness granularity and permitted opaque supplier components;
7. first CircuitFrame panel/zone and manufacturing process to validate physically;
8. acceptable handling/export of partner or supplier data;
9. target presentation hardware and deployment environment;
10. if the original reference images are later supplied, whether they may be retained as checksummed provenance; their absence does not block implementation.
