# Sema Multiscale Biological Computer Architecture

## 1. Architecture decision

Sema is the canonical scientific control plane. Specialized engines are the
numerical kernel plane. Rerun and the Sema debugger are projections of one
versioned observation plane.

This separation is mandatory for the first implementation:

- Sema owns physical identities, model descriptors, equations, contracts,
  applicability, evidence, approximation budgets, adaptive decisions, policies,
  and durable circuits.
- Pinned scientific engines own validated hot loops such as quantum chemistry,
  molecular dynamics, particle reaction-diffusion, enhanced sampling, and cell
  mechanics.
- Rust adapters own bounded data translation, resource checks, backend lifecycle,
  zero-copy or bulk-memory exchange, and typed failures.
- The viewer owns presentation only.

Reimplementing OpenMM-, GROMACS-, CP2K-, Quantum ESPRESSO-, ReaDDy-, or
PhysiCell-class kernels inside the Sema interpreter would delay the scientific
question, reduce performance, and create a new validation burden. Native Sema
kernels may replace adapters later only after profiling and oracle parity justify
them.

### 1.1 Critique-derived architectural constraints

1. **Executed physics is explicit.** An interaction is active under one model
   owner or inactive under an applicability/negligibility certificate; the
   architecture never equates conceptual existence with numerical execution.
2. **Coarsening is marginalization.** A coarse node names lost degrees of
   freedom, preserved observables, calibration evidence, and a refinement path.
3. **Refinement is transactional.** Viewport, error, event, and resource signals
   request prepare–validate–commit; they never mutate the active graph directly.
4. **Emergence is measured.** Density, phase, population, affinity, rate, and
   signaling behavior are ensemble observables with finite-size and uncertainty
   evidence, not visual properties.
5. **Time domains never alias.** Physical, solver, scheduler, observation,
   frame, and wall time remain distinct throughout state, ABI, and UI schemas.
6. **Backends are profile-specific.** Every adapter is compared with direct
   execution on the same backend/platform/precision/property set; `Reference`
   comparisons separately quantify legitimate platform differences.
7. **Biological scale changes are typed.** Molecular association, formulation,
   receptor signaling, reaction-diffusion, and cell behavior are separate model
   nodes joined only by validated parameterization or coupling edges.
8. **Evidence controls status.** Missing engines, datasets, hardware, convergence,
   or independent references produce a typed blocked/unknown result, never a
   substitute model or a green phase.

## 2. System context

```mermaid
flowchart LR
    D[Scenario description] --> C[Sema construction circuit]
    C --> V[Schema and physical validation]
    V --> G[Canonical resolution graph]
    G --> O[Multirate orchestrator]
    O --> Q[Quantum or QM/MM backend]
    O --> M[Atomistic or coarse MD backend]
    O --> R[Reaction-diffusion backend]
    O --> B[Network or cell backend]
    Q --> X[Coupling and evidence engine]
    M --> X
    R --> X
    B --> X
    X --> G
    G --> A[Adaptive-resolution policy]
    A --> O
    G --> J[Durable observation and checkpoint stream]
    J --> U[Sema debugger]
    J --> RR[Rerun native, web, and recording]
```

No arrow returns from either viewer to scientific state directly. A user action
such as zoom, selection, or requested observable becomes a typed request to the
adaptive policy and may be accepted, delayed, or rejected.

## 3. Three planes

### 3.1 Scientific control plane

Implemented primarily in Sema:

- scenario and entity graph;
- model, solver, force, and approximation descriptors;
- units, coordinate frames, and topology contracts;
- epistemic values, assumptions, evidence, and validity regions;
- model lifecycle and resolution transition policy;
- agent and circuit orchestration;
- resource budgets, effects, governance, and abstention;
- audit, provenance, and result classification.

The core should remain `!{}`-pure. Native execution, files, models, observation
exports, and network access stay in narrow edge modules with explicit effect
rows.

### 3.2 Numerical kernel plane

Executed through pinned adapters:

