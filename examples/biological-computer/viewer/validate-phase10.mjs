import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { access, mkdir, mkdtemp, readFile, rename, rm, writeFile } from "node:fs/promises";
import { constants as fsConstants } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const viewerDir = dirname(fileURLToPath(import.meta.url));
const biologicalRoot = resolve(viewerDir, "..");
const semaRoot = resolve(viewerDir, "../../..");
const runRoot = join(biologicalRoot, "runs/phase10");
const screenshotRoot = join(runRoot, "screenshots");
const replayRoot = join(runRoot, "visual-regression-replay");
const acceptBaseline = process.argv.includes("--accept-baseline");
let previewOrigin = "http://127.0.0.1:4177";
let semaPort = 8791;
let semaStatusUrl = `http://127.0.0.1:${semaPort}/api/sema/status`;
const chromePath = process.env.CHROME_BIN ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const profileText = await readFile(join(biologicalRoot, "phase10.toml"), "utf8");
const profileId = profileText.match(/^profile_id = "([^"]+)"$/m)?.[1];
const referenceMetadataSha256 = profileText.match(/^metadata_sha256 = "([a-f0-9]{64})"$/m)?.[1];
const configuredBundleSha256 = profileText.match(/^bundle_sha256 = "([a-f0-9]{64})"$/m)?.[1];
const threshold = (name) => {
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
};
const scales = ["atomic", "molecular", "cellular", "tissue"];
const scalePresets = { atomic: 15, molecular: 130, cellular: 445, tissue: 585 };
const screenshotSection = profileText.match(/\[screenshots\]\n([\s\S]*?)(?:\n\[|$)/)?.[1] ?? "";
const screenshotBaselines = Object.fromEntries(scales.map((scale) => {
  const digest = screenshotSection.match(new RegExp(`^${scale} = "([a-f0-9]{64})"$`, "m"))?.[1];
  if (!digest) throw new Error(`Phase 10 screenshot baseline ${scale} is absent`);
  return [scale, digest];
}));
const ownedChildren = new Set();
let browserCdp;
let pageSession;
let chromeProfile;

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

function delay(milliseconds) {
  return new Promise((resolveDelay) => setTimeout(resolveDelay, milliseconds));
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
  const response = await fetch(url, { cache: "no-store", signal: AbortSignal.timeout(timeoutMs) });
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
  const detail = lastError instanceof Error ? `: ${lastError.message}` : lastValue === undefined ? "" : `: ${JSON.stringify(lastValue).slice(0, 300)}`;
  throw new Error(`${message}${detail}`);
}

function start(command, args, cwd, stdio = ["ignore", "ignore", "ignore"], env = process.env) {
  const child = spawn(command, args, { cwd, stdio, env });
  ownedChildren.add(child);
  child.once("exit", () => ownedChildren.delete(child));
  return child;
}

async function run(command, args, cwd) {
  await new Promise((resolveRun, rejectRun) => {
    const child = spawn(command, args, { cwd, stdio: "inherit" });
    child.once("error", rejectRun);
    child.once("exit", (code, signal) => code === 0 ? resolveRun() : rejectRun(new Error(`${command} exited with ${code ?? signal}`)));
  });
}

async function ensureSema() {
  for (; semaPort <= 8801; semaPort += 1) {
    semaStatusUrl = `http://127.0.0.1:${semaPort}/api/sema/status`;
    try {
      const status = await fetchJson(semaStatusUrl, 1_000);
      if (
        status.schema === "sema.biological-live-status/v1"
        && status.sequence === 0
        && status.state_version === 0
      ) return null;
    } catch {
      break;
    }
  }
  assert(semaPort <= 8801, "No bounded local port is available for a fresh Sema stack");
  const sema = join(semaRoot, "target/debug/sema");
  if (!(await exists(sema))) await run("cargo", ["build", "-q", "-p", "sema-cli"], semaRoot);
  const child = start(sema, ["run", "examples/biological-computer", "--", "--live", "--port", String(semaPort)], semaRoot);
  await poll(
    () => fetchJson(semaStatusUrl, 1_000),
    (status) => status.schema === "sema.biological-live-status/v1",
    "Sema live service did not become ready",
    60_000,
    250,
  );
  return child;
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
  const child = start(
    process.execPath,
    [vite, "preview", "--host", "127.0.0.1", "--port", String(previewPort), "--strictPort"],
    viewerDir,
    ["ignore", "ignore", "ignore"],
    { ...process.env, SEMA_ORIGIN: `http://127.0.0.1:${semaPort}` },
  );
  await poll(
    async () => (await fetchBytes(previewOrigin, 1_000)).bytes.toString("utf8"),
    (html) => /\/assets\/index-[^"']+\.js/.test(html),
    "Production preview did not become ready",
    30_000,
    100,
  );
  return child;
}

class CdpConnection {
  constructor(socket) {
    this.socket = socket;
    this.nextId = 1;
    this.pending = new Map();
    socket.addEventListener("message", (event) => {
      const message = JSON.parse(String(event.data));
      if (!message.id) return;
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      if (message.error) pending.reject(new Error(`${pending.method}: ${message.error.message}`));
      else pending.resolve(message.result);
    });
  }

  static async connect(url) {
    const socket = new WebSocket(url);
    await new Promise((resolveOpen, rejectOpen) => {
      socket.addEventListener("open", resolveOpen, { once: true });
      socket.addEventListener("error", () => rejectOpen(new Error("Chrome CDP WebSocket failed")), { once: true });
    });
    return new CdpConnection(socket);
  }

  send(method, params = {}, sessionId) {
    const id = this.nextId++;
    return new Promise((resolveSend, rejectSend) => {
      this.pending.set(id, { method, resolve: resolveSend, reject: rejectSend });
      this.socket.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }));
    });
  }

  close() {
    this.socket.close();
  }
}

