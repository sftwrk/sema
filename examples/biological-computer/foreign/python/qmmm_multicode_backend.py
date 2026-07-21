from __future__ import annotations

import hashlib
import importlib.util
import json
import math
import platform
import tomllib
from pathlib import Path
from typing import Any

import numpy as np
import pyscf
from pyscf import gto, qmmm, scf

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"


class QmmmMulticodeError(RuntimeError):
    """Base class for typed Phase 7 profile failures."""


class QmmmMulticodeConfigInvalid(QmmmMulticodeError):
    pass


class QmmmStructureIdentityMismatch(QmmmMulticodeError):
    pass


class QmmmSecondaryBackendUnavailable(QmmmMulticodeError):
    pass


def _sha256(payload: bytes) -> str:
    return hashlib.sha256(payload).hexdigest()


def _canonical(value: Any) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def _confined_file(raw_path: str, root: Path, maximum_bytes: int) -> tuple[Path, bytes]:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(root.resolve()) or not path.is_file():
        raise QmmmMulticodeConfigInvalid(f"QmmmInputInvalid: {path} is outside {root}")
    payload = path.read_bytes()
    if len(payload) > maximum_bytes:
        raise QmmmMulticodeConfigInvalid(f"ResourceLimit: {path} exceeds {maximum_bytes} bytes")
    return path, payload


def load_config(config_path: str) -> tuple[dict[str, Any], bytes]:
    _, payload = _confined_file(config_path, PROJECT_ROOT, 1_048_576)
    config = tomllib.loads(payload.decode())
    if config.get("schema") != "sema.qmmm-multicode-profile/v2":
        raise QmmmMulticodeConfigInvalid("QmmmMulticodeConfigInvalid: unsupported schema")
    return config, payload


def _atom_id(atom: dict[str, Any]) -> str:
    return (
        f"6S34:copy{atom['coordinate_set_index']}:{atom['chain']}:{atom['residue_name']}:"
        f"{atom['residue_number']}:{atom['atom_name']}:{atom['serial']}"
    )


def _parse_atom_line(line: str) -> dict[str, Any]:
    return {
        "serial": int(line[6:11]),
        "atom_name": line[12:16].strip(),
        "alternate_location": line[16:17].strip(),
        "residue_name": line[17:20].strip(),
        "chain": line[21:22].strip(),
        "residue_number": int(line[22:26]),
        "insertion_code": line[26:27].strip(),
        "position_angstrom": np.asarray(
            [float(line[30:38]), float(line[38:46]), float(line[46:54])], dtype=np.float64
        ),
        "element": line[76:78].strip(),
    }


def _source_atom(lines: list[str], identity: dict[str, Any]) -> dict[str, Any]:
    occurrence = int(identity["coordinate_set_index"])
    candidates = []
    for line in lines:
        if not line.startswith(("ATOM  ", "HETATM")):
            continue
        atom = _parse_atom_line(line)
        if atom["serial"] == int(identity["serial"]):
            candidates.append(atom)
    if occurrence < 1 or occurrence > len(candidates):
        raise QmmmStructureIdentityMismatch(
            f"QmmmStructureIdentityMismatch: serial {identity['serial']} occurrence {occurrence} absent"
        )
    atom = candidates[occurrence - 1]
    expected = {
        "atom_name": str(identity["atom_name"]),
        "residue_name": str(identity["residue_name"]),
        "chain": str(identity["chain"]),
        "residue_number": int(identity["residue_number"]),
        "alternate_location": str(identity.get("alternate_location", "")),
        "insertion_code": str(identity.get("insertion_code", "")),
        "element": str(identity["element"]),
    }
    if any(atom[key] != value for key, value in expected.items()):
        raise QmmmStructureIdentityMismatch(
            f"QmmmStructureIdentityMismatch: {_atom_id({**identity})} record differs"
        )
    atom["coordinate_set_index"] = occurrence
    return atom


