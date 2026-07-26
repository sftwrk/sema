from __future__ import annotations

import hashlib
import importlib.metadata
import inspect
import json
import math
import platform
import shutil
import tomllib
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Any

import numpy as np

PROJECT_ROOT = Path(__file__).resolve().parents[2]
RUN_ROOT = PROJECT_ROOT / "runs"
ADAPTER_FIELDS = (
    "adapter_backend_sha256",
    "readdy_status",
    "readdy_unavailable_reason",
    "readdy_version",
    "readdy_source_commit",
    "readdy_wheel_filename",
    "readdy_wheel_sha256",
    "readdy_module_sha256",
    "readdy_platform",
    "readdy_executed",
    "readdy_target_rate_evidence",
    "readdy_concentration_evidence",
    "readdy_spatial_evidence",
    "readdy_uncertainty_evidence",
    "readdy_association_events",
    "readdy_dissociation_events",
    "readdy_lower_uncertainty_dissociation_events",
    "readdy_upper_uncertainty_dissociation_events",
    "readdy_final_monomer_particles",
    "readdy_final_dimer_particles",
    "readdy_mass_relative_residual",
    "readdy_mean_displacement_micrometers",
    "readdy_observation_sha256",
    "readdy_observation_json",
    "readdy_validated",
    "physicell_status",
    "physicell_unavailable_reason",
    "physicell_version",
    "physicell_source_commit",
    "physicell_source_url",
    "physicell_executable",
    "physicell_executed",
    "physicell_target_rate_evidence",
    "physicell_concentration_evidence",
    "physicell_spatial_evidence",
    "physicell_uncertainty_evidence",
    "physicell_validated",
    "scientific_validated",
)


def sha256(payload: bytes) -> str:
    return hashlib.sha256(payload).hexdigest()


def canonical_sha256(value: dict[str, Any]) -> str:
    payload = json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
    return sha256(payload)


def logical_project_path(path: Path) -> str:
    resolved = path.resolve()
    if not resolved.is_relative_to(PROJECT_ROOT):
        raise ValueError("MesoscopicInputInvalid: logical path is outside project root")
    return resolved.relative_to(PROJECT_ROOT).as_posix()


def confined_file(raw_path: str, root: Path, max_bytes: int) -> tuple[Path, bytes]:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(root.resolve()):
        raise ValueError(f"MesoscopicInputInvalid: {path} is outside {root}")
    payload = path.read_bytes()
    if len(payload) > max_bytes:
        raise ValueError("ResourceLimit: mesoscopic input exceeds contract")
    return path, payload


def load_config(config_path: str) -> tuple[dict[str, Any], bytes]:
    _, payload = confined_file(config_path, PROJECT_ROOT, 1_048_576)
    config = tomllib.loads(payload.decode())
    if config.get("schema") != "sema.mesoscopic-profile/v1":
        raise ValueError("MesoscopicConfigInvalid: unsupported schema")
    return config, payload


def verify_source(config: dict[str, Any]) -> tuple[dict[str, Any], str]:
    source = config["source"]
    _, payload = confined_file(source["path"], RUN_ROOT, 1_048_576)
    artifact_sha256 = sha256(payload)
    if artifact_sha256 != source["artifact_sha256"]:
        raise ValueError("MesoscopicSourceInvalid: molecular artifact digest differs")
    result = json.loads(payload)
    if result.get("schema") != "sema.insulin-thermodynamics-result/v1":
        raise ValueError("MesoscopicSourceInvalid: unsupported molecular evidence")
    expected = result.get("result_sha256")
    actual = canonical_sha256(
        {key: value for key, value in result.items() if key != "result_sha256"}
    )
    if (
        expected != source["result_sha256"]
        or actual != expected
        or not result.get("validated")
    ):
        raise ValueError("MesoscopicSourceInvalid: molecular evidence identity differs")
    return result, artifact_sha256


def laplacian(values: np.ndarray, dx: float) -> np.ndarray:
    result = np.empty_like(values)
    result[1:-1] = (values[:-2] - 2.0 * values[1:-1] + values[2:]) / dx**2
    result[0] = (values[1] - values[0]) / dx**2
    result[-1] = (values[-2] - values[-1]) / dx**2
    return result


