---
title: "biological-computer"
description: "The biological-computer worked example."
sidebar:
  order: 15
---

> The biological-computer worked example.

Run it from `sema/`:

```bash
sema check examples/biological-computer
SEMA_STRICT=1 sema run examples/biological-computer
sema assure examples/biological-computer --grade silver
```

## Source

### `src/main.sema`

```sema
"""Executable OpenMM vertical with a synchronized non-authoritative Rerun projection."""

from biological_computer.openmm import openmm_adapter, openmm_backend
from biological_computer.coarse import coarse_backend
from biological_computer.ensemble import ensemble_backend
from biological_computer.rare_event import rare_event_backend
from biological_computer.mace import mace_backend
from biological_computer.rerun import rerun_projection
from biological_computer.viewer import viewer_backend

assure silver



def main() -> None !{ffi.call}:
    probe = openmm_adapter.backend_probe()
    if probe.available:
        result = openmm_backend.run_openmm_cpu()
        coarse_result = coarse_backend.analyze_coarse_state(
            "coarse.toml",
            result.frames_path,
            "runs/cpu/" + result.benchmark_id + "-coarse.json",
            result.frames_sha256,
        )
        ensure coarse_result.source_frames_sha256 == result.frames_sha256
        ensure coarse_result.source_model_sha256 == result.system_sha256
        ensure coarse_result.source_parameter_sha256 == result.config_sha256
        ensemble_result = ensemble_backend.run_ensemble(
            "ensemble.toml",
            "coarse.toml",
            "runs/ensemble/" + result.benchmark_id + "-ensemble.json",
        )
        ensure ensemble_result.benchmark_config_sha256 == result.config_sha256
        ensure ensemble_result.coarse_config_sha256 == coarse_result.config_sha256
        ensure ensemble_result.source_model_sha256 == result.system_sha256
        rare_event_result = rare_event_backend.run_metadynamics(
            "rare_event.toml",
            "runs/rare-event/symmetric-double-well.json",
        )
        mace_result = mace_backend.run_profile(
            "mace.toml",
            "runs/mace/direct.json",
            "runs/mace/mace_mp_0a_small_si_v1.json",
        )
        ensure mace_result.direct_parity_pass
        ensure mace_result.technical_pass
        ensure mace_result.uncertainty_available == false
        ensure mace_result.molecular_validated == false
        recording = rerun_projection.record_run(
            result.frames_path,
            coarse_result.result_path,
            ensemble_result.result_path,
            rare_event_result.result_path,
            mace_result.result_path,
            ".sema/cache/inputs/" + result.input_sha256 + ".pdb",
            "runs/cpu/" + result.benchmark_id + ".rrd",
            result.result_sha256,
        )
        ensure recording.source_frames_sha256 == result.frames_sha256
        ensure recording.source_result_sha256 == result.result_sha256
        ensure recording.coarse_result_sha256 == coarse_result.result_sha256
        ensure recording.ensemble_result_sha256 == ensemble_result.result_sha256
        ensure recording.ensemble_sampling_converged == ensemble_result.converged
        ensure recording.rare_event_result_sha256 == rare_event_result.result_sha256
        ensure recording.rare_event_technical_converged == rare_event_result.converged
        ensure recording.mace_result_sha256 == mace_result.result_sha256
        ensure recording.mace_technical_pass == mace_result.technical_pass
        ensure recording.mace_uncertainty_available == mace_result.uncertainty_available
        ensure recording.mace_molecular_validated == mace_result.molecular_validated
        ensure recording.model_sha256 == result.system_sha256
        ensure recording.parameter_sha256 == result.config_sha256
        viewer_scene = viewer_backend.prepare()
        ensure viewer_scene.source_result_sha256 == result.result_sha256
        ensure viewer_scene.source_frames_sha256 == result.frames_sha256
        print("backend=" + probe.engine + " version=" + probe.version)
        print("benchmark=" + result.benchmark_id + " platform=" + result.platform)
        print("frames=" + str(result.frames) + " result_sha256=" + result.result_sha256)
        print("recording=" + recording.path + " sha256=" + recording.sha256)
        print("viewer_scene=" + viewer_scene.path + " sha256=" + viewer_scene.file_sha256)
        print("equation_terms=" + str(recording.equation_terms))
        print(
            "coarse_samples=" + str(coarse_result.samples)
            + " transitions=" + str(coarse_result.transitions)
            + " effective_samples=" + str(coarse_result.effective_samples)
            + " converged=" + str(coarse_result.sampling_converged)
        )
        print(
            "ensemble_replicas=" + str(ensemble_result.replicas)
            + " transitions=" + str(ensemble_result.transitions)
            + " effective_samples=" + str(ensemble_result.effective_samples)
            + " rhat=" + str(ensemble_result.rhat_max)
            + " converged=" + str(ensemble_result.converged)
        )
        print(
            "rare_event=" + rare_event_result.benchmark_id
            + " replicas=" + str(rare_event_result.replicas)
            + " min_transitions=" + str(rare_event_result.min_transitions)
            + " left_population=" + str(rare_event_result.left_population_mean)
            + " delta_f_kj_mol="
            + str(rare_event_result.free_energy_difference_mean_kj_mol)
            + " converged=" + str(rare_event_result.converged)
        )
        print(
            "mace_profile=" + mace_result.profile_id
            + " checkpoint_sha256=" + mace_result.checkpoint_sha256
            + " direct_parity=" + str(mace_result.direct_parity_pass)
            + " technical_pass=" + str(mace_result.technical_pass)
            + " molecular_validated=" + str(mace_result.molecular_validated)
        )
    else:
        print("phase=2 state=blocked reason=" + probe.detail)
```

### `src/assurance.sema`

```sema
"""Behavioral assurance gates for the multiscale biological-computer contracts."""

from biological_computer.discovery import CandidateClaim, CandidateEvidence, CandidateHypothesis, CandidateKind, CandidateStatus, DiscoveryBatch, SearchBoundary, admit_candidate, may_report_claim, validate_discovery_batch
from biological_computer.domain import Atom, Bond, EvidenceKind, EvidenceRecord, InteractionTerm, MolecularTopology, PeriodicBox, PhaseEvidence, PhaseState, Vector3, interaction_ownership_valid, phase_validated, topology_valid
from biological_computer.models import ApplicabilityDecision, EquationTermDescriptor, HybridPrediction, LearnedModelManifest, LearnedRole, PredictionStatus, PredictionUncertainty, TermImplementation, assess_hybrid_prediction, prediction_admissible
from biological_computer.profiles import AcceleratorKind, KernelDemand, NativeAccelerationProfile, NativeKernelKind, ParameterizationEdge, PlatformBenchmark, QmMmPartition, benchmark_comparable, parameterization_valid, qmmm_partition_valid, select_native_acceleration
from biological_computer.resolution import ApproximationContract, EdgeKind, ResolutionEdge, TransitionState, commit_transition, prepare_transition, validate_transition
from biological_computer.statistics import BasinPopulations, PmfCorrections, basin_populations, compare_populations, corrected_pmf, diagnose_ensemble
from biological_computer.visualization import EquationStateSample, EquationTermSample, EquationUpdateKind, FidelityClass, GeometryOrigin, SemanticScaleSource, SemanticZoomDecision, ViewportQuery, VisualObservationEnvelope, VisualPrimitiveBinding, VisualRepresentation, VisualScale, decide_semantic_zoom, validate_visual_observation

assure silver


def digest() -> str !{}:
    return "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"


def evidence(id: str, accepted: bool) -> EvidenceRecord !{}:
    return EvidenceRecord(
        id=id,
        kind=EvidenceKind.computational,
        source="bounded assurance fixture",
        summary="condition-matched deterministic evidence",
        artifact_sha256=digest(),
        observed_at_s=1.0,
        accepted=accepted,
    )


def alanine_topology() -> MolecularTopology !{}:
    atoms = [
        Atom(id="atom:N", index=0, element="N", residue="ALA", mass_da=14.0, charge_e=-0.3, position_nm=Vector3(x=0.0, y=0.0, z=0.0)),
        Atom(id="atom:CA", index=1, element="C", residue="ALA", mass_da=12.0, charge_e=0.1, position_nm=Vector3(x=0.1, y=0.0, z=0.0)),
        Atom(id="atom:C", index=2, element="C", residue="ALA", mass_da=12.0, charge_e=0.2, position_nm=Vector3(x=0.2, y=0.0, z=0.0)),
    ]
    bonds = [Bond(left_index=0, right_index=1, order=1), Bond(left_index=1, right_index=2, order=1)]
    return MolecularTopology(
        id="ala-fragment",
        atoms=atoms,
        bonds=bonds,
        box=PeriodicBox(x_nm=1.0, y_nm=1.0, z_nm=1.0),
        source_sha256=digest(),
    )


def approximation(valid: bool, maximum_error: f64) -> ApproximationContract !{}:
    return ApproximationContract(
        id="ala2-aa-to-phi-psi-v1",
        source_model_id="ala2-aa-v1",
        target_model_id="ala2-phi-psi-v1",
        transform="periodic phi/psi restriction",
        preserved_observables=["phi", "psi", "basin_population"],
        marginalized_degrees=["solvent", "bond_vibration"],
        calibration_domain="aqueous alanine dipeptide at 300 K",
        maximum_error=maximum_error,
        refine_threshold=0.1,
        evidence_ids=["held-out-aa-ensemble"],
        valid=valid,
    )


def coarse_edge(contract: ApproximationContract) -> ResolutionEdge !{}:
    return ResolutionEdge(
        id="edge:ala2-aa-to-phi-psi-v1",
        kind=EdgeKind.coarsen,
        source_node_id="ala2-aa-v1",
        target_node_id="ala2-phi-psi-v1",
        approximation=contract,
        restriction="extract periodic phi and psi",
        prolongation="sample conditional atomistic microstate ensemble",
        checkpoint_only=true,
    )


def learned_manifest(output_unit: str) -> LearnedModelManifest !{}:
    return LearnedModelManifest(
        id="ala2-hybrid-residual-v1",
        family="periodic residual potential",
        version="1.0.0",
        role=LearnedRole.energy,
        architecture_sha256=digest(),
        weights_sha256=digest(),
        training_data_sha256=digest(),
        validation_data_sha256=digest(),
        license_id="MIT",
        preprocessing="wrapped phi/psi radians",
        input_units=["rad", "rad"],
        output_unit=output_unit,
        chemical_domain="aqueous alanine dipeptide",
        thermodynamic_domain="300 K NVT",
        symmetry_contract="2pi periodic in both coordinates",
        calibration_method="held-out conformal interval",
        uncertainty_method="deep ensemble",
        ood_method="training-support distance",
        backend_profile_id="cpu-f64-v1",
        evidence_ids=["held-out-model-report"],
        validated=true,
    )


def hybrid_term() -> EquationTermDescriptor !{}:
    return EquationTermDescriptor(
        id="term:ala2-free-energy",
        owner_model_id="ala2-phi-psi-v1",
        implementation=TermImplementation.hybrid,
        role=LearnedRole.energy,
        input_units=["rad", "rad"],
        output_unit="kJ/mol",
        symbolic_expression="fourier(phi, psi)",
        learned_model_id="ala2-hybrid-residual-v1",
        combination_rule="symbolic_plus_gated_residual",
        authoritative_outputs=["free_energy"],
    )


def calibrated_uncertainty() -> PredictionUncertainty !{}:
    return PredictionUncertainty(
        aleatoric=0.02,
        epistemic=0.03,
        lower=-0.1,
        upper=0.1,
        coverage=0.95,
        calibrated=true,
    )


def assess(
    manifest: LearnedModelManifest,
    applicability: ApplicabilityDecision,
    gate: f64,
    uncertainty: PredictionUncertainty,
) -> HybridPrediction !{}:
    return assess_hybrid_prediction(
        hybrid_term(),
        manifest,
        2.0,
        -0.25,
        gate,
        uncertainty,
        applicability,
        0.01,
        0.02,
        0.2,
        0.1,
        ["prediction-observation-1"],
    )


def search_boundary() -> SearchBoundary !{}:
    return SearchBoundary(
        id="search:interaction-v1",
        description="bounded interaction proposals for alanine fixtures",
        allowed_kinds=[CandidateKind.interaction],
        max_candidates=4,
        max_rounds=2,
        max_compute_units=100,
        prior_art_sources=["Crossref", "PDB"],
        safety_policy_id="research-only-v1",
    )


def interaction_candidate(compute_units: int) -> CandidateHypothesis !{}:
    return CandidateHypothesis(
        id="candidate:interaction-1",
        parent_ids=[],
        kind=CandidateKind.interaction,
        representation_digest=digest(),
        rationale="rank a bounded model-proposed interaction",
        provenance_ids=["model-run-1"],
        prior_art_scope_id="search:interaction-v1",
        model_id="ala2-hybrid-residual-v1",
        model_version=1,
        equation_graph_id="ala2-phi-psi-v1",
        equation_version=1,
        uncertainty=0.05,
        requested_compute_units=compute_units,
        status=CandidateStatus.proposed,
        rejection_reasons=[],
    )


test "canonical topology and interaction ownership reject inconsistent state":
    topology = alanine_topology()
    ensure topology_valid(topology)
    invalid_topology = MolecularTopology(
        id=topology.id,
        atoms=topology.atoms,
        bonds=[Bond(left_index=0, right_index=4, order=1)],
        box=topology.box,
        source_sha256=topology.source_sha256,
    )
    ensure not topology_valid(invalid_topology)
    term = InteractionTerm(id="bond:0-1", family="bond", owner_model_id="ff-v1", active=true, target_observable="energy", evidence_ids=["ff-source"])
    duplicate = InteractionTerm(id="bond:0-1", family="bond", owner_model_id="other-v1", active=true, target_observable="energy", evidence_ids=["other-source"])
    ensure not interaction_ownership_valid([term, duplicate])


test "phase validation needs positive and negative evidence":
    complete = PhaseEvidence(phase=1, state=PhaseState.validated, profile_id="domain-v1", positive_evidence=["valid-topology"], negative_evidence=["invalid-topology-rejected"], blockers=[])
    incomplete = PhaseEvidence(phase=1, state=PhaseState.validated, profile_id="domain-v1", positive_evidence=["valid-topology"], negative_evidence=[], blockers=[])
    ensure phase_validated(complete)
    ensure not phase_validated(incomplete)


test "resolution transition is prepare validate commit and preserves active state on failure":
    prepared = prepare_transition(0, coarse_edge(approximation(true, 0.05)), 7, 1.0)
    ensure prepared.state == TransitionState.prepared
    ensure prepared.from_state_version == 7
    ensure prepared.to_state_version == 8
    rejected = validate_transition(prepared, [evidence("rejected", false)], 0.2, 0.1)
    ensure rejected.state == TransitionState.blocked
    ensure rejected.to_state_version == rejected.from_state_version
    validated = validate_transition(prepared, [evidence("accepted", true)], 0.05, 0.1)
    committed = commit_transition(validated)
    ensure committed.state == TransitionState.committed
    ensure committed.to_state_version == 8
    blocked = prepare_transition(1, coarse_edge(approximation(false, 0.05)), 8, 2.0)
    ensure blocked.state == TransitionState.blocked
    ensure commit_transition(blocked).to_state_version == 8


test "hybrid prediction is admitted only inside manifest units calibration and domain":
    accepted = assess(learned_manifest("kJ/mol"), ApplicabilityDecision.applicable, 0.5, calibrated_uncertainty())
    ensure prediction_admissible(accepted)
    ensure accepted.combined_value == 1.875
    wrong_units = assess(learned_manifest("eV"), ApplicabilityDecision.applicable, 0.5, calibrated_uncertainty())
    ensure wrong_units.status == PredictionStatus.blocked
    ensure not prediction_admissible(wrong_units)
    ood = assess(learned_manifest("kJ/mol"), ApplicabilityDecision.out_of_domain, 0.5, calibrated_uncertainty())
    ensure ood.status == PredictionStatus.blocked
    invalid_gate = assess(learned_manifest("kJ/mol"), ApplicabilityDecision.applicable, 1.5, calibrated_uncertainty())
    ensure invalid_gate.status == PredictionStatus.blocked
    ensure not prediction_admissible(invalid_gate)


test "uncalibrated learned uncertainty fails closed":
    uncalibrated = PredictionUncertainty(
        aleatoric=0.01,
        epistemic=0.01,
        lower=-0.1,
        upper=0.1,
        coverage=0.95,
        calibrated=false,
    )
    prediction = assess(learned_manifest("kJ/mol"), ApplicabilityDecision.applicable, 0.5, uncalibrated)
    ensure prediction.status == PredictionStatus.blocked


test "ensemble and coarse observables remain statistical":
    fine = basin_populations([-1.0, -2.0, -1.5, -2.8], [-0.5, 2.0, 1.5, -2.8])
    coarse = BasinPopulations(alpha=0.25, beta=0.5, other=0.25, samples=400)
    comparison = compare_populations(fine, coarse, 0.26)
    ensure comparison.passed
    diagnostics = diagnose_ensemble([1.0, 1.2, 0.8, 1.1, 0.9, 1.0], 3, 3.0)
    ensure diagnostics.replicas == 3
    pmf = corrected_pmf(-7.0, PmfCorrections(restraint_kj_mol=0.5, jacobian_kj_mol=0.2, finite_box_kj_mol=0.1, standard_state_kj_mol=1.0), 0.05, 200.0, 4, true)
    ensure pmf.corrected_delta_g_kj_mol == -5.2
    ensure pmf.validated


test "bounded discovery rejects excess compute and keeps predictions provisional":
    boundary = search_boundary()
    candidate = interaction_candidate(40)
    batch = DiscoveryBatch(boundary_id=boundary.id, round_index=1, candidate_ids=[candidate.id], requested_compute_units=40)
    ensure validate_discovery_batch(batch, [candidate], boundary)
    admitted = admit_candidate(candidate, boundary, true, true, true, true, true)
    ensure admitted.status == CandidateStatus.admitted
    excessive = admit_candidate(interaction_candidate(101), boundary, true, true, true, true, true)
    ensure excessive.status == CandidateStatus.rejected
    proposed_evidence = CandidateEvidence(candidate_id=candidate.id, observation_ids=[], oracle_evidence_ids=[], prior_art_evidence_ids=[], objective_names=["affinity"], objective_values=[0.5], uncertainty=0.1, information_gain=0.2, claim=CandidateClaim.predicted_interaction, status=CandidateStatus.ranked)
    ensure not may_report_claim(proposed_evidence)
    ranked_evidence = CandidateEvidence(candidate_id=candidate.id, observation_ids=["prediction-observation-1"], oracle_evidence_ids=[], prior_art_evidence_ids=[], objective_names=["affinity"], objective_values=[0.5], uncertainty=0.1, information_gain=0.2, claim=CandidateClaim.predicted_interaction, status=CandidateStatus.ranked)
    ensure may_report_claim(ranked_evidence)


test "canonical visual geometry is synchronized with its equation state":
    term = EquationTermSample(term_id="bond-energy", symbol="E_bond", value=1.2, unit_symbol="kJ/mol", owner_model_id="ff-v1")
    equation = EquationStateSample(entity_id="atom:CA", model_id="ff-v1", model_version=1, equation_id="bonded-v1", equation_version=1, parameter_version=1, update_kind=EquationUpdateKind.state_step, terms=[term], residuals=[], active_constraints=["bond-length"], transition_id="step:1", cause="backend state step")
    binding = VisualPrimitiveBinding(primitive_id="sphere:CA", entity_id="atom:CA", observation_id="observation:1", source_state_version=1, scale=VisualScale.atomic, fidelity=FidelityClass.canonical, origin=GeometryOrigin.simulated, source_algorithm="OpenMM position", source_parameters=[])
    frame = VisualObservationEnvelope(schema="sema.biological-visual-observation/v1", scenario_id="ala2", run_id="run:1", observation_id="observation:1", physical_time_s=0.001, scheduler_tick=1, state_version=1, resolution_version=1, model_version=1, equation_version=1, parameter_version=1, source_frame_age_ms=10.0, bindings=[binding], equation_states=[equation], dropped_frames=0, interpolation_ratio=0.0)
    ensure validate_visual_observation(frame)
    stale = VisualPrimitiveBinding(primitive_id="sphere:CA", entity_id="atom:CA", observation_id="observation:1", source_state_version=2, scale=VisualScale.atomic, fidelity=FidelityClass.canonical, origin=GeometryOrigin.simulated, source_algorithm="stale position", source_parameters=[])
    stale_frame = VisualObservationEnvelope(schema=frame.schema, scenario_id=frame.scenario_id, run_id=frame.run_id, observation_id=frame.observation_id, physical_time_s=frame.physical_time_s, scheduler_tick=frame.scheduler_tick, state_version=frame.state_version, resolution_version=frame.resolution_version, model_version=frame.model_version, equation_version=frame.equation_version, parameter_version=frame.parameter_version, source_frame_age_ms=frame.source_frame_age_ms, bindings=[stale], equation_states=[equation], dropped_frames=0, interpolation_ratio=0.0)
    ensure not validate_visual_observation(stale_frame)


test "semantic zoom renders only evidence-bound scale sources":
    query = ViewportQuery(query_id="viewport:1", requested_scale=VisualScale.atomic, field_of_view_m=0.0000000005, observation_id="observation:1", state_version=1, resolution_version=1)
    atomic = SemanticScaleSource(source_id="ala2-atoms", scale=VisualScale.atomic, minimum_length_m=0.0000000001, maximum_length_m=0.000000001, available=true, fidelity=FidelityClass.canonical, origin=GeometryOrigin.simulated, observation_id="observation:1", representation_ids=[VisualRepresentation.particles, VisualRepresentation.topology_bonds], source_algorithm="OpenMM recorded positions and topology",)
    decision = decide_semantic_zoom(query, [atomic])
    ensure decision.renderable
    ensure decision.fidelity == FidelityClass.canonical
    ensure decision.source_observation_id == query.observation_id
    unavailable = SemanticScaleSource(source_id="cell-volume", scale=VisualScale.cellular, minimum_length_m=0.000001, maximum_length_m=0.0001, available=false, fidelity=FidelityClass.unknown, origin=GeometryOrigin.unknown, observation_id="", representation_ids=[], source_algorithm="registered scalar or segmented volume required")
    cellular_query = ViewportQuery(query_id="viewport:2", requested_scale=VisualScale.cellular, field_of_view_m=0.00005, observation_id="observation:1", state_version=1, resolution_version=1)
    blocked = decide_semantic_zoom(cellular_query, [atomic, unavailable])
    ensure not blocked.renderable
    ensure blocked.fidelity == FidelityClass.unknown
    outside_atomic_range = ViewportQuery(query_id="viewport:3", requested_scale=VisualScale.atomic, field_of_view_m=0.00000001, observation_id="observation:1", state_version=1, resolution_version=1)
    range_blocked = decide_semantic_zoom(outside_atomic_range, [atomic])
    ensure not range_blocked.renderable


test "native acceleration selects measured evidence rather than backend labels":
    demand = KernelDemand(operation="surface-projection", precision="f32", tolerance_profile="visual-proxy-v1", minimum_throughput_per_s=30.0, maximum_p95_ms=8.0, maximum_observable_error=0.1, maximum_resident_memory_bytes=100000000)
    cpu = NativeAccelerationProfile(profile_id="fixture-cpu", kernel_id="surface-v1", native_kind=NativeKernelKind.sema_aot, accelerator=AcceleratorKind.cpu, device_name="fixture CPU", precision="f32", tolerance_profile="visual-proxy-v1", available=true, qualified=true, zero_copy=true, unified_memory=true, supported_operations=["surface-projection"], measured_throughput_per_s=60.0, measured_p95_ms=2.5, observable_error=0.01, resident_memory_bytes=1000000, host_device_transfer_bytes=0, artifact_sha256=digest(), model_sha256=digest(), oracle_evidence_ids=["fixture-oracle"], benchmark_evidence_ids=["fixture-benchmark"])
    cuda = NativeAccelerationProfile(profile_id="fixture-cuda", kernel_id="surface-v1", native_kind=NativeKernelKind.cpp_abi, accelerator=AcceleratorKind.cuda, device_name="fixture CUDA", precision="f32", tolerance_profile="visual-proxy-v1", available=true, qualified=true, zero_copy=false, unified_memory=false, supported_operations=["surface-projection"], measured_throughput_per_s=90.0, measured_p95_ms=1.5, observable_error=0.01, resident_memory_bytes=2000000, host_device_transfer_bytes=4000000, artifact_sha256=digest(), model_sha256=digest(), oracle_evidence_ids=["fixture-oracle"], benchmark_evidence_ids=["fixture-benchmark"])
    mlx = NativeAccelerationProfile(profile_id="fixture-mlx", kernel_id="surface-v1", native_kind=NativeKernelKind.cpp_abi, accelerator=AcceleratorKind.mlx, device_name="fixture unified GPU", precision="f32", tolerance_profile="visual-proxy-v1", available=true, qualified=true, zero_copy=true, unified_memory=true, supported_operations=["surface-projection"], measured_throughput_per_s=80.0, measured_p95_ms=0.9, observable_error=0.01, resident_memory_bytes=1500000, host_device_transfer_bytes=0, artifact_sha256=digest(), model_sha256=digest(), oracle_evidence_ids=["fixture-oracle"], benchmark_evidence_ids=["fixture-benchmark"])
    declared_only = NativeAccelerationProfile(profile_id="fixture-unqualified", kernel_id="surface-v1", native_kind=NativeKernelKind.cpp_abi, accelerator=AcceleratorKind.cuda, device_name="fixture unavailable evidence", precision="f32", tolerance_profile="visual-proxy-v1", available=true, qualified=false, zero_copy=true, unified_memory=false, supported_operations=["surface-projection"], measured_throughput_per_s=1000.0, measured_p95_ms=0.1, observable_error=0.0, resident_memory_bytes=1000, host_device_transfer_bytes=0, artifact_sha256=digest(), model_sha256=digest(), oracle_evidence_ids=[], benchmark_evidence_ids=[])
    selected = select_native_acceleration(demand, [cpu, cuda, mlx, declared_only])
    ensure selected.selected
    ensure selected.profile_id == "fixture-mlx"
    ensure selected.zero_copy


test "advanced phase profiles fail closed without complete evidence":
    partition = QmMmPartition(id="qmmm:1", qm_atom_indices=[0], mm_atom_indices=[1, 2], boundary_atom_indices=[1], total_charge_e=0, spin_multiplicity=1, embedding="electrostatic", backend_profile_id="qmmm-backend-v1")
    ensure qmmm_partition_valid(partition, 3)
    invalid_partition = QmMmPartition(id="qmmm:bad", qm_atom_indices=[0, 1], mm_atom_indices=[1, 2], boundary_atom_indices=[1], total_charge_e=0, spin_multiplicity=1, embedding="electrostatic", backend_profile_id="qmmm-backend-v1")
    ensure not qmmm_partition_valid(invalid_partition, 3)
    parameters = ParameterizationEdge(id="edge:qmmm-to-mm", source_model_id="qmmm-v1", target_model_id="ff-v2", parameter_names=["charge"], values=[-0.2], uncertainties=[0.01], units=["e"], evidence_ids=["fit-report"])
    ensure parameterization_valid(parameters)
    reference = PlatformBenchmark(profile_id="cpu-ref", hardware="Apple Silicon", operating_system="Darwin", backend="OpenMM", precision="mixed", model_digest=digest(), tolerance_profile="ala2-v1", simulated_ns_per_day=1.0, p50_step_ms=1.0, p95_step_ms=2.0, resident_memory_bytes=1000, transfer_bytes=0, observable_error=0.01, evidence_ids=["benchmark-ref"])
    candidate = PlatformBenchmark(profile_id="cpu-candidate", hardware="Apple Silicon", operating_system="Darwin", backend="OpenMM", precision="mixed", model_digest=digest(), tolerance_profile="ala2-v1", simulated_ns_per_day=1.1, p50_step_ms=0.9, p95_step_ms=1.8, resident_memory_bytes=1000, transfer_bytes=0, observable_error=0.01, evidence_ids=["benchmark-candidate"])
    ensure benchmark_comparable(reference, candidate)
```

