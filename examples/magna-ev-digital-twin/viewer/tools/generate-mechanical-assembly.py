#!/usr/bin/env python3
"""Generate the CircuitFrame mechanical assembly with FreeCAD's OCCT B-Rep kernel.

This is an optional authoring tool. The checked-in STEP and GLB outputs are the
runtime inputs; FreeCAD is not required to build or run the viewer.

Authoring frame G is millimetres with the nose at -x, +y to the vehicle right and
+z up. The published contract frame C is metres with the nose at +x, +y to the
vehicle left and the origin on the ground plane at mid-wheelbase.

Set CIRCUITFRAME_VALIDATE_ONLY=1 to build and validate without writing artefacts.
"""

from __future__ import annotations

import hashlib
import json
import math
import os
import subprocess
import shutil
from pathlib import Path

import FreeCAD as App
import Import
import MeshPart
import Part


PROJECT_ROOT = Path(__file__).resolve().parents[1]
CAD_ROOT = PROJECT_ROOT / "assets" / "cad"
WEB_ROOT = PROJECT_ROOT / "public" / "assets" / "mechanical"
STEP_PATH = CAD_ROOT / "circuitframe-mechanical-assembly.step"
FCSTD_PATH = CAD_ROOT / "circuitframe-mechanical-assembly.FCStd"
PUBLIC_STEP_PATH = WEB_ROOT / STEP_PATH.name
PUBLIC_FCSTD_PATH = WEB_ROOT / FCSTD_PATH.name
LEGACY_GLB_PATH = WEB_ROOT / "circuitframe-mechanical-assembly.glb"
MANIFEST_PATH = WEB_ROOT / "manifest.json"
VALIDATE_ONLY = os.environ.get("CIRCUITFRAME_VALIDATE_ONLY") == "1"
LOD_SPECS = (
    ("hero", 2.8, 0.28),
    ("medium", 5.0, 0.38),
    ("compact", 9.0, 0.52),
)
# Round running gear is tessellated finer than its LOD so the rendered tire-contact plane
# tracks the analytic one closely at every LOD; the tyre crown carries the tread pattern,
# so it is refined enough to keep the crown round without meshing every block face twice.
TESSELLATION_REFINEMENT = {"tires": 0.32, "wheels": 0.34, "brakes": 0.5}

CONTACT_PLANE_Z = 70.0
WHEELBASE = 2890.0
MID_WHEELBASE_X = -28.89
FRONT_AXLE_X = MID_WHEELBASE_X - WHEELBASE / 2
REAR_AXLE_X = MID_WHEELBASE_X + WHEELBASE / 2
WHEEL_CENTER_Y = 616.76
# The licensed exterior's wheel arch lip clears only 268 mm above the hub, so the CAD wheel
# keeps the source tyre's envelope: 305 mm outer radius on a 19 in seat, 210.7 mm section
# width, centred on the sourced wheel station. 0.3695 m stays the physics rolling radius.
RIM_SEAT_RADIUS = 241.3
TIRE_OUTER_RADIUS = 305.0
WHEEL_CENTER_Z = CONTACT_PLANE_Z + TIRE_OUTER_RADIUS
WHEEL_OUTER_RADIUS = TIRE_OUTER_RADIUS
WHEEL_HALF_WIDTH = 105.35
WHEEL_CLEARANCE = 20.0
FLOOR_TOP_Z = 328.0
SILL_FRONT_X = FRONT_AXLE_X + WHEEL_OUTER_RADIUS + WHEEL_CLEARANCE + 80.0
SILL_REAR_X = REAR_AXLE_X - WHEEL_OUTER_RADIUS - WHEEL_CLEARANCE - 80.0
SILL_CENTER_X = (SILL_FRONT_X + SILL_REAR_X) / 2
SILL_SPAN = SILL_REAR_X - SILL_FRONT_X
SILL_CENTER_Y = 760.0
SILL_TOP_Z = 510.0
SILL_CHANNEL_FLOOR_Z = 394.0
CIRCUIT_FRONT_X = FRONT_AXLE_X + 450.0
CIRCUIT_REAR_X = REAR_AXLE_X - 450.0
CIRCUIT_CENTER_X = (CIRCUIT_FRONT_X + CIRCUIT_REAR_X) / 2
CIRCUIT_SPAN = CIRCUIT_REAR_X - CIRCUIT_FRONT_X
PACK_FRONT_X = FRONT_AXLE_X + 430.0
PACK_REAR_X = REAR_AXLE_X - 430.0
PACK_CENTER_X = (PACK_FRONT_X + PACK_REAR_X) / 2
PACK_SPAN = PACK_REAR_X - PACK_FRONT_X
PACK_TRAY_FLOOR_Z = 451.0
PACK_LID_TOP_Z = 640.0
PACK_HALF_WIDTH = 647.0
SUBFRAME_TOP_Z = 378.0
MOTOR_AXIS_Z = 560.0
MOTOR_RADIUS = 238.0
MOTOR_HALF_WIDTH = 225.0
MOTOR_CROWN_Z = MOTOR_AXIS_Z + MOTOR_RADIUS
GEARBOX_OFFSET_X = 250.0
GEARBOX_RADIUS = 195.0
RACK_OFFSET_X = 275.0
FRONT_BEAM_X = -2070.0
FRONT_BEAM_TOP_Z = 550.0
REAR_BEAM_X = 2080.0
REAR_BEAM_TOP_Z = 527.0
BEAM_LENGTH_X = 260.0
QUARTER_RAIL_X = 1900.0
QUARTER_RAIL_Y = 560.0
QUARTER_RAIL_TOP_Z = 540.0
CHARGE_PORT_Z = QUARTER_RAIL_TOP_Z + 101.0
IP_BEAM_X = -1010.0
IP_BEAM_Z = 900.0
IP_PLATE_BOTTOM_Z = 816.0
TERMINAL_Y = 760.0
LANE_Y = 700.0
LANE_FRONT_X = -900.0
LANE_REAR_X = 1060.0
CABIN_GAP_FRONT_X = -150.0
CABIN_GAP_REAR_X = 340.0
HV_JUNCTION_CENTER = (60.0, -420.0, PACK_LID_TOP_Z + 121.0)
# Cabin floor: a stamped pan bolted onto the battery lid, and the toe pan in the footwell
# forward of it. These are the surfaces cabin hardware actually lands on; the pack lid and
# the structural floor pan carry them in turn.
CABIN_FLOOR_TOP_Z = 664.0
CABIN_FLOOR_THICKNESS = CABIN_FLOOR_TOP_Z - PACK_LID_TOP_Z
CABIN_FLOOR_FRONT_X = -1048.0
CABIN_FLOOR_REAR_X = 930.0
CABIN_FLOOR_HALF_WIDTH = 620.0
# The toe pan is a shallow tray: its skirt stands on the structural floor and its top plate
# clears the front subframe rails, so the pedal box has a real surface to bolt down onto.
FOOTWELL_FLOOR_TOP_Z = 400.0
FOOTWELL_FRONT_X = -1300.0
FOOTWELL_REAR_X = -1000.0
FOOTWELL_HALF_WIDTH = 520.0
# The pan is drilled for the fasteners that already pass through the lid, and notched
# where the instrument-panel compute module hangs its heat sink into the floor plane.
TUNNEL_FRONT_X = -840.0
TUNNEL_REAR_X = 380.0
TUNNEL_TOP_Z = 772.0
SEAT_RAIL_TOP_Z = 726.0
SEAT_PAN_Z = 736.0
FRONT_HINGE_X = -330.0
FRONT_HPOINT_Z = 878.0
FRONT_SEAT_RAKE = math.radians(23.0)
REAR_HINGE_X = 870.0
REAR_HPOINT_Z = 862.0
REAR_SEAT_RAKE = math.radians(26.0)
# Trim and structure hanging below the outer roof skin, and the air a head restraint
# still has to leave between its crown and that headliner.
HEADLINER_DROP = 0.062
HEAD_CLEARANCE = 0.055
WHEEL_CLEARANCE_SYSTEMS = {"structure", "battery", "electrical", "power-electronics", "thermal", "interior"}
OCCUPANT_VOLUMES = (
    (-820.0, -180.0, -650.0, 650.0, 650.0, 1650.0),
    (380.0, 1020.0, -650.0, 650.0, 650.0, 1650.0),
)

# Declared body-envelope contract, metres in frame C. The plan-view half-widths are the
# attributed exterior profile handed down with the packaging brief; the banded table adds
# the measured vertical taper of the same exterior so roof and quarter-panel breakout is
# caught too. Enforcement takes the smaller of the two at every station.
BODY_X_MIN = -2.337
BODY_X_MAX = 2.403
BODY_Y_MAX = 0.956
BODY_Z_MIN = 0.003
GROUND_Z_MIN = -0.0005
BODY_Z_MAX = 1.554
BODY_PLAN_PROFILE = (
    (2.3, 0.509), (1.8, 0.875), (1.0, 0.866), (0.0, 0.833), (-1.0, 0.863), (-1.8, 0.855), (-2.3, 0.503),
)
BODY_BAND_HEIGHT = 0.2
BODY_BANDED_PROFILE = (
    (-2.4, (0.399, 0.513, 0.513, 0.501, 0.355, 0.349, 0.000, 0.000)),
    (-2.2, (0.705, 0.732, 0.733, 0.732, 0.694, 0.654, 0.299, 0.000)),
    (-2.0, (0.810, 0.830, 0.838, 0.827, 0.765, 0.713, 0.464, 0.000)),
    (-1.8, (0.867, 0.867, 0.867, 0.863, 0.828, 0.739, 0.523, 0.000)),
    (-1.6, (0.867, 0.866, 0.867, 0.869, 0.867, 0.766, 0.554, 0.145)),
    (-1.4, (0.867, 0.856, 0.867, 0.872, 0.870, 0.768, 0.583, 0.488)),
    (-1.2, (0.867, 0.867, 0.870, 0.872, 0.868, 0.771, 0.605, 0.520)),
    (-1.0, (0.850, 0.859, 0.866, 0.867, 0.841, 0.769, 0.625, 0.540)),
    (-0.8, (0.821, 0.844, 0.848, 0.846, 0.826, 0.759, 0.645, 0.559)),
    (-0.6, (0.808, 0.830, 0.832, 0.829, 0.822, 0.750, 0.647, 0.568)),
    (-0.4, (0.803, 0.829, 0.829, 0.822, 0.819, 0.746, 0.656, 0.579)),
    (-0.2, (0.803, 0.832, 0.832, 0.823, 0.818, 0.741, 0.661, 0.584)),
    (0.0, (0.808, 0.835, 0.835, 0.827, 0.819, 0.741, 0.660, 0.585)),
    (0.2, (0.815, 0.838, 0.835, 0.830, 0.820, 0.735, 0.651, 0.586)),
    (0.4, (0.824, 0.845, 0.838, 0.837, 0.822, 0.720, 0.651, 0.584)),
    (0.6, (0.834, 0.849, 0.847, 0.846, 0.838, 0.744, 0.640, 0.560)),
    (0.8, (0.844, 0.858, 0.858, 0.854, 0.835, 0.780, 0.635, 0.000)),
    (1.0, (0.857, 0.870, 0.878, 0.872, 0.832, 0.699, 0.000, 0.000)),
    (1.2, (0.867, 0.867, 0.881, 0.882, 0.872, 0.664, 0.000, 0.000)),
    (1.4, (0.867, 0.855, 0.867, 0.883, 0.872, 0.000, 0.000, 0.000)),
    (1.6, (0.867, 0.866, 0.867, 0.882, 0.872, 0.000, 0.000, 0.000)),
    (1.8, (0.867, 0.867, 0.878, 0.878, 0.805, 0.000, 0.000, 0.000)),
    (2.0, (0.825, 0.850, 0.858, 0.835, 0.721, 0.000, 0.000, 0.000)),
    (2.2, (0.714, 0.726, 0.723, 0.666, 0.065, 0.000, 0.000, 0.000)),
    (2.4, (0.296, 0.327, 0.327, 0.327, 0.000, 0.000, 0.000, 0.000)),
)
BODY_BAND_COUNT = len(BODY_BANDED_PROFILE[0][1])
BODY_ENVELOPE_MARGIN = 0.008
# Consecutive sections of one harness may share at most this fraction of the smaller solid.
JOINT_CONTACT_FRACTION = 0.05
BODY_ENVELOPE_EXEMPT = {
    "assembly-robot": "manufacturing-cell fixture standing on the plant floor beside the vehicle",
}

COLORS = {
    "aluminium": (0.55, 0.59, 0.61),
    "cast_aluminium": (0.34, 0.38, 0.40),
    "steel": (0.20, 0.23, 0.25),
    "dark_steel": (0.08, 0.10, 0.11),
    "rubber": (0.025, 0.03, 0.032),
    "copper": (0.72, 0.28, 0.07),
    "hv_orange": (0.94, 0.24, 0.035),
    "coolant": (0.0, 0.46, 0.62),
    "electronics": (0.06, 0.12, 0.14),
    "dielectric": (0.05, 0.08, 0.09),
    "signal": (0.22, 0.14, 0.42),
    "module": (0.10, 0.14, 0.15),
    "caliper": (0.78, 0.08, 0.035),
    "interior": (0.06, 0.065, 0.07),
    "glass": (0.30, 0.36, 0.40),
    "robot": (0.74, 0.77, 0.78),
    "robot_joint": (0.12, 0.15, 0.16),
}

# Mating faces every bolted assembly has to land on. Each entry is
# (z, direction, depth, x_min, x_max, y_min, y_max, description); `depth` is how far a
# saddle may wrap past the nominal plane and still count as seated.
MATING_FACES = {
    "plant-floor": (CONTACT_PLANE_Z, "up", 0.5, -8000, 8000, -8000, 8000, "assembly-cell floor slab"),
    "floor-pan-top": (FLOOR_TOP_Z, "up", 0.5, -1740, 1780, -790, 790, "stamped floor-pan upper skin"),
    "pack-lid-top": (PACK_LID_TOP_Z, "up", 0.5, PACK_FRONT_X, PACK_REAR_X, -PACK_HALF_WIDTH, PACK_HALF_WIDTH, "sealed battery upper lid"),
    "front-subframe-top": (SUBFRAME_TOP_Z, "up", 0.5, FRONT_AXLE_X - 420, FRONT_AXLE_X + 420, -348, 348, "front subframe rail crowns"),
    "rear-subframe-top": (SUBFRAME_TOP_Z, "up", 0.5, REAR_AXLE_X - 420, REAR_AXLE_X + 420, -348, 348, "rear subframe rail crowns"),
    "front-motor-crown": (MOTOR_CROWN_Z, "up", 46.0, FRONT_AXLE_X - 238, FRONT_AXLE_X + 238, -MOTOR_HALF_WIDTH, MOTOR_HALF_WIDTH, "front motor housing crown"),
    "rear-motor-crown": (MOTOR_CROWN_Z, "up", 46.0, REAR_AXLE_X - 238, REAR_AXLE_X + 238, -MOTOR_HALF_WIDTH, MOTOR_HALF_WIDTH, "rear motor housing crown"),
    "front-equipment-beam-top": (FRONT_BEAM_TOP_Z, "up", 0.5, FRONT_BEAM_X - 130, FRONT_BEAM_X + 130, -400, 400, "front equipment crossmember"),
    "rear-equipment-beam-top": (REAR_BEAM_TOP_Z, "up", 0.5, REAR_BEAM_X - 130, REAR_BEAM_X + 130, -330, 330, "rear equipment crossmember"),
    "rear-quarter-rail-top": (QUARTER_RAIL_TOP_Z, "up", 0.5, QUARTER_RAIL_X - 140, QUARTER_RAIL_X + 140, QUARTER_RAIL_Y - 65, QUARTER_RAIL_Y + 65, "rear quarter charge-port rail"),
    "sill-top-left": (SILL_TOP_Z, "up", 0.5, SILL_FRONT_X, SILL_REAR_X, -830, -700, "left sill closing plate"),
    "sill-top-right": (SILL_TOP_Z, "up", 0.5, SILL_FRONT_X, SILL_REAR_X, 700, 830, "right sill closing plate"),
    "sill-channel-floor-left": (SILL_CHANNEL_FLOOR_Z, "up", 0.5, CIRCUIT_FRONT_X - 20, CIRCUIT_REAR_X + 20, -810, -710, "left sealed conductor channel floor"),
    "sill-channel-floor-right": (SILL_CHANNEL_FLOOR_Z, "up", 0.5, CIRCUIT_FRONT_X - 20, CIRCUIT_REAR_X + 20, 710, 810, "right sealed conductor channel floor"),
    "ip-equipment-plate-underside": (IP_PLATE_BOTTOM_Z, "down", 0.5, IP_BEAM_X - 160, IP_BEAM_X + 160, -230, 230, "instrument-panel equipment plate"),
    "cabin-floor-top": (CABIN_FLOOR_TOP_Z, "up", 0.5, CABIN_FLOOR_FRONT_X, CABIN_FLOOR_REAR_X, -CABIN_FLOOR_HALF_WIDTH, CABIN_FLOOR_HALF_WIDTH, "stamped cabin floor pan over the battery lid"),
    "footwell-floor-top": (FOOTWELL_FLOOR_TOP_Z, "up", 0.5, FOOTWELL_FRONT_X, FOOTWELL_REAR_X, -FOOTWELL_HALF_WIDTH, FOOTWELL_HALF_WIDTH, "stamped footwell toe pan"),
    "console-tunnel-top": (TUNNEL_TOP_Z, "up", 0.5, TUNNEL_FRONT_X, TUNNEL_REAR_X, -105, 105, "cabin floor tunnel crown"),
}

