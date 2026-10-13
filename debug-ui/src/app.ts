type JsonObject = Record<string, unknown>;

interface ManifestIntegrity extends JsonObject {
  schema: "sema.journal-integrity/v1";
  algorithm: "sha256";
  chain: "required";
  seed: "sema.journal-chain/v1";
}

export interface SourceSnapshotPin extends JsonObject {
  schema: "sema.source-snapshot/v4";
  path: "sources/index.json";
  sha256: string;
  bytes: number;
}

interface ProvenanceDigest extends JsonObject {
  availability: string;
  algorithm: "sha256";
  domain: string;
  sha256: string;
}

interface UnavailableAst extends JsonObject {
  availability: "unavailable_no_canonical_serialization" | "unavailable_after_patch_overlay";
  algorithm: "none";
  domain: "none";
  sha256: null;
  reason: string;
}

interface PatchLineage extends ProvenanceDigest {
  count: number;
  patch_ids: string[];
  mutable_after_publication: boolean;
  reason: string;
}

interface ParserProvenance extends JsonObject {
  implementation: "sema-core";
  version_availability: "workspace_package_and_source_digest";
  version: string;
  build_source_domain: "sema.parser-ast-index-build-source/v1";
  build_source_sha256: string;
  reason: string;
}

interface DeclarationAstProvenance extends ProvenanceDigest {
  availability: "pinned_top_level";
  node_id_domain: "sema.declaration-node/v1";
  node_count: number;
  scope: "top_level_declarations";
  mutable_after_publication: boolean;
  reason: string;
}

interface AstNodeProvenance extends ProvenanceDigest {
  availability: "pinned_nested";
  node_id_domain: "sema.ast-node/v1";
  node_count: number;
  scope: "statements_expressions_equations";
  mutable_after_publication: boolean;
  reason: string;
}

interface StdlibProvenance extends JsonObject {
  status: "canonical_embedded_content_or_explicit_shadow";
  embedded_module_ids: string[];
  shadowed_module_ids: string[];
}

export interface ExecutionProvenance extends JsonObject {
  schema: "sema.execution-provenance/v4";
  capture_phase: "after_persistent_patch_replay_before_module_top_level";
  source_fidelity: "immutable_original";
  runtime_implementation: "sema-runtime";
  runtime_version: string;
  parser: ParserProvenance;
  stdlib: StdlibProvenance;
  source_set: ProvenanceDigest;
  declaration_ast: DeclarationAstProvenance;
  ast_nodes: AstNodeProvenance;
  base_ast: UnavailableAst;
  effective_ast: UnavailableAst;
  patch_lineage: PatchLineage;
}

export interface RunManifest extends JsonObject {
  schema: string;
  event_schema: string;
  run_id: string;
  journal_level: JournalLevel;
  parent_run_id?: string;
  track_id?: string;
  project: string;
  started_at: string;
  journal_path: string;
  integrity: ManifestIntegrity;
  source_snapshot?: SourceSnapshotPin;
  execution_provenance?: ExecutionProvenance;
}

interface JournalEvent extends JsonObject {
  seq: number;
  ts: number;
  kind: string;
  source_id?: string;
  node_id?: string;
}

interface EventsPage {
  schema: string;
  integrity: IntegrityState;
  events: JournalEvent[];
  next_after: number;
  has_more: boolean;
  scan_truncated: boolean;
  page_truncated: boolean;
}

type ObservationNodeKind = "circuit" | "agent" | "task" | "function" | "tool" | "model" | "world" | "proof" | "effect" | "retry" | "fork" | "merge" | "decision" | "gate" | "artifact";
type ObservationEdgeKind = "dependency" | "ownership" | "fork_member" | "merge_member" | "merge_target";
type ObservationStatus = "pending" | "running" | "awaiting_signal" | "suspended" | "complete" | "failed" | "cancelled";

type ObservationRecord =
  | { type: "node"; node_id: string; node_kind: ObservationNodeKind; title: string; parent_id: string | null; role: string | null; attempt: number }
  | { type: "edge"; from: string; to: string; edge_kind: ObservationEdgeKind }
  | { type: "status"; node_id: string; status: ObservationStatus; reason: string }
  | { type: "span"; span_id: string; node_id: string; phase: "start" | "end"; monotonic_ns: number }
  | { type: "decision" | "gate"; node_id: string; outcome: string }
  | { type: "budget"; node_id: string; resource: "agent_calls" | "tokens" | "model_calls" | "time_ns" | "restarts"; used: number; limit: number }
  | { type: "input"; node_id: string; digest: string; complete: boolean }
  | { type: "artifact"; node_id: string; digest: string }
  | { type: "gap"; reason: string; lost_records: number };

export interface ObservationV1 {
  schema: "sema.observation/v1";
  cursor: number;
  run_id: string;
  circuit_id: string;
  source_id: string | null;
  ast_node_id: string | null;
  payload: { policy: "none" | "sha256_digest" | "redacted"; algorithm: "none" | "sha256"; sha256: string | null };
  record: ObservationRecord;
}

export interface ObservationParentLinkage {
  run_id: string;
  circuit_id: string;
  node_id: string;
}

interface ObservationPage {
  schema: "sema.debug.observations/v1";
  integrity: IntegrityState;
  parent_linkage: ObservationParentLinkage | null;
  observations: ObservationV1[];
  next_after: number;
  has_more: boolean;
  scan_truncated: boolean;
  page_truncated: boolean;
}

interface ObservationGraphRun {
  run_id: string;
  parent_linkage: ObservationParentLinkage | null;
  integrity: IntegrityState;
  clock: "run_local_monotonic_ns";
}

interface ObservationGraphSnapshot {
  schema: "sema.debug.observation-graph/v1";
  root_run_id: string;
  selected_run_id: string;
  runs: ObservationGraphRun[];
  observations: ObservationV1[];
}

export interface ObservationGraph {
  nodes: Array<Extract<ObservationRecord, { type: "node" }> & { status: ObservationStatus; reason: string }>;
  edges: Array<Extract<ObservationRecord, { type: "edge" }>>;
}

export interface ObservationSpan {
  span_id: string;
  run_id: string;
  node_id: string;
  start_ns: number;
  end_ns: number | null;
}
export interface CriticalPathProjection {
  node_ids: string[];
  duration_ns: number;
  closed_spans: number;
  complete: boolean;
}

export interface FlameLane {
  span_id: string;
  run_id: string;
  node_id: string;
  node_kind: ObservationNodeKind;
  attempt: number;
  depth: number;
  start_ns: number;
  end_ns: number;
  duration_ns: number;
  critical: boolean;
}

export interface OperationalHealth {
  retry_nodes: number;
  retry_failures: number;
  max_attempt: number;
  proof_nodes: number;
  proof_failures: number;
  proof_without_artifact: number;
  proof_incomplete_inputs: number;
  proof_drift_nodes: number;
  gap_records: number;
  lost_records_lower_bound: number;
}

type JournalLevel = "off" | "minimal" | "standard" | "audit";

export type RunLifecycle =
  | { schema: "sema.debug.lifecycle/v1"; state: "unsealed"; evidence: "partial_prefix_only"; journal_level: JournalLevel; replayable: false }
  | { schema: "sema.debug.lifecycle/v1"; state: "terminal"; evidence: "sealed_complete"; status: string; outcome: string | null; finished_at: string | null; journal_level: JournalLevel; replayable: boolean };

export interface SourceSpan {
  start: number;
  end: number;
}

export interface SourceDeclaration {
  node_id: string;
  kind: string;
  name: string;
  span: SourceSpan;
}

export interface SourceAstNode {
  node_id: string;
  parent_id: string;
  kind: "statement" | "expression" | "equation.item" | "equation.expression";
  span: SourceSpan;
}

export interface SourceSummary {
  source_id: string;
  module_id: string;
  origin: string;
  content_path: string;
  sha256: string;
  bytes: number;
  declarations: SourceDeclaration[];
  ast_nodes: SourceAstNode[];
}

export interface SourceIndex {
  schema: "sema.source-snapshot/v4";
  run_id: string;
  source_count: number;
  total_bytes: number;
  declaration_count: number;
  declaration_ast_sha256: string;
  ast_node_count: number;
  ast_node_sha256: string;
  sources: SourceSummary[];
}

export interface SourceDocument {
  schema: "sema.debug.source/v1";
  source_id: string;
  module_id: string;
  origin: string;
  sha256: string;
  bytes: number;
  source: string;
}

export interface SourceAvailability {
  mode: "loading" | "unavailable" | "error";
  message: string;
}

export interface RunInsights {
  eventRate: number;
  p95GapMs: number;
  maxDurationMs: number;
  uniqueKinds: number;
  transitions: number;
  policyEvents: number;
  budgetEvents: number;
  gapEvents: number;
}

export interface IntegrityState extends JsonObject {
  manifest: "sema.journal-integrity/v1";
  sequence: "contiguous";
  chain: "sha256_verified";
}

const RETAIN_LIMIT = 5_000;
const RETAIN_BYTES = 16 * 1024 * 1024;
const TABLE_LIMIT = 300;
const TIMELINE_LIMIT = 160;
const GRAPH_NODE_LIMIT = 96;
const PAGE_LIMIT = 500;
const OBSERVATION_LIMIT = 10_000;
const MANIFEST_BYTES = 64 * 1024;
const PAGE_BYTES = 8 * 1024 * 1024;
const SOURCE_COUNT_LIMIT = 1_024;
const SOURCE_BYTES_LIMIT = 1024 * 1024;
const SOURCE_TOTAL_BYTES = 8 * 1024 * 1024;
const SOURCE_INDEX_BYTES = 8 * 1024 * 1024;
const SOURCE_RESPONSE_BYTES = 8 * 1024 * 1024;
const DECLARATION_LIMIT = 32_768;
const DECLARATIONS_PER_SOURCE = 4_096;
const AST_NODE_LIMIT = 12_500;
const INDEX_NODE_LIMIT = 12_500;
const AST_NODES_PER_SOURCE = 16_384;
const MODULE_ID_CHARS = 512;
const DECLARATION_NAME_CHARS = 512;
const SOURCE_ID_PREFIX = "source-";
const DECLARATION_NODE_ID_PREFIX = "node-";
const AST_NODE_ID_PREFIX = "ast-";
const EXECUTION_PROVENANCE_BYTES = 48 * 1024;
const PROVENANCE_STDLIB_BYTES = 16 * 1024;
const PROVENANCE_PATCH_ID_BYTES = 32 * 1024;
const PATCH_ID_CHARS = 128;
const PATCH_ID_LIMIT = 1_024;
const SOURCE_SET_DOMAIN = "sema.source-set/v1";
const PATCH_LINEAGE_DOMAIN = "sema.patch-lineage-ids/v1";
const DECLARATION_NODE_ID_DOMAIN = "sema.declaration-node/v1";
const DECLARATION_AST_DOMAIN = "sema.declaration-ast/v1";
const AST_NODE_ID_DOMAIN = "sema.ast-node/v1";
const AST_NODE_DOMAIN = "sema.ast-node-index/v1";
const DECLARATION_AST_REASON = "this digest intentionally covers parsed top-level declarations; nested statements, expressions, and equation nodes use the separate AST-node index";
const AST_NODE_REASON = "identities cover parsed statements, ordinary expressions, equation items, and symbolic math expressions at publication";
const JAVASCRIPT_EPOCH_SECONDS = 8_640_000_000_000;
const SVG_NS = "http://www.w3.org/2000/svg";
const ENCODER = new TextEncoder();
const DECODER = new TextDecoder("utf-8", { fatal: true });

const state = {
  events: [] as JournalEvent[],
  eventSizes: [] as number[],
  cursor: 0,
  selectedSeq: 0,
  total: 0,
  errors: 0,
  effects: 0,
  decisions: 0,
  dropped: 0,
  retainedBytes: 0,
  firstTs: Number.POSITIVE_INFINITY,
  lastTs: Number.NEGATIVE_INFINITY,
  manifest: null as RunManifest | null,
  integrity: null as IntegrityState | null,
  lifecycle: null as RunLifecycle | null,
  observations: [] as ObservationV1[],
  observationPending: [] as ObservationV1[],
  observationTerminalReady: false,
  observationCursor: 0,
  observationParentLinkage: undefined as ObservationParentLinkage | null | undefined,
  mergedObservations: [] as ObservationV1[],
  observationGraphRuns: [] as ObservationGraphRun[],
  observationGraphLoaded: false,
  timeTravelCursor: null as number | null,
};

type SourcePhase = "unavailable" | "loading-index" | "ready-index" | "loading-source" | "ready" | "error";

const sourceState = {
  phase: "unavailable" as SourcePhase,
  index: null as SourceIndex | null,
  document: null as SourceDocument | null,
  selectedSourceId: "",
  selectedDeclaration: -1,
  selectedNodeId: "",
  errorKind: "",
  errorMessage: "",
  request: 0,
};

class SourceRequestError extends Error {
  constructor(readonly kind: string, message: string) {
    super(message);
    this.name = "SourceRequestError";
  }
}

function element<T extends Element = HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) throw new Error(`missing UI element #${id}`);
  return node as unknown as T;
}

function svg(name: string, attributes: Record<string, string> = {}): SVGElement {
  const node = document.createElementNS(SVG_NS, name);
  for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, value);
  return node;
}

function textNode(tag: string, text: string, className = ""): HTMLElement {
  const node = document.createElement(tag);
  node.textContent = text;
  node.className = className;
  return node;
}