| Capability | Initial candidate | Why |
| --- | --- | --- |
| Classical/polarizable molecular dynamics | OpenMM | Custom forces, standard force fields, CUDA/OpenCL/HIP/CPU platforms, C++/C/Python APIs, validation documentation |
| Large established MD comparison | GROMACS | Mature biomolecular workflows, PME, GPU/HPC execution, broad analysis tooling |
| Enhanced sampling/free energy | PLUMED through a supported MD engine | Shared collective-variable and free-energy layer across engines |
| Quantum and QM/MM | MiMiC coupling CP2K or Quantum ESPRESSO with OpenMM/GROMACS | Existing external-program coupling and electrostatic embedding path |
| Learned potentials | OpenMM-ML/OpenMM-Torch or a pinned MACE adapter | Practical bridge between quantum reference data and faster force evaluation |
| Particle reaction-diffusion | ReaDDy | Spatial particles, reactions, crowding, C++ core, Python bridge |
| Biochemical network/rules | SBML/libRoadRunner and BioNetGen adapters | Established exchange and rule-based representations |
| Multicellular agents | PhysiCell | Cells plus diffusing microenvironment and scalable C++ runtime |
| Adaptive continuum mesh | AMReX profile, later | CPU/GPU/MPI adaptive mesh and particle infrastructure |

An adapter being listed is not approval or implementation. Each adapter requires
an immutable version, license review, platform qualification, scientific oracle,
resource bounds, and governed effect contract.

#### 3.2.1 Sema-first native acceleration

Sema owns operation signatures, units, shapes, model and artifact identities,
tolerance profiles, resource bounds, evidence, and deterministic profile
selection. Compact project-owned kernels prefer Sema AOT or Rust. Mature C/C++
engines stay native behind hash-pinned `c.abi`/`cpp.abi` membranes over a stable
C ABI; raw C++ ABI and per-step Python/JSON object reconstruction are forbidden.
Bulk arrays cross through zero-copy Arrow/DLPack/device handles when qualified,
or through an explicitly measured bounded copy.

Profiles are capability- and evidence-specific, not a global “GPU” switch:

| Host | Candidate hot-kernel profiles | Required qualification |
| --- | --- | --- |
| Apple Silicon unified memory | Metal/WebGPU rendering; MPS or MLX tensor kernels; CPU SIMD baseline | actual SoC/device, unified-memory/copy evidence, precision/tolerance oracle, latency/throughput/memory |
| NVIDIA | CUDA plus CPU SIMD baseline | device/driver/runtime hashes, same-tolerance oracle, transfer and deterministic/statistical reduction evidence |
| AMD | HIP plus CPU SIMD baseline | device/driver/runtime hashes, same-tolerance oracle, transfer and failure evidence |
| Portable browser | WebGPU, then WebGL2 only as a distinct render profile | renderer identity, scene, frame/pick latency, memory/upload evidence |

`NativeAccelerationProfile` and `KernelDemand` live in Sema. Selection first
rejects unavailable, unqualified, wrong-operation, wrong-precision,
wrong-tolerance, inaccurate, slow, or oversized profiles. Among survivors it
uses measured p95 latency, throughput, transfer bytes, and zero-copy status;
accelerator kind is only a final tie-break. No device or CPU fallback is silent.
Device loss or a missing profile yields a typed blocked result unless the
scenario explicitly authorizes and has separately qualified an alternative.

### 3.3 Evidence and observation plane

One versioned schema carries:

- run and scenario identity;
- physical time, scheduler tick, sample index, and wall timestamp;
- state and resolution graph versions;
- entity transforms and geometry;
- scalar/vector/tensor fields;
- force/energy decomposition;
- observables and ensemble statistics;
- uncertainty and approximation budgets;
- model and resolution transitions;
- backend health, numerical diagnostics, and resource use;
- causal input prefix and checkpoint link.

Rerun receives a projection of this schema. Sema’s debugger receives the same
identity and timeline rather than maintaining a parallel scientific log.

## 4. Canonical domain model

The following names are conceptual API types, not new language syntax.

### 4.1 Identity and coordinates

- `ScenarioId`, `RunId`, `EntityId`, `ModelId`, `BackendId`, `TransitionId`;
- `CoordinateFrame` with origin, axes, handedness, units, and parent frame;
- `PhysicalTime`, `SchedulerTick`, `ObservationIndex`, and `WallTime` as distinct
  values;
