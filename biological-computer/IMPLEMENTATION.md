# Sema Multiscale Biological Computer Implementation Plan

## 1. Working contract

This is a plan, not an implementation report. No milestone may be marked complete
because a type, adapter, UI, or sample file exists. Completion requires the
observable scientific and runtime evidence listed here.

The project extends the architecture proven by `sema/pilot`:

- canonical causal state and decisions remain in Sema;
- additive Sema libraries are preferred over new grammar;
- numerical backends fail typed and never silently fall back;
- one versioned frame schema drives debugger, native viewer, web viewer, and
  recording;
- host code performs transport and projection only;
- every claimed scientific result has an independent oracle.

### 1.1 Evidence-gate policy

Every phase has one of four honest states:

- `not_started`: no executable artifact;
- `implemented_unvalidated`: real code exists but its acceptance evidence is
  absent, insufficient, or outside the qualified profile;
- `validated`: every positive and negative gate ran on the declared backend,
  platform, dataset, and tolerance profile;
- `blocked`: a required engine, dataset, hardware profile, reference, or
  scientific qualification is unavailable.

Only `validated` completes a phase. Types, fixtures, deterministic toy systems,
viewer output, typed `BackendUnavailable`, or successful compilation are useful
artifacts but cannot promote scientific status. A blocked phase stays red while
independent later scaffolding may proceed; no later scientific claim may depend
on fabricated output or a silent replacement backend.

This policy operationalizes the research critique: effective theories are
explicit contracts, coarse models declare marginalization, viewport actions are
requests, emergence is an ensemble observable, and molecular or biological
claims require condition-matched evidence.

## 2. Current Sema readiness

### 2.1 Usable now

| Need | Existing Sema capability | Use |
| --- | --- | --- |
| Domain objects | `struct`, `enum`, traits, generics, invariants, operators | Entities, topology, model descriptors, coupling ports |
| Mathematical declarations | `equation`, exact/approximate math, dense/sparse CPU tensors | Control equations, validation math, small transforms |
| Contracts | `require`, `ensure`, `check`, `invariant` | Boundaries, conservation, activation gates |
| Capabilities and policy | effect rows, `policy`, governed native bridges | Backend and export authority |
| Durable execution | `agent`, `circuit`, journals, replay/debug | Scenario and coupled-run orchestration |
| Bounded parallel work | `parallel`, isolated circuit fan-out | Replicas and independent analysis at orchestration granularity |
| Physical quantities | `std.quantities` | Bounded SI values and dimensional checks |
| Epistemic state | `std.epistemic` | Evidence, assumptions, uncertainty, horizon, unknown/abstain |
| Adaptive lifecycle | `std.adaptive_dynamics` | Proposed/validated/active/retired models, hysteresis, audit |
| Interop | Python, JavaScript, C ABI | Pinned scientific engines through narrow adapters |
| Visualization pattern | `sema/pilot` causal frames plus Rerun | Reuse schema and thin-projection discipline |

### 2.2 Missing before a credible first vertical

- molecular identity, topology, coordinates, periodic box, and force-field types;
- molecular units beyond the small current `std.quantities` catalog;
- immutable backend and parameter manifests;
- a typed binary bulk-state ABI;
- pinned OpenMM adapter with exact capability and error mapping;
- explicit random-stream identity;
- approximation, applicability, and negligibility contracts;
- resolution graph and transactional transition records;
- energy/force/conservation observation schema;
- Rerun molecular projection;
- direct-backend differential oracle and benchmark fixture;
- resource preflight for particles, pairs, output, checkpoints, and device memory.

### 2.3 Missing before high-performance multiscale claims

- qualified device tensors and GPU buffer ownership;
- zero-copy host/device/backend interchange or measured bounded copies;
- multirate scheduler with coupling barriers and rollback;
- atomistic/coarse restriction, prolongation, backmapping, and compensation;
- ensemble execution and convergence contracts;
- enhanced-sampling/free-energy backend integration;
- PDE/DAE/stiff/event solvers and mesh/field types;
- reverse-mode AD and sensitivity support;
- adaptive QM/MM partition and interface validation;
- distributed partitioning, halo exchange, collective failure, and checkpointing;
- controlled CPU/GPU/platform performance matrices.

## 3. Phase plan

