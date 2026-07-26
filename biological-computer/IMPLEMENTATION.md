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

**Current status (2026-07-22): `exploratory_unadmitted`.** The definitive
source-bound Phase 8 logical/file identity is
`3164645981cd04fae5811856b166156769b39b35a85bf441748a468a24fa19f7` /
`9a38dc0a0057fcd667fa88e85d88d99a2d65755eefdf0813aa1337933ec419cc`.
Direct parity and molecular-to-mesoscopic transfer pass. The embedded
`readdy_status=failed` and `physicell_status=unavailable` observations leave
`phase8_technical_pass=false`, scientific admission, activation, parameter
apply, evidence reliability, and decision authority false. The exact default
run exercised only the isolated exploratory preview; the active state remained
unchanged.

The retained ReaDDy 2.0.14 calibration is strictly fail closed and binds
project-relative snapshots of the relocation-normalized insulin source. Its
source logical/file identity is
`876735b36c5310de640a346b8ced53529ffccd7c57c34afe29fd34b8b6c10bca` /
`d8f7cc8a5789918f333fcb64da4a8f95a21a268c78bb3fc6bb4a5a8213371b87`.
The current profile, backend, direct/Sema file, canonical result, and evidence
identities are
`24af5cb566db88c6a7edc6927f57988542df3ef0307649276f70939abb895af4`,
`fd47a5598653cee17f51c9cf2a369a3a967674ba937c979415237e6650e8eef0`,
`9000bb00e06c6b00daf03b075f834a46b7cfcaff7be4b61d4e393f3258758679`,
`70ab940f6eecb9aaeb309a068ab20055a58e7df85f686be6fb7669c15cd4995a`,
and
`aaca01c27c19231ffb8401bb9e68399481fbdd098346cd5c8d8c8b61f11aed70`.
Direct and Sema files are byte-identical.

The package manifest records the truthful `Darwin-25.1.0-arm64`
system/release/machine tuple, machine `arm64`, Python 3.12.12, wheel
`3d75da7708a97720b19cf0ca72e1d4d3ba3966907e549e6117ad6359e1b8bbd9`,
and distribution tree
`3224056c6abe65901d0a4333ada3ed294b6ccf52b257e83c3b0cf5c1c00a76ab`.
Current lock file/logical identities are
`4954da4e36977db606c9de16851cb87051584d1665a4f31e4af38934ae1dd203` /
`68213b6717aa735199c87e3e084dc5df6c33173028601f4db751411506502788`.
The rebound execution-manifest file
`687c0cf85a1e2fe7a8ac77af50c3195da858a3168e39f483d498559517f3e025`
binds successful non-rerun Sema capture
`run-000000000000000018c48670deab33a0-00008ec7-0000000000000000`
(completion/journal/run-manifest
`4edbf6001c25ebf57286c1448ad0f3770104cf752248baf24748768bc21b6a6b` /
`248d98f5bdfb1a4fba0195ec64edeb6f6388f09212ef20cc4284f6532e211edf` /
`0c2226f501c0beb95f64aaad9b265bf6ba1ff7067005bdf302f1ca66c77c488d`).
Every listed execution-manifest identity and direct/Sema parity was
independently recomputed.

No retained pre-execution ordering record proves that parameters were locked
before held-out execution. Wholly absent ordering is represented as a normal
typed negative result; malformed, claimed, partial, or tampered ordering is
rejected. Consequently
`parameters_locked_before_execution=false`,
`evidence_rebound_without_execution=true`,
`calibration_evidence_status=chronology_unproven`,
`metrics_classification=exploratory_unadmitted`,
`qualification_pass=false`, and the blockers are
`heldout_chronology_unproven`, `convergence_pass`, and `spatial_pass`.
The retained KS/ESS/rate values are exploratory only. A future qualification
requires a newly ordered execution whose append-only pre-execution records bind
the exact lock and source identities.

