from __future__ import annotations

import hashlib
import importlib.metadata
import json
import math
import platform
import secrets
import time
import tomllib
from pathlib import Path
from typing import Any

import numpy as np

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs" / "readdy-calibration"
SCHEMA = "sema.readdy-calibration-result/v1"
ORDERING_SCHEMA = "sema.readdy-calibration-heldout-ordering/v1"
CHRONOLOGY_BLOCKER = "heldout_chronology_unproven"
CHRONOLOGY_FAILURE = "ReaddyCalibrationChronologyUnproven"
PHASE8_SOURCE_SNAPSHOT = RUN_ROOT / "source" / "mesoscopic.toml"
HISTORICAL_MOLECULAR_SOURCE_SNAPSHOT = (
    RUN_ROOT / "source" / "human_itc-preregistered.json"
)
NORMALIZED_MOLECULAR_SOURCE_SNAPSHOT = RUN_ROOT / "source" / "human_itc.json"
NORMALIZATION_OPERATION = (
    "replace_direct_oracle_path_with_project_relative_path_then_recompute_"
    "canonical_result_sha256"
)


class ReaddyCalibrationEvidenceInvalid(ValueError):
    """Retained calibration evidence failed identity or ordering verification."""


class ReaddyCalibrationOrderingInvalid(ReaddyCalibrationEvidenceInvalid):
    """A claimed held-out ordering binding is missing, malformed, or tampered."""


def _sha256(payload: bytes) -> str:
    return hashlib.sha256(payload).hexdigest()


def _canonical(value: Any) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def _canonical_sha256(value: Any) -> str:
    return _sha256(_canonical(value))


def _run_id(
    stage: str,
    condition_index: int,
    seed: int,
    fusion_rate: float,
    fission_rate: float,
) -> str:
    return (
        f"{stage}-c{condition_index:02d}-seed{seed}-"
        f"fusion{fusion_rate:.8g}-fission{fission_rate:.8g}"
    )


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
    if max(int(training["steps"]), int(heldout["steps"])) > int(limits["maximum_steps_per_run"]):
        raise ValueError("ResourceLimit: steps per run exceed contract")
    train_points = {(float(c), float(length)) for c, length in train_conditions}
    heldout_points = {(float(c), float(length)) for c, length in heldout_conditions}
    if train_points & heldout_points:
        raise ValueError("ReaddyCalibrationConfigInvalid: held-out conditions overlap training")
    if set(training["seeds"]) & set(heldout["seeds"]):
        raise ValueError("ReaddyCalibrationConfigInvalid: held-out seeds overlap training")


