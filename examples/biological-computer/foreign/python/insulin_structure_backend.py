from __future__ import annotations

import hashlib
import json
import math
import random
import tempfile
import tomllib
import urllib.request
from pathlib import Path
from typing import Any

import numpy as np
from openmm import LangevinMiddleIntegrator, LocalEnergyMinimizer, Platform, XmlSerializer, unit
from openmm.app import ForceField, HBonds, Modeller, PDBFile, PME, Simulation

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"
PROTEIN_RESIDUES = {
    "ALA", "ARG", "ASN", "ASP", "CYS", "GLN", "GLU", "GLY", "HIS", "ILE",
    "LEU", "LYS", "MET", "PHE", "PRO", "SER", "THR", "TRP", "TYR", "VAL",
}


def confined_file(raw_path: str, root: Path, max_bytes: int, *, required: bool = True) -> tuple[Path, bytes]:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(root.resolve()) or (required and not path.is_file()):
        raise ValueError(f"InsulinStructureInputInvalid: {path} is outside {root}")
    payload = path.read_bytes() if path.is_file() else b""
    if len(payload) > max_bytes:
        raise ValueError("ResourceLimit: insulin structure input exceeds contract")
    return path, payload


def load_config(config_path: str) -> tuple[dict[str, Any], bytes]:
    _, payload = confined_file(config_path, PROJECT_ROOT, 1_048_576)
    config = tomllib.loads(payload.decode())
    if config.get("schema") != "sema.insulin-atomistic-profile/v1":
        raise ValueError("InsulinStructureConfigInvalid: unsupported schema")
    model = config["model"]
    validation = config["validation"]
    if (
        model["platform"] != "CPU"
        or not 0 < int(model["steps"]) <= int(validation["maximum_steps"])
        or not 0 <= int(model["minimization_max_iterations"]) <= int(validation["maximum_minimization_iterations"])
    ):
        raise ValueError("InsulinStructureConfigInvalid: unqualified execution profile")
    return config, payload


def source_path(config: dict[str, Any]) -> Path:
    path, _ = confined_file(config["source"]["path"], PROJECT_ROOT, int(config["source"]["max_bytes"]), required=False)
    cache_root = (PROJECT_ROOT / ".sema/cache/references").resolve()
    if not path.is_relative_to(cache_root):
        raise ValueError("InsulinStructureInputInvalid: source is outside reference cache")
    return path


def source_digest(path: Path, max_bytes: int) -> tuple[str, int]:
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            size += len(chunk)
            if size > max_bytes:
                raise ValueError("ResourceLimit: insulin structure exceeds artifact contract")
            digest.update(chunk)
    return digest.hexdigest(), size


def verify_source(config: dict[str, Any]) -> Path:
    source = config["source"]
    path = source_path(config)
    if not path.is_file():
        raise FileNotFoundError("InsulinStructureUnavailable: run insulin_structure_fetch.py")
    digest, size = source_digest(path, int(source["max_bytes"]))
    if digest != source["sha256"] or size != int(source["bytes"]):
        raise RuntimeError("InsulinStructureMismatch: source differs from manifest")
    return path


def fetch_structure(config_path: str = "insulin_structure.toml") -> dict[str, Any]:
    config, _ = load_config(config_path)
    source = config["source"]
    path = source_path(config)
    if path.is_file():
        verify_source(config)
        return {"path": str(path), "sha256": source["sha256"], "bytes": source["bytes"], "state": "verified_cached"}
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = None
    digest = hashlib.sha256()
    size = 0
    try:
        with urllib.request.urlopen(source["url"], timeout=120) as response:
            with tempfile.NamedTemporaryFile(mode="wb", dir=path.parent, prefix=".6s34-", suffix=".tmp", delete=False) as output:
                temporary = Path(output.name)
                while chunk := response.read(1024 * 1024):
                    size += len(chunk)
                    if size > int(source["max_bytes"]):
                        raise ValueError("ResourceLimit: insulin structure exceeds artifact contract")
                    digest.update(chunk)
                    output.write(chunk)
        if digest.hexdigest() != source["sha256"] or size != int(source["bytes"]):
            raise RuntimeError("InsulinStructureMismatch: downloaded source differs from manifest")
        assert temporary is not None
        temporary.replace(path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)
    return {"path": str(path), "sha256": digest.hexdigest(), "bytes": size, "state": "downloaded_verified"}


