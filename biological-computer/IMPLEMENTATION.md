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

**Current status (2026-07-19): `implemented_unvalidated`; the exact-condition
exit gate remains red.**

The bounded OpenMM ensemble remains explicitly exploratory: four independently
seeded replicas produce nine basin transitions, ESS $=6.0096$, and
$\hat R=1.4434$, so `converged=false`. The OpenMM well-tempered-metadynamics
technical benchmark passes with eight replicas, at least nine transitions each,
$P_\mathrm{left}=0.4517$, and
$\Delta F=-1.1496\ \mathrm{kJ\,mol^{-1}}$.

A hash-pinned public three-replica, $3\times250$ ns alanine ensemble now
reproduces the published 1,405.5 ps and 69.25 ps relaxation timescales. Its
preregistered `phi_positive` observable has 224 transitions, ESS $=266.81$, and
$\hat R=1.00269$, so the public ensemble itself converges. It is classified
`published_related_reference`, not condition matched: it uses
AMBER ff-99SB-ILDN/TIP3P under ACEMD, while the selected benchmark remains
Amber19/TIP3P-FB under OpenMM. This evidence cannot close the exit gate.

Two learned-model profiles are runnable. The MIT MACE-MP-0a silicon profile
retains exact direct parity and physical residual checks but remains
`molecular_validated=false`. The Academic Software License MACE-OFF23 large
profile is checkpoint-, package-, SPICE-test-archive-, and provenance-pinned.
On 12 calibration and 12 disjoint held-out organic configurations it reports
0.3893 meV/atom energy RMSE, 14.4463 meV/Å force RMSE, 0.8942 conformal
coverage, qualified compressed-geometry OOD blocking, translation/symmetry
checks, and symbolic-only/learned-only/hybrid held-out residual ablations.
Direct ASE/MACE and Sema-mediated results match exactly.

Phase 5 is therefore feature complete but not scientifically validated. The
remaining blocker is an accessible hash-pinned reference matching the selected
Amber19/TIP3P-FB, 300 K Langevin condition and preregistered observables and
tolerances.

Reproduce the pinned prerequisites before invoking the Sema vertical:

```bash
uv sync --frozen
uv run python foreign/python/reference_fetch.py
uv run python foreign/python/reference_oracle.py
uv run python foreign/python/mace_fetch.py
uv run python foreign/python/mace_oracle.py
uv run python foreign/python/mace_off_fetch.py
uv run python foreign/python/mace_off_oracle.py
```

Every fetcher uses a recorded URL, enforces a byte bound, verifies the expected
SHA-256 while streaming, and publishes atomically into the ignored project
cache. Direct and Sema-mediated paths fail closed when an artifact is absent or
mismatched.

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

**Current status (2026-07-19): `implemented_unvalidated`.** A hash-pinned
eight-experiment human insulin ITC record validates the declared 298.15 K,
pH 2.5, 0.1 M glycine/HCl, zinc-free, ligand-free thermodynamic reference. The
CC0 RCSB `6S34` biological assembly is URL-, size-, and SHA-256-pinned; the
explicit-solvent OpenMM profile rebuilds the two-monomer, 102-residue topology
at pH 2.5 with six preserved disulfides, Amber19/TIP3P-FB, 0.1 M ions, and
15,971 atoms. Independent direct and Sema-mediated technical runs match. The
replicated windowed PMF evidence
`d014f7472c21d3dfee2511303cbd24f805e78f21f9e1ee5f8a9384d00d84c235`
passes direct parity, technical, overlap, and $\hat R$ gates, but fails
autocorrelation and effective-sample-size convergence. It therefore emits no
standard-state $\Delta G$ and retains `association_validated=false` and
`scientific_validated=false`; the independent condition-matched reference and
all correction gates also remain open.

**Selected first subproblem**

`insulin_dimer_aq_v1` estimates human-insulin monomer/dimer association in one
declared zinc-free, ligand-free aqueous condition. Use the zinc-free dimeric
human-insulin RCSB `6S34` biological assembly only as a geometry seed; preserve
all disulfide topology; use a qualified protein/water force-field profile; and
declare protonation, ions, temperature, pressure, box, restraints, and every
preparation transform.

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

