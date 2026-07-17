# Sema Multiscale Biological Computer

## Research and product specification

**Status:** proposed research program; this document does not claim an implemented simulator.

**Date:** 2026-07-16

**Phase 0 decision status:** accepted on 2026-07-16; the baseline below is the
default implementation contract, not a claim that it has been executed.

**Working name:** Sema Multiscale Biological Computer

## 1. Working definition

The project is a Sema-native framework for describing, executing, adapting, and
inspecting biological simulations across multiple spatial, temporal, and physical
resolutions. A scenario is expressed as a graph of typed physical entities,
models, scale transforms, boundary conditions, evidence, and policies. Sema owns
the canonical scenario, scientific contracts, approximation provenance,
adaptive-resolution decisions, and audit trail. Specialized numerical backends
execute validated kernels. A synchronized viewer projects the canonical Sema
state without becoming a second scientific runtime.

The governing principle is:

> Never hide an approximation. Every omitted interaction, coarse-grained state,
> learned closure, boundary field, and model transition carries an applicability
> claim, an error or uncertainty budget, provenance, and a refinement path.

This makes the implementable form of the vision an **error-bounded adaptive
multiscale simulator**, not a literal real-time evaluation of every fundamental
field and particle in a protein.

## 2. Executive verdict

### 2.1 What is sound

The following parts of the idea are scientifically and architecturally sound:

- hierarchical physical objects whose internal state can be inspected at finer
  resolution;
- local high-fidelity regions coupled to cheaper surroundings;
- adaptive model fidelity based on locality, scientific error, events, and
  computational budget;
- explicit equations and numerical state attached to every active model;
- typed uncertainty, assumptions, provenance, and abstention when a model is
  outside its validated region;
- synchronized 3D, field, trajectory, and equation-level debugging;
- scenario construction through Sema agents and durable circuits;
- using effective theories without pretending that omitted degrees of freedom
  disappeared or were calculated exactly.

These ideas have strong precedents in QM/MM, adaptive-resolution molecular
simulation, adaptive mesh refinement, coarse-graining, reaction-diffusion,
systems biology, and agent-based cell simulation. The novel opportunity is their
composition into one typed, auditable language/runtime contract.

### 2.2 What must be corrected

A literal bottom-up Standard Model simulation of protein folding or drug binding
in real time is neither computationally tractable nor fully specified by current
physics:

- the Standard Model does not include gravity, and there is no experimentally
  established unified quantum-gravity theory to execute;
- photons are massless excitations of the electromagnetic field; they do not
  appear because of the Higgs field, and virtual particles should not be modeled
  as literal classical particles blinking in and out of existence;
- electrons in bound atoms are quantum states, not small classical bodies with
  simultaneously definite trajectories;
- strong and weak interactions are essential to nuclear structure and decay but
  are not active protein-folding force terms under ordinary biochemical
  conditions;
- molecular gravity is available in principle but scientifically negligible. For
  two protons at the same separation, the Newtonian gravitational-to-Coulomb
  force ratio is approximately `8.1e-37`. For two roughly 5,808-Da insulin
  molecules one nanometre apart, Newtonian gravitational energy is about
  `1.5e-27` of `k_B T` at 310 K;
- emergence is not produced by camera zoom. Liquidity and other phase behavior
  arise from ensembles, thermodynamic state, interactions, and finite-size
  behavior. A coarse model must preserve declared observables or distributions,
  not merely hide particles;
- insulin does not decompose glucose. Insulin binds the insulin receptor and
  initiates signaling that changes glucose uptake, storage, and metabolism. A
  first biological scenario must therefore be insulin–receptor binding,
  insulin self-association/formulation, or glucose-transport signaling—not
  direct insulin-catalyzed glucose breakdown.

### 2.3 Sema verdict

Current Sema is suitable for the **scientific control and epistemic plane**:

- `struct`, `enum`, traits, operators, equations, contracts, policies, effects,
  agents, circuits, collectors, monitors, and durable observations;
- `std.quantities` for a bounded SI quantity foundation;
- `std.epistemic` for assumptions, evidence, uncertainty, horizons, and explicit
  unknown/abstain outcomes;
- `std.adaptive_dynamics` for validated model lifecycle and audited switching;
- Python, JavaScript, and C ABI bridges for specialized engines;
- a proven pattern in `sema/pilot` where Sema owns causal dynamics and Rerun is a
  thin synchronized projection.

Current Sema is not yet a production molecular-dynamics or multiphysics kernel
runtime. Its scientific matrix explicitly leaves device tensors, GPU ODE
batching, PDE/DAE, stiff integration, reverse-mode AD, full units, and broad
performance/platform qualification incomplete. High-performance molecular
kernels must initially run through governed, pinned backend adapters.

**No new keyword is justified at project start.** The missing work is mostly
runtime, type, backend, and validation infrastructure. New syntax is considered
only after two independent workloads prove that structs, traits, equations,
contracts, policies, circuits, and native modules cannot express the required
semantics.

### 2.4 Research critique promoted to requirements

The critique is normative, not background commentary:

| Critiqued premise | Specification improvement | Required evidence |
| --- | --- | --- |
| Every fundamental force should always execute | Every active or omitted interaction has an applicability or negligibility contract tied to the target observable | Bound below the declared error floor, or activate a qualified model |
| Lower-level dynamics continue invisibly at every scale | Coarse models explicitly marginalize degrees of freedom and record lost information | Held-out ensemble agreement for each preserved observable |
| Camera zoom creates physical detail | Viewport actions are typed refinement requests with scientific and resource gates | Accepted, delayed, or rejected request plus unchanged committed state on failure |
| Emergence appears from rendering more particles | Emergence is an observable-level statistical claim | Finite-size, convergence, uncertainty, and reference evidence |
| One trajectory proves folding or binding | Molecular claims use ensembles, free energies, populations, or separately calibrated kinetics | Replica, effective-sample-size, convergence, correction, and oracle evidence |
| Real time means physical-time parity | The first contract is bounded interactive inspection over causal recorded state | Measured cadence, latency, frame age, and no effect on integration |
| Insulin directly decomposes glucose | The first biological subproblem is molecular self-association; signaling remains a separate scale | Condition-matched association evidence with no formulation or clinical extrapolation |
| Sema must reimplement every kernel | Sema owns scientific meaning and evidence while pinned engines own qualified hot loops | Same-platform direct-backend parity and typed backend failure |

A type, adapter, viewer, or sample run satisfies no scientific claim by itself.
Every result remains assumption-relative, and every phase remains red until its
declared runtime and scientific evidence exists.

## 3. Goals

### G1 — Hierarchical physical representation

Represent fundamental provenance, electronic regions, atoms, molecules,
macromolecules, reaction-diffusion particles, biochemical networks, cells, and
tissues as nodes in an explicit resolution graph. A higher-level object links to
its constituent or latent lower-level representation without claiming that every
lower-level degree of freedom is always active.

### G2 — Adaptive resolution

Refine or coarsen regions at runtime according to scientific error indicators,
physical events, region of interest, requested observables, and bounded compute
budgets. Camera zoom may request refinement but cannot silently change the
physical model.

### G3 — Locality with honest far-field influence

Use neighbor lists, spatial partitions, multipole or mesh fields, finite domains,
periodic boundaries, reservoirs, and boundary operators instead of unbounded
all-pairs sums. A far-field contribution is either calculated, represented by a
validated closure, or omitted with a negligibility certificate.

### G4 — Explicit equations and kernels

Every active model identifies its equations or energy functional, numerical
method, parameters, units, state, random stream, applicability region, backend,
and validation evidence. A visible entity can be traced to the terms that
currently influence it.

### G5 — No silent approximation

Every approximation is typed and inspectable. The runtime records what was
marginalized, what observable the approximation preserves, its calibration
source, error bound or uncertainty, and the condition that triggers refinement or
abstention.

### G6 — Protein and molecular behavior

Support conformational ensembles, folding-related observables, binding poses,
free-energy and kinetic estimates, chemical reactions in localized reactive
regions, and molecular interactions under declared temperature, pressure,
solvent, ionic, pH/protonation, and boundary assumptions.

### G7 — Biological computation

Represent molecular and synthetic-biological programs as reaction, binding,
transport, and regulatory circuits with explicit physical realizations. Examples
include protein switches, RNA interactions, reaction networks, and cell-level
signal-processing circuits.

### G7a — Neurosymbolic physical models

Allow every typed equation term to be symbolic, learned, or an explicit hybrid.
Symbolic terms carry units, conservation laws, invariants, and exact structural
constraints. Neural models may estimate energies, forces, reaction or transition
rates, interaction likelihoods, closures, coarse parameters, or proposal scores
where qualified data supports them. A hybrid equation may use a learned residual,
surrogate, constitutive term, or proposal distribution while Sema retains the
equation graph, dimensional checks, applicability gates, uncertainty, evidence,
and activation policy.

The live debugger must show which value came from which symbolic or learned term,
the model and weight version, confidence bounds, out-of-domain score, and
symbolic residual. Model predictions are bounded numerical evidence or proposals,
not an escape from physical or experimental validation.

### G8 — Sema-native orchestration

Use Sema agents and durable circuits to compile a bounded declarative scenario
into validated model partitions, prepare backend inputs, execute coupled steps,
monitor evidence, adapt resolution, checkpoint state, and produce an auditable
result.

### G9 — Interactive scientific debugger

Render synchronized 3D geometry, trajectories, fields, distributions, energies,
residuals, model transitions, and uncertainty. Selecting an object reveals its
canonical Sema identity, active resolution, equations, parameters, provenance,
error budget, and last update.

### G9a — Multiscale real-time visual fidelity

Provide one continuous inspection experience from quantum fields and atoms,
through molecular surfaces and membranes, to organelles, cells, and tissues.
The visual target includes scientific density/field reconstruction, molecular
surface detail, fluorescence-like cytoskeletal views, cellular cutaways, and
tissue-scale organization. These are rendering modes, not interchangeable
evidence classes: every visible primitive resolves to canonical simulation state
or is visibly marked `derived`, `interpolated`, `illustrative`, or `unknown`.

Camera scale selects visual level of detail and may request a scientific
refinement; it never creates missing physics. Programmatic edits to cells,
boundaries, molecules, or fields become typed Sema scenario or intervention
requests, are validated against the active equations and evidence gates, and
commit only through the same state-transition protocol as non-visual actions.

### G10 — Performance with evidence

Keep scenario semantics, resolution policy, evidence gates, orchestration, and
backend selection in Sema. Use Sema AOT or Rust for compact kernels; retain
mature C/C++ implementations behind pinned `c.abi`/`cpp.abi` membranes over a
stable C ABI; and use zero-copy or measured bounded-copy device paths for hot
arrays. Platform-specific acceleration may use Apple Metal/MPS/MLX and unified
memory, NVIDIA CUDA, AMD HIP, browser WebGPU/WebGL, or CPU SIMD only through
separately measured and oracle-qualified profiles. Performance claims are
scenario-, platform-, precision-, tolerance-, and accuracy-specific.

