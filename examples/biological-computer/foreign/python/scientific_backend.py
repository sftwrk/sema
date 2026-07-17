from __future__ import annotations

import hashlib
import json
import math
import tomllib
from functools import lru_cache
from pathlib import Path
from typing import Any

import numpy as np
import openmm
from openmm import Platform, VerletIntegrator, unit
from openmm.app import ForceField, HBonds, PME, PDBFile, Simulation


PROJECT_ROOT = Path(__file__).resolve().parents[2]
GAS_CONSTANT_KJ_MOL_K = 0.00831446261815324
OPENMM_PACKAGE_VERSION = openmm.version.short_version
OPENMM_ENGINE_BUILD = openmm.version.full_version


def load_config(config_path: str) -> tuple[dict[str, Any], bytes]:
    path = Path(config_path).resolve()
    payload = path.read_bytes()
    config = tomllib.loads(payload.decode("utf-8"))
    if config["schema"] != "sema.biological-benchmark/v1":
        raise ValueError(f"unsupported benchmark schema {config['schema']}")
    configured_version = str(config["backend"]["version"])
    if OPENMM_PACKAGE_VERSION != configured_version:
        raise RuntimeError(
            f"BackendMismatch: configured OpenMM {configured_version}, loaded {OPENMM_PACKAGE_VERSION}"
        )
    return config, payload


def fixture_path(config: dict[str, Any]) -> Path:
    digest = config["input"]["sha256"]
    path = PROJECT_ROOT / ".sema" / "cache" / "inputs" / f"{digest}.pdb"
    if not path.is_file():
        raise FileNotFoundError(f"InputUnavailable: run prepare_fixture.py for {digest}")
    payload = path.read_bytes()
    if len(payload) != int(config["input"]["bytes"]):
        raise ValueError("InputInvalid: cached fixture size mismatch")
    if hashlib.sha256(payload).hexdigest() != digest:
        raise ValueError("InputInvalid: cached fixture SHA-256 mismatch")
    return path


def platform_properties(platform: Platform, platform_name: str) -> dict[str, str]:
    supported = set(platform.getPropertyNames())
    properties = {}
    if platform_name == "CPU":
        if "Threads" in supported:
            properties["Threads"] = "1"
        if "DeterministicForces" in supported:
            properties["DeterministicForces"] = "true"
    return properties


def array_digest(values: np.ndarray) -> str:
    canonical = np.asarray(values, dtype="<f8", order="C")
    return hashlib.sha256(canonical.tobytes()).hexdigest()


def deterministic_velocities(system: openmm.System, temperature_k: float, seed: int) -> np.ndarray:
    masses = np.array(
        [
            system.getParticleMass(index).value_in_unit(unit.dalton)
            for index in range(system.getNumParticles())
        ]
    )
    if np.any(masses <= 0.0):
        raise ValueError("InputInvalid: every dynamic particle must have positive mass")
    rng = np.random.default_rng(seed)
    sigmas = np.sqrt(GAS_CONSTANT_KJ_MOL_K * temperature_k / masses)
    velocities = rng.normal(size=(len(masses), 3)) * sigmas[:, None]
    center_velocity = np.sum(velocities * masses[:, None], axis=0) / np.sum(masses)
    return velocities - center_velocity


def torsion_radians(points: np.ndarray, indices: tuple[int, int, int, int]) -> float:
    p0, p1, p2, p3 = (points[index] for index in indices)
    b0 = p0 - p1
    b1 = p2 - p1
    b2 = p3 - p2
    b1 = b1 / np.linalg.norm(b1)
    v = b0 - np.dot(b0, b1) * b1
    w = b2 - np.dot(b2, b1) * b1
    return float(math.atan2(np.dot(np.cross(b1, v), w), np.dot(v, w)))


def state_values(simulation: Simulation) -> tuple[float, float, float, np.ndarray, np.ndarray]:
    state = simulation.context.getState(
        getEnergy=True, getForces=True, getPositions=True, enforcePeriodicBox=True
    )
    potential = state.getPotentialEnergy().value_in_unit(unit.kilojoule_per_mole)
    kinetic = state.getKineticEnergy().value_in_unit(unit.kilojoule_per_mole)
    forces = state.getForces(asNumpy=True).value_in_unit(unit.kilojoule_per_mole / unit.nanometer)
    positions = state.getPositions(asNumpy=True).value_in_unit(unit.nanometer)
    if (
        not np.isfinite(potential)
        or not np.isfinite(kinetic)
        or not np.all(np.isfinite(forces))
        or not np.all(np.isfinite(positions))
    ):
        raise FloatingPointError("NonFiniteState: OpenMM returned non-finite state")
    max_force = float(np.max(np.linalg.norm(forces, axis=1)))
    return float(potential), float(kinetic), max_force, np.asarray(forces), np.asarray(positions)