def equilibrium(total_monomer_units: float, kd_micromolar: float) -> tuple[float, float]:
    discriminant = kd_micromolar**2 + 8.0 * kd_micromolar * total_monomer_units
    monomer = (-kd_micromolar + math.sqrt(discriminant)) / 4.0
    return monomer, monomer**2 / kd_micromolar


def interchange(association_rate: float, dissociation_rate: float) -> tuple[bytes, bytes]:
    sbml = f"""<?xml version="1.0" encoding="UTF-8"?>
<sbml xmlns="http://www.sbml.org/sbml/level3/version2/core" level="3" version="2">
 <model id="insulin_dimerization">
  <listOfCompartments><compartment id="solution" constant="true" size="1"/></listOfCompartments>
  <listOfSpecies>
   <species id="M" compartment="solution" initialConcentration="20" hasOnlySubstanceUnits="false" boundaryCondition="false" constant="false"/>
   <species id="D" compartment="solution" initialConcentration="0" hasOnlySubstanceUnits="false" boundaryCondition="false" constant="false"/>
  </listOfSpecies>
  <listOfReactions><reaction id="dimerization" reversible="true">
   <listOfReactants><speciesReference species="M" stoichiometry="2" constant="true"/></listOfReactants>
   <listOfProducts><speciesReference species="D" stoichiometry="1" constant="true"/></listOfProducts>
   <kineticLaw><math xmlns="http://www.w3.org/1998/Math/MathML"><apply><minus/><apply><times/><cn>{association_rate:.17g}</cn><ci>M</ci><ci>M</ci></apply><apply><times/><cn>{dissociation_rate:.17g}</cn><ci>D</ci></apply></apply></math></kineticLaw>
  </reaction></listOfReactions>
 </model>
</sbml>
""".encode()
    bngl = f"""begin parameters
  kon {association_rate:.17g}
  koff {dissociation_rate:.17g}
end parameters
begin molecule types
  Insulin(site)
end molecule types
begin reaction rules
  Insulin(site) + Insulin(site) <-> Insulin(site!1).Insulin(site!1) kon,koff
end reaction rules
""".encode()
    return sbml, bngl


def initial_readdy_positions(particle_count: int) -> np.ndarray:
    if particle_count != 32:
        raise ValueError("MesoscopicConfigInvalid: pinned ReaDDy particle_count must be 32")
    positions: list[tuple[float, float, float]] = []
    for x in (-3.5, -1.5, 0.5, 2.5):
        for y in (-3.5, -1.5, 0.5, 2.5):
            positions.extend(((x, y, -0.1), (x, y, 0.1)))
    return np.asarray(positions)


