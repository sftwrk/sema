from __future__ import annotations

import hashlib
import json
import math
import tempfile
import tomllib
import urllib.request
from pathlib import Path
from typing import Any

import numpy as np

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"


def confined_project_path(raw_path: str, *, must_exist: bool) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(PROJECT_ROOT) or (must_exist and not path.is_file()):
        raise ValueError(f"ReferenceInputInvalid: {path} is outside {PROJECT_ROOT}")
    return path


def load_manifest(raw_path: str) -> tuple[dict[str, Any], bytes]:
    path = confined_project_path(raw_path, must_exist=True)
    payload = path.read_bytes()
    manifest = tomllib.loads(payload.decode())
    if manifest["schema"] != "sema.molecular-reference/v1":
        raise ValueError("ReferenceInputInvalid: unsupported manifest schema")
    artifact = manifest["artifact"]
    if len(artifact["sha256"]) != 64 or not 0 < int(artifact["bytes"]) <= int(artifact["max_bytes"]):
        raise ValueError("ReferenceInputInvalid: invalid artifact bounds")
    analysis = manifest["analysis"]
    if analysis["replicas"] != 3 or analysis["samples_per_replica"] != 250000 or analysis["features"] != 2:
        raise ValueError("ReferenceInputInvalid: unqualified observable shape")
    if analysis["primary_lag_frames"] not in analysis["lag_frames"]:
        raise ValueError("ReferenceInputInvalid: primary lag is absent")
    if analysis["ensemble_observable"] != "phi_positive":
        raise ValueError("ReferenceInputInvalid: unqualified ensemble observable")
    return manifest, payload


def sha256_file(path: Path, max_bytes: int) -> tuple[str, int]:
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            size += len(chunk)
            if size > max_bytes:
                raise ValueError("ResourceLimit: molecular reference exceeds artifact contract")
            digest.update(chunk)
    return digest.hexdigest(), size


def reference_path(manifest: dict[str, Any]) -> Path:
    path = confined_project_path(manifest["artifact"]["cache_path"], must_exist=False)
    cache_root = (PROJECT_ROOT / ".sema/cache/references").resolve()
    if not path.is_relative_to(cache_root):
        raise ValueError("ReferenceInputInvalid: artifact cache path is outside reference cache")
    return path


def fetch_reference(config_path: str = "reference.toml") -> dict[str, str | int]:
    manifest, _ = load_manifest(config_path)
    artifact = manifest["artifact"]
    path = reference_path(manifest)
    expected_digest = artifact["sha256"]
    expected_size = int(artifact["bytes"])
    max_bytes = int(artifact["max_bytes"])
    if path.is_file():
        digest, size = sha256_file(path, max_bytes)
        if digest == expected_digest and size == expected_size:
            return {"schema": manifest["schema"], "path": str(path), "sha256": digest, "bytes": size, "state": "verified_cached"}
        raise RuntimeError("ReferenceArtifactMismatch: cached artifact differs from manifest")

    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = None
    digest = hashlib.sha256()
    size = 0
    try:
        with urllib.request.urlopen(artifact["url"], timeout=120) as response:
            declared_size = int(response.headers.get("Content-Length", 0))
            if declared_size and declared_size != expected_size:
                raise RuntimeError("ReferenceArtifactMismatch: declared artifact size differs")
            with tempfile.NamedTemporaryFile(mode="wb", dir=path.parent, prefix=".ala2-", suffix=".tmp", delete=False) as output:
                temporary = Path(output.name)
                while chunk := response.read(1024 * 1024):
                    size += len(chunk)
                    if size > max_bytes:
                        raise ValueError("ResourceLimit: molecular reference exceeds artifact contract")
                    digest.update(chunk)
                    output.write(chunk)
        if digest.hexdigest() != expected_digest or size != expected_size:
            raise RuntimeError("ReferenceArtifactMismatch: downloaded artifact differs from manifest")
        assert temporary is not None
        temporary.replace(path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)
    return {"schema": manifest["schema"], "path": str(path), "sha256": digest.hexdigest(), "bytes": size, "state": "downloaded_verified"}


