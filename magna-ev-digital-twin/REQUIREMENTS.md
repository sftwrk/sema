# Magna Austria EV Digital-Twin Demo — Captured Brief

Captured on 2026-07-22 from the user's interrupted request. This is the source brief for research and planning; no implementation decisions may silently reduce it.

## Controlling clarification — evidence-aware production-EV reconstruction

On 2026-07-22 the owner clarified that the presentation vehicle must not be a
generic visual placeholder, but that a production-EV reconstruction assembled
from lawful online meshes, public circuits, service information, blueprints,
and explicit engineering gap completion is acceptable. This supersedes the
earlier source-qualified-donor-only constraint:

- target a Tesla Model Y–class production EV and pin each public reference to
  the closest available factory, SOP, date range, pack, and drive variant;
- use a rights-compatible sourced exterior mesh rather than the original
  procedural browser shell;
- reconstruct every in-scope body, interior, restraint, battery, powertrain,
  thermal, suspension, steering, braking, actuator, fastener, seal, electronics,
  board, connector, net, and assembly relationship needed by the declared demo;
- preserve one reconstructed conventional configuration and provide an explicit
  **Conventional / CircuitFrame** comparison over the same canonical identities;
- change only declared harness, conductor, PCB, protection, joining, and
  manufacturing features in the CircuitFrame configuration;
- make the reconstructed exterior and interior photorealistic enough for an
  executive automotive review; and
- treat the reconstruction as the canonical demo vehicle, not as scenery or a
  visual placeholder.

Every part, property, interface, route, and feature must still carry source,
license/use scope, reconstruction method, fidelity, uncertainty, and evidence.
Public sources may be combined and missing geometry or engineering detail may
be completed with explicit bounded assumptions. Sourced, derived,
literature-calibrated, and engineered-assumption values must remain
distinguishable. The system may claim a **complete declared reconstruction**
when that ledger closes; it may not claim Tesla/OEM CAD equivalence, exact
factory configuration, production validation, homologation, or 1:1 accuracy
for unobserved details.


## Purpose and audience

Create a high-impact demonstration project for Magna Austria, analogous in ambition and presentation to Cortex/Sema's biological-computer setting, but focused on automotive engineering and a fully electric vehicle.

The demo should:

- attract the attention of Martin Peter, Severin Stadler, and Magna stakeholders;
- show what an agentic system built around Sema can do for scientific and engineering discovery;
- make a credible case for end-to-end automated vehicle design, validation, and robotic production; and
- be visually exceptional as well as technically and physically complete.

Public professional information about Martin Peter and Severin Stadler should be researched to tailor the narrative without collecting or inferring private personal information.

## Origin story to preserve

The user and Martin Peter were in the same MBA cohort and discussed how AI could help discover scientific breakthroughs and potentially automate an entire production pipeline. Martin was skeptical that complete automation was possible because vehicle assembly still requires humans. The user's counterproposal was to redesign the vehicle from first principles for robotic assembly rather than automate a conventional human-oriented vehicle architecture.

The concept treats the chassis and body structure (carrosserie/body-in-white) as an integrated, PCB-like wired substrate. Robots would fabricate or place circuits, PCB elements, conductors, and interconnects directly on or in the structural frame in a highly integrated "print" or deposition/assembly process. Electronics and distributed boards would connect and communicate through the vehicle structure, reducing or eliminating human-dependent plug and harness installation. Conductive structures would then be sealed, covered, protected, and painted. The intended result is an end-to-end digital design that maps directly to a robotic production pipeline with no human assembly requirement in the target concept.

This premise is a research hypothesis to test, not a claim already proven feasible. The plan must distinguish demonstrable capabilities, engineering approximations, and unresolved safety/manufacturing questions.

## Product experience

Build a web-accessible, interactive 3D experience of an entire electric vehicle. It must look realistic, premium, and desirable—comparable in visual appeal and stance to vehicles such as the Tesla Model S, Tesla Model Y, or current BYD designs—without copying protected brand geometry.

The experience must support:

1. **Hero presentation** — cinematic, photorealistic exterior and interior-quality visualization suitable for an executive demo.
2. **Assembly exploration** — assembled, transparent, cutaway, isolated-subsystem, and exploded views that reveal the complete vehicle architecture.
3. **Electrical exploration** — all major circuits, embedded conductive paths, PCB/ECU nodes, sensors, actuators, high-voltage distribution, low-voltage/data networks, grounding/shielding, connectors where still required, and signal/power flow.
4. **Mechanical exploration** — body/chassis, closures, glazing, crash structures, suspension, steering, braking, wheels/tires, thermal loops, battery enclosure and cells/modules, motors, inverters, gear reduction, cabin, restraint systems, and fasteners/joints or their proposed robot-native alternatives.
5. **Digital instantiation** — configure and instantiate a fully assembled vehicle that can be "driven" in simulation.
6. **Driving dynamics** — animate and compute vehicle motion and relevant operating state from a coherent vehicle configuration.
7. **Aerodynamics** — show airflow, turbulence/wake behavior, pressure or velocity fields, and resistance/drag around the assembled car.
8. **Real-time interaction** — the visible demo must remain responsive and render its interactive computations in real time. Higher-fidelity offline solvers may feed reduced-order or surrogate models, but the UI must label precomputed, surrogate, and live-computed results honestly.
9. **Engineering export** — export supported industry formats for downstream CAD/CAE/manufacturing tools, plus a real assembly/parts listing (BOM), electrical connectivity/netlist artifacts, and 3D objects.
10. **Agentic traceability** — make Sema's role visible: requirements, generated alternatives, contracts, constraints, simulation orchestration, provenance, verification evidence, and design decisions should be inspectable rather than presented as opaque AI output.

