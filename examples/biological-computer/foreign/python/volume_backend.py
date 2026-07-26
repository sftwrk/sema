from __future__ import annotations

import base64
import hashlib
import json
import math
import tomllib
from pathlib import Path
from typing import Any

import numpy as np
from openmm import unit
from openmm.app import PDBFile

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"
SUMMARY_FIELDS = (
    "schema",
    "profile_id",
    "config_sha256",
    "source_result_sha256",
    "result_sha256",
    "frames",
    "frame_interval_s",
    "cellular_voxels",
    "tissue_voxels",
    "cellular_segments",
    "scene_instances",
    "insulin_atoms",
    "scenario_count",
    "tissue_segments",
    "volume_payload_bytes",
    "deterministic_pass",
    "source_binding_pass",
    "phase10_technical_pass",
    "scientific_validated",
    "evidence_class",
)

PHYSICAL_OBJECT_PROFILES = (
    {
        "kind": "granule", "label": "Secretory granule", "molecular_form": "vesicle", "source_binding": "context",
        "shape": "phospholipid vesicle with condensed cargo", "behavior": "calcium-triggered transport, docking, and exocytosis",
        "attractor": "plasma membrane release sites", "radius_nm": 150.0, "diffusion_um2_s": 0.04,
        "attraction_strength": 0.72, "motion_amplitude_um": 0.34, "molecular_entities": 160,
        "molecule_color": "#e8b955", "cargo_color": "#f2df91",
    },
    {
        "kind": "mitochondrion", "label": "Mitochondrion", "molecular_form": "cristae", "source_binding": None,
        "shape": "double-membrane capsule with folded cristae", "behavior": "ATP-coupled drift, fusion, fission, and cristae remodeling",
        "attractor": "local ATP and calcium demand", "radius_nm": 500.0, "diffusion_um2_s": 0.003,
        "attraction_strength": 0.18, "motion_amplitude_um": 0.14, "molecular_entities": 192,
        "molecule_color": "#e27968", "cargo_color": "#f2bd85",
    },
    {
        "kind": "receptor", "label": "Surface receptor", "molecular_form": "receptor", "source_binding": None,
        "shape": "transmembrane dimer with extracellular arms", "behavior": "lateral diffusion, ligand binding, clustering, and internalization",
        "attractor": "extracellular ligand field", "radius_nm": 8.0, "diffusion_um2_s": 0.08,
        "attraction_strength": 0.84, "motion_amplitude_um": 0.12, "molecular_entities": 128,
        "molecule_color": "#7ed9ba", "cargo_color": "#c6efe0",
    },
    {
        "kind": "protein", "label": "Cytosolic protein", "molecular_form": "globular", "source_binding": "context",
        "shape": "folded globular molecular assembly", "behavior": "Brownian diffusion, reversible binding, and turnover",
        "attractor": "electrostatic and crowding field", "radius_nm": 2.5, "diffusion_um2_s": 15.0,
        "attraction_strength": 0.36, "motion_amplitude_um": 0.24, "molecular_entities": 144,
        "molecule_color": "#55c9d5", "cargo_color": "#a4e7ec",
    },
    {
        "kind": "membrane", "label": "Plasma membrane", "molecular_form": "bilayer", "source_binding": None,
        "shape": "opposed phospholipid leaflets with embedded proteins", "behavior": "lateral lipid flow, curvature response, and receptor confinement",
        "attractor": "cholesterol, cortex, and extracellular matrix", "radius_nm": 10000.0, "diffusion_um2_s": 0.0,
        "attraction_strength": 0.9, "motion_amplitude_um": 0.015, "molecular_entities": 192,
        "molecule_color": "#72ccd0", "cargo_color": "#b9e6df",
    },
    {
        "kind": "nucleus", "label": "Nuclear chromatin", "molecular_form": "chromatin", "source_binding": "nucleus",
        "shape": "double-helix chromatin loops within a nuclear envelope", "behavior": "constrained chromatin motion and pore-mediated transport",
        "attractor": "lamina attachment and transcriptional hubs", "radius_nm": 4100.0, "diffusion_um2_s": 0.0,
        "attraction_strength": 0.64, "motion_amplitude_um": 0.008, "molecular_entities": 160,
        "molecule_color": "#704b94", "cargo_color": "#c08ad0",
    },
    {
        "kind": "cytoskeleton", "label": "Cytoskeletal filament", "molecular_form": "filament", "source_binding": None,
        "shape": "polarized helical filament bundle", "behavior": "polymerization, depolymerization, tension, and cargo guidance",
        "attractor": "membrane anchors and motor proteins", "radius_nm": 7.0, "diffusion_um2_s": 0.0,
        "attraction_strength": 0.76, "motion_amplitude_um": 0.04, "molecular_entities": 192,
        "molecule_color": "#7bd4bd", "cargo_color": "#c7f0de",
    },
    {
        "kind": "endoplasmic-reticulum", "label": "Endoplasmic reticulum", "molecular_form": "cisternae", "source_binding": None,
        "shape": "stacked membrane cisternae with lumenal protein cargo", "behavior": "protein folding, calcium exchange, and vesicle budding",
        "attractor": "nuclear envelope and cytoskeletal tracks", "radius_nm": 2700.0, "diffusion_um2_s": 0.0,
        "attraction_strength": 0.58, "motion_amplitude_um": 0.05, "molecular_entities": 192,
        "molecule_color": "#d687b0", "cargo_color": "#f0bad2",
    },
    {
        "kind": "lipid-droplet", "label": "Lipid droplet", "molecular_form": "monolayer", "source_binding": None,
        "shape": "neutral-lipid core wrapped by a phospholipid monolayer", "behavior": "lipolysis, growth, fusion, and endoplasmic-reticulum exchange",
        "attractor": "perilipin coat and metabolic demand", "radius_nm": 1600.0, "diffusion_um2_s": 0.0005,
        "attraction_strength": 0.42, "motion_amplitude_um": 0.02, "molecular_entities": 160,
        "molecule_color": "#e7c95d", "cargo_color": "#f4e9a0",
    },
    {
        "kind": "vessel-wall", "label": "Endothelial wall", "molecular_form": "endothelial", "source_binding": "vessel",
        "shape": "junction-linked endothelial molecular sheet", "behavior": "shear response, junction remodeling, and selective transport",
        "attractor": "basement membrane and cell-cell junctions", "radius_nm": 4000.0, "diffusion_um2_s": 0.0,
        "attraction_strength": 0.82, "motion_amplitude_um": 0.03, "molecular_entities": 192,
        "molecule_color": "#d45b78", "cargo_color": "#f3a3b4",
    },
    {
        "kind": "vessel-lumen", "label": "Blood plasma", "molecular_form": "plasma", "source_binding": None,
        "shape": "advected soluble proteins, ions, and suspended cells", "behavior": "pressure-driven advection, diffusion, and wall exchange",
        "attractor": "vascular flow and endothelial binding sites", "radius_nm": 3550.0, "diffusion_um2_s": 6.0,
        "attraction_strength": 0.24, "motion_amplitude_um": 0.18, "molecular_entities": 192,
        "molecule_color": "#8d4055", "cargo_color": "#e5b8c0",
    },
    {
        "kind": "erythrocyte", "label": "Erythrocyte", "molecular_form": "hemoglobin", "source_binding": "erythrocyte",
        "shape": "spectrin-supported biconcave membrane with hemoglobin tetramers", "behavior": "flow alignment, tank-treading, deformation, and oxygen transport",
        "attractor": "vascular flow and oxygen gradient", "radius_nm": 3200.0, "diffusion_um2_s": 0.0001,
        "attraction_strength": 0.3, "motion_amplitude_um": 0.12, "molecular_entities": 192,
        "molecule_color": "#b73d4e", "cargo_color": "#ed8a96",
    },
)