### `src/coarse.sema`

```sema
"""Periodic phi/psi coarse-state mapping with explicit sampling diagnostics."""

assure silver


struct CoarseStateResult:
    schema: str
    analysis_id: str
    config_sha256: str
    source_frames_sha256: str
    source_model_sha256: str
    source_parameter_sha256: str
    result_sha256: str
    result_path: str
    samples: int
    basin_ids: list[str]
    counts: list[int]
    transition_counts: list[int]
    transitions: int
    observed_basins: int
    lag_frames: int
    pseudocount: f64
    free_energy_kj_mol: list[f64]
    effective_samples: f64
    mapping_validated: bool
    sampling_converged: bool
    evidence_class: str
    invariant schema == "sema.coarse-state-result/v1"
    invariant len(analysis_id) > 0
    invariant len(config_sha256) == 64
    invariant len(source_frames_sha256) == 64
    invariant len(source_model_sha256) == 64
    invariant len(source_parameter_sha256) == 64
    invariant len(result_sha256) == 64
    invariant len(result_path) > 0
    invariant samples > 1 and samples <= 101
    invariant len(basin_ids) >= 2 and len(basin_ids) <= 16
    invariant len(counts) == len(basin_ids)
    invariant len(transition_counts) == len(basin_ids) * len(basin_ids)
    invariant transitions >= 0 and transitions < samples
    invariant observed_basins > 0 and observed_basins <= len(basin_ids)
    invariant lag_frames > 0 and lag_frames < samples
    invariant pseudocount > 0.0
    invariant len(free_energy_kj_mol) == len(basin_ids)
    invariant effective_samples >= 0.0 and effective_samples <= f64(samples)
    invariant mapping_validated
    invariant evidence_class == "exploratory"


bridge python.inline coarse_backend from "foreign/python/coarse_backend.py":
    deps "python>=3.12,<3.13"
    expose:
        def analyze_coarse_state(
            config_path: str,
            frames_path: str,
            output_path: str,
            expected_frames_sha256: str,
        ) -> CoarseStateResult !{ffi.call}:
            sem "Map canonical atomistic phi/psi frames onto preregistered periodic coarse basins"
```

### `src/discovery.sema`

```sema
"""Bounded computational-discovery lineage, gates, and honest result classes."""

assure silver


enum CandidateKind:
    molecule | bond | interaction | circuit | equation_change | experiment


enum CandidateStatus:
    proposed | rejected | admitted | simulated | ranked | blocked


enum CandidateClaim:
    unseen_in_bounded_search | predicted_interaction | simulated_association | experimentally_supported | clinical


struct SearchBoundary:
    id: str
    description: str
    allowed_kinds: list[CandidateKind]
    max_candidates: int
    max_rounds: int
    max_compute_units: int
    prior_art_sources: list[str]
    safety_policy_id: str
    invariant len(id) > 0
    invariant len(description) > 0
    invariant max_candidates > 0
    invariant max_rounds > 0
    invariant max_compute_units > 0
    invariant len(prior_art_sources) > 0
    invariant len(safety_policy_id) > 0


struct DiscoveryBatch:
    boundary_id: str
    round_index: int
    candidate_ids: list[str]
    requested_compute_units: int
    invariant len(boundary_id) > 0
    invariant round_index > 0
    invariant len(candidate_ids) > 0
    invariant requested_compute_units > 0


struct CandidateHypothesis:
    id: str
    parent_ids: list[str]
    kind: CandidateKind
    representation_digest: str
    rationale: str
    provenance_ids: list[str]
    prior_art_scope_id: str
    model_id: str
    model_version: int
    equation_graph_id: str
    equation_version: int
    uncertainty: f64
    requested_compute_units: int
    status: CandidateStatus
    rejection_reasons: list[str]
    invariant len(id) > 0
    invariant len(representation_digest) == 64
    invariant len(rationale) > 0
    invariant len(provenance_ids) > 0
    invariant len(prior_art_scope_id) > 0
    invariant len(model_id) > 0
    invariant model_version > 0
    invariant len(equation_graph_id) > 0
    invariant equation_version > 0
    invariant uncertainty >= 0.0
    invariant requested_compute_units > 0


struct CandidateEvidence:
    candidate_id: str
    observation_ids: list[str]
    oracle_evidence_ids: list[str]
    prior_art_evidence_ids: list[str]
    objective_names: list[str]
    objective_values: list[f64]
    uncertainty: f64
    information_gain: f64
    claim: CandidateClaim
    status: CandidateStatus
    invariant len(candidate_id) > 0
    invariant len(objective_names) == len(objective_values)
    invariant uncertainty >= 0.0
    invariant information_gain >= 0.0


def within_boundary(candidate: CandidateHypothesis, boundary: SearchBoundary) -> bool !{}:
    if candidate.requested_compute_units > boundary.max_compute_units:
        return false
    if candidate.prior_art_scope_id != boundary.id:
        return false
    return candidate.kind in boundary.allowed_kinds


def validate_discovery_batch(
    batch: DiscoveryBatch,
    candidates: list[CandidateHypothesis],
    boundary: SearchBoundary,
) -> bool !{}:
    if batch.boundary_id != boundary.id:
        return false
    if batch.round_index > boundary.max_rounds:
        return false
    if len(candidates) == 0 or len(candidates) > boundary.max_candidates:
        return false
    if len(batch.candidate_ids) != len(candidates):
        return false
    mut compute_units = 0
    mut seen_ids: list[str] = []
    for candidate in candidates:
        if not within_boundary(candidate, boundary):
            return false
        if candidate.id not in batch.candidate_ids or candidate.id in seen_ids:
            return false
        seen_ids.append(candidate.id)
        compute_units = compute_units + candidate.requested_compute_units
        if compute_units > boundary.max_compute_units:
            return false
    return compute_units == batch.requested_compute_units


def reject_candidate(candidate: CandidateHypothesis, reason: str) -> CandidateHypothesis !{}:
    require len(reason) > 0
    mut reasons = candidate.rejection_reasons
    reasons.append(reason)
    return CandidateHypothesis(
        id=candidate.id,
        parent_ids=candidate.parent_ids,
        kind=candidate.kind,
        representation_digest=candidate.representation_digest,
        rationale=candidate.rationale,
        provenance_ids=candidate.provenance_ids,
        prior_art_scope_id=candidate.prior_art_scope_id,
        model_id=candidate.model_id,
        model_version=candidate.model_version,
        equation_graph_id=candidate.equation_graph_id,
        equation_version=candidate.equation_version,
        uncertainty=candidate.uncertainty,
        requested_compute_units=candidate.requested_compute_units,
        status=CandidateStatus.rejected,
        rejection_reasons=reasons,
    )


def admit_candidate(
    candidate: CandidateHypothesis,
    boundary: SearchBoundary,
    chemistry_valid: bool,
    topology_valid: bool,
    applicability_valid: bool,
    evidence_valid: bool,
    safety_valid: bool,
) -> CandidateHypothesis !{}:
    if not within_boundary(candidate, boundary):
        return reject_candidate(candidate, "outside declared search or resource boundary")
    if not chemistry_valid:
        return reject_candidate(candidate, "chemistry validation failed")
    if not topology_valid:
        return reject_candidate(candidate, "topology validation failed")
    if not applicability_valid:
        return reject_candidate(candidate, "model applicability validation failed")
    if not evidence_valid:
        return reject_candidate(candidate, "evidence preflight failed")
    if not safety_valid:
        return reject_candidate(candidate, "safety policy denied candidate")
    return CandidateHypothesis(
        id=candidate.id,
        parent_ids=candidate.parent_ids,
        kind=candidate.kind,
        representation_digest=candidate.representation_digest,
        rationale=candidate.rationale,
        provenance_ids=candidate.provenance_ids,
        prior_art_scope_id=candidate.prior_art_scope_id,
        model_id=candidate.model_id,
        model_version=candidate.model_version,
        equation_graph_id=candidate.equation_graph_id,
        equation_version=candidate.equation_version,
        uncertainty=candidate.uncertainty,
        requested_compute_units=candidate.requested_compute_units,
        status=CandidateStatus.admitted,
        rejection_reasons=[],
    )


def may_report_claim(evidence: CandidateEvidence) -> bool !{}:
    if evidence.claim == CandidateClaim.clinical:
        return false
    if evidence.claim == CandidateClaim.unseen_in_bounded_search:
        return len(evidence.prior_art_evidence_ids) > 0 and evidence.status == CandidateStatus.ranked
    if evidence.claim == CandidateClaim.experimentally_supported:
        return len(evidence.oracle_evidence_ids) > 0
    if evidence.claim == CandidateClaim.simulated_association:
        return len(evidence.observation_ids) > 0 and len(evidence.oracle_evidence_ids) > 0
    if evidence.claim == CandidateClaim.predicted_interaction:
        return len(evidence.observation_ids) > 0 and evidence.status == CandidateStatus.ranked
    return evidence.status == CandidateStatus.ranked
```