**Current status (2026-07-19): `implemented_unvalidated`.** The pinned PySCF
2.11.0 fixed-partition Zundel technical profile still passes its energy, force,
finite-difference-gradient, and symmetry checks. The final insulin-specific
fixed-partition primary execution also converges in PySCF and passes its
technical and partition gates. Psi4 is unavailable in the bounded environment,
so the secondary backend did not execute, multicode residuals are unavailable,
every multicode energy/force/charge/reaction-coordinate gate remains false, and
`phase7_validated=false` / `scientific_validated=false`. The prior bounded H₂
seam is not treated as insulin multicode evidence.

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

**Current status (2026-07-22): `implemented_unvalidated`.** The insulin
thermodynamic result is transferred through a source-digest-bound
parameterization edge into a bounded 64-voxel reaction-diffusion model. The
current Phase 8 result
`7e67dda1b141043d19d762f97fb0c777141651eab78db216c644f790b22ab832`
is stored in artifact
`0c48b4fc046b8efc693ba5eef4c63f143b5c6d6364e2548e590d184128db0d74`;
its direct parity and transfer pass, while its embedded ReaDDy target-rate,
concentration, uncertainty, and qualification gates remain false. Its
`physicell_status=unavailable` is historical profile-local status, not a global
availability claim.

The separately retained preregistered ReaDDy 2.0.14 calibration binds
`config_sha256=2dd271eb58a9f84b34813b00124d39ce28b2d171bf91efc9ce8ad223ae5a52dc`,
`evidence_sha256=c663bf5183047e41bd0b47740dabd2a8239194b1b906b7f399cae142bfb98d7b`,
and
`result_sha256=d2c5d826b353173675587def970eff1b065b70153716d1393c07f2a197099556`.
Its direct and Sema files are byte-identical at
`5e3bb64986e1d3af156237c8d2d05375c10b29d30286c46a0b412c5e70f61388`;
the calibration lock also binds the recovered preregistration source snapshot
at `d73f7e256991fbf50a3498a45a054b80d514d8813c0907490cfdecfc0a035140`.
Parameters were locked before disjoint held-out execution, with no
post-held-out tuning. Rate, $K_d$, confidence-interval, concentration, and
event-count gates pass, but spatial KS is $0.349351 > 0.15$ and total ESS is
$46.92 < 100$; `qualification_pass=false`,
`phase8_scientific_validation=false`, and `scientific_validated=false`.

The separately retained PhysiCell evidence uses the official 1.14.2 macOS
prebuilt without a global install or host mutation. Its remote-verified fetch
manifest is
`24480014f43f092939120496354340cddf8d69c78c80833466c59b2c8ed83a23`
with inner evidence
`0d6f8b07e94d036ab761d2cb5703fda4f9b2f16fb264b2c934658683c83a9c5d`.
The release asset and universal binary retain their pinned identities and byte
sizes, and the arm64 slice links only `/usr/lib/libSystem.B.dylib`. Missing,
unverified, tampered, corrupt-asset, and corrupt-binary manifests all fail
closed with typed errors. Executable, platform, XML/BioFVM field,
concentration, spatial, mass, uncertainty-bound transfer, failure-contract,
and cell secretion/uptake coupling gates pass. Canonical direct/Sema parity is
`ac0c476c978986ea7272b857b1c36d115dc9b3d3f36050c570c519ce8022d636`;
the direct artifact is
`1a5f7dcbcf0268d40ef981dc5d19e152043bed43144f9a17bf10e75740aaa2ef`
and the current full-run Sema artifact is
`4d2db9154c5e803ea216aa4576e804cb61f49a1c7ca29ed883fc77f259856d11`.
Verified fetch provenance is required for `technical_qualified=true`. This is
stock field-and-cell coupling evidence, not custom insulin kinetics:
`target_rate_evidence=false`, `insulin_reaction_supported=false`,
`scientific_uncertainty_evidence=false`, and `scientific_validated=false`.
Phase 8 remains blocked on ReaDDy spatial/ESS and a pinned custom PhysiCell
$2M\rightleftharpoons D$ reaction with target-rate and uncertainty evidence.

