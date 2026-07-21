from __future__ import annotations

import hashlib
import importlib.metadata
import json
import math
import platform
import time
import tomllib
from pathlib import Path
from typing import Any

import numpy as np

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs" / "readdy-calibration"
SCHEMA = "sema.readdy-calibration-result/v1"
PHASE8_SOURCE_SNAPSHOT = RUN_ROOT / "source" / "mesoscopic.toml"
PHASE8_SOURCE_PROVENANCE = (
    "Recovered from current mesoscopic.toml by deleting only the Phase 89 "
    "artifact_sha256 line; no old run snapshot existed; independently SHA-256 "
    "matched the preregistered lock digest"
)


class ReaddyCalibrationEvidenceInvalid(ValueError):
    """Retained calibration evidence failed identity or ordering verification."""


def _sha256(payload: bytes) -> str:
    return hashlib.sha256(payload).hexdigest()


def _canonical(value: Any) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def _canonical_sha256(value: Any) -> str:
    return _sha256(_canonical(value))


def _read_confined(raw_path: str, root: Path, max_bytes: int) -> tuple[Path, bytes]:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(root.resolve()):
        raise ValueError(f"ReaddyCalibrationInputInvalid: {path} is outside {root}")
    payload = path.read_bytes()
    if len(payload) > max_bytes:
        raise ValueError("ResourceLimit: calibration input exceeds contract")
    return path, payload


