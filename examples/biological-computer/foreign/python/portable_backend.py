from __future__ import annotations

import hashlib
import importlib.metadata
import json
import math
import multiprocessing as mp
import os
import platform
import queue
import signal
import time
import tomllib
from pathlib import Path
from typing import Any

import numpy as np
import torch

def find_project_root() -> Path:
    override = os.environ.get("BIOLOGICAL_COMPUTER_ROOT")
    candidates = [Path(override)] if override else list(Path(__file__).resolve().parents)
    for candidate in candidates:
        resolved = candidate.resolve()
        if (resolved / "portable.toml").is_file() and (resolved / "src" / "portable.sema").is_file():
            return resolved
    raise RuntimeError("PortabilityConfigInvalid: biological-computer project root unavailable")


PROJECT_ROOT = find_project_root()
RUN_ROOT = PROJECT_ROOT / "runs"


class PortabilityError(RuntimeError):
    code = "PortabilityError"

    def __init__(self, detail: str) -> None:
        super().__init__(f"{self.code}: {detail}")


class PortabilityInputInvalid(PortabilityError):
    code = "PortabilityInputInvalid"


class PortabilityConfigInvalid(PortabilityError):
    code = "PortabilityConfigInvalid"


class PortabilitySourceInvalid(PortabilityError):
    code = "PortabilitySourceInvalid"


class PortabilityOracleInvalid(PortabilityError):
    code = "PortabilityOracleInvalid"


class PortabilityOutputInvalid(PortabilityError):
    code = "PortabilityOutputInvalid"


class ResourceLimit(PortabilityError):
    code = "ResourceLimit"


class DeviceUnavailable(PortabilityError):
    code = "DeviceUnavailable"


class DeviceLossInjected(PortabilityError):
    code = "DeviceLossInjected"


class CheckpointInvalid(PortabilityError):
    code = "CheckpointInvalid"


class WorkerProtocolError(PortabilityError):
    code = "WorkerProtocolError"


def sha256(payload: bytes) -> str:
    return hashlib.sha256(payload).hexdigest()


def canonical_json(value: Any) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def logical_project_path(path: Path) -> str:
    resolved = path.resolve()
    if not resolved.is_relative_to(PROJECT_ROOT):
        raise PortabilityInputInvalid("logical path is outside project root")
    return resolved.relative_to(PROJECT_ROOT).as_posix()


def confined_file(raw_path: str, root: Path, max_bytes: int) -> tuple[Path, bytes]:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(root.resolve()):
        raise PortabilityInputInvalid(f"{path} is outside {root}")
    try:
        payload = path.read_bytes()
    except OSError as error:
        raise PortabilityInputInvalid(str(error)) from error
    if len(payload) > max_bytes:
        raise ResourceLimit("portability input exceeds contract")
    return path, payload


def load_config(config_path: str) -> tuple[dict[str, Any], bytes]:
    _, payload = confined_file(config_path, PROJECT_ROOT, 1_048_576)
    try:
        config = tomllib.loads(payload.decode())
    except (UnicodeDecodeError, tomllib.TOMLDecodeError) as error:
        raise PortabilityConfigInvalid(str(error)) from error
    if config.get("schema") != "sema.portability-profile/v2":
        raise PortabilityConfigInvalid("unsupported schema")
    benchmark = config.get("benchmark", {})
    distributed = config.get("distributed", {})
    admission = config.get("admission", {})
    if (
        int(benchmark.get("batch", 0)) <= 0
        or int(benchmark.get("steps", 0)) <= 0
        or int(benchmark.get("repeats", 0)) < 3
        or int(distributed.get("workers", 0)) < 2
        or int(distributed.get("partition_batch", 0)) < int(distributed.get("workers", 0))
        or not 0 < int(distributed.get("stable_step", 0)) < int(distributed.get("kill_step", 0))
        or int(distributed.get("kill_step", 0)) >= int(distributed.get("total_steps", 0))
        or int(distributed.get("kill_worker", -1)) not in range(int(distributed.get("workers", 0)))
        or admission.get("require_cross_node_distributed_validated") is not True
        or admission.get("require_physical_device_loss_validated") is not True
        or admission.get("require_sema_bridge_zero_copy_validated") is not True
    ):
        raise PortabilityConfigInvalid("bounded benchmark or distributed protocol parameters are invalid")
    return config, payload


def verify_source(config: dict[str, Any]) -> tuple[dict[str, Any], str]:
    source = config["source"]
    _, payload = confined_file(source["path"], RUN_ROOT, 1_048_576)
    artifact_sha256 = sha256(payload)
    if artifact_sha256 != source["artifact_sha256"]:
        raise PortabilitySourceInvalid("scientific source artifact digest differs")
    try:
        result = json.loads(payload)
    except json.JSONDecodeError as error:
        raise PortabilitySourceInvalid(str(error)) from error
    expected = result.get("result_sha256")
    actual = sha256(
        canonical_json(
            {key: value for key, value in result.items() if key != "result_sha256"}
        )
    )
    if (
        expected != source["result_sha256"]
        or actual != expected
        or not result.get("transfer_pass")
    ):
        raise PortabilitySourceInvalid("scientific source identity differs")
    return result, artifact_sha256


