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


def run_profile(config_path: str, direct_path: str, output_path: str) -> dict[str, Any]:
    return BACKEND.run_profile(config_path, direct_path, output_path)