function isObject(value: unknown): value is JsonObject {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function hasExactKeys(value: JsonObject, expected: readonly string[]): boolean {
  const keys = Object.keys(value);
  return keys.length === expected.length && expected.every((key) => keys.includes(key));
}

function isBoundedInteger(value: unknown, maximum: number, minimum = 0): value is number {
  return Number.isSafeInteger(value) && Number(value) >= minimum && Number(value) <= maximum;
}

function isSafeLabel(value: unknown, maximumCharacters: number): value is string {
  if (typeof value !== "string" || !value) return false;
  let characters = 0;
  for (const character of value) {
    characters += 1;
    const codePoint = character.codePointAt(0) ?? 0;
    if (characters > maximumCharacters || codePoint <= 0x1f || (codePoint >= 0x7f && codePoint <= 0x9f)) return false;
  }
  return true;
}

function isLowerHex(value: unknown, length: number): value is string {
  if (typeof value !== "string" || value.length !== length) return false;
  return [...value].every((character) => (character >= "0" && character <= "9") || (character >= "a" && character <= "f"));
}

function isSourceId(value: unknown): value is string {
  return typeof value === "string"
    && value.startsWith(SOURCE_ID_PREFIX)
    && isLowerHex(value.slice(SOURCE_ID_PREFIX.length), 64);
}

function isSourceSnapshotPin(value: unknown): value is SourceSnapshotPin {
  return isObject(value)
    && hasExactKeys(value, ["schema", "path", "sha256", "bytes"])
    && value.schema === "sema.source-snapshot/v4"
    && value.path === "sources/index.json"
    && isLowerHex(value.sha256, 64)
    && isBoundedInteger(value.bytes, SOURCE_INDEX_BYTES, 1);
}

function isBoundedStringArray(
  value: unknown,
  maximumItems: number,
  maximumCharacters: number,
  maximumBytes: number,
): value is string[] {
  if (!Array.isArray(value) || value.length > maximumItems) return false;
  let bytes = 0;
  for (const item of value) {
    if (!isSafeLabel(item, maximumCharacters)) return false;
    bytes += ENCODER.encode(item).length;
    if (bytes > maximumBytes) return false;
  }
  return new Set(value).size === value.length;
}

function isUnavailableAst(value: unknown, availability: UnavailableAst["availability"], reason: string): value is UnavailableAst {
  return isObject(value)
    && hasExactKeys(value, ["availability", "algorithm", "domain", "sha256", "reason"])
    && value.availability === availability
    && value.algorithm === "none"
    && value.domain === "none"
    && value.sha256 === null
    && value.reason === reason;
}

function isDeclarationNodeId(value: unknown): value is string {
  return typeof value === "string"
    && value.startsWith(DECLARATION_NODE_ID_PREFIX)
    && isLowerHex(value.slice(DECLARATION_NODE_ID_PREFIX.length), 64);
}

function isAstNodeId(value: unknown): value is string {
  return typeof value === "string"
    && value.startsWith(AST_NODE_ID_PREFIX)
    && isLowerHex(value.slice(AST_NODE_ID_PREFIX.length), 64);
}

function serializedBytesWithin(value: unknown, maximum: number): boolean {
  try {
    return ENCODER.encode(JSON.stringify(value)).length <= maximum;
  } catch {
    return false;
  }
}

export function isExecutionProvenance(value: unknown): value is ExecutionProvenance {
  if (!isObject(value)
    || !hasExactKeys(value, [
      "schema", "capture_phase", "source_fidelity", "runtime_implementation", "runtime_version",
      "parser", "stdlib", "source_set", "declaration_ast", "ast_nodes", "base_ast", "effective_ast", "patch_lineage",
    ])
    || value.schema !== "sema.execution-provenance/v4"
    || value.capture_phase !== "after_persistent_patch_replay_before_module_top_level"
    || value.source_fidelity !== "immutable_original"
    || value.runtime_implementation !== "sema-runtime"
    || !isSafeLabel(value.runtime_version, 64)
    || !serializedBytesWithin(value, EXECUTION_PROVENANCE_BYTES)) return false;

  const parser = value.parser;
  if (!isObject(parser)
    || !hasExactKeys(parser, ["implementation", "version_availability", "version", "build_source_domain", "build_source_sha256", "reason"])
    || parser.implementation !== "sema-core"
    || parser.version_availability !== "workspace_package_and_source_digest"
    || !isSafeLabel(parser.version, 64)
    || parser.build_source_domain !== "sema.parser-ast-index-build-source/v1"
    || !isLowerHex(parser.build_source_sha256, 64)
    || parser.reason !== "source digest identifies the parser and AST-index producer implementation") return false;

  const stdlib = value.stdlib;
  if (!isObject(stdlib)
    || !hasExactKeys(stdlib, ["status", "embedded_module_ids", "shadowed_module_ids"])
    || stdlib.status !== "canonical_embedded_content_or_explicit_shadow"
    || !isBoundedStringArray(stdlib.embedded_module_ids, SOURCE_COUNT_LIMIT, MODULE_ID_CHARS, PROVENANCE_STDLIB_BYTES)
    || !isBoundedStringArray(stdlib.shadowed_module_ids, SOURCE_COUNT_LIMIT, MODULE_ID_CHARS, PROVENANCE_STDLIB_BYTES)) return false;
  const classified = [...stdlib.embedded_module_ids, ...stdlib.shadowed_module_ids];
  if (new Set(classified).size !== classified.length
    || ENCODER.encode(classified.join("")).length > PROVENANCE_STDLIB_BYTES) return false;

  const sourceSet = value.source_set;
  if (!isObject(sourceSet)
    || !hasExactKeys(sourceSet, ["availability", "algorithm", "domain", "sha256"])
    || sourceSet.availability !== "pinned"
    || sourceSet.algorithm !== "sha256"
    || sourceSet.domain !== SOURCE_SET_DOMAIN
    || !isLowerHex(sourceSet.sha256, 64)) return false;

  if (!isUnavailableAst(
    value.base_ast,
    "unavailable_no_canonical_serialization",
    "sema-core exposes no deterministic canonical AST serialization",
  )) return false;

  const declarationAst = value.declaration_ast;
  if (!isObject(declarationAst)
    || !hasExactKeys(declarationAst, [
      "availability", "algorithm", "domain", "sha256", "node_id_domain", "node_count",
      "scope", "mutable_after_publication", "reason",
    ])
    || declarationAst.availability !== "pinned_top_level"
    || declarationAst.algorithm !== "sha256"
    || declarationAst.domain !== DECLARATION_AST_DOMAIN
    || !isLowerHex(declarationAst.sha256, 64)
    || declarationAst.node_id_domain !== DECLARATION_NODE_ID_DOMAIN
    || !isBoundedInteger(declarationAst.node_count, DECLARATION_LIMIT)
    || declarationAst.scope !== "top_level_declarations"
    || typeof declarationAst.mutable_after_publication !== "boolean"
    || declarationAst.reason !== DECLARATION_AST_REASON) return false;

  const astNodes = value.ast_nodes;
  if (!isObject(astNodes)
    || !hasExactKeys(astNodes, [
      "availability", "algorithm", "domain", "sha256", "node_id_domain", "node_count",
      "scope", "mutable_after_publication", "reason",
    ])
    || astNodes.availability !== "pinned_nested"
    || astNodes.algorithm !== "sha256"
    || astNodes.domain !== AST_NODE_DOMAIN
    || !isLowerHex(astNodes.sha256, 64)
    || astNodes.node_id_domain !== AST_NODE_ID_DOMAIN
    || !isBoundedInteger(astNodes.node_count, AST_NODE_LIMIT)
    || astNodes.scope !== "statements_expressions_equations"
    || typeof astNodes.mutable_after_publication !== "boolean"
    || astNodes.reason !== AST_NODE_REASON) return false;

  const patches = value.patch_lineage;
  if (!isObject(patches)
    || !hasExactKeys(patches, [
      "availability", "algorithm", "domain", "sha256", "count", "patch_ids", "mutable_after_publication", "reason",
    ])
    || patches.algorithm !== "sha256"
    || patches.domain !== PATCH_LINEAGE_DOMAIN
    || !isLowerHex(patches.sha256, 64)
    || !isBoundedInteger(patches.count, PATCH_ID_LIMIT)
    || !isBoundedStringArray(patches.patch_ids, PATCH_ID_LIMIT, PATCH_ID_CHARS, PROVENANCE_PATCH_ID_BYTES)
    || patches.count !== patches.patch_ids.length) return false;

  const patchMode = patches.availability === "not_applicable" ? "staged"
    : patches.availability === "none_at_publication" ? "live"
      : patches.availability === "verified_at_publication" ? "persistent" : "";
  const expectedMutable = patchMode === "live" || patchMode === "persistent";
  const expectedPatchReason = patchMode === "staged" ? "staged healing cannot mutate this process"
    : patchMode === "live" ? "live patches may occur later and are authoritative in the journal"
      : patchMode === "persistent" ? "active persistent patch ids were revalidated after replay" : "";
  if (!patchMode
    || patches.mutable_after_publication !== expectedMutable
    || patches.reason !== expectedPatchReason
    || (patchMode !== "persistent" && patches.patch_ids.length !== 0)) return false;
  if (declarationAst.mutable_after_publication !== expectedMutable
    || astNodes.mutable_after_publication !== expectedMutable) return false;

  const effectiveAvailability = patches.patch_ids.length
    ? "unavailable_after_patch_overlay" : "unavailable_no_canonical_serialization";
  const effectiveReason = patches.patch_ids.length
    ? "verified persistent patches alter callable bindings and no canonical post-overlay AST serialization exists"
    : expectedMutable
      ? "pinned sources are effective at publication, but no canonical AST serialization exists and later live patches are journaled"
      : "pinned sources are effective at publication, but no canonical AST serialization exists";
  return isUnavailableAst(value.effective_ast, effectiveAvailability, effectiveReason);
}

function isManifestIntegrity(value: unknown): value is ManifestIntegrity {
  return isObject(value)
    && Object.keys(value).length === 4
    && value.schema === "sema.journal-integrity/v1"
    && value.algorithm === "sha256"
    && value.chain === "required"
    && value.seed === "sema.journal-chain/v1";
}

export function isManifest(value: unknown): value is RunManifest {
  if (!isObject(value)) return false;
  const hasSources = value.source_snapshot !== undefined;
  const hasProvenance = value.execution_provenance !== undefined;
  return hasSources === hasProvenance
    && value.schema === "sema.run-manifest/v1"
    && value.event_schema === "sema.journal-event/v0"
    && isSafeLabel(value.run_id, 512)
    && isJournalLevel(value.journal_level)
    && (value.parent_run_id === undefined || isSafeLabel(value.parent_run_id, 512))
    && (value.track_id === undefined || isSafeLabel(value.track_id, 512))
    && isSafeLabel(value.project, 4_096)
    && isSafeLabel(value.started_at, 128)
    && value.journal_path === "journal.jsonl"
    && isManifestIntegrity(value.integrity)
    && (!hasSources || isSourceSnapshotPin(value.source_snapshot))
    && (!hasProvenance || isExecutionProvenance(value.execution_provenance));
}

function require(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(message);
}

function acceptDeclaration(value: unknown, sourceBytes: number, position: number): SourceDeclaration {
  require(isObject(value) && hasExactKeys(value, ["node_id", "kind", "name", "span"]), `source declaration ${position} has missing or unexpected fields`);
  require(isDeclarationNodeId(value.node_id), `source declaration ${position} has an invalid node id`);
  require(isSafeLabel(value.kind, 64), `source declaration ${position} has an invalid kind`);
  require(isSafeLabel(value.name, DECLARATION_NAME_CHARS), `source declaration ${position} has an invalid name`);
  require(isObject(value.span) && hasExactKeys(value.span, ["start", "end"]), `source declaration ${position} has an invalid span`);
  require(isBoundedInteger(value.span.start, sourceBytes), `source declaration ${position} has an invalid start byte`);
  require(isBoundedInteger(value.span.end, sourceBytes), `source declaration ${position} has an invalid end byte`);
  require(value.span.start <= value.span.end, `source declaration ${position} starts after it ends`);
  return { node_id: value.node_id, kind: value.kind, name: value.name, span: { start: value.span.start, end: value.span.end } };
}

function acceptAstNode(value: unknown, sourceBytes: number, position: number): SourceAstNode {
  require(isObject(value) && hasExactKeys(value, ["node_id", "parent_id", "kind", "span"]), `source AST node ${position} has missing or unexpected fields`);
  require(isAstNodeId(value.node_id), `source AST node ${position} has an invalid node id`);
  require(isDeclarationNodeId(value.parent_id) || isAstNodeId(value.parent_id), `source AST node ${position} has an invalid parent id`);
  require(value.kind === "statement" || value.kind === "expression" || value.kind === "equation.item" || value.kind === "equation.expression", `source AST node ${position} has an invalid kind`);
  require(isObject(value.span) && hasExactKeys(value.span, ["start", "end"]), `source AST node ${position} has an invalid span`);
  require(isBoundedInteger(value.span.start, sourceBytes), `source AST node ${position} has an invalid start byte`);
  require(isBoundedInteger(value.span.end, sourceBytes), `source AST node ${position} has an invalid end byte`);
  require(value.span.start <= value.span.end, `source AST node ${position} starts after it ends`);
  return { node_id: value.node_id, parent_id: value.parent_id, kind: value.kind, span: { start: value.span.start, end: value.span.end } };
}

function acceptSourceSummary(value: unknown, position: number): SourceSummary {
  require(isObject(value) && hasExactKeys(value, ["source_id", "module_id", "origin", "content_path", "sha256", "bytes", "declarations", "ast_nodes"]), `source entry ${position} has missing or unexpected fields`);
  require(isSourceId(value.source_id), `source entry ${position} has an invalid source id`);
  require(isSafeLabel(value.module_id, MODULE_ID_CHARS), `source entry ${position} has an invalid module id`);
  require(value.origin === "file" || value.origin === "stdlib" || (typeof value.origin === "string" && value.origin.startsWith("patch:") && isSafeLabel(value.origin, PATCH_ID_CHARS + 6)), `source entry ${position} has an invalid origin`);
  require(value.content_path === `sources/${value.source_id}.sema`, `source entry ${position} has an invalid content path`);
  require(isLowerHex(value.sha256, 64), `source entry ${position} has an invalid SHA-256`);
  require(isBoundedInteger(value.bytes, SOURCE_BYTES_LIMIT), `source entry ${position} exceeds the source byte limit`);
  require(Array.isArray(value.declarations) && value.declarations.length <= DECLARATIONS_PER_SOURCE, `source entry ${position} exceeds the declaration limit`);
  require(Array.isArray(value.ast_nodes) && value.ast_nodes.length <= AST_NODES_PER_SOURCE, `source entry ${position} exceeds the AST node limit`);
  const sourceBytes = value.bytes;
  const declarations = value.declarations.map((declaration, index) => acceptDeclaration(declaration, sourceBytes, index));
  const ast_nodes = value.ast_nodes.map((node, index) => acceptAstNode(node, sourceBytes, index));
  const known = new Set(declarations.map((declaration) => declaration.node_id));
  for (const node of ast_nodes) {
    require(known.has(node.parent_id), `source entry ${position} has an absent or non-preorder AST node parent`);
    require(!known.has(node.node_id), `source entry ${position} has a duplicate AST node id`);
    known.add(node.node_id);
  }
  return {
    source_id: value.source_id,
    module_id: value.module_id,
    origin: value.origin,
    content_path: value.content_path,
    sha256: value.sha256,
    bytes: value.bytes,
    declarations,
    ast_nodes,
  };
}

export function acceptSourceIndex(value: unknown, manifest: RunManifest): SourceIndex {
  require(isObject(value) && hasExactKeys(value, ["schema", "run_id", "source_count", "total_bytes", "declaration_count", "declaration_ast_sha256", "ast_node_count", "ast_node_sha256", "sources"]), "source index has missing or unexpected fields");
  require(value.schema === "sema.source-snapshot/v4", "source index has an unsupported schema");
  require(value.run_id === manifest.run_id, "source index belongs to a different run");
  require(isBoundedInteger(value.source_count, SOURCE_COUNT_LIMIT), "source index has an invalid source count");
  require(isBoundedInteger(value.total_bytes, SOURCE_TOTAL_BYTES), "source index has an invalid aggregate byte count");
  require(isBoundedInteger(value.declaration_count, DECLARATION_LIMIT), "source index has an invalid declaration count");
  require(isLowerHex(value.declaration_ast_sha256, 64), "source index has an invalid declaration-AST SHA-256");
  require(isBoundedInteger(value.ast_node_count, AST_NODE_LIMIT), "source index has an invalid AST node count");
  require(isLowerHex(value.ast_node_sha256, 64), "source index has an invalid AST-node SHA-256");
  require(Array.isArray(value.sources) && value.sources.length === value.source_count, "source index source_count does not match its source array");
  let observedBytes = 0;
  let observedDeclarations = 0;
  let observedAstNodes = 0;
  const sources = value.sources.map((source, position) => {
    if (isObject(source) && isBoundedInteger(source.bytes, SOURCE_BYTES_LIMIT)) {
      observedBytes += source.bytes;
      require(observedBytes <= SOURCE_TOTAL_BYTES, "source index exceeds the aggregate source byte client limit");
    }
    if (isObject(source) && Array.isArray(source.declarations)) {
      observedDeclarations += source.declarations.length;
      require(observedDeclarations <= DECLARATION_LIMIT, "source index exceeds the aggregate declaration client limit");
    }
    if (isObject(source) && Array.isArray(source.ast_nodes)) {
      observedAstNodes += source.ast_nodes.length;
      require(observedAstNodes <= AST_NODE_LIMIT, "source index exceeds the aggregate AST node client limit");
    }
    return acceptSourceSummary(source, position);
  });
  const sourceIds = new Set(sources.map((source) => source.source_id));
  const moduleIds = new Set(sources.map((source) => source.module_id));
  require(sourceIds.size === sources.length, "source index contains duplicate source ids");
  require(moduleIds.size === sources.length, "source index contains duplicate module ids");
  require(observedBytes === value.total_bytes, "source index aggregate byte count does not match its entries");
  require(observedDeclarations === value.declaration_count, "source index declaration count does not match its entries");
  require(observedAstNodes === value.ast_node_count, "source index AST node count does not match its entries");
  require(observedDeclarations + observedAstNodes <= INDEX_NODE_LIMIT, "source index exceeds the bounded JSON index node limit");
  return {
    schema: value.schema,
    run_id: value.run_id,
    source_count: value.source_count,
    total_bytes: value.total_bytes,
    declaration_count: value.declaration_count,
    declaration_ast_sha256: value.declaration_ast_sha256,
    ast_node_count: value.ast_node_count,
    ast_node_sha256: value.ast_node_sha256,
    sources,
  };
}

async function sha256Hex(bytes: Uint8Array): Promise<string> {
  require(globalThis.crypto?.subtle, "Web Crypto SHA-256 is unavailable");
  const data = new ArrayBuffer(bytes.byteLength);
  new Uint8Array(data).set(bytes);
  const digest = new Uint8Array(await globalThis.crypto.subtle.digest("SHA-256", data));
  return [...digest].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

function joinBytes(chunks: Uint8Array[]): Uint8Array {
  const joined = new Uint8Array(chunks.reduce((size, chunk) => size + chunk.length, 0));
  let offset = 0;
  for (const chunk of chunks) {
    joined.set(chunk, offset);
    offset += chunk.length;
  }
  return joined;
}

function encodedLength(length: number): Uint8Array<ArrayBuffer> {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, BigInt(length));
  return bytes;
}

async function domainDigest(domain: string, fields: string[]): Promise<string> {
  const chunks = [ENCODER.encode(domain), Uint8Array.of(0)];
  for (const field of fields) {
    const bytes = ENCODER.encode(field);
    chunks.push(encodedLength(bytes.length), bytes);
  }
  return sha256Hex(joinBytes(chunks));
}

function compareUtf8(left: string, right: string): number {
  const a = ENCODER.encode(left);
  const b = ENCODER.encode(right);
  const length = Math.min(a.length, b.length);
  for (let index = 0; index < length; index += 1) {
    if (a[index] !== b[index]) return a[index] - b[index];
  }
  return a.length - b.length;
}

async function verifyExecutionProvenance(index: SourceIndex, provenance: ExecutionProvenance): Promise<void> {
  const ordered = [...index.sources].sort((left, right) => compareUtf8(left.module_id, right.module_id)
    || compareUtf8(left.source_id, right.source_id));
  const sourceFields = ordered.flatMap((source) => [source.module_id, source.source_id]);
  require(
    await domainDigest(SOURCE_SET_DOMAIN, sourceFields) === provenance.source_set.sha256,
    "execution provenance source-set SHA-256 differs from the immutable source index",
  );
  const declarationFields = ordered.flatMap((source) => [
    source.module_id,
    source.source_id,
    source.origin,
    ...source.declarations.map((declaration) => declaration.node_id),
  ]);
  const declarationDigest = await domainDigest(DECLARATION_AST_DOMAIN, declarationFields);
  require(declarationDigest === index.declaration_ast_sha256, "declaration-AST SHA-256 differs from its node index");
  require(declarationDigest === provenance.declaration_ast.sha256, "execution provenance declaration-AST SHA-256 differs from the source index");
  require(provenance.declaration_ast.node_count === index.declaration_count, "execution provenance declaration-AST node count differs from the source index");
  const astNodeFields = ordered.flatMap((source) => [
    source.module_id,
    source.source_id,
    ...source.ast_nodes.map((node) => node.node_id),
  ]);
  const astNodeDigest = await domainDigest(AST_NODE_DOMAIN, astNodeFields);
  require(astNodeDigest === index.ast_node_sha256, "AST-node SHA-256 differs from its node index");
  require(astNodeDigest === provenance.ast_nodes.sha256, "execution provenance AST-node SHA-256 differs from the source index");
  require(provenance.ast_nodes.node_count === index.ast_node_count, "execution provenance AST-node count differs from the source index");

  const modules = new Set(index.sources.map((source) => source.module_id));
  const stdlib = [...provenance.stdlib.embedded_module_ids, ...provenance.stdlib.shadowed_module_ids];
  require(stdlib.every((module) => modules.has(module)), "execution provenance classifies an absent standard-library module");

  const mode = provenance.patch_lineage.availability === "not_applicable" ? "staged"
    : provenance.patch_lineage.availability === "none_at_publication" ? "live" : "persistent";
  require(
    await domainDigest(PATCH_LINEAGE_DOMAIN, [mode, ...provenance.patch_lineage.patch_ids])
      === provenance.patch_lineage.sha256,
    "execution provenance patch-lineage SHA-256 is invalid",
  );
}

export async function acceptPinnedSourceIndex(text: string, manifest: RunManifest): Promise<SourceIndex> {
  const pin = manifest.source_snapshot;
  require(pin, "run manifest has no immutable source snapshot pin");
  const provenance = manifest.execution_provenance;
  require(provenance, "run manifest has no execution provenance");
  const bytes = ENCODER.encode(text);
  require(bytes.length === pin.bytes, "source index byte count differs from the run manifest");
  require(await sha256Hex(bytes) === pin.sha256, "source index SHA-256 differs from the run manifest");
  let value: unknown;
  try {
    value = JSON.parse(text) as unknown;
  } catch {
    throw new Error("source index is not valid JSON");
  }
  const index = acceptSourceIndex(value, manifest);
  await verifyExecutionProvenance(index, provenance);
  return index;
}

export function byteSpanToCodeUnits(source: string, span: SourceSpan): [number, number] | null {
  if (!isBoundedInteger(span.start, SOURCE_BYTES_LIMIT) || !isBoundedInteger(span.end, SOURCE_BYTES_LIMIT) || span.start > span.end) return null;
  let byteOffset = 0;
  let codeUnitOffset = 0;
  let start = span.start === 0 ? 0 : -1;
  let end = span.end === 0 ? 0 : -1;
  while (codeUnitOffset < source.length) {
    const codePoint = source.codePointAt(codeUnitOffset) ?? 0;
    const codeUnits = codePoint > 0xffff ? 2 : 1;
    const utf8Bytes = codePoint <= 0x7f ? 1 : codePoint <= 0x7ff ? 2 : codePoint <= 0xffff ? 3 : 4;
    byteOffset += utf8Bytes;
    codeUnitOffset += codeUnits;
    if (byteOffset === span.start) start = codeUnitOffset;
    if (byteOffset === span.end) end = codeUnitOffset;
    if ((start < 0 && byteOffset > span.start) || (end < 0 && byteOffset > span.end)) return null;
  }
  if (byteOffset !== ENCODER.encode(source).length || start < 0 || end < 0) return null;
  return [start, end];
}

async function expectedSourceId(moduleId: string, source: string): Promise<string> {
  const prefix = ENCODER.encode("sema.source-id/v1\0");
  const module = ENCODER.encode(moduleId);
  const content = ENCODER.encode(source);
  const identity = new Uint8Array(prefix.length + module.length + 1 + content.length);
  identity.set(prefix);
  identity.set(module, prefix.length);
  identity.set(content, prefix.length + module.length + 1);
  return `${SOURCE_ID_PREFIX}${await sha256Hex(identity)}`;
}

function nodesHaveUtf8Boundaries(source: string, nodes: Array<SourceDeclaration | SourceAstNode>): boolean {
  const pending = new Set(nodes.flatMap((node) => [node.span.start, node.span.end]));
  pending.delete(0);
  let byteOffset = 0;
  for (let codeUnitOffset = 0; codeUnitOffset < source.length;) {
    const codePoint = source.codePointAt(codeUnitOffset) ?? 0;
    byteOffset += codePoint <= 0x7f ? 1 : codePoint <= 0x7ff ? 2 : codePoint <= 0xffff ? 3 : 4;
    codeUnitOffset += codePoint > 0xffff ? 2 : 1;
    pending.delete(byteOffset);
  }
  return pending.size === 0;
}

export async function acceptSourceDocument(value: unknown, expected: SourceSummary): Promise<SourceDocument> {
  require(isObject(value) && hasExactKeys(value, ["schema", "source_id", "module_id", "origin", "sha256", "bytes", "source"]), "source response has missing or unexpected fields");
  require(value.schema === "sema.debug.source/v1", "source response has an unsupported schema");
  require(value.source_id === expected.source_id && isSourceId(value.source_id), "source response id differs from the index");
  require(value.module_id === expected.module_id && isSafeLabel(value.module_id, MODULE_ID_CHARS), "source response module differs from the index");
  require(value.origin === expected.origin, "source response origin differs from the index");
  require(value.sha256 === expected.sha256 && isLowerHex(value.sha256, 64), "source response SHA-256 differs from the index");
  require(value.bytes === expected.bytes && isBoundedInteger(value.bytes, SOURCE_BYTES_LIMIT), "source response byte count differs from the index");
  require(typeof value.source === "string", "source response content is not text");
  const source = value.source;
  const bytes = ENCODER.encode(source);
  require(bytes.length === value.bytes, "source response content has the wrong UTF-8 byte count");
  require(await sha256Hex(bytes) === value.sha256, "source response content does not match its SHA-256");
  require(await expectedSourceId(value.module_id, source) === value.source_id, "source response content does not match its immutable source id");
  require(nodesHaveUtf8Boundaries(source, [...expected.declarations, ...expected.ast_nodes]), "source response contains an AST span inside a UTF-8 code point");
  for (const declaration of expected.declarations) {
    const units = byteSpanToCodeUnits(source, declaration.span);
    require(units, "source response declaration span is not a UTF-8 boundary");
    const [start, end] = units;
    const nodeId = `${DECLARATION_NODE_ID_PREFIX}${await domainDigest(DECLARATION_NODE_ID_DOMAIN, [
      expected.source_id,
      declaration.kind,
      declaration.name,
      String(declaration.span.start),
      String(declaration.span.end),
      source.slice(start, end),
    ])}`;
    require(nodeId === declaration.node_id, "source response declaration node id differs from its immutable span");
  }
  for (const [ordinal, node] of expected.ast_nodes.entries()) {
    const units = byteSpanToCodeUnits(source, node.span);
    require(units, "source response AST node span is not a UTF-8 boundary");
    const [start, end] = units;
    const nodeId = `${AST_NODE_ID_PREFIX}${await domainDigest(AST_NODE_ID_DOMAIN, [
      expected.source_id,
      node.parent_id,
      String(ordinal),
      node.kind,
      String(node.span.start),
      String(node.span.end),
      source.slice(start, end),
    ])}`;
    require(nodeId === node.node_id, "source response AST node id differs from its immutable span");
  }
  return {
    schema: value.schema,
    source_id: value.source_id,
    module_id: value.module_id,
    origin: value.origin,
    sha256: value.sha256,
    bytes: value.bytes,
    source,
  };
}

export function sourceAvailability(manifest: RunManifest, errorKind = ""): SourceAvailability {
  if (!manifest.source_snapshot || errorKind === "source.unavailable") {
    return { mode: "unavailable", message: "No immutable source snapshot was retained for this run." };
  }
  if (errorKind) return { mode: "error", message: `Immutable source snapshot failed validation (${errorKind}).` };
  return { mode: "loading", message: "Validating the immutable source index and SHA-256 pin…" };
}

function isEvent(value: unknown): value is JournalEvent {
  if (!isObject(value)
    || !isBoundedInteger(value.seq, Number.MAX_SAFE_INTEGER, 1)
    || typeof value.ts !== "number"
    || !Number.isFinite(value.ts)
    || value.ts < 0
    || value.ts > JAVASCRIPT_EPOCH_SECONDS
    || !isSafeLabel(value.kind, 128)) return false;
  const hasSource = value.source_id !== undefined;
  const hasNode = value.node_id !== undefined;
  return hasSource === hasNode
    && (!hasSource || (isSourceId(value.source_id) && isAstNodeId(value.node_id)));
}

export function eventNodeLinkIsValid(event: JournalEvent, index: SourceIndex): boolean {
  if (event.source_id === undefined && event.node_id === undefined) return true;
  if (!isSourceId(event.source_id) || !isAstNodeId(event.node_id)) return false;
  return index.sources.some((source) => source.source_id === event.source_id
    && source.ast_nodes.some((node) => node.node_id === event.node_id));
}

export function observationNodeLinkIsValid(observation: ObservationV1, index: SourceIndex): boolean {
  if (observation.source_id === null && observation.ast_node_id === null) return false;
  return isSourceId(observation.source_id) && isAstNodeId(observation.ast_node_id)
    && index.sources.some((source) => source.source_id === observation.source_id
      && source.ast_nodes.some((node) => node.node_id === observation.ast_node_id));
}

function isIntegrityState(value: unknown): value is IntegrityState {
  return isObject(value)
    && Object.keys(value).length === 3
    && value.manifest === "sema.journal-integrity/v1"
    && value.sequence === "contiguous"
    && value.chain === "sha256_verified";
}

export function isEventsPage(value: unknown): value is EventsPage {
  if (!isObject(value)
    || !hasExactKeys(value, ["schema", "integrity", "events", "next_after", "has_more", "scan_truncated", "page_truncated"])
    || value.schema !== "sema.debug.events/v1"
    || !isIntegrityState(value.integrity)
    || !Array.isArray(value.events)
    || !value.events.every(isEvent)
    || !isBoundedInteger(value.next_after, Number.MAX_SAFE_INTEGER)
    || typeof value.has_more !== "boolean"
    || typeof value.scan_truncated !== "boolean"
    || typeof value.page_truncated !== "boolean") return false;
  const events = value.events as JournalEvent[];
  return events.every((event, index) => index === 0 || event.seq === events[index - 1]!.seq + 1);
}

export function advanceEventsCursor(previous: number, page: EventsPage): number {
  require(isBoundedInteger(previous, Number.MAX_SAFE_INTEGER), "event cursor is invalid");
  const first = page.events[0]?.seq;
  const last = page.events.at(-1)?.seq;
  if (first !== undefined && first !== previous + 1) throw new Error("event page is not contiguous with the prior cursor");
  if (page.next_after !== (last ?? previous)) throw new Error("event page cursor does not match its delivered records");
  if (page.has_more && !page.events.length && !page.scan_truncated) {
    throw new Error("event page did not make bounded pagination progress");
  }
  return page.next_after;
}

function isObservationId(value: unknown): value is string {
  return typeof value === "string" && value.startsWith("obs-") && isLowerHex(value.slice(4), 64);
}

function isObservationPayload(value: unknown): value is ObservationV1["payload"] {
  if (!isObject(value) || !hasExactKeys(value, ["policy", "algorithm", "sha256"])) return false;
  return (value.policy === "none" || value.policy === "redacted")
    ? value.algorithm === "none" && value.sha256 === null
    : value.policy === "sha256_digest" && value.algorithm === "sha256" && isLowerHex(value.sha256, 64);
}

function isDecisionOutcome(value: unknown): value is string {
  if (typeof value !== "string") return false;
  if (["if.else", "if.none", "if.error", "match.none", "match.error"].includes(value)) return true;
  if (value.includes(".arm:")) {
    const [kind, index, extra] = value.split(".arm:");
    if (extra !== undefined || (kind !== "if" && kind !== "match") || index === undefined) return false;
    const ordinal = Number(index);
    return Number.isSafeInteger(ordinal) && ordinal > 0 && String(ordinal) === index;
  }
  const colon = value.lastIndexOf(":");
  if (colon < 0) return false;
  const prefix = value.slice(0, colon);
  const count = value.slice(colon + 1);
  const dot = prefix.indexOf(".");
  if (dot < 0) return false;
  const kind = prefix.slice(0, dot);
  const disposition = prefix.slice(dot + 1);
  const admitted = Number(count);
  return (kind === "while" || kind === "for")
    && ["exit", "break", "return", "error"].includes(disposition)
    && Number.isSafeInteger(admitted) && admitted >= 0 && String(admitted) === count;
}

// Loop error outcomes carry the admitted-iteration count after the
// disposition (`while.error:3`), so suffix matching alone is not enough.
function decisionFailed(outcome: string): boolean {
  return outcome.endsWith(".error") || outcome.includes(".error:");
}

// The runtime derives the node title from the same closed outcome grammar;
// the viewer recomputes it instead of trusting producer text.
function decisionTitle(outcome: string): "if decision" | "while decision" | "for decision" | "match decision" {
  if (outcome.startsWith("if.")) return "if decision";
  if (outcome.startsWith("while.")) return "while decision";
  if (outcome.startsWith("for.")) return "for decision";
  return "match decision";
}

function isObservationRecord(value: unknown): value is ObservationRecord {
  if (!isObject(value) || typeof value.type !== "string") return false;
  if (value.type === "node") return hasExactKeys(value, ["type", "node_id", "node_kind", "title", "parent_id", "role", "attempt"])
    && isObservationId(value.node_id)
    && ["circuit", "agent", "task", "function", "tool", "model", "world", "proof", "effect", "retry", "fork", "merge", "decision", "gate", "artifact"].includes(String(value.node_kind))
    && isSafeLabel(value.title, 512)
    && (value.parent_id === null || isObservationId(value.parent_id))
    && (value.role === null || isSafeLabel(value.role, 512))
    && isBoundedInteger(value.attempt, Number.MAX_SAFE_INTEGER, 1);
  if (value.type === "edge") return hasExactKeys(value, ["type", "from", "to", "edge_kind"])
    && isObservationId(value.from) && isObservationId(value.to)
    && ["dependency", "ownership", "fork_member", "merge_member", "merge_target"].includes(String(value.edge_kind));
  if (value.type === "status") return hasExactKeys(value, ["type", "node_id", "status", "reason"])
    && isObservationId(value.node_id)
    && ["pending", "running", "awaiting_signal", "suspended", "complete", "failed", "cancelled"].includes(String(value.status))
    && typeof value.reason === "string" && (value.reason === "" || isSafeLabel(value.reason, 2_048));
  if (value.type === "span") return hasExactKeys(value, ["type", "span_id", "node_id", "phase", "monotonic_ns"])
    && isObservationId(value.span_id) && isObservationId(value.node_id)
    && (value.phase === "start" || value.phase === "end")
    && isBoundedInteger(value.monotonic_ns, Number.MAX_SAFE_INTEGER);
  if (value.type === "decision") return hasExactKeys(value, ["type", "node_id", "outcome"])
    && isObservationId(value.node_id) && isDecisionOutcome(value.outcome);
  if (value.type === "gate") return hasExactKeys(value, ["type", "node_id", "outcome"])
    && isObservationId(value.node_id) && ["passed", "failed", "error"].includes(String(value.outcome));
  if (value.type === "budget") return hasExactKeys(value, ["type", "node_id", "resource", "used", "limit"])
    && isObservationId(value.node_id)
    && ["agent_calls", "tokens", "model_calls", "time_ns", "restarts"].includes(String(value.resource))
    && isBoundedInteger(value.used, Number.MAX_SAFE_INTEGER)
    && isBoundedInteger(value.limit, Number.MAX_SAFE_INTEGER);
  if (value.type === "input") return hasExactKeys(value, ["type", "node_id", "digest", "complete"])
    && isObservationId(value.node_id) && isLowerHex(value.digest, 64) && typeof value.complete === "boolean";
  if (value.type === "artifact") return hasExactKeys(value, ["type", "node_id", "digest"])
    && isObservationId(value.node_id) && isLowerHex(value.digest, 64);
  return value.type === "gap" && hasExactKeys(value, ["type", "reason", "lost_records"])
    && isSafeLabel(value.reason, 2_048) && isBoundedInteger(value.lost_records, Number.MAX_SAFE_INTEGER, 1);
}

function isObservation(value: unknown): value is ObservationV1 {
  if (!isObject(value)
    || !hasExactKeys(value, ["schema", "cursor", "run_id", "circuit_id", "source_id", "ast_node_id", "payload", "record"])
    || value.schema !== "sema.observation/v1"
    || !isBoundedInteger(value.cursor, Number.MAX_SAFE_INTEGER, 1)
    || !isSafeLabel(value.run_id, 512)
    || !isSafeLabel(value.circuit_id, 512)
    || !isObservationPayload(value.payload)
    || !isObservationRecord(value.record)) return false;
  return (value.source_id === null && value.ast_node_id === null)
    || (isSourceId(value.source_id) && isAstNodeId(value.ast_node_id));
}

function isObservationParentLinkage(value: unknown): value is ObservationParentLinkage {
  return isObject(value)
    && hasExactKeys(value, ["run_id", "circuit_id", "node_id"])
    && isSafeLabel(value.run_id, 512)
    && isSafeLabel(value.circuit_id, 512)
    && isObservationId(value.node_id);
}

export function isObservationPage(value: unknown): value is ObservationPage {
  if (!isObject(value)
    || !hasExactKeys(value, ["schema", "integrity", "parent_linkage", "observations", "next_after", "has_more", "scan_truncated", "page_truncated"])
    || value.schema !== "sema.debug.observations/v1"
    || !isIntegrityState(value.integrity)
    || !(value.parent_linkage === null || isObservationParentLinkage(value.parent_linkage))
    || !Array.isArray(value.observations)
    || !value.observations.every(isObservation)
    || !isBoundedInteger(value.next_after, Number.MAX_SAFE_INTEGER)
    || typeof value.has_more !== "boolean"
    || typeof value.scan_truncated !== "boolean"
    || typeof value.page_truncated !== "boolean") return false;
  let cursor: number | undefined;
  for (const observation of value.observations) {
    if (cursor !== undefined && observation.cursor !== cursor + 1) return false;
    cursor = observation.cursor;
  }
  return true;
}

function isObservationGraphRun(value: unknown): value is ObservationGraphRun {
  return isObject(value)
    && hasExactKeys(value, ["run_id", "parent_linkage", "integrity", "clock"])
    && isSafeLabel(value.run_id, 512)
    && (value.parent_linkage === null || isObservationParentLinkage(value.parent_linkage))
    && isIntegrityState(value.integrity)
    && value.clock === "run_local_monotonic_ns";
}

function isObservationGraphSnapshot(value: unknown): value is ObservationGraphSnapshot {
  return isObject(value)
    && hasExactKeys(value, ["schema", "root_run_id", "selected_run_id", "runs", "observations"])
    && value.schema === "sema.debug.observation-graph/v1"
    && isSafeLabel(value.root_run_id, 512)
    && isSafeLabel(value.selected_run_id, 512)
    && Array.isArray(value.runs)
    && value.runs.length >= 1
    && value.runs.length <= 64
    && value.runs.every(isObservationGraphRun)
    && Array.isArray(value.observations)
    && value.observations.length <= OBSERVATION_LIMIT
    && value.observations.every(isObservation);
}

export function advanceObservationCursor(previous: number, page: ObservationPage): number {
  if (page.next_after < previous || (page.has_more && page.next_after === previous)) {
    throw new Error("typed observation raw cursor did not make bounded pagination progress");
  }
  return Math.max(previous, page.next_after);
}

export function projectObservationGraph(
  observations: ObservationV1[],
  externalRoot?: string,
): ObservationGraph {
  const nodes = new Map<string, ObservationGraph["nodes"][number]>();
  const edges = [] as ObservationGraph["edges"];
  const edgeKeys = new Set<string>();
  if (externalRoot) {
    nodes.set(externalRoot, {
      type: "node",
      node_id: externalRoot,
      node_kind: "agent",
      title: "parent process join",
      parent_id: null,
      role: "external",
      attempt: 1,
      status: "complete",
      reason: "",
    });
  }
  for (const observation of observations) {
    const record = observation.record;
    if (record.type === "node") {
      if (nodes.has(record.node_id)) throw new Error(`duplicate observation node ${record.node_id}`);
      nodes.set(record.node_id, { ...record, status: "pending", reason: "" });
    } else if (record.type === "edge") {
      const key = `${record.from}\u0000${record.to}\u0000${record.edge_kind}`;
      if (edgeKeys.has(key)) throw new Error(`duplicate observation edge ${record.from} -> ${record.to}`);
      edgeKeys.add(key);
      edges.push(record);
    } else if (record.type !== "gap" && "node_id" in record) {
      const node = nodes.get(record.node_id);
      if (!node) throw new Error(`observation record references undeclared node ${record.node_id}`);
      if (record.type === "status") {
        node.status = record.status;
        node.reason = record.reason;
      }
    }
  }
  for (const node of nodes.values()) {
    if (node.parent_id && !nodes.has(node.parent_id)) throw new Error(`observation node ${node.node_id} has undeclared parent ${node.parent_id}`);
    if (node.parent_id === node.node_id) throw new Error(`observation node ${node.node_id} is its own parent`);
  }
  for (const edge of edges) {
    if (!nodes.has(edge.from) || !nodes.has(edge.to)) throw new Error(`observation edge ${edge.from} -> ${edge.to} is dangling`);
    if (edge.from === edge.to) throw new Error(`observation edge ${edge.from} is a self-cycle`);
  }
  const adjacency = new Map<string, Set<string>>([...nodes.keys()].map((id) => [id, new Set()]));
  const indegree = new Map<string, number>([...nodes.keys()].map((id) => [id, 0]));
  const addArc = (from: string, to: string): void => {
    const targets = adjacency.get(from)!;
    if (targets.has(to)) return;
    targets.add(to);
    indegree.set(to, indegree.get(to)! + 1);
  };
  for (const node of nodes.values()) {
    if (node.parent_id) addArc(node.parent_id, node.node_id);
  }
  for (const edge of edges) addArc(edge.from, edge.to);
  const ready = [...indegree].filter(([, degree]) => degree === 0).map(([id]) => id);
  let visited = 0;
  for (let index = 0; index < ready.length; index += 1) {
    const node = ready[index]!;
    visited += 1;
    for (const target of adjacency.get(node)!) {
      const remaining = indegree.get(target)! - 1;
      indegree.set(target, remaining);
      if (remaining === 0) ready.push(target);
    }
  }
  if (visited !== nodes.size) throw new Error("observation topology contains a cycle");
  return { nodes: [...nodes.values()], edges };
}

export function projectObservationSpans(observations: ObservationV1[]): ObservationSpan[] {
  const nodeIds = new Set(observations.filter((item) => item.record.type === "node").map((item) => (item.record as Extract<ObservationRecord, { type: "node" }>).node_id));
  const spans = new Map<string, ObservationSpan>();
  for (const observation of observations) {
    const record = observation.record;
    if (record.type !== "span") continue;
    if (!nodeIds.has(record.node_id)) throw new Error(`span ${record.span_id} references undeclared node ${record.node_id}`);
    if (record.phase === "start") {
      if (spans.has(record.span_id)) throw new Error(`duplicate span start ${record.span_id}`);
      spans.set(record.span_id, {
        span_id: record.span_id,
        run_id: observation.run_id,
        node_id: record.node_id,
        start_ns: record.monotonic_ns,
        end_ns: null,
      });
    } else {
      const span = spans.get(record.span_id);
      if (!span
        || span.run_id !== observation.run_id
        || span.node_id !== record.node_id
        || span.end_ns !== null
        || record.monotonic_ns < span.start_ns) {
        throw new Error(`orphan or invalid span end ${record.span_id}`);
      }
      span.end_ns = record.monotonic_ns;
    }
  }
  return [...spans.values()];
}

export function snapObservationCursor(
  observations: ObservationV1[],
  requested: number,
): number {
  if (!Number.isSafeInteger(requested) || requested < 0) {
    throw new Error("observation replay cursor must be a nonnegative exact integer");
  }
  let previous = 0;
  for (const observation of observations) {
    if (observation.cursor <= previous) {
      throw new Error("observation replay cursors are not strictly increasing");
    }
    previous = observation.cursor;
  }
  let low = 0;
  let high = observations.length;
  while (low < high) {
    const middle = low + Math.floor((high - low) / 2);
    if (observations[middle]!.cursor <= requested) low = middle + 1;
    else high = middle;
  }
  return low === 0 ? 0 : observations[low - 1]!.cursor;
}

export function observationsAtCursor(
  observations: ObservationV1[],
  requested: number,
): ObservationV1[] {
  const cursor = snapObservationCursor(observations, requested);
  return observations.filter((observation) => observation.cursor <= cursor);
}

function checkedNanosecondSum(left: number, right: number): number {
  const sum = left + right;
  if (!Number.isSafeInteger(sum)) throw new Error("observation duration exceeds the exact integer range");
  return sum;
}

export function projectCriticalPath(
  observations: ObservationV1[],
  externalRoot?: string,
): CriticalPathProjection {
  const graph = projectObservationGraph(observations, externalRoot);
  if (!graph.nodes.length) return { node_ids: [], duration_ns: 0, closed_spans: 0, complete: true };
  const spans = projectObservationSpans(observations);
  const durationByNode = new Map(graph.nodes.map((node) => [node.node_id, 0]));
  const closedByNode = new Map<string, number>();
  const incompleteNodes = new Set<string>();
  for (const span of spans) {
    if (span.end_ns === null) {
      incompleteNodes.add(span.node_id);
      continue;
    }
    const duration = span.end_ns - span.start_ns;
    durationByNode.set(
      span.node_id,
      checkedNanosecondSum(durationByNode.get(span.node_id) ?? 0, duration),
    );
    closedByNode.set(span.node_id, (closedByNode.get(span.node_id) ?? 0) + 1);
  }

  const adjacency = new Map(graph.nodes.map((node) => [node.node_id, new Set<string>()]));
  const indegree = new Map(graph.nodes.map((node) => [node.node_id, 0]));
  const addArc = (from: string, to: string): void => {
    const targets = adjacency.get(from)!;
    if (targets.has(to)) return;
    targets.add(to);
    indegree.set(to, indegree.get(to)! + 1);
  };
  for (const node of graph.nodes) if (node.parent_id) addArc(node.parent_id, node.node_id);
  for (const edge of graph.edges) addArc(edge.from, edge.to);
  const ready = [...indegree].filter(([, degree]) => degree === 0).map(([nodeId]) => nodeId);
  const distance = new Map(graph.nodes.map((node) => [
    node.node_id,
    indegree.get(node.node_id) === 0
      ? durationByNode.get(node.node_id) ?? 0
      : Number.NEGATIVE_INFINITY,
  ]));
  const predecessor = new Map<string, string>();
  for (let index = 0; index < ready.length; index += 1) {
    const nodeId = ready[index]!;
    for (const target of adjacency.get(nodeId)!) {
      const candidate = checkedNanosecondSum(distance.get(nodeId)!, durationByNode.get(target) ?? 0);
      if (candidate > distance.get(target)!) {
        distance.set(target, candidate);
        predecessor.set(target, nodeId);
      }
      const remaining = indegree.get(target)! - 1;
      indegree.set(target, remaining);
      if (remaining === 0) ready.push(target);
    }
  }
  let terminal = graph.nodes[0]!.node_id;
  for (const node of graph.nodes.slice(1)) {
    if (distance.get(node.node_id)! > distance.get(terminal)!) terminal = node.node_id;
  }
  const nodeIds = [terminal];
  while (predecessor.has(nodeIds[0]!)) nodeIds.unshift(predecessor.get(nodeIds[0]!)!);
  return {
    node_ids: nodeIds,
    duration_ns: distance.get(terminal)!,
    closed_spans: nodeIds.reduce((total, nodeId) => total + (closedByNode.get(nodeId) ?? 0), 0),
    complete: nodeIds.every((nodeId) => !incompleteNodes.has(nodeId)),
  };
}

export function projectFlameLanes(
  observations: ObservationV1[],
  externalRoot?: string,
): FlameLane[] {
  const graph = projectObservationGraph(observations, externalRoot);
  const nodes = new Map(graph.nodes.map((node) => [node.node_id, node]));
  const critical = new Set(projectCriticalPath(observations, externalRoot).node_ids);
  const depth = (nodeId: string): number => {
    let current = nodes.get(nodeId);
    let value = 0;
    while (current?.parent_id) {
      value += 1;
      current = nodes.get(current.parent_id);
    }
    return value;
  };
  return projectObservationSpans(observations)
    .flatMap((span) => {
      if (span.end_ns === null) return [];
      const node = nodes.get(span.node_id);
      if (!node) throw new Error(`span ${span.span_id} references undeclared node ${span.node_id}`);
      return [{
        ...span,
        end_ns: span.end_ns,
        duration_ns: span.end_ns - span.start_ns,
        node_kind: node.node_kind,
        attempt: node.attempt,
        depth: depth(node.node_id),
        critical: critical.has(node.node_id),
      }];
    })
    .sort((left, right) =>
      left.run_id.localeCompare(right.run_id)
      || left.start_ns - right.start_ns
      || left.node_id.localeCompare(right.node_id));
}

export function projectOperationalHealth(
  observations: ObservationV1[],
  externalRoot?: string,
): OperationalHealth {
  const graph = projectObservationGraph(observations, externalRoot);
  const proofIds = new Set(
    graph.nodes.filter((node) => node.node_kind === "proof").map((node) => node.node_id),
  );
  const artifacts = new Map<string, Set<string>>();
  const inputs = new Map<string, Set<string>>();
  const incompleteInputs = new Set<string>();
  const terminalStatuses = new Map<string, Set<ObservationStatus>>();
  let gapRecords = 0;
  let lostRecords = 0;
  for (const observation of observations) {
    const record = observation.record;
    if (record.type === "gap") {
      gapRecords += 1;
      lostRecords = checkedNanosecondSum(lostRecords, record.lost_records);
    } else if ("node_id" in record && proofIds.has(record.node_id)) {
      if (record.type === "artifact") {
        const values = artifacts.get(record.node_id) ?? new Set<string>();
        values.add(record.digest);
        artifacts.set(record.node_id, values);
      } else if (record.type === "input") {
        const values = inputs.get(record.node_id) ?? new Set<string>();
        values.add(record.digest);
        inputs.set(record.node_id, values);
        if (!record.complete) incompleteInputs.add(record.node_id);
      } else if (
        record.type === "status"
        && ["complete", "failed", "cancelled"].includes(record.status)
      ) {
        const values = terminalStatuses.get(record.node_id) ?? new Set<ObservationStatus>();
        values.add(record.status);
        terminalStatuses.set(record.node_id, values);
      }
    }
  }
  const proofDrift = new Set<string>();
  for (const nodeId of proofIds) {
    if (
      (artifacts.get(nodeId)?.size ?? 0) > 1
      || (inputs.get(nodeId)?.size ?? 0) > 1
      || (terminalStatuses.get(nodeId)?.size ?? 0) > 1
    ) proofDrift.add(nodeId);
  }
  const retryNodes = graph.nodes.filter((node) => node.node_kind === "retry" || node.attempt > 1);
  const proofNodes = graph.nodes.filter((node) => proofIds.has(node.node_id));
  return {
    retry_nodes: retryNodes.length,
    retry_failures: retryNodes.filter((node) => node.status === "failed" || node.status === "cancelled").length,
    max_attempt: Math.max(1, ...graph.nodes.map((node) => node.attempt)),
    proof_nodes: proofNodes.length,
    proof_failures: proofNodes.filter((node) => node.status === "failed" || node.status === "cancelled").length,
    proof_without_artifact: proofNodes.filter((node) =>
      node.status === "complete" && !(artifacts.get(node.node_id)?.size)).length,
    proof_incomplete_inputs: incompleteInputs.size,
    proof_drift_nodes: proofDrift.size,
    gap_records: gapRecords,
    lost_records_lower_bound: lostRecords,
  };
}

function projectObservationArtifactsForGraph(
  observations: ObservationV1[],
  graph: ObservationGraph,
): Map<string, string[]> {
  const nodeStatuses = new Map(graph.nodes.map((node) => [node.node_id, node.status]));
  const artifacts = new Map<string, string[]>();
  for (const observation of observations) {
    const record = observation.record;
    if (record.type !== "artifact") continue;
    const status = nodeStatuses.get(record.node_id);
    if (!status) throw new Error(`artifact references undeclared node ${record.node_id}`);
    if (status !== "complete") throw new Error(`artifact references node ${record.node_id} whose latest status is ${status}, not complete`);
    const payload = observation.payload;
    if (payload.policy !== "sha256_digest" || payload.algorithm !== "sha256" || payload.sha256 !== record.digest) {
      throw new Error(`artifact payload for node ${record.node_id} does not match its typed digest`);
    }
    const digests = artifacts.get(record.node_id) ?? [];
    digests.push(record.digest);
    artifacts.set(record.node_id, digests);
  }
  return artifacts;
}

function validateObservationDecisionsForGraph(
  observations: ObservationV1[],
  graph: ObservationGraph,
): void {
  const nodes = new Map(graph.nodes.map((node) => [node.node_id, node]));
  const nodeRecords = new Map<string, { index: number; observation: ObservationV1 }>();
  const statuses = new Map<string, Array<{ index: number; observation: ObservationV1 }>>();
  const decisions = new Map<string, Array<{ index: number; observation: ObservationV1 }>>();
  const spans = new Map<string, Array<{ index: number; observation: ObservationV1 }>>();
  const ownership = new Map<string, Array<{ index: number; observation: ObservationV1 }>>();
  observations.forEach((observation, index) => {
    const record = observation.record;
    if (record.type === "node") nodeRecords.set(record.node_id, { index, observation });
    if (record.type === "status") {
      const records = statuses.get(record.node_id) ?? [];
      records.push({ index, observation });
      statuses.set(record.node_id, records);
    }
    if (record.type === "decision") {
      const records = decisions.get(record.node_id) ?? [];
      records.push({ index, observation });
      decisions.set(record.node_id, records);
    }
    if (record.type === "span") {
      const records = spans.get(record.node_id) ?? [];
      records.push({ index, observation });
      spans.set(record.node_id, records);
    }
    if (record.type === "edge" && record.edge_kind === "ownership") {
      const records = ownership.get(record.to) ?? [];
      records.push({ index, observation });
      ownership.set(record.to, records);
    }
  });
  for (const node of graph.nodes) {
    if (node.node_kind !== "decision") continue;
    const parent = node.parent_id ? nodes.get(node.parent_id) : undefined;
    if (!parent || parent.node_kind !== "circuit") throw new Error(`decision node ${node.node_id} must have one circuit parent`);
    const declaration = nodeRecords.get(node.node_id)!;
    const parentDeclaration = nodeRecords.get(parent.node_id)!;
    const edges = ownership.get(node.node_id) ?? [];
    if (edges.length !== 1 || edges[0]!.observation.record.type !== "edge"
      || edges[0]!.observation.record.from !== parent.node_id) {
      throw new Error(`decision node ${node.node_id} must have exactly one circuit ownership edge`);
    }
    const statusRecords = statuses.get(node.node_id) ?? [];
    const decisionRecords = decisions.get(node.node_id) ?? [];
    const spanRecords = spans.get(node.node_id) ?? [];
    if (statusRecords.length !== 1) throw new Error(`decision node ${node.node_id} must have exactly one terminal status`);
    if (decisionRecords.length !== 1) throw new Error(`decision node ${node.node_id} must have exactly one decision record`);
    if (spanRecords.length !== 2
      || spanRecords[0]!.observation.record.type !== "span"
      || spanRecords[1]!.observation.record.type !== "span"
      || spanRecords[0]!.observation.record.phase !== "start"
      || spanRecords[1]!.observation.record.phase !== "end"
      || spanRecords[0]!.observation.record.span_id !== spanRecords[1]!.observation.record.span_id) {
      throw new Error(`decision node ${node.node_id} must have exactly one closed span`);
    }
    const status = statusRecords[0]!.observation.record;
    const decision = decisionRecords[0]!.observation.record;
    if (status.type !== "status" || decision.type !== "decision") throw new Error("decision coupling internal type mismatch");
    const expectedStatus = decisionFailed(decision.outcome) ? "failed" : "complete";
    if (status.status !== expectedStatus || node.status !== expectedStatus) {
      throw new Error(`decision node ${node.node_id} terminal status differs from its outcome`);
    }
    const expectedTitle = decisionTitle(decision.outcome);
    const expectedReason = expectedStatus === "failed" ? "decision evaluation did not complete" : "";
    if (node.title !== expectedTitle || node.role !== null || node.attempt !== 1 || status.reason !== expectedReason) {
      throw new Error(`decision node ${node.node_id} metadata differs from its canonical outcome`);
    }
    const batch = [declaration, edges[0]!, spanRecords[0]!, statusRecords[0]!, decisionRecords[0]!, spanRecords[1]!];
    if (batch.some((item, offset) => item.index !== declaration.index + offset)) {
      throw new Error(`decision node ${node.node_id} records are not one contiguous canonical batch`);
    }
    const circuitId = declaration.observation.circuit_id;
    if (parentDeclaration.observation.circuit_id !== circuitId
      || batch.some((item) => item.observation.circuit_id !== circuitId)) {
      throw new Error(`decision node ${node.node_id} has inconsistent circuit identity`);
    }
    if (batch.some((item) => item.observation.payload.policy !== "none"
      || item.observation.payload.algorithm !== "none"
      || item.observation.payload.sha256 !== null)) {
      throw new Error(`decision node ${node.node_id} must use the none payload policy`);
    }
    if (batch.some((item) => item.observation.source_id !== declaration.observation.source_id
      || item.observation.ast_node_id !== declaration.observation.ast_node_id)) {
      throw new Error(`decision node ${node.node_id} has inconsistent source identity`);
    }
  }
  for (const nodeId of decisions.keys()) {
    if (nodes.get(nodeId)?.node_kind !== "decision") throw new Error(`decision references node ${nodeId} whose kind is not decision`);
  }
}

export function projectObservationArtifacts(
  observations: ObservationV1[],
  externalRoot?: string,
): Map<string, string[]> {
  return projectObservationArtifactsForGraph(
    observations,
    projectObservationGraph(observations, externalRoot),
  );
}

export function validateObservationCandidate(
  current: ObservationV1[],
  incoming: ObservationV1[],
  expectedRunId: string | undefined,
  maxRecords = OBSERVATION_LIMIT,
  externalRoot?: string,
): ObservationV1[] {
  if (!expectedRunId) throw new Error("observation validation requires a manifest run identity");
  const candidate = [...current, ...incoming];
  if (candidate.length > maxRecords) throw new Error(`typed observation cap of ${maxRecords} records reached`);
  let cursor: number | undefined;
  for (const observation of candidate) {
    if (observation.run_id !== expectedRunId) throw new Error("observation run identity differs from the manifest");
    if (cursor !== undefined && observation.cursor !== cursor + 1) throw new Error("typed observation cursor is not contiguous");
    cursor = observation.cursor;
  }
  const graph = projectObservationGraph(candidate, externalRoot);
  projectObservationSpans(candidate);
  validateObservationDecisionsForGraph(candidate, graph);
  projectObservationArtifactsForGraph(candidate, graph);
  return candidate;
}

export interface ObservationValidationResult {
  accepted: ObservationV1[];
  pending: ObservationV1[];
}

function isDecisionBatchPrefix(accepted: ObservationV1[], pending: ObservationV1[]): boolean {
  if (pending.length < 1 || pending.length > 5) return false;
  const nodeObservation = pending[0]!;
  const node = nodeObservation.record;
  if (node.type !== "node" || node.node_kind !== "decision" || node.parent_id === null) return false;
  const parent = accepted.find((item) => item.record.type === "node" && item.record.node_id === node.parent_id);
  if (!parent || parent.record.type !== "node" || parent.record.node_kind !== "circuit"
    || parent.circuit_id !== nodeObservation.circuit_id) return false;
  if (pending.some((item, index) => item.cursor !== nodeObservation.cursor + index)) return false;
  if (pending.some((item) => item.circuit_id !== nodeObservation.circuit_id
    || item.payload.policy !== "none" || item.payload.algorithm !== "none" || item.payload.sha256 !== null
    || item.source_id !== nodeObservation.source_id || item.ast_node_id !== nodeObservation.ast_node_id)) return false;
  if (pending.length >= 2) {
    const edge = pending[1]!.record;
    if (edge.type !== "edge" || edge.edge_kind !== "ownership"
      || edge.from !== node.parent_id || edge.to !== node.node_id) return false;
  }
  let spanId = "";
  if (pending.length >= 3) {
    const span = pending[2]!.record;
    if (span.type !== "span" || span.phase !== "start" || span.node_id !== node.node_id) return false;
    spanId = span.span_id;
  }
  let status: ObservationStatus | undefined;
  if (pending.length >= 4) {
    const record = pending[3]!.record;
    if (record.type !== "status" || record.node_id !== node.node_id
      || (record.status !== "complete" && record.status !== "failed")) return false;
    status = record.status;
  }
  if (pending.length === 5) {
    const decision = pending[4]!.record;
    if (decision.type !== "decision" || decision.node_id !== node.node_id
      || status !== (decisionFailed(decision.outcome) ? "failed" : "complete")) return false;
  }
  return pending.length < 3 || spanId.length > 0;
}

export function validateObservationIncrement(
  current: ObservationV1[],
  pending: ObservationV1[],
  incoming: ObservationV1[],
  expectedRunId: string | undefined,
  allowIncompleteTail: boolean,
  maxRecords = OBSERVATION_LIMIT,
  externalRoot?: string,
): ObservationValidationResult {
  if (!expectedRunId) throw new Error("observation validation requires a manifest run identity");
  const staged = [...pending, ...incoming];
  const candidate = [...current, ...staged];
  if (candidate.length > maxRecords) throw new Error(`typed observation cap of ${maxRecords} records reached`);
  let cursor: number | undefined;
  for (const observation of candidate) {
    if (observation.run_id !== expectedRunId) throw new Error("observation run identity differs from the manifest");
    if (cursor !== undefined && observation.cursor !== cursor + 1) throw new Error("typed observation cursor is not contiguous");
    cursor = observation.cursor;
  }
  try {
    return {
      accepted: validateObservationCandidate(
        current,
        staged,
        expectedRunId,
        maxRecords,
        externalRoot,
      ),
      pending: [],
    };
  } catch (error) {
    if (!allowIncompleteTail) throw error;
    const firstSplit = Math.max(0, staged.length - 5);
    for (let split = firstSplit; split < staged.length; split += 1) {
      let accepted: ObservationV1[];
      try {
        accepted = validateObservationCandidate(
          current,
          staged.slice(0, split),
          expectedRunId,
          maxRecords,
          externalRoot,
        );
      } catch {
        continue;
      }
      const tail = staged.slice(split);
      if (isDecisionBatchPrefix(accepted, tail)) return { accepted, pending: tail };
    }
    throw error;
  }
}

export interface ObservationLifecycleTransition extends ObservationValidationResult {
  terminalReady: boolean;
}

export function validateObservationTransition(
  current: ObservationV1[],
  pending: ObservationV1[],
  incoming: ObservationV1[],
  expectedRunId: string | undefined,
  pageHasMore: boolean,
  lifecycleState: RunLifecycle["state"] | undefined,
  maxRecords = OBSERVATION_LIMIT,
  externalRoot?: string,
): ObservationLifecycleTransition {
  const next = validateObservationIncrement(
    current,
    pending,
    incoming,
    expectedRunId,
    pageHasMore || lifecycleState === "unsealed",
    maxRecords,
    externalRoot,
  );
  return {
    ...next,
    terminalReady: lifecycleState === "terminal" && !pageHasMore && next.pending.length === 0,
  };
}

export function validateObservationGraphSnapshot(
  value: unknown,
  manifestRunId: string | undefined,
): ObservationGraphSnapshot {
  if (!manifestRunId || !isObservationGraphSnapshot(value)) {
    throw new Error("server returned an invalid merged observation graph");
  }
  if (value.selected_run_id !== manifestRunId
    || value.runs[0]?.run_id !== value.root_run_id) {
    throw new Error("merged observation graph identity differs from the selected manifest");
  }
  const runIndex = new Map<string, number>();
  value.runs.forEach((run, index) => {
    if (runIndex.has(run.run_id)) throw new Error(`duplicate merged observation run ${run.run_id}`);
    runIndex.set(run.run_id, index);
    if (run.parent_linkage) {
      const parentIndex = runIndex.get(run.parent_linkage.run_id);
      if (parentIndex === undefined || parentIndex >= index) {
        throw new Error(`merged observation run ${run.run_id} precedes its parent`);
      }
    }
  });
  if (!runIndex.has(value.selected_run_id)) {
    throw new Error("merged observation graph omits the selected run");
  }
  const cursorByRun = new Map<string, number>();
  for (const observation of value.observations) {
    if (!runIndex.has(observation.run_id)) {
      throw new Error(`merged observation record names unknown run ${observation.run_id}`);
    }
    const expected = (cursorByRun.get(observation.run_id) ?? 0) + 1;
    if (observation.cursor !== expected) {
      throw new Error(`merged observation cursor for ${observation.run_id} is not contiguous`);
    }
    cursorByRun.set(observation.run_id, observation.cursor);
  }
  const graph = projectObservationGraph(value.observations);
  projectObservationSpans(value.observations);
  validateObservationDecisionsForGraph(value.observations, graph);
  projectObservationArtifactsForGraph(value.observations, graph);
  const declarations = new Map<string, ObservationV1>();
  for (const observation of value.observations) {
    if (observation.record.type === "node") {
      declarations.set(observation.record.node_id, observation);
    }
  }
  for (const run of value.runs) {
    if (!run.parent_linkage) continue;
    const declaration = declarations.get(run.parent_linkage.node_id);
    if (!declaration
      || declaration.run_id !== run.parent_linkage.run_id
      || declaration.circuit_id !== run.parent_linkage.circuit_id) {
      throw new Error(`merged observation linkage for ${run.run_id} is unresolved`);
    }
  }
  return value;
}

export function isRunLifecycle(value: unknown): value is RunLifecycle {
  if (!isObject(value) || value.schema !== "sema.debug.lifecycle/v1") return false;
  if (value.state === "unsealed") {
    return value.evidence === "partial_prefix_only"
      && isJournalLevel(value.journal_level)
      && value.replayable === false
      && Object.keys(value).length === 5;
  }
  if (value.state !== "terminal") return false;
  if (value.evidence !== "sealed_complete"
    || !isSafeLabel(value.status, 32)
    || !isJournalLevel(value.journal_level)
    || typeof value.replayable !== "boolean"
    || Object.keys(value).length !== 8
  ) return false;
  const detailed = value.journal_level === "standard" || value.journal_level === "audit";
  return detailed
    ? value.replayable === true && isSafeLabel(value.outcome, 512) && isSafeLabel(value.finished_at, 128)
    : value.replayable === false && value.status === "unrecorded" && value.outcome === null && value.finished_at === null;
}

function isJournalLevel(value: unknown): value is JournalLevel {
  return value === "off" || value === "minimal" || value === "standard" || value === "audit";
}

export function acceptIntegrity(
  previous: IntegrityState | null,
  next: IntegrityState,
): IntegrityState {
  if (!isIntegrityState(next)) throw new Error("server omitted or malformed journal integrity state");
  if (previous
    && (previous.manifest !== next.manifest
      || previous.sequence !== next.sequence
      || previous.chain !== next.chain)) {
    throw new Error("journal integrity state changed across pagination");
  }
  return next;
}

export function deriveRunInsights(events: JournalEvent[]): RunInsights {
  const gaps = events.slice(1).map((event, index) => Math.max(0, event.ts - events[index].ts));
  const orderedGaps = [...gaps].sort((left, right) => left - right);
  const duration = events.length > 1 ? Math.max(0, events.at(-1)!.ts - events[0].ts) : 0;
  const durations = events.map((event) => typeof event.duration_ns === "number"
    ? Math.max(0, event.duration_ns / 1e6)
    : 0);
  const kinds = events.map((event) => event.kind.toLowerCase());
  return {
    eventRate: duration ? events.length / duration : 0,
    p95GapMs: orderedGaps.length ? orderedGaps[Math.ceil(orderedGaps.length * 0.95) - 1] * 1_000 : 0,
    maxDurationMs: Math.max(0, ...durations),
    uniqueKinds: new Set(events.map((event) => event.kind)).size,
    transitions: Math.max(0, events.length - 1),
    policyEvents: events.filter((event, index) => kinds[index].includes("policy") || "verdict" in event || "capability" in event).length,
    budgetEvents: events.filter((event, index) => kinds[index].includes("budget") || "tokens" in event || "cost" in event).length,
    gapEvents: kinds.filter((kind) => kind.includes("gap") || kind.includes("drop") || kind.includes("truncat")).length,
  };
}

function parseResponseError(text: string): Error | null {
  let value: unknown;
  try {
    value = JSON.parse(text) as unknown;
  } catch {
    return null;
  }
  if (!isObject(value) || !hasExactKeys(value, ["error"]) || !isObject(value.error)
    || !hasExactKeys(value.error, ["kind", "message"])
    || !isSafeLabel(value.error.kind, 64)
    || !isSafeLabel(value.error.message, 2_048)) return null;
  return value.error.kind.startsWith("source.")
    ? new SourceRequestError(value.error.kind, value.error.message)
    : new Error(`${value.error.kind}: ${value.error.message}`);
}

function parseContentLength(value: string | null, maximumBytes: number): void {
  if (value === null) return;
  require(value.length > 0 && [...value].every((character) => character >= "0" && character <= "9"), "server returned an invalid Content-Length");
  const bytes = Number(value);
  require(isBoundedInteger(bytes, maximumBytes), `server response exceeds the ${maximumBytes}-byte client limit`);
}

async function getText(path: string, maximumBytes: number): Promise<string> {
  const response = await fetch(path, { cache: "no-store", credentials: "same-origin" });
  parseContentLength(response.headers.get("content-length"), maximumBytes);
  const chunks = [] as Uint8Array[];
  let totalBytes = 0;
  if (response.body) {
    const reader = response.body.getReader();
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      totalBytes += value.byteLength;
      if (totalBytes > maximumBytes) {
        await reader.cancel();
        throw new Error(`server response exceeds the ${maximumBytes}-byte client limit`);
      }
      chunks.push(value);
    }
  }
  const bytes = new Uint8Array(totalBytes);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  let text: string;
  try {
    text = DECODER.decode(bytes);
  } catch {
    throw new Error("server response is not valid UTF-8");
  }
  if (!response.ok) throw parseResponseError(text) ?? new Error(`${response.status} ${response.statusText}`);
  return text;
}