def numpy_laplacian(values: np.ndarray, dx: float) -> np.ndarray:
    result = np.empty_like(values)
    result[:, 1:-1] = (values[:, :-2] - 2.0 * values[:, 1:-1] + values[:, 2:]) / dx**2
    result[:, 0] = (values[:, 1] - values[:, 0]) / dx**2
    result[:, -1] = (values[:, -2] - values[:, -1]) / dx**2
    return result


def torch_laplacian(values: torch.Tensor, dx: float) -> torch.Tensor:
    result = torch.empty_like(values)
    result[:, 1:-1] = (values[:, :-2] - 2.0 * values[:, 1:-1] + values[:, 2:]) / dx**2
    result[:, 0] = (values[:, 1] - values[:, 0]) / dx**2
    result[:, -1] = (values[:, -2] - values[:, -1]) / dx**2
    return result


def initial_numpy(
    config: dict[str, Any], source: dict[str, Any], batch: int, dtype: Any
) -> tuple[np.ndarray, np.ndarray]:
    benchmark = config["benchmark"]
    voxels = int(source["voxels"])
    dx = float(benchmark["length_micrometers"]) / voxels
    positions = (np.arange(voxels, dtype=dtype) + 0.5) * dx
    profile_values = float(benchmark["initial_monomer_mean_micromolar"]) * (
        1.0
        + float(benchmark["initial_monomer_modulation"])
        * np.sin(2.0 * math.pi * positions / float(benchmark["length_micrometers"]))
    )
    monomer = np.broadcast_to(profile_values, (batch, voxels)).copy()
    dimer = np.full((batch, voxels), float(benchmark["initial_dimer_micromolar"]), dtype=dtype)
    return monomer, dimer


def run_numpy(
    config: dict[str, Any], source: dict[str, Any], monomer: np.ndarray, dimer: np.ndarray, steps: int
) -> tuple[np.ndarray, np.ndarray]:
    benchmark = config["benchmark"]
    dx = float(benchmark["length_micrometers"]) / int(source["voxels"])
    dt = float(source["dt_s"])
    association_rate = float(source["association_rate_per_micromolar_s"])
    dissociation_rate = float(source["dissociation_rate_per_s"])
    for _ in range(steps):
        reaction = association_rate * monomer**2 - dissociation_rate * dimer
        monomer, dimer = (
            monomer
            + dt
            * (
                float(benchmark["monomer_diffusion_micrometers2_per_s"]) * numpy_laplacian(monomer, dx)
                - 2.0 * reaction
            ),
            dimer
            + dt
            * (
                float(benchmark["dimer_diffusion_micrometers2_per_s"]) * numpy_laplacian(dimer, dx)
                + reaction
            ),
        )
    return monomer, dimer


def run_torch(
    config: dict[str, Any], source: dict[str, Any], monomer: torch.Tensor, dimer: torch.Tensor, steps: int
) -> tuple[torch.Tensor, torch.Tensor]:
    benchmark = config["benchmark"]
    dx = float(benchmark["length_micrometers"]) / int(source["voxels"])
    dt = float(source["dt_s"])
    association_rate = float(source["association_rate_per_micromolar_s"])
    dissociation_rate = float(source["dissociation_rate_per_s"])
    for _ in range(steps):
        reaction = association_rate * monomer**2 - dissociation_rate * dimer
        monomer, dimer = (
            monomer
            + dt
            * (
                float(benchmark["monomer_diffusion_micrometers2_per_s"]) * torch_laplacian(monomer, dx)
                - 2.0 * reaction
            ),
            dimer
            + dt
            * (
                float(benchmark["dimer_diffusion_micrometers2_per_s"]) * torch_laplacian(dimer, dx)
                + reaction
            ),
        )
    return monomer, dimer


def p95(timings: list[float]) -> float:
    return float(np.quantile(np.asarray(timings), 0.95, method="higher"))


def benchmark_cpu(config: dict[str, Any], source: dict[str, Any]) -> tuple[np.ndarray, np.ndarray, list[float]]:
    benchmark = config["benchmark"]
    batch = int(benchmark["batch"])
    steps = int(benchmark["steps"])
    for _ in range(int(benchmark["warmups"])):
        monomer, dimer = initial_numpy(config, source, batch, np.float32)
        run_numpy(config, source, monomer, dimer, steps)
    timings: list[float] = []
    for _ in range(int(benchmark["repeats"])):
        monomer, dimer = initial_numpy(config, source, batch, np.float32)
        started = time.perf_counter_ns()
        monomer, dimer = run_numpy(config, source, monomer, dimer, steps)
        timings.append((time.perf_counter_ns() - started) / 1e9)
    return monomer, dimer, timings


