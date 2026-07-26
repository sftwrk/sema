export interface MolecularTrace {
  chain_id: string;
  polymer_type: "protein" | "nucleic";
  secondary: string;
  positions: number[];
}

export interface MolecularStructurePayload {
  key: string;
  label: string;
  pdb_id: string;
  source_sha256: string;
  asset_sha256: string;
  topology_sha256: string;
  fidelity: string;
  biological_match: string;
  source_page: string;
  atomic_numbers: number[];
  element_names: string[];
  positions: number[];
  labels: string[];
  bonds: number[];
  traces: MolecularTrace[];
  covalent_radii_angstrom: number[];
  vdw_radii_angstrom: number[];
  radius_angstrom: number;
  radius_nm: number;
  extent_nm: number[];
  center_offset_angstrom: number[];
  unit_scale: number;
  base_bond_count: number;
  bond_capacity: number;
  structural_edits: number;
  coordinate_edits: number;
}

export interface MolecularSession {
  schema: "sema.molecular-session/v1";
  backend: "Sema";
  generation: number;
  state_version: number;
  sequence: number;
  time_s: number;
  scientific_validated: false;
  integrity: number;
  structure: MolecularStructurePayload;
  parameters: {
    thermal_scale: number;
    bond_stiffness: number;
  };
}

export interface ProgramState {
  schema: "sema.biological-program-state/v2";
  state_version: number;
  signals: Record<string, number>;
  parameters: Record<string, number>;
  last_summary: string[];
}

export interface ProgramResult {
  schema: "sema.biological-program-result/v1";
  backend: "Sema";
  active_generation: number;
  preview_generation: number;
  molecular_generation: number;
  program: ProgramState;
  molecular: MolecularSession | null;
  summary: string[];
}

export interface PhysiologyObservation {
  schema: "sema.metabolic-immune-observation/v1";
  model_id: string;
  model_time_days: number;
  state: number[];
  glucose_millimolar: number;
  insulin_micro_u_ml: number;
  native_beta_mass_mg: number;
  graft_beta_mass_mg: number;
  beta_function_fraction: number;
  cytokine_fraction: number;
  immune_effector_fraction: number;
  regulatory_fraction: number;
  oxygen_kilopascal: number;
  meal_intensity: number;
  exercise_intensity: number;
  immune_shielding: number;
  integration_method: "adaptive RK45";
  integration_steps_accepted: number;
  integration_steps_rejected: number;
  integration_error_bound: number;
  technical_pass: true;
  scientific_validated: false;
}

export interface ProgrammingCapabilities {
  schema: "sema.biological-programming-capabilities/v1";
  backend: "Sema";
  max_operations: number;
  max_command_chars: number;
  operations: string[];
  signals: Record<string, [number, number]>;
  parameters: Record<string, [number, number]>;
  examples: string[];
  design_commands?: string[];
  design?: {
    max_designs: number;
    max_atoms: number;
    max_bonds: number;
    classes: string[];
    mechanisms: string[];
    fragments: string[];
    residues: string;
    examples: string[];
    commands: string[];
  };
}

export interface AgentCapabilities {
  schema: "sema.biological-agent-capabilities/v1";
  mode: "proposal_only";
  max_commands: number;
  max_operations: number;
  max_compute_units: number;
  commit_endpoint: "/api/sema/program";
  proposal_endpoint: "/api/sema/agent/propose";
  training_contract: string;
}

export interface AgentProposalRequest {
  agent_id: string;
  request_id: string;
  objective: string;
  commands: string[];
  max_compute_units: number;
  evidence_ids: string[];
}

export interface AgentProposal {
  ok: true;
  schema: "sema.biological-agent-proposal/v1";
  backend: "Sema";
  proposal_id: string;
  status: "proposed";
  operations: Array<Record<string, unknown>>;
  compute_units: number;
  evidence_ids: string[];
  requires_explicit_commit: true;
  safety_class: "simulation_only";
  scientific_validated: false;
}

export interface CodexProposalOperation {
  kind: "set_signal" | "set_parameter";
  name: string;
  value: number;
  unit: string;
}

export interface CodexProposal {
  schema: "sema.biological-llm-proposal/v1";
  provider: "Cortex";
  harness: "omp";
  model: "openai-codex/gpt-5.6-sol";
  summary: string;
  rationale: string;
  assumptions: string[];
  warnings: string[];
  operations: CodexProposalOperation[];
  requires_explicit_apply: true;
  scientific_validated: false;
}

export interface CortexProposalRequest {
  prompt: string;
  scenario_id: string;
  program: ProgramState;
  physiology: PhysiologyObservation;
}

export interface DynamicsStep {
  schema: "sema.multiscale-dynamics-step/v1";
  sequence: number;
  generation: number;
  molecular_generation: number;
  state_version: number;
  model_id: string;
  equation_id: string;
  technical_pass: boolean;
  scientific_validated: false;
  admission_status: "admitted" | "exploratory_unadmitted";
  admitted: boolean;
  exploratory: boolean;
  parameter_apply_authorized: boolean;
  molecular_mass_relative_residual: number;
  molecular_integrity: number;
  cellular_gain: number;
  state: number[];
  population: Record<string, unknown>;
  physiology: PhysiologyObservation;
}


export interface DesignSpec {
  schema: "sema.molecular-design-spec/v1";
  name: string;
  label: string;
  class: "peptide" | "small_molecule";
  conformation: string;
  sequence: string;
  fragments: string[];
  target_key: string;
  mechanism: string;
  charge_e: number;
  spec_sha256: string;
}