- `SpatialDomain` with finite, periodic, reservoir, or open-boundary semantics.

Backend array indexes must never become durable identities.

### 4.2 Physical entity

`PhysicalEntity` contains:

- canonical identity and biological/chemical kind;
- resolved state at the active level;
- optional constituents or a latent/backmapping reference;
- topology and composition provenance;
- coordinate frame and spatial extent;
- active model and backend binding;
- couplings and boundary ports;
- uncertainty, validity, and approximation budget;
- current resolution and permitted alternatives.

Composition and resolution are separate relations. A protein can contain residues
biologically while a solvent region surrounding it is resolved by a different
numerical partition.

### 4.3 Model descriptor

`PhysicalModel` contains:

- model family and immutable version;
- equations, Hamiltonian, energy terms, transition rules, or learned-potential
  manifest;
- parameter names, units, values, source, and confidence;
- resolved and marginalized degrees of freedom;
- target observables and conservation law;
- applicability region and out-of-domain detector;
- solver method, tolerances, random stream, and work ceiling;
- backend capabilities and platform requirements;
- oracle, calibration, and evidence class;
- known failure modes and refinement path.

### 4.3a Neurosymbolic term graph

An equation is a typed graph of individually owned terms. Each term declares one
implementation:

- `symbolic`: an analytic equation, invariant, exact transform, or governed
  numerical operator;
- `learned`: a pinned neural model whose output semantics and applicability are
  explicit;
- `hybrid`: a symbolic base plus a learned residual, gate, closure, parameter,
  proposal distribution, or surrogate.

A common additive residual form is

$$
E(x) = E_{\text{symbolic}}(x) + g(x)\,\Delta E_{\theta}(x),
$$

where Sema owns units, the gate $g$, the applicability region, and the combined
energy/force consistency checks; the qualified model backend owns only
$\Delta E_{\theta}$. Other terms may predict rates or transition probabilities,
but their normalization and detailed-balance constraints remain symbolic.

`LearnedModelManifest` records the architecture and weight digests, immutable
version, training/validation provenance, license, preprocessing, input/output
units, chemical and thermodynamic domain, symmetry or equivariance, calibration,
aleatoric/epistemic uncertainty, OOD detector, qualified backend/platform, and
known failure modes. `HybridPrediction` returns the symbolic value, learned
value, combined value, confidence bounds, uncertainty components, OOD decision,
residuals, and evidence ids separately.

There is no ambient fallback. A missing model, OOD input, calibration failure, or
symbolic residual violation blocks the term or the transition according to its
declared policy. Model-assisted bond, reaction, structure, or molecule discovery
stays `proposed` until independent evidence promotes it.

### 4.4 Approximation contract

`ApproximationContract` is load-bearing. It contains:

- the exact or higher-resolution quantity being approximated;
- transform or closure used;
- observables intended to be preserved;
- local and accumulated error estimates;
- calibration domain and reference evidence;
- bias, variance, and sampling contributions where known;
- validity and expiry condition;
- refine threshold and unavailable-refinement behavior;
- provenance and reviewer state.

The runtime composes these contracts conservatively. It must not collapse them
into a single confidence number.

### 4.5 Negligibility certificate

`NegligibilityCertificate` is the answer to “the force exists, but do we calculate
it?” It records:

- interaction family;
- analytic or empirical upper bound;
- target observable and scenario tolerance;
- spatial, temporal, energy, and composition assumptions;
- comparison scale, such as `k_B T`, dominant electrostatic force, or numerical
  truncation error;
- activation condition;
- derivation provenance and validity period.

This preserves first-principles accountability without spending cycles on terms
many orders below the error floor.

### 4.6 Resolution graph

`ResolutionGraph` contains model nodes and typed edges:

- `compose`: biological or physical containment;
- `couple`: concurrent models exchange boundary data;
- `refine`: replace a coarse state with a finer state;
- `coarsen`: marginalize fine state into a coarse state;
- `restrict`: project fine data onto a coarse field or observable;
- `prolong`: construct fine initial/boundary data from coarse state;
- `observe`: derive a non-state-changing observable;
- `parameterize`: derive a higher-level parameter distribution from lower-level
  evidence.