### G11 — Reproducibility

Pin backend versions, force fields, model weights, parameter sets, input
structures, random streams, platform identities, and output schemas. Preserve
exact replay where possible and statistical reproduction contracts where
floating-point concurrency or stochastic sampling prevents bitwise replay.

### G12 — Scientific humility

Treat simulation outputs as assumption-relative evidence, not clinical truth.
Candidate molecules, binding claims, and biological effects remain hypotheses
until independently validated against trusted computational or experimental
oracles.

### G13 — Bounded computational discovery loop

Support future in-silico experimentation in which language models propose
candidate molecules, bonds, interaction mechanisms, biological circuits,
experiments, or equation/model adaptations; adaptive differential dynamics
evaluate them; and synchronized equation plus multiscale visual views expose
what the simulated system does in real time. The loop produces ranked,
provenance-bound hypotheses and information-gain recommendations—not a
validated drug, biological effect, synthesis protocol, or wet-lab instruction.

Every proposal must preserve chemical identity, declared search space, prior-art
query, uncertainty, model applicability, compute budget, and parent lineage.
Only deterministic scientific, safety, and policy gates may admit a candidate
into simulation or promote its evidence class.

## 4. Scope

### 4.1 In scope

- a typed multiscale scenario and resolution-graph model;
- explicit physical units, coordinate frames, topology, time, and provenance;
- quantum/classical, atomistic/coarse, particle/field, and molecular/cellular
  coupling contracts;
- backend adapters rather than a mandatory rewrite of mature solvers;
- adaptive refinement/coarsening with conservation and error checks;
- ensemble and stochastic simulation with explicit random streams;
- long-range electrostatics through validated methods such as Ewald/PME or
  multipole methods;
- local reactive regions through QM/MM or validated reactive/ML potentials;
- binding, folding-related, reaction, transport, and signaling observables;
- enhanced sampling and free-energy workflows;
- scenario generation from bounded descriptions with schema validation;
- synchronized Rerun projection and Sema debugger integration;
- differential validation against pinned reference engines and datasets;
- CPU, GPU, and distributed execution as separately qualified profiles;
- explicit biosafety, provenance, and experimental-validation boundaries.

### 4.2 Outside the first implementation

- simulating quarks, gluons, electroweak fields, or quantum gravity inside a
  protein;
- deriving nuclear masses or decay constants from QCD during a biological run;
- a universal ab initio simulation of an entire cell;
- real-time wall-clock parity for arbitrary atomistic or quantum systems;
- automatic discovery of emergent laws without observables and validation data;
- claiming that one molecular trajectory proves a binding free energy, folding
  mechanism, toxicity profile, or therapeutic efficacy;
- deriving organism-level side effects solely from molecular interactions;
- clinical, diagnostic, dosing, manufacturing, or wet-lab safety claims;
- silent use of model-generated force fields, structures, reactions, or
  parameters;
- a custom 3D engine while Rerun or another validated projection is sufficient.

## 5. Scale and model ladder

The ladder is not a mandatory execution chain. Each scenario activates only the
levels needed for its target observables.

| Level | Typical state | Appropriate model family | Role in this project |
| --- | --- | --- | --- |
| Fundamental provenance | particle species, constants, validity domain | Standard Model references, measured constants | Metadata and provenance only for ordinary biology |
| Electronic/reactive | electron density or wavefunction, nuclei | DFT, semi-empirical QM, quantum chemistry | Local reaction, charge transfer, polarization, bond breaking |
| Hybrid reactive | QM region plus MM environment | QM/MM, polarizable embedding, learned QM potential | Practical first-principles bridge |
| Atomistic molecular | atomic positions, velocities, topology | classical or polarizable MD, constrained dynamics | Protein, solvent, ligand, membrane dynamics |
| Coarse molecular | beads, collective variables, elastic networks | coarse-grained MD, dissipative particle dynamics | Larger systems and longer times |
| Mesoscopic spatial | particles, concentrations, fields | Brownian/reaction-diffusion, lattice/mesh PDE | Crowding, transport, reactions, membranes |
| Biochemical network | species counts/concentrations, rules | ODE, SSA, rule-based network | Signaling, regulation, metabolism |
| Cell | agents, intracellular state, microenvironment | agent-based cells plus transport fields | Tissue-scale emergent behavior |
| Tissue/organ | fields, populations, mechanics | continuum/agent hybrid | Later research profile |

Every level must declare:

1. observables it intends to preserve;
2. state variables it resolves and those it marginalizes;
3. equations, energy, transition rules, or learned closure;
4. spatial and temporal validity region;
5. boundary conditions and coupling ports;
6. solver/backend and resource ceiling;
7. evidence, calibration, uncertainty, and known failure modes;
8. refine, coarsen, and abstain conditions.

## 6. Functional requirements

### 6.1 Scenario and entity model

- **FR-001:** A scenario must declare physical domain, dimensionality, coordinate
  frame, boundary conditions, thermodynamic conditions, time span, observables,
  and resource limits.
- **FR-002:** Every entity must have a stable canonical identity independent of
  viewer entity paths and backend-local indexes.
- **FR-003:** Entities must form composition and resolution relationships without
  conflating biological containment with numerical ownership.
- **FR-004:** Entity types must cover particles, atoms, residues, molecules,
  complexes, fields, membranes, reactions, networks, cells, and user-defined
  domain objects.
