# Research — Magna EV Digital Twin

Research date: 2026-07-22. Sources are public professional, first-party, standards-body, or primary research sources where available. No private contact information is retained.

## Executive finding

The concept is unusually well aligned with the two named stakeholders' current work. On 27 January 2026, TU Graz documented Martin Peter and Severin Stadler together at the opening of the TU Graz/Magna Advanced Driving Simulation Center. TU Graz identifies Martin as **Vice President Magna Vehicle Engineering** and Severin as **Director Advanced Engineering, Cooperations & Strategy, Magna**. The center targets driving dynamics, comfort, electromobility, automated driving, early vehicle/chassis/tire optimization, photorealistic VR, six-degree-of-freedom motion, and 3–4 ms system response.

That makes the strongest pitch neither “AI can draw a car” nor “replace every established solver.” It is:

> **A Sema-governed, traceable digital thread that co-designs a circuit-native EV and its robot-native production process, then connects the same configuration to established CAD/CAE, driving simulation, and manufacturing tools.**

The decisive demo is a closed evidence loop: requirement → design variant → complete assembly/electrical graph → geometry → solver artifacts → real-time qualified surrogate → drive/airflow/manufacturing views → BOM/netlist/process exports. Every view must disclose whether it is geometry, a reduced model, a precomputed field, or a validated solver result.

## Contact fit

### Martin Peter

**Verified public role:** TU Graz's January 2026 announcement identifies Martin Peter as Vice President Magna Vehicle Engineering.

**Why the demo should matter to him:**

- His remit is complete vehicle engineering, so the demo must lead with whole-vehicle feasibility, integration, manufacturability, and evidence—not an isolated visualization.
- The user's prior discussion with Martin centered on whether human assembly can truly be removed. The demo should turn that disagreement into a falsifiable engineering question: which operations remain non-robotic after redesigning the product around machine reach, standardized interfaces, deposition, inspection, repair, and end-of-life separation?
- The best proof is a process graph with reach/collision/cycle-time/inspection gates and an explicit residual-human-operations counter. Claiming “zero human assembly” before that counter reaches zero would undermine the pitch.

The user's MBA-cohort relationship and earlier conversation are user-provided context, not independently researched personal data.

### Severin Stadler

**Verified public role:** The same TU Graz announcement identifies Severin Stadler as Director Advanced Engineering, Cooperations & Strategy and says he was responsible for implementing the Advanced Driving Simulation Center as Magna's Head of R&D.

**Verified technical relevance:** TU Graz's public research profile associates him with the Institute of Automotive Engineering and publications in:

- knowledge-based integration of computer-aided styling and engineering;
- global knowledge-based engineering infrastructure;
- CAD/CAM information exchange and joining technology;
- automotive bodywork data exchange; and
- aerodynamic-drag work.

**Why the demo should matter to him:** the proposal directly combines his published themes—styling/CAE integration, knowledge-based engineering, multi-tool data exchange, joining/manufacturing data, aerodynamics, and vehicle simulation. For this audience, the demo should expose the canonical data model and interchange boundaries, not hide them behind a cinematic front end.

### Current Magna context

Magna describes its complete-vehicle capability as spanning initial brief, styling, new vehicle concepts, virtual development, physical testing, alternative propulsion, full E/E architecture, high-voltage battery development/testing, complete vehicle integration, digital/smart factory methods, and manufacturing. This confirms that a useful demo must complement a mature engineering environment rather than present basic CAD or CFD as novel.

## Feasibility of the circuit-frame hypothesis

### Evidence supporting the direction

1. **Zonal E/E architecture is already reducing harness complexity.** BMW states that its Neue Klasse zonal harness uses 600 m less wiring and is 30% lighter than the previous generation, with four zones and local controllers. This is evidence for distributed intelligence and shorter local conductors—not evidence that a metal body can replace every wire.
2. **Structural electronics are real.** VTT describes electronics, photonics, and mechatronics integrated into mechanical bodies, including automotive uses, roll-to-roll manufacturing, printed circuits, chip assembly, and 2D/3D structural integration.
3. **Additive electrical connections can remove manual substeps.** Lorenz and Mayer's 2023 open-access automotive study reports that conventional final harness assembly remains largely manual and investigates function-integrated, multi-material additive connections.
4. **Robot-line simulation is mature enough to test the production hypothesis digitally.** Siemens Process Simulate supports assembly/disassembly sequencing, collision and clearance analysis, robot placement/reach/path/cycle-time optimization, multi-robot lines, virtual commissioning, sealing, spraying, welding, and paint coverage. NVIDIA Isaac Sim provides an extensible OpenUSD-based robotics simulation and testing framework.