# A declared mate has to be an actual pair of coincident faces, not a part hovering near a
# plane. `depth` above 1 mm marks a saddle mate, where the coincident pair is the cylinder
# of the motor barrel rather than a plane; the gap there is the clamp shim thickness.
MATE_PLANE_TOLERANCE = 0.25
# The cell floor slab is the world datum rather than a modelled part, so a mount onto it
# mates against the plane itself; every other face has to find a real counter-part.
GROUND_FACES = {"plant-floor"}
MATE_SADDLE_GAP = 0.4
MATE_SADDLE_TOLERANCE = 0.6
MATE_SEARCH_RADIUS = 250.0
MATE_MIN_AREA = 600.0

# Assemblies that mate to a cylindrical, spherical or flexible interface instead of a
# planar face. Every one carries the reason the support check accepts in place of a face.
UNSUPPORTED_REASONS = {
    "reduction-gears": "bolted to the motor housing end flange; the mating surface is the cylindrical housing wall",
    "suspension": "linked to the subframe hardpoints and the knuckle through spherical and bushed joints",
    "tires": "seated on the wheel rim bead flange",
    "wheels": "clamped to the hub flange by the wheel studs",
    "brakes": "caliper carried on the knuckle radial mount; disc clamped between hub and rim",
    "battery-modules": "compression-bonded into the pack tray between the perimeter castings",
    "hv-pack-front": "flexible shielded cable clipped between its declared terminations",
    "hv-pack-rear": "flexible shielded cable clipped between its declared terminations",
    "hv-charge": "flexible shielded cable clipped between its declared terminations",
    "lv-zones": "flexible sheathed harness clipped between its declared terminations",
    "data-backbone": "flexible shielded data harness clipped between its declared terminations",
    "front-drive-control": "flexible shielded control harness clipped between its declared terminations",
    "rear-drive-control": "flexible shielded control harness clipped between its declared terminations",
    "thermal-sensors": "flexible sensor harness clipped between its declared terminations",
    "thermal-loop": "flexible coolant hose clipped between its declared terminations",
}

# Cross-entity solid overlaps that are intended assembly conditions rather than clashes.
INTERFERENCE_ALLOWANCES = {
    ("floor-pan", "sill-panels"): "sill flange welded to the floor-pan side rail",
    ("floor-pan", "front-subframe"): "subframe bolted through the floor-pan mounting sockets",
    ("floor-pan", "rear-subframe"): "subframe bolted through the floor-pan mounting sockets",
    ("crash-structure", "floor-pan"): "crash rail welded to the floor-pan front and rear closures",
    ("battery-enclosure", "floor-pan"): "pack mounting bosses land in the floor-pan sockets",
    ("crash-structure", "equipment-mounts"): "equipment crossmember welded between the crash rails",
    ("crash-structure", "front-subframe"): "front crash rail welded into the subframe front node",
    ("crash-structure", "rear-subframe"): "rear crash rail welded into the subframe rear node",
    ("equipment-mounts", "front-subframe"): "equipment crossmember tied into the subframe front node",
    ("crash-structure", "dc-dc"): "converter tray bolted across the crash-rail mounting flange",
    ("crash-structure", "lv-battery"): "battery tray bolted across the crash-rail mounting flange",
    ("floor-pan", "suspension"): "control-arm pivot pockets pressed into the floor pan",
    ("crash-structure", "onboard-charger"): "charger tray bolted across the crash-rail mounting flange",
    ("floor-pan", "steering"): "rack clamp studs pass through the toe pan into the subframe",
    ("equipment-mounts", "rear-subframe"): "quarter rail braced off the rear subframe corner",
    ("charge-port", "equipment-mounts"): "inlet bracket bolted onto the rear quarter rail",
    ("circuitframe-conductors", "sill-panels"): "sealed conductor channel bonded inside the sill cavity",
    ("cockpit", "sill-panels"): "instrument-panel beam brackets bolted to the sill closing plate",
    ("front-motor", "front-subframe"): "motor mount brackets clamp the housing to the subframe rails",
    ("rear-motor", "rear-subframe"): "motor mount brackets clamp the housing to the subframe rails",
    ("front-subframe", "steering"): "rack clamps bolted onto the subframe rack tube",
    ("front-inverter", "front-motor"): "inverter saddle clamped onto the motor housing crown",
    ("rear-inverter", "rear-motor"): "inverter saddle clamped onto the motor housing crown",
    ("front-motor", "reduction-gears"): "reducer casing shares the motor housing end wall",
    ("reduction-gears", "rear-motor"): "reducer casing shares the motor housing end wall",
    ("battery-enclosure", "battery-modules"): "modules bonded onto the pack tray floor",
    ("battery-enclosure", "hv-junction"): "junction unit bolted through the pack lid into the pack rails",
    ("battery-enclosure", "battery-management"): "controller bolted through the pack lid",
    ("battery-enclosure", "front-zone-controller"): "controller bolted through the pack lid",
    ("battery-enclosure", "cabin-zone-controller"): "controller bolted through the pack lid",
    ("battery-enclosure", "rear-zone-controller"): "controller bolted through the pack lid",
    ("battery-enclosure", "seats"): "seat pedestals bolted through the pack lid into the pack rails",
    ("battery-enclosure", "cockpit"): "console foot bolted through the pack lid",
    ("central-compute", "cockpit"): "compute module hung from the instrument-panel equipment plate",
    ("cockpit", "seats"): "console flank overlaps the seat cushion side line",
    ("cockpit", "steering"): "column shroud passes through the instrument-panel cowl",
    ("equipment-mounts", "lv-battery"): "battery tray bolted onto the front equipment crossmember",
    ("dc-dc", "equipment-mounts"): "converter tray bolted onto the front equipment crossmember",
    ("equipment-mounts", "heat-pump"): "compressor cradle bolted onto the front equipment crossmember",
    ("equipment-mounts", "onboard-charger"): "charger tray bolted onto the rear equipment crossmember",
    ("brakes", "front-motor"): "outer CV joint passes through the disc hat into the wheel hub",
    ("brakes", "rear-motor"): "outer CV joint passes through the disc hat into the wheel hub",
    ("front-subframe", "heat-pump"): "valve manifold bracket bolted onto the subframe rail",
    ("circuitframe-conductors", "hv-junction"): "pack rail take-off terminated in the junction unit",
    ("tires", "wheels"): "tire bead seated on the rim flange",
    ("brakes", "suspension"): "caliper bolted to the knuckle radial mount",
    ("brakes", "tires"): "caliper sits inside the tire inner bead line",
    ("brakes", "steering"): "tie-rod end passes the caliper bracket envelope",
    ("brakes", "wheels"): "disc clamped between the hub flange and the rim",
    ("steering", "suspension"): "tie-rod end pinned into the knuckle steering arm",
    ("steering", "wheels"): "tie-rod end passes the hub flange envelope",
    ("front-motor", "steering"): "outer CV joint and tie-rod end share the knuckle",
    ("front-inverter", "reduction-gears"): "inverter saddle rib lands on the reducer casing",
    ("rear-inverter", "reduction-gears"): "inverter saddle rib lands on the reducer casing",
    ("suspension", "wheels"): "hub journalled in the knuckle bearing bore",
    ("front-motor", "suspension"): "outer CV joint passes through the knuckle bearing",
    ("rear-motor", "suspension"): "outer CV joint passes through the knuckle bearing",
    ("front-motor", "wheels"): "outer CV joint splined into the wheel hub",
    ("rear-motor", "wheels"): "outer CV joint splined into the wheel hub",
}
INTERFERENCE_ALLOWANCES = {tuple(sorted(pair)): reason for pair, reason in INTERFERENCE_ALLOWANCES.items()}

# Assemblies whose parts share pivot centres by construction, so link and joint solids
# necessarily overlap at every articulation.
CHAIN_ASSEMBLIES = {
    "assembly-robot": "articulated arm links and joint balls share their pivot centres by construction",
    "suspension": "control arms, damper and knuckle meet at shared declared hardpoints",
}


SYSTEM_COUNTS: dict[str, int] = {}
FEATURES: list[App.DocumentObject] = []
ROUTE_CONTRACTS: list[dict[str, str]] = []
ROUTE_ROLES: dict[str, set[str]] = {}
# Route pairs that may touch only where their connector sleeves share a terminal housing.
CONNECTOR_ALLOWANCES: dict[tuple[str, str], str] = {}
MOUNT_RECORDS: list[dict[str, object]] = []
# Stud roots, so panels laid over a mating face can be drilled for the fasteners that
# already pass through it instead of colliding with them.
MOUNT_FASTENERS: list[tuple[float, float, float]] = []
# One record per seating position: H-point, head-restraint crown and cushion reference.
SEAT_OCCUPANTS: list[dict[str, object]] = []
# Features whose whole shape is one extruded rounded rectangle. Reported so the share of
# single-primitive solids stays visible; many are legitimate flanges, ribs and rails.
ROUNDED_BOX_FEATURES: list[str] = []
DOC = App.newDocument("CircuitFrameMechanicalAssembly")


def vector(values: tuple[float, float, float]) -> App.Vector:
    return App.Vector(*values)


def contract_point(point: tuple[float, float, float]) -> tuple[float, float, float]:
    """Authoring frame G in millimetres to the published contract frame C in metres."""
    return (-(point[0] - MID_WHEELBASE_X) / 1000.0, -point[1] / 1000.0, (point[2] - CONTACT_PLANE_Z) / 1000.0)


def interpolate(table: tuple[tuple[float, float], ...], position: float) -> float:
    if position <= table[0][0]:
        return table[0][1]
    for (low_x, low_value), (high_x, high_value) in zip(table, table[1:]):
        if position <= high_x:
            return low_value + (high_value - low_value) * (position - low_x) / (high_x - low_x)
    return table[-1][1]


PLAN_PROFILE_ASCENDING = tuple(sorted(BODY_PLAN_PROFILE))


def body_half_width(contract_x: float, contract_z: float) -> float:
    """Allowed half-width at a contract station and height, metres."""
    band = max(0.0, contract_z) / BODY_BAND_HEIGHT
    lower = min(int(band), BODY_BAND_COUNT - 1)
    upper = min(lower + 1, BODY_BAND_COUNT - 1)
    blend = min(1.0, max(0.0, band - lower))
    banded = interpolate(
        tuple((station, values[lower] + (values[upper] - values[lower]) * blend) for station, values in BODY_BANDED_PROFILE),
        contract_x,
    )
    return min(banded, interpolate(PLAN_PROFILE_ASCENDING, contract_x))


def rounded_box(
    size: tuple[float, float, float],
    center: tuple[float, float, float],
    radius: float,
) -> Part.Shape:
    length, width, height = size
    x, y, z = center
    radius = max(0.0, min(radius, length * 0.48, width * 0.48))
    if radius == 0:
        return Part.makeBox(length, width, height, App.Vector(x - length / 2, y - width / 2, z - height / 2))
    shape = Part.makeBox(length - 2 * radius, width, height, App.Vector(x - length / 2 + radius, y - width / 2, z - height / 2))
    shape = shape.fuse(Part.makeBox(length, width - 2 * radius, height, App.Vector(x - length / 2, y - width / 2 + radius, z - height / 2)))
    for corner_x in (x - length / 2 + radius, x + length / 2 - radius):
        for corner_y in (y - width / 2 + radius, y + width / 2 - radius):
            shape = shape.fuse(Part.makeCylinder(radius, height, App.Vector(corner_x, corner_y, z - height / 2)))
    return shape.removeSplitter()


def add_shape(
    entity: str,
    role: str,
    material: str,
    system: str,
    shape: Part.Shape,
    dynamic: str = "static",
    fits: str = "",
) -> App.DocumentObject:
    index = len(FEATURES) + 1
    obj = DOC.addObject("Part::Feature", f"CF_{index:04d}")
    obj.Label = f"CF__{entity}__{role}__{material}__{dynamic}__{index:04d}"
    obj.Shape = shape
    obj.addProperty("App::PropertyString", "EntityId", "CircuitFrame").EntityId = entity
    obj.addProperty("App::PropertyString", "PartRole", "CircuitFrame").PartRole = role
    obj.addProperty("App::PropertyString", "System", "CircuitFrame").System = system
    obj.addProperty("App::PropertyString", "MaterialClass", "CircuitFrame").MaterialClass = material
    obj.addProperty("App::PropertyString", "DynamicRole", "CircuitFrame").DynamicRole = dynamic
    obj.addProperty("App::PropertyString", "FitsInto", "CircuitFrame").FitsInto = fits
    if hasattr(obj, "ViewObject") and obj.ViewObject:
        obj.ViewObject.ShapeColor = COLORS[material]
    SYSTEM_COUNTS[system] = SYSTEM_COUNTS.get(system, 0) + 1
    FEATURES.append(obj)
    return obj


def add_rounded(
    entity: str,
    role: str,
    material: str,
    system: str,
    size: tuple[float, float, float],
    center: tuple[float, float, float],
    radius: float,
    dynamic: str = "static",
    fits: str = "",
) -> App.DocumentObject:
    obj = add_shape(entity, role, material, system, rounded_box(size, center, radius), dynamic, fits)
    ROUNDED_BOX_FEATURES.append(obj.Label)
    return obj


def cylinder_shape(
    radius: float,
    start: tuple[float, float, float],
    end: tuple[float, float, float],
) -> Part.Shape:
    start_vector = vector(start)
    direction = vector(end).sub(start_vector)
    return Part.makeCylinder(radius, direction.Length, start_vector, direction)


def add_link(
    entity: str,
    role: str,
    material: str,
    system: str,
    start: tuple[float, float, float],
    end: tuple[float, float, float],
    radius: float,
    joints: bool = False,
    dynamic: str = "static",
    fits: str = "",
) -> None:
    add_shape(entity, role, material, system, cylinder_shape(radius, start, end), dynamic, fits)
    if joints:
        parents = f"{role},{fits}" if fits else role
        add_shape(entity, f"{role}-joint-a", material, system, Part.makeSphere(radius * 1.45, vector(start)), dynamic, parents)
        add_shape(entity, f"{role}-joint-b", material, system, Part.makeSphere(radius * 1.45, vector(end)), dynamic, parents)


def wheel_clearance_envelopes() -> list[Part.Shape]:
    radius = WHEEL_OUTER_RADIUS + WHEEL_CLEARANCE
    half_width = WHEEL_HALF_WIDTH + WHEEL_CLEARANCE
    return [
        Part.makeCylinder(
            radius,
            half_width * 2,
            App.Vector(axle_x, wheel_y - half_width, WHEEL_CENTER_Z),
            App.Vector(0, 1, 0),
        )
        for axle_x in (FRONT_AXLE_X, REAR_AXLE_X)
        for wheel_y in (-WHEEL_CENTER_Y, WHEEL_CENTER_Y)
    ]


def cut_wheel_clearance(shape: Part.Shape) -> Part.Shape:
    for envelope in wheel_clearance_envelopes():
        shape = shape.cut(envelope)
    return shape.removeSplitter()


def motor_envelope(axle_x: float, oversize: float = 0.0) -> Part.Shape:
    return Part.makeCylinder(
        MOTOR_RADIUS + oversize,
        (MOTOR_HALF_WIDTH + oversize) * 2,
        App.Vector(axle_x, -MOTOR_HALF_WIDTH - oversize, MOTOR_AXIS_Z),
        App.Vector(0, 1, 0),
    )


def drive_unit_cutter(axle_x: float) -> Part.Shape:
    """Clearance volume of one drive unit: barrel, end caps, rotor shaft, CV joints, half-shafts."""
    axis = App.Vector(0, 1, 0)
    parts = [
        Part.makeCylinder(234, 620, App.Vector(axle_x, -310, MOTOR_AXIS_Z), axis),
        Part.makeCylinder(40, 744, App.Vector(axle_x, -372, MOTOR_AXIS_Z), axis),
    ]
    for side in (-1, 1):
        parts.append(Part.makeSphere(60, App.Vector(axle_x, side * 275, 540)))
        parts.append(cylinder_shape(32, (axle_x, side * 275, 540), (axle_x, side * 580, WHEEL_CENTER_Z)))
    cutter = Part.makeCylinder(MOTOR_RADIUS + 12, MOTOR_HALF_WIDTH * 2 + 24, App.Vector(axle_x, -MOTOR_HALF_WIDTH - 12, MOTOR_AXIS_Z), axis).multiFuse(parts)
    return cutter.removeSplitter()


def validate_wheel_box_clearance(
    role: str,
    center: tuple[float, float, float],
    size: tuple[float, float, float],
) -> None:
    half_x, half_y, half_z = (dimension / 2 for dimension in size)
    for axle_x in (FRONT_AXLE_X, REAR_AXLE_X):
        for wheel_y in (-WHEEL_CENTER_Y, WHEEL_CENTER_Y):
            lateral_gap = max(abs(center[1] - wheel_y) - half_y, 0)
            radial_x = max(abs(center[0] - axle_x) - half_x, 0)
            radial_z = max(abs(center[2] - WHEEL_CENTER_Z) - half_z, 0)
            if lateral_gap <= WHEEL_HALF_WIDTH + WHEEL_CLEARANCE and math.hypot(radial_x, radial_z) <= WHEEL_OUTER_RADIUS + WHEEL_CLEARANCE:
                raise ValueError(f"{role} intersects the {axle_x:.0f}/{wheel_y:.0f} mm wheel envelope.")