- **FR-005:** Molecular topology must distinguish atoms, bonds, constraints,
  residue identity, protonation state, stereochemistry, charge model, and force
  field provenance.
- **FR-006:** A scenario description may ask an agent to construct repeated
  entities, but generated output must pass a bounded typed schema, physical
  invariants, provenance requirements, and resource preflight before execution.
- **FR-007:** Model-generated scientific artifacts are proposals. They cannot
  become active without independent validation evidence.

### 6.2 Model and equation representation

- **FR-010:** Every active node must reference an explicit model descriptor and
  version.
- **FR-011:** A model descriptor must identify equations, energy terms or
  transition rules, parameters, units, solver, backend, numerical tolerances,
  and applicability assumptions.
- **FR-012:** Force and energy terms must be individually inspectable and
  attributable in the debugger.
- **FR-013:** Learned potentials and closures must declare training-domain
  provenance, uncertainty or out-of-domain detection, energy/force consistency,
  symmetry constraints, and fallback behavior.
- **FR-014:** A failed or unavailable backend must return a typed failure. It must
  never substitute a cheaper or deterministic model silently.
- **FR-015:** Numerical divergence, non-finite state, constraint failure,
  excessive drift, or exhausted work budget must become an epistemic event and
  may trigger refinement, rollback, alternate validated solver selection, or
  abstention.
- **FR-016:** Every equation term must declare implementation class
  `symbolic`, `learned`, or `hybrid`, input/output units, owner, model/parameter
  version, and whether gradients, energy, forces, or transition probabilities
  are authoritative.
- **FR-017:** A learned-model manifest must hash the architecture and weights and
  identify training/validation data provenance, license, preprocessing, chemical
  and thermodynamic domain, symmetries/equivariances, output semantics,
  calibration method, uncertainty method, and qualified hardware/backend.
- **FR-018:** Learned predictions must return typed aleatoric and epistemic
  uncertainty, calibrated bounds where available, and an out-of-domain decision.
  An uncalibrated model score cannot be relabeled as confidence or probability.
- **FR-019:** Hybrid equations must expose their symbolic base and learned
  correction or gate separately. Conservation, dimensional, symmetry,
  energy/force consistency, held-out residual, and independent-oracle checks run
  on the combined result before activation. Missing weights, OOD inputs, failed
  calibration, or residual violations produce typed abstention, never a silent
  symbolic or neural fallback.

### 6.3 Coupling and adaptivity

- **FR-020:** The scenario must be represented as a directed resolution and
  coupling graph, not a fixed inheritance tree.
- **FR-021:** Every coupling edge must define transferred state, units, temporal
  interpolation, spatial restriction/prolongation, conservation targets,
  uncertainty propagation, and failure semantics.
- **FR-022:** Refine and coarsen transitions must be transactional: prepare,
  validate, compare overlap observables, commit, and journal; failed transitions
  leave the prior validated state active.
- **FR-023:** Refinement must avoid double-counting interactions across the
  interface.
- **FR-024:** Coarsening must preserve declared observables or distributions and
  retain enough provenance or latent state to support a defined backmapping
  contract.
- **FR-025:** Resolution switching must use hysteresis and minimum dwell times to
  avoid thrashing.
- **FR-026:** Viewer zoom may produce a refinement request, but the runtime must
  also satisfy physical error, consistency, and resource policies before
  committing it.
- **FR-027:** A high-energy event, reaction, bond strain, charge-transfer signal,
  or out-of-domain score may trigger local refinement independent of the camera.
- **FR-028:** Multiple local regions may use different resolutions concurrently.
- **FR-029:** The active resolution map and every transition must be visible in
  the observation stream.

### 6.4 Locality and long-range interactions

- **FR-030:** Short-range interactions must use bounded spatial data structures,
  such as cell lists or Verlet neighbor lists.
- **FR-031:** Long-range electrostatics must use a declared method and tolerance,
  such as Ewald, PME, reaction field, or a qualified multipole method.
- **FR-032:** External influence at a focused viewport must be represented as a
  boundary operator or field with provenance and uncertainty, not an unexplained
  scalar constant.
- **FR-033:** Expanding the explicit region must replace the corresponding
  boundary approximation without counting both.
- **FR-034:** A force family may be inactive only through an applicability rule or
  negligibility certificate that bounds its effect below the scenario tolerance.
- **FR-035:** Infinite domains must be represented by finite computational domains,
  periodicity, open-boundary methods, reservoirs, or analytically justified
  asymptotic fields. The runtime must not attempt an unbounded sum.

### 6.5 Time, stochasticity, and ensembles

- **FR-040:** The system must distinguish physical time, integration time step,
  scheduler tick, observation time, viewer frame time, and wall-clock time.
- **FR-041:** Multirate models must declare synchronization points and temporal
  interpolation/extrapolation rules.
- **FR-042:** Stochastic kernels must use explicit splittable random streams whose
  identity is journaled.
- **FR-043:** Statistical claims must arise from declared ensembles or sampling
  methods, not a single trajectory.
- **FR-044:** Binding and folding workflows must support enhanced sampling,
  replica or path methods, free-energy estimators, and convergence diagnostics
  through backend capabilities.
- **FR-045:** Exact replay and statistical replay must be distinct result classes.

### 6.6 Biological computation

- **FR-050:** Reaction and binding circuits must express species, sites, states,
  stoichiometry, rates or free energies, spatial constraints, and provenance.
