#!/usr/bin/env python3
"""Run the optional FreeCAD authoring generator through its console runtime."""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
GENERATOR = ROOT / "tools" / "generate-mechanical-assembly.py"
MACOS_FREECADCMD = Path("/Applications/FreeCAD.app/Contents/Resources/bin/freecadcmd")


def resolve_tool(name: str, fallback: Path | None = None) -> Path:
    configured = os.environ.get(f"CIRCUITFRAME_{name.upper()}")
    candidate = configured or shutil.which(name)
    if candidate:
        return Path(candidate).resolve()
    if fallback and fallback.is_file():
        return fallback
    raise SystemExit(f"Missing {name}; install it or set CIRCUITFRAME_{name.upper()}.")


def main() -> None:
    freecadcmd = resolve_tool("freecadcmd", MACOS_FREECADCMD)
    assimp = resolve_tool("assimp")
    if sys.argv[1:] == ["--check"]:
        print(f"freecadcmd={freecadcmd}")
        print(f"assimp={assimp}")
        return
    if sys.argv[1:]:
        raise SystemExit("usage: run-freecad-generator.py [--check]")
    scope = {"__file__": str(GENERATOR), "__name__": "__main__"}
    statement = f"scope={scope!r}; exec(compile(open(scope['__file__']).read(), scope['__file__'], 'exec'), scope)"
    environment = {**os.environ, "PATH": f"{assimp.parent}{os.pathsep}{os.environ.get('PATH', '')}"}
    subprocess.run([freecadcmd, "-c"], cwd=ROOT, env=environment, input=f"{statement}\n", text=True, check=True)


if __name__ == "__main__":
    main()
