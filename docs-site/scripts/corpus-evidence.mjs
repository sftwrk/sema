import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileDigest } from './compiler-identity.mjs';

// Consume Main's canonical gate evidence; never duplicate its profile execution,
// source discovery, SDK installation or domain validators in the docs pipeline.
export function requireCorpusEvidence(root, cli, entryId, selectedProfile) {
  const file = process.env.SEMA_EXAMPLES_EVIDENCE;
  const python = process.env.SEMA_EXAMPLES_PYTHON;
  if (!file || !python || !path.isAbsolute(python)) throw new Error('INCOMPLETE: supply fresh SEMA_EXAMPLES_EVIDENCE and managed SEMA_EXAMPLES_PYTHON');
  const manifestFile = path.join(root, 'scripts/examples-manifest.json');
  const manifest = JSON.parse(fs.readFileSync(manifestFile, 'utf8'));
  const report = JSON.parse(fs.readFileSync(file, 'utf8'));
  const manifestHash = execFileSync(python, ['-c', 'import hashlib,json,sys; print(hashlib.sha256(json.dumps(json.load(open(sys.argv[1])),sort_keys=True).encode()).hexdigest())', manifestFile], { encoding: 'utf8', timeout: 10_000 }).trim();
  if (report.schema !== 'sema.examples-gate-evidence/v2' || report.identity?.binary_sha256 !== fileDigest(cli) || report.identity?.manifest_sha256 !== manifestHash) throw new Error('Corpus evidence is not bound to the current binary and canonical manifest');
  if (report.identity.runtime_only !== false || report.identity.paired !== true) throw new Error('Documentation contexts require actual paired CLI/runtime evidence');
  const artifactRoot = path.resolve(process.env.SEMA_EXAMPLES_ARTIFACTS ?? report.qualification?.portable?.artifacts ?? report.identity.artifact_directory);
  const recordedPath = path.win32.isAbsolute(report.identity.artifact_directory) && !path.posix.isAbsolute(report.identity.artifact_directory) ? path.win32 : path.posix;
  const artifacts = new Map(report.artifacts.map(record => [record.path, record.sha256]));
  if (artifacts.size !== report.artifacts.length) throw new Error('Duplicate retained corpus artifact identity');
  const retained = (original) => {
    const relative = recordedPath.relative(report.identity.artifact_directory, original);
    const parts = relative.split(recordedPath.sep);
    if (recordedPath.isAbsolute(relative) || parts.includes('..')) throw new Error('Corpus log escapes its recorded attempt');
    const key = parts.join('/');
    const file = path.join(artifactRoot, ...parts);
    const actual = fs.realpathSync(file);
    const confined = path.relative(fs.realpathSync(artifactRoot), actual);
    if (path.isAbsolute(confined) || confined.split(path.sep).includes('..') || fs.lstatSync(file).isSymbolicLink() || !fs.statSync(file).isFile() || artifacts.get(key) !== fileDigest(file)) throw new Error('Retained corpus artifact is absent, changed or unconfined');
    return file;
  };
  const entry = manifest.entries.find(row => row.id === entryId);
  if (!entry) throw new Error(`Unknown canonical corpus context: ${entryId}`);
  const profiles = entry.profiles.filter(profile => selectedProfile ? profile.id === selectedProfile : ['portable', 'managed-formal'].includes(profile.lane));
  if (!profiles.length) throw new Error(`INCOMPLETE: no admitted profile for context ${entryId}/${selectedProfile ?? 'portable'}`);
  const admitted = [...entry.source, ...entry.metadata, ...entry.data].sort();
  const selected = [];
  for (const profile of profiles) {
    const record = report.results.find(row => row.entry === entryId && row.profile === profile.id);
    const tiers = ['strict-check', 'strict-cli-run', 'runtime-typed', ...(profile.assure ? ['required-assurance'] : [])];
    if (record?.status !== 'PASS' || tiers.some(tier => !record.tiers?.includes(tier))) throw new Error(`INCOMPLETE: required corpus tiers missing for ${entryId}/${profile.id}`);
    for (const engine of ['tree', 'vm']) {
      const arm = record.engines?.[engine];
      if (!arm || !arm.snapshot || !arm.cli_behavioral_evidence) throw new Error(`Missing CLI-owned/typed corpus evidence: ${entryId}/${profile.id}/${engine}`);
      const hashes = arm.admission?.source_sha256;
      if (!hashes || JSON.stringify(Object.keys(hashes).sort()) !== JSON.stringify(admitted)) throw new Error(`Incomplete source admission: ${entryId}/${engine}`);
      for (const name of admitted) if (hashes[name] !== fileDigest(path.join(root, entry.project, name))) throw new Error(`Stale corpus source: ${entry.project}/${name}`);
      for (const packageId of entry.packages ?? []) {
        const pkg = manifest.packages.find(row => row.id === packageId);
        const installed = arm.admission.packages.find(row => row.name === pkg.namespace && row.version === pkg.version);
        if (!installed) throw new Error(`Missing canonical installed package identity: ${packageId}`);
        for (const name of [...pkg.source, ...pkg.metadata]) if (installed.source_sha256[name] !== fileDigest(path.join(root, pkg.project, name))) throw new Error(`Stale canonical package source: ${packageId}/${name}`);
      }
      for (const tier of ['check', 'run', 'runtime', ...(profile.assure ? ['assurance'] : [])]) {
        if (!arm.logs?.[tier]) throw new Error(`Retained corpus log missing: ${entryId}/${engine}/${tier}`);
        for (const suffix of ['', '.stdout', '.stderr', '.command.json', '.execution.json']) retained(arm.logs[tier] + suffix);
      }
    }
    selected.push({ entry: entryId, profile: profile.id, status: record.status, tiers: record.tiers });
  }
  return { evidence: path.resolve(file), selected, corpus_software_status: report.software_status, corpus_operational_status: report.operational_status, corpus_full_status: report.full_status, scope: 'Selected documented contexts only; software and operational qualification remain exactly as recorded.' };
}
