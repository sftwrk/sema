from __future__ import annotations

import hashlib
import json
import math
import os
import random
import tempfile
import time
import tomllib
from pathlib import Path
from typing import Any

import numpy as np
from openmm import (
    CustomCentroidBondForce,
    LangevinMiddleIntegrator,
    LocalEnergyMinimizer,
    Platform,
    XmlSerializer,
    unit,
)
from openmm.app import ForceField, HBonds, Modeller, PDBFile, PME, Simulation

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"
CACHE_ROOT = PROJECT_ROOT / ".sema/cache/references"
PROTEIN_RESIDUES = {
    "ALA", "ARG", "ASN", "ASP", "CYS", "GLN", "GLU", "GLY", "HIS", "ILE",
    "LEU", "LYS", "MET", "PHE", "PRO", "SER", "THR", "TRP", "TYR", "VAL",
}


class InsulinPmfError(RuntimeError):
    """Base class for typed insulin-PMF failures."""


class InsulinPmfSourceMissing(InsulinPmfError):
    """The pinned source is not locally available."""


class InsulinPmfConfigInvalid(InsulinPmfError):
    """The immutable profile violates its resource or scientific contract."""


class InsulinPmfBackendMissing(InsulinPmfError):
    """The pinned OpenMM backend or platform is unavailable."""


class InsulinPmfNonConverged(InsulinPmfError):
    """Sampling completed but one or more preregistered gates failed."""


def _sha256(payload: bytes) -> str:
    return hashlib.sha256(payload).hexdigest()


def _canonical(value: Any) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()


def _confined(raw_path: str, root: Path, *, required: bool = True) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(root.resolve()) or (required and not path.is_file()):
        raise InsulinPmfConfigInvalid(f"path is outside {root}: {path}")
    return path


def _read_limited(path: Path, maximum: int) -> bytes:
    payload = path.read_bytes()
    if len(payload) > maximum:
        raise InsulinPmfConfigInvalid(f"resource exceeds {maximum} bytes: {path}")
    return payload


def load_config(config_path: str) -> tuple[dict[str, Any], bytes]:
    path = _confined(config_path, PROJECT_ROOT)
    payload = _read_limited(path, 1_048_576)
    config = tomllib.loads(payload.decode())
    if config.get("schema") != "sema.insulin-association-pmf-profile/v1":
        raise InsulinPmfConfigInvalid("unsupported profile schema")
    backend = config["backend"]
    model = config["model"]
    umbrella = config["umbrella"]
    limits = config["limits"]
    centers = [float(value) for value in umbrella["centers_nm"]]
    force_constants = [float(value) for value in umbrella["force_constants_kj_mol_nm2"]]
    replicas = int(umbrella["replicas"])
    seeds = [int(value) for value in umbrella["seeds"]]
    total_steps = len(centers) * replicas * (
        int(umbrella["equilibration_steps"]) + int(umbrella["production_steps"])
    )
    valid = (
        backend["engine"] == "OpenMM"
        and backend["version"] == "8.5.0"
        and backend["platform"] == "CPU"
        and int(backend["threads"]) == 1
        and bool(backend["deterministic_forces"])
        and model["force_field"] == "amber19-all.xml"
        and model["water_model"] == "amber19/tip3pfb.xml"
        and len(centers) == len(force_constants)
        and 2 <= len(centers) <= int(limits["maximum_windows"])
        and centers == sorted(centers)
        and len(set(centers)) == len(centers)
        and all(value > 0.0 for value in force_constants)
        and 2 <= replicas <= int(limits["maximum_replicas"])
        and len(seeds) == len(centers) * replicas
        and len(set(seeds)) == len(seeds)
        and int(umbrella["production_steps"]) > 0
        and int(umbrella["sample_stride_steps"]) > 0
        and int(umbrella["production_steps"]) % int(umbrella["sample_stride_steps"]) == 0
        and total_steps <= int(limits["maximum_total_steps"])
    )
    if not valid:
        raise InsulinPmfConfigInvalid("profile is not a qualified immutable bounded manifest")
    return config, payload