export interface DesignedSpecies {
  schema: "sema.designed-species-state/v1";
  name: string;
  label: string;
  class: string;
  mechanism: string;
  target_key: string;
  concentration_micromolar: number;
  kd_micromolar: number;
  occupancy_fraction: number;
  structure_sha256: string;
  atoms: number;
  bonds: number;
  introduced_at_days: number;
  docked: boolean;
  effect: Record<string, number>;
}

export interface DesignResult {
  schema: "sema.molecular-design-result/v1";
  backend: "Sema";
  spec: DesignSpec;
  structure: MolecularStructurePayload;
  species: DesignedSpecies | null;
  summary: string[];
  scientific_validated: false;
}

export interface BindingResult {
  schema: "sema.molecular-binding-result/v1";
  backend: "Sema";
  evidence_class: "derived_illustrative";
  scientific_validated: false;
  target_key: string;
  ligand_name: string;
  scoring_function: string;
  calibration: { name: string; slope: number; intercept: number; note: string };
  pocket_center_angstrom: number[];
  pose_translation_angstrom: number[];
  pose_quaternion: number[];
  score: number;
  lennard_jones: number;
  coulomb: number;
  hydrophobic: number;
  clash_penalty: number;
  delta_g_kj_mol: number;
  kd_micromolar: number;
  contacts: number[][];
  buried_fraction: number;
  poses_evaluated: number;
  refinement_steps: number;
  converged: boolean;
  ligand_positions_angstrom: number[];
}

export interface LiveStatus {
  schema: "sema.biological-live-status/v1";
  backend: "Sema";
  model_id: string;
  generation: number;
  active_generation: number;
  preview_generation: number;
  molecular_generation: number;
  equation_id: string;
  equation_version: number;
  equations: string[];
  state: number[];
  sequence: number;
  state_version: number;
  update_hz: number;
  scene_sha256: string;
  scientific_validated: false;
  state_admission_status: "admitted" | "exploratory_unadmitted";
  phase8_technical_pass: boolean;
  readdy_validated: boolean;
  physicell_validated: boolean;
  admitted: boolean;
  activated: boolean;
  exploratory: boolean;
  evidence_reliability: number;
  parameter_apply_authorized: boolean;
  decision_authority: false;
  technical_pass: boolean;
  population: Record<string, unknown>;
  program: ProgramState;
  programming_capabilities: ProgrammingCapabilities;
  physiology: PhysiologyObservation;
  molecular: MolecularSession | null;
  species: DesignedSpecies[];
  design_generation: number;
}

export class SemaApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = code;
  }
}

export class SemaClient {
  constructor(private readonly baseUrl = "/api/sema") {}

  private async request<T>(path: string, init: RequestInit = {}): Promise<T> {
    const response = await fetch(`${this.baseUrl}${path}`, {
      cache: "no-store",
      ...init,
      headers: init.body ? { "Content-Type": "application/json", ...init.headers } : init.headers,
    });
    const body = await response.json();
    if (!response.ok) {
      throw new SemaApiError(response.status, body.error ?? "SemaApiError", body.detail ?? `Sema request failed (${response.status})`);
    }
    return body as T;
  }

  private post<T>(path: string, payload: object): Promise<T> {
    return this.request<T>(path, { method: "POST", body: JSON.stringify(payload) });
  }

  status(): Promise<LiveStatus> {
    return this.request<LiveStatus>("/status");
  }

  capabilities(): Promise<ProgrammingCapabilities & { agent: AgentCapabilities }> {
    return this.request<ProgrammingCapabilities & { agent: AgentCapabilities }>("/capabilities");
  }

  loadMolecule(key: string, generation: number): Promise<MolecularSession> {
    return this.post<MolecularSession>("/molecule", { key, generation });
  }

  stepMolecule(key: string, sequence: number, stateVersion: number, generation: number, dtSeconds: number): Promise<MolecularSession> {
    return this.post<MolecularSession>("/molecule/step", {
      generation,
      key,
      sequence,
      state_version: stateVersion,
      dt_s: dtSeconds,
    });
  }

  program(payload: {
    program_state_version: number;
    molecular_state_version?: number;
    molecular_generation: number;
    command?: string;
    operations?: Array<Record<string, unknown>>;
  }): Promise<ProgramResult> {
    return this.post<ProgramResult>("/program", payload);
  }

  design(payload: { program_state_version: number; command: string }): Promise<DesignResult> {
    return this.post<DesignResult>("/design", payload);
  }

  dock(payload: { generation: number; name: string; budget?: number }): Promise<BindingResult> {
    return this.post<BindingResult>("/dock", payload);
  }

  introduce(payload: {
    state_version: number;
    generation: number;
    name: string;
    concentration_micromolar: number;
    mechanism?: string;
  }): Promise<LiveStatus> {
    return this.post<LiveStatus>("/introduce", payload);
  }

  proposeAgent(payload: AgentProposalRequest): Promise<AgentProposal> {
    return this.post<AgentProposal>("/agent/propose", payload);
  }

  proposeCortex(path: string | null, payload: CortexProposalRequest): Promise<CodexProposal> {
    if (!path) return Promise.reject(new Error("Cortex proposal endpoint is unavailable from the scene API contract"));
    return this.post<CodexProposal>(path, payload);
  }

  transition<T>(path: "/step" | "/intervene", payload: object): Promise<T> {
    return this.post<T>(path, payload);
  }
}
