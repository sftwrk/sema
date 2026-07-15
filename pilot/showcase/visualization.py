"""Rerun projection for live Sema adaptive-dynamics frames."""

from __future__ import annotations

import webbrowser
from pathlib import Path
from typing import Any
from urllib.parse import quote

import rerun as rr
import rerun.blueprint as rrb

from embodiment import log_drone_frame, log_drone_model

Color = tuple[int, int, int, int]

BACKGROUND: Color = (4, 9, 17, 255)
CYAN: Color = (68, 221, 255, 255)
MINT: Color = (72, 255, 187, 255)
AMBER: Color = (255, 181, 71, 255)
RED: Color = (255, 79, 112, 255)
WHITE: Color = (235, 246, 255, 255)
VIOLET: Color = (183, 133, 255, 255)

PHASE_COLORS: dict[str, Color] = {
    "calibrating": VIOLET,
    "nominal": CYAN,
    "shifted": RED,
    "adapting": AMBER,
    "recovered": MINT,
    "complete": WHITE,
}

EVENT_COLORS: dict[str, Color] = {
    "critical": RED,
    "warning": AMBER,
    "success": MINT,
}


def _point(value: dict[str, Any]) -> list[float]:
    return [float(value["x"]), float(value["y"]), float(value["z"])]


def _scene(
    name: str,
    contents: list[str],
    position: list[float],
    look_target: list[float],
) -> rrb.Spatial3DView:
    return rrb.Spatial3DView(
        origin="/world",
        contents=contents,
        name=name,
        background=BACKGROUND,
        line_grid=True,
        eye_controls=rrb.EyeControls3D(
            position=position,
            look_target=look_target,
            eye_up=[0.0, 0.0, 1.0],
            spin_speed=0.025,
        ),
    )


def _blueprint(playback_hz: float) -> rrb.Blueprint:
    trajectory_scene = _scene(
        "MODE // PURE DYNAMICS",
        ["/world/**", "- /world/embodiment/**"],
        [62.0, -82.0, 52.0],
        [0.0, 0.0, 25.0],
    )
    embodied_scene = _scene(
        "MODE // AUTONOMOUS VEHICLE",
        ["/world/**", "- /world/agent/**"],
        [34.0, -50.0, 38.0],
        [0.0, 0.0, 20.0],
    )
    status = rrb.TextDocumentView(
        origin="/status",
        contents="/status/**",
        name="SEMA // EPISTEMIC STATE",
    )
    residuals = rrb.TimeSeriesView(
        origin="/metrics/residual",
        contents="/metrics/residual/**",
        name="MODEL ERROR // LIVE EVIDENCE",
        plot_legend="LeftTop",
    )
    reliability = rrb.TimeSeriesView(
        origin="/metrics/reliability",
        contents="/metrics/reliability/**",
        name="RELIABLE HORIZON // POLICY GATE",
        plot_legend="LeftTop",
    )
    audit = rrb.TextLogView(
        origin="/audit",
        contents="/audit/**",
        name="CAUSAL AUDIT STREAM",
    )
    return rrb.Blueprint(
        rrb.Horizontal(
            rrb.Tabs(
                trajectory_scene,
                embodied_scene,
                active_tab=0,
                name="LIVE 3D MODE",
            ),
            rrb.Vertical(
                status,
                residuals,
                reliability,
                audit,
                row_shares=[1.45, 1.0, 1.0, 1.15],
            ),
            column_shares=[2.15, 1.0],
        ),
        rrb.BlueprintPanel(state="hidden"),
        rrb.SelectionPanel(state="hidden"),
        rrb.TimePanel(
            state="collapsed",
            timeline="step",
            fps=playback_hz,
            play_state="following",
        ),
    )


def _configure_series() -> None:
    series = [
        ("metrics/residual/static_model", RED, "Static equation"),
        ("metrics/residual/parameter_only", AMBER, "Parameter-only refit"),
        ("metrics/residual/adaptive_runtime", CYAN, "Adaptive runtime"),
        ("metrics/reliability/horizon_steps", MINT, "Reliable horizon (steps)"),
        ("metrics/reliability/uncertainty_scaled", VIOLET, "Uncertainty × 8"),
        ("metrics/reliability/support_gate", WHITE, "Policy support × 8"),
    ]
    for path, color, name in series:
        rr.log(
            path,
            rr.SeriesLines(colors=[color], widths=[2.5], names=[name]),
            static=True,
        )