The graph is a DAG for one committed state version. Time evolution may create a
new graph version, but cyclic data dependencies within a coupling step require an
explicit iterative solver with a convergence contract.

### 4.7 Selected Phase 0 graph

The first graph is intentionally small:

- `ala2_explicit_v1` resolves capped alanine dipeptide, explicit water, and the
  complete OpenMM force-field state;
- `ala2_phi_psi_v1` resolves only the peptide backbone `phi`/`psi` coordinates
  on a calibrated equilibrium free-energy surface; solvent, bond vibrations,
  and other fast degrees of freedom are marginalized;
- `ala2_aa_to_phi_psi_v1` restricts an atomistic checkpoint to the coarse
  coordinates and associated evidence;
- `ala2_phi_psi_to_aa_v1` prolongs by sampling a compatible atomistic
  microstate from a versioned conditional ensemble, never by pretending the
  lost degrees of freedom are deterministically recoverable.

The coarse node initially promises equilibrium free-energy and basin-population
fidelity only. It does not promise atomistic energy, force, solvent structure,
or kinetics. The edge records information loss, conditional-sampling
randomness, and the observable-specific approximation contract.

`insulin_dimer_aq_v1` is a later graph instantiated only after the technical
parity and coarse-state gates pass. It does not share unvalidated alanine
parameters or evidence.

## 5. Adaptive resolution protocol

A resolution transition is a validated model activation, not a renderer level of
detail change.

### 5.1 Trigger

A transition request may originate from:

- local truncation or coupling error;
- conservation drift;
- force/energy disagreement in an overlap region;
- learned-model out-of-domain score;
- reaction, bond strain, polarization, or charge-transfer event;
- ensemble uncertainty or insufficient effective sample size;
- requested observable that the current model cannot resolve;
- viewport request;
- compute or memory pressure requiring coarsening.

### 5.2 Prepare

The circuit:

1. selects a prevalidated target model;
2. checks effects, backend availability, platform, and resource budget;
3. constructs the candidate fine or coarse state without mutating active state;
4. derives boundary conditions and random-stream identities;
5. records any information lost or introduced by the transform.

### 5.3 Overlap validation

Both old and candidate representations run for a bounded overlap window or are
compared on a reference snapshot. The edge declares applicable checks, such as:

- energy and force consistency;
- mass, charge, momentum, and stoichiometry;
- density and radial-distribution functions;
- free-energy or chemical-potential compensation;
- flux continuity;
- reaction propensities;
- field restriction/prolongation residual;
- uncertainty calibration.

### 5.4 Commit or abort

The transition commits atomically only if contracts pass. The prior model is
retired, the resolution version increments, and a typed audit record links the
old and new state. Failure leaves the prior state active and returns a typed
refine-blocked, coarsen-blocked, or safe-unknown outcome.

### 5.5 Hysteresis

`std.adaptive_dynamics` supplies candidate, validated, active, retired, and
rejected lifecycle states plus dwell and hysteresis policy. The project should
reuse that machinery rather than invent a resolution keyword or an unrelated
switching system.

### 5.6 First-edge boundary

The first transition is non-concurrent state replacement at a durable
checkpoint. It does not mix atomistic and coarse forces in one integration
step, create a spatial atomistic/coarse solvent interface, or claim Hamiltonian
continuity between different state spaces.

Coarsening commits only if the held-out atomistic ensemble and coarse ensemble
agree on the declared `phi`/`psi` free-energy and basin-population observables.
Refinement commits only when a compatible conditional atomistic microstate is
available and passes topology, energy, overlap, and equilibration checks.
Otherwise the active model remains unchanged.

Spatial adaptive solvent and concurrent dual-resolution coupling require a
separate compensation, density, chemical-potential, interaction-ownership, and
interface-force research milestone.

## 6. Locality and field treatment

### 6.1 Short range