def _verify_source(config: dict[str, Any]) -> tuple[Path, bytes]:
    source = config["source"]
    path = _confined(source["path"], CACHE_ROOT, required=False)
    if not path.is_file():
        raise InsulinPmfSourceMissing("pinned 6S34 assembly is missing; run insulin_structure_fetch.py")
    payload = _read_limited(path, int(source["max_bytes"]))
    if len(payload) != int(source["bytes"]) or _sha256(payload) != source["sha256"]:
        raise InsulinPmfError("InsulinPmfSourceMismatch: pinned 6S34 bytes differ from manifest")
    return path, payload


def _backend() -> tuple[Platform, dict[str, str]]:
    if Platform.getOpenMMVersion() != "8.5":
        raise InsulinPmfBackendMissing(
            f"requires OpenMM 8.5.0, found {Platform.getOpenMMVersion()}"
        )
    try:
        platform = Platform.getPlatformByName("CPU")
    except Exception as exc:
        raise InsulinPmfBackendMissing("OpenMM CPU platform is unavailable") from exc
    return platform, {"Threads": "1", "DeterministicForces": "true"}


def _protein_frame(pdb: PDBFile, frame: int, force_field: ForceField, ph: float) -> Modeller:
    model = Modeller(pdb.topology, pdb.getPositions(frame=frame))
    model.delete([residue for residue in model.topology.residues() if residue.name not in PROTEIN_RESIDUES])
    model.delete([atom for atom in model.topology.atoms() if atom.element.symbol == "H"])
    model.addHydrogens(
        force_field,
        pH=ph,
        platform=Platform.getPlatformByName("Reference"),
    )
    return model


def _build_system(
    config: dict[str, Any], source_path: Path
) -> tuple[Modeller, Any, int, int, str, float]:
    model_config = config["model"]
    random.seed(int(model_config["solvation_seed"]))
    pdb = PDBFile(str(source_path))
    if pdb.getNumFrames() != 2:
        raise InsulinPmfError("InsulinPmfModelInvalid: 6S34 assembly is not a two-frame dimer")
    force_field = ForceField(model_config["force_field"], model_config["water_model"])
    left = _protein_frame(pdb, 0, force_field, float(model_config["ph"]))
    right = _protein_frame(pdb, 1, force_field, float(model_config["ph"]))
    split_index = left.topology.getNumAtoms()
    left.add(right.topology, right.positions)
    left.topology.setPeriodicBoxVectors(None)
    protein_atoms = left.topology.getNumAtoms()
    left.addSolvent(
        force_field,
        model=model_config["solvent_model"],
        padding=float(model_config["padding_nm"]) * unit.nanometer,
        ionicStrength=float(model_config["ionic_strength_molar"]) * unit.molar,
    )
    atoms = left.topology.getNumAtoms()
    if atoms > int(config["limits"]["maximum_atoms"]):
        raise InsulinPmfConfigInvalid(f"solvated system has {atoms} atoms, above contract")
    system = force_field.createSystem(
        left.topology,
        nonbondedMethod=PME,
        nonbondedCutoff=float(model_config["nonbonded_cutoff_nm"]) * unit.nanometer,
        constraints=HBonds,
        rigidWater=True,
        removeCMMotion=True,
    )
    restraint = CustomCentroidBondForce(2, "0.5*k*(distance(g1,g2)-r0)^2")
    restraint.addGlobalParameter("k", float(config["umbrella"]["force_constants_kj_mol_nm2"][0]))
    restraint.addGlobalParameter("r0", float(config["umbrella"]["centers_nm"][0]))
    left_group = list(range(split_index))
    right_group = list(range(split_index, protein_atoms))
    restraint.addGroup(left_group, [1.0] * len(left_group))
    restraint.addGroup(right_group, [1.0] * len(right_group))
    restraint.addBond([0, 1], [])
    restraint.setUsesPeriodicBoundaryConditions(True)
    system.addForce(restraint)
    initial_positions = np.asarray(left.positions.value_in_unit(unit.nanometer))
    left_center = initial_positions[:split_index].mean(axis=0)
    right_center = initial_positions[split_index:protein_atoms].mean(axis=0)
    initial_distance = float(np.linalg.norm(right_center - left_center))
    system_sha256 = _sha256(XmlSerializer.serialize(system).encode())
    return left, system, protein_atoms, split_index, system_sha256, initial_distance


