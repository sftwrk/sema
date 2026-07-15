import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import test from "node:test";

import {
  advanceEventsCursor,
  advanceObservationCursor,
  acceptIntegrity,
  acceptPinnedSourceIndex,
  acceptSourceDocument,
  acceptSourceIndex,
  byteSpanToCodeUnits,
  deriveRunInsights,
  edgePresentation,
  eventNodeLinkIsValid,
  isEventsPage,
  isManifest,
  isObservationPage,
  isRunLifecycle,
  observationNodeLinkIsValid,
  observationsAtCursor,
  projectCriticalPath,
  projectFlameLanes,
  projectOperationalHealth,
  projectObservationArtifacts,
  projectObservationGraph,
  projectObservationSpans,
  sourceAvailability,
  snapObservationCursor,
  validateObservationCandidate,
  validateObservationIncrement,
  validateObservationParentLinkage,
  validateObservationTransition,
} from "../dist/app.js";

const obsId = (label) => `obs-${createHash("sha256").update(label).digest("hex")}`;
const observation = (cursor, record) => ({
  schema: "sema.observation/v1",
  cursor,
  run_id: "run-test",
  circuit_id: "circuit-test",
  source_id: null,
  ast_node_id: null,
  payload: { policy: "none", algorithm: "none", sha256: null },
  record,
});

const decisionBatch = (cursor, node, parent, outcome = "if.arm:1") => {
  const span = obsId(`span-${node}`);
  const status = outcome.endsWith(".error") || outcome.includes(".error:") ? "failed" : "complete";
  const title = outcome.startsWith("if.") ? "if decision"
    : outcome.startsWith("while.") ? "while decision"
    : outcome.startsWith("for.") ? "for decision"
    : "match decision";
  return [
    observation(cursor, { type: "node", node_id: node, node_kind: "decision", title, parent_id: parent, role: null, attempt: 1 }),
    observation(cursor + 1, { type: "edge", from: parent, to: node, edge_kind: "ownership" }),
    observation(cursor + 2, { type: "span", span_id: span, node_id: node, phase: "start", monotonic_ns: 10 }),
    observation(cursor + 3, { type: "status", node_id: node, status, reason: status === "failed" ? "decision evaluation did not complete" : "" }),
    observation(cursor + 4, { type: "decision", node_id: node, outcome }),
    observation(cursor + 5, { type: "span", span_id: span, node_id: node, phase: "end", monotonic_ns: 40 }),
  ];
};

const manifestIntegrity = {
  schema: "sema.journal-integrity/v1",
  algorithm: "sha256",
  chain: "required",
  seed: "sema.journal-chain/v1",
};
const pageIntegrity = {
  manifest: "sema.journal-integrity/v1",
  sequence: "contiguous",
  chain: "sha256_verified",
};

const baseManifest = {
  schema: "sema.run-manifest/v1",
  event_schema: "sema.journal-event/v0",
  run_id: "run-test",
  journal_level: "standard",
  project: "fixture",
  started_at: "2026-07-10T00:00:00.000Z",
  journal_path: "journal.jsonl",
  integrity: manifestIntegrity,
};

const source = "def twice(x):\n    return x * 2\n";
const moduleId = "main";
const sourceDigest = createHash("sha256").update(source).digest("hex");
const sourceId = `source-${createHash("sha256")
  .update("sema.source-id/v1\0")
  .update(moduleId)
  .update(Buffer.from([0]))
  .update(source)
  .digest("hex")}`;
const declarationSpan = { start: 0, end: Buffer.byteLength(source) };
const declarationNodeId = `node-${domainDigest("sema.declaration-node/v1", [
  sourceId,
  "def",
  "twice",
  String(declarationSpan.start),
  String(declarationSpan.end),
  source,
])}`;
const astNodeId = `ast-${domainDigest("sema.ast-node/v1", [
  sourceId,
  declarationNodeId,
  "0",
  "statement",
  String(declarationSpan.start),
  String(declarationSpan.end),
  source,
])}`;
const sourceSummary = {
  source_id: sourceId,
  module_id: moduleId,
  origin: "file",
  content_path: `sources/${sourceId}.sema`,
  sha256: sourceDigest,
  bytes: Buffer.byteLength(source),
  declarations: [{ node_id: declarationNodeId, kind: "def", name: "twice", span: declarationSpan }],
  ast_nodes: [{ node_id: astNodeId, parent_id: declarationNodeId, kind: "statement", span: declarationSpan }],
};
const declarationAstDigest = domainDigest("sema.declaration-ast/v1", [
  moduleId,
  sourceId,
  "file",
  declarationNodeId,
]);
const astNodeDigest = domainDigest("sema.ast-node-index/v1", [moduleId, sourceId, astNodeId]);
const sourceIndex = {
  schema: "sema.source-snapshot/v4",
  run_id: baseManifest.run_id,
  source_count: 1,
  total_bytes: sourceSummary.bytes,
  declaration_count: 1,
  declaration_ast_sha256: declarationAstDigest,
  ast_node_count: 1,
  ast_node_sha256: astNodeDigest,
  sources: [sourceSummary],
};
const indexText = `${JSON.stringify(sourceIndex)}\n`;
function domainDigest(domain, fields) {
  const hash = createHash("sha256").update(domain).update(Buffer.from([0]));
  for (const field of fields) {
    const bytes = Buffer.from(field);
    const length = Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(bytes.length));
    hash.update(length).update(bytes);
  }
  return hash.digest("hex");
}
const executionProvenance = {
  schema: "sema.execution-provenance/v4",
  capture_phase: "after_persistent_patch_replay_before_module_top_level",
  source_fidelity: "immutable_original",
  runtime_implementation: "sema-runtime",
  runtime_version: "0.1.0",
  parser: {
    implementation: "sema-core",
    version_availability: "workspace_package_and_source_digest",
    version: "0.1.0",
    build_source_domain: "sema.parser-ast-index-build-source/v1",
    build_source_sha256: "7".repeat(64),
    reason: "source digest identifies the parser and AST-index producer implementation",
  },
  stdlib: {
    status: "canonical_embedded_content_or_explicit_shadow",
    embedded_module_ids: [],
    shadowed_module_ids: [],
  },
  source_set: {
    availability: "pinned",
    algorithm: "sha256",
    domain: "sema.source-set/v1",
    sha256: domainDigest("sema.source-set/v1", [moduleId, sourceId]),
  },
  declaration_ast: {
    availability: "pinned_top_level",
    algorithm: "sha256",
    domain: "sema.declaration-ast/v1",
    sha256: declarationAstDigest,
    node_id_domain: "sema.declaration-node/v1",
    node_count: 1,
    scope: "top_level_declarations",
    mutable_after_publication: false,
    reason: "this digest intentionally covers parsed top-level declarations; nested statements, expressions, and equation nodes use the separate AST-node index",
  },
  ast_nodes: {
    availability: "pinned_nested",
    algorithm: "sha256",
    domain: "sema.ast-node-index/v1",
    sha256: astNodeDigest,
    node_id_domain: "sema.ast-node/v1",
    node_count: 1,
    scope: "statements_expressions_equations",
    mutable_after_publication: false,
    reason: "identities cover parsed statements, ordinary expressions, equation items, and symbolic math expressions at publication",
  },
  base_ast: {
    availability: "unavailable_no_canonical_serialization",
    algorithm: "none",
    domain: "none",
    sha256: null,
    reason: "sema-core exposes no deterministic canonical AST serialization",
  },
  effective_ast: {
    availability: "unavailable_no_canonical_serialization",
    algorithm: "none",
    domain: "none",
    sha256: null,
    reason: "pinned sources are effective at publication, but no canonical AST serialization exists",
  },
  patch_lineage: {
    availability: "not_applicable",
    algorithm: "sha256",
    domain: "sema.patch-lineage-ids/v1",
    sha256: domainDigest("sema.patch-lineage-ids/v1", ["staged"]),
    count: 0,
    patch_ids: [],
    mutable_after_publication: false,
    reason: "staged healing cannot mutate this process",
  },
};
const pinnedManifest = {
  ...baseManifest,
  source_snapshot: {
    schema: "sema.source-snapshot/v4",
    path: "sources/index.json",
    sha256: createHash("sha256").update(indexText).digest("hex"),
    bytes: Buffer.byteLength(indexText),
  },
  execution_provenance: executionProvenance,
};

