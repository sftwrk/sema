# Research Landscape and Novelty Assessment

## 1. Conclusion

The proposed project is not novel because it uses multiple scales, QM/MM,
coarse-graining, adaptive resolution, GPU molecular dynamics, rule-based biology,
or interactive 3D separately. Mature research and software exist for each.

The credible research contribution is their language-level composition:

1. one typed resolution graph spanning physical models and biological objects;
2. first-class approximation, omission, applicability, and refinement contracts;
3. audited adaptive switching driven by scientific error and requested
   observables rather than renderer level of detail;
4. causal equation-to-entity debugging across backends and scales;
5. Sema agents that may propose models or scenarios while deterministic evidence
   gates control activation;
6. explicit separation of structure prediction, dynamics, thermodynamics,
   kinetics, network effects, and clinical claims.

That combination is promising but remains a hypothesis until a bounded benchmark
shows conservative coupling, calibrated error, useful adaptivity, and acceptable
performance against strong existing tools.

## 2. Closest scientific analogies

### 2.1 QM/MM and multiscale chemistry

The clearest analogy is quantum mechanics/molecular mechanics. A small reactive
region is evaluated with quantum methods while the larger environment uses
classical mechanics. The 2013 Nobel Prize in Chemistry recognized Karplus,
Levitt, and Warshel for multiscale models of complex chemical systems and
specifically describes drug–protein simulations that apply quantum calculations
to the interacting atoms and classical physics to the rest.

**Correspondence to this project:** local high-fidelity equations, cheaper
surroundings, and explicit coupling.

**What remains:** typed dynamic partitioning, error budgets, provenance,
resolution transitions, and language-level inspection.

### 2.2 Adaptive-resolution molecular simulation

Hamiltonian adaptive-resolution simulation (H-AdResS) couples regions at
different molecular resolutions while preserving a global Hamiltonian and
controlling equilibrium density or pressure.

**Correspondence:** the user’s idea that a focused region is explicit while
surroundings become coarser.

**Critical difference:** changing resolution is not equivalent to visual zoom.
The interface must handle thermodynamics, density/chemical potential, force or
energy consistency, and latent degrees of freedom. A simple blur or average is
not sufficient.

### 2.3 Adaptive mesh refinement

AMReX concentrates grid resolution where error or physics requires it and runs
across MPI, OpenMP, CUDA, HIP, and SYCL. It also couples particles, fields, and
complex boundaries.

**Correspondence:** locality, dynamic refinement, multilevel fields, GPU/HPC
portability.

**Transferable lesson:** scientific error estimators and conservative
restriction/prolongation should drive refinement. Viewport requests are advisory.

### 2.4 External multicode coupling

MiMiC is a multiscale computational-chemistry framework that couples external
programs. Its documented 2026 direction includes electrostatic-embedding QM/MM,
GROMACS/OpenMM, CP2K/CPMD/Quantum ESPRESSO, and GPU interaction terms.

**Correspondence:** Sema can own the model and coupling contract while mature
engines execute specialized kernels.

**Transferable lesson:** do not rebuild every solver. Invest in one precise
coupling ABI, identity model, units, error semantics, and provenance.

## 3. Closest software analogies