### Evidence constraining the direction

The same Lorenz/Mayer study is an important corrective to the “whole chassis as PCB” metaphor:

- conductive-polymer conductivity can be orders of magnitude below pure conductors;
- the authors consider conductive polymers plausible for electrical connections or short distances;
- they explicitly conclude that replacing meter-long copper/aluminium cables is not realistic for their tested materials because cross-section, packaging, and silver cost become prohibitive.

Therefore the credible architecture is **not one undifferentiated conductive body**. The research program should compare:

1. conventional domain harness;
2. production zonal architecture;
3. flat/flexible conductors attached to or embedded in protected structural panels;
4. printed short-run interconnects and additively formed joints;
5. busbars and conventional shielded conductors where current, isolation, EMI, crash, or service constraints demand them; and
6. local wireless/optical links only where latency, power, interference, and functional-safety cases permit them.

The design optimizer should minimize manual operations and harness mass subject to electrical, thermal, EMC, crash, corrosion, ingress, redundancy, serviceability, recycling, and regulatory constraints. “Zero manual assembly” remains a measured target, not a hardcoded outcome.

## Reconstruction source strategy

The owner's final 2026-07-22 clarification permits a production-EV
reconstruction built from lawful online meshes, public circuits, service
information, blueprints, and explicit engineering gap completion. It must be
the canonical working vehicle rather than a visual placeholder.

The selected research configuration is **Model Y SOP3, Berlin,
non-structural pack, 2022-01-06 through 2024-05-06**. That scope matters:
Tesla's Electrical Reference separates schematics and connector data by SOP,
factory, date, and pack architecture, so cross-revision mixing must be recorded
as an applicability mismatch rather than silently merged.

The reconstruction stack is:

1. **Exterior form.** SueRoger's downloadable “Tesla-model-y-3d-printable-file-
   stl 2” provides 1.6 million triangles and 801,809 vertices under CC BY 4.0.
   It is a visual/shape source with no revision description, not engineering
   CAD. Preserve attribution and the upstream mesh unchanged as provenance;
   normalize a derived browser mesh without Tesla logos.
2. **Electrical topology.** Tesla's public Model Y Electrical Reference exposes
   exact SOP3 Berlin applicability and links interactive schematics plus
   connector references. Reconstruct only selected diagrams for the pinned
   profile; do not mix SOP1–SOP11 records.
3. **Structure and dimensions.** Tesla's 2020–2024 collision manual names body
   panels, allowed repair operations, harness repair, fasteners, materials, and
   dimensional reference points. Its dimensional page explicitly says the
   measurements are for reference only; derived geometry keeps that limit.
4. **System placement and service decomposition.** Tesla's service manual,
   parts catalog, owner/emergency material, and public component diagrams bound
   battery, HV, restraint, thermal, suspension, braking, and service concepts.
5. **Gap completion.** Unpublished geometry, interfaces, materials, masses,
   fasteners, routes, and manufacturing details are rebuilt from engineering
   literature, standard EV architecture, packaging constraints, and the
   CircuitFrame hypothesis. Each receives a method, range/uncertainty,
   applicability, and `derived` or `engineered_assumption` fidelity.

The result may close a **complete declared reconstruction** ledger. It cannot
claim Tesla/OEM CAD equivalence, exact as-built configuration, production
validation, homologation, or accuracy for unobserved details. A later licensed
teardown or OEM pack can replace assumptions through stable identities without
discarding the reconstruction.


## Real-time simulation strategy

A browser cannot honestly solve production-grade full-vehicle transient CFD, structural crash, battery electrochemistry, detailed E/E behavior, robot paths, and multibody dynamics at photorealistic frame rates on every client. “All computations real time” must be decomposed:

- **Interactive deterministic kernels:** transforms, kinematics, signal/power-flow animation, BOM/netlist queries, simple thermal/electrical state, LOD, and vehicle controls.
- **Real-time dynamic model:** a reduced multibody/vehicle model, optionally exported as FMI, stepped at a declared rate.
- **Qualified surrogates/ROMs:** aerodynamic coefficients/fields, battery response, selected thermal fields, and design sensitivity inside a declared training/validation envelope.
- **Precomputed high-fidelity evidence:** OpenFOAM/STAR-CCM+/Fluent CFD, crash/FEA, detailed battery and manufacturing studies; streamed as field assets with source digests and operating conditions.
- **On-demand remote jobs:** submit new high-fidelity runs; update the twin only after completion and validation.