def _verify_sources(config: dict[str, Any]) -> dict[str, str]:
    source = config.get("source")
    if not isinstance(source, dict):
        raise ValueError("ReaddyCalibrationSourceInvalid: source table is missing")

    def declared(key: str) -> str:
        value = source.get(key)
        if not isinstance(value, str) or not value:
            raise ValueError(
                f"ReaddyCalibrationSourceInvalid: source.{key} is missing or malformed"
            )
        return value

    def snapshot(key: str, retained_path: Path) -> tuple[Path, bytes]:
        raw_path = declared(key)
        if Path(raw_path).is_absolute():
            raise ValueError(
                f"ReaddyCalibrationSourceInvalid: source.{key} must be project-relative"
            )
        try:
            path, payload = _read_confined(raw_path, RUN_ROOT, 1_048_576)
        except (OSError, ValueError) as error:
            raise ValueError(
                f"ReaddyCalibrationSourceInvalid: source.{key} cannot be read confined"
            ) from error
        if path != retained_path.resolve():
            raise ValueError(
                f"ReaddyCalibrationSourceInvalid: source.{key} is not the retained snapshot"
            )
        return path, payload

    phase8_path, phase8_payload = snapshot(
        "phase8_profile_path", PHASE8_SOURCE_SNAPSHOT
    )
    historical_path, historical_payload = snapshot(
        "historical_molecular_result_path",
        HISTORICAL_MOLECULAR_SOURCE_SNAPSHOT,
    )
    normalized_path, normalized_payload = snapshot(
        "normalized_molecular_result_path",
        NORMALIZED_MOLECULAR_SOURCE_SNAPSHOT,
    )
    if _sha256(phase8_payload) != declared("phase8_profile_file_sha256"):
        raise ValueError(
            "ReaddyCalibrationSourceInvalid: Phase 8 profile file digest differs"
        )
    if _sha256(historical_payload) != declared("historical_molecular_file_sha256"):
        raise ValueError(
            "ReaddyCalibrationSourceInvalid: historical molecular file digest differs"
        )
    if _sha256(normalized_payload) != declared("normalized_molecular_file_sha256"):
        raise ValueError(
            "ReaddyCalibrationSourceInvalid: normalized molecular file digest differs"
        )
    try:
        phase8 = tomllib.loads(phase8_payload.decode())
        historical = json.loads(historical_payload)
        normalized = json.loads(normalized_payload)
    except (UnicodeDecodeError, tomllib.TOMLDecodeError, json.JSONDecodeError) as error:
        raise ValueError(
            "ReaddyCalibrationSourceInvalid: retained source syntax is malformed"
        ) from error
    if not isinstance(historical, dict) or not isinstance(normalized, dict):
        raise ValueError(
            "ReaddyCalibrationSourceInvalid: molecular source is not an object"
        )

    historical_logical = {
        key: value for key, value in historical.items() if key != "result_sha256"
    }
    normalized_logical = {
        key: value for key, value in normalized.items() if key != "result_sha256"
    }
    historical_result_sha256 = declared("historical_molecular_result_sha256")
    normalized_result_sha256 = declared("normalized_molecular_result_sha256")
    if (
        historical.get("result_sha256") != historical_result_sha256
        or _canonical_sha256(historical_logical) != historical_result_sha256
    ):
        raise ValueError(
            "ReaddyCalibrationSourceInvalid: historical molecular result identity differs"
        )
    if (
        normalized.get("result_sha256") != normalized_result_sha256
        or _canonical_sha256(normalized_logical) != normalized_result_sha256
    ):
        raise ValueError(
            "ReaddyCalibrationSourceInvalid: normalized molecular result identity differs"
        )
    phase8_source = phase8.get("source")
    if (
        not isinstance(phase8_source, dict)
        or phase8_source.get("result_sha256")
        != declared("phase8_profile_molecular_result_sha256")
        or phase8_source.get("result_sha256") != historical_result_sha256
    ):
        raise ValueError(
            "ReaddyCalibrationSourceInvalid: Phase 8 historical molecular binding differs"
        )

    operation = declared("normalization_operation")
    normalized_oracle_path = declared("normalized_direct_oracle_path")
    historical_oracle_path = historical.get("direct_oracle_path")
    if (
        operation != NORMALIZATION_OPERATION
        or not isinstance(historical_oracle_path, str)
        or not Path(historical_oracle_path).is_absolute()
        or _sha256(historical_oracle_path.encode())
        != declared("historical_direct_oracle_path_sha256")
        or Path(normalized_oracle_path).is_absolute()
        or normalized.get("direct_oracle_path") != normalized_oracle_path
    ):
        raise ValueError(
            "ReaddyCalibrationSourceInvalid: molecular path normalization differs"
        )
    transformed = dict(historical)
    transformed["direct_oracle_path"] = normalized_oracle_path
    transformed.pop("result_sha256", None)
    transformed["result_sha256"] = _canonical_sha256(transformed)
    if transformed != normalized:
        raise ValueError(
            "ReaddyCalibrationSourceInvalid: normalized logical source transformation differs"
        )
    historical_path_token = json.dumps(historical_oracle_path).encode()
    normalized_path_token = json.dumps(normalized_oracle_path).encode()
    historical_result_token = historical_result_sha256.encode()
    normalized_result_token = normalized_result_sha256.encode()
    if (
        historical_payload.count(historical_path_token) != 1
        or historical_payload.count(historical_result_token) != 1
        or historical_payload.replace(
            historical_path_token, normalized_path_token
        ).replace(historical_result_token, normalized_result_token)
        != normalized_payload
    ):
        raise ValueError(
            "ReaddyCalibrationSourceInvalid: normalized source byte transformation differs"
        )

    target = config["target"]
    kinetics = phase8["kinetics"]
    bound_values = (
        float(kinetics["association_rate_per_micromolar_s"]),
        float(kinetics["dissociation_rate_per_s"]),
        float(normalized["kd_micromolar"]),
    )
    configured_values = (
        float(target["association_rate_per_micromolar_s"]),
        float(target["dissociation_rate_per_s"]),
        float(target["kd_micromolar"]),
    )
    if bound_values != configured_values:
        raise ValueError("ReaddyCalibrationSourceInvalid: bound target values differ")
    if not historical.get("validated") or not normalized.get("validated"):
        raise ValueError("ReaddyCalibrationSourceInvalid: molecular source is not validated")
    return {
        "phase8_profile_path": str(phase8_path.relative_to(PROJECT_ROOT)),
        "phase8_profile_bytes": str(len(phase8_payload)),
        "phase8_profile_sha256": _sha256(phase8_payload),
        "phase8_profile_molecular_result_sha256": str(
            phase8_source["result_sha256"]
        ),
        "phase8_profile_provenance": (
            "Exact retained historical Phase 8 profile snapshot; its source result "
            "identity binds the retained preregistration molecular snapshot"
        ),
        "historical_molecular_source_snapshot_path": str(
            historical_path.relative_to(PROJECT_ROOT)
        ),
        "historical_molecular_source_snapshot_bytes": str(len(historical_payload)),
        "historical_molecular_file_sha256": _sha256(historical_payload),
        "historical_molecular_result_sha256": historical_result_sha256,
        "historical_direct_oracle_path_sha256": _sha256(
            historical_oracle_path.encode()
        ),
        "normalized_molecular_source_snapshot_path": str(
            normalized_path.relative_to(PROJECT_ROOT)
        ),
        "normalized_molecular_source_snapshot_bytes": str(len(normalized_payload)),
        "normalized_molecular_file_sha256": _sha256(normalized_payload),
        "normalized_molecular_result_sha256": normalized_result_sha256,
        "normalized_direct_oracle_path": normalized_oracle_path,
        "normalization_operation": operation,
        "normalization_provenance": (
            "The retained historical bytes are transformed only by replacing the "
            "archived absolute direct_oracle_path with the declared project-relative "
            "path and recomputing result_sha256; both exact file and logical identities "
            "are bound above"
        ),
        "molecular_file_sha256": _sha256(normalized_payload),
        "molecular_result_sha256": normalized_result_sha256,
    }