### Phase 0 — Decisions and benchmark contract

**Deliverables**

- select the first technical system, biological system, observable, resolution
  transition, backend, reference dataset, and hardware profile;
- define the meaning of real time;
- freeze the first observation and result schemas;
- record non-goals and safety boundary;
- decide whether external kernels are accepted as the initial architecture.

**Exit gate**

Every item in `SPECIFICATION.md` §12 has an answer or an explicitly deferred
owner decision. No compiler or backend code begins while the target observable or
oracle is ambiguous.

**Phase 0 status:** closed on 2026-07-16 by owner acceptance of the recommended
defaults in `SPECIFICATION.md` §12.

**Selected baseline**

| Decision | Baseline |
| --- | --- |
| Technical system | `ala2_explicit_v1`, capped alanine dipeptide in explicit water |
| Input | OpenMM Cookbook `alanine-dipeptide-water.pdb` at `f8327a822369d0e1ffa2a51949c527a249441719` |
| Kernel | OpenMM `8.5.0` tag `b55e60882dffcddb2532cceda4201c0fdc9ec2d5` |
| Force field | `amber19-all.xml` + `amber19/tip3pfb.xml`, PME, `1 nm`, hydrogen-bond constraints |
| Oracle | Direct OpenMM on the same platform/property set; `Reference` is the cross-platform baseline |
| First runtime | OpenMM `CPU` on Apple Silicon, compared with direct OpenMM `CPU`; GPU qualifies separately |
| Deterministic lane | Pinned positions/velocities, Verlet `1 fs`, no thermostat/barostat |
| First coarse edge | Atomistic state to validated `phi`/`psi` free-energy state at checkpoints |
| Biological subproblem | Zinc-free aqueous human-insulin monomer/dimer association |
| Real time | Interactive viewer, not physical-time parity |

Exact package, XML, structure, generated `System`, state, and result hashes are
written into the benchmark manifest before execution.

### Phase 1 — Pure Sema domain and evidence model

**Deliverables**

- molecular identities, elements/isotopes, atoms, bonds, residues, molecules,
  complexes, coordinate frames, periodic domains, and topology;
- model, solver, backend, force-field, parameter, and learned-potential manifests;
- approximation, applicability, omission, and negligibility contracts;
- resolution graph and coupling-edge descriptors;
- molecular units and conversions built on `std.quantities`;
- result classes and versioned observation envelope.

**Constraints**

- no native engine call;
- no new keyword;
- explicit upper bounds on entities, bonds, graph edges, parameters, and evidence;
- immutable canonical identity distinct from array indexes.

**Exit gate**

`sema check` is warning-free; strict execution and Silver assurance prove units,
topology invariants, graph ownership, approximation propagation, no
interaction-term double ownership, and rejected unvalidated transitions.

### Phase 2 — Pinned OpenMM vertical

**Deliverables**

- immutable OpenMM `8.5.0`, Cookbook input, force-field XML, system, platform,
  coordinates, velocities, seeds, and integrator manifests;
- `ala2_explicit_v1` constructed with `amber19-all.xml`,
  `amber19/tip3pfb.xml`, PME, a `1 nm` direct cutoff, hydrogen-bond constraints,
  and bounded explicit water;
- Rust/C adapter using bulk arrays and typed errors;
- bounded system construction, minimization, deterministic integration,
  stochastic integration, checkpoint, and observation operations;
- direct OpenMM invocations outside Sema on both the `Reference` and exact
  Apple Silicon `CPU` platform/property profiles;
- OpenMM `CPU` qualification against direct OpenMM `CPU`, with `Reference`
  comparison recorded separately;
- measured bridge overhead with no hot-loop JSON or per-step foreign-language
  object reconstruction.

**Exit gate**

The tolerance manifest is backend/platform/precision-specific. Same-platform
direct-repeat bounds are frozen before Sema-mediated results are inspected, and
adapter parity may add no tolerance beyond that measured repeatability.
`Reference` comparisons quantify platform differences; they cannot excuse a
difference between direct and Sema-mediated execution on the same profile.

The gate requires:

- exact atom count, ordering, topology, periodic box, masses, constraints,
  charges, parameter identity, and serialized-input hashes;
- potential energy and per-particle forces within the strict deterministic
  parity profile;
