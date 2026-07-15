"""In-process Python host for the Sema showcase JSON API."""

from __future__ import annotations

import importlib
import json
import subprocess
import sys
from dataclasses import asdict, dataclass
from pathlib import Path
from types import ModuleType
from typing import Any

SHOWCASE_DIR = Path(__file__).resolve().parent
PILOT_DIR = SHOWCASE_DIR.parent
SEMA_DIR = PILOT_DIR.parent
NATIVE_MODULE = "sema_lang_native"
ENVELOPE_SCHEMA = "sema.adaptive-showcase/v1"
FRAME_SCHEMA = "sema.adaptive-showcase/frame-v1"


@dataclass(frozen=True)
class ShowcaseConfig:
    steps: int = 40
    shift_step: int = 18
    calibration_count: int = 8
    dt: float = 0.02
    forcing: float = 8.0
    error_limit: float = 0.05
    playback_hz: float = 4.0

    def validate(self) -> None:
        if not 16 < self.steps <= 256:
            raise ValueError("steps must be in [17, 256]")
        if not self.calibration_count < self.shift_step <= self.steps - 12:
            raise ValueError("shift_step must follow calibration and leave 12 recovery steps")
        if not 4 <= self.calibration_count < self.shift_step:
            raise ValueError("calibration_count must be at least 4 and precede the shift")
        if self.dt <= 0.0 or self.error_limit <= 0.0:
            raise ValueError("dt and error_limit must be positive")
        if abs(self.forcing) > 64.0:
            raise ValueError("forcing must be within the bounded pilot domain")
        if not 0.0 < self.playback_hz <= 120.0:
            raise ValueError("playback_hz must be in (0, 120]")


def _build_native_module() -> None:
    manifest = SEMA_DIR / "crates" / "sema-py" / "Cargo.toml"
    command = [
        sys.executable,
        "-m",
        "maturin",
        "develop",
        "--release",
        "--locked",
        "--manifest-path",
        str(manifest),
    ]
    print("[showcase] building the in-process Sema extension once")
    subprocess.run(command, cwd=SEMA_DIR, check=True)


def load_native_module() -> ModuleType:
    try:
        return importlib.import_module(NATIVE_MODULE)
    except ModuleNotFoundError as error:
        if error.name != NATIVE_MODULE:
            raise
    _build_native_module()
    importlib.invalidate_caches()
    return importlib.import_module(NATIVE_MODULE)


def _decode_envelope(encoded: str) -> dict[str, Any]:
    envelope = json.loads(encoded)
    if envelope["schema"] != ENVELOPE_SCHEMA:
        raise ValueError(f"unexpected showcase envelope schema: {envelope['schema']}")
    frame = envelope["frame"]
    if frame["schema"] != FRAME_SCHEMA:
        raise ValueError(f"unexpected showcase frame schema: {frame['schema']}")
    if frame["semantics"]["causal_prefix_samples"] != frame["step"] + 1:
        raise ValueError("Sema returned a non-causal showcase prefix")
    return envelope


class SemaShowcase:
    """A loaded Sema project whose opaque state crosses JSON between ticks."""

    def __init__(self, project_dir: Path = PILOT_DIR) -> None:
        native = load_native_module()
        self._project = native.SemaProject(str(project_dir))

    def initialize(self, config: ShowcaseConfig) -> dict[str, Any]:
        config.validate()
        encoded = self._project.call("initialize", json.dumps(asdict(config)), "showcase")
        return _decode_envelope(encoded)

    def advance(self, state: dict[str, Any]) -> dict[str, Any]:
        encoded_state = json.dumps(state, separators=(",", ":"))
        encoded = self._project.call("advance", encoded_state, "showcase")
        return _decode_envelope(encoded)

    def close(self) -> None:
        self._project.close()

    def __enter__(self) -> SemaShowcase:
        return self

    def __exit__(self, *_: object) -> None:
        self.close()
