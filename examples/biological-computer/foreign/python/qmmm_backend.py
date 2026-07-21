from __future__ import annotations

import hashlib
import importlib.metadata
import json
import math
import tomllib
from pathlib import Path
from typing import Any

import numpy as np
from pyscf import gto, qmmm, scf

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"
BOHR_ANGSTROM = 0.529177210903
HARTREE_KJ_MOL = 2625.4996394799


def confined_file(raw_path: str, root: Path, max_bytes: int) -> tuple[Path, bytes]:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(root.resolve()):
        raise ValueError(f"QmmmInputInvalid: {path} is outside {root}")
    payload = path.read_bytes()
    if len(payload) > max_bytes:
        raise ValueError("ResourceLimit: QM/MM input exceeds contract")
    return path, payload


def load_config(config_path: str) -> tuple[dict[str, Any], bytes]:
    _, payload = confined_file(config_path, PROJECT_ROOT, 1_048_576)
    config = tomllib.loads(payload.decode())
    if config.get("schema") != "sema.qmmm-profile/v1":
        raise ValueError("QmmmConfigInvalid: unsupported schema")
    backend = config["backend"]
    if backend["name"] != "PySCF" or importlib.metadata.version("pyscf") != backend["version"]:
        raise ValueError("QmmmBackendUnavailable: pinned PySCF version differs")
    geometry = config["geometry"]
    partition = config["partition"]
    if partition["qm_atoms"] != list(range(len(geometry["elements"]))) or int(geometry["reaction_atom"]) not in partition["qm_atoms"]:
        raise ValueError("QmmmPartitionInvalid: fixed quantum partition differs")
    if len(partition["mm_point_charges_e"]) != len(partition["mm_point_charge_positions_angstrom"]):
        raise ValueError("QmmmPartitionInvalid: embedding charge shape differs")
    return config, payload


def run_quantum(config: dict[str, Any], coordinate_angstrom: float, gradient: bool) -> tuple[float, float]:
    geometry = config["geometry"]
    partition = config["partition"]
    positions = [list(position) for position in geometry["positions_angstrom"]]
    reaction_atom = int(geometry["reaction_atom"])
    positions[reaction_atom][0] = coordinate_angstrom
    molecule = gto.M(
        atom=list(zip(geometry["elements"], positions, strict=True)),
        basis=config["backend"]["basis"],
        charge=int(partition["charge_e"]),
        spin=int(partition["spin_2s"]),
        unit="Angstrom",
        verbose=0,
    )
    mean_field = qmmm.mm_charge(
        scf.RHF(molecule),
        partition["mm_point_charge_positions_angstrom"],
        partition["mm_point_charges_e"],
        unit="Angstrom",
    )
    mean_field.conv_tol = 1e-10
    mean_field.max_cycle = 100
    energy = float(mean_field.kernel())
    if not mean_field.converged or not math.isfinite(energy):
        raise ValueError("QmmmConvergenceFailure: embedded RHF did not converge")
    if not gradient:
        return energy, 0.0
    force = -float(mean_field.nuc_grad_method().kernel()[reaction_atom, 0])
    if not math.isfinite(force):
        raise ValueError("QmmmConvergenceFailure: non-finite quantum force")
    return energy, force