function parseJson(text: string, label: string): unknown {
  try {
    return JSON.parse(text) as unknown;
  } catch {
    throw new Error(`${label} is not valid JSON`);
  }
}

async function getJson(path: string, maximumBytes: number): Promise<unknown> {
  return parseJson(await getText(path, maximumBytes), "server response");
}

function setConnection(label: string, mode: "ok" | "error" | "pending"): void {
  element("live-label").textContent = label;
  const dot = element("live-dot");
  dot.className = mode === "pending" ? "" : mode;
}

function setIntegrity(label: string, mode: "ok" | "error" | "pending"): void {
  const badge = element("integrity-badge");
  badge.textContent = label;
  badge.className = `integrity-badge ${mode}`;
}

function renderLifecycle(lifecycle: RunLifecycle): void {
  if (lifecycle.state === "terminal") {
    if (observationsRejected !== null) {
      setIntegrity("Typed observations rejected fail-closed", "error");
      setConnection("Observation validation failed", "error");
      return;
    }
    if (!state.observationTerminalReady) {
      setIntegrity("Observation batch incomplete · seal presentation deferred", "pending");
      setConnection("Finalizing observations", "pending");
      return;
    }
    if (lifecycle.replayable) {
      setIntegrity(`Terminal seal verified · ${lifecycle.status}`, "ok");
      setConnection("Post-mortem", "ok");
    } else {
      setIntegrity(`Terminal seal verified · replay unavailable (${lifecycle.journal_level})`, "pending");
      setConnection("Sealed without replay evidence", "pending");
    }
    return;
  }
  setIntegrity("Unsealed run · verified prefix only", "pending");
  setConnection("Live or interrupted", "pending");
}