test("manifest requires the immutable versioned integrity contract", () => {
  assert.equal(isManifest(baseManifest), true);
  assert.equal(isManifest(pinnedManifest), true);
  assert.equal(isManifest({ ...baseManifest, integrity: undefined }), false);
  assert.equal(isManifest({
    ...baseManifest,
    integrity: { ...manifestIntegrity, chain: "optional" },
  }), false);
  assert.equal(isManifest({
    ...pinnedManifest,
    source_snapshot: { ...pinnedManifest.source_snapshot, path: "../index.json" },
  }), false);
  assert.equal(isManifest({
    ...pinnedManifest,
    source_snapshot: { ...pinnedManifest.source_snapshot, sha256: "A".repeat(64) },
  }), false);
  assert.equal(isManifest({
    ...pinnedManifest,
    source_snapshot: { ...pinnedManifest.source_snapshot, bytes: 0 },
  }), false);
  assert.equal(isManifest({ ...pinnedManifest, execution_provenance: undefined }), false);
  assert.equal(isManifest({ ...baseManifest, execution_provenance: executionProvenance }), false);
  assert.equal(isManifest({
    ...pinnedManifest,
    execution_provenance: {
      ...executionProvenance,
      parser: { ...executionProvenance.parser, reason: "unknown" },
    },
  }), false);
  assert.equal(isManifest({
    ...pinnedManifest,
    execution_provenance: {
      ...executionProvenance,
      parser: { ...executionProvenance.parser, build_source_sha256: "A".repeat(64) },
    },
  }), false);
});

test("events pages reject missing or malformed integrity", () => {
  const page = {
    schema: "sema.debug.events/v1",
    integrity: pageIntegrity,
    events: [],
    next_after: 0,
    has_more: false,
    scan_truncated: false,
    page_truncated: false,
  };
  assert.equal(isEventsPage(page), true);
  assert.equal(isEventsPage({ ...page, integrity: undefined }), false);
  assert.equal(isEventsPage({
    ...page,
    integrity: { ...pageIntegrity, chain: "not_recorded" },
  }), false);
  assert.equal(isEventsPage({ ...page, events: [{ seq: 1, ts: 1, kind: "linked", source_id: sourceId }] }), false);
  const linked = { seq: 1, ts: 1, kind: "linked", source_id: sourceId, node_id: astNodeId };
  assert.equal(isEventsPage({ ...page, events: [linked] }), true);
  assert.equal(eventNodeLinkIsValid(linked, sourceIndex), true);
  assert.equal(eventNodeLinkIsValid({ ...linked, node_id: `ast-${"0".repeat(64)}` }, sourceIndex), false);
  const events = [{ seq: 1, ts: 1, kind: "first" }, { seq: 2, ts: 2, kind: "second" }];
  const populated = { ...page, events, next_after: 2 };
  assert.equal(isEventsPage(populated), true);
  assert.equal(advanceEventsCursor(0, populated), 2);
  assert.equal(isEventsPage({ ...populated, events: [events[0], { ...events[1], seq: 3 }] }), false);
  assert.equal(isEventsPage({ ...populated, events: [{ ...events[0], seq: 0 }] }), false);
  assert.equal(isEventsPage({ ...populated, events: [{ ...events[0], ts: -1 }] }), false);
  assert.equal(isEventsPage({ ...populated, next_after: -1 }), false);
  assert.equal(isEventsPage({ ...populated, unexpected: true }), false);
  assert.throws(() => advanceEventsCursor(1, populated), /prior cursor/);
  assert.throws(() => advanceEventsCursor(0, { ...populated, next_after: 1 }), /delivered records/);
  assert.throws(() => advanceEventsCursor(0, { ...page, has_more: true }), /progress/);
  assert.throws(() => advanceEventsCursor(0, { ...page, has_more: true, page_truncated: true }), /progress/);
  assert.equal(advanceEventsCursor(0, { ...page, has_more: true, scan_truncated: true }), 0,
    "a bounded scan may advance its private sparse checkpoint before the public cursor");
});

