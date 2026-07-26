import { spawn } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { access, lstat, mkdir, mkdtemp, readFile, realpath, rename, rm, symlink, writeFile } from "node:fs/promises";
import { constants as fsConstants } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const viewerDir = dirname(fileURLToPath(import.meta.url));
const biologicalRoot = resolve(viewerDir, "..");
const semaRoot = resolve(viewerDir, "../../..");
const runRoot = join(biologicalRoot, "runs/phase10");
const screenshotRoot = join(runRoot, "screenshots");
const replayRoot = join(runRoot, "visual-regression-replay");
const configuredPublicDataRoot = resolve(viewerDir, "public/data");
const acceptBaseline = process.argv.includes("--accept-baseline");
const replaceBaseline = process.argv.includes("--replace-baseline");
const refreshReference = process.argv.includes("--refresh-reference");
const lifecycleProbe = process.argv.find((argument) => argument.startsWith("--lifecycle-probe="))?.split("=", 2)[1];
const validatorRunId = randomUUID();
const validatorSessionId = randomUUID();
const captureId = randomUUID();
const captureStackId = randomUUID();
const captureStartedAt = new Date().toISOString();
let previewOrigin = "http://127.0.0.1:4177";
let semaPort = 8791;
let semaStatusUrl = `http://127.0.0.1:${semaPort}/api/sema/status`;
const chromePath = process.env.CHROME_BIN ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const profileText = await readFile(join(biologicalRoot, "phase10.toml"), "utf8");
// Read the exact single-line profile identifier from the TOML document.
const profileId = profileText.match(/^profile_id = "([^"]+)"$/m)?.[1];
// Read a lowercase SHA-256 metadata digest from its exact TOML assignment.
const referenceMetadataSha256 = profileText.match(/^metadata_sha256 = "([a-f0-9]{64})"$/m)?.[1];
// Read a lowercase SHA-256 bundle digest from its exact TOML assignment.
const configuredBundleSha256 = profileText.match(/^bundle_sha256 = "([a-f0-9]{64})"$/m)?.[1];
// Read the quoted local preview path from its exact TOML assignment.
const referencePreviewPath = profileText.match(/^local_preview_path = "([^"]+)"$/m)?.[1];
// Read the quoted capture-trust classification from its exact TOML assignment.
const captureProvenanceTrust = profileText.match(/^capture_provenance_trust = "([^"]+)"$/m)?.[1];
const validatorSourceSha256 = sha256(await readFile(fileURLToPath(import.meta.url)));
const profileSha256 = sha256(Buffer.from(profileText));
const threshold = (name) => {
  // Read a non-negative decimal threshold from an exact TOML assignment named by the caller.
  const value = Number(profileText.match(new RegExp(`^${name} = ([0-9.]+)$`, "m"))?.[1]);
  if (!Number.isFinite(value)) throw new Error(`Phase 10 threshold ${name} is absent`);
  return value;
};
const thresholds = {
  minimumFps: threshold("minimum_scale_fps"),
  interactionHz: threshold("interaction_hz"),
  interactionResidualMs: threshold("maximum_interaction_interval_residual_ms"),
  updateHz: threshold("canonical_update_hz"),
  updateResidualMs: threshold("maximum_canonical_update_interval_residual_ms"),
  pickP95Ms: threshold("maximum_pick_p95_ms"),
  droppedFrames: threshold("maximum_dropped_frames_per_scale"),
  minimumFrames: threshold("minimum_scale_frame_samples"),
  maximumEvidenceBytes: threshold("maximum_evidence_bytes"),
  buildMs: threshold("build_timeout_ms"),
  serviceStartMs: threshold("service_start_timeout_ms"),
  readinessMs: threshold("readiness_timeout_ms"),
  cdpConnectMs: threshold("cdp_connect_timeout_ms"),
  cdpRequestMs: threshold("cdp_request_timeout_ms"),
  groupShutdownMs: threshold("group_shutdown_timeout_ms"),
  remoteRefreshMs: threshold("remote_refresh_timeout_ms"),
};
const scales = ["atomic", "molecular", "cellular", "tissue"];
const scalePresets = { atomic: 15, molecular: 130, cellular: 445, tissue: 585 };
// Isolate the TOML screenshot table up to the next table header or end of file.
const screenshotSection = profileText.match(/\[screenshots\]\n([\s\S]*?)(?:\n\[|$)/)?.[1] ?? "";
const screenshotBaselines = Object.fromEntries(scales.map((scale) => {
  // Read the lowercase SHA-256 baseline assigned to this exact scale name.
  const digest = screenshotSection.match(new RegExp(`^${scale} = "([a-f0-9]{64})"$`, "m"))?.[1];
  if (!digest) throw new Error(`Phase 10 screenshot baseline ${scale} is absent`);
  return [scale, digest];
}));
const shutdownController = new AbortController();
let receivedSignal = null;
let browserCdp;
let pageSession;
let pageTargetId;
let chromeProfile;
const targetSessions = new Map();
const targetSetup = new Map();
const supportedTargetTypes = new Set(["page", "iframe", "worker", "shared_worker", "service_worker"]);
const networkRequests = {
  blocked: [],
  allowed: new Map(),
  responses: new Map(),
  completed: new Map(),
  failed: new Map(),
  detached_targets: [],
};
let bundleManifest = null;
let bundleSha256 = null;
let allowedRequestContracts = [];
let qualifiedControlContracts = [];

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

function isPathInside(root, candidate) {
  const remainder = relative(root, candidate);
  return remainder !== "" && !remainder.startsWith(`..${sep}`) && remainder !== ".." && !isAbsolute(remainder);
}

async function rejectSymlinkComponents(root, candidate, allowMissingLeaf) {
  const remainder = relative(root, candidate);
  assert(remainder === "" || isPathInside(root, candidate), "Pinned reference preview escaped the canonical public-data root");
  const components = remainder === "" ? [] : remainder.split(sep);
  let cursor = root;
  for (let index = 0; index < components.length; index += 1) {
    cursor = join(cursor, components[index]);
    try {
      const status = await lstat(cursor);
      assert(!status.isSymbolicLink(), "Pinned reference preview contains a symlink component");
    } catch (error) {
      if (allowMissingLeaf && index === components.length - 1 && error?.code === "ENOENT") return;
      throw error;
    }
  }
}

async function resolvePinnedPreview(configuredPath, mode = "read", rootPath = configuredPublicDataRoot) {
  assert(typeof configuredPath === "string" && configuredPath.length > 0, "Pinned reference preview path is absent");
  // Reject Windows drive-absolute paths on every platform; Node's POSIX isAbsolute does not recognize them.
  assert(!isAbsolute(configuredPath) && !/^[A-Za-z]:[\\/]/.test(configuredPath) && !configuredPath.startsWith("\\\\"), "Pinned reference preview path must be relative");
  // Treat either slash style as a path boundary so traversal cannot hide behind Windows separators.
  const components = configuredPath.split(/[\\/]/);
  assert(!components.includes(".."), "Pinned reference preview path contains traversal");
  assert(components[0] === "viewer" && components[1] === "public" && components[2] === "data" && components.length > 3, "Pinned reference preview path is outside viewer/public/data");
  const canonicalRoot = await realpath(rootPath);
  assert(resolve(rootPath) === canonicalRoot, "Viewer public-data root must not be a symlink");
  const candidate = resolve(canonicalRoot, ...components.slice(3));
  assert(isPathInside(canonicalRoot, candidate), "Pinned reference preview path escaped by prefix confusion");
  await rejectSymlinkComponents(canonicalRoot, candidate, mode === "write");
  if (mode === "read") {
    const canonicalCandidate = await realpath(candidate);
    assert(isPathInside(canonicalRoot, canonicalCandidate), "Pinned reference preview symlink escaped the canonical root");
  } else {
    const canonicalParent = await realpath(dirname(candidate));
    assert(canonicalParent === canonicalRoot || isPathInside(canonicalRoot, canonicalParent), "Pinned reference preview parent escaped the canonical root");
  }
  const publicRelative = relative(resolve(viewerDir, "public"), candidate).split(sep).join("/");
  assert(!publicRelative.startsWith("../"), "Pinned reference preview served path escaped viewer/public");
  return { filePath: candidate, servedPath: `/${publicRelative}` };
}

function sleep(milliseconds) {
  return new Promise((resolveDelay) => setTimeout(resolveDelay, milliseconds));
}

function abortError(signal = shutdownController.signal) {
  return signal.reason instanceof Error ? signal.reason : new Error("Phase 10 validation aborted");
}

function delay(milliseconds, signal = shutdownController.signal) {
  if (signal.aborted) return Promise.reject(abortError(signal));
  return new Promise((resolveDelay, rejectDelay) => {
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", onAbort);
      resolveDelay();
    }, milliseconds);
    const onAbort = () => {
      clearTimeout(timer);
      rejectDelay(abortError(signal));
    };
    signal.addEventListener("abort", onAbort, { once: true });
  });
}

function withDeadline(promise, timeoutMs, message, signal = shutdownController.signal) {
  if (signal.aborted) return Promise.reject(abortError(signal));
  return new Promise((resolveDeadline, rejectDeadline) => {
    const timer = setTimeout(() => {
      cleanupDeadline();
      rejectDeadline(new Error(`${message} after ${timeoutMs} ms`));
    }, timeoutMs);
    const onAbort = () => {
      cleanupDeadline();
      rejectDeadline(abortError(signal));
    };
    const cleanupDeadline = () => {
      clearTimeout(timer);
      signal.removeEventListener("abort", onAbort);
    };
    signal.addEventListener("abort", onAbort, { once: true });
    Promise.resolve(promise).then(
      (value) => {
        cleanupDeadline();
        resolveDeadline(value);
      },
      (error) => {
        cleanupDeadline();
        rejectDeadline(error);
      },
    );
  });
}

function canonicalJson(value) {
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(",")}]`;
  if (value !== null && typeof value === "object") {
    return `{${Object.keys(value).sort().map((key) => `${JSON.stringify(key)}:${canonicalJson(value[key])}`).join(",")}}`;
  }
  return JSON.stringify(value);
}

function selfDigest(record) {
  const canonical = Object.fromEntries(Object.entries(record).filter(([key]) => key !== "evidence_sha256"));
  return sha256(Buffer.from(canonicalJson(canonical)));
}

async function exists(path) {
  try {
    await access(path, fsConstants.F_OK);
    return true;
  } catch {
    return false;
  }
}

async function fetchBytes(url, timeoutMs = 30_000) {
  const signal = AbortSignal.any([AbortSignal.timeout(timeoutMs), shutdownController.signal]);
  const response = await fetch(url, { cache: "no-store", signal });
  if (!response.ok) throw new Error(`${url} returned ${response.status}`);
  return { bytes: Buffer.from(await response.arrayBuffer()), headers: response.headers };
}

async function fetchJson(url, timeoutMs = 5_000) {
  const { bytes } = await fetchBytes(url, timeoutMs);
  return JSON.parse(bytes.toString("utf8"));
}

async function poll(readValue, accept, message, timeoutMs = 30_000, intervalMs = 100) {
  const deadline = Date.now() + timeoutMs;
  let lastValue;
  let lastError;
  while (Date.now() < deadline) {
    try {
      lastValue = await readValue();
      if (accept(lastValue)) return lastValue;
    } catch (error) {
      lastError = error;
    }
    await delay(intervalMs);
  }
  const detail = lastError instanceof Error ? `: ${lastError.message}` : lastValue === undefined ? "" : `: ${JSON.stringify(lastValue).slice(0, 2_000)}`;
  throw new Error(`${message}${detail}`);
}

class ProcessGroupOwner {
  constructor() {
    this.groups = new Map();
    this.launches = [];
  }

  spawn(role, command, args, cwd, stdio = ["ignore", "ignore", "ignore"], env = process.env) {
    if (shutdownController.signal.aborted) throw abortError();
    const child = spawn(command, args, { cwd, stdio, env, detached: true });
    assert(Number.isInteger(child.pid) && child.pid > 0, `${role} did not publish a process-group id`);
    const record = {
      role,
      command,
      child,
      groupId: child.pid,
      launchedAt: new Date().toISOString(),
      exited: false,
      exitCode: null,
      exitSignal: null,
    };
    this.groups.set(record.groupId, record);
    this.launches.push(record);
    child.once("exit", (code, signal) => {
      record.exited = true;
      record.exitCode = code;
      record.exitSignal = signal;
    });
    return record;
  }

  groupAlive(groupId) {
    try {
      process.kill(-groupId, 0);
      return true;
    } catch (error) {
      if (error?.code === "ESRCH") return false;
      if (error?.code === "EPERM") return true;
      throw error;
    }
  }

  signalGroup(record, signal) {
    try {
      process.kill(-record.groupId, signal);
    } catch (error) {
      if (error?.code !== "ESRCH") throw error;
    }
  }

  waitForExit(record) {
    if (record.exited) return Promise.resolve({ code: record.exitCode, signal: record.exitSignal });
    return new Promise((resolveExit, rejectExit) => {
      const onError = (error) => {
        record.child.off("exit", onExit);
        rejectExit(error);
      };
      const onExit = (code, signal) => {
        record.child.off("error", onError);
        resolveExit({ code, signal });
      };
      record.child.once("error", onError);
      record.child.once("exit", onExit);
    });
  }

  async waitForGroupGone(record, timeoutMs) {
    const deadline = Date.now() + timeoutMs;
    while (this.groupAlive(record.groupId) && Date.now() < deadline) await sleep(25);
    return !this.groupAlive(record.groupId);
  }

  async terminate(record) {
    if (!this.groups.has(record.groupId)) return;
    this.signalGroup(record, "SIGTERM");
    let gone = await this.waitForGroupGone(record, thresholds.groupShutdownMs);
    if (!gone) {
      this.signalGroup(record, "SIGKILL");
      gone = await this.waitForGroupGone(record, thresholds.groupShutdownMs);
    }
    const cleanupSignal = new AbortController().signal;
    let reapError = null;
    try {
      await withDeadline(
        this.waitForExit(record),
        thresholds.groupShutdownMs,
        `${record.role} direct child reap deadline expired`,
        cleanupSignal,
      );
    } catch (error) {
      reapError = error;
    }
    this.groups.delete(record.groupId);
    assert(gone, `${record.role} process group ${record.groupId} survived shutdown`);
    if (reapError) throw reapError;
  }

  async run(role, command, args, cwd, timeoutMs, stdio = "inherit", env = process.env) {
    const record = this.spawn(role, command, args, cwd, stdio, env);
    try {
      const result = await withDeadline(
        this.waitForExit(record),
        timeoutMs,
        `${role} process deadline expired`,
      );
      if (result.code !== 0) throw new Error(`${role} exited with ${result.code ?? result.signal}`);
    } finally {
      await this.terminate(record);
    }
  }

  async terminateAll() {
    const records = [...this.groups.values()].reverse();
    await Promise.allSettled(records.map((record) => this.terminate(record)));
    const survivors = records.filter((record) => this.groupAlive(record.groupId));
    assert(survivors.length === 0, `Owned process groups survived: ${survivors.map((record) => record.groupId).join(",")}`);
  }

  provenance() {
    return this.launches.map((record) => ({
      role: record.role,
      process_group_id: record.groupId,
      launched_at: record.launchedAt,
    }));
  }
}

const processOwner = new ProcessGroupOwner();

async function ensureProductionBuild() {
  const tsc = join(viewerDir, "node_modules/typescript/bin/tsc");
  const vite = join(viewerDir, "node_modules/vite/bin/vite.js");
  await processOwner.run("typecheck", process.execPath, [tsc, "--noEmit"], viewerDir, thresholds.buildMs);
  await processOwner.run("production-build", process.execPath, [vite, "build"], viewerDir, thresholds.buildMs);
}

function resolveBundleReference(reference, fromServedPath) {
  const value = reference.trim();
  if (!value || value.startsWith("#") || value.toLowerCase().startsWith("%23") || value.startsWith("data:")) return null;
  const parsed = new URL(value, `http://phase10-bundle.invalid${fromServedPath}`);
  if (parsed.origin !== "http://phase10-bundle.invalid") return null;
  assert(parsed.search === "" && parsed.hash === "", `Production bundle reference is not a canonical local path: ${reference}`);
  const decodedPath = decodeURIComponent(parsed.pathname);
  assert(decodedPath === parsed.pathname && decodedPath.startsWith("/") && !decodedPath.includes(".."), `Production bundle reference is not confined: ${reference}`);
  return decodedPath;
}