async function refreshLifecycle(): Promise<void> {
  const value = await getJson("api/lifecycle", 8 * 1024);
  if (!isRunLifecycle(value)) throw new Error("server returned an invalid run lifecycle");
  state.lifecycle = value;
}

let noticeTimer = 0;
function notice(message: string): void {
  const node = element("notice");
  node.textContent = message;
  node.classList.add("show");
  window.clearTimeout(noticeTimer);
  noticeTimer = window.setTimeout(() => node.classList.remove("show"), 5_000);
}

function shortId(value: string): string {
  return value.length > 30 ? `${value.slice(0, 14)}…${value.slice(-11)}` : value;
}

function observationView(): { observations: ObservationV1[]; externalRoot?: string } {
  if (state.timeTravelCursor !== null) {
    return {
      observations: observationsAtCursor(state.observations, state.timeTravelCursor),
      externalRoot: state.observationParentLinkage?.node_id,
    };
  }
  return state.observationGraphLoaded
    ? { observations: state.mergedObservations }
    : {
      observations: state.observations,
      externalRoot: state.observationParentLinkage?.node_id,
    };
}

function renderManifest(manifest: RunManifest): void {
  element("project-name").textContent = manifest.project;
  element("run-subtitle").textContent = `${manifest.run_id} · started ${manifest.started_at}`;
  setIntegrity("SHA-256 required · awaiting verified page", "pending");
  const hierarchy = element("run-hierarchy");
  hierarchy.replaceChildren();
  if (manifest.parent_run_id) {
    const parent = textNode("div", "", "run-node");
    parent.append(textNode("span", "Parent run"), textNode("strong", shortId(manifest.parent_run_id)));
    hierarchy.append(parent);
  }
  const current = textNode("div", "", "run-node current");
  current.append(textNode("span", manifest.parent_run_id ? "Child run" : "Root run"), textNode("strong", shortId(manifest.run_id)));
  hierarchy.append(current);
  renderObservationLinkage();

  const facts = element("manifest-facts");
  facts.replaceChildren();
  const values: Array<[string, string]> = [
    ["Schema", manifest.schema],
    ["Events", manifest.event_schema],
    ["Integrity", manifest.integrity.schema],
    ["Journal", manifest.journal_path],
    ["Sources", manifest.source_snapshot ? manifest.source_snapshot.schema : "Unavailable for this run"],
    ["Attach", "Loopback token · read-only"],
  ];
  const provenance = manifest.execution_provenance;
  if (provenance) {
    values.push(
      ["Execution", `${provenance.runtime_implementation} ${provenance.runtime_version}`],
      ["Capture", "after persistent patches · before module top-level"],
      ["Source set", `SHA-256 ${shortId(provenance.source_set.sha256)}`],
      ["Declaration AST", `${provenance.declaration_ast.node_count} pinned nodes · ${shortId(provenance.declaration_ast.sha256)}`],
      ["Full AST", `${provenance.base_ast.availability} → ${provenance.effective_ast.availability}`],
      ["Patches", `${provenance.patch_lineage.availability} · ${provenance.patch_lineage.count} active · ${provenance.patch_lineage.mutable_after_publication ? "mutable" : "fixed"}`],
      ["Stdlib", `${provenance.stdlib.embedded_module_ids.length} canonical · ${provenance.stdlib.shadowed_module_ids.length} shadowed`],
    );
  }
  if (manifest.track_id) values.push(["Track", manifest.track_id]);
  for (const [key, value] of values) facts.append(textNode("dt", key), textNode("dd", value));
}

