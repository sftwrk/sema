from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any

import numpy as np
import rerun as rr
import rerun.blueprint as rrb


PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"
INPUT_ROOT = PROJECT_ROOT / ".sema" / "cache" / "inputs"
MAX_FRAMES = 101
MAX_FRAME_BYTES = 16 * 1024 * 1024
ELEMENT_COLORS = {
    "C": [90, 90, 90],
    "H": [235, 235, 235],
    "N": [50, 80, 220],
    "O": [220, 40, 40],
}
ELEMENT_RADII_NM = {"C": 0.07, "H": 0.04, "N": 0.065, "O": 0.06}


def recording_blueprint() -> rrb.Blueprint:
    observables = "/observables"
    molecular_view = rrb.Horizontal(
        rrb.Spatial3DView(
            origin="/world",
            contents="$origin/**",
            name="Alanine dipeptide",
            background=[10, 14, 22],
            line_grid=False,
        ),
        rrb.Vertical(
            rrb.TimeSeriesView(
                origin=observables,
                contents=["$origin/potential_energy_kj_mol"],
                name="Potential energy (kJ/mol)",
            ),
            rrb.TimeSeriesView(
                origin="/equations/energy_terms",
                contents="$origin/**",
                name="Potential-energy decomposition (kJ/mol)",
            ),
            rrb.TimeSeriesView(
                origin=observables,
                contents=[
                    "$origin/kinetic_energy_kj_mol",
                    "$origin/max_force_kj_mol_nm",
                ],
                name="Kinetic energy and maximum force",
            ),
            rrb.TimeSeriesView(
                origin="/",
                contents=[
                    "/observables/phi_rad",
                    "/observables/psi_rad",
                    "/coarse/state_index",
                ],
                name="Backbone torsions and coarse basin",
            ),
            row_shares=[1.0, 1.0, 1.0, 1.0],
        ),
        column_shares=[3.0, 2.0],
        name="Molecular trajectory",
    )
    ensemble_view = rrb.Horizontal(
        rrb.Vertical(
            rrb.TimeSeriesView(
                origin="/ensemble/phi_rad",
                contents="$origin/**",
                name="Replica phi trajectories",
            ),
            rrb.TimeSeriesView(
                origin="/ensemble/psi_rad",
                contents="$origin/**",
                name="Replica psi trajectories",
            ),
        ),
        rrb.Vertical(
            rrb.BarChartView(
                origin="/ensemble/free_energy",
                name="Exploratory basin free energy (kJ/mol)",
            ),
            rrb.TextDocumentView(
                origin="/ensemble/diagnostics",
                name="Ensemble convergence and uncertainty",
            ),
        ),
        column_shares=[3.0, 2.0],
        name="Ensemble evidence",
    )
    rare_event_view = rrb.Horizontal(
        rrb.BarChartView(
            origin="/rare_event/free_energy",
            name="Symmetric double-well free energy (kJ/mol)",
        ),
        rrb.TextDocumentView(
            origin="/rare_event/diagnostics",
            name="Enhanced-sampling validation",
        ),
        column_shares=[3.0, 2.0],
        name="Rare-event validation",
    )
    mace_view = rrb.Horizontal(
        rrb.BarChartView(
            origin="/mace/residuals",
            name="MACE internal residuals",
        ),
        rrb.TextDocumentView(
            origin="/mace/diagnostics",
            name="Pinned learned-model technical evidence",
        ),
        column_shares=[2.0, 3.0],
        name="MACE technical profile",
    )
    return rrb.Blueprint(
        rrb.Tabs(molecular_view, ensemble_view, rare_event_view, mace_view, active_tab=0),
        collapse_panels=True,
    )


def confined_existing_file(raw_path: str, root: Path) -> Path:
    path = Path(raw_path).resolve()
    if not path.is_relative_to(root.resolve()) or not path.is_file():
        raise ValueError(f"ProjectionInputInvalid: {path} is outside {root}")
    return path


