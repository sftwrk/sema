from __future__ import annotations

import hashlib
import json
import math
import tomllib
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Any

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"
GAS_CONSTANT_KJ_MOL_K = 0.00831446261815324

def confined_project_path(raw_path: str, root: Path, error: str) -> Path:
    path = Path(raw_path)
    if path.is_absolute():
        raise ValueError(f"{error}: absolute paths are not allowed")
    resolved = (PROJECT_ROOT / path).resolve()
    if not resolved.is_relative_to(root.resolve()):
        raise ValueError(f"{error}: logical path is outside {root.relative_to(PROJECT_ROOT)}")
    return resolved


def logical_project_path(path: Path) -> str:
    resolved = path.resolve()
    if not resolved.is_relative_to(PROJECT_ROOT):
        raise ValueError("InsulinInputInvalid: logical path is outside project root")
    return resolved.relative_to(PROJECT_ROOT).as_posix()




def confined_file(raw_path: str, root: Path, max_bytes: int) -> tuple[Path, bytes]:
    path = confined_project_path(raw_path, root, "InsulinInputInvalid")
    payload = path.read_bytes()
    if len(payload) > max_bytes:
        raise ValueError("ResourceLimit: insulin input exceeds artifact contract")
    return path, payload


def load_config(config_path: str) -> tuple[dict[str, Any], bytes]:
    _, payload = confined_file(config_path, PROJECT_ROOT, 1_048_576)
    config = tomllib.loads(payload.decode())
    if config.get("schema") != "sema.insulin-thermodynamics-profile/v1":
        raise ValueError("InsulinConfigInvalid: unsupported schema")
    return config, payload


def verify_article(config: dict[str, Any]) -> None:
    artifact = config["artifact"]
    _, payload = confined_file(artifact["path"], PROJECT_ROOT, int(artifact["max_bytes"]))
    if len(payload) != int(artifact["bytes"]):
        raise ValueError("InsulinArtifactInvalid: source size differs")
    if hashlib.sha256(payload).hexdigest() != artifact["sha256"]:
        raise ValueError("InsulinArtifactInvalid: source digest differs")
    root = ET.fromstring(payload)
    text = " ".join(root.itertext())
    reference = config["reference"]
    if reference["pmid"] not in {element.text for element in root.findall(".//PMID")}:
        raise ValueError("InsulinArtifactInvalid: PubMed identity differs")
    if reference["doi"].lower() not in text.lower() or "8.8" not in text:
        raise ValueError("InsulinArtifactInvalid: pinned thermodynamic claim is absent")


def evaluate_profile(config_path: str) -> tuple[dict[str, Any], dict[str, Any]]:
    config, config_payload = load_config(config_path)
    verify_article(config)
    reference = config["reference"]
    conditions = config["conditions"]
    validation = config["validation"]
    kd_micromolar = float(reference["kd_micromolar"])
    kd_sem_micromolar = float(reference["kd_sem_micromolar"])
    temperature_k = float(conditions["temperature_k"])
    modeled_dissociation = -GAS_CONSTANT_KJ_MOL_K * temperature_k * math.log(kd_micromolar * 1e-6)
    modeled_sem = GAS_CONSTANT_KJ_MOL_K * temperature_k * kd_sem_micromolar / kd_micromolar
    reported_dissociation = float(reference["dissociation_free_energy_kj_mol"])
    reported_sem = float(reference["dissociation_free_energy_sem_kj_mol"])
    free_energy_residual = abs(modeled_dissociation - reported_dissociation)
    uncertainty_residual = abs(modeled_sem - reported_sem)
    combined_z_score = free_energy_residual / math.sqrt(modeled_sem**2 + reported_sem**2)
    condition_pass = (
        reference["subject"] == "human insulin monomer-dimer equilibrium"
        and conditions["buffer"] == "0.1 M glycine/HCl"
        and float(conditions["ph"]) == 2.5
        and not conditions["zinc_added"]
        and not conditions["ligand_added"]
    )
    thermodynamic_pass = (
        int(reference["independent_experiments"]) >= int(validation["minimum_independent_experiments"])
        and free_energy_residual <= float(validation["max_free_energy_residual_kj_mol"])
        and uncertainty_residual <= float(validation["max_uncertainty_residual_kj_mol"])
        and combined_z_score <= float(validation["max_combined_z_score"])
    )
    validated = condition_pass and thermodynamic_pass
    result = {
        "schema": "sema.insulin-thermodynamics-result/v1",
        "profile_id": config["id"],
        "config_sha256": hashlib.sha256(config_payload).hexdigest(),
        "artifact_sha256": config["artifact"]["sha256"],
        "pmid": reference["pmid"],
        "doi": reference["doi"],
        "subject": reference["subject"],
        "assay": reference["assay"],
        "temperature_k": temperature_k,
        "buffer": conditions["buffer"],
        "ph": float(conditions["ph"]),
        "zinc_added": conditions["zinc_added"],
        "ligand_added": conditions["ligand_added"],
        "independent_experiments": int(reference["independent_experiments"]),
        "kd_micromolar": kd_micromolar,
        "kd_sem_micromolar": kd_sem_micromolar,
        "reported_dissociation_free_energy_kj_mol": reported_dissociation,
        "reported_dissociation_free_energy_sem_kj_mol": reported_sem,
        "modeled_dissociation_free_energy_kj_mol": modeled_dissociation,
        "modeled_dissociation_free_energy_sem_kj_mol": modeled_sem,
        "modeled_binding_free_energy_kj_mol": -modeled_dissociation,
        "free_energy_residual_kj_mol": free_energy_residual,
        "uncertainty_residual_kj_mol": uncertainty_residual,
        "combined_z_score": combined_z_score,
        "condition_pass": condition_pass,
        "thermodynamic_pass": thermodynamic_pass,
        "validated": validated,
        "evidence_class": "validated_human_solution_thermodynamics" if validated else "failed_human_solution_thermodynamics",
        "new_atomistic_simulation": False,
    }
    canonical = json.dumps(result, sort_keys=True, separators=(",", ":")).encode()
    result["result_sha256"] = hashlib.sha256(canonical).hexdigest()
    return result, validation