- minimization agreement on final potential energy and maximum force, without
  demanding identical coordinates for equivalent minima;
- a pinned `10 ps` NVE run at `1 fs` with exact step/time accounting and
  agreement on sampled energy, force, state, and total-energy drift;
- a separately labeled Langevin run whose trajectory is evaluated
  statistically, never by stochastic pointwise identity;
- cross-platform Reference bounds that never weaken direct same-platform parity;
- typed failure for missing plugins, unsupported platform or precision, bad
  topology, non-finite state, incompatible checkpoint, or exhausted resources.

### Phase 3 — Causal molecular debugger

**Deliverables**

- versioned molecular observation schema;
- Rerun native, local-web, and recording projection;
- atom/bond/molecule geometry, periodic cell, forces, energies, temperature,
  residuals, and backend diagnostics;
- entity selection mapped to Sema model/equation/parameter/evidence identity;
- synchronized debugger and Rerun timeline;
- bounded frame downsampling with canonical checkpoint links.

**Exit gate**

One scenario emits identical canonical frame fields to native, web, and recording
modes. Browser verification proves that selecting an entity reveals the same
state version and physical time shown in the numerical record. Disabling the
viewer leaves scientific outputs byte- or tolerance-equivalent.

### Phase 4 — First atomistic-to-coarse edge

This phase begins only after the standalone OpenMM parity vertical passes. It
does not make initial backend correctness depend on adaptive resolution.

The selected edge is `ala2_aa_to_phi_psi_v1`. The fine node is the explicit
solvent atomistic ensemble. The coarse node is a calibrated equilibrium
free-energy representation over backbone `phi`/`psi`, with solvent and fast
degrees of freedom explicitly marginalized.

**Deliverables**

- a pinned training ensemble and an independent held-out atomistic ensemble;
- a versioned `phi`/`psi` free-energy surface and basin definition;
- one neurosymbolic coarse potential whose interpretable periodic symbolic basis
  and learned residual remain separately observable, uncertainty-calibrated,
  OOD-gated, and validated on the held-out ensemble;
- restriction from atomistic checkpoints to coarse coordinates and evidence;
- prolongation through a versioned conditional atomistic microstate ensemble;
- explicit records of information loss, introduced randomness, and unsupported
  observables;
- error trigger, viewport request, hysteresis, dwell, and resource policy;
- prepare–validate–commit state replacement at durable checkpoints;
- rollback and unavailable-refinement outcomes.

**Exit gate**

- equilibrium `phi`/`psi` free energy and basin populations agree between
  held-out fine and coarse ensembles under a preregistered statistical test;
- no energy, force, solvent, or kinetic fidelity is claimed by the coarse node;
- every prolongated microstate passes topology, overlap, energy, and bounded
  equilibration checks before commit;
- missing compatible backmapping evidence blocks refinement without mutating
  active state;
- adaptive execution demonstrates lower measured cost at equal error in the
  declared equilibrium observable;
- viewport requests cannot bypass scientific or resource validation;
- dwell and hysteresis prevent repeated threshold crossings from thrashing.

Spatial adaptive solvent, concurrent mixed-resolution forces, density or
chemical-potential compensation, and Hamiltonian interface continuity are
explicit later milestones.

### Phase 5 — Ensemble and rare-event evidence

**Current status (2026-07-16): partially implemented; exit gate remains red.**
The runnable Sema vertical now executes four independent seeded alanine
Langevin replicas, emits basin populations, PMF means/SEM, autocorrelation-based
effective sample size, transition counts, and split-$\hat R$, and projects the
result into a separate Rerun evidence tab. The bounded result is correctly
`converged=false` ($\hat R=1.4434$, effective samples $=6.01$), so it remains
exploratory. A separate eight-replica OpenMM well-tempered-metadynamics
double-well benchmark meets its preregistered exact symmetry reference
($P_\mathrm{left}=0.4517$, $\Delta F=-1.1496\ \mathrm{kJ\,mol^{-1}}$) and
demonstrates the enhanced-sampling adapter plus exact-versus-statistical replay
classes, but is explicitly only a technical benchmark.

