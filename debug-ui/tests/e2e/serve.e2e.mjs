// Repeatable localhost browser E2E gate for `sema debug serve`.
//
// Drives an existing system Chrome/Chromium through pinned `playwright-core`
// (no browser download at install). When no system browser exists the gate
// reports an explicit SKIPPED-with-cause status — mirroring the program's
// unavailable-oracle rule — and never fakes a pass.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright-core");

const SEMA_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const CARGO_TARGET_DIR = resolve(SEMA_ROOT, process.env.CARGO_TARGET_DIR ?? "target");
const EXPLICIT_SEMA_BINARY = process.env.SEMA_E2E_BINARY;
const SEMA_BINARY = EXPLICIT_SEMA_BINARY
  ? resolve(SEMA_ROOT, EXPLICIT_SEMA_BINARY)
  : join(CARGO_TARGET_DIR, "debug", "sema");
const WORK_ROOT = join(CARGO_TARGET_DIR, "tmp", "debug-ui-e2e");

// The fixture mirrors `parallel_read_only_agents_run_in_isolated_child_sessions`
// (crates/sema-runtime/tests/agent_circuit.rs): same executor provider, agent,
// and isolated `parallel` fan-out circuit — extended to two chained stages so
// the run carries every producer family, including work-dependency edges.
const FIXTURE_SOURCE = [
  "@provides(\"agent.execute\")",
  "def execute(packet: dict[str, any]) -> str !{memory.read, memory.write}:",
  "    count = memory.get(\"count\")",
  "    if count == None:",
  "        count = 0",
  "    count = count + 1",
  "    memory.set(\"count\", count)",
  "    return packet[\"inputs\"][\"input\"] + \"-\" + str(count)",
  "agent worker(input: str) -> str by remote_model:",
  "    sem \"Return isolated work\"",
  "    budget model_calls=1, tokens=64",
  "circuit fan_out(inputs: list[str]) -> list[str] !{model.invoke}:",
  "    budget agents=6, spawn_depth=0, model_calls=6, tokens=1024",
  "    first = parallel [worker(input) for input in inputs]",
  "    return parallel [worker(output) for output in first]",
  "def main() -> str !{model.invoke}:",
  "    return str(fan_out([\"a\", \"b\", \"c\"]))",
  "",
].join("\n");

// Parent graph: one circuit + one function + two forks + two merges + six
// agents. Each isolated child contributes its agent root plus `worker` and
// provider-function nodes, with three dependency edges: 12 + 6×3 = 30 nodes.
const EXPECTED_PARENT_NODES = 12;
const EXPECTED_GRAPH_NODES = 30;
const EXPECTED_PARENT_EDGES = {
  ownership: 4,
  merge_target: 2,
  fork_member: 6,
  merge_member: 6,
  dependency: 10, // circuit→fan_out plus the 3×3 second-stage input fan-in
};
const EXPECTED_GRAPH_EDGES = { ...EXPECTED_PARENT_EDGES, dependency: 28 };
const EXPECTED_AGENTS = 6;

function discoverBrowser() {
  const explicit = process.env.SEMA_E2E_CHROME;
  if (explicit) return existsSync(explicit) ? explicit : null;
  const candidates = [
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "/usr/bin/google-chrome",
    "/usr/bin/google-chrome-stable",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/usr/bin/microsoft-edge",
  ];
  return candidates.find((path) => existsSync(path)) ?? null;
}

const browserPath = discoverBrowser();
const skipReason = browserPath
  ? false
  : "SKIPPED: no system Chrome/Chromium found (checked SEMA_E2E_CHROME and standard install paths); " +
    "install Chrome or set SEMA_E2E_CHROME=<path-to-binary> — this gate never substitutes a fake pass";

function ensureSemaBinary() {
  if (EXPLICIT_SEMA_BINARY) {
    assert.ok(existsSync(SEMA_BINARY), `SEMA_E2E_BINARY does not exist: ${SEMA_BINARY}`);
    return;
  }
  const cargo = existsSync("/opt/homebrew/bin/cargo") ? "/opt/homebrew/bin/cargo" : "cargo";
  const build = spawnSync(cargo, ["build", "-q", "-p", "sema-cli"], {
    cwd: SEMA_ROOT,
    encoding: "utf8",
    env: { ...process.env, CARGO_TARGET_DIR },
  });
  assert.equal(build.status, 0, `cargo build -q -p sema-cli failed:\n${build.stderr}`);
  assert.ok(existsSync(SEMA_BINARY), "sema binary missing after cargo build");
}