The Sema core now owns the executable model-admission, control, and coupled
dynamics layer rather than treating the mesoscopic backend as the terminal
authority. `ControlIntent` keeps a natural-language statement beside bounded
typed targets; only the typed fields affect execution. A source-bound candidate
must pass `std.adaptive_dynamics` validation, dwell-time, hysteresis, and
evidence gates before activation. Native Sema equations then compose insulin
mass-action association, cellular signaling, and tissue response, use the
global-convex QP kernel for bounded control selection, and integrate through the
RK45 ODE kernel. The 2026-07-19 end-to-end run activated
`insulin_dimer_reaction_diffusion_v1`, selected cellular gain
`0.6328613825251687`, reached tissue response `0.07842851199225888` for target
`0.08`, and preserved molecular mass to
`1.7763568394002498e-16` relative residual. The result remains
`scientific_validated=false`: cellular/tissue coefficients are a bounded
technical contract, and no LLM or learned cross-scale controller is authorized
without matching applicability and independent evidence.


**Deliverables**

- one molecular-to-reaction-diffusion parameterization edge;
- SBML/BioNetGen interchange for network/rule state;
- ReaDDy spatial execution adapter;
- retained official-prebuilt PhysiCell executable/platform/XML/BioFVM
  field-and-cell coupling evidence, without custom insulin kinetics;
- uncertainty-preserving parameter transfer and reverse discrepancy signal.

**Exit gate**

A bounded benchmark preserves target rates, concentrations, spatial distributions,
and uncertainty across the molecular/mesoscopic boundary. No claim is made that a
cell emerges automatically from atomistic dynamics.

### Phase 9 — Performance portability and distributed execution

**Current status (2026-07-22): `technical_profile_validated`,
`scientific_validated=false`.** Equal-tolerance NumPy/CPU and PyTorch/MPS
executions pass concentration and mass parity on the selected Apple Silicon
profile. Bulk buffer-protocol evidence, local two-worker multiprocess
partitioning, killed-worker failure detection/recovery, checkpoint/resume,
partial/corrupt checkpoint rejection, and injected MPS-dispatch device-loss
recovery pass against Phase 8. The final default run emitted result
`1000686293784cc95f86ed867ec2b8eb92c821a88a1b35fc6868fe4d2788e655`
and artifact
`477fbaef7eba93bd0cdb44a96ccf8665473f30e7e71a9f9b1e05f38bc1776786`;
the active manifest logical identity is
`3be9086631708e48cb40e437316c6545a8cae21105fa418f60bf70760f452911`.
The evidence is deliberately limited to one machine:
`cross_node_distributed_validated=false`,
`physical_device_loss_validated=false`, and
`sema_bridge_zero_copy_validated=false`. Local multiprocess execution and an
adapter-injected loss are not relabeled as cross-node or physical failure.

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

**Current status (2026-07-22): `profile_validated`,
`scientific_validated=false`.** The bounded specialized-renderer vertical is
runnable. The current source chain is Phase 8
`7e67dda1b141043d19d762f97fb0c777141651eab78db216c644f790b22ab832`
→ volume result
`158346c12ff69fdb040f413290da111a134a038441479c6d0e46cab8716e2550`
→ scene artifact
`ccceee832f287bb28809176efd405f0dd69f5fd34d31b78229e627b5bde9b26f`.
Fail-closed exporters map 101 canonical replay frames onto the reference
dynamics panel and publish a bounded `sema.multiscale-viewer/v4` scene. A
source-bound generator retains 24 RLE cellular and tissue field frames under
`sema.biological-volume-frames/v2` and one bounded
`sema.biological-scene-model/v1`. The modeled cellular/tissue geometry remains
technical visualization, not measured scientific evidence.