def validate_route_wheel_clearance(
    role: str,
    points: list[tuple[float, float, float]],
    radius: float,
) -> None:
    for start, end in zip(points, points[1:]):
        length = math.dist(start, end)
        sample_count = min(256, max(2, math.ceil(length / 25)))
        for sample_index in range(sample_count + 1):
            fraction = sample_index / sample_count
            x, y, z = (start[axis] + (end[axis] - start[axis]) * fraction for axis in range(3))
            for axle_x in (FRONT_AXLE_X, REAR_AXLE_X):
                lateral_gap = abs(abs(y) - WHEEL_CENTER_Y)
                radial_distance = math.hypot(x - axle_x, z - WHEEL_CENTER_Z)
                if lateral_gap <= WHEEL_HALF_WIDTH + radius + WHEEL_CLEARANCE and radial_distance <= WHEEL_OUTER_RADIUS + radius + WHEEL_CLEARANCE:
                    raise ValueError(f"{role} intersects a wheel envelope near ({x:.0f}, {y:.0f}, {z:.0f}) mm.")


def validate_occupant_clearance(
    role: str,
    center: tuple[float, float, float],
    size: tuple[float, float, float],
) -> None:
    minimum = tuple(center[axis] - size[axis] / 2 for axis in range(3))
    maximum = tuple(center[axis] + size[axis] / 2 for axis in range(3))
    for x_min, x_max, y_min, y_max, z_min, z_max in OCCUPANT_VOLUMES:
        if maximum[0] > x_min and minimum[0] < x_max and maximum[1] > y_min and minimum[1] < y_max and maximum[2] > z_min and minimum[2] < z_max:
            raise ValueError(f"{role} intrudes into a declared occupant volume.")


def validate_route_occupant_clearance(
    role: str,
    points: list[tuple[float, float, float]],
    radius: float,
) -> None:
    for start, end in zip(points, points[1:]):
        sample_count = max(1, math.ceil(math.dist(start, end) / 25.0))
        for sample_index in range(sample_count + 1):
            fraction = sample_index / sample_count
            point = tuple(start[axis] + (end[axis] - start[axis]) * fraction for axis in range(3))
            for x_min, x_max, y_min, y_max, z_min, z_max in OCCUPANT_VOLUMES:
                if (
                    x_min - radius < point[0] < x_max + radius
                    and y_min - radius < point[1] < y_max + radius
                    and z_min - radius < point[2] < z_max + radius
                ):
                    raise ValueError(f"{role} intersects a declared occupant volume near {point}.")


def report_failures(check: str, failures: list[str], groups: dict[str, tuple[int, float]] | None = None) -> None:
    print(f"[{check}] {len(failures)} violation(s)", flush=True)
    if not failures:
        return
    if groups:
        for key, (count, worst) in sorted(groups.items(), key=lambda item: -item[1][1])[:60]:
            print(f"  ! {key} x{count} worst {worst / 1000.0:.1f} cm^3", flush=True)
        for line in failures[:10]:
            print(f"    - {line}", flush=True)
    else:
        for line in failures[:60]:
            print(f"  ! {line}", flush=True)
        if len(failures) > 60:
            print(f"  ! ... {len(failures) - 60} more", flush=True)
    raise ValueError(f"{check} failed with {len(failures)} violation(s).")


def validate_system_wheel_clearance() -> None:
    failures = []
    envelopes = wheel_clearance_envelopes()
    for feature in FEATURES:
        if feature.System not in WHEEL_CLEARANCE_SYSTEMS or feature.Shape.isNull():
            continue
        for envelope in envelopes:
            intersection = feature.Shape.common(envelope)
            if not intersection.isNull() and intersection.Volume > 1:
                failures.append(f"{feature.Label} intersects a protected wheel envelope by {intersection.Volume:.1f} mm^3.")
    report_failures("wheel-envelope clearance", failures)


def validate_body_envelope() -> dict[str, object]:
    """Every part except the declared exemptions has to live inside the attributed skin."""
    failures = []
    worst_inside = 0.0
    checked = 0
    for feature in FEATURES:
        if feature.EntityId in BODY_ENVELOPE_EXEMPT or feature.Shape.isNull():
            continue
        checked += 1
        points, _ = feature.Shape.tessellate(3.0)
        breach = -1.0
        location = (0.0, 0.0, 0.0)
        # Only the running gear is allowed below the body skin: it stands on the ground plane.
        floor = GROUND_Z_MIN if feature.System == "running-gear" else BODY_Z_MIN
        for point in points:
            contract = contract_point((point.x, point.y, point.z))
            allowed = min(body_half_width(contract[0], contract[2]), BODY_Y_MAX) - BODY_ENVELOPE_MARGIN
            excess = max(
                abs(contract[1]) - allowed,
                BODY_X_MIN - contract[0],
                contract[0] - BODY_X_MAX,
                floor - contract[2],
                contract[2] - BODY_Z_MAX,
            )
            if excess > breach:
                breach, location = excess, contract
        if breach > 0.0005:
            failures.append(f"{feature.Label} breaks the body envelope by {breach * 1000:.0f} mm at C{tuple(round(value, 3) for value in location)}.")
        worst_inside = max(worst_inside, -breach) if breach < 0 else worst_inside
    report_failures("body-envelope containment", failures)
    return {
        "checked_features": checked,
        "exempt_entities": BODY_ENVELOPE_EXEMPT,
        "profile_source": "attributed exterior plan profile clamped by the measured vertical taper of the same exterior",
        "margin_mm": BODY_ENVELOPE_MARGIN * 1000,
    }


def interference_allowance(first: App.DocumentObject, second: App.DocumentObject) -> tuple[str, bool]:
    """Reason the pair may touch, and whether the overlap still has to stay a mere joint."""
    if first.EntityId == second.EntityId:
        if first.EntityId in CHAIN_ASSEMBLIES:
            return CHAIN_ASSEMBLIES[first.EntityId], False
        if any(second.PartRole.startswith(parent) for parent in first.FitsInto.split(",") if parent):
            return f"{first.PartRole} is assembled into {first.FitsInto}", False
        if any(first.PartRole.startswith(parent) for parent in second.FitsInto.split(",") if parent):
            return f"{second.PartRole} is assembled into {second.FitsInto}", False
        route_roles = ROUTE_ROLES.get(first.EntityId, set())
        if (first.PartRole in route_roles) != (second.PartRole in route_roles):
            return "route terminates inside its own assembly", False
        if first.PartRole == second.PartRole:
            return f"consecutive {first.PartRole} sections meeting end to end", True
        return "", False
    key = tuple(sorted((first.EntityId, second.EntityId)))
    if key in CONNECTOR_ALLOWANCES and first.PartRole.endswith("-connector") and second.PartRole.endswith("-connector"):
        return CONNECTOR_ALLOWANCES[key], False
    return INTERFERENCE_ALLOWANCES.get(key, ""), False


def boxes_overlap(first: App.BoundBox, second: App.BoundBox) -> bool:
    return (
        min(first.XMax, second.XMax) - max(first.XMin, second.XMin) > 0.05
        and min(first.YMax, second.YMax) - max(first.YMin, second.YMin) > 0.05
        and min(first.ZMax, second.ZMax) - max(first.ZMin, second.ZMin) > 0.05
    )


def validate_part_interference() -> dict[str, object]:
    """AABB sweep first, then a real solid boolean on everything that survives it."""
    boxes = [feature.Shape.BoundBox for feature in FEATURES]
    failures = []
    allowed = 0
    booleans = 0
    groups: dict[str, tuple[int, float]] = {}
    for first_index, first in enumerate(FEATURES):
        for second_index in range(first_index + 1, len(FEATURES)):
            if not boxes_overlap(boxes[first_index], boxes[second_index]):
                continue
            second = FEATURES[second_index]
            reason, joint_only = interference_allowance(first, second)
            if reason and not joint_only:
                allowed += 1
                continue
            booleans += 1
            common = first.Shape.common(second.Shape)
            if common.isNull() or common.Volume <= 20.0:
                continue
            if joint_only and common.Volume <= JOINT_CONTACT_FRACTION * min(first.Shape.Volume, second.Shape.Volume):
                allowed += 1
                continue
            failures.append(f"{first.Label} interferes with {second.Label} by {common.Volume / 1000.0:.1f} cm^3.")
            key = f"{first.EntityId}/{first.PartRole} <-> {second.EntityId}/{second.PartRole}"
            count, worst = groups.get(key, (0, 0.0))
            groups[key] = (count + 1, max(worst, common.Volume))
    report_failures("part-to-part interference", failures, groups)
    return {
        "solid_booleans_evaluated": booleans,
        "declared_assembly_contacts": allowed,
        "clashes": len(failures),
        "tolerance_mm3": 20.0,
        "joint_contact_fraction": JOINT_CONTACT_FRACTION,
    }


def horizontal_mate_faces(feature: App.DocumentObject, face_z: float, above: bool) -> list[Part.Face]:
    """Planar horizontal faces the feature presents exactly in a mating plane."""
    box = feature.Shape.BoundBox
    if above and box.ZMax < face_z - MATE_PLANE_TOLERANCE:
        return []
    if not above and box.ZMin > face_z + MATE_PLANE_TOLERANCE:
        return []
    return [
        face
        for face in feature.Shape.Faces
        if isinstance(face.Surface, Part.Plane)
        and abs(face.Surface.Axis.z) > 0.999
        and abs(face.CenterOfMass.z - face_z) <= MATE_PLANE_TOLERANCE
    ]


def saddle_mate_area(feature: App.DocumentObject, axle_x: float) -> float:
    """Cylindrical area a saddle wraps onto the motor barrel at the clamp shim radius."""
    radius = MOTOR_RADIUS + MATE_SADDLE_GAP
    return sum(
        face.Area
        for face in feature.Shape.Faces
        if isinstance(face.Surface, Part.Cylinder)
        and abs(face.Surface.Radius - radius) <= MATE_SADDLE_TOLERANCE
        and abs(face.Surface.Center.x - axle_x) <= MATE_PLANE_TOLERANCE
    )


def plan_overlap(first: App.BoundBox, second: App.BoundBox) -> bool:
    """Do two coplanar faces overlap in plan view?"""
    return min(first.XMax, second.XMax) - max(first.XMin, second.XMin) > 0.05 and min(first.YMax, second.YMax) - max(first.YMin, second.YMin) > 0.05


def plan_distance(box: App.BoundBox, x: float, y: float) -> float:
    """Plan-view distance from a point to a bounding box, zero when the point sits inside it."""
    return math.hypot(max(box.XMin - x, 0.0, x - box.XMax), max(box.YMin - y, 0.0, y - box.YMax))


def mate_window(face_z: float, x: float, y: float, bounds: tuple[float, float, float, float]) -> Part.Face:
    """The patch of a declared mating face one mount is allowed to seat on."""
    x_min, x_max, y_min, y_max = bounds
    low_x, high_x = max(x_min, x - MATE_SEARCH_RADIUS), min(x_max, x + MATE_SEARCH_RADIUS)
    low_y, high_y = max(y_min, y - MATE_SEARCH_RADIUS), min(y_max, y + MATE_SEARCH_RADIUS)
    corners = ((low_x, low_y), (high_x, low_y), (high_x, high_y), (low_x, high_y), (low_x, low_y))
    return Part.Face(Part.makePolygon([App.Vector(corner_x, corner_y, face_z) for corner_x, corner_y in corners]))


def mate_overlap_area(window: Part.Face, mounted: list[Part.Face], counter: list[Part.Face]) -> float:
    """Area the mount and its support genuinely share inside the declared face patch."""
    total = 0.0
    for face in mounted:
        if not plan_overlap(face.BoundBox, window.BoundBox):
            continue
        clipped = face.common(window)
        if clipped.isNull() or clipped.Area <= 0.0:
            continue
        for other in counter:
            if not plan_overlap(clipped.BoundBox, other.BoundBox):
                continue
            common = clipped.common(other)
            if not common.isNull():
                total += common.Area
    return total


def validate_support() -> dict[str, object]:
    """No non-structural assembly may end in mid-air, and every mate is face to face."""
    features_by_entity: dict[str, list[App.DocumentObject]] = {}
    systems: dict[str, str] = {}
    for feature in FEATURES:
        features_by_entity.setdefault(feature.EntityId, []).append(feature)
        systems.setdefault(feature.EntityId, feature.System)
    mounted = {record["entity"] for record in MOUNT_RECORDS}
    failures = [
        f"{entity} ({system}) neither mates to a declared face nor carries an unsupported= annotation."
        for entity, system in sorted(systems.items())
        if system != "structure" and entity not in mounted and entity not in UNSUPPORTED_REASONS
    ]
    counter_cache: dict[str, list[tuple[str, Part.Face]]] = {}
    proximate_only = 0
    for record in MOUNT_RECORDS:
        face_z, direction, depth, x_min, x_max, y_min, y_max, _ = MATING_FACES[record["face"]]
        if not (x_min <= record["x"] <= x_max and y_min <= record["y"] <= y_max):
            failures.append(f"{record['entity']} mount at ({record['x']:.0f}, {record['y']:.0f}) lies outside {record['face']}.")
            continue
        above = direction == "up"
        sign = 1.0 if above else -1.0
        near = [
            feature
            for feature in features_by_entity[record["entity"]]
            if plan_distance(feature.Shape.BoundBox, record["x"], record["y"]) <= MATE_SEARCH_RADIUS
        ]
        proximate = any(
            -depth <= ((feature.Shape.BoundBox.ZMin if above else feature.Shape.BoundBox.ZMax) - face_z) * sign <= 0.5
            for feature in near
        )
        patch = mate_window(face_z, record["x"], record["y"], (x_min, x_max, y_min, y_max))
        if depth > 1.0:
            area = sum(saddle_mate_area(feature, record["x"]) for feature in near)
        else:
            if record["face"] not in counter_cache:
                counter_cache[record["face"]] = [
                    (feature.EntityId, face)
                    for feature in FEATURES
                    for face in horizontal_mate_faces(feature, face_z, not above)
                ]
            seated = [face for feature in near for face in horizontal_mate_faces(feature, face_z, above)]
            counter = [face for entity, face in counter_cache[record["face"]] if entity != record["entity"]]
            area = mate_overlap_area(patch, seated, counter or ([patch] if record["face"] in GROUND_FACES else []))
        if area >= MATE_MIN_AREA:
            continue
        proximate_only += 1 if proximate else 0
        failures.append(
            f"{record['entity']} declares {record['face']} at ({record['x']:.0f}, {record['y']:.0f}) "
            f"but only shares {area:.0f} mm^2 of coincident face with it."
        )
    report_failures("mounting support", failures)
    return {
        "mounted_assemblies": sorted(mounted),
        "declared_unsupported": UNSUPPORTED_REASONS,
        "mates_checked": len(MOUNT_RECORDS),
        "face_to_face": {
            "plane_tolerance_mm": MATE_PLANE_TOLERANCE,
            "saddle_shim_mm": MATE_SADDLE_GAP,
            "min_shared_area_mm2": MATE_MIN_AREA,
            "mates_merely_proximate": proximate_only,
        },
        "mating_faces": {name: {"z_mm": spec[0], "direction": spec[1], "description": spec[7]} for name, spec in MATING_FACES.items()},
    }


def record_mount(entity: str, face: str, x: float, y: float) -> None:
    MOUNT_RECORDS.append({"entity": entity, "face": face, "x": x, "y": y})


def mount_studs(
    entity: str,
    face: str,
    center: tuple[float, float],
    footprint: tuple[float, float],
    system: str,
) -> float:
    """Four isolated studs plus a tray landing on a declared face; returns the housing seat z."""
    face_z, direction, _, x_min, x_max, y_min, y_max, _ = MATING_FACES[face]
    sign = 1.0 if direction == "up" else -1.0
    x, y = center
    length, width = footprint
    stud_x = max(22.0, min(length * 0.38, x - x_min - 12, x_max - x - 12))
    stud_y = max(22.0, min(width * 0.38, y - y_min - 12, y_max - y - 12))
    for mount_x in (x - stud_x, x + stud_x):
        for mount_y in (y - stud_y, y + stud_y):
            root = App.Vector(mount_x, mount_y, face_z if direction == "up" else face_z - 24)
            flange = App.Vector(mount_x, mount_y, face_z if direction == "up" else face_z - 6)
            foot = Part.makeCylinder(10, 24, root).fuse(Part.makeCylinder(20, 6, flange))
            add_shape(entity, "isolated-mount", "steel", system, foot.removeSplitter())
            MOUNT_FASTENERS.append((mount_x, mount_y, face_z))
    tray = rounded_box((length, width, 14), (x, y, face_z + sign * 31.0), 4)
    for slot_x in (x - length * 0.3, x, x + length * 0.3):
        tray = tray.cut(rounded_box((length * 0.13, width * 0.62, 30), (slot_x, y, face_z + sign * 31.0), 12))
    add_shape(entity, "chassis-mounting-tray", "dark_steel", system, tray.removeSplitter(), fits="isolated-mount")
    record_mount(entity, face, x, y)
    return face_z + sign * 39.0


def motor_crown_saddle(entity: str, axle_x: float, footprint: tuple[float, float], system: str) -> float:
    """Saddle pedestal wrapping the motor crown; returns the seat z above it."""
    length, width = footprint
    pedestal = rounded_box((length, width, 66), (axle_x, 0, MOTOR_CROWN_Z - 5), 18).cut(motor_envelope(axle_x, MATE_SADDLE_GAP))
    add_shape(entity, "motor-crown-saddle", "dark_steel", system, pedestal.removeSplitter())
    for rib_x in (axle_x - length * 0.36, axle_x + length * 0.36):
        rib = rounded_box((24, width + 40, 108), (rib_x, 0, MOTOR_CROWN_Z - 26), 8).cut(motor_envelope(axle_x, MATE_SADDLE_GAP))
        add_shape(entity, "saddle-clamp-rib", "steel", system, rib.removeSplitter(), fits="motor-crown-saddle")
    record_mount(entity, "front-motor-crown" if axle_x < 0 else "rear-motor-crown", axle_x, 0.0)
    return MOTOR_CROWN_Z + 28.0


