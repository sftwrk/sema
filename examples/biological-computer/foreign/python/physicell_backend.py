from __future__ import annotations

import hashlib
import json
import os
import platform
import shutil
import struct
import sys
import tempfile
import time
import tomllib
import xml.etree.ElementTree as ET
from pathlib import Path
from statistics import fmean, pstdev
from typing import Any
from xml.sax.saxutils import escape

from physicell_fetch import (
    PROJECT_ROOT,
    OwnedProcessFailure,
    OwnedProcessOutputOverflow,
    OwnedProcessTimeout,
    PhysiCellAssetCorrupt,
    PhysiCellAssetMissing,
    PhysiCellProvenanceMismatch,
    PhysiCellWrongArchitecture,
    atomic_write,
    canonical_json,
    confined_cache,
    confined_relative,
    digest_file,
    project_relative,
    run_owned_process,
    verify_binary,
)

RUN_ROOT = PROJECT_ROOT / "runs/physicell"


class PhysiCellBackendError(RuntimeError):
    """Base error for bounded PhysiCell execution and evidence parsing."""


class PhysiCellConfigInvalid(PhysiCellBackendError):
    pass


class PhysiCellTimeout(PhysiCellBackendError):
    pass


class PhysiCellOutputOversized(PhysiCellBackendError):
    pass


class PhysiCellExecutionFailed(PhysiCellBackendError):
    pass


class PhysiCellOutputInvalid(PhysiCellBackendError):
    pass


def sha256(payload: bytes) -> str:
    return hashlib.sha256(payload).hexdigest()


def resolved_project_file(raw_path: str, maximum_bytes: int) -> tuple[Path, bytes]:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(PROJECT_ROOT):
        raise PhysiCellConfigInvalid("PhysiCellConfigInvalid: source must stay inside project")
    try:
        payload = path.read_bytes()
    except FileNotFoundError as error:
        raise PhysiCellAssetMissing(f"PhysiCellAssetMissing: {path}") from error
    if len(payload) > maximum_bytes:
        raise PhysiCellOutputOversized(f"PhysiCellOutputOversized: {path.name}")
    return path, payload


def load_profile(config_path: str) -> tuple[dict[str, Any], Path, bytes]:
    path, payload = resolved_project_file(config_path, 1024 * 1024)
    config = tomllib.loads(payload.decode())
    if config.get("schema") != "sema.physicell-profile/v1":
        raise PhysiCellConfigInvalid("PhysiCellConfigInvalid: schema differs")
    return config, path, payload


def confined_output(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(RUN_ROOT.resolve()):
        raise PhysiCellConfigInvalid("PhysiCellConfigInvalid: output must stay inside runs/physicell")
    return path


def verify_phase8(config: dict[str, Any]) -> tuple[dict[str, Any], str]:
    source = config["source"]
    _, payload = resolved_project_file(source["phase8_path"], 1024 * 1024)
    artifact_sha = sha256(payload)
    if artifact_sha != source["phase8_artifact_sha256"]:
        raise PhysiCellConfigInvalid("PhysiCellConfigInvalid: Phase8 artifact digest differs")
    phase8 = json.loads(payload)
    required = {
        "schema": "sema.mesoscopic-result/v1",
        "profile_id": source["phase8_profile_id"],
        "result_sha256": source["phase8_result_sha256"],
        "initial_mass_micromolar": source["phase8_initial_mass_micromolar"],
        "observed_monomer_micromolar": source["phase8_target_monomer_micromolar"],
        "observed_dimer_micromolar": source["phase8_target_dimer_micromolar"],
        "dimer_uncertainty_min_micromolar": source["phase8_lower_dimer_micromolar"],
        "dimer_uncertainty_max_micromolar": source["phase8_upper_dimer_micromolar"],
    }
    if any(phase8.get(key) != value for key, value in required.items()):
        raise PhysiCellConfigInvalid("PhysiCellConfigInvalid: Phase8 concentration contract differs")
    return phase8, artifact_sha


def _unique_object(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for key, value in pairs:
        if key in result:
            raise PhysiCellProvenanceMismatch(
                f"PhysiCellProvenanceMismatch: duplicate manifest field {key!r}"
            )
        result[key] = value
    return result


def read_fetch_manifest(path: Path, maximum_bytes: int) -> tuple[dict[str, Any], str]:
    try:
        payload = path.read_bytes()
    except FileNotFoundError as error:
        raise PhysiCellAssetMissing(
            f"PhysiCellAssetMissing: verified fetch manifest {path}"
        ) from error
    if len(payload) > maximum_bytes:
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: fetch manifest exceeds bound"
        )
    try:
        manifest = json.loads(
            payload,
            object_pairs_hook=_unique_object,
            parse_constant=lambda value: (_ for _ in ()).throw(
                ValueError(f"non-finite JSON value {value}")
            ),
        )
    except (UnicodeDecodeError, json.JSONDecodeError, ValueError) as error:
        raise PhysiCellProvenanceMismatch(
            f"PhysiCellProvenanceMismatch: fetch manifest is invalid: {error}"
        ) from error
    if not isinstance(manifest, dict):
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: fetch manifest must be an object"
        )
    return manifest, sha256(payload)


