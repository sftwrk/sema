from __future__ import annotations

import argparse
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
APPROVED_CHECKPOINT_URL = "https://github.com/ACEsuit/mace-mp/releases/download/mace_mp_0/2023-12-10-mace-128-L0_energy_epoch-249.model"
APPROVED_CHECKPOINT_SHA256 = "2ddb079cee0e131eaaf6912ba581b394551ead283e95c99cfe78c605d10b5736"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def evaluate(atoms: Atoms, calculator: Any) -> tuple[float, np.ndarray]:
    candidate = atoms.copy()
    candidate.calc = calculator
    energy = float(candidate.get_potential_energy())
    forces = np.asarray(candidate.get_forces(), dtype=np.float64)
    if not math.isfinite(energy) or not np.all(np.isfinite(forces)):
        raise FloatingPointError("NonFiniteState: direct MACE oracle failed")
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


def run_direct(config_path: str, output_path: str) -> dict[str, Any]:
    config_file = Path(config_path)
    if not config_file.is_absolute():
        config_file = PROJECT_ROOT / config_file
    config_file = config_file.resolve()
    if not config_file.is_relative_to(PROJECT_ROOT) or not config_file.is_file():
        raise ValueError("OracleInputInvalid: config path is outside the project")
    config_payload = config_file.read_bytes()
    config = tomllib.loads(config_payload.decode("utf-8"))
    if config["checkpoint_url"] != APPROVED_CHECKPOINT_URL:
        raise ValueError("OracleInputInvalid: checkpoint URL is not approved")
    if config["checkpoint_sha256"] != APPROVED_CHECKPOINT_SHA256:
        raise ValueError("OracleInputInvalid: checkpoint digest is not approved")
    if config["package_version"] != importlib.metadata.version("mace-torch"):
        raise RuntimeError("OracleBackendMismatch: MACE package version differs")
    checkpoint = (PROJECT_ROOT / config["checkpoint_path"]).resolve()
    model_root = (PROJECT_ROOT / ".sema/cache/models").resolve()
    if not checkpoint.is_relative_to(model_root):
        raise ValueError("OracleInputInvalid: checkpoint path is outside the model cache")
    if not checkpoint.is_file():
        raise FileNotFoundError(
            "MaceCheckpointUnavailable: from the biological-computer project root run `uv run python foreign/python/mace_fetch.py`"
        )
    if checkpoint.stat().st_size > int(config["validation"]["max_checkpoint_bytes"]):
        raise ValueError("ResourceLimit: MACE checkpoint exceeds oracle contract")
    if sha256_file(checkpoint) != APPROVED_CHECKPOINT_SHA256:
        raise RuntimeError("OracleCheckpointMismatch: checkpoint SHA-256 differs")

    torch.set_num_threads(1)
    calculator = mace_mp(
        model=str(checkpoint),
        device="cpu",
        default_dtype="float64",
        dispersion=False,
    )
    system = config["system"]
    atoms = bulk(
        system["element"],
        system["crystal"],
        a=float(system["lattice_a_angstrom"]),
        cubic=True,
    )
    if len(atoms) > int(config["validation"]["max_atoms"]):
        raise ValueError("ResourceLimit: MACE atom count exceeds oracle contract")
    base_energy, _ = evaluate(atoms, calculator)
    displaced = atoms.copy()
    displaced.positions[0, 0] += float(system["ablation_displacement_angstrom"])
    displaced_energy, displaced_forces = evaluate(displaced, calculator)
    step = float(config["validation"]["finite_difference_step_angstrom"])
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
    result = {
        "schema": "sema.mace-direct-oracle/v1",
        "profile_id": config["id"],
        "config_sha256": hashlib.sha256(config_payload).hexdigest(),
        "system_sha256": system_sha256(atoms),
        "checkpoint_sha256": APPROVED_CHECKPOINT_SHA256,
        "mace_torch_version": config["package_version"],
        "torch_version": torch.__version__,
        "atoms": len(atoms),
        "base_energy_ev": base_energy,
        "displaced_energy_ev": displaced_energy,
        "ablation_energy_delta_ev": displaced_energy - base_energy,
        "max_force_ev_per_angstrom": float(np.max(np.linalg.norm(displaced_forces, axis=1))),
        "finite_difference_force_residual_ev_per_angstrom": force_residual,
        "translation_energy_residual_ev": abs(translated_energy - displaced_energy),
        "translation_force_residual_ev_per_angstrom": float(
            np.max(np.abs(translated_forces - displaced_forces))
        ),
    }
    canonical = json.dumps(result, sort_keys=True, separators=(",", ":")).encode()
    result["result_sha256"] = hashlib.sha256(canonical).hexdigest()
    target = Path(output_path)
    if not target.is_absolute():
        target = PROJECT_ROOT / target
    target = target.resolve()
    run_root = (PROJECT_ROOT / "runs").resolve()
    if not target.is_relative_to(run_root):
        raise ValueError("OracleOutputInvalid: output path is outside the run root")
    target.parent.mkdir(parents=True, exist_ok=True)
    payload = json.dumps(result, sort_keys=True, indent=2).encode() + b"\n"
    if len(payload) > int(config["validation"]["max_output_bytes"]):
        raise ValueError("ResourceLimit: MACE oracle result exceeds output contract")
    temporary = target.with_suffix(target.suffix + ".tmp")
    temporary.write_bytes(payload)
    temporary.replace(target)
    return result


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Run an independent direct MACE-MP-0a technical oracle"
    )
    parser.add_argument("--config", default="mace.toml")
    parser.add_argument("--output", default="runs/mace/direct.json")
    args = parser.parse_args()
    print(json.dumps(run_direct(args.config, args.output), sort_keys=True))


if __name__ == "__main__":
    main()
