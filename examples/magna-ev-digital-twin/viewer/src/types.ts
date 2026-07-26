import type { PcbBoard } from "./components/PcbBoardView";

export type ViewMode = "Form" | "Structure" | "Circuit" | "Motion" | "Flow" | "Build" | "Sema" | "Evidence";

/**
 * `Flow` is the internal identifier; the mode presents as the wind tunnel everywhere a human reads it.
 * One map keeps the rail, the stage caption and the inspector from drifting apart.
 */
export const MODE_LABELS: Record<ViewMode, string> = {
  Form: "Form",
  Structure: "Structure",
  Circuit: "Circuit",
  Motion: "Motion",
  Flow: "Wind tunnel",
  Build: "Build",
  Sema: "Sema",
  Evidence: "Evidence",
};

export interface VehicleState {
  time_s: number;
  distance_m: number;
  speed_mps: number;
  lateral_speed_mps: number;
  acceleration_mps2: number;
  lateral_acceleration_mps2: number;
  yaw_rate_rps: number;
  yaw_angle_rad: number;
  steering_angle_rad: number;
  battery_soc: number;
  battery_temp_c: number;
  motor_temp_c: number;
  inverter_temp_c: number;
  tire_temp_c: number;
  /** Front and rear brake-disc temperatures, degrees Celsius. Absent on runtimes older than the
   *  derived-hardware model, so every reader must tolerate `undefined`. */
  front_disc_temp_c?: number;
  rear_disc_temp_c?: number;
  coolant_temp_c: number;
  cabin_temp_c: number;
  /** Eight-node coolant network temperatures, degrees Celsius, in the backend's declared node order. */
  thermal_temps_c: number[];
  motor_rpm: number;
  model_id: string;
}

export interface PartDefinition {
  id: string;
  name: string;
  group: string;
  count: number;
  material: string;
  mass_kg: number;
  fidelity: string;
  opaque: boolean;
  evidence_ids: string[];
}

export interface NetDefinition {
  id: string;
  name: string;
  domain: string;
  source_part_id: string;
  target_part_ids: string[];
  nominal_voltage_v: number;
  maximum_current_a: number;
  route: string;
  fidelity: string;
  evidence_ids: string[];
}

export interface OperationDefinition {
  id: string;
  name: string;
  station: string;
  resource: string;
  consumed_part_ids: string[];
  created_features: string[];
  automation: string;
  cycle_time_s: number;
  evidence_ids: string[];
}

export interface ValidationCaseDefinition {
  id: string;
  name: string;
  domain: string;
  authority: string;
  method: string;
  status: "executable_reduced" | "planned_external" | "reference_only" | "blocked_missing_evidence";
  fidelity: string;
  evidence_ids: string[];
}

/** Where an equation body runs: inside every 20 Hz step, once at startup, or only when asked. */
export type EquationPhase = "per_step" | "sampled" | "on_demand";

export interface EquationDefinition {
  id: string;
  source: string;
  expression: string;
  unit: string;
  owner: string;
  /** Owning subsystem: dynamics, aero panel solve, thermal network, board analysis, assembly. */
  group: string;
  phase: EquationPhase;
}

export interface AdaptationSummary {
  active_model_id: string;
  candidate_model_id: string;
  selected_model_id: string;
  lifecycle: string;
  regime: string;
  mode: string;
  validation_status: string;
  detector_score: number;
  training_error: number;
  validation_error: number;
  invariant_violations: number;
  dwell_steps: number;
  hysteresis_margin: number;
  activated: boolean;
  reason: string;
  evidence_ids: string[];
}

export type RegimeStatus = "unknown" | "stable" | "suspected" | "shifted";

/**
 * The residual detector behind the adaptive lifecycle; `status.detector`. It scores every step's
 * surrogate-versus-solved drag residual against a declared baseline and trips once the score has
 * stayed over `threshold` for `required_consecutive` steps.
 */
export interface ResidualDetectorState {
  score: number;
  threshold: number;
  status: RegimeStatus;
  consecutive_high: number;
  required_consecutive: number;
  window_size: number;
  min_samples: number;
  baseline_mean: number;
  baseline_scale: number;
}

/** Bounded ring of residual and detector score. Served whole on `status`, one sample per step. */
export interface ResidualHistory {
  capacity: number;
  count: number;
  last_sequence: number;
  /** Sequence the candidate was activated at; 0 while the active model has never been replaced. */
  activated_at_sequence: number;
  threshold: number;
  residual: number[];
  score: number[];
}

