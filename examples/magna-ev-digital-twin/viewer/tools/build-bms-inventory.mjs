import { createHash } from "node:crypto";
import { mkdir, readFile, realpath, writeFile } from "node:fs/promises";
import { dirname, isAbsolute, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const viewerRoot = dirname(dirname(fileURLToPath(import.meta.url)));
const projectRoot = dirname(viewerRoot);
const repositoryRoot = dirname(dirname(dirname(projectRoot)));
const referenceRoot = join(projectRoot, "assets/sources/ennoid-bms-daf72c9");
const manifestPath = join(referenceRoot, "source.json");
const outputPath = join(referenceRoot, "electrical-inventory.json");
const args = process.argv.slice(2);
if (args.length !== 2 || args[0] !== "--source-root" || !isAbsolute(args[1])) throw new Error("Usage: node viewer/tools/build-bms-inventory.mjs --source-root /absolute/path/to/ENNOID-BMS");
const realRepositoryRoot = await realpath(repositoryRoot);
const localSourceRoot = await realpath(resolve(args[1]));

function isWithin(root, candidate) {
  return candidate === root || candidate.startsWith(`${root}${sep}`);
}

if (isWithin(realRepositoryRoot, localSourceRoot) || isWithin(localSourceRoot, realRepositoryRoot)) throw new Error("The ENNOID source root must be a disjoint local checkout outside this repository");
const manifestBytes = await readFile(manifestPath);
const manifest = JSON.parse(manifestBytes.toString("utf8"));
const manifestSha256 = createHash("sha256").update(manifestBytes).digest("hex");
if (
  manifest.schema !== "sema.circuitframe-reference-source/v1"
  || manifest.source_id !== "ennoid-bms-daf72c9"
  || manifest.source_commit !== "daf72c927d4134cad95bb57da6d85807adf948b0"
  || manifestSha256 !== "b393ebda17485f3b123c64f6a081241a070665726e24864e152d8a8aef7e8cac"
  || manifest.artifact_availability !== "metadata and verified digests only; source artifacts and generated inventory are not redistributed by this repository"
  || !Array.isArray(manifest.artifacts)
) throw new Error("ENNOID source manifest does not match the pinned metadata-only reference record");

function compareCodePoints(left, right) {
  let leftIndex = 0;
  let rightIndex = 0;
  while (leftIndex < left.length && rightIndex < right.length) {
    const leftCodePoint = left.codePointAt(leftIndex);
    const rightCodePoint = right.codePointAt(rightIndex);
    if (leftCodePoint !== rightCodePoint) return leftCodePoint - rightCodePoint;
    leftIndex += leftCodePoint > 0xffff ? 2 : 1;
    rightIndex += rightCodePoint > 0xffff ? 2 : 1;
  }
  return leftIndex < left.length ? 1 : rightIndex < right.length ? -1 : 0;
}

const verifiedArtifacts = [];
const artifactPaths = new Set();
for (const artifact of manifest.artifacts) {
  if (
    typeof artifact.source_path !== "string"
    || artifact.source_path.length === 0
    || !Number.isSafeInteger(artifact.bytes)
    || artifact.bytes < 0
    || typeof artifact.sha256 !== "string"
    || !/^[0-9a-f]{64}$/.test(artifact.sha256)
    || artifactPaths.has(artifact.source_path)
  ) throw new Error("ENNOID source manifest contains an invalid or duplicate artifact record");
  artifactPaths.add(artifact.source_path);
  const resolvedSourcePath = resolve(localSourceRoot, artifact.source_path);
  if (!isWithin(localSourceRoot, resolvedSourcePath)) throw new Error(`Source path escapes the supplied ENNOID root: ${artifact.source_path}`);
  const sourcePath = await realpath(resolvedSourcePath);
  if (!isWithin(localSourceRoot, sourcePath)) throw new Error(`Source path resolves outside the supplied ENNOID root: ${artifact.source_path}`);
  const sourceBytes = await readFile(sourcePath);
  const sourceSha256 = createHash("sha256").update(sourceBytes).digest("hex");
  if (sourceBytes.byteLength !== artifact.bytes || sourceSha256 !== artifact.sha256) throw new Error(`Source artifact does not match its manifest record: ${artifact.source_path}`);
  verifiedArtifacts.push({ artifact, sourceBytes });
}

function quotedValue(line) {
  const start = line.indexOf('"');
  const end = line.indexOf('"', start + 1);
  return start >= 0 && end > start ? line.slice(start + 1, end) : "";
}

function parseSheet({ artifact, sourceBytes }) {
  const lines = sourceBytes.toString("utf8").split("\n");
  const components = [];
  const labels = new Set();
  let component = null;
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index].trim();
    if (line === "$Comp") component = { library_symbol: "", reference: "", value: "", footprint: "", position: [] };
    else if (component && line.startsWith("L ")) component.library_symbol = line.slice(2).split(" ")[0];
    else if (component && line.startsWith("F 0 ")) component.reference = quotedValue(line);
    else if (component && line.startsWith("F 1 ")) component.value = quotedValue(line);
    else if (component && line.startsWith("F 2 ")) component.footprint = quotedValue(line);
    else if (component && line.startsWith("P ")) component.position = line.split(" ").filter(Boolean).slice(1, 3).map(Number);
    else if (component && line === "$EndComp") {
      components.push(component);
      component = null;
    } else if ((line.startsWith("Text Label ") || line.startsWith("Text HLabel ") || line.startsWith("Text GLabel ")) && lines[index + 1]) labels.add(lines[index + 1].trim());
  }
  return {
    path: artifact.source_path,
    sha256: artifact.sha256,
    components,
    labels: [...labels].sort(compareCodePoints),
    wire_segments: lines.filter((line) => line.trim() === "Wire Wire Line").length,
    junctions: lines.filter((line) => line.trim().startsWith("Connection ~ ")).length,
  };
}