function bundleReferences(servedPath, text) {
  const references = [];
  const patterns = servedPath.endsWith(".html")
    ? [/<script\b[^>]*\bsrc=["']([^"']+)["'][^>]*>/gi, /<link\b[^>]*\brel=["']stylesheet["'][^>]*\bhref=["']([^"']+)["'][^>]*>/gi]
    : servedPath.endsWith(".css")
      ? [/url\(\s*["']?([^"')]+)["']?\s*\)/gi]
      : servedPath.endsWith(".js")
        ? [/\bimport\s*\(\s*["']([./][^"']+)["']\s*\)/g, /\bfrom\s*["']([./][^"']+)["']/g, /new URL\(\s*["']([./][^"']+)["']\s*,\s*import\.meta\.url\s*\)/g]
        : [];
  for (const pattern of patterns) {
    for (const match of text.matchAll(pattern)) {
      const path = resolveBundleReference(match[1], servedPath);
      if (path) references.push(path);
    }
  }
  return references;
}

async function createBundleManifest(referenceServedPath) {
  const distRoot = resolve(viewerDir, "dist");
  const pending = ["/index.html"];
  const requiredDataPaths = ["/data/scene.json", "/data/scene.json.sha256", referenceServedPath];
  pending.push(...requiredDataPaths);
  const entries = new Map();
  while (pending.length > 0) {
    const servedPath = pending.shift();
    if (entries.has(servedPath)) continue;
    assert(servedPath.startsWith("/") && !servedPath.includes(".."), `Bundle manifest path is not canonical: ${servedPath}`);
    const filePath = resolve(distRoot, `.${servedPath}`);
    assert(isPathInside(distRoot, filePath), `Bundle manifest path escaped dist: ${servedPath}`);
    const bytes = await readFile(filePath);
    if (servedPath.startsWith("/data/")) {
      const sourceBytes = await readFile(resolve(viewerDir, `public${servedPath}`));
      assert(bytes.equals(sourceBytes), `Served dist asset differs from its public-data provenance source: ${servedPath}`);
    }
    entries.set(servedPath, {
      path: `viewer/dist${servedPath}`,
      served_path: servedPath,
      byte_length: bytes.length,
      sha256: sha256(bytes),
    });
    if (servedPath.endsWith(".html") || servedPath.endsWith(".css") || servedPath.endsWith(".js")) {
      pending.push(...bundleReferences(servedPath, bytes.toString("utf8")));
    }
  }
  const orderedEntries = [...entries.values()].sort((left, right) => left.path.localeCompare(right.path));
  assert(orderedEntries.some((entry) => entry.path === "viewer/dist/index.html"), "Bundle manifest omits dist/index.html");
  assert(orderedEntries.some((entry) => entry.path.endsWith(".css")), "Bundle manifest omits production CSS");
  assert(orderedEntries.some((entry) => entry.path.endsWith(".js")), "Bundle manifest omits production JavaScript");
  assert(requiredDataPaths.every((path) => orderedEntries.some((entry) => entry.served_path === path)), "Bundle manifest omits a consumed local data asset");
  return { schema: "sema.phase10-viewer-bundle-manifest/v1", entries: orderedEntries };
}

function requestContractKey(contract) {
  return `${contract.origin}\0${contract.method}\0${contract.path}\0${contract.search}`;
}

function configureAllowedRequestContracts() {
  const staticPaths = bundleManifest.entries
    .map((entry) => entry.served_path)
    .filter((path) => path !== "/index.html");
  qualifiedControlContracts = [
    { origin: previewOrigin, method: "POST", path: "/api/sema/program", search: "" },
    { origin: previewOrigin, method: "POST", path: "/api/sema/cortex/propose", search: "" },
  ].sort((left, right) => requestContractKey(left).localeCompare(requestContractKey(right)));
  allowedRequestContracts = [
    { origin: previewOrigin, method: "GET", path: "/", search: "" },
    { origin: previewOrigin, method: "GET", path: "/", search: "?phase10-viewer=disabled" },
    { origin: previewOrigin, method: "GET", path: "/", search: "?phase10-capture=paused" },
    ...staticPaths.map((path) => ({ origin: previewOrigin, method: "GET", path, search: "" })),
    { origin: previewOrigin, method: "GET", path: "/api/sema/status", search: "" },
    { origin: previewOrigin, method: "POST", path: "/api/sema/step", search: "" },
    { origin: previewOrigin, method: "POST", path: "/api/sema/intervene", search: "" },
    { origin: previewOrigin, method: "POST", path: "/api/sema/molecule", search: "" },
    { origin: previewOrigin, method: "POST", path: "/api/sema/molecule/step", search: "" },
    ...qualifiedControlContracts,
  ].sort((left, right) => requestContractKey(left).localeCompare(requestContractKey(right)));
  const keys = allowedRequestContracts.map(requestContractKey);
  assert(new Set(keys).size === keys.length, "Exact browser request contracts contain a duplicate");
}

async function ensureSema() {
  for (; semaPort <= 8801; semaPort += 1) {
    semaStatusUrl = `http://127.0.0.1:${semaPort}/api/sema/status`;
    try {
      await fetchBytes(semaStatusUrl, 250);
    } catch {
      break;
    }
  }
  assert(semaPort <= 8801, "No bounded local port is available for a fresh Sema stack");
  const sema = join(semaRoot, "target/debug/sema");
  if (!(await exists(sema))) {
    await processOwner.run("sema-build", "cargo", ["build", "-q", "-p", "sema-cli"], semaRoot, thresholds.buildMs);
  }
  const record = processOwner.spawn(
    "sema",
    sema,
    ["run", "examples/biological-computer", "--", "--live", "--port", String(semaPort)],
    semaRoot,
  );
  await poll(
    () => fetchJson(semaStatusUrl, 1_000),
    (status) => status.schema === "sema.biological-live-status/v1" && status.sequence >= 0,
    "Sema live service did not become ready",
    thresholds.readinessMs,
    250,
  );
  return record;
}

async function ensurePreview() {
  let previewPort = 4177;
  for (; previewPort <= 4187; previewPort += 1) {
    previewOrigin = `http://127.0.0.1:${previewPort}`;
    try {
      await fetchBytes(previewOrigin, 1_000);
    } catch {
      break;
    }
  }
  assert(previewPort <= 4187, "No bounded local port is available for production preview");
  const vite = join(viewerDir, "node_modules/vite/bin/vite.js");
  const record = processOwner.spawn(
    "vite",
    process.execPath,
    [vite, "preview", "--host", "127.0.0.1", "--port", String(previewPort), "--strictPort"],
    viewerDir,
    ["ignore", "ignore", "ignore"],
    { ...process.env, SEMA_ORIGIN: `http://127.0.0.1:${semaPort}` },
  );
  await poll(
    async () => (await fetchBytes(previewOrigin, 1_000)).bytes.toString("utf8"),
    // Recognize Vite's hashed production entry script in the preview HTML.
    (html) => /\/assets\/index-[^"']+\.js/.test(html),
    "Production preview did not become ready",
    thresholds.readinessMs,
    100,
  );
  return record;
}

class CdpConnection {
  constructor(socket) {
    this.socket = socket;
    this.nextId = 1;
    this.pending = new Map();
    this.handlers = new Map();
    this.closed = false;
    this.failure = null;
    socket.addEventListener("message", (event) => {
      try {
        const message = JSON.parse(String(event.data));
        if (!message.id) {
          for (const handler of this.handlers.get(message.method) ?? []) {
            Promise.resolve(handler(message.params ?? {}, message.sessionId)).catch((error) => {
              this.fail(error instanceof Error ? error : new Error(String(error)));
            });
          }
          return;
        }
        const pending = this.pending.get(message.id);
        if (!pending) return;
        this.pending.delete(message.id);
        pending.cleanup();
        if (message.error) pending.reject(new Error(`${pending.method}: ${message.error.message}`));
        else pending.resolve(message.result);
      } catch (error) {
        this.fail(error instanceof Error ? error : new Error(String(error)));
      }
    });
    socket.addEventListener("error", () => this.fail(new Error("Chrome CDP WebSocket failed")));
    socket.addEventListener("close", () => this.fail(new Error("Chrome CDP WebSocket closed")));
  }

  static async connect(url) {
    const socket = new WebSocket(url);
    try {
      await withDeadline(new Promise((resolveOpen, rejectOpen) => {
        const onOpen = () => {
          socket.removeEventListener("error", onError);
          resolveOpen();
        };
        const onError = () => {
          socket.removeEventListener("open", onOpen);
          rejectOpen(new Error("Chrome CDP WebSocket failed before opening"));
        };
        socket.addEventListener("open", onOpen, { once: true });
        socket.addEventListener("error", onError, { once: true });
      }), thresholds.cdpConnectMs, "Chrome CDP WebSocket connection deadline expired");
      return new CdpConnection(socket);
    } catch (error) {
      socket.close();
      throw error;
    }
  }

  fail(error) {
    if (this.closed) return;
    this.closed = true;
    this.failure = error;
    for (const pending of this.pending.values()) {
      pending.cleanup();
      pending.reject(error);
    }
    this.pending.clear();
  }

  on(method, handler) {
    const handlers = this.handlers.get(method) ?? [];
    handlers.push(handler);
    this.handlers.set(method, handlers);
  }

  send(method, params = {}, sessionId) {
    if (this.closed || this.socket.readyState !== 1) {
      return Promise.reject(new Error(`${method}: Chrome CDP WebSocket is not open (${this.failure?.message ?? "closed"})`));
    }
    const id = this.nextId++;
    return new Promise((resolveSend, rejectSend) => {
      const onAbort = () => {
        const pending = this.pending.get(id);
        if (!pending) return;
        this.pending.delete(id);
        pending.cleanup();
        rejectSend(abortError());
      };
      const timer = setTimeout(() => {
        const pending = this.pending.get(id);
        if (!pending) return;
        this.pending.delete(id);
        pending.cleanup();
        rejectSend(new Error(`${method}: CDP request deadline expired after ${thresholds.cdpRequestMs} ms`));
      }, thresholds.cdpRequestMs);
      const cleanup = () => {
        clearTimeout(timer);
        shutdownController.signal.removeEventListener("abort", onAbort);
      };
      this.pending.set(id, { method, resolve: resolveSend, reject: rejectSend, cleanup });
      shutdownController.signal.addEventListener("abort", onAbort, { once: true });
      try {
        this.socket.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }));
      } catch (error) {
        this.pending.delete(id);
        cleanup();
        rejectSend(error);
      }
    });
  }

  async close() {
    this.fail(new Error("Chrome CDP WebSocket closed by validator"));
    if (this.socket.readyState === 3) return;
    const closed = new Promise((resolveClose) => this.socket.addEventListener("close", resolveClose, { once: true }));
    this.socket.close();
    await withDeadline(
      closed,
      thresholds.cdpConnectMs,
      "Chrome CDP WebSocket close deadline expired",
      new AbortController().signal,
    ).catch(() => undefined);
  }
}

function classifyRequest(value, method) {
  let url;
  try {
    url = new URL(value);
  } catch {
    return { allowed: false, reason: "malformed_url" };
  }
  const normalizedMethod = String(method ?? "GET").toUpperCase();
  if (url.protocol === "about:") {
    return url.href === "about:blank" && normalizedMethod === "GET"
      ? { allowed: true, reason: "internal_about_blank" }
      : { allowed: false, reason: "unapproved_internal_url" };
  }
  if (url.protocol === "data:") {
    return normalizedMethod === "GET"
      ? { allowed: true, reason: "manifest_embedded_data" }
      : { allowed: false, reason: "unapproved_internal_url" };
  }
  if (url.protocol === "blob:") {
    return url.origin === previewOrigin && normalizedMethod === "GET"
      ? { allowed: true, reason: "same_origin_worker_bootstrap" }
      : { allowed: false, reason: "unapproved_blob_origin" };
  }
  if (url.protocol === "ws:" || url.protocol === "wss:") return { allowed: false, reason: "websocket_forbidden" };
  if (url.protocol !== "http:" && url.protocol !== "https:") return { allowed: false, reason: "protocol_forbidden" };
  const contract = allowedRequestContracts.find((candidate) => candidate.origin === url.origin
    && candidate.method === normalizedMethod
    && candidate.path === url.pathname
    && candidate.search === url.search);
  return contract ? { allowed: true, reason: "exact_contract" } : { allowed: false, reason: "outside_exact_contract" };
}

async function configureAttachedTarget(sessionId, targetInfo, waitingForDebugger) {
  assert(sessionId && targetInfo?.targetId, "Chrome attached a target without a governed identity");
  assert(supportedTargetTypes.has(targetInfo.type), `Chrome attached an unsupported target type: ${targetInfo.type} (${targetInfo.url})`);
  assert(!targetSessions.has(sessionId), `Chrome reused attached session ${sessionId}`);
  const record = {
    session_id: sessionId,
    target_id: targetInfo.targetId,
    target_type: targetInfo.type,
    initial_url: targetInfo.url,
    policy_mechanism: "",
    policy_installed: false,
    resumed: false,
  };
  targetSessions.set(sessionId, record);
  await browserCdp.send("Network.enable", {}, sessionId);
  if (["worker", "shared_worker", "service_worker"].includes(targetInfo.type)) {
    await browserCdp.send("Network.setBlockedURLs", { urls: ["http://*", "https://*", "ws://*", "wss://*"] }, sessionId);
    record.policy_mechanism = "network_block_all_worker_before_resume";
  } else {
    await browserCdp.send("Network.setBlockedURLs", { urls: ["ws://*", "wss://*"] }, sessionId);
    await browserCdp.send("Fetch.enable", { patterns: [{ urlPattern: "*", requestStage: "Request" }] }, sessionId);
    record.policy_mechanism = "fetch_request_pause_exact_contract";
  }
  await browserCdp.send("Target.setAutoAttach", {
    autoAttach: true,
    waitForDebuggerOnStart: true,
    flatten: true,
  }, sessionId);
  record.policy_installed = true;
  if (waitingForDebugger) await browserCdp.send("Runtime.runIfWaitingForDebugger", {}, sessionId);
  record.resumed = true;
  return record;
}

function allowedRequestProvenance(request, reason, previous = null) {
  const body = Buffer.from(request.postData ?? "", "utf8");
  const requestBodyByteLength = body.length > 0 ? body.length : previous?.request_body_byte_length ?? 0;
  const requestBodySha256 = body.length > 0 ? sha256(body) : previous?.request_body_sha256 ?? null;
  return {
    url: request.url,
    method: request.method,
    reason,
    request_body_byte_length: requestBodyByteLength,
    request_body_sha256: requestBodySha256,
  };
}

function installOfflineRequestPolicy() {
  browserCdp.on("Target.attachedToTarget", (event) => {
    const setup = configureAttachedTarget(event.sessionId, event.targetInfo, event.waitingForDebugger);
    targetSetup.set(event.sessionId, setup);
    return setup;
  });
  browserCdp.on("Target.detachedFromTarget", (event) => {
    const record = targetSessions.get(event.sessionId);
    assert(record && record.target_id === event.targetId, "Chrome detached an unknown or mismatched governed target");
    record.detached = true;
    networkRequests.detached_targets.push({ session_id: event.sessionId, target_id: event.targetId, target_type: record.target_type });
  });
  browserCdp.on("Target.targetCrashed", (event, sessionId) => {
    throw new Error(`Chrome target crashed unexpectedly (${sessionId ?? "browser"}:${event.targetId})`);
  });
  browserCdp.on("Fetch.requestPaused", async (event, sessionId) => {
    const target = targetSessions.get(sessionId);
    assert(target?.policy_installed, "Chrome emitted a request outside a governed target policy");
    const decision = classifyRequest(event.request.url, event.request.method);
    const requestId = event.networkId ?? event.requestId;
    if (decision.allowed) {
      const key = `${sessionId}:${requestId}`;
      networkRequests.allowed.set(key, allowedRequestProvenance(event.request, decision.reason, networkRequests.allowed.get(key)));
      await browserCdp.send("Fetch.continueRequest", { requestId: event.requestId }, sessionId);
      return;
    }
    networkRequests.blocked.push({
      url: event.request.url,
      method: event.request.method,
      rejection_reason: decision.reason,
      resource_type: event.resourceType,
      request_id: requestId,
      session_id: sessionId,
      target_id: target.target_id,
      target_type: target.target_type,
    });
    await browserCdp.send("Fetch.failRequest", { requestId: event.requestId, errorReason: "BlockedByClient" }, sessionId);
  });
  browserCdp.on("Network.requestWillBeSent", (event, sessionId) => {
    const target = targetSessions.get(sessionId);
    assert(target?.policy_installed, "Chrome emitted a request outside a governed target policy");
    const decision = classifyRequest(event.request.url, event.request.method);
    if (decision.allowed) {
      const key = `${sessionId}:${event.requestId}`;
      networkRequests.allowed.set(key, allowedRequestProvenance(event.request, decision.reason, networkRequests.allowed.get(key)));
      return;
    }
    if (!networkRequests.blocked.some((request) => request.request_id === event.requestId && request.session_id === sessionId)) {
      networkRequests.blocked.push({
        url: event.request.url,
        method: event.request.method,
        rejection_reason: decision.reason,
        resource_type: event.type,
        request_id: event.requestId,
        session_id: sessionId,
        target_id: target.target_id,
        target_type: target.target_type,
      });
    }
  });
  browserCdp.on("Network.webSocketCreated", (event, sessionId) => {
    const target = targetSessions.get(sessionId);
    assert(target?.policy_installed, "Chrome created a WebSocket outside a governed target policy");
    const decision = classifyRequest(event.url, "GET");
    assert(!decision.allowed, `WebSocket unexpectedly matched an allowed request contract: ${event.url}`);
    if (!networkRequests.blocked.some((request) => request.request_id === event.requestId && request.session_id === sessionId)) {
      networkRequests.blocked.push({
        url: event.url,
        method: "GET",
        rejection_reason: decision.reason,
        resource_type: "WebSocket",
        request_id: event.requestId,
        session_id: sessionId,
        target_id: target.target_id,
        target_type: target.target_type,
      });
    }
  });
  browserCdp.on("Network.responseReceived", (event, sessionId) => {
    const target = targetSessions.get(sessionId);
    assert(target?.policy_installed, "Chrome emitted a response outside a governed target policy");
    const allowed = networkRequests.allowed.get(`${sessionId}:${event.requestId}`);
    const responseDecision = classifyRequest(event.response.url, allowed?.method ?? "GET");
    assert(allowed?.url === event.response.url || (responseDecision.allowed && responseDecision.reason !== "exact_contract"), `Chrome completed a response outside the exact request contract: ${event.response.url}`);
    networkRequests.responses.set(event.requestId, {
      request_id: event.requestId,
      url: event.response.url,
      method: allowed?.method ?? "GET",
      status: event.response.status,
      mime_type: event.response.mimeType,
      from_disk_cache: event.response.fromDiskCache,
      from_service_worker: event.response.fromServiceWorker,
      session_id: sessionId,
      target_id: target.target_id,
      target_type: target.target_type,
    });
  });
  browserCdp.on("Network.loadingFinished", (event, sessionId) => {
    const target = targetSessions.get(sessionId);
    assert(target?.policy_installed, "Chrome completed a request outside a governed target policy");
    networkRequests.completed.set(event.requestId, event.encodedDataLength);
  });
  browserCdp.on("Network.loadingFailed", (event, sessionId) => {
    const target = targetSessions.get(sessionId);
    assert(target?.policy_installed, "Chrome failed a request outside a governed target policy");
    networkRequests.failed.set(event.requestId, {
      session_id: sessionId,
      target_id: target.target_id,
      target_type: target.target_type,
      error_text: event.errorText,
      canceled: event.canceled ?? false,
      blocked_reason: event.blockedReason ?? null,
    });
  });
}

async function launchChrome() {
  assert(await exists(chromePath), `Chrome is unavailable at ${chromePath}`);
  chromeProfile = await mkdtemp(join(tmpdir(), "sema-phase10-chrome-"));
  const record = processOwner.spawn("chrome", chromePath, [
    "--headless=new",
    "--remote-debugging-port=0",
    `--user-data-dir=${chromeProfile}`,
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-extensions",
    "--disable-component-extensions-with-background-pages",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-renderer-backgrounding",
    "--force-device-scale-factor=1",
    "--use-angle=metal",
    "--proxy-server=127.0.0.1:9",
    "--proxy-bypass-list=127.0.0.1",
    "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
    "--window-size=1440,1000",
    "about:blank",
  ], viewerDir, ["ignore", "ignore", "pipe"]);
  const child = record.child;
  const websocketUrl = await withDeadline(new Promise((resolveUrl, rejectUrl) => {
    let diagnostic = "";
    child.stderr.on("data", (chunk) => {
      diagnostic = `${diagnostic}${chunk.toString("utf8")}`.slice(-65_536);
      // Extract Chrome's complete DevTools WebSocket endpoint from its readiness line.
      const match = diagnostic.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (match) resolveUrl(match[1]);
    });
    child.once("exit", (code, signal) => {
      rejectUrl(new Error(`Chrome exited before CDP was ready (${code ?? signal})`));
    });
  }), thresholds.serviceStartMs, "Chrome CDP endpoint readiness deadline expired");
  browserCdp = await CdpConnection.connect(websocketUrl);
  installOfflineRequestPolicy();
  await browserCdp.send("Target.setAutoAttach", {
    autoAttach: true,
    waitForDebuggerOnStart: true,
    flatten: true,
  });
  const created = await browserCdp.send("Target.createTarget", { url: "about:blank" });
  pageTargetId = created.targetId;
  pageSession = await poll(
    () => [...targetSessions.entries()].find(([, target]) => target.target_id === pageTargetId)?.[0],
    (sessionId) => Boolean(sessionId),
    "Chrome did not auto-attach the primary page target",
    thresholds.cdpConnectMs,
    10,
  );
  await targetSetup.get(pageSession);
  await Promise.all([
    browserCdp.send("Page.enable", {}, pageSession),
    browserCdp.send("Runtime.enable", {}, pageSession),
    browserCdp.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false }, pageSession),
  ]);
  return record;
}