/** The newest ring entry, carried on every step response so the client appends instead of refetching. */
export interface ResidualSample {
  sequence: number;
  residual: number;
  score: number;
  threshold: number;
  status: RegimeStatus;
  consecutive_high: number;
  samples_seen: number;
  activated_at_sequence: number;
}

/**
 * The bounded scripted wind-yaw demonstration. Arming it makes the backend drive `wind_mps` and
 * `wind_yaw_deg` for `total_steps` ordinary steps; the detector, gate and activation that follow
 * are the live lifecycle, not a replay. `status.sweep` declares the whole envelope up front.
 */
export interface RegimeSweep {
  kind: string;
  active: boolean;
  step_index: number;
  total_steps: number;
  remaining_steps: number;
  ramp_steps: number;
  /** The apparent-wind sideslip the demonstration holds, degrees; the ramp climbs to this. */
  target_sideslip_deg: number;
  min_wind_mps: number;
  max_wind_mps: number;
  /** The candidate's declared validity region; outside it the gate refuses to activate. */
  envelope_max_speed_mps: number;
  envelope_max_sideslip_deg: number;
  drives: string[];
  commanded_wind_mps: number;
  commanded_yaw_deg: number;
  restarted_from_calm: boolean;
}

/** The lean progress block on each step response; the declared envelope stays on `status`. */
export interface SweepProgress {
  active: boolean;
  step_index: number;
  remaining_steps: number;
  commanded_wind_mps: number;
  commanded_yaw_deg: number;
}

export interface RegimeSweepState {
  schema: string;
  sweep: RegimeSweep;
  detector: ResidualDetectorState;
  residual_history: ResidualHistory;
  adaptation: AdaptationSummary;
  model_id: string;
}

export interface ProgressItem {
  id: string;
  label: string;
  percent: number;
  state: string;
}

export interface CompletenessReport {
  profile: string;
  declared_parts: number;
  declared_instances: number;
  declared_nets: number;
  declared_operations: number;
  unterminated_required_ports: number;
  required_port_inventory_complete: boolean;
  unknown_operations: number;
  major_assembly_complete: boolean;
  production_complete: boolean;
  exclusions: string[];
}

export interface SourceRecord {
  id: string;
  authority: "customer_oem" | "licensed_benchmark" | "open_research" | "engineered_assumption" | "unqualified_fixture";
  provider: string;
  vehicle_model: string;
  source_revision: string;
  artifact_kind: string;
  rights_scope: string;
  digest: string;
  fidelity: string;
  render_allowed: boolean;
  simulation_allowed: boolean;
  export_allowed: boolean;
}

export interface SourceBinding {
  entity_id: string;
  source_record_id: string;
  source_entity_id: string;
  fidelity: string;
}

export interface SourceGate {
  status: "blocked" | "partial" | "qualified";
  presentation_qualified: boolean;
  physical_completeness: boolean;
  reason: string;
  current_asset_role: string;
  accepted_source_records: number;
  assumption_records: number;
  reference_only_records: number;
  bound_fixture_groups: number;
  bound_reconstruction_groups: number;
  planned_configurations: ["conventional", "circuitframe"];
  shared_reference_identity_required: boolean;
  exterior_asset_manifest: string;
  source_mesh_sha256: string;
  exterior_lods: Array<{ id: string; path: string; sha256: string }>;
  mechanical_asset_manifest: string;
  mechanical_authority: string;
  mechanical_features: number;
  mechanical_lods: Array<{ id: string; path: string; sha256: string }>;
  attribution: string;
  branding_review_status: string;
}


export interface VehicleManifest {
  schema: string;
  identity: { id: string; revision: number; name: string; category: string; seats: number; fidelity: string };
  parts: PartDefinition[];
  nets: NetDefinition[];
  operations: OperationDefinition[];
  validation_cases: ValidationCaseDefinition[];
  evidence: Array<{ id: string; kind: string; source: string; summary: string; fidelity: string; accepted: boolean }>;
  sources: SourceRecord[];
  source_bindings: SourceBinding[];
  source_gate: SourceGate;
  completeness: CompletenessReport;
}

/**
 * `sema.circuitframe-pcb/v1`. The board shape itself is owned by `PcbBoardView`; this is only the
 * envelope the endpoint wraps it in.
 */
export interface PcbExport {
  schema: string;
  standard: string;
  conductor_model: string;
  provenance: string;
  units: string;
  boards: PcbBoard[];
  equations: Array<{ id: string; expression: string; unit: string; source: string }>;
  totals: PcbTotals;
  summary: PcbTotals;
}