The approved technical learned-model profile is now runnable:
`mace-torch==0.3.16` is manifest/lock pinned, the MIT-licensed
MACE-MP-0a small checkpoint is URL- and SHA-256-pinned
(`2ddb079cee0e131eaaf6912ba581b394551ead283e95c99cfe78c605d10b5736`,
32,581,838 bytes), and an independent direct ASE/MACE invocation matches the
Sema bridge exactly for the preregistered eight-atom silicon measurements.
Finite-difference force ($5.82\times10^{-7}\ \mathrm{eV\,\AA^{-1}}$),
translation, and geometry-perturbation checks pass, and the evidence appears in
a dedicated Rerun tab. This is a materials-domain adapter validation only:
the result records `uncertainty_available=false`,
`domain_status=composition_supported_geometry_unqualified`, and
`molecular_validated=false`.

Phase 5 is not scientifically validated: the alanine ensemble has not
converged; no condition-matched published molecular free-energy/population
reference has passed; MACE calibration/uncertainty and qualified OOD behavior
are absent; and no held-out symbolic-only/learned-only/hybrid ablation exists.
Phase 6 remains blocked.

Reproduce the pinned artifact and independent-oracle prerequisite from the
biological-computer project directory before invoking the Sema vertical:

```bash
uv sync --frozen
uv run python foreign/python/mace_fetch.py
uv run python foreign/python/mace_oracle.py
```

The fetcher never selects a default or latest model: it uses the recorded URL,
enforces a 64 MiB bound, verifies the expected SHA-256 while streaming, and
publishes atomically into the ignored project cache. Both direct and
Sema-mediated paths fail closed when the artifact is absent or mismatched.

**Deliverables**

- replica and random-stream model;
- enhanced-sampling adapter, initially through PLUMED or an OpenMM-supported
  method;
- free-energy/kinetic estimator descriptors;
- convergence, effective-sample-size, autocorrelation, and uncertainty reports;
- exact versus statistical replay classes;
- one manifest-bound learned interatomic-model adapter profile, with MACE as the
  first candidate, plus direct-versus-Sema inference parity, weight/data/license
  provenance, uncertainty/OOD behavior, and symbolic energy/force residual
  checks;
- neurosymbolic ablations comparing symbolic-only, learned-only, and hybrid
  terms at the same held-out configurations, observables, and compute profile.

**Exit gate**

A published small benchmark reproduces a pinned reference free-energy or
population result within preregistered uncertainty. A single trajectory cannot
satisfy the gate. Removing replicas or convergence checks must fail an assurance
or degrade the result to `ExploratoryResult`/`UnknownResult`.
The learned or hybrid profile also fails the gate when weights, training-domain
provenance, calibration, OOD detection, unit/symmetry contracts, or held-out
symbolic residual checks are missing. A lower neural loss cannot override a
physical invariant or independent oracle.

### Phase 6 — Insulin biological showcase

Proceed only after the OpenMM parity, coarse-state transition, and ensemble
evidence gates pass.

**Selected first subproblem**

`insulin_dimer_aq_v1` estimates human-insulin monomer/dimer association in one
declared zinc-free, ligand-free aqueous condition. Extract a dimer from PDB
`1TRZ` only as a geometry seed; preserve all disulfide topology; use a qualified
protein/water force-field profile; declare fixed protonation, ions, temperature,
pressure, box, restraints, and every preparation transform.

This phase does not yet claim formulation behavior. Zinc-coordinated hexamers,
phenol/cresol stabilization, analogues, aggregates, and release become a later
stage with separately qualified metal and ligand models.

**Observables**

- primary: association PMF over monomer separation with orientational/interface
  coordinates and explicit restraint, Jacobian, finite-box, convergence, and
  standard-state corrections;
- secondary: native-interface contacts, interchain hydrogen bonds, monomer
  structural integrity, secondary structure, and solvent-accessible area;
- excluded: dissociation kinetics, efficacy, glucose disposal, formulation
  release, toxicity, and clinical conclusions.

**Exit gate**

- immutable structure, topology, protonation alternatives, force field,
  solvent, ions, temperature, pressure, windows, seeds, and analysis manifest;
- multiple independent sampling replicas with window-overlap, convergence,
  autocorrelation, and effective-sample-size evidence;
- agreement with an independently selected, condition-matched computational
  reference and public solution thermodynamics evidence; a PDB structure alone
  cannot satisfy this gate;