def _sample_paths(sample_root: Path, window_index: int, replica_index: int) -> tuple[Path, Path]:
    stem = f"window-{window_index:02d}-replica-{replica_index:02d}"
    return sample_root / f"{stem}.json", sample_root / f"{stem}.chk"


def _atomic_json(path: Path, value: dict[str, Any]) -> None:
    payload = json.dumps(value, sort_keys=True, indent=2, allow_nan=False) + "\n"
    with tempfile.NamedTemporaryFile("w", dir=path.parent, prefix=f".{path.name}-", delete=False) as stream:
        temporary = Path(stream.name)
        stream.write(payload)
    os.replace(temporary, path)


def _centroid_distance(simulation: Simulation, split_index: int, protein_atoms: int) -> float:
    state = simulation.context.getState(getPositions=True, enforcePeriodicBox=True)
    positions = np.asarray(state.getPositions(asNumpy=True).value_in_unit(unit.nanometer))
    box = np.asarray(state.getPeriodicBoxVectors(asNumpy=True).value_in_unit(unit.nanometer))
    delta = positions[split_index:protein_atoms].mean(axis=0) - positions[:split_index].mean(axis=0)
    fractional = np.linalg.solve(box.T, delta)
    delta -= np.round(fractional) @ box
    return float(np.linalg.norm(delta))


def _sample_replica(
    config: dict[str, Any],
    config_sha256: str,
    source_sha256: str,
    model: Modeller,
    system: Any,
    system_sha256: str,
    protein_atoms: int,
    split_index: int,
    window_index: int,
    replica_index: int,
    initial_positions: Any,
    platform: Platform,
    properties: dict[str, str],
) -> tuple[list[float], bool, str]:
    umbrella = config["umbrella"]
    centers = [float(value) for value in umbrella["centers_nm"]]
    force_constants = [float(value) for value in umbrella["force_constants_kj_mol_nm2"]]
    replicas = int(umbrella["replicas"])
    seed = int(umbrella["seeds"][window_index * replicas + replica_index])
    sample_root = _confined(config["output"]["sample_directory"], RUN_ROOT, required=False)
    sample_root.mkdir(parents=True, exist_ok=True)
    data_path, checkpoint_path = _sample_paths(sample_root, window_index, replica_index)
    identity = {
        "config_sha256": config_sha256,
        "source_sha256": source_sha256,
        "system_sha256": system_sha256,
        "backend_version": Platform.getOpenMMVersion(),
        "window_index": window_index,
        "replica_index": replica_index,
        "center_nm": centers[window_index],
        "force_constant_kj_mol_nm2": force_constants[window_index],
        "seed": seed,
    }
    record: dict[str, Any] = {**identity, "equilibrated": False, "production_steps": 0, "samples_nm": []}
    if data_path.is_file():
        candidate = json.loads(_read_limited(data_path, int(config["limits"]["maximum_sample_bytes"])))
        if all(candidate.get(key) == value for key, value in identity.items()):
            record = candidate
    production_steps = int(umbrella["production_steps"])
    stride = int(umbrella["sample_stride_steps"])
    expected_samples = production_steps // stride
    if record["production_steps"] == production_steps and len(record["samples_nm"]) == expected_samples:
        return [float(value) for value in record["samples_nm"]], True, _sha256(_canonical(record))
    integrator = LangevinMiddleIntegrator(
        float(config["model"]["temperature_k"]) * unit.kelvin,
        float(config["model"]["friction_per_ps"]) / unit.picosecond,
        float(config["model"]["step_fs"]) * unit.femtosecond,
    )
    integrator.setRandomNumberSeed(seed)
    simulation = Simulation(model.topology, system, integrator, platform, properties)
    simulation.context.setParameter("r0", centers[window_index])
    simulation.context.setParameter("k", force_constants[window_index])
    resumed = bool(record["equilibrated"] and checkpoint_path.is_file())
    if resumed:
        simulation.loadCheckpoint(str(checkpoint_path))
    else:
        simulation.context.setPositions(initial_positions)
        simulation.context.setVelocitiesToTemperature(
            float(config["model"]["temperature_k"]) * unit.kelvin,
            seed,
        )
        simulation.step(int(umbrella["equilibration_steps"]))
        record["equilibrated"] = True
        record["production_steps"] = 0
        record["samples_nm"] = []
    checkpoint_stride = int(umbrella["checkpoint_stride_samples"])
    while int(record["production_steps"]) < production_steps:
        simulation.step(stride)
        record["production_steps"] = int(record["production_steps"]) + stride
        record["samples_nm"].append(_centroid_distance(simulation, split_index, protein_atoms))
        if len(record["samples_nm"]) % checkpoint_stride == 0 or int(record["production_steps"]) == production_steps:
            simulation.saveCheckpoint(str(checkpoint_path))
            _atomic_json(data_path, record)
    if len(record["samples_nm"]) != expected_samples:
        raise InsulinPmfError("InsulinPmfSamplingCorrupt: unexpected sample count")
    return [float(value) for value in record["samples_nm"]], resumed, _sha256(_canonical(record))