def load_trajectories(manifest: dict[str, Any]) -> list[np.ndarray]:
    artifact = manifest["artifact"]
    path = reference_path(manifest)
    if not path.is_file():
        raise FileNotFoundError("ReferenceArtifactUnavailable: run reference_backend.py --fetch")
    digest, size = sha256_file(path, int(artifact["max_bytes"]))
    if digest != artifact["sha256"] or size != int(artifact["bytes"]):
        raise RuntimeError("ReferenceArtifactMismatch: cached artifact differs from manifest")
    analysis = manifest["analysis"]
    with np.load(path, allow_pickle=False) as archive:
        names = [f"arr_{index}" for index in range(int(analysis["replicas"]))]
        if sorted(archive.files) != names:
            raise ValueError("ReferenceArtifactInvalid: unexpected array members")
        trajectories = [np.asarray(archive[name], dtype=np.float64) for name in names]
    expected_shape = (int(analysis["samples_per_replica"]), int(analysis["features"]))
    if any(values.shape != expected_shape or not np.isfinite(values).all() for values in trajectories):
        raise ValueError("ReferenceArtifactInvalid: observable shape or values differ")
    if any(np.max(np.abs(values)) > math.pi for values in trajectories):
        raise ValueError("ReferenceArtifactInvalid: dihedral values are outside radians")
    return trajectories


def feature_map(angles: np.ndarray) -> np.ndarray:
    return np.concatenate((np.sin(angles), np.cos(angles)), axis=1)


def cluster_trajectories(trajectories: list[np.ndarray], analysis: dict[str, Any]) -> tuple[list[np.ndarray], int, float]:
    features = feature_map(np.concatenate(trajectories))
    rng = np.random.default_rng(int(analysis["random_seed"]))
    training = features[rng.choice(len(features), size=int(analysis["training_samples"]), replace=False)]
    clusters = int(analysis["clusters"])
    centers = training[rng.choice(len(training), size=clusters, replace=False)].copy()
    shift = math.inf
    iteration = 0
    for iteration in range(1, int(analysis["max_kmeans_iterations"]) + 1):
        labels = np.argmin(np.sum((training[:, None] - centers[None]) ** 2, axis=2), axis=1)
        updated = np.vstack([training[labels == index].mean(axis=0) for index in range(clusters)])
        shift = float(np.max(np.linalg.norm(updated - centers, axis=1)))
        centers = updated
    assigned = []
    chunk_samples = int(analysis["assignment_chunk_samples"])
    for trajectory in trajectories:
        chunks = []
        for offset in range(0, len(trajectory), chunk_samples):
            chunk = feature_map(trajectory[offset : offset + chunk_samples])
            chunks.append(np.argmin(np.sum((chunk[:, None] - centers[None]) ** 2, axis=2), axis=1))
        assigned.append(np.concatenate(chunks))
    return assigned, iteration, shift


def timescales(labels: list[np.ndarray], clusters: int, lag: int) -> list[float]:
    counts = np.zeros((clusters, clusters), dtype=np.float64)
    for trajectory in labels:
        np.add.at(counts, (trajectory[:-lag], trajectory[lag:]), 1.0)
    counts = (counts + counts.T) * 0.5
    active = counts.sum(axis=1) > 0.0
    counts = counts[np.ix_(active, active)]
    transition = counts / counts.sum(axis=1, keepdims=True)
    eigenvalues = sorted((abs(float(value.real)) for value in np.linalg.eigvals(transition)), reverse=True)
    modes = [value for value in eigenvalues[1:] if 0.0 < value < 1.0]
    if len(modes) < 2:
        raise ValueError("ReferenceAnalysisInvalid: fewer than two relaxation modes")
    return [-lag / math.log(value) for value in modes[:2]]