The pinned Three.js/Vite viewer now uses GPU instancing and vertex-shader
scenario equations instead of point-volume stand-ins. Tissue shows intermingled
human-islet cell classes, exocrine context, nuclei, extracellular matrix, and
branched microvasculature; the cellular cutaway shows membrane, nucleus,
mitochondria, cytoskeleton, receptors, insulin granules, and repeated proteins;
the molecular and atomic scales render the same selected 6S34 protein lineage.
Every cell, organelle class, protein atom, and atomic neighborhood is pickable.
The focus lineage survives continuous logarithmic field-of-view changes, and a
second click descends only where a resolved child model exists. Four
configuration-defined scenarios vary bounded glucose, oxygen, cytokine, and
insulin-demand parameters while remaining labeled `illustrative`.

Sema now types entity focus paths, bounded cellular scenarios,
field-of-view-driven scale selection, GPU instance/upload/update budgets, and
admission decisions. The viewer digest-verifies every packed typed array before
creating a GPU resource. Canonical alanine dynamics remain visibly separated
from reconstructed insulin structure and illustrative cell/tissue morphology.

Real-Chrome smoke on Apple M3 Max / ANGLE Metal at `1440×1000` exercised all
four scale buttons, the 1 nm–1 mm boundary at 1 µm, all scenario/population
controls, tissue-to-cell-to-protein-to-atom selection descent, and WebGL error
checks. Observed display rates were 104–120 fps for 72–2,760 visible instances,
with 0 WebGL, console, or page errors; the GPU path uploads 32 bytes of changing
uniform state per frame outside explicit population-filter changes. The
`390×844` layout retained a valid 390×520 canvas, all controls, 2,760 tissue
instances, 120 display fps, and no horizontal overflow or browser errors. The
complete pinned Sema vertical also ran through Phase 10 with
`bounded_replay=true`.

The retained Phase 10 renderer qualification binds scene
`ccceee832f287bb28809176efd405f0dd69f5fd34d31b78229e627b5bde9b26f`
and production bundle
`ea96513f72704dd215804fe956c055641ce04bb55d6d681353174564c23e6c3e`.
Four scales qualify at minimum 57.6970 fps with 60 Hz input, 10 Hz canonical
updates, 0.5 ms pick p95, 38,373,972 allocated GPU bytes, bounded drops,
renderer-loss recovery, and exact baseline/replay PNG identity. Render evidence
`322697474613cbb3d0990232f7a2993099e8450e02c8a1bc60f91f263cfa169d`
and visual replay
`41bd3a2943e9bd55931c5d3f768e4db496bf2e4b4a70c82d3fa90954bf615fdf`
are hash-valid. IDR0116 remains `external_reference_only` with
`geometry_input=false`. This closes only the renderer/profile gate; all modeled
cellular/tissue layers and biological responses remain
`scientific_validated=false`.

The final-review commands were:

- from the repository root, `uv run ruff check
  src/cortex_cli/code/harnesses/omp.py
  src/cortex_cli/code/omp_serve_bridge.py src/cortex_cli/code/sdk.py
  sema/examples/biological-computer/foreign/python/mesoscopic_backend.py
  sema/examples/biological-computer/foreign/python/portable_backend.py
  sema/examples/biological-computer/foreign/python/readdy_calibration_backend.py
  sema/examples/biological-computer/foreign/python/physicell_backend.py
  sema/examples/biological-computer/runs/portable/phase9-sema-runner/foreign/python/portable_backend.py
  sema/examples/biological-computer/runs/readdy-calibration/sema-runner/foreign/python/readdy_calibration_bridge.py
  sema/examples/biological-computer/runs/physicell/sema-runner/foreign/python/physicell_bridge.py`;
- from `sema/examples/biological-computer`,
  `../../target/debug/sema check .` and
  `uv run ../../target/debug/sema run .`;
- from `viewer`, `npm run validate:phase10`; and
- `../../target/debug/sema run
  /Users/xpitfire/workspace/cortex/sema/examples/biological-computer --
  --qualify-phase10`.

