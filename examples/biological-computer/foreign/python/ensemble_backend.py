from __future__ import annotations

import hashlib
import importlib.util
import json
import math
import tomllib
from concurrent.futures import ThreadPoolExecutor
from functools import partial
from pathlib import Path
from typing import Any

import numpy as np
import openmm
from openmm import LangevinMiddleIntegrator, Platform, unit
from openmm.app import Simulation


def local_module(name: str) -> Any:
    path = Path(__file__).resolve().parent / f"{name}.py"
    spec = importlib.util.spec_from_file_location(f"sema_biological_{name}", path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"BridgeSourceUnavailable: cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


coarse_backend = local_module("coarse_backend")
scientific_backend = local_module("scientific_backend")
assign_basin = coarse_backend.assign_basin
effective_sample_size = coarse_backend.effective_sample_size
build_system = scientific_backend.build_system
build_simulation = scientific_backend.build_simulation
deterministic_velocities = scientific_backend.deterministic_velocities
load_config = scientific_backend.load_config
peptide_torsion_indices = scientific_backend.peptide_torsion_indices
platform_properties = scientific_backend.platform_properties
torsion_radians = scientific_backend.torsion_radians


PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"
GAS_CONSTANT_KJ_MOL_K = 0.00831446261815324


def confined_project_file(raw_path: str) -> Path:
    path = Path(raw_path).resolve()
    if not path.is_relative_to(PROJECT_ROOT) or not path.is_file():
        raise ValueError(f"EnsembleInputInvalid: {path} is outside {PROJECT_ROOT}")
    return path


def confined_output(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(RUN_ROOT.resolve()):
        raise ValueError(f"EnsembleOutputInvalid: {path} is outside {RUN_ROOT}")
    path.parent.mkdir(parents=True, exist_ok=True)
    return path


def load_ensemble_config(config_path: str) -> tuple[dict[str, Any], bytes]:
    path = confined_project_file(config_path)
    payload = path.read_bytes()
    config = tomllib.loads(payload.decode("utf-8"))
    if config["schema"] != "sema.ensemble/v1":
        raise ValueError("EnsembleInputInvalid: unsupported ensemble schema")
    seeds = config["replica_seeds"]
    if len(seeds) < 2 or len(seeds) > int(config["max_replicas"]):
        raise ValueError("EnsembleInputInvalid: replica count is outside bounds")
    if len(set(seeds)) != len(seeds) or any(seed <= 0 for seed in seeds):
        raise ValueError("EnsembleInputInvalid: replica seeds must be unique and positive")
    equilibration_steps = int(config["equilibration_steps"])
    production_steps = int(config["production_steps"])
    interval = int(config["report_interval_steps"])
    if config["platform"] != "CPU":
        raise ValueError("PlatformUnavailable: ensemble requires the qualified CPU profile")
    if equilibration_steps < 0 or production_steps <= 0 or interval <= 0:
        raise ValueError("EnsembleInputInvalid: step counts must be positive")
    if production_steps % interval != 0:
        raise ValueError("EnsembleInputInvalid: report interval must divide production steps")
    if equilibration_steps + production_steps > int(config["max_steps"]):
        raise ValueError("ResourceLimit: replica steps exceed contract")
    if not 0.0 < float(config["step_fs"]) <= 4.0:
        raise ValueError("EnsembleInputInvalid: integration step is outside (0, 4] fs")
    if float(config["temperature_k"]) <= 0.0 or float(config["friction_per_ps"]) <= 0.0:
        raise ValueError("EnsembleInputInvalid: thermostat parameters must be positive")
    parallel_replicas = int(config["max_parallel_replicas"])
    if parallel_replicas <= 0 or parallel_replicas > int(config["max_replicas"]):
        raise ValueError("EnsembleInputInvalid: parallel replica bound is invalid")
    return config, payload


def run_replica(
    benchmark: dict[str, Any],
    ensemble: dict[str, Any],
    basins: list[dict[str, Any]],
    max_distance_rad: float,
    initial_positions_nm: np.ndarray,
    seed: int,
) -> tuple[dict[str, Any], str]:
    pdb, system = build_system(benchmark)
    integrator = LangevinMiddleIntegrator(
        float(ensemble["temperature_k"]) * unit.kelvin,
        float(ensemble["friction_per_ps"]) / unit.picosecond,
        float(ensemble["step_fs"]) * unit.femtosecond,
    )
    integrator.setRandomNumberSeed(seed)
    platform_name = ensemble["platform"]
    platform = Platform.getPlatformByName(platform_name)
    properties = platform_properties(platform, platform_name)
    simulation = Simulation(pdb.topology, system, integrator, platform, properties)
    simulation.context.setPositions(initial_positions_nm * unit.nanometer)
    velocities = deterministic_velocities(system, float(ensemble["temperature_k"]), seed)
    simulation.context.setVelocities(velocities * unit.nanometer / unit.picosecond)
    simulation.step(int(ensemble["equilibration_steps"]))
    equilibrated = simulation.context.getState(getPositions=True, enforcePeriodicBox=True)
    equilibrated_positions = equilibrated.getPositions(asNumpy=True).value_in_unit(unit.nanometer)
    initial_state_sha256 = hashlib.sha256(
        np.asarray(equilibrated_positions, dtype="<f8").tobytes()
    ).hexdigest()

    torsion_indices = peptide_torsion_indices(pdb)
    interval = int(ensemble["report_interval_steps"])
    production_steps = int(ensemble["production_steps"])
    assignments = []
    phi_values = []
    psi_values = []
    potential_energies = []
    steps = []
    for step in range(0, production_steps + 1, interval):
        if step > 0:
            simulation.step(interval)
        state = simulation.context.getState(
            getEnergy=True, getPositions=True, enforcePeriodicBox=True
        )
        positions = np.asarray(state.getPositions(asNumpy=True).value_in_unit(unit.nanometer))
        potential = float(state.getPotentialEnergy().value_in_unit(unit.kilojoule_per_mole))
        phi = torsion_radians(positions, torsion_indices[0])
        psi = torsion_radians(positions, torsion_indices[1])
        if not math.isfinite(potential) or not math.isfinite(phi) or not math.isfinite(psi):
            raise FloatingPointError("NonFiniteState: ensemble replica produced non-finite output")
        assignments.append(assign_basin(phi, psi, basins, max_distance_rad))
        phi_values.append(phi)
        psi_values.append(psi)
        potential_energies.append(potential)
        steps.append(step)

    basin_count = len(basins)
    counts = [assignments.count(index) for index in range(basin_count)]
    transition_counts = [0] * (basin_count * basin_count)
    for left, right in zip(assignments[:-1], assignments[1:], strict=True):
        transition_counts[left * basin_count + right] += 1
    transitions = sum(
        count
        for index, count in enumerate(transition_counts)
        if index // basin_count != index % basin_count
    )
    observed = [index for index, count in enumerate(counts) if count > 0]
    system_xml = openmm.XmlSerializer.serialize(system).encode("utf-8")
    return (
        {
            "seed": seed,
            "initial_state_sha256": initial_state_sha256,
            "steps": steps,
            "assignments": assignments,
            "phi_rad": phi_values,
            "psi_rad": psi_values,
            "potential_energy_kj_mol": potential_energies,
            "counts": counts,
            "transition_counts": transition_counts,
            "transitions": transitions,
            "effective_samples": effective_sample_size(assignments, observed),
        },
        hashlib.sha256(system_xml).hexdigest(),
    )


def rhat_diagnostic(replica_assignments: list[list[int]], basin_count: int) -> tuple[bool, float]:
    chains = np.asarray(replica_assignments, dtype=np.int64)
    replicas, samples = chains.shape
    estimates = []
    for basin in range(basin_count):
        indicators = np.equal(chains, basin).astype(np.float64)
        if np.all(indicators == indicators[0, 0]):
            continue
        chain_means = np.mean(indicators, axis=1)
        within = float(np.mean(np.var(indicators, axis=1, ddof=1)))
        between = float(samples * np.var(chain_means, ddof=1))
        if within <= 0.0:
            return False, 0.0
        variance = ((samples - 1) * within + between) / samples
        estimates.append(math.sqrt(variance / within))
    return (bool(estimates), max(estimates) if estimates else 0.0)


def run_ensemble(
    config_path: str,
    coarse_config_path: str,
    output_path: str,
) -> dict[str, Any]:
    ensemble, ensemble_payload = load_ensemble_config(config_path)
    benchmark_path = PROJECT_ROOT / ensemble["benchmark_config"]
    benchmark, benchmark_payload = load_config(str(benchmark_path))
    coarse_path = confined_project_file(coarse_config_path)
    coarse_payload = coarse_path.read_bytes()
    coarse = tomllib.loads(coarse_payload.decode("utf-8"))
    if coarse["schema"] != "sema.coarse-state/v1":
        raise ValueError("EnsembleInputInvalid: unsupported coarse-state schema")
    basins = coarse["basins"]
    max_distance_rad = float(coarse["validation"]["max_periodic_distance_rad"])
    expected_samples = (
        int(ensemble["production_steps"]) // int(ensemble["report_interval_steps"]) + 1
    )
    if expected_samples * len(ensemble["replica_seeds"]) > int(ensemble["max_samples"]):
        raise ValueError("ResourceLimit: ensemble sample count exceeds contract")
    preparation, _, _, prepared_model_sha256 = build_simulation(benchmark, ensemble["platform"])
    preparation.minimizeEnergy(
        tolerance=float(benchmark["minimization"]["tolerance_kj_mol_nm"])
        * unit.kilojoule_per_mole
        / unit.nanometer,
        maxIterations=int(benchmark["minimization"]["max_iterations"]),
    )
    prepared_state = preparation.context.getState(getPositions=True, enforcePeriodicBox=True)
    initial_positions_nm = np.asarray(
        prepared_state.getPositions(asNumpy=True).value_in_unit(unit.nanometer)
    ).copy()
    del preparation, prepared_state

    worker = partial(
        run_replica,
        benchmark,
        ensemble,
        basins,
        max_distance_rad,
        initial_positions_nm,
    )
    seeds = [int(seed) for seed in ensemble["replica_seeds"]]
    with ThreadPoolExecutor(max_workers=int(ensemble["max_parallel_replicas"])) as executor:
        replica_outputs = list(executor.map(worker, seeds))
    replicas = [output[0] for output in replica_outputs]
    system_digests = [output[1] for output in replica_outputs]
    if len(set(system_digests)) != 1:
        raise RuntimeError("EnsembleInvariant: replica model identities differ")
    if system_digests[0] != prepared_model_sha256:
        raise RuntimeError("EnsembleInvariant: prepared model identity differs")

    basin_count = len(basins)
    replica_counts = np.asarray([replica["counts"] for replica in replicas], dtype=np.float64)
    occupancy = replica_counts / expected_samples
    occupancy_mean = np.mean(occupancy, axis=0)
    occupancy_sem = np.std(occupancy, axis=0, ddof=1) / math.sqrt(len(replicas))
    pseudocount = float(coarse["pseudocount"])
    probabilities = (replica_counts + pseudocount) / (expected_samples + pseudocount * basin_count)
    free_energies = (
        -GAS_CONSTANT_KJ_MOL_K * float(ensemble["temperature_k"]) * np.log(probabilities)
    )
    free_energies -= np.min(free_energies, axis=1, keepdims=True)
    free_energy_mean = np.mean(free_energies, axis=0)
    free_energy_sem = np.std(free_energies, axis=0, ddof=1) / math.sqrt(len(replicas))
    transition_counts = np.sum(
        np.asarray([replica["transition_counts"] for replica in replicas]), axis=0
    ).astype(int)
    transitions = sum(replica["transitions"] for replica in replicas)
    effective_samples = sum(replica["effective_samples"] for replica in replicas)
    observed_basins = int(np.count_nonzero(np.sum(replica_counts, axis=0)))
    initial_states = len({replica["initial_state_sha256"] for replica in replicas})
    rhat_defined, rhat_max = rhat_diagnostic(
        [replica["assignments"] for replica in replicas], basin_count
    )
    validation = ensemble["validation"]
    converged = (
        initial_states >= int(validation["min_distinct_initial_states"])
        and observed_basins >= int(validation["min_observed_basins"])
        and transitions >= int(validation["min_transitions"])
        and effective_samples >= float(validation["min_effective_samples"])
        and rhat_defined
        and rhat_max <= float(validation["max_rhat"])
    )
    result = {
        "schema": "sema.ensemble-result/v1",
        "ensemble_id": ensemble["id"],
        "config_sha256": hashlib.sha256(ensemble_payload).hexdigest(),
        "coarse_config_sha256": hashlib.sha256(coarse_payload).hexdigest(),
        "benchmark_config_sha256": hashlib.sha256(benchmark_payload).hexdigest(),
        "source_model_sha256": system_digests[0],
        "platform": ensemble["platform"],
        "replay_class": "statistical",
        "evidence_class": "independently_simulated",
        "replicas": len(replicas),
        "samples_per_replica": expected_samples,
        "seeds": [replica["seed"] for replica in replicas],
        "initial_state_sha256": [replica["initial_state_sha256"] for replica in replicas],
        "distinct_initial_states": initial_states,
        "basin_ids": [basin["id"] for basin in basins],
        "occupancy_mean": occupancy_mean.tolist(),
        "occupancy_sem": occupancy_sem.tolist(),
        "transition_counts": transition_counts.tolist(),
        "transitions": transitions,
        "observed_basins": observed_basins,
        "free_energy_mean_kj_mol": free_energy_mean.tolist(),
        "free_energy_sem_kj_mol": free_energy_sem.tolist(),
        "effective_samples": effective_samples,
        "rhat_defined": rhat_defined,
        "rhat_max": rhat_max,
        "converged": converged,
        "replica_records": replicas,
    }
    canonical = json.dumps(result, sort_keys=True, separators=(",", ":")).encode("utf-8")
    result_sha256 = hashlib.sha256(canonical).hexdigest()
    result["result_sha256"] = result_sha256
    output_file = confined_output(output_path)
    payload = (json.dumps(result, sort_keys=True, indent=2) + "\n").encode("utf-8")
    if len(payload) > int(ensemble["max_output_bytes"]):
        raise ValueError("ResourceLimit: ensemble result exceeds output contract")
    output_file.write_bytes(payload)
    return {
        "schema": result["schema"],
        "ensemble_id": result["ensemble_id"],
        "config_sha256": result["config_sha256"],
        "coarse_config_sha256": result["coarse_config_sha256"],
        "benchmark_config_sha256": result["benchmark_config_sha256"],
        "source_model_sha256": result["source_model_sha256"],
        "result_sha256": result_sha256,
        "result_path": str(output_file),
        "platform": result["platform"],
        "replay_class": result["replay_class"],
        "evidence_class": result["evidence_class"],
        "replicas": result["replicas"],
        "samples_per_replica": expected_samples,
        "seeds": result["seeds"],
        "initial_state_sha256": result["initial_state_sha256"],
        "distinct_initial_states": initial_states,
        "basin_ids": result["basin_ids"],
        "occupancy_mean": result["occupancy_mean"],
        "occupancy_sem": result["occupancy_sem"],
        "transition_counts": result["transition_counts"],
        "transitions": transitions,
        "observed_basins": observed_basins,
        "free_energy_mean_kj_mol": result["free_energy_mean_kj_mol"],
        "free_energy_sem_kj_mol": result["free_energy_sem_kj_mol"],
        "effective_samples": effective_samples,
        "rhat_defined": rhat_defined,
        "rhat_max": rhat_max,
        "converged": converged,
    }