const sheets = verifiedArtifacts.filter(({ artifact }) => artifact.source_path.endsWith(".sch")).map(parseSheet);
const componentsByReference = new Map();
for (const sheet of sheets) {
  for (const component of sheet.components) {
    const key = `${sheet.path}:${component.reference}`;
    const existing = componentsByReference.get(key);
    if (existing) {
      existing.unit_records += 1;
      if (!existing.positions.some((position) => position[0] === component.position[0] && position[1] === component.position[1])) existing.positions.push(component.position);
    } else {
      componentsByReference.set(key, { sheet: sheet.path, reference: component.reference, value: component.value, library_symbol: component.library_symbol, footprint: component.footprint, positions: [component.position], unit_records: 1 });
    }
  }
}
const components = [...componentsByReference.values()].sort((left, right) => compareCodePoints(left.reference, right.reference) || compareCodePoints(left.sheet, right.sheet));
const inventory = {
  schema: "sema.circuitframe-electrical-source-inventory/v1",
  generated_from: { source_id: manifest.source_id, source_commit: manifest.source_commit, source_manifest_sha256: manifestSha256 },
  role: "reference-only source comparator; not the canonical 800 V vehicle design",
  applicability: manifest.applicability,
  legal_review: manifest.legal_review,
  topology_limitations: "KiCad symbols, references, values, footprints, labels, wire-segment counts, and junction counts are preserved. Pin-to-net connectivity and electrical validity are not inferred by this inventory.",
  summary: {
    sheets: sheets.length,
    component_records: sheets.reduce((sum, sheet) => sum + sheet.components.length, 0),
    unique_components: components.length,
    integrated_circuits: components.filter((component) => component.reference.startsWith("U")).length,
    wire_segments: sheets.reduce((sum, sheet) => sum + sheet.wire_segments, 0),
    junctions: sheets.reduce((sum, sheet) => sum + sheet.junctions, 0),
    named_labels: new Set(sheets.flatMap((sheet) => sheet.labels)).size,
  },
  sheets: sheets.map((sheet) => ({ path: sheet.path, sha256: sheet.sha256, component_records: sheet.components.length, unique_components: new Set(sheet.components.map((component) => component.reference)).size, wire_segments: sheet.wire_segments, junctions: sheet.junctions, labels: sheet.labels })),
  components,
};
await mkdir(dirname(outputPath), { recursive: true });
await writeFile(outputPath, `${JSON.stringify(inventory, null, 2)}\n`);
console.log(JSON.stringify({ output: outputPath, ...inventory.summary, sha256: createHash("sha256").update(await readFile(outputPath)).digest("hex") }));