async function evaluate(expression) {
  let result;
  try {
    result = await browserCdp.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
      userGesture: true,
    }, pageSession);
  } catch (error) {
    throw new Error(`Runtime evaluation failed for ${expression.slice(0, 96)}: ${error instanceof Error ? error.message : String(error)}`);
  }
  if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
  return result.result.value;
}

async function navigate(url) {
  await browserCdp.send("Page.navigate", { url }, pageSession);
  await poll(
    () => evaluate(`({
      href: location.href,
      ready: Boolean(window.__SEMA_PHASE10__) && document.body.classList.contains('source-ready'),
      error: document.querySelector('#loading.error small')?.textContent ?? null
    })`),
    (value) => {
      if (value.error) throw new Error(`Viewer initialization failed: ${value.error}; blocked=${JSON.stringify(networkRequests.blocked.slice(-3).map((request) => ({ url: request.url, method: request.method, reason: request.rejection_reason, target_type: request.target_type })))}`);
      return value.href === url && value.ready;
    },
    `Viewer did not become ready at ${url}`,
    60_000,
    100,
  );
}

async function readSurface() {
  const surface = await evaluate("window.__SEMA_PHASE10__?.read()");
  assert(surface?.schema === "sema.phase10-render-surface/v1", "Phase 10 read-only surface is absent");
  return surface;
}