def run_readdy_trajectory(
    readdy: Any,
    config: dict[str, Any],
    dissociation_rate: float,
) -> dict[str, Any]:
    adapter = config["adapters"]["readdy"]
    space = config["space"]
    execution = config["execution"]
    kinetics = config["kinetics"]
    length = float(space["length_micrometers"])
    system = readdy.ReactionDiffusionSystem([length, length, length], unit_system=None)
    system.periodic_boundary_conditions = [True, True, True]
    system.add_species("M", diffusion_constant=float(space["monomer_diffusion_micrometers2_per_s"]))
    system.add_species("D", diffusion_constant=float(space["dimer_diffusion_micrometers2_per_s"]))
    system.reactions.add_fusion(
        name="association",
        type_from1="M",
        type_from2="M",
        type_to="D",
        rate=float(kinetics["association_rate_per_micromolar_s"]),
        educt_distance=float(adapter["reaction_radius_micrometers"]),
    )
    system.reactions.add_fission(
        name="dissociation",
        type_from="D",
        type_to1="M",
        type_to2="M",
        rate=dissociation_rate,
        product_distance=float(adapter["product_distance_micrometers"]),
    )
    simulation = system.simulation(kernel=str(adapter["kernel"]))
    simulation.show_progress = False
    positions = initial_readdy_positions(int(adapter["particle_count"]))
    simulation.add_particles(type="M", positions=positions)
    counts: list[list[int]] = []
    particles: list[tuple[list[str], list[int], list[list[float]]]] = []
    reaction_counts: list[Any] = []

    def observe_particles(frame: tuple[Any, Any, Any]) -> None:
        particles.append(
            (
                [str(value) for value in frame[0]],
                [int(value) for value in frame[1]],
                [[float(coordinate) for coordinate in position] for position in frame[2]],
            )
        )

    stride = int(adapter["observation_stride"])
    simulation.observe.number_of_particles(
        stride=stride,
        types=["M", "D"],
        callback=lambda values: counts.append([int(value) for value in values]),
        save=False,
    )
    simulation.observe.particles(stride=stride, callback=observe_particles, save=False)
    simulation.observe.reaction_counts(
        stride=1,
        callback=lambda values: reaction_counts.append(values),
        save=False,
    )
    simulation.run(
        n_steps=int(execution["steps"]),
        timestep=float(execution["dt_s"]),
        show_summary=False,
    )
    if len(counts) != 2 or len(particles) != 2:
        raise RuntimeError("MesoscopicAdapterFailure: ReaDDy observation stride was not honored")
    reaction_totals = {
        name: sum(int(row[0].get(name, 0)) for row in reaction_counts)
        for name in ("association", "dissociation")
    }
    initial_mass = counts[0][0] + 2 * counts[0][1]
    final_mass = counts[-1][0] + 2 * counts[-1][1]
    mass_residual = abs(final_mass - initial_mass) / initial_mass
    initial_by_id = {
        particle_id: np.asarray(position)
        for particle_id, position in zip(particles[0][1], particles[0][2], strict=True)
    }
    displacements = []
    for particle_id, position in zip(particles[-1][1], particles[-1][2], strict=True):
        if particle_id not in initial_by_id:
            continue
        delta = np.asarray(position) - initial_by_id[particle_id]
        delta -= length * np.rint(delta / length)
        displacements.append(float(np.linalg.norm(delta)))
    final_positions = np.asarray(particles[-1][2])
    return {
        "association_events": reaction_totals["association"],
        "dissociation_events": reaction_totals["dissociation"],
        "initial_monomer_particles": counts[0][0],
        "initial_dimer_particles": counts[0][1],
        "final_monomer_particles": counts[-1][0],
        "final_dimer_particles": counts[-1][1],
        "mass_relative_residual": mass_residual,
        "mean_displacement_micrometers": float(np.mean(displacements)) if displacements else 0.0,
        "positions_finite": bool(np.all(np.isfinite(final_positions))),
        "positions_in_periodic_box": bool(np.all(np.abs(final_positions) <= length / 2.0)),
    }


def unavailable_readdy(config: dict[str, Any], reason: str) -> dict[str, Any]:
    adapter = config["adapters"]["readdy"]
    return {
        "readdy_status": "unavailable",
        "readdy_unavailable_reason": f"MesoscopicAdapterUnavailable: {reason}",
        "readdy_version": "",
        "readdy_source_commit": str(adapter["source_commit"]),
        "readdy_wheel_filename": str(adapter["wheel_filename"]),
        "readdy_wheel_sha256": str(adapter["wheel_sha256"]),
        "readdy_module_sha256": "",
        "readdy_platform": platform.machine(),
        "readdy_executed": False,
        "readdy_target_rate_evidence": False,
        "readdy_concentration_evidence": False,
        "readdy_spatial_evidence": False,
        "readdy_uncertainty_evidence": False,
        "readdy_association_events": 0,
        "readdy_dissociation_events": 0,
        "readdy_lower_uncertainty_dissociation_events": 0,
        "readdy_upper_uncertainty_dissociation_events": 0,
        "readdy_final_monomer_particles": 0,
        "readdy_final_dimer_particles": 0,
        "readdy_mass_relative_residual": 0.0,
        "readdy_mean_displacement_micrometers": 0.0,
        "readdy_observation_sha256": sha256(b"{}"),
        "readdy_observation_json": "{}",
        "readdy_validated": False,
    }


