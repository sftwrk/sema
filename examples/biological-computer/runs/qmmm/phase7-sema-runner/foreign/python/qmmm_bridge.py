from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[5]
SITE_PACKAGES = ROOT / ".venv/lib/python3.12/site-packages"
if not SITE_PACKAGES.is_dir():
    raise ImportError("QmmmMulticodeAdapterUnavailable: pinned project environment absent")
sys.path.insert(0, str(SITE_PACKAGES))
BACKEND = ROOT / "foreign/python/qmmm_multicode_backend.py"
SPEC = importlib.util.spec_from_file_location("phase7_qmmm_multicode_backend", BACKEND)
if SPEC is None or SPEC.loader is None:
    raise ImportError("QmmmMulticodeAdapterUnavailable: Phase 7 backend loader unavailable")
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)
run_profile = MODULE.run_profile