| System | Existing capability | Relevance | Not sufficient by itself |
| --- | --- | --- | --- |
| OpenMM 8.5 | GPU/CPU molecular dynamics, custom forces, common force fields, PME/Ewald, custom integrators, plugins, C/C++/Python APIs | Recommended first atomistic backend | Not a cross-scale epistemic language or cell simulator |
| GROMACS 2026.3 | Mature biomolecular MD, PME, extensive analysis, GPU/HPC execution | Performance/reference backend | Configuration and workflow are not the proposed typed resolution graph |
| PLUMED 2.10.1 | Collective variables, on-the-fly analysis, free-energy and enhanced-sampling methods across many MD codes | Required for rare events and binding/folding ensembles | Does not define the whole multiscale scenario or evidence lifecycle |
| MiMiC | Coupling of MM and quantum engines, electrostatic embedding, multicode architecture | Strong QM/MM adapter analogy | Does not supply Sema semantics, biological hierarchy, or debugger |
| ReaDDy 2 | Particle reaction-diffusion with interactions and crowding | Molecule-to-cell spatial bridge | Not atomistic MD or a whole-cell model |
| SBML | Open, tool-independent representation of computational biological-process models | Network interchange and model import/export | Does not encode atomic physics or adaptive spatial resolution |
| BioNetGen | Graph/rule-based biochemical reaction networks with binding and modification | Biological circuit and combinatorial-state analogy | Rules do not automatically provide molecular geometry or force fields |
| PhysiCell | Agent-based cells plus diffusing microenvironment, scalable C++ execution | Cell/tissue level and emergent behavior | Not an atomistic or quantum simulator |
| AlphaFold 3 | Joint structure prediction for proteins, nucleic acids, small molecules, ions, and modified residues | Starting-structure proposal and confidence evidence | Structure prediction is not a trajectory, free energy, kinetics, mechanism, or clinical proof |
| MACE | Equivariant learned interatomic force fields with higher-body-order messages | Faster approximation to quantum reference forces | Valid only in its training domain; requires energy/force and out-of-domain validation |
| Rerun | Open-source logging, storage, query, visualization, timelines, 3D, and recordings | Recommended projection/debug presentation | Must not become the scientific runtime |
| Mol* | High-quality WebGL molecular, trajectory, orbital/density, cryo-EM, volume/segmentation, and mesoscale visualization; embeddable and programmatically controlled | Leading Phase 10 molecular-to-mesoscale renderer candidate without building a viewer from scratch | Its scene state and annotations must map to Sema ids/evidence; rendering and built-in analysis are not canonical simulation |
| napari | Interactive 2D/3D/higher-dimensional arrays with points, polygons, segmentations, annotations, NumPy, and Zarr | Leading microscopy, reconstruction, and cellular-volume inspection candidate | It is an imaging viewer, not a molecular dynamics or cellular physics backend |

## 4. Scientific critique by concept

### 4.1 “All forces are always calculated”

This is unnecessary and counterproductive. The useful first-principles contract is
not “run every known theory” but:

- enumerate candidate interaction families;
- prove applicability or negligibility relative to target observables and error
  tolerance;
- activate finer physics when conditions invalidate the certificate;
- retain measured constants and derivation provenance.

At biological energies, electromagnetic interactions and quantum electronic
structure dominate chemistry. Nuclear structure is already represented through
measured isotope, mass, charge, and parameter data. Strong/weak processes need a
separate radiation or nuclear-reaction scenario. Gravity is many orders below the
molecular error floor.

### 4.2 “Lower-level calculations continue underneath”

At large scale, this would erase the computational benefit. Proper coarse-graining
integrates out or marginalizes lower-level degrees of freedom and replaces them
with an effective potential, constitutive law, stochastic term, free-energy
surface, reaction rate, or parameter distribution. The lower-level model may run
occasionally for calibration, overlap validation, active learning, or refinement,
but not invisibly at full cost everywhere.

### 4.3 “Constants turn into equations as the view expands”

A scalar constant is usually too weak. The surroundings should appear as a typed
boundary operator:

- electrostatic potential or multipole field;
- PME/mesh contribution;
- pressure/temperature reservoir;
- chemical potential;
- stochastic bath or memory kernel;
- learned closure with uncertainty;
- flux or concentration boundary.

When the explicit domain expands, the overlapping boundary contribution is
removed and replaced transactionally by the newly resolved equations.

### 4.4 “A single real-time simulation predicts binding and side effects”

Protein folding and binding are ensemble and rare-event problems. Relevant
outputs include free-energy differences, transition rates, populations, and
confidence, not only a visually plausible trajectory. Enhanced sampling,
replicas, convergence checks, and external data are essential.

Side effects span target binding, off-targets, metabolism, transport,
pharmacokinetics, tissue exposure, signaling, gene regulation, immune response,
and population variation. Atomistic simulation can inform the first layers but
cannot derive the whole chain without separate models and experimental evidence.

### 4.5 “Emergence appears automatically while zooming out”

Emergence must be operationalized. For liquid water, for example, the project
would need observables such as density, radial-distribution functions, diffusion,
viscosity, dielectric response, and phase behavior under declared thermodynamic
conditions. A visual cloud that looks liquid is not evidence.

## 5. Where the project can be genuinely innovative

### N1 — Approximation as a typed program value

Most simulation stacks document approximation in papers or configuration. Sema
can make it executable: a value carries what was omitted, why, for which
observable, with which bound, under which assumptions, and how to refine.

### N2 — Negligibility certificates

The user’s insistence that every force remains conceptually available can become
a precise feature. Inactive physics is justified by a machine-inspectable bound
rather than forgotten. This is more scientifically useful than spending runtime
on a term far below numerical noise.

### N3 — Resolution graph plus model lifecycle