def _verified_partition(config: dict[str, Any]) -> tuple[dict[str, Any], dict[str, Any]]:
    source = config["source"]
    _, pdb_payload = _confined_file(source["path"], PROJECT_ROOT, int(source["max_bytes"]))
    structure_sha256 = _sha256(pdb_payload)
    if structure_sha256 != source["sha256"]:
        raise QmmmStructureIdentityMismatch("QmmmStructureIdentityMismatch: pinned 6S34 digest differs")
    lines = pdb_payload.decode().splitlines()
    partition = config["partition"]
    atom_configs: list[dict[str, Any]] = []
    atom_configs.extend(partition["qm_atoms"])
    for boundary in partition["boundaries"]:
        atom_configs.append(boundary["mm_atom"])
    for site in partition["embedding_sites"]:
        atom_configs.append(site["atom"])
    atoms: dict[str, dict[str, Any]] = {}
    for identity in atom_configs:
        atom = _source_atom(lines, identity)
        atoms[_atom_id(atom)] = atom
    qm_atoms = [_source_atom(lines, identity) for identity in partition["qm_atoms"]]
    boundaries = []
    for boundary in partition["boundaries"]:
        qm_atom = _source_atom(lines, boundary["qm_atom"])
        mm_atom = _source_atom(lines, boundary["mm_atom"])
        if np.linalg.norm(qm_atom["position_angstrom"] - mm_atom["position_angstrom"]) > float(
            boundary["maximum_source_bond_angstrom"]
        ):
            raise QmmmStructureIdentityMismatch(
                f"QmmmStructureIdentityMismatch: boundary {boundary['id']} is not bonded"
            )
        boundaries.append((boundary, qm_atom, mm_atom))
    sites = []
    for site in partition["embedding_sites"]:
        atom = _source_atom(lines, site["atom"])
        sites.append((site, atom))
    source_distance = float(
        np.linalg.norm(qm_atoms[1]["position_angstrom"] - qm_atoms[0]["position_angstrom"])
    )
    expected_distance = float(config["reaction_coordinate"]["source_distance_angstrom"])
    if abs(source_distance - expected_distance) > float(
        config["reaction_coordinate"]["source_distance_tolerance_angstrom"]
    ):
        raise QmmmStructureIdentityMismatch(
            "QmmmStructureIdentityMismatch: pinned disulfide distance differs"
        )
    identity_payload = {
        "source_sha256": structure_sha256,
        "partition_id": partition["id"],
        "qm_atoms": [_atom_id(atom) for atom in qm_atoms],
        "boundaries": [
            {
                "id": boundary["id"],
                "qm_atom": _atom_id(qm_atom),
                "mm_atom": _atom_id(mm_atom),
                "link_id": boundary["link_id"],
                "link_element": boundary["link_element"],
                "link_distance_angstrom": boundary["link_distance_angstrom"],
            }
            for boundary, qm_atom, mm_atom in boundaries
        ],
        "embedding": [
            {"id": site["id"], "atom": _atom_id(atom), "charge_e": site["charge_e"]}
            for site, atom in sites
        ],
        "embedding_model": partition["embedding_model"],
        "qm_charge_e": partition["qm_charge_e"],
        "spin_multiplicity": partition["spin_multiplicity"],
    }
    expected_partition_sha256 = partition["identity_sha256"]
    observed_partition_sha256 = _sha256(_canonical(identity_payload))
    if observed_partition_sha256 != expected_partition_sha256:
        raise QmmmStructureIdentityMismatch(
            "QmmmStructureIdentityMismatch: fixed partition identity digest differs"
        )
    return {
        "structure_sha256": structure_sha256,
        "qm_atoms": qm_atoms,
        "boundaries": boundaries,
        "embedding_sites": sites,
        "source_distance_angstrom": source_distance,
        "identity_payload": identity_payload,
        "identity_sha256": observed_partition_sha256,
    }, identity_payload