async function launchChrome() {
  assert(await exists(chromePath), `Chrome is unavailable at ${chromePath}`);
  chromeProfile = await mkdtemp(join(tmpdir(), "sema-phase10-chrome-"));
  const child = start(chromePath, [
    "--headless=new",
    "--remote-debugging-port=0",
    `--user-data-dir=${chromeProfile}`,
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-renderer-backgrounding",
    "--force-device-scale-factor=1",
    "--use-angle=metal",
    "--window-size=1440,1000",
    "about:blank",
  ], viewerDir, ["ignore", "ignore", "pipe"]);
  const websocketUrl = await new Promise((resolveUrl, rejectUrl) => {
    let diagnostic = "";
    const timer = setTimeout(() => rejectUrl(new Error(`Chrome CDP endpoint timed out: ${diagnostic.slice(-500)}`)), 20_000);
    child.stderr.on("data", (chunk) => {
      diagnostic += chunk.toString("utf8");
      const match = diagnostic.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (!match) return;
      clearTimeout(timer);
      resolveUrl(match[1]);
    });
    child.once("exit", (code, signal) => {
      clearTimeout(timer);
      rejectUrl(new Error(`Chrome exited before CDP was ready (${code ?? signal})`));
    });
  });
  browserCdp = await CdpConnection.connect(websocketUrl);
  const { targetId } = await browserCdp.send("Target.createTarget", { url: "about:blank" });
  const attached = await browserCdp.send("Target.attachToTarget", { targetId, flatten: true });
  pageSession = attached.sessionId;
  await Promise.all([
    browserCdp.send("Page.enable", {}, pageSession),
    browserCdp.send("Runtime.enable", {}, pageSession),
    browserCdp.send("Network.enable", {}, pageSession),
    browserCdp.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false }, pageSession),
  ]);
  return child;
}

async function evaluate(expression) {
  const result = await browserCdp.send("Runtime.evaluate", {
    expression,
    awaitPromise: true,
    returnByValue: true,
    userGesture: true,
  }, pageSession);
  if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
  return result.result.value;
}