Apply Sema’s candidate → validated → active → retired lifecycle to physical
resolution. Refinement and coarsening become validated model transitions with
hysteresis, overlap evidence, and rollback.

### N4 — Equation-to-entity causal debugger

Selecting a visible atom, molecule, field region, reaction, or cell reveals the
active equation terms, backend kernel, parameters, boundary influences,
approximation contracts, and evidence that produced its current state. This is a
stronger debugging contract than a trajectory viewer alone.

### N5 — Viewport as an epistemic query

A zoom action asks the system for a more detailed observable. The runtime answers
whether that detail is already resolved, can be reconstructed, needs new
simulation, exceeds budget, or is scientifically unavailable. The UI therefore
exposes knowledge boundaries rather than inventing detail.

### N6 — Neurosymbolic scenario compiler

Agents can translate a high-level biological scenario into typed entities,
models, partitions, and experiments, while Sema contracts and deterministic
validators prevent ungrounded proposals from activating. This is more credible
than allowing an LLM to write unchecked equations or force-field files.

### N7 — Cross-scale evidence propagation

A molecular affinity estimate can become a distribution-valued input to a
signaling model; a cell-level discrepancy can trigger a molecular refinement
request. The coupling keeps provenance and uncertainty instead of converting
results to unexplained constants.

## 6. What is not a defensible novelty claim

Do not claim invention of:

- multiscale modeling or effective theories;
- QM/MM;
- adaptive molecular resolution;
- coarse-grained molecular dynamics;
- adaptive mesh refinement;
- GPU molecular dynamics;
- learned interatomic potentials;
- free-energy or enhanced-sampling methods;
- rule-based biochemical networks;
- agent-based cell simulations;
- structure prediction from sequence;
- 3D molecular visualization.

A publication must compare the integrated Sema approach against existing workflow
scripts or coupling frameworks and show a measurable benefit in correctness,
auditability, adaptation quality, reproducibility, or developer effort—not merely
new syntax.

## 7. Research hypotheses

- **H1 — Explicit approximation:** typed approximation contracts reduce silent
  out-of-domain use relative to ordinary configuration-driven workflows.
- **H2 — Adaptive resolution:** error-driven refinement achieves a target
  observable tolerance at lower cost than uniformly fine simulation.
- **H3 — Audited switching:** overlap validation plus hysteresis reduces energy,
  force, density, or rate discontinuities at resolution transitions.
- **H4 — Causal debugging:** equation-to-entity tracing shortens diagnosis of
  unit, parameter, topology, coupling, and backend errors.
- **H5 — Agent gating:** agents improve scenario-construction time without
  increasing invalid activated models when deterministic validators own
  activation.
- **H6 — Cross-scale epistemics:** preserving parameter and model-form uncertainty
  across scale edges produces better abstention and experiment-selection behavior
  than scalar confidence.
- **H7 — Viewport queries:** user-requested refinement improves interactive
  understanding without changing committed physics when scientific gates reject
  unjustified detail.

## 8. Required comparisons and ablations

A research artifact should compare:

1. uniformly atomistic versus adaptive atomistic/coarse execution at equal
   observable tolerance;
2. scripted coupling versus typed resolution edges;
3. adaptation with and without overlap validation;
4. adaptation with and without hysteresis;
5. explicit approximation budgets versus untyped configuration;
6. ensemble sampling versus a single-trajectory presentation;
7. deterministic scenario construction versus agent-assisted proposals with the
   same validators;
8. Rerun projection versus a viewer that accidentally recomputes derived science;
9. backend direct invocation versus Sema-mediated invocation for force, energy,
   trajectory, and performance parity;
10. exact replay versus statistical replay on CPU and GPU profiles.

## 9. Evidence for the selected baselines

### 9.1 OpenMM parity before adaptation

OpenMM documents direct force comparison against its `Reference` platform and
other programs, platform/precision-dependent force differences, and separate
energy-conservation analysis. This supports two distinct gates: strict
same-platform adapter parity and separately calibrated cross-platform
qualification. It does not support one universal numeric tolerance.

The official Cookbook contains an explicit-water alanine-dipeptide structure
and free-energy workflow examples. The project pins that structure as an input
fixture, but does not treat tutorial output or narrative as validation. The
oracle is a direct OpenMM invocation over the same immutable `System`, state,
platform properties, and deterministic NVE protocol.

### 9.2 Coarse state before coarse solvent