def _geometry(partition: dict[str, Any], distance_angstrom: float) -> tuple[list[tuple[str, np.ndarray]], np.ndarray, np.ndarray]:
    original = [atom["position_angstrom"] for atom in partition["qm_atoms"]]
    center = 0.5 * (original[0] + original[1])
    axis = original[1] - original[0]
    axis = axis / np.linalg.norm(axis)
    sulfurs = [center - 0.5 * distance_angstrom * axis, center + 0.5 * distance_angstrom * axis]
    qm_geometry: list[tuple[str, np.ndarray]] = [("S", sulfurs[0]), ("S", sulfurs[1])]
    for index, (boundary, _, mm_atom) in enumerate(partition["boundaries"]):
        direction = mm_atom["position_angstrom"] - sulfurs[index]
        direction = direction / np.linalg.norm(direction)
        link_position = sulfurs[index] + float(boundary["link_distance_angstrom"]) * direction
        qm_geometry.append((str(boundary["link_element"]), link_position))
    embedding_positions = np.asarray(
        [atom["position_angstrom"] for _, atom in partition["embedding_sites"]], dtype=np.float64
    )
    embedding_charges = np.asarray(
        [float(site["charge_e"]) for site, _ in partition["embedding_sites"]], dtype=np.float64
    )
    return qm_geometry, embedding_positions, embedding_charges


def _pyscf_point(
    config: dict[str, Any], partition: dict[str, Any], distance_angstrom: float
) -> tuple[float, list[float], bool, int]:
    primary = config["primary"]
    geometry, embedding_positions, embedding_charges = _geometry(partition, distance_angstrom)
    molecule = gto.M(
        atom=[(element, position.tolist()) for element, position in geometry],
        unit="Angstrom",
        charge=int(config["partition"]["qm_charge_e"]),
        spin=int(config["partition"]["spin_multiplicity"]) - 1,
        basis=str(primary["basis"]),
        symmetry=False,
        verbose=0,
    )
    solver = scf.RHF(molecule)
    solver.conv_tol = float(primary["density_tolerance"])
    solver.max_cycle = int(primary["maximum_scf_iterations"])
    embedded_solver = qmmm.mm_charge(solver, embedding_positions, embedding_charges, unit="Angstrom")
    energy = float(embedded_solver.kernel())
    density = embedded_solver.make_rdm1()
    mulliken_charges = embedded_solver.mulliken_pop(molecule, density, verbose=0)[1]
    return energy, [float(value) for value in mulliken_charges], bool(embedded_solver.converged), int(embedded_solver.cycles)


def _primary_scan(config: dict[str, Any], partition: dict[str, Any], distances: list[float]) -> dict[str, Any]:
    step = float(config["reaction_coordinate"]["finite_difference_step_angstrom"])
    energies: list[float] = []
    forces: list[float] = []
    charges: list[list[float]] = []
    iterations: list[int] = []
    converged = True
    for distance in distances:
        energy, point_charges, point_converged, cycles = _pyscf_point(config, partition, distance)
        plus_energy, _, plus_converged, _ = _pyscf_point(config, partition, distance + step)
        minus_energy, _, minus_converged, _ = _pyscf_point(config, partition, distance - step)
        energies.append(energy)
        forces.append(float(-(plus_energy - minus_energy) / (2.0 * step)))
        charges.append(point_charges)
        iterations.append(cycles)
        converged = converged and point_converged and plus_converged and minus_converged
    return {
        "energies_hartree": energies,
        "forces_hartree_per_angstrom": forces,
        "mulliken_charges_e": charges,
        "iterations": iterations,
        "converged": converged,
    }