def _output_path(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(RUN_ROOT.resolve()):
        raise ValueError("ReaddyCalibrationOutputInvalid: output is outside run root")
    return path


def _load_config(config_path: str) -> tuple[dict[str, Any], bytes]:
    _, payload = _read_confined(config_path, PROJECT_ROOT, 1_048_576)
    config = tomllib.loads(payload.decode())
    if config.get("schema") != "sema.readdy-calibration-profile/v1":
        raise ValueError("ReaddyCalibrationConfigInvalid: unsupported schema")
    _validate_design(config)
    return config, payload


def _validate_design(config: dict[str, Any]) -> None:
    training = config["training"]
    heldout = config["heldout"]
    limits = config["limits"]
    train_conditions = list(
        zip(
            training["concentrations_micromolar"],
            training["box_lengths_micrometers"],
            strict=True,
        )
    )
    heldout_conditions = list(
        zip(
            heldout["concentrations_micromolar"],
            heldout["box_lengths_micrometers"],
            strict=True,
        )
    )
    train_runs = (
        len(train_conditions)
        * len(training["seeds"])
        * len(training["fusion_rate_candidates_per_s"])
        * len(training["fission_rate_candidates_per_s"])
    )
    heldout_runs = len(heldout_conditions) * len(heldout["seeds"])
    if train_runs > int(limits["maximum_training_runs"]):
        raise ValueError("ResourceLimit: too many training runs")
    if heldout_runs > int(limits["maximum_heldout_runs"]):
        raise ValueError("ResourceLimit: too many held-out runs")
    if max(int(training["steps"]), int(heldout["steps"])) > int(
        limits["maximum_steps_per_run"]
    ):
        raise ValueError("ResourceLimit: steps per run exceed contract")
    train_points = {(float(c), float(length)) for c, length in train_conditions}
    heldout_points = {(float(c), float(length)) for c, length in heldout_conditions}
    if train_points & heldout_points:
        raise ValueError("ReaddyCalibrationConfigInvalid: held-out conditions overlap training")
    if set(training["seeds"]) & set(heldout["seeds"]):
        raise ValueError("ReaddyCalibrationConfigInvalid: held-out seeds overlap training")


def _verify_sources(config: dict[str, Any]) -> dict[str, Any]:
    source = config["source"]
    phase8_path, phase8_payload = _read_confined(
        str(PHASE8_SOURCE_SNAPSHOT), RUN_ROOT, 1_048_576
    )
    if _sha256(phase8_payload) != source["phase8_profile_sha256"]:
        raise ValueError("ReaddyCalibrationSourceInvalid: Phase 8 profile digest differs")
    phase8 = tomllib.loads(phase8_payload.decode())
    _, molecular_payload = _read_confined(
        source["molecular_result_path"], PROJECT_ROOT / "runs", 1_048_576
    )
    if _sha256(molecular_payload) != source["molecular_file_sha256"]:
        raise ValueError("ReaddyCalibrationSourceInvalid: molecular file digest differs")
    molecular = json.loads(molecular_payload)
    if molecular.get("result_sha256") != source["molecular_result_sha256"]:
        raise ValueError("ReaddyCalibrationSourceInvalid: molecular result digest differs")
    target = config["target"]
    kinetics = phase8["kinetics"]
    bound_values = (
        float(kinetics["association_rate_per_micromolar_s"]),
        float(kinetics["dissociation_rate_per_s"]),
        float(molecular["kd_micromolar"]),
    )
    configured_values = (
        float(target["association_rate_per_micromolar_s"]),
        float(target["dissociation_rate_per_s"]),
        float(target["kd_micromolar"]),
    )
    if bound_values != configured_values:
        raise ValueError("ReaddyCalibrationSourceInvalid: bound target values differ")
    if not molecular.get("validated"):
        raise ValueError("ReaddyCalibrationSourceInvalid: molecular result is not validated")
    return {
        "phase8_profile_path": str(phase8_path.relative_to(PROJECT_ROOT)),
        "phase8_profile_provenance": PHASE8_SOURCE_PROVENANCE,
        "phase8_profile_sha256": _sha256(phase8_payload),
        "molecular_file_sha256": _sha256(molecular_payload),
        "molecular_result_sha256": str(molecular["result_sha256"]),
    }


def _package_manifest(config: dict[str, Any]) -> dict[str, Any]:
    import readdy

    version = importlib.metadata.version("readdy")
    required = str(config["engine"]["required_version"])
    if version != required:
        raise RuntimeError(
            f"ReaddyCalibrationEngineInvalid: required {required}, found {version}"
        )
    distribution = importlib.metadata.distribution("readdy")
    files: list[dict[str, Any]] = []
    for item in sorted(distribution.files or (), key=str):
        path = Path(distribution.locate_file(item))
        if not path.is_file():
            continue
        payload = path.read_bytes()
        files.append(
            {"path": str(item), "bytes": len(payload), "sha256": _sha256(payload)}
        )
    module_path = Path(readdy.__file__).resolve()
    extension_files = [row for row in files if row["path"].endswith((".so", ".dylib"))]
    return {
        "name": "readdy",
        "version": version,
        "module_path": str(module_path),
        "module_sha256": _sha256(module_path.read_bytes()),
        "distribution_tree_sha256": _canonical_sha256(files),
        "distribution_files": files,
        "native_extension_sha256": [row["sha256"] for row in extension_files],
        "wheel_filename": str(config["engine"]["wheel_filename"]),
        "wheel_sha256": str(config["engine"]["wheel_sha256"]),
        "platform": platform.platform(),
        "machine": platform.machine(),
        "python": platform.python_version(),
    }


def _read_evidence_json(
    raw_path: str, root: Path, maximum_bytes: int
) -> tuple[Path, bytes, dict[str, Any]]:
    try:
        path, payload = _read_confined(raw_path, root, maximum_bytes)
        value = json.loads(payload)
    except (OSError, UnicodeDecodeError, json.JSONDecodeError, ValueError) as error:
        raise ReaddyCalibrationEvidenceInvalid(
            f"ReaddyCalibrationEvidenceInvalid: cannot read {raw_path}"
        ) from error
    if not isinstance(value, dict):
        raise ReaddyCalibrationEvidenceInvalid(
            f"ReaddyCalibrationEvidenceInvalid: {raw_path} is not an object"
        )
    return path, payload, value


def _expected_evidence_runs(
    config: dict[str, Any],
    config_sha256: str,
    lock: dict[str, Any],
    stage: str,
) -> dict[str, dict[str, Any]]:
    design = config[stage]
    conditions = list(
        zip(
            design["concentrations_micromolar"],
            design["box_lengths_micrometers"],
            strict=True,
        )
    )
    if stage == "training":
        rate_pairs = [
            (float(fusion), float(fission))
            for fusion in design["fusion_rate_candidates_per_s"]
            for fission in design["fission_rate_candidates_per_s"]
        ]
    else:
        rate_pairs = [
            (
                float(lock["locked_fusion_rate_per_s"]),
                float(lock["locked_fission_rate_per_s"]),
            )
        ]
    evidence_root = _output_path(config["output"]["evidence_directory"])
    directory = evidence_root / config_sha256 / stage
    expected: dict[str, dict[str, Any]] = {}
    for fusion_rate, fission_rate in rate_pairs:
        for condition_index, (concentration, length) in enumerate(conditions):
            for seed in design["seeds"]:
                run_id = (
                    f"{stage}-c{condition_index:02d}-seed{int(seed)}-"
                    f"fusion{fusion_rate:.8g}-fission{fission_rate:.8g}"
                )
                relative_path = str(
                    (directory / f"{run_id}.json").relative_to(PROJECT_ROOT)
                )
                expected[relative_path] = {
                    "run_id": run_id,
                    "stage": stage,
                    "condition_index": condition_index,
                    "initial_position_seed": int(seed),
                    "concentration_requested_micromolar": float(concentration),
                    "box_length_micrometers": float(length),
                    "steps": int(design["steps"]),
                    "fusion_rate_per_s": fusion_rate,
                    "fission_rate_per_s": fission_rate,
                }
    return expected


def _verify_evidence_manifest(
    config: dict[str, Any],
    config_sha256: str,
    lock: dict[str, Any],
    stage: str,
    manifest: Any,
    lock_mtime_ns: int,
) -> list[dict[str, Any]]:
    expected = _expected_evidence_runs(config, config_sha256, lock, stage)
    if not isinstance(manifest, list) or len(manifest) != len(expected):
        raise ReaddyCalibrationEvidenceInvalid(
            f"ReaddyCalibrationEvidenceInvalid: {stage} run count differs"
        )
    seen: set[str] = set()
    runs: list[dict[str, Any]] = []
    for record in manifest:
        if not isinstance(record, dict) or set(record) != {"path", "sha256"}:
            raise ReaddyCalibrationEvidenceInvalid(
                f"ReaddyCalibrationEvidenceInvalid: malformed {stage} manifest record"
            )
        raw_path = record.get("path")
        claimed_file_sha256 = record.get("sha256")
        if (
            not isinstance(raw_path, str)
            or raw_path not in expected
            or raw_path in seen
            or not isinstance(claimed_file_sha256, str)
            or len(claimed_file_sha256) != 64
        ):
            raise ReaddyCalibrationEvidenceInvalid(
                f"ReaddyCalibrationEvidenceInvalid: unexpected {stage} run identity"
            )
        seen.add(raw_path)
        path, payload, run = _read_evidence_json(
            raw_path,
            RUN_ROOT,
            int(config["limits"]["maximum_output_bytes"]),
        )
        if _sha256(payload) != claimed_file_sha256:
            raise ReaddyCalibrationEvidenceInvalid(
                f"ReaddyCalibrationEvidenceInvalid: {stage} file digest differs"
            )
        if run.get("schema") != "sema.readdy-calibration-run/v1":
            raise ReaddyCalibrationEvidenceInvalid(
                f"ReaddyCalibrationEvidenceInvalid: unsupported {stage} run"
            )
        claimed_run_sha256 = run.get("run_sha256")
        logical_run = {key: value for key, value in run.items() if key != "run_sha256"}
        if claimed_run_sha256 != _canonical_sha256(logical_run):
            raise ReaddyCalibrationEvidenceInvalid(
                f"ReaddyCalibrationEvidenceInvalid: {stage} logical digest differs"
            )
        binding = expected[raw_path]
        if any(run.get(key) != value for key, value in binding.items()):
            raise ReaddyCalibrationEvidenceInvalid(
                f"ReaddyCalibrationEvidenceInvalid: {stage} run binding differs"
            )
        engine = config["engine"]
        engine_binding = {
            "engine_rng_seed_control": "not_exposed_by_readdy_2.0.14_python_api",
            "timestep_s": float(engine["timestep_s"]),
            "reaction_radius_micrometers": float(
                engine["reaction_radius_micrometers"]
            ),
            "product_distance_micrometers": float(
                engine["product_distance_micrometers"]
            ),
        }
        if any(run.get(key) != value for key, value in engine_binding.items()):
            raise ReaddyCalibrationEvidenceInvalid(
                f"ReaddyCalibrationEvidenceInvalid: {stage} engine binding differs"
            )
        if stage == "heldout" and path.stat().st_mtime_ns <= lock_mtime_ns:
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: lock was not written before held-out evidence"
            )
        runs.append(run)
    if seen != set(expected):
        raise ReaddyCalibrationEvidenceInvalid(
            f"ReaddyCalibrationEvidenceInvalid: {stage} manifest is incomplete"
        )
    return runs