def _logsumexp(values: np.ndarray, axis: int | None = None) -> np.ndarray:
    maximum = np.max(values, axis=axis, keepdims=True)
    result = maximum + np.log(np.sum(np.exp(values - maximum), axis=axis, keepdims=True))
    return np.squeeze(result, axis=axis)


def _mbar(
    traces: list[list[list[float]]], centers: np.ndarray, force_constants: np.ndarray,
    beta: float, maximum_iterations: int, tolerance: float,
) -> tuple[np.ndarray, np.ndarray, int, float]:
    window_samples = [np.asarray([value for replica in window for value in replica]) for window in traces]
    counts = np.asarray([len(values) for values in window_samples], dtype=float)
    all_samples = np.concatenate(window_samples)
    reduced = 0.5 * beta * force_constants[:, None] * (all_samples[None, :] - centers[:, None]) ** 2
    free = np.zeros(len(centers))
    residual = math.inf
    for iteration in range(1, maximum_iterations + 1):
        log_denominator = _logsumexp(np.log(counts)[:, None] + free[:, None] - reduced, axis=0)
        updated = -_logsumexp(-reduced - log_denominator[None, :], axis=1)
        updated -= updated[0]
        residual = float(np.max(np.abs(updated - free)))
        free = updated
        if residual < tolerance:
            break
    posterior = np.exp(np.log(counts)[:, None] + free[:, None] - reduced - log_denominator[None, :])
    overlap = np.empty((len(centers), len(centers)))
    offset = 0
    for index, count in enumerate(counts.astype(int)):
        overlap[index] = posterior[:, offset:offset + count].mean(axis=1)
        offset += count
    return free, overlap, iteration, residual


def _integrated_autocorrelation(values: list[float]) -> float:
    series = np.asarray(values, dtype=float)
    centered = series - series.mean()
    variance = float(np.dot(centered, centered) / len(centered))
    if variance <= 0.0:
        return float(len(series))
    tau = 1.0
    for lag in range(1, len(series)):
        covariance = float(np.dot(centered[:-lag], centered[lag:]) / (len(series) - lag))
        correlation = covariance / variance
        if correlation <= 0.0:
            break
        tau += 2.0 * correlation
    return min(tau, float(len(series)))


def _rhat(replicas: list[list[float]]) -> float:
    length = min(len(values) for values in replicas)
    chains = np.asarray([values[:length] for values in replicas], dtype=float)
    if length < 2:
        return math.inf
    within = float(np.mean(np.var(chains, axis=1, ddof=1)))
    between = float(length * np.var(np.mean(chains, axis=1), ddof=1))
    if within == 0.0:
        return 1.0 if between == 0.0 else math.inf
    variance = ((length - 1.0) / length) * within + between / length
    return float(math.sqrt(max(variance / within, 0.0)))