function responseMatchesContract(response, contract) {
  const url = new URL(response.url);
  return url.origin === contract.origin
    && response.method === contract.method
    && url.pathname === contract.path
    && url.search === contract.search;
}

function completedResponseProvenance(requestId, response) {
  const request = networkRequests.allowed.get(`${response.session_id}:${requestId}`);
  assert(request?.url === response.url && request.method === response.method, `Completed response ${requestId} lacks matching request provenance`);
  return {
    origin: new URL(response.url).origin,
    method: response.method,
    path: new URL(response.url).pathname,
    search: new URL(response.url).search,
    url: response.url,
    request_id: requestId,
    request_body_byte_length: request.request_body_byte_length,
    request_body_sha256: request.request_body_sha256,
    status: response.status,
    mime_type: response.mime_type,
    encoded_data_length: networkRequests.completed.get(requestId),
    session_id: response.session_id,
    target_id: response.target_id,
    target_type: response.target_type,
    completion_observed: true,
  };
}

function qualifiedActionProvenance(actionId, controlId, contract, response) {
  assert(response.method === "POST" && response.request_body_byte_length > 0 && response.request_body_byte_length <= 8_192, `${actionId} lacks a bounded POST body`);
  assert(response.request_body_sha256?.length === 64, `${actionId} lacks POST body identity`);
  return {
    action_id: actionId,
    control_id: controlId,
    contract,
    request_url: response.url,
    request_method: response.method,
    request_id: response.request_id,
    request_body_byte_length: response.request_body_byte_length,
    request_body_sha256: response.request_body_sha256,
    status: response.status,
    response_mime_type: response.mime_type,
    response_encoded_data_length: response.encoded_data_length,
    completion_observed: response.completion_observed,
    session_id: response.session_id,
    target_id: response.target_id,
  };
}

async function observeNewCompletedContract(contract, existingRequestIds, actionId, timeoutMs = thresholds.readinessMs) {
  const observed = await poll(
    () => {
      const matches = [...networkRequests.responses.entries()]
        .filter(([requestId, response]) => !existingRequestIds.has(requestId)
          && responseMatchesContract(response, contract)
          && response.status >= 200
          && response.status < 300
          && networkRequests.completed.has(requestId));
      return matches[0] ?? null;
    },
    (entry) => Boolean(entry),
    `${actionId} did not complete its exact request contract`,
    timeoutMs,
    25,
  );
  return completedResponseProvenance(observed[0], observed[1]);
}

async function readQualifiedControlState() {
  return evaluate(`({
    edit_version: Number(document.body.dataset.editVersion ?? 0),
    edit_status: document.body.dataset.editStatus ?? null,
    assistant_status: document.body.dataset.assistantStatus ?? null,
    scenario: document.body.dataset.scenario ?? null,
    sema_state_version: Number(document.body.dataset.semaStateVersion ?? 0),
    sema_sequence: Number(document.body.dataset.semaSequence ?? 0),
    paused: document.querySelector('#play-toggle').classList.contains('paused'),
    edit_error: document.querySelector('#edit-status.rejected small')?.textContent ?? null,
    assistant_error: document.body.dataset.assistantStatus === 'rejected'
      ? document.querySelector('#assistant-rationale')?.textContent ?? 'proposal rejected'
      : null
  })`);
}

async function pauseQualifiedControlPlayback() {
  await evaluate(`(() => {
    const button = document.querySelector('#play-toggle');
    if (!button.classList.contains('paused')) button.click();
    return true;
  })()`);
  await poll(
    readQualifiedControlState,
    (state) => state.paused,
    "Viewer did not pause after a qualified control action",
    thresholds.readinessMs,
    25,
  );
  let stableIdentity = "";
  let stableSince = Date.now();
  await poll(
    readQualifiedControlState,
    (state) => {
      const identity = `${state.edit_version}:${state.sema_state_version}:${state.sema_sequence}`;
      if (identity !== stableIdentity) {
        stableIdentity = identity;
        stableSince = Date.now();
      }
      return Date.now() - stableSince >= 250;
    },
    "Viewer did not settle its in-flight Sema transition after pause",
    thresholds.readinessMs,
    25,
  );
}

async function exerciseQualifiedControls() {
  const programContract = qualifiedControlContracts.find((contract) => contract.path === "/api/sema/program");
  const proposalContract = qualifiedControlContracts.find((contract) => contract.path === "/api/sema/cortex/propose");
  assert(programContract && proposalContract, "Qualified viewer control contracts are incomplete");
  const actions = [];

  const scenarioBefore = await readQualifiedControlState();
  const scenarioTarget = await evaluate(`(() => {
    const select = document.querySelector('#scenario-control');
    const option = [...select.options].find((candidate) => candidate.value !== select.value);
    if (!option) throw new Error('No alternate bounded scenario is enabled');
    return option.value;
  })()`);
  let requestIdsBefore = new Set(networkRequests.responses.keys());
  await evaluate(`(() => {
    const select = document.querySelector('#scenario-control');
    select.value = ${JSON.stringify(scenarioTarget)};
    select.dispatchEvent(new Event('change', { bubbles: true }));
    return true;
  })()`);
  await poll(
    readQualifiedControlState,
    (state) => {
      if (state.edit_error) throw new Error(`Scenario control failed: ${state.edit_error}`);
      return state.scenario === scenarioTarget && state.edit_status === "sema-committed" && state.edit_version > scenarioBefore.edit_version;
    },
    "Enabled scenario program control did not commit",
    thresholds.readinessMs,
    25,
  );
  let response = await observeNewCompletedContract(programContract, requestIdsBefore, "scenario_select");
  actions.push(qualifiedActionProvenance("scenario_select", "scenario-control", programContract, response));
  await pauseQualifiedControlPlayback();

  const editBefore = await readQualifiedControlState();
  requestIdsBefore = new Set(networkRequests.responses.keys());
  await evaluate(`(() => {
    const input = document.querySelector('#edit-input');
    input.value = 'glucose to 6';
    document.querySelector('#edit-form').requestSubmit();
    return true;
  })()`);
  await poll(
    readQualifiedControlState,
    (state) => {
      if (state.edit_error) throw new Error(`Program edit control failed: ${state.edit_error}`);
      return state.edit_status === "sema-committed" && state.edit_version > editBefore.edit_version;
    },
    "Enabled compile-and-apply control did not commit",
    thresholds.readinessMs,
    25,
  );
  response = await observeNewCompletedContract(programContract, requestIdsBefore, "compile_apply");
  actions.push(qualifiedActionProvenance("compile_apply", "edit-apply", programContract, response));
  await pauseQualifiedControlPlayback();

  const proposalStateBefore = await readQualifiedControlState();
  requestIdsBefore = new Set(networkRequests.responses.keys());
  await evaluate(`(() => {
    const input = document.querySelector('#edit-input');
    input.value = 'Set oxygen to 10 percent';
    document.querySelector('#edit-propose').click();
    return true;
  })()`);
  const proposalStateAfter = await poll(
    readQualifiedControlState,
    (state) => {
      if (state.assistant_error) throw new Error(`Cortex proposal control failed: ${state.assistant_error}`);
      return state.assistant_status === "proposed";
    },
    "Enabled Cortex proposal control did not produce a bounded proposal",
    thresholds.readinessMs * 3,
    100,
  );
  assert(
    proposalStateAfter.edit_version === proposalStateBefore.edit_version
      && proposalStateAfter.sema_state_version === proposalStateBefore.sema_state_version
      && proposalStateAfter.sema_sequence === proposalStateBefore.sema_sequence,
    "Proposal-only Cortex control mutated live Sema state",
  );
  response = await observeNewCompletedContract(proposalContract, requestIdsBefore, "cortex_propose", thresholds.readinessMs * 3);
  actions.push(qualifiedActionProvenance("cortex_propose", "edit-propose", proposalContract, response));

  const applyBefore = await readQualifiedControlState();
  requestIdsBefore = new Set(networkRequests.responses.keys());
  await evaluate("document.querySelector('#assistant-apply').click()");
  await poll(
    readQualifiedControlState,
    (state) => {
      if (state.edit_error) throw new Error(`Assistant apply control failed: ${state.edit_error}`);
      return state.assistant_status === "applied" && state.edit_version > applyBefore.edit_version;
    },
    "Enabled assistant-apply control did not commit through Sema",
    thresholds.readinessMs,
    25,
  );
  response = await observeNewCompletedContract(programContract, requestIdsBefore, "assistant_apply");
  actions.push(qualifiedActionProvenance("assistant_apply", "assistant-apply", programContract, response));
  await pauseQualifiedControlPlayback();

  const resetBefore = await readQualifiedControlState();
  requestIdsBefore = new Set(networkRequests.responses.keys());
  await evaluate("document.querySelector('#edit-reset').click()");
  await poll(
    readQualifiedControlState,
    (state) => {
      if (state.edit_error) throw new Error(`Program reset control failed: ${state.edit_error}`);
      return state.edit_status === "sema-committed" && state.edit_version > resetBefore.edit_version;
    },
    "Enabled reset control did not restore the bounded program",
    thresholds.readinessMs,
    25,
  );
  response = await observeNewCompletedContract(programContract, requestIdsBefore, "program_reset");
  actions.push(qualifiedActionProvenance("program_reset", "edit-reset", programContract, response));
  await pauseQualifiedControlPlayback();

  const declaredKeys = qualifiedControlContracts.map(requestContractKey);
  const observedKeys = [...new Set(actions.map((action) => requestContractKey(action.contract)))].sort();
  assert(sameRows(declaredKeys, observedKeys), "Qualified viewer control positive coverage differs from its exact declared contract set");
  assert(actions.every((action) => action.status >= 200 && action.status < 300 && action.completion_observed), "A qualified viewer control lacks successful completion provenance");
  return actions;
}

async function exerciseMolecularStepContract(key) {
  assert(typeof key === "string" && key.length > 0, "Bounded molecular source key is absent");
  const moleculeContract = allowedRequestContracts.find((contract) => contract.path === "/api/sema/molecule");
  const stepContract = allowedRequestContracts.find((contract) => contract.path === "/api/sema/molecule/step");
  assert(moleculeContract && stepContract, "Enabled molecular request contracts are incomplete");
  const requestIdsBefore = new Set(networkRequests.responses.keys());
  const result = await evaluate(`(async () => {
    const statusResponse = await fetch('/api/sema/status', { cache: 'no-store' });
    if (!statusResponse.ok) return { load_status: null, step_status: null, error: await statusResponse.text() };
    const status = await statusResponse.json();
    const load = await fetch('/api/sema/molecule', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      cache: 'no-store',
      body: JSON.stringify({ generation: status.molecular_generation, key: ${JSON.stringify(key)} })
    });
    if (!load.ok) return { load_status: load.status, step_status: null, error: await load.text() };
    const molecular = await load.json();
    const step = await fetch('/api/sema/molecule/step', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      cache: 'no-store',
      body: JSON.stringify({
        generation: molecular.generation,
        key: molecular.structure.key,
        sequence: molecular.sequence + 1,
        state_version: molecular.state_version,
        dt_s: 0.01
      })
    });
    const stepped = await step.json();
    return {
      load_status: load.status,
      step_status: step.status,
      load_schema: molecular.schema,
      step_schema: stepped.schema,
      status_molecular_generation: status.molecular_generation,
      load_generation: molecular.generation,
      step_generation: stepped.generation,
      sequence_before: molecular.sequence,
      sequence_after: stepped.sequence,
      state_version_before: molecular.state_version,
      state_version_after: stepped.state_version,
      error: step.ok ? null : stepped
    };
  })()`);
  assert(
    result.load_status === 200
      && result.step_status === 200
      && result.load_schema === "sema.molecular-session/v1"
      && result.step_schema === "sema.molecular-session/v1"
      && result.load_generation === result.status_molecular_generation + 1
      && result.step_generation === result.load_generation + 1
      && result.sequence_after === result.sequence_before + 1
      && result.state_version_after === result.state_version_before,
    `Bounded molecular-step contract failed: ${JSON.stringify(result)}`,
  );
  await observeNewCompletedContract(moleculeContract, requestIdsBefore, "molecule_reload");
  await observeNewCompletedContract(stepContract, requestIdsBefore, "molecule_step");
}

async function exerciseInterventionContract() {
  const contract = allowedRequestContracts.find((candidate) => candidate.path === "/api/sema/intervene");
  assert(contract, "Enabled intervention request contract is absent");
  if ([...networkRequests.responses.entries()].some(([requestId, response]) => responseMatchesContract(response, contract)
    && response.status >= 200 && response.status < 300 && networkRequests.completed.has(requestId))) return;
  const requestIdsBefore = new Set(networkRequests.responses.keys());
  await evaluate("document.querySelector('#mutation-apply').click()");
  await poll(
    () => evaluate(`({
      state_version: Number(document.body.dataset.semaStateVersion ?? 0),
      status: document.querySelector('#intervention-status')?.textContent ?? ''
    })`),
    (state) => state.state_version >= 0 && state.status.startsWith("Sema committed mutate"),
    "Enabled bounded intervention control did not commit",
    thresholds.readinessMs,
    25,
  );
  await observeNewCompletedContract(contract, requestIdsBefore, "mutation_apply");
}