## Modeling scope

The target is a fully assembled and functionally connected digital vehicle, not an exterior mesh with decorative internals. The canonical model must account for:

- every modeled part and assembly relationship;
- mechanical interfaces and joints;
- materials, mass, center of gravity, and inertial properties where needed by simulation;
- battery cells/modules/pack, busbars, protection, battery-management electronics, charging interfaces, and thermal management;
- traction motors, inverters, DC/DC conversion, onboard charger, high-voltage and low-voltage domains;
- distributed PCB/ECU functions, embedded conductors, power/data nets, sensors, actuators, shielding, grounding, isolation, and service disconnects;
- structural and body panels, crash/load paths, corrosion and environmental protection assumptions;
- braking, steering, suspension, tires, HVAC/cabin thermal loads, lighting, infotainment, safety systems, and necessary auxiliaries;
- manufacturing sequence, robotic reach/access, deposition/placement steps, inspection points, sealing/covering/painting, and serviceability;
- a generated bill of materials, assembly/process graph, electrical netlist, and exportable geometry; and
- provenance linking requirements → design parameters → geometry → simulation inputs → outputs → acceptance evidence.

"All parts" means complete at the declared demo fidelity. The plan must define levels of detail and coverage metrics so completeness is measurable rather than rhetorical.

## Core design hypothesis

Explore an EV designed for autonomous robotic production as an integrated electromechanical circuit platform:

- structural members and body surfaces can host protected conductive layers or embedded conductor paths;
- local intelligent nodes can reduce conventional point-to-point wiring-harness complexity;
- geometry, circuitry, thermal paths, robot access, joining, sealing, inspection, repair, and recycling are co-designed;
- manufacturing data is generated from the same canonical model used for simulation; and
- the design should minimize operations that require human dexterity, visual judgment, inaccessible plugs, or hand-routed harnesses.

The study must not assume that the body can safely serve as an undifferentiated PCB. It must evaluate insulation, galvanic corrosion, EMI/EMC, crash deformation, thermal expansion, fatigue, water ingress, fire safety, high-voltage isolation, redundancy, repairability, regulatory compliance, and end-of-life separation.

## Tooling constraint

Do not reinvent mature engineering tools. Sema should provide the neurosymbolic specification, contracts, orchestration, provenance, decision logic, and agentic workflow while integrating established CAD, geometry, meshing, multibody, electrical, manufacturing, visualization, and CFD tooling where appropriate.

The planning phase must evaluate current state-of-the-art options (including commercial and open interfaces) and choose integration boundaries based on capability, licensing, web delivery, automation APIs, deterministic export, and demo feasibility. Siemens Solid Edge was suggested as an example, not mandated.

## Visual direction from supplied references

The supplied inspiration establishes four required visual modes:

- a premium full-vehicle CFD view with dense colored streamlines/vortical structures around the body and wake;
- a partially skinned EV showing wheels, suspension, battery, orange high-voltage cables, and front/rear drive hardware;
- a realistic SUV/crossover CFD visualization with velocity-colored coherent structures and a numeric velocity legend; and
- a translucent premium body over an electric skateboard chassis, exposing the battery pack and orange high-voltage routing.

See `references/IMAGE-MANIFEST.md`. The original attachment binaries were not exposed to repository tools in the resumed session, so the manifest preserves every visible reference and supplied dimension without pretending that substitute images are originals. On 2026-07-22, the owner accepted this record as sufficient for planning and design.

## Required deliverables for this request

This interrupted request is planning-only. Before implementation:

1. preserve this complete brief and the supplied image references under a dedicated `sema/` subfolder;
2. research the two named contacts using public professional sources;
3. research current enabling technologies and established tools that complement the concept;
4. inspect the existing repository, especially the biological-computer example and current Sema capabilities;
5. produce a grounded project specification/architecture/implementation plan with explicit phases, interfaces, risks, acceptance criteria, and an honest real-time/fidelity strategy; and
6. obtain user agreement on the plan before implementation.

## Non-goals for the planning stage

- Do not implement the vehicle demo yet.
- Do not claim production feasibility, homologation, or safety certification.
- Do not replace certified CAD/CAE solvers with unvalidated visuals.
- Do not misrepresent a precomputed CFD animation as a live high-fidelity CFD solve.
- Do not copy Tesla, BYD, Magna, or other proprietary vehicle geometry or branding.
- Do not collect private information about the named contacts.