def energy_term_values(simulation: Simulation) -> dict[str, float]:
    terms = {}
    for index, force in enumerate(simulation.system.getForces()):
        energy = (
            simulation.context.getState(getEnergy=True, groups=1 << index)
            .getPotentialEnergy()
            .value_in_unit(unit.kilojoule_per_mole)
        )
        if not np.isfinite(energy):
            raise FloatingPointError("NonFiniteState: force-group energy is non-finite")
        terms[f"{index:02d}_{force.__class__.__name__}"] = float(energy)
    return terms


def peptide_atom_indices(pdb: PDBFile) -> list[int]:
    indices = [
        atom.index for atom in pdb.topology.atoms() if atom.residue.name not in {"HOH", "WAT"}
    ]
    if len(indices) < 19:
        raise ValueError("InputInvalid: capped alanine peptide atoms are missing")
    return indices


def atom_index(residue: Any, name: str) -> int:
    matches = [atom.index for atom in residue.atoms() if atom.name == name]
    if len(matches) != 1:
        raise ValueError(
            f"InputInvalid: residue {residue.name} {residue.id} requires one atom named {name}"
        )
    return matches[0]


def peptide_torsion_indices(
    pdb: PDBFile,
) -> tuple[tuple[int, int, int, int], tuple[int, int, int, int]]:
    residues = [
        residue for residue in pdb.topology.residues() if residue.name not in {"HOH", "WAT"}
    ]
    alanine_positions = [index for index, residue in enumerate(residues) if residue.name == "ALA"]
    if len(alanine_positions) != 1:
        raise ValueError("InputInvalid: benchmark requires exactly one peptide alanine residue")
    position = alanine_positions[0]
    if position == 0 or position == len(residues) - 1:
        raise ValueError(
            "InputInvalid: alanine must have capped predecessor and successor residues"
        )
    previous, alanine, following = residues[position - 1 : position + 2]
    phi = (
        atom_index(previous, "C"),
        atom_index(alanine, "N"),
        atom_index(alanine, "CA"),
        atom_index(alanine, "C"),
    )
    psi = (
        atom_index(alanine, "N"),
        atom_index(alanine, "CA"),
        atom_index(alanine, "C"),
        atom_index(following, "N"),
    )
    return phi, psi


def frame_record(
    simulation: Simulation,
    step: int,
    peptide_indices: list[int],
    torsion_indices: tuple[tuple[int, int, int, int], tuple[int, int, int, int]],
    profile_id: str,
    system_sha256: str,
    parameter_sha256: str,
) -> dict[str, Any]:
    potential, kinetic, max_force, forces, positions = state_values(simulation)
    energy_terms = energy_term_values(simulation)
    energy_term_residual = potential - sum(energy_terms.values())
    if abs(energy_term_residual) > max(1e-8, abs(potential) * 1e-12):
        raise RuntimeError("ForceTermMismatch: grouped energies do not reconstruct potential")
    phi_indices, psi_indices = torsion_indices
    return {
        "schema": "sema.molecular-observation/v1",
        "state_version": 1,
        "equation_version": 1,
        "parameter_version": 1,
        "step": step,
        "physical_time_ps": float(
            simulation.context.getState().getTime().value_in_unit(unit.picosecond)
        ),
        "potential_energy_kj_mol": potential,
        "kinetic_energy_kj_mol": kinetic,
        "max_force_kj_mol_nm": max_force,
        "energy_terms_kj_mol": energy_terms,
        "energy_term_residual_kj_mol": energy_term_residual,
        "phi_rad": torsion_radians(positions, phi_indices),
        "psi_rad": torsion_radians(positions, psi_indices),
        "peptide_positions_nm": positions[peptide_indices].tolist(),
        "peptide_forces_kj_mol_nm": forces[peptide_indices].tolist(),
        "backend_profile_id": profile_id,
        "model_sha256": system_sha256,
        "parameter_sha256": parameter_sha256,
    }


