from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

PROJECT = Path("/Users/xpitfire/workspace/cortex/sema/examples/biological-computer")
FOREIGN = PROJECT / "foreign/python"
BACKEND = FOREIGN / "physicell_backend.py"
sys.path.insert(0, str(FOREIGN))
SPEC = importlib.util.spec_from_file_location("physicell_qualification_backend", BACKEND)
if SPEC is None or SPEC.loader is None:
    raise ImportError("PhysiCellAdapterUnavailable: backend loader unavailable")
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)
run_profile = MODULE.run_profile