def qualify_readdy(config: dict[str, Any]) -> dict[str, Any]:
    adapter = config["adapters"]["readdy"]
    if platform.machine() != "arm64":
        return unavailable_readdy(config, "pinned ReaDDy wheel requires Apple arm64")
    try:
        import readdy
    except (ImportError, OSError) as error:
        return unavailable_readdy(config, f"ReaDDy import failed ({type(error).__name__})")
    version = importlib.metadata.version("readdy")
    module_path = Path(inspect.getfile(readdy)).resolve()
    module_sha = sha256(module_path.read_bytes())
    if version != str(adapter["required_version"]):
        return unavailable_readdy(config, f"ReaDDy version {version} is not pinned")
    if module_sha != str(adapter["module_sha256"]):
        return unavailable_readdy(config, "ReaDDy module digest differs from pinned wheel")
    kinetics = config["kinetics"]
    source, _ = verify_source(config)
    target = run_readdy_trajectory(readdy, config, float(kinetics["dissociation_rate_per_s"]))
    lower_rate = max(
        float(kinetics["dissociation_rate_per_s"]) - float(kinetics["dissociation_rate_sem_per_s"]),
        1e-12,
    )
    upper_rate = float(kinetics["dissociation_rate_per_s"]) + float(
        kinetics["dissociation_rate_sem_per_s"]
    )
    lower = run_readdy_trajectory(readdy, config, lower_rate)
    upper = run_readdy_trajectory(readdy, config, upper_rate)
    particle_scale = float(config["space"]["initial_monomer_mean_micromolar"]) / int(
        adapter["particle_count"]
    )
    observed_monomer = target["final_monomer_particles"] * particle_scale
    observed_dimer = target["final_dimer_particles"] * particle_scale
    target_rate_evidence = False
    _, dimer_at_lower_kd = equilibrium(
        float(config["space"]["initial_monomer_mean_micromolar"]),
        max(float(source["kd_micromolar"]) - float(source["kd_sem_micromolar"]), 1e-12),
    )
    _, dimer_at_upper_kd = equilibrium(
        float(config["space"]["initial_monomer_mean_micromolar"]),
        float(source["kd_micromolar"]) + float(source["kd_sem_micromolar"]),
    )
    concentration_evidence = (
        target["mass_relative_residual"] == 0.0
        and dimer_at_upper_kd <= observed_dimer <= dimer_at_lower_kd
    )
    spatial_evidence = (
        target["positions_finite"]
        and target["positions_in_periodic_box"]
        and target["mean_displacement_micrometers"] > 0.0
    )
    lower_observed_dimer = lower["final_dimer_particles"] * particle_scale
    upper_observed_dimer = upper["final_dimer_particles"] * particle_scale
    uncertainty_evidence = (
        lower["dissociation_events"] > 0
        and upper["dissociation_events"] > 0
        and lower_observed_dimer > upper_observed_dimer
        and lower_rate < float(kinetics["dissociation_rate_per_s"]) < upper_rate
    )
    observation = {
        "target": target,
        "lower_uncertainty": lower,
        "upper_uncertainty": upper,
        "lower_dissociation_rate_per_s": lower_rate,
        "upper_dissociation_rate_per_s": upper_rate,
        "observed_monomer_micromolar": observed_monomer,
        "observed_dimer_micromolar": observed_dimer,
        "lower_observed_dimer_micromolar": lower_observed_dimer,
        "upper_observed_dimer_micromolar": upper_observed_dimer,
        "rate_qualification_failure": (
            "ReaDDy fusion accepts an intrinsic inverse-time rate; no validated "
            "micromolar inverse-time to intrinsic-rate calibration is available"
        ),
    }
    observation_json = json.dumps(observation, sort_keys=True, separators=(",", ":"))
    validated = (
        target_rate_evidence
        and concentration_evidence
        and spatial_evidence
        and uncertainty_evidence
    )
    return {
        "readdy_status": "qualified" if validated else "failed",
        "readdy_unavailable_reason": (
            ""
            if validated
            else "MesoscopicAdapterQualificationFailure: target macroscopic association-rate "
            "mapping and concentration/uncertainty gates did not all pass"
        ),
        "readdy_version": version,
        "readdy_source_commit": str(adapter["source_commit"]),
        "readdy_wheel_filename": str(adapter["wheel_filename"]),
        "readdy_wheel_sha256": str(adapter["wheel_sha256"]),
        "readdy_module_sha256": module_sha,
        "readdy_platform": platform.machine(),
        "readdy_executed": True,
        "readdy_target_rate_evidence": target_rate_evidence,
        "readdy_concentration_evidence": concentration_evidence,
        "readdy_spatial_evidence": spatial_evidence,
        "readdy_uncertainty_evidence": uncertainty_evidence,
        "readdy_association_events": int(target["association_events"]),
        "readdy_dissociation_events": int(target["dissociation_events"]),
        "readdy_lower_uncertainty_dissociation_events": int(lower["dissociation_events"]),
        "readdy_upper_uncertainty_dissociation_events": int(upper["dissociation_events"]),
        "readdy_final_monomer_particles": int(target["final_monomer_particles"]),
        "readdy_final_dimer_particles": int(target["final_dimer_particles"]),
        "readdy_mass_relative_residual": float(target["mass_relative_residual"]),
        "readdy_mean_displacement_micrometers": float(target["mean_displacement_micrometers"]),
        "readdy_observation_sha256": sha256(observation_json.encode()),
        "readdy_observation_json": observation_json,
        "readdy_validated": validated,
    }