def validate_fetch_manifest(
    config: dict[str, Any],
    manifest: dict[str, Any],
    cache: Path,
    archive_sha256: str,
    archive_bytes: int,
    binary_evidence: dict[str, Any],
) -> str:
    evidence_sha256 = manifest.get("evidence_sha256")
    evidence = {key: value for key, value in manifest.items() if key != "evidence_sha256"}
    if (
        not isinstance(evidence_sha256, str)
        or len(evidence_sha256) != 64
        or sha256(canonical_json(evidence)) != evidence_sha256
    ):
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: fetch manifest evidence digest differs"
        )
    if config["fetch_manifest"]["remote_verification_required"] is not True:
        raise PhysiCellConfigInvalid(
            "PhysiCellConfigInvalid: remote fetch verification must be required"
        )
    release = config["release"]
    provenance = config["provenance"]
    binary = config["binary"]
    archive = confined_relative(cache, config["cache"]["archive"], "archive path")
    model_directory = confined_relative(
        cache, config["cache"]["model_directory"], "model directory"
    )
    model_binary = confined_relative(
        model_directory, binary["path"], "binary path"
    )
    expected = {
        "schema": config["fetch_manifest"]["schema"],
        "version": release["version"],
        "asset_url": release["url"],
        "asset_sha256": archive_sha256,
        "asset_bytes": archive_bytes,
        "archive_path": project_relative(archive),
        "release_id": release["release_id"],
        "tag_name": release["version"],
        "release_name": release["release_name"],
        "draft": False,
        "prerelease": False,
        "published_at": release["published_at"],
        "asset_id": release["asset_id"],
        "asset_name": release["asset_name"],
        "asset_uploader": release["asset_uploader"],
        "asset_created_at": release["asset_created_at"],
        "tag_ref_api_url": provenance["tag_ref_api_url"],
        "tag_ref_sha": provenance["tag_ref_sha"],
        "tag_ref_type": provenance["tag_ref_type"],
        "tag_dereference_depth": provenance["tag_dereference_depth"],
        "tag_commit": provenance["tag_commit"],
        "tag_commit_verified": True,
        "workflow_url": provenance["workflow_url"],
        "workflow_sha256": provenance["workflow_sha256"],
        "workflow_commit": provenance["tag_commit"],
        "universal_build_recipe_verified": True,
        "asset_ci_attestation_available": False,
        "remote_verified": True,
        "license": provenance["license"],
        "license_verified": True,
        "binary_path": project_relative(model_binary),
        "binary_sha256": binary_evidence["binary_sha256"],
        "binary_bytes": binary_evidence["binary_bytes"],
        "architectures": binary_evidence["architectures"],
        "host_architecture": binary_evidence["host_architecture"],
        "arm64_dependencies": binary_evidence["arm64_dependencies"],
        "architecture_verified": True,
    }
    allowed_states = {
        "archive_state": {"downloaded_verified", "verified_cached"},
        "extract_state": {"extracted_verified", "verified_cached"},
    }
    expected_keys = {*expected, *allowed_states, "evidence_sha256"}
    if set(manifest) != expected_keys:
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: fetch manifest schema fields differ"
        )
    mismatches = [
        key for key, value in expected.items() if manifest.get(key) != value
    ]
    mismatches.extend(
        key for key, states in allowed_states.items() if manifest.get(key) not in states
    )
    if mismatches:
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: fetch manifest identities differ: "
            + ", ".join(sorted(mismatches))
        )
    return evidence_sha256


def verify_archive(config: dict[str, Any], archive: Path) -> tuple[str, int]:
    archive_sha256, archive_bytes = digest_file(
        archive, int(config["limits"]["download_bytes"])
    )
    if (
        archive_sha256 != config["release"]["sha256"]
        or archive_bytes != config["release"]["bytes"]
    ):
        raise PhysiCellAssetCorrupt(
            "PhysiCellAssetCorrupt: release archive differs"
        )
    return archive_sha256, archive_bytes