Use spatial cells or Verlet lists with explicit skin distance and rebuild policy.
Hot-loop pair evaluation stays inside the numerical backend. The observation
plane may report neighbor summaries but does not serialize the whole list each
step.

### 6.2 Long-range electrostatics

Long-range electrostatics cannot be dropped solely because a viewer is zoomed in.
The selected model declares Ewald, PME, reaction-field, fast-multipole, or another
qualified method plus tolerance and boundary semantics. Far-field data presented
to a focused region is a typed field or multipole boundary, not a magic constant.

### 6.3 Nuclear and gravitational interactions

Nuclear structure enters ordinary chemistry through measured masses, charges,
spin/isotope data, and parameter provenance. Nuclear reactions or radiation
activate a separate domain model; weak and strong interactions are otherwise
inactive through applicability certificates.

Gravity remains available as a model family, but ordinary molecular scenarios
will deactivate it through a negligibility certificate because it is far below
thermal, electrostatic, and numerical error scales. “Available” therefore means
explainable and activatable—not evaluated every step.

### 6.4 Environment replacement

When explicit neighboring entities replace a boundary approximation, the
transition removes the overlapping boundary contribution before activation. The
coupling ledger proves that only one representation owns each interaction term.
This prevents the double counting implicit in “constants become equations when
zooming out.”

## 7. Time and scheduler architecture

### 7.1 Clock model

The scheduler keeps separate:

- `physical_time`: time represented by the model;
- `local_step`: integration step inside one backend;
- `coupling_tick`: time at which models exchange state;
- `observation_tick`: time emitted to the evidence stream;
- `frame_tick`: viewer cadence;
- `wall_time`: execution duration.

No implicit conversion is allowed.

### 7.2 Multirate stepping

A coupling plan declares a macro step. Within it, each backend may execute a
bounded number of micro steps. At the synchronization barrier:

1. adapters export declared coupling variables in bulk;
2. the coupling engine validates units and versions;
3. restriction/prolongation and interpolation run;
4. conservation and residual checks update evidence;
5. the adaptive policy may retain, refine, coarsen, or abstain;
6. a checkpoint and observation may be emitted.

### 7.3 Stochastic reproducibility

Use counter-based or splittable random streams with identity derived from run,
model, partition, and replica. Parallel scheduling must not silently change which
random numbers a physical entity consumes. The result records whether replay is
bitwise, tolerance-equivalent, or statistical.

## 8. Scenario construction circuit

A natural-language or structured request never becomes executable native input in
one step.

```text
describe
  -> parse typed ScenarioIntent
  -> resolve trusted structures/parameters
  -> construct bounded EntityGraph proposal
  -> choose model and backend candidates
  -> preflight work, memory, output, and effects
  -> validate chemistry, units, topology, and applicability
  -> build ResolutionGraph
  -> dry-run coupling schedule
  -> human/scientific approval where required
  -> execute durable circuit
```

Agents may help with description normalization, literature/data retrieval,
partition proposals, or experiment selection. Deterministic validators own
activation. A model-generated topology, force field, reaction, or molecule is
never accepted because it looks plausible.

### 8.1 Future computational discovery circuit

Discovery reuses the same path at bounded width; it does not grant a language
model a private simulator or activation route:

```text
declare objective, search space, novelty scope, and safety boundary
  -> retrieve provenance-bound prior structures/data/literature
  -> language model proposes diverse candidate hypotheses
  -> deterministic builder resolves chemistry/topology/equation graphs
  -> reject invalid, duplicate, unsupported, unsafe, or over-budget candidates
  -> run qualified adaptive-dynamics and ensemble workflows
  -> expose live equations, interactions, uncertainty, and visual state
  -> compare with independent computational/experimental evidence
  -> rank by declared observables, uncertainty, diversity, and information gain
  -> human review; optionally update the next bounded proposal round
```

The durable record includes every proposal and rejection, parent lineage, search
scope, prior-art coverage, model/equation/backend versions, random streams,
observations, and evidence class. “Previously unseen in this bounded search,”
“predicted interaction,” and “validated novel drug” are separate claims. The
first can be reported with its search scope, the second requires the relevant
simulation gates, and the third remains outside the project without independent
experimental and clinical programs.