The full dot-path run completed after runtime project-root normalization. A
warm service started by `uv run ../../target/debug/sema run . -- --live --port
8790`, and an actual `POST /api/sema/cortex/propose` returned HTTP 200 with one
bounded proposal, left program/state version unchanged at 0 → 0, and retained
`scientific_validated=false`. The retained OMP smoke commands
`PYTHONPATH=src python .sema-scratch/omp-final-smoke/smoke.py` and
`PYTHONPATH=src python .sema-scratch/omp-wait-smoke/run.py` observed bounded
stdout/stderr, timeout and shutdown, reaped SIGTERM-ignoring descendants, and
no orphans; their transient scratch directories were removed after execution.

The 2026-07-19 live-viewer extension adds bounded, explicitly
non-authoritative computation instead of replay-only parametric motion. Tissue
populations move in element/population-scoped GPU vertex kernels. The selected
862-atom insulin structure runs one bounded spring/topology integration loop,
including browser-verified bounded bond break/form operations. A local natural-language
compiler admits bounded signal, motility, morphology, thermal, bond-strength,
bond-break, and bond-form edits, records immutable edit-plan descriptors, and
rejects unsupported requests without mutating state. Field-of-view input now
drives continuous spatial camera motion, selected-object anchoring, and
crossfaded scale weights. Element-layered meshes preserve high-contrast
H/C/N/O/S colors and correct per-element raycast identity.

Chrome / ANGLE Metal verification observed changing GPU tissue frames at
109 fps for 2,760 instances and a changing molecular RMSD at 101 fps. Natural
language changed beta-cell radius by exactly 1.15×, combined 2× immune motility
with 40% cytokine input, and changed the active topology 797 → 796 → 797 through
break/form commands. Sixteen sampled field-of-view values moved the camera
continuously from 33.725 to 23.825 scene units across all four representations.
Molecular and atomic per-element picks resolved to distinct source atom labels.
All final browser checks reported zero WebGL, console, or page errors.

The hierarchy is now selection-resolved rather than an unconditional global
stand-in. Three versioned bindings connect the selected illustrative beta cell
to its cellular protein instance, that instance to digest-bound RCSB 6S34
insulin, and a source atom to its bonded atomic neighborhood. Registered
descendants are not camera-frustum culled; depth writes are enabled only for
effectively opaque crossfade layers. The focus path is retained while zooming
out and back. Browser verification crossed tissue, cellular, molecular, and
atomic scales from slider 585 to 45, then orbited the atomic view without
changing the selected `A:16:LEU:HD23` lineage, WebGL error, or 120 fps display
rate.

The 2026-07-19 integration removes the runtime boundary between the live viewer
and Sema control. `npm run live` supervises canonical scene preparation, a
persistent Sema service, and the same-origin Vite viewer. The service owns the
coupled state, sequence, and state version; it publishes their digest-bound
`sema.biological-live-status/v1` snapshot and rejects stale controls with
`LiveStateConflict`. Accepted `sema.multiscale-dynamics-step/v1` requests carry
only an expected version and bounded inputs. Each 10 Hz step reruns the
global-convex gain optimizer and RK45 coupled equations in Sema; the browser
projects the returned molecular, cellular, and tissue state.

The combined command and both proxied HTTP contracts ran successfully. Chromium
resumed Sema sequence/state version 595 → 599 across a page reload, sustained
120 fps with zero molecular-mass residual, and reported no WebGL, console, or
page errors. Breaking one source topology bond changed active bonds 797 → 796
and integrity 0.984561 → 0.842148 while advancing the Sema-owned state; reset
restored 797 bonds. Selecting the insulin-resistance scenario changed the
Sema-optimized cellular gain from 0.513863032 to 0.765363148. This closed the
viewer/runtime integration slice; the retained renderer qualification described
above subsequently closed the technical Phase 10 profile gate. It did not
change scientific status: every live response and modeled layer remains
`scientific_validated=false`.

The 2026-07-19 ownership and anatomy rework removes Python from the live-viewer
preparation and control path. Native Sema now performs the project-confined
file reads, result and sidecar SHA-256 checks, JSON assembly, fixed-width PDB
metadata parsing, and curated OpenMM-topology binding. Replacing the former
general-purpose Python scene assembler preserved the exact
`1245ac32510eb5542b54ce72c74c815c18e6c3c5f55d408eff7cdbf825c5681d`
scene digest. `npm run prepare:scene` and `npm run live` invoke Sema directly;
Python remains only behind explicitly specialized scientific bridges outside
the viewer runtime.