- **FR-051:** Rule-based biological models must avoid enumerating combinatorial
  species when a validated rule representation is available.
- **FR-052:** Molecular circuit behavior must connect to physical realizations at
  a declared scale rather than remain an ungrounded logical graph.
- **FR-053:** Sequence-to-structure models may propose starting structures and
  confidence, but structure prediction must remain distinct from dynamics,
  thermodynamics, kinetics, and causal mechanism.
- **FR-054:** Molecular outputs may feed network and cell models only through
  explicit coarse-graining, parameterization, or evidence edges.
- **FR-055:** Organism-level side-effect claims require additional pharmacology,
  metabolism, transport, gene-regulation, immune, and population models plus
  empirical validation; atomistic binding alone is insufficient.

### 6.7 Agents and circuits

- **FR-060:** Scenario construction, partitioning, execution, validation, and
  analysis must be separate bounded circuit stages.
- **FR-061:** Agents may propose models, parameters, partitions, experiments, and
  refinement regions but cannot directly activate unvalidated scientific state.
- **FR-062:** Parallel work must be isolated by scenario partition and merged
  through typed, associative or explicitly ordered reductions.
- **FR-063:** Durable checkpoints must include canonical state, resolution graph,
  backend identities, random streams, model versions, and observation cursor.
- **FR-064:** Resume must reject incompatible backend, schema, force-field, or
  model identities rather than silently migrate scientific state.
- **FR-065:** Policies must bound filesystem, network, native backend, model,
  compute, memory, GPU, and export effects.
- **FR-066:** A discovery circuit must separate language-model proposal,
  deterministic candidate construction, scientific preflight, simulation,
  ensemble analysis, independent comparison, ranking, and human review.
- **FR-067:** Candidate molecules, bonds, mechanisms, circuits, and equation
  adaptations must carry immutable lineage, generation rationale, prior-art
  search scope, model/equation version, assumptions, uncertainty, and every
  rejection reason.
- **FR-068:** Candidate selection may optimize declared multi-objective
  scientific observables and information gain under explicit diversity and
  resource bounds. A model score or visually plausible interaction cannot serve
  as binding, efficacy, novelty, toxicity, or clinical evidence.
- **FR-069:** Active-learning feedback may consume only typed simulation or
  experimental evidence with provenance and validity domains. It must not learn
  from illustrative geometry, unvalidated predictions, or agent prose presented
  as ground truth.

### 6.8 Inspection and visualization

- **FR-070:** One versioned observation schema must drive the Sema debugger,
  Rerun native viewer, web viewer, and recordings.
- **FR-071:** Every frame must identify scenario id, run id, physical time,
  scheduler tick, state version, resolution version, and causally included input
  prefix.
- **FR-072:** Geometry, fields, plots, equations, logs, and transitions must share
  synchronized timelines.
- **FR-073:** Selecting an entity must reveal active model, equation terms,
  parameter values, units, backend, neighbors/couplings, uncertainty, error
  budget, provenance, and last transition.
- **FR-074:** Electron density may be rendered as an isosurface or probabilistic
  field. It must not be mislabeled as a measured classical electron trajectory.
- **FR-075:** Visualization may downsample for frame rate, but the frame must state
  what was sampled or aggregated and link to the canonical checkpoint.
- **FR-076:** The viewer must not calculate forces, horizons, model selection,
  uncertainty, or scientific policy.
- **FR-077:** Visual-only geometry and uncertainty envelopes must be labeled as
  projections rather than physical or statistical evidence.
- **FR-078:** Every rendered primitive must carry a canonical `EntityId`, typed
  scale, source state version, observation id, and fidelity class. A decorative
  primitive must use a visual-only id and cannot masquerade as simulation state.
- **FR-079:** Fidelity classes are `canonical`, `derived`, `interpolated`,
  `illustrative`, and `unknown`. The active class and source-frame age must be
  visible on selection and available to recordings.
- **FR-080:** Semantic visual levels must cover fields/particles, atoms/bonds,
  molecular surfaces/polymers/membranes, organelles/cells, and multicellular or
  tissue fields. An unsupported level renders an explicit unknown state instead
  of procedurally inventing scientific detail.
- **FR-081:** A scale transition must preserve selection identity and expose the
  `refine`, `coarsen`, `compose`, `restrict`, or `prolong` edge used. Cross-fades
  and geometric interpolation remain labeled visual operations.
- **FR-082:** Molecular ribbons, solvent surfaces, membrane meshes, cell
  cutaways, fluorescence-like filament views, density maps, and reconstruction
  images must record whether geometry is measured, simulated, reconstructed, or
  illustrative plus the source algorithm and parameters.
- **FR-083:** Viewer-side work may tessellate, shade, cull, interpolate geometry,
  and compose images. It must not infer organelles, interactions, forces,
  uncertainty, or missing lower-scale entities.
- **FR-084:** Picking an atom, molecule, membrane component, organelle, cell, or
  field region must resolve to the typed Sema entity, active equations,
  assumptions, evidence, and upstream/downstream resolution edges.
- **FR-085:** Visual edits must compile to bounded typed requests with preview,
  validation, and prepare–validate–commit semantics. Rejected edits leave both
  scientific and committed visual state unchanged.
- **FR-086:** Rerun is the first synchronized debugger and recording projection.
  Specialized molecular, volume, or GPU renderers may consume the same
  observation stream, but cannot introduce a second scientific state schema.
- **FR-087:** Every canonical frame must bind each active entity to a model
  version, equation version, parameter version, live state values, evaluated term
  contributions, residuals, constraints, and the cause of every change since the
  preceding frame.
