from __future__ import annotations

import hashlib
import importlib.metadata
import json
import math
import tomllib
from pathlib import Path
from typing import Any

import numpy as np
import torch
from ase import Atoms
from ase.build import bulk
from mace.calculators import mace_mp

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"
APPROVED_CHECKPOINT_URL = "https://github.com/ACEsuit/mace-mp/releases/download/mace_mp_0/2023-12-10-mace-128-L0_energy_epoch-249.model"
APPROVED_CHECKPOINT_SHA256 = "2ddb079cee0e131eaaf6912ba581b394551ead283e95c99cfe78c605d10b5736"


def confined_file(raw_path: str, root: Path) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(root.resolve()) or not path.is_file():
        raise ValueError(f"MaceInputInvalid: {path} is outside {root}")
    return path


def confined_output(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(RUN_ROOT.resolve()):
        raise ValueError(f"MaceOutputInvalid: {path} is outside {RUN_ROOT}")
    path.parent.mkdir(parents=True, exist_ok=True)
    return path


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def load_config(config_path: str) -> tuple[dict[str, Any], bytes, Path]:
    path = confined_file(config_path, PROJECT_ROOT)
    payload = path.read_bytes()
    config = tomllib.loads(payload.decode("utf-8"))
    if config.get("schema") != "sema.mace-profile/v1":
        raise ValueError("MaceInputInvalid: unsupported profile schema")
    if config.get("package_version") != importlib.metadata.version("mace-torch"):
        raise RuntimeError("MaceBackendMismatch: package version differs from profile")
    if config.get("checkpoint_url") != APPROVED_CHECKPOINT_URL:
        raise ValueError("MaceInputInvalid: checkpoint URL is not approved")
    if config.get("checkpoint_sha256") != APPROVED_CHECKPOINT_SHA256:
        raise ValueError("MaceInputInvalid: checkpoint digest is not approved")
    if config.get("checkpoint_license") != "MIT":
        raise ValueError("MaceInputInvalid: checkpoint license is not approved")
    if config.get("platform") != "CPU" or config.get("device") != "cpu":
        raise ValueError("MaceInputInvalid: only the qualified CPU profile is allowed")
    if config.get("default_dtype") != "float64":
        raise ValueError("MaceInputInvalid: only the qualified float64 profile is allowed")
    checkpoint_candidate = Path(config["checkpoint_path"])
    if not checkpoint_candidate.is_absolute():
        checkpoint_candidate = PROJECT_ROOT / checkpoint_candidate
    if not checkpoint_candidate.is_file():
        raise FileNotFoundError(
            "MaceCheckpointUnavailable: from the biological-computer project root run `uv run python foreign/python/mace_fetch.py`"
        )
    checkpoint = confined_file(str(checkpoint_candidate), PROJECT_ROOT / ".sema/cache/models")
    if checkpoint.stat().st_size > int(config["validation"]["max_checkpoint_bytes"]):
        raise ValueError("ResourceLimit: MACE checkpoint exceeds profile contract")
    if sha256_file(checkpoint) != APPROVED_CHECKPOINT_SHA256:
        raise RuntimeError("MaceCheckpointMismatch: checkpoint SHA-256 differs")
    return config, payload, checkpoint


def build_system(config: dict[str, Any]) -> Atoms:
    system = config["system"]
    if system["element"] != "Si" or system["crystal"] != "diamond":
        raise ValueError("MaceInputInvalid: unsupported technical benchmark system")
    atoms = bulk(
        system["element"],
        system["crystal"],
        a=float(system["lattice_a_angstrom"]),
        cubic=True,
    )
    if len(atoms) > int(config["validation"]["max_atoms"]):
        raise ValueError("ResourceLimit: MACE atom count exceeds profile contract")
    return atoms


def evaluate(atoms: Atoms, calculator: Any) -> tuple[float, np.ndarray]:
    candidate = atoms.copy()
    candidate.calc = calculator
    energy = float(candidate.get_potential_energy())
    forces = np.asarray(candidate.get_forces(), dtype=np.float64)
    if not math.isfinite(energy) or not np.all(np.isfinite(forces)):
        raise FloatingPointError("NonFiniteState: MACE returned non-finite outputs")
    return energy, forces


def system_sha256(atoms: Atoms) -> str:
    canonical = {
        "atomic_numbers": atoms.get_atomic_numbers().tolist(),
        "cell_angstrom": np.asarray(atoms.cell).tolist(),
        "pbc": np.asarray(atoms.pbc).tolist(),
        "positions_angstrom": atoms.get_positions().tolist(),
    }
    payload = json.dumps(canonical, sort_keys=True, separators=(",", ":")).encode()
    return hashlib.sha256(payload).hexdigest()


def load_oracle(
    oracle_path: str,
    profile_id: str,
    config_sha256: str,
    expected_system_sha256: str,
) -> tuple[dict[str, Any], str]:
    path = confined_file(oracle_path, RUN_ROOT / "mace")
    payload = path.read_bytes()
    oracle = json.loads(payload)
    if oracle.get("schema") != "sema.mace-direct-oracle/v1":
        raise ValueError("MaceOracleInvalid: unsupported oracle schema")
    if oracle.get("profile_id") != profile_id:
        raise ValueError("MaceOracleInvalid: profile identity differs")
    if oracle.get("config_sha256") != config_sha256:
        raise ValueError("MaceOracleInvalid: config identity differs")
    if oracle.get("system_sha256") != expected_system_sha256:
        raise ValueError("MaceOracleInvalid: system identity differs")
    if oracle.get("checkpoint_sha256") != APPROVED_CHECKPOINT_SHA256:
        raise ValueError("MaceOracleInvalid: checkpoint identity differs")
    expected_result_sha256 = oracle.pop("result_sha256", None)
    canonical = json.dumps(oracle, sort_keys=True, separators=(",", ":")).encode()
    if hashlib.sha256(canonical).hexdigest() != expected_result_sha256:
        raise ValueError("MaceOracleInvalid: result digest differs")
    oracle["result_sha256"] = expected_result_sha256
    return oracle, hashlib.sha256(payload).hexdigest()


def direct_parity(
    result: dict[str, float],
    oracle: dict[str, Any],
    validation: dict[str, Any],
) -> tuple[float, float, bool]:
    energy_fields = (
        "base_energy_ev",
        "displaced_energy_ev",
        "ablation_energy_delta_ev",
        "translation_energy_residual_ev",
    )
    force_fields = (
        "max_force_ev_per_angstrom",
        "finite_difference_force_residual_ev_per_angstrom",
        "translation_force_residual_ev_per_angstrom",
    )
    energy_residual = max(abs(result[field] - float(oracle[field])) for field in energy_fields)
    force_residual = max(abs(result[field] - float(oracle[field])) for field in force_fields)
    passed = energy_residual <= float(
        validation["max_direct_energy_residual_ev"]
    ) and force_residual <= float(validation["max_direct_force_residual_ev_per_angstrom"])
    return energy_residual, force_residual, passed


def run_profile(config_path: str, oracle_path: str, output_path: str) -> dict[str, Any]:
    config, config_payload, checkpoint = load_config(config_path)
    validation = config["validation"]
    torch.set_num_threads(1)
    calculator = mace_mp(
        model=str(checkpoint),
        device="cpu",
        default_dtype="float64",
        dispersion=False,
    )
    atoms = build_system(config)
    base_energy, _ = evaluate(atoms, calculator)

    displaced = atoms.copy()
    displaced.positions[0, 0] += float(config["system"]["ablation_displacement_angstrom"])
    displaced_energy, displaced_forces = evaluate(displaced, calculator)

    step = float(validation["finite_difference_step_angstrom"])
    plus = displaced.copy()
    minus = displaced.copy()
    plus.positions[0, 0] += step
    minus.positions[0, 0] -= step
    plus_energy, _ = evaluate(plus, calculator)
    minus_energy, _ = evaluate(minus, calculator)
    numerical_gradient = (plus_energy - minus_energy) / (2.0 * step)
    force_residual = abs(float(displaced_forces[0, 0]) + numerical_gradient)

    translated = displaced.copy()
    translated.positions += np.asarray([0.1, -0.05, 0.03])
    translated_energy, translated_forces = evaluate(translated, calculator)
    translation_energy_residual = abs(translated_energy - displaced_energy)
    translation_force_residual = float(np.max(np.abs(translated_forces - displaced_forces)))
    max_force = float(np.max(np.linalg.norm(displaced_forces, axis=1)))
    ablation_energy_delta = displaced_energy - base_energy

    finite_difference_pass = force_residual <= float(
        validation["max_force_residual_ev_per_angstrom"]
    )
    translation_pass = translation_energy_residual <= float(
        validation["max_translation_energy_residual_ev"]
    ) and translation_force_residual <= float(
        validation["max_translation_force_residual_ev_per_angstrom"]
    )
    ablation_pass = max_force >= float(validation["min_ablation_force_ev_per_angstrom"])
    config_sha256 = hashlib.sha256(config_payload).hexdigest()
    expected_system_sha256 = system_sha256(atoms)
    oracle, oracle_file_sha256 = load_oracle(
        oracle_path, config["id"], config_sha256, expected_system_sha256
    )
    parity_metrics = {
        "base_energy_ev": base_energy,
        "displaced_energy_ev": displaced_energy,
        "ablation_energy_delta_ev": ablation_energy_delta,
        "max_force_ev_per_angstrom": max_force,
        "finite_difference_force_residual_ev_per_angstrom": force_residual,
        "translation_energy_residual_ev": translation_energy_residual,
        "translation_force_residual_ev_per_angstrom": translation_force_residual,
    }
    direct_energy_residual, direct_force_residual, direct_parity_pass = direct_parity(
        parity_metrics, oracle, validation
    )
    technical_pass = (
        finite_difference_pass and translation_pass and ablation_pass and direct_parity_pass
    )
    provenance = {
        "checkpoint_license": config["checkpoint_license"],
        "checkpoint_sha256": APPROVED_CHECKPOINT_SHA256,
        "checkpoint_url": APPROVED_CHECKPOINT_URL,
        "mace_torch_version": config["package_version"],
        "torch_version": str(torch.__version__),
        "training_domain": config["training_domain"],
    }
    provenance_sha256 = hashlib.sha256(
        json.dumps(provenance, sort_keys=True, separators=(",", ":")).encode()
    ).hexdigest()
    result = {
        "schema": "sema.mace-profile-result/v1",
        "profile_id": config["id"],
        "platform": config["platform"],
        "device": config["device"],
        "default_dtype": config["default_dtype"],
        "mace_torch_version": config["package_version"],
        "torch_version": str(torch.__version__),
        "checkpoint_url": APPROVED_CHECKPOINT_URL,
        "checkpoint_sha256": APPROVED_CHECKPOINT_SHA256,
        "checkpoint_bytes": checkpoint.stat().st_size,
        "checkpoint_license": config["checkpoint_license"],
        "training_domain": config["training_domain"],
        "provenance_sha256": provenance_sha256,
        "config_sha256": config_sha256,
        "system_sha256": expected_system_sha256,
        "atoms": len(atoms),
        "base_energy_ev": base_energy,
        "displaced_energy_ev": displaced_energy,
        "ablation_energy_delta_ev": ablation_energy_delta,
        "max_force_ev_per_angstrom": max_force,
        "finite_difference_force_residual_ev_per_angstrom": force_residual,
        "translation_energy_residual_ev": translation_energy_residual,
        "translation_force_residual_ev_per_angstrom": translation_force_residual,
        "finite_difference_pass": finite_difference_pass,
        "translation_pass": translation_pass,
        "ablation_pass": ablation_pass,
        "direct_oracle_file_sha256": oracle_file_sha256,
        "direct_oracle_result_sha256": oracle["result_sha256"],
        "direct_energy_residual_ev": direct_energy_residual,
        "direct_force_residual_ev_per_angstrom": direct_force_residual,
        "direct_parity_pass": direct_parity_pass,
        "technical_pass": technical_pass,
        "reference_kind": validation["reference_kind"],
        "replay_class": validation["replay_class"],
        "domain_status": "composition_supported_geometry_unqualified",
        "uncertainty_available": False,
        "molecular_validated": False,
        "evidence_class": "validated_technical" if technical_pass else "exploratory",
    }
    canonical = json.dumps(result, sort_keys=True, separators=(",", ":")).encode()
    result["result_sha256"] = hashlib.sha256(canonical).hexdigest()
    target = confined_output(output_path)
    payload = json.dumps(result, sort_keys=True, indent=2).encode() + b"\n"
    if len(payload) > int(validation["max_output_bytes"]):
        raise ValueError("ResourceLimit: MACE result exceeds output contract")
    temporary = target.with_suffix(target.suffix + ".tmp")
    temporary.write_bytes(payload)
    temporary.replace(target)
    result["result_path"] = str(target)
    return result