The version-four scene envelope binds the CC-BY-4.0 IDR0116 human-islet
nanotomy reference from de Boer et al. (image 13457674, 47,284 by 47,229
pixels, 2.528 nm/px) as a static measured reference with publication, dataset,
license, attribution, and deep-zoom metadata. It is displayed separately from
the modeled live state. Eight composition profiles drive distinct endocrine,
exocrine, adipocyte, immune, and vascular morphology shells and cargo markers.
Endothelial walls, blood-filled lumens, and erythrocytes are separate render
layers; atoms and bonds have independent controls and materially different
radii. All four semantic scales remain continuously zoomable and
selection-resolved.

Sema now owns a bounded `sema.biological-population-state/v1` session and a
version-checked `/api/sema/intervene` endpoint. Signed push/pull force,
molecule injection, mutation seeding and propagation, stress adaptation,
clearance, and cell death/ablation are applied in Sema before the browser
projects the returned state. Direct endpoint verification committed force,
injection, mutation, and ablation through state version 4, then a coupled RK45
step advanced to version 5 with `technical_pass=true`. Browser controls later
committed the same four intervention classes through versions 4819–4822:
viable cells changed 2,759 to 2,758, mutated cells 5 to 8, and dead cells 1 to
2. The measured reference loaded with its declared resolution and license;
tissue and molecular views sustained approximately 66 and 120 fps
respectively with no WebGL, console, page, or Sema fault. These are bounded
technical interactions, not calibrated biological predictions, and every
response remains `scientific_validated=false`.

One explicit illustrative boundary converts current molecular topology and RMSD
into the bounded `molecular_integrity` control input. Sema, not the shader,
propagates that input through optimized cellular gain and the coupled
cellular/tissue equations; the shader and selected-entity probe receive only the
returned state. Breaking one baseline bond changed active topology 797 → 796
and integrity 0.984561 → 0.842148 while Sema advanced its state; reset restored
the baseline topology. These remain bounded causal technical dynamics, not
calibrated biological effect sizes.

The Sema domain now carries shaped scalar/vector/tensor/per-atom/categorical/
distribution property payloads, units, conditions, evidence identities,
method scopes, atom-count bounds, interaction profiles, reaction proposals, and
fail-closed admission decisions. The full vertical executes the final PySCF
insulin fixed-partition primary profile while keeping Psi4 unavailable and every
multicode validation flag false. Fixed-topology OpenMM and MACE-OFF properties
remain scoped to their own evidence; insulin reaction claims remain blocked.
The viewer never treats method availability or the prior H₂ technical seam as
system-specific insulin qualification.

The native Sema session now owns bounded spring integration, coordinates,
topology, topology digests, integrity, molecular-to-cell/tissue coupling, and
transactional reset. The TypeScript viewer receives typed arrays through
the generated API client and performs validation, GPU projection, picking, and
rendering only; it contains no independent compiler, molecular simulator, or
scientific-state fallback. Source coordinates are digest-bound, while their
bounded spring evolution and downstream biological response remain illustrative
and are not qualified molecular dynamics, measured microscopy, electron
density, a solvent-accessible surface, or patient data. A separate evidence-bound
agent endpoint is proposal-only and requires an explicit versioned Sema commit.
Canonical alanine evidence remains immutable and separate from the live Sema session.
The viewer also projects continuous Sema-coupled motion for visible tissue
cells, vessels, organelles, receptors, granules, proteins, and contextual
molecular beads. The GPU displacement field is driven by the current Sema
scenario, molecular-to-cell/tissue coupling, interventions, and bounded motion
controls; receptor displacement is constrained to the membrane tangent. At
tissue and cellular scale, the equation panel exposes live association, drift,
coupling-field, cellular-gain, tissue-response, and integrity signals; molecular
and atomic scales retain the immutable canonical alanine energy terms. These
motions and interaction signals are illustrative projections, not qualified
force fields, molecular dynamics, or measured cellular behavior.

