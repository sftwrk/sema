import type { AssemblyExport } from "./components/AssemblyGraphView";
import type { AeroBasis, WindTunnelFrame } from "./scene/windTunnelField";
import type { CandidatePreview, CircuitAuthoringResult, DriveControls, DynamicsResponse, LiveStatus, PcbExport, RegimeSweepState } from "./types";

export class CircuitFrameApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "CircuitFrameApiError";
  }
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(path, {
    ...init,
    headers: { "Content-Type": "application/json", ...init?.headers },
  });
  const body = (await response.json()) as T & { error?: string; detail?: string };
  if (!response.ok) {
    throw new CircuitFrameApiError(response.status, body.error ?? "RequestFailed", body.detail ?? response.statusText);
  }
  return body;
}

export function getStatus(): Promise<LiveStatus> {
  return request("/api/sema/status");
}

export function stepVehicle(status: LiveStatus, controls: DriveControls): Promise<DynamicsResponse> {
  return request("/api/sema/step", {
    method: "POST",
    body: JSON.stringify({
      generation: status.generation,
      sequence: status.sequence + 1,
      state_version: status.state_version,
      dt_s: 0.05,
      ...controls,
    }),
  });
}

export function resetVehicle(): Promise<LiveStatus> {
  return request("/api/sema/reset", { method: "POST", body: "{}" });
}
export function selectConfiguration(configuration: LiveStatus["configuration_variant"]): Promise<{ configuration: LiveStatus["configuration_variant"]; authority: string }> {
  return request("/api/sema/configuration", {
    method: "POST",
    body: JSON.stringify({ configuration }),
  });
}

/** The 240-panel geometry and its calibration. Immutable for a configuration revision: fetch once. */
export function getAeroBasis(): Promise<AeroBasis> {
  return request("/api/sema/aero/basis");
}

/**
 * Solve the panel system at one operating point. `signal` lets a drag abort the requests it
 * outruns instead of queueing them.
 */
export function measureTunnel(wind_mps: number, yaw_deg: number, signal?: AbortSignal): Promise<WindTunnelFrame> {
  return request("/api/sema/tunnel", { method: "POST", body: JSON.stringify({ wind_mps, yaw_deg }), signal });
}

export function getPcb(): Promise<PcbExport> {
  return request("/api/sema/pcb");
}

export function getAssembly(): Promise<AssemblyExport> {
  return request("/api/sema/assembly");
}

export async function compileCircuitDescription(description: string): Promise<CircuitAuthoringResult> {
  const response = await request<{ result: CircuitAuthoringResult }>("/api/sema/authoring", {
    method: "POST",
    body: JSON.stringify({ description }),
  });
  return response.result;
}

export function createCandidate(): Promise<CandidatePreview> {
  return request("/api/sema/candidate", { method: "POST", body: "{}" });
}

export function commitCandidate(candidateId: string, baseRevision: number): Promise<{ configuration_revision: number; panel_width_mm: number; committed: boolean }> {
  return request("/api/sema/candidate/commit", {
    method: "POST",
    body: JSON.stringify({ candidate_id: candidateId, base_revision: baseRevision }),
  });
}

export function selectAssemblyStep(step: number, generation: number): Promise<{ generation: number; step: number }> {
  return request("/api/sema/assembly", { method: "POST", body: JSON.stringify({ step, generation }) });
}

/**
 * Arm or disarm the bounded scripted wind-yaw demonstration. Arming does not advance the causal
 * sequence: the ramp is consumed by ordinary `/step` calls, so nothing here can conflict with the
 * drive loop. `restart_from_calm` additionally re-arms the lifecycle at the calm surrogate, which
 * is the only way to run the demonstration again once the candidate has already been activated.
 */
export function setRegimeSweep(action: "start" | "stop", restartFromCalm = false): Promise<RegimeSweepState> {
  return request("/api/sema/regime-sweep", { method: "POST", body: JSON.stringify({ action, restart_from_calm: restartFromCalm }) });
}

export async function downloadEngineeringExport(): Promise<void> {
  const response = await fetch("/api/sema/export", { headers: { Accept: "application/json" } });
  if (!response.ok) throw new CircuitFrameApiError(response.status, "ExportFailed", response.statusText);
  const blob = await response.blob();
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = `circuitframe-gt-01-r${Date.now()}.json`;
  link.click();
  URL.revokeObjectURL(link.href);
}