export interface PcbTotals {
  board_count: number;
  component_count: number;
  pin_count: number;
  net_count: number;
  trace_count: number;
  via_count: number;
  copper_loss_w: number;
  peak_conductor_drop_mv: number;
  violations: number;
}

/** Aggregate mass and inertia derived from the declared part placements; `status.mass_properties`. */
export interface MassPropertiesSummary {
  total_mass_kg: number;
  front_mass_fraction: number;
  cg_height_m: number;
  cg_to_front_axle_m: number;
  cg_to_rear_axle_m: number;
  wheelbase_m: number;
  /** Read from the declared suspension hardpoints, not the mass budget. Sets the lateral transfer. */
  track_m: number;
  yaw_inertia_kg_m2: number;
  source: string;
}

/** One reduced-order aerodynamic model in the surrogate lifecycle. */
export interface SurrogateModel {
  id: string;
  /** Widest yaw the model was fitted over, degrees. Beyond this it extrapolates. */
  fit_max_yaw_deg: number;
  fit_nodes: number;
  fit_rms_cd: number;
}

/** Training against held-out validation error: the evidence behind a model switch. */
export interface SurrogateHoldout {
  active_training_error: number;
  active_validation_error: number;
  candidate_training_error: number;
  candidate_validation_error: number;
  invariant_violations: number;
}

export interface SurrogateLifecycle {
  active: SurrogateModel;
  candidate: SurrogateModel;
  holdout: SurrogateHoldout;
}

/** One conductor variant of a vehicle net; `status.vehicle_nets[].variants[key]`. */
export interface VehicleNetVariant {
  conductor: string;
  section_mm2: number;
  length_m: number;
  mass_kg: number;
  resistance_mohm: number;
  drop_v: number;
  loss_w: number;
  connectors: number;
  splices: number;
  route: string;
}

/** `status.vehicle_nets[]`: the solved conductor comparison behind the net graph. */
export interface VehicleNetRecord {
  id: string;
  name: string;
  domain: string;
  voltage_v: number;
  current_a: number;
  source_part_id: string;
  target_part_ids: string[];
  variants: Record<string, VehicleNetVariant>;
  delta: { mass_kg: number; connectors: number; drop_v: number; length_m: number };
}

/** One traction machine and the inverter that feeds it; `status.hardware.front_motor`. */
export interface MotorLimitsExport {
  part_id: string;
  inverter_part_id: string;
  effective_peak_current_a: number;
  /** Which declared component set the peak current: `motor-winding` or `inverter-rating`. */
  current_limited_by: string;
  peak_torque_nm: number;
  continuous_torque_nm: number;
  base_speed_rpm: number;
  max_speed_rpm: number;
  constant_power_ratio: number;
  corner_power_kw: number;
  power_factor: number;
  inverter_apparent_power_kva: number;
  inverter_peak_power_kw: number;
  inverter_loss_kw: number;
  dc_link_peak_current_a: number;
  airgap_shear_stress_kpa: number;
}

/** Both corner modules of one axle; `status.hardware.front_brake`. */
export interface BrakeAxleLimitsExport {
  part_id: string;
  axle: string;
  effective_radius_m: number;
  piston_area_m2: number;
  clamp_force_n: number;
  corner_torque_nm: number;
  axle_force_n: number;
  disc_mass_kg: number;
  disc_thermal_capacity_j_k: number;
}

/** One declared scalar with the part it belongs to and its `solved | correlated | assumed` tag. */
export interface HardwareParameter {
  id: string;
  part_id: string;
  label: string;
  value: number;
  unit: string;
  source: string;
  note: string;
}

/**
 * One declared part checked against the specification that claims to describe it. The backend
 * refuses to build a context when any row fails, so a rendered `passed: false` means the payload
 * is older than the check.
 */
export interface HardwareReconciliation {
  part_id: string;
  resolved: boolean;
  declared_count: number;
  expected_count: number;
  declared_mass_kg: number;
  derived_mass_kg: number;
  mass_error_fraction: number;
  tolerance_fraction: number;
  derivation: string;
  passed: boolean;
}