- uncertainty separated into sampling, parameter, model-form, restraint,
  finite-size, standard-state, and experimental contributions;
- the PMF may produce a standard-state free energy only when every correction
  and convergence gate passes; otherwise the result is exploratory or unknown;
- no formulation, toxicity, efficacy, or clinical claim is emitted.

### Phase 7 — Local reactive QM/MM

**Deliverables**

- fixed, validated QM/MM partition first;
- pinned MiMiC/quantum/MM backend identities;
- electrostatic embedding, boundary atoms, charge/spin, and link treatment;
- quantum-region energy/force and coupling observations;
- reaction benchmark with a trusted reference.

**Exit gate**

Energy, force, charge, and reaction-coordinate results match the pinned direct
multicode reference within tolerance. Partition and backend failures are typed.
Adaptive QM/MM remains a separate phase until fixed-partition evidence is green.

### Phase 8 — Mesoscopic and cellular bridge

**Deliverables**

- one molecular-to-reaction-diffusion parameterization edge;
- SBML/BioNetGen interchange for network/rule state;
- ReaDDy spatial execution adapter;
- later, PhysiCell coupling for cells and fields;
- uncertainty-preserving parameter transfer and reverse discrepancy signal.

**Exit gate**

A bounded benchmark preserves target rates, concentrations, spatial distributions,
and uncertainty across the molecular/mesoscopic boundary. No claim is made that a
cell emerges automatically from atomistic dynamics.

### Phase 9 — Performance portability and distributed execution

**Deliverables**

- qualified CPU and GPU profiles;
- bulk/zero-copy ABI evidence;
- controlled benchmarks at equal scientific tolerance;
- distributed partition and checkpoint protocol only after single-node parity;
- failure injection for device loss, worker loss, partial checkpoint, and resume.

The Sema control contract now represents bounded `KernelDemand`,
`NativeAccelerationProfile`, and evidence-driven `AccelerationDecision` values.
It covers Sema AOT, Rust, C/C++ ABI membranes, Apple Metal/MPS/MLX, CUDA, HIP,
WebGPU/WebGL, and CPU profiles without claiming that any declared device is
qualified. Selection requires availability, oracle and benchmark evidence,
operation/precision/tolerance identity, accuracy, latency, throughput, and
memory gates; it then ranks measured p95 latency, throughput, transfer cost, and
zero-copy before backend kind. Phase 9 remains open until real scientific
profiles and failure evidence populate this contract.

**Exit gate**

Every claimed platform has correctness, scientific parity, performance, resource,
failure, checkpoint, installation, and reproducibility evidence. One successful
GPU invocation is not performance portability.

### Phase 10 — Multiscale real-time visual fidelity

**Current status (2026-07-16): `implemented_unvalidated`.** The first bounded
specialized-renderer slice is runnable. A fail-closed exporter verifies the
`ala2_explicit_v1` result and frame digests, maps 101 canonical replay frames
onto 22 peptide atoms and 21 topology bonds, and publishes a bounded viewer
scene plus byte-digest sidecar. The pinned Three.js/Vite viewer renders PBR
atoms and bonds, a clearly `derived` Gaussian occupancy envelope, synchronized
energy terms, force vectors, dihedrals, selection, and timeline state. Sema now
types semantic-scale sources and rejects unavailable, stale, unknown, empty, or
out-of-range viewport sources. Browser smoke evidence covers atomic and
molecular transitions, exact frame/step/time synchronization, scene-byte
verification, force-vector activation, and the cellular no-volume boundary.
The exporter is now itself exposed through a typed Sema `viewer_backend`
membrane; the Sema vertical checks its source result and frame identities. A
production-browser smoke on Apple M3 Max / ANGLE Metal at `1440×1000`, 22 atoms,
21 bonds, a 38³ envelope field, and 24 Hz replay updates reported 120.0 display
fps and 0.90 ms rolling envelope-update p95 in both atomic and molecular modes.
This bounded smoke meets the prototype gate, so no C/C++ replacement is
justified for this scene. The viewer now displays live render-loop FPS and
envelope p95; larger scenes must be re-profiled against their own demand before
promotion to native/WASM/WebGPU compute.