def confined_output(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(RUN_ROOT.resolve()):
        raise ValueError(f"ProjectionOutputInvalid: {path} is outside {RUN_ROOT}")
    path.parent.mkdir(parents=True, exist_ok=True)
    return path


def load_frames(path: Path) -> tuple[list[dict[str, Any]], str]:
    payload = path.read_bytes()
    if len(payload) > MAX_FRAME_BYTES:
        raise ValueError("ProjectionInputInvalid: canonical frame stream exceeds 16 MiB")
    lines = payload.splitlines()
    if not lines or len(lines) > MAX_FRAMES:
        raise ValueError("ProjectionInputInvalid: canonical frame count is outside 1..101")
    frames = [json.loads(line) for line in lines]
    state_version = frames[0]["state_version"]
    previous_step = -1
    previous_time_ps = -1.0
    for frame in frames:
        if frame["schema"] != "sema.molecular-observation/v1":
            raise ValueError("ProjectionInputInvalid: unsupported observation schema")
        if frame["state_version"] != state_version or state_version <= 0:
            raise ValueError("ProjectionInputInvalid: committed state version changed")
        if frame["step"] <= previous_step or frame["physical_time_ps"] < previous_time_ps:
            raise ValueError("ProjectionInputInvalid: frame order is not monotonic")
        if len(frame["peptide_positions_nm"]) != len(frame["peptide_forces_kj_mol_nm"]):
            raise ValueError("ProjectionInputInvalid: position and force cardinalities differ")
        previous_step = frame["step"]
        previous_time_ps = frame["physical_time_ps"]
    return frames, hashlib.sha256(payload).hexdigest()


def load_coarse_state(
    path: Path, frames: list[dict[str, Any]], source_frames_sha256: str
) -> dict[str, Any]:
    coarse = json.loads(path.read_text(encoding="utf-8"))
    if coarse["schema"] != "sema.coarse-state-result/v1":
        raise ValueError("ProjectionInputInvalid: unsupported coarse-state schema")
    if coarse["source_frames_sha256"] != source_frames_sha256:
        raise ValueError("ProjectionInputInvalid: coarse-state source digest mismatch")
    if len(coarse["assignments"]) != len(frames) or coarse["steps"] != [
        frame["step"] for frame in frames
    ]:
        raise ValueError("ProjectionInputInvalid: coarse-state frames are not aligned")
    if len(coarse["result_sha256"]) != 64 or not coarse["mapping_validated"]:
        raise ValueError("ProjectionInputInvalid: coarse-state mapping is not validated")
    canonical = dict(coarse)
    result_sha256 = canonical.pop("result_sha256")
    encoded = json.dumps(canonical, sort_keys=True, separators=(",", ":")).encode("utf-8")
    if hashlib.sha256(encoded).hexdigest() != result_sha256:
        raise ValueError("ProjectionInputInvalid: coarse-state result digest mismatch")
    if coarse["source_model_sha256"] != frames[0]["model_sha256"]:
        raise ValueError("ProjectionInputInvalid: coarse-state model identity mismatch")
    if coarse["source_parameter_sha256"] != frames[0]["parameter_sha256"]:
        raise ValueError("ProjectionInputInvalid: coarse-state parameter identity mismatch")
    return coarse


def load_ensemble(
    path: Path,
    frames: list[dict[str, Any]],
    coarse: dict[str, Any],
) -> dict[str, Any]:
    ensemble = json.loads(path.read_text(encoding="utf-8"))
    if ensemble["schema"] != "sema.ensemble-result/v1":
        raise ValueError("ProjectionInputInvalid: unsupported ensemble schema")
    canonical = dict(ensemble)
    result_sha256 = canonical.pop("result_sha256")
    encoded = json.dumps(canonical, sort_keys=True, separators=(",", ":")).encode("utf-8")
    if len(result_sha256) != 64 or hashlib.sha256(encoded).hexdigest() != result_sha256:
        raise ValueError("ProjectionInputInvalid: ensemble result digest mismatch")
    if ensemble["source_model_sha256"] != frames[0]["model_sha256"]:
        raise ValueError("ProjectionInputInvalid: ensemble model identity mismatch")
    if ensemble["benchmark_config_sha256"] != frames[0]["parameter_sha256"]:
        raise ValueError("ProjectionInputInvalid: ensemble parameter identity mismatch")
    if ensemble["coarse_config_sha256"] != coarse["config_sha256"]:
        raise ValueError("ProjectionInputInvalid: ensemble coarse configuration mismatch")
    basin_count = len(ensemble["basin_ids"])
    replicas = ensemble["replica_records"]
    if len(replicas) != ensemble["replicas"] or len(replicas) < 2:
        raise ValueError("ProjectionInputInvalid: ensemble replica cardinality mismatch")
    reference_steps = replicas[0]["steps"]
    for replica in replicas:
        samples = len(replica["steps"])
        if samples < 2 or replica["steps"] != sorted(set(replica["steps"])):
            raise ValueError("ProjectionInputInvalid: ensemble steps are not monotonic")
        if replica["steps"] != reference_steps:
            raise ValueError("ProjectionInputInvalid: ensemble replica steps are not aligned")
        if any(
            len(replica[key]) != samples
            for key in ("phi_rad", "psi_rad", "potential_energy_kj_mol", "assignments")
        ):
            raise ValueError("ProjectionInputInvalid: ensemble sample cardinality mismatch")
        if any(state < 0 or state >= basin_count for state in replica["assignments"]):
            raise ValueError("ProjectionInputInvalid: ensemble assignment is outside basin bounds")
    return ensemble


def load_rare_event(path: Path) -> dict[str, Any]:
    rare_event = json.loads(path.read_text(encoding="utf-8"))
    if rare_event["schema"] != "sema.rare-event-result/v1":
        raise ValueError("ProjectionInputInvalid: unsupported rare-event schema")
    canonical = dict(rare_event)
    result_sha256 = canonical.pop("result_sha256")
    encoded = json.dumps(canonical, sort_keys=True, separators=(",", ":")).encode("utf-8")
    if len(result_sha256) != 64 or hashlib.sha256(encoded).hexdigest() != result_sha256:
        raise ValueError("ProjectionInputInvalid: rare-event result digest mismatch")
    grid_width = int(rare_event["grid_width"])
    if grid_width < 3 or any(
        len(rare_event[key]) != grid_width
        for key in ("free_energy_mean_kj_mol", "free_energy_sem_kj_mol")
    ):
        raise ValueError("ProjectionInputInvalid: rare-event grid cardinality mismatch")
    if rare_event["replay_class"] != "statistical":
        raise ValueError("ProjectionInputInvalid: rare-event replay class is invalid")
    return rare_event


def load_mace(path: Path) -> dict[str, Any]:
    mace = json.loads(path.read_text(encoding="utf-8"))
    if mace["schema"] != "sema.mace-profile-result/v1":
        raise ValueError("ProjectionInputInvalid: unsupported MACE result schema")
    canonical = dict(mace)
    result_sha256 = canonical.pop("result_sha256")
    encoded = json.dumps(canonical, sort_keys=True, separators=(",", ":")).encode("utf-8")
    if len(result_sha256) != 64 or hashlib.sha256(encoded).hexdigest() != result_sha256:
        raise ValueError("ProjectionInputInvalid: MACE result digest mismatch")
    if (
        mace["checkpoint_sha256"]
        != "2ddb079cee0e131eaaf6912ba581b394551ead283e95c99cfe78c605d10b5736"
        or mace["checkpoint_license"] != "MIT"
    ):
        raise ValueError("ProjectionInputInvalid: MACE checkpoint identity is not approved")
    if not mace["direct_parity_pass"] or not mace["technical_pass"]:
        raise ValueError("ProjectionInputInvalid: MACE technical profile did not pass")
    if mace["uncertainty_available"] or mace["molecular_validated"]:
        raise ValueError("ProjectionInputInvalid: MACE evidence class is overstated")
    return mace


def peptide_style(input_path: Path) -> tuple[list[str], list[list[int]], list[float]]:
    labels = []
    colors = []
    radii = []
    for line in input_path.read_text(encoding="utf-8").splitlines():
        if not line.startswith(("ATOM  ", "HETATM")):
            continue
        residue = line[17:20].strip()
        if residue in {"HOH", "WAT"}:
            continue
        element = line[76:78].strip() or line[12:16].strip()[0]
        labels.append(f"{residue}:{line[12:16].strip()}")
        colors.append(ELEMENT_COLORS.get(element, [180, 120, 180]))
        radii.append(ELEMENT_RADII_NM.get(element, 0.06))
    if not labels:
        raise ValueError("ProjectionInputInvalid: peptide atom labels are unavailable")
    return labels, colors, radii


def record_run(
    frames_path: str,
    coarse_path: str,
    ensemble_path: str,
    rare_event_path: str,
    mace_path: str,
    input_path: str,
    output_path: str,
    source_result_sha256: str,
) -> dict[str, Any]:
    frames_file = confined_existing_file(frames_path, RUN_ROOT)
    input_file = confined_existing_file(input_path, INPUT_ROOT)
    coarse_file = confined_existing_file(coarse_path, RUN_ROOT)
    ensemble_file = confined_existing_file(ensemble_path, RUN_ROOT)
    rare_event_file = confined_existing_file(rare_event_path, RUN_ROOT)
    mace_file = confined_existing_file(mace_path, RUN_ROOT)
    output_file = confined_output(output_path)
    if len(source_result_sha256) != 64:
        raise ValueError("ProjectionInputInvalid: result digest must be SHA-256")
    frames, source_frames_sha256 = load_frames(frames_file)
    coarse = load_coarse_state(coarse_file, frames, source_frames_sha256)
    ensemble = load_ensemble(ensemble_file, frames, coarse)
    rare_event = load_rare_event(rare_event_file)
    mace = load_mace(mace_file)
    labels, colors, radii = peptide_style(input_file)
    energy_term_names = tuple(sorted(frames[0]["energy_terms_kj_mol"]))
    model_sha256 = frames[0]["model_sha256"]
    parameter_sha256 = frames[0]["parameter_sha256"]
    equation_version = frames[0]["equation_version"]
    parameter_version = frames[0]["parameter_version"]
    for frame in frames:
        if len(labels) != len(frame["peptide_positions_nm"]):
            raise ValueError("ProjectionInputInvalid: topology and frame atom counts differ")
        if tuple(sorted(frame["energy_terms_kj_mol"])) != energy_term_names:
            raise ValueError("ProjectionInputInvalid: equation term identities changed")
        if frame["model_sha256"] != model_sha256:
            raise ValueError("ProjectionInputInvalid: model identity changed")
        if frame["parameter_sha256"] != parameter_sha256:
            raise ValueError("ProjectionInputInvalid: parameter identity changed")
        if frame["equation_version"] != equation_version or equation_version <= 0:
            raise ValueError("ProjectionInputInvalid: equation version changed")
        if frame["parameter_version"] != parameter_version or parameter_version <= 0:
            raise ValueError("ProjectionInputInvalid: parameter version changed")
        residual = frame["energy_term_residual_kj_mol"]
        potential = frame["potential_energy_kj_mol"]
        if abs(residual) > max(1e-8, abs(potential) * 1e-12):
            raise ValueError("ProjectionInputInvalid: force-group energy residual is too large")

    recording = rr.RecordingStream("sema_biological_computer")
    recording.save(output_file, default_blueprint=recording_blueprint())
    recording.log("world", rr.ViewCoordinates.RIGHT_HAND_Y_UP, static=True)
    recording.log(
        "provenance",
        rr.TextDocument(
            json.dumps(
                {
                    "fidelity": "canonical",
                    "geometry_origin": "simulated",
                    "source_frames_sha256": source_frames_sha256,
                    "source_result_sha256": source_result_sha256,
                    "model_sha256": model_sha256,
                    "parameter_sha256": parameter_sha256,
                    "equation_version": equation_version,
                    "parameter_version": parameter_version,
                    "coarse_result_sha256": coarse["result_sha256"],
                    "ensemble_result_sha256": ensemble["result_sha256"],
                    "ensemble_sampling_converged": ensemble["converged"],
                    "rare_event_result_sha256": rare_event["result_sha256"],
                    "rare_event_technical_converged": rare_event["converged"],
                    "mace_result_sha256": mace["result_sha256"],
                    "mace_checkpoint_sha256": mace["checkpoint_sha256"],
                    "mace_technical_pass": mace["technical_pass"],
                    "mace_uncertainty_available": mace["uncertainty_available"],
                    "mace_molecular_validated": mace["molecular_validated"],
                },
                sort_keys=True,
                indent=2,
            )
        ),
        static=True,
    )
    for entity, name, color in (
        ("observables/potential_energy_kj_mol", "Potential energy", [68, 170, 255]),
        ("observables/kinetic_energy_kj_mol", "Kinetic energy", [80, 210, 150]),
        ("observables/max_force_kj_mol_nm", "Maximum force", [255, 176, 64]),
        ("observables/phi_rad", "Phi", [182, 120, 255]),
        ("observables/psi_rad", "Psi", [255, 92, 145]),
    ):
        recording.log(entity, rr.SeriesLines(names=name, colors=color), static=True)
    recording.log(
        "coarse/state_index",
        rr.SeriesLines(names="Coarse basin index", colors=[235, 235, 235]),
        static=True,
    )
    term_colors = (
        [74, 144, 226],
        [92, 200, 172],
        [255, 190, 72],
        [220, 112, 186],
        [154, 126, 255],
        [238, 104, 94],
    )
    for index, term_name in enumerate(energy_term_names):
        recording.log(
            "equations/energy_terms/" + term_name,
            rr.SeriesLines(
                names=term_name.split("_", 1)[1],
                colors=term_colors[index % len(term_colors)],
            ),
            static=True,
        )
    replica_colors = (
        [68, 170, 255],
        [80, 210, 150],
        [255, 176, 64],
        [182, 120, 255],
        [255, 92, 145],
        [92, 200, 172],
        [238, 104, 94],
        [235, 235, 235],
    )
    for index, replica in enumerate(ensemble["replica_records"]):
        color = replica_colors[index % len(replica_colors)]
        recording.log(
            f"ensemble/phi_rad/replica_{index}",
            rr.SeriesLines(names=f"Replica {index} phi", colors=color),
            static=True,
        )
        recording.log(
            f"ensemble/psi_rad/replica_{index}",
            rr.SeriesLines(names=f"Replica {index} psi", colors=color),
            static=True,
        )
    recording.log(
        "ensemble/free_energy",
        rr.BarChart(
            ensemble["free_energy_mean_kj_mol"],
            color=[255, 176, 64],
            abscissa=list(range(len(ensemble["basin_ids"]))),
        ),
        static=True,
    )
    interpretation = (
        "PREREGISTERED SAMPLING CRITERIA MET"
        if ensemble["converged"]
        else "NOT CONVERGED — exploratory output only; do not interpret as validated ensemble evidence"
    )
    recording.log(
        "ensemble/diagnostics",
        rr.TextDocument(
            json.dumps(
                {
                    "interpretation": interpretation,
                    "sampling_converged": ensemble["converged"],
                    "rhat_defined": ensemble["rhat_defined"],
                    "rhat_max": ensemble["rhat_max"],
                    "effective_samples": ensemble["effective_samples"],
                    "transitions": ensemble["transitions"],
                    "observed_basins": ensemble["observed_basins"],
                    "basin_ids": ensemble["basin_ids"],
                    "occupancy_mean": ensemble["occupancy_mean"],
                    "occupancy_sem": ensemble["occupancy_sem"],
                    "free_energy_mean_kj_mol": ensemble["free_energy_mean_kj_mol"],
                    "free_energy_sem_kj_mol": ensemble["free_energy_sem_kj_mol"],
                    "result_sha256": ensemble["result_sha256"],
                },
                sort_keys=True,
                indent=2,
            )
        ),
        static=True,
    )
    rare_event_grid = np.linspace(
        rare_event["grid_min_nm"],
        rare_event["grid_max_nm"],
        rare_event["grid_width"],
    )
    recording.log(
        "rare_event/free_energy",
        rr.BarChart(
            rare_event["free_energy_mean_kj_mol"],
            color=[80, 210, 150],
            abscissa=rare_event_grid,
        ),
        static=True,
    )
    rare_event_interpretation = (
        "TECHNICAL METADYNAMICS BENCHMARK MET — not molecular or Phase 5 scientific validation"
        if rare_event["converged"]
        else "TECHNICAL METADYNAMICS BENCHMARK NOT CONVERGED"
    )
    recording.log(
        "rare_event/diagnostics",
        rr.TextDocument(
            json.dumps(
                {
                    "interpretation": rare_event_interpretation,
                    "method": rare_event["method"],
                    "method_reference_doi": rare_event["method_reference_doi"],
                    "replay_class": rare_event["replay_class"],
                    "reference_replay_class": rare_event["reference_replay_class"],
                    "replicas": rare_event["replicas"],
                    "left_population_mean": rare_event["left_population_mean"],
                    "left_population_sem": rare_event["left_population_sem"],
                    "reference_left_population": rare_event["reference_left_population"],
                    "free_energy_difference_mean_kj_mol": rare_event[
                        "free_energy_difference_mean_kj_mol"
                    ],
                    "free_energy_difference_sem_kj_mol": rare_event[
                        "free_energy_difference_sem_kj_mol"
                    ],
                    "min_transitions": rare_event["min_transitions"],
                    "converged": rare_event["converged"],
                    "result_sha256": rare_event["result_sha256"],
                },
                sort_keys=True,
                indent=2,
            )
        ),
        static=True,
    )
    recording.log(
        "mace/residuals",
        rr.BarChart(
            [
                mace["finite_difference_force_residual_ev_per_angstrom"],
                mace["translation_force_residual_ev_per_angstrom"],
                mace["direct_energy_residual_ev"],
                mace["direct_force_residual_ev_per_angstrom"],
            ],
            color=[182, 120, 255],
            abscissa=[0, 1, 2, 3],
        ),
        static=True,
    )
    recording.log(
        "mace/diagnostics",
        rr.TextDocument(
            json.dumps(
                {
                    "interpretation": "TECHNICAL MATERIALS PROFILE ONLY — not molecular validation",
                    "profile_id": mace["profile_id"],
                    "training_domain": mace["training_domain"],
                    "domain_status": mace["domain_status"],
                    "checkpoint_license": mace["checkpoint_license"],
                    "checkpoint_sha256": mace["checkpoint_sha256"],
                    "direct_parity_pass": mace["direct_parity_pass"],
                    "finite_difference_pass": mace["finite_difference_pass"],
                    "translation_pass": mace["translation_pass"],
                    "ablation_pass": mace["ablation_pass"],
                    "technical_pass": mace["technical_pass"],
                    "uncertainty_available": mace["uncertainty_available"],
                    "molecular_validated": mace["molecular_validated"],
                    "result_sha256": mace["result_sha256"],
                },
                sort_keys=True,
                indent=2,
            )
        ),
        static=True,
    )
    reference_steps = ensemble["replica_records"][0]["steps"]
    for sample_index, step in enumerate(reference_steps):
        recording.set_time("step", sequence=int(step))
        for index, replica in enumerate(ensemble["replica_records"]):
            recording.log(
                f"ensemble/phi_rad/replica_{index}",
                rr.Scalars(replica["phi_rad"][sample_index]),
            )
            recording.log(
                f"ensemble/psi_rad/replica_{index}",
                rr.Scalars(replica["psi_rad"][sample_index]),
            )
    for frame, coarse_state in zip(frames, coarse["assignments"], strict=True):
        recording.set_time("step", sequence=int(frame["step"]))
        recording.set_time("physical_time", duration=float(frame["physical_time_ps"]) * 1e-12)
        positions = np.asarray(frame["peptide_positions_nm"], dtype=np.float32)
        forces = np.asarray(frame["peptide_forces_kj_mol_nm"], dtype=np.float32)
        recording.log(
            "world/peptide",
            rr.Points3D(
                positions,
                colors=colors,
                radii=radii,
                labels=labels,
                show_labels=False,
            ),
        )
        recording.log(
            "world/forces",
            rr.Arrows3D(origins=positions, vectors=forces * 0.00005, colors=[250, 180, 40]),
        )
        recording.log(
            "observables/potential_energy_kj_mol", rr.Scalars(frame["potential_energy_kj_mol"])
        )
        recording.log(
            "observables/kinetic_energy_kj_mol", rr.Scalars(frame["kinetic_energy_kj_mol"])
        )
        recording.log("observables/max_force_kj_mol_nm", rr.Scalars(frame["max_force_kj_mol_nm"]))
        recording.log("observables/phi_rad", rr.Scalars(frame["phi_rad"]))
        recording.log("observables/psi_rad", rr.Scalars(frame["psi_rad"]))
        recording.log("coarse/state_index", rr.Scalars(coarse_state))
        for term_name in energy_term_names:
            recording.log(
                "equations/energy_terms/" + term_name,
                rr.Scalars(frame["energy_terms_kj_mol"][term_name]),
            )
    recording.flush()
    recording.disconnect()

    payload = output_file.read_bytes()
    return {
        "schema": "sema.rerun-recording/v1",
        "path": str(output_file),
        "frames": len(frames),
        "bytes": len(payload),
        "sha256": hashlib.sha256(payload).hexdigest(),
        "source_frames_sha256": source_frames_sha256,
        "source_result_sha256": source_result_sha256,
        "coarse_result_sha256": coarse["result_sha256"],
        "ensemble_result_sha256": ensemble["result_sha256"],
        "ensemble_sampling_converged": ensemble["converged"],
        "rare_event_result_sha256": rare_event["result_sha256"],
        "rare_event_technical_converged": rare_event["converged"],
        "mace_result_sha256": mace["result_sha256"],
        "mace_technical_pass": mace["technical_pass"],
        "mace_uncertainty_available": mace["uncertainty_available"],
        "mace_molecular_validated": mace["molecular_validated"],
        "model_sha256": model_sha256,
        "parameter_sha256": parameter_sha256,
        "equation_terms": len(energy_term_names),
    }
