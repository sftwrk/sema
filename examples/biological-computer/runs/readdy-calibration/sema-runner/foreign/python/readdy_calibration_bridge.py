from __future__ import annotations

import importlib.util
import sys
from pathlib import Path
from typing import Any

PROJECT_ROOT = Path(__file__).resolve().parents[5]
SITE_PACKAGES = PROJECT_ROOT / ".venv/lib/python3.12/site-packages"
if str(SITE_PACKAGES) not in sys.path:
    sys.path.insert(0, str(SITE_PACKAGES))
BACKEND_PATH = PROJECT_ROOT / "foreign/python/readdy_calibration_backend.py"
SPEC = importlib.util.spec_from_file_location("readdy_calibration_backend", BACKEND_PATH)
if SPEC is None or SPEC.loader is None:
    raise RuntimeError("ReaddyCalibrationBridgeInvalid: backend cannot be loaded")
BACKEND = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BACKEND)


class ReaddyCalibrationBridgePathInvalid(ValueError):
    """A runner path was not a confined project-relative logical path."""


def _project_path(raw_path: str) -> str:
    logical_path = Path(raw_path)
    if logical_path.is_absolute():
        raise ReaddyCalibrationBridgePathInvalid(
            "ReaddyCalibrationBridgePathInvalid: absolute paths are forbidden"
        )
    resolved = (PROJECT_ROOT / logical_path).resolve()
    if not resolved.is_relative_to(PROJECT_ROOT):
        raise ReaddyCalibrationBridgePathInvalid(
            "ReaddyCalibrationBridgePathInvalid: path escapes the biological project"
        )
    return str(resolved)


def run_profile(config_path: str, direct_path: str, output_path: str) -> dict[str, Any]:
    return BACKEND.run_profile(
        _project_path(config_path),
        _project_path(direct_path),
        _project_path(output_path),
    )