This is canonical-recording replay, not live simulation, electron density,
solvent-accessible surface, cellular geometry, or Phase 10 validation. The exit
gate still requires live immutable frames, canonical pick round trips, coarse
and volume sources, retained full-profile 30 fps/60 Hz/10 Hz telemetry,
interpolation and dropped-frame evidence, GPU memory/upload/pick measurements,
visual regressions, renderer-loss negatives, and qualified profiles.

**Deliverables**

- one versioned visual observation envelope with entity, equation, evidence,
  source-frame, physical-time, semantic-scale, and fidelity-class references;
- synchronized live equation panels that show model/equation/parameter versions,
  evaluated term contributions, residuals, constraints, and transition diffs on
  the same causal frame and physical-time cursor as the rendered entities;
- one bounded programmatic cell edit compiled to a candidate equation/state
  delta, previewed, validated, committed, and then visibly driven by the updated
  equations without viewer-side simulation;
- Rerun projections for the Phase 2 atomistic and Phase 4 coarse-state streams;
- molecular ribbon/surface/membrane, volume/density/microscopy, cellular
  cutaway/filament, and multicellular/tissue render profiles selected from a
  source-verified renderer evaluation rather than implemented from scratch by
  default;
- deterministic visual LOD and scale transitions that preserve canonical
  selection while exposing refine/coarsen/prolong/restrict provenance;
- typed pick, camera, visual-LOD, refinement, and intervention request paths;
- visual telemetry for frame rate, frame age, upload bytes, GPU memory,
  primitive count, pick latency, dropped frames, and interpolation ratio;
- golden scientific-mode views and visual regressions at field, atomic,
  molecular, cellular, and tissue scales;
- explicit `unknown` and `illustrative` states for every unsupported or
  procedurally beautified representation.

The visual direction is high-contrast scientific imagery rather than a generic
dashboard: molecular surfaces and membranes, multichannel fluorescence-like
filament views, translucent cellular cutaways, microscopy/tissue organization,
and density/reconstruction maps. These are target render modes; no supplied
reference image becomes a scientific input or redistributable project asset.

**Exit gate**

On each qualified render profile, a scripted run sustains at least `30 fps`
display with `60 Hz` camera/pick interaction and the Phase 3 `10 Hz` canonical
frame target on the selected Apple Silicon baseline. Every visible scientific
primitive round-trips through picking to its canonical `EntityId`, active
equation, evidence, source frame, and fidelity class. Recorded visual output
replays with stable semantic ids; visual interpolation and LOD changes do not
alter simulation digests. Missing quantum, molecular, cellular, or tissue data
renders `unknown` rather than synthetic detail. Disabling every viewer leaves
scientific results byte-identical where exact replay applies and within the same
statistical contract otherwise.

## 4. First vertical file plan

The initial implementation should remain compact and reuse existing modules:

```text
src/
├── identity.sema
├── chemistry.sema
├── models.sema
├── approximations.sema
├── resolution.sema
├── scenarios.sema
├── observations.sema
├── validation.sema
├── orchestration.sema
└── main.sema
```

Adapters are implementation-language modules, not scientific authorities. Avoid
one Sema source file per atom, molecule instance, or generated scenario. Repeated
entities are data generated from bounded typed inputs.

## 5. Backend ABI requirements

The first backend ABI must be smaller than the engine API and stable around Sema
needs:

- `load_manifest`;
- `build_system`;
- `create_state`;
- `minimize`;
- `step(count)`;
- `snapshot(requested_fields)`;
- `checkpoint` and `restore`;
- `close`.

Every operation receives a work/output budget and returns:

- canonical state version;
- physical time and local step count;
- typed scientific output;
- numerical diagnostics;
- backend/platform identity;
- resource use;
- typed failure.

Coordinates and numeric arrays use a bounded binary representation with explicit
shape, dtype, byte order, units, and ownership. JSON is restricted to control and
observation metadata.

## 6. Validation matrix

