type JsonObject = Record<string, unknown>;

interface ManifestIntegrity extends JsonObject {
  schema: "sema.journal-integrity/v1";
  algorithm: "sha256";
  chain: "required";
  seed: "sema.journal-chain/v1";
}

export interface SourceSnapshotPin extends JsonObject {
  schema: "sema.source-snapshot/v1";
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
  version_availability: "unavailable";
  version: null;
  reason: string;
}

interface StdlibProvenance extends JsonObject {
  status: "canonical_embedded_content_or_explicit_shadow";
  embedded_module_ids: string[];
  shadowed_module_ids: string[];
}

export interface ExecutionProvenance extends JsonObject {
  schema: "sema.execution-provenance/v1";
  capture_phase: "after_persistent_patch_replay_before_module_top_level";
  source_fidelity: "immutable_original";
  runtime_implementation: "sema-runtime";
  runtime_version: string;
  parser: ParserProvenance;
  stdlib: StdlibProvenance;
  source_set: ProvenanceDigest;
  base_ast: UnavailableAst;
  effective_ast: UnavailableAst;
  patch_lineage: PatchLineage;
}

export interface RunManifest extends JsonObject {
  schema: string;
  event_schema: string;
  run_id: string;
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

export interface SourceSpan {
  start: number;
  end: number;
}

export interface SourceDeclaration {
  kind: string;
  name: string;
  span: SourceSpan;
}

export interface SourceSummary {
  source_id: string;
  module_id: string;
  content_path: string;
  sha256: string;
  bytes: number;
  declarations: SourceDeclaration[];
}

export interface SourceIndex {
  schema: "sema.source-snapshot/v1";
  run_id: string;
  source_count: number;
  total_bytes: number;
  declaration_count: number;
  sources: SourceSummary[];
}

export interface SourceDocument {
  schema: "sema.debug.source/v1";
  source_id: string;
  module_id: string;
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
const GRAPH_KIND_LIMIT = 14;
const PAGE_LIMIT = 500;
const MANIFEST_BYTES = 64 * 1024;
const PAGE_BYTES = 8 * 1024 * 1024;
const SOURCE_COUNT_LIMIT = 1_024;
const SOURCE_BYTES_LIMIT = 1024 * 1024;
const SOURCE_TOTAL_BYTES = 8 * 1024 * 1024;
const SOURCE_INDEX_BYTES = 8 * 1024 * 1024;
const SOURCE_RESPONSE_BYTES = 8 * 1024 * 1024;
const DECLARATION_LIMIT = 32_768;
const DECLARATIONS_PER_SOURCE = 4_096;
const MODULE_ID_CHARS = 512;
const DECLARATION_NAME_CHARS = 512;
const SOURCE_ID_PREFIX = "source-";
const EXECUTION_PROVENANCE_BYTES = 48 * 1024;
const PROVENANCE_STDLIB_BYTES = 16 * 1024;
const PROVENANCE_PATCH_ID_BYTES = 32 * 1024;
const PATCH_ID_CHARS = 128;
const PATCH_ID_LIMIT = 1_024;
const SOURCE_SET_DOMAIN = "sema.source-set/v1";
const PATCH_LINEAGE_DOMAIN = "sema.patch-lineage-ids/v1";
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
};

type SourcePhase = "unavailable" | "loading-index" | "ready-index" | "loading-source" | "ready" | "error";

const sourceState = {
  phase: "unavailable" as SourcePhase,
  index: null as SourceIndex | null,
  document: null as SourceDocument | null,
  selectedSourceId: "",
  selectedDeclaration: -1,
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
    && value.schema === "sema.source-snapshot/v1"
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
      "parser", "stdlib", "source_set", "base_ast", "effective_ast", "patch_lineage",
    ])
    || value.schema !== "sema.execution-provenance/v1"
    || value.capture_phase !== "after_persistent_patch_replay_before_module_top_level"
    || value.source_fidelity !== "immutable_original"
    || value.runtime_implementation !== "sema-runtime"
    || !isSafeLabel(value.runtime_version, 64)
    || !serializedBytesWithin(value, EXECUTION_PROVENANCE_BYTES)) return false;

  const parser = value.parser;
  if (!isObject(parser)
    || !hasExactKeys(parser, ["implementation", "version_availability", "version", "reason"])
    || parser.implementation !== "sema-core"
    || parser.version_availability !== "unavailable"
    || parser.version !== null
    || parser.reason !== "sema-core does not export parser build-version metadata") return false;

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
  require(isObject(value) && hasExactKeys(value, ["kind", "name", "span"]), `source declaration ${position} has missing or unexpected fields`);
  require(isSafeLabel(value.kind, 64), `source declaration ${position} has an invalid kind`);
  require(isSafeLabel(value.name, DECLARATION_NAME_CHARS), `source declaration ${position} has an invalid name`);
  require(isObject(value.span) && hasExactKeys(value.span, ["start", "end"]), `source declaration ${position} has an invalid span`);
  require(isBoundedInteger(value.span.start, sourceBytes), `source declaration ${position} has an invalid start byte`);
  require(isBoundedInteger(value.span.end, sourceBytes), `source declaration ${position} has an invalid end byte`);
  require(value.span.start <= value.span.end, `source declaration ${position} starts after it ends`);
  return { kind: value.kind, name: value.name, span: { start: value.span.start, end: value.span.end } };
}