async function navigate(url) {
  await browserCdp.send("Page.navigate", { url }, pageSession);
  await poll(
    () => evaluate("({href:location.href,surface:window.__SEMA_PHASE10__?.read()})"),
    (value) => value.href === url && value.surface?.ready,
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
  for (let index = 0; index < sampleCount; index += 1) {
    const ratio = (index % 30) / 29;
    const cross = ((index * 7) % 29) / 28;
    await browserCdp.send("Input.dispatchMouseEvent", {
      type: "mouseMoved",
      x: bounds.left + bounds.width * (0.25 + ratio * 0.5),
      y: bounds.top + bounds.height * (0.2 + cross * 0.6),
      button: "none",
      buttons: 0,
      pointerType: "mouse",
    }, pageSession);
    const waitMs = startedAt + (index + 1) * (1000 / thresholds.interactionHz) - performance.now();
    if (waitMs > 0) await delay(waitMs);
  }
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
  return window.at(-1).sequence === 30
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
  const acceptedEvidencePath = join(runRoot, "render-evidence.json");
  const acceptedEvidenceBytes = await exists(acceptedEvidencePath) ? await readFile(acceptedEvidencePath) : null;
  const acceptedEvidenceSha256 = acceptedEvidenceBytes ? sha256(acceptedEvidenceBytes) : null;
  const acceptedEvidence = acceptedEvidenceBytes ? JSON.parse(acceptedEvidenceBytes.toString("utf8")) : null;
  if (!acceptBaseline) {
    for (const scale of scales) {
      const baselineBytes = await readFile(join(screenshotRoot, `${scale}.png`));
      assert(sha256(baselineBytes) === screenshotBaselines[scale], `${scale} accepted baseline file differs from its pinned digest`);
    }
  }
  await ensureSema();
  await ensurePreview();
  await launchChrome();
  await navigate(`${previewOrigin}/`);
  const initial = await readSurface();
  assert(initial.viewer_enabled, "Production viewer did not initialize WebGL");
  assert(initial.profile_id === profileId, "Viewer telemetry profile identity differs");
  assert(initial.modeled_layers.every((layer) => layer.scientific_validated === false), "Modeled cellular/tissue layer claimed validation");
  const pausedAtSequence30 = await evaluate(`new Promise((resolve) => {
    const timeout = setTimeout(() => {
      clearInterval(monitor);
      resolve(false);
    }, 45000);
    const monitor = setInterval(() => {
      if (Number(document.body.dataset.semaSequence) < 30) return;
      clearTimeout(timeout);
      clearInterval(monitor);
      if (!document.querySelector('#play-toggle').classList.contains('paused')) document.querySelector('#play-toggle').click();
      resolve(true);
    }, 5);
  })`);
  assert(pausedAtSequence30, "Sema did not reach deterministic sequence 30");

  const sceneFetch = await fetchBytes(`${previewOrigin}/data/scene.json`);
  const sidecar = (await fetchBytes(`${previewOrigin}/data/scene.json.sha256`)).bytes.toString("utf8").trim().slice(0, 64);
  const sceneSha256 = sha256(sceneFetch.bytes);
  const scene = JSON.parse(sceneFetch.bytes.toString("utf8"));
  assert(sceneSha256 === sidecar && initial.scene.sha256 === sceneSha256, "Scene file/sidecar/browser digests differ");
  assert(scene.scene_sha256 === initial.scene.canonical_sha256 && scene.scene_sha256.length === 64, "Canonical scene digest is absent or changed");
  assert(scene.source.result_sha256 === initial.scene.scientific_result_sha256, "Scientific result binding differs");

  const bundleUrl = await evaluate("document.querySelector('script[type=module]').src");
  const bundleFetch = await fetchBytes(bundleUrl);
  const bundleName = basename(new URL(bundleUrl).pathname);
  const bundlePath = `viewer/dist/assets/${bundleName}`;
  const localBundle = await readFile(join(biologicalRoot, bundlePath));
  const bundleSha256 = sha256(bundleFetch.bytes);
  assert(bundleSha256 === sha256(localBundle), "Served production bundle differs from dist bytes");

  const reference = initial.external_reference;
  assert(reference?.id === scene.measurement_sources[0].id, "Measured reference identity differs");
  assert(reference.fidelity === "measured" && reference.geometry_input === false, "Measured reference crossed the geometry boundary");
  assert(reference.image_id && reference.license && reference.preview_url && reference.deep_zoom_url, "Measured reference metadata is incomplete");
  const preview = await fetchBytes(reference.preview_url, 60_000);
  assert((preview.headers.get("content-type") ?? "").startsWith("image/"), "Measured reference preview is not an image");
  assert(preview.bytes.length > 1_024, "Measured reference preview is empty");
  const referenceMetadata = { ...scene.measurement_sources[0], preview_sha256: sha256(preview.bytes) };

  const canonical = await poll(
    readSurface,
    (surface) => canonicalWindow(surface.canonical_updates) !== null,
    "No sustained 10 Hz canonical Sema update window was observed",
    45_000,
    100,
  );
  const canonicalSamples = canonicalWindow(canonical.canonical_updates).map((sample) => ({
    sequence: sample.sequence,
    canonical: sample.canonical,
    simulation_digest: sample.simulation_digest,
    timestamp_ms: sample.timestamp_ms,
  }));
  const canonicalInterval = (canonicalSamples.at(-1).timestamp_ms - canonicalSamples[0].timestamp_ms) / (canonicalSamples.length - 1);
  assert(Math.abs(canonicalInterval - 1000 / thresholds.updateHz) <= thresholds.updateResidualMs, `Canonical cadence measured ${canonicalInterval.toFixed(3)} ms`);
  assert(canonicalSamples.every((sample, index) => sample.canonical
    && sample.simulation_digest === scene.source.result_sha256
    && (index === 0 || sample.sequence > canonicalSamples[index - 1].sequence)), "Canonical update identity or sequence failed");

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
    screenshotRecords.push({ scale_id: scale, path: screenshotPath, sha256: screenshotDigest });
    screenshotBuffers.push({ scale_id: scale, path: acceptBaseline ? screenshotPath : replayPath, bytes: screenshotBytes });
    visualComparisons.push({
      scale_id: scale,
      baseline_path: screenshotPath,
      baseline_sha256: screenshotBaselines[scale],
      replay_path: replayPath,
      replay_sha256: screenshotDigest,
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
  if (!acceptBaseline) {
    const visualRegressionReplayPass = visualComparisons.every((entry) => entry.exact_match);
    await writeVisualReplay({
      schema: "sema.phase10-visual-regression-replay/v1",
      profile_id: profileId,
      render_evidence: {
        path: "runs/phase10/render-evidence.json",
        sha256: acceptedEvidenceSha256,
      },
      scene_sha256: sceneSha256,
      viewer_bundle_sha256: bundleSha256,
      captures: visualComparisons,
      visual_regression_replay_pass: visualRegressionReplayPass,
      scientific_validated: false,
    }, screenshotBuffers);
    assert(visualRegressionReplayPass, `Canvas visual regression failed: ${JSON.stringify(visualComparisons)}`);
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
  await navigate(`${previewOrigin}/?phase10-viewer=disabled`);
  const disabledSurface = await readSurface();
  assert(!disabledSurface.viewer_enabled, "Viewer-disabled validation path initialized a renderer");
  assert(disabledSurface.scene.scientific_result_sha256 === recoveredSurface.scene.scientific_result_sha256, "Disabling the viewer changed scientific result bytes");

  const evidence = {
    schema: "sema.phase10-render-evidence/v1",
    profile_id: profileId,
    scene: {
      path: "viewer/public/data/scene.json",
      sha256: sceneSha256,
      canonical_sha256: scene.scene_sha256,
      scientific_result_sha256: scene.source.result_sha256,
    },
    viewer_bundle: { path: bundlePath, sha256: bundleSha256 },
    external_reference: {
      metadata: referenceMetadata,
      metadata_sha256: referenceMetadataSha256,
      role: "external_reference_only",
      geometry_input: false,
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
      pick_roundtrips: pickRoundtrips,
      semantic_stability: semanticStability,
      unsupported_layers: initial.unsupported_layers,
      viewer_disabled_parity: {
        viewer_enabled_digest: recoveredSurface.scene.scientific_result_sha256,
        viewer_disabled_digest: disabledSurface.scene.scientific_result_sha256,
        parity_pass: true,
      },
    },
    profile_validated: true,
    scientific_validated: false,
  };
  assert(Object.keys(evidence).length === 16, "Render evidence top-level contract changed");
  let baselinePreserved = false;
  if (acceptBaseline) {
    baselinePreserved = Boolean(
      acceptedEvidence
      && configuredBundleSha256 === bundleSha256
      && acceptedEvidence.scene?.sha256 === sceneSha256
      && acceptedEvidence.viewer_bundle?.sha256 === bundleSha256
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
    minimum_fps: Math.min(...scaleProfiles.map((profile) => profile.average_fps)),
    interaction_interval_ms: interactionInterval,
    canonical_interval_ms: canonicalInterval,
    pick_p95_ms: pickP95,
    dropped_frames: scaleProfiles.reduce((sum, profile) => sum + profile.dropped_frames, 0),
    gpu_allocated_bytes: Math.max(...scaleProfiles.map((profile) => profile.gpu_allocated_bytes)),
    gpu_resource_count: Math.max(...scaleProfiles.map((profile) => profile.gpu_resource_count)),
    pick_roundtrips: pickRoundtrips.length,
    screenshot_sha256: Object.fromEntries(screenshotRecords.map((entry) => [entry.scale_id, entry.sha256])),
    visual_regression_replay_pass: acceptBaseline ? null : visualComparisons.every((entry) => entry.exact_match),
    baseline_preserved: acceptBaseline ? baselinePreserved : null,
    scientific_validated: false,
  }, null, 2));
}

async function cleanup() {
  browserCdp?.close();
  const children = [...ownedChildren];
  for (const child of children) child.kill("SIGTERM");
  await Promise.all(children.map((child) => child.exitCode !== null
    ? undefined
    : Promise.race([
      new Promise((resolveExit) => child.once("exit", resolveExit)),
      delay(2_000),
    ])));
  for (const child of children) {
    if (child.exitCode === null) child.kill("SIGKILL");
  }
  await delay(100);
  if (chromeProfile) {
    await rm(chromeProfile, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
}

process.once("SIGINT", () => {
  for (const child of ownedChildren) child.kill("SIGINT");
});
process.once("SIGTERM", () => {
  for (const child of ownedChildren) child.kill("SIGTERM");
});

main().catch((error) => {
  console.error(error instanceof Error ? error.stack ?? error.message : error);
  process.exitCode = 1;
}).finally(cleanup);