- **FR-088:** Continuous state evolution, parameter adaptation, and structural
  equation replacement are distinct events. State values may advance every
  integrator step; parameter and equation versions change only through recorded
  validated transitions.
- **FR-089:** The debugger must render geometry and fields beside synchronized
  live equation text, term values, conservation residuals, and transition diffs.
  Scrubbing to a frame restores both the visual state and the exact equation
  state that produced it.
- **FR-090:** A programmatic cell, molecule, field, or boundary edit compiles to a
  candidate typed equation graph and parameter/state delta. Unit, topology,
  applicability, evidence, stability, resource, and policy gates run before
  activation; agent-generated equations have no privileged authority.
- **FR-091:** After commit, the updated equation graph drives subsequent
  scientific frames and their real-time projections. Preview or illustrative
  geometry cannot be sampled as committed initial or boundary state.

## 7. Scientific and epistemic requirements

- **SR-001:** Every result states its assumptions, validity region, uncertainty,
  provenance, numerical method, and evidence class.
- **SR-002:** Evidence classes distinguish at least measured, experimentally
  calibrated, independently simulated, analytically derived, numerically
  verified, learned, proposed, and unknown.
- **SR-003:** Numerical error, parameter uncertainty, model-form uncertainty,
  coarse-graining error, sampling error, data uncertainty, and backend/platform
  variability remain separately inspectable.
- **SR-004:** Conservation targets include energy, momentum, charge, mass,
  stoichiometry, probability, and chemical potential when applicable; each model
  declares which targets are exact, approximate, thermostatted, exchanged, or
  inapplicable.
- **SR-005:** Thermostat and barostat interactions are explicit exchanges with an
  environment, not conservation failures.
- **SR-006:** Adaptive interfaces validate overlap observables such as energy,
  forces, density, radial distributions, free energy, flux, or reaction rates as
  appropriate to the coupling.
- **SR-007:** Emergent-property claims require a declared observable, ensemble,
  finite-size analysis, and independent reference—not visual impression.
- **SR-008:** Force-field or learned-potential applicability is checked for
  chemical elements, bonding environments, charge/protonation states,
  temperature/pressure, and configuration domain.
- **SR-009:** Protonation, tautomer, stereochemical, solvent, ionic-strength, and
  boundary alternatives are modeled as explicit hypotheses or ensembles.
- **SR-010:** Binding results distinguish pose, interaction energy, free-energy
  estimate, kinetic estimate, and experimental affinity.
- **SR-011:** Folding results distinguish structure proposal, local relaxation,
  equilibrium ensemble, pathway hypothesis, and kinetic evidence.
- **SR-012:** A generated or learned model that lacks validation produces
  `proposed` or `unknown`, never `verified`.
- **SR-013:** Consequential predictions fail closed when the requested horizon or
  validation evidence is absent.
- **SR-014:** Every omission must be revisitable: the debugger can explain why a
  term is inactive and what threshold would activate or refine it.

## 8. Performance and systems requirements

- **PR-001:** Performance is reported as simulated physical time per wall time,
  step latency, observation latency, frame latency, atoms or particles per
  second, memory, host-device transfer, GPU occupancy when available, and energy
  drift at the same accuracy.
- **PR-002:** “Real time” must name one of three contracts: interactive inspection,
  live wall-clock coupled execution, or simulated-time parity. No unqualified
  real-time claim is permitted.
- **PR-003:** Interactive inspection targets are independent of scientific
  throughput. The viewer may remain responsive while a scientifically valid
  simulation advances more slowly.
- **PR-004:** A 2-fs atomistic step requires 500 million steps to simulate one
  microsecond. Scenarios must therefore define achievable time horizons and use
  enhanced sampling or coarser models when direct time integration is
  insufficient.
- **PR-005:** Hot-loop coordinates, velocities, forces, neighbor lists, and field
  arrays must not cross a JSON boundary per step.
- **PR-006:** Backend adapters must support bounded zero-copy or bulk binary
  interchange where safe; observation serialization occurs at a lower declared
  cadence.
- **PR-007:** GPU and CPU profiles are qualified separately. CPU success cannot be
  reported as GPU support.
- **PR-008:** Deterministic and fast modes are separate profiles; nondeterministic
  GPU reductions must be disclosed and statistically validated.
- **PR-009:** Spatial and temporal work, memory, output, and checkpoint growth are
  preflighted and bounded.
- **PR-010:** Distributed runs require partition ownership, halo exchange,
  collective failure semantics, checkpoint consistency, and reproducibility
  evidence.
- **PR-011:** Rust is the control/runtime implementation language, but mature
  C++/CUDA/HIP scientific engines may remain behind narrow pinned adapters. A
  rewrite is justified only by measured correctness, integration, or performance
  needs.
- **PR-012:** No benchmark may compare different scientific accuracy, force
  fields, sampling depth, or hardware and present the result as an implementation
  speedup.
- **PR-013:** Simulation-state publication cadence and display refresh rate are
  distinct. The first renderer targets `60 Hz` interaction and at least `30 fps`
  display on its qualified scene while canonical scientific frames target
  `10 Hz`; interpolated display frames show both bounding source-frame ids.
- **PR-014:** Level-of-detail selection must be deterministic from camera,
  semantic scale, declared visual error, and GPU/memory budget. It cannot feed
  back into physics without a separately accepted refinement request.