def _psi4_point(
    psi4: Any,
    config: dict[str, Any],
    partition: dict[str, Any],
    distance_angstrom: float,
) -> tuple[float, list[float]]:
    secondary = config["secondary"]
    geometry, embedding_positions, embedding_charges = _geometry(partition, distance_angstrom)
    geometry_lines = [
        f"{config['partition']['qm_charge_e']} {config['partition']['spin_multiplicity']}"
    ]
    geometry_lines.extend(
        f"{element} {position[0]:.15f} {position[1]:.15f} {position[2]:.15f}"
        for element, position in geometry
    )
    geometry_lines.extend(("units angstrom", "symmetry c1", "no_reorient", "no_com"))
    molecule = psi4.geometry("\n".join(geometry_lines))
    psi4.core.be_quiet()
    psi4.set_num_threads(1)
    psi4.set_options(
        {
            "e_convergence": float(secondary["energy_tolerance"]),
            "d_convergence": float(secondary["density_tolerance"]),
            "maxiter": int(secondary["maximum_scf_iterations"]),
            "reference": "rhf",
            "scf_type": "pk",
        }
    )
    angstrom_per_bohr = 0.529177210903
    external_potentials = [
        [
            float(charge),
            [float(component / angstrom_per_bohr) for component in position],
        ]
        for charge, position in zip(embedding_charges, embedding_positions, strict=True)
    ]
    energy, wavefunction = psi4.energy(
        f"{secondary['method']}/{secondary['basis']}",
        molecule=molecule,
        external_potentials=external_potentials,
        return_wfn=True,
    )
    psi4.oeprop(wavefunction, "MULLIKEN_CHARGES")
    charges = wavefunction.atomic_point_charges().to_array()
    return float(energy), [float(value) for value in charges]


def _secondary_scan(
    config: dict[str, Any], partition: dict[str, Any], distances: list[float]
) -> dict[str, Any]:
    secondary = config["secondary"]
    module_name = str(secondary["python_module"])
    if importlib.util.find_spec(module_name) is None:
        return {
            "status": "unavailable",
            "failure_code": "QmmmSecondaryBackendUnavailable",
            "reason": f"required real Python module {module_name!r} is not installed",
            "version": "unavailable",
            "executed": False,
            "energies_hartree": [],
            "forces_hartree_per_angstrom": [],
            "atomic_charges_e": [],
            "converged": False,
        }
    try:
        psi4 = __import__(module_name)
        version = str(psi4.__version__)
        if version != str(secondary["version"]):
            return {
                "status": "version_mismatch",
                "failure_code": "QmmmSecondaryBackendVersionMismatch",
                "reason": f"observed {module_name} {version}, required {secondary['version']}",
                "version": version,
                "executed": False,
                "energies_hartree": [],
                "forces_hartree_per_angstrom": [],
                "atomic_charges_e": [],
                "converged": False,
            }
        step = float(config["reaction_coordinate"]["finite_difference_step_angstrom"])
        energies: list[float] = []
        forces: list[float] = []
        charges: list[list[float]] = []
        for distance in distances:
            energy, point_charges = _psi4_point(psi4, config, partition, distance)
            plus_energy, _ = _psi4_point(psi4, config, partition, distance + step)
            minus_energy, _ = _psi4_point(psi4, config, partition, distance - step)
            energies.append(energy)
            forces.append(float(-(plus_energy - minus_energy) / (2.0 * step)))
            charges.append(point_charges)
        return {
            "status": "real_measured",
            "failure_code": "",
            "reason": "",
            "version": version,
            "executed": True,
            "energies_hartree": energies,
            "forces_hartree_per_angstrom": forces,
            "atomic_charges_e": charges,
            "converged": True,
        }
    except Exception as error:  # pragma: no cover - only exercised when optional Psi4 exists
        return {
            "status": "execution_failed",
            "failure_code": "QmmmSecondaryBackendExecutionFailed",
            "reason": f"{type(error).__name__}: {error}",
            "version": str(locals().get("version", "unknown")),
            "executed": True,
            "energies_hartree": [],
            "forces_hartree_per_angstrom": [],
            "atomic_charges_e": [],
            "converged": False,
        }


