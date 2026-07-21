"""Persistent governed Cortex proposal adapter for the biological Sema worker."""

from __future__ import annotations

import atexit
import json
import math
import sys
import tempfile
import threading
from pathlib import Path
from typing import Any

_REPO_SRC = Path(__file__).resolve().parents[5] / "src"
if _REPO_SRC.is_dir():
    sys.path.insert(0, str(_REPO_SRC))

from cortex_cli.code.sdk import CortexCodeError, CortexCodeSession, CortexCodeSessionConfig  # noqa: E402

MODEL = "openai-codex/gpt-5.6-sol"
PROPOSAL_SCHEMA = "sema.biological-llm-proposal/v1"
MAX_PROMPT_CHARS = 1_200
MAX_SCENARIO_CHARS = 80

SIGNAL_SPECS: dict[str, tuple[float, float, str]] = {
    "glucose": (2.5, 25.0, "mmol/L"),
    "oxygen": (1.0, 30.0, "kPa"),
    "cytokine": (0.0, 2.0, "fraction"),
    "morphology": (0.2, 3.0, "relative"),
    "amplitude": (0.2, 3.0, "relative"),
    "attraction": (0.0, 2.0, "relative"),
    "molecular_temperature": (0.0, 4.0, "relative"),
    "bond_stiffness": (0.0, 4.0, "relative"),
    "meal_intensity": (0.0, 4.0, "relative"),
    "exercise_intensity": (0.0, 2.0, "relative"),
    "exogenous_insulin_micro_u_ml_day": (0.0, 5_000.0, "microU/mL/day"),
    "immune_shielding": (0.0, 1.0, "fraction"),
    "graft_target_mg": (0.0, 500.0, "mg"),
    "physiology_seconds_per_real_second": (1.0, 86_400.0, "model-s/real-s"),
}

PARAMETER_SPECS: dict[str, tuple[float, float, str]] = {
    "glucose_inflow_mg_dl_day": (300.0, 1_600.0, "mg/dL/day"),
    "insulin_sensitivity_ml_micro_u_day": (0.05, 2.0, "mL/microU/day"),
    "glucose_effectiveness_per_day": (0.1, 4.0, "1/day"),
    "insulin_secretion_micro_u_ml_day_mg": (5.0, 100.0, "microU/mL/day/mg"),
    "insulin_clearance_per_day": (50.0, 1_000.0, "1/day"),
    "secretion_half_saturation_mg2_dl2": (500.0, 10_000.0, "mg2/dL2"),
    "beta_death_per_day": (0.0, 0.5, "1/day"),
    "beta_growth_dl_mg_day": (0.0, 0.005, "dL/mg/day"),
    "beta_glucotoxicity_dl2_mg2_day": (0.0, 0.0001, "dL2/mg2/day"),
    "immune_activation_per_day": (0.0, 10.0, "1/day"),
    "immune_clearance_per_day": (0.0, 10.0, "1/day"),
    "immune_kill_per_day": (0.0, 1.0, "1/day"),
    "cytokine_release_per_day": (0.0, 10.0, "1/day"),
    "cytokine_clearance_per_day": (0.0, 10.0, "1/day"),
    "regulatory_recovery_per_day": (0.0, 10.0, "1/day"),
    "graft_engraftment_per_day": (0.0, 10.0, "1/day"),
    "graft_rejection_per_day": (0.0, 1.0, "1/day"),
}

_session_lock = threading.Lock()
_session: CortexCodeSession | None = None
_workspace: tempfile.TemporaryDirectory[str] | None = None


class ProposalError(ValueError):
    """A request or model result violated the proposal-only contract."""


def _bounded_text(value: object, maximum: int, field: str) -> str:
    if not isinstance(value, str) or not value or len(value) > maximum:
        raise ProposalError(f"{field} is invalid")
    return value


def _bounded_text_list(value: object, field: str) -> list[str]:
    if not isinstance(value, list) or len(value) > 4:
        raise ProposalError(f"{field} is invalid")
    return [_bounded_text(entry, 180, field) for entry in value]


def _validate_request(payload: object) -> dict[str, Any]:
    if not isinstance(payload, dict) or set(payload) != {
        "prompt",
        "scenario_id",
        "program",
        "physiology",
    }:
        raise ProposalError("proposal request fields are invalid")
    prompt = _bounded_text(payload["prompt"], MAX_PROMPT_CHARS, "prompt")
    scenario_id = _bounded_text(payload["scenario_id"], MAX_SCENARIO_CHARS, "scenario_id")
    program = payload["program"]
    physiology = payload["physiology"]
    if not isinstance(program, dict) or program.get("schema") != "sema.biological-program-state/v2":
        raise ProposalError("Sema program context is invalid")
    if (
        not isinstance(physiology, dict)
        or physiology.get("schema") != "sema.metabolic-immune-observation/v1"
    ):
        raise ProposalError("Sema physiology context is invalid")
    return {
        "prompt": prompt,
        "scenario_id": scenario_id,
        "program": program,
        "physiology": physiology,
    }


def _spec_text(specs: dict[str, tuple[float, float, str]]) -> str:
    return json.dumps(specs, sort_keys=True, separators=(",", ":"))