function eventIsError(event: JournalEvent): boolean {
  const kind = event.kind.toLowerCase();
  const outcome = String(event.outcome ?? "").toLowerCase();
  return kind.includes("error") || kind.includes("fail") || kind.includes("violation") || ["error", "failed", "failure"].includes(outcome);
}

function eventIsEffect(event: JournalEvent): boolean {
  return event.kind.startsWith("effect") || "effect" in event || "capability" in event;
}

function eventIsDecision(event: JournalEvent): boolean {
  return event.kind === "decision" || "decision" in event;
}

function accept(events: JournalEvent[]): void {
  for (const event of events) {
    state.total += 1;
    state.errors += Number(eventIsError(event));
    state.effects += Number(eventIsEffect(event));
    state.decisions += Number(eventIsDecision(event));
    state.firstTs = Math.min(state.firstTs, event.ts);
    state.lastTs = Math.max(state.lastTs, event.ts);
    state.events.push(event);
    const eventSize = JSON.stringify(event).length * 2;
    state.eventSizes.push(eventSize);
    state.retainedBytes += eventSize;
  }
  let dropCount = Math.max(0, state.events.length - RETAIN_LIMIT);
  for (let index = 0; index < dropCount; index += 1) state.retainedBytes -= state.eventSizes[index];
  while (state.retainedBytes > RETAIN_BYTES && dropCount < state.events.length - 1) {
    state.retainedBytes -= state.eventSizes[dropCount];
    dropCount += 1;
  }
  if (dropCount) {
    state.events.splice(0, dropCount);
    state.eventSizes.splice(0, dropCount);
    state.dropped += dropCount;
  }
}