def evaluate_profile(config_path: str) -> tuple[dict[str, Any], dict[str, Any]]:
    config, config_payload = load_config(config_path)
    reaction = config["reaction"]
    validation = config["validation"]
    coordinates = np.linspace(
        float(reaction["coordinate_min_angstrom"]),
        float(reaction["coordinate_max_angstrom"]),
        int(reaction["coordinate_points"]),
    )
    energies = []
    forces = []
    for coordinate in coordinates:
        energy, force = run_quantum(config, float(coordinate), True)
        energies.append(energy)
        forces.append(force)
    energy_symmetry_residual = max(abs(left - right) for left, right in zip(energies, reversed(energies), strict=True))
    force_antisymmetry_residual = max(abs(left + right) for left, right in zip(forces, reversed(forces), strict=True))
    center_index = len(coordinates) // 2
    center_force = abs(forces[center_index])
    gradient_coordinate = float(coordinates[center_index + 2])
    step_angstrom = float(reaction["finite_difference_step_angstrom"])
    energy_left, _ = run_quantum(config, gradient_coordinate - step_angstrom, False)
    energy_right, _ = run_quantum(config, gradient_coordinate + step_angstrom, False)
    finite_difference_gradient = (energy_right - energy_left) / (2.0 * step_angstrom / BOHR_ANGSTROM)
    analytic_gradient = -forces[center_index + 2]
    gradient_residual = abs(finite_difference_gradient - analytic_gradient)
    symmetry_pass = (
        energy_symmetry_residual <= float(validation["max_energy_symmetry_residual_hartree"])
        and force_antisymmetry_residual <= float(validation["max_force_antisymmetry_residual_hartree_per_bohr"])
        and center_force <= float(validation["max_center_force_hartree_per_bohr"])
    )
    gradient_pass = gradient_residual <= float(validation["max_gradient_residual_hartree_per_bohr"])
    result = {
        "schema": "sema.qmmm-result/v1",
        "profile_id": config["id"],
        "config_sha256": hashlib.sha256(config_payload).hexdigest(),
        "backend": config["backend"]["name"],
        "backend_version": config["backend"]["version"],
        "method": config["backend"]["method"],
        "basis": config["backend"]["basis"],
        "embedding": config["backend"]["embedding"],
        "qm_atoms": len(config["partition"]["qm_atoms"]),
        "mm_point_charges": len(config["partition"]["mm_point_charges_e"]),
        "charge_e": int(config["partition"]["charge_e"]),
        "spin_2s": int(config["partition"]["spin_2s"]),
        "link_atoms": int(config["partition"]["link_atoms"]),
        "boundary_treatment": config["partition"]["boundary_treatment"],
        "reaction_coordinate": reaction["coordinate"],
        "coordinate_angstrom": coordinates.tolist(),
        "energies_hartree": energies,
        "forces_hartree_per_bohr": forces,
        "reaction_span_kj_mol": (max(energies) - min(energies)) * HARTREE_KJ_MOL,
        "energy_symmetry_residual_hartree": energy_symmetry_residual,
        "force_antisymmetry_residual_hartree_per_bohr": force_antisymmetry_residual,
        "center_force_hartree_per_bohr": center_force,
        "gradient_residual_hartree_per_bohr": gradient_residual,
        "symmetry_pass": symmetry_pass,
        "gradient_pass": gradient_pass,
        "technical_pass": symmetry_pass and gradient_pass,
        "evidence_class": "validated_fixed_partition_technical" if symmetry_pass and gradient_pass else "failed_fixed_partition_technical",
        "adaptive_partition": False,
        "multicode_validated": False,
    }
    canonical = json.dumps(result, sort_keys=True, separators=(",", ":")).encode()
    result["result_sha256"] = hashlib.sha256(canonical).hexdigest()
    return result, validation


def confined_output(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(RUN_ROOT.resolve()):
        raise ValueError("QmmmOutputInvalid: output is outside runs")
    return path


def write_result(result: dict[str, Any], validation: dict[str, Any], output_path: str) -> dict[str, Any]:
    output = confined_output(output_path)
    output.parent.mkdir(parents=True, exist_ok=True)
    payload = (json.dumps(result, sort_keys=True, indent=2) + "\n").encode()
    if len(payload) > int(validation["max_output_bytes"]):
        raise ValueError("ResourceLimit: QM/MM result exceeds output contract")
    output.write_bytes(payload)
    bridge_result = dict(result)
    bridge_result["result_path"] = str(output)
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
        raise ValueError("QmmmOracleInvalid: direct oracle identity differs")
    energy_residual = max(
        abs(left - right)
        for left, right in zip(result["energies_hartree"], oracle.get("energies_hartree", []), strict=True)
    )
    force_residual = max(
        abs(left - right)
        for left, right in zip(
            result["forces_hartree_per_bohr"],
            oracle.get("forces_hartree_per_bohr", []),
            strict=True,
        )
    )
    gradient_parity_residual = abs(
        result["gradient_residual_hartree_per_bohr"] - oracle.get("gradient_residual_hartree_per_bohr", math.inf)
    )
    direct_parity_pass = (
        result["config_sha256"] == oracle.get("config_sha256")
        and energy_residual <= float(validation["max_oracle_energy_residual_hartree"])
        and force_residual <= float(validation["max_oracle_force_residual_hartree_per_bohr"])
        and gradient_parity_residual <= float(validation["max_oracle_gradient_residual_hartree_per_bohr"])
        and result["technical_pass"] == oracle.get("technical_pass")
    )
    result["direct_oracle_result_sha256"] = expected
    result["direct_oracle_path"] = str(oracle_file)
    result["direct_energy_residual_hartree"] = energy_residual
    result["direct_force_residual_hartree_per_bohr"] = force_residual
    result["direct_gradient_residual_hartree_per_bohr"] = gradient_parity_residual
    result["direct_parity_pass"] = direct_parity_pass
    result["technical_pass"] = result["technical_pass"] and direct_parity_pass
    result["evidence_class"] = (
        "validated_fixed_partition_technical" if result["technical_pass"] else "failed_fixed_partition_technical"
    )
    canonical = json.dumps({key: value for key, value in result.items() if key != "result_sha256"}, sort_keys=True, separators=(",", ":")).encode()
    result["result_sha256"] = hashlib.sha256(canonical).hexdigest()
    return write_result(result, validation, output_path)