def build_system(config: dict[str, Any]) -> tuple[PDBFile, openmm.System]:
    pdb = PDBFile(str(fixture_path(config)))
    if pdb.topology.getNumAtoms() > int(config["limits"]["max_particles"]):
        raise ValueError("ResourceLimit: particle count exceeds benchmark contract")
    forcefield = ForceField(*config["system"]["force_fields"])
    system = forcefield.createSystem(
        pdb.topology,
        nonbondedMethod=PME,
        nonbondedCutoff=float(config["system"]["nonbonded_cutoff_nm"]) * unit.nanometer,
        constraints=HBonds,
        rigidWater=bool(config["system"]["rigid_water"]),
        removeCMMotion=bool(config["system"]["remove_center_of_mass_motion"]),
    )
    forces = list(system.getForces())
    if len(forces) > 32:
        raise ValueError("ResourceLimit: OpenMM force-group count exceeds 32")
    for index, force in enumerate(forces):
        force.setForceGroup(index)
    return pdb, system


def build_simulation(
    config: dict[str, Any], platform_name: str
) -> tuple[Simulation, PDBFile, dict[str, str], str]:
    pdb, system = build_system(config)
    integrator = VerletIntegrator(float(config["deterministic"]["step_fs"]) * unit.femtosecond)
    platform = Platform.getPlatformByName(platform_name)
    properties = platform_properties(platform, platform_name)
    simulation = Simulation(pdb.topology, system, integrator, platform, properties)
    simulation.context.setPositions(pdb.positions)
    velocities = deterministic_velocities(
        system, float(config["stochastic"]["temperature_k"]), int(config["stochastic"]["seed"])
    )
    simulation.context.setVelocities(velocities * unit.nanometer / unit.picosecond)
    system_xml = openmm.XmlSerializer.serialize(system)
    return simulation, pdb, properties, hashlib.sha256(system_xml.encode("utf-8")).hexdigest()


def run_benchmark(
    config_path: str, output_dir: str, platform_name: str, run_nve: bool
) -> dict[str, Any]:
    config, config_payload = load_config(config_path)
    config_sha256 = hashlib.sha256(config_payload).hexdigest()
    if platform_name not in {"Reference", "CPU"}:
        raise ValueError(f"PlatformUnavailable: unqualified platform {platform_name}")
    steps = int(config["deterministic"]["steps"]) if run_nve else 0
    if steps > int(config["limits"]["max_steps"]):
        raise ValueError("ResourceLimit: requested steps exceed benchmark contract")
    interval = int(config["deterministic"]["report_interval_steps"])
    expected_frames = steps // interval + 1
    if expected_frames > int(config["limits"]["max_frames"]):
        raise ValueError("ResourceLimit: frame count exceeds benchmark contract")

    simulation, pdb, properties, system_sha256 = build_simulation(config, platform_name)
    profile_id = f"openmm-{OPENMM_ENGINE_BUILD}-{platform_name.lower()}"
    initial_potential, initial_kinetic, initial_max_force, initial_forces, _ = state_values(
        simulation
    )
    simulation.minimizeEnergy(
        tolerance=float(config["minimization"]["tolerance_kj_mol_nm"])
        * unit.kilojoule_per_mole
        / unit.nanometer,
        maxIterations=int(config["minimization"]["max_iterations"]),
    )
    minimized_potential, _, minimized_max_force, minimized_forces, _ = state_values(simulation)
    velocities = deterministic_velocities(
        simulation.system,
        float(config["stochastic"]["temperature_k"]),
        int(config["stochastic"]["seed"]),
    )
    simulation.context.setVelocities(velocities * unit.nanometer / unit.picosecond)

    peptide_indices = peptide_atom_indices(pdb)
    torsion_indices = peptide_torsion_indices(pdb)
    frames = [
        frame_record(
            simulation,
            0,
            peptide_indices,
            torsion_indices,
            profile_id,
            system_sha256,
            config_sha256,
        )
    ]
    for step in range(interval, steps + 1, interval):
        simulation.step(interval)
        frames.append(
            frame_record(
                simulation,
                step,
                peptide_indices,
                torsion_indices,
                profile_id,
                system_sha256,
                config_sha256,
            )
        )
    first_total = frames[0]["potential_energy_kj_mol"] + frames[0]["kinetic_energy_kj_mol"]
    last_total = frames[-1]["potential_energy_kj_mol"] + frames[-1]["kinetic_energy_kj_mol"]

    target = Path(output_dir).resolve()
    target.mkdir(parents=True, exist_ok=True)
    frames_path = target / f"{platform_name.lower()}-frames.jsonl"
    frames_payload = "".join(
        json.dumps(frame, sort_keys=True, separators=(",", ":")) + "\n" for frame in frames
    )
    frames_path.write_text(frames_payload, encoding="utf-8")
    initial_forces_path = target / f"{platform_name.lower()}-initial-forces.npy"
    minimized_forces_path = target / f"{platform_name.lower()}-minimized-forces.npy"
    np.save(initial_forces_path, np.asarray(initial_forces, dtype="<f8"), allow_pickle=False)
    np.save(minimized_forces_path, np.asarray(minimized_forces, dtype="<f8"), allow_pickle=False)
    result = {
        "schema": "sema.openmm-benchmark/v1",
        "benchmark_id": config["id"],
        "profile_id": profile_id,
        "engine_version": OPENMM_ENGINE_BUILD,
        "platform": platform_name,
        "platform_properties": properties,
        "config_sha256": config_sha256,
        "input_sha256": config["input"]["sha256"],
        "system_sha256": system_sha256,
        "atom_count": pdb.topology.getNumAtoms(),
        "bond_count": sum(1 for _ in pdb.topology.bonds()),
        "steps": steps,
        "frames": len(frames),
        "initial_potential_energy_kj_mol": initial_potential,
        "initial_kinetic_energy_kj_mol": initial_kinetic,
        "initial_max_force_kj_mol_nm": initial_max_force,
        "initial_force_sha256": array_digest(initial_forces),
        "minimized_potential_energy_kj_mol": minimized_potential,
        "minimized_max_force_kj_mol_nm": minimized_max_force,
        "minimized_force_sha256": array_digest(minimized_forces),
        "nve_initial_total_energy_kj_mol": first_total,
        "nve_final_total_energy_kj_mol": last_total,
        "nve_drift_kj_mol": last_total - first_total,
        "frames_sha256": hashlib.sha256(frames_payload.encode("utf-8")).hexdigest(),
        "state_arrays_sha256": hashlib.sha256(
            np.asarray(initial_forces, dtype="<f8").tobytes()
            + np.asarray(minimized_forces, dtype="<f8").tobytes()
        ).hexdigest(),
    }
    canonical = json.dumps(result, sort_keys=True, separators=(",", ":")).encode("utf-8")
    result["result_sha256"] = hashlib.sha256(canonical).hexdigest()
    result["frames_path"] = str(frames_path)
    result["initial_forces_path"] = str(initial_forces_path)
    result["minimized_forces_path"] = str(minimized_forces_path)
    result_path = target / f"{platform_name.lower()}-result.json"
    result_path.write_text(json.dumps(result, sort_keys=True, indent=2) + "\n", encoding="utf-8")
    output_paths = [frames_path, initial_forces_path, minimized_forces_path, result_path]
    output_bytes = sum(path.stat().st_size for path in output_paths)
    if output_bytes > int(config["limits"]["max_output_bytes"]):
        for path in output_paths:
            path.unlink(missing_ok=True)
        raise ValueError("ResourceLimit: benchmark output exceeds contract")
    return result