def benchmark_mps(
    config: dict[str, Any], source: dict[str, Any]
) -> tuple[np.ndarray, np.ndarray, list[float], int, int]:
    if not torch.backends.mps.is_available():
        raise DeviceUnavailable("pinned MPS backend is unavailable")
    benchmark = config["benchmark"]
    batch = int(benchmark["batch"])
    steps = int(benchmark["steps"])
    initial_monomer, initial_dimer = initial_numpy(config, source, batch, np.float32)
    transfer_bytes = int(initial_monomer.nbytes + initial_dimer.nbytes)
    for _ in range(int(benchmark["warmups"])):
        monomer = torch.from_numpy(initial_monomer).to("mps", copy=True)
        dimer = torch.from_numpy(initial_dimer).to("mps", copy=True)
        run_torch(config, source, monomer, dimer, steps)
        torch.mps.synchronize()
    timings: list[float] = []
    for _ in range(int(benchmark["repeats"])):
        monomer = torch.from_numpy(initial_monomer).to("mps", copy=True)
        dimer = torch.from_numpy(initial_dimer).to("mps", copy=True)
        torch.mps.synchronize()
        started = time.perf_counter_ns()
        monomer, dimer = run_torch(config, source, monomer, dimer, steps)
        torch.mps.synchronize()
        timings.append((time.perf_counter_ns() - started) / 1e9)
    allocated_bytes = int(torch.mps.current_allocated_memory())
    return monomer.cpu().numpy(), dimer.cpu().numpy(), timings, allocated_bytes, transfer_bytes


def measure_bulk_abi(config: dict[str, Any]) -> dict[str, Any]:
    abi = config["abi"]
    elements = int(abi["elements"])
    repeats = int(abi["repeats"])
    values = np.linspace(0.0, 1.0, elements, dtype=np.float32)
    view = memoryview(values)
    observed = np.frombuffer(view, dtype=np.float32, count=elements)
    pointer_equal = int(values.__array_interface__["data"][0]) == int(observed.__array_interface__["data"][0])
    shares_memory = bool(np.shares_memory(values, observed))
    checksum_expected = float(np.sum(values, dtype=np.float64))
    timings: list[float] = []
    checksum_observed = 0.0
    for _ in range(repeats):
        started = time.perf_counter_ns()
        received = np.frombuffer(view, dtype=np.float32, count=elements)
        checksum_observed = float(np.sum(received, dtype=np.float64))
        timings.append((time.perf_counter_ns() - started) / 1e9)
    checksum_residual = abs(checksum_observed - checksum_expected)
    pass_flag = (
        view.contiguous
        and view.nbytes == values.nbytes
        and pointer_equal
        and shares_memory
        and checksum_residual <= float(config["validation"]["max_bulk_checksum_residual"])
    )
    return {
        "abi_scope": "python_buffer_protocol_adapter",
        "bulk_elements": elements,
        "bulk_payload_bytes": int(view.nbytes),
        "bulk_calls": repeats,
        "bulk_p95_latency_ms": p95(timings) * 1000.0,
        "bulk_checksum_residual": checksum_residual,
        "bulk_pointer_equal": pointer_equal,
        "bulk_shares_memory": shares_memory,
        "cpu_zero_copy": pass_flag,
        "gpu_zero_copy": False,
        "sema_bridge_zero_copy_validated": False,
        "bulk_abi_pass": pass_flag,
    }


def checkpoint_identity(
    config_sha256: str,
    backend_identity_sha256: str,
    source_result_sha256: str,
    partition_id: int,
    partition_start: int,
    partition_end: int,
) -> dict[str, Any]:
    return {
        "config_sha256": config_sha256,
        "backend_identity_sha256": backend_identity_sha256,
        "source_result_sha256": source_result_sha256,
        "partition_id": partition_id,
        "partition_start": partition_start,
        "partition_end": partition_end,
    }


def encode_checkpoint(
    identity: dict[str, Any], step: int, monomer: np.ndarray, dimer: np.ndarray
) -> bytes:
    state = {
        "schema": "sema.portable-checkpoint/v2",
        **identity,
        "step": step,
        "dtype": str(monomer.dtype),
        "shape": list(monomer.shape),
        "monomer": monomer.tolist(),
        "dimer": dimer.tolist(),
    }
    state["payload_sha256"] = sha256(canonical_json(state))
    return canonical_json(state)


def decode_checkpoint(
    payload: bytes, identity: dict[str, Any], total_steps: int
) -> tuple[int, np.ndarray, np.ndarray]:
    try:
        state = json.loads(payload)
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise CheckpointInvalid(f"not complete JSON: {error}") from error
    checksum = state.pop("payload_sha256", None)
    identity_matches = all(state.get(key) == value for key, value in identity.items())
    if (
        state.get("schema") != "sema.portable-checkpoint/v2"
        or not identity_matches
        or sha256(canonical_json(state)) != checksum
    ):
        raise CheckpointInvalid("identity or checksum differs")
    try:
        step = int(state["step"])
        monomer = np.asarray(state["monomer"], dtype=state["dtype"])
        dimer = np.asarray(state["dimer"], dtype=state["dtype"])
        shape = tuple(int(value) for value in state["shape"])
    except (KeyError, TypeError, ValueError) as error:
        raise CheckpointInvalid(f"state representation invalid: {error}") from error
    if not 0 <= step <= total_steps or monomer.shape != shape or dimer.shape != shape:
        raise CheckpointInvalid("step or array shape outside protocol")
    if not np.all(np.isfinite(monomer)) or not np.all(np.isfinite(dimer)):
        raise CheckpointInvalid("non-finite state")
    return step, monomer, dimer


def write_atomic(path: Path, payload: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".tmp")
    with temporary.open("wb") as handle:
        handle.write(payload)
        handle.flush()
        os.fsync(handle.fileno())
    temporary.replace(path)


def _partition_bounds(batch: int, workers: int, partition_id: int) -> tuple[int, int]:
    start = batch * partition_id // workers
    end = batch * (partition_id + 1) // workers
    return start, end