test("typed observation pages enforce exact schema, cursor, redaction, and topology", () => {
  const circuit = obsId("circuit");
  const fork = obsId("fork");
  const worker = obsId("worker");
  const span = obsId("span");
  const records = [
    observation(2, { type: "node", node_id: circuit, node_kind: "circuit", title: "root", parent_id: null, role: null, attempt: 1 }),
    observation(3, { type: "node", node_id: fork, node_kind: "fork", title: "fan out", parent_id: circuit, role: null, attempt: 1 }),
    observation(4, { type: "node", node_id: worker, node_kind: "agent", title: "worker", parent_id: fork, role: "worker", attempt: 1 }),
    observation(5, { type: "edge", from: circuit, to: fork, edge_kind: "ownership" }),
    observation(6, { type: "edge", from: fork, to: worker, edge_kind: "fork_member" }),
    observation(7, { type: "status", node_id: worker, status: "complete", reason: "" }),
    observation(8, { type: "span", span_id: span, node_id: worker, phase: "start", monotonic_ns: 10 }),
    observation(9, { type: "span", span_id: span, node_id: worker, phase: "end", monotonic_ns: 40 }),
  ];
  const page = {
    schema: "sema.debug.observations/v1",
    integrity: pageIntegrity,
    parent_linkage: null,
    observations: records,
    next_after: 9,
    has_more: false,
    scan_truncated: false,
    page_truncated: false,
  };
  assert.equal(isObservationPage(page), true);
  assert.equal(isObservationPage({ ...page, observations: records.slice(0, 3), next_after: 1 }), true,
    "typed batch cursors are independent of their one raw chained event");
  assert.equal(isObservationPage({ ...page, observations: [records[0], records[2]] }), false);
  assert.equal(advanceObservationCursor(0, page), 9);
  assert.throws(() => advanceObservationCursor(9, { ...page, next_after: 9, has_more: true }), /progress/);
  assert.equal(projectObservationGraph(records).nodes.find((node) => node.node_id === worker).status, "complete");
  assert.deepEqual(projectObservationSpans(records), [{ span_id: span, run_id: "run-test", node_id: worker, start_ns: 10, end_ns: 40 }]);
  const artifactDigest = "a".repeat(64);
  const artifactObservation = {
    ...observation(10, { type: "artifact", node_id: worker, digest: artifactDigest }),
    payload: { policy: "sha256_digest", algorithm: "sha256", sha256: artifactDigest },
  };
  assert.equal(isObservationPage({ ...page, observations: [...records, artifactObservation], next_after: 10 }), true);
  assert.deepEqual(projectObservationArtifacts([...records, artifactObservation]).get(worker), [artifactDigest]);
  for (const status of ["running", "failed"]) {
    const incomplete = records.map((item) => item.record.type === "status"
      ? { ...item, record: { ...item.record, status } }
      : item);
    assert.throws(
      () => projectObservationArtifacts([...incomplete, artifactObservation]),
      /latest status is .*not complete/,
    );
  }
  assert.throws(
    () => projectObservationArtifacts([...records, { ...artifactObservation, record: { type: "artifact", node_id: obsId("missing"), digest: artifactDigest } }]),
    /undeclared node/,
  );
  assert.throws(
    () => projectObservationArtifacts([...records, observation(10, { type: "artifact", node_id: worker, digest: artifactDigest })]),
    /does not match its typed digest/,
  );
  assert.equal(isObservationPage({ ...page, observations: [{ ...records[0], unexpected: true }] }), false);
  assert.equal(isObservationPage({ ...page, observations: [{ ...records[0], payload: { policy: "raw", algorithm: "none", sha256: null } }] }), false);
  const passedGate = observation(10, { type: "gate", node_id: worker, outcome: "passed" });
  assert.equal(isObservationPage({ ...page, observations: [passedGate], next_after: 10 }), true);
  assert.equal(isObservationPage({ ...page, observations: [{ ...passedGate, record: { ...passedGate.record, outcome: "approved" } }], next_after: 10 }), false);
  const decision = obsId("decision");
  const batch = decisionBatch(10, decision, circuit);
  const [decisionNode, decisionEdge, decisionSpanStart, decisionStatus, decisionRecord, decisionSpanEnd] = batch;
  assert.equal(isObservationPage({ ...page, observations: [decisionRecord], next_after: 14 }), true);
  assert.equal(isObservationPage({ ...page, observations: [{ ...decisionRecord, record: { ...decisionRecord.record, outcome: "if.arm:01" } }], next_after: 14 }), false);
  assert.equal(validateObservationCandidate(records, batch, "run-test").length, 14);
  assert.throws(
    () => validateObservationCandidate(records, [observation(10, { type: "decision", node_id: worker, outcome: "if.none" })], "run-test"),
    /kind is not decision/,
  );
  assert.throws(
    () => validateObservationCandidate(records, [
      decisionNode,
      decisionEdge,
      decisionSpanStart,
      { ...decisionRecord, cursor: 13 },
      { ...decisionStatus, cursor: 14 },
      decisionSpanEnd,
    ], "run-test"),
    /terminal status differs|canonical batch/,
  );
  assert.throws(
    () => validateObservationCandidate(records, [decisionNode, decisionEdge, decisionSpanStart, decisionStatus, decisionSpanEnd], "run-test"),
    /exactly one decision record|not contiguous/,
  );
  assert.throws(
    () => validateObservationCandidate(records, [...batch.slice(0, 5), observation(15, { type: "decision", node_id: decision, outcome: "if.else" }), { ...decisionSpanEnd, cursor: 16 }], "run-test"),
    /exactly one decision record/,
  );
  assert.throws(
    () => validateObservationCandidate(records, [...batch, observation(16, { type: "status", node_id: decision, status: "failed", reason: "late drift" })], "run-test"),
    /exactly one terminal status/,
  );
  assert.throws(
    () => validateObservationCandidate(records, decisionBatch(10, obsId("wrong-parent"), worker), "run-test"),
    /circuit parent/,
  );
  assert.throws(
    () => validateObservationCandidate(records, [decisionNode, ...batch.slice(2).map((item) => ({ ...item, cursor: item.cursor - 1 }))], "run-test"),
    /ownership edge/,
  );
  assert.throws(
    () => validateObservationCandidate(records, batch.map((item, index) => index === 3 ? { ...item, circuit_id: "other-circuit" } : item), "run-test"),
    /inconsistent circuit identity/,
  );
  assert.throws(
    () => validateObservationCandidate(records, batch.map((item, index) => index === 4
      ? { ...item, payload: { policy: "sha256_digest", algorithm: "sha256", sha256: "b".repeat(64) } }
      : item), "run-test"),
    /none payload policy/,
  );
  assert.throws(
    () => validateObservationCandidate(records, batch.map((item, index) => index === 2
      ? { ...item, source_id: sourceId, ast_node_id: astNodeId }
      : item), "run-test"),
    /inconsistent source identity/,
  );
  assert.throws(
    () => validateObservationCandidate(records, batch.slice(0, 5), "run-test"),
    /closed span|orphan/,
  );
  const extraSpan = obsId("extra-decision-span");
  assert.throws(
    () => validateObservationCandidate(records, [
      ...batch,
      observation(16, { type: "span", span_id: extraSpan, node_id: decision, phase: "start", monotonic_ns: 50 }),
      observation(17, { type: "span", span_id: extraSpan, node_id: decision, phase: "end", monotonic_ns: 60 }),
    ], "run-test"),
    /exactly one closed span/,
  );
  assert.throws(
    () => projectObservationGraph([...records, observation(10, { type: "edge", from: worker, to: obsId("missing"), edge_kind: "dependency" })]),
    /dangling/,
  );
  assert.throws(
    () => projectObservationGraph([...records, observation(10, { type: "edge", from: fork, to: worker, edge_kind: "fork_member" })]),
    /duplicate observation edge/,
  );
  assert.throws(
    () => projectObservationGraph([...records, observation(10, { type: "edge", from: worker, to: worker, edge_kind: "dependency" })]),
    /self-cycle/,
  );
  assert.throws(
    () => projectObservationGraph([...records, observation(10, { type: "edge", from: worker, to: circuit, edge_kind: "dependency" })]),
    /contains a cycle/,
  );
  const parentCycle = [
    observation(1, { type: "node", node_id: circuit, node_kind: "circuit", title: "root", parent_id: worker, role: null, attempt: 1 }),
    observation(2, { type: "node", node_id: worker, node_kind: "agent", title: "worker", parent_id: circuit, role: "worker", attempt: 1 }),
  ];
  assert.throws(() => projectObservationGraph(parentCycle), /contains a cycle/);
  assert.throws(
    () => projectObservationSpans([...records.slice(0, 3), observation(10, { type: "span", span_id: obsId("orphan"), node_id: worker, phase: "end", monotonic_ns: 50 })]),
    /orphan/,
  );
  const accepted = validateObservationCandidate([], records, "run-test");
  const acceptedSnapshot = [...accepted];
  assert.throws(
    () => validateObservationCandidate(accepted, [
      { ...artifactObservation, record: { ...artifactObservation.record, node_id: obsId("missing") } },
    ], "run-test"),
    /undeclared node/,
  );
  assert.deepEqual(accepted, acceptedSnapshot, "a rejected page cannot mutate accepted state");
  assert.equal(validateObservationCandidate(accepted, [artifactObservation], "run-test").length, accepted.length + 1);
  assert.throws(
    () => validateObservationCandidate(accepted, [{ ...artifactObservation, run_id: "run-other" }], "run-test"),
    /run identity/,
  );
  assert.throws(
    () => validateObservationCandidate(accepted, [{ ...artifactObservation, cursor: 9 }], "run-test"),
    /cursor/,
  );
  assert.throws(
    () => validateObservationCandidate(accepted, [artifactObservation], "run-test", accepted.length),
    /cap/,
  );
  const linked = { ...records[0], source_id: sourceId, ast_node_id: astNodeId };
  assert.equal(observationNodeLinkIsValid(linked, sourceIndex), true);
  assert.equal(observationNodeLinkIsValid({ ...linked, ast_node_id: obsId("wrong") }, sourceIndex), false);
});