def run_reference(config_path: str, output_path: str) -> dict[str, Any]:
    manifest, manifest_payload = load_manifest(config_path)
    trajectories = load_trajectories(manifest)
    target_path = confined_project_path(manifest["target"]["benchmark_config"], must_exist=True)
    target_payload = target_path.read_bytes()
    target = tomllib.loads(target_payload.decode())
    provenance = manifest["provenance"]
    condition_matched = (
        "amber19" in provenance["force_field"].lower().replace("-", "").replace(" ", "")
        and "tip3pfb" in provenance["water_model"].lower().replace("-", "").replace(" ", "")
        and provenance["integrator"] == target["stochastic"]["integrator"]
        and float(provenance["temperature_k"]) == float(target["stochastic"]["temperature_k"])
        and float(provenance["step_fs"]) == float(target["stochastic"]["step_fs"])
    )
    analysis = manifest["analysis"]
    labels, iterations, kmeans_shift = cluster_trajectories(trajectories, analysis)
    clusters = int(analysis["clusters"])
    lag_results = {str(lag): timescales(labels, clusters, int(lag)) for lag in analysis["lag_frames"]}
    primary = lag_results[str(analysis["primary_lag_frames"])]
    per_replica = [timescales([values], clusters, int(analysis["primary_lag_frames"])) for values in labels]
    per_replica_array = np.asarray(per_replica)
    standard_errors = np.std(per_replica_array, axis=0, ddof=1) / math.sqrt(len(per_replica))
    right_indicators = np.stack([values[:, 0] > 0.0 for values in trajectories])
    right_populations = np.mean(right_indicators, axis=1)
    samples_per_replica = right_indicators.shape[1]
    within_variance = float(np.mean(np.var(right_indicators, axis=1, ddof=1)))
    between_variance = float(samples_per_replica * np.var(right_populations, ddof=1))
    ensemble_rhat = math.sqrt(
        ((samples_per_replica - 1) * within_variance + between_variance)
        / samples_per_replica
        / within_variance
    )
    ensemble_transitions = int(
        np.count_nonzero(right_indicators[:, 1:] != right_indicators[:, :-1])
    )
    validation = manifest["validation"]
    slow_values = [values[0] for values in lag_results.values()]
    fast_values = [values[1] for values in lag_results.values()]
    slow_spread = (max(slow_values) - min(slow_values)) / float(np.mean(slow_values))
    fast_spread = (max(fast_values) - min(fast_values)) / float(np.mean(fast_values))
    effective_samples = sum(len(values) for values in trajectories) / (2.0 * primary[0])
    ensemble_converged = (
        ensemble_transitions >= int(validation["min_ensemble_transitions"])
        and ensemble_rhat <= float(validation["max_ensemble_rhat"])
        and effective_samples >= float(validation["min_effective_samples"])
    )
    reproduced = (
        abs(primary[0] - float(validation["slow_timescale_reference_ps"])) <= float(validation["slow_timescale_tolerance_ps"])
        and abs(primary[1] - float(validation["fast_timescale_reference_ps"])) <= float(validation["fast_timescale_tolerance_ps"])
        and max(slow_spread, fast_spread) <= float(validation["max_lag_relative_spread"])
        and effective_samples >= float(validation["min_effective_samples"])
    )
    result = {
        "schema": "sema.molecular-reference-result/v1",
        "reference_id": manifest["id"],
        "config_sha256": hashlib.sha256(manifest_payload).hexdigest(),
        "artifact_sha256": manifest["artifact"]["sha256"],
        "target_config_sha256": hashlib.sha256(target_payload).hexdigest(),
        "license": manifest["license"],
        "primary_reference": manifest["provenance"]["primary_reference"],
        "engine": manifest["provenance"]["engine"],
        "force_field": manifest["provenance"]["force_field"],
        "water_model": manifest["provenance"]["water_model"],
        "integrator": manifest["provenance"]["integrator"],
        "temperature_k": manifest["provenance"]["temperature_k"],
        "observable": manifest["provenance"]["observable"],
        "replicas": len(trajectories),
        "samples_per_replica": len(trajectories[0]),
        "clusters": clusters,
        "lag_timescales_ps": lag_results,
        "primary_lag_frames": analysis["primary_lag_frames"],
        "slow_timescale_ps": primary[0],
        "fast_timescale_ps": primary[1],
        "slow_timescale_sem_ps": float(standard_errors[0]),
        "fast_timescale_sem_ps": float(standard_errors[1]),
        "right_population_mean": float(np.mean(right_populations)),
        "right_population_sem": float(np.std(right_populations, ddof=1) / math.sqrt(len(right_populations))),
        "right_population_by_replica": right_populations.tolist(),
        "ensemble_transitions": ensemble_transitions,
        "ensemble_rhat": ensemble_rhat,
        "ensemble_converged": ensemble_converged,
        "effective_samples": effective_samples,
        "lag_relative_spread_max": max(slow_spread, fast_spread),
        "kmeans_iterations": iterations,
        "kmeans_final_shift": kmeans_shift,
        "reproduced": reproduced,
        "condition_matched": condition_matched,
        "evidence_class": (
            "condition_matched_public_reference"
            if reproduced and ensemble_converged and condition_matched
            else "published_related_reference"
            if reproduced and ensemble_converged
            else "failed_reference_reproduction"
        ),
    }
    canonical = json.dumps(result, sort_keys=True, separators=(",", ":")).encode()
    result["result_sha256"] = hashlib.sha256(canonical).hexdigest()
    output = Path(output_path)
    if not output.is_absolute():
        output = PROJECT_ROOT / output
    output = output.resolve()
    if not output.is_relative_to(RUN_ROOT.resolve()):
        raise ValueError("ReferenceOutputInvalid: output is outside runs")
    output.parent.mkdir(parents=True, exist_ok=True)
    payload = (json.dumps(result, sort_keys=True, indent=2) + "\n").encode()
    if len(payload) > int(analysis["max_output_bytes"]):
        raise ValueError("ResourceLimit: reference result exceeds output contract")
    output.write_bytes(payload)
    bridge_result = dict(result)
    bridge_result.pop("lag_timescales_ps")
    bridge_result["result_path"] = str(output)
    return bridge_result
