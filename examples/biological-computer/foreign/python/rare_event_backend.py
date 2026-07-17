from __future__ import annotations

import hashlib
import json
import math
import tomllib
from concurrent.futures import ThreadPoolExecutor
from functools import partial
from pathlib import Path
from typing import Any

import numpy as np
import openmm
from openmm import CustomExternalForce, LangevinMiddleIntegrator, Platform, System, unit
from openmm.app import Simulation, Topology, element
from openmm.app.metadynamics import BiasVariable, Metadynamics

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"
GAS_CONSTANT_KJ_MOL_K = 0.00831446261815324


def confined_file(raw_path: str) -> Path:
    path = Path(raw_path).resolve()
    if not path.is_relative_to(PROJECT_ROOT) or not path.is_file():
        raise ValueError(f"RareEventInputInvalid: {path} is outside {PROJECT_ROOT}")
    return path


def confined_output(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(RUN_ROOT.resolve()):
        raise ValueError(f"RareEventOutputInvalid: {path} is outside {RUN_ROOT}")
    path.parent.mkdir(parents=True, exist_ok=True)
    return path


def load_config(config_path: str) -> tuple[dict[str, Any], bytes]:
    payload = confined_file(config_path).read_bytes()
    config = tomllib.loads(payload.decode("utf-8"))
    if config["schema"] != "sema.rare-event/v1":
        raise ValueError("RareEventInputInvalid: unsupported schema")
    seeds = config["replica_seeds"]
    if len(seeds) < 2 or len(seeds) > int(config["max_replicas"]):
        raise ValueError("RareEventInputInvalid: replica count is outside bounds")
    if len(set(seeds)) != len(seeds) or any(seed <= 0 for seed in seeds):
        raise ValueError("RareEventInputInvalid: seeds must be unique and positive")
    steps = int(config["production_steps"])
    interval = int(config["report_interval_steps"])
    frequency = int(config["gaussian_frequency_steps"])
    if steps <= 0 or steps > int(config["max_steps"]):
        raise ValueError("ResourceLimit: rare-event step count exceeds contract")
    if interval <= 0 or steps % interval != 0 or interval % frequency != 0:
        raise ValueError("RareEventInputInvalid: reporting and Gaussian intervals are misaligned")
    samples = steps // interval
    if samples * len(seeds) > int(config["max_samples"]):
        raise ValueError("ResourceLimit: rare-event sample count exceeds contract")
    if config["platform"] != "CPU":
        raise ValueError("PlatformUnavailable: rare-event profile requires CPU")
    if not 0.0 < float(config["step_fs"]) <= 4.0:
        raise ValueError("RareEventInputInvalid: integration step is outside (0, 4] fs")
    if float(config["bias_factor"]) <= 1.0 or float(config["cv_bias_width_nm"]) <= 0.0:
        raise ValueError("RareEventInputInvalid: metadynamics parameters are invalid")
    if config["reference"]["kind"] != "analytic_symmetry":
        raise ValueError("RareEventInputInvalid: unsupported reference class")
    return config, payload


def build_system(config: dict[str, Any]) -> tuple[Topology, System, BiasVariable]:
    system = System()
    system.addParticle(float(config["particle_mass_da"]) * unit.dalton)
    potential = CustomExternalForce("barrier*((x/well)^2-1)^2 + transverse*(y*y+z*z)")
    potential.addGlobalParameter("barrier", float(config["barrier_kj_mol"]))
    potential.addGlobalParameter("well", float(config["well_position_nm"]))
    potential.addGlobalParameter("transverse", float(config["transverse_confinement_kj_mol_nm2"]))
    potential.addParticle(0, [])
    system.addForce(potential)
    coordinate = CustomExternalForce("x")
    coordinate.addParticle(0, [])
    variable = BiasVariable(
        coordinate,
        float(config["cv_min_nm"]),
        float(config["cv_max_nm"]),
        float(config["cv_bias_width_nm"]),
        False,
        int(config["cv_grid_width"]),
    )
    topology = Topology()
    chain = topology.addChain()
    residue = topology.addResidue("DW", chain)
    topology.addAtom("X", element.argon, residue)
    return topology, system, variable


def run_replica(config: dict[str, Any], seed: int, replica_index: int) -> dict[str, Any]:
    topology, system, variable = build_system(config)
    metadynamics = Metadynamics(
        system,
        [variable],
        float(config["temperature_k"]) * unit.kelvin,
        float(config["bias_factor"]),
        float(config["initial_gaussian_height_kj_mol"]) * unit.kilojoule_per_mole,
        int(config["gaussian_frequency_steps"]),
    )
    system_sha256 = hashlib.sha256(
        openmm.XmlSerializer.serialize(system).encode("utf-8")
    ).hexdigest()
    integrator = LangevinMiddleIntegrator(
        float(config["temperature_k"]) * unit.kelvin,
        float(config["friction_per_ps"]) / unit.picosecond,
        float(config["step_fs"]) * unit.femtosecond,
    )
    integrator.setRandomNumberSeed(seed)
    platform = Platform.getPlatformByName(config["platform"])
    properties = {"Threads": "1"} if "Threads" in platform.getPropertyNames() else {}
    simulation = Simulation(topology, system, integrator, platform, properties)
    initial_x = (
        -float(config["well_position_nm"])
        if replica_index % 2 == 0
        else float(config["well_position_nm"])
    )
    simulation.context.setPositions([[initial_x, 0.0, 0.0]] * unit.nanometer)
    simulation.context.setVelocitiesToTemperature(
        float(config["temperature_k"]) * unit.kelvin, seed
    )
    interval = int(config["report_interval_steps"])
    samples = int(config["production_steps"]) // interval
    coordinates = []
    transitions = 0
    previous_side = initial_x >= 0.0
    for _ in range(samples):
        metadynamics.step(simulation, interval)
        coordinate = float(metadynamics.getCollectiveVariables(simulation)[0])
        if not math.isfinite(coordinate):
            raise FloatingPointError("NonFiniteState: metadynamics coordinate is non-finite")
        side = coordinate >= 0.0
        transitions += side != previous_side
        previous_side = side
        coordinates.append(coordinate)
    free_energy = np.asarray(
        metadynamics.getFreeEnergy().value_in_unit(unit.kilojoule_per_mole),
        dtype=np.float64,
    )
    free_energy -= np.min(free_energy)
    beta = 1.0 / (GAS_CONSTANT_KJ_MOL_K * float(config["temperature_k"]))
    weights = np.exp(-beta * free_energy)
    grid = np.linspace(
        float(config["cv_min_nm"]),
        float(config["cv_max_nm"]),
        int(config["cv_grid_width"]),
    )
    left_population = float(np.sum(weights[grid < 0.0]) / np.sum(weights))
    right_population = 1.0 - left_population
    free_energy_difference = -math.log(right_population / left_population) / beta
    return {
        "seed": seed,
        "initial_side": "left" if initial_x < 0.0 else "right",
        "samples": samples,
        "transitions": transitions,
        "left_population": left_population,
        "right_population": right_population,
        "free_energy_difference_kj_mol": free_energy_difference,
        "coordinate_min_nm": min(coordinates),
        "coordinate_max_nm": max(coordinates),
        "free_energy_kj_mol": free_energy.tolist(),
        "system_sha256": system_sha256,
    }


def run_metadynamics(config_path: str, output_path: str) -> dict[str, Any]:
    config, config_payload = load_config(config_path)
    worker = partial(run_replica, config)
    seeds = [int(seed) for seed in config["replica_seeds"]]
    with ThreadPoolExecutor(max_workers=len(seeds)) as executor:
        replicas = list(executor.map(worker, seeds, range(len(seeds))))
    system_digests = {replica["system_sha256"] for replica in replicas}
    if len(system_digests) != 1:
        raise RuntimeError("RareEventInvariant: replica model identities differ")
    free_energy = np.asarray(
        [replica["free_energy_kj_mol"] for replica in replicas], dtype=np.float64
    )
    free_energy_mean = np.mean(free_energy, axis=0)
    free_energy_sem = np.std(free_energy, axis=0, ddof=1) / math.sqrt(len(replicas))
    populations = np.asarray([replica["left_population"] for replica in replicas])
    free_energy_differences = np.asarray(
        [replica["free_energy_difference_kj_mol"] for replica in replicas]
    )
    population_mean = float(np.mean(populations))
    population_sem = float(np.std(populations, ddof=1) / math.sqrt(len(replicas)))
    free_energy_difference_mean = float(np.mean(free_energy_differences))
    free_energy_difference_sem = float(
        np.std(free_energy_differences, ddof=1) / math.sqrt(len(replicas))
    )
    validation = config["validation"]
    reference = config["reference"]
    converged = (
        abs(population_mean - float(reference["left_population"]))
        <= float(validation["max_population_absolute_error"])
        and abs(free_energy_difference_mean)
        <= float(validation["max_free_energy_difference_abs_kj_mol"])
        and min(replica["transitions"] for replica in replicas)
        >= int(validation["min_transitions_per_replica"])
        and population_sem <= float(validation["max_replica_population_sem"])
    )
    result = {
        "schema": "sema.rare-event-result/v1",
        "benchmark_id": config["id"],
        "method": "OpenMM well-tempered metadynamics",
        "method_reference_doi": "10.1103/PhysRevLett.100.020603",
        "engine": "OpenMM",
        "engine_version": openmm.version.full_version,
        "platform": config["platform"],
        "config_sha256": hashlib.sha256(config_payload).hexdigest(),
        "system_sha256": next(iter(system_digests)),
        "replay_class": "statistical",
        "reference_replay_class": reference["replay_class"],
        "replicas": len(replicas),
        "replica_records": replicas,
        "grid_min_nm": float(config["cv_min_nm"]),
        "grid_max_nm": float(config["cv_max_nm"]),
        "grid_width": int(config["cv_grid_width"]),
        "free_energy_mean_kj_mol": free_energy_mean.tolist(),
        "free_energy_sem_kj_mol": free_energy_sem.tolist(),
        "left_population_mean": population_mean,
        "left_population_sem": population_sem,
        "free_energy_difference_mean_kj_mol": free_energy_difference_mean,
        "free_energy_difference_sem_kj_mol": free_energy_difference_sem,
        "min_transitions": min(replica["transitions"] for replica in replicas),
        "reference_left_population": float(reference["left_population"]),
        "reference_free_energy_difference_kj_mol": float(
            reference["free_energy_difference_kj_mol"]
        ),
        "converged": converged,
        "evidence_class": "validated_technical" if converged else "exploratory",
    }
    encoded = json.dumps(result, sort_keys=True, separators=(",", ":")).encode("utf-8")
    result["result_sha256"] = hashlib.sha256(encoded).hexdigest()
    target = confined_output(output_path)
    payload = json.dumps(result, sort_keys=True, indent=2).encode("utf-8") + b"\n"
    if len(payload) > int(config["max_output_bytes"]):
        raise ValueError("ResourceLimit: rare-event result exceeds output contract")
    temporary = target.with_suffix(target.suffix + ".tmp")
    temporary.write_bytes(payload)
    temporary.replace(target)
    result["result_path"] = str(target)
    del result["replica_records"]
    return result