function navigateObservation(observation: ObservationV1 | undefined): void {
  if (!observation || !sourceState.index || !observationNodeLinkIsValid(observation, sourceState.index)) {
    notice("This typed observation has no validated immutable source/AST link.");
    return;
  }
  void loadSource(observation.source_id!, observation.ast_node_id!);
}

// The page linkage is manifest-pinned server-side: it must agree with the
// loaded manifest's parent run and stay identical across pages. A root page
// locks the explicit `null` so a later forged linkage is also a drift.
export function validateObservationParentLinkage(
  previous: ObservationParentLinkage | null | undefined,
  linkage: ObservationParentLinkage | null,
  manifestParentRunId: string | undefined,
): ObservationParentLinkage | null {
  if (linkage !== null && manifestParentRunId !== linkage.run_id) {
    throw new Error("observation page parent linkage contradicts the run manifest");
  }
  if (previous === undefined) return linkage;
  const identical = previous === null || linkage === null
    ? previous === linkage
    : previous.run_id === linkage.run_id && previous.circuit_id === linkage.circuit_id && previous.node_id === linkage.node_id;
  if (!identical) throw new Error("observation parent linkage drifted between pages");
  return previous;
}

function renderObservationLinkage(): void {
  const hierarchy = element("run-hierarchy");
  hierarchy.querySelector(".observation-linkage")?.remove();
  const linkage = state.observationParentLinkage;
  if (!linkage) return;
  const join = textNode("div", "", "run-node observation-linkage");
  join.append(
    textNode("span", "Parent join node"),
    textNode("strong", `${shortId(linkage.circuit_id)} · ${shortId(linkage.node_id)}`),
  );
  hierarchy.append(join);
}

let observationsRejected: string | null = null;