test("decision pagination retains only one bounded canonical incomplete tail", () => {
  const circuit = obsId("page-circuit");
  const base = [observation(1, { type: "node", node_id: circuit, node_kind: "circuit", title: "root", parent_id: null, role: null, attempt: 1 })];
  const batch = decisionBatch(2, obsId("page-decision"), circuit);
  for (let split = 1; split <= 5; split += 1) {
    const first = validateObservationIncrement(base, [], batch.slice(0, split), "run-test", true);
    assert.deepEqual(first.accepted, base, `split ${split} must not enter accepted graph state`);
    assert.equal(first.pending.length, split);
    const complete = validateObservationIncrement(first.accepted, first.pending, batch.slice(split), "run-test", false);
    assert.equal(complete.accepted.length, base.length + batch.length);
    assert.deepEqual(complete.pending, []);
  }

  const liveEof = validateObservationIncrement(base, [], batch.slice(0, 3), "run-test", true);
  assert.equal(liveEof.pending.length, 3, "an unsealed live EOF may retain one canonical prefix");
  assert.throws(
    () => validateObservationIncrement(liveEof.accepted, liveEof.pending, [], "run-test", false),
    /terminal status|decision record|closed span/,
    "a sealed empty read must reject a leftover prefix",
  );
  const sealedCompletion = validateObservationIncrement(
    liveEof.accepted,
    liveEof.pending,
    batch.slice(3),
    "run-test",
    false,
  );
  assert.equal(sealedCompletion.accepted.length, base.length + batch.length);
  assert.deepEqual(sealedCompletion.pending, []);

  const secondBatch = decisionBatch(8, obsId("page-decision-2"), circuit, "match.none");
  const twoBatches = validateObservationIncrement(base, [], [...batch, ...secondBatch.slice(0, 3)], "run-test", true);
  assert.equal(twoBatches.accepted.length, base.length + batch.length);
  assert.equal(twoBatches.pending.length, 3);
  const twoComplete = validateObservationIncrement(twoBatches.accepted, twoBatches.pending, secondBatch.slice(3), "run-test", false);
  assert.equal(twoComplete.accepted.length, base.length + batch.length + secondBatch.length);
  assert.deepEqual(twoComplete.pending, []);

  const prefix = validateObservationIncrement(base, [], batch.slice(0, 3), "run-test", true);
  const acceptedSnapshot = [...prefix.accepted];
  const pendingSnapshot = [...prefix.pending];
  assert.throws(
    () => validateObservationIncrement(prefix.accepted, prefix.pending, [observation(5, { type: "status", node_id: batch[0].record.node_id, status: "running", reason: "" })], "run-test", true),
    /decision record|terminal|undeclared|canonical/,
  );
  assert.deepEqual(prefix.accepted, acceptedSnapshot);
  assert.deepEqual(prefix.pending, pendingSnapshot);
  assert.throws(
    () => validateObservationIncrement(base, [], batch.slice(0, 5), "run-test", true, base.length + 4),
    /cap/,
  );
  assert.throws(
    () => validateObservationIncrement(base, [], batch.slice(0, 5), "run-test", false),
    /decision record|closed span/,
  );
  assert.throws(
    () => validateObservationIncrement(base, [], batch.slice(0, 2).map((item, index) => index === 1
      ? { ...item, payload: { policy: "redacted", algorithm: "none", sha256: null } }
      : item), "run-test", true),
    /decision record|payload|ownership|terminal status/,
  );
  assert.throws(
    () => validateObservationIncrement(base, [], batch.slice(0, 3).map((item, index) => index === 2
      ? { ...item, source_id: sourceId, ast_node_id: astNodeId }
      : item), "run-test", true),
    /decision record|source|span|terminal status/,
  );
});

test("lifecycle transition never presents terminal state with a pending decision tail", () => {
  const circuit = obsId("transition-circuit");
  const base = [observation(1, { type: "node", node_id: circuit, node_kind: "circuit", title: "root", parent_id: null, role: null, attempt: 1 })];
  const batch = decisionBatch(2, obsId("transition-decision"), circuit);
  const staleUnsealed = validateObservationTransition(
    base, [], batch.slice(0, 3), "run-test", false, "unsealed",
  );
  assert.equal(staleUnsealed.pending.length, 3);
  assert.equal(staleUnsealed.terminalReady, false);
  assert.throws(
    () => validateObservationTransition(
      staleUnsealed.accepted, staleUnsealed.pending, [], "run-test", false, "terminal",
    ),
    /terminal status|decision record|closed span/,
  );

  const terminalSplit = validateObservationTransition(
    base, [], batch.slice(0, 3), "run-test", true, "terminal",
  );
  assert.equal(terminalSplit.pending.length, 3);
  assert.equal(terminalSplit.terminalReady, false);
  const terminalComplete = validateObservationTransition(
    terminalSplit.accepted,
    terminalSplit.pending,
    batch.slice(3),
    "run-test",
    false,
    "terminal",
  );
  assert.deepEqual(terminalComplete.pending, []);
  assert.equal(terminalComplete.terminalReady, true);

  const cleanButPaged = validateObservationTransition(
    base, [], batch, "run-test", true, "terminal",
  );
  assert.deepEqual(cleanButPaged.pending, []);
  assert.equal(cleanButPaged.terminalReady, false,
    "a clean raw page is not final while the terminal journal has more records");
  const cleanFinalPage = validateObservationTransition(
    cleanButPaged.accepted, [], [], "run-test", false, "terminal",
  );
  assert.equal(cleanFinalPage.terminalReady, true);
});