def xml_profile(
    config: dict[str, Any],
    folder: Path,
    monomer: float,
    dimer: float,
    coupled: bool,
) -> bytes:
    simulation = config["simulation"]
    cells = int(simulation["coupling_cells"])
    uptake = float(simulation["monomer_uptake_per_min"]) if coupled else 0.0
    export = float(simulation["dimer_net_export_micromolar_micrometer3_per_min"]) if coupled else 0.0
    text = f"""<?xml version="1.0" encoding="UTF-8"?>
<PhysiCell_settings version="1.14.2">
  <domain>
    <x_min>{simulation['x_min']}</x_min><x_max>{simulation['x_max']}</x_max>
    <y_min>{simulation['y_min']}</y_min><y_max>{simulation['y_max']}</y_max>
    <z_min>{simulation['z_min']}</z_min><z_max>{simulation['z_max']}</z_max>
    <dx>{simulation['voxel_size_micrometers']}</dx><dy>{simulation['voxel_size_micrometers']}</dy><dz>{simulation['voxel_size_micrometers']}</dz>
    <use_2D>true</use_2D>
  </domain>
  <overall>
    <max_time units="min">{simulation['max_time_min']}</max_time>
    <time_units>min</time_units><space_units>micron</space_units>
    <dt_diffusion units="min">{simulation['dt_diffusion_min']}</dt_diffusion>
    <dt_mechanics units="min">{simulation['dt_mechanics_min']}</dt_mechanics>
    <dt_phenotype units="min">{simulation['dt_phenotype_min']}</dt_phenotype>
  </overall>
  <parallel><omp_num_threads>{simulation['omp_threads']}</omp_num_threads></parallel>
  <save>
    <folder>{escape(str(folder))}</folder>
    <full_data><interval units="min">{simulation['save_interval_min']}</interval><enable>true</enable></full_data>
    <SVG><interval units="min">{simulation['save_interval_min']}</interval><enable>false</enable><plot_substrate enabled="false" limits="true"><substrate>insulin_monomer</substrate><colormap>YlOrRd</colormap><min_conc>0</min_conc><max_conc>20</max_conc></plot_substrate></SVG>
    <legacy_data><enable>false</enable></legacy_data>
  </save>
  <options>
    <legacy_random_points_on_sphere_in_divide>false</legacy_random_points_on_sphere_in_divide>
    <virtual_wall_at_domain_edge>true</virtual_wall_at_domain_edge>
    <disable_automated_spring_adhesions>false</disable_automated_spring_adhesions>
    <random_seed>{simulation['random_seed']}</random_seed>
  </options>
  <microenvironment_setup>
    <variable name="insulin_monomer" units="micromolar" ID="0">
      <physical_parameter_set><diffusion_coefficient units="micron^2/min">{simulation['monomer_diffusion_micrometers2_per_min']}</diffusion_coefficient><decay_rate units="1/min">{simulation['monomer_decay_per_min']}</decay_rate></physical_parameter_set>
      <initial_condition units="micromolar">{monomer:.17g}</initial_condition>
      <Dirichlet_boundary_condition units="micromolar" enabled="false">{monomer:.17g}</Dirichlet_boundary_condition>
      <Dirichlet_options><boundary_value ID="xmin" enabled="false">0</boundary_value><boundary_value ID="xmax" enabled="false">0</boundary_value><boundary_value ID="ymin" enabled="false">0</boundary_value><boundary_value ID="ymax" enabled="false">0</boundary_value><boundary_value ID="zmin" enabled="false">0</boundary_value><boundary_value ID="zmax" enabled="false">0</boundary_value></Dirichlet_options>
    </variable>
    <variable name="insulin_dimer" units="micromolar" ID="1">
      <physical_parameter_set><diffusion_coefficient units="micron^2/min">{simulation['dimer_diffusion_micrometers2_per_min']}</diffusion_coefficient><decay_rate units="1/min">{simulation['dimer_decay_per_min']}</decay_rate></physical_parameter_set>
      <initial_condition units="micromolar">{dimer:.17g}</initial_condition>
      <Dirichlet_boundary_condition units="micromolar" enabled="false">{dimer:.17g}</Dirichlet_boundary_condition>
      <Dirichlet_options><boundary_value ID="xmin" enabled="false">0</boundary_value><boundary_value ID="xmax" enabled="false">0</boundary_value><boundary_value ID="ymin" enabled="false">0</boundary_value><boundary_value ID="ymax" enabled="false">0</boundary_value><boundary_value ID="zmin" enabled="false">0</boundary_value><boundary_value ID="zmax" enabled="false">0</boundary_value></Dirichlet_options>
    </variable>
    <options><calculate_gradients>true</calculate_gradients><track_internalized_substrates_in_each_agent>true</track_internalized_substrates_in_each_agent></options>
  </microenvironment_setup>
  <cell_definitions>
    <cell_definition name="default" ID="0">
      <phenotype>
        <cycle code="5" name="live"><phase_durations units="min"><duration index="0" fixed_duration="true">1000000</duration></phase_durations></cycle>
        <death><model code="100" name="apoptosis"><death_rate units="1/min">0</death_rate><phase_durations units="min"><duration index="0" fixed_duration="true">516</duration></phase_durations></model><model code="101" name="necrosis"><death_rate units="1/min">0</death_rate><phase_durations units="min"><duration index="0" fixed_duration="true">0</duration><duration index="1" fixed_duration="true">86400</duration></phase_durations></model></death>
        <volume><total units="micron^3">2494</total><fluid_fraction>0.75</fluid_fraction><nuclear units="micron^3">540</nuclear><fluid_change_rate units="1/min">0.05</fluid_change_rate><cytoplasmic_biomass_change_rate units="1/min">0.0045</cytoplasmic_biomass_change_rate><nuclear_biomass_change_rate units="1/min">0.0055</nuclear_biomass_change_rate><calcified_fraction>0</calcified_fraction><calcification_rate units="1/min">0</calcification_rate><relative_rupture_volume>2</relative_rupture_volume></volume>
        <mechanics><cell_cell_adhesion_strength>0</cell_cell_adhesion_strength><cell_cell_repulsion_strength>10</cell_cell_repulsion_strength><relative_maximum_adhesion_distance>1.25</relative_maximum_adhesion_distance><cell_adhesion_affinities><cell_adhesion_affinity name="default">1</cell_adhesion_affinity></cell_adhesion_affinities><options><set_relative_equilibrium_distance enabled="false">1.8</set_relative_equilibrium_distance><set_absolute_equilibrium_distance enabled="false">15.12</set_absolute_equilibrium_distance></options><attachment_elastic_constant>0</attachment_elastic_constant><attachment_rate>0</attachment_rate><detachment_rate>0</detachment_rate><maximum_number_of_attachments>0</maximum_number_of_attachments></mechanics>
        <motility><speed>0</speed><persistence_time>1</persistence_time><migration_bias>0</migration_bias><options><enabled>false</enabled><use_2D>true</use_2D><chemotaxis><enabled>false</enabled><substrate>insulin_monomer</substrate><direction>1</direction></chemotaxis><advanced_chemotaxis><enabled>false</enabled><normalize_each_gradient>false</normalize_each_gradient><chemotactic_sensitivities><chemotactic_sensitivity substrate="insulin_monomer">0</chemotactic_sensitivity><chemotactic_sensitivity substrate="insulin_dimer">0</chemotactic_sensitivity></chemotactic_sensitivities></advanced_chemotaxis></options></motility>
        <secretion>
          <substrate name="insulin_monomer"><secretion_rate units="1/min">0</secretion_rate><secretion_target units="micromolar">0</secretion_target><uptake_rate units="1/min">{uptake}</uptake_rate><net_export_rate units="micromolar*micron^3/min">0</net_export_rate></substrate>
          <substrate name="insulin_dimer"><secretion_rate units="1/min">0</secretion_rate><secretion_target units="micromolar">0</secretion_target><uptake_rate units="1/min">0</uptake_rate><net_export_rate units="micromolar*micron^3/min">{export}</net_export_rate></substrate>
        </secretion>
        <cell_interactions><apoptotic_phagocytosis_rate>0</apoptotic_phagocytosis_rate><necrotic_phagocytosis_rate>0</necrotic_phagocytosis_rate><other_dead_phagocytosis_rate>0</other_dead_phagocytosis_rate><live_phagocytosis_rates><phagocytosis_rate name="default">0</phagocytosis_rate></live_phagocytosis_rates><attack_rates><attack_rate name="default">0</attack_rate></attack_rates><attack_damage_rate>0</attack_damage_rate><attack_duration>0.1</attack_duration><fusion_rates><fusion_rate name="default">0</fusion_rate></fusion_rates></cell_interactions>
        <cell_transformations><transformation_rates><transformation_rate name="default">0</transformation_rate></transformation_rates></cell_transformations>
        <cell_integrity><damage_rate>0</damage_rate><damage_repair_rate>0</damage_repair_rate></cell_integrity>
      </phenotype>
      <custom_data><sample conserved="false" units="dimensionless">1</sample></custom_data>
    </cell_definition>
  </cell_definitions>
  <initial_conditions><cell_positions type="csv" enabled="false"><folder>./config</folder><filename>cells.csv</filename></cell_positions></initial_conditions>
  <cell_rules><rulesets><ruleset protocol="CBHG" version="3.0" format="csv" enabled="false"><folder>./config</folder><filename>cell_rules.csv</filename></ruleset></rulesets><settings /></cell_rules>
  <user_parameters><number_of_cells type="int" units="none">{cells}</number_of_cells></user_parameters>
</PhysiCell_settings>
"""
    return text.encode()


