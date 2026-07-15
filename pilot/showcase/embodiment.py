"""Asset-free autonomous-drone projection for the Rerun showcase."""

from __future__ import annotations

from math import cos, sin, sqrt
from typing import TypeAlias

import rerun as rr

Color: TypeAlias = tuple[int, int, int, int]
Point3: TypeAlias = list[float]

CYAN: Color = (68, 221, 255, 255)
MINT: Color = (72, 255, 187, 255)
WHITE: Color = (235, 246, 255, 255)
ROTOR_CENTERS = ((0.48, 0.72, 0.04), (0.48, -0.72, 0.04), (-0.48, 0.72, 0.04), (-0.48, -0.72, 0.04))
ROOT = "world/embodiment/drone"


def _flight_quaternion(direction: Point3) -> Point3:
    """Rotate the proxy's local +X axis onto the causal flow direction."""
    length = sqrt(sum(component * component for component in direction))
    if length <= 1e-12:
        return [0.0, 0.0, 0.0, 1.0]
    x, y, z = (component / length for component in direction)
    if x < -0.999999:
        return [0.0, 0.0, 1.0, 0.0]
    w = sqrt((1.0 + x) * 0.5)
    return [0.0, -z / (2.0 * w), y / (2.0 * w), w]


def _rotor_blades(step: int) -> list[list[Point3]]:
    angle = step * 1.35
    axes = ((cos(angle), sin(angle)), (-sin(angle), cos(angle)))
    strips = []
    for x, y, z in ROTOR_CENTERS:
        for dx, dy in axes:
            strips.append(
                [[x - 0.32 * dx, y - 0.32 * dy, z], [x + 0.32 * dx, y + 0.32 * dy, z]],
            )
    return strips


def log_drone_model() -> None:
    """Log the reusable static geometry for the illustrative vehicle proxy."""
    rr.log(
        f"{ROOT}/chassis",
        rr.Boxes3D(
            centers=[[0.0, 0.0, 0.0], [0.54, 0.0, 0.02], [-0.46, 0.0, 0.06]],
            half_sizes=[[0.54, 0.30, 0.16], [0.22, 0.22, 0.12], [0.16, 0.24, 0.11]],
            colors=[CYAN, MINT, WHITE],
            radii=0.055,
            fill_mode="solid",
        ),
        static=True,
    )
    rr.log(
        f"{ROOT}/airframe",
        rr.LineStrips3D(
            [[[0.0, 0.0, 0.0], [x, y, z]] for x, y, z in ROTOR_CENTERS]
            + [
                [[-0.40, 0.28, -0.18], [0.38, 0.28, -0.18]],
                [[-0.40, -0.28, -0.18], [0.38, -0.28, -0.18]],
            ],
            colors=[CYAN, CYAN, CYAN, CYAN, WHITE, WHITE],
            radii=0.065,
        ),
        static=True,
    )
    rr.log(
        f"{ROOT}/rotor_discs",
        rr.Ellipsoids3D(
            centers=ROTOR_CENTERS,
            half_sizes=[[0.34, 0.34, 0.025]] * len(ROTOR_CENTERS),
            colors=[(68, 221, 255, 88)] * len(ROTOR_CENTERS),
            line_radii=0.04,
            fill_mode="solid",
        ),
        static=True,
    )
    rr.log(
        f"{ROOT}/sensor",
        rr.Points3D([[0.81, 0.0, 0.02]], colors=MINT, radii=0.22),
        static=True,
    )
    rr.log(
        f"{ROOT}/identity",
        rr.Points3D(
            [[0.0, 0.0, 0.95]],
            colors=WHITE,
            radii=0.05,
            labels=["SEMA VEHICLE PROXY"],
            show_labels=True,
        ),
        static=True,
    )


def log_drone_frame(
    step: int,
    position: Point3,
    direction: Point3,
    uncertainty: float,
    supported: bool,
    phase_color: Color,
) -> None:
    """Animate the proxy from existing causal frame values; no plant physics are added."""
    rr.log(
        ROOT,
        rr.Transform3D(
            translation=position,
            rotation=rr.Quaternion(xyzw=_flight_quaternion(direction)),
            scale=4.0,
        ),
    )
    rr.log(
        f"{ROOT}/rotor_blades",
        rr.LineStrips3D(
            _rotor_blades(step),
            colors=[WHITE, CYAN] * len(ROTOR_CENTERS),
            radii=0.055,
        ),
    )
    halo_radius = 0.92 + 1.8 * uncertainty
    rr.log(
        f"{ROOT}/policy_envelope",
        rr.Ellipsoids3D(
            centers=[[0.0, 0.0, 0.0]],
            half_sizes=[[halo_radius, halo_radius * 0.72, halo_radius * 0.54]],
            colors=[(*(MINT if supported else phase_color)[:3], 120)],
            line_radii=0.045,
            fill_mode="majorwireframe",
        ),
    )
    rr.log(
        f"{ROOT}/causal_heading",
        rr.Arrows3D(
            origins=[[0.0, 0.0, 0.0]],
            vectors=[[1.55, 0.0, 0.0]],
            colors=phase_color,
            radii=0.07,
            labels=["validated causal flow" if supported else "unsupported flow"],
        ),
    )