function collectCompletedRequestContracts() {
  const records = allowedRequestContracts.map((contract) => {
    const completed = [...networkRequests.responses.entries()].find(([requestId, response]) => responseMatchesContract(response, contract)
      && response.status >= 200
      && response.status < 300
      && networkRequests.completed.has(requestId));
    assert(completed, `Allowed request contract lacks a successful governed completion: ${requestContractKey(contract)}`);
    return completedResponseProvenance(completed[0], completed[1]);
  }).sort((left, right) => requestContractKey(left).localeCompare(requestContractKey(right)));
  const declaredKeys = allowedRequestContracts.map(requestContractKey);
  const observedKeys = records.map(requestContractKey);
  assert(sameRows(declaredKeys, observedKeys), "Successful governed request coverage differs from the exact allowed contract set");
  return records;
}

async function switchScale(scale) {
  await evaluate(`(() => { const f=document.querySelector('#fov-control'); f.value='${scalePresets[scale]}'; f.dispatchEvent(new Event('input',{bubbles:true})); })()`);
  const measured = await poll(
    async () => {
      const candidate = await readSurface();
      return { profile: candidate.profile, visible: candidate.visible_primitives.length, candidate };
    },
    (value) => value.profile.scale_id === scale
      && !value.profile.transitioning
      && Math.abs(value.profile.fov_value - scalePresets[scale]) < 0.01
      && value.visible > 0,
    `${scale} profile did not settle`,
    30_000,
    50,
  );
  const surface = measured.candidate;
  const invalid = surface.visible_primitives.find((entry) => !entry.roundtrip_pass);
  assert(!invalid, `${scale} primitive provenance failed: ${JSON.stringify(invalid)}`);
  return surface;
}

async function dispatchSixtyHertzInput(sampleCount = 90) {
  const bounds = await evaluate("(() => { const r=document.querySelector('#stage canvas').getBoundingClientRect(); return {left:r.left,top:r.top,width:r.width,height:r.height}; })()");
  const startedAt = performance.now();
  const dispatched = [];
  for (let index = 0; index < sampleCount; index += 1) {
    const ratio = (index % 30) / 29;
    const cross = ((index * 7) % 29) / 28;
    dispatched.push(browserCdp.send("Input.dispatchMouseEvent", {
      type: "mouseMoved",
      x: bounds.left + bounds.width * (0.25 + ratio * 0.5),
      y: bounds.top + bounds.height * (0.2 + cross * 0.6),
      button: "none",
      buttons: 0,
      pointerType: "mouse",
    }, pageSession));
    const waitMs = startedAt + (index + 1) * (1000 / thresholds.interactionHz) - performance.now();
    if (waitMs > 0) await delay(waitMs);
  }
  await Promise.all(dispatched);
}


function semanticIdDigest(surface) {
  return sha256(Buffer.from(JSON.stringify(surface.visible_primitives.map((entry) => entry.semantic_id))));
}
function identityRows(surface) {
  return surface.visible_primitives.map((entry) => `${entry.primitive_id}\u0000${entry.semantic_id}`);
}

function sameRows(left, right) {
  return left.length === right.length && left.every((value, index) => value === right[index]);
}

function averageFps(samples) {
  return 1000 * samples.length / samples.reduce((sum, value) => sum + value, 0);
}

function p95(samples) {
  const sorted = [...samples].sort((left, right) => left - right);
  return sorted[Math.max(0, Math.ceil(sorted.length * 0.95) - 1)] ?? 0;
}

function canonicalWindow(samples, size = 12) {
  if (samples.length < size) return null;
  const window = samples.slice(-size);
  const interval = (window.at(-1).timestamp_ms - window[0].timestamp_ms) / (window.length - 1);
  const finalSequence = window.at(-1).sequence;
  return finalSequence >= 30 && finalSequence <= 300
    && Math.abs(interval - 1000 / thresholds.updateHz) <= thresholds.updateResidualMs ? window : null;
}

async function capturePng() {
  const clip = await evaluate(`(() => {
    const rect = document.querySelector('#stage canvas').getBoundingClientRect();
    return { x: rect.left, y: rect.top, width: rect.width, height: rect.height, scale: 1 };
  })()`);
  const { data } = await browserCdp.send("Page.captureScreenshot", {
    format: "png",
    fromSurface: true,
    captureBeyondViewport: false,
    clip,
  }, pageSession);
  return Buffer.from(data, "base64");
}

async function exerciseContextLoss(scientificDigest) {
  const before = await readSurface();
  assert(before.gpu.resource_count > 0, "WebGL resources were absent before the negative test");
  const requested = await evaluate(`(() => {
    const canvas = document.querySelector('#stage canvas');
    const gl = canvas.getContext('webgl2') ?? canvas.getContext('webgl');
    const extension = gl?.getExtension('WEBGL_lose_context');
    if (!extension) return false;
    canvas.dataset.phase10ContextTest = 'requested';
    extension.loseContext();
    setTimeout(() => extension.restoreContext(), 750);
    return true;
  })()`);
  assert(requested, "WEBGL_lose_context is unavailable");
  const recovered = await poll(
    readSurface,
    (surface) => surface.context_loss.classification === "expected_test"
      && surface.context_loss.restoredAtMs !== null
      && surface.context_loss.framesAfter > surface.context_loss.framesBefore
      && surface.gpu.resource_count > 0,
    "WebGL context did not restore with live resources",
    20_000,
    100,
  );
  assert(recovered.scene.scientific_result_sha256 === scientificDigest, "Context recovery changed the scientific result digest");
  return {
    classification: "expected_test",
    negative_observed: true,
    recovered: true,
    resources_reinitialized: recovered.gpu.resource_count > 0 && recovered.context_loss.framesAfter > recovered.context_loss.framesBefore,
    digest_before: scientificDigest,
    digest_after: recovered.scene.scientific_result_sha256,
  };
}

async function prepareReferencePreview(reference) {
  let resolvedPreview = await resolvePinnedPreview(referencePreviewPath, refreshReference ? "write" : "read");
  let refreshEvidence = null;
  if (refreshReference) {
    resolvedPreview = await resolvePinnedPreview(referencePreviewPath, "write");
    const remote = await fetchBytes(reference.preview_url, thresholds.remoteRefreshMs);
    assert((remote.headers.get("content-type") ?? "").startsWith("image/"), "Remote reference refresh was not an image");
    assert(remote.bytes.length > 1_024 && remote.bytes.length <= thresholds.maximumEvidenceBytes, "Remote reference refresh violated byte bounds");
    const remoteSha256 = sha256(remote.bytes);
    // Read the exact lowercase SHA-256 digest pinned for the preview image.
    assert(remoteSha256 === profileText.match(/^preview_sha256 = "([a-f0-9]{64})"$/m)?.[1], "Remote reference refresh differs from the pinned digest");
    const refreshPath = join(runRoot, "reference-refresh.json");
    const existingRefresh = await exists(refreshPath)
      ? JSON.parse(await readFile(refreshPath, "utf8"))
      : null;
    const existingRefreshValid = existingRefresh
      && existingRefresh.schema === "sema.phase10-reference-refresh/v1"
      && existingRefresh.evidence_sha256 === selfDigest(existingRefresh)
      && existingRefresh.source_url === reference.preview_url
      && existingRefresh.local_path === referencePreviewPath
      && existingRefresh.preview_sha256 === remoteSha256
      && existingRefresh.byte_length === remote.bytes.length;
    if (existingRefreshValid) {
      refreshEvidence = existingRefresh;
    } else {
      refreshEvidence = {
        schema: "sema.phase10-reference-refresh/v1",
        refresh_id: randomUUID(),
        validator_run_id: validatorRunId,
        source_url: reference.preview_url,
        local_path: referencePreviewPath,
        fetched_at: new Date().toISOString(),
        content_type: remote.headers.get("content-type"),
        byte_length: remote.bytes.length,
        preview_sha256: remoteSha256,
        evidence_sha256: "",
        scientific_validated: false,
      };
      refreshEvidence.evidence_sha256 = selfDigest(refreshEvidence);
      await mkdir(runRoot, { recursive: true });
      await writeFile(refreshPath, `${JSON.stringify(refreshEvidence, null, 2)}\n`);
    }
    const temporaryPath = `${resolvedPreview.filePath}.tmp-${process.pid}-${Date.now()}`;
    await writeFile(temporaryPath, remote.bytes, { flag: "wx" });
    resolvedPreview = await resolvePinnedPreview(referencePreviewPath, "write");
    await rename(temporaryPath, resolvedPreview.filePath);
  }
  resolvedPreview = await resolvePinnedPreview(referencePreviewPath, "read");
  const localBytes = await readFile(resolvedPreview.filePath);
  const localSha256 = sha256(localBytes);
  assert(localBytes.length > 1_024 && localBytes.length <= thresholds.maximumEvidenceBytes, "Pinned local reference preview violated byte bounds");
  // Read the exact lowercase SHA-256 digest pinned for the preview image.
  assert(localSha256 === profileText.match(/^preview_sha256 = "([a-f0-9]{64})"$/m)?.[1], "Pinned local reference preview differs from its profile digest");
  return {
    path: referencePreviewPath,
    served_path: resolvedPreview.servedPath,
    sha256: localSha256,
    byte_length: localBytes.length,
    source: refreshReference ? "pinned_local_after_remote_refresh" : "pinned_local_offline",
    refresh_evidence_sha256: refreshEvidence?.evidence_sha256 ?? null,
  };
}

async function observePinnedPreviewResource(referencePreview) {
  const expectedUrl = new URL(referencePreview.served_path, previewOrigin).href;
  await poll(
    () => evaluate(`['measurement-thumb', 'measurement-image'].map((id) => {
      const image = document.getElementById(id);
      return { id, src: image.src, complete: image.complete, natural_width: image.naturalWidth, natural_height: image.naturalHeight };
    })`),
    (images) => images.length === 2 && images.every((image) => image.src === expectedUrl && image.complete && image.natural_width > 0 && image.natural_height > 0),
    "Pinned local reference images did not load",
    thresholds.readinessMs,
    100,
  );
  const decoded = await evaluate(`Promise.all(['measurement-thumb', 'measurement-image'].map(async (id) => {
    const image = document.getElementById(id);
    await image.decode();
    return { id, src: image.src, complete: image.complete, natural_width: image.naturalWidth, natural_height: image.naturalHeight };
  }))`);
  const response = await poll(
    () => Array.from(networkRequests.responses.values()).find((entry) => entry.url === expectedUrl && networkRequests.completed.has(entry.request_id)),
    (entry) => entry?.status === 200 && entry.mime_type.startsWith("image/"),
    "Pinned local reference request was not observed as a completed image response",
    thresholds.readinessMs,
    50,
  );
  const served = await fetchBytes(expectedUrl, 5_000);
  const servedSha256 = sha256(served.bytes);
  assert(servedSha256 === referencePreview.sha256, "Served pinned preview bytes differ from the configured local SHA");
  return {
    url: expectedUrl,
    request_id: response.request_id,
    status: response.status,
    mime_type: response.mime_type,
    encoded_data_length: networkRequests.completed.get(response.request_id),
    sha256: servedSha256,
    decoded_images: decoded,
  };
}