test("repeated fan-out occurrences project as one valid DAG", () => {
  const circuit = obsId("repeat-circuit");
  const fork1 = obsId("repeat-fork-1");
  const merge1 = obsId("repeat-merge-1");
  const agent1 = obsId("repeat-agent-1");
  const fork2 = obsId("repeat-fork-2");
  const merge2 = obsId("repeat-merge-2");
  const agent2 = obsId("repeat-agent-2");
  const records = [
    observation(1, { type: "node", node_id: circuit, node_kind: "circuit", title: "root", parent_id: null, role: null, attempt: 1 }),
    observation(2, { type: "node", node_id: fork1, node_kind: "fork", title: "fork", parent_id: circuit, role: null, attempt: 1 }),
    observation(3, { type: "node", node_id: merge1, node_kind: "merge", title: "merge", parent_id: circuit, role: null, attempt: 1 }),
    observation(4, { type: "node", node_id: agent1, node_kind: "agent", title: "agent", parent_id: fork1, role: "worker", attempt: 1 }),
    observation(5, { type: "edge", from: fork1, to: agent1, edge_kind: "fork_member" }),
    observation(6, { type: "edge", from: agent1, to: merge1, edge_kind: "merge_member" }),
    observation(7, { type: "node", node_id: fork2, node_kind: "fork", title: "fork", parent_id: circuit, role: null, attempt: 2 }),
    observation(8, { type: "node", node_id: merge2, node_kind: "merge", title: "merge", parent_id: circuit, role: null, attempt: 2 }),
    observation(9, { type: "node", node_id: agent2, node_kind: "agent", title: "agent", parent_id: fork2, role: "worker", attempt: 2 }),
    observation(10, { type: "edge", from: fork2, to: agent2, edge_kind: "fork_member" }),
    observation(11, { type: "edge", from: agent2, to: merge2, edge_kind: "merge_member" }),
    ...[circuit, fork1, merge1, agent1, fork2, merge2, agent2].map((node_id, index) =>
      observation(12 + index, { type: "status", node_id, status: "complete", reason: "" })),
  ];
  const graph = projectObservationGraph(records);
  assert.equal(graph.nodes.length, 7);
  assert.equal(new Set(graph.nodes.map((node) => node.node_id)).size, 7);
  assert.equal(graph.nodes.find((node) => node.node_id === fork2).attempt, 2);
});

test("critical path, flame lanes, retries, and proof trust use closed typed observations", () => {
  const root = obsId("insight-root");
  const taskNode = obsId("insight-task");
  const proofNode = obsId("insight-proof");
  const retryNode = obsId("insight-retry");
  const taskSpan = obsId("insight-task-span");
  const proofSpan = obsId("insight-proof-span");
  const inputA = "a".repeat(64);
  const inputB = "b".repeat(64);
  const artifact = "c".repeat(64);
  const records = [
    observation(1, { type: "node", node_id: root, node_kind: "circuit", title: "root", parent_id: null, role: null, attempt: 1 }),
    observation(2, { type: "node", node_id: taskNode, node_kind: "task", title: "prepare", parent_id: root, role: null, attempt: 1 }),
    observation(3, { type: "node", node_id: proofNode, node_kind: "proof", title: "prove", parent_id: taskNode, role: null, attempt: 2 }),
    observation(4, { type: "node", node_id: retryNode, node_kind: "retry", title: "retry", parent_id: root, role: null, attempt: 2 }),
    observation(5, { type: "edge", from: taskNode, to: proofNode, edge_kind: "dependency" }),
    observation(6, { type: "span", span_id: taskSpan, node_id: taskNode, phase: "start", monotonic_ns: 10 }),
    observation(7, { type: "span", span_id: taskSpan, node_id: taskNode, phase: "end", monotonic_ns: 30 }),
    observation(8, { type: "span", span_id: proofSpan, node_id: proofNode, phase: "start", monotonic_ns: 30 }),
    observation(9, { type: "span", span_id: proofSpan, node_id: proofNode, phase: "end", monotonic_ns: 70 }),
    { ...observation(10, { type: "input", node_id: proofNode, digest: inputA, complete: true }), payload: { policy: "sha256_digest", algorithm: "sha256", sha256: inputA } },
    { ...observation(11, { type: "input", node_id: proofNode, digest: inputB, complete: false }), payload: { policy: "sha256_digest", algorithm: "sha256", sha256: inputB } },
    { ...observation(12, { type: "artifact", node_id: proofNode, digest: artifact }), payload: { policy: "sha256_digest", algorithm: "sha256", sha256: artifact } },
    observation(13, { type: "status", node_id: taskNode, status: "complete", reason: "" }),
    observation(14, { type: "status", node_id: proofNode, status: "complete", reason: "" }),
    observation(15, { type: "status", node_id: retryNode, status: "failed", reason: "redacted" }),
    observation(16, { type: "gap", reason: "bounded loss", lost_records: 3 }),
  ];

  assert.deepEqual(projectCriticalPath(records), {
    node_ids: [root, taskNode, proofNode],
    duration_ns: 60,
    closed_spans: 2,
    complete: true,
  });
  const flames = projectFlameLanes(records);
  assert.deepEqual(flames.map(({ node_id, duration_ns, depth, critical }) =>
    ({ node_id, duration_ns, depth, critical })), [
    { node_id: taskNode, duration_ns: 20, depth: 1, critical: true },
    { node_id: proofNode, duration_ns: 40, depth: 2, critical: true },
  ]);
  assert.deepEqual(projectOperationalHealth(records), {
    retry_nodes: 2,
    retry_failures: 1,
    max_attempt: 2,
    proof_nodes: 1,
    proof_failures: 0,
    proof_without_artifact: 0,
    proof_incomplete_inputs: 1,
    proof_drift_nodes: 1,
    gap_records: 1,
    lost_records_lower_bound: 3,
  });

  const openSpan = obsId("insight-open-span");
  assert.equal(projectCriticalPath([
    ...records,
    observation(17, { type: "span", span_id: openSpan, node_id: proofNode, phase: "start", monotonic_ns: 80 }),
  ]).complete, false);

  const externalRoot = obsId("external-root");
  const childNode = obsId("external-child");
  const childSpan = obsId("external-child-span");
  const child = [
    observation(1, { type: "node", node_id: childNode, node_kind: "tool", title: "child", parent_id: externalRoot, role: null, attempt: 1 }),
    observation(2, { type: "span", span_id: childSpan, node_id: childNode, phase: "start", monotonic_ns: 1 }),
    observation(3, { type: "span", span_id: childSpan, node_id: childNode, phase: "end", monotonic_ns: 2 }),
  ];
  assert.deepEqual(projectCriticalPath(child, externalRoot).node_ids, [externalRoot, childNode]);
  assert.equal(projectFlameLanes(child, externalRoot)[0].depth, 1);
  assert.equal(projectOperationalHealth(child, externalRoot).proof_nodes, 0);
});