def evaluate_profile(config_path: str) -> tuple[dict[str, Any], dict[str, Any]]:
    config, config_payload = load_config(config_path)
    partition, _ = _verified_partition(config)
    primary = config["primary"]
    if pyscf.__version__ != primary["version"]:
        raise QmmmMulticodeConfigInvalid(
            f"QmmmPrimaryBackendVersionMismatch: observed {pyscf.__version__}, required {primary['version']}"
        )
    backend_path, backend_payload = _confined_file(
        config["identity"]["backend_source_path"], PROJECT_ROOT, 1_048_576
    )
    backend_sha256 = _sha256(backend_payload)
    if backend_sha256 != config["identity"]["backend_source_sha256"]:
        raise QmmmMulticodeConfigInvalid("QmmmBackendIdentityMismatch: backend source digest differs")
    sema_contract_path, sema_contract_payload = _confined_file(
        config["identity"]["sema_contract_source_path"], PROJECT_ROOT, 1_048_576
    )
    sema_contract_sha256 = _sha256(sema_contract_payload)
    if sema_contract_sha256 != config["identity"]["sema_contract_source_sha256"]:
        raise QmmmMulticodeConfigInvalid(
            "QmmmBackendIdentityMismatch: Sema contract source digest differs"
        )
    oracle_source_path, oracle_source_payload = _confined_file(
        config["identity"]["oracle_source_path"], PROJECT_ROOT, 1_048_576
    )
    oracle_source_sha256 = _sha256(oracle_source_payload)
    if oracle_source_sha256 != config["identity"]["oracle_source_sha256"]:
        raise QmmmMulticodeConfigInvalid(
            "QmmmBackendIdentityMismatch: direct oracle source digest differs"
        )
    coordinate = config["reaction_coordinate"]
    source_distance = partition["source_distance_angstrom"]
    distances = [source_distance + float(offset) for offset in coordinate["offsets_angstrom"]]
    if len(distances) > int(config["validation"]["maximum_scan_points"]):
        raise QmmmMulticodeConfigInvalid("ResourceLimit: too many reaction-coordinate points")
    primary_result = _primary_scan(config, partition, distances)
    secondary_result = _secondary_scan(config, partition, distances)
    charge_residual = max(
        abs(sum(point) - float(config["partition"]["qm_charge_e"]))
        for point in primary_result["mulliken_charges_e"]
    )
    partition_identity_pass = (
        partition["identity_sha256"] == config["partition"]["identity_sha256"]
        and partition["structure_sha256"] == config["source"]["sha256"]
    )
    primary_technical_pass = (
        primary_result["converged"]
        and charge_residual <= float(config["validation"]["maximum_charge_sum_residual_e"])
        and all(math.isfinite(value) for value in primary_result["energies_hartree"])
        and all(math.isfinite(value) for value in primary_result["forces_hartree_per_angstrom"])
    )
    secondary_available = secondary_result["status"] == "real_measured"
    energy_residual = -1.0
    force_residual = -1.0
    atomic_charge_residual = -1.0
    reaction_coordinate_parity = (
        secondary_available
        and len(secondary_result["energies_hartree"]) == len(distances)
        and len(secondary_result["forces_hartree_per_angstrom"]) == len(distances)
        and len(secondary_result["atomic_charges_e"]) == len(distances)
    )
    if reaction_coordinate_parity:
        energy_residual = max(
            abs(primary - secondary)
            for primary, secondary in zip(
                primary_result["energies_hartree"],
                secondary_result["energies_hartree"],
                strict=True,
            )
        )
        force_residual = max(
            abs(primary - secondary)
            for primary, secondary in zip(
                primary_result["forces_hartree_per_angstrom"],
                secondary_result["forces_hartree_per_angstrom"],
                strict=True,
            )
        )
        atomic_charge_residual = max(
            abs(primary - secondary)
            for primary_point, secondary_point in zip(
                primary_result["mulliken_charges_e"],
                secondary_result["atomic_charges_e"],
                strict=True,
            )
            for primary, secondary in zip(primary_point, secondary_point, strict=True)
        )
    energy_parity = (
        reaction_coordinate_parity
        and energy_residual <= float(config["validation"]["maximum_energy_residual_hartree"])
    )
    force_parity = (
        reaction_coordinate_parity
        and force_residual
        <= float(config["validation"]["maximum_force_residual_hartree_per_angstrom"])
    )
    charge_parity = (
        reaction_coordinate_parity
        and atomic_charge_residual
        <= float(config["validation"]["maximum_atomic_charge_residual_e"])
    )
    multicode_pass = (
        partition_identity_pass
        and primary_technical_pass
        and secondary_available
        and secondary_result["converged"]
        and energy_parity
        and force_parity
        and charge_parity
        and reaction_coordinate_parity
    )
    result = {
        "schema": "sema.qmmm-multicode-result/v2",
        "profile_id": config["id"],
        "config_sha256": _sha256(config_payload),
        "backend_source_path": str(backend_path.relative_to(PROJECT_ROOT)),
        "backend_source_sha256": backend_sha256,
        "sema_contract_source_path": str(sema_contract_path.relative_to(PROJECT_ROOT)),
        "sema_contract_source_sha256": sema_contract_sha256,
        "oracle_source_path": str(oracle_source_path.relative_to(PROJECT_ROOT)),
        "oracle_source_sha256": oracle_source_sha256,
        "structure_path": config["source"]["path"],
        "structure_sha256": partition["structure_sha256"],
        "pdb_id": config["source"]["pdb_id"],
        "partition_id": config["partition"]["id"],
        "partition_identity_sha256": partition["identity_sha256"],
        "qm_atom_ids": partition["identity_payload"]["qm_atoms"],
        "boundary_identities": partition["identity_payload"]["boundaries"],
        "link_atom_ids": [item["link_id"] for item in partition["identity_payload"]["boundaries"]],
        "embedding_site_identities": partition["identity_payload"]["embedding"],
        "embedding_model": config["partition"]["embedding_model"],
        "embedding_total_charge_e": float(
            sum(item["charge_e"] for item in partition["identity_payload"]["embedding"])
        ),
        "qm_charge_e": int(config["partition"]["qm_charge_e"]),
        "spin_multiplicity": int(config["partition"]["spin_multiplicity"]),
        "source_reaction_coordinate_angstrom": source_distance,
        "reaction_coordinates_angstrom": distances,
        "primary_backend": primary["backend"],
        "primary_version": primary["version"],
        "primary_method": primary["method"],
        "primary_basis": primary["basis"],
        "primary_status": "real_measured" if primary_result["converged"] else "execution_failed",
        "primary_executed": True,
        "primary_energies_hartree": primary_result["energies_hartree"],
        "primary_forces_hartree_per_angstrom": primary_result["forces_hartree_per_angstrom"],
        "primary_mulliken_charges_e": primary_result["mulliken_charges_e"],
        "primary_scf_iterations": primary_result["iterations"],
        "primary_converged": primary_result["converged"],
        "primary_charge_sum_residual_e": charge_residual,
        "secondary_backend": config["secondary"]["backend"],
        "secondary_requested_version": config["secondary"]["version"],
        "secondary_observed_version": secondary_result["version"],
        "secondary_status": secondary_result["status"],
        "secondary_failure_code": secondary_result["failure_code"],
        "secondary_unavailable_reason": secondary_result["reason"],
        "secondary_executed": secondary_result["executed"],
        "secondary_energies_hartree": secondary_result["energies_hartree"],
        "secondary_forces_hartree_per_angstrom": secondary_result["forces_hartree_per_angstrom"],
        "secondary_atomic_charges_e": secondary_result["atomic_charges_e"],
        "secondary_converged": secondary_result["converged"],
        "partition_identity_pass": partition_identity_pass,
        "primary_technical_pass": primary_technical_pass,
        "multicode_energy_parity_pass": energy_parity,
        "multicode_force_parity_pass": force_parity,
        "multicode_charge_parity_pass": charge_parity,
        "multicode_reaction_coordinate_parity_pass": reaction_coordinate_parity,
        "multicode_technical_pass": multicode_pass,
        "insulin_partition_validated": partition_identity_pass,
        "phase7_validated": multicode_pass,
        "multicode_residuals_available": reaction_coordinate_parity,
        "maximum_energy_residual_hartree": energy_residual,
        "maximum_force_residual_hartree_per_angstrom": force_residual,
        "maximum_atomic_charge_residual_e": atomic_charge_residual,
        "scientific_validated": False,
        "evidence_class": (
            "validated_insulin_fixed_qmmm_multicode"
            if multicode_pass
            else "insulin_fixed_qmmm_secondary_unavailable"
            if secondary_result["status"] == "unavailable"
            else "failed_insulin_fixed_qmmm_multicode"
        ),
        "platform": f"{platform.system()}-{platform.machine()}",
    }
    validation = config["validation"]
    return result, validation