async function exerciseOfflineRequestPolicy() {
  const liveOrigin = `http://127.0.0.1:${semaPort}`;
  const probes = [
    { probe_id: "page_hostname", context: "page", kind: "fetch", url: "https://phase10-page-probe.invalid/page-hostname" },
    { probe_id: "page_direct_ip", context: "page", kind: "fetch", url: "http://93.184.216.34/page-direct-ip" },
    { probe_id: "page_rogue_loopback", context: "page", kind: "fetch", url: "http://127.0.0.1:65534/phase10-page-rogue" },
    { probe_id: "page_localhost_alias", context: "page", kind: "fetch", url: `http://localhost:${new URL(previewOrigin).port}/` },
    { probe_id: "page_websocket", context: "page", kind: "websocket", url: `${previewOrigin.replace("http:", "ws:")}/phase10-websocket-rogue` },
    { probe_id: "blank_hostname", context: "_blank", kind: "navigate", url: "https://phase10-popup-probe.invalid/popup-target-blank" },
    { probe_id: "blank_rogue_loopback", context: "_blank", kind: "navigate", url: `${previewOrigin}/phase10-popup-rogue` },
    { probe_id: "worker_direct_ip", context: "worker", kind: "fetch", url: "http://93.184.216.34/worker-direct-ip" },
    { probe_id: "worker_rogue_loopback", context: "worker", kind: "fetch", url: `${liveOrigin}/phase10-worker-rogue` },
  ];
  const pageFetchProbes = probes.filter((probe) => probe.context === "page" && probe.kind === "fetch");
  const pageResults = await evaluate(`Promise.all(${JSON.stringify(pageFetchProbes)}.map(async (probe) => {
    try {
      await fetch(probe.url, { cache: 'no-store' });
      return { probe_id: probe.probe_id, blocked: false };
    } catch {
      return { probe_id: probe.probe_id, blocked: true };
    }
  }))`);
  assert(pageResults.every((result) => result.blocked), "A primary-page request escaped the exact endpoint policy");
  const websocketProbe = probes.find((probe) => probe.kind === "websocket");
  const websocketBlocked = await evaluate(`new Promise((resolve) => {
    let opened = false;
    const socket = new WebSocket(${JSON.stringify(websocketProbe.url)});
    const timer = setTimeout(() => { socket.close(); resolve(!opened); }, 5000);
    socket.onopen = () => { opened = true; clearTimeout(timer); socket.close(); resolve(false); };
    socket.onerror = () => { clearTimeout(timer); resolve(true); };
    socket.onclose = () => { if (!opened) { clearTimeout(timer); resolve(true); } };
  })`);
  assert(websocketBlocked, "A WebSocket request escaped the exact endpoint policy");

  const popupProbes = probes.filter((probe) => probe.context === "_blank");
  const pageTargetsBeforePopup = new Set([...targetSessions.values()].filter((target) => target.target_type === "page").map((target) => target.target_id));
  await evaluate(`(() => {
    const link = document.createElement('a');
    link.href = 'about:blank';
    link.target = '_blank';
    link.rel = 'noopener';
    document.body.append(link);
    link.click();
    link.remove();
    return true;
  })()`);
  const popupTarget = await poll(
    () => [...targetSessions.values()].find((target) => target.target_type === "page" && !pageTargetsBeforePopup.has(target.target_id) && target.policy_installed && target.resumed),
    (target) => Boolean(target),
    "Chrome did not install the exact policy on the _blank target before resuming it",
    thresholds.cdpConnectMs,
    10,
  );
  for (const popupProbe of popupProbes) {
    await browserCdp.send("Page.navigate", { url: popupProbe.url }, popupTarget.session_id);
  }

  const workerProbes = probes.filter((probe) => probe.context === "worker");
  const workerBlocked = await evaluate(`new Promise((resolve) => {
    const probes = ${JSON.stringify(workerProbes)};
    const source = ${JSON.stringify("Promise.all(")} + JSON.stringify(probes) + ${JSON.stringify(".map(async (probe) => { try { await fetch(probe.url, { cache: 'no-store' }); return false; } catch { return true; } })).then((results) => postMessage(results.every(Boolean)));")};
    const worker = new Worker(URL.createObjectURL(new Blob([source], { type: 'text/javascript' })));
    const timer = setTimeout(() => { worker.terminate(); resolve(false); }, 5000);
    worker.onmessage = (event) => { clearTimeout(timer); worker.terminate(); resolve(event.data === true); };
    worker.onerror = () => { clearTimeout(timer); worker.terminate(); resolve(false); };
  })`);
  assert(workerBlocked, "A worker request escaped the exact endpoint policy");
  const workerTarget = await poll(
    () => [...targetSessions.values()].find((target) => target.target_type === "worker" && target.policy_installed && target.resumed),
    (target) => Boolean(target),
    "Chrome did not install Fetch interception on the worker target before resuming it",
    thresholds.cdpConnectMs,
    10,
  );

  await poll(
    () => probes.map((probe) => networkRequests.blocked.find((request) => request.url === probe.url)).filter(Boolean),
    (blocked) => blocked.length === probes.length,
    "Exact endpoint policy did not intercept every page, popup, worker, loopback, host, IP, and WebSocket probe",
    5_000,
    25,
  );
  const blockedProbes = probes.map((probe) => {
    const contextTarget = probe.context === "worker" ? workerTarget : probe.context === "_blank" ? popupTarget : targetSessions.get(pageSession);
    const record = networkRequests.blocked.find((request) => request.url === probe.url && request.target_id === contextTarget.target_id)
      ?? networkRequests.blocked.find((request) => request.url === probe.url);
    assert(record && (record.target_type === "page" || (probe.context === "worker" && record.target_type === "worker")), `${probe.probe_id} was not failed by its governed page/worker policy`);
    assert(record.session_id !== undefined && contextTarget?.target_id !== undefined, `${probe.probe_id} lacks target provenance`);
    assert(record.rejection_reason === "websocket_forbidden" || record.rejection_reason === "outside_exact_contract", `${probe.probe_id} lacks an exact-policy rejection`);
    if (probe.context === "_blank") assert(contextTarget.target_id !== pageTargetId, "The _blank probe did not create a distinct governed target");
    return {
      probe_id: probe.probe_id,
      context: probe.context,
      url: probe.url,
      method: record.method,
      rejection_reason: record.rejection_reason,
      request_id: record.request_id,
      resource_type: record.resource_type,
      session_id: record.session_id,
      target_id: contextTarget.target_id,
      target_type: contextTarget.target_type,
      policy_target_id: record.target_id,
      policy_target_type: record.target_type,
    };
  });
  const governedTargets = [...targetSessions.values()].map((target) => ({
    session_id: target.session_id,
    target_id: target.target_id,
    target_type: target.target_type,
    policy_mechanism: target.policy_mechanism,
    policy_installed: target.policy_installed,
    resumed: target.resumed,
  }));
  const closedPopup = await browserCdp.send("Target.closeTarget", { targetId: popupTarget.target_id });
  assert(closedPopup.success, "Chrome did not close the governed _blank probe target");
  await browserCdp.send("Page.bringToFront", {}, pageSession);
  return {
    enforcement: "cdp_auto_attach_fetch_fail_exact_origin_method_path_before_resume",
    spawned_origins: { viewer: previewOrigin, live: liveOrigin },
    allowed_request_contracts: allowedRequestContracts,
    forbidden_protocols: ["ws:", "wss:"],
    governed_targets: governedTargets,
    blocked_probes: blockedProbes,
  };
}

async function writeEvidence(evidence, screenshots) {
  await mkdir(screenshotRoot, { recursive: true });
  const suffix = `.tmp-${process.pid}-${Date.now()}`;
  const pending = [];
  for (const screenshot of screenshots) {
    const finalPath = join(biologicalRoot, screenshot.path);
    const temporaryPath = `${finalPath}${suffix}`;
    await writeFile(temporaryPath, screenshot.bytes, { flag: "wx" });
    pending.push([temporaryPath, finalPath]);
  }
  evidence.evidence_sha256 = selfDigest(evidence);
  const payload = `${JSON.stringify(evidence, null, 2)}\n`;
  assert(Buffer.byteLength(payload) <= thresholds.maximumEvidenceBytes, "Render evidence exceeds its bounded profile size");
  const finalEvidence = join(runRoot, "render-evidence.json");
  const temporaryEvidence = `${finalEvidence}${suffix}`;
  await writeFile(temporaryEvidence, payload, { flag: "wx" });
  for (const [temporaryPath, finalPath] of pending) await rename(temporaryPath, finalPath);
  await rename(temporaryEvidence, finalEvidence);
}
async function writeVisualReplay(comparison, screenshots) {
  await mkdir(replayRoot, { recursive: true });
  const suffix = `.tmp-${process.pid}-${Date.now()}`;
  const pending = [];
  for (const screenshot of screenshots) {
    const finalPath = join(biologicalRoot, screenshot.path);
    await mkdir(dirname(finalPath), { recursive: true });
    const temporaryPath = `${finalPath}${suffix}`;
    await writeFile(temporaryPath, screenshot.bytes, { flag: "wx" });
    pending.push([temporaryPath, finalPath]);
  }
  comparison.evidence_sha256 = selfDigest(comparison);
  const payload = `${JSON.stringify(comparison, null, 2)}\n`;
  assert(Buffer.byteLength(payload) <= thresholds.maximumEvidenceBytes, "Visual replay evidence exceeds its bounded profile size");
  const finalComparison = join(runRoot, "visual-regression-replay.json");
  const temporaryComparison = `${finalComparison}${suffix}`;
  await writeFile(temporaryComparison, payload, { flag: "wx" });
  for (const [temporaryPath, finalPath] of pending) await rename(temporaryPath, finalPath);
  await rename(temporaryComparison, finalComparison);
}