### `src/domain.sema`

```sema
"""Typed physical identities, topology, backend profiles, observations, and phase evidence."""

assure silver


enum PhaseState:
    not_started | implemented_unvalidated | validated | blocked


enum EntityKind:
    particle | atom | residue | molecule | ensemble | coarse_state | field | membrane | organelle | cell | tissue


enum ModelScale:
    quantum | atomistic | coarse | mesoscopic | network | cellular | tissue


enum ResultClass:
    validated | calibrated | exploratory | unknown | invalid | failed


enum ReplayClass:
    exact | deterministic_tolerance | statistical | unavailable


enum EvidenceKind:
    computational | structural | ensemble | experimental | performance | negative


struct Vector3:
    x: f64
    y: f64
    z: f64


struct Atom:
    id: str
    index: int
    element: str
    residue: str
    mass_da: f64
    charge_e: f64
    position_nm: Vector3
    invariant len(id) > 0
    invariant index >= 0
    invariant len(element) > 0
    invariant len(residue) > 0
    invariant mass_da > 0.0


struct Bond:
    left_index: int
    right_index: int
    order: int
    invariant left_index >= 0
    invariant right_index >= 0
    invariant order >= 1 and order <= 3


struct PeriodicBox:
    x_nm: f64
    y_nm: f64
    z_nm: f64
    invariant x_nm > 0.0
    invariant y_nm > 0.0
    invariant z_nm > 0.0


struct MolecularTopology:
    id: str
    atoms: list[Atom]
    bonds: list[Bond]
    box: PeriodicBox
    source_sha256: str
    invariant len(id) > 0
    invariant len(atoms) > 0 and len(atoms) <= 10000
    invariant len(bonds) <= 30000
    invariant len(source_sha256) == 64


struct BackendProfile:
    id: str
    engine: str
    version: str
    platform: str
    precision: str
    properties: list[str]
    artifact_sha256: str
    replay: ReplayClass
    invariant len(id) > 0
    invariant len(engine) > 0
    invariant len(version) > 0
    invariant len(platform) > 0
    invariant len(precision) > 0
    invariant len(properties) <= 64
    invariant len(artifact_sha256) == 64


struct EvidenceRecord:
    id: str
    kind: EvidenceKind
    source: str
    summary: str
    artifact_sha256: str
    observed_at_s: f64
    accepted: bool
    invariant len(id) > 0
    invariant len(source) > 0
    invariant len(summary) > 0
    invariant len(artifact_sha256) == 64
    invariant observed_at_s >= 0.0


struct InteractionTerm:
    id: str
    family: str
    owner_model_id: str
    active: bool
    target_observable: str
    evidence_ids: list[str]
    invariant len(id) > 0
    invariant len(family) > 0
    invariant len(owner_model_id) > 0
    invariant len(target_observable) > 0
    invariant len(evidence_ids) <= 128


struct ObservationFrame:
    schema: str
    run_id: str
    state_version: int
    step: int
    physical_time_ps: f64
    potential_energy_kj_mol: f64
    kinetic_energy_kj_mol: f64
    max_force_kj_mol_nm: f64
    phi_rad: f64
    psi_rad: f64
    backend_profile_id: str
    evidence_ids: list[str]
    invariant schema == "sema.molecular-observation/v1"
    invariant len(run_id) > 0
    invariant state_version >= 0
    invariant step >= 0
    invariant physical_time_ps >= 0.0
    invariant max_force_kj_mol_nm >= 0.0
    invariant len(backend_profile_id) > 0
    invariant len(evidence_ids) <= 128


struct PhaseEvidence:
    phase: int
    state: PhaseState
    profile_id: str
    positive_evidence: list[str]
    negative_evidence: list[str]
    blockers: list[str]
    invariant phase >= 0 and phase <= 10
    invariant len(profile_id) > 0
    invariant len(positive_evidence) <= 128
    invariant len(negative_evidence) <= 128
    invariant len(blockers) <= 128


def distinct_atom_ids(atoms: list[Atom]) -> bool !{}:
    mut expected_index = 0
    mut seen_ids: list[str] = []
    for atom in atoms:
        if atom.index != expected_index or atom.id in seen_ids:
            return false
        seen_ids.append(atom.id)
        expected_index = expected_index + 1
    return true


def bonds_reference_atoms(topology: MolecularTopology) -> bool !{}:
    for bond in topology.bonds:
        if bond.left_index >= len(topology.atoms) or bond.right_index >= len(topology.atoms):
            return false
        if bond.left_index == bond.right_index:
            return false
    return true


def topology_valid(topology: MolecularTopology) -> bool !{}:
    return distinct_atom_ids(topology.atoms) and bonds_reference_atoms(topology)


def interaction_ownership_valid(terms: list[InteractionTerm]) -> bool !{}:
    mut left = 0
    for term in terms:
        mut right = 0
        for other in terms:
            if left != right and term.active and other.active and term.id == other.id:
                return false
            right = right + 1
        left = left + 1
    return true


def phase_validated(phase: PhaseEvidence) -> bool !{}:
    return phase.state == PhaseState.validated and len(phase.positive_evidence) > 0 and len(phase.negative_evidence) > 0 and len(phase.blockers) == 0


def blocked_phase(phase: int, profile_id: str, reason: str) -> PhaseEvidence !{}:
    require len(reason) > 0
    return PhaseEvidence(phase=phase, state=PhaseState.blocked, profile_id=profile_id, positive_evidence=[], negative_evidence=[], blockers=[reason])
```

### `src/ensemble.sema`

```sema
"""Independent stochastic replica evidence with explicit uncertainty and replay class."""

assure silver


struct EnsembleResult:
    schema: str
    ensemble_id: str
    config_sha256: str
    coarse_config_sha256: str
    benchmark_config_sha256: str
    source_model_sha256: str
    result_sha256: str
    result_path: str
    platform: str
    replay_class: str
    evidence_class: str
    replicas: int
    samples_per_replica: int
    seeds: list[int]
    initial_state_sha256: list[str]
    distinct_initial_states: int
    basin_ids: list[str]
    occupancy_mean: list[f64]
    occupancy_sem: list[f64]
    transition_counts: list[int]
    transitions: int
    observed_basins: int
    free_energy_mean_kj_mol: list[f64]
    free_energy_sem_kj_mol: list[f64]
    effective_samples: f64
    rhat_defined: bool
    rhat_max: f64
    converged: bool
    invariant schema == "sema.ensemble-result/v1"
    invariant len(ensemble_id) > 0
    invariant len(config_sha256) == 64
    invariant len(coarse_config_sha256) == 64
    invariant len(benchmark_config_sha256) == 64
    invariant len(source_model_sha256) == 64
    invariant len(result_sha256) == 64
    invariant len(result_path) > 0
    invariant platform == "CPU"
    invariant replay_class == "statistical"
    invariant evidence_class == "independently_simulated"
    invariant replicas >= 2 and replicas <= 8
    invariant samples_per_replica > 1 and samples_per_replica <= 1000
    invariant len(seeds) == replicas
    invariant len(initial_state_sha256) == replicas
    invariant distinct_initial_states >= 2 and distinct_initial_states <= replicas
    invariant len(basin_ids) >= 2 and len(basin_ids) <= 16
    invariant len(occupancy_mean) == len(basin_ids)
    invariant len(occupancy_sem) == len(basin_ids)
    invariant len(transition_counts) == len(basin_ids) * len(basin_ids)
    invariant transitions >= 0 and transitions < replicas * samples_per_replica
    invariant observed_basins > 0 and observed_basins <= len(basin_ids)
    invariant len(free_energy_mean_kj_mol) == len(basin_ids)
    invariant len(free_energy_sem_kj_mol) == len(basin_ids)
    invariant effective_samples >= 0.0 and effective_samples <= f64(replicas * samples_per_replica)
    invariant rhat_max >= 0.0


bridge python.inline ensemble_backend from "foreign/python/ensemble_backend.py":
    deps "python>=3.12,<3.13"
    expose:
        def run_ensemble(
            config_path: str,
            coarse_config_path: str,
            output_path: str,
        ) -> EnsembleResult !{ffi.call}:
            sem "Run seeded independent Langevin replicas and report PMF uncertainty and convergence"
```

### `src/mace.sema`

```sema
"""Pinned MACE-MP technical adapter with independent direct parity."""

assure silver


struct MaceProfileResult:
    schema: str
    profile_id: str
    platform: str
    device: str
    default_dtype: str
    mace_torch_version: str
    torch_version: str
    checkpoint_url: str
    checkpoint_sha256: str
    checkpoint_bytes: int
    checkpoint_license: str
    training_domain: str
    provenance_sha256: str
    config_sha256: str
    system_sha256: str
    result_sha256: str
    result_path: str
    direct_oracle_file_sha256: str
    direct_oracle_result_sha256: str
    atoms: int
    base_energy_ev: f64
    displaced_energy_ev: f64
    ablation_energy_delta_ev: f64
    max_force_ev_per_angstrom: f64
    finite_difference_force_residual_ev_per_angstrom: f64
    translation_energy_residual_ev: f64
    translation_force_residual_ev_per_angstrom: f64
    direct_energy_residual_ev: f64
    direct_force_residual_ev_per_angstrom: f64
    finite_difference_pass: bool
    translation_pass: bool
    ablation_pass: bool
    direct_parity_pass: bool
    technical_pass: bool
    reference_kind: str
    replay_class: str
    domain_status: str
    uncertainty_available: bool
    molecular_validated: bool
    evidence_class: str
    invariant schema == "sema.mace-profile-result/v1"
    invariant profile_id == "mace_mp_0a_small_si_v1"
    invariant platform == "CPU" and device == "cpu"
    invariant default_dtype == "float64"
    invariant mace_torch_version == "0.3.16"
    invariant checkpoint_sha256 == "2ddb079cee0e131eaaf6912ba581b394551ead283e95c99cfe78c605d10b5736"
    invariant checkpoint_bytes > 0 and checkpoint_bytes <= 67108864
    invariant checkpoint_license == "MIT"
    invariant len(provenance_sha256) == 64
    invariant len(config_sha256) == 64
    invariant len(system_sha256) == 64
    invariant len(result_sha256) == 64
    invariant len(result_path) > 0
    invariant len(direct_oracle_file_sha256) == 64
    invariant len(direct_oracle_result_sha256) == 64
    invariant atoms == 8
    invariant max_force_ev_per_angstrom >= 0.0
    invariant finite_difference_force_residual_ev_per_angstrom >= 0.0
    invariant translation_energy_residual_ev >= 0.0
    invariant translation_force_residual_ev_per_angstrom >= 0.0
    invariant direct_energy_residual_ev >= 0.0
    invariant direct_force_residual_ev_per_angstrom >= 0.0
    invariant reference_kind == "internal_consistency_only"
    invariant replay_class == "exact"
    invariant domain_status == "composition_supported_geometry_unqualified"
    invariant uncertainty_available == false
    invariant molecular_validated == false
    invariant evidence_class == "validated_technical" or evidence_class == "exploratory"


bridge python.inline mace_backend from "foreign/python/mace_backend.py":
    deps "python>=3.12,<3.13"
    expose:
        def run_profile(config_path: str, oracle_path: str, output_path: str) -> MaceProfileResult !{ffi.call}:
            sem "Validate a pinned MACE checkpoint against an independent direct invocation and internal physical residuals"
```

### `src/models.sema`

```sema
"""Typed symbolic, learned, and hybrid equation terms with fail-closed evidence gates."""

assure silver


enum TermImplementation:
    symbolic | learned | hybrid


enum LearnedRole:
    energy | force | rate | transition_probability | structure_proposal | closure | parameter


enum ApplicabilityDecision:
    applicable | out_of_domain | unknown


enum PredictionStatus:
    proposed | admissible | blocked


struct LearnedModelManifest:
    id: str
    family: str
    version: str
    role: LearnedRole
    architecture_sha256: str
    weights_sha256: str
    training_data_sha256: str
    validation_data_sha256: str
    license_id: str
    preprocessing: str
    input_units: list[str]
    output_unit: str
    chemical_domain: str
    thermodynamic_domain: str
    symmetry_contract: str
    calibration_method: str
    uncertainty_method: str
    ood_method: str
    backend_profile_id: str
    evidence_ids: list[str]
    validated: bool
    invariant len(id) > 0
    invariant len(family) > 0
    invariant len(version) > 0
    invariant len(architecture_sha256) == 64
    invariant len(weights_sha256) == 64
    invariant len(training_data_sha256) == 64
    invariant len(validation_data_sha256) == 64
    invariant len(license_id) > 0
    invariant len(preprocessing) > 0
    invariant len(input_units) > 0 and len(input_units) <= 128
    invariant len(output_unit) > 0
    invariant len(chemical_domain) > 0
    invariant len(thermodynamic_domain) > 0
    invariant len(symmetry_contract) > 0
    invariant len(calibration_method) > 0
    invariant len(uncertainty_method) > 0
    invariant len(ood_method) > 0
    invariant len(backend_profile_id) > 0
    invariant len(evidence_ids) <= 128


struct EquationTermDescriptor:
    id: str
    owner_model_id: str
    implementation: TermImplementation
    role: LearnedRole
    input_units: list[str]
    output_unit: str
    symbolic_expression: str
    learned_model_id: str
    combination_rule: str
    authoritative_outputs: list[str]
    invariant len(id) > 0
    invariant len(owner_model_id) > 0
    invariant len(input_units) > 0 and len(input_units) <= 128
    invariant len(output_unit) > 0
    invariant len(combination_rule) > 0
    invariant len(authoritative_outputs) > 0 and len(authoritative_outputs) <= 16


struct PredictionUncertainty:
    aleatoric: f64
    epistemic: f64
    lower: f64
    upper: f64
    coverage: f64
    calibrated: bool
    invariant aleatoric >= 0.0
    invariant epistemic >= 0.0
    invariant lower <= upper
    invariant coverage > 0.0 and coverage < 1.0


struct HybridPrediction:
    term_id: str
    manifest_id: str
    symbolic_value: f64
    learned_value: f64
    gate: f64
    combined_value: f64
    output_unit: str
    uncertainty: PredictionUncertainty
    applicability: ApplicabilityDecision
    ood_score: f64
    symbolic_residual: f64
    evidence_ids: list[str]
    status: PredictionStatus
    reason: str
    invariant len(term_id) > 0
    invariant len(manifest_id) > 0
    invariant len(output_unit) > 0
    invariant ood_score >= 0.0
    invariant symbolic_residual >= 0.0
    invariant len(evidence_ids) <= 128
    invariant len(reason) > 0


equation raw_additive_hybrid_value(symbolic_value: f64, learned_correction: f64, gate: f64) -> f64:
    return symbolic_value + gate * learned_correction


def additive_hybrid_value(symbolic_value: f64, learned_correction: f64, gate: f64) -> f64 !{}:
    require gate >= 0.0 and gate <= 1.0
    return raw_additive_hybrid_value(symbolic_value, learned_correction, gate)


def manifest_qualified(manifest: LearnedModelManifest) -> bool !{}:
    return manifest.validated and len(manifest.evidence_ids) > 0

def term_matches_manifest(term: EquationTermDescriptor, manifest: LearnedModelManifest) -> bool !{}:
    return (
        term.learned_model_id == manifest.id
        and term.role == manifest.role
        and term.input_units == manifest.input_units
        and term.output_unit == manifest.output_unit
    )


def term_descriptor_valid(term: EquationTermDescriptor) -> bool !{}:
    if term.implementation == TermImplementation.symbolic:
        return len(term.symbolic_expression) > 0 and len(term.learned_model_id) == 0
    if term.implementation == TermImplementation.learned:
        return len(term.learned_model_id) > 0 and term.combination_rule == "learned_only"
    return len(term.symbolic_expression) > 0 and len(term.learned_model_id) > 0


def assess_hybrid_prediction(
    term: EquationTermDescriptor,
    manifest: LearnedModelManifest,
    symbolic_value: f64,
    learned_value: f64,
    gate: f64,
    uncertainty: PredictionUncertainty,
    applicability: ApplicabilityDecision,
    ood_score: f64,
    symbolic_residual: f64,
    maximum_uncertainty: f64,
    maximum_residual: f64,
    evidence_ids: list[str],
) -> HybridPrediction !{}:
    require maximum_uncertainty >= 0.0
    require maximum_residual >= 0.0
    mut combined = symbolic_value
    mut status = PredictionStatus.blocked
    mut reason = "gate is outside the closed unit interval"
    if gate >= 0.0 and gate <= 1.0:
        combined = raw_additive_hybrid_value(symbolic_value, learned_value, gate)
        status = PredictionStatus.admissible
        reason = "manifest, applicability, calibration, uncertainty, and residual gates passed"
    if status == PredictionStatus.admissible and (not term_descriptor_valid(term) or not manifest_qualified(manifest)):
        status = PredictionStatus.blocked
        reason = "term or learned model manifest is not qualified"
    elif status == PredictionStatus.admissible and not term_matches_manifest(term, manifest):
        status = PredictionStatus.blocked
        reason = "term and learned model dimensional or semantic contracts differ"
    elif status == PredictionStatus.admissible and applicability != ApplicabilityDecision.applicable:
        status = PredictionStatus.blocked
        reason = "input is out of domain or applicability is unknown"
    elif status == PredictionStatus.admissible and not uncertainty.calibrated:
        status = PredictionStatus.blocked
        reason = "uncertainty is not calibrated"
    elif status == PredictionStatus.admissible and uncertainty.aleatoric + uncertainty.epistemic > maximum_uncertainty:
        status = PredictionStatus.blocked
        reason = "uncertainty exceeds the declared threshold"
    elif status == PredictionStatus.admissible and symbolic_residual > maximum_residual:
        status = PredictionStatus.blocked
        reason = "symbolic residual exceeds the declared threshold"
    elif status == PredictionStatus.admissible and len(evidence_ids) == 0:
        status = PredictionStatus.blocked
        reason = "prediction has no evidence"
    return HybridPrediction(
        term_id=term.id,
        manifest_id=manifest.id,
        symbolic_value=symbolic_value,
        learned_value=learned_value,
        gate=gate,
        combined_value=combined,
        output_unit=term.output_unit,
        uncertainty=uncertainty,
        applicability=applicability,
        ood_score=ood_score,
        symbolic_residual=symbolic_residual,
        evidence_ids=evidence_ids,
        status=status,
        reason=reason,
    )


def prediction_admissible(prediction: HybridPrediction) -> bool !{}:
    return (
        prediction.status == PredictionStatus.admissible
        and prediction.gate >= 0.0
        and prediction.gate <= 1.0
        and prediction.applicability == ApplicabilityDecision.applicable
        and prediction.uncertainty.calibrated
        and len(prediction.evidence_ids) > 0
    )
```