def _logical_payload(result: dict[str, Any]) -> dict[str, Any]:
    excluded = {
        "result_path",
        "result_sha256",
        "direct_oracle_path",
        "direct_oracle_result_sha256",
        "direct_residual",
        "direct_parity_pass",
    }
    return {key: value for key, value in result.items() if key not in excluded}


def _confined_output(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(RUN_ROOT.resolve()):
        raise QmmmMulticodeConfigInvalid("QmmmOutputInvalid: output is outside runs")
    return path


def _write_result(result: dict[str, Any], validation: dict[str, Any], output_path: str) -> dict[str, Any]:
    output = _confined_output(output_path)
    result["result_sha256"] = _sha256(_canonical(_logical_payload(result)))
    payload = (json.dumps(result, sort_keys=True, indent=2) + "\n").encode()
    if len(payload) > int(validation["max_output_bytes"]):
        raise QmmmMulticodeConfigInvalid("ResourceLimit: Phase 7 result exceeds output contract")
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(payload)
    bridge_result = dict(result)
    bridge_result["result_path"] = str(output.relative_to(PROJECT_ROOT))
    return bridge_result


def write_oracle(config_path: str, output_path: str) -> dict[str, Any]:
    result, validation = evaluate_profile(config_path)
    return _write_result(result, validation, output_path)


def _maximum_numeric_residual(current: Any, direct: Any) -> float:
    if isinstance(current, dict) and isinstance(direct, dict):
        common = current.keys() & direct.keys()
        return max((_maximum_numeric_residual(current[key], direct[key]) for key in common), default=0.0)
    if isinstance(current, list) and isinstance(direct, list):
        if len(current) != len(direct):
            return math.inf
        return max((_maximum_numeric_residual(a, b) for a, b in zip(current, direct, strict=True)), default=0.0)
    if isinstance(current, (int, float)) and not isinstance(current, bool):
        if not isinstance(direct, (int, float)) or isinstance(direct, bool):
            return math.inf
        return abs(float(current) - float(direct))
    return 0.0 if current == direct else math.inf


def run_profile(config_path: str, oracle_path: str, output_path: str) -> dict[str, Any]:
    result, validation = evaluate_profile(config_path)
    _, oracle_payload = _confined_file(oracle_path, RUN_ROOT, int(validation["max_output_bytes"]))
    oracle = json.loads(oracle_payload)
    oracle_identity = str(oracle.get("result_sha256", ""))
    if len(oracle_identity) != 64 or _sha256(_canonical(_logical_payload(oracle))) != oracle_identity:
        raise QmmmMulticodeConfigInvalid("QmmmDirectOracleIdentityMismatch: logical digest differs")
    current_logical = _logical_payload(result)
    oracle_logical = _logical_payload(oracle)
    direct_residual = _maximum_numeric_residual(current_logical, oracle_logical)
    direct_parity = (
        direct_residual <= float(validation["maximum_direct_residual"])
        and current_logical.keys() == oracle_logical.keys()
        and all(
            current_logical[key] == oracle_logical[key]
            for key in current_logical
            if not isinstance(current_logical[key], (int, float, list, dict))
        )
    )
    result["direct_oracle_result_sha256"] = oracle_identity
    result["direct_oracle_path"] = str(_confined_output(oracle_path).relative_to(PROJECT_ROOT))
    result["direct_residual"] = direct_residual
    result["direct_parity_pass"] = direct_parity
    result["phase7_validated"] = result["multicode_technical_pass"] and direct_parity
    result["scientific_validated"] = False
    if not direct_parity:
        result["evidence_class"] = "failed_insulin_fixed_qmmm_direct_parity"
    return _write_result(result, validation, output_path)