def _verify_calibration_evidence(
    config: dict[str, Any],
    config_payload: bytes,
    direct: dict[str, Any],
    *,
    sources: dict[str, Any] | None = None,
    package: dict[str, Any] | None = None,
) -> None:
    try:
        config_sha256 = _sha256(config_payload)
        observed_sources = sources if sources is not None else _verify_sources(config)
        observed_package = package if package is not None else _package_manifest(config)
        claimed_result_sha256 = direct.get("result_sha256")
        logical_result = {
            key: value for key, value in direct.items() if key != "result_sha256"
        }
        if (
            direct.get("schema") != SCHEMA
            or direct.get("profile_id") != config["id"]
            or direct.get("config_sha256") != config_sha256
            or claimed_result_sha256 != _canonical_sha256(logical_result)
        ):
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: direct result identity differs"
            )
        if direct.get("source_digests") != observed_sources:
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: source identity differs"
            )
        if direct.get("package_manifest") != observed_package:
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: package identity differs"
            )
        calibration_lock = direct.get("calibration_lock")
        if not isinstance(calibration_lock, dict):
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: calibration lock is missing"
            )
        configured_lock_path = _output_path(config["output"]["lock_path"])
        lock_path, lock_payload, lock = _read_evidence_json(
            str(calibration_lock.get("path", "")),
            RUN_ROOT,
            int(config["limits"]["maximum_output_bytes"]),
        )
        if lock_path != configured_lock_path:
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: calibration lock path differs"
            )
        if _sha256(lock_payload) != calibration_lock.get("file_sha256"):
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: calibration lock file digest differs"
            )
        claimed_lock_sha256 = lock.get("lock_sha256")
        logical_lock = {
            key: value for key, value in lock.items() if key != "lock_sha256"
        }
        if (
            lock.get("schema") != "sema.readdy-calibration-lock/v1"
            or claimed_lock_sha256 != _canonical_sha256(logical_lock)
            or claimed_lock_sha256 != calibration_lock.get("lock_sha256")
            or lock.get("profile_id") != config["id"]
            or lock.get("config_sha256") != config_sha256
            or lock.get("source_digests")
            != {
                key: observed_sources[key]
                for key in (
                    "phase8_profile_sha256",
                    "molecular_file_sha256",
                    "molecular_result_sha256",
                )
            }
            or lock.get("package_tree_sha256")
            != observed_package["distribution_tree_sha256"]
            or lock.get("heldout_inspected_before_lock") is not False
            or calibration_lock.get("heldout_inspected_before_lock") is not False
            or calibration_lock.get("phase8_source_snapshot_path")
            != observed_sources["phase8_profile_path"]
            or calibration_lock.get("phase8_source_snapshot_sha256")
            != observed_sources["phase8_profile_sha256"]
            or calibration_lock.get("phase8_source_snapshot_bytes")
            != PHASE8_SOURCE_SNAPSHOT.stat().st_size
            or calibration_lock.get("phase8_source_snapshot_provenance")
            != observed_sources["phase8_profile_provenance"]
        ):
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: calibration lock identity differs"
            )
        training = config["training"]
        expected_training_conditions = [
            {
                "concentration_micromolar": float(concentration),
                "box_length_micrometers": float(length),
            }
            for concentration, length in zip(
                training["concentrations_micromolar"],
                training["box_lengths_micrometers"],
                strict=True,
            )
        ]
        candidate_summary = lock.get("candidate_summary")
        expected_rate_pairs = {
            (float(fusion), float(fission))
            for fusion in training["fusion_rate_candidates_per_s"]
            for fission in training["fission_rate_candidates_per_s"]
        }
        if not isinstance(candidate_summary, list):
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: candidate summary is missing"
            )
        observed_rate_pairs = {
            (
                float(candidate["fusion_rate_per_s"]),
                float(candidate["fission_rate_per_s"]),
            )
            for candidate in candidate_summary
        }
        selected = min(candidate_summary, key=lambda candidate: candidate["objective"])
        if (
            len(candidate_summary) != len(expected_rate_pairs)
            or observed_rate_pairs != expected_rate_pairs
            or lock.get("selection_objective") != training["selection_objective"]
            or lock.get("training_conditions") != expected_training_conditions
            or lock.get("training_seeds")
            != [int(seed) for seed in training["seeds"]]
            or float(lock.get("locked_fusion_rate_per_s")) != selected["fusion_rate_per_s"]
            or float(lock.get("locked_fission_rate_per_s"))
            != selected["fission_rate_per_s"]
            or calibration_lock.get("locked_fusion_rate_per_s")
            != selected["fusion_rate_per_s"]
            or calibration_lock.get("locked_fission_rate_per_s")
            != selected["fission_rate_per_s"]
        ):
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: preregistered selection differs"
            )
        training_manifest = direct.get("training_evidence_manifest")
        heldout_manifest = direct.get("heldout_evidence_manifest")
        if lock.get("training_evidence_manifest") != training_manifest:
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: training manifest differs from lock"
            )
        evidence_sha256 = _canonical_sha256(
            {
                "lock": calibration_lock,
                "training": training_manifest,
                "heldout": heldout_manifest,
            }
        )
        if direct.get("evidence_sha256") != evidence_sha256:
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: evidence digest differs"
            )
        lock_mtime_ns = lock_path.stat().st_mtime_ns
        training_runs = _verify_evidence_manifest(
            config,
            config_sha256,
            lock,
            "training",
            training_manifest,
            lock_mtime_ns,
        )
        heldout_runs = _verify_evidence_manifest(
            config,
            config_sha256,
            lock,
            "heldout",
            heldout_manifest,
            lock_mtime_ns,
        )
        factor = float(
            config["target"]["particles_per_micromolar_cubic_micrometer"]
        )
        recomputed_candidates: list[dict[str, Any]] = []
        for fusion_rate in training["fusion_rate_candidates_per_s"]:
            for fission_rate in training["fission_rate_candidates_per_s"]:
                subset = [
                    run
                    for run in training_runs
                    if run["fusion_rate_per_s"] == float(fusion_rate)
                    and run["fission_rate_per_s"] == float(fission_rate)
                ]
                pooled = _pooled_rates(subset, factor)
                objective = (
                    math.log(
                        max(pooled["association_rate_per_micromolar_s"], 1e-300)
                        / float(
                            config["target"][
                                "association_rate_per_micromolar_s"
                            ]
                        )
                    )
                    ** 2
                    + math.log(
                        max(pooled["dissociation_rate_per_s"], 1e-300)
                        / float(config["target"]["dissociation_rate_per_s"])
                    )
                    ** 2
                )
                recomputed_candidates.append(
                    {
                        "fusion_rate_per_s": float(fusion_rate),
                        "fission_rate_per_s": float(fission_rate),
                        "objective": objective,
                        **pooled,
                    }
                )
        heldout_rates = {
            **_pooled_rates(heldout_runs, factor),
            **_bootstrap_intervals(
                heldout_runs,
                factor,
                int(config["heldout"]["bootstrap_replicates"]),
                int(config["heldout"]["bootstrap_seed"]),
            ),
        }
        if (
            recomputed_candidates != candidate_summary
            or direct.get("heldout_rates") != heldout_rates
        ):
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: retained metrics differ from runs"
            )
        expected_training_runs = _expected_evidence_runs(
            config, config_sha256, lock, "training"
        )
        expected_heldout_runs = _expected_evidence_runs(
            config, config_sha256, lock, "heldout"
        )
        if (
            direct.get("training_design", {}).get("runs")
            != len(expected_training_runs)
            or direct.get("heldout_design", {}).get("runs")
            != len(expected_heldout_runs)
            or direct.get("heldout_design", {}).get("parameters_locked_before_execution")
            is not True
            or direct.get("heldout_design", {}).get("disjoint_from_training") is not True
        ):
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: evidence run design differs"
            )
    except ReaddyCalibrationEvidenceInvalid:
        raise
    except (KeyError, OSError, RuntimeError, TypeError, ValueError) as error:
        raise ReaddyCalibrationEvidenceInvalid(
            "ReaddyCalibrationEvidenceInvalid: malformed retained calibration evidence"
        ) from error