function runFixture(projectDir) {
  mkdirSync(join(projectDir, "src"), { recursive: true });
  writeFileSync(join(projectDir, "src", "main.sema"), FIXTURE_SOURCE);
  writeFileSync(join(projectDir, "sema.toml"), "[journal]\nsource_capture = true\n");
  const run = spawnSync(SEMA_BINARY, ["run", projectDir], { encoding: "utf8" });
  assert.equal(run.status, 0, `sema run failed:\nstdout:\n${run.stdout}\nstderr:\n${run.stderr}`);
}

function findCircuitRunDir(projectDir) {
  const runsDir = join(projectDir, ".sema", "runs");
  const candidates = readdirSync(runsDir)
    .map((name) => join(runsDir, name))
    .filter((dir) => {
      const journal = join(dir, "journal.jsonl");
      return existsSync(journal) && readFileSync(journal, "utf8").includes("\"node_kind\":\"circuit\"");
    });
  assert.equal(candidates.length, 1, `expected exactly one circuit-observation run, found ${candidates.length}`);
  return candidates[0];
}

function observationRecords(journalText) {
  return journalText
    .split("\n")
    .flatMap((line) => line.split("\"schema\":\"sema.observation/v1\"").slice(1))
    .map((segment) => segment.split("\"record\":")[1] ?? "");
}