def _status_markdown(frame: dict[str, Any]) -> str:
    model = frame["active_model"]
    parameters = model["parameters"]
    residuals = frame["residuals"]
    detector = frame["detector"]
    horizon = frame["horizon"]
    uncertainty = horizon["uncertainty"]
    decision = frame["decision"]
    candidates = frame["candidates"]
    candidate_note = "Awaiting a causal training and held-out validation window."
    if candidates["ready"]:
        parameter = candidates["parameter"]
        structural = candidates["structural"]
        candidate_note = (
            f"Parameter-only **{parameter['status']}** at {parameter['validation_error']:.5f}; "
            f"structural **{structural['status']}** at {structural['validation_error']:.5f}."
        )
    support = "SUPPORTED" if decision["supported"] else "WITHHELD"
    return f"""# SEMA // EPISTEMIC FLIGHT LAB

`{frame["phase"].upper()}` · step **{frame["step"]:02d}** · causal samples **{frame["semantics"]["causal_prefix_samples"]}**

| Live contract | Value |
|---|---:|
| Active equation | `{model["id"]}` / `{model["family"]}` |
| Hidden-term estimate | $f={parameters["forcing"]:.2f}$ |
| Runtime residual | **{residuals["adaptive_runtime"]:.5f}** |
| Shift score vs nominal | **{detector["standardized_score"]:.2f} σ** |
| Reliable horizon | **{horizon["steps"]} steps** / {horizon["coverage"]:.0%} coverage |
| Total uncertainty | **{uncertainty["total"]:.3f}** |

## POLICY // {support}

**{decision["action"].upper()}** — {decision["reason"]}

## STRUCTURAL SELECTION

{candidate_note}

## GUARANTEE

{frame["semantics"]["guarantee"]}. The translucent envelope is a visual mapping of the typed uncertainty components, not a confidence ellipsoid.
The **AUTONOMOUS VEHICLE** tab is an illustrative proxy driven by the same causal position, flow, uncertainty, and policy state—not a physical robot or plant simulation.

`observation → residual → detector → candidates → held-out validation → horizon → policy → audit`
"""


def _log_path(path: str, points: list[list[float]], color: Color, radius: float) -> None:
    if len(points) < 2:
        rr.log(path, rr.Clear.flat())
        return
    rr.log(path, rr.LineStrips3D([points], colors=color, radii=radius))