def add_route(
    entity: str,
    role: str,
    material: str,
    system: str,
    points: list[tuple[float, float, float]],
    radius: float,
    source_entity: str,
    target_entity: str,
) -> None:
    if len(points) < 2:
        raise ValueError("A physical route requires at least two endpoints.")
    validate_route_wheel_clearance(role, points, radius)
    validate_route_occupant_clearance(role, points, radius)
    ROUTE_ROLES.setdefault(entity, set()).update({role, f"{role}-elbow", f"{role}-source-connector", f"{role}-target-connector"})
    for start, end in zip(points, points[1:]):
        add_link(entity, role, material, system, start, end, radius)
    for point in points[1:-1]:
        add_shape(entity, f"{role}-elbow", material, system, Part.makeSphere(radius, vector(point)), fits=role)
    source_sleeve_end = tuple(points[0][axis] + (points[1][axis] - points[0][axis]) * 0.12 for axis in range(3))
    target_sleeve_end = tuple(points[-1][axis] + (points[-2][axis] - points[-1][axis]) * 0.12 for axis in range(3))
    add_link(entity, f"{role}-source-connector", "electronics", system, points[0], source_sleeve_end, radius * 1.35, fits=role)
    add_link(entity, f"{role}-target-connector", "electronics", system, points[-1], target_sleeve_end, radius * 1.35, fits=role)
    endpoints = {source_entity, target_entity}
    for endpoint in endpoints - {entity}:
        INTERFERENCE_ALLOWANCES.setdefault(tuple(sorted((entity, endpoint))), f"{entity} terminates inside {endpoint}")
    for contract in ROUTE_CONTRACTS:
        shared = endpoints & {contract["source_entity_id"], contract["target_entity_id"]}
        if shared and contract["entity_id"] != entity:
            CONNECTOR_ALLOWANCES.setdefault(tuple(sorted((entity, contract["entity_id"]))), f"both harnesses terminate in {sorted(shared)[0]}")
    ROUTE_CONTRACTS.append({
        "entity_id": entity,
        "role": role,
        "source_entity_id": source_entity,
        "target_entity_id": target_entity,
        "authority": "assumption-derived physical route with CAD endpoints; packaging, shielding, bend radius, fastening, and validation remain open",
    })


def add_finned_controller(
    entity: str,
    face: str,
    center: tuple[float, float],
    size: tuple[float, float, float],
    material: str = "cast_aluminium",
    system: str = "power-electronics",
) -> None:
    x, y = center
    length, width, height = size
    sign = 1.0 if MATING_FACES[face][1] == "up" else -1.0
    if face.endswith("motor-crown"):
        seat_z = motor_crown_saddle(entity, x, (length + 40, width + 30), system)
    else:
        seat_z = mount_studs(entity, face, center, (length + 70, width + 70), system)
    z = seat_z + sign * height / 2
    validate_occupant_clearance(entity, (x, y, z), (length + 70, width + 70, height + 78))
    validate_wheel_box_clearance(entity, (x, y, z), (length + 70, width + 70, height))
    corner_radius = min(24, width * 0.1)
    housing = rounded_box(size, (x, y, z), corner_radius)
    housing = housing.cut(rounded_box((length - 26, width - 26, 6), (x, y, z + sign * (height / 2 - 9)), corner_radius))
    for boss_x in (x - length * 0.4, x + length * 0.4):
        for boss_y in (y - width * 0.38, y + width * 0.38):
            housing = housing.cut(Part.makeCylinder(7, height + 8, App.Vector(boss_x, boss_y, z - height / 2 - 4)))
    add_shape(entity, "sealed-housing", material, system, housing.removeSplitter())
    add_rounded(entity, "sealed-lid", "aluminium", system, (length - 30, width - 30, 8), (x, y, z + sign * (height / 2 - 7)), corner_radius, fits="sealed-housing")
    for index in range(10):
        fin_x = x - length * 0.41 + index * length * 0.091
        add_rounded(entity, "cooling-fin", "aluminium", system, (8, width * 0.86, height * 0.24), (fin_x, y, z + sign * height * 0.5), 2, fits="sealed-housing,sealed-lid")
    for side in (-1, 1):
        connector_y = y + side * width * 0.53
        add_shape(entity, "shielded-hv-connector", "hv_orange", system, Part.makeCylinder(28, 42, App.Vector(x - length * 0.22, connector_y - side * 21, z), App.Vector(0, side, 0)), fits="sealed-housing")


def build_chassis() -> None:
    floor = cut_wheel_clearance(rounded_box((3520, 1580, 46), (20, 0, 305), 150))
    for axle_x in (FRONT_AXLE_X, REAR_AXLE_X):
        floor = floor.cut(motor_envelope(axle_x, 16))
    add_shape("floor-pan", "stamped-floor-with-wheelhouses", "aluminium", "structure", floor.removeSplitter())
    for side in (-1, 1):
        sill_center = (SILL_CENTER_X, side * SILL_CENTER_Y, 405)
        sill = rounded_box((SILL_SPAN, 120, 210), sill_center, 42)
        channel_cavity = rounded_box((CIRCUIT_SPAN + 20, 100, 64), (CIRCUIT_CENTER_X, side * SILL_CENTER_Y, 426), 20)
        add_shape("sill-panels", "closed-section-sill", "aluminium", "structure", sill.cut(channel_cavity).removeSplitter())
        add_rounded("sill-panels", "inner-reinforcement", "steel", "structure", (SILL_SPAN - 100, 42, 116), (SILL_CENTER_X, side * 680, 420), 18, fits="closed-section-sill")
    for x in (-920, -480, 0, 480, 900):
        member = rounded_box((92, 1410, 92), (x, 0, 350), 30)
        member = member.cut(rounded_box((56, 1330, 60), (x, 0, 336), 22))
        add_shape("floor-pan", "crossmember", "steel", "structure", member.removeSplitter(), fits="stamped-floor-with-wheelhouses")
    for axle_x, entity in ((FRONT_AXLE_X, "front-subframe"), (REAR_AXLE_X, "rear-subframe")):
        corners = [
            (axle_x - 360, -300, 330),
            (axle_x + 360, -300, 330),
            (axle_x + 360, 300, 330),
            (axle_x - 360, 300, 330),
        ]
        for start, end in zip(corners, corners[1:] + corners[:1], strict=True):
            add_link(entity, "inboard-hydroformed-member", "steel", "structure", start, end, 48)
        for corner in corners:
            add_shape(entity, "inboard-hydroformed-member-node", "steel", "structure", Part.makeSphere(70, vector(corner)), fits="inboard-hydroformed-member")
        tube_x = axle_x + (RACK_OFFSET_X if axle_x < 0 else -RACK_OFFSET_X)
        add_link(entity, "cross-tube", "steel", "structure", (tube_x, -300, 330), (tube_x, 300, 330), 48, fits="inboard-hydroformed-member")
        # Machined landing pads on the rail crowns: without them the declared subframe-top
        # mating plane has no real face, only the tangent of a hydroformed tube.
        for pad_y in (-315, 315):
            add_rounded(entity, "rail-crown-pad", "steel", "structure", (230, 140, 30), (axle_x, pad_y, SUBFRAME_TOP_Z - 15), 20, fits="inboard-hydroformed-member,cross-tube")
        if axle_x < 0:
            for clamp_y in (-250, 250):
                add_rounded(entity, "rack-mount-pad", "steel", "structure", (130, 120, 30), (tube_x, clamp_y, SUBFRAME_TOP_Z - 15), 16, fits="cross-tube,inboard-hydroformed-member")
    for side in (-1, 1):
        add_link("crash-structure", "front-crash-rail", "aluminium", "structure", (-2200, side * 330, 470), (-1790, side * 300, 380), 62)
        add_link("crash-structure", "rear-crash-rail", "aluminium", "structure", (1840, side * 300, 370), (2230, side * 260, 500), 58)
    for beam_x, beam_width, beam_top in ((FRONT_BEAM_X, 800, FRONT_BEAM_TOP_Z), (REAR_BEAM_X, 660, REAR_BEAM_TOP_Z)):
        beam = rounded_box((BEAM_LENGTH_X, beam_width, 150), (beam_x, 0, beam_top - 75), 30)
        beam = beam.cut(rounded_box((BEAM_LENGTH_X - 76, beam_width - 90, 106), (beam_x, 0, beam_top - 98), 22))
        for lightening_y in (-beam_width * 0.28, 0.0, beam_width * 0.28):
            beam = beam.cut(Part.makeCylinder(38, BEAM_LENGTH_X + 20, App.Vector(beam_x - BEAM_LENGTH_X / 2 - 10, lightening_y, beam_top - 75), App.Vector(1, 0, 0)))
        add_shape("equipment-mounts", f"{'front' if beam_x < 0 else 'rear'}-equipment-crossmember", "steel", "structure", beam.removeSplitter())
    add_rounded("equipment-mounts", "rear-quarter-rail", "steel", "structure", (280, 130, 70), (QUARTER_RAIL_X, QUARTER_RAIL_Y, QUARTER_RAIL_TOP_Z - 35), 18)
    add_link("equipment-mounts", "quarter-rail-brace", "steel", "structure", (1812, 300, 378), (QUARTER_RAIL_X - 80, QUARTER_RAIL_Y, QUARTER_RAIL_TOP_Z - 35), 26, fits="rear-quarter-rail")


def build_battery() -> None:
    tray = rounded_box((PACK_SPAN, 1300, 92), (PACK_CENTER_X, 0, 405), 115)
    tray = tray.cut(rounded_box((PACK_SPAN - 150, 1170, 40), (PACK_CENTER_X, 0, 431), 90))
    for rib_x in (PACK_CENTER_X - 600, PACK_CENTER_X - 200, PACK_CENTER_X + 200, PACK_CENTER_X + 600):
        tray = tray.cut(rounded_box((70, 1240, 26), (rib_x, 0, 346), 24))
    add_shape("battery-enclosure", "lower-tray", "cast_aluminium", "battery", tray.removeSplitter())
    for side in (-1, 1):
        add_rounded("battery-enclosure", "perimeter-extrusion", "aluminium", "battery", (PACK_SPAN - 80, 74, 176), (PACK_CENTER_X, side * 610, 500), 26, fits="lower-tray")
    for x in (PACK_FRONT_X + 45, PACK_REAR_X - 45):
        add_rounded("battery-enclosure", "perimeter-casting", "aluminium", "battery", (90, 1150, 176), (x, 0, 500), 30, fits="lower-tray,perimeter-extrusion")
    for boss_x in (PACK_FRONT_X + 140, PACK_CENTER_X, PACK_REAR_X - 140):
        for boss_y in (-560, 560):
            add_shape("battery-enclosure", "pack-mount-boss", "steel", "battery", Part.makeCylinder(34, 31, App.Vector(boss_x, boss_y, FLOOR_TOP_Z)), fits="lower-tray")
            record_mount("battery-enclosure", "floor-pan-top", boss_x, boss_y)
    for row in range(4):
        for column in range(5):
            center = (PACK_CENTER_X - 720 + column * 360, -405 + row * 270, PACK_TRAY_FLOOR_Z + 66)
            case = rounded_box((326, 250, 132), center, 18)
            case = case.cut(rounded_box((286, 210, 12), (center[0], center[1], center[2] + 66), 14))
            case = case.cut(Part.makeCylinder(15, 24, App.Vector(center[0] - 118, center[1] + 54, center[2] + 54)))
            add_shape("battery-modules", "cell-module-case", "module", "battery", case.removeSplitter())
            add_shape("battery-modules", "module-vent-disc", "dielectric", "battery", Part.makeCylinder(14, 10, App.Vector(center[0] - 118, center[1] + 54, center[2] + 58)), fits="cell-module-case")
            for terminal_side in (-1, 1):
                add_shape("battery-modules", "module-terminal", "copper", "battery", Part.makeCylinder(15, 18, App.Vector(center[0] + terminal_side * 118, center[1] - 54, center[2] + 66)), fits="cell-module-case")
    for row in range(4):
        add_rounded("battery-modules", "row-busbar", "copper", "battery", (PACK_SPAN - 280, 18, 12), (PACK_CENTER_X, -405 + row * 270 - 54, PACK_TRAY_FLOOR_Z + 148), 6, fits="module-terminal")
    for channel_y in (-500, -170, 170, 500):
        add_rounded("battery-enclosure", "cooling-channel", "coolant", "battery", (PACK_SPAN - 160, 24, 22), (PACK_CENTER_X, channel_y, 456), 8, fits="lower-tray,perimeter-casting")
    lid = rounded_box((PACK_SPAN, 1300, 20), (PACK_CENTER_X, 0, PACK_LID_TOP_Z - 10), 115)
    for bolt_x in range(-8, 9):
        for bolt_y in (-628, 628):
            lid = lid.cut(Part.makeCylinder(9, 26, App.Vector(PACK_CENTER_X + bolt_x * 118, bolt_y, PACK_LID_TOP_Z - 23)))
    for swage_y in (-380, -130, 130, 380):
        lid = lid.cut(rounded_box((PACK_SPAN - 260, 66, 7), (PACK_CENTER_X, swage_y, PACK_LID_TOP_Z - 3.5), 26))
    add_shape("battery-enclosure", "sealed-upper-lid", "aluminium", "battery", lid.removeSplitter(), fits="perimeter-extrusion")


def build_hv_junction() -> None:
    """Contactor and pyrofuse unit on the pack lid: flanged case, lid rim, terminals, bosses."""
    x, y, _ = HV_JUNCTION_CENTER
    length, width, height = 330.0, 300.0, 164.0
    seat_z = mount_studs("hv-junction", "pack-lid-top", (x, y), (length + 56, width + 56), "electrical")
    z = seat_z + height / 2
    validate_occupant_clearance("hv-junction", (x, y, z), (length + 56, width + 56, height + 78))
    case = rounded_box((length, width, height), (x, y, z), 26)
    case = case.cut(rounded_box((length - 44, width - 44, height - 40), (x, y, z + 6), 16))
    for harness_side in (-1, 1):
        case = case.cut(Part.makeCylinder(26, 60, App.Vector(x + harness_side * length * 0.26, y - width / 2 - 30, z - 18), App.Vector(0, 1, 0)))
    add_shape("hv-junction", "contactor-case", "electronics", "electrical", case.removeSplitter())
    add_rounded("hv-junction", "sealed-lid", "cast_aluminium", "electrical", (length - 16, width - 16, 18), (x, y, z + height / 2 + 3), 20, fits="contactor-case")
    add_rounded("hv-junction", "lid-sealing-rim", "dielectric", "electrical", (length - 4, width - 4, 10), (x, y, z + height / 2 - 3), 24, fits="contactor-case,sealed-lid")
    for contactor_x in (x - 86, x + 20):
        add_shape("hv-junction", "main-contactor", "electronics", "electrical", Part.makeCylinder(48, 104, App.Vector(contactor_x, y + 62, z - 26)), fits="contactor-case,internal-busbar,sealed-lid,lid-sealing-rim")
        add_shape("hv-junction", "contactor-coil-cap", "signal", "electrical", Part.makeCylinder(31, 22, App.Vector(contactor_x, y + 62, z + 78)), fits="main-contactor,sealed-lid,lid-sealing-rim,contactor-case")
    add_shape("hv-junction", "pyrofuse-body", "hv_orange", "electrical", Part.makeCylinder(42, 128, App.Vector(x + 104, y - 68, z - 44)), fits="contactor-case,sealed-lid,lid-sealing-rim")
    add_shape("hv-junction", "pyrofuse-initiator", "signal", "electrical", Part.makeCylinder(18, 34, App.Vector(x + 104, y - 68, z + 84)), fits="pyrofuse-body,sealed-lid,lid-sealing-rim")
    for terminal_index, terminal_y in enumerate((y - 96, y - 24, y + 48)):
        add_shape("hv-junction", "hv-terminal-boss", "hv_orange", "electrical", Part.makeCylinder(27, 46, App.Vector(x - length / 2 - 18, terminal_y, z + 10), App.Vector(1, 0, 0)), fits="contactor-case")
        add_shape("hv-junction", "hv-terminal-stud", "copper", "electrical", Part.makeCylinder(11, 74, App.Vector(x - length / 2 - 26, terminal_y, z + 10), App.Vector(1, 0, 0)), fits="hv-terminal-boss,contactor-case,main-contactor")
        add_rounded("hv-junction", "internal-busbar", "copper", "electrical", (length - 96, 22, 9), (x + 6, terminal_y, z + 4 + terminal_index * 12), 4, fits="contactor-case,main-contactor,pyrofuse-body,hv-terminal-stud")
    for boss_y in (y - 108, y + 108):
        add_shape("hv-junction", "lv-connector-boss", "signal", "electrical", Part.makeCylinder(21, 40, App.Vector(x + length / 2 + 14, boss_y, z - 22), App.Vector(-1, 0, 0)), fits="contactor-case,pyrofuse-body,main-contactor")
    for flange_x in (x - length / 2 - 22, x + length / 2 + 22):
        add_rounded("hv-junction", "mounting-flange", "cast_aluminium", "electrical", (44, width - 40, 16), (flange_x, y, z - height / 2 + 8), 8, fits="contactor-case")