def qualify_physicell(config: dict[str, Any]) -> dict[str, Any]:
    adapter = config["adapters"]["physicell"]
    executable = shutil.which("physicell") or ""
    native_compilers = tuple(
        candidate
        for candidate in (
            "/opt/homebrew/bin/g++-15",
            "/opt/homebrew/bin/g++-14",
            "/opt/homebrew/bin/g++-13",
            "/opt/homebrew/bin/g++-12",
        )
        if Path(candidate).is_file()
    )
    if executable:
        reason = "a PhysiCell executable exists, but no pinned insulin target adapter is installed"
    elif not native_compilers:
        reason = "PhysiCell needs a native arm64 OpenMP compiler absent from the bounded uv environment"
    else:
        reason = "PhysiCell 1.14.2 source is not built with a pinned insulin target adapter"
    return {
        "physicell_status": "unavailable",
        "physicell_unavailable_reason": f"MesoscopicAdapterUnavailable: {reason}",
        "physicell_version": str(adapter["required_version"]),
        "physicell_source_commit": str(adapter["source_commit"]),
        "physicell_source_url": str(adapter["source_url"]),
        "physicell_executable": executable,
        "physicell_executed": False,
        "physicell_target_rate_evidence": False,
        "physicell_concentration_evidence": False,
        "physicell_spatial_evidence": False,
        "physicell_uncertainty_evidence": False,
        "physicell_validated": False,
    }


def adapter_evidence(config: dict[str, Any], run_external: bool) -> dict[str, Any]:
    backend_sha = sha256(Path(__file__).read_bytes())
    if run_external:
        readdy_evidence = qualify_readdy(config)
    else:
        readdy_evidence = unavailable_readdy(config, "external execution is direct-profile only")
    result = {"adapter_backend_sha256": backend_sha, **readdy_evidence, **qualify_physicell(config)}
    result["scientific_validated"] = False
    return result