test("read-only time travel snaps to retained cursors and prefixes every projection", () => {
  const root = obsId("replay-root");
  const proof = obsId("replay-proof");
  const span = obsId("replay-span");
  const digest = "d".repeat(64);
  const records = [
    observation(1, { type: "node", node_id: root, node_kind: "circuit", title: "root", parent_id: null, role: null, attempt: 1 }),
    observation(4, { type: "node", node_id: proof, node_kind: "proof", title: "prove", parent_id: root, role: null, attempt: 1 }),
    observation(7, { type: "span", span_id: span, node_id: proof, phase: "start", monotonic_ns: 10 }),
    observation(10, { type: "span", span_id: span, node_id: proof, phase: "end", monotonic_ns: 30 }),
    { ...observation(13, { type: "artifact", node_id: proof, digest }), payload: { policy: "sha256_digest", algorithm: "sha256", sha256: digest } },
    observation(16, { type: "status", node_id: proof, status: "complete", reason: "" }),
  ];

  assert.equal(snapObservationCursor(records, 11), 10);
  const replay = observationsAtCursor(records, 11);
  assert.deepEqual(replay.map(({ cursor }) => cursor), [1, 4, 7, 10]);
  assert.equal(projectObservationGraph(replay).nodes.length, 2);
  assert.equal(projectFlameLanes(replay)[0].duration_ns, 20);
  assert.deepEqual(projectCriticalPath(replay).node_ids, [root, proof]);
  assert.equal(projectOperationalHealth(replay).proof_nodes, 1);

  const live = observationsAtCursor(records, Number.MAX_SAFE_INTEGER);
  assert.equal(live.length, records.length);
  assert.equal(projectOperationalHealth(live).proof_without_artifact, 0);
  assert.throws(
    () => observationsAtCursor([records[1], records[0]], 4),
    /not strictly increasing/,
  );
});

test("work dependency edges project and fail closed on dangling, duplicate, or cyclic topology", () => {
  const circuit = obsId("dep-circuit");
  const fork1 = obsId("dep-fork-1");
  const merge1 = obsId("dep-merge-1");
  const agent1 = obsId("dep-agent-1");
  const fork2 = obsId("dep-fork-2");
  const merge2 = obsId("dep-merge-2");
  const agent2 = obsId("dep-agent-2");
  const base = [
    observation(1, { type: "node", node_id: circuit, node_kind: "circuit", title: "root", parent_id: null, role: null, attempt: 1 }),
    observation(2, { type: "node", node_id: fork1, node_kind: "fork", title: "fork", parent_id: circuit, role: null, attempt: 1 }),
    observation(3, { type: "node", node_id: merge1, node_kind: "merge", title: "merge", parent_id: circuit, role: null, attempt: 1 }),
    observation(4, { type: "node", node_id: agent1, node_kind: "agent", title: "stage1", parent_id: fork1, role: "worker", attempt: 1 }),
    observation(5, { type: "edge", from: fork1, to: agent1, edge_kind: "fork_member" }),
    observation(6, { type: "edge", from: agent1, to: merge1, edge_kind: "merge_member" }),
    observation(7, { type: "node", node_id: fork2, node_kind: "fork", title: "fork", parent_id: circuit, role: null, attempt: 2 }),
    observation(8, { type: "node", node_id: merge2, node_kind: "merge", title: "merge", parent_id: circuit, role: null, attempt: 2 }),
    observation(9, { type: "node", node_id: agent2, node_kind: "agent", title: "stage2", parent_id: fork2, role: "worker", attempt: 2 }),
    observation(10, { type: "edge", from: fork2, to: agent2, edge_kind: "fork_member" }),
    observation(11, { type: "edge", from: agent2, to: merge2, edge_kind: "merge_member" }),
    observation(12, { type: "edge", from: agent1, to: agent2, edge_kind: "dependency" }),
    ...[circuit, fork1, merge1, agent1, fork2, merge2, agent2].map((node_id, index) =>
      observation(13 + index, { type: "status", node_id, status: "complete", reason: "" })),
  ];
  const graph = projectObservationGraph(base);
  const dependencies = graph.edges.filter((edge) => edge.edge_kind === "dependency");
  assert.deepEqual(dependencies, [{ type: "edge", from: agent1, to: agent2, edge_kind: "dependency" }]);
  assert.equal(validateObservationCandidate([], base, "run-test").length, base.length);
  assert.throws(
    () => projectObservationGraph([...base, observation(20, { type: "edge", from: obsId("dep-ghost"), to: agent2, edge_kind: "dependency" })]),
    /dangling/,
  );
  assert.throws(
    () => projectObservationGraph([...base, observation(20, { type: "edge", from: agent1, to: agent2, edge_kind: "dependency" })]),
    /duplicate observation edge/,
  );
  assert.throws(
    () => projectObservationGraph([...base, observation(20, { type: "edge", from: agent2, to: agent1, edge_kind: "dependency" })]),
    /cycle/,
  );
});

test("edge presentation distinguishes dependency edges for rendering", () => {
  assert.deepEqual(edgePresentation("dependency"), { className: "graph-edge dependency", strokeWidth: "1.5", dashArray: "6 4" });
  assert.deepEqual(edgePresentation("merge_member"), { className: "graph-edge merge_member", strokeWidth: "2.5", dashArray: null });
  assert.deepEqual(edgePresentation("merge_target"), { className: "graph-edge merge_target", strokeWidth: "2.5", dashArray: null });
  assert.deepEqual(edgePresentation("fork_member"), { className: "graph-edge fork_member", strokeWidth: "1.5", dashArray: null });
  assert.deepEqual(edgePresentation("ownership"), { className: "graph-edge ownership", strokeWidth: "1.5", dashArray: null });
});