The official PhysiCell 1.14.2 macOS prebuilt remains confined to the project
without global install or cache mutation. Bounded tag resolution verifies
commit `dbd3499250141b27600e91e501c54c46f68f2763`; fetch manifest/evidence are
`ed9799d0aa37bfd22620abbbf21ba358a6dafd8efc3c410a1ef3a3c6e68a4179` /
`1945c4f9c6436f1b409e6993597d2e0dc9a0900e674979170a7da77b3e36137a`.
Canonical direct/Sema result is
`04c0f4cd8885e0dd88535a2e01e5b06d7609bd4cfdfa58f36ff28407fe463b97`;
the definitive direct/Sema files are
`46953293d6304b12a7e8ea575d69ff7333bfe89c44598c6ed63b629d206d86c4` /
`27a819ceca949921ce75afe89632255a88c107b207ab224e28ea0498aa5b2c82`.
Timeout and oversized-output process groups TERM/KILL, wait, and prove
descendants absent. Executable/platform/XML/BioFVM coupling is local technical
evidence only. The stock binary has no custom insulin
$2M\rightleftharpoons D$ reaction, so target-rate, reaction, uncertainty, and
scientific-admission gates remain false.

The Sema core owns admission and coupled dynamics. The terminal live source is
`ccdbdc2c51def8ac4a8d9eba22a6e4cb81cd558a8b82b9329e6fbb353dd61ed8`
and binds the post-run PhysiCell envelope. A fresh service smoke observed
generation/state version 0/0, rejected an out-of-bound `dt_s=0.009` with HTTP
422 and stale generation 1 with HTTP 409, then accepted both declared
boundaries `dt_s=0.01` and `dt_s=0.25` with HTTP 200 and monotonic state
versions 1 and 2. Molecular generation remained 0, rejected requests did not
advance state, the live-aware viewer root, scene sidecar, and proxied
`/api/sema/status` routes returned HTTP 200, and both services were stopped.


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

**Current status (2026-07-22): `local_technical_evidence`, full admission
false.** Equal-tolerance NumPy 2.4.1/CPU and PyTorch 2.13.0/MPS executions pass
concentration/mass parity on the frozen default vertical environment. Bulk
buffer-protocol evidence, same-node two-worker partitioning, killed-worker
recovery, checkpoint/resume, partial/corrupt checkpoint rejection, and injected
MPS dispatch-loss recovery pass. These are local technical observations, not
cross-node or physical-device qualification.

The definitive command `uv run ../../target/debug/sema run .` exited 0 under
the 900 s external bound as
`run-000000000000000018c48ee888a04a10-0000d401-0000000000000000`.
Manifest/completion timestamps
`2026-07-22T08:21:21.721Z` / `2026-07-22T08:26:15.404Z` establish 293.683 s
elapsed (the command runner observed 293.98 s wall). Completion, journal, and
run-manifest file identities are
`0ebec85e03a0c8b1799214137ea3dc16eb57165c79ab60ee983b81a2ca56e9fe` /
`b273963b10e177aad13b0743b8fb8d40edf3ec6786f202ddf157213af8fda992` /
`04f089bab32697970dbcd5602b3ec545b3bed3ace43512e5767b8a3cc36dd3a4`.
Its Phase 9 logical/file identity is
`c36e6976d008ab90e1f57cff9c8a3ca45976abfe9b65e1f2d56046b972c70184` /
`8a1c63191cd4cca33b07c0c2a28046ea6ac4273590d034770bfd38e5429a9b03`.
The project-relative direct oracle logical/file identity remains
`202d28306f1ba7d5e73f75b6b0614119a6c42ef2b3206856e013ea3ebe280b2b` /
`97e9bea84b59a0aaec77648fd6827506545c6bf96ff78e0c76b2ae8147cec782`.
The final 27/27-artifact manifest self/file identity is
`eefca39d3a0d778dbf12b453eacceb2f4c51c7649e2fcee8f12bdbeaffe52336` /
`00d796667246100f58407843a9192f91dea403f896f67d63dde5d09a7b093067`.
It binds the exact default run and current main/live file identities
`b2261b56f66b2528db8830934ecf7540eca71d0c61d96e8e09823b008a9e38da` /
`ccdbdc2c51def8ac4a8d9eba22a6e4cb81cd558a8b82b9329e6fbb353dd61ed8`.
The scoped active checkout-absolute-path scan returned no matches.