function journalArtifactDigests(journalText) {
  const digests = new Map();
  for (const record of observationRecords(journalText)) {
    const match = record.match(/^\{"type":"artifact","node_id":"(obs-[0-9a-f]{64})","digest":"([0-9a-f]{64})"/);
    if (match && !digests.has(match[1])) digests.set(match[1], match[2]);
  }
  return digests;
}

function countRecordMarker(journalText, marker) {
  return observationRecords(journalText).filter((record) => record.includes(marker)).length;
}

async function waitFor(label, predicate, timeoutMs = 25_000) {
  const deadline = Date.now() + timeoutMs;
  let last;
  while (Date.now() < deadline) {
    last = await predicate();
    if (last) return last;
    await new Promise((tick) => setTimeout(tick, 250));
  }
  throw new Error(`timed out waiting for ${label} (last: ${JSON.stringify(last)})`);
}

const text = (page, selector) => page.evaluate((sel) => document.querySelector(sel)?.textContent ?? "", selector);
const count = (page, selector) => page.evaluate((sel) => document.querySelectorAll(sel).length, selector);

const liveChildren = new Set();
process.on("exit", () => {
  for (const child of liveChildren) {
    try {
      child.kill("SIGKILL");
    } catch {
      // already gone
    }
  }
});

// Serve a run dir on an OS-assigned port and resolve the printed local
// inspector URL (the runtime prints it to stderr; both streams are scanned).
// Process output is never buffered, persisted, or included in failure text.
function startServe(runDir) {
  const child = spawn(SEMA_BINARY, ["debug", "serve", runDir, "--port", "0"], {
    stdio: ["ignore", "pipe", "pipe"],
  });
  liveChildren.add(child);
  const url = new Promise((resolvePromise, rejectPromise) => {
    const deadline = setTimeout(
      () => rejectPromise(new Error("sema debug serve did not print its inspector URL within 20s")),
      20_000,
    );
    let pending = "";
    const scan = (chunk) => {
      pending += chunk;
      let newline;
      while ((newline = pending.indexOf("\n")) !== -1) {
        const line = pending.slice(0, newline);
        pending = pending.slice(newline + 1);
        const start = line.indexOf("http://127.0.0.1:");
        if (start !== -1) {
          clearTimeout(deadline);
          resolvePromise(line.slice(start).trim());
          return;
        }
      }
    };
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", scan);
    child.stderr.on("data", scan);
    child.on("exit", (code) => {
      clearTimeout(deadline);
      rejectPromise(new Error(`sema debug serve exited early with status ${code}`));
    });
  });
  return { child, url };
}

function stopServe(child) {
  try {
    child.kill("SIGKILL");
  } catch {
    // already gone
  }
  liveChildren.delete(child);
}

// Build the malformed-run fixture for the fail-closed scenario: a COPY of the
// sealed run whose journal carries exactly one schema-valid but graph-invalid
// observation (a dependency edge retargeted to an undeclared node id). The
// copy's per-line hash chain is recomputed the same way the runtime writes it
// (hash_i = sha256(prev_i || line_prefix_i), seeded from the chain domain), so
// the raw event trail still verifies and only the typed observation layer must
// reject. The seal is removed because a content-tampered sealed run is already
// rejected wholesale at the events layer — this scenario isolates typed-pane
// containment. The pristine-run test keeps the sealed-lifecycle assertion.
// The copy keeps the original directory basename: `DebugRun::open` requires
// the run directory name to equal the manifest run id.
function buildTamperedCopy(runDir, tamperParent) {
  const tamperDir = join(tamperParent, runDir.split("/").at(-1));
  cpSync(runDir, tamperDir, { recursive: true });
  rmSync(join(tamperDir, "completion.json"));
  const journalPath = join(tamperDir, "journal.jsonl");
  const original = readFileSync(journalPath, "utf8");
  const lines = original.split("\n");
  const trailing = lines.at(-1) === "" ? lines.pop() !== undefined : false;
  const targetIndex = lines.reduce(
    (found, line, index) => (line.includes("\"edge_kind\":\"dependency\"") ? index : found),
    -1,
  );
  assert.notEqual(targetIndex, -1, "fixture journal carries dependency edges");
  let chain = createHash("sha256").update("sema.journal-chain/v1").digest();
  let tampered = 0;
  const relinked = lines.map((line, index) => {
    const marker = line.lastIndexOf(",\"prev\":\"");
    assert.notEqual(marker, -1, `journal line ${index + 1} is missing its chain fields`);
    let prefix = line.slice(0, marker);
    if (index === targetIndex) {
      const mutated = prefix.replace(
        /"to":"obs-[0-9a-f]{64}","edge_kind":"dependency"/,
        `"to":"obs-${"f".repeat(64)}","edge_kind":"dependency"`,
      );
      assert.notEqual(mutated, prefix, "tamper target edge found");
      prefix = mutated;
      tampered += 1;
    }
    const previous = chain;
    const hash = createHash("sha256").update(previous).update(prefix, "utf8").digest();
    chain = hash;
    return `${prefix},"prev":"${previous.toString("hex")}","hash":"${hash.toString("hex")}"}`;
  });
  assert.equal(tampered, 1, "exactly one observation line is tampered");
  writeFileSync(journalPath, relinked.join("\n") + (trailing ? "\n" : ""));
  return tamperDir;
}

// Graph circles are appended in first-declaration order, so the journal's
// node-record order maps 1:1 onto `circle.graph-node` DOM order. Pick the
// first declared node whose observation carries a validated source/AST link.
function firstLinkedNodeIndex(journalText) {
  const nodes = journalText
    .split("\n")
    .flatMap((line) => line.split("\"schema\":\"sema.observation/v1\"").slice(1))
    .filter((segment) => segment.includes("\"type\":\"node\""));
  return nodes.findIndex((segment) => segment.includes("\"source_id\":\"source-"));
}

test("sema debug serve browser E2E", { skip: skipReason }, async (t) => {
  ensureSemaBinary();
  const workDir = join(WORK_ROOT, `run-${process.pid}-${Date.now()}`);
  const projectDir = join(workDir, "project");
  const shotsDir = join(workDir, "shots");
  mkdirSync(shotsDir, { recursive: true });
  runFixture(projectDir);
  const runDir = findCircuitRunDir(projectDir);
  assert.ok(existsSync(join(runDir, "completion.json")), "fixture run must be atomically sealed");
  const journalText = readFileSync(join(runDir, "journal.jsonl"), "utf8");
  const journalEvents = journalText.split("\n").filter((line) => line !== "").length;
  assert.equal(countRecordMarker(journalText, "\"type\":\"node\""), EXPECTED_PARENT_NODES);
  for (const [kind, expected] of Object.entries(EXPECTED_PARENT_EDGES)) {
    assert.equal(countRecordMarker(journalText, `"edge_kind":"${kind}"`), expected, `journal ${kind} edges`);
  }
  const artifactDigests = journalArtifactDigests(journalText);
  assert.equal(artifactDigests.size, EXPECTED_AGENTS, "one artifact digest per completed agent");

  const browser = await chromium.launch({ executablePath: browserPath, headless: true });
  try {
    await t.test("pristine sealed run renders graph, digests, spans, stats, sources, and paginates", async () => {
      const serve = startServe(runDir);
      try {
        const url = await serve.url;
        const page = await browser.newPage();
        await page.goto(url, { waitUntil: "domcontentloaded" });

        // Terminal lifecycle presentation: the seal is verified and typed
        // observation state is complete before the terminal label is shown.
        await waitFor("terminal seal badge", async () =>
          (await text(page, "#integrity-badge")).startsWith("Terminal seal verified") || undefined);
        const liveLabel = await text(page, "#live-label");
        assert.ok(
          liveLabel === "Post-mortem" || liveLabel === "Sealed without replay evidence",
          `terminal connection label, got ${JSON.stringify(liveLabel)}`,
        );

        // Computation graph: exact node count and per-kind edge classes,
        // dependency edges rendered dashed.
        await waitFor("graph nodes", async () =>
          (await count(page, "#transition-graph circle.graph-node")) === EXPECTED_GRAPH_NODES || undefined);
        const edgeTotal = Object.values(EXPECTED_GRAPH_EDGES).reduce((sum, value) => sum + value, 0);
        assert.equal(await count(page, "#transition-graph line.graph-edge"), edgeTotal);
        for (const [kind, expected] of Object.entries(EXPECTED_GRAPH_EDGES)) {
          assert.equal(await count(page, `#transition-graph line.graph-edge.${kind}`), expected, `rendered ${kind} edges`);
        }
        const dashed = await page.evaluate(() =>
          [...document.querySelectorAll("#transition-graph line.graph-edge.dependency")]
            .map((line) => line.getAttribute("stroke-dasharray")));
        assert.deepEqual(dashed, Array(EXPECTED_GRAPH_EDGES.dependency).fill("6 4"), "dependency edges are dashed");

        // Per-node sha256 digests in the graph match the run journal exactly.
        const renderedDigests = await page.evaluate(() =>
          [...document.querySelectorAll("#transition-graph text.graph-count")]
            .map((label) => label.textContent.match(/sha256 ([0-9a-f]{12})/)?.[1])
            .filter(Boolean));
        assert.equal(renderedDigests.length, EXPECTED_AGENTS, "every completed agent renders its digest");
        assert.deepEqual(
          [...renderedDigests].sort(),
          [...artifactDigests.values()].map((digest) => digest.slice(0, 12)).sort(),
          "rendered digests equal the journal artifact digests",
        );

        // Timeline spans.
        const timelineNote = await waitFor("timeline spans", async () => {
          const note = await text(page, "#timeline-note");
          return /Showing last \d+ of [\d,]+ closed spans/.test(note) ? note : undefined;
        });
        assert.ok((await count(page, "#timeline rect.event-bar")) > 0, `closed span bars rendered (${timelineNote})`);

        // Statistics panel: every sealed journal event is accepted and counted.
        const statEvents = Number((await text(page, "#stat-events")).replaceAll(",", ""));
        assert.equal(statEvents, journalEvents, "stat-events equals the sealed journal event count");
        assert.ok((await count(page, "#event-rows tr")) > 0, "raw event table renders");

        // Source navigation: pinned snapshot verified, and activating a linked
        // graph node loads the immutable source text.
        await waitFor("verified source snapshot", async () =>
          (await text(page, "#source-facts")).includes("SHA-256 verified") || undefined);
        const linkedNode = firstLinkedNodeIndex(journalText);
        assert.notEqual(linkedNode, -1, "fixture declares at least one source-linked node");
        await page.evaluate((index) =>
          document.querySelectorAll("#transition-graph circle.graph-node")[index]
            ?.dispatchEvent(new MouseEvent("click", { bubbles: true })), linkedNode);
        await waitFor("source navigation", async () => {
          const code = await text(page, "#source-code");
          const notice = await text(page, "#notice");
          return code.includes("circuit fan_out") || notice.includes("no validated immutable source/AST link") || undefined;
        });
        assert.ok(
          (await text(page, "#source-code")).includes("circuit fan_out"),
          "clicking a linked node navigates to the pinned circuit source",
        );

        // Observation pagination past one page via the bounded limit query.
        const pagination = await page.evaluate(async () => {
          const pages = [];
          let after = 0;
          for (let index = 0; index < 100; index += 1) {
            const response = await fetch(`api/observations?after=${after}&limit=10`, { cache: "no-store" });
            if (!response.ok) return { error: `${response.status}` };
            const body = await response.json();
            pages.push({
              count: body.observations.length,
              has_more: body.has_more,
              schema: body.schema,
              cursors: body.observations.map((observation) => observation.cursor),
            });
            after = body.next_after;
            if (!body.has_more) break;
          }
          return { pages };
        });
        assert.equal(pagination.error, undefined, "pagination pages fetch cleanly");
        assert.ok(pagination.pages.length > 1, `pagination crosses page boundaries (${pagination.pages.length} pages)`);
        assert.ok(pagination.pages.slice(0, -1).every((pageInfo) => pageInfo.has_more), "every non-final page reports has_more");
        for (const pageInfo of pagination.pages) assert.equal(pageInfo.schema, "sema.debug.observations/v1");
        const cursors = pagination.pages.flatMap((pageInfo) => pageInfo.cursors);
        assert.deepEqual(cursors, cursors.map((_, index) => index + 1), "typed cursors are contiguous across pages");
        assert.equal(
          cursors.length,
          observationRecords(journalText).length,
          "pagination delivers every typed observation exactly once",
        );

        await page.screenshot({ path: join(shotsDir, "pristine.png"), fullPage: true });
        await page.close();
      } finally {
        stopServe(serve.child);
      }
    });

    await t.test("tampered observation copy fails closed: typed panes freeze, raw events keep rendering", async () => {
      const tamperParent = join(workDir, "tampered");
      mkdirSync(tamperParent, { recursive: true });
      const tamperDir = buildTamperedCopy(runDir, tamperParent);
      const serve = startServe(tamperDir);
      try {
        const url = await serve.url;
        const page = await browser.newPage();
        await page.goto(url, { waitUntil: "domcontentloaded" });

        await waitFor("fail-closed rejection notice", async () =>
          (await text(page, "#notice")).includes("Cross-process observation graph rejected fail-closed") || undefined);
        assert.match(await text(page, "#notice"), /dangling/, "rejection names the dangling dependency edge");
        assert.equal(await text(page, "#integrity-badge"), "Unsealed run · verified prefix only");

        // Raw events keep rendering: the chain-valid trail is fully accepted.
        const statEvents = Number((await text(page, "#stat-events")).replaceAll(",", ""));
        assert.equal(statEvents, journalEvents, "every raw event renders despite typed rejection");
        assert.ok((await count(page, "#event-rows tr")) > 0, "raw event table renders");

        // Typed panes freeze: no accepted topology, no spans — and the state
        // stays frozen across further poll cycles (sticky rejection).
        assert.match(await text(page, "#transition-graph"), /No typed topology observations yet/);
        assert.equal(await text(page, "#timeline-note"), "Waiting for closed typed spans");
        await new Promise((tick) => setTimeout(tick, 2_600));
        assert.match(await text(page, "#transition-graph"), /No typed topology observations yet/, "graph stays frozen");
        assert.equal(await text(page, "#timeline-note"), "Waiting for closed typed spans", "timeline stays frozen");
        assert.ok((await text(page, "#notice")).includes("Cross-process observation graph rejected fail-closed"), "rejection is sticky");
        assert.equal(
          Number((await text(page, "#stat-events")).replaceAll(",", "")),
          journalEvents,
          "raw pane still renders after later polls",
        );

        await page.screenshot({ path: join(shotsDir, "tampered.png"), fullPage: true });
        await page.close();
      } finally {
        stopServe(serve.child);
      }
    });
  } finally {
    await browser.close();
    // Remove fixture and tampered-run state; screenshots stay under ignored
    // runtime state. Serve output was never buffered or persisted, so no
    // attach URL survives, pass or fail.
    rmSync(projectDir, { recursive: true, force: true });
    rmSync(join(workDir, "tampered"), { recursive: true, force: true });
  }
});