def _distributed_worker(
    config: dict[str, Any],
    source: dict[str, Any],
    config_sha256: str,
    backend_identity_sha256: str,
    partition_id: int,
    evidence_dir: str,
    messages: Any,
    resume_path: str | None,
    stage_partial: bool,
) -> None:
    try:
        distributed = config["distributed"]
        workers = int(distributed["workers"])
        batch = int(distributed["partition_batch"])
        total_steps = int(distributed["total_steps"])
        stable_step = int(distributed["stable_step"])
        kill_step = int(distributed["kill_step"])
        start, end = _partition_bounds(batch, workers, partition_id)
        identity = checkpoint_identity(
            config_sha256,
            backend_identity_sha256,
            source["result_sha256"],
            partition_id,
            start,
            end,
        )
        pid = os.getpid()
        root = Path(evidence_dir)
        stable_path = root / f"worker-{partition_id}-stable.json"
        final_path = root / f"worker-{partition_id}-final.json"
        if resume_path is None:
            monomer, dimer = initial_numpy(config, source, end - start, np.float64)
            if stage_partial:
                monomer, dimer = run_numpy(config, source, monomer, dimer, stable_step)
                stable_payload = encode_checkpoint(identity, stable_step, monomer, dimer)
                write_atomic(stable_path, stable_payload)
                messages.put(
                    {
                        "event": "stable_checkpoint",
                        "worker": partition_id,
                        "pid": pid,
                        "path": str(stable_path),
                        "sha256": sha256(stable_payload),
                        "step": stable_step,
                    }
                )
                monomer, dimer = run_numpy(config, source, monomer, dimer, kill_step - stable_step)
                staged_payload = encode_checkpoint(identity, kill_step, monomer, dimer)
                partial_path = root / f"worker-{partition_id}-step-{kill_step}.partial"
                with partial_path.open("wb") as handle:
                    handle.write(staged_payload[: max(1, len(staged_payload) // 3)])
                    handle.flush()
                    os.fsync(handle.fileno())
                messages.put(
                    {
                        "event": "partial_checkpoint_staged",
                        "worker": partition_id,
                        "pid": pid,
                        "path": str(partial_path),
                        "bytes": partial_path.stat().st_size,
                        "intended_bytes": len(staged_payload),
                        "step": kill_step,
                    }
                )
                while True:
                    time.sleep(1.0)
            completed_steps = 0
        else:
            resume_payload = Path(resume_path).read_bytes()
            completed_steps, monomer, dimer = decode_checkpoint(resume_payload, identity, total_steps)
            messages.put(
                {
                    "event": "recovery_started",
                    "worker": partition_id,
                    "pid": pid,
                    "checkpoint_path": resume_path,
                    "checkpoint_sha256": sha256(resume_payload),
                    "resumed_step": completed_steps,
                }
            )
        monomer, dimer = run_numpy(config, source, monomer, dimer, total_steps - completed_steps)
        final_payload = encode_checkpoint(identity, total_steps, monomer, dimer)
        write_atomic(final_path, final_payload)
        messages.put(
            {
                "event": "completed",
                "worker": partition_id,
                "pid": pid,
                "checkpoint_path": str(final_path),
                "checkpoint_sha256": sha256(final_payload),
                "monomer": monomer.tolist(),
                "dimer": dimer.tolist(),
            }
        )
    except BaseException as error:
        messages.put(
            {
                "event": "worker_error",
                "worker": partition_id,
                "pid": os.getpid(),
                "error_type": type(error).__name__,
                "error": str(error),
            }
        )
        raise




def _get_message(messages: Any, deadline: float) -> dict[str, Any]:
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise WorkerProtocolError("bounded worker protocol timed out")
    try:
        return messages.get(timeout=remaining)
    except queue.Empty as error:
        raise WorkerProtocolError("bounded worker protocol timed out") from error


def distributed_recovery_evidence(
    config: dict[str, Any],
    source: dict[str, Any],
    config_sha256: str,
    backend_identity_sha256: str,
    evidence_dir: Path,
) -> dict[str, Any]:
    distributed = config["distributed"]
    workers = int(distributed["workers"])
    batch = int(distributed["partition_batch"])
    total_steps = int(distributed["total_steps"])
    victim_id = int(distributed["kill_worker"])
    timeout_s = float(distributed["timeout_s"])
    evidence_dir.mkdir(parents=True, exist_ok=True)
    start_method = "spawn" if __name__ == "portable_backend" else "fork"
    context = mp.get_context(start_method)
    messages = context.Queue()
    processes: dict[int, mp.Process] = {}
    deadline = time.monotonic() + timeout_s
    for partition_id in range(workers):
        process = context.Process(
            target=_distributed_worker,
            args=(
                config,
                source,
                config_sha256,
                backend_identity_sha256,
                partition_id,
                str(evidence_dir),
                messages,
                None,
                partition_id == victim_id,
            ),
            name=f"phase9-partition-{partition_id}",
        )
        process.start()
        processes[partition_id] = process

    completed: dict[int, dict[str, Any]] = {}
    stable_event: dict[str, Any] | None = None
    partial_event: dict[str, Any] | None = None
    killed = False
    while len(completed) < workers - 1 or partial_event is None:
        message = _get_message(messages, deadline)
        event = message.get("event")
        worker = int(message.get("worker", -1))
        if event == "worker_error":
            raise WorkerProtocolError(f"worker {worker} failed: {message.get('error')}")
        if event == "stable_checkpoint" and worker == victim_id:
            stable_event = message
        elif event == "partial_checkpoint_staged" and worker == victim_id:
            partial_event = message
            victim = processes[victim_id]
            victim.terminate()
            victim.join(max(0.1, deadline - time.monotonic()))
            killed = True
        elif event == "completed" and worker != victim_id:
            completed[worker] = message
    if stable_event is None or partial_event is None or not killed:
        raise WorkerProtocolError("victim did not publish durable and partial checkpoint evidence")
    for partition_id, process in processes.items():
        if partition_id != victim_id:
            process.join(max(0.1, deadline - time.monotonic()))
            if process.exitcode != 0:
                raise WorkerProtocolError(f"survivor {partition_id} exit code {process.exitcode}")
    victim = processes[victim_id]
    victim_exitcode = victim.exitcode
    expected_signal_exit = victim_exitcode == -signal.SIGTERM

    stable_path = Path(stable_event["path"])
    stable_payload = stable_path.read_bytes()
    corrupt_state = json.loads(stable_payload)
    corrupt_state["payload_sha256"] = "0" * 64
    corrupt_path = evidence_dir / f"worker-{victim_id}-stable.corrupt.json"
    corrupt_payload = canonical_json(corrupt_state)
    write_atomic(corrupt_path, corrupt_payload)
    partial_path = Path(partial_event["path"])
    start, end = _partition_bounds(batch, workers, victim_id)
    identity = checkpoint_identity(
        config_sha256,
        backend_identity_sha256,
        source["result_sha256"],
        victim_id,
        start,
        end,
    )
    rejected: list[dict[str, str]] = []
    selected_path: Path | None = None
    for candidate in (corrupt_path, partial_path, stable_path):
        try:
            decode_checkpoint(candidate.read_bytes(), identity, total_steps)
        except CheckpointInvalid as error:
            rejected.append({"path": str(candidate), "error_code": error.code, "sha256": sha256(candidate.read_bytes())})
        else:
            selected_path = candidate
            break
    if selected_path != stable_path:
        raise WorkerProtocolError("recovery did not fall back to last durable checkpoint")

    recovery = context.Process(
        target=_distributed_worker,
        args=(
            config,
            source,
            config_sha256,
            backend_identity_sha256,
            victim_id,
            str(evidence_dir),
            messages,
            str(selected_path),
            False,
        ),
        name=f"phase9-recovery-{victim_id}",
    )
    recovery.start()
    recovery_started: dict[str, Any] | None = None
    recovery_completed: dict[str, Any] | None = None
    while recovery_completed is None:
        message = _get_message(messages, deadline)
        if message.get("event") == "worker_error":
            raise WorkerProtocolError(f"recovery worker failed: {message.get('error')}")
        if int(message.get("worker", -1)) == victim_id and message.get("event") == "recovery_started":
            recovery_started = message
        elif int(message.get("worker", -1)) == victim_id and message.get("event") == "completed":
            recovery_completed = message
    recovery.join(max(0.1, deadline - time.monotonic()))
    if recovery.exitcode != 0 or recovery_started is None:
        raise WorkerProtocolError(f"recovery worker exit code {recovery.exitcode}")
    completed[victim_id] = recovery_completed

    max_residual = 0.0
    for partition_id in range(workers):
        partition_start, partition_end = _partition_bounds(batch, workers, partition_id)
        expected_monomer, expected_dimer = initial_numpy(
            config, source, partition_end - partition_start, np.float64
        )
        expected_monomer, expected_dimer = run_numpy(
            config, source, expected_monomer, expected_dimer, total_steps
        )
        actual_monomer = np.asarray(completed[partition_id]["monomer"], dtype=np.float64)
        actual_dimer = np.asarray(completed[partition_id]["dimer"], dtype=np.float64)
        max_residual = max(
            max_residual,
            float(np.max(np.abs(actual_monomer - expected_monomer))),
            float(np.max(np.abs(actual_dimer - expected_dimer))),
        )

    rejection_codes = [entry["error_code"] for entry in rejected]
    corruption_blocked = len(rejected) == 2 and rejection_codes == ["CheckpointInvalid", "CheckpointInvalid"]
    worker_loss_pass = (
        expected_signal_exit
        and int(partial_event["pid"]) == victim.pid
        and int(recovery_started["pid"]) != victim.pid
        and int(recovery_started["resumed_step"]) == int(distributed["stable_step"])
        and recovery.exitcode == 0
    )
    distributed_pass = (
        worker_loss_pass
        and corruption_blocked
        and max_residual <= float(config["validation"]["max_distributed_residual_micromolar"])
        and len(completed) == workers
    )
    checkpoint_manifest = {
        "stable_checkpoint_sha256": stable_event["sha256"],
        "partial_checkpoint_sha256": sha256(partial_path.read_bytes()),
        "corrupt_checkpoint_sha256": sha256(corrupt_payload),
        "recovery_checkpoint_sha256": recovery_completed["checkpoint_sha256"],
        "completed_checkpoint_sha256": {
            str(worker): completed[worker]["checkpoint_sha256"] for worker in sorted(completed)
        },
    }
    return {
        "distributed_evidence_kind": "local_multiprocess_partitioned",
        "multiprocessing_start_method": start_method,
        "distributed_worker_count": workers,
        "distributed_partition_batch": batch,
        "distributed_total_steps": total_steps,
        "worker_pids": [processes[index].pid for index in sorted(processes)],
        "survivor_worker_ids": [index for index in sorted(processes) if index != victim_id],
        "survivor_worker_pids": [
            processes[index].pid for index in sorted(processes) if index != victim_id
        ],
        "survivor_worker_exitcodes": [
            int(processes[index].exitcode or 0) for index in sorted(processes) if index != victim_id
        ],
        "killed_worker_id": victim_id,
        "killed_worker_pid": victim.pid,
        "killed_worker_exitcode": int(victim_exitcode if victim_exitcode is not None else 0),
        "killed_worker_signal": "SIGTERM" if expected_signal_exit else "unexpected",
        "recovery_worker_pid": int(recovery.pid or 0),
        "recovery_worker_exitcode": int(recovery.exitcode or 0),
        "recovery_resumed_step": int(recovery_started["resumed_step"]),
        "stable_checkpoint_step": int(stable_event["step"]),
        "partial_checkpoint_step": int(partial_event["step"]),
        "partial_checkpoint_bytes": int(partial_event["bytes"]),
        "partial_checkpoint_intended_bytes": int(partial_event["intended_bytes"]),
        "rejected_checkpoint_count": len(rejected),
        "rejected_checkpoint_error_codes": rejection_codes,
        "checkpoint_manifest_sha256": sha256(canonical_json(checkpoint_manifest)),
        "distributed_residual_micromolar": max_residual,
        "corrupt_checkpoint_blocked": corruption_blocked,
        "partial_checkpoint_blocked": corruption_blocked,
        "worker_loss_failure_validated": worker_loss_pass,
        "same_node_distributed_process_pass": distributed_pass,
        "distributed_validated": False,
        "cross_node_distributed_validated": False,
        "checkpoint_pass": distributed_pass,
    }


def device_loss_evidence(
    config: dict[str, Any],
    source: dict[str, Any],
    baseline_monomer: np.ndarray | None,
    baseline_dimer: np.ndarray | None,
    mps_available: bool,
) -> dict[str, Any]:
    if not mps_available:
        return {
            "device_loss_evidence_kind": "unavailable_mps_not_injected",
            "device_loss_injection_attempted": False,
            "device_loss_injection_observed": False,
            "device_loss_recovery_pass": False,
            "device_loss_recovery_residual_micromolar": 0.0,
            "device_loss_failure_validated": False,
            "physical_device_loss_observed": False,
            "physical_device_loss_validated": False,
        }
    attempted = False
    observed = False
    recovered_monomer: np.ndarray | None = None
    recovered_dimer: np.ndarray | None = None
    try:
        attempted = True
        raise DeviceLossInjected("adapter fault injected before MPS dispatch")
    except DeviceLossInjected:
        observed = True
        torch.mps.empty_cache()
        recovered_monomer, recovered_dimer, _, _, _ = benchmark_mps(config, source)
    residual = max(
        float(np.max(np.abs(recovered_monomer - baseline_monomer))),
        float(np.max(np.abs(recovered_dimer - baseline_dimer))),
    )
    recovery_pass = observed and residual <= float(config["validation"]["max_concentration_residual_micromolar"])
    return {
        "device_loss_evidence_kind": "adapter_injected_mps_dispatch_loss",
        "device_loss_injection_attempted": attempted,
        "device_loss_injection_observed": observed,
        "device_loss_recovery_pass": recovery_pass,
        "device_loss_recovery_residual_micromolar": residual,
        "device_loss_failure_validated": recovery_pass,
        "physical_device_loss_observed": False,
        "physical_device_loss_validated": False,
    }


def phase9_admission_pass(
    local_technical_pass: bool,
    direct_parity_pass: bool,
    cross_node_distributed_validated: bool,
    physical_device_loss_validated: bool,
    sema_bridge_zero_copy_validated: bool,
) -> bool:
    return (
        local_technical_pass
        and direct_parity_pass
        and cross_node_distributed_validated
        and physical_device_loss_validated
        and sema_bridge_zero_copy_validated
    )


def backend_identity(config: dict[str, Any]) -> tuple[dict[str, Any], str]:
    source_payload = Path(__file__).read_bytes()
    contract_payload = (PROJECT_ROOT / "src" / "portable.sema").read_bytes()
    identity = {
        "cpu_backend": config["cpu"]["backend"],
        "cpu_device": config["cpu"]["device"],
        "gpu_backend": config["gpu"]["backend"],
        "gpu_device": config["gpu"]["device"],
        "numpy_version": importlib.metadata.version("numpy"),
        "torch_version": importlib.metadata.version("torch"),
        "python_version": platform.python_version(),
        "machine": platform.machine(),
        "portable_backend_source_sha256": sha256(source_payload),
        "sema_contract_source_sha256": sha256(contract_payload),
    }
    return identity, sha256(canonical_json(identity))


def evaluate_profile(config_path: str, evidence_dir: Path) -> tuple[dict[str, Any], dict[str, Any]]:
    config, config_payload = load_config(config_path)
    config_digest = sha256(config_payload)
    source, source_artifact_digest = verify_source(config)
    validation = config["validation"]
    backend, backend_digest = backend_identity(config)
    profile_identity_digest = sha256(
        canonical_json(
            {
                "profile_id": config["id"],
                "config_sha256": config_digest,
                "source_result_sha256": source["result_sha256"],
                "source_artifact_sha256": source_artifact_digest,
                "backend_identity_sha256": backend_digest,
            }
        )
    )
    bulk = measure_bulk_abi(config)
    cpu_monomer, cpu_dimer, cpu_timings = benchmark_cpu(config, source)
    initial_monomer, initial_dimer = initial_numpy(
        config, source, int(config["benchmark"]["batch"]), np.float32
    )
    initial_mass = float(np.mean(initial_monomer + 2.0 * initial_dimer))
    distributed = distributed_recovery_evidence(
        config, source, config_digest, backend_digest, evidence_dir
    )
    cpu_mass_residual = abs(float(np.mean(cpu_monomer + 2.0 * cpu_dimer)) - initial_mass) / initial_mass
    mps_available = bool(torch.backends.mps.is_available())
    gpu_monomer: np.ndarray | None = None
    gpu_dimer: np.ndarray | None = None
    gpu_timings: list[float] = []
    gpu_allocated_bytes = 0
    gpu_transfer_bytes = 0
    concentration_residual = 0.0
    gpu_mass_residual = 0.0
    if mps_available:
        gpu_monomer, gpu_dimer, gpu_timings, gpu_allocated_bytes, gpu_transfer_bytes = benchmark_mps(config, source)
        concentration_residual = max(
            float(np.max(np.abs(cpu_monomer - gpu_monomer))),
            float(np.max(np.abs(cpu_dimer - gpu_dimer))),
        )
        gpu_mass_residual = (
            abs(float(np.mean(gpu_monomer + 2.0 * gpu_dimer)) - initial_mass) / initial_mass
        )
    cpu_qualified = cpu_mass_residual <= float(validation["max_mass_relative_residual"])
    gpu_qualified = (
        mps_available
        and concentration_residual <= float(validation["max_concentration_residual_micromolar"])
        and gpu_mass_residual <= float(validation["max_mass_relative_residual"])
    )
    scientific_parity_pass = cpu_qualified and gpu_qualified
    device_loss = device_loss_evidence(
        config, source, gpu_monomer, gpu_dimer, mps_available
    )
    benchmark = config["benchmark"]
    updates = int(benchmark["batch"]) * int(source["voxels"]) * int(benchmark["steps"])
    cpu_p95 = p95(cpu_timings)
    gpu_p95 = p95(gpu_timings) if gpu_timings else 0.0
    single_node_pass = scientific_parity_pass and bulk["bulk_abi_pass"]
    same_node_distributed_process_pass = distributed["same_node_distributed_process_pass"]
    local_technical_pass = (
        single_node_pass
        and bulk["cpu_zero_copy"]
        and same_node_distributed_process_pass
        and distributed["checkpoint_pass"]
        and distributed["worker_loss_failure_validated"]
        and device_loss["device_loss_injection_observed"]
        and device_loss["device_loss_recovery_pass"]
    )
    phase9_admitted = phase9_admission_pass(
        local_technical_pass,
        False,
        distributed["cross_node_distributed_validated"],
        device_loss["physical_device_loss_validated"],
        bulk["sema_bridge_zero_copy_validated"],
    )
    result: dict[str, Any] = {
        "schema": "sema.portability-result/v2",
        "profile_id": config["id"],
        "profile_identity_sha256": profile_identity_digest,
        "config_sha256": config_digest,
        "source_result_sha256": source["result_sha256"],
        "source_artifact_sha256": source_artifact_digest,
        "backend_identity_sha256": backend_digest,
        "backend_source_sha256": backend["portable_backend_source_sha256"],
        "sema_contract_source_sha256": backend["sema_contract_source_sha256"],
        "numpy_version": backend["numpy_version"],
        "torch_version": backend["torch_version"],
        "python_version": backend["python_version"],
        "cpu_backend": config["cpu"]["backend"],
        "cpu_device": config["cpu"]["device"],
        "gpu_backend": config["gpu"]["backend"],
        "gpu_device": config["gpu"]["device"],
        "mps_available": mps_available,
        "mps_evidence_status": "real_measured" if mps_available else "unavailable",
        "precision": benchmark["precision"],
        "batch": int(benchmark["batch"]),
        "voxels": int(source["voxels"]),
        "steps": int(benchmark["steps"]),
        "repeats": int(benchmark["repeats"]),
        "concentration_residual_micromolar": concentration_residual,
        "cpu_mass_relative_residual": cpu_mass_residual,
        "gpu_mass_relative_residual": gpu_mass_residual,
        "cpu_p95_latency_ms": cpu_p95 * 1000.0,
        "gpu_p95_latency_ms": gpu_p95 * 1000.0,
        "cpu_throughput_voxel_steps_per_s": updates / cpu_p95,
        "gpu_throughput_voxel_steps_per_s": updates / gpu_p95 if gpu_p95 > 0.0 else 0.0,
        "gpu_allocated_bytes": gpu_allocated_bytes,
        "gpu_host_transfer_bytes": gpu_transfer_bytes,
        **bulk,
        **distributed,
        **device_loss,
        "scientific_parity_pass": scientific_parity_pass,
        "cpu_profile_qualified": cpu_qualified,
        "gpu_profile_qualified": gpu_qualified,
        "single_node_portability_pass": single_node_pass,
        "local_technical_pass": local_technical_pass,
        "portable_core_validated": phase9_admitted,
        "direct_parity_pass": False,
        "phase9_admitted": phase9_admitted,
        "phase9_validated": phase9_admitted,
        "scientific_validated": False,
        "evidence_class": "local_technical_evidence" if local_technical_pass else "implemented_unvalidated",
    }
    result["result_sha256"] = sha256(canonical_json(result))
    return result, validation


def confined_output(raw_path: str) -> Path:
    path = Path(raw_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(RUN_ROOT.resolve()):
        raise PortabilityOutputInvalid("output is outside runs")
    return path


def evidence_directory(output: Path) -> Path:
    return output.with_suffix(".evidence")


def write_result(result: dict[str, Any], validation: dict[str, Any], output_path: str) -> dict[str, Any]:
    output = confined_output(output_path)
    output.parent.mkdir(parents=True, exist_ok=True)
    payload = json.dumps(result, sort_keys=True, indent=2).encode() + b"\n"
    if len(payload) > int(validation["max_output_bytes"]):
        raise ResourceLimit("portability result exceeds output contract")
    output.write_bytes(payload)
    bridge_result = dict(result)
    bridge_result["result_path"] = str(output)
    return bridge_result


def write_oracle(config_path: str, output_path: str) -> dict[str, Any]:
    output = confined_output(output_path)
    result, validation = evaluate_profile(config_path, evidence_directory(output))
    return write_result(result, validation, output_path)


def run_profile(config_path: str, oracle_path: str, output_path: str) -> dict[str, Any]:
    output = confined_output(output_path)
    result, validation = evaluate_profile(config_path, evidence_directory(output))
    oracle_file, oracle_payload = confined_file(
        oracle_path, RUN_ROOT, int(validation["max_output_bytes"])
    )
    try:
        oracle = json.loads(oracle_payload)
    except json.JSONDecodeError as error:
        raise PortabilityOracleInvalid(str(error)) from error
    expected = oracle.get("result_sha256")
    if oracle.get("schema") != result["schema"] or len(expected or "") != 64:
        raise PortabilityOracleInvalid("direct oracle identity differs")
    actual = sha256(
        canonical_json(
            {key: value for key, value in oracle.items() if key != "result_sha256"}
        )
    )
    if actual != expected:
        raise PortabilityOracleInvalid("direct oracle digest differs")
    parity_fields = (
        "concentration_residual_micromolar",
        "cpu_mass_relative_residual",
        "gpu_mass_relative_residual",
        "bulk_checksum_residual",
        "distributed_residual_micromolar",
        "device_loss_recovery_residual_micromolar",
    )
    direct_residual = max(abs(float(result[field]) - float(oracle[field])) for field in parity_fields)
    identity_fields = (
        "profile_identity_sha256",
        "config_sha256",
        "source_result_sha256",
        "source_artifact_sha256",
        "backend_identity_sha256",
        "backend_source_sha256",
        "sema_contract_source_sha256",
    )
    gate_fields = (
        "mps_available",
        "mps_evidence_status",
        "bulk_abi_pass",
        "cpu_zero_copy",
        "gpu_zero_copy",
        "scientific_parity_pass",
        "cpu_profile_qualified",
        "gpu_profile_qualified",
        "checkpoint_pass",
        "corrupt_checkpoint_blocked",
        "partial_checkpoint_blocked",
        "worker_loss_failure_validated",
        "distributed_validated",
        "cross_node_distributed_validated",
        "same_node_distributed_process_pass",
        "device_loss_evidence_kind",
        "device_loss_failure_validated",
        "physical_device_loss_validated",
        "sema_bridge_zero_copy_validated",
        "local_technical_pass",
        "phase9_admitted",
        "portable_core_validated",
    )
    direct_parity_pass = (
        all(result[field] == oracle.get(field) for field in identity_fields)
        and all(result[field] == oracle.get(field) for field in gate_fields)
        and direct_residual <= float(validation["max_direct_residual"])
    )
    result["direct_oracle_result_sha256"] = expected
    result["direct_oracle_artifact_sha256"] = sha256(oracle_payload)
    result["direct_oracle_path"] = logical_project_path(oracle_file)
    result["direct_residual"] = direct_residual
    result["direct_parity_pass"] = direct_parity_pass
    phase9_admitted = phase9_admission_pass(
        result["local_technical_pass"],
        direct_parity_pass,
        result["cross_node_distributed_validated"],
        result["physical_device_loss_validated"],
        result["sema_bridge_zero_copy_validated"],
    )
    result["phase9_admitted"] = phase9_admitted
    result["phase9_validated"] = phase9_admitted
    result["portable_core_validated"] = phase9_admitted
    result["evidence_class"] = (
        "local_technical_evidence" if result["local_technical_pass"] else "implemented_unvalidated"
    )
    result.pop("result_sha256", None)
    result["result_sha256"] = sha256(canonical_json(result))
    return write_result(result, validation, output_path)