def run_command_bounded(
    arguments: list[str],
    cwd: Path,
    timeout_s: float,
    maximum_capture_bytes: int,
    env: dict[str, str] | None = None,
) -> tuple[bytes, float]:
    try:
        stdout, stderr, returncode, elapsed = run_owned_process(
            arguments,
            timeout_s,
            maximum_capture_bytes,
            cwd=cwd,
            env=env,
        )
    except OwnedProcessTimeout as error:
        raise PhysiCellTimeout(
            f"PhysiCellTimeout: exceeded {timeout_s} seconds"
        ) from error
    except OwnedProcessOutputOverflow as error:
        raise PhysiCellOutputOversized(
            f"PhysiCellOutputOversized: limit {maximum_capture_bytes}"
        ) from error
    except OwnedProcessFailure as error:
        raise PhysiCellExecutionFailed(
            f"PhysiCellExecutionFailed: spawn failed: {error}"
        ) from error
    captured = stdout + stderr
    if returncode != 0:
        raise PhysiCellExecutionFailed(
            f"PhysiCellExecutionFailed: exit {returncode}: {captured.decode(errors='replace')}"
        )
    return captured, elapsed


def run_bounded(
    binary: Path,
    xml_path: Path,
    cwd: Path,
    timeout_s: float,
    maximum_capture_bytes: int,
) -> tuple[bytes, float]:
    return run_command_bounded(
        [str(binary), str(xml_path)],
        cwd,
        timeout_s,
        maximum_capture_bytes,
        {**os.environ, "OMP_NUM_THREADS": "2"},
    )