def confined_output(raw_path: str) -> Path:
    return confined_project_path(raw_path, RUN_ROOT, "InsulinOutputInvalid")


def write_result(result: dict[str, Any], validation: dict[str, Any], output_path: str) -> dict[str, Any]:
    output = confined_output(output_path)
    output.parent.mkdir(parents=True, exist_ok=True)
    payload = (json.dumps(result, sort_keys=True, indent=2) + "\n").encode()
    if len(payload) > int(validation["max_output_bytes"]):
        raise ValueError("ResourceLimit: insulin result exceeds output contract")
    output.write_bytes(payload)
    bridge_result = dict(result)
    bridge_result["result_path"] = logical_project_path(output)
    return bridge_result


def write_oracle(config_path: str, output_path: str) -> dict[str, Any]:
    result, validation = evaluate_profile(config_path)
    return write_result(result, validation, output_path)


def run_profile(config_path: str, oracle_path: str, output_path: str) -> dict[str, Any]:
    result, validation = evaluate_profile(config_path)
    oracle_file, oracle_payload = confined_file(oracle_path, RUN_ROOT, int(validation["max_output_bytes"]))
    oracle = json.loads(oracle_payload)
    expected = oracle.get("result_sha256")
    if oracle.get("schema") != result["schema"] or len(expected or "") != 64:
        raise ValueError("InsulinOracleInvalid: direct oracle identity differs")
    parity_fields = (
        "profile_id",
        "artifact_sha256",
        "independent_experiments",
        "kd_micromolar",
        "modeled_dissociation_free_energy_kj_mol",
        "modeled_dissociation_free_energy_sem_kj_mol",
        "free_energy_residual_kj_mol",
        "uncertainty_residual_kj_mol",
        "combined_z_score",
        "condition_pass",
        "thermodynamic_pass",
        "validated",
        "evidence_class",
    )
    direct_parity_pass = all(result[field] == oracle.get(field) for field in parity_fields)
    result["direct_oracle_result_sha256"] = expected
    result["direct_oracle_path"] = logical_project_path(oracle_file)
    result["direct_parity_pass"] = direct_parity_pass
    result["validated"] = result["validated"] and direct_parity_pass
    result["evidence_class"] = (
        "validated_human_solution_thermodynamics" if result["validated"] else "failed_human_solution_thermodynamics"
    )
    canonical = json.dumps({key: value for key, value in result.items() if key != "result_sha256"}, sort_keys=True, separators=(",", ":")).encode()
    result["result_sha256"] = hashlib.sha256(canonical).hexdigest()
    return write_result(result, validation, output_path)