test("run lifecycle never promotes an unsealed prefix to terminal evidence", () => {
  assert.equal(isRunLifecycle({
    schema: "sema.debug.lifecycle/v1",
    state: "unsealed",
    evidence: "partial_prefix_only",
    journal_level: "standard",
    replayable: false,
  }), true);
  assert.equal(isRunLifecycle({
    schema: "sema.debug.lifecycle/v1",
    state: "terminal",
    evidence: "sealed_complete",
    status: "succeeded",
    outcome: "ok",
    finished_at: "2026-07-11T00:00:00.000Z",
    journal_level: "standard",
    replayable: true,
  }), true);
  assert.equal(isRunLifecycle({
    schema: "sema.debug.lifecycle/v1",
    state: "terminal",
    evidence: "partial_prefix_only",
    status: "succeeded",
    outcome: "ok",
    finished_at: "2026-07-11T00:00:00.000Z",
    journal_level: "standard",
    replayable: true,
  }), false);
  assert.equal(isRunLifecycle({
    schema: "sema.debug.lifecycle/v1",
    state: "terminal",
    evidence: "sealed_complete",
    status: "unrecorded",
    outcome: null,
    finished_at: null,
    journal_level: "off",
    replayable: false,
  }), true);
  assert.equal(isRunLifecycle({
    schema: "sema.debug.lifecycle/v1",
    state: "terminal",
    evidence: "sealed_complete",
    status: "succeeded",
    outcome: "ok",
    finished_at: "2026-07-11T00:00:00.000Z",
    journal_level: "off",
    replayable: true,
  }), false);
});

test("integrity state persists unchanged across pagination", () => {
  assert.equal(acceptIntegrity(null, pageIntegrity), pageIntegrity);
  assert.deepEqual(acceptIntegrity(pageIntegrity, { ...pageIntegrity }), pageIntegrity);
  assert.throws(
    () => acceptIntegrity({ ...pageIntegrity, chain: "not_recorded" }, pageIntegrity),
    /changed across pagination/,
  );
});

test("run insights expose policy, budget, gaps, traversal, and timing", () => {
  const insights = deriveRunInsights([
    { seq: 1, ts: 10, kind: "run.start" },
    { seq: 2, ts: 10.01, kind: "effect", capability: "model.invoke", duration_ns: 2_000_000 },
    { seq: 3, ts: 10.03, kind: "simulate.budget", tokens: 20 },
    { seq: 4, ts: 10.04, kind: "journal.gap" },
  ]);
  assert.equal(insights.uniqueKinds, 4);
  assert.equal(insights.transitions, 3);
  assert.equal(insights.policyEvents, 1);
  assert.equal(insights.budgetEvents, 1);
  assert.equal(insights.gapEvents, 1);
  assert.equal(insights.maxDurationMs, 2);
  assert.ok(insights.eventRate > 99 && insights.eventRate < 101);
  assert.ok(insights.p95GapMs > 19.99 && insights.p95GapMs < 20.01);
});

test("source index validates its manifest pin, identities, paths, counts, and spans", async () => {
  assert.deepEqual(await acceptPinnedSourceIndex(indexText, pinnedManifest), sourceIndex);
  assert.deepEqual(acceptSourceIndex(sourceIndex, baseManifest), sourceIndex);
  assert.throws(
    () => acceptSourceIndex({ ...sourceIndex, total_bytes: sourceIndex.total_bytes + 1 }, baseManifest),
    /aggregate byte count does not match/,
  );
  assert.throws(
    () => acceptSourceIndex({ ...sourceIndex, source_count: 1_025 }, baseManifest),
    /invalid source count/,
  );
  assert.throws(
    () => acceptSourceIndex({ ...sourceIndex, total_bytes: 8 * 1024 * 1024 + 1 }, baseManifest),
    /invalid aggregate byte count/,
  );
  assert.throws(
    () => acceptSourceIndex({ ...sourceIndex, declaration_count: 32_769 }, baseManifest),
    /invalid declaration count/,
  );
  assert.throws(
    () => acceptSourceIndex({
      ...sourceIndex,
      sources: [{ ...sourceSummary, content_path: "sources/other.sema" }],
    }, baseManifest),
    /invalid content path/,
  );
  assert.throws(
    () => acceptSourceIndex({
      ...sourceIndex,
      sources: [{
        ...sourceSummary,
        declarations: [{ ...sourceSummary.declarations[0], span: { start: 0, end: sourceSummary.bytes + 1 } }],
      }],
    }, baseManifest),
    /invalid end byte/,
  );
  assert.throws(
    () => acceptSourceIndex({
      ...sourceIndex,
      sources: [{
        ...sourceSummary,
        declarations: [{ ...sourceSummary.declarations[0], node_id: "node-bad" }],
      }],
    }, baseManifest),
    /invalid node id/,
  );
  assert.throws(
    () => acceptSourceIndex({
      ...sourceIndex,
      sources: [{
        ...sourceSummary,
        ast_nodes: [{ ...sourceSummary.ast_nodes[0], parent_id: `node-${"0".repeat(64)}` }],
      }],
    }, baseManifest),
    /absent or non-preorder AST node parent/,
  );
  await assert.rejects(
    () => acceptPinnedSourceIndex(`${indexText} `, pinnedManifest),
    /byte count differs/,
  );
  await assert.rejects(
    () => acceptPinnedSourceIndex(indexText, {
      ...pinnedManifest,
      source_snapshot: { ...pinnedManifest.source_snapshot, sha256: "0".repeat(64) },
    }),
    /SHA-256 differs/,
  );
  await assert.rejects(
    () => acceptPinnedSourceIndex(indexText, {
      ...pinnedManifest,
      execution_provenance: {
        ...executionProvenance,
        source_set: { ...executionProvenance.source_set, sha256: "0".repeat(64) },
      },
    }),
    /source-set SHA-256 differs/,
  );
  await assert.rejects(
    () => acceptPinnedSourceIndex(indexText, {
      ...pinnedManifest,
      execution_provenance: {
        ...executionProvenance,
        declaration_ast: { ...executionProvenance.declaration_ast, sha256: "0".repeat(64) },
      },
    }),
    /declaration-AST SHA-256 differs/,
  );
  await assert.rejects(
    () => acceptPinnedSourceIndex(indexText, {
      ...pinnedManifest,
      execution_provenance: {
        ...executionProvenance,
        patch_lineage: { ...executionProvenance.patch_lineage, sha256: "0".repeat(64) },
      },
    }),
    /patch-lineage SHA-256 is invalid/,
  );
  await assert.rejects(
    () => acceptPinnedSourceIndex(indexText, {
      ...pinnedManifest,
      execution_provenance: {
        ...executionProvenance,
        stdlib: { ...executionProvenance.stdlib, embedded_module_ids: ["missing"] },
      },
    }),
    /classifies an absent/,
  );
});