def matlab_v4_matrix(path: Path, maximum_bytes: int) -> tuple[str, list[list[float]]]:
    payload = path.read_bytes()
    if len(payload) > maximum_bytes:
        raise PhysiCellOutputOversized(f"PhysiCellOutputOversized: {path.name}")
    if len(payload) < 20:
        raise PhysiCellOutputInvalid(f"PhysiCellOutputInvalid: short MAT file {path.name}")
    headers = (("<", struct.unpack_from("<5i", payload, 0)), (">", struct.unpack_from(">5i", payload, 0)))
    endian = ""
    values: tuple[int, ...] = ()
    for candidate_endian, candidate in headers:
        mopt, rows, columns, imaginary, name_length = candidate
        if 0 <= mopt <= 4052 and rows > 0 and columns > 0 and imaginary in (0, 1) and 0 < name_length < 256:
            endian, values = candidate_endian, candidate
            break
    if not endian:
        raise PhysiCellOutputInvalid(f"PhysiCellOutputInvalid: unsupported MAT header {path.name}")
    mopt, rows, columns, imaginary, name_length = values
    data_kind = (mopt // 10) % 10
    formats = {0: "d", 1: "f", 2: "i", 3: "h", 4: "H", 5: "B"}
    if data_kind not in formats or imaginary:
        raise PhysiCellOutputInvalid(f"PhysiCellOutputInvalid: unsupported MAT data {path.name}")
    name_start = 20
    name_end = name_start + name_length
    if name_end > len(payload):
        raise PhysiCellOutputInvalid(f"PhysiCellOutputInvalid: truncated MAT name {path.name}")
    name = payload[name_start:name_end].rstrip(b"\x00").decode()
    count = rows * columns
    item_format = formats[data_kind]
    item_size = struct.calcsize(item_format)
    data_end = name_end + count * item_size
    if data_end != len(payload):
        raise PhysiCellOutputInvalid(f"PhysiCellOutputInvalid: MAT payload length differs {path.name}")
    flat = struct.unpack_from(f"{endian}{count}{item_format}", payload, name_end)
    matrix = [[float(flat[column * rows + row]) for column in range(columns)] for row in range(rows)]
    return name, matrix


def snapshot_metrics(xml_path: Path, maximum_bytes: int) -> dict[str, Any]:
    xml_payload = xml_path.read_bytes()
    if len(xml_payload) > maximum_bytes:
        raise PhysiCellOutputOversized(f"PhysiCellOutputOversized: {xml_path.name}")
    root = ET.fromstring(xml_payload)
    variables = root.findall(".//microenvironment/domain/variables/variable")
    names = [variable.attrib["name"] for variable in variables]
    data_node = root.find(".//microenvironment/domain/data/filename")
    cell_node = root.find(".//cellular_information//simplified_data/filename")
    if (
        names != ["insulin_monomer", "insulin_dimer"]
        or data_node is None
        or not data_node.text
        or cell_node is None
        or not cell_node.text
    ):
        raise PhysiCellOutputInvalid("PhysiCellOutputInvalid: MultiCellDS metadata differs")
    mat_path = xml_path.parent / data_node.text
    matrix_name, matrix = matlab_v4_matrix(mat_path, maximum_bytes)
    if len(matrix) != 4 + len(names) or not matrix[0]:
        raise PhysiCellOutputInvalid("PhysiCellOutputInvalid: BioFVM matrix shape differs")
    volumes = matrix[3]
    total_volume = sum(volumes)
    fields: dict[str, Any] = {}
    for index, name in enumerate(names):
        values = matrix[4 + index]
        mean = sum(
            value * volume for value, volume in zip(values, volumes, strict=True)
        ) / total_volume
        fields[name] = {
            "mean_micromolar": mean,
            "minimum_micromolar": min(values),
            "maximum_micromolar": max(values),
            "spatial_cv": pstdev(values) / abs(fmean(values))
            if fmean(values)
            else 0.0,
            "field_mass_micromolar_micrometer3": sum(
                value * volume for value, volume in zip(values, volumes, strict=True)
            ),
        }
    cell_path = xml_path.parent / cell_node.text
    cell_matrix_name, cell_matrix = matlab_v4_matrix(cell_path, maximum_bytes)
    labels = {
        label.text: (int(label.attrib["index"]), int(label.attrib["size"]))
        for label in root.findall(".//cellular_information//simplified_data/labels/label")
        if label.text
    }
    required_labels = {
        "uptake_rates": (66, 2),
        "net_export_rates": (70, 2),
        "internalized_total_substrates": (72, 2),
    }
    if any(labels.get(key) != value for key, value in required_labels.items()):
        raise PhysiCellOutputInvalid(
            "PhysiCellOutputInvalid: cell substrate labels differ"
        )
    cells = len(cell_matrix[0])
    cell_substrates = {
        "uptake_rates_per_min": cell_matrix[66:68],
        "net_export_rates_micromolar_micrometer3_per_min": cell_matrix[70:72],
        "internalized_total_micromolar_micrometer3": [
            sum(cell_matrix[72]),
            sum(cell_matrix[73]),
        ],
    }
    return {
        "xml_sha256": sha256(xml_payload),
        "xml_bytes": len(xml_payload),
        "mat_sha256": digest_file(mat_path, maximum_bytes)[0],
        "mat_bytes": mat_path.stat().st_size,
        "cell_mat_sha256": digest_file(cell_path, maximum_bytes)[0],
        "cell_mat_bytes": cell_path.stat().st_size,
        "matrix_name": matrix_name,
        "cell_matrix_name": cell_matrix_name,
        "voxels": len(volumes),
        "cells": cells,
        "total_volume_micrometer3": total_volume,
        "substrates": names,
        "fields": fields,
        "cell_substrates": cell_substrates,
    }


def directory_metrics(path: Path, maximum_bytes: int) -> tuple[int, int]:
    files = [item for item in path.rglob("*") if item.is_file()]
    total = sum(item.stat().st_size for item in files)
    if total > maximum_bytes:
        raise PhysiCellOutputOversized(
            f"PhysiCellOutputOversized: run artifacts total {total} bytes, limit {maximum_bytes}"
        )
    return len(files), total


def run_scenario(
    config: dict[str, Any],
    binary: Path,
    work: Path,
    name: str,
    monomer: float,
    dimer: float,
    coupled: bool,
) -> tuple[dict[str, Any], dict[str, Any]]:
    scenario = work / name
    output = scenario / "output"
    output.mkdir(parents=True)
    xml_path = scenario / "PhysiCell_settings.xml"
    atomic_write(xml_path, xml_profile(config, Path("output"), monomer, dimer, coupled))
    captured, elapsed = run_bounded(
        binary,
        xml_path,
        scenario,
        float(config["limits"]["run_timeout_s"]),
        int(config["limits"]["captured_output_bytes"]),
    )
    if b"PhysiCell version 1.14.2" not in captured and b"PhysiCell Version: 1.14.2" not in captured:
        raise PhysiCellOutputInvalid("PhysiCellOutputInvalid: runtime did not identify PhysiCell 1.14.2")
    initial = snapshot_metrics(output / "initial.xml", int(config["limits"]["run_output_bytes"]))
    final = snapshot_metrics(output / "final.xml", int(config["limits"]["run_output_bytes"]))
    file_count, output_bytes = directory_metrics(output, int(config["limits"]["run_output_bytes"]))
    stable = {
        "name": name,
        "coupled": coupled,
        "configured_monomer_micromolar": monomer,
        "configured_dimer_micromolar": dimer,
        "initial": {
            key: initial[key]
            for key in (
                "voxels",
                "cells",
                "total_volume_micrometer3",
                "substrates",
                "fields",
                "cell_substrates",
            )
        },
        "final": {
            key: final[key]
            for key in (
                "voxels",
                "cells",
                "total_volume_micrometer3",
                "substrates",
                "fields",
                "cell_substrates",
            )
        },
    }
    execution = {
        "name": name,
        "wall_runtime_s": elapsed,
        "captured_output_bytes": len(captured),
        "output_files": file_count,
        "output_bytes": output_bytes,
        "initial_xml_sha256": initial["xml_sha256"],
        "initial_mat_sha256": initial["mat_sha256"],
        "initial_cell_mat_sha256": initial["cell_mat_sha256"],
        "final_xml_sha256": final["xml_sha256"],
        "final_mat_sha256": final["mat_sha256"],
        "final_cell_mat_sha256": final["cell_mat_sha256"],
    }
    return stable, execution


def exercise_failures(
    config: dict[str, Any],
    manifest: dict[str, Any],
    cache: Path,
    archive_sha256: str,
    archive_bytes: int,
    binary_evidence: dict[str, Any],
    binary: Path,
    work: Path,
) -> dict[str, bool]:
    failures = work / "failure-fixtures"
    failures.mkdir(parents=True)
    flags = {
        "missing_failure_typed": False,
        "corrupt_failure_typed": False,
        "wrong_arch_failure_typed": False,
        "timeout_failure_typed": False,
        "oversized_output_failure_typed": False,
        "manifest_missing_failure_typed": False,
        "manifest_unverified_failure_typed": False,
        "manifest_tampered_failure_typed": False,
        "corrupt_asset_failure_typed": False,
        "corrupt_binary_failure_typed": False,
        "timeout_descendants_reaped": False,
        "oversized_output_descendants_reaped": False,
    }
    try:
        read_fetch_manifest(
            failures / "missing-manifest.json",
            int(config["fetch_manifest"]["maximum_bytes"]),
        )
    except PhysiCellAssetMissing:
        flags["manifest_missing_failure_typed"] = True
    unverified = dict(manifest)
    for key in (
        "release_id",
        "tag_name",
        "release_name",
        "draft",
        "prerelease",
        "published_at",
        "asset_id",
        "asset_name",
        "asset_bytes",
        "asset_url",
        "asset_uploader",
        "asset_created_at",
        "workflow_url",
        "workflow_sha256",
        "tag_commit",
        "universal_build_recipe_verified",
        "asset_ci_attestation_available",
        "remote_verified",
        "tag_ref_api_url",
        "tag_ref_sha",
        "tag_ref_type",
        "tag_dereference_depth",
        "tag_commit_verified",
        "workflow_commit",
    ):
        unverified.pop(key, None)
    unverified["evidence_sha256"] = sha256(
        canonical_json(
            {key: value for key, value in unverified.items() if key != "evidence_sha256"}
        )
    )
    try:
        validate_fetch_manifest(
            config,
            unverified,
            cache,
            archive_sha256,
            archive_bytes,
            binary_evidence,
        )
    except PhysiCellProvenanceMismatch:
        flags["manifest_unverified_failure_typed"] = True
    tampered = dict(manifest)
    tampered["tag_commit"] = "0" * 40
    tampered["evidence_sha256"] = sha256(
        canonical_json(
            {key: value for key, value in tampered.items() if key != "evidence_sha256"}
        )
    )
    try:
        validate_fetch_manifest(
            config,
            tampered,
            cache,
            archive_sha256,
            archive_bytes,
            binary_evidence,
        )
    except PhysiCellProvenanceMismatch:
        flags["manifest_tampered_failure_typed"] = True
    corrupt_archive = failures / "corrupt-asset.tar.gz"
    corrupt_archive.write_bytes(b"corrupt")
    try:
        verify_archive(config, corrupt_archive)
    except PhysiCellAssetCorrupt:
        flags["corrupt_asset_failure_typed"] = True
    corrupt_archive.unlink()
    try:
        verify_binary(config, failures / "missing-project")
    except PhysiCellAssetMissing:
        flags["missing_failure_typed"] = True
    corrupt = failures / "corrupt-project"
    shutil.copyfile(binary, corrupt)
    with corrupt.open("ab") as stream:
        stream.write(b"corrupt")
    try:
        verify_binary(config, corrupt)
    except PhysiCellAssetCorrupt:
        flags["corrupt_failure_typed"] = True
        flags["corrupt_binary_failure_typed"] = True
    corrupt.unlink()
    wrong = failures / "wrong-arch"
    wrong.write_bytes(b"not-a-mach-o")
    wrong_config = dict(config)
    wrong_config["binary"] = {
        **config["binary"],
        "sha256": sha256(wrong.read_bytes()),
        "bytes": wrong.stat().st_size,
    }
    try:
        verify_binary(wrong_config, wrong)
    except PhysiCellWrongArchitecture:
        flags["wrong_arch_failure_typed"] = True
    wrong.unlink()
    fixture = """
import os
import pathlib
import signal
import sys
import time

pid_file = pathlib.Path(sys.argv[1])
mode = sys.argv[2]
child = os.fork()
if child == 0:
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    pid_file.write_text(str(os.getpid()))
    if mode == "overflow":
        chunk = b"x" * 4096
        while True:
            os.write(1, chunk)
    while True:
        time.sleep(1)
signal.signal(signal.SIGTERM, signal.SIG_IGN)
while not pid_file.exists():
    time.sleep(0.001)
while True:
    time.sleep(1)
"""

    def descendant_gone(pid_file: Path) -> bool:
        try:
            pid = int(pid_file.read_text())
        except (FileNotFoundError, ValueError):
            return False
        deadline = time.monotonic() + 1.0
        while time.monotonic() < deadline:
            try:
                os.kill(pid, 0)
            except ProcessLookupError:
                return True
            time.sleep(0.01)
        return False

    timeout_pid = failures / "timeout-descendant.pid"
    try:
        run_command_bounded(
            [sys.executable, "-c", fixture, str(timeout_pid), "timeout"],
            failures,
            0.2,
            int(config["limits"]["captured_output_bytes"]),
        )
    except PhysiCellTimeout:
        flags["timeout_failure_typed"] = True
        flags["timeout_descendants_reaped"] = descendant_gone(timeout_pid)
    oversized_pid = failures / "oversized-descendant.pid"
    try:
        run_command_bounded(
            [sys.executable, "-c", fixture, str(oversized_pid), "overflow"],
            failures,
            2.0,
            64,
        )
    except PhysiCellOutputOversized:
        flags["oversized_output_failure_typed"] = True
        flags["oversized_output_descendants_reaped"] = descendant_gone(oversized_pid)
    return flags


def evaluate_profile(config_path: str, work: Path) -> tuple[dict[str, Any], dict[str, Any], dict[str, Any]]:
    config, config_file, config_payload = load_profile(config_path)
    cache = confined_cache(config)
    archive = confined_relative(cache, config["cache"]["archive"], "archive path")
    archive_sha, archive_bytes = verify_archive(config, archive)
    model_dir = confined_relative(
        cache, config["cache"]["model_directory"], "model directory"
    )
    binary = confined_relative(model_dir, config["binary"]["path"], "binary path")
    binary_evidence = verify_binary(config, binary)
    manifest_path = confined_relative(
        cache, config["cache"]["manifest"], "manifest path"
    )
    manifest, manifest_sha256 = read_fetch_manifest(
        manifest_path, int(config["fetch_manifest"]["maximum_bytes"])
    )
    fetch_evidence_sha256 = validate_fetch_manifest(
        config,
        manifest,
        cache,
        archive_sha,
        archive_bytes,
        binary_evidence,
    )
    phase8, phase8_artifact_sha = verify_phase8(config)
    source = config["source"]
    scenarios_spec = (
        ("target", source["phase8_target_monomer_micromolar"], source["phase8_target_dimer_micromolar"], False),
        ("uncertainty_lower_dimer", source["phase8_lower_monomer_micromolar"], source["phase8_lower_dimer_micromolar"], False),
        ("uncertainty_upper_dimer", source["phase8_upper_monomer_micromolar"], source["phase8_upper_dimer_micromolar"], False),
        ("cell_coupling", source["phase8_target_monomer_micromolar"], source["phase8_target_dimer_micromolar"], True),
    )
    scenarios: list[dict[str, Any]] = []
    execution: list[dict[str, Any]] = []
    for name, monomer, dimer, coupled in scenarios_spec:
        stable, measured = run_scenario(
            config, binary, work, name, float(monomer), float(dimer), coupled
        )
        scenarios.append(stable)
        execution.append(measured)
    failure_flags = exercise_failures(
        config,
        manifest,
        cache,
        archive_sha,
        archive_bytes,
        binary_evidence,
        binary,
        work,
    )
    by_name = {scenario["name"]: scenario for scenario in scenarios}
    validation = config["validation"]
    baseline_names = ("target", "uncertainty_lower_dimer", "uncertainty_upper_dimer")
    concentration_residual = max(
        abs(by_name[name][snapshot]["fields"][field]["mean_micromolar"] - by_name[name][f"configured_{field.removeprefix('insulin_')}_micromolar"])
        for name in baseline_names
        for snapshot in ("initial", "final")
        for field in ("insulin_monomer", "insulin_dimer")
    )
    uniform_spatial_cv = max(
        by_name[name][snapshot]["fields"][field]["spatial_cv"]
        for name in baseline_names
        for snapshot in ("initial", "final")
        for field in ("insulin_monomer", "insulin_dimer")
    )
    mass_residuals = []
    for name in baseline_names:
        initial = by_name[name]["initial"]["fields"]
        final = by_name[name]["final"]["fields"]
        initial_mass = initial["insulin_monomer"]["field_mass_micromolar_micrometer3"] + 2.0 * initial["insulin_dimer"]["field_mass_micromolar_micrometer3"]
        final_mass = final["insulin_monomer"]["field_mass_micromolar_micrometer3"] + 2.0 * final["insulin_dimer"]["field_mass_micromolar_micrometer3"]
        mass_residuals.append(abs(final_mass - initial_mass) / initial_mass)
    mass_relative_residual = max(mass_residuals)
    coupling = by_name["cell_coupling"]
    coupling_initial = coupling["initial"]["fields"]
    coupling_final = coupling["final"]["fields"]
    monomer_delta = coupling_final["insulin_monomer"]["mean_micromolar"] - coupling_initial["insulin_monomer"]["mean_micromolar"]
    dimer_delta = coupling_final["insulin_dimer"]["mean_micromolar"] - coupling_initial["insulin_dimer"]["mean_micromolar"]
    coupling_spatial_cv = max(
        coupling_final["insulin_monomer"]["spatial_cv"],
        coupling_final["insulin_dimer"]["spatial_cv"],
    )
    volume = coupling["initial"]["total_volume_micrometer3"]
    external_monomer_mass_delta = monomer_delta * volume
    external_dimer_mass_delta = dimer_delta * volume
    initial_internalized = coupling["initial"]["cell_substrates"][
        "internalized_total_micromolar_micrometer3"
    ]
    final_internalized = coupling["final"]["cell_substrates"][
        "internalized_total_micromolar_micrometer3"
    ]
    internalized_monomer_delta = final_internalized[0] - initial_internalized[0]
    internalized_dimer_delta = final_internalized[1] - initial_internalized[1]
    coupled_mass_transfer_relative_residual = max(
        abs(external_monomer_mass_delta + internalized_monomer_delta)
        / abs(external_monomer_mass_delta),
        abs(external_dimer_mass_delta + internalized_dimer_delta)
        / abs(external_dimer_mass_delta),
    )
    final_cell_substrates = coupling["final"]["cell_substrates"]
    configured_rate_pass = (
        final_cell_substrates["uptake_rates_per_min"][0]
        == [float(config["simulation"]["monomer_uptake_per_min"])]
        and final_cell_substrates[
            "net_export_rates_micromolar_micrometer3_per_min"
        ][1]
        == [
            float(
                config["simulation"][
                    "dimer_net_export_micromolar_micrometer3_per_min"
                ]
            )
        ]
    )
    executable_pass = True
    platform_pass = bool(
        binary_evidence["architecture_verified"]
        and binary_evidence["host_architecture"] == "arm64"
        and binary_evidence["arm64_dependencies"] == ["/usr/lib/libSystem.B.dylib"]
    )
    config_pass = concentration_residual <= float(validation["max_initial_concentration_residual_micromolar"])
    field_pass = all(
        scenario["initial"]["substrates"] == ["insulin_monomer", "insulin_dimer"]
        and scenario["final"]["substrates"] == ["insulin_monomer", "insulin_dimer"]
        for scenario in scenarios
    )
    concentration_pass = config_pass and uniform_spatial_cv <= float(validation["max_uniform_spatial_cv"])
    fetch_manifest_pass = True
    mass_pass = (
        mass_relative_residual <= float(validation["max_mass_relative_residual"])
        and coupled_mass_transfer_relative_residual
        <= float(validation["max_mass_relative_residual"])
    )
    uncertainty_transfer_pass = (
        by_name["uncertainty_lower_dimer"]["final"]["fields"]["insulin_dimer"]["mean_micromolar"]
        < by_name["target"]["final"]["fields"]["insulin_dimer"]["mean_micromolar"]
        < by_name["uncertainty_upper_dimer"]["final"]["fields"]["insulin_dimer"]["mean_micromolar"]
    )
    coupling_pass = (
        monomer_delta
        < -float(validation["minimum_coupled_field_delta_micromolar"])
        and dimer_delta
        > float(validation["minimum_coupled_field_delta_micromolar"])
        and coupling_spatial_cv
        > float(validation["minimum_coupled_spatial_cv"])
        and internalized_monomer_delta > 0.0
        and internalized_dimer_delta < 0.0
        and configured_rate_pass
    )
    failures_pass = all(failure_flags.values())
    technical_pass = all(
        (
            executable_pass,
            platform_pass,
            config_pass,
            fetch_manifest_pass,
            field_pass,
            concentration_pass,
            mass_pass,
            uncertainty_transfer_pass,
            coupling_pass,
            failures_pass,
        )
    )
    blockers = [
        "The official prebuilt template contains no custom insulin 2M <-> D reaction implementation.",
        "XML-configured BioFVM substrates evolve independently by diffusion/decay and cell source/sink terms; secretion and uptake do not implement monomer-dimer association or dissociation.",
        "Phase8 association and dissociation rates cannot be mapped to a BioFVM reaction through this stock XML schema without custom C++ and recompilation.",
        "The lower/upper runs transfer digest-bound concentration bounds as inputs; they do not propagate parameter or model-form uncertainty.",
    ]
    guidance = [
        "For insulin 2M <-> D kinetics, build custom C++ from tag 1.14.2, implement and test reaction source terms, then pin the source tree, toolchain, executable digest, and dynamic dependencies.",
        "Preserve the digest-bound Phase8 field names, micromolar units, rate derivation, concentration brackets, and MultiCellDS mass/spatial checks when replacing the stock independent-substrate model.",
        "Keep this prebuilt qualification as executable/platform/XML/BioFVM coupling evidence only; admit target-rate or scientific claims only after custom reaction and uncertainty validation.",
    ]
    stable = {
        "schema": "sema.physicell-result/v1",
        "profile_id": config["id"],
        "config_sha256": sha256(config_payload),
        "config_path": str(config_file.relative_to(PROJECT_ROOT)),
        "phase8_result_sha256": phase8["result_sha256"],
        "phase8_artifact_sha256": phase8_artifact_sha,
        "release_version": config["release"]["version"],
        "release_asset_sha256": archive_sha,
        "release_asset_bytes": archive_bytes,
        "release_asset_id": config["release"]["asset_id"],
        "tag_commit": config["provenance"]["tag_commit"],
        "tag_ref_sha": manifest["tag_ref_sha"],
        "tag_commit_verified": manifest["tag_commit_verified"],
        "license": config["provenance"]["license"],
        "workflow_sha256": config["provenance"]["workflow_sha256"],
        "fetch_manifest_schema": manifest["schema"],
        "fetch_manifest_path": project_relative(manifest_path),
        "fetch_manifest_sha256": manifest_sha256,
        "fetch_evidence_sha256": fetch_evidence_sha256,
        "fetch_remote_verified": manifest["remote_verified"],
        "fetch_manifest_pass": fetch_manifest_pass,
        "binary_sha256": binary_evidence["binary_sha256"],
        "binary_bytes": binary_evidence["binary_bytes"],
        "binary_architectures": binary_evidence["architectures"],
        "host_architecture": platform.machine(),
        "arm64_dependencies": binary_evidence["arm64_dependencies"],
        "initial_concentration_residual_micromolar": concentration_residual,
        "uniform_spatial_cv": uniform_spatial_cv,
        "mass_relative_residual": mass_relative_residual,
        "coupled_monomer_mean_delta_micromolar": monomer_delta,
        "coupled_dimer_mean_delta_micromolar": dimer_delta,
        "coupled_spatial_cv": coupling_spatial_cv,
        "coupled_external_monomer_mass_delta_micromolar_micrometer3": external_monomer_mass_delta,
        "coupled_internalized_monomer_delta_micromolar_micrometer3": internalized_monomer_delta,
        "coupled_external_dimer_mass_delta_micromolar_micrometer3": external_dimer_mass_delta,
        "coupled_internalized_dimer_delta_micromolar_micrometer3": internalized_dimer_delta,
        "coupled_mass_transfer_relative_residual": coupled_mass_transfer_relative_residual,
        "executable_pass": executable_pass,
        "platform_pass": platform_pass,
        "config_xml_field_coupling_pass": config_pass,
        "field_output_pass": field_pass,
        "concentration_transfer_pass": concentration_pass,
        "spatial_transfer_pass": coupling_spatial_cv > float(validation["minimum_coupled_spatial_cv"]),
        "mass_transfer_pass": mass_pass,
        "uncertainty_bound_transfer_pass": uncertainty_transfer_pass,
        "cell_secretion_uptake_coupling_pass": coupling_pass,
        "failure_contract_pass": failures_pass,
        **failure_flags,
        "typed_failure_classes": [
            "PhysiCellAssetMissing",
            "PhysiCellAssetCorrupt",
            "PhysiCellWrongArchitecture",
            "PhysiCellTimeout",
            "PhysiCellOutputOversized",
            "PhysiCellProvenanceMismatch",
        ],
        "target_rate_evidence": False,
        "insulin_reaction_supported": False,
        "scientific_uncertainty_evidence": False,
        "scientific_validated": False,
        "technical_qualified": technical_pass,
        "evidence_class": "validated_stock_prebuilt_field_coupling" if technical_pass else "incomplete_stock_prebuilt_field_coupling",
        "unsupported_semantics": blockers,
        "integration_guidance": guidance,
    }
    stable["scenarios"] = scenarios
    stable["result_sha256"] = sha256(canonical_json(stable))
    runtime = {
        "scenario_executions": execution,
        "total_wall_runtime_s": sum(item["wall_runtime_s"] for item in execution),
        "total_output_bytes": sum(item["output_bytes"] for item in execution),
        "total_output_files": sum(item["output_files"] for item in execution),
    }
    return stable, runtime, validation


def write_profile(config_path: str, mode: str, direct_path: str, output_path: str) -> dict[str, Any]:
    if mode not in {"direct", "sema"}:
        raise PhysiCellConfigInvalid("PhysiCellConfigInvalid: mode must be direct or sema")
    profile, _, _ = load_profile(config_path)
    output = confined_output(output_path)
    work = output.with_suffix(".artifacts")
    RUN_ROOT.mkdir(parents=True, exist_ok=True)
    temporary: Path | None = Path(
        tempfile.mkdtemp(dir=RUN_ROOT, prefix=f".{output.stem}-")
    )
    try:
        stable, runtime, validation = evaluate_profile(config_path, temporary)
        if work.exists():
            shutil.rmtree(work)
        os.replace(temporary, work)
        temporary = None
    finally:
        if temporary is not None and temporary.exists():
            shutil.rmtree(temporary)
    parity = {
        "mode": mode,
        "direct_parity_pass": mode == "direct",
        "direct_result_sha256": stable["result_sha256"],
        "direct_residual": 0.0,
    }
    if mode == "sema":
        direct_file = confined_output(direct_path)
        direct_payload = direct_file.read_bytes()
        if len(direct_payload) > int(profile["limits"]["result_output_bytes"]):
            raise PhysiCellOutputOversized("PhysiCellOutputOversized: direct result")
        direct = json.loads(direct_payload)
        scalar_fields = (
            "initial_concentration_residual_micromolar",
            "uniform_spatial_cv",
            "mass_relative_residual",
            "coupled_monomer_mean_delta_micromolar",
            "coupled_dimer_mean_delta_micromolar",
            "coupled_spatial_cv",
            "coupled_mass_transfer_relative_residual",
        )
        residual = max(abs(float(stable[field]) - float(direct[field])) for field in scalar_fields)
        parity = {
            "mode": mode,
            "direct_parity_pass": direct.get("result_sha256") == stable["result_sha256"]
            and residual <= float(validation["max_direct_residual"]),
            "direct_result_sha256": direct.get("result_sha256", ""),
            "direct_residual": residual,
            "direct_artifact_sha256": sha256(direct_payload),
        }
        if not parity["direct_parity_pass"]:
            raise PhysiCellOutputInvalid("PhysiCellOutputInvalid: direct/Sema canonical digests differ")
    result = {
        **stable,
        "execution": runtime,
        **parity,
        "artifact_directory": project_relative(work),
        "result_path": project_relative(output),
    }
    payload = json.dumps(result, sort_keys=True, indent=2).encode() + b"\n"
    if len(payload) > int(profile["limits"]["result_output_bytes"]):
        raise PhysiCellOutputOversized("PhysiCellOutputOversized: result JSON")
    atomic_write(output, payload)
    return result


def run_profile(
    config_path: str, mode: str, direct_path: str, output_path: str
) -> dict[str, Any]:
    return write_profile(config_path, mode, direct_path, output_path)