A `phi`/`psi` free-energy representation is a genuine coarse model: it
marginalizes solvent and fast molecular degrees of freedom while preserving a
small equilibrium observable. It provides a tractable first restriction and
prolongation contract without prematurely claiming a stable spatial
atomistic/coarse solvent interface.

This edge is scientifically valid only for its declared equilibrium
distribution. Backmapping must sample a conditional fine-state ensemble, and
transition kinetics remain unclaimed unless independently calibrated.

### 9.3 Learned-model technical profile is not a biological oracle

The approved `mace_mp_0a_small_si_v1` profile uses the MIT-licensed
MACE-MP-0a small checkpoint through manifest-pinned `mace-torch==0.3.16`.
MACE-MP's declared MPtrj materials domain makes a silicon crystal an honest
adapter target, not evidence for peptides, proteins, or aqueous association.
Independent direct ASE/MACE and Sema-mediated measurements, immutable artifact
identity, finite-difference force consistency, translation invariance, and a
geometry perturbation establish bridge and internal-consistency evidence only.

The single checkpoint supplies neither calibrated ensemble uncertainty nor a
qualified molecular OOD decision. The runtime therefore records
`uncertainty_available=false`,
`domain_status=composition_supported_geometry_unqualified`, and
`molecular_validated=false`; a passing technical result cannot promote the
alanine or insulin gates.

### 9.4 Insulin subproblem and formulation boundary

RCSB PDB-101 identifies insulin as a two-chain, disulfide-stabilized protein,
describes human-insulin structures including `1TRZ` and `2HIU`, and explains
that receptor-active insulin is monomeric while storage and formulation involve
hexamers stabilized by zinc, protein contacts, and small ligands such as phenol
or cresol. Engineered fast- and long-acting insulins intentionally alter those
association and aggregation mechanisms.

Therefore monomer/dimer association is a bounded first biological subproblem,
not the formulation endpoint. A later formulation claim must model and validate
the relevant hexamer, zinc coordination, excipients, aggregation, and release
conditions rather than extrapolating from one dimer trajectory.

## 10. Source notes

Authoritative pages and primary papers were read directly on 2026-07-16.
General web search was denied under the active environment policy. One OpenAlex
metadata query was used only to triage candidate titles after that denial; no
metadata record was treated as a scientific oracle, and no condition-matched
molecular reference was accepted. This remains a focused source pass rather
than a systematic literature review.