| Layer | Positive evidence | Required negative evidence |
| --- | --- | --- |
| Chemistry/topology | known structures and canonical round trips | unknown element, duplicate id, bad valence/topology, unit mismatch |
| Force field | direct-engine energy/force parity | missing parameter, unsupported residue/protonation, manifest mismatch |
| Integration | short trajectory, constraint and drift bounds | non-finite state, exhausted steps, constraint failure |
| Coupling | conserved quantities and overlap observables | double ownership, discontinuity, failed prolongation/backmapping |
| Adaptation | correct trigger, validation, commit, hysteresis | out-of-budget refine, failed overlap, thrash attempt, rollback |
| Ensemble | pinned distribution/free-energy reference | insufficient samples, non-convergence, correlated replicas |
| Observation | schema and causal timeline parity | stale state version, mismatched time, viewer-derived science |
| Replay | exact or statistical class demonstrated | changed backend/model/random manifest |
| Performance | controlled same-accuracy matrix | invalid host, different tolerance/model, unbounded output |
| Governance | allowed scoped backend invocation | denied effect, unapproved model/export, oversized input |

## 7. Performance definitions

Every benchmark report includes:

- hardware, OS, driver, backend, compiler, and manifest digests;
- system size and composition;
- model/force field and numerical tolerances;
- time step and constraints;
- neighbor/long-range method and settings;
- equilibration and measured interval;
- simulated nanoseconds per wall day or equivalent domain metric;
- median and tail step/coupling/observation latency;
- CPU/GPU memory and transfer volume;
- energy/conservation and target-observable error;
- output and checkpoint cadence;
- exact/statistical reproducibility class.

“Interactive real time” should initially mean that a running or replayed scenario
can answer selection and timeline queries within a declared latency while the
viewer sustains its declared frame cadence. It does not mean one second of
molecular physical time per second of wall time.

## 8. Risk register

| Risk | Consequence | Design response |
| --- | --- | --- |
| Scope expands from one edge to all scales | No validated vertical | One coupling edge per phase |
| Reimplementing mature kernels | Years of validation/performance debt | Pinned adapters first |
| Camera controls physics | Non-reproducible trajectories | Viewport emits policy request only |
| Coarse model breaks thermodynamics | Attractive but wrong emergence | Overlap and ensemble observables |
| Adaptive interface double counts | Energy/force artifacts | Interaction ownership ledger |
| Single trajectory presented as binding proof | False confidence | Ensemble and convergence gate |
| Learned potential leaves training domain | Unphysical force | OOD detector, uncertainty, refine/abstain |
| Agent invents parameters or reactions | Plausible invalid science | Proposal lifecycle and deterministic validators |
| Per-step bridge serialization | Performance collapse | Bulk binary hot path |
| GPU nondeterminism hidden | Irreproducible result | Separate replay and platform profiles |
| “All forces” consumes work without value | Slow and less accurate focus | Negligibility certificates |
| Molecular model used for clinical claim | Unsafe overreach | Result classes and human/experimental gate |
| New syntax hides missing runtime | Superficial language progress | No keyword before two-workload proof |

## 9. Initial decisions

- **D1:** Reuse the `sema/pilot` causal-state and thin-Rerun-projection pattern.
- **D2:** Treat effective theories as explicit approximation contracts, not a
  defect to eliminate.
- **D3:** Treat viewport zoom as a refinement request, not a physical law.
- **D4:** Use model lifecycle for resolution transitions; do not add a resolution
  keyword.
- **D5:** Prefer pinned existing numerical engines; Sema remains canonical owner
  of meaning and evidence.
- **D6:** Qualify CPU before GPU and single node before distributed execution.
- **D7:** Prove one atomistic/coarse edge before QM/MM or cell coupling.
- **D8:** Select aqueous human-insulin monomer/dimer association as the first
  biological subproblem. Treat zinc/ligand hexamers and formulation release as
  a later, separately validated stage.
- **D9:** Require an independent oracle and negative evidence for every milestone.
- **D10:** Phase 0 owner decisions closed on 2026-07-16; implementation remains
  gated by the evidence in each later phase.
- **D11:** Pin OpenMM `8.5.0`, the versioned alanine-dipeptide input, and the
  Amber19/TIP3P-FB profile; compare each adapter with direct OpenMM on the same
  platform/property set and use `Reference` only as the cross-platform baseline.
- **D12:** Use deterministic energy/force/minimization/NVE parity before any
  stochastic or ensemble claim; calibrate tolerances by platform and precision.
- **D13:** Make the first coarse node a `phi`/`psi` free-energy state replacement,
  not a spatial adaptive-solvent interface.
- **D14:** Define real time as measurable interactive inspection and keep agents
  proposal-only in the first open research prototype.