def _analyze(config: dict[str, Any], traces: list[list[list[float]]]) -> dict[str, Any]:
    estimator = config["estimator"]
    centers = np.asarray(config["umbrella"]["centers_nm"], dtype=float)
    force_constants = np.asarray(config["umbrella"]["force_constants_kj_mol_nm2"], dtype=float)
    gas_constant = 0.00831446261815324
    beta = 1.0 / (gas_constant * float(config["model"]["temperature_k"]))
    free, overlap, iterations, residual = _mbar(
        traces,
        centers,
        force_constants,
        beta,
        int(estimator["maximum_iterations"]),
        float(estimator["tolerance"]),
    )
    adjacent = [float(min(overlap[index, index + 1], overlap[index + 1, index])) for index in range(len(centers) - 1)]
    replicas = [replica for window in traces for replica in window]
    taus = [_integrated_autocorrelation(replica) for replica in replicas]
    ess = [len(replica) / tau for replica, tau in zip(replicas, taus, strict=True)]
    rhats = [_rhat(window) for window in traces]
    finite_rhats = [value for value in rhats if math.isfinite(value)]
    rhat_max = max(finite_rhats) if len(finite_rhats) == len(rhats) else math.inf
    minimum_overlap = min(adjacent)
    total_ess = float(sum(ess))
    maximum_tau = max(taus)
    estimator_converged = residual <= float(estimator["tolerance"])
    overlap_pass = minimum_overlap >= float(estimator["minimum_adjacent_overlap"])
    rhat_pass = rhat_max <= float(estimator["maximum_rhat"])
    autocorrelation_pass = maximum_tau <= float(estimator["maximum_integrated_autocorrelation"])
    ess_pass = total_ess >= float(estimator["minimum_total_ess"])
    samples_pass = all(
        len(replica) >= int(estimator["minimum_samples_per_replica"])
        for window in traces for replica in window
    )
    return {
        "mbar_free_energies_reduced": free.tolist(),
        "overlap_matrix": overlap.reshape(-1).tolist(),
        "adjacent_overlap": adjacent,
        "minimum_adjacent_overlap": minimum_overlap,
        "rhat_by_window": rhats,
        "rhat_max": rhat_max if math.isfinite(rhat_max) else -1.0,
        "integrated_autocorrelation_by_replica": taus,
        "maximum_integrated_autocorrelation": maximum_tau,
        "ess_by_replica": ess,
        "total_ess": total_ess,
        "mbar_iterations": iterations,
        "mbar_residual": residual,
        "estimator_converged": estimator_converged,
        "overlap_pass": overlap_pass,
        "rhat_pass": rhat_pass,
        "autocorrelation_pass": autocorrelation_pass,
        "ess_pass": ess_pass,
        "samples_pass": samples_pass,
        "sampling_converged": estimator_converged and overlap_pass and rhat_pass and autocorrelation_pass and ess_pass and samples_pass,
    }