### `src/openmm.sema`

```sema
"""Pinned OpenMM bridge contracts for the first scientific vertical."""

assure silver


struct BackendProbe:
    available: bool
    engine: str
    version: str
    platforms: list[str]
    detail: str
    invariant len(engine) > 0
    invariant len(version) > 0
    invariant len(detail) > 0


struct OpenMMRun:
    schema: str
    benchmark_id: str
    profile_id: str
    engine_version: str
    platform: str
    platform_properties: list[str]
    config_sha256: str
    input_sha256: str
    system_sha256: str
    atom_count: int
    bond_count: int
    steps: int
    frames: int
    initial_potential_energy_kj_mol: f64
    initial_max_force_kj_mol_nm: f64
    initial_force_sha256: str
    minimized_potential_energy_kj_mol: f64
    minimized_max_force_kj_mol_nm: f64
    minimized_force_sha256: str
    nve_initial_total_energy_kj_mol: f64
    nve_final_total_energy_kj_mol: f64
    nve_drift_kj_mol: f64
    frames_sha256: str
    state_arrays_sha256: str
    frames_path: str
    initial_forces_path: str
    minimized_forces_path: str
    result_sha256: str
    invariant schema == "sema.openmm-benchmark/v1"
    invariant platform == "CPU" or platform == "Reference"
    invariant atom_count > 0
    invariant bond_count > 0
    invariant steps >= 0
    invariant frames > 0
    invariant len(config_sha256) == 64
    invariant len(input_sha256) == 64
    invariant len(system_sha256) == 64
    invariant len(initial_force_sha256) == 64
    invariant len(minimized_force_sha256) == 64
    invariant len(frames_sha256) == 64
    invariant len(state_arrays_sha256) == 64
    invariant len(result_sha256) == 64


bridge python.inline openmm_adapter from "foreign/python/openmm_adapter.py":
    deps "python>=3.12,<3.13"
    expose:
        def backend_probe() -> BackendProbe !{ffi.call}:
            sem "Import pinned OpenMM and enumerate real runtime platforms"
            ensure len(result.detail) > 0
            ensure result.engine == "OpenMM"


bridge python.inline openmm_backend from "foreign/python/scientific_backend.py":
    deps "python>=3.12,<3.13"
    expose:
        def run_openmm_cpu() -> OpenMMRun !{ffi.call}:
            sem "Run the fixed bounded benchmark on the qualified CPU platform"
            ensure result.platform == "CPU"
            ensure result.frames > 0
            ensure len(result.result_sha256) == 64
```

### `src/profiles.sema`

```sema
"""Honest contracts for QM/MM, mesoscopic, cellular, and performance phases."""

from biological_computer.domain import PhaseEvidence, PhaseState

assure silver


struct QmMmPartition:
    id: str
    qm_atom_indices: list[int]
    mm_atom_indices: list[int]
    boundary_atom_indices: list[int]
    total_charge_e: int
    spin_multiplicity: int
    embedding: str
    backend_profile_id: str
    invariant len(id) > 0
    invariant len(qm_atom_indices) > 0 and len(qm_atom_indices) <= 10000
    invariant len(mm_atom_indices) > 0 and len(mm_atom_indices) <= 10000000
    invariant len(boundary_atom_indices) <= 1024
    invariant spin_multiplicity > 0
    invariant len(embedding) > 0
    invariant len(backend_profile_id) > 0


struct ParameterizationEdge:
    id: str
    source_model_id: str
    target_model_id: str
    parameter_names: list[str]
    values: list[f64]
    uncertainties: list[f64]
    units: list[str]
    evidence_ids: list[str]
    invariant len(id) > 0
    invariant len(source_model_id) > 0
    invariant len(target_model_id) > 0
    invariant len(parameter_names) > 0 and len(parameter_names) <= 1024
    invariant len(parameter_names) == len(values)
    invariant len(values) == len(uncertainties)
    invariant len(uncertainties) == len(units)
    invariant len(evidence_ids) <= 128


struct PlatformBenchmark:
    profile_id: str
    hardware: str
    operating_system: str
    backend: str
    precision: str
    model_digest: str
    tolerance_profile: str
    simulated_ns_per_day: f64
    p50_step_ms: f64
    p95_step_ms: f64
    resident_memory_bytes: int
    transfer_bytes: int
    observable_error: f64
    evidence_ids: list[str]
    invariant len(profile_id) > 0
    invariant len(hardware) > 0
    invariant len(operating_system) > 0
    invariant len(backend) > 0
    invariant len(precision) > 0
    invariant len(model_digest) == 64
    invariant len(tolerance_profile) > 0
    invariant simulated_ns_per_day >= 0.0
    invariant p50_step_ms >= 0.0
    invariant p95_step_ms >= p50_step_ms
    invariant resident_memory_bytes >= 0
    invariant transfer_bytes >= 0
    invariant observable_error >= 0.0
    invariant len(evidence_ids) <= 128



enum NativeKernelKind:
    sema_aot | rust_native | c_abi | cpp_abi | ecosystem_bridge


enum AcceleratorKind:
    cpu | apple_metal | apple_mps | mlx | cuda | hip | webgl2 | webgpu


struct KernelDemand:
    operation: str
    precision: str
    tolerance_profile: str
    minimum_throughput_per_s: f64
    maximum_p95_ms: f64
    maximum_observable_error: f64
    maximum_resident_memory_bytes: int
    invariant len(operation) > 0
    invariant len(precision) > 0
    invariant len(tolerance_profile) > 0
    invariant minimum_throughput_per_s >= 0.0
    invariant maximum_p95_ms >= 0.0
    invariant maximum_observable_error >= 0.0
    invariant maximum_resident_memory_bytes >= 0


struct NativeAccelerationProfile:
    profile_id: str
    kernel_id: str
    native_kind: NativeKernelKind
    accelerator: AcceleratorKind
    device_name: str
    precision: str
    tolerance_profile: str
    available: bool
    qualified: bool
    zero_copy: bool
    unified_memory: bool
    supported_operations: list[str]
    measured_throughput_per_s: f64
    measured_p95_ms: f64
    observable_error: f64
    resident_memory_bytes: int
    host_device_transfer_bytes: int
    artifact_sha256: str
    model_sha256: str
    oracle_evidence_ids: list[str]
    benchmark_evidence_ids: list[str]
    invariant len(profile_id) > 0
    invariant len(kernel_id) > 0
    invariant len(device_name) > 0
    invariant len(precision) > 0
    invariant len(tolerance_profile) > 0
    invariant len(supported_operations) > 0 and len(supported_operations) <= 64
    invariant measured_throughput_per_s >= 0.0
    invariant measured_p95_ms >= 0.0
    invariant observable_error >= 0.0
    invariant resident_memory_bytes >= 0
    invariant host_device_transfer_bytes >= 0
    invariant len(artifact_sha256) == 64
    invariant len(model_sha256) == 64
    invariant len(oracle_evidence_ids) <= 128
    invariant len(benchmark_evidence_ids) <= 128


struct AccelerationDecision:
    selected: bool
    profile_id: str
    native_kind: NativeKernelKind
    accelerator: AcceleratorKind
    zero_copy: bool
    reason: str
    invariant len(reason) > 0


def operation_supported(operation: str, supported_operations: list[str]) -> bool !{}:
    for supported in supported_operations:
        if supported == operation:
            return true
    return false


def acceleration_priority(accelerator: AcceleratorKind) -> int !{}:
    if accelerator == AcceleratorKind.cuda:
        return 100
    if accelerator == AcceleratorKind.mlx:
        return 95
    if accelerator == AcceleratorKind.apple_mps:
        return 90
    if accelerator == AcceleratorKind.apple_metal:
        return 85
    if accelerator == AcceleratorKind.hip:
        return 80
    if accelerator == AcceleratorKind.webgpu:
        return 75
    if accelerator == AcceleratorKind.webgl2:
        return 70
    return 50


def acceleration_profile_eligible(profile: NativeAccelerationProfile, demand: KernelDemand) -> bool !{}:
    if not profile.available or not profile.qualified:
        return false
    if len(profile.oracle_evidence_ids) == 0 or len(profile.benchmark_evidence_ids) == 0:
        return false
    if profile.precision != demand.precision or profile.tolerance_profile != demand.tolerance_profile:
        return false
    if not operation_supported(demand.operation, profile.supported_operations):
        return false
    if profile.measured_throughput_per_s < demand.minimum_throughput_per_s:
        return false
    if profile.measured_p95_ms > demand.maximum_p95_ms:
        return false
    if profile.observable_error > demand.maximum_observable_error:
        return false
    return profile.resident_memory_bytes <= demand.maximum_resident_memory_bytes


def select_native_acceleration(demand: KernelDemand, profiles: list[NativeAccelerationProfile]) -> AccelerationDecision !{}:
    mut best_p95_ms = 0.0
    mut best_throughput_per_s = 0.0
    mut best_transfer_bytes = 0
    mut best_priority = -1
    mut decision = AccelerationDecision(selected=false, profile_id="", native_kind=NativeKernelKind.sema_aot, accelerator=AcceleratorKind.cpu, zero_copy=false, reason="no measured and oracle-qualified native profile satisfies the kernel demand")
    for profile in profiles:
        if not acceleration_profile_eligible(profile, demand):
            continue
        priority = acceleration_priority(profile.accelerator)
        mut better = not decision.selected
        if decision.selected and profile.measured_p95_ms < best_p95_ms:
            better = true
        if decision.selected and profile.measured_p95_ms == best_p95_ms and profile.measured_throughput_per_s > best_throughput_per_s:
            better = true
        if decision.selected and profile.measured_p95_ms == best_p95_ms and profile.measured_throughput_per_s == best_throughput_per_s and profile.host_device_transfer_bytes < best_transfer_bytes:
            better = true
        if decision.selected and profile.measured_p95_ms == best_p95_ms and profile.measured_throughput_per_s == best_throughput_per_s and profile.host_device_transfer_bytes == best_transfer_bytes and profile.zero_copy and not decision.zero_copy:
            better = true
        if decision.selected and profile.measured_p95_ms == best_p95_ms and profile.measured_throughput_per_s == best_throughput_per_s and profile.host_device_transfer_bytes == best_transfer_bytes and profile.zero_copy == decision.zero_copy and priority > best_priority:
            better = true
        if better:
            best_p95_ms = profile.measured_p95_ms
            best_throughput_per_s = profile.measured_throughput_per_s
            best_transfer_bytes = profile.host_device_transfer_bytes
            best_priority = priority
            decision = AccelerationDecision(selected=true, profile_id=profile.profile_id, native_kind=profile.native_kind, accelerator=profile.accelerator, zero_copy=profile.zero_copy, reason="selected by measured p95 latency, throughput, transfer cost, zero-copy, then accelerator tie-break")
    return decision

def indices_unique(values: list[int]) -> bool !{}:
    mut left = 0
    for value in values:
        mut right = 0
        for other in values:
            if left != right and value == other:
                return false
            right = right + 1
        left = left + 1
    return true


def lists_disjoint(left_values: list[int], right_values: list[int]) -> bool !{}:
    for left in left_values:
        for right in right_values:
            if left == right:
                return false
    return true


def qmmm_partition_valid(partition: QmMmPartition, atom_count: int) -> bool !{}:
    require atom_count > 0
    if not indices_unique(partition.qm_atom_indices) or not indices_unique(partition.mm_atom_indices):
        return false
    if not lists_disjoint(partition.qm_atom_indices, partition.mm_atom_indices):
        return false
    for index in partition.qm_atom_indices:
        if index < 0 or index >= atom_count:
            return false
    for index in partition.mm_atom_indices:
        if index < 0 or index >= atom_count:
            return false
    return len(partition.qm_atom_indices) + len(partition.mm_atom_indices) == atom_count


def parameterization_valid(edge: ParameterizationEdge) -> bool !{}:
    if len(edge.evidence_ids) == 0:
        return false
    for uncertainty in edge.uncertainties:
        if uncertainty < 0.0:
            return false
    for unit in edge.units:
        if len(unit) == 0:
            return false
    return true


def benchmark_comparable(reference: PlatformBenchmark, candidate: PlatformBenchmark) -> bool !{}:
    return reference.model_digest == candidate.model_digest and reference.tolerance_profile == candidate.tolerance_profile and reference.backend == candidate.backend


def unavailable_phase(phase: int, profile_id: str, backend: str) -> PhaseEvidence !{}:
    require len(backend) > 0
    return PhaseEvidence(phase=phase, state=PhaseState.blocked, profile_id=profile_id, positive_evidence=[], negative_evidence=[], blockers=[backend + " backend has not been qualified"])
```

### `src/rare_event.sema`

```sema
"""Bounded well-tempered metadynamics with an exact symmetry reference."""

assure silver


struct RareEventResult:
    schema: str
    benchmark_id: str
    method: str
    method_reference_doi: str
    engine: str
    engine_version: str
    platform: str
    config_sha256: str
    system_sha256: str
    result_sha256: str
    result_path: str
    replay_class: str
    reference_replay_class: str
    evidence_class: str
    replicas: int
    grid_min_nm: f64
    grid_max_nm: f64
    grid_width: int
    free_energy_mean_kj_mol: list[f64]
    free_energy_sem_kj_mol: list[f64]
    left_population_mean: f64
    left_population_sem: f64
    free_energy_difference_mean_kj_mol: f64
    free_energy_difference_sem_kj_mol: f64
    min_transitions: int
    reference_left_population: f64
    reference_free_energy_difference_kj_mol: f64
    converged: bool
    invariant schema == "sema.rare-event-result/v1"
    invariant len(benchmark_id) > 0
    invariant engine == "OpenMM"
    invariant len(engine_version) > 0
    invariant platform == "CPU"
    invariant len(config_sha256) == 64
    invariant len(system_sha256) == 64
    invariant len(result_sha256) == 64
    invariant len(result_path) > 0
    invariant replay_class == "statistical"
    invariant reference_replay_class == "exact"
    invariant evidence_class == "validated_technical" or evidence_class == "exploratory"
    invariant replicas >= 2 and replicas <= 8
    invariant grid_min_nm < grid_max_nm
    invariant grid_width > 2 and grid_width <= 1024
    invariant len(free_energy_mean_kj_mol) == grid_width
    invariant len(free_energy_sem_kj_mol) == grid_width
    invariant left_population_mean >= 0.0 and left_population_mean <= 1.0
    invariant left_population_sem >= 0.0
    invariant min_transitions >= 0
    invariant reference_left_population == 0.5
    invariant reference_free_energy_difference_kj_mol == 0.0


bridge python.inline rare_event_backend from "foreign/python/rare_event_backend.py":
    deps "python>=3.12,<3.13"
    expose:
        def run_metadynamics(config_path: str, output_path: str) -> RareEventResult !{ffi.call}:
            sem "Validate well-tempered metadynamics against an exact symmetric population reference"
```

### `src/rerun.sema`

