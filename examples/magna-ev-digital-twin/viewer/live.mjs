import { spawn, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { createConnection, createServer } from "node:net";
import { fileURLToPath } from "node:url";
import { dirname, join, resolve } from "node:path";

const viewerDir = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(viewerDir, "../../..");

function profilePort(key, fallback) {
  const profile = readFileSync(join(viewerDir, "../profiles/demo.toml"), "utf8");
  // Matches a TOML integer assignment such as `viewer_port = 4174`, capturing the digits.
  const match = profile.match(new RegExp(`^\\s*${key}\\s*=\\s*(\\d+)\\s*$`, "m"));
  return match ? Number(match[1]) : fallback;
}

const semaPort = profilePort("sema_port", 8794);
const viewerPort = profilePort("viewer_port", 4174);
const children = new Set();

function start(command, args, cwd) {
  const child = spawn(command, args, { cwd, stdio: "inherit" });
  children.add(child);
  child.once("exit", () => children.delete(child));
  return child;
}

function run(command, args, cwd) {
  return new Promise((resolveRun, rejectRun) => {
    const child = start(command, args, cwd);
    child.once("error", rejectRun);
    child.once("exit", (code, signal) => code === 0 ? resolveRun() : rejectRun(new Error(`${command} exited with ${code ?? signal}`)));
  });
}

function stop(signal = "SIGTERM") {
  for (const child of children) child.kill(signal);
}

function portFree(port) {
  return new Promise((resolvePort) => {
    const probe = createServer();
    probe.once("error", () => resolvePort(false));
    probe.once("listening", () => probe.close(() => resolvePort(true)));
    probe.listen(port, "127.0.0.1");
  });
}

function portAccepting(port) {
  return new Promise((resolvePort) => {
    const socket = createConnection({ port, host: "127.0.0.1" });
    socket.once("connect", () => {
      socket.destroy();
      resolvePort(true);
    });
    socket.once("error", () => resolvePort(false));
  });
}

async function preflight() {
  for (const [port, role] of [[semaPort, "Sema API"], [viewerPort, "Vite viewer"]]) {
    if (await portFree(port)) continue;
    throw new Error(
      `port ${port} (${role}) is already in use. Another CircuitFrame Lab instance is probably still running; `
      + `stop it, or change ${role === "Sema API" ? "sema_port" : "viewer_port"} in profiles/demo.toml. `
      + `To find the holder: lsof -nP -iTCP:${port} -sTCP:LISTEN`,
    );
  }
}

async function waitForSema(child) {
  for (let attempt = 0; attempt < 240; attempt += 1) {
    if (child.exitCode !== null) throw new Error(`Sema exited with ${child.exitCode}`);
    try {
      const response = await fetch(`http://127.0.0.1:${semaPort}/api/sema/status`, { signal: AbortSignal.timeout(1000) });
      if (response.ok) return;
    } catch {
      // The bounded readiness loop waits while Sema builds the panel basis, boards and assembly.
    }
    await new Promise((resolveWait) => setTimeout(resolveWait, 250));
  }
  throw new Error("Sema did not become ready within 60 seconds");
}

async function waitForViewer(child) {
  for (let attempt = 0; attempt < 120; attempt += 1) {
    if (child.exitCode !== null) throw new Error(`Vite exited with ${child.exitCode}`);
    if (await portAccepting(viewerPort)) return;
    await new Promise((resolveWait) => setTimeout(resolveWait, 250));
  }
  throw new Error("Vite did not become ready within 30 seconds");
}

function toolVersion(command) {
  const probe = spawnSync(command, ["--version"], { encoding: "utf8" });
  return probe.stdout ? probe.stdout.trim() : `${command}: not found`;
}

async function buildRuntime() {
  if (process.env.SEMA_SKIP_BUILD === "1") {
    console.log("SEMA_SKIP_BUILD=1 — reusing target/debug/sema without rebuilding");
    return;
  }
  try {
    await run("cargo", ["build", "-q", "-p", "sema-cli"], repoRoot);
  } catch (error) {
    throw new Error(
      `${error.message}\n`
      + `  cargo: ${toolVersion("cargo")}\n`
      + `  rustc: ${toolVersion("rustc")}\n`
      + "  The workspace needs a rustc that stabilised `unsigned_is_multiple_of` (1.87+).\n"
      + "  A second, older toolchain earlier on PATH forces a full rebuild that then fails.\n"
      + "  Fix PATH, or set SEMA_SKIP_BUILD=1 to reuse an already-built target/debug/sema.",
    );
  }
}

async function main() {
  await preflight();
  await buildRuntime();
  const sema = start(join(repoRoot, "target/debug/sema"), ["run", "examples/magna-ev-digital-twin", "--", "--live", "--port", String(semaPort)], repoRoot);
  await waitForSema(sema);
  const vite = start(process.execPath, [join(viewerDir, "node_modules/vite/bin/vite.js"), "--host", "127.0.0.1", "--port", String(viewerPort), "--strictPort"], viewerDir);
  await waitForViewer(vite);
  console.log(`Sema CircuitFrame viewer: http://127.0.0.1:${viewerPort}`);
  const [name, code, signal] = await Promise.race([
    new Promise((resolveExit) => sema.once("exit", (exitCode, exitSignal) => resolveExit(["Sema", exitCode, exitSignal]))),
    new Promise((resolveExit) => vite.once("exit", (exitCode, exitSignal) => resolveExit(["Vite", exitCode, exitSignal]))),
  ]);
  stop();
  if (code !== 0 && signal !== "SIGTERM" && signal !== "SIGINT") throw new Error(`${name} exited with ${code ?? signal}`);
}

process.once("SIGINT", () => stop("SIGINT"));
process.once("SIGTERM", () => stop("SIGTERM"));

main().catch((error) => {
  stop();
  console.error(error instanceof Error ? error.message : error);
  process.exitCode = 1;
});