def protein_model(
    pdb: PDBFile,
    frame: int,
    force_field: ForceField,
    ph: float,
    platform: Platform,
) -> Modeller:
    model = Modeller(pdb.topology, pdb.getPositions(frame=frame))
    model.delete([residue for residue in model.topology.residues() if residue.name not in PROTEIN_RESIDUES])
    model.delete([atom for atom in model.topology.atoms() if atom.element.symbol == "H"])
    model.addHydrogens(force_field, pH=ph, platform=platform)
    return model


def minimum_interface_distance(model: Modeller, split_index: int) -> float:
    positions = np.asarray(model.positions.value_in_unit(unit.angstrom))
    left = [atom.index for atom in model.topology.atoms() if atom.index < split_index and atom.element.symbol != "H"]
    right = [atom.index for atom in model.topology.atoms() if atom.index >= split_index and atom.element.symbol != "H"]
    distances = np.linalg.norm(positions[left, None] - positions[None, right], axis=2)
    return float(np.min(distances))


def evaluate_profile(config_path: str) -> tuple[dict[str, Any], dict[str, Any]]:
    config, config_payload = load_config(config_path)
    source = config["source"]
    model_config = config["model"]
    validation = config["validation"]
    random.seed(int(model_config["random_seed"]))
    pdb = PDBFile(str(verify_source(config)))
    if pdb.getNumFrames() != int(validation["monomers"]):
        raise ValueError("InsulinStructureInvalid: biological assembly is not a dimer")
    force_field = ForceField(model_config["force_field"], model_config["water_model"])
    hydrogen_platform = Platform.getPlatformByName("Reference")
    monomer = protein_model(pdb, 0, force_field, float(model_config["ph"]), hydrogen_platform)
    partner = protein_model(pdb, 1, force_field, float(model_config["ph"]), hydrogen_platform)
    split_index = monomer.topology.getNumAtoms()
    monomer.add(partner.topology, partner.positions)
    monomer.topology.setPeriodicBoxVectors(None)
    protein_atoms = monomer.topology.getNumAtoms()
    protein_residues = monomer.topology.getNumResidues()
    interface_contact = minimum_interface_distance(monomer, split_index)
    disulfides = sum(
        atom1.element.symbol == "S" and atom2.element.symbol == "S"
        for atom1, atom2 in monomer.topology.bonds()
    )
    monomer.addSolvent(
        force_field,
        model=model_config["solvent_model"],
        padding=float(model_config["padding_nm"]) * unit.nanometer,
        ionicStrength=float(model_config["ionic_strength_molar"]) * unit.molar,
    )
    atoms = monomer.topology.getNumAtoms()
    if atoms > int(validation["maximum_atoms"]):
        raise ValueError("ResourceLimit: solvated insulin system exceeds atom contract")
    system = force_field.createSystem(
        monomer.topology,
        nonbondedMethod=PME,
        nonbondedCutoff=float(model_config["nonbonded_cutoff_nm"]) * unit.nanometer,
        constraints=HBonds,
        rigidWater=True,
        removeCMMotion=True,
    )
    integrator = LangevinMiddleIntegrator(
        float(model_config["temperature_k"]) * unit.kelvin,
        float(model_config["friction_per_ps"]) / unit.picosecond,
        float(model_config["step_fs"]) * unit.femtosecond,
    )
    integrator.setRandomNumberSeed(int(model_config["random_seed"]))
    platform = Platform.getPlatformByName(model_config["platform"])
    properties = {"Threads": "1", "DeterministicForces": "true"}
    simulation = Simulation(monomer.topology, system, integrator, platform, properties)
    simulation.context.setPositions(monomer.positions)
    initial = simulation.context.getState(getEnergy=True)
    initial_energy = float(initial.getPotentialEnergy().value_in_unit(unit.kilojoule_per_mole))
    LocalEnergyMinimizer.minimize(
        simulation.context,
        tolerance=float(model_config["minimization_tolerance_kj_mol_nm"]) * unit.kilojoule_per_mole / unit.nanometer,
        maxIterations=int(model_config["minimization_max_iterations"]),
    )
    simulation.context.setVelocitiesToTemperature(
        float(model_config["temperature_k"]) * unit.kelvin,
        int(model_config["random_seed"]),
    )
    simulation.step(int(model_config["steps"]))
    final = simulation.context.getState(getEnergy=True, getForces=True, getPositions=True, enforcePeriodicBox=True)
    final_energy = float(final.getPotentialEnergy().value_in_unit(unit.kilojoule_per_mole))
    forces = np.asarray(final.getForces(asNumpy=True).value_in_unit(unit.kilojoule_per_mole / unit.nanometer))
    positions = np.asarray(final.getPositions(asNumpy=True).value_in_unit(unit.nanometer), dtype="<f8")
    max_force = float(np.max(np.linalg.norm(forces, axis=1)))
    finite = math.isfinite(initial_energy) and math.isfinite(final_energy) and np.isfinite(forces).all() and np.isfinite(positions).all()
    structural_pass = (
        protein_residues == int(validation["protein_residues"])
        and disulfides >= int(validation["minimum_disulfide_bonds"])
        and interface_contact <= float(validation["maximum_interface_contact_angstrom"])
    )
    technical_pass = finite and structural_pass and max_force <= float(validation["maximum_force_kj_mol_nm"])
    result = {
        "schema": "sema.insulin-atomistic-result/v1",
        "profile_id": config["id"],
        "config_sha256": hashlib.sha256(config_payload).hexdigest(),
        "source_sha256": source["sha256"],
        "pdb_id": source["pdb_id"],
        "assembly": int(source["assembly"]),
        "license": source["license"],
        "doi": source["doi"],
        "backend": "OpenMM",
        "backend_version": Platform.getOpenMMVersion(),
        "platform": model_config["platform"],
        "force_field": model_config["force_field"],
        "water_model": model_config["water_model"],
        "temperature_k": float(model_config["temperature_k"]),
        "ph": float(model_config["ph"]),
        "ionic_strength_molar": float(model_config["ionic_strength_molar"]),
        "monomers": int(validation["monomers"]),
        "protein_residues": protein_residues,
        "protein_atoms": protein_atoms,
        "atoms": atoms,
        "solvent_atoms": atoms - protein_atoms,
        "disulfide_bonds": disulfides,
        "interface_contact_angstrom": interface_contact,
        "initial_energy_kj_mol": initial_energy,
        "final_energy_kj_mol": final_energy,
        "max_force_kj_mol_nm": max_force,
        "steps": int(model_config["steps"]),
        "system_sha256": hashlib.sha256(XmlSerializer.serialize(system).encode()).hexdigest(),
        "final_positions_sha256": hashlib.sha256(positions.tobytes()).hexdigest(),
        "structural_pass": structural_pass,
        "technical_pass": technical_pass,
        "association_validated": False,
        "evidence_class": "validated_atomistic_technical" if technical_pass else "failed_atomistic_technical",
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
        raise ValueError("InsulinStructureOutputInvalid: output is outside runs")
    return path


def write_result(result: dict[str, Any], validation: dict[str, Any], output_path: str) -> dict[str, Any]:
    output = confined_output(output_path)
    output.parent.mkdir(parents=True, exist_ok=True)
    payload = (json.dumps(result, sort_keys=True, indent=2) + "\n").encode()
    if len(payload) > int(validation["max_output_bytes"]):
        raise ValueError("ResourceLimit: insulin structure result exceeds output contract")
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
    parity_fields = (
        "config_sha256", "source_sha256", "system_sha256", "final_positions_sha256",
        "protein_residues", "protein_atoms", "atoms", "disulfide_bonds",
        "interface_contact_angstrom", "initial_energy_kj_mol", "final_energy_kj_mol",
        "max_force_kj_mol_nm", "structural_pass", "technical_pass",
    )
    direct_parity_pass = all(result[field] == oracle.get(field) for field in parity_fields)
    result["direct_oracle_result_sha256"] = oracle.get("result_sha256", "")
    result["direct_oracle_path"] = str(oracle_file)
    result["direct_parity_pass"] = direct_parity_pass
    result["technical_pass"] = result["technical_pass"] and direct_parity_pass
    result["evidence_class"] = "validated_atomistic_technical" if result["technical_pass"] else "failed_atomistic_technical"
    canonical = json.dumps({key: value for key, value in result.items() if key != "result_sha256"}, sort_keys=True, separators=(",", ":")).encode()
    result["result_sha256"] = hashlib.sha256(canonical).hexdigest()
    return write_result(result, validation, output_path)
