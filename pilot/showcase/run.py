"""Launch the live Sema adaptive-dynamics showcase."""

from __future__ import annotations

import argparse
import json
import time
from pathlib import Path
from typing import Any

from sema_runtime import SemaShowcase, ShowcaseConfig
from visualization import RerunShowcase


def _parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Solve the bounded adaptive-dynamics pilot tick-by-tick in Sema and stream it to Rerun.",
    )
    parser.add_argument(
        "--viewer",
        choices=("native", "web", "none"),
        default="native",
        help="Rerun viewer transport (default: native)",
    )
    parser.add_argument(
        "--output",
        type=Path,
        help="write an .rrd recording when --viewer none is selected",
    )
    parser.add_argument(
        "--hz",
        type=float,
        default=4.0,
        help="live tick rate in frames per second (default: 4)",
    )
    parser.add_argument(
        "--no-sleep",
        action="store_true",
        help="compute without wall-clock pacing (recording and verification mode)",
    )
    parser.add_argument(
        "--no-browser",
        action="store_true",
        help="serve the web viewer without opening a browser",
    )
    parser.add_argument(
        "--grpc-port",
        type=int,
        default=9877,
        help="Rerun data port for web mode (default: 9877)",
    )
    parser.add_argument(
        "--web-port",
        type=int,
        default=9090,
        help="local browser viewer port (default: 9090)",
    )
    parser.add_argument(
        "--exit-after-run",
        action="store_true",
        help="stop the web server after the final frame instead of waiting for Enter",
    )
    args = parser.parse_args()
    if args.viewer == "none" and args.output is None:
        parser.error("--viewer none requires --output <recording.rrd>")
    if not 0 < args.grpc_port < 65536 or not 0 < args.web_port < 65536:
        parser.error("--grpc-port and --web-port must be in [1, 65535]")
    return args


def _print_events(frame: dict[str, Any]) -> None:
    for event in frame["events"]:
        print(
            f"[step {frame['step']:02d}] {event['visibility']}:{event['kind']} — {event['reason']}",
        )


def _summary(frame: dict[str, Any]) -> dict[str, Any]:
    candidates = frame["candidates"]
    parameter = candidates["parameter"]
    structural = candidates["structural"]
    return {
        "engine": "Sema in-process",
        "frames": frame["semantics"]["causal_prefix_samples"],
        "detection_step": frame["detector"]["detected_step"],
        "adaptation_step": candidates["adaptation_step"],
        "recovery_step": frame["horizon"]["recovery_step"],
        "active_model": frame["active_model"]["id"],
        "parameter_status": None if parameter is None else parameter["status"],
        "structural_status": None if structural is None else structural["status"],
        "reliable_horizon_steps": frame["horizon"]["steps"],
        "final_decision": frame["decision"]["action"],
        "final_truth": frame["truth"],
    }


def main() -> None:
    args = _parse_args()
    config = ShowcaseConfig(playback_hz=args.hz)
    viewer = RerunShowcase(
        playback_hz=config.playback_hz,
        viewer=args.viewer,
        output=args.output,
        open_browser=not args.no_browser,
        grpc_port=args.grpc_port,
        web_port=args.web_port,
    )
    try:
        with SemaShowcase() as sema:
            envelope = sema.initialize(config)
            while True:
                frame = envelope["frame"]
                viewer.log_frame(frame)
                _print_events(frame)
                if envelope["done"]:
                    break
                if not args.no_sleep:
                    time.sleep(1.0 / config.playback_hz)
                envelope = sema.advance(envelope["state"])
        viewer.flush()
        print("SHOWCASE_SUMMARY=" + json.dumps(_summary(frame), sort_keys=True))
        if args.viewer == "web" and not args.exit_after_run:
            try:
                input("[showcase] web viewer live; press Enter to stop\n")
            except EOFError:
                print("[showcase] stdin unavailable; web server stopping")
    finally:
        viewer.close()


if __name__ == "__main__":
    main()