```sema
"""Non-authoritative Rerun recording projection for canonical molecular frames."""

assure silver


struct RerunRecording:
    schema: str
    path: str
    frames: int
    bytes: int
    sha256: str
    source_frames_sha256: str
    source_result_sha256: str
    coarse_result_sha256: str
    ensemble_result_sha256: str
    ensemble_sampling_converged: bool
    rare_event_result_sha256: str
    rare_event_technical_converged: bool
    mace_result_sha256: str
    mace_technical_pass: bool
    mace_uncertainty_available: bool
    mace_molecular_validated: bool
    model_sha256: str
    parameter_sha256: str
    equation_terms: int
    invariant schema == "sema.rerun-recording/v1"
    invariant len(path) > 0
    invariant frames > 0 and frames <= 101
    invariant bytes > 0 and bytes <= 16777216
    invariant len(sha256) == 64
    invariant len(source_frames_sha256) == 64
    invariant len(source_result_sha256) == 64
    invariant len(coarse_result_sha256) == 64
    invariant len(ensemble_result_sha256) == 64
    invariant len(rare_event_result_sha256) == 64
    invariant len(mace_result_sha256) == 64
    invariant mace_technical_pass == true
    invariant mace_uncertainty_available == false
    invariant mace_molecular_validated == false
    invariant len(model_sha256) == 64
    invariant len(parameter_sha256) == 64
    invariant equation_terms > 0 and equation_terms <= 32


bridge python.inline rerun_projection from "foreign/python/rerun_projection.py":
    deps "python>=3.12,<3.13"
    expose:
        def record_run(
            frames_path: str,
            coarse_path: str,
            ensemble_path: str,
            rare_event_path: str,
            mace_path: str,
            input_path: str,
            output_path: str,
            source_result_sha256: str,
        ) -> RerunRecording !{ffi.call}:
            sem "Project canonical backend frames into a labeled non-authoritative Rerun recording"
```

### `src/resolution.sema`

```sema
"""Approximation, negligibility, resolution-graph, and transactional transition contracts."""

from biological_computer.domain import EvidenceRecord, ModelScale

assure silver


enum EdgeKind:
    compose | couple | refine | coarsen | restrict | prolong | observe | parameterize


enum TransitionState:
    requested | prepared | validated | committed | blocked


struct ApproximationContract:
    id: str
    source_model_id: str
    target_model_id: str
    transform: str
    preserved_observables: list[str]
    marginalized_degrees: list[str]
    calibration_domain: str
    maximum_error: f64
    refine_threshold: f64
    evidence_ids: list[str]
    valid: bool
    invariant len(id) > 0
    invariant len(source_model_id) > 0
    invariant len(target_model_id) > 0
    invariant len(transform) > 0
    invariant len(preserved_observables) > 0 and len(preserved_observables) <= 64
    invariant len(marginalized_degrees) > 0 and len(marginalized_degrees) <= 128
    invariant len(calibration_domain) > 0
    invariant maximum_error >= 0.0
    invariant refine_threshold >= 0.0
    invariant len(evidence_ids) <= 128


struct NegligibilityCertificate:
    id: str
    interaction_family: str
    target_observable: str
    comparison_scale: str
    upper_bound_ratio: f64
    error_floor_ratio: f64
    activation_condition: str
    evidence_ids: list[str]
    valid: bool
    invariant len(id) > 0
    invariant len(interaction_family) > 0
    invariant len(target_observable) > 0
    invariant len(comparison_scale) > 0
    invariant upper_bound_ratio >= 0.0
    invariant error_floor_ratio >= 0.0
    invariant len(activation_condition) > 0
    invariant len(evidence_ids) <= 128


struct ResolutionNode:
    id: str
    scale: ModelScale
    model_version: str
    resolved_degrees: list[str]
    target_observables: list[str]
    active: bool
    invariant len(id) > 0
    invariant len(model_version) > 0
    invariant len(resolved_degrees) > 0 and len(resolved_degrees) <= 256
    invariant len(target_observables) > 0 and len(target_observables) <= 64


struct ResolutionEdge:
    id: str
    kind: EdgeKind
    source_node_id: str
    target_node_id: str
    approximation: ApproximationContract
    restriction: str
    prolongation: str
    checkpoint_only: bool
    invariant len(id) > 0
    invariant len(source_node_id) > 0
    invariant len(target_node_id) > 0
    invariant source_node_id != target_node_id
    invariant len(restriction) > 0
    invariant len(prolongation) > 0


struct TransitionRecord:
    sequence: int
    edge_id: str
    from_state_version: int
    to_state_version: int
    state: TransitionState
    reason: str
    evidence_ids: list[str]
    lost_information: list[str]
    occurred_at_s: f64
    invariant sequence >= 0
    invariant len(edge_id) > 0
    invariant from_state_version >= 0
    invariant to_state_version >= from_state_version
    invariant len(reason) > 0
    invariant len(evidence_ids) <= 128
    invariant len(lost_information) <= 128
    invariant occurred_at_s >= 0.0


def approximation_valid(contract: ApproximationContract) -> bool !{}:
    return contract.valid and len(contract.evidence_ids) > 0 and contract.maximum_error <= contract.refine_threshold


def negligibility_valid(certificate: NegligibilityCertificate) -> bool !{}:
    return certificate.valid and len(certificate.evidence_ids) > 0 and certificate.upper_bound_ratio <= certificate.error_floor_ratio


def edge_valid(edge: ResolutionEdge) -> bool !{}:
    if edge.kind == EdgeKind.coarsen or edge.kind == EdgeKind.restrict:
        return approximation_valid(edge.approximation) and len(edge.approximation.marginalized_degrees) > 0
    if edge.kind == EdgeKind.refine or edge.kind == EdgeKind.prolong:
        return approximation_valid(edge.approximation) and len(edge.prolongation) > 0
    return approximation_valid(edge.approximation)


def prepare_transition(sequence: int, edge: ResolutionEdge, state_version: int, occurred_at_s: f64) -> TransitionRecord !{}:
    require sequence >= 0 and state_version >= 0
    if not edge_valid(edge):
        return TransitionRecord(sequence=sequence, edge_id=edge.id, from_state_version=state_version, to_state_version=state_version, state=TransitionState.blocked, reason="edge lacks valid approximation evidence", evidence_ids=edge.approximation.evidence_ids, lost_information=edge.approximation.marginalized_degrees, occurred_at_s=occurred_at_s)
    return TransitionRecord(sequence=sequence, edge_id=edge.id, from_state_version=state_version, to_state_version=state_version + 1, state=TransitionState.prepared, reason="candidate state prepared without mutating active state", evidence_ids=edge.approximation.evidence_ids, lost_information=edge.approximation.marginalized_degrees, occurred_at_s=occurred_at_s)


def validate_transition(record: TransitionRecord, evidence: list[EvidenceRecord], observable_error: f64, threshold: f64) -> TransitionRecord !{}:
    require observable_error >= 0.0 and threshold >= 0.0
    if record.state != TransitionState.prepared:
        return record
    mut accepted_ids = []
    for item in evidence:
        if item.accepted:
            accepted_ids.append(item.id)
    if len(accepted_ids) == 0 or observable_error > threshold:
        return TransitionRecord(sequence=record.sequence, edge_id=record.edge_id, from_state_version=record.from_state_version, to_state_version=record.from_state_version, state=TransitionState.blocked, reason="held-out observable validation failed", evidence_ids=accepted_ids, lost_information=record.lost_information, occurred_at_s=record.occurred_at_s)
    return TransitionRecord(sequence=record.sequence, edge_id=record.edge_id, from_state_version=record.from_state_version, to_state_version=record.to_state_version, state=TransitionState.validated, reason="held-out observable validation passed", evidence_ids=accepted_ids, lost_information=record.lost_information, occurred_at_s=record.occurred_at_s)


def commit_transition(record: TransitionRecord) -> TransitionRecord !{}:
    if record.state != TransitionState.validated:
        return TransitionRecord(sequence=record.sequence, edge_id=record.edge_id, from_state_version=record.from_state_version, to_state_version=record.from_state_version, state=TransitionState.blocked, reason="only validated transitions may commit", evidence_ids=record.evidence_ids, lost_information=record.lost_information, occurred_at_s=record.occurred_at_s)
    return TransitionRecord(sequence=record.sequence, edge_id=record.edge_id, from_state_version=record.from_state_version, to_state_version=record.to_state_version, state=TransitionState.committed, reason="validated candidate committed atomically", evidence_ids=record.evidence_ids, lost_information=record.lost_information, occurred_at_s=record.occurred_at_s)
```

### `src/statistics.sema`

```sema
"""Bounded ensemble diagnostics, coarse-state comparison, and PMF correction algebra."""

import math

assure silver


struct BasinPopulations:
    alpha: f64
    beta: f64
    other: f64
    samples: int
    invariant alpha >= 0.0 and alpha <= 1.0
    invariant beta >= 0.0 and beta <= 1.0
    invariant other >= 0.0 and other <= 1.0
    invariant samples > 0


struct EnsembleDiagnostics:
    samples: int
    replicas: int
    mean: f64
    variance: f64
    lag1_autocorrelation: f64
    effective_sample_size: f64
    converged: bool
    invariant samples > 1 and samples <= 1000000
    invariant replicas > 0 and replicas <= 1024
    invariant variance >= 0.0
    invariant lag1_autocorrelation >= -1.0 and lag1_autocorrelation <= 1.0
    invariant effective_sample_size >= 0.0 and effective_sample_size <= f64(samples)


struct DistributionComparison:
    total_variation: f64
    threshold: f64
    passed: bool
    invariant total_variation >= 0.0 and total_variation <= 1.0
    invariant threshold >= 0.0 and threshold <= 1.0


struct PmfCorrections:
    restraint_kj_mol: f64
    jacobian_kj_mol: f64
    finite_box_kj_mol: f64
    standard_state_kj_mol: f64


struct PmfResult:
    raw_delta_g_kj_mol: f64
    corrected_delta_g_kj_mol: f64
    corrections: PmfCorrections
    window_overlap_min: f64
    effective_sample_size: f64
    replicas: int
    converged: bool
    validated: bool
    invariant window_overlap_min >= 0.0 and window_overlap_min <= 1.0
    invariant effective_sample_size >= 0.0
    invariant replicas > 0 and replicas <= 1024


def basin_populations(phi_values: list[f64], psi_values: list[f64]) -> BasinPopulations !{}:
    require len(phi_values) == len(psi_values)
    require len(phi_values) > 0 and len(phi_values) <= 1000000
    mut alpha_count = 0
    mut beta_count = 0
    mut index = 0
    for phi in phi_values:
        psi = psi_values[index]
        if phi >= -2.1 and phi <= -0.5 and psi >= -1.4 and psi <= 0.8:
            alpha_count = alpha_count + 1
        elif phi >= -3.2 and phi <= -1.2 and (psi >= 1.0 or psi <= -2.4):
            beta_count = beta_count + 1
        index = index + 1
    count = f64(len(phi_values))
    alpha = f64(alpha_count) / count
    beta = f64(beta_count) / count
    return BasinPopulations(alpha=alpha, beta=beta, other=1.0 - alpha - beta, samples=len(phi_values))


def compare_populations(fine: BasinPopulations, coarse: BasinPopulations, threshold: f64) -> DistributionComparison !{}:
    require threshold >= 0.0 and threshold <= 1.0
    variation = 0.5 * (abs(fine.alpha - coarse.alpha) + abs(fine.beta - coarse.beta) + abs(fine.other - coarse.other))
    return DistributionComparison(total_variation=variation, threshold=threshold, passed=variation <= threshold)


def sample_mean(values: list[f64]) -> f64 !{}:
    require len(values) > 0 and len(values) <= 1000000
    return sum(values) / f64(len(values))


def sample_variance(values: list[f64], average: f64) -> f64 !{}:
    require len(values) > 1 and len(values) <= 1000000
    mut total = 0.0
    for value in values:
        delta = value - average
        total = total + delta * delta
    return total / f64(len(values) - 1)


def lag1_autocorrelation(values: list[f64], average: f64, variance: f64) -> f64 !{}:
    require len(values) > 1 and len(values) <= 1000000
    if variance == 0.0:
        return 0.0
    mut covariance = 0.0
    mut index = 1
    for value in values:
        if index < len(values):
            covariance = covariance + (value - average) * (values[index] - average)
        index = index + 1
    raw = covariance / (f64(len(values) - 1) * variance)
    return max(-1.0, min(1.0, raw))


def effective_sample_size(samples: int, autocorrelation: f64) -> f64 !{}:
    require samples > 1
    require autocorrelation >= -1.0 and autocorrelation <= 1.0
    if autocorrelation <= 0.0:
        return f64(samples)
    return max(1.0, min(f64(samples), f64(samples) * (1.0 - autocorrelation) / (1.0 + autocorrelation)))


def diagnose_ensemble(values: list[f64], replicas: int, minimum_effective_samples: f64) -> EnsembleDiagnostics !{}:
    require replicas > 0 and replicas <= 1024
    require minimum_effective_samples > 0.0
    average = sample_mean(values)
    variance = sample_variance(values, average)
    autocorrelation = lag1_autocorrelation(values, average, variance)
    effective = effective_sample_size(len(values), autocorrelation)
    return EnsembleDiagnostics(samples=len(values), replicas=replicas, mean=average, variance=variance, lag1_autocorrelation=autocorrelation, effective_sample_size=effective, converged=replicas >= 2 and effective >= minimum_effective_samples)


def probability_free_energy(probability: f64, temperature_k: f64) -> f64 !{}:
    require probability > 0.0 and probability <= 1.0
    require temperature_k > 0.0
    return -0.00831446261815324 * temperature_k * math.log(probability)


def corrected_pmf(raw_delta_g_kj_mol: f64, corrections: PmfCorrections, window_overlap_min: f64, effective_samples: f64, replicas: int, converged: bool) -> PmfResult !{}:
    require window_overlap_min >= 0.0 and window_overlap_min <= 1.0
    require effective_samples >= 0.0
    corrected = raw_delta_g_kj_mol + corrections.restraint_kj_mol + corrections.jacobian_kj_mol + corrections.finite_box_kj_mol + corrections.standard_state_kj_mol
    validated = converged and replicas >= 2 and effective_samples >= 100.0 and window_overlap_min >= 0.03
    return PmfResult(raw_delta_g_kj_mol=raw_delta_g_kj_mol, corrected_delta_g_kj_mol=corrected, corrections=corrections, window_overlap_min=window_overlap_min, effective_sample_size=effective_samples, replicas=replicas, converged=converged, validated=validated)
```

### `src/viewer.sema`

```sema
"""Typed Sema membrane for the bounded multiscale viewer scene exporter."""

assure silver


struct ViewerSceneArtifact:
    schema: str
    path: str
    bytes: int
    scene_sha256: str
    file_sha256: str
    source_result_sha256: str
    source_frames_sha256: str
    atoms: int
    bonds: int
    frames: int
    invariant schema == "sema.multiscale-viewer/v1"
    invariant len(path) > 0
    invariant bytes > 0 and bytes <= 4194304
    invariant len(scene_sha256) == 64
    invariant len(file_sha256) == 64
    invariant len(source_result_sha256) == 64
    invariant len(source_frames_sha256) == 64
    invariant atoms > 0 and atoms <= 256
    invariant bonds > 0 and bonds <= 512
    invariant frames > 0 and frames <= 101


bridge python.inline viewer_backend from "foreign/python/prepare_multiscale_viewer.py":
    deps "python>=3.12,<3.13"
    expose:
        def prepare() -> ViewerSceneArtifact !{ffi.call}:
            sem "Verify the canonical recording and publish a bounded renderer scene"
            ensure len(result.file_sha256) == 64
            ensure result.atoms > 0 and result.bonds > 0 and result.frames > 0
```

### `src/visualization.sema`