async function main() {
  assert(profileId === "apple_m3_max_chrome_webgl2_v1", "Phase 10 Apple M3 Max profile is not active");
  assert(referenceMetadataSha256?.length === 64, "Pinned external-reference metadata digest is absent");
  assert(referencePreviewPath, "Pinned local external-reference preview path is absent");
  assert(!refreshReference || acceptBaseline, "Remote reference refresh is an explicit baseline-only operation");
  assert(!replaceBaseline || acceptBaseline, "Baseline replacement requires --accept-baseline");
  assert(captureProvenanceTrust === "technical_untrusted", "Phase 10 must fail closed without a verifiable capture signature");
  const acceptedEvidencePath = join(runRoot, "render-evidence.json");
  const acceptedEvidenceBytes = await exists(acceptedEvidencePath) ? await readFile(acceptedEvidencePath) : null;
  const acceptedEvidenceSha256 = acceptedEvidenceBytes ? sha256(acceptedEvidenceBytes) : null;
  const acceptedEvidence = acceptedEvidenceBytes ? JSON.parse(acceptedEvidenceBytes.toString("utf8")) : null;
  const sourceScene = JSON.parse(await readFile(join(biologicalRoot, "viewer/public/data/scene.json"), "utf8"));
  const referencePreview = await prepareReferencePreview(sourceScene.measurement_sources[0]);
  await ensureProductionBuild();
  bundleManifest = await createBundleManifest(referencePreview.served_path);
  bundleSha256 = sha256(Buffer.from(canonicalJson(bundleManifest)));
  assert(bundleSha256 === configuredBundleSha256, "Canonical production bundle manifest differs from the pinned profile digest");
  await ensureSema();
  await ensurePreview();
  configureAllowedRequestContracts();
  if (!acceptBaseline) {
    assert(acceptedEvidence?.schema === "sema.phase10-render-evidence/v4", "Accepted baseline lacks current capture provenance");
    assert(acceptedEvidence.evidence_sha256 === selfDigest(acceptedEvidence), "Accepted baseline self-digest differs");
    assert(acceptedEvidence.capture?.mode === "baseline" && acceptedEvidence.capture?.completed === true, "Accepted baseline capture is incomplete");
    assert(acceptedEvidence.capture.validator_sha256 === validatorSourceSha256, "Accepted baseline validator differs from the current validator");
    assert(acceptedEvidence.viewer_bundle?.sha256 === bundleSha256, "Accepted baseline bundle digest differs from the current complete manifest");
    assert(canonicalJson(acceptedEvidence.viewer_bundle.manifest) === canonicalJson(bundleManifest), "Accepted baseline bundle entry set/bytes differ from the current complete manifest");
    for (const scale of scales) {
      const baselineBytes = await readFile(join(screenshotRoot, `${scale}.png`));
      assert(sha256(baselineBytes) === screenshotBaselines[scale], `${scale} accepted baseline file differs from its pinned digest`);
    }
  }
  await launchChrome();
  await navigate(`${previewOrigin}/`);
  const initial = await readSurface();
  assert(initial.viewer_enabled, "Production viewer did not initialize WebGL");
  assert(initial.profile_id === profileId, "Viewer telemetry profile identity differs");
  assert(initial.modeled_layers.every((layer) => layer.scientific_validated === false), "Modeled cellular/tissue layer claimed validation");
  assert(initial.external_reference?.local_preview_url === referencePreview.served_path, "Scene local preview URL differs from the confined configured resource");
  const localPreviewUrlPolicy = initial.local_preview_url_policy;
  assert(localPreviewUrlPolicy?.canonical_url === referencePreview.served_path, "Viewer did not retain the canonical local preview pathname");
  assert(localPreviewUrlPolicy.probes?.length === 4, "Viewer local preview URL rejection probes are incomplete");
  assert(localPreviewUrlPolicy.probes.every((probe) => probe.rejected === true), "Viewer local preview URL escape probe was accepted");
  assert(["encoded_dot", "foreign_origin", "query", "fragment"].every((probeId) => localPreviewUrlPolicy.probes.some((probe) => probe.probe_id === probeId)), "Viewer local preview URL rejection coverage differs");
  referencePreview.served_resource = await observePinnedPreviewResource(referencePreview);
  const reachedSequence = await poll(
    () => evaluate(`(() => {
      const sequence = Number(document.body.dataset.semaSequence);
      const button = document.querySelector('#play-toggle');
      const updates = window.__SEMA_PHASE10__?.read().canonical_updates ?? [];
      const updateWindow = updates.slice(-12);
      const updateInterval = updateWindow.length < 12
        ? Infinity
        : (updateWindow.at(-1).timestamp_ms - updateWindow[0].timestamp_ms) / (updateWindow.length - 1);
      const cadenceReady = Math.abs(updateInterval - ${1000 / thresholds.updateHz}) <= ${thresholds.updateResidualMs};
      if (sequence >= 30 && sequence <= 300 && cadenceReady && !button.classList.contains('paused')) button.click();
      return {
        sequence,
        updates,
        paused: button.classList.contains('paused'),
        error: document.body.dataset.semaError ?? null,
        transient_error: document.body.dataset.semaTransientError ?? null,
        sync: document.body.dataset.semaSync ?? null,
        state_version: Number(document.body.dataset.semaStateVersion),
      };
    })()`),
    (value) => {
      if (value.error) throw new Error(`Live Sema synchronization failed: ${value.error}`);
      return value.sequence >= 30 && value.sequence <= 300 && value.paused && canonicalWindow(value.updates) !== null;
    },
    "Sema did not reach the bounded capture sequence",
    45_000,
    5,
  );
  const networkPolicy = await exerciseOfflineRequestPolicy();

  const sceneFetch = await fetchBytes(`${previewOrigin}/data/scene.json`);
  const sidecar = (await fetchBytes(`${previewOrigin}/data/scene.json.sha256`)).bytes.toString("utf8").trim().slice(0, 64);
  const sceneSha256 = sha256(sceneFetch.bytes);
  const scene = JSON.parse(sceneFetch.bytes.toString("utf8"));
  assert(sceneSha256 === sidecar && initial.scene.sha256 === sceneSha256, "Scene file/sidecar/browser digests differ");
  assert(scene.scene_sha256 === initial.scene.canonical_sha256 && scene.scene_sha256.length === 64, "Canonical scene digest is absent or changed");
  assert(scene.source.result_sha256 === initial.scene.scientific_result_sha256, "Scientific result binding differs");

  for (const entry of bundleManifest.entries) {
    const served = await fetchBytes(new URL(entry.served_path, previewOrigin).href);
    const localBytes = await readFile(join(biologicalRoot, entry.path));
    assert(sha256(served.bytes) === entry.sha256 && sha256(localBytes) === entry.sha256, `Served/current bytes differ from bundle manifest: ${entry.path}`);
  }

  const reference = initial.external_reference;
  assert(reference?.id === scene.measurement_sources[0].id, "Measured reference identity differs");
  assert(reference.fidelity === "measured" && reference.geometry_input === false, "Measured reference crossed the geometry boundary");
  assert(reference.image_id && reference.license && reference.preview_url && reference.deep_zoom_url, "Measured reference metadata is incomplete");
  const referenceMetadata = { ...scene.measurement_sources[0], preview_sha256: referencePreview.sha256 };

  const canonicalSamples = canonicalWindow(reachedSequence.updates).map((sample) => ({
    sequence: sample.sequence,
    canonical: sample.canonical,
    simulation_digest: sample.simulation_digest,
    timestamp_ms: sample.timestamp_ms,
  }));
  const canonicalInterval = (canonicalSamples.at(-1).timestamp_ms - canonicalSamples[0].timestamp_ms) / (canonicalSamples.length - 1);
  assert(Math.abs(canonicalInterval - 1000 / thresholds.updateHz) <= thresholds.updateResidualMs, `Canonical cadence measured ${canonicalInterval.toFixed(3)} ms`);
  assert(canonicalSamples.every((sample, index) => sample.canonical === false
    && sample.simulation_digest === scene.source.result_sha256
    && (index === 0 || sample.sequence > canonicalSamples[index - 1].sequence)), "Exploratory update admission or sequence failed closed");

  const captureResetBefore = await readQualifiedControlState();
  await evaluate("document.querySelector('#edit-reset').click()");
  await poll(
    readQualifiedControlState,
    (captureState) => {
      if (captureState.edit_error) throw new Error(`Capture-state reset failed: ${captureState.edit_error}`);
      return captureState.edit_status === "sema-committed" && captureState.edit_version > captureResetBefore.edit_version;
    },
    "Sema did not reset to the deterministic visual capture state",
    thresholds.readinessMs,
    25,
  );
  assert((await readQualifiedControlState()).paused, "Visual capture reset changed paused playback");
  await navigate(`${previewOrigin}/?phase10-capture=paused`);
  const captureState = await poll(
    () => evaluate(`({
      sequence: Number(document.body.dataset.semaSequence),
      state_version: Number(document.body.dataset.semaStateVersion),
      paused: document.querySelector('#play-toggle').classList.contains('paused'),
      molecular_stream: document.body.dataset.molecularStream ?? null,
      error: document.body.dataset.semaError ?? null
    })`),
    (value) => {
      if (value.error) throw new Error(`Deterministic capture state failed: ${value.error}`);
      return value.sequence === 0 && value.state_version === 0 && value.paused && value.molecular_stream === "source-bound";
    },
    "Viewer did not settle its reset source-bound capture state",
    thresholds.readinessMs,
    25,
  );
  assert(captureState.sequence === 0 && captureState.state_version === 0, "Visual capture state is not the exact reset state");

  const scaleProfiles = [];
  const screenshotRecords = [];
  const screenshotBuffers = [];
  const visualComparisons = [];
  const pickRoundtrips = [];
  const semanticStability = [];
  for (const scale of scales) {
    await switchScale(scale);
    await delay(250);
    const baseline = await readSurface();
    const baselineFrameCount = baseline.frame_counts[scale];
    const droppedBefore = baseline.dropped_frames;
    await dispatchSixtyHertzInput();
    const sampled = await poll(
      readSurface,
      (surface) => surface.frame_counts[scale] >= baselineFrameCount + thresholds.minimumFrames,
      `${scale} did not produce enough frame samples`,
      10_000,
      50,
    );
    const recordedFrameCount = sampled.frame_counts[scale] - baselineFrameCount;
    const frameSamples = sampled.frame_samples[scale].slice(-Math.min(120, recordedFrameCount));
    assert(frameSamples.length >= thresholds.minimumFrames && frameSamples.every((value) => value > 0), `${scale} frame samples are incomplete`);
    const observedFps = averageFps(frameSamples);
    assert(observedFps >= thresholds.minimumFps, `${scale} measured ${observedFps.toFixed(3)} FPS`);
    const droppedFrames = sampled.dropped_frames - droppedBefore;
    assert(droppedFrames >= 0 && droppedFrames <= thresholds.droppedFrames, `${scale} dropped ${droppedFrames} frames`);
    assert(sampled.gpu.allocated_bytes > 0 && sampled.gpu.resource_count > 0, `${scale} GPU resources are absent`);
    assert(sampled.gpu.visible_instances === sampled.visible_primitives.length, `${scale} visible instance accounting differs`);
    assert(sampled.gpu.visible_instances <= sampled.gpu.maximum_visible_instances, `${scale} visible instance budget exceeded`);
    assert(sampled.picked_bindings.some((binding) => binding.layer_id === scale && binding.roundtrip_pass), `${scale} produced no actual picked roundtrip`);

    const originalRows = identityRows(sampled);
    const replayFrame = (scales.indexOf(scale) + 1) * 7;
    await evaluate(`(() => { const t=document.querySelector('#timeline'); t.value='${replayFrame}'; t.dispatchEvent(new Event('input',{bubbles:true})); })()`);
    await delay(100);
    const replay = await readSurface();
    const replayRows = identityRows(replay);
    assert(sameRows(originalRows, replayRows), `${scale} semantic IDs changed during recorded replay`);

    const offset = scale === "tissue" ? scalePresets[scale] - 5 : scalePresets[scale] + 5;
    await evaluate(`(() => { const f=document.querySelector('#fov-control'); f.value='${offset}'; f.dispatchEvent(new Event('input',{bubbles:true})); })()`);
    await delay(100);
    const interpolated = await readSurface();
    const interpolationRows = identityRows(interpolated);
    assert(interpolated.profile.scale_id === scale && sameRows(originalRows, interpolationRows), `${scale} semantic IDs changed during interpolation/LOD`);
    assert(interpolated.scene.scientific_result_sha256 === sampled.scene.scientific_result_sha256, `${scale} interpolation/LOD changed the simulation digest`);

    await switchScale(scale);
    await delay(400);
    const switched = await readSurface();
    const switchedRows = identityRows(switched);
    const deterministicSwitchPass = sameRows(originalRows, switchedRows)
      && switched.scene.scientific_result_sha256 === sampled.scene.scientific_result_sha256;
    assert(deterministicSwitchPass, `${scale} deterministic profile switching failed`);

    const screenshotBytes = await capturePng();
    const screenshotDigest = sha256(screenshotBytes);
    const screenshotPath = `runs/phase10/screenshots/${scale}.png`;
    const replayPath = `runs/phase10/visual-regression-replay/${scale}.png`;
    const capturedAt = new Date().toISOString();
    const captureNonce = randomUUID();
    screenshotRecords.push({
      scale_id: scale,
      path: screenshotPath,
      sha256: screenshotDigest,
      capture_id: captureId,
      capture_nonce: captureNonce,
      captured_at: capturedAt,
    });
    screenshotBuffers.push({ scale_id: scale, path: acceptBaseline ? screenshotPath : replayPath, bytes: screenshotBytes });
    const acceptedScreenshot = acceptedEvidence?.screenshots?.find((entry) => entry.scale_id === scale);
    visualComparisons.push({
      scale_id: scale,
      baseline_path: screenshotPath,
      baseline_sha256: screenshotBaselines[scale],
      baseline_capture_id: acceptedScreenshot?.capture_id ?? captureId,
      baseline_capture_nonce: acceptedScreenshot?.capture_nonce ?? captureNonce,
      replay_path: replayPath,
      replay_sha256: screenshotDigest,
      replay_capture_id: captureId,
      replay_capture_nonce: captureNonce,
      exact_match: screenshotDigest === screenshotBaselines[scale],
    });
    pickRoundtrips.push(...sampled.visible_primitives);
    semanticStability.push({
      scale_id: scale,
      stable_count: sampled.visible_primitives.length,
      semantic_ids_sha256: semanticIdDigest(sampled),
      replay_semantic_ids_sha256: semanticIdDigest(replay),
      interpolation_semantic_ids_sha256: semanticIdDigest(interpolated),
      lod_semantic_ids_sha256: semanticIdDigest(switched),
      simulation_digest_before: sampled.scene.scientific_result_sha256,
      simulation_digest_after: switched.scene.scientific_result_sha256,
    });
    scaleProfiles.push({
      scale_id: scale,
      average_fps: observedFps,
      dropped_frames: droppedFrames,
      frame_samples_ms: frameSamples,
      gpu_allocated_bytes: sampled.gpu.allocated_bytes,
      gpu_resource_count: sampled.gpu.resource_count,
      visible_instances: sampled.gpu.visible_instances,
      max_visible_instances: sampled.gpu.maximum_visible_instances,
      webgl_renderer: sampled.gpu.renderer.renderer,
      fov_value: 10 ** (scalePresets[scale] / 100 - 3),
      fov_unit: "micrometer",
      deterministic_switch_pass: deterministicSwitchPass,
    });
  }
  const visualRegressionReplayPass = visualComparisons.every((entry) => entry.exact_match);
  if (!acceptBaseline) {
    assert(acceptedEvidence.capture.capture_id !== captureId, "Replay reused the accepted baseline capture id");
    assert(acceptedEvidence.capture.validator_run_id !== validatorRunId, "Replay reused the accepted baseline validator run id");
    assert(acceptedEvidence.capture.session_id !== validatorSessionId, "Replay reused the accepted baseline session id");
    assert(acceptedEvidence.capture.stack_id !== captureStackId, "Replay reused the accepted baseline stack id");
    assert(visualRegressionReplayPass, `Canvas visual regression failed: ${JSON.stringify(visualComparisons.filter((entry) => !entry.exact_match).map((entry) => ({ scale_id: entry.scale_id, baseline_sha256: entry.baseline_sha256, replay_sha256: entry.replay_sha256 })))}`);
  }

  const interactionBaseline = (await readSurface()).input_timestamps.length;
  await dispatchSixtyHertzInput(120);
  const finalSurface = await readSurface();
  const interactionSamples = finalSurface.input_timestamps.slice(interactionBaseline);
  assert(interactionSamples.length >= 60, "Fewer than 60 input receipt samples were recorded");
  const interactionInterval = (interactionSamples.at(-1) - interactionSamples[0]) / (interactionSamples.length - 1);
  assert(Math.abs(interactionInterval - 1000 / thresholds.interactionHz) <= thresholds.interactionResidualMs, `Input receipt cadence measured ${interactionInterval.toFixed(3)} ms`);
  const pickSamples = finalSurface.pick_samples_ms;
  assert(pickSamples.length >= 30, "Fewer than 30 pick latency samples were recorded");
  const pickP95 = p95(pickSamples);
  assert(pickP95 <= thresholds.pickP95Ms, `Pick p95 measured ${pickP95.toFixed(3)} ms`);
  assert(pickSamples.filter((sample) => sample <= pickP95).length * 100 >= pickSamples.length * 95, "Declared pick p95 does not cover 95% of samples");
  assert(
    semanticStability.length === scales.length
      && semanticStability.reduce((sum, entry) => sum + entry.stable_count, 0) === pickRoundtrips.length
      && pickRoundtrips.every((entry) => entry.roundtrip_pass),
    "Primitive roundtrip/stability coverage differs",
  );

  const contextLoss = await exerciseContextLoss(scene.source.result_sha256);
  const recoveredSurface = await readSurface();
  const qualifiedControlActions = await exerciseQualifiedControls();
  await exerciseInterventionContract();
  await exerciseMolecularStepContract(scene.scene_model.molecular_library.entries[0].key);
  await navigate(`${previewOrigin}/?phase10-viewer=disabled`);
  const disabledSurface = await readSurface();
  assert(!disabledSurface.viewer_enabled, "Viewer-disabled validation path initialized a renderer");
  assert(disabledSurface.scene.scientific_result_sha256 === recoveredSurface.scene.scientific_result_sha256, "Disabling the viewer changed scientific result bytes");
  const consumedBundlePaths = new Set();
  for (const response of networkRequests.responses.values()) {
    const url = new URL(response.url);
    if (!["http:", "https:"].includes(url.protocol) || url.origin !== previewOrigin || response.method !== "GET" || url.pathname.startsWith("/api/")) continue;
    const servedPath = url.pathname === "/" ? "/index.html" : url.pathname;
    assert(bundleManifest.entries.some((entry) => entry.served_path === servedPath), `Browser consumed an unmanifested local dist asset: ${response.url}`);
    consumedBundlePaths.add(servedPath);
  }
  assert(bundleManifest.entries.every((entry) => consumedBundlePaths.has(entry.served_path)), "Complete bundle manifest contains an asset not consumed by the governed browser run");
  networkPolicy.qualified_control_contracts = qualifiedControlContracts;
  networkPolicy.qualified_control_actions = qualifiedControlActions;
  networkPolicy.completed_request_contracts = collectCompletedRequestContracts();
  networkPolicy.exact_contract_coverage_pass = true;
  const captureProvenance = {
    schema: "sema.phase10-capture-provenance/v2",
    mode: acceptBaseline ? "baseline" : "replay",
    validator_run_id: validatorRunId,
    session_id: validatorSessionId,
    capture_id: captureId,
    stack_id: captureStackId,
    started_at: captureStartedAt,
    completed_at: new Date().toISOString(),
    completed: true,
    fresh_stack: true,
    validator_sha256: validatorSourceSha256,
    profile_sha256: profileSha256,
    runtime: { node_version: process.version, platform: process.platform, architecture: process.arch },
    network_mode: refreshReference ? "remote_refresh_verified_then_browser_offline" : "offline_pinned_local",
    network_policy: networkPolicy,
    process_groups: processOwner.provenance(),
    reference_preview: referencePreview,
  };

  const evidence = {
    schema: "sema.phase10-render-evidence/v4",
    profile_id: profileId,
    scene: {
      path: "viewer/public/data/scene.json",
      sha256: sceneSha256,
      canonical_sha256: scene.scene_sha256,
      scientific_result_sha256: scene.source.result_sha256,
    },
    viewer_bundle: { manifest: bundleManifest, sha256: bundleSha256 },
    external_reference: {
      metadata: referenceMetadata,
      metadata_sha256: referenceMetadataSha256,
      role: "external_reference_only",
      geometry_input: false,
      local_preview: referencePreview,
    },
    modeled_layers: initial.modeled_layers,
    scale_profiles: scaleProfiles,
    interaction_profile: { hz: thresholds.interactionHz, samples: interactionSamples },
    canonical_updates: { hz: thresholds.updateHz, samples: canonicalSamples },
    pick_latency: { p95_ms: pickP95, samples_ms: pickSamples },
    gpu_telemetry: { renderer: finalSurface.gpu.renderer, samples: finalSurface.gpu.samples },
    context_loss: contextLoss,
    screenshots: screenshotRecords,
    validator: {
      local_preview_url_policy: localPreviewUrlPolicy,
      pick_roundtrips: pickRoundtrips,
      semantic_stability: semanticStability,
      unsupported_layers: initial.unsupported_layers,
      viewer_disabled_parity: {
        viewer_enabled_digest: recoveredSurface.scene.scientific_result_sha256,
        viewer_disabled_digest: disabledSurface.scene.scientific_result_sha256,
        parity_pass: true,
      },
    },
    capture: captureProvenance,
    capture_provenance_status: captureProvenanceTrust,
    profile_validated: false,
    scientific_validated: false,
    evidence_sha256: "",
  };
  assert(Object.keys(evidence).length === 19, "Render evidence top-level contract changed");
  if (!acceptBaseline) {
    const replayEvidence = {
      schema: "sema.phase10-visual-regression-replay/v4",
      profile_id: profileId,
      baseline_evidence: {
        path: "runs/phase10/render-evidence.json",
        file_sha256: acceptedEvidenceSha256,
        evidence_sha256: acceptedEvidence.evidence_sha256,
        capture_id: acceptedEvidence.capture.capture_id,
        validator_run_id: acceptedEvidence.capture.validator_run_id,
        session_id: acceptedEvidence.capture.session_id,
      },
      replay_capture: captureProvenance,
      scene_sha256: sceneSha256,
      viewer_bundle: { manifest: bundleManifest, sha256: bundleSha256 },
      captures: visualComparisons,
      pixel_equality_observed: visualRegressionReplayPass,
      capture_provenance_status: captureProvenanceTrust,
      visual_regression_replay_pass: false,
      evidence_sha256: "",
      scientific_validated: false,
    };
    await writeVisualReplay(replayEvidence, screenshotBuffers);
  }
  let baselinePreserved = false;
  if (acceptBaseline) {
    baselinePreserved = Boolean(
      !replaceBaseline
      &&
      acceptedEvidence?.schema === "sema.phase10-render-evidence/v4"
      && acceptedEvidence.evidence_sha256 === selfDigest(acceptedEvidence)
      && acceptedEvidence.capture?.completed === true
      && acceptedEvidence.capture?.fresh_stack === true
      && acceptedEvidence.capture?.mode === "baseline"
      && acceptedEvidence.capture_provenance_status === "technical_untrusted"
      && acceptedEvidence.profile_validated === false
      && acceptedEvidence.capture?.validator_sha256 === validatorSourceSha256
      && acceptedEvidence.capture?.profile_sha256 === profileSha256
      && configuredBundleSha256 === bundleSha256
      && acceptedEvidence.scene?.sha256 === sceneSha256
      && acceptedEvidence.viewer_bundle?.sha256 === bundleSha256
      && canonicalJson(acceptedEvidence.viewer_bundle?.manifest) === canonicalJson(bundleManifest)
      && scales.every((scale) => visualComparisons.find((entry) => entry.scale_id === scale)?.exact_match),
    );
    if (!baselinePreserved) await writeEvidence(evidence, screenshotBuffers);
  } else {
    assert(sha256(await readFile(acceptedEvidencePath)) === acceptedEvidenceSha256, "Accepted render evidence changed during replay validation");
  }
  console.log(JSON.stringify({
    evidence: relative(semaRoot, acceptBaseline ? join(runRoot, "render-evidence.json") : join(runRoot, "visual-regression-replay.json")),
    scene_sha256: sceneSha256,
    viewer_bundle_sha256: bundleSha256,
    external_reference_preview_sha256: referenceMetadata.preview_sha256,
    evidence_schema: acceptBaseline ? "sema.phase10-render-evidence/v4" : "sema.phase10-visual-regression-replay/v4",
    validator_run_id: validatorRunId,
    validator_session_id: validatorSessionId,
    capture_id: captureId,
    baseline_capture_id: acceptBaseline ? captureId : acceptedEvidence.capture.capture_id,
    minimum_fps: Math.min(...scaleProfiles.map((profile) => profile.average_fps)),
    interaction_interval_ms: interactionInterval,
    canonical_interval_ms: canonicalInterval,
    pick_p95_ms: pickP95,
    dropped_frames: scaleProfiles.reduce((sum, profile) => sum + profile.dropped_frames, 0),
    gpu_allocated_bytes: Math.max(...scaleProfiles.map((profile) => profile.gpu_allocated_bytes)),
    gpu_resource_count: Math.max(...scaleProfiles.map((profile) => profile.gpu_resource_count)),
    pick_roundtrips: pickRoundtrips.length,
    screenshot_sha256: Object.fromEntries(screenshotRecords.map((entry) => [entry.scale_id, entry.sha256])),
    pixel_equality_observed: acceptBaseline ? null : visualComparisons.every((entry) => entry.exact_match),
    capture_provenance_status: captureProvenanceTrust,
    visual_regression_replay_pass: false,
    baseline_preserved: acceptBaseline ? baselinePreserved : null,
    scientific_validated: false,
  }, null, 2));
}