1. Royal Swedish Academy of Sciences, [2013 Chemistry Nobel Prize press
   release](https://www.nobelprize.org/prizes/chemistry/2013/press-release/) —
   multiscale quantum/classical models and drug–protein example.
2. Potestio et al., [Hamiltonian adaptive resolution simulation for molecular
   liquids](https://arxiv.org/abs/1212.4749), *Physical Review Letters* 110,
   108301 (2013), DOI `10.1103/PhysRevLett.110.108301` — concurrent molecular
   regions at different resolutions under a Hamiltonian framework.
3. [OpenMM 8.5 User’s Manual and Theory
   Guide](https://docs.openmm.org/latest/userguide/) — platforms, force fields,
   custom forces, PME/Ewald, integrators, plugins, and validation.
4. [GROMACS 2026.3 documentation](https://manual.gromacs.org/current/index.html)
   — current biomolecular MD, analysis, and performance surface.
5. [MiMiC documentation](https://mimic-project.org/) — external-program
   multiscale coupling, QM/MM, OpenMM/GROMACS, CP2K/CPMD/Quantum ESPRESSO, and GPU
   interaction terms described for the 2026 release direction.
6. [PLUMED 2.10.1 manual](https://www.plumed.org/doc-v2.10/user-doc/html/index.html)
   — on-the-fly analysis, free-energy methods, and interfaces to many MD engines.
7. [AMReX](https://amrex-codes.github.io/amrex/) — block-structured adaptive mesh
   refinement across CPU/GPU/MPI with particles and fields.
8. [ReaDDy](https://readdy.github.io/) — interacting-particle reaction-diffusion
   in crowded spatial environments.
9. [SBML](https://sbml.org/) — open, software-independent representation of
   computational biological-process models.
10. [BioNetGen](https://bionetgen.org/) — modular graph/rule-based biochemical
    reaction networks with binding and modification.
11. [PhysiCell](https://physicell.org/) — agent-based multicellular simulation with
    diffusing biochemical microenvironments.
12. Abramson et al., [Accurate structure prediction of biomolecular interactions
    with AlphaFold 3](https://www.nature.com/articles/s41586-024-07487-w),
    *Nature* 630, 493–500 (2024), DOI `10.1038/s41586-024-07487-w` — unified
    structure prediction across biomolecule classes, distinct from dynamics.
13. Batatia et al., [MACE: Higher Order Equivariant Message Passing Neural
    Networks for Fast and Accurate Force
    Fields](https://arxiv.org/abs/2206.07697), NeurIPS 2022 — learned many-body
    force-field approximation.
14. CERN, [The Standard Model](https://home.cern/science/physics/standard-model/)
    — particle families, force ranges, gravity’s exclusion from the Standard
    Model, and its negligibility at particle scale.
15. [Rerun overview](https://rerun.io/docs/overview/what-is-rerun) — open-source
    multi-rate, multimodal logging, storage, querying, visualization, and
    recordings.
16. OpenMM, [Testing and Validation of
    OpenMM](https://docs.openmm.org/latest/userguide/library/07_testing_validation.html)
    — Reference-platform force comparison, platform/precision-specific errors,
    direct cross-program comparison, and energy-drift methodology.
17. OpenMM, [Cookbook and Tutorials at pinned revision
    `f8327a8`](https://github.com/openmm/openmm-cookbook/tree/f8327a822369d0e1ffa2a51949c527a249441719)
    — versioned alanine-dipeptide input and example free-energy workflows; used
    as fixture provenance, not as an acceptance oracle.
18. RCSB PDB-101, [Insulin](https://pdb101.rcsb.org/motm/14) — insulin chains,
    disulfide stabilization, human/porcine structures, receptor signaling, and
    the storage hexamer.
19. RCSB PDB-101, [Designer
    Insulins](https://pdb101.rcsb.org/motm/194) — monomer activity,
    zinc/protein-stabilized hexamers, phenolic ligands, and association changes
    used by fast- and long-acting analogues.
20. [Mol*](https://molstar.org/) — high-performance molecular and mesoscale
    WebGL visualization, trajectories, tens-of-millions-of-atoms scenes,
    orbitals/density, cryo-EM, volume/segmentation, declarative MolViewSpec, and
    third-party embedding.
21. [napari](https://napari.org/stable/) — interactive 2D, 3D, and
    higher-dimensional arrays plus points, polygons, segmentations, annotation,
    NumPy, and Zarr interchange.
22. ACEsuit, [MACE v0.3.16](https://github.com/ACEsuit/mace/releases/tag/v0.3.16)
    and its pinned
    [`foundations_models.py`](https://github.com/ACEsuit/mace/blob/v0.3.16/mace/calculators/foundations_models.py) —
    current package/API surface, checkpoint URLs, target domains, and explicit
    ASL warnings.
23. ACEsuit, [MACE foundation models](https://github.com/ACEsuit/mace-foundations)
    and release [`mace_mp_0`](https://github.com/ACEsuit/mace-foundations/releases/tag/mace_mp_0) —
    MACE-MP training domain, model sizes, release identity, and MIT license.
24. ACEsuit, [MACE-OFF](https://github.com/ACEsuit/mace-off) — organic-chemistry
    training provenance and Academic Software License; these weights are not an
    acceptable default for this commercial repository without separate rights.
25. Barducci, Bussi, and Parrinello,
    [Well-Tempered Metadynamics](https://doi.org/10.1103/PhysRevLett.100.020603),
    *Physical Review Letters* 100, 020603 (2008) — the method implemented by the
    bounded OpenMM rare-event technical benchmark.

## 11. Next research pass

Before Phase 4, perform a systematic, source-verified review of alanine
`phi`/`psi` reference ensembles, free-energy estimators, coarse stochastic
dynamics, conditional backmapping, and statistical comparison criteria.

Before Phase 6, select a public, condition-matched solution dataset for
human-insulin association thermodynamics and preregister the PMF corrections
and uncertainty model. Crystal structures alone cannot satisfy that gate.

Only after the dimer subproblem passes should the review expand to zinc
coordination, phenol/cresol binding, hexamer equilibria, analogues, aggregates,
and release. Spatial adaptive solvent, adaptive QM/MM, and cellular coupling
remain separate research passes.

Before Phase 10, run a source-verified renderer spike using the same recorded
observation stream: Rerun for causal debugging and recording, Mol* for
molecular/mesoscale and volume/segmentation views, and napari for
microscopy/reconstruction arrays. Select rather than assume the smallest stack
that satisfies semantic picking, live updates, visual LOD, recording, licensing,
Apple Silicon performance, and non-authoritative renderer constraints.