def build_motor(entity: str, axle_x: float) -> None:
    axis_start = App.Vector(axle_x, -MOTOR_HALF_WIDTH, MOTOR_AXIS_Z)
    axis = App.Vector(0, 1, 0)
    add_shape(entity, "motor-housing", "cast_aluminium", "driveline", Part.makeCylinder(MOTOR_RADIUS, MOTOR_HALF_WIDTH * 2, axis_start, axis), "motor-housing")
    for offset in range(-190, 191, 38):
        add_shape(entity, "housing-cooling-rib", "aluminium", "driveline", Part.makeTorus(MOTOR_RADIUS + 8, 8, App.Vector(axle_x, offset, MOTOR_AXIS_Z), axis), fits="motor-housing")
    add_shape(entity, "rotor-stack", "steel", "driveline", Part.makeCylinder(112, 500, App.Vector(axle_x, -250, MOTOR_AXIS_Z), axis), "motor-rotor", fits="motor-housing")
    add_shape(entity, "rotor-shaft", "dark_steel", "driveline", Part.makeCylinder(34, 720, App.Vector(axle_x, -360, MOTOR_AXIS_Z), axis), "motor-rotor", fits="rotor-stack,motor-housing")
    for offset in range(-165, 166, 55):
        add_shape(entity, "stator-winding", "copper", "driveline", Part.makeTorus(154, 15, App.Vector(axle_x, offset, MOTOR_AXIS_Z), axis), "stator-coil", fits="motor-housing")
    for side in (-1, 1):
        cap_y = side * (MOTOR_HALF_WIDTH + 21)
        add_shape(entity, "sealed-end-cap", "cast_aluminium", "driveline", Part.makeCylinder(228, 34, App.Vector(axle_x, cap_y - (34 if side > 0 else 0), MOTOR_AXIS_Z), axis), fits="motor-housing,rotor-stack,rotor-shaft")
    gearbox_x = axle_x + (-GEARBOX_OFFSET_X if axle_x < 0 else GEARBOX_OFFSET_X)
    casing = Part.makeCylinder(GEARBOX_RADIUS, 290, App.Vector(gearbox_x, -145, MOTOR_AXIS_Z), axis).cut(motor_envelope(axle_x))
    add_shape("reduction-gears", "gearbox-casing", "cast_aluminium", "driveline", casing.removeSplitter())
    for radius, width, offset in ((138, 34, -80), (94, 40, 32), (56, 46, 100)):
        add_shape("reduction-gears", "helical-gear-envelope", "steel", "driveline", Part.makeCylinder(radius, width, App.Vector(gearbox_x, offset, MOTOR_AXIS_Z), axis), "gear", fits="gearbox-casing")
    inverter = "front-inverter" if axle_x < 0 else "rear-inverter"
    add_finned_controller(inverter, "front-motor-crown" if axle_x < 0 else "rear-motor-crown", (axle_x, 0), (440, 380, 130))
    for side in (-1, 1):
        inner_y = side * 275
        outer_y = side * 570
        add_link(entity, "half-shaft", "dark_steel", "driveline", (axle_x, inner_y, 540), (axle_x, outer_y, WHEEL_CENTER_Z), 24, dynamic="driveshaft", fits="rotor-shaft")
        add_shape(entity, "cv-joint-inner", "steel", "driveline", Part.makeSphere(52, App.Vector(axle_x, inner_y, 540)), "driveshaft", fits="half-shaft,rotor-shaft,rotor-stack,sealed-end-cap,motor-housing")
        add_shape(entity, "cv-joint-outer", "steel", "driveline", Part.makeSphere(48, App.Vector(axle_x, outer_y, WHEEL_CENTER_Z)), "driveshaft", fits="half-shaft")
    clearance = drive_unit_cutter(axle_x)
    for bracket_y in (-315, 315):
        bracket = rounded_box((200, 130, 220), (axle_x, bracket_y, SUBFRAME_TOP_Z + 110), 18).cut(clearance)
        add_shape(entity, "subframe-mount-bracket", "steel", "driveline", bracket.removeSplitter())
        record_mount(entity, "front-subframe-top" if axle_x < 0 else "rear-subframe-top", axle_x, bracket_y)


def revolved_section(
    profile: tuple[tuple[float, float], ...],
    axle_x: float,
    y: float,
) -> Part.Shape:
    """Revolve a closed (axial, radial) section about the wheel axis at one corner."""
    points = [App.Vector(axle_x, y + axial, WHEEL_CENTER_Z + radial) for axial, radial in profile]
    face = Part.Face(Part.makePolygon([*points, points[0]]))
    return face.revolve(App.Vector(axle_x, y, WHEEL_CENTER_Z), App.Vector(0, 1, 0), 360)


# The tyre casing section, mirrored about the wheel plane: bead heel and toe on the rim
# seat, the sidewall bulge at maximum section, the shoulder radius, then the tread band.
TIRE_SECTION = (
    (-84.0, RIM_SEAT_RADIUS), (-92.0, RIM_SEAT_RADIUS + 8), (-105.35, 272.0), (-98.0, 296.0),
    (-88.0, TIRE_OUTER_RADIUS - 3), (-80.0, TIRE_OUTER_RADIUS), (80.0, TIRE_OUTER_RADIUS),
    (88.0, TIRE_OUTER_RADIUS - 3), (98.0, 296.0), (105.35, 272.0), (92.0, RIM_SEAT_RADIUS + 8),
    (84.0, RIM_SEAT_RADIUS),
)
# Rim section: outer loop over both bead flanges and the drop centre, inner loop 10 mm below.
RIM_SECTION = (
    (-95.0, 262.0), (-84.0, 262.0), (-82.0, RIM_SEAT_RADIUS), (-36.0, 236.0), (-26.0, 214.0),
    (26.0, 214.0), (36.0, 236.0), (82.0, RIM_SEAT_RADIUS), (84.0, 262.0), (95.0, 262.0),
    (95.0, 252.0), (86.0, 252.0), (84.0, 231.0), (36.0, 226.0), (26.0, 204.0),
    (-26.0, 204.0), (-36.0, 226.0), (-84.0, 231.0), (-86.0, 252.0), (-95.0, 252.0),
)


def build_tire(axle_x: float, y: float, corner: str) -> None:
    """Revolved casing with circumferential grooves and an alternating shoulder tread."""
    axis = App.Vector(0, 1, 0)
    cutters = [
        Part.makeCylinder(TIRE_OUTER_RADIUS + 4, 22, App.Vector(axle_x, y + groove_y - 11, WHEEL_CENTER_Z), axis).cut(
            Part.makeCylinder(TIRE_OUTER_RADIUS - 9, 22, App.Vector(axle_x, y + groove_y - 11, WHEEL_CENTER_Z), axis)
        )
        for groove_y in (-46.0, 0.0, 46.0)
    ]
    for index in range(22):
        block = Part.makeBox(15, 86, 20, App.Vector(axle_x - 7.5, y - 86 if index % 2 == 0 else y, WHEEL_CENTER_Z + TIRE_OUTER_RADIUS - 9))
        block.rotate(App.Vector(axle_x, y, WHEEL_CENTER_Z), axis, index * (360.0 / 22.0))
        cutters.append(block)
    casing = revolved_section(TIRE_SECTION, axle_x, y).cut(cutters[0].multiFuse(cutters[1:]))
    add_shape("tires", f"{corner}-tire-carcass", "rubber", "running-gear", casing.removeSplitter(), "wheel")
    for bead_y in (-88.0, 88.0):
        add_shape("tires", f"{corner}-tire-bead", "dark_steel", "running-gear", Part.makeTorus(RIM_SEAT_RADIUS + 6, 4, App.Vector(axle_x, y + bead_y, WHEEL_CENTER_Z), axis), "wheel", fits=f"{corner}-tire-carcass")


def build_rim(axle_x: float, y: float, side: int, corner: str) -> None:
    """Forged rim: barrel with both bead flanges, a dished hub face, spokes and lug detail."""
    axis = App.Vector(0, 1, 0)
    face_y = y + side * 30
    add_shape("wheels", f"{corner}-rim-barrel", "aluminium", "running-gear", revolved_section(RIM_SECTION, axle_x, y).removeSplitter(), "wheel", fits=f"{corner}-tire-carcass")
    for flange_y, flange_role in ((-side * 89.0, "rim-inner-flange"), (side * 89.0, "rim-outer-flange")):
        add_shape("wheels", f"{corner}-{flange_role}", "aluminium", "running-gear", Part.makeTorus(258, 8, App.Vector(axle_x, y + flange_y, WHEEL_CENTER_Z), axis), "wheel", fits=f"{corner}-rim-barrel,{corner}-tire-carcass,{corner}-tire-bead")
    hub_face = Part.makeCylinder(88, 22, App.Vector(axle_x, face_y - side * 11, WHEEL_CENTER_Z), axis)
    hub_face = hub_face.cut(Part.makeCylinder(30, 30, App.Vector(axle_x, face_y - side * 15, WHEEL_CENTER_Z), axis))
    add_shape("wheels", f"{corner}-rim-hub-face", "aluminium", "running-gear", hub_face.removeSplitter(), "wheel", fits=f"{corner}-hub")
    barrel_bore = Part.makeCylinder(210, 300, App.Vector(axle_x, y - 150, WHEEL_CENTER_Z), axis)
    hub_bore = Part.makeCylinder(64, 300, App.Vector(axle_x, y - 150, WHEEL_CENTER_Z), axis)
    for spoke in range(10):
        arm = rounded_box((150, 40, 28), (axle_x + 140, face_y, WHEEL_CENTER_Z), 12)
        arm.rotate(App.Vector(axle_x, y, WHEEL_CENTER_Z), axis, spoke * 36.0 + 18.0)
        add_shape("wheels", f"{corner}-forged-spoke", "aluminium", "running-gear", arm.common(barrel_bore).cut(hub_bore).removeSplitter(), "wheel", fits=f"{corner}-rim-barrel,{corner}-rim-hub-face")
    for lug in range(5):
        lug_angle = lug * math.tau / 5
        lug_center = App.Vector(axle_x + math.cos(lug_angle) * 58, face_y + side * 3, WHEEL_CENTER_Z + math.sin(lug_angle) * 58)
        add_shape("wheels", f"{corner}-lug-nut", "dark_steel", "running-gear", Part.makeCylinder(10, 18, lug_center, App.Vector(0, side, 0)), "wheel", fits=f"{corner}-rim-hub-face,{corner}-hub")
    cap_root = App.Vector(axle_x, face_y + side * 7, WHEEL_CENTER_Z)
    cap = Part.makeCylinder(46, 12, cap_root, App.Vector(0, side, 0)).fuse(Part.makeSphere(46, cap_root))
    add_shape("wheels", f"{corner}-centre-cap", "dark_steel", "running-gear", cap.common(Part.makeCylinder(46, 40, cap_root, App.Vector(0, side, 0))).removeSplitter(), "wheel", fits=f"{corner}-rim-hub-face,{corner}-hub")
    add_shape("wheels", f"{corner}-hub", "steel", "running-gear", Part.makeCylinder(56, 108, App.Vector(axle_x, y - side * 54, WHEEL_CENTER_Z), App.Vector(0, side, 0)), "wheel", fits=f"{corner}-rim-barrel")


def build_brake(axle_x: float, y: float, side: int, corner: str) -> None:
    """Vented disc on its hat, and a caliper that straddles the disc rather than floating beside it."""
    disc_y = y - side * 14
    outward = App.Vector(0, side, 0)
    disc = Part.makeCylinder(145, 28, App.Vector(axle_x, disc_y - side * 14, WHEEL_CENTER_Z), outward)
    disc = disc.cut(Part.makeCylinder(78, 40, App.Vector(axle_x, disc_y - side * 20, WHEEL_CENTER_Z), outward))
    for hole in range(20):
        hole_angle = hole * math.tau / 20
        drill = App.Vector(axle_x + math.cos(hole_angle) * 112, disc_y - side * 20, WHEEL_CENTER_Z + math.sin(hole_angle) * 112)
        disc = disc.cut(Part.makeCylinder(6, 40, drill, outward))
    add_shape("brakes", f"{corner}-ventilated-disc", "steel", "running-gear", disc.removeSplitter(), "wheel")
    hat = Part.makeCylinder(78, 54, App.Vector(axle_x, disc_y - side * 14, WHEEL_CENTER_Z), App.Vector(0, -side, 0))
    hat = hat.cut(Part.makeCylinder(52, 62, App.Vector(axle_x, disc_y - side * 17, WHEEL_CENTER_Z), App.Vector(0, -side, 0)))
    add_shape("brakes", f"{corner}-disc-hat", "steel", "running-gear", hat.removeSplitter(), "wheel", fits=f"{corner}-ventilated-disc")
    caliper = rounded_box((96, 74, 168), (axle_x + 138, disc_y, WHEEL_CENTER_Z), 22)
    caliper = caliper.cut(Part.makeCylinder(149, 32, App.Vector(axle_x, disc_y - side * 16, WHEEL_CENTER_Z), outward))
    add_shape("brakes", f"{corner}-caliper", "caliper", "running-gear", caliper.removeSplitter(), fits=f"{corner}-ventilated-disc")
    add_shape("brakes", f"{corner}-caliper-bleed-nipple", "steel", "running-gear", Part.makeCylinder(6, 30, App.Vector(axle_x + 124, disc_y, WHEEL_CENTER_Z + 84), App.Vector(0, 0, 1)), fits=f"{corner}-caliper")


def build_wheel(axle_x: float, side: int, corner: str) -> None:
    y = side * WHEEL_CENTER_Y
    build_tire(axle_x, y, corner)
    build_rim(axle_x, y, side, corner)
    build_brake(axle_x, y, side, corner)


def build_suspension(axle_x: float, side: int, corner: str) -> None:
    y = side * 580
    knuckle = (axle_x, y, 390)
    for role, mount_x, mount_z, knuckle_z in (
        ("lower-control-arm-front", axle_x - 300, 320, 350),
        ("lower-control-arm-rear", axle_x + 275, 320, 350),
        ("upper-control-arm-front", axle_x - 210, 590, 470),
        ("upper-control-arm-rear", axle_x + 205, 590, 470),
    ):
        add_link("suspension", f"{corner}-{role}", "aluminium", "running-gear", (mount_x, side * 445, mount_z), (axle_x, y, knuckle_z), 22, joints=True)
    add_shape("suspension", f"{corner}-knuckle", "cast_aluminium", "running-gear", Part.makeSphere(72, vector(knuckle)))
    damper_base = (axle_x, side * 430, 400)
    add_link("suspension", f"{corner}-damper", "dark_steel", "running-gear", damper_base, (axle_x + 55, side * 405, 850), 28, joints=True)
    for index in range(8):
        spring_center = App.Vector(axle_x + 55 * index / 7, damper_base[1] + (side * 405 - damper_base[1]) * index / 7, 452 + index * 50)
        add_shape("suspension", f"{corner}-spring-coil", "steel", "running-gear", Part.makeTorus(52, 7, spring_center, App.Vector(0, 0, 1)), fits=f"{corner}-damper")


def build_steering() -> None:
    rack_x = FRONT_AXLE_X + RACK_OFFSET_X
    add_link("steering", "rack-housing", "cast_aluminium", "steering", (rack_x, -500, 470), (rack_x, 500, 470), 42)
    add_link("steering", "rack-bar", "steel", "steering", (rack_x, -495, 470), (rack_x, 495, 470), 17, fits="rack-housing")
    add_shape("steering", "rack-end-boot", "dielectric", "steering", Part.makeCylinder(30, 56, App.Vector(rack_x, -495, 470), App.Vector(0, 1, 0)), fits="rack-bar,rack-housing,tie-rod")
    for side in (-1, 1):
        add_shape("steering", "rack-clamp", "steel", "steering", Part.makeCylinder(30, 92, App.Vector(rack_x, side * 250, SUBFRAME_TOP_Z)), fits="rack-housing,rack-bar")
        record_mount("steering", "front-subframe-top", rack_x, side * 250)
        add_link("steering", "tie-rod", "steel", "steering", (rack_x, side * 480, 470), (FRONT_AXLE_X, side * 585, 395), 11, joints=True, fits="rack-housing,rack-bar")
    column = [(rack_x, -300, 520), (-1150, -335, 660), (-1000, -348, 870), (-880, -350, 975), (-800, -350, 1040)]
    for start, end in zip(column, column[1:]):
        add_link("steering", "column", "steel", "steering", start, end, 16, joints=True, fits="rack-housing,rack-bar,column")
    add_shape("steering", "column-shroud", "interior", "interior", cylinder_shape(38, (-950, -350, 900), (-812, -350, 1032)), fits="column")
    hub_center = App.Vector(-770, -350, 1070)
    column_axis = App.Vector(0.548, 0.0, 0.837)
    lateral = App.Vector(0, 1, 0)
    in_plane = column_axis.cross(lateral)
    add_shape("steering", "steering-wheel-rim", "interior", "interior", Part.makeTorus(178, 17, hub_center, column_axis), "steering-wheel")
    add_shape("steering", "steering-wheel-hub", "dark_steel", "interior", Part.makeCylinder(62, 44, hub_center - column_axis * 22, column_axis), "steering-wheel", fits="column,column-shroud")
    for spoke_angle in (0.0, math.pi, math.tau * 0.75):
        spoke = lateral * math.cos(spoke_angle) + in_plane * math.sin(spoke_angle)
        add_shape("steering", "steering-wheel-spoke", "dark_steel", "interior", Part.makeCylinder(13, 122, hub_center + spoke * 52, spoke), "steering-wheel", fits="steering-wheel-hub,steering-wheel-rim")
    add_shape("steering", "airbag-cover", "interior", "interior", Part.makeCylinder(58, 30, hub_center + column_axis * 12, column_axis), "steering-wheel", fits="steering-wheel-hub,steering-wheel-spoke")
    for stalk_side in (-1, 1):
        add_shape("steering", "column-stalk", "dark_steel", "interior", Part.makeCylinder(9, 104, App.Vector(-880, -350 + stalk_side * 26, 990), App.Vector(0.24, stalk_side, 0.18)), fits="column-shroud")


