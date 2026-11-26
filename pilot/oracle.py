#!/usr/bin/env python3
"""Independent pinned SciPy oracle for the adaptive Lorenz pilot."""

import argparse
import json
import os
import shlex
import subprocess
from pathlib import Path

import numpy as np
import scipy
from scipy.integrate import solve_ivp

ROOT = Path(__file__).resolve().parents[1]
DT = 0.02
ERROR_LIMIT = 0.05
RTOL = 1e-9
ATOL = 1e-12


def require(condition: bool, message: str) -> None:
    if not condition:
        raise RuntimeError(message)


def rhs(_time: float, state: np.ndarray, rho: float, forcing: float) -> list[float]:
    x, y, z = state
    return [10.0 * (y - x), x * (rho - z) - y + forcing, x * y - (8.0 / 3.0) * z]


def integrate(state: np.ndarray, rho: float = 28.0, forcing: float = 0.0) -> np.ndarray:
    result = solve_ivp(
        lambda time, value: rhs(time, value, rho, forcing),
        (0.0, DT),
        state,
        method="RK45",
        rtol=RTOL,
        atol=ATOL,
    )
    require(result.success, result.message)
    return result.y[:, -1]


def noise(step: int, axis: int) -> float:
    return ((step * (axis * 2 + 3) + axis) % 7 - 3) * 0.001


def world() -> tuple[list[np.ndarray], list[np.ndarray]]:
    states = [np.array([1.0, 1.0, 1.0])]
    for step in range(1, 41):
        states.append(integrate(states[-1], forcing=8.0 if step >= 18 else 0.0))
    observations = [
        state + np.array([noise(step, axis) for axis in range(3)])
        for step, state in enumerate(states)
    ]
    return states, observations


def residual(observations: list[np.ndarray], transition: int, rho: float = 28.0, forcing: float = 0.0) -> float:
    return float(np.linalg.norm(integrate(observations[transition], rho, forcing) - observations[transition + 1]))


def detect_shift(observations: list[np.ndarray]) -> tuple[int, float, float]:
    calibration = [residual(observations, transition) for transition in range(8)]
    center = float(np.mean(calibration))
    scale = max(0.001, float(np.std(calibration)))
    consecutive = 0
    for index in range(9, len(observations)):
        score = abs(residual(observations, index - 1) - center) / scale
        consecutive = min(3, consecutive + 1) if score >= 5.0 else 0
        if consecutive == 3:
            return index, center, scale
    raise RuntimeError("SciPy oracle did not detect the hidden regime shift")


def fit_candidate(
    observations: list[np.ndarray],
    start: int,
    values: list[float],
    structural: bool,
) -> dict[str, float]:
    candidates = []
    for value in values:
        rho, forcing = (28.0, value) if structural else (value, 0.0)
        training = float(np.mean([residual(observations, index, rho, forcing) for index in range(start, start + 4)]))
        validation = float(np.mean([residual(observations, index, rho, forcing) for index in range(start + 4, start + 8)]))
        candidates.append({"value": value, "training": training, "validation": validation})
    return min(candidates, key=lambda candidate: candidate["training"])


def perturbation_horizon(observation: np.ndarray, rho: float, forcing: float) -> int:
    reference = observation.copy()
    perturbed = observation.copy()
    perturbed[0] += 0.001
    for step in range(1, 9):
        reference = integrate(reference, rho, forcing)
        perturbed = integrate(perturbed, rho, forcing)
        if np.linalg.norm(reference - perturbed) > ERROR_LIMIT:
            return step - 1
    return 8


def horizon(observations: list[np.ndarray], index: int, rho: float, forcing: float) -> int:
    error = residual(observations, index - 1, rho, forcing)
    residual_steps = min(8, int(ERROR_LIMIT / max(0.0005, error)))
    return min(residual_steps, perturbation_horizon(observations[index], rho, forcing))


def invalid_actions(observations: list[np.ndarray], adaptation_step: int | None = None, rho: float = 28.0) -> int:
    invalid = 0
    for index in range(1, len(observations)):
        active_rho = rho if adaptation_step is not None and index > adaptation_step else 28.0
        invalid += residual(observations, index - 1, active_rho) > ERROR_LIMIT
    return invalid