def evaluate_profile(config_path: str) -> tuple[dict[str, Any], dict[str, Any]]:
    started = time.monotonic()
    config, config_payload = load_config(config_path)
    config_sha256 = _sha256(config_payload)
    source_path, source_payload = _verify_source(config)
    platform, properties = _backend()
    model, system, protein_atoms, split_index, system_sha256, initial_distance = _build_system(
        config, source_path
    )
    minimizer_integrator = LangevinMiddleIntegrator(
        float(config["model"]["temperature_k"]) * unit.kelvin,
        float(config["model"]["friction_per_ps"]) / unit.picosecond,
        float(config["model"]["step_fs"]) * unit.femtosecond,
    )
    minimizer_integrator.setRandomNumberSeed(int(config["umbrella"]["seeds"][0]))
    minimizer = Simulation(model.topology, system, minimizer_integrator, platform, properties)
    minimizer.context.setPositions(model.positions)
    minimizer.context.setParameter("r0", initial_distance)
    LocalEnergyMinimizer.minimize(
        minimizer.context,
        tolerance=float(config["umbrella"]["minimization_tolerance_kj_mol_nm"]) * unit.kilojoule_per_mole / unit.nanometer,
        maxIterations=int(config["umbrella"]["minimization_max_iterations"]),
    )
    minimized_state = minimizer.context.getState(getPositions=True, getEnergy=True)
    minimized_positions = minimized_state.getPositions(asNumpy=True)
    minimized_energy = float(minimized_state.getPotentialEnergy().value_in_unit(unit.kilojoule_per_mole))
    traces: list[list[list[float]]] = []
    sample_digests: list[str] = []
    resumed_replicas = 0
    for window_index in range(len(config["umbrella"]["centers_nm"])):
        window: list[list[float]] = []
        for replica_index in range(int(config["umbrella"]["replicas"])):
            samples, resumed, digest = _sample_replica(
                config,
                config_sha256,
                config["source"]["sha256"],
                model,
                system,
                system_sha256,
                protein_atoms,
                split_index,
                window_index,
                replica_index,
                minimized_positions,
                platform,
                properties,
            )
            window.append(samples)
            resumed_replicas += int(resumed)
            sample_digests.append(digest)
        traces.append(window)
    analysis = _analyze(config, traces)
    exact_reference = config["uncertainty"]["experimental_reference"]
    exact_reference_digest = config["uncertainty"]["experimental_reference_sha256"]
    independent_reference_pass = bool(exact_reference and len(exact_reference_digest) == 64)
    uncertainty_flags = {
        "sampling_uncertainty_available": bool(analysis["sampling_converged"]),
        "parameter_uncertainty_available": False,
        "model_form_uncertainty_available": False,
        "restraint_correction_available": False,
        "finite_size_correction_available": False,
        "standard_state_correction_available": False,
        "experimental_uncertainty_available": independent_reference_pass,
    }
    blockers: list[str] = []
    if not analysis["estimator_converged"]:
        blockers.append("MBAR fixed-point estimator did not converge")
    if not analysis["overlap_pass"]:
        blockers.append("adjacent umbrella overlap below preregistered minimum")
    if not analysis["rhat_pass"]:
        blockers.append("replica R-hat above preregistered maximum")
    if not analysis["autocorrelation_pass"]:
        blockers.append("integrated autocorrelation above preregistered maximum")
    if not analysis["ess_pass"]:
        blockers.append("effective sample size below preregistered minimum")
    if not uncertainty_flags["parameter_uncertainty_available"]:
        blockers.append("force-field parameter ensemble not sampled")
    if not uncertainty_flags["model_form_uncertainty_available"]:
        blockers.append("independent model-form ensemble not sampled")
    if not uncertainty_flags["restraint_correction_available"]:
        blockers.append("orientational/restraint-release correction not computed")
    if not uncertainty_flags["finite_size_correction_available"]:
        blockers.append("finite-size box series not sampled")
    if not uncertainty_flags["standard_state_correction_available"]:
        blockers.append("standard-state restraint-volume correction unavailable")
    if not independent_reference_pass:
        blockers.append("independent exact-condition experimental reference unavailable")
    all_gates_pass = bool(analysis["sampling_converged"] and all(uncertainty_flags.values()) and independent_reference_pass)
    evidence = {
        "config_sha256": config_sha256,
        "source_sha256": config["source"]["sha256"],
        "system_sha256": system_sha256,
        "sample_sha256": sample_digests,
        "analysis": analysis,
        "uncertainty_flags": uncertainty_flags,
        "independent_reference_pass": independent_reference_pass,
        "blockers": blockers,
    }
    result = {
        "schema": "sema.insulin-association-pmf-result/v1",
        "profile_id": config["id"],
        "config_sha256": config_sha256,
        "source_sha256": _sha256(source_payload),
        "system_sha256": system_sha256,
        "sample_sha256": sample_digests,
        "evidence_sha256": _sha256(_canonical(evidence)),
        "result_sha256": "",
        "result_path": "",
        "pdb_id": config["source"]["pdb_id"],
        "backend": config["backend"]["engine"],
        "backend_version": Platform.getOpenMMVersion(),
        "platform": config["backend"]["platform"],
        "force_field": config["model"]["force_field"],
        "water_model": config["model"]["water_model"],
        "temperature_k": float(config["model"]["temperature_k"]),
        "atoms": model.topology.getNumAtoms(),
        "protein_atoms": protein_atoms,
        "windows": len(traces),
        "replicas_per_window": int(config["umbrella"]["replicas"]),
        "samples_per_replica": int(config["umbrella"]["production_steps"]) // int(config["umbrella"]["sample_stride_steps"]),
        "total_dynamics_steps": len(traces) * int(config["umbrella"]["replicas"]) * (
            int(config["umbrella"]["equilibration_steps"]) + int(config["umbrella"]["production_steps"])
        ),
        "window_centers_nm": [float(value) for value in config["umbrella"]["centers_nm"]],
        "force_constants_kj_mol_nm2": [float(value) for value in config["umbrella"]["force_constants_kj_mol_nm2"]],
        "initial_centroid_distance_nm": initial_distance,
        "minimized_energy_kj_mol": minimized_energy,
        "minimum_adjacent_overlap": analysis["minimum_adjacent_overlap"],
        "adjacent_overlap": analysis["adjacent_overlap"],
        "overlap_matrix": analysis["overlap_matrix"],
        "rhat_by_window": analysis["rhat_by_window"],
        "rhat_max": analysis["rhat_max"],
        "integrated_autocorrelation_by_replica": analysis["integrated_autocorrelation_by_replica"],
        "maximum_integrated_autocorrelation": analysis["maximum_integrated_autocorrelation"],
        "ess_by_replica": analysis["ess_by_replica"],
        "total_ess": analysis["total_ess"],
        "mbar_free_energies_reduced": analysis["mbar_free_energies_reduced"],
        "mbar_iterations": analysis["mbar_iterations"],
        "mbar_residual": analysis["mbar_residual"],
        "estimator_converged": analysis["estimator_converged"],
        "overlap_pass": analysis["overlap_pass"],
        "rhat_pass": analysis["rhat_pass"],
        "autocorrelation_pass": analysis["autocorrelation_pass"],
        "ess_pass": analysis["ess_pass"],
        "sampling_converged": analysis["sampling_converged"],
        **uncertainty_flags,
        "sampling_uncertainty_kj_mol": [],
        "parameter_uncertainty_kj_mol": [],
        "model_form_uncertainty_kj_mol": [],
        "restraint_correction_kj_mol": [],
        "finite_size_correction_kj_mol": [],
        "standard_state_correction_kj_mol": [],
        "experimental_uncertainty_kj_mol": [],
        "standard_state_delta_g_available": all_gates_pass,
        "standard_state_delta_g_kj_mol": [],
        "independent_reference_pass": independent_reference_pass,
        "scientific_validated": all_gates_pass,
        "technical_pass": True,
        "failure_type": "" if all_gates_pass else "InsulinPmfNonConverged",
        "blockers": blockers,
        "resumed_replicas": resumed_replicas,
        "runtime_seconds": time.monotonic() - started,
        "direct_oracle_result_sha256": "",
        "direct_oracle_path": "",
        "direct_parity_pass": False,
    }
    result["result_sha256"] = _sha256(_canonical({key: value for key, value in result.items() if key not in {"result_sha256", "result_path", "runtime_seconds"}}))
    return result, config