def _particle_count(concentration: float, length: float, factor: float) -> int:
    return max(2, int(round(concentration * length**3 * factor)))


def _axis_ks(values: np.ndarray) -> float:
    if values.size == 0:
        return 1.0
    ordered = np.sort(values)
    n = ordered.size
    upper = np.arange(1, n + 1, dtype=float) / n
    lower = np.arange(0, n, dtype=float) / n
    return float(max(np.max(upper - ordered), np.max(ordered - lower)))


def _integrated_autocorrelation(values: np.ndarray) -> float:
    if values.size < 4:
        return float(values.size or 1)
    centered = values.astype(float) - float(np.mean(values))
    variance = float(np.dot(centered, centered) / centered.size)
    if variance <= 0.0:
        return 1.0
    tau = 1.0
    for lag in range(1, min(values.size // 2, 1000)):
        covariance = float(np.dot(centered[:-lag], centered[lag:])) / (
            values.size - lag
        )
        rho = covariance / variance
        if rho <= 0.0:
            break
        tau += 2.0 * rho
    return max(1.0, tau)


def _equilibrium(total_units: float, kd: float) -> tuple[float, float]:
    monomer = (-kd + math.sqrt(kd**2 + 8.0 * kd * total_units)) / 4.0
    return monomer, monomer**2 / kd


def _reaction_total(values: Any, name: str) -> int:
    try:
        return int(values[0].get(name, 0))
    except (AttributeError, IndexError, KeyError, TypeError):
        return 0


def _run_readdy(
    config: dict[str, Any],
    *,
    stage: str,
    condition_index: int,
    concentration: float,
    length: float,
    seed: int,
    steps: int,
    fusion_rate: float,
    fission_rate: float,
    output_directory: Path,
) -> tuple[dict[str, Any], Path]:
    import readdy

    engine = config["engine"]
    target = config["target"]
    limits = config["limits"]
    factor = float(target["particles_per_micromolar_cubic_micrometer"])
    particle_count = _particle_count(concentration, length, factor)
    if particle_count > int(limits["maximum_particles_per_run"]):
        raise ValueError("ResourceLimit: particle count exceeds contract")
    system = readdy.ReactionDiffusionSystem(
        [length, length, length], unit_system=None
    )
    system.periodic_boundary_conditions = [True, True, True]
    system.add_species(
        "M", diffusion_constant=float(engine["monomer_diffusion_micrometers2_per_s"])
    )
    system.add_species(
        "D", diffusion_constant=float(engine["dimer_diffusion_micrometers2_per_s"])
    )
    system.reactions.add_fusion(
        name="association",
        type_from1="M",
        type_from2="M",
        type_to="D",
        rate=fusion_rate,
        educt_distance=float(engine["reaction_radius_micrometers"]),
    )
    system.reactions.add_fission(
        name="dissociation",
        type_from="D",
        type_to1="M",
        type_to2="M",
        rate=fission_rate,
        product_distance=float(engine["product_distance_micrometers"]),
    )
    simulation = system.simulation(kernel=str(engine["kernel"]))
    simulation.show_progress = False
    rng = np.random.default_rng(seed)
    margin = np.finfo(float).eps * length
    positions = rng.uniform(
        -length / 2.0 + margin,
        length / 2.0 - margin,
        size=(particle_count, 3),
    )
    simulation.add_particles(type="M", positions=positions)
    counts: list[list[int]] = []
    association_events = 0
    dissociation_events = 0
    spatial_frame_ks: list[float] = []
    spatial_histogram = np.zeros((3, 10), dtype=np.int64)
    radial_second_moments: list[float] = []

    def observe_counts(values: Any) -> None:
        counts.append([int(values[0]), int(values[1])])

    def observe_reactions(values: Any) -> None:
        nonlocal association_events, dissociation_events
        association_events += _reaction_total(values, "association")
        dissociation_events += _reaction_total(values, "dissociation")

    def observe_particles(positions: Any) -> None:
        frame_positions = np.asarray(
            [[float(coordinate) for coordinate in position] for position in positions]
        )
        if frame_positions.size == 0:
            return
        unit_positions = np.clip(frame_positions / length + 0.5, 0.0, 1.0)
        spatial_frame_ks.append(
            max(_axis_ks(unit_positions[:, axis]) for axis in range(3))
        )
        for axis in range(3):
            spatial_histogram[axis] += np.histogram(
                unit_positions[:, axis], bins=10, range=(0.0, 1.0)
            )[0]
        radial_second_moments.append(
            float(np.mean(np.sum((unit_positions - 0.5) ** 2, axis=1)))
        )

    population_stride = int(engine["population_stride_steps"])
    spatial_stride = int(engine["spatial_stride_steps"])
    simulation.observe.number_of_particles(
        stride=population_stride,
        types=["M", "D"],
        callback=observe_counts,
        save=False,
    )
    simulation.observe.reaction_counts(
        stride=1, callback=observe_reactions, save=False
    )
    simulation.observe.particle_positions(
        stride=spatial_stride, types=None, callback=observe_particles, save=False
    )
    started = time.monotonic()
    dt = float(engine["timestep_s"])
    simulation.run(n_steps=steps, timestep=dt, show_summary=False)
    runtime = time.monotonic() - started
    count_array = np.asarray(counts, dtype=np.int64)
    if count_array.ndim != 2 or count_array.shape[0] < 2:
        raise RuntimeError("ReaddyCalibrationRunFailed: population observable missing")
    sample_dt = dt * population_stride
    monomers = count_array[:, 0].astype(float)
    dimers = count_array[:, 1].astype(float)
    pair_values = monomers * (monomers - 1.0) / 2.0
    pair_exposure = float(np.trapezoid(pair_values, dx=sample_dt))
    dimer_exposure = float(np.trapezoid(dimers, dx=sample_dt))
    volume = length**3
    association_rate = (
        association_events * factor * volume / (2.0 * pair_exposure)
        if pair_exposure > 0.0
        else 0.0
    )
    dissociation_rate = (
        dissociation_events / dimer_exposure if dimer_exposure > 0.0 else 0.0
    )
    kd = dissociation_rate / association_rate if association_rate > 0.0 else math.inf
    burn_index = count_array.shape[0] // 2
    post_dimer = dimers[burn_index:]
    tau = _integrated_autocorrelation(post_dimer)
    ess = float(post_dimer.size / tau)
    midpoint = burn_index + post_dimer.size // 2
    first_mean = float(np.mean(dimers[burn_index:midpoint]))
    second_mean = float(np.mean(dimers[midpoint:]))
    split_relative = abs(first_mean - second_mean) / max(
        1.0, (first_mean + second_mean) / 2.0
    )
    total_concentration = particle_count / (factor * volume)
    equilibrium_monomer, equilibrium_dimer = _equilibrium(
        total_concentration, float(target["kd_micromolar"])
    )
    observed_monomer = float(np.mean(monomers[burn_index:]) / (factor * volume))
    observed_dimer = float(np.mean(dimers[burn_index:]) / (factor * volume))
    mass = monomers + 2.0 * dimers
    mass_residual = float(np.max(np.abs(mass - particle_count)) / particle_count)
    run_id = (
        f"{stage}-c{condition_index:02d}-seed{seed}-"
        f"fusion{fusion_rate:.8g}-fission{fission_rate:.8g}"
    )
    result: dict[str, Any] = {
        "schema": "sema.readdy-calibration-run/v1",
        "run_id": run_id,
        "stage": stage,
        "condition_index": condition_index,
        "initial_position_seed": seed,
        "engine_rng_seed_control": "not_exposed_by_readdy_2.0.14_python_api",
        "concentration_requested_micromolar": concentration,
        "total_concentration_realized_micromolar": total_concentration,
        "box_length_micrometers": length,
        "volume_cubic_micrometers": volume,
        "initial_monomer_particles": particle_count,
        "steps": steps,
        "timestep_s": dt,
        "duration_s": steps * dt,
        "fusion_rate_per_s": fusion_rate,
        "fission_rate_per_s": fission_rate,
        "reaction_radius_micrometers": float(engine["reaction_radius_micrometers"]),
        "product_distance_micrometers": float(engine["product_distance_micrometers"]),
        "association_events": association_events,
        "dissociation_events": dissociation_events,
        "unordered_monomer_pair_exposure_pair_s": pair_exposure,
        "dimer_exposure_particle_s": dimer_exposure,
        "association_rate_per_micromolar_s": association_rate,
        "dissociation_rate_per_s": dissociation_rate,
        "kd_micromolar": kd,
        "association_estimator": (
            "events * (602.214076 particles/(uM*um^3)) * volume_um3 "
            "/ (2 * integral choose(N_M,2) dt)"
        ),
        "dissociation_estimator": "events / integral N_D dt",
        "population_sample_dt_s": sample_dt,
        "population_trajectory": count_array.tolist(),
        "observed_post_burn_monomer_micromolar": observed_monomer,
        "observed_post_burn_dimer_micromolar": observed_dimer,
        "expected_equilibrium_monomer_micromolar": equilibrium_monomer,
        "expected_equilibrium_dimer_micromolar": equilibrium_dimer,
        "mass_relative_residual": mass_residual,
        "integrated_autocorrelation_time_samples": tau,
        "effective_samples": ess,
        "split_mean_relative_difference": split_relative,
        "spatial_frame_axis_ks": spatial_frame_ks,
        "spatial_axis_histogram_10_bins": spatial_histogram.tolist(),
        "spatial_radial_second_moments": radial_second_moments,
        "spatial_max_axis_ks": max(spatial_frame_ks, default=1.0),
        "spatial_mean_radial_second_moment": float(
            np.mean(radial_second_moments)
        )
        if radial_second_moments
        else math.inf,
        "runtime_seconds": runtime,
    }
    result["run_sha256"] = _canonical_sha256(result)
    output_directory.mkdir(parents=True, exist_ok=True)
    output_path = output_directory / f"{run_id}.json"
    payload = json.dumps(result, indent=2, sort_keys=True).encode() + b"\n"
    if len(payload) > int(limits["maximum_output_bytes"]):
        raise ValueError("ResourceLimit: per-run output exceeds contract")
    output_path.write_bytes(payload)
    return result, output_path


def _pooled_rates(runs: list[dict[str, Any]], factor: float) -> dict[str, float]:
    association_events = sum(int(run["association_events"]) for run in runs)
    dissociation_events = sum(int(run["dissociation_events"]) for run in runs)
    association_denominator = sum(
        2.0
        * float(run["unordered_monomer_pair_exposure_pair_s"])
        / (factor * float(run["volume_cubic_micrometers"]))
        for run in runs
    )
    dimer_exposure = sum(float(run["dimer_exposure_particle_s"]) for run in runs)
    association_rate = (
        association_events / association_denominator
        if association_denominator > 0.0
        else 0.0
    )
    dissociation_rate = (
        dissociation_events / dimer_exposure if dimer_exposure > 0.0 else 0.0
    )
    return {
        "association_events": association_events,
        "dissociation_events": dissociation_events,
        "association_rate_per_micromolar_s": association_rate,
        "dissociation_rate_per_s": dissociation_rate,
        "kd_micromolar": dissociation_rate / association_rate
        if association_rate > 0.0
        else math.inf,
    }


def _bootstrap_intervals(
    runs: list[dict[str, Any]], factor: float, replicates: int, seed: int
) -> dict[str, list[float]]:
    rng = np.random.default_rng(seed)
    estimates = np.empty((replicates, 3), dtype=float)
    for index in range(replicates):
        selected = [runs[item] for item in rng.integers(0, len(runs), len(runs))]
        pooled = _pooled_rates(selected, factor)
        estimates[index] = (
            pooled["association_rate_per_micromolar_s"],
            pooled["dissociation_rate_per_s"],
            pooled["kd_micromolar"],
        )
    return {
        "association_rate_95_ci": np.quantile(estimates[:, 0], [0.025, 0.975])
        .astype(float)
        .tolist(),
        "dissociation_rate_95_ci": np.quantile(estimates[:, 1], [0.025, 0.975])
        .astype(float)
        .tolist(),
        "kd_95_ci": np.quantile(estimates[:, 2], [0.025, 0.975])
        .astype(float)
        .tolist(),
    }


def _relative_error(observed: float, target: float) -> float:
    return abs(observed - target) / target


def _in_interval(target: float, interval: list[float]) -> bool:
    return float(interval[0]) <= target <= float(interval[1])


def _write_json(path: Path, value: dict[str, Any], maximum_bytes: int) -> bytes:
    payload = json.dumps(value, indent=2, sort_keys=True).encode() + b"\n"
    if len(payload) > maximum_bytes:
        raise ValueError("ResourceLimit: calibration output exceeds contract")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(payload)
    return payload


def evaluate_profile(config_path: str) -> dict[str, Any]:
    config, config_payload = _load_config(config_path)
    sources = _verify_sources(config)
    package = _package_manifest(config)
    config_sha256 = _sha256(config_payload)
    maximum_runtime = float(config["limits"]["maximum_runtime_seconds"])
    maximum_bytes = int(config["limits"]["maximum_output_bytes"])
    factor = float(config["target"]["particles_per_micromolar_cubic_micrometer"])
    started = time.monotonic()
    evidence_root = _output_path(config["output"]["evidence_directory"])
    evidence_directory = evidence_root / config_sha256
    training_directory = evidence_directory / "training"
    heldout_directory = evidence_directory / "heldout"
    training = config["training"]
    training_runs: list[dict[str, Any]] = []
    training_files: list[Path] = []
    conditions = list(
        zip(
            training["concentrations_micromolar"],
            training["box_lengths_micrometers"],
            strict=True,
        )
    )
    for fusion_rate in training["fusion_rate_candidates_per_s"]:
        for fission_rate in training["fission_rate_candidates_per_s"]:
            for condition_index, (concentration, length) in enumerate(conditions):
                for seed in training["seeds"]:
                    run, path = _run_readdy(
                        config,
                        stage="training",
                        condition_index=condition_index,
                        concentration=float(concentration),
                        length=float(length),
                        seed=int(seed),
                        steps=int(training["steps"]),
                        fusion_rate=float(fusion_rate),
                        fission_rate=float(fission_rate),
                        output_directory=training_directory,
                    )
                    training_runs.append(run)
                    training_files.append(path)
                    if time.monotonic() - started > maximum_runtime:
                        raise TimeoutError("ResourceLimit: calibration runtime exceeded")
    target = config["target"]
    candidates: list[dict[str, Any]] = []
    for fusion_rate in training["fusion_rate_candidates_per_s"]:
        for fission_rate in training["fission_rate_candidates_per_s"]:
            subset = [
                run
                for run in training_runs
                if run["fusion_rate_per_s"] == float(fusion_rate)
                and run["fission_rate_per_s"] == float(fission_rate)
            ]
            pooled = _pooled_rates(subset, factor)
            association = pooled["association_rate_per_micromolar_s"]
            dissociation = pooled["dissociation_rate_per_s"]
            objective = (
                math.log(max(association, 1e-300) / float(target["association_rate_per_micromolar_s"]))
                ** 2
                + math.log(max(dissociation, 1e-300) / float(target["dissociation_rate_per_s"]))
                ** 2
            )
            candidates.append(
                {
                    "fusion_rate_per_s": float(fusion_rate),
                    "fission_rate_per_s": float(fission_rate),
                    "objective": objective,
                    **pooled,
                }
            )
    selected = min(candidates, key=lambda row: row["objective"])
    training_manifest = [
        {"path": str(path.relative_to(PROJECT_ROOT)), "sha256": _sha256(path.read_bytes())}
        for path in training_files
    ]
    lock: dict[str, Any] = {
        "schema": "sema.readdy-calibration-lock/v1",
        "profile_id": config["id"],
        "config_sha256": config_sha256,
        "source_digests": {
            key: sources[key]
            for key in (
                "phase8_profile_sha256",
                "molecular_file_sha256",
                "molecular_result_sha256",
            )
        },
        "package_tree_sha256": package["distribution_tree_sha256"],
        "selection_objective": training["selection_objective"],
        "training_conditions": [
            {"concentration_micromolar": float(c), "box_length_micrometers": float(length)}
            for c, length in conditions
        ],
        "training_seeds": [int(seed) for seed in training["seeds"]],
        "candidate_summary": candidates,
        "locked_fusion_rate_per_s": selected["fusion_rate_per_s"],
        "locked_fission_rate_per_s": selected["fission_rate_per_s"],
        "training_evidence_manifest": training_manifest,
        "heldout_inspected_before_lock": False,
    }
    lock["lock_sha256"] = _canonical_sha256(lock)
    lock_path = _output_path(config["output"]["lock_path"])
    lock_payload = _write_json(lock_path, lock, maximum_bytes)
    heldout = config["heldout"]
    heldout_conditions = list(
        zip(
            heldout["concentrations_micromolar"],
            heldout["box_lengths_micrometers"],
            strict=True,
        )
    )
    heldout_runs: list[dict[str, Any]] = []
    heldout_files: list[Path] = []
    for condition_index, (concentration, length) in enumerate(heldout_conditions):
        for seed in heldout["seeds"]:
            run, path = _run_readdy(
                config,
                stage="heldout",
                condition_index=condition_index,
                concentration=float(concentration),
                length=float(length),
                seed=int(seed),
                steps=int(heldout["steps"]),
                fusion_rate=float(selected["fusion_rate_per_s"]),
                fission_rate=float(selected["fission_rate_per_s"]),
                output_directory=heldout_directory,
            )
            heldout_runs.append(run)
            heldout_files.append(path)
            if time.monotonic() - started > maximum_runtime:
                raise TimeoutError("ResourceLimit: qualification runtime exceeded")
    pooled = _pooled_rates(heldout_runs, factor)
    intervals = _bootstrap_intervals(
        heldout_runs,
        factor,
        int(heldout["bootstrap_replicates"]),
        int(heldout["bootstrap_seed"]),
    )
    validation = config["validation"]
    association_error = _relative_error(
        pooled["association_rate_per_micromolar_s"],
        float(target["association_rate_per_micromolar_s"]),
    )
    dissociation_error = _relative_error(
        pooled["dissociation_rate_per_s"], float(target["dissociation_rate_per_s"])
    )
    kd_error = _relative_error(pooled["kd_micromolar"], float(target["kd_micromolar"]))
    condition_summaries: list[dict[str, Any]] = []
    concentration_errors: list[float] = []
    for condition_index, (concentration, length) in enumerate(heldout_conditions):
        subset = [
            run for run in heldout_runs if run["condition_index"] == condition_index
        ]
        condition_rates = _pooled_rates(subset, factor)
        expected_dimer = float(subset[0]["expected_equilibrium_dimer_micromolar"])
        observed_dimer = float(
            np.mean([run["observed_post_burn_dimer_micromolar"] for run in subset])
        )
        concentration_error = _relative_error(observed_dimer, expected_dimer)
        concentration_errors.append(concentration_error)
        condition_summaries.append(
            {
                "condition_index": condition_index,
                "concentration_requested_micromolar": float(concentration),
                "box_length_micrometers": float(length),
                "replicates": len(subset),
                "expected_equilibrium_dimer_micromolar": expected_dimer,
                "observed_equilibrium_dimer_micromolar": observed_dimer,
                "equilibrium_dimer_relative_error": concentration_error,
                **condition_rates,
            }
        )
    max_spatial_ks = max(run["spatial_max_axis_ks"] for run in heldout_runs)
    radial_residual = max(
        abs(float(run["spatial_mean_radial_second_moment"]) - 0.25)
        for run in heldout_runs
    )
    max_split = max(run["split_mean_relative_difference"] for run in heldout_runs)
    total_ess = sum(run["effective_samples"] for run in heldout_runs)
    rate_pass = association_error <= float(
        validation["maximum_rate_relative_error"]
    ) and dissociation_error <= float(validation["maximum_rate_relative_error"])
    kd_pass = kd_error <= float(validation["maximum_kd_relative_error"])
    ci_pass = all(
        (
            _in_interval(
                float(target["association_rate_per_micromolar_s"]),
                intervals["association_rate_95_ci"],
            ),
            _in_interval(
                float(target["dissociation_rate_per_s"]),
                intervals["dissociation_rate_95_ci"],
            ),
            _in_interval(float(target["kd_micromolar"]), intervals["kd_95_ci"]),
        )
    )
    if not bool(validation["require_target_in_95_percent_ci"]):
        ci_pass = True
    concentration_pass = max(concentration_errors) <= float(
        validation["maximum_equilibrium_concentration_relative_error"]
    )
    spatial_pass = max_spatial_ks <= float(
        validation["maximum_axis_uniform_ks"]
    ) and radial_residual <= float(
        validation["maximum_radial_second_moment_residual"]
    )
    convergence_pass = max_split <= float(
        validation["maximum_split_mean_relative_difference"]
    ) and total_ess >= float(validation["minimum_total_effective_samples"])
    event_count_pass = pooled["association_events"] >= int(
        validation["minimum_association_events"]
    ) and pooled["dissociation_events"] >= int(
        validation["minimum_dissociation_events"]
    )
    gates = {
        "rate_pass": rate_pass,
        "kd_pass": kd_pass,
        "uncertainty_ci_pass": ci_pass,
        "concentration_pass": concentration_pass,
        "spatial_pass": spatial_pass,
        "convergence_pass": convergence_pass,
        "event_count_pass": event_count_pass,
    }
    qualification_pass = all(gates.values())
    blockers = [name for name, passed in gates.items() if not passed]
    heldout_manifest = [
        {"path": str(path.relative_to(PROJECT_ROOT)), "sha256": _sha256(path.read_bytes())}
        for path in heldout_files
    ]
    runtime = time.monotonic() - started
    result: dict[str, Any] = {
        "schema": SCHEMA,
        "profile_id": config["id"],
        "config_sha256": config_sha256,
        "source_digests": sources,
        "package_manifest": package,
        "unit_mapping": {
            "avogadro_per_mole": float(target["avogadro_per_mole"]),
            "liters_per_cubic_micrometer": float(
                target["liters_per_cubic_micrometer"]
            ),
            "particles_per_micromolar_cubic_micrometer": factor,
            "derivation": (
                "N_A * 1e-6 mol/L per uM * 1e-15 L/um^3 = "
                "602.214076 particles/(uM*um^3)"
            ),
            "association_estimator": (
                "k_on = events * 602.214076 * V_um3 / "
                "(2 * integral choose(N_M,2) dt)"
            ),
            "dissociation_estimator": "k_off = events / integral N_D dt",
            "kd_estimator": "Kd_uM = k_off_s^-1 / k_on_uM^-1_s^-1",
        },
        "target": {
            "association_rate_per_micromolar_s": float(
                target["association_rate_per_micromolar_s"]
            ),
            "dissociation_rate_per_s": float(target["dissociation_rate_per_s"]),
            "kd_micromolar": float(target["kd_micromolar"]),
        },
        "training_design": {
            "conditions": lock["training_conditions"],
            "seeds": lock["training_seeds"],
            "fusion_rate_candidates_per_s": list(
                training["fusion_rate_candidates_per_s"]
            ),
            "fission_rate_candidates_per_s": list(
                training["fission_rate_candidates_per_s"]
            ),
            "runs": len(training_runs),
            "steps_per_run": int(training["steps"]),
        },
        "calibration_lock": {
            "path": str(lock_path.relative_to(PROJECT_ROOT)),
            "file_sha256": _sha256(lock_payload),
            "lock_sha256": lock["lock_sha256"],
            "locked_fusion_rate_per_s": selected["fusion_rate_per_s"],
            "locked_fission_rate_per_s": selected["fission_rate_per_s"],
            "heldout_inspected_before_lock": False,
            "phase8_source_snapshot_path": sources["phase8_profile_path"],
            "phase8_source_snapshot_sha256": sources["phase8_profile_sha256"],
            "phase8_source_snapshot_bytes": PHASE8_SOURCE_SNAPSHOT.stat().st_size,
            "phase8_source_snapshot_provenance": sources[
                "phase8_profile_provenance"
            ],
        },
        "heldout_design": {
            "conditions": [
                {
                    "concentration_micromolar": float(c),
                    "box_length_micrometers": float(length),
                }
                for c, length in heldout_conditions
            ],
            "seeds": [int(seed) for seed in heldout["seeds"]],
            "runs": len(heldout_runs),
            "steps_per_run": int(heldout["steps"]),
            "disjoint_from_training": True,
            "parameters_locked_before_execution": True,
        },
        "heldout_rates": {**pooled, **intervals},
        "condition_summaries": condition_summaries,
        "statistics": {
            "association_relative_error": association_error,
            "dissociation_relative_error": dissociation_error,
            "kd_relative_error": kd_error,
            "maximum_equilibrium_dimer_relative_error": max(concentration_errors),
            "maximum_spatial_axis_ks": max_spatial_ks,
            "maximum_spatial_radial_second_moment_residual": radial_residual,
            "maximum_split_mean_relative_difference": max_split,
            "total_effective_samples": total_ess,
            "maximum_integrated_autocorrelation_time_samples": max(
                run["integrated_autocorrelation_time_samples"]
                for run in heldout_runs
            ),
            "bootstrap_replicates": int(heldout["bootstrap_replicates"]),
            "bootstrap_seed": int(heldout["bootstrap_seed"]),
        },
        "gates": gates,
        "qualification_pass": qualification_pass,
        "failure_type": "" if qualification_pass else "ReaddyQualificationFailed",
        "blockers": blockers,
        "phase8_scientific_validation": False,
        "scientific_validated": False,
        "scientific_validation_scope": (
            "Calibration qualification only; independent biological validation remains required"
        ),
        "training_evidence_manifest": training_manifest,
        "heldout_evidence_manifest": heldout_manifest,
        "runtime_seconds": runtime,
    }
    result["evidence_sha256"] = _canonical_sha256(
        {
            "lock": result["calibration_lock"],
            "training": training_manifest,
            "heldout": heldout_manifest,
        }
    )
    result["result_sha256"] = _canonical_sha256(result)
    return result


def write_direct(config_path: str, output_path: str) -> dict[str, Any]:
    config, config_payload = _load_config(config_path)
    output = _output_path(output_path)
    if output.exists():
        _, _, existing = _read_evidence_json(
            str(output),
            RUN_ROOT,
            int(config["limits"]["maximum_output_bytes"]),
        )
        _verify_calibration_evidence(config, config_payload, existing)
        return existing
    result = evaluate_profile(config_path)
    _verify_calibration_evidence(config, config_payload, result)
    _write_json(output, result, int(config["limits"]["maximum_output_bytes"]))
    return result


def run_profile(config_path: str, direct_path: str, output_path: str) -> dict[str, Any]:
    config, config_payload = _load_config(config_path)
    direct_file, direct_payload, direct = _read_evidence_json(
        direct_path, RUN_ROOT, int(config["limits"]["maximum_output_bytes"])
    )
    _verify_calibration_evidence(config, config_payload, direct)
    output = _output_path(output_path)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(direct_payload)
    if _sha256(output.read_bytes()) != _sha256(direct_file.read_bytes()):
        raise RuntimeError("ReaddyCalibrationParityFailure: output bytes differ")
    return direct


def main() -> None:
    import argparse

    parser = argparse.ArgumentParser()
    subparsers = parser.add_subparsers(dest="command", required=True)
    direct_parser = subparsers.add_parser("direct")
    direct_parser.add_argument("config")
    direct_parser.add_argument("output")
    sema_parser = subparsers.add_parser("sema")
    sema_parser.add_argument("config")
    sema_parser.add_argument("direct")
    sema_parser.add_argument("output")
    arguments = parser.parse_args()
    if arguments.command == "direct":
        result = write_direct(arguments.config, arguments.output)
    else:
        result = run_profile(arguments.config, arguments.direct, arguments.output)
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