def bridge_result(result: dict[str, Any]) -> dict[str, Any]:
    properties = [f"{key}={value}" for key, value in sorted(result["platform_properties"].items())]
    return {
        "schema": result["schema"],
        "benchmark_id": result["benchmark_id"],
        "profile_id": result["profile_id"],
        "engine_version": result["engine_version"],
        "platform": result["platform"],
        "platform_properties": properties,
        "config_sha256": result["config_sha256"],
        "input_sha256": result["input_sha256"],
        "system_sha256": result["system_sha256"],
        "atom_count": result["atom_count"],
        "bond_count": result["bond_count"],
        "steps": result["steps"],
        "frames": result["frames"],
        "initial_potential_energy_kj_mol": result["initial_potential_energy_kj_mol"],
        "initial_max_force_kj_mol_nm": result["initial_max_force_kj_mol_nm"],
        "initial_force_sha256": result["initial_force_sha256"],
        "minimized_potential_energy_kj_mol": result["minimized_potential_energy_kj_mol"],
        "minimized_max_force_kj_mol_nm": result["minimized_max_force_kj_mol_nm"],
        "minimized_force_sha256": result["minimized_force_sha256"],
        "nve_initial_total_energy_kj_mol": result["nve_initial_total_energy_kj_mol"],
        "nve_final_total_energy_kj_mol": result["nve_final_total_energy_kj_mol"],
        "nve_drift_kj_mol": result["nve_drift_kj_mol"],
        "frames_sha256": result["frames_sha256"],
        "state_arrays_sha256": result["state_arrays_sha256"],
        "frames_path": result["frames_path"],
        "initial_forces_path": result["initial_forces_path"],
        "minimized_forces_path": result["minimized_forces_path"],
        "result_sha256": result["result_sha256"],
    }


@lru_cache(maxsize=1)
def run_openmm_cpu() -> dict[str, Any]:
    result = run_benchmark(
        str(PROJECT_ROOT / "benchmark.toml"),
        str(PROJECT_ROOT / "runs" / "cpu"),
        "CPU",
        True,
    )
    return bridge_result(result)