def _write_result(result: dict[str, Any], config: dict[str, Any], output_path: str) -> dict[str, Any]:
    output = _confined(output_path, RUN_ROOT, required=False)
    output.parent.mkdir(parents=True, exist_ok=True)
    result["result_path"] = str(output)
    payload = (json.dumps(result, sort_keys=True, indent=2, allow_nan=False) + "\n").encode()
    if len(payload) > int(config["limits"]["maximum_output_bytes"]):
        raise InsulinPmfConfigInvalid("result exceeds output contract")
    output.write_bytes(payload)
    return result


def write_oracle(config_path: str, output_path: str) -> dict[str, Any]:
    result, config = evaluate_profile(config_path)
    return _write_result(result, config, output_path)


def run_profile(config_path: str, oracle_path: str, output_path: str) -> dict[str, Any]:
    result, config = evaluate_profile(config_path)
    oracle_file = _confined(oracle_path, RUN_ROOT)
    oracle = json.loads(_read_limited(oracle_file, int(config["limits"]["maximum_output_bytes"])))
    parity_fields = (
        "config_sha256", "source_sha256", "system_sha256", "sample_sha256", "evidence_sha256",
        "minimum_adjacent_overlap", "rhat_by_window", "total_ess", "mbar_free_energies_reduced",
        "sampling_converged", "scientific_validated", "standard_state_delta_g_available",
    )
    parity = all(result[field] == oracle.get(field) for field in parity_fields)
    result["direct_oracle_result_sha256"] = oracle.get("result_sha256", "")
    result["direct_oracle_path"] = str(oracle_file)
    result["direct_parity_pass"] = parity
    result["technical_pass"] = bool(result["technical_pass"] and parity)
    if not parity:
        result["failure_type"] = "InsulinPmfParityMismatch"
        result["blockers"].append("direct-versus-Sema evidence digest parity failed")
        result["scientific_validated"] = False
        result["standard_state_delta_g_available"] = False
        result["standard_state_delta_g_kj_mol"] = []
    result["result_sha256"] = _sha256(_canonical({key: value for key, value in result.items() if key not in {"result_sha256", "result_path", "runtime_seconds"}}))
    return _write_result(result, config, output_path)