function acceptSourceSummary(value: unknown, position: number): SourceSummary {
  require(isObject(value) && hasExactKeys(value, ["source_id", "module_id", "content_path", "sha256", "bytes", "declarations"]), `source entry ${position} has missing or unexpected fields`);
  require(isSourceId(value.source_id), `source entry ${position} has an invalid source id`);
  require(isSafeLabel(value.module_id, MODULE_ID_CHARS), `source entry ${position} has an invalid module id`);
  require(value.content_path === `sources/${value.source_id}.sema`, `source entry ${position} has an invalid content path`);
  require(isLowerHex(value.sha256, 64), `source entry ${position} has an invalid SHA-256`);
  require(isBoundedInteger(value.bytes, SOURCE_BYTES_LIMIT), `source entry ${position} exceeds the source byte limit`);
  require(Array.isArray(value.declarations) && value.declarations.length <= DECLARATIONS_PER_SOURCE, `source entry ${position} exceeds the declaration limit`);
  const sourceBytes = value.bytes;
  const declarations = value.declarations.map((declaration, index) => acceptDeclaration(declaration, sourceBytes, index));
  return {
    source_id: value.source_id,
    module_id: value.module_id,
    content_path: value.content_path,
    sha256: value.sha256,
    bytes: value.bytes,
    declarations,
  };
}