Source-derived MarchingCubes surfaces now normalize atom positions around the
molecular bounding-box center before applying the same ångström-to-scene scale
used by atom, bond, and ribbon geometry. This removes the per-axis registration
error previously introduced when an elongated structure occupied a
largest-dimension cube but the surface was translated by the narrower
axis-specific bounding-box center.

Shared live-state evolution is duplicate-safe without accepting arbitrary stale
frames: the Sema service replays only the immediately duplicated global
sequence/state transition, and molecular requests carry their source key and
replay only the exact current sequence/state request. Mismatched sources and
other stale requests remain typed conflicts. The viewer classifies those
conflicts as synchronization contention, reconciles with bounded retry backoff,
and continues rendering the last verified physical state without changing
playback or dynamics controls. Direct API evidence returned 200 for an initial
and exact duplicate step with identical sequence/version while authoritative
state advanced once; an exact-current molecular request with `dt_s=0` remained
a typed 422. Two same-source viewers stayed `SEMA DYNAMICS ON` for 20 seconds
while 1,997 frames rendered, simulation time advanced 20.075 seconds,
sequence/version advanced monotonically by 105, p95/max frame time held at
16.7/17.6 ms, and no frame exceeded 50 ms. A forced cross-source conflict was
labeled `contended` from 31 ms to 148 ms, recovered to
`live`/`source-bound`, and advanced simulation time 5.025 seconds at 102 fps
with zero blocked frames.

The live project now includes a bounded seven-state metabolic/immune physiology
loop. Adaptive RK45 advances glucose, insulin, native beta mass, cytokine,
immune-effector, regulatory-T-cell, and graft-beta state in explicit model time;
status and step envelopes report physical units, solver steps/error, equation
text, source identifiers, and `scientific_validated=false`. Eight viewer
scenarios commit typed signal and coefficient changes to that same Sema-owned
state. Browser evidence produced a meal-response increase from 98.0008 to
114.9281 mg/dL glucose over 0.25 model days, 0.8448 mg native-beta loss over
1.225 model days of autoimmune challenge, and 38.6746 mg shielded-graft growth
from zero while each solver result remained technically admissible.

The live editor also exposes a governed proposal-only Cortex bridge pinned to
GPT-5.6-Sol through the OMP harness. The harness runs in an OS sandbox whose
writes are confined to a temporary proposal workspace. Model output is accepted
only as bounded signal/coefficient data with exact Sema names and units; it
cannot emit or activate source code. A final browser proposal left cytokine
release at `0.8 /day` and program version 2 until explicit approval, then
committed `0.4 /day` at version 3. Viewer boot preserved program version 0 and
labeled the existing state `current` rather than silently applying a scenario.
A `1 µM` molecular intervention advanced its typed event state while leaving
plasma physiology exactly unchanged because no volume/concentration conversion
contract exists.
Separate glucose-stabilization and beta-cell-restoration objectives produced
bounded coefficient proposals while program version stayed unchanged; both
remained unvalidated and required explicit apply.
The actual Cortex route was smoked on 2026-07-19 rather than inferred from a
mock: two sequential real POSTs on one warm session returned HTTP 200 in
11.978 s and 8.551 s with exact schema/identity and bounded operations while
program `state_version` remained `0 → 0`. The production-built TypeScript UI
also returned HTTP 200 and left the program unchanged before explicit apply.
SDK policy grants only `harness.session` in a private `0700` proposal workspace;
Sema agent/approval access is denied, auto mode remains safe, memory writes are
disabled, and the Sema Python bridge supplies the outer OS sandbox.

The production preview remained source-bound with `technical_pass=true`; a
five-second render sample advanced 26 Sema transitions at 108.06 fps with no
reported fault. The Sema checker, Ruff, TypeScript
checker, and production Vite build pass.

Phase 10's technical renderer/profile gate is qualified with retained
30 fps/60 Hz/10 Hz telemetry, GPU and pick measurements, exact visual
regression replay, and renderer-loss recovery. This does not validate modeled
biology: cellular/tissue geometry, live interventions, and coupled responses
remain `scientific_validated=false` pending measured evidence.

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