def _proposal_prompt(request: dict[str, Any]) -> str:
    context = json.dumps(
        {
            "scenario_id": request["scenario_id"],
            "program": request["program"],
            "physiology": request["physiology"],
        },
        sort_keys=True,
        separators=(",", ":"),
    )
    return (
        "You are a proposal-only scientific model editor. Do not use tools. Do not output code, "
        "Sema source, shell, prose outside JSON, clinical advice, or executable text. Translate "
        "the user objective into 1..6 bounded data edits for a non-clinical simulation. Preserve "
        "the published equation topology; only choose known signals or coefficients. Return "
        "exactly one JSON object with keys summary, rationale, assumptions, warnings, operations. "
        "summary and rationale must be non-empty strings of at most 240 and 900 characters; "
        "assumptions and warnings must be arrays of at most four non-empty strings, each at most "
        "180 characters. Every operation must have exactly kind, name, value, unit. Names and "
        "units must be copied verbatim from the allowed specs. A signal requires kind set_signal; "
        "a coefficient requires kind set_parameter. Values must be finite and inside inclusive "
        "bounds. Allowed signal specs [minimum,maximum,unit]: "
        f"{_spec_text(SIGNAL_SPECS)}. Allowed parameter specs [minimum,maximum,unit]: "
        f"{_spec_text(PARAMETER_SPECS)}. User objective: {request['prompt']}. "
        f"Sema-owned context: {context}"
    )


def _validate_operation(operation: object) -> dict[str, Any]:
    if not isinstance(operation, dict) or set(operation) != {"kind", "name", "value", "unit"}:
        raise ProposalError("operation fields are invalid")
    kind = operation["kind"]
    name = operation["name"]
    value = operation["value"]
    unit = operation["unit"]
    specs = SIGNAL_SPECS if kind == "set_signal" else PARAMETER_SPECS if kind == "set_parameter" else None
    if specs is None or not isinstance(name, str) or name not in specs:
        raise ProposalError("operation kind or name is unsupported")
    minimum, maximum, expected_unit = specs[name]
    if (
        isinstance(value, bool)
        or not isinstance(value, (int, float))
        or not math.isfinite(value)
        or value < minimum
        or value > maximum
        or unit != expected_unit
    ):
        raise ProposalError(f"operation {name} is outside its Sema unit/bound contract")
    return {"kind": kind, "name": name, "value": float(value), "unit": expected_unit}


def _validate_proposal(candidate: object) -> dict[str, Any]:
    if not isinstance(candidate, dict) or set(candidate) != {
        "summary",
        "rationale",
        "assumptions",
        "warnings",
        "operations",
    }:
        raise ProposalError("proposal fields are invalid")
    operations = candidate["operations"]
    if not isinstance(operations, list) or not 1 <= len(operations) <= 6:
        raise ProposalError("proposal must contain 1..6 operations")
    return {
        "schema": PROPOSAL_SCHEMA,
        "provider": "Cortex",
        "harness": "omp",
        "model": MODEL,
        "summary": _bounded_text(candidate["summary"], 240, "summary"),
        "rationale": _bounded_text(candidate["rationale"], 900, "rationale"),
        "assumptions": _bounded_text_list(candidate["assumptions"], "assumptions"),
        "warnings": _bounded_text_list(candidate["warnings"], "warnings"),
        "operations": [_validate_operation(operation) for operation in operations],
        "requires_explicit_apply": True,
        "scientific_validated": False,
    }


def _decode_proposal(output: str) -> dict[str, Any]:
    try:
        candidate = json.loads(
            output.strip(),
            parse_constant=lambda token: (_ for _ in ()).throw(ProposalError(token)),
        )
    except (json.JSONDecodeError, ProposalError) as error:
        raise ProposalError("model returned malformed proposal JSON") from error
    return _validate_proposal(candidate)


def _get_session() -> CortexCodeSession:
    global _session, _workspace
    with _session_lock:
        if _session is None:
            _workspace = tempfile.TemporaryDirectory(prefix="sema-cortex-proposal-")
            workspace = Path(_workspace.name)
            workspace.chmod(0o700)
            control_state = workspace / ".cortex-control"
            control_state.mkdir(mode=0o700)
            policy_path = control_state / "policies.json"
            policy_path.write_text(
                json.dumps(
                    {
                        "policies": [
                            {
                                "id": "sema-agent",
                                "capabilities": ["harness.session"],
                            }
                        ]
                    },
                    separators=(",", ":"),
                ),
                encoding="utf-8",
            )
            policy_path.chmod(0o600)
            # Sema already starts the persistent python.inline worker through its OS sandbox.
            # A nested sandbox-exec is rejected with EPERM; the child inherits that outer
            # confinement while Cortex independently restricts writes to this private workspace.
            _session = CortexCodeSession(
                CortexCodeSessionConfig(
                    workspace=workspace,
                    harness="omp",
                    model=MODEL,
                    effort="high",
                    policy="sema-agent",
                    control_state_dir=control_state,
                    sandbox=False,
                    max_prompt_bytes=32_768,
                    max_response_bytes=65_536,
                    max_diagnostic_bytes=65_536,
                    request_timeout_s=90.0,
                )
            )
        return _session


def _discard_session() -> None:
    global _session, _workspace
    with _session_lock:
        if _session is not None:
            _session.close()
            _session = None
        if _workspace is not None:
            _workspace.cleanup()
            _workspace = None


atexit.register(_discard_session)


def propose_cortex_backend(payload: object) -> dict[str, Any]:
    """Return typed ok/error data so foreign failures never cross into the Sema service."""
    try:
        request = _validate_request(payload)
        output = _get_session().propose(_proposal_prompt(request))
        return {"ok": True, "proposal": _decode_proposal(output)}
    except ProposalError as error:
        return {"ok": False, "error": "CortexProposalInvalid", "detail": str(error)[:240]}
    except CortexCodeError:
        _discard_session()
        return {
            "ok": False,
            "error": "CortexProposalUnavailable",
            "detail": "governed Cortex proposal session is unavailable",
        }
    except Exception:
        _discard_session()
        return {
            "ok": False,
            "error": "CortexProposalUnavailable",
            "detail": "governed Cortex proposal session failed closed",
        }
