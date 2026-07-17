from __future__ import annotations

import importlib
from typing import Any


def openmm_module() -> Any:
    return importlib.import_module("openmm")


def backend_probe() -> dict[str, Any]:
    try:
        openmm = openmm_module()
    except ModuleNotFoundError as error:
        if error.name != "openmm":
            raise
        return {
            "available": False,
            "engine": "OpenMM",
            "version": "unavailable",
            "platforms": [],
            "detail": "OpenMM is not installed in the selected Python environment",
        }
    platforms = [
        openmm.Platform.getPlatform(index).getName()
        for index in range(openmm.Platform.getNumPlatforms())
    ]
    return {
        "available": True,
        "engine": "OpenMM",
        "version": openmm.version.full_version,
        "platforms": platforms,
        "detail": "real OpenMM import and platform enumeration succeeded",
    }