class VolumeSourceInvalid(ValueError):
    pass


def canonical_sha256(value: Any) -> str:
    payload = json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
    return hashlib.sha256(payload).hexdigest()


def sema_canonical_sha256(value: Any) -> str:
    payload = json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()
    return hashlib.sha256(payload).hexdigest()


def confined_file(raw_path: str, root: Path, max_bytes: int) -> tuple[Path, bytes]:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(root.resolve()) or not path.is_file():
        raise ValueError(f"VolumeInputInvalid: {path} is outside {root}")
    payload = path.read_bytes()
    if len(payload) > max_bytes:
        raise ValueError("ResourceLimit: volume input exceeds contract")
    return path, payload


def confined_output(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(RUN_ROOT.resolve()):
        raise ValueError("VolumeOutputInvalid: output is outside runs")
    return path


def load_profile(config_path: str) -> tuple[dict[str, Any], bytes, dict[str, Any], str]:
    _, payload = confined_file(config_path, PROJECT_ROOT, 1_048_576)
    config = tomllib.loads(payload.decode())
    if config.get("schema") != "sema.biological-volume-profile/v1":
        raise ValueError("VolumeConfigInvalid: unsupported schema")
    source = config["source"]
    _, source_payload = confined_file(source["path"], RUN_ROOT, 1_048_576)
    source_artifact_sha256 = hashlib.sha256(source_payload).hexdigest()
    if source_artifact_sha256 != source["artifact_sha256"]:
        raise VolumeSourceInvalid("mesoscopic source artifact digest differs")
    source_result = json.loads(source_payload)
    claimed_result_sha256 = source_result.get("result_sha256")
    logical_result_sha256 = canonical_sha256(
        {key: value for key, value in source_result.items() if key != "result_sha256"}
    )
    if (
        source_result.get("schema") != "sema.mesoscopic-result/v1"
        or claimed_result_sha256 != source["result_sha256"]
        or logical_result_sha256 != claimed_result_sha256
        or not source_result.get("transfer_pass")
    ):
        raise VolumeSourceInvalid("mesoscopic source identity differs")
    return config, payload, source_result, source_artifact_sha256


def encode_rle(values: np.ndarray, max_bytes: int) -> str:
    flat = np.ascontiguousarray(values, dtype=np.uint8).reshape(-1)
    boundaries = np.flatnonzero(flat[1:] != flat[:-1]) + 1
    starts = np.concatenate((np.array([0]), boundaries))
    ends = np.concatenate((boundaries, np.array([flat.size])))
    encoded = bytearray()
    for start, end in zip(starts, ends, strict=True):
        remaining = int(end - start)
        value = int(flat[start])
        while remaining:
            count = min(remaining, 65535)
            encoded.extend((value, count >> 8, count & 255))
            remaining -= count
    if len(encoded) > max_bytes:
        raise ValueError("ResourceLimit: encoded volume channel exceeds contract")
    restored = decode_rle(bytes(encoded), flat.size)
    if not np.array_equal(flat, restored):
        raise ValueError("VolumeEncodingInvalid: RLE round trip differs")
    return base64.b64encode(encoded).decode()


def decode_rle(payload: bytes, expected_size: int) -> np.ndarray:
    if len(payload) % 3:
        raise ValueError("VolumeEncodingInvalid: malformed RLE payload")
    restored = np.empty(expected_size, dtype=np.uint8)
    cursor = 0
    for offset in range(0, len(payload), 3):
        count = payload[offset + 1] * 256 + payload[offset + 2]
        if count == 0 or cursor + count > expected_size:
            raise ValueError("VolumeEncodingInvalid: RLE run exceeds volume")
        restored[cursor : cursor + count] = payload[offset]
        cursor += count
    if cursor != expected_size:
        raise ValueError("VolumeEncodingInvalid: RLE volume is incomplete")
    return restored


def encoded_array(values: np.ndarray, dtype: str, components: int) -> dict[str, Any]:
    array = np.ascontiguousarray(values, dtype=np.dtype(dtype))
    if array.size % components:
        raise ValueError("SceneEncodingInvalid: component count differs")
    payload = array.tobytes()
    return {
        "encoding": f"base64-{np.dtype(dtype).str}-v1",
        "items": array.size // components,
        "components": components,
        "sha256": hashlib.sha256(payload).hexdigest(),
        "base64": base64.b64encode(payload).decode(),
    }


def bounded_positions(
    count: int,
    radius: float,
    rng: np.random.Generator,
    center: tuple[float, float, float] = (0.0, 0.0, 0.0),
) -> np.ndarray:
    directions = rng.normal(size=(count, 3))
    directions /= np.linalg.norm(directions, axis=1, keepdims=True)
    distances = radius * np.cbrt(rng.random((count, 1)))
    return directions * distances + np.asarray(center)


def islet_centers(count: int, extent: np.ndarray) -> np.ndarray:
    centers = np.empty((count, 3), dtype=np.float32)
    angle_step = math.pi * (3.0 - math.sqrt(5.0))
    for index in range(count):
        radius = 0.32 * min(extent[0], extent[2]) * math.sqrt((index + 0.5) / count)
        angle = index * angle_step
        centers[index] = (
            radius * math.cos(angle),
            0.24 * extent[1] * math.sin(index * 1.31),
            radius * math.sin(angle),
        )
    return centers


def tissue_scene(profile: dict[str, Any], seed: int) -> dict[str, Any]:
    rng = np.random.default_rng(seed)
    extent = np.asarray(profile["extent_um"], dtype=np.float32)
    centers = islet_centers(int(profile["islets"]), extent)
    positions = []
    types = []
    radii = []
    parents = []
    phases = []
    endocrine_count = int(profile["endocrine_cells_per_islet"])
    for islet_index, center in enumerate(centers):
        local = bounded_positions(endocrine_count, 72.0, rng, tuple(center))
        for cell_index, position in enumerate(local):
            class_index = cell_index % 100
            cell_type = 0 if class_index < 63 else 1 if class_index < 88 else 2 if class_index < 96 else 3
            positions.append(position)
            types.append(cell_type)
            radii.append(rng.uniform(5.2, 7.8))
            parents.append(islet_index)
            phases.append(rng.random(4))
    exocrine_count = int(profile["exocrine_cells"])
    exocrine = rng.uniform(-extent / 2.0, extent / 2.0, size=(exocrine_count, 3))
    positions.extend(exocrine)
    types.extend([4] * exocrine_count)
    radii.extend(rng.uniform(6.0, 9.0, exocrine_count))
    parents.extend([255] * exocrine_count)
    phases.extend(rng.random((exocrine_count, 4)))
    adipocyte_count = int(profile["adipocytes"])
    adipocytes = rng.uniform(-extent / 2.0, extent / 2.0, size=(adipocyte_count, 3))
    positions.extend(adipocytes)
    types.extend([5] * adipocyte_count)
    radii.extend(rng.uniform(13.0, 23.0, adipocyte_count))
    parents.extend([255] * adipocyte_count)
    phases.extend(rng.random((adipocyte_count, 4)))
    immune_count = int(profile["immune_cells"])
    immune_positions = []
    for index in range(immune_count):
        center = centers[index % len(centers)]
        direction = rng.normal(size=3)
        direction /= np.linalg.norm(direction)
        immune_positions.append(center + direction * rng.uniform(78.0, 122.0))
    positions.extend(immune_positions)
    types.extend([6] * immune_count)
    radii.extend(rng.uniform(3.8, 5.8, immune_count))
    parents.extend([index % len(centers) for index in range(immune_count)])
    phases.extend(rng.random((immune_count, 4)))
    vessel_count = int(profile["vessel_segments"])
    vessel_edges = np.empty((vessel_count, 6), dtype=np.float32)
    vessel_radii = np.empty(vessel_count, dtype=np.float32)
    trunk_count = min(16, vessel_count)

    def trunk_point(time: float) -> np.ndarray:
        return np.asarray((
            extent[0] * 0.46 * (2.0 * time - 1.0),
            extent[1] * 0.18 * math.sin(time * math.tau),
            extent[2] * 0.22 * math.sin(time * math.tau * 2.0 + 0.8),
        ))

    cursor = 0
    for trunk_index in range(trunk_count):
        start = trunk_point(trunk_index / trunk_count)
        end = trunk_point((trunk_index + 1) / trunk_count)
        vessel_edges[cursor] = np.concatenate((start, end))
        vessel_radii[cursor] = 7.5
        cursor += 1
    connector_count = min(len(centers) * 2, max(0, vessel_count - cursor - len(centers)))
    ring_budget = vessel_count - cursor - connector_count
    ring_counts = [ring_budget // len(centers)] * len(centers)
    for index in range(ring_budget % len(centers)):
        ring_counts[index] += 1
    ring_anchors = []
    for islet_index, center in enumerate(centers):
        segment_count = ring_counts[islet_index]
        ring_radius = 38.0 + (islet_index % 3) * 4.0
        anchors = []
        for segment_index in range(segment_count):
            angle0 = segment_index / segment_count * math.tau
            angle1 = (segment_index + 1) / segment_count * math.tau
            start = center + np.asarray((math.cos(angle0) * ring_radius, math.sin(angle0 * 2.0) * 6.0, math.sin(angle0) * ring_radius))
            end = center + np.asarray((math.cos(angle1) * ring_radius, math.sin(angle1 * 2.0) * 6.0, math.sin(angle1) * ring_radius))
            vessel_edges[cursor] = np.concatenate((start, end))
            vessel_radii[cursor] = 4.2
            cursor += 1
            if segment_index in (0, segment_count // 2):
                anchors.append(start)
        ring_anchors.append(anchors)
    for connector_index in range(connector_count):
        islet_index = connector_index // 2
        center = centers[islet_index]
        trunk_time = (round(((center[0] / (extent[0] * 0.92)) + 0.5) * trunk_count) % (trunk_count + 1)) / trunk_count
        start = trunk_point(trunk_time)
        anchor_index = connector_index % 2
        end = ring_anchors[islet_index][min(anchor_index, len(ring_anchors[islet_index]) - 1)]
        vessel_edges[cursor] = np.concatenate((start, end))
        vessel_radii[cursor] = 4.8
        cursor += 1
    assert cursor == vessel_count
    fiber_count = int(profile["matrix_fibers"])
    fiber_centers = rng.uniform(-extent / 2.0, extent / 2.0, size=(fiber_count, 3))
    fiber_directions = rng.normal(size=(fiber_count, 3))
    fiber_directions /= np.linalg.norm(fiber_directions, axis=1, keepdims=True)
    fiber_lengths = rng.uniform(18.0, 72.0, size=(fiber_count, 1))
    fiber_edges = np.concatenate(
        (fiber_centers - fiber_directions * fiber_lengths, fiber_centers + fiber_directions * fiber_lengths),
        axis=1,
    )
    return {
        "schema": "sema.biological-tissue-instances/v1",
        "geometry_origin": "simulated",
        "geometry_fidelity": "derived_unvalidated",
        "scientific_validated": False,
        "extent_um": extent.tolist(),
        "cell_count": len(types),
        "islet_count": len(centers),
        "cell_types": [
            {"id": "beta", "name": "β cell", "color": "#55c8d5", "fidelity": "illustrative"},
            {"id": "alpha", "name": "α cell", "color": "#ed776c", "fidelity": "illustrative"},
            {"id": "delta", "name": "δ cell", "color": "#dcb85b", "fidelity": "illustrative"},
            {"id": "pp", "name": "PP cell", "color": "#b384cf", "fidelity": "illustrative"},
            {"id": "acinar", "name": "Acinar cell", "color": "#ce8fae", "fidelity": "illustrative"},
            {"id": "adipocyte", "name": "Adipocyte", "color": "#dfcf9a", "fidelity": "illustrative"},
            {"id": "immune", "name": "Immune cell", "color": "#86d596", "fidelity": "illustrative"},
        ],
        "islet_centers": encoded_array(centers, "<f4", 3),
        "positions": encoded_array(np.asarray(positions), "<f4", 3),
        "type_indices": encoded_array(np.asarray(types), "u1", 1),
        "radii_um": encoded_array(np.asarray(radii), "<f4", 1),
        "parent_islets": encoded_array(np.asarray(parents), "u1", 1),
        "state_parameters": encoded_array(np.asarray(phases), "<f4", 4),
        "vessel_edges": encoded_array(vessel_edges, "<f4", 6),
        "vessel_radii_um": encoded_array(vessel_radii, "<f4", 1),
        "matrix_edges": encoded_array(fiber_edges, "<f4", 6),
    }


def cellular_context_profiles(profile: dict[str, Any]) -> list[dict[str, Any]]:
    limits = {
        "granule": int(profile["granules"]),
        "mitochondrion": int(profile["mitochondria"]),
        "receptor": int(profile["surface_receptors"]),
        "protein": int(profile["protein_instances"]),
    }
    contexts = [
        {
            "id": "beta", "entity_id": "CELL:BETA:PROFILE", "kind": "cell",
            "radius_um": 10.0, "nucleus_radius_um": 4.1, "nucleus_offset_um": [0.0, 0.0, 0.0],
            "shape": [1.0, 0.96, 1.0], "density": [1.0, 1.0, 1.0, 1.0],
            "membrane_color": "#72ccd0", "nucleus_color": "#704b94",
            "cargo_color": "#e8b955", "molecule_color": "#55c9d5",
            "cargo_name": "insulin / IAPP dense-core granules",
            "cellular_summary": "dense-core insulin granules · mitochondria · surface receptors",
            "molecular_name": "human insulin", "molecular_form": "canonical_insulin",
            "molecular_fidelity": "derived", "localization": "distributed",
        },
        {
            "id": "alpha", "entity_id": "CELL:ALPHA:PROFILE", "kind": "cell",
            "radius_um": 9.2, "nucleus_radius_um": 3.8, "nucleus_offset_um": [0.3, -0.2, 0.0],
            "shape": [0.96, 0.91, 1.02], "density": [0.76, 0.82, 0.81, 0.74],
            "membrane_color": "#ed8b7e", "nucleus_color": "#774963",
            "cargo_color": "#ef7568", "molecule_color": "#ff9a78",
            "cargo_name": "glucagon secretory granules",
            "cellular_summary": "glucagon granules · endocrine mitochondria · GCG/TTR markers",
            "molecular_name": "glucagon peptide", "molecular_form": "peptide",
            "molecular_fidelity": "illustrative", "localization": "distributed",
        },
        {
            "id": "delta", "entity_id": "CELL:DELTA:PROFILE", "kind": "cell",
            "radius_um": 8.6, "nucleus_radius_um": 3.7, "nucleus_offset_um": [-0.2, 0.1, 0.2],
            "shape": [0.9, 0.96, 0.92], "density": [0.48, 0.69, 0.65, 0.52],
            "membrane_color": "#e1c66e", "nucleus_color": "#6f577c",
            "cargo_color": "#dcb85b", "molecule_color": "#f0d378",
            "cargo_name": "somatostatin secretory granules",
            "cellular_summary": "low-density somatostatin granules · SST/HHEX markers",
            "molecular_name": "somatostatin cyclic peptide", "molecular_form": "cyclic",
            "molecular_fidelity": "illustrative", "localization": "distributed",
        },
        {
            "id": "pp", "entity_id": "CELL:PP:PROFILE", "kind": "cell",
            "radius_um": 8.2, "nucleus_radius_um": 3.5, "nucleus_offset_um": [0.2, 0.2, -0.2],
            "shape": [0.86, 0.94, 0.88], "density": [0.4, 0.62, 0.57, 0.47],
            "membrane_color": "#bd99d4", "nucleus_color": "#654777",
            "cargo_color": "#b384cf", "molecule_color": "#d5aae9",
            "cargo_name": "pancreatic-polypeptide granules",
            "cellular_summary": "small PPY granules · PPY/CARTPT marker profile",
            "molecular_name": "pancreatic polypeptide", "molecular_form": "helix",
            "molecular_fidelity": "illustrative", "localization": "distributed",
        },
        {
            "id": "acinar", "entity_id": "CELL:ACINAR:PROFILE", "kind": "cell",
            "radius_um": 11.8, "nucleus_radius_um": 3.8, "nucleus_offset_um": [-4.8, 0.0, 0.0],
            "shape": [1.2, 0.92, 0.88], "density": [0.91, 1.0, 0.47, 0.94],
            "membrane_color": "#d49ab5", "nucleus_color": "#674d78",
            "cargo_color": "#f0a2bd", "molecule_color": "#ee86ad",
            "cargo_name": "apical zymogen granules",
            "cellular_summary": "polarized acinar cell · apical zymogen cargo · extensive ER",
            "molecular_name": "digestive-enzyme cargo", "molecular_form": "globular",
            "molecular_fidelity": "illustrative", "localization": "apical",
        },
        {
            "id": "adipocyte", "entity_id": "CELL:ADIPOCYTE:PROFILE", "kind": "cell",
            "radius_um": 13.4, "nucleus_radius_um": 3.0, "nucleus_offset_um": [-10.0, 0.0, 0.0],
            "shape": [1.08, 1.02, 1.06], "density": [0.04, 0.5, 0.42, 0.52],
            "membrane_color": "#e4d8aa", "nucleus_color": "#725d78",
            "cargo_color": "#e7c95d", "molecule_color": "#f0d76f",
            "cargo_name": "neutral-lipid droplet / adipokine cargo",
            "cellular_summary": "dominant lipid droplet · peripheral nucleus · adipokine profile",
            "molecular_name": "phospholipid / adipokine ensemble", "molecular_form": "lipid",
            "molecular_fidelity": "illustrative", "localization": "peripheral",
        },
        {
            "id": "immune", "entity_id": "CELL:IMMUNE:PROFILE", "kind": "cell",
            "radius_um": 7.4, "nucleus_radius_um": 3.6, "nucleus_offset_um": [0.5, 0.0, 0.0],
            "shape": [0.87, 0.96, 0.9], "density": [0.34, 0.78, 0.73, 0.7],
            "membrane_color": "#8cdaa0", "nucleus_color": "#4d6978",
            "cargo_color": "#7ad89c", "molecule_color": "#67d7ad",
            "cargo_name": "lysosomal / cytokine granules",
            "cellular_summary": "lobed immune cell · lysosomal granules · cytokine cargo",
            "molecular_name": "cytokine / lysosomal peptide cargo", "molecular_form": "cytokine",
            "molecular_fidelity": "illustrative", "localization": "heterogeneous",
        },
        {
            "id": "vessel", "entity_id": "VESSEL:ENDOTHELIUM:PROFILE", "kind": "vessel",
            "radius_um": 4.2, "nucleus_radius_um": 2.2, "nucleus_offset_um": [3.6, 0.0, 0.0],
            "shape": [0.42, 1.2, 0.42], "density": [0.13, 0.46, 0.82, 0.86],
            "membrane_color": "#d45b78", "nucleus_color": "#725589",
            "cargo_color": "#e38ca3", "molecule_color": "#79ced6",
            "cargo_name": "Weibel-Palade bodies / plasma solutes",
            "cellular_summary": "endothelial wall · blood plasma · erythrocytes · perivascular cargo",
            "molecular_name": "endothelial membrane / vWF / plasma solutes",
            "molecular_form": "vascular", "molecular_fidelity": "illustrative",
            "localization": "endothelial_wall",
        },
    ]
    names = ("granule", "mitochondrion", "receptor", "protein")
    for context in contexts:
        context["counts"] = {
            name: max(1, min(limits[name], round(limits[name] * fraction)))
            for name, fraction in zip(names, context.pop("density"), strict=True)
        }
        context["fidelity"] = "illustrative"
        context["descriptor_profile_id"] = context["id"]
    return contexts


def cellular_scene(profile: dict[str, Any], seed: int) -> dict[str, Any]:
    rng = np.random.default_rng(seed + 1)
    granules = bounded_positions(int(profile["granules"]), 8.6, rng)
    mitochondria = bounded_positions(int(profile["mitochondria"]), 7.8, rng)
    receptor_count = int(profile["surface_receptors"])
    receptor_positions = rng.normal(size=(receptor_count, 3))
    receptor_positions /= np.linalg.norm(receptor_positions, axis=1, keepdims=True)
    receptor_positions *= rng.uniform(9.0, 9.5, size=(receptor_count, 1))
    proteins = bounded_positions(int(profile["protein_instances"]), 7.9, rng)
    fiber_count = 128
    fiber_starts = rng.normal(size=(fiber_count, 3))
    fiber_starts /= np.linalg.norm(fiber_starts, axis=1, keepdims=True)
    fiber_ends = rng.normal(size=(fiber_count, 3))
    fiber_ends /= np.linalg.norm(fiber_ends, axis=1, keepdims=True)
    fibers = np.concatenate((fiber_starts * 1.8, fiber_ends * 9.0), axis=1)
    return {
        "schema": "sema.biological-cell-instances/v1",
        "entity_id": "CELL:BETA:0001",
        "geometry_origin": "simulated",
        "geometry_fidelity": "derived_unvalidated",
        "scientific_validated": False,
        "radius_um": 10.0,
        "nucleus_radius_um": 4.1,
        "granules": encoded_array(granules, "<f4", 3),
        "granule_states": encoded_array(rng.integers(0, 4, len(granules)), "u1", 1),
        "mitochondria": encoded_array(mitochondria, "<f4", 3),
        "receptors": encoded_array(receptor_positions, "<f4", 3),
        "proteins": encoded_array(proteins, "<f4", 3),
        "cytoskeleton_edges": encoded_array(fibers, "<f4", 6),
        "contexts": cellular_context_profiles(profile),
    }


def insulin_scene(profile: dict[str, Any]) -> dict[str, Any]:
    path, payload = confined_file(profile["insulin_structure_path"], PROJECT_ROOT, 1_048_576)
    source_sha256 = hashlib.sha256(payload).hexdigest()
    if source_sha256 != profile["insulin_structure_sha256"]:
        raise ValueError("SceneInputInvalid: insulin structure digest differs")
    pdb = PDBFile(str(path))
    positions = np.asarray(pdb.getPositions(asNumpy=True).value_in_unit(unit.angstrom), dtype=np.float32)
    positions -= positions.mean(axis=0)
    atoms = list(pdb.topology.atoms())
    bonds = np.asarray([(bond[0].index, bond[1].index) for bond in pdb.topology.bonds()], dtype=np.uint16)
    elements = np.asarray([atom.element.atomic_number if atom.element else 0 for atom in atoms], dtype=np.uint8)
    labels = [
        f"{atom.residue.chain.id}:{atom.residue.id}:{atom.residue.name}:{atom.name}"
        for atom in atoms
    ]
    return {
        "schema": "sema.insulin-structure-instances/v1",
        "entity_id": "PROTEIN:INSULIN:6S34",
        "pdb_id": "6S34",
        "assembly": 1,
        "geometry_origin": "reconstructed",
        "fidelity": "canonical",
        "source_sha256": source_sha256,
        "default_atom_index": int(np.argmin(np.linalg.norm(positions, axis=1))),
        "positions_angstrom": encoded_array(positions, "<f4", 3),
        "atomic_numbers": encoded_array(elements, "u1", 1),
        "bonds": encoded_array(bonds, "<u2", 2),
        "labels": labels,
    }


def detail_bindings(
    contexts: list[dict[str, Any]],
    molecular: dict[str, Any],
    molecular_library: dict[str, Any],
) -> list[dict[str, Any]]:
    bindings = []
    entries = {entry["key"]: entry for entry in molecular_library["entries"]}
    source_bindings = molecular_library["bindings"]
    for context in contexts:
        context_id = context["id"]
        bindings.append({
            "id": f"{context_id}-to-cellular-detail-v3",
            "parent_scale": "tissue",
            "parent_selector": f"type={context_id}",
            "child_scale": "cellular",
            "child_model_id": context["entity_id"],
            "default_child_kind": "protein",
            "default_child_index": 0,
            "binding": f"profile-bound {context_id} cellular anatomy",
            "fidelity": "illustrative",
            "evidence_ids": [context["descriptor_profile_id"]],
        })
        for profile in PHYSICAL_OBJECT_PROFILES:
            binding_name = context_id if profile["source_binding"] == "context" else profile["source_binding"]
            source = entries[source_bindings[binding_name]] if binding_name else None
            bindings.append({
                "id": f"{context_id}-{profile['kind']}-to-molecular-detail-v3",
                "parent_scale": "cellular",
                "parent_selector": f"context={context_id};kind={profile['kind']}",
                "child_scale": "molecular",
                "child_model_id": f"MOLECULAR:{source['key'].upper()}:SOURCE" if source else f"MOLECULAR:{context_id.upper()}:{profile['kind'].upper()}:PROFILE",
                "default_child_kind": "source-atom" if source else "profile-atom",
                "default_child_index": molecular["default_atom_index"] if source and source["key"] == "insulin" else 0,
                "binding": f"{profile['label']} with digest-bound {source['label']} constituent" if source else f"{profile['label']} object-specific procedural molecular assembly",
                "fidelity": "derived_unvalidated",
                "evidence_ids": [source["source"]["sha256"]] if source else [context["descriptor_profile_id"]],
            })
        bindings.append({
            "id": f"{context_id}-atom-to-neighborhood-detail-v3",
            "parent_scale": "molecular",
            "parent_selector": f"context={context_id};kind=atom",
            "child_scale": "atomic",
            "child_model_id": "NEIGHBORHOOD:SELECTED-OBJECT",
            "default_child_kind": "atomic-neighborhood",
            "default_child_index": 0,
            "binding": "selected source or derived profile atom and bonded-neighborhood subset",
            "fidelity": "derived_unvalidated",
            "evidence_ids": [context["descriptor_profile_id"]],
        })
    return bindings


def multiscale_scene(config: dict[str, Any]) -> dict[str, Any]:
    profile = config["scene"]
    seed = int(config["simulation"]["random_seed"])
    _, library_payload = confined_file(profile["molecular_library_manifest_path"], PROJECT_ROOT, 1_048_576)
    library_sha256 = hashlib.sha256(library_payload).hexdigest()
    if library_sha256 != profile["molecular_library_manifest_sha256"]:
        raise ValueError("SceneInputInvalid: molecular structure manifest digest differs")
    molecular_library = json.loads(library_payload)
    if molecular_library.get("schema") != "sema.molecular-structure-library/v1":
        raise ValueError("SceneInputInvalid: molecular structure manifest schema differs")
    if len(molecular_library.get("entries", [])) != 10 or len(molecular_library.get("bindings", {})) != 10:
        raise ValueError("SceneInputInvalid: molecular structure manifest is incomplete")
    for entry in molecular_library["entries"]:
        _, model_payload = confined_file("viewer/public" + entry["path"], PROJECT_ROOT, 4_194_304)
        if len(model_payload) != entry["bytes"] or hashlib.sha256(model_payload).hexdigest() != entry["sha256"]:
            raise ValueError(f"SceneInputInvalid: compiled molecular asset {entry['pdb_id']} differs")
        model = json.loads(model_payload)
        if model.get("schema") != "sema.molecular-structure/v1" or model.get("source_sha256") != entry["source"]["sha256"]:
            raise ValueError(f"SceneInputInvalid: compiled molecular asset {entry['pdb_id']} provenance differs")
        _, source_payload = confined_file("viewer/public" + entry["source"]["path"], PROJECT_ROOT, 4_194_304)
        if len(source_payload) != entry["source"]["bytes"] or hashlib.sha256(source_payload).hexdigest() != entry["source"]["sha256"]:
            raise ValueError(f"SceneInputInvalid: source molecular asset {entry['pdb_id']} differs")
    molecular_library["manifest_sha256"] = library_sha256
    scenarios = []
    for scenario in config["scenario"]:
        record = dict(scenario)
        record["equation"] = "Topp glucose-insulin-beta ODE + bounded immune/graft extension"
        record["dynamics_fidelity"] = "mechanistic_unvalidated"
        record["fidelity"] = "illustrative"
        record["program_operations"] = [
            {"kind": "set_signal", "name": "glucose", "value": scenario["glucose_millimolar"]},
            {"kind": "set_signal", "name": "oxygen", "value": scenario["oxygen_kilopascal"]},
            {"kind": "set_signal", "name": "cytokine", "value": scenario["cytokine_fraction"]},
            {"kind": "set_signal", "name": "meal_intensity", "value": scenario["meal_intensity"]},
            {"kind": "set_signal", "name": "exercise_intensity", "value": scenario["exercise_intensity"]},
            {"kind": "set_signal", "name": "exogenous_insulin_micro_u_ml_day", "value": scenario["exogenous_insulin_micro_u_ml_day"]},
            {"kind": "set_signal", "name": "immune_shielding", "value": scenario["immune_shielding"]},
            {"kind": "set_signal", "name": "graft_target_mg", "value": scenario["graft_target_mg"]},
            {"kind": "set_signal", "name": "physiology_seconds_per_real_second", "value": scenario["physiology_seconds_per_real_second"]},
            {"kind": "set_parameter", "name": "insulin_sensitivity_ml_micro_u_day", "value": scenario["insulin_sensitivity_ml_micro_u_day"]},
        ]
        scenarios.append(record)
    molecular = insulin_scene(profile)
    cellular = cellular_scene(profile, seed)
    return {
        "schema": "sema.biological-scene-model/v1",
        "coordinate_unit": profile["coordinate_unit"],
        "field_of_view": {
            "minimum_um": 0.001,
            "maximum_um": 1000.0,
            "levels": [
                {"id": "atomic", "minimum_um": 0.001, "maximum_um": 0.01, "update_hz": 60},
                {"id": "molecular", "minimum_um": 0.01, "maximum_um": 1.0, "update_hz": 60},
                {"id": "cellular", "minimum_um": 1.0, "maximum_um": 100.0, "update_hz": 30},
                {"id": "tissue", "minimum_um": 100.0, "maximum_um": 1000.0, "update_hz": 10},
            ],
            "propagation": "selected descendants receive detail; ancestors retain aggregate state",
        },
        "detail_bindings": detail_bindings(cellular["contexts"], molecular, molecular_library),
        "physical_objects": {
            "schema": "sema.cellular-physical-object-profiles/v1",
            "fidelity": "derived_unvalidated",
            "scientific_validated": False,
            "profiles": [dict(profile) for profile in PHYSICAL_OBJECT_PROFILES],
        },
        "molecular_library": molecular_library,
        "coupling": {
            "schema": "sema.multiscale-coupling/v1",
            "fidelity": "illustrative",
            "parameters": {
                "structural_edit_budget": 16.0,
                "damage_coefficient": 2.5,
                "strain_coefficient": 0.35,
                "secretion_floor": 0.15,
                "tissue_floor": 0.4,
            },
            "edges": [
                {
                    "id": "molecular-integrity-to-secretion-v1",
                    "source_scale": "molecular",
                    "target_scale": "cellular",
                    "source_observable": "active_topology_and_rmsd",
                    "target_observable": "insulin_secretion_capacity",
                    "coupling_expression": "exp(-2.5 * edited_bond_fraction - 0.35 * normalized_rmsd)",
                    "unit_symbol": "fraction",
                    "maximum_error": 1.0,
                    "evidence_ids": [],
                    "validated": False,
                },
                {
                    "id": "secretion-to-tissue-response-v1",
                    "source_scale": "cellular",
                    "target_scale": "tissue",
                    "source_observable": "insulin_secretion_capacity",
                    "target_observable": "beta_response",
                    "coupling_expression": "0.4 + 0.6 * secretion_capacity",
                    "unit_symbol": "fraction",
                    "maximum_error": 1.0,
                    "evidence_ids": [],
                    "validated": False,
                },
            ],
            "claim_policy": "illustrative feedback only; block scientific claims until each edge has condition-matched evidence",
        },
        "scientific_compute": {
            "default_reaction_policy": "blocked",
            "profiles": [
                {
                    "id": "openmm-8.5-amber19-tip3pfb",
                    "method": "classical_fixed_topology",
                    "scope_id": "ala2_explicit_v1",
                    "elements": ["H", "C", "N", "O"],
                    "properties": ["energy", "force", "trajectory"],
                    "minimum_atoms": 1,
                    "maximum_atoms": 1000000,
                    "conditions": ["Amber19", "TIP3P-FB", "fixed_topology"],
                    "uncertainty_policy": "platform-calibrated deterministic parity tolerances",
                    "supports_topology_change": False,
                    "scope": "ala2_explicit_v1 only",
                    "qualified": True,
                },
                {
                    "id": "mace_off23_large_spice_holdout_v1",
                    "method": "learned_potential",
                    "scope_id": "MACE_OFF23_SPICE_neutral_organic",
                    "properties": ["energy", "force", "uncertainty"],
                    "elements": ["H", "C", "N", "O", "P", "S", "F", "Cl", "Br", "I"],
                    "minimum_atoms": 1,
                    "maximum_atoms": 128,
                    "conditions": ["neutral", "closed_shell", "omegaB97M-D3(BJ)/def2-TZVPPD"],
                    "uncertainty_policy": "calibrated conformal ensemble disagreement",
                    "supports_topology_change": False,
                    "scope": "neutral closed-shell organic holdout; reactions excluded",
                    "qualified": True,
                },
                {
                    "id": "h2_sto3g_point_charge_multicode_v1",
                    "method": "qmmm",
                    "scope_id": "H2_RHF_STO-3G_bond_coordinate",
                    "properties": ["energy", "force", "reaction_coordinate"],
                    "elements": ["H"],
                    "minimum_atoms": 2,
                    "maximum_atoms": 2,
                    "conditions": ["RHF", "STO-3G", "gas_phase"],
                    "uncertainty_policy": "per-property thresholds from qmmm_multicode.toml",
                    "supports_topology_change": False,
                    "scope": "H2/STO-3G energy and gradient profile; topology reactions excluded",
                    "qualified": True,
                },
                {
                    "id": "lammps-reaxff",
                    "method": "reactive_force_field",
                    "scope_id": "unconfigured_reaxff",
                    "properties": ["bond_order", "charge", "energy", "force", "reaction_event"],
                    "elements": [],
                    "minimum_atoms": 2,
                    "maximum_atoms": 1000000,
                    "conditions": ["system_parameter_file_required", "charge_equilibration_profile_required"],
                    "uncertainty_policy": "requires system-specific validation and uncertainty thresholds",
                    "supports_topology_change": True,
                    "scope": "requires a system-specific parameter file and charge-equilibration profile",
                    "qualified": False,
                },
            ],
        },
        "budgets": {
            "max_visible_instances": int(profile["max_visible_instances"]),
            "max_atomic_instances": 4096,
            "max_gpu_upload_bytes_per_frame": 262144,
            "max_projection_latency_ms": 8.0,
        },
        "focus_path": [
            "TISSUE:PANCREAS:SIMULATED",
            "ISLET:01",
            "CELL:BETA:0001",
            "GRANULE:0001",
            "PROTEIN:INSULIN:6S34",
        ],
        "references": [
            {
                "id": "topp-2000-glucose-insulin-beta",
                "pmid": "11013117",
                "url": "https://models.cellml.org/exposure/a7154c15fe077d01f7bab9363c78e297/topp_promislow_devries_miura_finegood_2000.cellml/view",
                "use": "published glucose, insulin, and beta-cell mass equations and units",
            },
            {
                "id": "oresic-2012-metabolic-autoimmune",
                "doi": "10.1371/journal.pone.0051909",
                "url": "https://pmc.ncbi.nlm.nih.gov/articles/PMC3522595/",
                "use": "immune activation, cytokine, regulatory, and beta-cell death coupling structure",
            },
            {
                "id": "hoang-2014-human-islet-architecture",
                "doi": "10.1371/journal.pone.0110384",
                "use": "human endocrine-cell intermixing and vascular context",
            },
            {
                "id": "pnas-islet-morphometry",
                "pmid": "21880708",
                "use": "human islet mass, size distribution, and architecture",
            },
            {
                "id": "pancreatic-islets-cc0",
                "url": "https://github.com/nihcompmed/Pancreatic-Islets",
                "license": "CC0-1.0",
                "use": "open spatial-cell coordinate reference; geometry here remains simulated",
            },
            {
                "id": "ray-casted-instancing",
                "doi": "10.1111/cgf.12104",
                "use": "GPU instancing strategy for whole-cell rendering",
            },
            {
                "id": "openmm-custom-forces",
                "url": "https://docs.openmm.org/latest/userguide/theory/03_custom_forces.html",
                "use": "fixed-particle custom energy terms; not evidence for arbitrary reactions",
            },
            {
                "id": "lammps-reaxff",
                "url": "https://docs.lammps.org/pair_reaxff.html",
                "use": "distance-dependent reactive bond order with system-specific parameterization and charge equilibration",
            },
            {
                "id": "mace-foundation-models",
                "url": "https://mace-docs.readthedocs.io/en/latest/guide/foundation_models.html",
                "use": "declared MACE-OFF element, training, theory, and neutral-organic scope",
            },
            {
                "id": "readdy2",
                "doi": "10.1371/journal.pcbi.1006830",
                "use": "particle interaction reaction-diffusion bridge",
            },
            {
                "id": "physicell-biofvm",
                "doi": "10.1371/journal.pcbi.1005991",
                "use": "cell mechanics coupled to secretion, uptake, diffusion, and decay",
            },
        ],
        "scenarios": scenarios,
        "tissue": tissue_scene(profile, seed),
        "cellular": cellular,
        "molecular": molecular,
    }


def grid(dimensions: list[int]) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    width, height, depth = dimensions
    z, y, x = np.indices((depth, height, width), dtype=np.float32)
    return (
        (x + 0.5) * (2.0 / width) - 1.0,
        (y + 0.5) * (2.0 / height) - 1.0,
        (z + 0.5) * (2.0 / depth) - 1.0,
    )


def frame_record(
    labels: np.ndarray,
    signal: np.ndarray,
    index: int,
    time_s: float,
    segment_count: int,
    max_rle_bytes: int,
) -> dict[str, Any]:
    labels = np.ascontiguousarray(labels, dtype=np.uint8)
    signal = np.ascontiguousarray(signal, dtype=np.uint8)
    label_bytes = labels.tobytes()
    signal_bytes = signal.tobytes()
    occupied = labels > 0
    counts = np.bincount(labels.reshape(-1), minlength=segment_count + 1)[1:].tolist()
    return {
        "index": index,
        "time_s": time_s,
        "labels_rle_base64": encode_rle(labels, max_rle_bytes),
        "signal_rle_base64": encode_rle(signal, max_rle_bytes),
        "labels_sha256": hashlib.sha256(label_bytes).hexdigest(),
        "signal_sha256": hashlib.sha256(signal_bytes).hexdigest(),
        "volume_sha256": hashlib.sha256(label_bytes + signal_bytes).hexdigest(),
        "occupied_voxels": int(np.count_nonzero(occupied)),
        "signal_mean": float(signal[occupied].mean() / 255.0),
        "segment_voxels": counts,
    }


def cellular_centers(count: int) -> list[tuple[float, float, float]]:
    centers = []
    golden_angle = math.pi * (3.0 - math.sqrt(5.0))
    for index in range(count):
        fraction = (index + 0.5) / count
        radius = 0.56 * math.sqrt(fraction)
        angle = index * golden_angle
        height = 0.58 * (2.0 * ((index * 7) % count) / max(1, count - 1) - 1.0)
        centers.append((radius * math.cos(angle), height, radius * math.sin(angle)))
    return centers


def cellular_volume(config: dict[str, Any], source: dict[str, Any]) -> dict[str, Any]:
    profile = config["cellular"]
    simulation = config["simulation"]
    validation = config["validation"]
    dimensions = [int(value) for value in profile["dimensions"]]
    x, y, z = grid(dimensions)
    segment_count = int(profile["cell_segments"])
    radius = float(profile["cell_radius_fraction"])
    motion = float(profile["motion_fraction"])
    amplitude = float(profile["signal_amplitude"])
    centers = cellular_centers(segment_count)
    frames = []
    total_units = source["observed_monomer_micromolar"] + 2.0 * source["observed_dimer_micromolar"]
    dimer_fraction = 2.0 * source["observed_dimer_micromolar"] / total_units
    for frame_index in range(int(simulation["frames"])):
        phase = 2.0 * math.pi * frame_index / int(simulation["frames"])
        labels = np.zeros(x.shape, dtype=np.uint8)
        nearest = np.full(x.shape, np.inf, dtype=np.float32)
        for cell_index, center in enumerate(centers):
            cell_phase = phase + cell_index * 0.73
            cx = center[0] + motion * math.sin(cell_phase)
            cy = center[1] + motion * math.cos(cell_phase * 0.83)
            cz = center[2] + motion * math.sin(cell_phase * 1.17)
            distance = (x - cx) ** 2 + (y - cy) ** 2 + (z - cz) ** 2
            mask = (distance <= radius**2) & (distance < nearest)
            labels[mask] = cell_index + 1
            nearest[mask] = distance[mask]
        spheroid_radius = np.sqrt(x**2 + (y / 0.9) ** 2 + z**2)
        wave = 0.5 + 0.5 * np.sin(phase - 4.4 * spheroid_radius + 1.8 * x)
        concentration = np.clip(dimer_fraction + amplitude * (wave - 0.5), 0.0, 1.0)
        signal = np.rint(concentration * 255.0).astype(np.uint8)
        signal[labels == 0] = 0
        frames.append(
            frame_record(
                labels,
                signal,
                frame_index,
                frame_index * float(simulation["frame_interval_s"]),
                segment_count,
                int(validation["max_rle_bytes_per_channel"]),
            )
        )
    palette = ("#78bec9", "#5183cd", "#e77467", "#c6a96a", "#8ab3a1", "#a883b8")
    segments = [
        {
            "id": index + 1,
            "entity_id": f"CELL:{index + 1:02d}",
            "name": f"Assay cell {index + 1:02d}",
            "kind": "simulated_cell",
            "color": palette[index % len(palette)],
        }
        for index in range(segment_count)
    ]
    return {
        "schema": "sema.segment-volume/v1",
        "id": "cellular_spheroid_phantom_v1",
        "scale": "cellular",
        "fidelity": "derived_unvalidated",
        "origin": "simulated",
        "scientific_validated": False,
        "model_class": "bounded_reaction_diffusion_assay_phantom",
        "warning": "Simulated assay phantom; modeled geometry is derived and unvalidated, not measured cell morphology",
        "dimensions": dimensions,
        "voxel_size_um": profile["voxel_size_um"],
        "encoding": "rle-u8-v1",
        "signal_name": "normalized insulin dimer occupancy",
        "segments": segments,
        "frames": frames,
    }


def tissue_volume(config: dict[str, Any]) -> dict[str, Any]:
    profile = config["tissue"]
    simulation = config["simulation"]
    validation = config["validation"]
    dimensions = [int(value) for value in profile["dimensions"]]
    x, y, z = grid(dimensions)
    radial = np.sqrt((x / 0.93) ** 2 + (y / 0.72) ** 2 + (z / 0.93) ** 2)
    labels = np.zeros(x.shape, dtype=np.uint8)
    labels[radial < 0.94] = 1
    labels[radial < 0.68] = 2
    channels = (
        ((x + 0.24) ** 2 + (y - 0.08 * np.sin(3.0 * z)) ** 2 < 0.065**2)
        | ((z - 0.29) ** 2 + (y + 0.12) ** 2 < 0.055**2)
    ) & (radial < 0.92)
    labels[channels] = 3
    labels[(radial >= 0.82) & (radial < 0.94)] = 4
    segment_count = 4
    frames = []
    width = float(profile["signal_front_width_fraction"])
    for frame_index in range(int(simulation["frames"])):
        progress = frame_index / max(1, int(simulation["frames"]) - 1)
        front = -0.95 + 1.9 * progress
        perfusion = 1.0 / (1.0 + np.exp((x - front) / width))
        channel_boost = np.exp(-18.0 * ((x + 0.24) ** 2 + y**2))
        pulse = 0.88 + 0.12 * math.sin(2.0 * math.pi * progress)
        concentration = np.clip((0.15 + 0.68 * perfusion + 0.22 * channel_boost) * pulse, 0.0, 1.0)
        signal = np.rint(concentration * 255.0).astype(np.uint8)
        signal[labels == 0] = 0
        frames.append(
            frame_record(
                labels,
                signal,
                frame_index,
                frame_index * float(simulation["frame_interval_s"]),
                segment_count,
                int(validation["max_rle_bytes_per_channel"]),
            )
        )
    segments = [
        {"id": 1, "entity_id": "TISSUE:INTERSTITIUM", "name": "Interstitial matrix", "kind": "matrix", "color": "#4c7380"},
        {"id": 2, "entity_id": "TISSUE:PARENCHYMA", "name": "Cell-dense parenchyma", "kind": "parenchyma", "color": "#cf7568"},
        {"id": 3, "entity_id": "TISSUE:CHANNEL", "name": "Perfusion channel", "kind": "channel", "color": "#78bec9"},
        {"id": 4, "entity_id": "TISSUE:BOUNDARY", "name": "Boundary compartment", "kind": "boundary", "color": "#c6a96a"},
    ]
    return {
        "schema": "sema.segment-volume/v1",
        "id": "tissue_perfusion_phantom_v1",
        "scale": "tissue",
        "fidelity": "derived_unvalidated",
        "origin": "simulated",
        "scientific_validated": False,
        "model_class": "bounded_reaction_diffusion_tissue_phantom",
        "warning": "Simulated tissue phantom; modeled geometry is derived and unvalidated, not patient or microscopy data",
        "dimensions": dimensions,
        "voxel_size_um": profile["voxel_size_um"],
        "encoding": "rle-u8-v1",
        "signal_name": "normalized perfusion occupancy",
        "segments": segments,
        "frames": frames,
    }


def build_volumes(config: dict[str, Any], source: dict[str, Any]) -> dict[str, Any]:
    return {
        "schema": "sema.biological-volume-frames/v2",
        "source": {
            "schema": source["schema"],
            "profile_id": source["profile_id"],
            "result_sha256": source["result_sha256"],
            "artifact_sha256": source["artifact_sha256"],
            "observed_monomer_micromolar": source["observed_monomer_micromolar"],
            "observed_dimer_micromolar": source["observed_dimer_micromolar"],
            "simulated_time_s": source["simulated_time_s"],
        },
        "cellular": cellular_volume(config, source),
        "tissue": tissue_volume(config),
        "scene_model": multiscale_scene(config),
    }


def evaluate_profile(config_path: str) -> tuple[dict[str, Any], dict[str, Any]]:
    config, config_payload, source, source_artifact_sha256 = load_profile(config_path)
    source["artifact_sha256"] = source_artifact_sha256
    validation = config["validation"]
    frame_count = int(config["simulation"]["frames"])
    if frame_count < 2 or frame_count > int(validation["max_frames"]):
        raise ValueError("VolumeConfigInvalid: frame count exceeds contract")
    for scale in ("cellular", "tissue"):
        dimensions = [int(value) for value in config[scale]["dimensions"]]
        if len(dimensions) != 3 or min(dimensions) < 4 or math.prod(dimensions) > int(validation["max_voxels_per_frame"]):
            raise ValueError(f"VolumeConfigInvalid: {scale} dimensions exceed contract")
    volumes = build_volumes(config, source)
    volume_payload = json.dumps(volumes, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()
    repeated_sha256 = sema_canonical_sha256(build_volumes(config, source))
    volume_sha256 = hashlib.sha256(volume_payload).hexdigest()
    cellular = volumes["cellular"]
    tissue = volumes["tissue"]
    scene_model = volumes["scene_model"]
    scene_instances = scene_model["tissue"]["cell_count"]
    insulin_atoms = scene_model["molecular"]["positions_angstrom"]["items"]
    scenario_count = len(scene_model["scenarios"])
    scene_pass = (
        scene_instances <= scene_model["budgets"]["max_visible_instances"]
        and insulin_atoms <= scene_model["budgets"]["max_atomic_instances"]
        and scenario_count > 0
    )
    cellular_occupied = min(frame["occupied_voxels"] for frame in cellular["frames"])
    tissue_occupied = min(frame["occupied_voxels"] for frame in tissue["frames"])
    temporal_pass = (
        len({frame["volume_sha256"] for frame in cellular["frames"]}) == frame_count
        and len({frame["signal_sha256"] for frame in tissue["frames"]}) == frame_count
    )
    deterministic_pass = volume_sha256 == repeated_sha256
    source_binding_pass = (
        source["result_sha256"] == config["source"]["result_sha256"]
        and source_artifact_sha256 == config["source"]["artifact_sha256"]
    )
    phase10_technical_pass = (
        deterministic_pass
        and source_binding_pass
        and temporal_pass
        and cellular_occupied / math.prod(cellular["dimensions"])
        >= float(validation["min_cellular_occupied_fraction"])
        and tissue_occupied / math.prod(tissue["dimensions"])
        >= float(validation["min_tissue_occupied_fraction"])
        and scene_pass
    )
    result = {
        "schema": "sema.biological-volume-result/v1",
        "profile_id": config["id"],
        "config_sha256": hashlib.sha256(config_payload).hexdigest(),
        "source_result_sha256": source["result_sha256"],
        "source_artifact_sha256": source_artifact_sha256,
        "frames": frame_count,
        "frame_interval_s": float(config["simulation"]["frame_interval_s"]),
        "cellular_voxels": math.prod(cellular["dimensions"]),
        "tissue_voxels": math.prod(tissue["dimensions"]),
        "cellular_segments": len(cellular["segments"]),
        "tissue_segments": len(tissue["segments"]),
        "scene_instances": scene_instances,
        "insulin_atoms": insulin_atoms,
        "scenario_count": scenario_count,
        "volume_payload_sha256": volume_sha256,
        "volume_payload_bytes": len(volume_payload),
        "deterministic_pass": deterministic_pass,
        "source_binding_pass": source_binding_pass,
        "temporal_pass": temporal_pass,
        "phase10_technical_pass": phase10_technical_pass,
        "scientific_validated": False,
        "evidence_class": "bounded_simulated_volume" if phase10_technical_pass else "failed_simulated_volume",
        "volumes": volumes,
    }
    result["result_sha256"] = sema_canonical_sha256(result)
    return result, validation


def run_profile(config_path: str, output_path: str) -> dict[str, Any]:
    result, validation = evaluate_profile(config_path)
    output = confined_output(output_path)
    output.parent.mkdir(parents=True, exist_ok=True)
    payload = (json.dumps(result, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n").encode()
    if len(payload) > int(validation["max_output_bytes"]):
        raise ValueError("ResourceLimit: volume result exceeds output contract")
    temporary = output.with_suffix(".json.tmp")
    temporary.write_bytes(payload)
    temporary.replace(output)
    digest_path = Path(str(output) + ".sha256")
    digest_temporary = Path(str(digest_path) + ".tmp")
    digest_temporary.write_text(f"{hashlib.sha256(payload).hexdigest()}  {output.name}\n")
    digest_temporary.replace(digest_path)
    summary = {field: result[field] for field in SUMMARY_FIELDS}
    summary["result_path"] = str(output)
    return summary


if __name__ == "__main__":
    print(json.dumps(run_profile("volume.toml", "runs/volumes/cellular-tissue.json"), sort_keys=True))