async function runLifecycleProbe(kind) {
  if (kind === "timeout") {
    let timedOut = false;
    try {
      await processOwner.run(
        "timeout-probe",
        process.execPath,
        ["-e", "const {spawn}=require('node:child_process');spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{stdio:'ignore'}).unref();setInterval(()=>{},1000)"],
        viewerDir,
        150,
        "ignore",
      );
    } catch (error) {
      // Recognize only the validator's explicit bounded-deadline failure.
      timedOut = /deadline expired/.test(String(error));
    }
    assert(timedOut && processOwner.groups.size === 0, "Timeout probe did not reap its forking process group");
  } else if (kind === "forking-child") {
    await processOwner.run(
      "forking-child-probe",
      process.execPath,
      ["-e", "const {spawn}=require('node:child_process');spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{stdio:'ignore'}).unref()"],
      viewerDir,
      5_000,
      "ignore",
    );
    assert(processOwner.groups.size === 0, "Forking-child probe left an owned process group");
  } else if (kind === "cdp-hang") {
    class HangingSocket extends EventTarget {
      constructor() {
        super();
        this.readyState = 1;
      }
      send() {}
      close() {
        this.readyState = 3;
        this.dispatchEvent(new Event("close"));
      }
    }
    const priorDeadline = thresholds.cdpRequestMs;
    thresholds.cdpRequestMs = 75;
    const socket = new HangingSocket();
    const connection = new CdpConnection(socket);
    let requestTimedOut = false;
    try {
      await connection.send("Probe.neverReplies");
    } catch (error) {
      // Recognize only the CDP request's explicit bounded-deadline failure.
      requestTimedOut = /deadline expired/.test(String(error));
    }
    assert(requestTimedOut && connection.pending.size === 0, "CDP hang probe left a pending request");
    const rejectedOnError = connection.send("Probe.errors").then(() => false, () => true);
    socket.dispatchEvent(new Event("error"));
    assert(await rejectedOnError, "CDP error did not reject a pending request");
    await connection.close();
    thresholds.cdpRequestMs = priorDeadline;
  } else if (kind === "path-confinement") {
    const probeRoot = await mkdtemp(join(tmpdir(), "sema-phase10-path-"));
    const probePublicRoot = join(probeRoot, "viewer/public/data");
    const outsideRoot = join(probeRoot, "outside");
    const outsideSentinel = join(outsideRoot, "sentinel.txt");
    try {
      await mkdir(probePublicRoot, { recursive: true });
      await mkdir(outsideRoot, { recursive: true });
      await writeFile(outsideSentinel, "unchanged\n", { flag: "wx" });
      await symlink(outsideRoot, join(probePublicRoot, "linked-outside"));
      const rejected = [];
      for (const candidate of [
        "/tmp/phase10-absolute.jpg",
        "C:\\phase10-absolute.jpg",
        "viewer/public/data/../../outside.jpg",
        "viewer/public/data-prefix/outside.jpg",
        "viewer/public/data/linked-outside/overwrite.jpg",
      ]) {
        try {
          await resolvePinnedPreview(candidate, "write", probePublicRoot);
        } catch {
          rejected.push(candidate);
        }
      }
      assert(rejected.length === 5, "A path-confinement escape probe was accepted");
      assert((await readFile(outsideSentinel, "utf8")) === "unchanged\n", "A path-confinement probe wrote outside the public-data root");
    } finally {
      await rm(probeRoot, { recursive: true, force: true });
    }
  } else if (kind === "network") {
    const sourceScene = JSON.parse(await readFile(join(biologicalRoot, "viewer/public/data/scene.json"), "utf8"));
    const referencePreview = await prepareReferencePreview(sourceScene.measurement_sources[0]);
    await ensureProductionBuild();
    bundleManifest = await createBundleManifest(referencePreview.served_path);
    bundleSha256 = sha256(Buffer.from(canonicalJson(bundleManifest)));
    assert(bundleSha256 === configuredBundleSha256, "Network probe bundle manifest differs from profile");
    await ensureSema();
    await ensurePreview();
    configureAllowedRequestContracts();
    await launchChrome();
    await navigate(`${previewOrigin}/`);
    const policy = await exerciseOfflineRequestPolicy();
    assert(policy.blocked_probes.length === 9, "Exact request policy probe was incomplete");
  } else if (kind === "signal") {
    const record = processOwner.spawn(
      "signal-probe",
      process.execPath,
      ["-e", "const {spawn}=require('node:child_process');spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{stdio:'ignore'}).unref();setInterval(()=>{},1000)"],
      viewerDir,
      "ignore",
    );
    setTimeout(() => process.kill(process.pid, "SIGTERM"), 100);
    await processOwner.waitForExit(record);
    assert(shutdownController.signal.aborted, "Signal probe did not abort validation");
  } else {
    throw new Error(`Unknown lifecycle probe ${kind}`);
  }
  console.log(JSON.stringify({ schema: "sema.phase10-lifecycle-probe/v1", probe: kind, pass: true }));
}

async function cleanup() {
  try {
    await browserCdp?.close();
  } finally {
    await processOwner.terminateAll();
    if (chromeProfile) {
      await rm(chromeProfile, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    }
  }
}

const signalExitCodes = { SIGINT: 130, SIGTERM: 143, SIGHUP: 129, SIGQUIT: 131 };
function handleSignal(signal) {
  if (receivedSignal) return;
  receivedSignal = signal;
  shutdownController.abort(new Error(`Phase 10 validator received ${signal}`));
  for (const record of processOwner.groups.values()) processOwner.signalGroup(record, signal === "SIGQUIT" ? "SIGTERM" : signal);
}
for (const signal of Object.keys(signalExitCodes)) process.once(signal, () => handleSignal(signal));

(async () => {
  try {
    if (lifecycleProbe) await runLifecycleProbe(lifecycleProbe);
    else await main();
  } catch (error) {
    if (!receivedSignal) {
      console.error(error instanceof Error ? error.stack ?? error.message : error);
      process.exitCode = 1;
    }
  } finally {
    let cleanupPassed = true;
    try {
      await cleanup();
    } catch (error) {
      cleanupPassed = false;
      console.error(error instanceof Error ? error.stack ?? error.message : error);
      process.exitCode = 1;
    }
    if (receivedSignal && cleanupPassed) {
      process.exitCode = lifecycleProbe === "signal" ? 0 : signalExitCodes[receivedSignal];
    }
  }
})();