```sema
"""Non-authoritative multiscale visual bindings and live equation-frame contracts."""

assure silver


enum FidelityClass:
    canonical | derived | interpolated | illustrative | unknown


enum VisualScale:
    field_quantum | atomic | molecular | cellular | tissue


enum GeometryOrigin:
    measured | simulated | reconstructed | illustrative | unknown


enum EquationUpdateKind:
    state_step | parameter_transition | structural_transition


struct EquationTermSample:
    term_id: str
    symbol: str
    value: f64
    unit_symbol: str
    owner_model_id: str
    invariant len(term_id) > 0
    invariant len(symbol) > 0
    invariant len(unit_symbol) > 0
    invariant len(owner_model_id) > 0


struct EquationStateSample:
    entity_id: str
    model_id: str
    model_version: int
    equation_id: str
    equation_version: int
    parameter_version: int
    update_kind: EquationUpdateKind
    terms: list[EquationTermSample]
    residuals: list[EquationTermSample]
    active_constraints: list[str]
    transition_id: str
    cause: str
    invariant len(entity_id) > 0
    invariant len(model_id) > 0
    invariant model_version > 0
    invariant len(equation_id) > 0
    invariant equation_version > 0
    invariant parameter_version > 0
    invariant len(cause) > 0


struct VisualPrimitiveBinding:
    primitive_id: str
    entity_id: str
    observation_id: str
    source_state_version: int
    scale: VisualScale
    fidelity: FidelityClass
    origin: GeometryOrigin
    source_algorithm: str
    source_parameters: list[str]
    invariant len(primitive_id) > 0
    invariant len(entity_id) > 0
    invariant len(observation_id) > 0
    invariant source_state_version > 0
    invariant len(source_algorithm) > 0


struct VisualObservationEnvelope:
    schema: str
    scenario_id: str
    run_id: str
    observation_id: str
    physical_time_s: f64
    scheduler_tick: int
    state_version: int
    resolution_version: int
    model_version: int
    equation_version: int
    parameter_version: int
    source_frame_age_ms: f64
    bindings: list[VisualPrimitiveBinding]
    equation_states: list[EquationStateSample]
    dropped_frames: int
    interpolation_ratio: f64
    invariant schema == "sema.biological-visual-observation/v1"
    invariant len(scenario_id) > 0
    invariant len(run_id) > 0
    invariant len(observation_id) > 0
    invariant physical_time_s >= 0.0
    invariant scheduler_tick >= 0
    invariant state_version > 0
    invariant resolution_version > 0
    invariant model_version > 0
    invariant equation_version > 0
    invariant parameter_version > 0
    invariant source_frame_age_ms >= 0.0
    invariant dropped_frames >= 0
    invariant interpolation_ratio >= 0.0 and interpolation_ratio <= 1.0


def distinct_binding_ids(bindings: list[VisualPrimitiveBinding]) -> bool !{}:
    mut seen: list[str] = []
    for binding in bindings:
        for primitive_id in seen:
            if primitive_id == binding.primitive_id:
                return false
        seen.append(binding.primitive_id)
    return true


def equations_cover_canonical_bindings(
    bindings: list[VisualPrimitiveBinding],
    equations: list[EquationStateSample],
) -> bool !{}:
    for binding in bindings:
        if binding.fidelity == FidelityClass.canonical:
            mut found = false
            for equation in equations:
                if equation.entity_id == binding.entity_id:
                    found = true
            if not found:
                return false
    return true


def validate_visual_observation(frame: VisualObservationEnvelope) -> bool !{}:
    if not distinct_binding_ids(frame.bindings):
        return false
    for binding in frame.bindings:
        if binding.source_state_version != frame.state_version:
            return false
        if binding.fidelity == FidelityClass.illustrative and binding.origin != GeometryOrigin.illustrative:
            return false
        if binding.fidelity == FidelityClass.unknown and binding.origin != GeometryOrigin.unknown:
            return false
    for equation in frame.equation_states:
        if equation.model_version != frame.model_version:
            return false
        if equation.equation_version != frame.equation_version:
            return false
        if equation.parameter_version != frame.parameter_version:
            return false
    return equations_cover_canonical_bindings(frame.bindings, frame.equation_states)


def unknown_binding(
    primitive_id: str,
    entity_id: str,
    observation_id: str,
    state_version: int,
    scale: VisualScale,
    reason: str,
) -> VisualPrimitiveBinding !{}:
    require len(reason) > 0
    return VisualPrimitiveBinding(
        primitive_id=primitive_id,
        entity_id=entity_id,
        observation_id=observation_id,
        source_state_version=state_version,
        scale=scale,
        fidelity=FidelityClass.unknown,
        origin=GeometryOrigin.unknown,
        source_algorithm=reason,
        source_parameters=[],
    )


enum VisualRepresentation:
    particles | topology_bonds | occupancy_envelope | scalar_volume | segmented_volume


struct SemanticScaleSource:
    source_id: str
    scale: VisualScale
    minimum_length_m: f64
    maximum_length_m: f64
    available: bool
    fidelity: FidelityClass
    origin: GeometryOrigin
    observation_id: str
    representation_ids: list[VisualRepresentation]
    source_algorithm: str
    invariant len(source_id) > 0
    invariant minimum_length_m > 0.0
    invariant maximum_length_m >= minimum_length_m
    invariant len(representation_ids) <= 8
    invariant len(source_algorithm) > 0


struct ViewportQuery:
    query_id: str
    requested_scale: VisualScale
    field_of_view_m: f64
    observation_id: str
    state_version: int
    resolution_version: int
    invariant len(query_id) > 0
    invariant field_of_view_m > 0.0
    invariant len(observation_id) > 0
    invariant state_version >= 0
    invariant resolution_version >= 0


struct SemanticZoomDecision:
    query_id: str
    requested_scale: VisualScale
    rendered_scale: VisualScale
    renderable: bool
    fidelity: FidelityClass
    origin: GeometryOrigin
    source_id: str
    source_observation_id: str
    representation_ids: list[VisualRepresentation]
    reason: str
    invariant len(query_id) > 0
    invariant len(representation_ids) <= 8
    invariant len(reason) > 0


def decide_semantic_zoom(query: ViewportQuery, sources: list[SemanticScaleSource]) -> SemanticZoomDecision !{}:
    for source in sources:
        if source.scale != query.requested_scale:
            continue
        if not source.available:
            return SemanticZoomDecision(query_id=query.query_id, requested_scale=query.requested_scale, rendered_scale=query.requested_scale, renderable=false, fidelity=FidelityClass.unknown, origin=GeometryOrigin.unknown, source_id=source.source_id, source_observation_id="", representation_ids=[], reason="requested scale has no admissible geometry source")
        if query.field_of_view_m < source.minimum_length_m or query.field_of_view_m > source.maximum_length_m:
            return SemanticZoomDecision(query_id=query.query_id, requested_scale=query.requested_scale, rendered_scale=query.requested_scale, renderable=false, fidelity=FidelityClass.unknown, origin=GeometryOrigin.unknown, source_id=source.source_id, source_observation_id=source.observation_id, representation_ids=[], reason="viewport field of view is outside the source scale interval")
        if source.observation_id != query.observation_id:
            return SemanticZoomDecision(query_id=query.query_id, requested_scale=query.requested_scale, rendered_scale=query.requested_scale, renderable=false, fidelity=FidelityClass.unknown, origin=GeometryOrigin.unknown, source_id=source.source_id, source_observation_id=source.observation_id, representation_ids=[], reason="scale source is stale for the current observation")
        if source.fidelity == FidelityClass.unknown or source.origin == GeometryOrigin.unknown or len(source.representation_ids) == 0:
            return SemanticZoomDecision(query_id=query.query_id, requested_scale=query.requested_scale, rendered_scale=query.requested_scale, renderable=false, fidelity=FidelityClass.unknown, origin=GeometryOrigin.unknown, source_id=source.source_id, source_observation_id=source.observation_id, representation_ids=[], reason="scale source lacks explicit fidelity, origin, or representation")
        return SemanticZoomDecision(query_id=query.query_id, requested_scale=query.requested_scale, rendered_scale=source.scale, renderable=true, fidelity=source.fidelity, origin=source.origin, source_id=source.source_id, source_observation_id=source.observation_id, representation_ids=source.representation_ids, reason="requested semantic scale is evidence-bound")
    return SemanticZoomDecision(query_id=query.query_id, requested_scale=query.requested_scale, rendered_scale=query.requested_scale, renderable=false, fidelity=FidelityClass.unknown, origin=GeometryOrigin.unknown, source_id="", source_observation_id="", representation_ids=[], reason="requested scale is absent from the resolution graph")
```

## Reflected API

# `assurance`

Behavioral assurance gates for the multiscale biological-computer contracts.

# `def digest`

```sema
def digest() -> str !{}
```

**Returns** `str`

**Effects** `!{}`

# `def evidence`

```sema
def evidence(id: str, accepted: bool) -> EvidenceRecord !{}
```

**Parameters**

| name | type |
|---|---|
| `id` | `str` |
| `accepted` | `bool` |

**Returns** `EvidenceRecord`

**Effects** `!{}`

# `def alanine_topology`

```sema
def alanine_topology() -> MolecularTopology !{}
```

**Returns** `MolecularTopology`

**Effects** `!{}`

# `def approximation`

```sema
def approximation(valid: bool, maximum_error: f64) -> ApproximationContract !{}
```

**Parameters**

| name | type |
|---|---|
| `valid` | `bool` |
| `maximum_error` | `f64` |

**Returns** `ApproximationContract`

**Effects** `!{}`

# `def coarse_edge`

```sema
def coarse_edge(contract: ApproximationContract) -> ResolutionEdge !{}
```

**Parameters**

| name | type |
|---|---|
| `contract` | `ApproximationContract` |

**Returns** `ResolutionEdge`

**Effects** `!{}`

# `def learned_manifest`

```sema
def learned_manifest(output_unit: str) -> LearnedModelManifest !{}
```

**Parameters**

| name | type |
|---|---|
| `output_unit` | `str` |

**Returns** `LearnedModelManifest`

**Effects** `!{}`

# `def hybrid_term`

```sema
def hybrid_term() -> EquationTermDescriptor !{}
```

**Returns** `EquationTermDescriptor`

**Effects** `!{}`

# `def calibrated_uncertainty`

```sema
def calibrated_uncertainty() -> PredictionUncertainty !{}
```

**Returns** `PredictionUncertainty`

**Effects** `!{}`

# `def assess`

```sema
def assess(manifest: LearnedModelManifest, applicability: ApplicabilityDecision, gate: f64, uncertainty: PredictionUncertainty) -> HybridPrediction !{}
```

**Parameters**

| name | type |
|---|---|
| `manifest` | `LearnedModelManifest` |
| `applicability` | `ApplicabilityDecision` |
| `gate` | `f64` |
| `uncertainty` | `PredictionUncertainty` |

**Returns** `HybridPrediction`

**Effects** `!{}`

# `def search_boundary`

```sema
def search_boundary() -> SearchBoundary !{}
```

**Returns** `SearchBoundary`

**Effects** `!{}`

# `def interaction_candidate`

```sema
def interaction_candidate(compute_units: int) -> CandidateHypothesis !{}
```

**Parameters**

| name | type |
|---|---|
| `compute_units` | `int` |

**Returns** `CandidateHypothesis`

**Effects** `!{}`



# `coarse`

Periodic phi/psi coarse-state mapping with explicit sampling diagnostics.

# `struct CoarseStateResult`

**Fields**

| field | type | descriptor |
|---|---|---|
| `schema` | `str` |  |
| `analysis_id` | `str` |  |
| `config_sha256` | `str` |  |
| `source_frames_sha256` | `str` |  |
| `source_model_sha256` | `str` |  |
| `source_parameter_sha256` | `str` |  |
| `result_sha256` | `str` |  |
| `result_path` | `str` |  |
| `samples` | `int` |  |
| `basin_ids` | `list[str]` |  |
| `counts` | `list[int]` |  |
| `transition_counts` | `list[int]` |  |
| `transitions` | `int` |  |
| `observed_basins` | `int` |  |
| `lag_frames` | `int` |  |
| `pseudocount` | `f64` |  |
| `free_energy_kj_mol` | `list[f64]` |  |
| `effective_samples` | `f64` |  |
| `mapping_validated` | `bool` |  |
| `sampling_converged` | `bool` |  |
| `evidence_class` | `str` |  |

# `bridge coarse_backend`



# `discovery`

Bounded computational-discovery lineage, gates, and honest result classes.

# `enum CandidateKind`

**Variants**

- `molecule`
- `bond`
- `interaction`
- `circuit`
- `equation_change`
- `experiment`

# `enum CandidateStatus`

**Variants**

- `proposed`
- `rejected`
- `admitted`
- `simulated`
- `ranked`
- `blocked`

# `enum CandidateClaim`

**Variants**

- `unseen_in_bounded_search`
- `predicted_interaction`
- `simulated_association`
- `experimentally_supported`
- `clinical`

# `struct SearchBoundary`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `description` | `str` |  |
| `allowed_kinds` | `list[CandidateKind]` |  |
| `max_candidates` | `int` |  |
| `max_rounds` | `int` |  |
| `max_compute_units` | `int` |  |
| `prior_art_sources` | `list[str]` |  |
| `safety_policy_id` | `str` |  |

# `struct DiscoveryBatch`

**Fields**

| field | type | descriptor |
|---|---|---|
| `boundary_id` | `str` |  |
| `round_index` | `int` |  |
| `candidate_ids` | `list[str]` |  |
| `requested_compute_units` | `int` |  |

# `struct CandidateHypothesis`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `parent_ids` | `list[str]` |  |
| `kind` | `CandidateKind` |  |
| `representation_digest` | `str` |  |
| `rationale` | `str` |  |
| `provenance_ids` | `list[str]` |  |
| `prior_art_scope_id` | `str` |  |
| `model_id` | `str` |  |
| `model_version` | `int` |  |
| `equation_graph_id` | `str` |  |
| `equation_version` | `int` |  |
| `uncertainty` | `f64` |  |
| `requested_compute_units` | `int` |  |
| `status` | `CandidateStatus` |  |
| `rejection_reasons` | `list[str]` |  |

# `struct CandidateEvidence`

**Fields**

| field | type | descriptor |
|---|---|---|
| `candidate_id` | `str` |  |
| `observation_ids` | `list[str]` |  |
| `oracle_evidence_ids` | `list[str]` |  |
| `prior_art_evidence_ids` | `list[str]` |  |
| `objective_names` | `list[str]` |  |
| `objective_values` | `list[f64]` |  |
| `uncertainty` | `f64` |  |
| `information_gain` | `f64` |  |
| `claim` | `CandidateClaim` |  |
| `status` | `CandidateStatus` |  |

# `def within_boundary`

```sema
def within_boundary(candidate: CandidateHypothesis, boundary: SearchBoundary) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `candidate` | `CandidateHypothesis` |
| `boundary` | `SearchBoundary` |

**Returns** `bool`

**Effects** `!{}`

# `def validate_discovery_batch`

```sema
def validate_discovery_batch(batch: DiscoveryBatch, candidates: list[CandidateHypothesis], boundary: SearchBoundary) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `batch` | `DiscoveryBatch` |
| `candidates` | `list[CandidateHypothesis]` |
| `boundary` | `SearchBoundary` |

**Returns** `bool`

**Effects** `!{}`

# `def reject_candidate`

```sema
def reject_candidate(candidate: CandidateHypothesis, reason: str) -> CandidateHypothesis !{}
```

**Parameters**

| name | type |
|---|---|
| `candidate` | `CandidateHypothesis` |
| `reason` | `str` |

**Returns** `CandidateHypothesis`

**Effects** `!{}`

# `def admit_candidate`

```sema
def admit_candidate(candidate: CandidateHypothesis, boundary: SearchBoundary, chemistry_valid: bool, topology_valid: bool, applicability_valid: bool, evidence_valid: bool, safety_valid: bool) -> CandidateHypothesis !{}
```

**Parameters**

| name | type |
|---|---|
| `candidate` | `CandidateHypothesis` |
| `boundary` | `SearchBoundary` |
| `chemistry_valid` | `bool` |
| `topology_valid` | `bool` |
| `applicability_valid` | `bool` |
| `evidence_valid` | `bool` |
| `safety_valid` | `bool` |

**Returns** `CandidateHypothesis`

**Effects** `!{}`

# `def may_report_claim`

```sema
def may_report_claim(evidence: CandidateEvidence) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `evidence` | `CandidateEvidence` |

**Returns** `bool`

**Effects** `!{}`



# `domain`

Typed physical identities, topology, backend profiles, observations, and phase evidence.

# `enum PhaseState`

**Variants**

- `not_started`
- `implemented_unvalidated`
- `validated`
- `blocked`

# `enum EntityKind`

**Variants**

- `particle`
- `atom`
- `residue`
- `molecule`
- `ensemble`
- `coarse_state`
- `field`
- `membrane`
- `organelle`
- `cell`
- `tissue`

# `enum ModelScale`

**Variants**

- `quantum`
- `atomistic`
- `coarse`
- `mesoscopic`
- `network`
- `cellular`
- `tissue`

# `enum ResultClass`

**Variants**

- `validated`
- `calibrated`
- `exploratory`
- `unknown`
- `invalid`
- `failed`

# `enum ReplayClass`

**Variants**

- `exact`
- `deterministic_tolerance`
- `statistical`
- `unavailable`

# `enum EvidenceKind`

**Variants**

- `computational`
- `structural`
- `ensemble`
- `experimental`
- `performance`
- `negative`

# `struct Vector3`

**Fields**

| field | type | descriptor |
|---|---|---|
| `x` | `f64` |  |
| `y` | `f64` |  |
| `z` | `f64` |  |

# `struct Atom`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `index` | `int` |  |
| `element` | `str` |  |
| `residue` | `str` |  |
| `mass_da` | `f64` |  |
| `charge_e` | `f64` |  |
| `position_nm` | `Vector3` |  |

# `struct Bond`

**Fields**

| field | type | descriptor |
|---|---|---|
| `left_index` | `int` |  |
| `right_index` | `int` |  |
| `order` | `int` |  |

# `struct PeriodicBox`

**Fields**

| field | type | descriptor |
|---|---|---|
| `x_nm` | `f64` |  |
| `y_nm` | `f64` |  |
| `z_nm` | `f64` |  |

# `struct MolecularTopology`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `atoms` | `list[Atom]` |  |
| `bonds` | `list[Bond]` |  |
| `box` | `PeriodicBox` |  |
| `source_sha256` | `str` |  |

# `struct BackendProfile`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `engine` | `str` |  |
| `version` | `str` |  |
| `platform` | `str` |  |
| `precision` | `str` |  |
| `properties` | `list[str]` |  |
| `artifact_sha256` | `str` |  |
| `replay` | `ReplayClass` |  |

# `struct EvidenceRecord`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `kind` | `EvidenceKind` |  |
| `source` | `str` |  |
| `summary` | `str` |  |
| `artifact_sha256` | `str` |  |
| `observed_at_s` | `f64` |  |
| `accepted` | `bool` |  |

# `struct InteractionTerm`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `family` | `str` |  |
| `owner_model_id` | `str` |  |
| `active` | `bool` |  |
| `target_observable` | `str` |  |
| `evidence_ids` | `list[str]` |  |

# `struct ObservationFrame`

**Fields**

| field | type | descriptor |
|---|---|---|
| `schema` | `str` |  |
| `run_id` | `str` |  |
| `state_version` | `int` |  |
| `step` | `int` |  |
| `physical_time_ps` | `f64` |  |
| `potential_energy_kj_mol` | `f64` |  |
| `kinetic_energy_kj_mol` | `f64` |  |
| `max_force_kj_mol_nm` | `f64` |  |
| `phi_rad` | `f64` |  |
| `psi_rad` | `f64` |  |
| `backend_profile_id` | `str` |  |
| `evidence_ids` | `list[str]` |  |

# `struct PhaseEvidence`

**Fields**

| field | type | descriptor |
|---|---|---|
| `phase` | `int` |  |
| `state` | `PhaseState` |  |
| `profile_id` | `str` |  |
| `positive_evidence` | `list[str]` |  |
| `negative_evidence` | `list[str]` |  |
| `blockers` | `list[str]` |  |

# `def distinct_atom_ids`

```sema
def distinct_atom_ids(atoms: list[Atom]) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `atoms` | `list[Atom]` |

**Returns** `bool`

**Effects** `!{}`

# `def bonds_reference_atoms`