class RerunShowcase:
    """Projects canonical Sema frames into a prebuilt Rerun viewer."""

    def __init__(
        self,
        playback_hz: float,
        viewer: str,
        output: Path | None = None,
        open_browser: bool = True,
        grpc_port: int = 9877,
        web_port: int = 9090,
    ) -> None:
        blueprint = _blueprint(playback_hz)
        rr.init(
            "sema_epistemic_flight_lab",
            strict=True,
            default_blueprint=blueprint,
            spawn=viewer == "native",
        )
        self.web_url: str | None = None
        if viewer == "web":
            server_uri = rr.serve_grpc(grpc_port=grpc_port)
            rr.send_blueprint(blueprint, make_active=True, make_default=True)
            rr.start_web_viewer_server(web_port)
            self.web_url = f"http://127.0.0.1:{web_port}/?url={quote(server_uri, safe='')}"
            print(f"[showcase] web viewer: {self.web_url}")
            if open_browser:
                webbrowser.open(self.web_url)
        elif viewer == "none":
            if output is None:
                raise ValueError("viewer=none requires an output .rrd path")
            rr.save(output, default_blueprint=blueprint)
        _configure_series()
        rr.log("world", rr.ViewCoordinates.RIGHT_HAND_Z_UP, static=True)
        log_drone_model()
        self._truth: list[list[float]] = []
        self._observations: list[list[float]] = []

    def log_frame(self, frame: dict[str, Any]) -> None:
        step = int(frame["step"])
        if step != len(self._truth):
            raise ValueError(f"expected sequential frame {len(self._truth)}, received {step}")
        rr.set_time("step", sequence=step)
        rr.set_time("simulation_time", duration=float(frame["time"]))
        truth = _point(frame["truth"])
        observation = _point(frame["observation"])
        self._truth.append(truth)
        self._observations.append(observation)
        self._log_scene(frame, truth, observation)
        self._log_metrics(frame)
        self._log_events(frame, observation)
        rr.log(
            "status/current",
            rr.TextDocument(_status_markdown(frame), media_type="text/markdown"),
        )
        if step == 0:
            rr.log(
                "audit/runtime",
                rr.TextLog(
                    "Sema in-process runtime initialized; each frame is solved from the causal observation prefix.",
                    level="INFO",
                    color=CYAN,
                ),
            )

    def _log_scene(
        self,
        frame: dict[str, Any],
        truth: list[float],
        observation: list[float],
    ) -> None:
        phase_color = PHASE_COLORS[frame["phase"]]
        _log_path("world/truth/trajectory", self._truth, CYAN, 0.075)
        rr.log(
            "world/observations/samples",
            rr.Points3D(self._observations, colors=WHITE, radii=0.08),
        )
        label = (
            f"{frame['active_model']['family'].upper()} // "
            f"{frame['decision']['action'].upper()} // H={frame['horizon']['steps']}"
        )
        rr.log(
            "world/agent/epistemic_probe",
            rr.Points3D(
                [observation],
                colors=phase_color,
                radii=0.48,
                labels=[label],
                show_labels=True,
            ),
        )
        rr.log(
            "world/oracle/truth",
            rr.Points3D([truth], colors=CYAN, radii=0.20),
        )
        forecast = [_point(point) for point in frame["forecast_path"]]
        reliable_steps = min(int(frame["horizon"]["steps"]), len(forecast) - 1)
        reliable = forecast[: reliable_steps + 1]
        speculative = forecast[reliable_steps:]
        _log_path("world/forecast/reliable", reliable, MINT, 0.13)
        _log_path("world/forecast/speculative", speculative, AMBER, 0.055)
        vector = [forecast[1][axis] - forecast[0][axis] for axis in range(3)]
        total = float(frame["horizon"]["uncertainty"]["total"])
        log_drone_frame(
            step=int(frame["step"]),
            position=observation,
            direction=vector,
            uncertainty=total,
            supported=frame["decision"]["supported"],
            phase_color=phase_color,
        )
        rr.log(
            "world/agent/velocity",
            rr.Arrows3D(
                origins=[observation],
                vectors=[vector],
                colors=phase_color,
                radii=0.16,
                labels=["active equation flow"],
            ),
        )
        centers = forecast[1:]
        half_sizes = []
        colors = []
        for index in range(len(centers)):
            radius = 0.18 + total * (0.55 + 0.16 * index)
            half_sizes.append([radius, radius * 0.72, radius * 0.48])
            colors.append((*((MINT if index < reliable_steps else RED)[:3]), 34))
        rr.log(
            "world/forecast/uncertainty",
            rr.Ellipsoids3D(
                centers=centers,
                half_sizes=half_sizes,
                colors=colors,
                line_radii=0.025,
                fill_mode="solid",
            ),
        )

    def _log_metrics(self, frame: dict[str, Any]) -> None:
        residuals = frame["residuals"]
        horizon = frame["horizon"]
        rr.log("metrics/residual/static_model", rr.Scalars(residuals["static_model"]))
        rr.log("metrics/residual/parameter_only", rr.Scalars(residuals["parameter_only"]))
        rr.log("metrics/residual/adaptive_runtime", rr.Scalars(residuals["adaptive_runtime"]))
        rr.log("metrics/reliability/horizon_steps", rr.Scalars(horizon["steps"]))
        rr.log(
            "metrics/reliability/uncertainty_scaled",
            rr.Scalars(horizon["uncertainty"]["total"] * 8.0),
        )
        rr.log(
            "metrics/reliability/support_gate",
            rr.Scalars(8.0 if frame["decision"]["supported"] else 0.0),
        )

    def _log_events(self, frame: dict[str, Any], observation: list[float]) -> None:
        for item in frame["events"]:
            color = VIOLET if item["visibility"] == "oracle" else EVENT_COLORS[item["severity"]]
            level = (
                "ERROR"
                if item["severity"] == "critical"
                else "WARN"
                if item["severity"] == "warning"
                else "INFO"
            )
            rr.log(
                f"audit/{item['visibility']}",
                rr.TextLog(
                    f"{item['kind'].upper()} // {item['reason']}",
                    level=level,
                    color=color,
                ),
            )
            if item["kind"] in {
                "latent_regime_shift",
                "regime_shifted",
                "model_activated",
            }:
                rr.log(
                    f"world/events/{item['sequence']}_{item['kind']}",
                    rr.Points3D(
                        [observation],
                        colors=color,
                        radii=0.70,
                        labels=[item["kind"].replace("_", " ").upper()],
                        show_labels=True,
                    ),
                )

    def flush(self) -> None:
        rr.get_global_data_recording().flush(timeout_sec=15.0)

    def close(self) -> None:
        rr.disconnect()