async function refreshObservations(): Promise<void> {
  if (observationsRejected !== null) return;
  const value = await getJson(`api/observations?after=${state.observationCursor}&limit=${PAGE_LIMIT}`, PAGE_BYTES);
  try {
    if (!isObservationPage(value)) throw new Error("server returned an invalid observation page");
    const parentLinkage = validateObservationParentLinkage(
      state.observationParentLinkage,
      value.parent_linkage,
      state.manifest?.parent_run_id,
    );
    const integrity = acceptIntegrity(state.integrity, value.integrity);
    const observations = validateObservationTransition(
      state.observations,
      state.observationPending,
      value.observations,
      state.manifest?.run_id,
      value.has_more,
      state.lifecycle?.state,
      OBSERVATION_LIMIT,
      parentLinkage?.node_id,
    );
    const cursor = advanceObservationCursor(state.observationCursor, value);
    const linkageChanged = parentLinkage !== state.observationParentLinkage;
    state.integrity = integrity;
    state.observations = observations.accepted;
    state.observationPending = observations.pending;
    state.observationTerminalReady = observations.terminalReady;
    state.observationCursor = cursor;
    state.observationParentLinkage = parentLinkage;
    if (linkageChanged) renderObservationLinkage();
    if (value.scan_truncated || value.page_truncated) {
      notice("Typed observation pagination reached a bounded server page; polling will resume from its journal cursor.");
    }
  } catch (error) {
    observationsRejected = error instanceof Error ? error.message : String(error);
  }
}

let observationGraphRejected: string | null = null;
let observationGraphRefreshedAt = 0;

async function refreshObservationGraph(): Promise<void> {
  if (observationGraphRejected !== null || Date.now() - observationGraphRefreshedAt < 2_000) return;
  try {
    const snapshot = validateObservationGraphSnapshot(
      await getJson("api/observation-graph", PAGE_BYTES),
      state.manifest?.run_id,
    );
    state.mergedObservations = snapshot.observations;
    state.observationGraphRuns = snapshot.runs;
    state.observationGraphLoaded = true;
    observationGraphRefreshedAt = Date.now();
  } catch (error) {
    observationGraphRejected = error instanceof Error ? error.message : String(error);
  }
}


function formatDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return "0 ms";
  if (seconds < 1) return `${Math.round(seconds * 1_000)} ms`;
  if (seconds < 60) return `${seconds.toFixed(seconds < 10 ? 2 : 1)} s`;
  return `${Math.floor(seconds / 60)}m ${(seconds % 60).toFixed(0)}s`;
}

function renderStats(): void {
  element("stat-events").textContent = state.total.toLocaleString();
  element("stat-retained").textContent = `${state.events.length.toLocaleString()} · ${(state.retainedBytes / 1024 / 1024).toFixed(1)} MiB retained`;
  element("stat-errors").textContent = state.errors.toLocaleString();
  element("stat-effects").textContent = state.effects.toLocaleString();
  element("stat-decisions").textContent = state.decisions.toLocaleString();
  element("stat-duration").textContent = formatDuration(state.lastTs - state.firstTs);
  element("retention-note").textContent = state.dropped
    ? `Client cap reached · ${state.dropped.toLocaleString()} earlier events dropped · table renders ${TABLE_LIMIT}`
    : `Client retains ${RETAIN_LIMIT.toLocaleString()} events / 16 MiB estimated · table renders ${TABLE_LIMIT}`;
}

function renderFacts(id: string, rows: Array<[string, string]>): void {
  const target = element(id);
  target.replaceChildren();
  for (const [label, value] of rows) {
    const row = textNode("div", "", "insight-row");
    row.append(textNode("span", label), textNode("strong", value));
    target.append(row);
  }
}

function renderInsights(): void {
  const insight = deriveRunInsights(state.events);
  const policy = state.events.filter((event) => event.kind.includes("policy") || event.kind.includes("decision") || event.kind.includes("budget") || eventIsEffect(event)).at(-1);
  const restartBudgets = state.observations.flatMap((item) =>
    item.record.type === "budget" && item.record.resource === "restarts" ? [item.record] : []);
  const latestRestart = restartBudgets.at(-1);
  renderFacts("policy-facts", [
    ["Policy evidence", insight.policyEvents ? `${insight.policyEvents} retained` : "Unknown · not emitted"],
    ["Budget evidence", insight.budgetEvents ? `${insight.budgetEvents} retained` : "Unknown · not emitted"],
    ["Restart budget", latestRestart
      ? `${latestRestart.used}/${latestRestart.limit} used${restartBudgets.length > 1 ? ` · ${restartBudgets.length} scopes` : ""}`
      : "No supervise closure"],
    ["Effects", `${state.effects} observed`],
    ["Latest control", policy ? `#${policy.seq} ${policy.kind}` : "No control event retained"],
  ]);
  const typedGaps = state.observations.flatMap((item) => (item.record.type === "gap" ? [item.record] : []));
  const lostLowerBound = typedGaps.reduce((total, record) => total + record.lost_records, 0);
  renderFacts("evidence-facts", [
    ["Journal", state.integrity ? "SHA-256 verified" : "Verification pending"],
    ["Sequence", state.integrity ? "Contiguous" : "Unknown"],
    ["Gap events", String(insight.gapEvents)],
    ["Typed gaps", typedGaps.length ? `${typedGaps.length} · ≥${lostLowerBound} lost` : "None"],
    ["Error signals", String(state.errors)],
  ]);
  renderFacts("performance-facts", [
    ["Event rate", insight.eventRate ? `${insight.eventRate.toFixed(1)} / s` : "Insufficient span"],
    ["p95 event gap", `${insight.p95GapMs.toFixed(2)} ms`],
    ["Max duration", `${insight.maxDurationMs.toFixed(2)} ms`],
    ["Traversal", `${insight.uniqueKinds} kinds · ${insight.transitions} transitions`],
  ]);
  const sourceIndex = sourceState.index;
  const selectedSource = sourceIndex?.sources.find((source) => source.source_id === sourceState.selectedSourceId);
  renderFacts("source-facts", [
    ["Snapshot", sourceState.phase === "ready" ? "SHA-256 verified" : sourceState.phase.replaceAll("-", " ")],
    ["Modules", sourceIndex ? String(sourceIndex.source_count) : "Unavailable"],
    ["Declarations", sourceIndex ? String(sourceIndex.declaration_count) : "Unavailable"],
    ["Nested AST nodes", sourceIndex ? String(sourceIndex.ast_node_count) : "Unavailable"],
    ["Selected", selectedSource?.module_id ?? "No immutable source selected"],
  ]);
  const { observations, externalRoot } = observationView();
  const critical = projectCriticalPath(observations, externalRoot);
  const flames = projectFlameLanes(observations, externalRoot);
  const health = projectOperationalHealth(observations, externalRoot);
  renderFacts("execution-facts", [
    ["Critical path", critical.node_ids.length
      ? `${critical.node_ids.length} nodes · ${formatDuration(critical.duration_ns / 1_000_000_000)}`
      : "No typed work"],
    ["Path evidence", critical.complete
      ? `${critical.closed_spans} closed spans`
      : `Partial · ${critical.closed_spans} closed spans`],
    ["Flame lanes", flames.length ? `${flames.length} closed spans · depth ${Math.max(...flames.map((lane) => lane.depth))}` : "None"],
    ["Retry nodes", health.retry_nodes
      ? `${health.retry_nodes} · ${health.retry_failures} failed`
      : "None"],
    ["Maximum attempt", String(health.max_attempt)],
  ]);
  renderFacts("proof-facts", [
    ["Proof nodes", health.proof_nodes
      ? `${health.proof_nodes} · ${health.proof_failures} failed`
      : "None observed"],
    ["Without artifact", String(health.proof_without_artifact)],
    ["Incomplete inputs", String(health.proof_incomplete_inputs)],
    ["Trust drift", health.proof_drift_nodes ? `${health.proof_drift_nodes} node(s)` : "None"],
    ["Typed loss", health.gap_records
      ? `${health.gap_records} gaps · ≥${health.lost_records_lower_bound} records`
      : "None"],
  ]);
}

function selectedSourceSummary(): SourceSummary | undefined {
  return sourceState.index?.sources.find((source) => source.source_id === sourceState.selectedSourceId);
}

function formatBytes(bytes: number): string {
  return bytes < 1024 ? `${bytes} B` : bytes < 1024 * 1024 ? `${(bytes / 1024).toFixed(1)} KiB` : `${(bytes / 1024 / 1024).toFixed(2)} MiB`;
}

function sourcePhaseMessage(): string {
  if (sourceState.phase === "loading-index") return "Validating the immutable source index and its manifest SHA-256 pin…";
  if (sourceState.phase === "loading-source") return "Validating selected source bytes, digest, identity, and declaration spans…";
  if (sourceState.phase === "ready-index") return sourceState.index?.source_count
    ? "Immutable source index verified; loading the first module snapshot…"
    : "Immutable source index verified; this run contains no source modules.";
  if (sourceState.phase === "ready") return "Immutable index and selected source verified. No live project files are read.";
  if (sourceState.phase === "error") return sourceState.errorMessage || "Immutable source validation failed.";
  const manifest = state.manifest;
  return manifest ? sourceAvailability(manifest, sourceState.errorKind).message : "No immutable source snapshot is available.";
}

function renderSourceCode(summary: SourceSummary | undefined): void {
  const code = element<HTMLPreElement>("source-code");
  const sourceDocument = sourceState.document;
  code.replaceChildren();
  if (!summary || !sourceDocument || sourceDocument.source_id !== summary.source_id) {
    code.textContent = sourceState.phase === "loading-source" ? "Loading and verifying immutable source…" : "No verified source text is available.";
    return;
  }
  const selectedNode = summary.ast_nodes.find((node) => node.node_id === sourceState.selectedNodeId);
  const declaration = summary.declarations[sourceState.selectedDeclaration];
  const selected = selectedNode ?? declaration;
  if (!selected) {
    code.textContent = sourceDocument.source;
    return;
  }
  const units = byteSpanToCodeUnits(sourceDocument.source, selected.span);
  if (!units) {
    code.textContent = sourceDocument.source;
    return;
  }
  const [start, end] = units;
  const highlight = textNode("mark", sourceDocument.source.slice(start, end), "source-highlight");
  code.append(
    document.createTextNode(sourceDocument.source.slice(0, start)),
    highlight,
    document.createTextNode(sourceDocument.source.slice(end)),
  );
  window.requestAnimationFrame(() => highlight.scrollIntoView({ block: "center" }));
}

function selectDeclaration(index: number): void {
  const summary = selectedSourceSummary();
  if (!summary || !Number.isSafeInteger(index) || index < 0 || index >= summary.declarations.length || !sourceState.document) return;
  const buttons = element("declaration-list").children;
  buttons.item(sourceState.selectedDeclaration)?.classList.remove("selected");
  sourceState.selectedDeclaration = index;
  sourceState.selectedNodeId = "";
  buttons.item(index)?.classList.add("selected");
  const declaration = summary.declarations[index];
  element("source-code-meta").textContent = `${declaration.kind} ${declaration.name} · ${shortId(declaration.node_id)} · byte span ${declaration.span.start}–${declaration.span.end}`;
  renderSourceCode(summary);
}

function renderDeclarations(summary: SourceSummary | undefined): void {
  const target = element("declaration-list");
  target.replaceChildren();
  element("declaration-count-label").textContent = summary
    ? `${summary.declarations.length.toLocaleString()} top-level AST summaries`
    : "No module selected";
  if (!summary?.declarations.length) {
    target.append(textNode("p", "No top-level declarations were recorded for this module.", "source-empty"));
    return;
  }
  summary.declarations.forEach((declaration, index) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = `source-declaration${index === sourceState.selectedDeclaration ? " selected" : ""}`;
    button.disabled = sourceState.document?.source_id !== summary.source_id;
    button.append(
      textNode("span", declaration.kind, "declaration-kind"),
      textNode("strong", declaration.name),
      textNode("small", `${shortId(declaration.node_id)} · bytes ${declaration.span.start}–${declaration.span.end}`),
    );
    button.addEventListener("click", () => selectDeclaration(index));
    target.append(button);
  });
}

function renderSourceBrowser(): void {
  const index = sourceState.index;
  const summary = selectedSourceSummary();
  const status = element("source-status");
  const statusMode = sourceState.phase === "ready" || sourceState.phase === "ready-index"
    ? "ok"
    : sourceState.phase === "error" ? "error" : sourceState.phase === "unavailable" ? "unavailable" : "pending";
  status.className = `source-status ${statusMode}`;
  status.textContent = sourcePhaseMessage();
  element("source-browser").toggleAttribute("hidden", !index);
  const selector = element<HTMLSelectElement>("source-select");
  selector.disabled = !index?.sources.length;
  if (summary) selector.value = summary.source_id;
  if (!index) return;
  const pin = state.manifest?.source_snapshot;
  renderFacts("source-browser-facts", [
    ["Index SHA-256", pin?.sha256 ?? "Unavailable"],
    ["Modules", `${index.source_count.toLocaleString()} / ${SOURCE_COUNT_LIMIT.toLocaleString()} client cap`],
    ["Aggregate source", `${formatBytes(index.total_bytes)} / 8 MiB`],
    ["Nested AST nodes", `${index.ast_node_count.toLocaleString()} / ${AST_NODE_LIMIT.toLocaleString()} client cap`],
    ["Declaration AST", index.declaration_ast_sha256],
    ["Nested AST", index.ast_node_sha256],
    ["Selected module", summary?.module_id ?? "None"],
    ["Source ID", summary?.source_id ?? "None"],
    ["Source SHA-256", summary?.sha256 ?? "None"],
  ]);
  element("source-code-label").textContent = summary?.module_id ?? "No module selected";
  const node = summary?.ast_nodes.find((candidate) => candidate.node_id === sourceState.selectedNodeId);
  const declaration = summary?.declarations[sourceState.selectedDeclaration];
  element("source-code-meta").textContent = node
    ? `${node.kind} · ${shortId(node.node_id)} · byte span ${node.span.start}–${node.span.end}`
    : declaration
    ? `${declaration.kind} ${declaration.name} · ${shortId(declaration.node_id)} · byte span ${declaration.span.start}–${declaration.span.end}`
    : summary ? `${formatBytes(summary.bytes)} · immutable ${shortId(summary.source_id)}` : "";
  renderDeclarations(summary);
  renderSourceCode(summary);
}

function populateSourceSelector(index: SourceIndex): void {
  const selector = element<HTMLSelectElement>("source-select");
  const options = index.sources.map((source) => {
    const option = document.createElement("option");
    option.value = source.source_id;
    option.textContent = source.module_id;
    return option;
  });
  selector.replaceChildren(...options);
}

function setSourceFailure(error: unknown): void {
  sourceState.errorKind = error instanceof SourceRequestError ? error.kind : "source.validation";
  sourceState.errorMessage = (error instanceof Error ? error.message : "Immutable source validation failed.").slice(0, 2_048);
  sourceState.phase = sourceState.errorKind === "source.unavailable" ? "unavailable" : "error";
}

function refreshSourceUi(): void {
  renderSourceBrowser();
  renderInsights();
}

async function loadSource(sourceId: string, nodeId = ""): Promise<void> {
  const expected = sourceState.index?.sources.find((source) => source.source_id === sourceId);
  if (!expected) {
    setSourceFailure(new Error("Selected source id is absent from the validated index."));
    refreshSourceUi();
    return;
  }
  const request = ++sourceState.request;
  sourceState.phase = "loading-source";
  sourceState.selectedSourceId = expected.source_id;
  sourceState.selectedDeclaration = -1;
  sourceState.selectedNodeId = nodeId;
  sourceState.document = null;
  sourceState.errorKind = "";
  sourceState.errorMessage = "";
  refreshSourceUi();
  try {
    const text = await getText(`api/source?id=${encodeURIComponent(expected.source_id)}`, SOURCE_RESPONSE_BYTES);
    const sourceDocument = await acceptSourceDocument(parseJson(text, "source response"), expected);
    if (request !== sourceState.request || sourceState.selectedSourceId !== expected.source_id) return;
    sourceState.document = sourceDocument;
    sourceState.phase = "ready";
  } catch (error) {
    if (request !== sourceState.request) return;
    setSourceFailure(error);
  }
  refreshSourceUi();
}