```sema
def bonds_reference_atoms(topology: MolecularTopology) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `topology` | `MolecularTopology` |

**Returns** `bool`

**Effects** `!{}`

# `def topology_valid`

```sema
def topology_valid(topology: MolecularTopology) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `topology` | `MolecularTopology` |

**Returns** `bool`

**Effects** `!{}`

# `def interaction_ownership_valid`

```sema
def interaction_ownership_valid(terms: list[InteractionTerm]) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `terms` | `list[InteractionTerm]` |

**Returns** `bool`

**Effects** `!{}`

# `def phase_validated`

```sema
def phase_validated(phase: PhaseEvidence) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `phase` | `PhaseEvidence` |

**Returns** `bool`

**Effects** `!{}`

# `def blocked_phase`

```sema
def blocked_phase(phase: int, profile_id: str, reason: str) -> PhaseEvidence !{}
```

**Parameters**

| name | type |
|---|---|
| `phase` | `int` |
| `profile_id` | `str` |
| `reason` | `str` |

**Returns** `PhaseEvidence`

**Effects** `!{}`



# `ensemble`

Independent stochastic replica evidence with explicit uncertainty and replay class.

# `struct EnsembleResult`

**Fields**

| field | type | descriptor |
|---|---|---|
| `schema` | `str` |  |
| `ensemble_id` | `str` |  |
| `config_sha256` | `str` |  |
| `coarse_config_sha256` | `str` |  |
| `benchmark_config_sha256` | `str` |  |
| `source_model_sha256` | `str` |  |
| `result_sha256` | `str` |  |
| `result_path` | `str` |  |
| `platform` | `str` |  |
| `replay_class` | `str` |  |
| `evidence_class` | `str` |  |
| `replicas` | `int` |  |
| `samples_per_replica` | `int` |  |
| `seeds` | `list[int]` |  |
| `initial_state_sha256` | `list[str]` |  |
| `distinct_initial_states` | `int` |  |
| `basin_ids` | `list[str]` |  |
| `occupancy_mean` | `list[f64]` |  |
| `occupancy_sem` | `list[f64]` |  |
| `transition_counts` | `list[int]` |  |
| `transitions` | `int` |  |
| `observed_basins` | `int` |  |
| `free_energy_mean_kj_mol` | `list[f64]` |  |
| `free_energy_sem_kj_mol` | `list[f64]` |  |
| `effective_samples` | `f64` |  |
| `rhat_defined` | `bool` |  |
| `rhat_max` | `f64` |  |
| `converged` | `bool` |  |

# `bridge ensemble_backend`



# `mace`

Pinned MACE-MP technical adapter with independent direct parity.

# `struct MaceProfileResult`

**Fields**

| field | type | descriptor |
|---|---|---|
| `schema` | `str` |  |
| `profile_id` | `str` |  |
| `platform` | `str` |  |
| `device` | `str` |  |
| `default_dtype` | `str` |  |
| `mace_torch_version` | `str` |  |
| `torch_version` | `str` |  |
| `checkpoint_url` | `str` |  |
| `checkpoint_sha256` | `str` |  |
| `checkpoint_bytes` | `int` |  |
| `checkpoint_license` | `str` |  |
| `training_domain` | `str` |  |
| `provenance_sha256` | `str` |  |
| `config_sha256` | `str` |  |
| `system_sha256` | `str` |  |
| `result_sha256` | `str` |  |
| `result_path` | `str` |  |
| `direct_oracle_file_sha256` | `str` |  |
| `direct_oracle_result_sha256` | `str` |  |
| `atoms` | `int` |  |
| `base_energy_ev` | `f64` |  |
| `displaced_energy_ev` | `f64` |  |
| `ablation_energy_delta_ev` | `f64` |  |
| `max_force_ev_per_angstrom` | `f64` |  |
| `finite_difference_force_residual_ev_per_angstrom` | `f64` |  |
| `translation_energy_residual_ev` | `f64` |  |
| `translation_force_residual_ev_per_angstrom` | `f64` |  |
| `direct_energy_residual_ev` | `f64` |  |
| `direct_force_residual_ev_per_angstrom` | `f64` |  |
| `finite_difference_pass` | `bool` |  |
| `translation_pass` | `bool` |  |
| `ablation_pass` | `bool` |  |
| `direct_parity_pass` | `bool` |  |
| `technical_pass` | `bool` |  |
| `reference_kind` | `str` |  |
| `replay_class` | `str` |  |
| `domain_status` | `str` |  |
| `uncertainty_available` | `bool` |  |
| `molecular_validated` | `bool` |  |
| `evidence_class` | `str` |  |

# `bridge mace_backend`



# `main`

Executable OpenMM vertical with a synchronized non-authoritative Rerun projection.

# `def main`

```sema
def main() -> None !{ffi.call}
```

**Returns** `None`

**Effects** `!{ffi.call}`



# `models`

Typed symbolic, learned, and hybrid equation terms with fail-closed evidence gates.

# `enum TermImplementation`

**Variants**

- `symbolic`
- `learned`
- `hybrid`

# `enum LearnedRole`

**Variants**

- `energy`
- `force`
- `rate`
- `transition_probability`
- `structure_proposal`
- `closure`
- `parameter`

# `enum ApplicabilityDecision`

**Variants**

- `applicable`
- `out_of_domain`
- `unknown`

# `enum PredictionStatus`

**Variants**

- `proposed`
- `admissible`
- `blocked`

# `struct LearnedModelManifest`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `family` | `str` |  |
| `version` | `str` |  |
| `role` | `LearnedRole` |  |
| `architecture_sha256` | `str` |  |
| `weights_sha256` | `str` |  |
| `training_data_sha256` | `str` |  |
| `validation_data_sha256` | `str` |  |
| `license_id` | `str` |  |
| `preprocessing` | `str` |  |
| `input_units` | `list[str]` |  |
| `output_unit` | `str` |  |
| `chemical_domain` | `str` |  |
| `thermodynamic_domain` | `str` |  |
| `symmetry_contract` | `str` |  |
| `calibration_method` | `str` |  |
| `uncertainty_method` | `str` |  |
| `ood_method` | `str` |  |
| `backend_profile_id` | `str` |  |
| `evidence_ids` | `list[str]` |  |
| `validated` | `bool` |  |

# `struct EquationTermDescriptor`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `owner_model_id` | `str` |  |
| `implementation` | `TermImplementation` |  |
| `role` | `LearnedRole` |  |
| `input_units` | `list[str]` |  |
| `output_unit` | `str` |  |
| `symbolic_expression` | `str` |  |
| `learned_model_id` | `str` |  |
| `combination_rule` | `str` |  |
| `authoritative_outputs` | `list[str]` |  |

# `struct PredictionUncertainty`

**Fields**

| field | type | descriptor |
|---|---|---|
| `aleatoric` | `f64` |  |
| `epistemic` | `f64` |  |
| `lower` | `f64` |  |
| `upper` | `f64` |  |
| `coverage` | `f64` |  |
| `calibrated` | `bool` |  |

# `struct HybridPrediction`

**Fields**

| field | type | descriptor |
|---|---|---|
| `term_id` | `str` |  |
| `manifest_id` | `str` |  |
| `symbolic_value` | `f64` |  |
| `learned_value` | `f64` |  |
| `gate` | `f64` |  |
| `combined_value` | `f64` |  |
| `output_unit` | `str` |  |
| `uncertainty` | `PredictionUncertainty` |  |
| `applicability` | `ApplicabilityDecision` |  |
| `ood_score` | `f64` |  |
| `symbolic_residual` | `f64` |  |
| `evidence_ids` | `list[str]` |  |
| `status` | `PredictionStatus` |  |
| `reason` | `str` |  |

# `def additive_hybrid_value`

```sema
def additive_hybrid_value(symbolic_value: f64, learned_correction: f64, gate: f64) -> f64 !{}
```

**Parameters**

| name | type |
|---|---|
| `symbolic_value` | `f64` |
| `learned_correction` | `f64` |
| `gate` | `f64` |

**Returns** `f64`

**Effects** `!{}`

# `def manifest_qualified`

```sema
def manifest_qualified(manifest: LearnedModelManifest) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `manifest` | `LearnedModelManifest` |

**Returns** `bool`

**Effects** `!{}`

# `def term_matches_manifest`

```sema
def term_matches_manifest(term: EquationTermDescriptor, manifest: LearnedModelManifest) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `term` | `EquationTermDescriptor` |
| `manifest` | `LearnedModelManifest` |

**Returns** `bool`

**Effects** `!{}`

# `def term_descriptor_valid`

```sema
def term_descriptor_valid(term: EquationTermDescriptor) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `term` | `EquationTermDescriptor` |

**Returns** `bool`

**Effects** `!{}`

# `def assess_hybrid_prediction`

```sema
def assess_hybrid_prediction(term: EquationTermDescriptor, manifest: LearnedModelManifest, symbolic_value: f64, learned_value: f64, gate: f64, uncertainty: PredictionUncertainty, applicability: ApplicabilityDecision, ood_score: f64, symbolic_residual: f64, maximum_uncertainty: f64, maximum_residual: f64, evidence_ids: list[str]) -> HybridPrediction !{}
```

**Parameters**

| name | type |
|---|---|
| `term` | `EquationTermDescriptor` |
| `manifest` | `LearnedModelManifest` |
| `symbolic_value` | `f64` |
| `learned_value` | `f64` |
| `gate` | `f64` |
| `uncertainty` | `PredictionUncertainty` |
| `applicability` | `ApplicabilityDecision` |
| `ood_score` | `f64` |
| `symbolic_residual` | `f64` |
| `maximum_uncertainty` | `f64` |
| `maximum_residual` | `f64` |
| `evidence_ids` | `list[str]` |

**Returns** `HybridPrediction`

**Effects** `!{}`

# `def prediction_admissible`

```sema
def prediction_admissible(prediction: HybridPrediction) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `prediction` | `HybridPrediction` |

**Returns** `bool`

**Effects** `!{}`



# `openmm`

Pinned OpenMM bridge contracts for the first scientific vertical.

# `struct BackendProbe`

**Fields**

| field | type | descriptor |
|---|---|---|
| `available` | `bool` |  |
| `engine` | `str` |  |
| `version` | `str` |  |
| `platforms` | `list[str]` |  |
| `detail` | `str` |  |

# `struct OpenMMRun`

**Fields**

| field | type | descriptor |
|---|---|---|
| `schema` | `str` |  |
| `benchmark_id` | `str` |  |
| `profile_id` | `str` |  |
| `engine_version` | `str` |  |
| `platform` | `str` |  |
| `platform_properties` | `list[str]` |  |
| `config_sha256` | `str` |  |
| `input_sha256` | `str` |  |
| `system_sha256` | `str` |  |
| `atom_count` | `int` |  |
| `bond_count` | `int` |  |
| `steps` | `int` |  |
| `frames` | `int` |  |
| `initial_potential_energy_kj_mol` | `f64` |  |
| `initial_max_force_kj_mol_nm` | `f64` |  |
| `initial_force_sha256` | `str` |  |
| `minimized_potential_energy_kj_mol` | `f64` |  |
| `minimized_max_force_kj_mol_nm` | `f64` |  |
| `minimized_force_sha256` | `str` |  |
| `nve_initial_total_energy_kj_mol` | `f64` |  |
| `nve_final_total_energy_kj_mol` | `f64` |  |
| `nve_drift_kj_mol` | `f64` |  |
| `frames_sha256` | `str` |  |
| `state_arrays_sha256` | `str` |  |
| `frames_path` | `str` |  |
| `initial_forces_path` | `str` |  |
| `minimized_forces_path` | `str` |  |
| `result_sha256` | `str` |  |

# `bridge openmm_adapter`

# `bridge openmm_backend`



# `profiles`

Honest contracts for QM/MM, mesoscopic, cellular, and performance phases.

# `struct QmMmPartition`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `qm_atom_indices` | `list[int]` |  |
| `mm_atom_indices` | `list[int]` |  |
| `boundary_atom_indices` | `list[int]` |  |
| `total_charge_e` | `int` |  |
| `spin_multiplicity` | `int` |  |
| `embedding` | `str` |  |
| `backend_profile_id` | `str` |  |

# `struct ParameterizationEdge`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `source_model_id` | `str` |  |
| `target_model_id` | `str` |  |
| `parameter_names` | `list[str]` |  |
| `values` | `list[f64]` |  |
| `uncertainties` | `list[f64]` |  |
| `units` | `list[str]` |  |
| `evidence_ids` | `list[str]` |  |

# `struct PlatformBenchmark`

**Fields**

| field | type | descriptor |
|---|---|---|
| `profile_id` | `str` |  |
| `hardware` | `str` |  |
| `operating_system` | `str` |  |
| `backend` | `str` |  |
| `precision` | `str` |  |
| `model_digest` | `str` |  |
| `tolerance_profile` | `str` |  |
| `simulated_ns_per_day` | `f64` |  |
| `p50_step_ms` | `f64` |  |
| `p95_step_ms` | `f64` |  |
| `resident_memory_bytes` | `int` |  |
| `transfer_bytes` | `int` |  |
| `observable_error` | `f64` |  |
| `evidence_ids` | `list[str]` |  |

# `enum NativeKernelKind`

**Variants**

- `sema_aot`
- `rust_native`
- `c_abi`
- `cpp_abi`
- `ecosystem_bridge`

# `enum AcceleratorKind`

**Variants**

- `cpu`
- `apple_metal`
- `apple_mps`
- `mlx`
- `cuda`
- `hip`
- `webgl2`
- `webgpu`

# `struct KernelDemand`

**Fields**

| field | type | descriptor |
|---|---|---|
| `operation` | `str` |  |
| `precision` | `str` |  |
| `tolerance_profile` | `str` |  |
| `minimum_throughput_per_s` | `f64` |  |
| `maximum_p95_ms` | `f64` |  |
| `maximum_observable_error` | `f64` |  |
| `maximum_resident_memory_bytes` | `int` |  |

# `struct NativeAccelerationProfile`

**Fields**

| field | type | descriptor |
|---|---|---|
| `profile_id` | `str` |  |
| `kernel_id` | `str` |  |
| `native_kind` | `NativeKernelKind` |  |
| `accelerator` | `AcceleratorKind` |  |
| `device_name` | `str` |  |
| `precision` | `str` |  |
| `tolerance_profile` | `str` |  |
| `available` | `bool` |  |
| `qualified` | `bool` |  |
| `zero_copy` | `bool` |  |
| `unified_memory` | `bool` |  |
| `supported_operations` | `list[str]` |  |
| `measured_throughput_per_s` | `f64` |  |
| `measured_p95_ms` | `f64` |  |
| `observable_error` | `f64` |  |
| `resident_memory_bytes` | `int` |  |
| `host_device_transfer_bytes` | `int` |  |
| `artifact_sha256` | `str` |  |
| `model_sha256` | `str` |  |
| `oracle_evidence_ids` | `list[str]` |  |
| `benchmark_evidence_ids` | `list[str]` |  |

# `struct AccelerationDecision`

**Fields**

| field | type | descriptor |
|---|---|---|
| `selected` | `bool` |  |
| `profile_id` | `str` |  |
| `native_kind` | `NativeKernelKind` |  |
| `accelerator` | `AcceleratorKind` |  |
| `zero_copy` | `bool` |  |
| `reason` | `str` |  |

# `def operation_supported`

```sema
def operation_supported(operation: str, supported_operations: list[str]) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `operation` | `str` |
| `supported_operations` | `list[str]` |

**Returns** `bool`

**Effects** `!{}`

# `def acceleration_priority`

```sema
def acceleration_priority(accelerator: AcceleratorKind) -> int !{}
```

**Parameters**

| name | type |
|---|---|
| `accelerator` | `AcceleratorKind` |

**Returns** `int`

**Effects** `!{}`

# `def acceleration_profile_eligible`

```sema
def acceleration_profile_eligible(profile: NativeAccelerationProfile, demand: KernelDemand) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `profile` | `NativeAccelerationProfile` |
| `demand` | `KernelDemand` |

**Returns** `bool`

**Effects** `!{}`

# `def select_native_acceleration`

```sema
def select_native_acceleration(demand: KernelDemand, profiles: list[NativeAccelerationProfile]) -> AccelerationDecision !{}
```

**Parameters**

| name | type |
|---|---|
| `demand` | `KernelDemand` |
| `profiles` | `list[NativeAccelerationProfile]` |

**Returns** `AccelerationDecision`

**Effects** `!{}`

# `def indices_unique`

```sema
def indices_unique(values: list[int]) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `values` | `list[int]` |

**Returns** `bool`

**Effects** `!{}`

# `def lists_disjoint`

```sema
def lists_disjoint(left_values: list[int], right_values: list[int]) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `left_values` | `list[int]` |
| `right_values` | `list[int]` |

**Returns** `bool`

**Effects** `!{}`

# `def qmmm_partition_valid`

```sema
def qmmm_partition_valid(partition: QmMmPartition, atom_count: int) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `partition` | `QmMmPartition` |
| `atom_count` | `int` |

**Returns** `bool`

**Effects** `!{}`

# `def parameterization_valid`

```sema
def parameterization_valid(edge: ParameterizationEdge) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `edge` | `ParameterizationEdge` |

**Returns** `bool`

**Effects** `!{}`

# `def benchmark_comparable`