def build_lv_battery() -> None:
    """Low-voltage battery: stepped case with ribs, posts, clamp and vent, not a plain box."""
    x, y = -2000.0, -320.0
    length, width, height = 240.0, 230.0, 170.0
    seat_z = mount_studs("lv-battery", "front-equipment-beam-top", (x, y), (length + 56, width + 56), "electrical")
    z = seat_z + height / 2
    case = rounded_box((length, width, height), (x, y, z), 20)
    case = case.fuse(rounded_box((length - 40, width - 40, 22), (x, y, z + height / 2 + 8), 14))
    for handle_side in (-1, 1):
        case = case.cut(rounded_box((44, 30, 26), (x + handle_side * (length / 2 - 14), y, z + height * 0.24), 10))
    add_shape("lv-battery", "low-voltage-battery-case", "electronics", "electrical", case.removeSplitter())
    for index in range(5):
        rib_x = x - length * 0.34 + index * length * 0.17
        add_rounded("lv-battery", "case-stiffening-rib", "electronics", "electrical", (9, width + 6, height * 0.62), (rib_x, y, z - 8), 3, fits="low-voltage-battery-case")
    for post_side, post_material in ((-1, "copper"), (1, "dark_steel")):
        post_y = y + post_side * 66
        add_shape("lv-battery", "terminal-post", post_material, "electrical", Part.makeCylinder(16, 34, App.Vector(x - 62, post_y, z + height / 2 + 16)), fits="low-voltage-battery-case")
        add_shape("lv-battery", "terminal-clamp", "steel", "electrical", Part.makeTorus(21, 6, App.Vector(x - 62, post_y, z + height / 2 + 40), App.Vector(0, 0, 1)), fits="terminal-post")
    add_shape("lv-battery", "gas-vent-port", "dielectric", "electrical", Part.makeCylinder(11, 40, App.Vector(x + 76, y + width / 2 - 6, z + height * 0.3), App.Vector(0, 1, 0)), fits="low-voltage-battery-case,case-stiffening-rib")
    add_rounded("lv-battery", "hold-down-clamp", "steel", "electrical", (length + 30, 34, 16), (x, y - 52, z + height / 2 + 26), 6, fits="low-voltage-battery-case,terminal-post")


def build_charge_port() -> None:
    x = QUARTER_RAIL_X
    seat_z = mount_studs("charge-port", "rear-quarter-rail-top", (x, QUARTER_RAIL_Y), (240, 170), "electrical")
    z = seat_z + 62.0
    inlet = Part.makeCylinder(60, 74, App.Vector(x, 626, z), App.Vector(0, 1, 0))
    for bore_z, bore_radius in ((z + 18, 17), (z - 21, 22)):
        inlet = inlet.cut(Part.makeCylinder(bore_radius, 40, App.Vector(x, 636, bore_z), App.Vector(0, 1, 0)))
    add_shape("charge-port", "ccs-inlet", "dark_steel", "electrical", inlet.removeSplitter())
    add_rounded("charge-port", "inlet-mounting-flange", "dark_steel", "electrical", (150, 12, 150), (x, 694, z), 24, fits="ccs-inlet")
    add_shape("charge-port", "latch-actuator", "signal", "electrical", Part.makeCylinder(15, 48, App.Vector(x, 600, z + 52), App.Vector(0, 1, 0)), fits="ccs-inlet,harness-boot")
    add_shape("charge-port", "harness-boot", "dielectric", "electrical", Part.makeCylinder(40, 66, App.Vector(x, 622, z), App.Vector(0, -1, 0)), fits="ccs-inlet")


def build_auxiliaries() -> None:
    add_finned_controller("onboard-charger", "rear-equipment-beam-top", (REAR_BEAM_X, -60), (300, 300, 150))
    add_finned_controller("dc-dc", "front-equipment-beam-top", (-2090, 0), (240, 180, 130), "electronics")
    add_finned_controller("central-compute", "ip-equipment-plate-underside", (IP_BEAM_X, 0), (280, 280, 110), "electronics", "electrical")
    add_finned_controller("front-zone-controller", "pack-lid-top", (-935, -300), (140, 240, 110), "electronics", "electrical")
    add_finned_controller("battery-management", "pack-lid-top", (-935, 300), (140, 240, 110), "electronics", "electrical")
    add_finned_controller("cabin-zone-controller", "pack-lid-top", (-40, 430), (190, 200, 100), "electronics", "electrical")
    add_finned_controller("rear-zone-controller", "pack-lid-top", (235, 430), (200, 200, 100), "electronics", "electrical")
    build_lv_battery()
    build_charge_port()
    compressor_z = FRONT_BEAM_TOP_Z + 150
    add_shape("heat-pump", "electric-compressor", "cast_aluminium", "thermal", Part.makeCylinder(128, 260, App.Vector(-2100, 300, compressor_z), App.Vector(1, 0, 0)))
    for cradle_x in (-2060, -1980):
        cradle = rounded_box((70, 300, 170), (cradle_x, 300, FRONT_BEAM_TOP_Z + 85), 16).cut(Part.makeCylinder(129, 340, App.Vector(-2110, 300, compressor_z), App.Vector(1, 0, 0)))
        add_shape("heat-pump", "compressor-cradle", "steel", "thermal", cradle.removeSplitter(), fits="electric-compressor")
        record_mount("heat-pump", "front-equipment-beam-top", cradle_x, 300)
    add_rounded("heat-pump", "valve-block", "aluminium", "thermal", (110, 150, 150), (-1790, 300, compressor_z), 22, fits="electric-compressor")
    for port_z in (compressor_z - 40, compressor_z + 40):
        add_shape("heat-pump", "manifold-port", "coolant", "thermal", Part.makeCylinder(19, 46, App.Vector(-1745, 300, port_z), App.Vector(1, 0, 0)), fits="valve-block")
    # Every harness runs the same pair of sill lanes at |y| = LANE_Y on its own height slot,
    # so no two bundles share a corridor and none crosses a declared occupant volume.
    add_route("hv-pack-front", "shielded-hv-cable", "hv_orange", "electrical", [(-60, -500, 760), (CABIN_GAP_FRONT_X, -LANE_Y, 740), (LANE_FRONT_X, -LANE_Y, 740), (-1300, -430, 830), (FRONT_AXLE_X, -220, 900)], 22, "hv-junction", "front-inverter")
    add_route("hv-pack-rear", "shielded-hv-cable", "hv_orange", "electrical", [(180, -500, 760), (CABIN_GAP_REAR_X, -LANE_Y, 740), (LANE_REAR_X, -LANE_Y, 740), (1180, -430, 840), (REAR_AXLE_X, -220, 900)], 22, "hv-junction", "rear-inverter")
    add_route("hv-charge", "shielded-hv-cable", "hv_orange", "electrical", [(QUARTER_RAIL_X, 620, CHARGE_PORT_Z), (1660, LANE_Y, 880), (LANE_REAR_X, LANE_Y, 880), (90, LANE_Y, 880), (90, 300, 720), (90, -300, 720), (30, -400, 790)], 18, "charge-port", "hv-junction")
    add_route("lv-zones", "48v-front-zone-harness", "dark_steel", "electrical", [(-2090, -40, 630), (-1950, -60, 700), (-1850, -200, 720), (-1620, -300, 740), (-1250, -340, 780), (-1000, -460, 780), (-935, -400, 760)], 12, "dc-dc", "front-zone-controller")
    add_route("lv-zones", "48v-rear-zone-harness", "dark_steel", "electrical", [(-2090, 40, 690), (-1930, 200, 870), (-1750, 430, 880), (-1450, 580, 870), (-1150, 630, 740), (LANE_FRONT_X, LANE_Y, 660), (CABIN_GAP_REAR_X, LANE_Y, 660), (230, 430, 720)], 12, "dc-dc", "rear-zone-controller")
    add_route("lv-zones", "48v-cabin-zone-harness", "dark_steel", "electrical", [(-2010, 0, 654), (-1950, 60, 900), (-1750, 340, 880), (-1500, 560, 780), (-1100, 690, 740), (LANE_FRONT_X, LANE_Y, 720), (CABIN_GAP_FRONT_X, LANE_Y, 720), (-40, 470, 740)], 10, "dc-dc", "cabin-zone-controller")
    add_route("data-backbone", "shielded-ethernet", "signal", "electrical", [(-1040, -60, 700), (-1080, -200, 760), (-935, -260, 780)], 7, "central-compute", "front-zone-controller")
    add_route("data-backbone", "shielded-ethernet", "signal", "electrical", [(-1080, 60, 740), (-1120, 560, 800), (LANE_FRONT_X, LANE_Y, 790), (CABIN_GAP_REAR_X, LANE_Y, 790), (270, 500, 760)], 7, "central-compute", "rear-zone-controller")
    add_route("front-drive-control", "shielded-control-harness", "signal", "electrical", [(-960, -330, 790), (-1180, -440, 850), (FRONT_AXLE_X, -140, 900)], 6, "front-zone-controller", "front-inverter")
    add_route("rear-drive-control", "shielded-control-harness", "signal", "electrical", [(200, 350, 700), (CABIN_GAP_REAR_X, LANE_Y, 920), (LANE_REAR_X, LANE_Y, 920), (1180, 260, 900), (REAR_AXLE_X, 180, 900)], 6, "rear-zone-controller", "rear-inverter")
    add_route("thermal-sensors", "sensor-harness", "dark_steel", "electrical", [(-10, 420, 700), (60, 620, 750), (60, LANE_Y, 750), (-900, LANE_Y, 750), (-935, 300, 770)], 5, "cabin-zone-controller", "battery-management")
    add_route("thermal-loop", "coolant-supply", "coolant", "thermal", [(-2050, 230, 640), (-1800, 480, 760), (-1400, 640, 800), (LANE_FRONT_X, LANE_Y, 830), (LANE_REAR_X, LANE_Y, 830), (1180, 430, 870), (REAR_AXLE_X + 120, 210, 700)], 18, "heat-pump", "rear-motor")
    add_route("thermal-loop", "coolant-return", "coolant", "thermal", [(REAR_AXLE_X - 120, 210, 700), (1200, 300, 900), (LANE_REAR_X, LANE_Y, 960), (LANE_FRONT_X, LANE_Y, 960), (-1150, 700, 900), (-1550, 620, 830), (-1800, 500, 790), (-1980, 400, 780)], 16, "rear-motor", "heat-pump")

def build_circuitframe_conductors() -> None:
    def add_conductor(
        role: str,
        material: str,
        size: tuple[float, float, float],
        center: tuple[float, float, float],
        radius: float,
        fits: str = "",
    ) -> None:
        validate_wheel_box_clearance(role, center, size)
        add_rounded("circuitframe-conductors", role, material, "electrical", size, center, radius, fits=fits)

    for side, side_name in ((-1, "left"), (1, "right")):
        channel_y = side * SILL_CENTER_Y
        add_conductor(f"{side_name}-sealed-dielectric-channel", "dielectric", (CIRCUIT_SPAN, 88, 46), (CIRCUIT_CENTER_X, channel_y, SILL_CHANNEL_FLOOR_Z + 23), 18)
        record_mount("circuitframe-conductors", f"sill-channel-floor-{side_name}", CIRCUIT_CENTER_X, channel_y)
        add_conductor(f"{side_name}-laminated-hv-rail", "copper", (CIRCUIT_SPAN - 80, 28, 7), (CIRCUIT_CENTER_X, channel_y, SILL_CHANNEL_FLOOR_Z + 30), 3, f"{side_name}-sealed-dielectric-channel")
        add_conductor(f"{side_name}-48v-rail", "copper", (CIRCUIT_SPAN - 140, 11, 5), (CIRCUIT_CENTER_X, channel_y - side * 24, SILL_CHANNEL_FLOOR_Z + 29), 2, f"{side_name}-sealed-dielectric-channel")
        add_conductor(f"ethernet-{side_name}-protected-strip", "signal", (CIRCUIT_SPAN - 180, 8, 5), (CIRCUIT_CENTER_X, channel_y - side * 34, SILL_CHANNEL_FLOOR_Z + 28), 2, f"{side_name}-sealed-dielectric-channel")
    for x, role in ((CIRCUIT_FRONT_X, "front-terminal"), (CIRCUIT_REAR_X, "rear-terminal")):
        for side, side_name in ((-1, "left"), (1, "right")):
            add_conductor(f"{side_name}-{role}", "electronics", (180, 150, 72), (x, side * TERMINAL_Y, SILL_TOP_Z + 36), 18)
            record_mount("circuitframe-conductors", f"sill-top-{side_name}", x, side * TERMINAL_Y)
    add_route("circuitframe-conductors", "pack-to-sealed-rail", "hv_orange", "electrical", [(-60, -300, 700), (-130, -630, 698), (-190, -LANE_Y, 660), (-500, -LANE_Y, 660), (CIRCUIT_FRONT_X, -TERMINAL_Y, SILL_TOP_Z + 36)], 15, "hv-junction", "circuitframe-conductors")
    add_route("circuitframe-conductors", "front-inverter-terminal-link", "hv_orange", "electrical", [(CIRCUIT_FRONT_X, TERMINAL_Y, SILL_TOP_Z + 36), (-1250, 640, 720), (-1330, 340, 820), (FRONT_AXLE_X, 220, 910)], 15, "circuitframe-conductors", "front-inverter")
    add_route("circuitframe-conductors", "rear-inverter-terminal-link", "hv_orange", "electrical", [(CIRCUIT_REAR_X, TERMINAL_Y, SILL_TOP_Z + 36), (1180, 560, 810), (REAR_AXLE_X, 220, 900)], 15, "circuitframe-conductors", "rear-inverter")


def contoured_pad(
    size: tuple[float, float, float],
    center: tuple[float, float, float],
    radius: float,
    trough: float,
) -> Part.Shape:
    """A rounded pad with a cylindrical trough scooped across its upper face."""
    length, width, height = size
    x, y, z = center
    scoop = (width * width / 4 + trough * trough) / (2 * trough)
    axis = App.Vector(x - length * 0.6, y, z + height / 2 + scoop - trough)
    return rounded_box(size, center, radius).cut(Part.makeCylinder(scoop, length * 1.2, axis, App.Vector(1, 0, 0))).removeSplitter()


def backrest_point(pivot: tuple[float, float], rake: float, up: float, forward: float, y: float) -> tuple[float, float, float]:
    """A point on a raked backrest: `up` along its axis, `forward` out of its front face."""
    return (pivot[0] + up * math.sin(rake) - forward * math.cos(rake), y, pivot[1] + up * math.cos(rake) + forward * math.sin(rake))


def raked_pad(
    size: tuple[float, float, float],
    pivot: tuple[float, float],
    rake: float,
    up: float,
    y: float,
    trough: float,
) -> Part.Shape:
    """A contoured pad standing on a backrest axis, its scooped face turned forward."""
    height, width, thickness = size
    pad = contoured_pad((height, width, thickness), (0.0, 0.0, 0.0), min(40.0, thickness * 0.42), trough)
    pad.rotate(App.Vector(0, 0, 0), App.Vector(0, 1, 0), -90)
    pad.translate(App.Vector(pivot[0], y, pivot[1] + up))
    pad.rotate(App.Vector(pivot[0], y, pivot[1]), App.Vector(0, 1, 0), math.degrees(rake))
    return pad


def seat_foot(role: str, x: float, y: float) -> None:
    """Rail foot: a landing plate on the cabin floor, an upstand and its bolt head."""
    foot = rounded_box((92, 70, 11), (x, y, CABIN_FLOOR_TOP_Z + 5.5), 14)
    foot = foot.fuse(rounded_box((48, 52, 21), (x, y, CABIN_FLOOR_TOP_Z + 21), 10))
    foot = foot.fuse(Part.makeCylinder(13, 9, App.Vector(x, y, CABIN_FLOOR_TOP_Z + 31)))
    add_shape("seats", f"{role}-rail-foot", "dark_steel", "interior", foot.removeSplitter())
    record_mount("seats", "cabin-floor-top", x, y)


def seat_rails(role: str, x_front: float, x_rear: float, rail_y: float) -> None:
    """A fore-aft rail pair: open channel, slider inside it, and two feet per side."""
    span, center_x = x_rear - x_front, (x_front + x_rear) / 2
    channel = rounded_box((span, 44, 34), (center_x, rail_y, SEAT_RAIL_TOP_Z - 17), 9)
    channel = channel.cut(rounded_box((span + 8, 26, 20), (center_x, rail_y, SEAT_RAIL_TOP_Z - 7), 6))
    add_shape("seats", f"{role}-seat-rail", "dark_steel", "interior", channel.removeSplitter(), fits=f"{role}-rail-foot")
    add_rounded("seats", f"{role}-slider-rail", "steel", "interior", (span - 90, 22, 15), (center_x, rail_y, SEAT_RAIL_TOP_Z - 9), 5, dynamic="seat-slide", fits=f"{role}-seat-rail")
    for foot_x in (x_front + 46, x_rear - 46):
        seat_foot(role, foot_x, rail_y)


def seat_pan(role: str, x_front: float, x_rear: float, y: float, width: float) -> None:
    """Tubular pan frame with a pressed panel across it, carrying the cushion."""
    corners = [
        (x_front + 30, y - width / 2 + 34, SEAT_PAN_Z),
        (x_rear - 30, y - width / 2 + 34, SEAT_PAN_Z),
        (x_rear - 30, y + width / 2 - 34, SEAT_PAN_Z),
        (x_front + 30, y + width / 2 - 34, SEAT_PAN_Z),
    ]
    for start, end in zip(corners, corners[1:] + corners[:1], strict=True):
        add_link("seats", f"{role}-pan-frame", "dark_steel", "interior", start, end, 11, fits=f"{role}-seat-rail,{role}-slider-rail")
    panel = rounded_box((x_rear - x_front - 70, width - 78, 9), ((x_front + x_rear) / 2, y, SEAT_PAN_Z + 4), 26)
    for hole_x in (x_front + 150, (x_front + x_rear) / 2, x_rear - 150):
        panel = panel.cut(rounded_box((96, width * 0.42, 24), (hole_x, y, SEAT_PAN_Z + 4), 30))
    add_shape("seats", f"{role}-pan-panel", "dark_steel", "interior", panel.removeSplitter(), fits=f"{role}-pan-frame")