/** `status.hardware`: what the declared components can do, and how that was arrived at. */
export interface HardwareExport {
  schema: string;
  authority: string;
  method: string;
  front_motor: MotorLimitsExport;
  rear_motor: MotorLimitsExport;
  front_brake: BrakeAxleLimitsExport;
  rear_brake: BrakeAxleLimitsExport;
  tire: {
    part_id: string;
    size: string;
    unloaded_radius_m: number;
    rolling_radius_m: number;
    rated_load_n: number;
    friction_reference_load_n: number;
    peak_friction: number;
    slide_friction: number;
    load_sensitivity: number;
    cornering_stiffness_per_n: number;
    rolling_coefficient: number;
    rolling_speed_coefficient: number;
  };
  pack: {
    part_id: string;
    cell_count: number;
    series_count: number;
    parallel_count: number;
    energy_kwh: number;
    nominal_voltage_v: number;
    resistance_ohm: number;
    charge_power_kw: number;
    discharge_power_kw: number;
    mass_kg: number;
  };
  driveline: {
    part_id: string;
    final_drive_ratio: number;
    gearbox_efficiency: number;
    motor_efficiency: number;
    inverter_efficiency: number;
    top_speed_mps: number;
  };
  limits: {
    max_motor_torque_nm: number;
    max_drive_power_kw: number;
    max_brake_force_n: number;
    max_regenerative_force_n: number;
    max_regenerative_power_kw: number;
    regenerative_front_share: number;
    max_line_pressure_pa: number;
    pad_friction: number;
    fade_onset_temp_c: number;
    fade_rate_per_k: number;
    fade_floor_fraction: number;
  };
  /** One sentence per chain naming the declared parts a drive, brake or energy number came from. */
  chain: Record<string, string>;
  parameters: HardwareParameter[];
  reconciliation: HardwareReconciliation[];
  scientific_validated: boolean;
}

/**
 * One axle's longitudinal state; `frame.front_axle`. Both the brake and the drive side name the
 * constraint that bound them, which is what makes the mass dependence of a stop visible: at
 * `tyre-grip` the deceleration barely moves with mass, at `brake-torque` it falls with it.
 */
export interface AxleLongitudinal {
  axle: string;
  normal_force_n: number;
  friction_coefficient: number;
  tire_limit_n: number;
  brake_capability_n: number;
  brake_force_n: number;
  /** `tyre-grip`, `brake-torque` or `released`. */
  brake_constraint: string;
  motor_force_n: number;
  power_force_n: number;
  drive_force_n: number;
  /** `motor-torque`, `inverter-power`, `motor-power`, `tyre-grip` or `coasting`. */
  drive_constraint: string;
  cornering_stiffness_n_rad: number;
  disc_temp_c: number;
  fade_fraction: number;
}

export interface LiveStatus {
  schema: string;
  backend: string;
  configuration_id: string;
  configuration_variant: "conventional" | "circuitframe";
  configuration_revision: number;
  generation: number;
  sequence: number;
  state_version: number;
  update_hz: number;
  state: VehicleState;
  frame: DynamicsFrame | null;
  model_id: string;
  adaptation: AdaptationSummary;
  detector: ResidualDetectorState;
  residual_history: ResidualHistory;
  sweep: RegimeSweep;
  equations: EquationDefinition[];
  vehicle: VehicleManifest;
  vehicle_nets: VehicleNetRecord[];
  mass_properties: MassPropertiesSummary;
  /** Derived component limits, their declared parameters and the part reconciliation behind them.
   *  Absent on runtimes older than `hardware.sema`; every reader must tolerate `undefined`. */
  hardware?: HardwareExport;
  surrogates: SurrogateLifecycle;
  panel: { id: string; width_mm: number; revision: number; fidelity: string };
  assembly_step: number;
  progress: ProgressItem[];
  capabilities: Record<string, boolean>;
  fidelity: Record<string, string>;
  /** Optional: the live runtime does not publish a source excerpt, only the offline bundle does. */
  source_excerpt?: string[];
  scientific_validated: boolean;
  production_complete: boolean;
  major_assembly_complete: boolean;
}

/**
 * Aerodynamic loads at one operating point. The step frame reports two of these side by side:
 * `solved` from the panel system and `surrogate` from the active reduced-order model.
 */
export interface AeroLoads {
  air_speed_mps: number;
  dynamic_pressure_pa: number;
  sideslip_rad: number;
  cd: number;
  cl: number;
  cy: number;
  cmz: number;
  drag_n: number;
  lift_n: number;
  side_n: number;
  front_lift_n: number;
  rear_lift_n: number;
  yaw_moment_nm: number;
}

/** One wheel station read out of the declared double-wishbone joint set; `frame.suspension.*`. */
export interface CornerSuspension {
  vertical_load_n: number;
  /** Signed wheel rise, metres. Positive is jounce, bounded by the declared stops. */
  wheel_travel_m: number;
  camber_deg: number;
  toe_deg: number;
  damper_length_m: number;
  spring_force_n: number;
  travel_utilisation: number;
}

/**
 * The four wheel stations, each solved at its own vertical load. Lateral load transfer moves normal
 * force onto the outside pair, so travel, camber and toe differ per side through a corner; with no
 * lateral force the two sides are identical.
 */