def evaluate_profile(
    config_path: str,
    *,
    run_external: bool,
) -> tuple[dict[str, Any], dict[str, Any], bytes, bytes]:
    config, config_payload = load_config(config_path)
    source, source_artifact_sha256 = verify_source(config)
    kinetics = config["kinetics"]
    space = config["space"]
    execution = config["execution"]
    validation = config["validation"]
    voxels = int(space["voxels"])
    length = float(space["length_micrometers"])
    dx = length / voxels
    dt = float(execution["dt_s"])
    if float(space["monomer_diffusion_micrometers2_per_s"]) * dt / dx**2 > 0.5:
        raise ValueError("MesoscopicConfigInvalid: explicit diffusion step is unstable")
    positions = (np.arange(voxels) + 0.5) * dx
    monomer = float(space["initial_monomer_mean_micromolar"]) * (
        1.0
        + float(space["initial_monomer_modulation"])
        * np.sin(2.0 * math.pi * positions / length)
    )
    dimer = np.full(voxels, float(space["initial_dimer_micromolar"]))
    initial_mass = float(np.mean(monomer + 2.0 * dimer))
    association_rate = float(kinetics["association_rate_per_micromolar_s"])
    dissociation_rate = float(kinetics["dissociation_rate_per_s"])
    for _ in range(int(execution["steps"])):
        reaction_rate = association_rate * monomer**2 - dissociation_rate * dimer
        next_monomer = monomer + dt * (
            float(space["monomer_diffusion_micrometers2_per_s"]) * laplacian(monomer, dx)
            - 2.0 * reaction_rate
        )
        next_dimer = dimer + dt * (
            float(space["dimer_diffusion_micrometers2_per_s"]) * laplacian(dimer, dx)
            + reaction_rate
        )
        if np.min(next_monomer) < 0.0 or np.min(next_dimer) < 0.0:
            raise ValueError("MesoscopicConvergenceFailure: negative concentration")
        monomer, dimer = next_monomer, next_dimer
    final_mass = float(np.mean(monomer + 2.0 * dimer))
    mass_residual = abs(final_mass - initial_mass) / initial_mass
    expected_monomer, expected_dimer = equilibrium(initial_mass, dissociation_rate / association_rate)
    observed_kd = float(np.mean(monomer**2 / dimer))
    kd_target = float(source["kd_micromolar"])
    kd_relative_residual = abs(observed_kd - kd_target) / kd_target
    spatial_cv = max(
        float(np.std(monomer) / np.mean(monomer)),
        float(np.std(dimer) / np.mean(dimer)),
    )
    lower_kd = max(kd_target - float(source["kd_sem_micromolar"]), 1e-12)
    upper_kd = kd_target + float(source["kd_sem_micromolar"])
    _, dimer_at_lower_kd = equilibrium(initial_mass, lower_kd)
    _, dimer_at_upper_kd = equilibrium(initial_mass, upper_kd)
    uncertainty_pass = dimer_at_upper_kd <= float(np.mean(dimer)) <= dimer_at_lower_kd
    sbml, bngl = interchange(association_rate, dissociation_rate)
    sbml_root = ET.fromstring(sbml)
    namespace = "{http://www.sbml.org/sbml/level3/version2/core}species"
    interchange_pass = len(sbml_root.findall(f".//{namespace}")) == 2 and "kon,koff" in bngl.decode()
    rate_roundtrip_residual = abs(dissociation_rate / association_rate - kd_target) / kd_target
    transfer_pass = (
        mass_residual <= float(validation["max_mass_relative_residual"])
        and kd_relative_residual <= float(validation["max_equilibrium_kd_relative_residual"])
        and spatial_cv <= float(validation["max_spatial_cv"])
        and rate_roundtrip_residual <= float(validation["max_rate_roundtrip_relative_residual"])
        and uncertainty_pass
        and interchange_pass
    )
    result = {
        "schema": "sema.mesoscopic-result/v1",
        "profile_id": config["id"],
        "config_sha256": sha256(config_payload),
        "source_result_sha256": source["result_sha256"],
        "source_artifact_sha256": source_artifact_sha256,
        "source_kd_micromolar": kd_target,
        "source_kd_sem_micromolar": float(source["kd_sem_micromolar"]),
        "association_rate_per_micromolar_s": association_rate,
        "dissociation_rate_per_s": dissociation_rate,
        "voxels": voxels,
        "steps": int(execution["steps"]),
        "dt_s": dt,
        "simulated_time_s": dt * int(execution["steps"]),
        "initial_mass_micromolar": initial_mass,
        "final_mass_micromolar": final_mass,
        "mass_relative_residual": mass_residual,
        "expected_monomer_micromolar": expected_monomer,
        "expected_dimer_micromolar": expected_dimer,
        "observed_monomer_micromolar": float(np.mean(monomer)),
        "observed_dimer_micromolar": float(np.mean(dimer)),
        "observed_kd_micromolar": observed_kd,
        "kd_relative_residual": kd_relative_residual,
        "spatial_cv": spatial_cv,
        "dimer_uncertainty_min_micromolar": dimer_at_upper_kd,
        "dimer_uncertainty_max_micromolar": dimer_at_lower_kd,
        "rate_roundtrip_relative_residual": rate_roundtrip_residual,
        "sbml_sha256": sha256(sbml),
        "bngl_sha256": sha256(bngl),
        "uncertainty_pass": uncertainty_pass,
        "interchange_pass": interchange_pass,
        "transfer_pass": transfer_pass,
        "reverse_discrepancy_signaled": kd_relative_residual
        > float(validation["max_equilibrium_kd_relative_residual"]),
        "evidence_class": (
            "validated_reaction_diffusion_reference"
            if transfer_pass
            else "failed_reaction_diffusion_reference"
        ),
        **adapter_evidence(config, run_external),
    }
    result["result_sha256"] = canonical_sha256(result)
    return result, validation, sbml, bngl