## 9. Sema module architecture

A future executable project should follow one concern per module:

```text
biological-computer/
├── sema.toml
├── src/
│   ├── identity.sema           # canonical ids, frames, clocks
│   ├── chemistry.sema          # elements, atoms, topology, composition
│   ├── entities.sema           # hierarchical physical entities
│   ├── models.sema             # model, solver, backend descriptors
│   ├── approximations.sema     # error budgets and omission certificates
│   ├── resolution.sema         # graph and transition contracts
│   ├── coupling.sema           # ports, restriction/prolongation, ledgers
│   ├── scenarios.sema          # typed scenario inputs and construction
│   ├── policies.sema           # activation, resource, biosafety policy
│   ├── observations.sema       # versioned viewer/debugger schema
│   ├── orchestration.sema      # bounded multirate circuit
│   ├── validation.sema         # scientific gates and result classes
│   └── main.sema               # thin entry point
├── adapters/
│   ├── openmm/                 # Rust/native adapter
│   ├── qmmm/                   # later MiMiC/CP2K/QE adapter
│   └── rerun/                  # projection only
└── tests/                       # only when implementation begins
```

The current documentation-only folder intentionally does not create these
scaffolds or imply that they work.

## 10. Sema capability map

| Requirement | Current Sema surface | Decision |
| --- | --- | --- |
| Typed hierarchical entities | `struct`, `enum`, traits, generics, invariants | Use now |
| Equations and deterministic contracts | `equation`, `require`, `ensure`, `check` | Use now; molecular kernels remain backend operations |
| Units | bounded `std.quantities` | Extend library with molecular units and uncertainty; compile-time inference remains later |
| Approximation/evidence | `std.epistemic` | Extend with approximation and negligibility contracts |
| Model lifecycle | `std.adaptive_dynamics` | Reuse for resolution transitions |
| Durable orchestration | agents, circuits, policies, effects, budgets | Use now |
| Parallel construction/analysis | `parallel`, circuits | Use for coarse orchestration, not per-pair interpreter loops |
| Native engines | C ABI, Python, JavaScript bridges | Use pinned Rust/C adapters; qualify security and copies |
| Observation/debugging | run journal, observation ABI, DAP/debug UI | Extend schema; project to Rerun |
| Dense/sparse CPU math | partial bounded scientific kernels | Sufficient for control math, not full MD |
| GPU device tensors and kernels | not qualified in the current scientific profile | Required runtime/backend work |
| PDE/DAE/stiff ODE/events | current public ODE is non-stiff RK45; PDE/DAE open | Required for later field/cell profiles |
| Reverse-mode AD and sensitivities | partial forward AD/JVP | Later requirement for differentiable fitting |
| Molecular formats/topology | absent | Add typed libraries and adapters |
| Learned interatomic models | project-level pinned MACE-MP-0a CPU bridge, independent direct parity, artifact provenance, and internal residuals pass for silicon; uncertainty and molecular validity are explicitly false | Keep as a technical adapter profile until calibrated uncertainty/OOD and molecular held-out gates pass |
| Ensemble/free-energy methods | project-level independent-replica and OpenMM metadynamics bridges exist; no unified standard-library contract or qualified molecular gate | Keep adapters explicit; add reusable capability only after the molecular reference and learned-profile gates pass |
| Multirate scheduler | not a first-class scientific scheduler | Add runtime/library orchestration before multi-backend coupling |
| Zero-copy device interchange | not established | Required before high-throughput GPU claims |
| Distributed scientific execution | no qualified molecular profile | Later, after single-node correctness |

## 11. Keyword and language-extension policy

### 11.1 No keyword in phase zero

Do not add `molecule`, `atom`, `field`, `scale`, `zoom`, `force`, or `kernel` as
keywords. They are domain types or backend capabilities. Adding syntax would not
supply neighbor lists, PME, QM/MM coupling, GPU arrays, stochastic reproducibility,
or validation.

### 11.2 Revisit only with evidence

A language construct may be justified later if two independent projects require a
checker-visible semantic invariant that library code cannot enforce. Candidate
areas are:

- compile-time dimension inference across equation signatures;
- device/placement and zero-copy lifetime checking;
- checked multirate coupling schedules;
- differentiable kernel boundaries;
- field/mesh shape and boundary-condition checking.

Even then, prefer annotations, traits, or native-module signatures before a new
statement form.

## 12. Observation and viewer mapping

Rerun remains the recommended first viewer because the pilot already proves
native, browser, timeline, plots, logs, and recording projections from causal
Sema frames. The biological project adds domain archetypes:

- points/spheres for atoms and coarse beads;
- lines/tubes for bonds and polymers;
- meshes for molecular surfaces, membranes, and cell boundaries;
- scalar/vector fields for density, electrostatics, concentration, velocity, and
  uncertainty;
- isosurfaces for electron density or probability fields;
- graphs for resolution and reaction networks;
- synchronized plots for energies, temperatures, residuals, conservation,
  free-energy estimates, and effective sample size;
- text panels for equations, parameters, evidence, and transition reasons.

The adapter maintains an `EntityId -> viewer path` map. Viewer paths are not used
for simulation identity, and rendering cadence never drives integration cadence.

### 12.1 Interactive real-time contract

Physical time, integrator time, frame time, wall time, and viewer time remain
distinct. On the selected Apple Silicon profile the observation plane targets
`10 Hz`, entity-selection response of at most `250 ms` p95, and canonical-frame
age of at most `500 ms` p95 when the simulator can supply frames. The recorder
publishes achieved cadence and latency. Backpressure drops or coalesces only
derived viewer frames; it never skips scientific integration or mutates a
checkpoint.

### 12.2 Selected observable mapping

For `ala2_explicit_v1`, the debugger exposes topology identity, potential and
kinetic energy, per-particle forces, constraints, temperature, total-energy
drift, `phi`/`psi`, and backend/platform evidence. For
`ala2_phi_psi_v1`, it exposes the free-energy surface, basin assignment,
population uncertainty, transition provenance, and lost-information record.

For `insulin_dimer_aq_v1`, it exposes monomer separation and orientation,
interface contacts and hydrogen bonds, monomer structural integrity,
solvent-accessible area, umbrella-window overlap, PMF convergence, correction
terms, and uncertainty. A rendered dimer is never labeled as a free-energy or
formulation result.

### 12.3 Semantic visual level of detail

The viewer does not use geometric distance alone. It combines camera state with
the typed resolution graph and emits one of five semantic views:

| View | Canonical inputs | Permitted projection | Forbidden invention |
| --- | --- | --- | --- |
| Field/quantum | density grid, orbitals, uncertainty, QM region | volume slice, isosurface, reconstruction image | classical electron paths or absent orbitals |
| Atomic | elements, coordinates, bonds, force/charge fields | spheres, bonds, vectors, density overlays | unmodeled atoms or interaction terms |
| Molecular | residues, chains, surfaces, membranes, coarse beads | ribbon, solvent surface, lipid mesh, contacts | affinity or mechanism from appearance |
| Cellular | membranes, organelles, filaments, agents, reaction fields | cutaway, fluorescence-like channel composite, volume | organelles or cytoskeleton not supplied by state |
| Tissue | cell identities, extracellular fields, boundaries, lineage | instancing, density aggregation, tissue slice | cell state or lineage inferred from decoration |

The observation envelope labels every primitive `canonical`, `derived`,
`interpolated`, `illustrative`, or `unknown`. Geometry generated only for visual
continuity uses `illustrative` even when it looks physically plausible. Unknown
data remains visibly unknown. This is how the viewer can approach the requested
microscopy, molecular-surface, cellular-cutaway, and density-map visual character
without converting artistic fidelity into scientific evidence.

### 12.4 Renderer stack

Rerun remains the Phase 3 reference projection for synchronized causal frames,
plots, logs, recordings, and basic 3D inspection. Phase 10 evaluates specialized
render paths behind the same observation contract:

- a molecular renderer for ribbons, solvent-accessible surfaces, membranes, and
  atom/bond picking;
- a volume/field renderer for density, microscopy channels, slices, and
  isosurfaces;