export function acceptSourceIndex(value: unknown, manifest: RunManifest): SourceIndex {
  require(isObject(value) && hasExactKeys(value, ["schema", "run_id", "source_count", "total_bytes", "declaration_count", "sources"]), "source index has missing or unexpected fields");
  require(value.schema === "sema.source-snapshot/v1", "source index has an unsupported schema");
  require(value.run_id === manifest.run_id, "source index belongs to a different run");
  require(isBoundedInteger(value.source_count, SOURCE_COUNT_LIMIT), "source index has an invalid source count");
  require(isBoundedInteger(value.total_bytes, SOURCE_TOTAL_BYTES), "source index has an invalid aggregate byte count");
  require(isBoundedInteger(value.declaration_count, DECLARATION_LIMIT), "source index has an invalid declaration count");
  require(Array.isArray(value.sources) && value.sources.length === value.source_count, "source index source_count does not match its source array");
  let observedBytes = 0;
  let observedDeclarations = 0;
  const sources = value.sources.map((source, position) => {
    if (isObject(source) && isBoundedInteger(source.bytes, SOURCE_BYTES_LIMIT)) {
      observedBytes += source.bytes;
      require(observedBytes <= SOURCE_TOTAL_BYTES, "source index exceeds the aggregate source byte client limit");
    }
    if (isObject(source) && Array.isArray(source.declarations)) {
      observedDeclarations += source.declarations.length;
      require(observedDeclarations <= DECLARATION_LIMIT, "source index exceeds the aggregate declaration client limit");
    }
    return acceptSourceSummary(source, position);
  });
  const sourceIds = new Set(sources.map((source) => source.source_id));
  const moduleIds = new Set(sources.map((source) => source.module_id));
  require(sourceIds.size === sources.length, "source index contains duplicate source ids");
  require(moduleIds.size === sources.length, "source index contains duplicate module ids");
  require(observedBytes === value.total_bytes, "source index aggregate byte count does not match its entries");
  require(observedDeclarations === value.declaration_count, "source index declaration count does not match its entries");
  return {
    schema: value.schema,
    run_id: value.run_id,
    source_count: value.source_count,
    total_bytes: value.total_bytes,
    declaration_count: value.declaration_count,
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

function declarationsHaveUtf8Boundaries(source: string, declarations: SourceDeclaration[]): boolean {
  const pending = new Set(declarations.flatMap((declaration) => [declaration.span.start, declaration.span.end]));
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
  require(isObject(value) && hasExactKeys(value, ["schema", "source_id", "module_id", "sha256", "bytes", "source"]), "source response has missing or unexpected fields");
  require(value.schema === "sema.debug.source/v1", "source response has an unsupported schema");
  require(value.source_id === expected.source_id && isSourceId(value.source_id), "source response id differs from the index");
  require(value.module_id === expected.module_id && isSafeLabel(value.module_id, MODULE_ID_CHARS), "source response module differs from the index");
  require(value.sha256 === expected.sha256 && isLowerHex(value.sha256, 64), "source response SHA-256 differs from the index");
  require(value.bytes === expected.bytes && isBoundedInteger(value.bytes, SOURCE_BYTES_LIMIT), "source response byte count differs from the index");
  require(typeof value.source === "string", "source response content is not text");
  const source = value.source;
  const bytes = ENCODER.encode(source);
  require(bytes.length === value.bytes, "source response content has the wrong UTF-8 byte count");
  require(await sha256Hex(bytes) === value.sha256, "source response content does not match its SHA-256");
  require(await expectedSourceId(value.module_id, source) === value.source_id, "source response content does not match its immutable source id");
  require(declarationsHaveUtf8Boundaries(source, expected.declarations), "source response contains a declaration span inside a UTF-8 code point");
  return {
    schema: value.schema,
    source_id: value.source_id,
    module_id: value.module_id,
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
  return isObject(value)
    && Number.isSafeInteger(value.seq)
    && typeof value.ts === "number"
    && Number.isFinite(value.ts)
    && typeof value.kind === "string";
}

function isIntegrityState(value: unknown): value is IntegrityState {
  return isObject(value)
    && Object.keys(value).length === 3
    && value.manifest === "sema.journal-integrity/v1"
    && value.sequence === "contiguous"
    && value.chain === "sha256_verified";
}

export function isEventsPage(value: unknown): value is EventsPage {
  return isObject(value)
    && value.schema === "sema.debug.events/v1"
    && isIntegrityState(value.integrity)
    && Array.isArray(value.events)
    && value.events.every(isEvent)
    && Number.isSafeInteger(value.next_after)
    && typeof value.has_more === "boolean"
    && typeof value.scan_truncated === "boolean"
    && typeof value.page_truncated === "boolean";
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

function parseSourceError(text: string): SourceRequestError | null {
  let value: unknown;
  try {
    value = JSON.parse(text) as unknown;
  } catch {
    return null;
  }
  if (!isObject(value) || !hasExactKeys(value, ["error"]) || !isObject(value.error)
    || !hasExactKeys(value.error, ["kind", "message"])
    || !isSafeLabel(value.error.kind, 64) || !value.error.kind.startsWith("source.")
    || !isSafeLabel(value.error.message, 2_048)) return null;
  return new SourceRequestError(value.error.kind, value.error.message);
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
  if (!response.ok) throw parseSourceError(text) ?? new Error(`${response.status} ${response.statusText}`);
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

  const facts = element("manifest-facts");
  facts.replaceChildren();
  const values: Array<[string, string]> = [
    ["Schema", manifest.schema],
    ["Events", manifest.event_schema],
    ["Integrity", manifest.integrity.schema],
    ["Journal", manifest.journal_path],
    ["Sources", manifest.source_snapshot ? manifest.source_snapshot.schema : "Unavailable for this run"],
  ];
  const provenance = manifest.execution_provenance;
  if (provenance) {
    values.push(
      ["Execution", `${provenance.runtime_implementation} ${provenance.runtime_version}`],
      ["Capture", "after persistent patches · before module top-level"],
      ["Source set", `SHA-256 ${shortId(provenance.source_set.sha256)}`],
      ["AST", `${provenance.base_ast.availability} → ${provenance.effective_ast.availability}`],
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
    if (event.seq <= state.cursor) continue;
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
    state.cursor = event.seq;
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
  renderFacts("policy-facts", [
    ["Policy evidence", insight.policyEvents ? `${insight.policyEvents} retained` : "Unknown · not emitted"],
    ["Budget evidence", insight.budgetEvents ? `${insight.budgetEvents} retained` : "Unknown · not emitted"],
    ["Effects", `${state.effects} observed`],
    ["Latest control", policy ? `#${policy.seq} ${policy.kind}` : "No control event retained"],
  ]);
  renderFacts("evidence-facts", [
    ["Journal", state.integrity ? "SHA-256 verified" : "Verification pending"],
    ["Sequence", state.integrity ? "Contiguous" : "Unknown"],
    ["Gap events", String(insight.gapEvents)],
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
    ["Selected", selectedSource?.module_id ?? "No immutable source selected"],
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
  const declaration = summary.declarations[sourceState.selectedDeclaration];
  if (!declaration) {
    code.textContent = sourceDocument.source;
    return;
  }
  const units = byteSpanToCodeUnits(sourceDocument.source, declaration.span);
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
  buttons.item(index)?.classList.add("selected");
  const declaration = summary.declarations[index];
  element("source-code-meta").textContent = `${declaration.kind} ${declaration.name} · byte span ${declaration.span.start}–${declaration.span.end}`;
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
      textNode("small", `bytes ${declaration.span.start}–${declaration.span.end}`),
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
    ["AST summaries", `${index.declaration_count.toLocaleString()} / ${DECLARATION_LIMIT.toLocaleString()} client cap`],
    ["Selected module", summary?.module_id ?? "None"],
    ["Source ID", summary?.source_id ?? "None"],
    ["Source SHA-256", summary?.sha256 ?? "None"],
  ]);
  element("source-code-label").textContent = summary?.module_id ?? "No module selected";
  const declaration = summary?.declarations[sourceState.selectedDeclaration];
  element("source-code-meta").textContent = declaration
    ? `${declaration.kind} ${declaration.name} · byte span ${declaration.span.start}–${declaration.span.end}`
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

async function loadSource(sourceId: string): Promise<void> {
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
  renderAll(false);
}

const colors = ["#5ee6cf", "#6ca6ff", "#a58aff", "#ffca68", "#ef89c5", "#70d3ff", "#8cdb7c"];

function renderGraph(sourceEvents: JournalEvent[], events: JournalEvent[]): void {
  const graph = element<SVGSVGElement>("transition-graph");
  graph.replaceChildren();
  if (!events.length) {
    const label = svg("text", { x: "450", y: "195", "text-anchor": "middle", class: "graph-label" });
    label.textContent = "No retained transitions yet";
    graph.append(label);
    return;
  }
  const counts = new Map<string, number>();
  for (const event of events) counts.set(event.kind, (counts.get(event.kind) ?? 0) + 1);
  const kinds = [...counts].sort((a, b) => b[1] - a[1]).slice(0, GRAPH_KIND_LIMIT).map(([kind]) => kind);
  const allowed = new Set(kinds);
  const visibleSeqs = new Set(events.map((event) => event.seq));
  const edges = new Map<string, number>();
  for (let index = 1; index < sourceEvents.length; index += 1) {
    const previous = sourceEvents[index - 1];
    const current = sourceEvents[index];
    const from = previous.kind;
    const to = current.kind;
    if (visibleSeqs.has(previous.seq) && visibleSeqs.has(current.seq) && allowed.has(from) && allowed.has(to)) {
      edges.set(`${from}\u0000${to}`, (edges.get(`${from}\u0000${to}`) ?? 0) + 1);
    }
  }
  const positions = new Map<string, [number, number]>();
  kinds.forEach((kind, index) => {
    const angle = (index / kinds.length) * Math.PI * 2 - Math.PI / 2;
    positions.set(kind, [450 + Math.cos(angle) * 295, 195 + Math.sin(angle) * 145]);
  });
  const maxEdge = Math.max(1, ...edges.values());
  for (const [key, count] of edges) {
    const [from, to] = key.split("\u0000");
    const [x1, y1] = positions.get(from) ?? [0, 0];
    const [x2, y2] = positions.get(to) ?? [0, 0];
    if (from === to) {
      graph.append(svg("circle", { cx: String(x1), cy: String(y1 - 18), r: "21", class: "graph-edge", "stroke-width": String(1 + count / maxEdge * 4) }));
    } else {
      graph.append(svg("line", { x1: String(x1), y1: String(y1), x2: String(x2), y2: String(y2), class: "graph-edge", "stroke-width": String(1 + count / maxEdge * 5) }));
    }
  }
  kinds.forEach((kind, index) => {
    const [x, y] = positions.get(kind) ?? [0, 0];
    graph.append(svg("circle", { cx: String(x), cy: String(y), r: "28", class: "graph-node", fill: colors[index % colors.length] }));
    const label = svg("text", { x: String(x), y: String(y + 3), "text-anchor": "middle", class: "graph-label" });
    label.textContent = kind.length > 15 ? `${kind.slice(0, 13)}…` : kind;
    const count = svg("text", { x: String(x), y: String(y + 43), "text-anchor": "middle", class: "graph-count" });
    count.textContent = `${counts.get(kind) ?? 0} events`;
    graph.append(label, count);
  });
}

function renderTimeline(events: JournalEvent[]): void {
  const timeline = element<SVGSVGElement>("timeline");
  timeline.replaceChildren();
  const visible = events.slice(-TIMELINE_LIMIT);
  element("timeline-note").textContent = visible.length
    ? `Showing last ${visible.length} of ${events.length.toLocaleString()} matching retained events`
    : "Waiting for matching events";
  if (!visible.length) return;
  const kindCounts = new Map<string, number>();
  for (const event of visible) kindCounts.set(event.kind, (kindCounts.get(event.kind) ?? 0) + 1);
  const lanes = [...kindCounts].sort((a, b) => b[1] - a[1]).slice(0, 10).map(([kind]) => kind);
  const laneIndex = new Map(lanes.map((kind, index) => [kind, index]));
  const min = Math.min(...visible.map((event) => event.ts));
  const max = Math.max(...visible.map((event) => event.ts));
  const span = Math.max(max - min, 0.001);
  lanes.forEach((kind, index) => {
    const y = 28 + index * 24;
    timeline.append(svg("line", { x1: "126", y1: String(y), x2: "982", y2: String(y), class: "lane-line" }));
    const label = svg("text", { x: "116", y: String(y + 4), "text-anchor": "end", class: "lane-label" });
    label.textContent = kind.length > 17 ? `${kind.slice(0, 15)}…` : kind;
    timeline.append(label);
  });
  visible.forEach((event, index) => {
    const lane = laneIndex.get(event.kind);
    if (lane === undefined) return;
    const x = 126 + (event.ts - min) / span * 856;
    const y = 28 + lane * 24;
    const durationNs = typeof event.duration_ns === "number" ? Math.max(0, event.duration_ns) : 0;
    if (durationNs) {
      const width = Math.max(2, durationNs / 1e9 / span * 856);
      timeline.append(svg("rect", { x: String(x), y: String(y - 5), width: String(Math.min(width, 856)), height: "10", rx: "4", class: "event-bar", fill: colors[lane % colors.length] }));
    }
    timeline.append(svg("circle", { cx: String(x), cy: String(y), r: eventIsError(event) ? "5" : "3.5", class: "event-dot", fill: eventIsError(event) ? "#ff7185" : colors[index % colors.length] }));
  });
}

function renderAll(updateKindOptions = true): void {
  renderStats();
  renderInsights();
  if (updateKindOptions) updateKinds();
  const events = filteredEvents();
  renderTable(events);
  renderGraph(state.events, events);
  renderTimeline(events);
}

async function poll(): Promise<void> {
  try {
    const value = await getJson(`api/events?after=${state.cursor}&limit=${PAGE_LIMIT}`, PAGE_BYTES);
    if (!isEventsPage(value)) throw new Error("server returned an invalid events page");
    if (state.manifest && value.integrity.manifest !== state.manifest.integrity.schema) {
      throw new Error("events page integrity contract differs from the run manifest");
    }
    state.integrity = acceptIntegrity(state.integrity, value.integrity);
    setIntegrity("SHA-256 verified · sequence contiguous", "ok");
    accept(value.events);
    if (value.next_after > state.cursor) state.cursor = value.next_after;
    renderAll();
    const capped = value.scan_truncated || value.page_truncated;
    setConnection(capped ? "Bounded page" : "Live polling", value.scan_truncated ? "error" : "ok");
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
    setConnection("Live polling", "ok");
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
  void start();
}