def seat_cushion(role: str, x_front: float, hinge_x: float, y: float, width: float, top_z: float) -> None:
    """Contoured cushion: scooped pan, rolled front lip for the thighs, side bolsters."""
    length = hinge_x - x_front
    height = top_z - SEAT_PAN_Z - 9
    add_shape(
        "seats",
        f"{role}-cushion",
        "interior",
        "interior",
        contoured_pad((length, width, height), ((x_front + hinge_x) / 2, y, top_z - height / 2), 54, 24),
        fits=f"{role}-pan-panel,{role}-pan-frame",
    )
    lip = Part.makeCylinder(38, width - 52, App.Vector(x_front + 16, y - (width - 52) / 2, top_z - 46), App.Vector(0, 1, 0))
    add_shape("seats", f"{role}-cushion-front-roll", "interior", "interior", lip, fits=f"{role}-cushion")
    for side in (-1, 1):
        bolster_y = y + side * (width / 2 - 24)
        add_link("seats", f"{role}-cushion-bolster", "interior", "interior", (x_front + 46, bolster_y, top_z - 34), (hinge_x - 34, bolster_y, top_z - 28), 40, fits=f"{role}-cushion")


def seat_backrest(
    role: str,
    base: str,
    pivot: tuple[float, float],
    rake: float,
    y: float,
    width: float,
    height: float,
    bolster_radius: float,
) -> None:
    """Raked backrest with a recliner pivot at the cushion, bolsters and a hard back panel."""
    for side in (-1, 1):
        hinge_y = y + side * (width / 2 - 12)
        disc = Part.makeCylinder(52, 24, App.Vector(pivot[0], hinge_y - side * 12, pivot[1]), App.Vector(0, side, 0))
        add_shape("seats", f"{role}-recliner-pivot", "steel", "interior", disc, dynamic="seat-recline", fits=f"{base}-pan-frame,{base}-cushion,{role}-backrest")
    add_shape("seats", f"{role}-backrest", "interior", "interior", raked_pad((height, width, 128), pivot, rake, height / 2, y, 22), fits=f"{role}-recliner-pivot,{base}-cushion")
    shell = raked_pad((height - 40, width - 30, 20), pivot, rake, height / 2, y, 3)
    shell.translate(App.Vector(math.cos(rake) * 72, 0, -math.sin(rake) * 72))
    add_shape("seats", f"{role}-backrest-shell", "dark_steel", "interior", shell, fits=f"{role}-backrest")
    for side in (-1, 1):
        bolster_y = y + side * (width / 2 - bolster_radius * 0.6)
        add_link(
            "seats",
            f"{role}-backrest-bolster",
            "interior",
            "interior",
            backrest_point(pivot, rake, 70, 30, bolster_y),
            backrest_point(pivot, rake, height - 60, 24, bolster_y),
            bolster_radius,
            fits=f"{role}-backrest",
        )


def seat_head_restraint(
    role: str,
    back: str,
    pivot: tuple[float, float],
    rake: float,
    y: float,
    width: float,
    height: float,
    crown_up: float,
) -> None:
    """Head restraint carried clear of the backrest on two exposed posts."""
    for side in (-1, 1):
        post_y = y + side * width * 0.29
        add_link(
            "seats",
            f"{role}-head-restraint-post",
            "steel",
            "interior",
            backrest_point(pivot, rake, height - 90, 16, post_y),
            backrest_point(pivot, rake, crown_up - 20, 10, post_y),
            9,
            fits=f"{back}-backrest",
        )
    add_shape("seats", f"{role}-head-restraint", "interior", "interior", raked_pad((104, width, 96), pivot, rake, crown_up, y, 14), fits=f"{role}-head-restraint-post")
    crown = backrest_point(pivot, rake, crown_up + 52, 0, y)
    SEAT_OCCUPANTS.append({
        "position": role,
        "h_point_mm": [round(pivot[0], 1), round(y, 1), round(pivot[1], 1)],
        "head_restraint_crown_mm": [round(value, 1) for value in crown],
        "head_centre_mm": [round(value, 1) for value in backrest_point(pivot, rake, crown_up + 10, 200, y)],
        "half_span_m": round((abs(y) + width / 2) / 1000.0, 4),
        "back_rake_deg": round(math.degrees(rake), 1),
    })


def build_front_seat(role: str, hinge_x: float, y: float, width: float) -> None:
    """One front bucket: rails, frame, contoured cushion, raked back, head restraint."""
    pivot = (hinge_x, FRONT_HPOINT_Z)
    rake = FRONT_SEAT_RAKE
    x_front = hinge_x - 450
    seat_rails(role, x_front + 12, hinge_x + 108, y - width * 0.31)
    seat_rails(role, x_front + 12, hinge_x + 108, y + width * 0.31)
    seat_pan(role, x_front, hinge_x + 60, y, width)
    seat_cushion(role, x_front, hinge_x, y, width, FRONT_HPOINT_Z)
    seat_backrest(role, role, pivot, rake, y, width - 26, 470, 44)
    seat_head_restraint(role, role, pivot, rake, y, width * 0.54, 470, 585)
    outboard = math.copysign(1.0, y)
    handle = Part.makeCylinder(13, 46, App.Vector(hinge_x - 10, y + outboard * (width * 0.5 - 8), FRONT_HPOINT_Z - 26), App.Vector(0.3, outboard, 0))
    add_shape("seats", f"{role}-recliner-handle", "dark_steel", "interior", handle, dynamic="seat-recline", fits=f"{role}-recliner-pivot,{role}-cushion")


def build_rear_bench(hinge_x: float, width: float) -> None:
    """Rear bench: one cushion on a shared frame under a split, separately raked backrest."""
    rake = REAR_SEAT_RAKE
    pivot = (hinge_x, REAR_HPOINT_Z)
    x_front = hinge_x - 470
    for rail_y in (-width * 0.4, 0.0, width * 0.4):
        seat_rails("rear-bench", x_front + 20, hinge_x + 40, rail_y)
    seat_pan("rear-bench", x_front, hinge_x + 40, 0.0, width)
    seat_cushion("rear-bench", x_front, hinge_x, 0.0, width, REAR_HPOINT_Z)
    for label, split_y, split_width in (("rear-bench-major", -width * 0.2 - 8, width * 0.6 - 16), ("rear-bench-minor", width * 0.3 + 8, width * 0.4 - 16)):
        seat_backrest(label, "rear-bench", pivot, rake, split_y, split_width, 450, 38)
    for label, back, restraint_y, restraint_width in (
        ("rear-bench-left", "rear-bench-major", -width * 0.33, width * 0.24),
        ("rear-bench-centre", "rear-bench-major", 0.0, width * 0.17),
        ("rear-bench-right", "rear-bench-minor", width * 0.33, width * 0.24),
    ):
        seat_head_restraint(label, back, pivot, rake, restraint_y, restraint_width, 450, 545)
    armrest = raked_pad((300, width * 0.2, 84), pivot, rake, 250, -width * 0.02, 8)
    armrest.rotate(App.Vector(*backrest_point(pivot, rake, 110, 0, 0.0)), App.Vector(0, 1, 0), -68)
    add_shape("seats", "rear-bench-centre-armrest", "interior", "interior", armrest, dynamic="seat-armrest", fits="rear-bench-major-backrest")


def build_cabin_floor() -> None:
    """The stamped pan the cabin actually stands on, its tunnel, and the footwell toe pan."""
    length = CABIN_FLOOR_REAR_X - CABIN_FLOOR_FRONT_X
    pan = rounded_box((length, CABIN_FLOOR_HALF_WIDTH * 2, CABIN_FLOOR_THICKNESS), ((CABIN_FLOOR_FRONT_X + CABIN_FLOOR_REAR_X) / 2, 0, CABIN_FLOOR_TOP_Z - CABIN_FLOOR_THICKNESS / 2), 90)
    for stud_x, stud_y, stud_z in MOUNT_FASTENERS:
        if abs(stud_z - PACK_LID_TOP_Z) > 0.5:
            continue
        pan = pan.cut(Part.makeCylinder(27, CABIN_FLOOR_THICKNESS + 4, App.Vector(stud_x, stud_y, PACK_LID_TOP_Z - 2)))
    compute_notch = rounded_box((300, 300, 600), (IP_BEAM_X + 42, 0, CABIN_FLOOR_TOP_Z - 280), 40)
    pan = pan.cut(compute_notch)
    for swage_y in (-470, -300, 300, 470):
        pan = pan.cut(rounded_box((length - 260, 58, 9), ((CABIN_FLOOR_FRONT_X + CABIN_FLOOR_REAR_X) / 2, swage_y, CABIN_FLOOR_TOP_Z - 3), 22))
    add_shape("floor-pan", "cabin-floor-panel", "aluminium", "structure", pan.removeSplitter())
    for anchor_x in (-620.0, 300.0):
        record_mount("floor-pan", "pack-lid-top", anchor_x, 0.0)
    tunnel_length = TUNNEL_REAR_X - TUNNEL_FRONT_X
    tunnel = rounded_box((tunnel_length, 210, TUNNEL_TOP_Z - CABIN_FLOOR_TOP_Z), ((TUNNEL_FRONT_X + TUNNEL_REAR_X) / 2, 0, (CABIN_FLOOR_TOP_Z + TUNNEL_TOP_Z) / 2), 40)
    tunnel = tunnel.cut(rounded_box((tunnel_length + 8, 160, TUNNEL_TOP_Z - CABIN_FLOOR_TOP_Z - 20), ((TUNNEL_FRONT_X + TUNNEL_REAR_X) / 2, 0, (CABIN_FLOOR_TOP_Z + TUNNEL_TOP_Z - 20) / 2), 30))
    tunnel = tunnel.cut(Part.makeCylinder(26, 300, App.Vector(90, -150, 720), App.Vector(0, 1, 0)))
    add_shape("floor-pan", "console-tunnel", "aluminium", "structure", tunnel.removeSplitter(), fits="cabin-floor-panel")
    toe_depth = FOOTWELL_FLOOR_TOP_Z - FLOOR_TOP_Z
    toe_pan = rounded_box((FOOTWELL_REAR_X - FOOTWELL_FRONT_X, FOOTWELL_HALF_WIDTH * 2 + 60, toe_depth), ((FOOTWELL_FRONT_X + FOOTWELL_REAR_X) / 2, 0, (FLOOR_TOP_Z + FOOTWELL_FLOOR_TOP_Z) / 2), 90)
    toe_pan = toe_pan.cut(rounded_box((FOOTWELL_REAR_X - FOOTWELL_FRONT_X - 20, FOOTWELL_HALF_WIDTH * 2 + 40, toe_depth - 18), ((FOOTWELL_FRONT_X + FOOTWELL_REAR_X) / 2, 0, (FLOOR_TOP_Z + FOOTWELL_FLOOR_TOP_Z - 18) / 2), 80))
    toe_pan = cut_wheel_clearance(toe_pan.cut(drive_unit_cutter(FRONT_AXLE_X)).cut(motor_envelope(FRONT_AXLE_X, 26)))
    add_shape("floor-pan", "footwell-toe-pan", "aluminium", "structure", toe_pan, fits="stamped-floor-with-wheelhouses")
    riser = rounded_box((22, CABIN_FLOOR_HALF_WIDTH * 2, CABIN_FLOOR_TOP_Z - FOOTWELL_FLOOR_TOP_Z), (CABIN_FLOOR_FRONT_X - 11, 0, (FOOTWELL_FLOOR_TOP_Z + CABIN_FLOOR_TOP_Z) / 2), 8)
    add_shape("floor-pan", "dash-toe-riser", "aluminium", "structure", riser.cut(compute_notch).removeSplitter(), fits="footwell-toe-pan,cabin-floor-panel")


FASCIA_ORIGIN = (-916.0, 966.0)
FASCIA_TILT = -14.0
VENT_STATIONS = (-560.0, -385.0, 385.0, 560.0)


def fascia_point(up: float, out: float) -> tuple[float, float]:
    """A station on the instrument-panel fascia plane: `up` along its face, `out` toward the cabin."""
    tilt = math.radians(FASCIA_TILT)
    return (FASCIA_ORIGIN[0] + out * math.cos(tilt) + up * math.sin(tilt), FASCIA_ORIGIN[1] - out * math.sin(tilt) + up * math.cos(tilt))


def tilted_box(
    size: tuple[float, float, float],
    station: tuple[float, float],
    y: float,
    tilt: float,
    radius: float,
) -> Part.Shape:
    """A rounded box laid on a tilted panel plane."""
    shape = rounded_box(size, (station[0], y, station[1]), radius)
    shape.rotate(App.Vector(station[0], y, station[1]), App.Vector(0, 1, 0), tilt)
    return shape


def build_instrument_panel() -> None:
    """Cross-car beam, raked legs, and an instrument panel with a real fore-aft section."""
    add_shape("cockpit", "instrument-panel-cross-car-beam", "dark_steel", "interior", cylinder_shape(58, (IP_BEAM_X, -640, IP_BEAM_Z), (IP_BEAM_X, 640, IP_BEAM_Z)))
    for side in (-1, 1):
        leg_y = side * 540
        add_rounded("cockpit", "beam-leg-foot", "dark_steel", "interior", (118, 96, 14), (-930, leg_y, CABIN_FLOOR_TOP_Z + 7), 16)
        record_mount("cockpit", "cabin-floor-top", -930.0, leg_y)
        add_link("cockpit", "beam-leg", "dark_steel", "interior", (-930, leg_y, CABIN_FLOOR_TOP_Z + 14), (IP_BEAM_X, leg_y, IP_BEAM_Z - 30), 27, fits="beam-leg-foot,instrument-panel-cross-car-beam")
    plate = rounded_box((320, 460, 26), (IP_BEAM_X, 0, IP_PLATE_BOTTOM_Z + 13), 22)
    for hole_y in (-150, 0, 150):
        plate = plate.cut(rounded_box((150, 78, 40), (IP_BEAM_X, hole_y, IP_PLATE_BOTTOM_Z + 13), 30))
    add_shape("cockpit", "ip-equipment-plate", "dark_steel", "interior", plate.removeSplitter(), fits="instrument-panel-cross-car-beam")
    screen_station = fascia_point(46, 0)
    vent_station = fascia_point(6, 0)
    glovebox_station = fascia_point(-100, 0)
    apertures = [
        tilted_box((90, 490, 240), screen_station, -60, FASCIA_TILT, 20),
        rounded_box((190, 320, 162), (-1055, -350, 1000), 40),
        tilted_box((110, 384, 144), glovebox_station, 420, FASCIA_TILT, 22),
        *[tilted_box((110, 160, 72), vent_station, vent_y, FASCIA_TILT, 18) for vent_y in VENT_STATIONS],
    ]
    topper = rounded_box((360, 1290, 34), (-1050, 0, 1000), 80)
    topper.rotate(App.Vector(-1050, 0, 1000), App.Vector(0, 1, 0), 11)
    for slot_x in (-1170, -1140, -1110):
        slot = rounded_box((16, 720, 60), (slot_x, -110, 1000), 8)
        slot.rotate(App.Vector(-1050, 0, 1000), App.Vector(0, 1, 0), 11)
        topper = topper.cut(slot)
    fascia = tilted_box((30, 1280, 190), FASCIA_ORIGIN, 0, FASCIA_TILT, 14)
    fascia = fascia.cut(Part.makeCylinder(148, 320, App.Vector(-860, -350, 950), App.Vector(0.55, 0, 0.84)))
    closeout = rounded_box((150, 1240, 170), (-880, 0, 891), 40)
    closeout = closeout.cut(rounded_box((190, 320, 130), (-880, -350, 871), 34))
    for aperture in apertures:
        topper = topper.cut(aperture)
        fascia = fascia.cut(aperture)
        closeout = closeout.cut(aperture)
    add_shape("cockpit", "ip-topper-pad", "interior", "interior", topper.removeSplitter(), fits="instrument-panel-cross-car-beam")
    add_shape("cockpit", "ip-fascia", "interior", "interior", fascia.removeSplitter(), fits="instrument-panel-cross-car-beam,ip-topper-pad")
    add_shape("cockpit", "ip-lower-closeout", "interior", "interior", closeout.removeSplitter(), fits="instrument-panel-cross-car-beam,ip-fascia,ip-topper-pad,ip-equipment-plate,beam-leg")
    binnacle = rounded_box((178, 308, 150), (-1055, -350, 1000), 36)
    binnacle = binnacle.cut(rounded_box((150, 260, 124), (-1045, -350, 994), 28))
    add_shape("cockpit", "driver-binnacle", "interior", "interior", binnacle.removeSplitter(), fits="ip-topper-pad,instrument-panel-cross-car-beam")
    glovebox = tilted_box((24, 360, 120), glovebox_station, 420, FASCIA_TILT, 12)
    glovebox = glovebox.cut(tilted_box((14, 170, 26), fascia_point(-74, 8), 420, FASCIA_TILT, 6))
    add_shape("cockpit", "glovebox-door", "interior", "interior", glovebox.removeSplitter(), dynamic="glovebox", fits="ip-fascia,ip-lower-closeout")
    add_shape("cockpit", "centre-display", "glass", "interior", tilted_box((22, 480, 230), fascia_point(46, 26), -60, FASCIA_TILT, 10), fits="ip-fascia")
    for vent_y in VENT_STATIONS:
        bezel = tilted_box((44, 150, 62), vent_station, vent_y, FASCIA_TILT, 18)
        bezel = bezel.cut(tilted_box((60, 124, 40), vent_station, vent_y, FASCIA_TILT, 12))
        add_shape("cockpit", "air-vent-bezel", "dark_steel", "interior", bezel.removeSplitter(), fits="ip-fascia")
        for vane_up in (-14.0, 0.0, 14.0):
            vane = tilted_box((30, 120, 4), fascia_point(6 + vane_up, 0), vent_y, FASCIA_TILT, 2)
            add_shape("cockpit", "air-vent-vane", "dark_steel", "interior", vane, dynamic="air-vent", fits="air-vent-bezel")