export interface SuspensionCorners {
  front_left: CornerSuspension;
  front_right: CornerSuspension;
  rear_left: CornerSuspension;
  rear_right: CornerSuspension;
}

export interface DynamicsFrame {
  state: VehicleState;
  controls: DriveControls;
  sequence: number;
  model_cd: number;
  reference_cd: number;
  apparent_air_speed_mps: number;
  sideslip_rad: number;
  dynamic_pressure_pa: number;
  solved: AeroLoads;
  surrogate: AeroLoads;
  cd_pressure: number;
  cd_base: number;
  cd_friction: number;
  cd_wheels: number;
  drag_force_n: number;
  lift_force_n: number;
  side_force_n: number;
  aero_yaw_moment_nm: number;
  separation_x_m: number;
  cp_min: number;
  cp_max: number;
  base_pressure_coefficient: number;
  wake_width_m: number;
  rolling_force_n: number;
  brake_force_n: number;
  regenerative_force_n: number;
  drive_force_n: number;
  wheel_torque_nm: number;
  tire_slip_ratio: number;
  front_axle_normal_force_n: number;
  rear_axle_normal_force_n: number;
  tire_utilization_fraction: number;
  /** Per-axle longitudinal state naming which declared component set each force. Absent on frames
   *  produced before the derived-hardware model landed. */
  front_axle?: AxleLongitudinal;
  rear_axle?: AxleLongitudinal;
  /** The single headline limit on the vehicle right now: `motor-torque`, `inverter-power`,
   *  `motor-power`, `tyre-grip`, `brake-torque`, `released` or `coasting`. */
  limiting_constraint?: string;
  brake_line_pressure_pa?: number;
  /** Pad friction remaining as a fraction of cold, over both axles. 1 means no fade. */
  brake_fade_fraction?: number;
  front_disc_temp_c?: number;
  rear_disc_temp_c?: number;
  mechanical_power_kw: number;
  electrical_power_kw: number;
  regenerative_power_kw: number;
  battery_power_kw: number;
  battery_loss_kw: number;
  motor_loss_kw: number;
  inverter_loss_kw: number;
  pack_open_circuit_voltage_v: number;
  pack_voltage_v: number;
  pack_current_a: number;
  pack_resistance_ohm: number;
  power_limit_fraction: number;
  power_residual_kw: number;
  aero_residual_fraction: number;
  dalembert_residual_cd: number;
  aero_solver_residual: number;
  aero_force_closure_residual: number;
  thermal_energy_residual_w: number;
  reynolds_number: number;
  wake_shedding_hz: number;
  turbulence_intensity: number;
  wake_velocity_deficit_fraction: number;
  wake_recirculation_length_m: number;
  energy_residual_fraction: number;
  /** Per-corner state read out of the declared double-wishbone joints; absent on older frames. */
  suspension: SuspensionCorners | null;
}

export interface DynamicsResponse {
  schema: string;
  generation: number;
  sequence: number;
  state_version: number;
  frame: DynamicsFrame;
  adaptation: AdaptationSummary;
  /** How each aerodynamic quantity was obtained, keyed by the tunnel measurement's field names. */
  provenance: Record<string, string>;
  model_id_next: string;
  residual_sample: ResidualSample;
  sweep: SweepProgress;
  fidelity: string;
  scientific_validated: boolean;
}

export interface DriveControls {
  throttle: number;
  brake: number;
  steering: number;
  /** Free-stream wind speed, m/s, 0..60. */
  wind_mps: number;
  /** Wind bearing relative to the vehicle's heading, degrees, -180..180. */
  wind_yaw_deg: number;
}

export interface PanelCandidate {
  id: string;
  base_revision: number;
  width_mm: number;
  thickness_mm: number;
  length_m: number;
  mass_kg: number;
  current_density_a_mm2: number;
  voltage_drop_v: number;
  loss_kw: number;
  estimated_temp_c: number;
  mass_reduction_fraction: number;
  passed: boolean;
  reason: string;
}

export interface CandidatePreview {
  schema: string;
  objective: string;
  protected_constraints: string[];
  evaluated: PanelCandidate[];
  selected: PanelCandidate;
  commit_authorized: boolean;
  decision_authority: boolean;
  evidence: string[];
}

export interface CircuitAuthoringResult {
  intent: "connect" | "constrain" | "unknown";
  accepted: boolean;
  natural_description: string;
  formal_sema: string;
  net: NetDefinition;
  requirements: string[];
  assumptions: string[];
  diagnostics: string[];
}