- a GPU scene renderer for high-count cells, organelles, filaments, and tissue
  instancing;
- an offline publication renderer only for explicitly illustrative output.

No renderer owns canonical coordinates or equations. Renderers receive immutable
frame ids and binary buffers, return pick or camera requests, and may retain only
bounded caches. A renderer loss, stale frame, unsupported scale, or missing field
produces a visible typed status and cannot pause or perturb integration.

The first bounded specialized path uses pinned `three@0.185.1` and
`vite@8.1.5`. `prepare_multiscale_viewer.py` verifies the canonical OpenMM
result and frame identities before emitting a bounded scene and byte-digest
sidecar. The browser verifies the scene bytes before creating WebGL geometry.
Atom coordinates and topology bonds remain canonical recorded geometry; the
Marching Cubes Gaussian occupancy envelope is `derived` and explicitly is not
electron density or a solvent-accessible surface. Cellular and tissue scales
remain `unknown` until registered scalar, segmented-volume, or scene sources
exist. This replay renderer does not replace Rerun's causal reference projection
and cannot write scientific state.

### 12.5 Visual actions

Programmatic or direct manipulation uses the same request path:

```text
pick -> canonical EntityId -> inspect
camera/zoom -> bounded visual LOD request
request scientific detail -> refinement proposal -> prepare/validate/commit
move/edit/add/remove -> scenario intervention preview -> policy/evidence gate
```

Preview geometry is visually distinct and carries no scientific evidence.
Accepted changes create a new state version and causal frame. Rejected changes
discard the preview; a viewer can never mutate a committed backend buffer.

### 12.6 Live equation-to-visual loop

The feature is not a prerecorded animation. The scientific loop and the visual
loop share one causal envelope:

```mermaid
flowchart LR
  P[Typed program or edit] --> C[Candidate equation graph]
  C --> V[Unit/topology/evidence/stability/policy validation]
  V -->|commit| E[Versioned active equations and parameters]
  E --> K[Qualified numerical kernel step]
  K --> S[Canonical state plus term values and residuals]
  S --> F[Immutable causal observation frame]
  F --> R[Rerun / Three.js / volume renderer]
  F --> D[Sema equation debugger]
  R --> Q[Pick, camera, or bounded edit request]
  D --> Q
  Q --> P
```

Most frames update numerical state and live equation-term values without
rewriting the equation structure. Adaptation may update parameters or replace a
model/equation subgraph, but only through prepare–validate–commit and a new
version. Each frame therefore carries `model_version`, `equation_version`,
`parameter_version`, evaluated term contributions, residuals, constraints, and
transition cause. Visual geometry and live equations advance together on the
same frame id and physical time; timeline replay restores both.

An agent may translate a bounded description into a candidate equation graph.
The candidate has exactly the authority of handwritten input: none until Sema
type, unit, topology, applicability, evidence, stability, resource, and policy
checks pass. A preview is a visual proposal, not a state mutation.

## 13. Result classes

Every run terminates or checkpoints with one of:

- `ValidatedResult`: passed declared computational and external oracle gates;
- `CalibratedResult`: calibrated in a stated domain but not independently
  validated for the target;
- `ExploratoryResult`: scientifically plausible hypothesis with explicit gaps;
- `UnknownResult`: evidence or convergence insufficient;
- `InvalidResult`: violated assumptions, contracts, or domain;
- `FailedResult`: backend, resource, governance, or infrastructure failure.

Only deterministic checks may promote result classes. Model or agent prose cannot.

## 14. Architecture invariants

1. Sema is the single canonical owner of scenario meaning.
2. A backend is authoritative only for the bounded kernel it implements.
3. A viewer never computes scientific state.
4. Every active interaction term has exactly one owner.
5. Every approximation has a target observable and validity contract.
6. Every model transition is prepare–validate–commit and journaled.
7. Camera state cannot silently alter physical state.
8. Random streams are explicit and partition-stable.
9. Physical, scheduler, observation, frame, and wall time never alias.
10. Missing capability fails typed; no model fallback is implicit.
11. A trajectory is not an ensemble result.
12. A structure prediction is not a dynamics, thermodynamics, or clinical claim.