def build_console_and_pedals() -> None:
    """Console seated on the floor tunnel, and the pedal box standing on the toe pan."""
    console = rounded_box((1080, 235, 1002 - TUNNEL_TOP_Z), (-180, 0, (TUNNEL_TOP_Z + 1002) / 2), 60)
    console = console.cut(rounded_box((360, 150, 90), (-430, 0, 985), 40))
    for cup_x in (-70, 60):
        console = console.cut(Part.makeCylinder(52, 90, App.Vector(cup_x, 0, 950)))
    console = console.cut(rounded_box((190, 190, 120), (240, 0, 990), 34))
    add_shape("cockpit", "centre-console", "interior", "interior", console.removeSplitter())
    for foot_x in (-620.0, 300.0):
        record_mount("cockpit", "console-tunnel-top", foot_x, 0.0)
    add_rounded("cockpit", "console-armrest", "interior", "interior", (330, 215, 44), (240, 0, 1024), 40, dynamic="console-lid", fits="centre-console")
    add_rounded("cockpit", "console-switch-panel", "dark_steel", "interior", (210, 128, 12), (-330, 0, 992), 18, fits="centre-console")
    for shifter_side in (-1, 1):
        add_shape("cockpit", "console-flank-trim", "dark_steel", "interior", rounded_box((980, 14, 96), (-180, shifter_side * 121, 900), 30), fits="centre-console")
    pedal_box = rounded_box((48, 260, 18), (-1096, -335, FOOTWELL_FLOOR_TOP_Z + 9), 18)
    pedal_box = pedal_box.fuse(rounded_box((30, 240, 230), (-1090, -335, FOOTWELL_FLOOR_TOP_Z + 133), 12))
    add_shape("cockpit", "pedal-box", "dark_steel", "interior", pedal_box.removeSplitter())
    record_mount("cockpit", "footwell-floor-top", -1096.0, -335.0)
    for pedal_y, pedal_role in ((-370.0, "brake-pedal"), (-280.0, "accelerator-pedal")):
        add_shape("cockpit", f"{pedal_role}-arm", "steel", "interior", cylinder_shape(10, (-1085, pedal_y, 614), (-1122, pedal_y, 528)), dynamic=pedal_role, fits="pedal-box")
        pad = rounded_box((18, 46, 96), (-1130, pedal_y, 496), 8)
        pad.rotate(App.Vector(-1130, pedal_y, 496), App.Vector(0, 1, 0), -12)
        add_shape("cockpit", f"{pedal_role}-pad", "rubber", "interior", pad, dynamic=pedal_role, fits=f"{pedal_role}-arm")


def build_parcel_shelf() -> None:
    """Load-cover shelf behind the bench, carried on two brackets off the floor pan."""
    shelf = rounded_box((340, 1240, 18), (1300, 0, 1152), 150)
    for grille_y in (-300, 0, 300):
        shelf = shelf.cut(rounded_box((130, 130, 30), (1300, grille_y, 1152), 40))
    add_shape("cockpit", "parcel-shelf", "interior", "interior", shelf.removeSplitter(), fits="parcel-shelf-bracket")
    for bracket_y in (-610.0, 610.0):
        bracket = rounded_box((110, 80, 18), (1015, bracket_y, FLOOR_TOP_Z + 9), 22)
        bracket = bracket.fuse(rounded_box((54, 46, 784), (1020, bracket_y, FLOOR_TOP_Z + 410), 16))
        bracket = bracket.fuse(rounded_box((310, 46, 26), (1175, bracket_y, 1132), 12))
        add_shape("cockpit", "parcel-shelf-bracket", "dark_steel", "interior", bracket.removeSplitter())
        record_mount("cockpit", "floor-pan-top", 1015.0, bracket_y)


def build_cockpit() -> None:
    build_instrument_panel()
    build_console_and_pedals()
    build_parcel_shelf()


def build_interior() -> None:
    build_front_seat("front-left", FRONT_HINGE_X, -390, 430)
    build_front_seat("front-right", FRONT_HINGE_X, 390, 430)
    build_rear_bench(REAR_HINGE_X, 1130)
    build_cockpit()


# Cell robot: base plate exactly on the tire-contact plane, standing 1.78 m off the
# sill so its 2150 mm reach envelope genuinely covers the parts it places.
ROBOT_BASE = (1150.0, -2600.0)
ROBOT_REACH = 2150.0
ROBOT_JOINTS = {
    "base": (ROBOT_BASE[0], ROBOT_BASE[1], CONTACT_PLANE_Z),
    "shoulder": (ROBOT_BASE[0], ROBOT_BASE[1], CONTACT_PLANE_Z + 560.0),
    "elbow": (1130.0, -2260.0, CONTACT_PLANE_Z + 1400.0),
    "wrist": (1180.0, -1500.0, CONTACT_PLANE_Z + 1230.0),
    "tool": (1200.0, -1050.0, CONTACT_PLANE_Z + 1080.0),
}


def build_robot() -> None:
    base_x, base_y = ROBOT_BASE
    add_rounded("assembly-robot", "floor-plinth", "dark_steel", "robot", (820, 820, 36), (base_x, base_y, CONTACT_PLANE_Z + 18), 44)
    record_mount("assembly-robot", "plant-floor", base_x, base_y)
    for anchor_x in (base_x - 330, base_x + 330):
        for anchor_y in (base_y - 330, base_y + 330):
            add_shape("assembly-robot", "floor-anchor-bolt", "steel", "robot", Part.makeCylinder(24, 60, App.Vector(anchor_x, anchor_y, CONTACT_PLANE_Z)), fits="floor-plinth")
    add_shape("assembly-robot", "base", "robot_joint", "robot", Part.makeCylinder(340, 240, App.Vector(base_x, base_y, CONTACT_PLANE_Z + 36)), fits="floor-plinth")
    add_shape("assembly-robot", "waist-joint", "robot", "robot", Part.makeCylinder(215, 290, App.Vector(base_x, base_y, CONTACT_PLANE_Z + 276)), fits="base")
    shoulder = ROBOT_JOINTS["shoulder"]
    elbow = ROBOT_JOINTS["elbow"]
    wrist = ROBOT_JOINTS["wrist"]
    add_shape("assembly-robot", "shoulder-joint", "robot_joint", "robot", Part.makeSphere(200, vector(shoulder)), "robot-joint")
    add_link("assembly-robot", "upper-arm", "robot", "robot", shoulder, elbow, 130, dynamic="robot-link")
    add_shape("assembly-robot", "elbow-joint", "robot_joint", "robot", Part.makeSphere(160, vector(elbow)), "robot-joint")
    add_link("assembly-robot", "forearm", "robot", "robot", elbow, wrist, 105, dynamic="robot-link")
    add_shape("assembly-robot", "wrist-joint", "robot_joint", "robot", Part.makeSphere(112, vector(wrist)), "robot-joint")
    add_link("assembly-robot", "end-effector", "dark_steel", "robot", wrist, ROBOT_JOINTS["tool"], 58, dynamic="robot-tool")


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_materials(path: Path) -> None:
    with path.open("w", encoding="utf-8") as stream:
        for name, color in COLORS.items():
            stream.write(f"newmtl {name}\n")
            stream.write(f"Kd {color[0]:.6f} {color[1]:.6f} {color[2]:.6f}\n")
            stream.write("Ks 0.350000 0.350000 0.350000\nNs 180.000000\nillum 2\n\n")


def write_obj(path: Path, linear_deflection_mm: float, angular_deflection_rad: float) -> int:
    material_path = path.with_suffix(".mtl")
    write_materials(material_path)
    vertex_offset = 1
    triangle_count = 0
    with path.open("w", encoding="utf-8") as stream:
        stream.write(f"mtllib {material_path.name}\n")
        for feature in FEATURES:
            refinement = TESSELLATION_REFINEMENT.get(feature.EntityId, 1.0)
            mesh = MeshPart.meshFromShape(
                Shape=feature.Shape,
                LinearDeflection=linear_deflection_mm * refinement,
                AngularDeflection=angular_deflection_rad * refinement,
                Relative=False,
            )
            points, facets = mesh.Topology
            if not points or not facets:
                continue
            stream.write(f"o {feature.Label}\ng {feature.Label}\nusemtl {feature.MaterialClass}\n")
            for point in points:
                stream.write(f"v {point.x:.6f} {point.y:.6f} {point.z:.6f}\n")
            for facet in facets:
                stream.write("f " + " ".join(str(vertex_offset + index) for index in facet) + "\n")
            vertex_offset += len(points)
            triangle_count += len(facets)
    return triangle_count


def generate_lods() -> list[dict[str, object]]:
    lods = []
    for lod_id, linear_deflection_mm, angular_deflection_rad in LOD_SPECS:
        obj_path = CAD_ROOT / f"circuitframe-mechanical-{lod_id}.obj"
        glb_path = WEB_ROOT / f"circuitframe-mechanical-{lod_id}.glb"
        triangles = write_obj(obj_path, linear_deflection_mm, angular_deflection_rad)
        subprocess.run(["assimp", "export", os.fspath(obj_path), os.fspath(glb_path), "-f", "glb2"], check=True)
        obj_path.unlink()
        obj_path.with_suffix(".mtl").unlink()
        lods.append({
            "id": lod_id,
            "path": f"/assets/mechanical/{glb_path.name}",
            "bytes": glb_path.stat().st_size,
            "sha256": sha256(glb_path),
            "triangles": triangles,
            "linear_deflection_mm": linear_deflection_mm,
            "angular_deflection_rad": angular_deflection_rad,
        })
    return lods


def cabin_roof_z(contract_x: float, half_span: float) -> float:
    """Highest contract z at which the body still spans `half_span` either side, metres."""
    height = BODY_Z_MAX
    while height > 0.0 and body_half_width(contract_x, height) < half_span:
        height -= 0.005
    return height


def validate_seat_package() -> dict[str, object]:
    """Every seating position sits in a declared occupant volume with its head in free air."""
    failures = []
    margins = []
    for seat in SEAT_OCCUPANTS:
        hip = seat["h_point_mm"]
        if not any(
            x_min <= hip[0] <= x_max and y_min <= hip[1] <= y_max and z_min <= hip[2] <= z_max
            for x_min, x_max, y_min, y_max, z_min, z_max in OCCUPANT_VOLUMES
        ):
            failures.append(f"{seat['position']} H-point at {tuple(hip)} lies outside every declared occupant volume.")
        crown = contract_point(tuple(seat["head_restraint_crown_mm"]))
        headroom = cabin_roof_z(crown[0], seat["half_span_m"]) - HEADLINER_DROP - crown[2]
        margins.append({"position": seat["position"], "headliner_gap_mm": round(headroom * 1000, 1)})
        if headroom < HEAD_CLEARANCE:
            failures.append(f"{seat['position']} head restraint crown leaves only {headroom * 1000:.0f} mm under the headliner.")
        box = Part.makeSphere(105, vector(tuple(seat["head_centre_mm"])))
        for feature in FEATURES:
            if not boxes_overlap(feature.Shape.BoundBox, box.BoundBox):
                continue
            common = feature.Shape.common(box)
            if not common.isNull() and common.Volume > 20.0:
                failures.append(f"{feature.Label} intrudes {common.Volume / 1000.0:.1f} cm^3 into the {seat['position']} head volume.")
    report_failures("seat package", failures)
    return {
        "seating_positions": len(SEAT_OCCUPANTS),
        "headliner_drop_mm": HEADLINER_DROP * 1000,
        "required_head_clearance_mm": HEAD_CLEARANCE * 1000,
        "measured": margins,
        "occupants": SEAT_OCCUPANTS,
    }


def build_assembly() -> None:
    build_chassis()
    build_battery()
    build_hv_junction()
    build_motor("front-motor", FRONT_AXLE_X)
    build_motor("rear-motor", REAR_AXLE_X)
    for axle_x, axle_name in ((FRONT_AXLE_X, "front"), (REAR_AXLE_X, "rear")):
        for side, side_name in ((-1, "left"), (1, "right")):
            corner = f"{axle_name}-{side_name}"
            build_wheel(axle_x, side, corner)
            build_suspension(axle_x, side, corner)
    build_steering()
    build_interior()
    build_auxiliaries()
    build_circuitframe_conductors()
    build_cabin_floor()
    build_robot()
    DOC.recompute()


def main() -> None:
    CAD_ROOT.mkdir(parents=True, exist_ok=True)
    WEB_ROOT.mkdir(parents=True, exist_ok=True)
    build_assembly()
    print(f"features={len(FEATURES)} rounded-box-features={len(ROUNDED_BOX_FEATURES)} ({len(ROUNDED_BOX_FEATURES) / len(FEATURES):.1%}) systems={dict(sorted(SYSTEM_COUNTS.items()))}", flush=True)
    validate_system_wheel_clearance()
    containment = validate_body_envelope()
    interference = validate_part_interference()
    support = validate_support()
    occupants = validate_seat_package()
    if VALIDATE_ONLY:
        print("CIRCUITFRAME_VALIDATE_ONLY=1: skipping STEP, FCStd and GLB export.")
        return
    DOC.saveAs(os.fspath(FCSTD_PATH))
    Import.export(FEATURES, os.fspath(STEP_PATH))
    shutil.copy2(STEP_PATH, PUBLIC_STEP_PATH)
    shutil.copy2(FCSTD_PATH, PUBLIC_FCSTD_PATH)
    LEGACY_GLB_PATH.unlink(missing_ok=True)
    for backup_path in CAD_ROOT.glob("*.FCBak"):
        backup_path.unlink()
    lods = generate_lods()
    manifest = {
        "schema": "sema.circuitframe-mechanical-assembly/v2",
        "authority": "FreeCAD/OCCT parametric engineering reconstruction from declared dimensional assumptions; not OEM manufacturing CAD",
        "generator": {
            "tool": "FreeCAD",
            "version": ".".join(str(value) for value in App.Version()[:3]),
            "kernel": "Open CASCADE B-Rep",
            "exchange": "OCCT STEP master plus FreeCAD tessellation converted from OBJ to glTF 2.0 with Assimp",
            "runtime_dependency": False,
        },
        "units": {"authoring": "mm", "viewer": "m"},
        "coordinate_system": "+X forward-to-rear vehicle longitudinal, +Y vehicle right, +Z up",
        "frames": {
            "authoring_mm": "nose at -x, +y vehicle right, +z up",
            "contract_m": "nose at +x, +y vehicle left, +z up, origin on the ground plane at mid-wheelbase",
            "authoring_to_contract": {
                "x": f"-(x - {MID_WHEELBASE_X}) / 1000",
                "y": "-y / 1000",
                "z": f"(z - {CONTACT_PLANE_Z}) / 1000",
            },
            "wheelbase_mm": WHEELBASE,
            "tire_contact_plane_mm": CONTACT_PLANE_Z,
        },
        "features": len(FEATURES),
        "rounded_box_features": len(ROUNDED_BOX_FEATURES),
        "systems": dict(sorted(SYSTEM_COUNTS.items())),
        "kinematics": {
            "assembly_robot": {
                **{name: [round(value, 2) for value in point] for name, point in ROBOT_JOINTS.items()},
                "axes": {"shoulder": [0, 1, 0], "elbow": [0, 1, 0], "wrist": [0, 0, 1]},
                "reach_radius_mm": ROBOT_REACH,
                "stand_off_from_sill_mm": round(abs(ROBOT_BASE[1]) - 820.0, 1),
                "units": "authoring millimetres, absolute in the GLB frame; base plate sits on the tire-contact plane",
            },
        },
        "validation": {"body_envelope": containment, "interference": interference, "support": support, "seat_package": occupants},
        "artifacts": {
            "step": {"path": f"/assets/mechanical/{PUBLIC_STEP_PATH.name}", "bytes": PUBLIC_STEP_PATH.stat().st_size, "sha256": sha256(PUBLIC_STEP_PATH)},
            "freecad": {"path": f"/assets/mechanical/{PUBLIC_FCSTD_PATH.name}", "bytes": PUBLIC_FCSTD_PATH.stat().st_size, "sha256": sha256(PUBLIC_FCSTD_PATH)},
            "lods": lods,
        },
        "dynamic_roles": ["wheel", "motor-rotor", "driveshaft", "gear", "stator-coil", "robot-joint", "robot-link", "robot-tool", "seat-slide", "seat-recline", "seat-armrest", "console-lid", "glovebox", "air-vent", "brake-pedal", "accelerator-pedal"],
        "routes": ROUTE_CONTRACTS,
        "nodes": [
            {
                "name": feature.Label,
                "entity_id": feature.EntityId,
                "system": feature.System,
                "material": feature.MaterialClass,
                "dynamic_role": feature.DynamicRole,
                "fits_into": feature.FitsInto,
            }
            for feature in FEATURES
        ],
        "limitations": [
            "Dimensions are engineering assumptions aligned to the attributed exterior envelope, not revision-certified OEM dimensions.",
            "Geometry supports system architecture, visualization, kinematics, and export demonstrations; it is not production, homologation, crash, fatigue, thermal, NVH, or tooling authority.",
        ],
    }
    MANIFEST_PATH.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({key: manifest[key] for key in ("features", "systems", "validation")}, indent=2))
    print(json.dumps(manifest["artifacts"]["lods"], indent=2))


if __name__ == "__main__":
    main()