```sema
def benchmark_comparable(reference: PlatformBenchmark, candidate: PlatformBenchmark) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `reference` | `PlatformBenchmark` |
| `candidate` | `PlatformBenchmark` |

**Returns** `bool`

**Effects** `!{}`

# `def unavailable_phase`

```sema
def unavailable_phase(phase: int, profile_id: str, backend: str) -> PhaseEvidence !{}
```

**Parameters**

| name | type |
|---|---|
| `phase` | `int` |
| `profile_id` | `str` |
| `backend` | `str` |

**Returns** `PhaseEvidence`

**Effects** `!{}`



# `rare_event`

Bounded well-tempered metadynamics with an exact symmetry reference.

# `struct RareEventResult`

**Fields**

| field | type | descriptor |
|---|---|---|
| `schema` | `str` |  |
| `benchmark_id` | `str` |  |
| `method` | `str` |  |
| `method_reference_doi` | `str` |  |
| `engine` | `str` |  |
| `engine_version` | `str` |  |
| `platform` | `str` |  |
| `config_sha256` | `str` |  |
| `system_sha256` | `str` |  |
| `result_sha256` | `str` |  |
| `result_path` | `str` |  |
| `replay_class` | `str` |  |
| `reference_replay_class` | `str` |  |
| `evidence_class` | `str` |  |
| `replicas` | `int` |  |
| `grid_min_nm` | `f64` |  |
| `grid_max_nm` | `f64` |  |
| `grid_width` | `int` |  |
| `free_energy_mean_kj_mol` | `list[f64]` |  |
| `free_energy_sem_kj_mol` | `list[f64]` |  |
| `left_population_mean` | `f64` |  |
| `left_population_sem` | `f64` |  |
| `free_energy_difference_mean_kj_mol` | `f64` |  |
| `free_energy_difference_sem_kj_mol` | `f64` |  |
| `min_transitions` | `int` |  |
| `reference_left_population` | `f64` |  |
| `reference_free_energy_difference_kj_mol` | `f64` |  |
| `converged` | `bool` |  |

# `bridge rare_event_backend`



# `rerun`

Non-authoritative Rerun recording projection for canonical molecular frames.

# `struct RerunRecording`

**Fields**

| field | type | descriptor |
|---|---|---|
| `schema` | `str` |  |
| `path` | `str` |  |
| `frames` | `int` |  |
| `bytes` | `int` |  |
| `sha256` | `str` |  |
| `source_frames_sha256` | `str` |  |
| `source_result_sha256` | `str` |  |
| `coarse_result_sha256` | `str` |  |
| `ensemble_result_sha256` | `str` |  |
| `ensemble_sampling_converged` | `bool` |  |
| `rare_event_result_sha256` | `str` |  |
| `rare_event_technical_converged` | `bool` |  |
| `mace_result_sha256` | `str` |  |
| `mace_technical_pass` | `bool` |  |
| `mace_uncertainty_available` | `bool` |  |
| `mace_molecular_validated` | `bool` |  |
| `model_sha256` | `str` |  |
| `parameter_sha256` | `str` |  |
| `equation_terms` | `int` |  |

# `bridge rerun_projection`



# `resolution`

Approximation, negligibility, resolution-graph, and transactional transition contracts.

# `enum EdgeKind`

**Variants**

- `compose`
- `couple`
- `refine`
- `coarsen`
- `restrict`
- `prolong`
- `observe`
- `parameterize`

# `enum TransitionState`

**Variants**

- `requested`
- `prepared`
- `validated`
- `committed`
- `blocked`

# `struct ApproximationContract`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `source_model_id` | `str` |  |
| `target_model_id` | `str` |  |
| `transform` | `str` |  |
| `preserved_observables` | `list[str]` |  |
| `marginalized_degrees` | `list[str]` |  |
| `calibration_domain` | `str` |  |
| `maximum_error` | `f64` |  |
| `refine_threshold` | `f64` |  |
| `evidence_ids` | `list[str]` |  |
| `valid` | `bool` |  |

# `struct NegligibilityCertificate`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `interaction_family` | `str` |  |
| `target_observable` | `str` |  |
| `comparison_scale` | `str` |  |
| `upper_bound_ratio` | `f64` |  |
| `error_floor_ratio` | `f64` |  |
| `activation_condition` | `str` |  |
| `evidence_ids` | `list[str]` |  |
| `valid` | `bool` |  |

# `struct ResolutionNode`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `scale` | `ModelScale` |  |
| `model_version` | `str` |  |
| `resolved_degrees` | `list[str]` |  |
| `target_observables` | `list[str]` |  |
| `active` | `bool` |  |

# `struct ResolutionEdge`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `kind` | `EdgeKind` |  |
| `source_node_id` | `str` |  |
| `target_node_id` | `str` |  |
| `approximation` | `ApproximationContract` |  |
| `restriction` | `str` |  |
| `prolongation` | `str` |  |
| `checkpoint_only` | `bool` |  |

# `struct TransitionRecord`

**Fields**

| field | type | descriptor |
|---|---|---|
| `sequence` | `int` |  |
| `edge_id` | `str` |  |
| `from_state_version` | `int` |  |
| `to_state_version` | `int` |  |
| `state` | `TransitionState` |  |
| `reason` | `str` |  |
| `evidence_ids` | `list[str]` |  |
| `lost_information` | `list[str]` |  |
| `occurred_at_s` | `f64` |  |

# `def approximation_valid`

```sema
def approximation_valid(contract: ApproximationContract) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `contract` | `ApproximationContract` |

**Returns** `bool`

**Effects** `!{}`

# `def negligibility_valid`

```sema
def negligibility_valid(certificate: NegligibilityCertificate) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `certificate` | `NegligibilityCertificate` |

**Returns** `bool`

**Effects** `!{}`

# `def edge_valid`

```sema
def edge_valid(edge: ResolutionEdge) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `edge` | `ResolutionEdge` |

**Returns** `bool`

**Effects** `!{}`

# `def prepare_transition`

```sema
def prepare_transition(sequence: int, edge: ResolutionEdge, state_version: int, occurred_at_s: f64) -> TransitionRecord !{}
```

**Parameters**

| name | type |
|---|---|
| `sequence` | `int` |
| `edge` | `ResolutionEdge` |
| `state_version` | `int` |
| `occurred_at_s` | `f64` |

**Returns** `TransitionRecord`

**Effects** `!{}`

# `def validate_transition`

```sema
def validate_transition(record: TransitionRecord, evidence: list[EvidenceRecord], observable_error: f64, threshold: f64) -> TransitionRecord !{}
```

**Parameters**

| name | type |
|---|---|
| `record` | `TransitionRecord` |
| `evidence` | `list[EvidenceRecord]` |
| `observable_error` | `f64` |
| `threshold` | `f64` |

**Returns** `TransitionRecord`

**Effects** `!{}`

# `def commit_transition`

```sema
def commit_transition(record: TransitionRecord) -> TransitionRecord !{}
```

**Parameters**

| name | type |
|---|---|
| `record` | `TransitionRecord` |

**Returns** `TransitionRecord`

**Effects** `!{}`



# `statistics`

Bounded ensemble diagnostics, coarse-state comparison, and PMF correction algebra.

# `struct BasinPopulations`

**Fields**

| field | type | descriptor |
|---|---|---|
| `alpha` | `f64` |  |
| `beta` | `f64` |  |
| `other` | `f64` |  |
| `samples` | `int` |  |

# `struct EnsembleDiagnostics`

**Fields**

| field | type | descriptor |
|---|---|---|
| `samples` | `int` |  |
| `replicas` | `int` |  |
| `mean` | `f64` |  |
| `variance` | `f64` |  |
| `lag1_autocorrelation` | `f64` |  |
| `effective_sample_size` | `f64` |  |
| `converged` | `bool` |  |

# `struct DistributionComparison`

**Fields**

| field | type | descriptor |
|---|---|---|
| `total_variation` | `f64` |  |
| `threshold` | `f64` |  |
| `passed` | `bool` |  |

# `struct PmfCorrections`

**Fields**

| field | type | descriptor |
|---|---|---|
| `restraint_kj_mol` | `f64` |  |
| `jacobian_kj_mol` | `f64` |  |
| `finite_box_kj_mol` | `f64` |  |
| `standard_state_kj_mol` | `f64` |  |

# `struct PmfResult`

**Fields**

| field | type | descriptor |
|---|---|---|
| `raw_delta_g_kj_mol` | `f64` |  |
| `corrected_delta_g_kj_mol` | `f64` |  |
| `corrections` | `PmfCorrections` |  |
| `window_overlap_min` | `f64` |  |
| `effective_sample_size` | `f64` |  |
| `replicas` | `int` |  |
| `converged` | `bool` |  |
| `validated` | `bool` |  |

# `def basin_populations`

```sema
def basin_populations(phi_values: list[f64], psi_values: list[f64]) -> BasinPopulations !{}
```

**Parameters**

| name | type |
|---|---|
| `phi_values` | `list[f64]` |
| `psi_values` | `list[f64]` |

**Returns** `BasinPopulations`

**Effects** `!{}`

# `def compare_populations`

```sema
def compare_populations(fine: BasinPopulations, coarse: BasinPopulations, threshold: f64) -> DistributionComparison !{}
```

**Parameters**

| name | type |
|---|---|
| `fine` | `BasinPopulations` |
| `coarse` | `BasinPopulations` |
| `threshold` | `f64` |

**Returns** `DistributionComparison`

**Effects** `!{}`

# `def sample_mean`

```sema
def sample_mean(values: list[f64]) -> f64 !{}
```

**Parameters**

| name | type |
|---|---|
| `values` | `list[f64]` |

**Returns** `f64`

**Effects** `!{}`

# `def sample_variance`

```sema
def sample_variance(values: list[f64], average: f64) -> f64 !{}
```

**Parameters**

| name | type |
|---|---|
| `values` | `list[f64]` |
| `average` | `f64` |

**Returns** `f64`

**Effects** `!{}`

# `def lag1_autocorrelation`

```sema
def lag1_autocorrelation(values: list[f64], average: f64, variance: f64) -> f64 !{}
```

**Parameters**

| name | type |
|---|---|
| `values` | `list[f64]` |
| `average` | `f64` |
| `variance` | `f64` |

**Returns** `f64`

**Effects** `!{}`

# `def effective_sample_size`

```sema
def effective_sample_size(samples: int, autocorrelation: f64) -> f64 !{}
```

**Parameters**

| name | type |
|---|---|
| `samples` | `int` |
| `autocorrelation` | `f64` |

**Returns** `f64`

**Effects** `!{}`

# `def diagnose_ensemble`

```sema
def diagnose_ensemble(values: list[f64], replicas: int, minimum_effective_samples: f64) -> EnsembleDiagnostics !{}
```

**Parameters**

| name | type |
|---|---|
| `values` | `list[f64]` |
| `replicas` | `int` |
| `minimum_effective_samples` | `f64` |

**Returns** `EnsembleDiagnostics`

**Effects** `!{}`

# `def probability_free_energy`

```sema
def probability_free_energy(probability: f64, temperature_k: f64) -> f64 !{}
```

**Parameters**

| name | type |
|---|---|
| `probability` | `f64` |
| `temperature_k` | `f64` |

**Returns** `f64`

**Effects** `!{}`

# `def corrected_pmf`

```sema
def corrected_pmf(raw_delta_g_kj_mol: f64, corrections: PmfCorrections, window_overlap_min: f64, effective_samples: f64, replicas: int, converged: bool) -> PmfResult !{}
```

**Parameters**

| name | type |
|---|---|
| `raw_delta_g_kj_mol` | `f64` |
| `corrections` | `PmfCorrections` |
| `window_overlap_min` | `f64` |
| `effective_samples` | `f64` |
| `replicas` | `int` |
| `converged` | `bool` |

**Returns** `PmfResult`

**Effects** `!{}`



# `viewer`

Typed Sema membrane for the bounded multiscale viewer scene exporter.

# `struct ViewerSceneArtifact`

**Fields**

| field | type | descriptor |
|---|---|---|
| `schema` | `str` |  |
| `path` | `str` |  |
| `bytes` | `int` |  |
| `scene_sha256` | `str` |  |
| `file_sha256` | `str` |  |
| `source_result_sha256` | `str` |  |
| `source_frames_sha256` | `str` |  |
| `atoms` | `int` |  |
| `bonds` | `int` |  |
| `frames` | `int` |  |

# `bridge viewer_backend`



# `visualization`

Non-authoritative multiscale visual bindings and live equation-frame contracts.

# `enum FidelityClass`

**Variants**

- `canonical`
- `derived`
- `interpolated`
- `illustrative`
- `unknown`

# `enum VisualScale`

**Variants**

- `field_quantum`
- `atomic`
- `molecular`
- `cellular`
- `tissue`

# `enum GeometryOrigin`

**Variants**

- `measured`
- `simulated`
- `reconstructed`
- `illustrative`
- `unknown`

# `enum EquationUpdateKind`

**Variants**

- `state_step`
- `parameter_transition`
- `structural_transition`

# `struct EquationTermSample`

**Fields**

| field | type | descriptor |
|---|---|---|
| `term_id` | `str` |  |
| `symbol` | `str` |  |
| `value` | `f64` |  |
| `unit_symbol` | `str` |  |
| `owner_model_id` | `str` |  |

# `struct EquationStateSample`

**Fields**

| field | type | descriptor |
|---|---|---|
| `entity_id` | `str` |  |
| `model_id` | `str` |  |
| `model_version` | `int` |  |
| `equation_id` | `str` |  |
| `equation_version` | `int` |  |
| `parameter_version` | `int` |  |
| `update_kind` | `EquationUpdateKind` |  |
| `terms` | `list[EquationTermSample]` |  |
| `residuals` | `list[EquationTermSample]` |  |
| `active_constraints` | `list[str]` |  |
| `transition_id` | `str` |  |
| `cause` | `str` |  |

# `struct VisualPrimitiveBinding`

**Fields**

| field | type | descriptor |
|---|---|---|
| `primitive_id` | `str` |  |
| `entity_id` | `str` |  |
| `observation_id` | `str` |  |
| `source_state_version` | `int` |  |
| `scale` | `VisualScale` |  |
| `fidelity` | `FidelityClass` |  |
| `origin` | `GeometryOrigin` |  |
| `source_algorithm` | `str` |  |
| `source_parameters` | `list[str]` |  |

# `struct VisualObservationEnvelope`

**Fields**

| field | type | descriptor |
|---|---|---|
| `schema` | `str` |  |
| `scenario_id` | `str` |  |
| `run_id` | `str` |  |
| `observation_id` | `str` |  |
| `physical_time_s` | `f64` |  |
| `scheduler_tick` | `int` |  |
| `state_version` | `int` |  |
| `resolution_version` | `int` |  |
| `model_version` | `int` |  |
| `equation_version` | `int` |  |
| `parameter_version` | `int` |  |
| `source_frame_age_ms` | `f64` |  |
| `bindings` | `list[VisualPrimitiveBinding]` |  |
| `equation_states` | `list[EquationStateSample]` |  |
| `dropped_frames` | `int` |  |
| `interpolation_ratio` | `f64` |  |

# `def distinct_binding_ids`

```sema
def distinct_binding_ids(bindings: list[VisualPrimitiveBinding]) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `bindings` | `list[VisualPrimitiveBinding]` |

**Returns** `bool`

**Effects** `!{}`

# `def equations_cover_canonical_bindings`

```sema
def equations_cover_canonical_bindings(bindings: list[VisualPrimitiveBinding], equations: list[EquationStateSample]) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `bindings` | `list[VisualPrimitiveBinding]` |
| `equations` | `list[EquationStateSample]` |

**Returns** `bool`

**Effects** `!{}`

# `def validate_visual_observation`

```sema
def validate_visual_observation(frame: VisualObservationEnvelope) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `frame` | `VisualObservationEnvelope` |

**Returns** `bool`

**Effects** `!{}`

# `def unknown_binding`

```sema
def unknown_binding(primitive_id: str, entity_id: str, observation_id: str, state_version: int, scale: VisualScale, reason: str) -> VisualPrimitiveBinding !{}
```

**Parameters**

| name | type |
|---|---|
| `primitive_id` | `str` |
| `entity_id` | `str` |
| `observation_id` | `str` |
| `state_version` | `int` |
| `scale` | `VisualScale` |
| `reason` | `str` |

**Returns** `VisualPrimitiveBinding`

**Effects** `!{}`

# `enum VisualRepresentation`

**Variants**

- `particles`
- `topology_bonds`
- `occupancy_envelope`
- `scalar_volume`
- `segmented_volume`

# `struct SemanticScaleSource`

**Fields**

| field | type | descriptor |
|---|---|---|
| `source_id` | `str` |  |
| `scale` | `VisualScale` |  |
| `minimum_length_m` | `f64` |  |
| `maximum_length_m` | `f64` |  |
| `available` | `bool` |  |
| `fidelity` | `FidelityClass` |  |
| `origin` | `GeometryOrigin` |  |
| `observation_id` | `str` |  |
| `representation_ids` | `list[VisualRepresentation]` |  |
| `source_algorithm` | `str` |  |

# `struct ViewportQuery`

**Fields**

| field | type | descriptor |
|---|---|---|
| `query_id` | `str` |  |
| `requested_scale` | `VisualScale` |  |
| `field_of_view_m` | `f64` |  |
| `observation_id` | `str` |  |
| `state_version` | `int` |  |
| `resolution_version` | `int` |  |

# `struct SemanticZoomDecision`

**Fields**

| field | type | descriptor |
|---|---|---|
| `query_id` | `str` |  |
| `requested_scale` | `VisualScale` |  |
| `rendered_scale` | `VisualScale` |  |
| `renderable` | `bool` |  |
| `fidelity` | `FidelityClass` |  |
| `origin` | `GeometryOrigin` |  |
| `source_id` | `str` |  |
| `source_observation_id` | `str` |  |
| `representation_ids` | `list[VisualRepresentation]` |  |
| `reason` | `str` |  |

# `def decide_semantic_zoom`

```sema
def decide_semantic_zoom(query: ViewportQuery, sources: list[SemanticScaleSource]) -> SemanticZoomDecision !{}
```

**Parameters**

| name | type |
|---|---|
| `query` | `ViewportQuery` |
| `sources` | `list[SemanticScaleSource]` |

**Returns** `SemanticZoomDecision`

**Effects** `!{}`