async function loadSourceSnapshot(manifest: RunManifest): Promise<void> {
  const availability = sourceAvailability(manifest);
  if (availability.mode === "unavailable") {
    sourceState.phase = "unavailable";
    refreshSourceUi();
    return;
  }
  const request = ++sourceState.request;
  sourceState.phase = "loading-index";
  refreshSourceUi();
  try {
    const index = await acceptPinnedSourceIndex(await getText("api/sources", SOURCE_INDEX_BYTES), manifest);
    if (request !== sourceState.request) return;
    require(state.events.every((event) => eventNodeLinkIsValid(event, index)), "retained event links an AST node outside its pinned source");
    sourceState.index = index;
    sourceState.phase = "ready-index";
    populateSourceSelector(index);
    refreshSourceUi();
    if (index.sources.length) await loadSource(index.sources[0].source_id);
  } catch (error) {
    if (request !== sourceState.request) return;
    setSourceFailure(error);
    refreshSourceUi();
  }
}

function filteredEvents(): JournalEvent[] {
  const kind = element<HTMLSelectElement>("kind-filter").value;
  const query = element<HTMLInputElement>("search").value.trim().toLowerCase();
  return state.events.filter((event) => (!kind || event.kind === kind)
    && (!query || JSON.stringify(event).toLowerCase().includes(query)));
}

function updateKinds(): void {
  const select = element<HTMLSelectElement>("kind-filter");
  const selected = select.value;
  const kinds = [...new Set(state.events.map((event) => event.kind))].sort();
  const options = [new Option("All kinds", ""), ...kinds.map((kind) => new Option(kind, kind))];
  select.replaceChildren(...options);
  select.value = kinds.includes(selected) ? selected : "";
}

function eventSummary(event: JournalEvent): string {
  for (const key of ["outcome", "decision", "message", "name", "effect", "what", "project"]) {
    const value = event[key];
    if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") return `${key}: ${String(value)}`;
  }
  return Object.keys(event).filter((key) => !["seq", "ts", "kind", "time"].includes(key)).slice(0, 4).join(" · ") || "—";
}

function renderTable(events: JournalEvent[]): void {
  const rows = element<HTMLTableSectionElement>("event-rows");
  rows.replaceChildren();
  const visible = events.slice(-TABLE_LIMIT).reverse();
  for (const event of visible) {
    const row = document.createElement("tr");
    if (event.seq === state.selectedSeq) row.classList.add("selected");
    const time = new Date(event.ts * 1_000).toISOString().slice(11, 23);
    const kind = textNode("td", event.kind, `kind${eventIsError(event) ? " error" : ""}`);
    row.append(textNode("td", String(event.seq)), textNode("td", time), kind, textNode("td", eventSummary(event)));
    row.addEventListener("click", () => selectEvent(event));
    rows.append(row);
  }
  element("table-note").textContent = events.length
    ? `Rendering ${visible.length.toLocaleString()} of ${events.length.toLocaleString()} matching retained events${events.length > TABLE_LIMIT ? " (newest first)" : ""}.`
    : "No retained events match the current filters.";
}

function selectEvent(event: JournalEvent): void {
  state.selectedSeq = event.seq;
  element("detail-seq").textContent = `#${event.seq}`;
  element("event-detail").textContent = JSON.stringify(event, null, 2);
  if (event.source_id && event.node_id && sourceState.index && eventNodeLinkIsValid(event, sourceState.index)) {
    void loadSource(event.source_id, event.node_id);
  }
  renderAll(false);
}

const colors = ["#5ee6cf", "#6ca6ff", "#a58aff", "#ffca68", "#ef89c5", "#70d3ff", "#8cdb7c"];

export function edgePresentation(edgeKind: ObservationEdgeKind): { className: string; strokeWidth: string; dashArray: string | null } {
  return {
    className: `graph-edge ${edgeKind}`,
    strokeWidth: edgeKind.includes("merge") ? "2.5" : "1.5",
    dashArray: edgeKind === "dependency" ? "6 4" : null,
  };
}

function renderGraph(): void {
  const graph = element<SVGSVGElement>("transition-graph");
  graph.replaceChildren();
  const { observations, externalRoot } = observationView();
  const projection = projectObservationGraph(observations, externalRoot);
  const artifactDigests = projectObservationArtifacts(observations, externalRoot);
  const critical = new Set(projectCriticalPath(observations, externalRoot).node_ids);
  const nodes = projection.nodes.slice(0, GRAPH_NODE_LIMIT);
  if (!nodes.length) {
    const label = svg("text", { x: "450", y: "195", "text-anchor": "middle", class: "graph-label" });
    label.textContent = "No typed topology observations yet";
    graph.append(label);
    return;
  }
  const visible = new Set(nodes.map((node) => node.node_id));
  const positions = new Map<string, [number, number]>();
  nodes.forEach((node, index) => {
    const angle = (index / nodes.length) * Math.PI * 2 - Math.PI / 2;
    positions.set(node.node_id, [450 + Math.cos(angle) * 295, 195 + Math.sin(angle) * 145]);
  });
  for (const edge of projection.edges) {
    if (!visible.has(edge.from) || !visible.has(edge.to)) continue;
    const [x1, y1] = positions.get(edge.from)!;
    const [x2, y2] = positions.get(edge.to)!;
    const presentation = edgePresentation(edge.edge_kind);
    const attributes: Record<string, string> = { x1: String(x1), y1: String(y1), x2: String(x2), y2: String(y2), class: presentation.className, "stroke-width": presentation.strokeWidth };
    if (presentation.dashArray) attributes["stroke-dasharray"] = presentation.dashArray;
    graph.append(svg("line", attributes));
  }
  nodes.forEach((node, index) => {
    const [x, y] = positions.get(node.node_id)!;
    const fill = node.status === "failed" ? "#ff7185" : node.status === "complete" ? "#5ee6cf" : colors[index % colors.length];
    const className = critical.has(node.node_id) ? "graph-node critical-path" : "graph-node";
    const circle = svg("circle", { cx: String(x), cy: String(y), r: "28", class: className, fill, tabindex: "0", role: "button" });
    const label = svg("text", { x: String(x), y: String(y + 3), "text-anchor": "middle", class: "graph-label" });
    label.textContent = node.title.length > 15 ? `${node.title.slice(0, 13)}…` : node.title;
    const count = svg("text", { x: String(x), y: String(y + 43), "text-anchor": "middle", class: "graph-count" });
    const digests = artifactDigests.get(node.node_id) ?? [];
    count.textContent = digests.length
      ? `${node.node_kind} · ${node.status} · sha256 ${digests[0].slice(0, 12)}${digests.length > 1 ? ` +${digests.length - 1}` : ""}`
      : `${node.node_kind} · ${node.status}`;
    const observation = observations.find((item) => item.record.type === "node" && item.record.node_id === node.node_id);
    circle.addEventListener("click", () => navigateObservation(observation));
    circle.addEventListener("keydown", (event) => {
      if ((event as KeyboardEvent).key === "Enter" || (event as KeyboardEvent).key === " ") navigateObservation(observation);
    });
    label.addEventListener("click", () => navigateObservation(observation));
    graph.append(circle, label, count);
  });
}

function renderTimeline(): void {
  const timeline = element<SVGSVGElement>("timeline");
  timeline.replaceChildren();
  const { observations, externalRoot } = observationView();
  const graph = projectObservationGraph(observations, externalRoot);
  const nodeById = new Map(graph.nodes.map((node) => [node.node_id, node]));
  const flames = projectFlameLanes(observations, externalRoot);
  const visible = flames.slice(-TIMELINE_LIMIT);
  const critical = projectCriticalPath(observations, externalRoot);
  const retryCount = new Set(visible.filter((lane) => lane.attempt > 1 || lane.node_kind === "retry")
    .map((lane) => lane.node_id)).size;
  element("timeline-note").textContent = visible.length
    ? `Showing last ${visible.length} of ${flames.length.toLocaleString()} closed spans · critical ${formatDuration(critical.duration_ns / 1_000_000_000)} · ${retryCount} retry lanes`
    : "Waiting for closed typed spans";
  if (!visible.length) return;
  const laneIds = [...new Set(visible.map((span) => span.node_id))].slice(0, 10);
  const laneIndex = new Map(laneIds.map((nodeId, index) => [nodeId, index]));
  const rangeByRun = new Map<string, { min: number; max: number }>();
  for (const span of visible) {
    const range = rangeByRun.get(span.run_id) ?? { min: span.start_ns, max: span.start_ns + 1 };
    range.min = Math.min(range.min, span.start_ns);
    range.max = Math.max(range.max, span.end_ns, range.min + 1);
    rangeByRun.set(span.run_id, range);
  }
  laneIds.forEach((nodeId, index) => {
    const y = 28 + index * 24;
    timeline.append(svg("line", { x1: "126", y1: String(y), x2: "982", y2: String(y), class: "lane-line" }));
    const label = svg("text", { x: "116", y: String(y + 4), "text-anchor": "end", class: "lane-label" });
    const span = visible.find((candidate) => candidate.node_id === nodeId)!;
    const prefix = span.depth ? `${"·".repeat(Math.min(span.depth, 4))} ` : "";
    const title = `${prefix}${nodeById.get(nodeId)?.title ?? nodeId} · a${span.attempt}`;
    label.textContent = title.length > 28 ? `${title.slice(0, 26)}…` : title;
    timeline.append(label);
  });
  visible.forEach((span, index) => {
    const lane = laneIndex.get(span.node_id);
    if (lane === undefined) return;
    const range = rangeByRun.get(span.run_id)!;
    const duration = Math.max(range.max - range.min, 1);
    const x = 126 + (span.start_ns - range.min) / duration * 856;
    const y = 28 + lane * 24;
    const width = Math.max(2, span.duration_ns / duration * 856);
    const classes = [
      "event-bar",
      span.critical ? "critical-path" : "",
      span.attempt > 1 || span.node_kind === "retry" ? "retry" : "",
    ].filter(Boolean).join(" ");
    timeline.append(svg("rect", {
      x: String(x),
      y: String(y - 5),
      width: String(Math.min(width, 856)),
      height: "10",
      rx: "4",
      class: classes,
      fill: colors[lane % colors.length],
    }));
    const dot = svg("circle", { cx: String(x), cy: String(y), r: "3.5", class: "event-dot", fill: colors[index % colors.length], tabindex: "0", role: "button" });
    const observation = observations.find((item) => item.record.type === "span" && item.record.span_id === span.span_id && item.record.phase === "start");
    dot.addEventListener("click", () => navigateObservation(observation));
    dot.addEventListener("keydown", (event) => {
      if ((event as KeyboardEvent).key === "Enter" || (event as KeyboardEvent).key === " ") navigateObservation(observation);
    });
    timeline.append(dot);
  });
}

function renderTimeTravelControls(): void {
  const cursor = element<HTMLInputElement>("time-travel-cursor");
  const label = element<HTMLOutputElement>("time-travel-label");
  const live = element<HTMLButtonElement>("time-travel-live");
  const maximum = state.observations.at(-1)?.cursor ?? 0;
  if (state.timeTravelCursor !== null) {
    state.timeTravelCursor = snapObservationCursor(
      state.observations,
      Math.min(state.timeTravelCursor, maximum),
    );
  }
  const selected = state.timeTravelCursor ?? maximum;
  cursor.max = String(maximum);
  cursor.value = String(selected);
  cursor.disabled = maximum === 0;
  live.disabled = state.timeTravelCursor === null;
  label.textContent = maximum === 0
    ? "Live · no typed observations"
    : state.timeTravelCursor === null
      ? `Live · cursor ${maximum}`
      : `Read-only replay · cursor ${selected}/${maximum} · local run`;
}

function renderAll(updateKindOptions = true): void {
  renderStats();
  renderTimeTravelControls();
  renderInsights();
  if (updateKindOptions) updateKinds();
  const events = filteredEvents();
  renderTable(events);
  renderGraph();
  renderTimeline();
}

async function poll(): Promise<void> {
  try {
    const value = await getJson(`api/events?after=${state.cursor}&limit=${PAGE_LIMIT}`, PAGE_BYTES);
    if (!isEventsPage(value)) throw new Error("server returned an invalid events page");
    if (state.manifest && value.integrity.manifest !== state.manifest.integrity.schema) {
      throw new Error("events page integrity contract differs from the run manifest");
    }
    const integrity = acceptIntegrity(state.integrity, value.integrity);
    const cursor = advanceEventsCursor(state.cursor, value);
    if (sourceState.index) {
      const invalid = value.events.find((event) => !eventNodeLinkIsValid(event, sourceState.index!));
      if (invalid) throw new Error(`event ${invalid.seq} links an AST node outside its pinned source`);
    }
    state.integrity = integrity;
    accept(value.events);
    state.cursor = cursor;
    if (state.lifecycle?.state !== "terminal") await refreshLifecycle();
    await refreshObservations();
    await refreshObservationGraph();
    if (state.lifecycle) renderLifecycle(state.lifecycle);
    renderAll();
    if (observationsRejected !== null) {
      notice(`Typed observations rejected fail-closed: ${observationsRejected}`);
    }
    if (observationGraphRejected !== null) {
      notice(`Cross-process observation graph rejected fail-closed: ${observationGraphRejected}`);
    }
    const capped = value.scan_truncated || value.page_truncated;
    if (capped) setConnection("Bounded page", value.scan_truncated ? "error" : "pending");
    if (value.scan_truncated) notice("The server scan cap was reached. Polling will resume from a bounded sparse checkpoint.");
    if (value.page_truncated) notice("The response byte cap was reached; polling will continue from the last delivered event.");
    window.setTimeout(() => void poll(), value.has_more && value.events.length ? 40 : 1_000);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    setConnection("Disconnected", "error");
    setIntegrity("Integrity unavailable", "error");
    notice(`Polling failed: ${message}`);
    window.setTimeout(() => void poll(), 2_500);
  }
}

async function start(): Promise<void> {
  try {
    const manifest = await getJson("api/manifest", MANIFEST_BYTES);
    if (!isManifest(manifest)) throw new Error("server returned an invalid run manifest");
    state.manifest = manifest;
    renderManifest(manifest);
    await refreshLifecycle();
    void loadSourceSnapshot(manifest);
    await poll();
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    setConnection("Unavailable", "error");
    setIntegrity("Integrity unavailable", "error");
    notice(`Could not load this run: ${message}`);
  }
}

if (typeof document !== "undefined") {
  element<HTMLSelectElement>("kind-filter").addEventListener("change", () => renderAll(false));
  element<HTMLInputElement>("search").addEventListener("input", () => renderAll(false));
  element<HTMLSelectElement>("source-select").addEventListener("change", (event) => {
    const selector = event.currentTarget as HTMLSelectElement;
    void loadSource(selector.value);
  });
  element<HTMLInputElement>("time-travel-cursor").addEventListener("input", (event) => {
    const requested = Number((event.currentTarget as HTMLInputElement).value);
    if (!Number.isSafeInteger(requested) || requested < 0) return;
    state.timeTravelCursor = snapObservationCursor(state.observations, requested);
    renderAll(false);
  });
  element<HTMLButtonElement>("time-travel-live").addEventListener("click", () => {
    state.timeTravelCursor = null;
    renderAll(false);
  });
  void start();
}
