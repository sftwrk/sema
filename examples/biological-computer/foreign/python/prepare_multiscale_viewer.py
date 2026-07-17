from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any

from openmm.app import PDBFile

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"
OUTPUT_PATH = PROJECT_ROOT / "viewer/public/data/scene.json"
DIGEST_PATH = PROJECT_ROOT / "viewer/public/data/scene.json.sha256"
WATER_RESIDUES = {"HOH", "WAT"}
ELEMENT_STYLE = {
    "H": {"color": "#edf3f6", "radius_angstrom": 1.2},
    "C": {"color": "#424c56", "radius_angstrom": 1.7},
    "N": {"color": "#396ec6", "radius_angstrom": 1.55},
    "O": {"color": "#e7554f", "radius_angstrom": 1.52},
    "S": {"color": "#e4b84e", "radius_angstrom": 1.8},
}


def confined_file(raw_path: str, root: Path) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(root.resolve()) or not path.is_file():
        raise ValueError(f"ViewerInputInvalid: {path} is outside {root}")
    return path


def load_frames(result: dict[str, Any]) -> tuple[list[dict[str, Any]], str]:
    path = confined_file(result["frames_path"], RUN_ROOT)
    payload = path.read_bytes()
    payload_sha256 = hashlib.sha256(payload).hexdigest()
    if payload_sha256 != result["frames_sha256"]:
        raise ValueError("ViewerInputInvalid: canonical frame digest differs")
    frames = [json.loads(line) for line in payload.splitlines() if line]
    if len(frames) != result["frames"] or not 1 <= len(frames) <= 101:
        raise ValueError("ViewerInputInvalid: frame count is outside the contract")
    return frames, payload_sha256


def load_topology(input_sha256: str) -> tuple[list[dict[str, Any]], list[list[int]]]:
    path = confined_file(
        f".sema/cache/inputs/{input_sha256}.pdb", PROJECT_ROOT / ".sema/cache/inputs"
    )
    pdb = PDBFile(str(path))
    selected = [atom for atom in pdb.topology.atoms() if atom.residue.name not in WATER_RESIDUES]
    if not 1 <= len(selected) <= 256:
        raise ValueError("ViewerInputInvalid: peptide atom count is outside the contract")
    local_index = {atom.index: index for index, atom in enumerate(selected)}
    atoms = []
    for index, atom in enumerate(selected):
        element = atom.element.symbol if atom.element else atom.name[0]
        style = ELEMENT_STYLE.get(element, {"color": "#9a7fb4", "radius_angstrom": 1.6})
        atoms.append(
            {
                "index": index,
                "source_index": atom.index,
                "element": element,
                "label": f"{atom.residue.name}:{atom.residue.id}:{atom.name}",
                **style,
            }
        )
    bonds = [
        [local_index[left.index], local_index[right.index]]
        for left, right in pdb.topology.bonds()
        if left.index in local_index and right.index in local_index
    ]
    if not bonds:
        raise ValueError("ViewerInputInvalid: topology contains no peptide bonds")
    return atoms, bonds