def run_sema(binary: Path, project: Path, vm: bool = False) -> dict[str, str]:
    environment = os.environ.copy()
    environment["SEMA_STRICT"] = "1"
    command = [str(binary), "run", str(project)]
    if vm:
        command.append("--vm")
    completed = subprocess.run(
        command,
        cwd=project,
        env=environment,
        text=True,
        capture_output=True,
        check=False,
    )
    output = completed.stdout + completed.stderr
    require(completed.returncode == 0, output)
    line = next((item for item in output.splitlines() if "[info] adaptive dynamics pilot " in item), "")
    require(bool(line), "Sema pilot did not emit its structured summary")
    fields = {}
    for token in shlex.split(line.split(" adaptive dynamics pilot ", 1)[1]):
        if "=" in token:
            key, value = token.split("=", 1)
            fields[key] = value
    return fields


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--sema-bin", type=Path, default=ROOT / "target/debug/sema")
    parser.add_argument("--project", type=Path, required=True, help="fresh manifest-admitted tree project")
    parser.add_argument("--vm-project", type=Path, required=True, help="independently admitted VM project")
    args = parser.parse_args()
    require(np.__version__ == "2.4.6", f"expected NumPy 2.4.6, got {np.__version__}")
    require(scipy.__version__ == "1.17.1", f"expected SciPy 1.17.1, got {scipy.__version__}")
    require(args.sema_bin.is_file(), f"Sema binary not found: {args.sema_bin}")
    args.sema_bin = args.sema_bin.resolve()
    args.project = args.project.resolve()
    args.vm_project = args.vm_project.resolve()
    require(args.project != args.vm_project, "tree and VM require independent admitted roots")
    require(not args.project.is_relative_to(args.vm_project) and not args.vm_project.is_relative_to(args.project), "engine roots cannot overlap")
    for project in (args.project, args.vm_project):
        require(project != (ROOT / "pilot").resolve(), "oracle must not mutate working pilot journals")
        require((project / "sema.toml").is_file() and (project / "src").is_dir(), f"missing admitted pilot project: {project}")
        require(not (project / ".sema").exists(), f"pilot root is not fresh: {project}")

    states, observations = world()
    detection, _, _ = detect_shift(observations)
    adaptation = detection + 6
    training_start = adaptation - 8
    parameter = fit_candidate(observations, training_start, [26.0, 27.0, 28.0, 29.0, 30.0], False)
    structural = fit_candidate(observations, training_start, [4.0, 6.0, 8.0, 10.0, 12.0], True)
    recovery = next(
        index
        for index in range(adaptation + 1, len(observations))
        if horizon(observations, index, 28.0, structural["value"]) >= 4
    )
    report = run_sema(args.sema_bin, args.project)
    vm_report = run_sema(args.sema_bin, args.vm_project, vm=True)
    require(report == vm_report, f"tree/VM summaries diverged: tree={report}, vm={vm_report}")

    require(int(report["samples"]) == len(observations), "sample count diverged")
    require(int(report["shift_step"]) == 18, "hidden shift location diverged")
    require(int(report["detection_step"]) == detection, "regime detection diverged")
    require(int(report["adaptation_step"]) == adaptation, "adaptation timing diverged")
    require(int(report["recovery_step"]) == recovery, "horizon recovery timing diverged")
    require(report["active_family"] == "forced", "structural family selection diverged")
    require(report["parameter_rejected"] == "true", "parameter-only candidate was not rejected")
    require(report["structural_activated"] == "true", "structural candidate was not activated")
    require(report["guarantee_restored"] == "true", "forecast guarantee was not restored")
    require(abs(float(report["parameter_validation_error"]) - parameter["validation"]) < 1e-8, "parameter validation error diverged")
    require(abs(float(report["structural_validation_error"]) - structural["validation"]) < 1e-8, "structural validation error diverged")
    require(int(report["horizon_at_detection"]) == horizon(observations, detection, 28.0, 0.0), "detection horizon diverged")
    require(int(report["horizon_after_recovery"]) == horizon(observations, recovery, 28.0, structural["value"]), "recovered horizon diverged")
    require(int(report["static_invalid_actions"]) == invalid_actions(observations), "static baseline diverged")
    require(int(report["adaptation_invalid_actions"]) == invalid_actions(observations, adaptation, parameter["value"]), "parameter baseline diverged")
    require(int(report["complete_invalid_actions"]) < int(report["static_invalid_actions"]), "horizon-aware control did not improve safety")
    require(int(report["complete_abstentions"]) > 0, "horizon-aware control never abstained")
    final = np.array([float(report[axis]) for axis in ("final_x", "final_y", "final_z")])
    require(float(np.max(np.abs(final - states[-1]))) < 2e-7, "final trajectory diverged from SciPy")

    print(json.dumps({
        "numpy": np.__version__,
        "scipy": scipy.__version__,
        "engines": "tree+vm",
        "detection_step": detection,
        "adaptation_step": adaptation,
        "recovery_step": recovery,
        "parameter_rho": parameter["value"],
        "parameter_validation_error": parameter["validation"],
        "structural_forcing": structural["value"],
        "structural_validation_error": structural["validation"],
        "trajectory_max_abs_error": float(np.max(np.abs(final - states[-1]))),
    }, sort_keys=True))


if __name__ == "__main__":
    main()
