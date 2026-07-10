import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import test from "node:test";

import {
  acceptIntegrity,
  acceptPinnedSourceIndex,
  acceptSourceDocument,
  acceptSourceIndex,
  byteSpanToCodeUnits,
  deriveRunInsights,
  isEventsPage,
  isManifest,
  sourceAvailability,
} from "../dist/app.js";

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
const sourceSummary = {
  source_id: sourceId,
  module_id: moduleId,
  content_path: `sources/${sourceId}.sema`,
  sha256: sourceDigest,
  bytes: Buffer.byteLength(source),
  declarations: [{ kind: "def", name: "twice", span: { start: 0, end: Buffer.byteLength(source) } }],
};
const sourceIndex = {
  schema: "sema.source-snapshot/v1",
  run_id: baseManifest.run_id,
  source_count: 1,
  total_bytes: sourceSummary.bytes,
  declaration_count: 1,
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
  schema: "sema.execution-provenance/v1",
  capture_phase: "after_persistent_patch_replay_before_module_top_level",
  source_fidelity: "immutable_original",
  runtime_implementation: "sema-runtime",
  runtime_version: "0.1.0",
  parser: {
    implementation: "sema-core",
    version_availability: "unavailable",
    version: null,
    reason: "sema-core does not export parser build-version metadata",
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
    schema: "sema.source-snapshot/v1",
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