def prepare() -> dict[str, Any]:
    result_path = confined_file("runs/cpu/cpu-result.json", RUN_ROOT)
    result = json.loads(result_path.read_text(encoding="utf-8"))
    if result.get("schema") != "sema.openmm-benchmark/v1":
        raise ValueError("ViewerInputInvalid: unsupported benchmark result schema")
    canonical_result = dict(result)
    result_sha256 = canonical_result.pop("result_sha256", None)
    for path_field in (
        "frames_path",
        "initial_forces_path",
        "minimized_forces_path",
    ):
        canonical_result.pop(path_field, None)
    encoded_result = json.dumps(canonical_result, sort_keys=True, separators=(",", ":")).encode()
    if (
        not isinstance(result_sha256, str)
        or len(result_sha256) != 64
        or hashlib.sha256(encoded_result).hexdigest() != result_sha256
    ):
        raise ValueError("ViewerInputInvalid: benchmark result digest differs")
    frames, frames_sha256 = load_frames(result)
    atoms, bonds = load_topology(result["input_sha256"])
    if any(len(frame["peptide_positions_nm"]) != len(atoms) for frame in frames):
        raise ValueError("ViewerInputInvalid: topology and frame atom counts differ")
    visual_frames = [
        {
            "step": frame["step"],
            "physical_time_ps": frame["physical_time_ps"],
            "positions_angstrom": [
                [coordinate * 10.0 for coordinate in position]
                for position in frame["peptide_positions_nm"]
            ],
            "forces_kj_mol_nm": frame["peptide_forces_kj_mol_nm"],
            "potential_energy_kj_mol": frame["potential_energy_kj_mol"],
            "kinetic_energy_kj_mol": frame["kinetic_energy_kj_mol"],
            "max_force_kj_mol_nm": frame["max_force_kj_mol_nm"],
            "phi_rad": frame["phi_rad"],
            "psi_rad": frame["psi_rad"],
            "energy_terms_kj_mol": frame["energy_terms_kj_mol"],
        }
        for frame in frames
    ]
    scene = {
        "schema": "sema.multiscale-viewer/v1",
        "scenario_id": result["benchmark_id"],
        "source": {
            "mode": "canonical_recording_replay",
            "live_compute": False,
            "geometry_origin": "simulated",
            "result_sha256": result["result_sha256"],
            "frames_sha256": frames_sha256,
            "model_sha256": result["system_sha256"],
            "parameter_sha256": result["config_sha256"],
            "equation_version": 1,
            "parameter_version": 1,
        },
        "topology": {"atoms": atoms, "bonds": bonds},
        "frames": visual_frames,
        "lod": [
            {
                "id": "atomic",
                "scale_label": "0.1–1 nm",
                "available": True,
                "fidelity": "canonical",
                "origin": "simulated",
                "representation": "pbr_atoms_and_topology_bonds",
            },
            {
                "id": "molecular",
                "scale_label": "1–100 nm",
                "available": True,
                "fidelity": "derived",
                "origin": "simulated",
                "representation": "gaussian_occupancy_envelope",
                "warning": "Visual occupancy proxy; not electron density or a solvent-accessible surface",
            },
            {
                "id": "cellular",
                "scale_label": "1–100 µm",
                "available": False,
                "fidelity": "unknown",
                "origin": "unknown",
                "representation": "scalar_or_segmented_volume_required",
            },
            {
                "id": "tissue",
                "scale_label": "0.1–10 mm",
                "available": False,
                "fidelity": "unknown",
                "origin": "unknown",
                "representation": "registered_volume_pyramid_required",
            },
        ],
    }
    canonical = json.dumps(scene, sort_keys=True, separators=(",", ":")).encode()
    scene["scene_sha256"] = hashlib.sha256(canonical).hexdigest()
    payload = json.dumps(scene, sort_keys=True, separators=(",", ":")).encode()
    file_sha256 = hashlib.sha256(payload).hexdigest()
    if len(payload) > 4 * 1024 * 1024:
        raise ValueError("ResourceLimit: multiscale viewer scene exceeds 4 MiB")
    OUTPUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    temporary = OUTPUT_PATH.with_suffix(".json.tmp")
    temporary.write_bytes(payload)
    temporary.replace(OUTPUT_PATH)
    digest_temporary = DIGEST_PATH.with_suffix(".sha256.tmp")
    digest_temporary.write_text(f"{file_sha256}  scene.json\n", encoding="utf-8")
    digest_temporary.replace(DIGEST_PATH)
    return {
        "schema": scene["schema"],
        "path": str(OUTPUT_PATH),
        "bytes": len(payload),
        "scene_sha256": scene["scene_sha256"],
        "file_sha256": file_sha256,
        "source_result_sha256": result["result_sha256"],
        "source_frames_sha256": frames_sha256,
        "atoms": len(atoms),
        "bonds": len(bonds),
        "frames": len(frames),
    }


if __name__ == "__main__":
    print(json.dumps(prepare(), sort_keys=True))
