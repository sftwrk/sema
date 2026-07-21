from __future__ import annotations

import gc
import hashlib
import importlib.metadata
import io
import json
import math
import shlex
import tarfile
import tomllib
from pathlib import Path, PurePosixPath
from typing import Any

import numpy as np
import torch
from ase import Atoms
from mace.calculators import mace_off

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"


def confined_file(raw_path: str, root: Path) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(root.resolve()) or not path.is_file():
        raise ValueError(f"MaceOffInputInvalid: {path} is outside {root}")
    return path


def confined_output(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(RUN_ROOT.resolve()):
        raise ValueError("MaceOffOutputInvalid: output is outside runs")
    path.parent.mkdir(parents=True, exist_ok=True)
    return path


def sha256_file(path: Path, max_bytes: int) -> tuple[str, int]:
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            size += len(chunk)
            if size > max_bytes:
                raise ValueError("ResourceLimit: MACE-OFF artifact exceeds contract")
            digest.update(chunk)
    return digest.hexdigest(), size


def load_config(config_path: str) -> tuple[dict[str, Any], bytes, list[Path], Path]:
    path = confined_file(config_path, PROJECT_ROOT)
    payload = path.read_bytes()
    config = tomllib.loads(payload.decode())
    if config["schema"] != "sema.mace-off-profile/v1":
        raise ValueError("MaceOffInputInvalid: unsupported profile schema")
    if config["package_version"] != importlib.metadata.version("mace-torch"):
        raise RuntimeError("MaceOffBackendMismatch: package version differs")
    if config["checkpoint_license"] != "Academic Software License" or config["usage"] != "academic-research-only":
        raise ValueError("MaceOffInputInvalid: model license or use profile differs")
    if config["platform"] != "CPU" or config["device"] != "cpu" or config["default_dtype"] != "float64":
        raise ValueError("MaceOffInputInvalid: only the qualified CPU float64 profile is allowed")
    model_paths = []
    for model in config["models"]:
        model_path = confined_file(model["cache_path"], PROJECT_ROOT / ".sema/cache/models")
        digest, size = sha256_file(model_path, int(model["bytes"]))
        if digest != model["sha256"] or size != int(model["bytes"]):
            raise RuntimeError("MaceOffArtifactMismatch: model differs from manifest")
        model_paths.append(model_path)
    dataset = config["dataset"]
    dataset_path = confined_file(dataset["cache_path"], PROJECT_ROOT / ".sema/cache/references")
    digest, size = sha256_file(dataset_path, int(dataset["max_bytes"]))
    if digest != dataset["sha256"] or size != int(dataset["bytes"]):
        raise RuntimeError("MaceOffArtifactMismatch: held-out dataset differs from manifest")
    return config, payload, model_paths, dataset_path


def header_fields(header: str) -> dict[str, str]:
    fields = {}
    for token in shlex.split(header):
        name, separator, value = token.partition("=")
        if separator:
            fields[name] = value
    return fields


def load_dipeptides(dataset_path: Path, config: dict[str, Any]) -> list[Atoms]:
    dataset = config["dataset"]
    validation = config["validation"]
    expected_member = dataset["member"]
    expected_path = PurePosixPath(expected_member)
    required = int(validation["calibration_configurations"]) + int(validation["heldout_configurations"])
    selected = []
    seen_smiles = set()
    with tarfile.open(dataset_path, "r:gz") as archive:
        members = archive.getmembers()
        if any(
            not candidate.isfile()
            or candidate.issym()
            or candidate.islnk()
            or PurePosixPath(candidate.name).is_absolute()
            or ".." in PurePosixPath(candidate.name).parts
            for candidate in members
        ):
            raise ValueError("MaceOffDatasetInvalid: unsafe archive member")
        matching = [candidate for candidate in members if candidate.name == expected_member]
        sidecars = [candidate for candidate in members if candidate.name != expected_member]
        if (
            len(matching) != 1
            or any(candidate.name != f"._{expected_member}" or candidate.size > 1024 for candidate in sidecars)
        ):
            raise ValueError("MaceOffDatasetInvalid: unexpected archive members")
        member = matching[0]
        if expected_path.is_absolute() or ".." in expected_path.parts or member.size > int(dataset["member_max_bytes"]):
            raise ValueError("MaceOffDatasetInvalid: unsafe or oversized held-out member")
        binary = archive.extractfile(member)
        if binary is None:
            raise ValueError("MaceOffDatasetInvalid: held-out member is unreadable")
        stream = io.TextIOWrapper(binary, encoding="utf-8")
        scanned = 0
        while scanned < int(validation["max_total_configurations_scanned"]):
            count_line = stream.readline()
            if not count_line:
                break
            if not count_line.strip():
                continue
            atom_count = int(count_line)
            if atom_count <= 0 or atom_count > 10000:
                raise ValueError("MaceOffDatasetInvalid: atom count is outside hard bounds")
            fields = header_fields(stream.readline())
            atom_lines = [stream.readline().split() for _ in range(atom_count)]
            if any(len(line) < 7 for line in atom_lines):
                raise ValueError("MaceOffDatasetInvalid: truncated atom record")
            scanned += 1
            smiles = fields.get("smiles", "")
            if fields.get("config_type") != "Dipeptides" or atom_count > int(validation["max_atoms"]) or not smiles or smiles in seen_smiles:
                continue
            atoms = Atoms(
                symbols=[line[0] for line in atom_lines],
                positions=np.asarray([[float(value) for value in line[1:4]] for line in atom_lines]),
            )
            atoms.info["reference_energy_ev"] = float(fields["energy"])
            atoms.info["smiles"] = smiles
            atoms.arrays["reference_forces"] = np.asarray([[float(value) for value in line[4:7]] for line in atom_lines])
            if not math.isfinite(atoms.info["reference_energy_ev"]) or not np.isfinite(atoms.arrays["reference_forces"]).all():
                raise ValueError("MaceOffDatasetInvalid: non-finite quantum reference")
            selected.append(atoms)
            seen_smiles.add(smiles)
            if len(selected) == required:
                break
    if len(selected) != required:
        raise ValueError("MaceOffDatasetInvalid: insufficient unique held-out dipeptides within scan bound")
    return selected


def evaluate(atoms: Atoms, calculator: Any) -> tuple[float, np.ndarray]:
    candidate = atoms.copy()
    candidate.calc = calculator
    energy = float(candidate.get_potential_energy())
    forces = np.asarray(candidate.get_forces(), dtype=np.float64)
    if not math.isfinite(energy) or not np.isfinite(forces).all():
        raise FloatingPointError("NonFiniteState: MACE-OFF returned non-finite outputs")
    return energy, forces


def minimum_pair_distance(atoms: Atoms) -> float:
    positions = atoms.get_positions()
    differences = positions[:, None] - positions[None]
    distances = np.linalg.norm(differences, axis=2)
    np.fill_diagonal(distances, math.inf)
    return float(np.min(distances))


def rmse(values: np.ndarray) -> float:
    return float(np.sqrt(np.mean(np.square(values))))


def evaluate_profile(config_path: str) -> tuple[dict[str, Any], dict[str, Any]]:
    config, config_payload, model_paths, dataset_path = load_config(config_path)
    validation = config["validation"]
    structures = load_dipeptides(dataset_path, config)
    calibration_count = int(validation["calibration_configurations"])
    reference_energies = np.asarray([atoms.info["reference_energy_ev"] for atoms in structures])
    reference_forces = [atoms.arrays["reference_forces"] for atoms in structures]
    atom_counts = np.asarray([len(atoms) for atoms in structures])
    ood = structures[calibration_count].copy()
    center = np.mean(ood.positions, axis=0)
    ood.positions = center + float(validation["ood_compression_factor"]) * (ood.positions - center)
    ood_minimum_distance = minimum_pair_distance(ood)
    predictions = []
    ood_force_predictions = []
    translation_energy_residual = math.inf
    translation_force_residual = math.inf
    torch.set_num_threads(1)
    for model, model_path in zip(config["models"], model_paths, strict=True):
        calculator = mace_off(model=str(model_path), device="cpu", default_dtype="float64")
        model_energies = []
        model_forces = []
        for atoms in structures:
            energy, forces = evaluate(atoms, calculator)
            model_energies.append(energy)
            model_forces.append(forces)
        _, ood_forces = evaluate(ood, calculator)
        ood_force_predictions.append(ood_forces)
        if model["id"] == "large":
            translated = structures[calibration_count].copy()
            translated.positions += np.asarray([0.1, -0.05, 0.03])
            translated_energy, translated_forces = evaluate(translated, calculator)
            translation_energy_residual = abs(translated_energy - model_energies[calibration_count])
            translation_force_residual = float(np.max(np.abs(translated_forces - model_forces[calibration_count])))
        predictions.append((np.asarray(model_energies), model_forces))
        del calculator
        gc.collect()

    energy_predictions = np.asarray([values[0] for values in predictions])
    large_energy_errors = (energy_predictions[-1] - reference_energies) / atom_counts
    force_predictions = [values[1] for values in predictions]
    calibration_reference_forces = np.concatenate(reference_forces[:calibration_count])
    heldout_reference_forces = np.concatenate(reference_forces[calibration_count:])
    calibration_force_ensemble = np.stack([np.concatenate(values[:calibration_count]) for values in force_predictions])
    heldout_force_ensemble = np.stack([np.concatenate(values[calibration_count:]) for values in force_predictions])
    calibration_errors = np.abs(calibration_force_ensemble[-1] - calibration_reference_forces)
    calibration_uncertainty = np.std(calibration_force_ensemble, axis=0, ddof=1)
    scores = calibration_errors / np.maximum(calibration_uncertainty, 1e-12)
    quantile = float(np.quantile(scores, float(validation["conformal_quantile"]), method="higher"))
    heldout_errors = np.abs(heldout_force_ensemble[-1] - heldout_reference_forces)
    heldout_uncertainty = np.std(heldout_force_ensemble, axis=0, ddof=1)
    coverage = float(np.mean(heldout_errors <= quantile * heldout_uncertainty))
    in_domain_disagreement = rmse(heldout_uncertainty)
    ood_disagreement = rmse(np.std(np.stack(ood_force_predictions), axis=0, ddof=1))
    ood_uncertainty_ratio = ood_disagreement / max(in_domain_disagreement, 1e-12)
    symbolic_force_rmse = rmse(heldout_reference_forces) * 1000.0
    learned_force_rmse = rmse(heldout_force_ensemble[-1] - heldout_reference_forces) * 1000.0
    heldout_energy_rmse = rmse(large_energy_errors[calibration_count:]) * 1000.0
    ood_blocked = ood_minimum_distance < float(validation["minimum_pair_distance_angstrom"])
    uncertainty_pass = coverage >= float(validation["minimum_conformal_coverage"])
    accuracy_pass = (
        heldout_energy_rmse <= float(validation["max_energy_rmse_mev_per_atom"])
        and learned_force_rmse <= float(validation["max_force_rmse_mev_per_angstrom"])
    )
    symmetry_pass = (
        translation_energy_residual <= float(validation["max_translation_energy_residual_ev"])
        and translation_force_residual <= float(validation["max_translation_force_residual_ev_per_angstrom"])
    )
    ood_pass = (
        ood_blocked
        and ood_uncertainty_ratio >= float(validation["minimum_ood_uncertainty_ratio"])
        and ood_disagreement * 1000.0
        >= float(validation["minimum_ood_force_disagreement_mev_per_angstrom"])
    )
    ablation_pass = learned_force_rmse < symbolic_force_rmse
    molecular_validated = accuracy_pass and uncertainty_pass and symmetry_pass and ood_pass and ablation_pass
    provenance = {
        "checkpoint_license": config["checkpoint_license"],
        "dataset_license": config["dataset"]["license"],
        "dataset_sha256": config["dataset"]["sha256"],
        "model_sha256": [model["sha256"] for model in config["models"]],
        "reference_doi": config["reference_doi"],
        "training_domain": config["training_domain"],
    }
    metrics = {
        "schema": "sema.mace-off-evidence/v1",
        "profile_id": config["id"],
        "config_sha256": hashlib.sha256(config_payload).hexdigest(),
        "dataset_sha256": config["dataset"]["sha256"],
        "model_sha256": [model["sha256"] for model in config["models"]],
        "provenance_sha256": hashlib.sha256(json.dumps(provenance, sort_keys=True, separators=(",", ":")).encode()).hexdigest(),
        "checkpoint_license": config["checkpoint_license"],
        "dataset_license": config["dataset"]["license"],
        "level_of_theory": config["level_of_theory"],
        "calibration_configurations": calibration_count,
        "heldout_configurations": len(structures) - calibration_count,
        "unique_molecules": len(structures),
        "heldout_energy_rmse_mev_per_atom": heldout_energy_rmse,
        "heldout_force_rmse_mev_per_angstrom": learned_force_rmse,
        "symbolic_only_force_rmse_mev_per_angstrom": symbolic_force_rmse,
        "hybrid_force_rmse_mev_per_angstrom": learned_force_rmse,
        "conformal_scale": quantile,
        "conformal_coverage": coverage,
        "ood_minimum_distance_angstrom": ood_minimum_distance,
        "ood_uncertainty_ratio": ood_uncertainty_ratio,
        "in_domain_force_disagreement_mev_per_angstrom": in_domain_disagreement * 1000.0,
        "ood_force_disagreement_mev_per_angstrom": ood_disagreement * 1000.0,
        "ood_blocked": ood_blocked,
        "translation_energy_residual_ev": translation_energy_residual,
        "translation_force_residual_ev_per_angstrom": translation_force_residual,
        "accuracy_pass": accuracy_pass,
        "uncertainty_pass": uncertainty_pass,
        "symmetry_pass": symmetry_pass,
        "ood_pass": ood_pass,
        "ablation_pass": ablation_pass,
        "molecular_validated": molecular_validated,
        "evidence_class": "validated_molecular_holdout" if molecular_validated else "failed_molecular_holdout",
    }
    return metrics, validation


def write_oracle(config_path: str, output_path: str) -> dict[str, Any]:
    metrics, validation = evaluate_profile(config_path)
    metrics["schema"] = "sema.mace-off-direct-oracle/v1"
    canonical = json.dumps(metrics, sort_keys=True, separators=(",", ":")).encode()
    metrics["result_sha256"] = hashlib.sha256(canonical).hexdigest()
    output = confined_output(output_path)
    payload = (json.dumps(metrics, sort_keys=True, indent=2) + "\n").encode()
    if len(payload) > int(validation["max_output_bytes"]):
        raise ValueError("ResourceLimit: MACE-OFF oracle exceeds output contract")
    output.write_bytes(payload)
    return metrics


def run_profile(config_path: str, oracle_path: str, output_path: str) -> dict[str, Any]:
    metrics, validation = evaluate_profile(config_path)
    oracle_file = confined_file(oracle_path, RUN_ROOT / "mace-off")
    oracle = json.loads(oracle_file.read_text())
    expected_digest = oracle.pop("result_sha256", None)
    canonical = json.dumps(oracle, sort_keys=True, separators=(",", ":")).encode()
    if oracle.get("schema") != "sema.mace-off-direct-oracle/v1" or hashlib.sha256(canonical).hexdigest() != expected_digest:
        raise ValueError("MaceOffOracleInvalid: direct oracle identity or digest differs")
    parity_fields = (
        "heldout_energy_rmse_mev_per_atom",
        "heldout_force_rmse_mev_per_angstrom",
        "conformal_coverage",
        "ood_uncertainty_ratio",
        "in_domain_force_disagreement_mev_per_angstrom",
        "ood_force_disagreement_mev_per_angstrom",
        "translation_energy_residual_ev",
        "translation_force_residual_ev_per_angstrom",
    )
    direct_energy_residual = abs(metrics[parity_fields[0]] - oracle[parity_fields[0]])
    direct_force_residual = max(abs(metrics[field] - oracle[field]) for field in parity_fields[1:])
    direct_parity_pass = (
        direct_energy_residual <= float(validation["max_direct_energy_residual_ev"])
        and direct_force_residual <= float(validation["max_direct_force_residual_ev_per_angstrom"])
    )
    metrics["schema"] = "sema.mace-off-profile-result/v1"
    metrics["direct_oracle_result_sha256"] = expected_digest
    metrics["direct_energy_residual"] = direct_energy_residual
    metrics["direct_force_residual"] = direct_force_residual
    metrics["direct_parity_pass"] = direct_parity_pass
    metrics["molecular_validated"] = metrics["molecular_validated"] and direct_parity_pass
    metrics["evidence_class"] = "validated_molecular_holdout" if metrics["molecular_validated"] else "failed_molecular_holdout"
    canonical = json.dumps(metrics, sort_keys=True, separators=(",", ":")).encode()
    metrics["result_sha256"] = hashlib.sha256(canonical).hexdigest()
    output = confined_output(output_path)
    payload = (json.dumps(metrics, sort_keys=True, indent=2) + "\n").encode()
    if len(payload) > int(validation["max_output_bytes"]):
        raise ValueError("ResourceLimit: MACE-OFF result exceeds output contract")
    output.write_bytes(payload)
    metrics["result_path"] = str(output)
    return metrics
