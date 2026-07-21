import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { dirname, join, resolve } from "node:path";

const viewerDir = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(viewerDir, "../../..");
const semaPort = 8790;
const viewerPort = 4177;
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

async function waitForSema(child) {
  for (let attempt = 0; attempt < 120; attempt += 1) {
    if (child.exitCode !== null) throw new Error(`Sema exited with ${child.exitCode}`);
    try {
      const response = await fetch(`http://127.0.0.1:${semaPort}/api/sema/status`, { signal: AbortSignal.timeout(500) });
      if (response.ok) return;
    } catch {
      // The bounded readiness loop waits while Sema parses and admits the model.
    }
    await new Promise((resolveWait) => setTimeout(resolveWait, 250));
  }
  throw new Error("Sema did not become ready within 30 seconds");
}

async function main() {
  await run("cargo", ["build", "-q", "-p", "sema-cli"], repoRoot);
  await run(join(repoRoot, "target/debug/sema"), ["run", "examples/biological-computer", "--", "--prepare-viewer"], repoRoot);
  const sema = start(join(repoRoot, "target/debug/sema"), ["run", "examples/biological-computer", "--", "--live", "--port", String(semaPort)], repoRoot);
  await waitForSema(sema);
  const vite = start(process.execPath, [join(viewerDir, "node_modules/vite/bin/vite.js"), "--host", "127.0.0.1", "--port", String(viewerPort), "--strictPort"], viewerDir);
  console.log(`Sema biological viewer: http://127.0.0.1:${viewerPort}`);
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