test("source response must match indexed metadata, content digest, and immutable id", async () => {
  const response = {
    schema: "sema.debug.source/v1",
    source_id: sourceId,
    module_id: moduleId,
    origin: "file",
    sha256: sourceDigest,
    bytes: Buffer.byteLength(source),
    source,
  };
  assert.deepEqual(await acceptSourceDocument(response, sourceSummary), response);
  await assert.rejects(
    () => acceptSourceDocument({ ...response, source: source.replace("2", "3") }, sourceSummary),
    /does not match its SHA-256/,
  );
  await assert.rejects(
    () => acceptSourceDocument({ ...response, module_id: "other" }, sourceSummary),
    /module differs/,
  );
  await assert.rejects(
    () => acceptSourceDocument({ ...response, origin: "stdlib" }, sourceSummary),
    /origin differs/,
  );
  await assert.rejects(
    () => acceptSourceDocument(response, {
      ...sourceSummary,
      declarations: [{ ...sourceSummary.declarations[0], node_id: `node-${"0".repeat(64)}` }],
    }),
    /declaration node id differs/,
  );
  await assert.rejects(
    () => acceptSourceDocument(response, {
      ...sourceSummary,
      ast_nodes: [{ ...sourceSummary.ast_nodes[0], node_id: `ast-${"0".repeat(64)}` }],
    }),
    /AST node id differs/,
  );
  await assert.rejects(
    () => acceptSourceDocument({ ...response, unexpected: true }, sourceSummary),
    /missing or unexpected fields/,
  );
  const falseId = `source-${"0".repeat(64)}`;
  await assert.rejects(
    () => acceptSourceDocument(
      { ...response, source_id: falseId },
      { ...sourceSummary, source_id: falseId, content_path: `sources/${falseId}.sema` },
    ),
    /immutable source id/,
  );
});

test("source availability is explicit for old runs and structured source errors", () => {
  assert.deepEqual(sourceAvailability(baseManifest), {
    mode: "unavailable",
    message: "No immutable source snapshot was retained for this run.",
  });
  assert.equal(sourceAvailability(pinnedManifest).mode, "loading");
  assert.equal(sourceAvailability(pinnedManifest, "source.unavailable").mode, "unavailable");
  assert.equal(sourceAvailability(pinnedManifest, "source.content_changed").mode, "error");
});

test("UTF-8 byte spans map only at safe code-point boundaries", () => {
  assert.deepEqual(byteSpanToCodeUnits("aπ🙂z", { start: 1, end: 7 }), [1, 4]);
  assert.equal(byteSpanToCodeUnits("aπ🙂z", { start: 2, end: 3 }), null);
});

test("source browser uses immutable ids and text-only rendering hooks", () => {
  const appSource = readFileSync(new URL("../src/app.ts", import.meta.url), "utf8");
  const html = readFileSync(new URL("../index.html", import.meta.url), "utf8");
  assert.equal(appSource.includes("innerHTML"), false);
  assert.equal(appSource.includes("encodeURIComponent(expected.source_id)"), true);
  assert.equal(appSource.includes("getText(expected.content_path"), false);
  assert.equal(appSource.includes("fetch(expected.content_path"), false);
  for (const id of ["source-select", "source-status", "source-browser-facts", "declaration-list", "source-code"]) {
    assert.equal(html.includes(`id="${id}"`), true);
  }
});

test("loop decisions, restart budgets, and typed gaps validate like their runtime producers", () => {
  const circuit = obsId("loop-circuit");
  const whileNode = obsId("while-decision");
  const forNode = obsId("for-decision");
  const records = [
    observation(1, { type: "node", node_id: circuit, node_kind: "circuit", title: "root", parent_id: null, role: null, attempt: 1 }),
    observation(2, { type: "status", node_id: circuit, status: "complete", reason: "" }),
    ...decisionBatch(3, whileNode, circuit, "while.exit:2"),
    ...decisionBatch(9, forNode, circuit, "for.error:0"),
    observation(15, { type: "budget", node_id: circuit, resource: "restarts", used: 1, limit: 1 }),
    observation(16, { type: "gap", reason: "event_too_large", lost_records: 3 }),
  ];
  const accepted = validateObservationCandidate([], records, "run-test");
  assert.equal(accepted.length, 16);
  const graph = projectObservationGraph(accepted);
  assert.equal(graph.nodes.find((node) => node.node_id === whileNode).status, "complete");
  assert.equal(graph.nodes.find((node) => node.node_id === forNode).status, "failed",
    "a loop error disposition closes its decision node as failed");
  const page = {
    schema: "sema.debug.observations/v1",
    integrity: pageIntegrity,
    parent_linkage: null,
    observations: records,
    next_after: 16,
    has_more: false,
    scan_truncated: false,
    page_truncated: false,
  };
  assert.equal(isObservationPage(page), true);
  const invalidOutcomes = [
    "while.exit:-1", "while.exit:01", "while.exit:", "while.exit", "while.skip:2",
    "for.arm:1", "for.error", "if.exit:2", "loop.exit:1", "while.exit:1e3",
  ];
  for (const outcome of invalidOutcomes) {
    const record = observation(16, { type: "decision", node_id: circuit, outcome });
    assert.equal(isObservationPage({ ...page, observations: [record] }), false, outcome);
  }
  assert.equal(isObservationPage({
    ...page,
    observations: [observation(16, { type: "budget", node_id: circuit, resource: "reboots", used: 0, limit: 1 })],
  }), false, "the budget resource enum stays closed");
  assert.equal(isObservationPage({
    ...page,
    observations: [observation(16, { type: "gap", reason: "event_too_large", lost_records: 0 })],
  }), false, "a gap must represent at least one proven lost record");
});

test("observation pages carry and fail closed on the parent linkage contract", () => {
  const member = obsId("member");
  const linkage = { run_id: "run-parent", circuit_id: "circuit-parent", node_id: member };
  const page = {
    schema: "sema.debug.observations/v1",
    integrity: pageIntegrity,
    parent_linkage: linkage,
    observations: [],
    next_after: 0,
    has_more: false,
    scan_truncated: false,
    page_truncated: false,
  };
  assert.equal(isObservationPage(page), true);
  assert.equal(isObservationPage({ ...page, parent_linkage: null }), true, "a root run declares no parent");
  const { parent_linkage: _dropped, ...missing } = page;
  assert.equal(isObservationPage(missing), false, "the linkage key is part of the exact page schema");
  assert.equal(isObservationPage({ ...page, parent_linkage: { run_id: "run-parent", circuit_id: "circuit-parent" } }), false,
    "partial linkage is never accepted");
  assert.equal(isObservationPage({ ...page, parent_linkage: { ...linkage, extra: true } }), false);
  assert.equal(isObservationPage({ ...page, parent_linkage: { ...linkage, node_id: "node-forged" } }), false,
    "the member join key must be a canonical observation id");
  assert.equal(isObservationPage({ ...page, parent_linkage: { ...linkage, run_id: "" } }), false);
  assert.deepEqual(validateObservationParentLinkage(undefined, linkage, "run-parent"), linkage);
  assert.deepEqual(validateObservationParentLinkage(linkage, { ...linkage }, "run-parent"), linkage);
  assert.throws(() => validateObservationParentLinkage(undefined, linkage, "run-other"), /contradicts/);
  assert.throws(
    () => validateObservationParentLinkage(linkage, { ...linkage, node_id: obsId("other-member") }, "run-parent"),
    /drifted/,
  );
  assert.throws(() => validateObservationParentLinkage(linkage, null, "run-parent"), /drifted/);
});
