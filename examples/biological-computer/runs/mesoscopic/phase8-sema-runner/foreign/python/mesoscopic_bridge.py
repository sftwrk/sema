from __future__ import annotations

import importlib.util
import os
from pathlib import Path

PROJECT_ROOT = Path(
    os.environ.get("BIOLOGICAL_COMPUTER_ROOT", Path(__file__).resolve().parents[5])
).resolve()
BACKEND = PROJECT_ROOT / "foreign" / "python" / "mesoscopic_backend.py"
SPEC = importlib.util.spec_from_file_location("phase8_mesoscopic_backend", BACKEND)
if SPEC is None or SPEC.loader is None:
    raise ImportError("MesoscopicAdapterUnavailable: Phase 8 backend loader unavailable")
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)
run_profile = MODULE.run_profile