NVIDIA describes DoMINO as an automotive-aerodynamics surrogate that predicts surface and volume fields from point-cloud geometry. Its paper validates the architecture on the DrivAerML dataset. This supports an optional surrogate lane, but every result still needs domain-of-validity and comparison gates. OpenFOAM's automotive material confirms steady/transient, incompressible/compressible, LES-enabled external aerodynamics, rotating wheels, optimization, and reduced-order modeling. These are solver/ROM sources, not browser frame loops.

## Recommended tool boundaries

### Sema owns

- typed vehicle, assembly, electrical, requirement, evidence, solver-job, and manufacturing-process contracts;
- invariants, units, configuration constraints, policies, provenance, acceptance gates, and decision records;
- agent/circuit orchestration for generating alternatives, invoking adapters, reviewing evidence, and resuming long jobs;
- canonical identities/digests linking a vehicle configuration to every geometry, BOM, netlist, solver input/output, surrogate version, and export;
- fail-closed distinction among `illustrative`, `technical`, `correlated`, and `validated` evidence; and
- the user-visible causal trace of why a design changed.

### Established tools own

- **Parametric CAD/PLM:** Siemens Designcenter/NX/Solid Edge/Teamcenter or another customer-selected production CAD/PLM system. Siemens states that Designcenter unifies Solid Edge and NX around Parasolid. A vendor-neutral adapter boundary is required.
- **Scene composition:** OpenUSD for large composed engineering/manufacturing scenes; do not treat it as the authoritative CAD B-rep.
- **Web delivery:** glTF/GLB with PBR materials and compressed textures/meshes. Khronos defines glTF specifically for efficient runtime transmission/loading.
- **Driving dynamics:** Project Chrono/Chrono::Vehicle for an open profile; customer-selected commercial vehicle-dynamics tools through FMI for enterprise parity.
- **Battery:** PyBaMM for open, physics-based cell/pack experiments and parameter studies; a reduced/exported runtime model for interactive driving.
- **Aerodynamics:** OpenFOAM for the open high-fidelity lane; customer-selected STAR-CCM+/Fluent/Altair solvers via adapters; DoMINO or another qualified ROM only after calibration.
- **Manufacturing/robotics:** Siemens Tecnomatix Process Simulate for industrial assembly/robot/commissioning evidence; Isaac Sim as an OpenUSD-based robotics and visual simulation profile.
- **System co-simulation:** FMI 3.0 for dynamic component exchange and SSP 2.0 for composite model architectures. SSP 2.0 explicitly adds FMI 3.0, vECUs, digital twins, autonomous-driving use cases, and inclusion of 3D/material artifacts.
- **Vehicle signal semantics:** COVESA VSS for a vendor-independent signal taxonomy, extended with project-specific signals rather than inventing an incompatible namespace.

No commercial dependency should be silently assumed. The first executable vertical should have an open-tool profile and explicit enterprise adapter interfaces; Magna can then map approved internal tools and formats.

## Canonical exchange set

The plan should target a layered export bundle rather than one “universal” file:

- STEP AP242 and/or JT for downstream engineering exchange when supported by the selected CAD tool;
- native CAD/PLM references where licensed;
- OpenUSD for composed digital-twin/manufacturing scenes;
- glTF/GLB for browser delivery;
- FMI 3.0 FMUs plus SSP 2.0 system structure for executable behavior;
- BOM and assembly/process graph in versioned JSON/CSV plus customer PLM adapters;
- E/E topology/netlist plus VSS signal catalog and optional AUTOSAR mapping;
- solver-specific meshes/cases/results with checksums and units; and
- a Sema evidence manifest binding every artifact to source configuration and validation status.

STEP/JT export fidelity and API availability must be proven against the selected CAD product before promising round-trip editability. A tessellated glTF or USD scene is not a manufacturing model.

## Visual/product implications