def _package_manifest(config: dict[str, Any]) -> dict[str, Any]:
    import readdy

    version = importlib.metadata.version("readdy")
    required = str(config["engine"]["required_version"])
    if version != required:
        raise RuntimeError(f"ReaddyCalibrationEngineInvalid: required {required}, found {version}")
    distribution = importlib.metadata.distribution("readdy")
    files: list[dict[str, Any]] = []
    for item in sorted(distribution.files or (), key=str):
        path = Path(distribution.locate_file(item))
        if not path.is_file():
            continue
        payload = path.read_bytes()
        files.append({"path": str(item), "bytes": len(payload), "sha256": _sha256(payload)})
    module_path = Path(readdy.__file__).resolve()
    distribution_root = Path(distribution.locate_file("")).resolve()
    try:
        module_relative_path = module_path.relative_to(distribution_root).as_posix()
    except ValueError as error:
        raise RuntimeError(
            "ReaddyCalibrationEngineInvalid: module is outside its distribution"
        ) from error
    extension_files = [row for row in files if row["path"].endswith((".so", ".dylib"))]
    return {
        "name": "readdy",
        "version": version,
        "module_path": module_relative_path,
        "module_sha256": _sha256(module_path.read_bytes()),
        "distribution_tree_sha256": _canonical_sha256(files),
        "distribution_files": files,
        "native_extension_sha256": [row["sha256"] for row in extension_files],
        "wheel_filename": str(config["engine"]["wheel_filename"]),
        "wheel_sha256": str(config["engine"]["wheel_sha256"]),
        "platform": f"{platform.system()}-{platform.release()}-{platform.machine()}",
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


def _write_json_exclusive(
    path: Path, value: dict[str, Any], maximum_bytes: int
) -> tuple[bytes, str]:
    payload = json.dumps(value, indent=2, sort_keys=True).encode() + b"\n"
    if len(payload) > maximum_bytes:
        raise ValueError("ResourceLimit: ordering record exceeds contract")
    path.parent.mkdir(parents=True, exist_ok=True)
    try:
        with path.open("xb") as stream:
            stream.write(payload)
    except FileExistsError as error:
        raise ReaddyCalibrationOrderingInvalid(
            f"ReaddyCalibrationOrderingInvalid: append-only record already exists: "
            f"{path.relative_to(PROJECT_ROOT)}"
        ) from error
    return payload, _sha256(payload)


def _create_heldout_ordering_record(
    config: dict[str, Any],
    config_sha256: str,
    lock: dict[str, Any],
    lock_file_sha256: str,
    binding: dict[str, Any],
) -> dict[str, str]:
    ordering_root = _output_path(
        config["output"].get("ordering_directory", "runs/readdy-calibration/ordering-records")
    )
    path = ordering_root / config_sha256 / f"{binding['run_id']}.json"
    relative_path = str(path.relative_to(PROJECT_ROOT))
    record: dict[str, Any] = {
        "schema": ORDERING_SCHEMA,
        "profile_id": config["id"],
        "config_sha256": config_sha256,
        "lock_sha256": lock["lock_sha256"],
        "lock_file_sha256": lock_file_sha256,
        "ordering_record_path": relative_path,
        "heldout_run_binding": binding,
        "nonce": secrets.token_hex(32),
    }
    record["record_sha256"] = _canonical_sha256(record)
    payload, file_sha256 = _write_json_exclusive(
        path, record, int(config["limits"]["maximum_output_bytes"])
    )
    if _sha256(payload) != file_sha256:
        raise ReaddyCalibrationOrderingInvalid(
            "ReaddyCalibrationOrderingInvalid: ordering record write changed bytes"
        )
    return {
        "ordering_record_path": relative_path,
        "ordering_record_file_sha256": file_sha256,
        "ordering_record_sha256": str(record["record_sha256"]),
        "lock_file_sha256": lock_file_sha256,
        "lock_sha256": str(lock["lock_sha256"]),
    }


def _verify_heldout_ordering(
    config: dict[str, Any],
    config_sha256: str,
    lock: dict[str, Any],
    lock_file_sha256: str,
    binding: dict[str, Any],
    run: dict[str, Any],
) -> dict[str, str] | None:
    chronology = run.get("heldout_execution_ordering")
    if chronology is None:
        return None
    expected_keys = {
        "ordering_record_path",
        "ordering_record_file_sha256",
        "ordering_record_sha256",
        "lock_file_sha256",
        "lock_sha256",
    }
    if not isinstance(chronology, dict) or set(chronology) != expected_keys:
        raise ReaddyCalibrationOrderingInvalid(
            "ReaddyCalibrationOrderingInvalid: malformed held-out ordering binding"
        )
    expected_path = (
        _output_path(
            config["output"].get("ordering_directory", "runs/readdy-calibration/ordering-records")
        )
        / config_sha256
        / f"{binding['run_id']}.json"
    )
    try:
        path, payload, record = _read_evidence_json(
            str(chronology["ordering_record_path"]),
            RUN_ROOT,
            int(config["limits"]["maximum_output_bytes"]),
        )
    except ReaddyCalibrationEvidenceInvalid as error:
        raise ReaddyCalibrationOrderingInvalid(
            "ReaddyCalibrationOrderingInvalid: claimed ordering record is unreadable"
        ) from error
    claimed_record_sha256 = record.get("record_sha256")
    logical_record = {key: value for key, value in record.items() if key != "record_sha256"}
    expected_record_keys = {
        "schema",
        "profile_id",
        "config_sha256",
        "lock_sha256",
        "lock_file_sha256",
        "heldout_run_binding",
        "ordering_record_path",
        "nonce",
        "record_sha256",
    }
    if (
        path != expected_path
        or set(record) != expected_record_keys
        or record.get("schema") != ORDERING_SCHEMA
        or record.get("profile_id") != config["id"]
        or record.get("config_sha256") != config_sha256
        or record.get("lock_sha256") != lock.get("lock_sha256")
        or record.get("lock_file_sha256") != lock_file_sha256
        or record.get("ordering_record_path") != str(expected_path.relative_to(PROJECT_ROOT))
        or record.get("heldout_run_binding") != binding
        or not isinstance(record.get("nonce"), str)
        or len(record["nonce"]) != 64
        or claimed_record_sha256 != _canonical_sha256(logical_record)
        or chronology.get("ordering_record_file_sha256") != _sha256(payload)
        or chronology.get("ordering_record_sha256") != claimed_record_sha256
        or chronology.get("lock_file_sha256") != lock_file_sha256
        or chronology.get("lock_sha256") != lock.get("lock_sha256")
    ):
        raise ReaddyCalibrationOrderingInvalid(
            "ReaddyCalibrationOrderingInvalid: held-out ordering identity differs"
        )
    return {key: str(chronology[key]) for key in sorted(expected_keys)}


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
                run_id = _run_id(stage, condition_index, int(seed), fusion_rate, fission_rate)
                relative_path = str((directory / f"{run_id}.json").relative_to(PROJECT_ROOT))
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
    lock_file_sha256: str,
) -> tuple[list[dict[str, Any]], list[dict[str, str]]]:
    expected = _expected_evidence_runs(config, config_sha256, lock, stage)
    if not isinstance(manifest, list) or len(manifest) != len(expected):
        raise ReaddyCalibrationEvidenceInvalid(
            f"ReaddyCalibrationEvidenceInvalid: {stage} run count differs"
        )
    seen: set[str] = set()
    runs: list[dict[str, Any]] = []
    ordering_records: list[dict[str, str]] = []
    missing_ordering = 0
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
        _, payload, run = _read_evidence_json(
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
            "reaction_radius_micrometers": float(engine["reaction_radius_micrometers"]),
            "product_distance_micrometers": float(engine["product_distance_micrometers"]),
        }
        if any(run.get(key) != value for key, value in engine_binding.items()):
            raise ReaddyCalibrationEvidenceInvalid(
                f"ReaddyCalibrationEvidenceInvalid: {stage} engine binding differs"
            )
        if stage == "training" and run.get("heldout_execution_ordering") is not None:
            raise ReaddyCalibrationOrderingInvalid(
                "ReaddyCalibrationOrderingInvalid: training run claims held-out ordering"
            )
        if stage == "heldout":
            ordering = _verify_heldout_ordering(
                config,
                config_sha256,
                lock,
                lock_file_sha256,
                binding,
                run,
            )
            if ordering is None:
                missing_ordering += 1
            else:
                ordering_records.append(ordering)
        runs.append(run)
    if seen != set(expected):
        raise ReaddyCalibrationEvidenceInvalid(
            f"ReaddyCalibrationEvidenceInvalid: {stage} manifest is incomplete"
        )
    if missing_ordering and ordering_records:
        raise ReaddyCalibrationOrderingInvalid(
            "ReaddyCalibrationOrderingInvalid: held-out ordering coverage is partial"
        )
    return runs, ordering_records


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
        execution_config_sha256 = direct.get("execution_config_sha256")
        evidence_rebound = direct.get("evidence_rebound_without_execution")
        if (
            not isinstance(execution_config_sha256, str)
            or len(execution_config_sha256) != 64
            or not isinstance(evidence_rebound, bool)
            or evidence_rebound is (execution_config_sha256 == config_sha256)
        ):
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: execution config lineage differs"
            )
        claimed_result_sha256 = direct.get("result_sha256")
        logical_result = {key: value for key, value in direct.items() if key != "result_sha256"}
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
        logical_lock = {key: value for key, value in lock.items() if key != "lock_sha256"}
        source_digests_sha256 = _canonical_sha256(observed_sources)
        heldout_inspected_before_lock = False
        lock_binds_source_snapshot = (
            lock.get("source_digests") == observed_sources
            and lock.get("source_digests_sha256") == source_digests_sha256
        )
        if (
            lock.get("schema") != "sema.readdy-calibration-lock/v1"
            or claimed_lock_sha256 != _canonical_sha256(logical_lock)
            or claimed_lock_sha256 != calibration_lock.get("lock_sha256")
            or lock.get("profile_id") != config["id"]
            or lock.get("config_sha256") != config_sha256
            or lock.get("execution_config_sha256") != execution_config_sha256
            or lock.get("evidence_rebound_without_execution") is not evidence_rebound
            or not lock_binds_source_snapshot
            or lock.get("package_tree_sha256")
            != observed_package["distribution_tree_sha256"]
            or lock.get("heldout_inspected_before_lock")
            is not heldout_inspected_before_lock
            or calibration_lock.get("heldout_inspected_before_lock")
            is not heldout_inspected_before_lock
            or calibration_lock.get("source_digests_sha256")
            != source_digests_sha256
            or calibration_lock.get("execution_config_sha256")
            != execution_config_sha256
            or calibration_lock.get("evidence_rebound_without_execution")
            is not evidence_rebound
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
            or lock.get("training_seeds") != [int(seed) for seed in training["seeds"]]
            or float(lock.get("locked_fusion_rate_per_s")) != selected["fusion_rate_per_s"]
            or float(lock.get("locked_fission_rate_per_s")) != selected["fission_rate_per_s"]
            or calibration_lock.get("locked_fusion_rate_per_s") != selected["fusion_rate_per_s"]
            or calibration_lock.get("locked_fission_rate_per_s") != selected["fission_rate_per_s"]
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
        lock_file_sha256 = _sha256(lock_payload)
        training_runs, training_ordering_records = _verify_evidence_manifest(
            config,
            execution_config_sha256,
            lock,
            "training",
            training_manifest,
            lock_file_sha256,
        )
        heldout_runs, heldout_ordering_records = _verify_evidence_manifest(
            config,
            execution_config_sha256,
            lock,
            "heldout",
            heldout_manifest,
            lock_file_sha256,
        )
        if training_ordering_records:
            raise ReaddyCalibrationOrderingInvalid(
                "ReaddyCalibrationOrderingInvalid: training runs claim held-out ordering"
            )
        chronology_proven = (
            not evidence_rebound
            and not heldout_inspected_before_lock
            and bool(heldout_runs)
            and len(heldout_ordering_records) == len(heldout_runs)
        )
        if chronology_proven and not lock_binds_source_snapshot:
            raise ReaddyCalibrationOrderingInvalid(
                "ReaddyCalibrationOrderingInvalid: lock omits source snapshot binding"
            )
        expected_admission: dict[str, Any] = {
            "status": "admitted" if chronology_proven else "chronology_unproven",
            "chronology_proven": chronology_proven,
            "ordering_schema": ORDERING_SCHEMA,
            "ordering_records": heldout_ordering_records,
            "metrics_classification": (
                "admitted_qualification_evidence" if chronology_proven else "exploratory_unadmitted"
            ),
            "blocker": "" if chronology_proven else CHRONOLOGY_BLOCKER,
            "failure_type": "" if chronology_proven else CHRONOLOGY_FAILURE,
        }
        if direct.get("heldout_evidence_admission") != expected_admission:
            raise ReaddyCalibrationOrderingInvalid(
                "ReaddyCalibrationOrderingInvalid: held-out admission classification differs"
            )
        evidence_sha256 = _canonical_sha256(
            {
                "lock": calibration_lock,
                "training": training_manifest,
                "heldout": heldout_manifest,
                "admission": expected_admission,
            }
        )
        if direct.get("evidence_sha256") != evidence_sha256:
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: evidence digest differs"
            )
        factor = float(config["target"]["particles_per_micromolar_cubic_micrometer"])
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
                        / float(config["target"]["association_rate_per_micromolar_s"])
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
        expected_training_runs = _expected_evidence_runs(config, config_sha256, lock, "training")
        expected_heldout_runs = _expected_evidence_runs(config, config_sha256, lock, "heldout")
        expected_gate_names = {
            "chronology_pass",
            "rate_pass",
            "kd_pass",
            "uncertainty_ci_pass",
            "concentration_pass",
            "spatial_pass",
            "convergence_pass",
            "event_count_pass",
        }
        chronology_gate = direct.get("gates", {}).get("chronology_pass")
        blockers = direct.get("blockers")
        expected_qualification = all(bool(value) for value in direct.get("gates", {}).values())
        if (
            set(direct.get("gates", {})) != expected_gate_names
            or direct.get("training_design", {}).get("runs") != len(expected_training_runs)
            or direct.get("heldout_design", {}).get("runs") != len(expected_heldout_runs)
            or direct.get("heldout_design", {}).get("parameters_locked_before_execution")
            is not chronology_proven
            or direct.get("heldout_design", {}).get("disjoint_from_training") is not True
            or chronology_gate is not chronology_proven
            or direct.get("qualification_pass") is not expected_qualification
            or not isinstance(blockers, list)
        ):
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: evidence run design differs"
            )
        if chronology_proven:
            expected_failure = "" if expected_qualification else "ReaddyQualificationFailed"
            expected_blockers = sorted(
                name for name, passed in direct["gates"].items() if not passed
            )
        else:
            expected_failure = CHRONOLOGY_FAILURE
            expected_blockers = [
                CHRONOLOGY_BLOCKER,
                *sorted(
                    name
                    for name, passed in direct["gates"].items()
                    if name != "chronology_pass" and not passed
                ),
            ]
        expected_status = (
            "qualified"
            if expected_qualification
            else ("failed" if chronology_proven else "chronology_unproven")
        )
        if (
            direct.get("failure_type") != expected_failure
            or blockers != expected_blockers
            or direct.get("calibration_evidence_status") != expected_status
            or (not chronology_proven and direct.get("phase8_scientific_validation") is not False)
            or (not chronology_proven and direct.get("scientific_validated") is not False)
        ):
            raise ReaddyCalibrationEvidenceInvalid(
                "ReaddyCalibrationEvidenceInvalid: chronology qualification differs"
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
        covariance = float(np.dot(centered[:-lag], centered[lag:])) / (values.size - lag)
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
    heldout_execution_ordering: dict[str, str] | None = None,
) -> tuple[dict[str, Any], Path]:
    import readdy

    engine = config["engine"]
    target = config["target"]
    limits = config["limits"]
    run_id = _run_id(stage, condition_index, seed, fusion_rate, fission_rate)
    if (stage == "heldout") != (heldout_execution_ordering is not None):
        raise ReaddyCalibrationOrderingInvalid(
            "ReaddyCalibrationOrderingInvalid: held-out execution requires one "
            "pre-existing ordering record"
        )
    factor = float(target["particles_per_micromolar_cubic_micrometer"])
    particle_count = _particle_count(concentration, length, factor)
    if particle_count > int(limits["maximum_particles_per_run"]):
        raise ValueError("ResourceLimit: particle count exceeds contract")
    system = readdy.ReactionDiffusionSystem([length, length, length], unit_system=None)
    system.periodic_boundary_conditions = [True, True, True]
    system.add_species(
        "M", diffusion_constant=float(engine["monomer_diffusion_micrometers2_per_s"])
    )
    system.add_species("D", diffusion_constant=float(engine["dimer_diffusion_micrometers2_per_s"]))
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
        spatial_frame_ks.append(max(_axis_ks(unit_positions[:, axis]) for axis in range(3)))
        for axis in range(3):
            spatial_histogram[axis] += np.histogram(
                unit_positions[:, axis], bins=10, range=(0.0, 1.0)
            )[0]
        radial_second_moments.append(float(np.mean(np.sum((unit_positions - 0.5) ** 2, axis=1))))

    population_stride = int(engine["population_stride_steps"])
    spatial_stride = int(engine["spatial_stride_steps"])
    simulation.observe.number_of_particles(
        stride=population_stride,
        types=["M", "D"],
        callback=observe_counts,
        save=False,
    )
    simulation.observe.reaction_counts(stride=1, callback=observe_reactions, save=False)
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
        association_events * factor * volume / (2.0 * pair_exposure) if pair_exposure > 0.0 else 0.0
    )
    dissociation_rate = dissociation_events / dimer_exposure if dimer_exposure > 0.0 else 0.0
    kd = dissociation_rate / association_rate if association_rate > 0.0 else math.inf
    burn_index = count_array.shape[0] // 2
    post_dimer = dimers[burn_index:]
    tau = _integrated_autocorrelation(post_dimer)
    ess = float(post_dimer.size / tau)
    midpoint = burn_index + post_dimer.size // 2
    first_mean = float(np.mean(dimers[burn_index:midpoint]))
    second_mean = float(np.mean(dimers[midpoint:]))
    split_relative = abs(first_mean - second_mean) / max(1.0, (first_mean + second_mean) / 2.0)
    total_concentration = particle_count / (factor * volume)
    equilibrium_monomer, equilibrium_dimer = _equilibrium(
        total_concentration, float(target["kd_micromolar"])
    )
    observed_monomer = float(np.mean(monomers[burn_index:]) / (factor * volume))
    observed_dimer = float(np.mean(dimers[burn_index:]) / (factor * volume))
    mass = monomers + 2.0 * dimers
    mass_residual = float(np.max(np.abs(mass - particle_count)) / particle_count)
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
        "heldout_execution_ordering": heldout_execution_ordering,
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
        "spatial_mean_radial_second_moment": float(np.mean(radial_second_moments))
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
    if stage == "heldout":
        try:
            with output_path.open("xb") as stream:
                stream.write(payload)
        except FileExistsError as error:
            raise ReaddyCalibrationOrderingInvalid(
                "ReaddyCalibrationOrderingInvalid: held-out evidence is append-only"
            ) from error
    else:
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
        association_events / association_denominator if association_denominator > 0.0 else 0.0
    )
    dissociation_rate = dissociation_events / dimer_exposure if dimer_exposure > 0.0 else 0.0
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
        "kd_95_ci": np.quantile(estimates[:, 2], [0.025, 0.975]).astype(float).tolist(),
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
                math.log(
                    max(association, 1e-300) / float(target["association_rate_per_micromolar_s"])
                )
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
        "execution_config_sha256": config_sha256,
        "evidence_rebound_without_execution": False,
        "source_digests": sources,
        "source_digests_sha256": _canonical_sha256(sources),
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
    heldout_ordering_records: list[dict[str, str]] = []
    heldout_files: list[Path] = []
    for condition_index, (concentration, length) in enumerate(heldout_conditions):
        for seed in heldout["seeds"]:
            run_id = _run_id(
                "heldout",
                condition_index,
                int(seed),
                float(selected["fusion_rate_per_s"]),
                float(selected["fission_rate_per_s"]),
            )
            binding = {
                "run_id": run_id,
                "stage": "heldout",
                "condition_index": condition_index,
                "initial_position_seed": int(seed),
                "concentration_requested_micromolar": float(concentration),
                "box_length_micrometers": float(length),
                "steps": int(heldout["steps"]),
                "fusion_rate_per_s": float(selected["fusion_rate_per_s"]),
                "fission_rate_per_s": float(selected["fission_rate_per_s"]),
            }
            heldout_execution_ordering = _create_heldout_ordering_record(
                config,
                config_sha256,
                lock,
                _sha256(lock_payload),
                binding,
            )
            heldout_ordering_records.append(heldout_execution_ordering)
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
                heldout_execution_ordering=heldout_execution_ordering,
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
        subset = [run for run in heldout_runs if run["condition_index"] == condition_index]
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
        abs(float(run["spatial_mean_radial_second_moment"]) - 0.25) for run in heldout_runs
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
    ) and radial_residual <= float(validation["maximum_radial_second_moment_residual"])
    convergence_pass = max_split <= float(
        validation["maximum_split_mean_relative_difference"]
    ) and total_ess >= float(validation["minimum_total_effective_samples"])
    event_count_pass = pooled["association_events"] >= int(
        validation["minimum_association_events"]
    ) and pooled["dissociation_events"] >= int(validation["minimum_dissociation_events"])
    gates = {
        "chronology_pass": True,
        "rate_pass": rate_pass,
        "kd_pass": kd_pass,
        "uncertainty_ci_pass": ci_pass,
        "concentration_pass": concentration_pass,
        "spatial_pass": spatial_pass,
        "convergence_pass": convergence_pass,
        "event_count_pass": event_count_pass,
    }
    qualification_pass = all(gates.values())
    blockers = sorted(name for name, passed in gates.items() if not passed)
    heldout_manifest = [
        {"path": str(path.relative_to(PROJECT_ROOT)), "sha256": _sha256(path.read_bytes())}
        for path in heldout_files
    ]
    runtime = time.monotonic() - started
    result: dict[str, Any] = {
        "schema": SCHEMA,
        "profile_id": config["id"],
        "config_sha256": config_sha256,
        "execution_config_sha256": config_sha256,
        "evidence_rebound_without_execution": False,
        "source_digests": sources,
        "package_manifest": package,
        "unit_mapping": {
            "avogadro_per_mole": float(target["avogadro_per_mole"]),
            "liters_per_cubic_micrometer": float(target["liters_per_cubic_micrometer"]),
            "particles_per_micromolar_cubic_micrometer": factor,
            "derivation": (
                "N_A * 1e-6 mol/L per uM * 1e-15 L/um^3 = 602.214076 particles/(uM*um^3)"
            ),
            "association_estimator": (
                "k_on = events * 602.214076 * V_um3 / (2 * integral choose(N_M,2) dt)"
            ),
            "dissociation_estimator": "k_off = events / integral N_D dt",
            "kd_estimator": "Kd_uM = k_off_s^-1 / k_on_uM^-1_s^-1",
        },
        "target": {
            "association_rate_per_micromolar_s": float(target["association_rate_per_micromolar_s"]),
            "dissociation_rate_per_s": float(target["dissociation_rate_per_s"]),
            "kd_micromolar": float(target["kd_micromolar"]),
        },
        "training_design": {
            "conditions": lock["training_conditions"],
            "seeds": lock["training_seeds"],
            "fusion_rate_candidates_per_s": list(training["fusion_rate_candidates_per_s"]),
            "fission_rate_candidates_per_s": list(training["fission_rate_candidates_per_s"]),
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
            "execution_config_sha256": config_sha256,
            "evidence_rebound_without_execution": False,
            "source_digests_sha256": _canonical_sha256(sources),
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
        "heldout_evidence_admission": {
            "status": "admitted",
            "chronology_proven": True,
            "ordering_schema": ORDERING_SCHEMA,
            "ordering_records": heldout_ordering_records,
            "metrics_classification": "admitted_qualification_evidence",
            "blocker": "",
            "failure_type": "",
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
                run["integrated_autocorrelation_time_samples"] for run in heldout_runs
            ),
            "bootstrap_replicates": int(heldout["bootstrap_replicates"]),
            "bootstrap_seed": int(heldout["bootstrap_seed"]),
        },
        "gates": gates,
        "qualification_pass": qualification_pass,
        "failure_type": "" if qualification_pass else "ReaddyQualificationFailed",
        "calibration_evidence_status": ("qualified" if qualification_pass else "failed"),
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
            "admission": result["heldout_evidence_admission"],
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


def normalize_package_path(
    config_path: str, source_path: str, direct_path: str, sema_path: str
) -> dict[str, Any]:
    """Rebind retained unadmitted evidence without executing any ReaDDy study run."""
    config, config_payload = _load_config(config_path)
    maximum_bytes = int(config["limits"]["maximum_output_bytes"])
    _, _, source = _read_evidence_json(source_path, RUN_ROOT, maximum_bytes)
    try:
        _verify_calibration_evidence(config, config_payload, source)
    except ReaddyCalibrationEvidenceInvalid:
        pass
    else:
        for raw_path in (direct_path, sema_path):
            _write_json(_output_path(raw_path), source, maximum_bytes)
        return source

    claimed_source_identity = source.get("result_sha256")
    logical_source = {
        key: value for key, value in source.items() if key != "result_sha256"
    }
    source_config_sha256 = source.get("config_sha256")
    execution_config_sha256 = source.get(
        "execution_config_sha256", source_config_sha256
    )
    if (
        source.get("schema") != SCHEMA
        or not isinstance(execution_config_sha256, str)
        or len(execution_config_sha256) != 64
        or not isinstance(source_config_sha256, str)
        or len(source_config_sha256) != 64
        or claimed_source_identity != _canonical_sha256(logical_source)
        or source.get("calibration_evidence_status") != "chronology_unproven"
        or source.get("heldout_evidence_admission", {}).get("chronology_proven")
        or source.get("heldout_design", {}).get("parameters_locked_before_execution")
        or source.get("qualification_pass")
        or source.get("phase8_scientific_validation")
        or source.get("scientific_validated")
    ):
        raise ReaddyCalibrationEvidenceInvalid(
            "ReaddyCalibrationEvidenceInvalid: rebind source is not intact unadmitted evidence"
        )

    calibration_lock = source.get("calibration_lock")
    if not isinstance(calibration_lock, dict):
        raise ReaddyCalibrationEvidenceInvalid(
            "ReaddyCalibrationEvidenceInvalid: rebind source lock is missing"
        )
    configured_lock_path = _output_path(config["output"]["lock_path"])
    old_lock_path, old_lock_payload, old_lock = _read_evidence_json(
        str(calibration_lock.get("path", "")), RUN_ROOT, maximum_bytes
    )
    old_lock_identity = old_lock.get("lock_sha256")
    old_logical_lock = {
        key: value for key, value in old_lock.items() if key != "lock_sha256"
    }
    if (
        old_lock_path != configured_lock_path
        or _sha256(old_lock_payload) != calibration_lock.get("file_sha256")
        or old_lock_identity != calibration_lock.get("lock_sha256")
        or old_lock_identity != _canonical_sha256(old_logical_lock)
        or old_lock.get("config_sha256") != source_config_sha256
    ):
        raise ReaddyCalibrationEvidenceInvalid(
            "ReaddyCalibrationEvidenceInvalid: rebind source lock identity differs"
        )
    historical_lock_file_sha256 = str(
        old_lock.get("historical_lock_file_sha256", calibration_lock["file_sha256"])
    )
    historical_lock_sha256 = str(
        old_lock.get("historical_lock_sha256", calibration_lock["lock_sha256"])
    )

    sources = _verify_sources(config)
    package = _package_manifest(config)
    config_sha256 = _sha256(config_payload)
    lock = dict(old_lock)
    for key in (
        "phase8_source_snapshot_path",
        "phase8_source_snapshot_sha256",
        "phase8_source_snapshot_bytes",
        "phase8_source_snapshot_provenance",
        "molecular_source_snapshot_path",
        "molecular_source_snapshot_sha256",
        "molecular_source_snapshot_bytes",
        "molecular_source_snapshot_provenance",
        "lock_sha256",
    ):
        lock.pop(key, None)
    lock.update(
        {
            "config_sha256": config_sha256,
            "execution_config_sha256": execution_config_sha256,
            "evidence_rebound_without_execution": True,
            "heldout_inspected_before_lock": False,
            "source_digests": sources,
            "source_digests_sha256": _canonical_sha256(sources),
            "package_tree_sha256": package["distribution_tree_sha256"],
            "historical_lock_file_sha256": historical_lock_file_sha256,
            "historical_lock_sha256": historical_lock_sha256,
        }
    )
    lock["lock_sha256"] = _canonical_sha256(lock)
    lock_payload = _write_json(configured_lock_path, lock, maximum_bytes)

    source["config_sha256"] = config_sha256
    source["execution_config_sha256"] = execution_config_sha256
    source["evidence_rebound_without_execution"] = True
    source["source_digests"] = sources
    source["package_manifest"] = package
    source["calibration_lock"] = {
        "path": str(configured_lock_path.relative_to(PROJECT_ROOT)),
        "file_sha256": _sha256(lock_payload),
        "lock_sha256": lock["lock_sha256"],
        "locked_fusion_rate_per_s": lock["locked_fusion_rate_per_s"],
        "locked_fission_rate_per_s": lock["locked_fission_rate_per_s"],
        "heldout_inspected_before_lock": False,
        "execution_config_sha256": execution_config_sha256,
        "evidence_rebound_without_execution": True,
        "source_digests_sha256": _canonical_sha256(sources),
    }
    source["heldout_design"]["parameters_locked_before_execution"] = False
    source["evidence_sha256"] = _canonical_sha256(
        {
            "lock": source["calibration_lock"],
            "training": source["training_evidence_manifest"],
            "heldout": source["heldout_evidence_manifest"],
            "admission": source["heldout_evidence_admission"],
        }
    )
    source.pop("result_sha256", None)
    source["result_sha256"] = _canonical_sha256(source)
    _verify_calibration_evidence(
        config, config_payload, source, sources=sources, package=package
    )
    for raw_path in (direct_path, sema_path):
        _write_json(_output_path(raw_path), source, maximum_bytes)
    return source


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
    normalize_parser = subparsers.add_parser("normalize-package-path")
    normalize_parser.add_argument("config")
    normalize_parser.add_argument("source")
    normalize_parser.add_argument("direct")
    normalize_parser.add_argument("sema")
    arguments = parser.parse_args()
    if arguments.command == "direct":
        result = write_direct(arguments.config, arguments.output)
    elif arguments.command == "sema":
        result = run_profile(arguments.config, arguments.direct, arguments.output)
    else:
        result = normalize_package_path(
            arguments.config, arguments.source, arguments.direct, arguments.sema
        )
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