- **PR-015:** Viewer frame time, upload bytes, resident GPU memory, primitive
  count, source-frame age, pick latency, dropped/coalesced frames, and
  interpolation ratio are measured per qualified visual profile.
- **PR-016:** Publication-quality offline rendering and interactive scientific
  inspection are separate profiles. Offline beauty renders cannot satisfy
  latency gates or add scientific evidence.
- **PR-017:** Every operation that can remain declarative, typed, checked, and
  auditable in Sema must remain Sema-owned. Native code owns only a bounded hot
  kernel or mature engine capability, never model meaning, evidence policy,
  resolution state, or scientific result classification.
- **PR-018:** C and C++ enter through hash-pinned `c.abi`/`cpp.abi` wrappers over
  a stable C ABI. Raw C++ ABI exposure and Python/JSON work in a per-step hot
  loop are prohibited. Sema AOT or Rust is preferred for compact project-owned
  kernels; mature ecosystem kernels are bound rather than translated.
- **PR-019:** Device profiles distinguish CPU SIMD, Apple Metal/MPS/MLX,
  NVIDIA CUDA, AMD HIP, and browser WebGPU/WebGL. Availability alone is not
  qualification. Each selected profile records the actual device, artifact and
  model hashes, precision, tolerance, oracle evidence, measured p95 latency,
  throughput, resident memory, transfer bytes, zero-copy status, and failure
  behavior.
- **PR-020:** Native acceleration selection is fail-closed and evidence-driven:
  filter by operation, precision, tolerance, accuracy, memory, and measured
  gates; then minimize p95 latency, maximize throughput, minimize transfer, and
  prefer zero-copy. Accelerator brand is only a final tie-break. There is no
  silent CPU or alternate-device fallback.
- **PR-021:** Apple unified-memory profiles should avoid redundant host/device
  copies and may use MLX for learned/tensor kernels, MPS for qualified framework
  kernels, and Metal/WebGPU for rendering or custom compute. NVIDIA profiles use
  CUDA and AMD profiles use HIP only where the operation and same-tolerance
  oracle have been qualified. Neural Engine/APU use requires an explicitly
  supported runtime and separate evidence; the hardware label alone proves
  nothing.
- **PR-022:** A hot path is promoted from Sema/host implementation to native or
  device execution only after bounded profiling shows that it misses its
  declared latency, throughput, memory, or transfer gate. Differential oracle
  parity and failure tests must pass before the promoted profile becomes active.

## 9. Reliability, governance, and safety

- **RR-001:** No mock, stub, fake fallback, placeholder force, or deterministic
  substitute may execute in a claimed scientific run.
- **RR-002:** Test fixtures and toy deterministic engines must be explicit and
  cannot produce a scientific evidence class.
- **RR-003:** Native engines, model weights, force fields, and parameter databases
  are immutable, hash-bound inputs with licenses and provenance.
- **RR-004:** Backend crashes, partial writes, and device loss must leave the last
  durable checkpoint recoverable and the active evidence state honest.
- **RR-005:** Input structures and generated scenarios are validated before native
  execution to bound atoms, bonds, grid cells, reactions, output, and work.
- **RR-006:** External native execution remains policy-gated and isolated to the
  extent supported by the qualified platform.
- **RR-007:** Dual-use biological design is governed by scoped access, audit,
  review, and export policy. The framework must not turn unreviewed generated
  designs into wet-lab instructions.
- **RR-008:** Drug, toxicity, efficacy, and clinical conclusions require human
  scientific review and external experimental evidence.
- **RR-009:** Failed validation, out-of-domain input, or missing evidence must
  stop activation rather than lower tolerances automatically.

## 10. Initial vertical slice

The first implementation must prove the architecture, not the entire biological
vision.

### 10.1 Selected technical benchmark

The first executable vertical is `ala2_explicit_v1`: capped alanine dipeptide
in explicit water. It is deliberately a backend-parity benchmark before it is
an adaptive-resolution demonstration.

The pinned baseline is:

- the OpenMM Cookbook `alanine-dipeptide-water.pdb` input at revision
  `f8327a822369d0e1ffa2a51949c527a249441719`, used only as a byte-pinned
  structure input and example workflow;
- OpenMM `8.5.0` source tag
  `b55e60882dffcddb2532cceda4201c0fdc9ec2d5`;
- `amber19-all.xml` with `amber19/tip3pfb.xml`, PME, a `1 nm` direct-space
  cutoff, hydrogen-bond constraints, and fully recorded platform properties;
- the OpenMM `Reference` platform as the cross-platform numerical baseline, plus
  a direct OpenMM invocation on the exact platform, precision, and property set
  used by every Sema-mediated adapter profile;
- immutable topology, coordinates, periodic box, serialized `System`,
  integrator configuration, initial velocities, random seeds, and SHA-256
  digests for every input and generated artifact.

Production sampling may use a pinned `LangevinMiddleIntegrator` at `300 K`,
`1 ps^-1`, and `2 fs`, but stochastic trajectory identity is not an acceptance
criterion. A separate deterministic parity lane uses pinned positions and
velocities, a `VerletIntegrator` at `1 fs`, and no thermostat or barostat.

The first vertical must demonstrate:

1. exact topology, particle ordering, masses, constraints, box, and parameter
   identity between direct OpenMM and Sema-mediated construction;
2. same-platform potential-energy and per-particle-force parity;
3. minimization parity on final energy and maximum force, without requiring
   coordinate identity between equivalent minima;