The earlier `BridgeTimeout` was not a hang: the pinned four-replica ensemble
completed standalone in 153.98 s real (509.37 s user, 309.75 s sys), exceeding
the stale generic 120 s request ceiling. `ensemble.sema` alone declares the
finite 300,000 ms ceiling (about 1.95× measured headroom); ordinary Python
bridges retain 120 s. No retry is accepted as success.

`local_technical_pass=true` and
`same_node_distributed_process_pass=true`, while
`distributed_validated=false`, `cross_node_distributed_validated=false`,
`physical_device_loss_validated=false`,
`sema_bridge_zero_copy_validated=false`, `phase9_admitted=false`,
`phase9_validated=false`, and `scientific_validated=false`.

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

**Current status (2026-07-22): confined local preview, admission false.** The
bounded renderer/replay vertical is runnable, but capture provenance is not
authenticated. The active digest graph is Phase 8 logical/file
`3164645981cd04fae5811856b166156769b39b35a85bf441748a468a24fa19f7` /
`9a38dc0a0057fcd667fa88e85d88d99a2d65755eefdf0813aa1337933ec419cc`
→ volume logical/file
`b050d44233378c0cf45e87bd86d736f260459e97a75b309fca1a98687cc19188` /
`f9b30114aa443b9889f1d5612ab5026747061a9631cf58849944d20bb0d9df91`
→ scene logical/file
`0cff5e8716a3ecc46c4a34f784f203e7b7635c9da81429d15e880505c9fcf8d3` /
`37c9c17ad7c51ffebb0e2cdb60e23e1f5b834166179eafce90f4fc295c2fcf34`
→ canonical production bundle
`7336af8d81101b20705005f9eff8cb957552f57945542527d781c76b2e243b92`.
The current validator/profile file identities are
`daed76c05a5d579a07a54fefdbb3f623a0439956f1e35b0c4783386bca160590` /
`d0b0ae81f7ed83d48f98c41107e10825d8bef89e12d616a34f07e5fbf604a1bf`.
Every bundle entry's current length/digest passed. The scene API contract has
9/9 distinct endpoints including `POST /cortex/propose`, and the browser
discovered and completed `POST /api/sema/cortex/propose`. Baseline and replay
each contain exact 14/14 successful governed browser request contracts, 5/5
qualified control actions, and 9/9 rejected hostname, IP, loopback-alias,
popup, worker, and WebSocket probes. Cellular/tissue geometry remains
`simulated` / `derived_unvalidated`; IDR0116 is measured external-reference
metadata only and `geometry_input=false`.

The current v4 baseline evidence logical/file identity is
`71f67d928ac919838aa396ca1a92a907e36c5f1f6939192bd2f229d00baa83be` /
`82b00f0bf08250a6e40e7d1b437ee4e4a8527607b61765782ff1668323989110`;
its validator/capture IDs are
`a3ef2555-15c7-44ac-afcc-30b53878135f` /
`7fdd19a1-c75a-4d3e-bce8-69605fe50210`.
The current replay observed exact equality for all four PNGs. Its logical/file
identity is
`6e2993f83daeb520fe237a9a44c146d8bfe549d5956a805d1cb35494e5df2f21` /
`fb8b7bac49945c6d68da1db61b326c9753fdb271d4b7d474547f720310986b50`;
validator/capture IDs are
`d347728c-e4b8-4806-9597-c5822efa21c0` /
`e18e4f9c-2fc1-4062-8a9d-87579b471537`.

The baseline/replay schema binds the validator, Phase 10 profile, canonical
scene, production bundle, scientific result, screenshots, runtime, and process
groups; it does not bind `src/live.sema`. The post-run live-only PhysiCell pin
therefore does not require a capture regeneration or default-rerun loop. The
current native qualifier passed after that final pin. The external preview
remains pinned offline at
`70da438d568af067b7e1dd2842c8d7d6ef62320cddcca1397c0a0215b01a555f`.
Exact pixels are an observation, not authenticated provenance. With no vetted
public-key verifier/trust root,
`capture_provenance_status=technical_untrusted`,
`visual_regression_replay_pass=false`, profile admission is false, and
`scientific_validated=false`.

The definitive integration checks were:

- `cargo build -p sema-cli`;
- from `sema/examples/biological-computer`,
  `uv run ../../target/debug/sema check .`, bounded execution of the exact
  default `uv run ../../target/debug/sema run .`, and final
  `uv run ../../target/debug/sema run . -- --qualify-phase10`;
- bind the definitive Phase 9 run with
  `uv run python foreign/python/phase9_manifest.py --run-id
  run-000000000000000018c48ee888a04a10-0000d401-0000000000000000`;
- independently recompute the current default, Phase 9, volume, scene, bundle,
  baseline, and replay identities, plus 14/14 request contracts, 5/5 controls,
  and 9/9 rejection probes;
- smoke malformed/strict OMP result envelopes, typed timeout mapping,
  success-only `--continue` lineage, bounded process-group cleanup, and a
  stubborn descendant cleanup lasting 5.262 s;
- smoke current SDK `Popen` request/close lifecycle (`LIFECYCLE_OK`, 0.046 s,
  process group absent), current Cortex code CLI startup, and Ruff on the four
  changed lifecycle modules; and
- smoke live revision/generation bounds (422/409/boundary 200) plus the
  live-aware viewer and proxy routes, then stop both services.

None of these changes promoted a scientific, admission, trust, profile, or
replay gate. The top biological-computer program remains open. External
scientific blockers are the condition-matched Phase 5 reference;
converged/corrected, independently referenced Phase 6 PMF; a second pinned Phase
7 code; a newly ordered chronology-proven ReaDDy study plus custom insulin
PhysiCell kinetics; real cross-node/device-loss/zero-copy Phase 9 evidence; and
authenticated Phase 10 capture provenance plus measured condition-matched
cellular/tissue evidence.

Separately, release packaging is blocked because the Sema submodule is dirty:
the nested Sema changes require their own commit, followed by a parent Cortex
gitlink update. This version-control action was intentionally not performed and
is distinct from the external scientific blockers.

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
viewer/runtime implementation slice. It did **not** close the Phase 10 technical
profile gate: retained capture provenance remains `technical_untrusted`,
`visual_regression_replay_pass=false`, and profile admission is false. It also
did not change scientific status: every live response and modeled layer remains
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
The final Cortex and molecular routes were smoked on 2026-07-22 rather than
inferred from mocks. Before any rates or concentrations are read,
`load_live_profile` requires Phase 8 file/logical identities
`9a38dc0a0057fcd667fa88e85d88d99a2d65755eefdf0813aa1337933ec419cc` /
`3164645981cd04fae5811856b166156769b39b35a85bf441748a468a24fa19f7`,
ReaDDy file/logical identities
`9000bb00e06c6b00daf03b075f834a46b7cfcaff7be4b61d4e393f3258758679` /
`70ab940f6eecb9aaeb309a068ab20055a58e7df85f686be6fb7669c15cd4995a`,
and PhysiCell file/logical identities
`27a819ceca949921ce75afe89632255a88c107b207ab224e28ea0498aa5b2c82` /
`04c0f4cd8885e0dd88535a2e01e5b06d7609bd4cfdfa58f36ff28407fe463b97`.
Live status reported `exploratory_unadmitted`; ReaDDy, PhysiCell, admitted,
activated, apply, technical, decision-authority, and scientific gates were
false.

A fresh Sema service returned HTTP 200 and byte-identical responses for a live
step and exact retry; changed completed identifiers returned
`LiveRequestConflict`. Reset advanced preview/molecular generations from 0/0
to 1/1. Delayed generation-0 work returned `LiveGenerationConflict` without
mutation, while generation-1 work succeeded. Insulin load advanced molecular
generation to 2; its step/exact retry were byte-identical and changed completed
identifiers returned `MolecularRequestConflict`. Reload advanced generation to
3. Delayed generation-2 step/reload requests returned
`MolecularGenerationConflict` without mutation; a generation-3 step succeeded.
The scene advertises 9 distinct endpoints, and qualified browser evidence
completed `POST /api/sema/cortex/propose`. The service was stopped.

Phase 10's renderer and offline replay are implemented, and exact pixels plus
bounded telemetry were observed. The technical qualification gate remains open
because capture provenance is `technical_untrusted` without a vetted public-key
verifier/trust root. Modeled biology also remains unvalidated pending measured
condition-matched evidence.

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
