from __future__ import annotations

import base64
import hashlib
import json
import tempfile
import urllib.request
from pathlib import Path
from typing import Any

import numpy as np
from openmm import unit
from openmm.app import PDBFile

PROJECT_ROOT = Path(__file__).resolve().parents[2]
OUTPUT_ROOT = PROJECT_ROOT / "viewer/public/data/structures"
MANIFEST_PATH = OUTPUT_ROOT / "manifest.json"
MAX_ASSET_BYTES = 4 * 1024 * 1024
ASSETS = (
    ("insulin", "6S34", "Human insulin assembly", "https://files.rcsb.org/download/6S34.pdb1", 232227, "fa5287079fbb3e3f3a795b47d3597f50270806d639ca485dffe4d7c5b1a732d2", "exact_human"),
    ("glucagon", "1GCN", "Glucagon crystal structure", "https://files.rcsb.org/download/1GCN.pdb", 51192, "5408bd72fad1e8ec74af1d86f277708b8a40f34f7978c3ab6f13c5a3574017c6", "native_hormone"),
    ("somatostatin", "2MI1", "Somatostatin-14 solution structure", "https://files.rcsb.org/download/2MI1.pdb", 198612, "2b22e410e41cf8292fb6e8a1e91cea9d4d9a9d184113c74a3fda6084a3d0a811", "native_hormone"),
    ("pancreatic_polypeptide", "1PPT", "Avian pancreatic-polypeptide fold homolog", "https://files.rcsb.org/download/1PPT.pdb", 54594, "0955fc3ddff541506e55849c5392685fb3ab3a6774ff7edb4b4a3d6294d82482", "homolog"),
    ("amylase", "1HNY", "Human pancreatic alpha-amylase", "https://files.rcsb.org/download/1HNY.pdb", 389286, "0716a375b003da324fc01b122f5aac0a0111ac519b599d7477a8d160af7b4e26", "exact_human"),
    ("adiponectin", "4DOU", "Human adiponectin globular-domain trimer", "https://files.rcsb.org/download/4DOU.pdb", 609201, "514ed7b4c8233ace78980da22b1bb94da30bbdf2e069a717b54aa3124376ac33", "exact_human_domain"),
    ("interleukin_1_beta", "1I1B", "Human interleukin-1 beta", "https://files.rcsb.org/download/1I1B.pdb", 137862, "f57daec6411da13d8b214a1856d2f5e8633a726cf84facb86188ce381b99cbd0", "exact_human"),
    ("von_willebrand_a1", "1AUQ", "Human von Willebrand factor A1 domain", "https://files.rcsb.org/download/1AUQ.pdb", 170991, "1431c367b4b38f0a89eb82cd41769bb43db07d85c7d975f7e53fe1d25da549d0", "exact_human_domain"),
    ("b_dna", "1BNA", "B-DNA dodecamer", "https://files.rcsb.org/download/1BNA.pdb", 76464, "df42f1506792f191b957227b061360652adcf6f813eb69d9ec553067ea584670", "synthetic_reference"),
    ("hemoglobin", "2DN1", "Human oxyhemoglobin", "https://files.rcsb.org/download/2DN1.pdb", 450522, "d0b43333a432abb8342dbf4bd5fa6180ce358df46a77f4c5fd4be22b4583469e", "exact_human"),
)
BINDINGS = {
    "beta": "insulin",
    "alpha": "glucagon",
    "delta": "somatostatin",
    "pp": "pancreatic_polypeptide",
    "acinar": "amylase",
    "adipocyte": "adiponectin",
    "immune": "interleukin_1_beta",
    "vessel": "von_willebrand_a1",
    "nucleus": "b_dna",
    "erythrocyte": "hemoglobin",
}


def file_digest(path: Path) -> tuple[str, int]:
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            size += len(chunk)
            if size > MAX_ASSET_BYTES:
                raise ValueError(f"ResourceLimit: {path.name} exceeds molecular asset bound")
            digest.update(chunk)
    return digest.hexdigest(), size


