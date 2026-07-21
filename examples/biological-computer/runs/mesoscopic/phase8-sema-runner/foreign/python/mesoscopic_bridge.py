from __future__ import annotations

import importlib.util
from pathlib import Path

BACKEND = Path("/Users/xpitfire/workspace/cortex/sema/examples/biological-computer/foreign/python/mesoscopic_backend.py")
SPEC = importlib.util.spec_from_file_location("phase8_mesoscopic_backend", BACKEND)
if SPEC is None or SPEC.loader is None:
    raise ImportError("MesoscopicAdapterUnavailable: Phase 8 backend loader unavailable")
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)
run_profile = MODULE.run_profile