- Use the selected CC BY 4.0 Printables remix of SueRoger's Model Y mesh as the exterior reconstruction basis; the implemented web cutover removes dense front/rear badge regions, preserves attribution and source/LOD digests, and states that the mesh is not revision-certified engineering CAD. Final trademark/trade-dress review remains open.
- Preserve canonical part identity from the sourced monolithic exterior and assumption-bound reconstructed artifacts through OpenUSD and browser glTF LODs; retain native/STEP authority only for later artifacts actually produced by a CAD tool.
- Make transparency, exploded views, circuit traces, current direction, thermal state, and CFD overlays modes over the same selected configuration.
- Include operating-condition legends and fidelity badges directly in the viewport.
- Demonstrate one coherent “hero journey”: configure → inspect circuit-frame topology → run drive event → inspect live energy/thermal state → switch to qualified aero field → explode assembly → simulate robot sequence → export evidence bundle.

## Primary source register

| Source | What it supports |
| --- | --- |
| [TU Graz — Advanced Driving Simulation Center, 27 Jan 2026](https://www.tugraz.at/en/news/article/advanced-driving-simulation-center) | Current public roles for Martin Peter and Severin Stadler; Magna/TU Graz simulation-center scope; EV, dynamics, VR, 6-DoF and latency context. |
| [TU Graz — Severin Stadler research profile](https://tugraz.elsevierpure.com/de/persons/severin-stadler/) | Public research themes and publications in styling/CAE, knowledge-based engineering, CAD/CAM/bodywork exchange, joining, and aerodynamics. |
| [Magna — Complete Vehicle Engineering](https://www.magna.com/products/complete-vehicles/complete-vehicle-engineering) | Magna's stated whole-vehicle, virtual-development, EV, battery, E/E, testing, design and digital-factory capabilities. |
| [Tesla — Parts Catalog](https://epc.tesla.com/en-US/catalogs) and [Model Y Service Manual](https://service.tesla.com/docs/ModelY/ServiceManual/en-us/index.html) | Official service/parts discovery sources; not established here as downloadable full-vehicle engineering CAD or as a license to reproduce a vehicle. |
| [BYD — Service and Maintenance](https://www.byd.com/en-mu/service-maintenance) | Official owner/service documentation discovery; not a complete part-level CAD/BOM authority for this project. |
| [Caresoft Global — Tesla Model Y digital twins](https://www.caresoftglobal.com/thinking/the-tesla-model-y-digital-twins-for-benchmarking-and-cost-reduction-strategies/) and [Full Vehicle Digital Twins](https://www.caresoftglobal.com/digital-twins/) | Commercial route explicitly advertising a Tesla Model Y twin plus full-vehicle teardown, BOM, scanning, E/E/harness, CAD, CAE, and CFD data; exact revision, deliverables, accuracy, and usage rights require a contract. |
| [Printables — Spark Models' Model Y high-detail remix](https://www.printables.com/model/1111101-tesla-model-y-high-detail/files), [Sketchfab — SueRoger original](https://sketchfab.com/3d-models/tesla-model-y-3d-printable-file-stl-2-6e583cdf2bd24adea32737e2db33b671), and [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | Implemented exterior input: 80,393,184-byte binary STL, 1,607,862 triangles, SHA-256 `aaf8a0da316b913b4559bcaa84f5a8cb9ae3e306b1297ee5d6e53b0c9ce0561b`. Attribution: “Tesla Model Y (high detail) by Spark Models, remixed from SueRoger.” Community reference only; no revision, internals, product structure, material/mass, manufacturing, safety, or OEM-CAD authority. |
| [Tesla — Model Y Electrical Reference](https://service.tesla.com/docs/ModelY/ElectricalReference/) | Official factory/SOP/date-indexed schematics and connector references. The reconstruction pins SOP3 Berlin, non-structural pack, 2022-01-06 through 2024-05-06. |
| [Tesla — 2020–2024 Model Y Collision Repair Manual](https://service.tesla.com/docs/BodyRepair/Body_Repair_Procedures/Model_Y/HTML/en-us/index.html) and [Dimensional Specifications](https://service.tesla.com/docs/BodyRepair/Body_Repair_Procedures/Model_Y/HTML/en-us/GUID-C5797770-FD0F-4A21-90C1-FC4E47976C95.html) | Official structural part taxonomy, repair/process guidance, fastener/material topics, harness-repair scope, and reference-only dimensional points; not downloadable OEM CAD. |
| [CCSA — 2012 Toyota Camry detailed FE model](https://www.ccsa.gmu.edu/models/2012-toyota-camry/) | Publicly downloadable reverse-engineered real-vehicle model: 1,086 parts, 2.25 million elements, named crash/suspension validation; fallback evidence, not an EV manufacturing-CAD donor. |
| [BMW Group — Neue Klasse zonal architecture, 11 Mar 2025](https://www.press.bmwgroup.com/global/article/detail/T0448372EN/four-superbrains-for-the-neue-klasse:-more-intelligent-more-efficient-more-powerful?language=en) | First-party claim of 600 m less wiring, 30% harness weight reduction, four zones/controllers and smart eFuses. |
| [Lorenz & Mayer, Automotive and Engine Technology 8 (2023), DOI 10.1007/s41104-023-00137-9](https://link.springer.com/article/10.1007/s41104-023-00137-9) | Manual harness bottleneck, additive multi-material connection concept, measured conductivity, and explicit short-distance/long-cable limitations. |
| [VTT — Printed and structural electronics](https://www.vttresearch.com/en/ourservices/printed-electronics) | Structural-electronics definition, automotive applicability, roll-to-roll printing, chip assembly, benefits and pilot manufacturing capability. |
| [NVIDIA — DoMINO Automotive Aero](https://docs.nvidia.com/nim/physicsnemo/domino-automotive-aero/latest/overview.html) and [DoMINO paper](https://arxiv.org/abs/2501.13350) | Automotive CFD surrogate architecture and validation basis; not blanket validation for this vehicle. |
| [OpenFOAM — Automotive aerodynamics](https://www.openfoam.com/industries/automotive-and-land-transportation/aerodynamics) | External-aero solver modes, rotating wheels, optimization and ROM support for an open CFD profile. |
| [Project Chrono](https://projectchrono.org/) | Open multibody/vehicle dynamics, suspension/tire/powertrain templates, co-simulation and embeddable API. |
| [PyBaMM](https://github.com/pybamm-team/PyBaMM) | Open physics-based battery model/parameter/experiment framework. |
| [ENNOID-BMS - pinned source commit `daf72c9`](https://github.com/EnnoidMe/ENNOID-BMS/tree/daf72c927d4134cad95bb57da6d85807adf948b0) | GPL-3.0 modular BMS reference documented for packs up to 400 V. An explicit disjoint source checkout passed deterministic path/size/SHA verification and yielded 321 symbol records / 319 unique references, 15 integrated-circuit references, 742 wire segments, 153 junctions, and 52 named labels across six KiCad sheets. Cortex retains metadata/digests only while redistribution review remains open. No 800 V applicability, pin-to-net validity, design reuse, or export authority is inferred. |
| [FMI](https://fmi-standard.org/) | Tool-independent dynamic-model exchange/co-simulation; current listed release 3.0.2 and broad tool support. |
| [SSP 2.0](https://ssp-standard.org/news/2024-12-20-ssp-2-0-release/) | Composite simulation architecture exchange, FMI 3.0, vECU, digital-twin, AI/autonomous-driving and 3D/material packaging support. |
| [AOUSD](https://aousd.org/) | OpenUSD's intended role in interoperable, large-scale composed 3D projects and industrial pipelines. |
| [Khronos glTF](https://www.khronos.org/gltf/) | Efficient web/runtime asset delivery, GLB scenes, PBR materials, compression and validation ecosystem. |
| [Siemens — CES 2025 industrial twins](https://press.siemens.com/global/en/pressrelease/siemens-unveils-breakthrough-innovations-industrial-ai-and-digital-twin-technology-ces) | Xcelerator/Teamcenter/Omniverse PLM visualization, Designcenter/NX/Solid Edge/Parasolid positioning, and product-plus-factory twin precedent. |
| [Siemens — Process Simulate](https://www.siemens.com/en-us/products/tecnomatix/process-simulate-software/) | Assembly sequencing, robot reach/path/collision/cycle-time, virtual commissioning, joining/sealing/spraying/paint simulation. |
| [NVIDIA — Isaac Sim](https://developer.nvidia.com/isaac/sim) | Extensible OpenUSD-based robotics simulation, CAD/URDF ingestion, physics, synthetic data, SIL/HIL and industrial-facility twin support. |
| [COVESA — Vehicle Signal Specification](https://covesa.github.io/vehicle_signal_specification/introduction/overview/) | Vendor-independent structured vehicle signal taxonomy and extension mechanism. |
| [ISO — ISO 6469-3:2021](https://www.iso.org/standard/81746.html) | Electrical-safety requirements for voltage-class-B traction and conductively connected auxiliary circuits; a design baseline, not evidence of compliance. |
| [ISO — ISO/SAE 21434:2021](https://www.iso.org/standard/70918.html) | Lifecycle cybersecurity engineering requirements for road-vehicle E/E systems. |
| [Open CASCADE — STEP/XDE documentation](https://dev.opencascade.org/doc/overview/html/occt_user_guides__xde.html) | Open implementation path for assembly structure, names, colors, layers, validation properties, and supported STEP data; AP242 coverage must be qualified rather than assumed. |
| [STEP Tools — ISO 10303 overview](https://steptools.com/stds/step/) | AP242's role as the managed model-based 3D-engineering successor to AP203/AP214. |
| [AOUSD — OpenUSD Core Specification 1.0](https://aousd.org/news/core-spec-announcement/) | Current normative foundation for scene composition and interchange; complementary to, not a replacement for, manufacturing CAD. |
| [NHTSA / Federal Register — FMVSS No. 305a final rule](https://www.federalregister.gov/documents/2024/12/20/2024-28707/federal-motor-vehicle-safety-standards-fmvss-no-305a-electric-powered-vehicles-electric-powertrain) | Effective 18 February 2025; replaces FMVSS 305 with GTR 20-aligned electric-powertrain integrity and propulsion-battery requirements. Applicability to a target US vehicle must be reviewed by homologation counsel. |
| [Euro NCAP — 2026 protocol changes](https://www.euroncap.com/en/press-media/press-releases/euro-ncap-announces-2026-protocol-changes-to-tackle-modern-driving-risks/) | Official four-stage Safe Driving / Crash Avoidance / Crash Protection / Post-Crash Safety framework, including expanded crash protection and EV post-crash HV, door-access, and thermal-event topics. |
| [Euro NCAP — Technical Bulletin TB 011, Testing of High Voltage Electric Vehicles](https://cdn.euroncap.com/media/67949/tb-011-testing-of-electric-vehicles-v11.pdf) | Official test-laboratory handling and electrical-shock context across UNECE R94/R95/R135/R137; not a substitute for the governing regulation text. |
| [UNECE — UN Regulation No. 100 amendment](https://unece.org/sites/default/files/2025-05/R100r2am5e.pdf) | Official rechargeable-energy-storage and electric-powertrain regulatory text used only as a candidate source anchor; applicable series, supplements, vehicle category, and market must be frozen before use. |

## Safety, compliance, and engineering baseline

The demo may visualize requirement coverage but must not display a compliance badge merely because a rule is encoded. The first engineering review matrix should include, at minimum:

- ISO 6469 electrical-safety concepts for voltage-class-B circuits, including protection against electric shock and thermal incidents;
- UNECE R100 electric-powertrain and rechargeable-energy-storage approval topics for a European passenger-vehicle target;
- FMVSS 305a/GTR 20 propulsion-battery, post-crash electrical-shock, and documentation topics for a US target;
- Euro NCAP 2026 Safe Driving, Crash Avoidance, Crash Protection, and Post-Crash Safety assessment lanes, including EV HV isolation, rescue access, and thermal-event warning;
- ISO 26262 lifecycle functional-safety analysis for safety-related E/E behavior;
- ISO/SAE 21434 lifecycle cybersecurity engineering;
- ECE R10/CISPR 25 and customer standards for vehicle/component EMC;
- crashworthiness, thermal propagation, ingress, corrosion, isolation monitoring, service disconnect, emergency response, repair, and recycling requirements selected with the responsible vehicle and homologation teams.

These are candidate review baselines, not a complete homologation set. Applicable editions, vehicle category, market, interpretation, evidence artifacts, and sign-off authority must be frozen before an engineering pilot.

## Research gaps to close before an engineering pilot

- Confirm which CAD, PLM, E/E, CFD, vehicle-dynamics, robot, and factory-simulation tools Magna would authorize and which APIs/export licenses are available.
- Obtain or commission a legally usable, original, CAD-quality premium EV asset with complete subsystem ownership and part semantics; stock renders are not manufacturing geometry.
- Define a measurable completeness level and source/licensing evidence for every part.
- Establish regulatory and engineering review baselines for functional safety, high-voltage safety, cybersecurity, EMC, crash, thermal runaway, ingress/corrosion, serviceability, and recycling.
- Correlate at least one CFD case, one vehicle-dynamics maneuver, one battery duty cycle, and one robot operation against an independent reference before presenting them as validated.
- Preserve the original four image binaries with checksums if they are supplied later; the owner accepted `references/IMAGE-MANIFEST.md` as sufficient for planning and design on 2026-07-22.