def fetch_asset(url: str, path: Path, expected_bytes: int, expected_sha256: str) -> str:
    if path.is_file():
        digest, size = file_digest(path)
        if digest != expected_sha256 or size != expected_bytes:
            raise RuntimeError(f"StructureAssetMismatch: {path.name} differs from its pinned contract")
        return "verified_cached"
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = None
    try:
        with urllib.request.urlopen(url, timeout=120) as response:
            declared_size = int(response.headers.get("Content-Length", 0))
            if declared_size > MAX_ASSET_BYTES:
                raise ValueError(f"ResourceLimit: {path.name} declared size exceeds bound")
            with tempfile.NamedTemporaryFile(dir=path.parent, prefix=f".{path.stem}-", suffix=".tmp", delete=False) as output:
                temporary = Path(output.name)
                size = 0
                while chunk := response.read(1024 * 1024):
                    size += len(chunk)
                    if size > MAX_ASSET_BYTES:
                        raise ValueError(f"ResourceLimit: {path.name} exceeds molecular asset bound")
                    output.write(chunk)
        digest, size = file_digest(temporary)
        if digest != expected_sha256 or size != expected_bytes:
            raise RuntimeError(f"StructureAssetMismatch: downloaded {path.name} differs")
        temporary.replace(path)
        return "downloaded_verified"
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def encoded_array(values: np.ndarray, dtype: str, components: int) -> dict[str, Any]:
    contiguous = np.ascontiguousarray(values, dtype=np.dtype(dtype))
    payload = contiguous.tobytes()
    return {
        "encoding": f"base64-{dtype}",
        "components": components,
        "items": int(contiguous.size // components),
        "sha256": hashlib.sha256(payload).hexdigest(),
        "base64": base64.b64encode(payload).decode(),
    }


def secondary_ranges(payload: bytes) -> list[tuple[str, int, int, str]]:
    ranges = []
    for line in payload.decode(errors="replace").splitlines():
        if line.startswith("HELIX "):
            ranges.append((line[19].strip(), int(line[21:25]), int(line[33:37]), "H"))
        elif line.startswith("SHEET "):
            ranges.append((line[21].strip(), int(line[22:26]), int(line[33:37]), "E"))
    return ranges


def compile_structure(key: str, pdb_id: str, label: str, source_path: Path, source_sha256: str) -> tuple[Path, str, int, int, int]:
    source_payload = source_path.read_bytes()
    structure = PDBFile(str(source_path))
    topology = structure.topology
    positions = np.asarray(structure.positions.value_in_unit(unit.angstrom), dtype=np.float32)
    waters = {"HOH", "WAT", "DOD"}
    kept_atoms = [atom for atom in topology.atoms() if atom.residue.name not in waters]
    old_to_new = {atom.index: index for index, atom in enumerate(kept_atoms)}
    atom_positions = positions[[atom.index for atom in kept_atoms]]
    atom_positions -= atom_positions.mean(axis=0)
    atomic_numbers = np.asarray([atom.element.atomic_number if atom.element else 0 for atom in kept_atoms], dtype=np.uint8)
    labels = [f"{atom.residue.chain.id}:{atom.residue.id}:{atom.residue.name}:{atom.name}" for atom in kept_atoms]
    bonds = np.asarray([
        (old_to_new[left.index], old_to_new[right.index])
        for left, right in topology.bonds()
        if left.index in old_to_new and right.index in old_to_new
    ], dtype=np.uint16)
    ranges = secondary_ranges(source_payload)
    traces = []
    nucleic_residues = {"DA", "DC", "DG", "DT", "A", "C", "G", "U"}
    for chain in topology.chains():
        trace_positions = []
        trace_secondary = []
        polymer_type = "protein"
        for residue in chain.residues():
            if residue.name in waters:
                continue
            atoms = {atom.name: atom for atom in residue.atoms()}
            trace_atom = atoms.get("CA")
            if residue.name in nucleic_residues:
                polymer_type = "nucleic"
                trace_atom = atoms.get("P") or atoms.get("C4'")
            if trace_atom is None or trace_atom.index not in old_to_new:
                continue
            trace_positions.append(atom_positions[old_to_new[trace_atom.index]])
            sequence = int(residue.id)
            trace_secondary.append(next((kind for range_chain, start, end, kind in ranges if range_chain == chain.id and start <= sequence <= end), "C"))
        if len(trace_positions) > 1:
            traces.append({
                "chain_id": chain.id,
                "polymer_type": polymer_type,
                "positions_angstrom": encoded_array(np.asarray(trace_positions), "<f4", 3),
                "secondary": "".join(trace_secondary),
            })
    model = {
        "schema": "sema.molecular-structure/v1",
        "key": key,
        "pdb_id": pdb_id,
        "label": label,
        "source_sha256": source_sha256,
        "positions_angstrom": encoded_array(atom_positions, "<f4", 3),
        "atomic_numbers": encoded_array(atomic_numbers, "u1", 1),
        "bonds": encoded_array(bonds, "<u2", 2),
        "labels": labels,
        "traces": traces,
    }
    payload = (json.dumps(model, sort_keys=True, separators=(",", ":")) + "\n").encode()
    if len(payload) > MAX_ASSET_BYTES:
        raise ValueError(f"ResourceLimit: compiled {pdb_id} structure exceeds bound")
    path = OUTPUT_ROOT / f"{pdb_id.lower()}.structure.json"
    path.write_bytes(payload)
    return path, hashlib.sha256(payload).hexdigest(), len(payload), len(kept_atoms), len(bonds)


def prepare() -> dict[str, Any]:
    entries = []
    states = []
    for key, pdb_id, label, url, expected_bytes, expected_sha256, biological_match in ASSETS:
        source_path = OUTPUT_ROOT / f"{pdb_id.lower()}.pdb"
        states.append(fetch_asset(url, source_path, expected_bytes, expected_sha256))
        model_path, model_sha256, model_bytes, atoms, bonds = compile_structure(
            key,
            pdb_id,
            label,
            source_path,
            expected_sha256,
        )
        entries.append({
            "key": key,
            "pdb_id": pdb_id,
            "label": label,
            "url": url,
            "source_page": f"https://www.rcsb.org/structure/{pdb_id}",
            "path": f"/data/structures/{model_path.name}",
            "bytes": model_bytes,
            "sha256": model_sha256,
            "atoms": atoms,
            "bonds": bonds,
            "source": {
                "path": f"/data/structures/{source_path.name}",
                "bytes": expected_bytes,
                "sha256": expected_sha256,
            },
            "biological_match": biological_match,
            "fidelity": {
                "exact_human": "source_bound_experimental",
                "native_hormone": "source_bound_experimental",
                "exact_human_domain": "source_bound_domain",
                "homolog": "source_bound_homolog",
                "synthetic_reference": "source_bound_reference",
            }[biological_match],
        })
    manifest = {
        "schema": "sema.molecular-structure-library/v1",
        "entries": entries,
        "bindings": BINDINGS,
        "representations": ["composite", "ball_stick", "spacefill", "ribbon", "surface"],
        "surface_method": "Gaussian molecular envelope from source atom coordinates; not a solvent-excluded surface",
    }
    payload = (json.dumps(manifest, sort_keys=True, separators=(",", ":")) + "\n").encode()
    OUTPUT_ROOT.mkdir(parents=True, exist_ok=True)
    MANIFEST_PATH.write_bytes(payload)
    digest = hashlib.sha256(payload).hexdigest()
    MANIFEST_PATH.with_suffix(".json.sha256").write_text(f"{digest}  manifest.json\n")
    return {
        "schema": manifest["schema"],
        "assets": len(entries),
        "atoms": sum(entry["atoms"] for entry in entries),
        "bytes": sum(entry["bytes"] for entry in entries),
        "sha256": digest,
        "states": states,
    }


if __name__ == "__main__":
    print(json.dumps(prepare(), sort_keys=True))