4. short-NVE parity for step/time accounting, sampled state, and energy drift;
5. platform/precision-specific tolerances calibrated from same-platform
   direct-repeat runs, with `Reference` used only to quantify
   legitimate platform differences; bounds are frozen before adapter results
   are inspected;
6. no extra adapter tolerance beyond the same-platform backend repeatability;
7. typed failure for bad topology, missing parameters, unsupported platform,
   non-finite state, or exhausted bounds;
8. synchronized Rerun and debugger views that can be disabled without changing
   scientific output.

The Cookbook is input provenance and a reproducible example, not the validation
oracle. Acceptance is against a direct invocation of the same pinned OpenMM
kernel and immutable artifacts.

The later `ala2_phi_psi_v1` coarse node marginalizes solvent and fast atomistic
degrees of freedom into a validated free-energy representation over the
backbone `phi`/`psi` coordinates. That atomistic-to-coarse edge is a separate
milestone and does not block initial OpenMM parity.

A second small reactive benchmark exercises a fixed QM/MM partition only after
the atomistic and coarse-state gates pass.

### 10.2 Selected biological showcase

The first biological subproblem is `insulin_dimer_aq_v1`: human-insulin
monomer/dimer association in one declared zinc-free, ligand-free aqueous
condition. A dimer extracted from human-insulin PDB entry `1TRZ` may seed
geometry, but a crystal structure is not evidence for solution thermodynamics.

The primary observable is the association potential of mean force over
monomer separation with explicit orientational/interface coordinates. A
standard-state dimerization free energy may be reported only after restraint,
Jacobian, finite-box, convergence, and standard-state corrections are explicit.
Secondary observables are native-interface contact fraction, interchain
hydrogen bonds, monomer structural integrity, secondary structure, and
solvent-accessible area. Kinetics are out of scope until separately calibrated.

This is a tractable self-association subproblem, not yet a formulation claim.
Zinc-coordinated hexamers, phenol/cresol stabilization, insulin analogues, and
aggregate release become a later formulation stage after the dimer protocol
and metal/ligand models have independent evidence.

### 10.3 Explicitly deferred

The first slice does not claim spontaneous protein folding from sequence, exact
binding affinity, adaptive bond-breaking QM/MM, whole-cell simulation, side-effect
prediction, or Standard Model execution.

## 11. Acceptance criteria for the research specification

The design is ready for implementation planning only when:

- every requested concept maps to an existing Sema construct, an additive library
  abstraction, a backend capability, or an explicit research gap;
- the first observable and biological scenario are selected;
- “real time” is assigned a measurable contract;
- the canonical resolution graph and coupling invariants are agreed;
- the initial backend and validation oracle are pinned;
- approximation, uncertainty, and evidence types are specified;
- no viewer-side scientific computation exists;
- no new keyword is proposed without a demonstrated semantic requirement;
- every implementation milestone has a falsifiable scientific acceptance gate;
- clinical and biosafety boundaries are explicit.

## 12. Phase 0 decision record

The project owner accepted the recommended defaults on 2026-07-16. These
answers close architectural ambiguity while preserving scientific gates:

1. **First biological target:** human-insulin self-association. The first
   tractable subproblem is zinc-free aqueous monomer/dimer association;
   hexamer/excipient formulation behavior follows only after that gate.
2. **Kernel ownership:** Sema owns canonical meaning, policy, evidence, and
   adaptation. Pinned OpenMM and later specialized engines own only their
   qualified numerical kernels. Reimplementation is not a goal.
3. **Meaning of real time:** interactive inspection. It does not mean
   physical-time parity. On the Apple Silicon baseline, the viewer targets
   `10 Hz`, entity-selection response is at most `250 ms` p95, and displayed
   canonical-frame age is at most `500 ms` p95 when frames are available.
   Missed targets are reported and never alter integration.
4. **First required transition:** atomistic explicit-solvent alanine dipeptide
   to a coarse `phi`/`psi` free-energy state at durable checkpoints. Spatial
   adaptive solvent, concurrent dual resolution, and QM/MM remain later work.
5. **Primary observable:** exact energy/force/minimization/NVE parity for the
   initial vertical; equilibrium `phi`/`psi` free energy and basin populations
   for the first coarse edge; association PMF for the insulin subproblem.
6. **Reference environment:** OpenMM `Reference` is the cross-platform
   numerical baseline. Every qualified adapter is compared first with a direct
   OpenMM invocation on the same platform, precision, and property set. Apple
   Silicon OpenMM `CPU` is first; NVIDIA GPU is a later profile with its own
   direct-platform parity and Reference comparison.
7. **Experimental evidence:** the OpenMM direct run is the technical oracle.
   PDB `1TRZ` and `2HIU` are structural provenance only. A condition-matched,
   public solution thermodynamics dataset must be selected and preregistered
   before Phase 6; absence of one blocks a validated association claim.
8. **Design authority:** agents may propose bounded simulations and protocols.
   Candidate molecules, sequences, circuits, or wet-lab instructions remain
   outside the first release and require a separately reviewed policy.
9. **Visualization fidelity:** Phase 3 delivers truthful atomistic and coarse
   geometry, forces, energies, fields, uncertainty, and evidence. Phase 10 adds
   a continuous semantic LOD from fields and atoms through molecules, membranes,
   organelles, cells, and tissue views. Electron-density and live QM-region views
   activate only when their scientific backends supply qualified data; otherwise
   they render as unavailable, never as invented detail.
10. **Publication intent:** an open research prototype and Sema
    language/architecture paper. It is not a clinical or production
    drug-design platform.

No new Sema keyword is authorized by this decision record.