def confined_output(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to((RUN_ROOT / "mesoscopic").resolve()):
        raise ValueError("MesoscopicOutputInvalid: output is outside runs/mesoscopic")
    return path


def write_result(
    result: dict[str, Any],
    validation: dict[str, Any],
    sbml: bytes,
    bngl: bytes,
    output_path: str,
) -> dict[str, Any]:
    output = confined_output(output_path)
    output.parent.mkdir(parents=True, exist_ok=True)
    stem = output.stem
    sbml_path = output.parent / f"{stem}-insulin-dimerization.sbml"
    bngl_path = output.parent / f"{stem}-insulin-dimerization.bngl"
    sbml_path.write_bytes(sbml)
    bngl_path.write_bytes(bngl)
    payload = (json.dumps(result, sort_keys=True, indent=2) + "\n").encode()
    if len(payload) > int(validation["max_output_bytes"]):
        raise ValueError("ResourceLimit: mesoscopic result exceeds output contract")
    output.write_bytes(payload)
    bridge_result = dict(result)
    bridge_result["sbml_path"] = str(sbml_path)
    bridge_result["bngl_path"] = str(bngl_path)
    bridge_result["result_path"] = str(output)
    return bridge_result


def write_oracle(config_path: str, output_path: str) -> dict[str, Any]:
    result, validation, sbml, bngl = evaluate_profile(config_path, run_external=True)
    return write_result(result, validation, sbml, bngl, output_path)


def verify_oracle_identity(oracle: dict[str, Any]) -> str:
    expected = oracle.get("result_sha256")
    if oracle.get("schema") != "sema.mesoscopic-result/v1" or len(expected or "") != 64:
        raise ValueError("MesoscopicOracleInvalid: direct oracle identity differs")
    actual = canonical_sha256({key: value for key, value in oracle.items() if key != "result_sha256"})
    if actual != expected:
        raise ValueError("MesoscopicOracleInvalid: direct oracle digest differs")
    return expected


def run_profile(config_path: str, oracle_path: str, output_path: str) -> dict[str, Any]:
    result, validation, sbml, bngl = evaluate_profile(config_path, run_external=False)
    oracle_file, oracle_payload = confined_file(
        oracle_path,
        RUN_ROOT / "mesoscopic",
        int(validation["max_output_bytes"]),
    )
    oracle = json.loads(oracle_payload)
    expected = verify_oracle_identity(oracle)
    if oracle.get("config_sha256") != result["config_sha256"]:
        raise ValueError("MesoscopicOracleInvalid: direct config identity differs")
    if oracle.get("adapter_backend_sha256") != result["adapter_backend_sha256"]:
        raise ValueError("MesoscopicOracleInvalid: adapter backend identity differs")
    for field in ADAPTER_FIELDS:
        result[field] = oracle[field]
    parity_fields = (
        "source_result_sha256",
        "source_artifact_sha256",
        "observed_monomer_micromolar",
        "observed_dimer_micromolar",
        "observed_kd_micromolar",
        "mass_relative_residual",
        "kd_relative_residual",
        "spatial_cv",
        "sbml_sha256",
        "bngl_sha256",
        "transfer_pass",
    )
    oracle_residual = max(abs(result[field] - oracle[field]) for field in parity_fields[2:8])
    direct_parity_pass = (
        all(result[field] == oracle.get(field) for field in parity_fields[:2])
        and all(result[field] == oracle.get(field) for field in parity_fields[8:])
        and all(result[field] == oracle.get(field) for field in ADAPTER_FIELDS)
        and oracle_residual <= float(validation["max_oracle_residual"])
    )
    result["direct_oracle_result_sha256"] = expected
    result["direct_oracle_path"] = logical_project_path(oracle_file)
    result["direct_residual"] = oracle_residual
    result["direct_parity_pass"] = direct_parity_pass
    result["transfer_pass"] = result["transfer_pass"] and direct_parity_pass
    result["phase8_technical_pass"] = result["transfer_pass"] and result["readdy_validated"]
    result["evidence_class"] = (
        "validated_reaction_diffusion_reference"
        if result["transfer_pass"]
        else "failed_reaction_diffusion_reference"
    )
    result["result_sha256"] = canonical_sha256(
        {key: value for key, value in result.items() if key != "result_sha256"}
    )
    return write_result(result, validation, sbml, bngl, output_path)
