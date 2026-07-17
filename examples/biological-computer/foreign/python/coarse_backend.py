from __future__ import annotations

import hashlib
import json
import math
import tomllib
from pathlib import Path
from typing import Any

import numpy as np


PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"
GAS_CONSTANT_KJ_MOL_K = 0.00831446261815324


def confined_file(raw_path: str, root: Path) -> Path:
    path = Path(raw_path).resolve()
    if not path.is_relative_to(root.resolve()) or not path.is_file():
        raise ValueError(f"CoarseInputInvalid: {path} is outside {root}")
    return path


def confined_output(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(RUN_ROOT.resolve()):
        raise ValueError(f"CoarseOutputInvalid: {path} is outside {RUN_ROOT}")
    path.parent.mkdir(parents=True, exist_ok=True)
    return path


def periodic_delta(left: float, right: float) -> float:
    return math.atan2(math.sin(left - right), math.cos(left - right))


def assign_basin(
    phi_rad: float,
    psi_rad: float,
    basins: list[dict[str, Any]],
    max_distance_rad: float,
) -> int:
    distances = [
        periodic_delta(phi_rad, basin["phi_rad"]) ** 2
        + periodic_delta(psi_rad, basin["psi_rad"]) ** 2
        for basin in basins
    ]
    selected = min(range(len(distances)), key=distances.__getitem__)
    if math.sqrt(distances[selected]) > max_distance_rad:
        raise ValueError("CoarseMappingInvalid: frame is outside every basin support")
    return selected


def effective_sample_size(assignments: list[int], observed: list[int]) -> float:
    samples = len(assignments)
    estimates = []
    for state in observed:
        indicator = np.equal(assignments, state).astype(np.float64)
        centered = indicator - np.mean(indicator)
        variance = float(np.dot(centered, centered) / samples)
        if variance == 0.0:
            estimates.append(1.0)
            continue
        correlation_sum = 0.0
        for lag in range(1, min(samples // 2, 50) + 1):
            correlation = float(
                np.dot(centered[:-lag], centered[lag:]) / (samples - lag) / variance
            )
            if correlation <= 0.0:
                break
            correlation_sum += correlation
        estimates.append(samples / (1.0 + 2.0 * correlation_sum))
    independent_segments = 1 + sum(
        left != right for left, right in zip(assignments[:-1], assignments[1:], strict=True)
    )
    return min(estimates + [float(independent_segments)]) if estimates else 0.0


def load_inputs(
    config_path: str, frames_path: str, expected_frames_sha256: str
) -> tuple[dict[str, Any], bytes, list[dict[str, Any]], bytes]:
    config_file = confined_file(config_path, PROJECT_ROOT)
    frames_file = confined_file(frames_path, RUN_ROOT)
    config_payload = config_file.read_bytes()
    frames_payload = frames_file.read_bytes()
    config = tomllib.loads(config_payload.decode("utf-8"))
    if config["schema"] != "sema.coarse-state/v1":
        raise ValueError("CoarseInputInvalid: unsupported configuration schema")
    if hashlib.sha256(frames_payload).hexdigest() != expected_frames_sha256:
        raise ValueError("CoarseInputInvalid: source frame digest mismatch")
    lines = frames_payload.splitlines()
    if not lines or len(lines) > int(config["max_frames"]):
        raise ValueError("CoarseInputInvalid: source frame count is outside bounds")
    frames = [json.loads(line) for line in lines]
    state_version = frames[0]["state_version"]
    model_sha256 = frames[0]["model_sha256"]
    parameter_sha256 = frames[0]["parameter_sha256"]
    previous_step = -1
    for frame in frames:
        if frame["schema"] != "sema.molecular-observation/v1":
            raise ValueError("CoarseInputInvalid: unsupported frame schema")
        if frame["state_version"] != state_version or state_version <= 0:
            raise ValueError("CoarseInputInvalid: committed state identity changed")
        if frame["model_sha256"] != model_sha256 or len(model_sha256) != 64:
            raise ValueError("CoarseInputInvalid: model identity changed")
        if frame["parameter_sha256"] != parameter_sha256 or len(parameter_sha256) != 64:
            raise ValueError("CoarseInputInvalid: parameter identity changed")
        if frame["step"] <= previous_step:
            raise ValueError("CoarseInputInvalid: frame steps are not increasing")
        if not math.isfinite(frame["phi_rad"]) or not math.isfinite(frame["psi_rad"]):
            raise ValueError("CoarseInputInvalid: torsion angle is non-finite")
        previous_step = frame["step"]
    return config, config_payload, frames, frames_payload


def analyze_coarse_state(
    config_path: str,
    frames_path: str,
    output_path: str,
    expected_frames_sha256: str,
) -> dict[str, Any]:
    config, config_payload, frames, frames_payload = load_inputs(
        config_path, frames_path, expected_frames_sha256
    )
    basins = config["basins"]
    if len(basins) < 2 or len(basins) > 16:
        raise ValueError("CoarseInputInvalid: basin count is outside 2..16")
    basin_ids = [basin["id"] for basin in basins]
    if len(set(basin_ids)) != len(basin_ids):
        raise ValueError("CoarseInputInvalid: basin identifiers are not unique")

    max_distance_rad = float(config["validation"]["max_periodic_distance_rad"])
    if max_distance_rad <= 0.0 or max_distance_rad > math.pi:
        raise ValueError("CoarseInputInvalid: periodic support is outside (0, pi]")
    assignments = [
        assign_basin(frame["phi_rad"], frame["psi_rad"], basins, max_distance_rad)
        for frame in frames
    ]
    basin_count = len(basins)
    counts = [assignments.count(state) for state in range(basin_count)]
    lag_frames = int(config["lag_frames"])
    if lag_frames <= 0 or lag_frames >= len(assignments):
        raise ValueError("CoarseInputInvalid: lag_frames is outside the trajectory")
    transition_counts = [0] * (basin_count * basin_count)
    for left, right in zip(assignments[:-lag_frames], assignments[lag_frames:], strict=True):
        transition_counts[left * basin_count + right] += 1
    transitions = sum(
        count
        for index, count in enumerate(transition_counts)
        if index // basin_count != index % basin_count
    )
    observed = [state for state, count in enumerate(counts) if count > 0]
    pseudocount = float(config["pseudocount"])
    if pseudocount <= 0.0:
        raise ValueError("CoarseInputInvalid: pseudocount must be positive")
    probabilities = np.asarray(counts, dtype=np.float64) + pseudocount
    probabilities /= np.sum(probabilities)
    free_energy = -GAS_CONSTANT_KJ_MOL_K * float(config["temperature_k"]) * np.log(probabilities)
    free_energy -= np.min(free_energy)
    effective_samples = effective_sample_size(assignments, observed)
    validation = config["validation"]
    mapping_validated = (
        sum(counts) == len(frames)
        and sum(transition_counts) == len(frames) - lag_frames
        and all(0 <= state < basin_count for state in assignments)
    )
    sampling_converged = (
        len(frames) >= int(validation["min_samples"])
        and len(observed) >= int(validation["min_observed_basins"])
        and transitions >= int(validation["min_transitions"])
        and effective_samples >= float(validation["min_effective_samples"])
    )
    result = {
        "schema": "sema.coarse-state-result/v1",
        "analysis_id": config["id"],
        "config_sha256": hashlib.sha256(config_payload).hexdigest(),
        "source_frames_sha256": hashlib.sha256(frames_payload).hexdigest(),
        "source_model_sha256": frames[0]["model_sha256"],
        "source_parameter_sha256": frames[0]["parameter_sha256"],
        "samples": len(frames),
        "basin_ids": basin_ids,
        "assignments": assignments,
        "steps": [frame["step"] for frame in frames],
        "counts": counts,
        "transition_counts": transition_counts,
        "transitions": transitions,
        "observed_basins": len(observed),
        "lag_frames": lag_frames,
        "pseudocount": pseudocount,
        "free_energy_kj_mol": free_energy.tolist(),
        "effective_samples": effective_samples,
        "mapping_validated": mapping_validated,
        "sampling_converged": sampling_converged,
        "evidence_class": "exploratory",
    }
    canonical = json.dumps(result, sort_keys=True, separators=(",", ":")).encode("utf-8")
    result_sha256 = hashlib.sha256(canonical).hexdigest()
    result["result_sha256"] = result_sha256
    output_file = confined_output(output_path)
    payload = (json.dumps(result, sort_keys=True, indent=2) + "\n").encode("utf-8")
    if len(payload) > int(config["max_output_bytes"]):
        raise ValueError("ResourceLimit: coarse-state result exceeds output contract")
    output_file.write_bytes(payload)
    return {
        "schema": result["schema"],
        "analysis_id": result["analysis_id"],
        "config_sha256": result["config_sha256"],
        "source_frames_sha256": result["source_frames_sha256"],
        "source_model_sha256": result["source_model_sha256"],
        "source_parameter_sha256": result["source_parameter_sha256"],
        "result_sha256": result_sha256,
        "result_path": str(output_file),
        "samples": result["samples"],
        "basin_ids": basin_ids,
        "counts": counts,
        "transition_counts": transition_counts,
        "transitions": transitions,
        "observed_basins": result["observed_basins"],
        "lag_frames": lag_frames,
        "pseudocount": pseudocount,
        "free_energy_kj_mol": result["free_energy_kj_mol"],
        "effective_samples": effective_samples,
        "mapping_validated": mapping_validated,
        "sampling_converged": sampling_converged,
        "evidence_class": result["evidence_class"],
    }
