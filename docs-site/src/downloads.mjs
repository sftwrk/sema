import { createHash } from 'node:crypto';
import { readFileSync, realpathSync, statSync } from 'node:fs';
import { resolve, sep } from 'node:path';
import manifest from './data/downloads.json';

export const TERMS_VERSION = '2026-10-12';
export const TERMS_URL = `/legal/sema-${TERMS_VERSION}/`;
// Injected from Astro's resolved publicDir during config setup, not this emitted module's URL.
const publicRoot = import.meta.env.SEMA_RELEASE_PUBLIC_ROOT;
const targets = new Set(['aarch64-apple-darwin', 'x86_64-unknown-linux-gnu', 'x86_64-pc-windows-msvc']);
const kinds = new Set(['native-cli', 'native-lsp', 'native-toolchain', 'vscode-extension']);
const gates = ['security', 'licenses', 'platform', 'packaging', 'provenance'];
const digest = (bytes) => createHash('sha256').update(bytes).digest('hex');
const fail = (message) => { throw new Error(`Release downloads withheld: ${message}`); };
const object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
const sha = (value) => typeof value === 'string' && /^[a-f0-9]{64}$/.test(value);
const safeName = (value) => typeof value === 'string' && /^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(value) && !value.includes('..');

function readPublic(path, prefix) {
  if (typeof path !== 'string' || !path.startsWith(prefix) ||
      !path.slice(1).split('/').every(safeName)) fail('invalid local asset path');
  const root = realpathSync(publicRoot);
  const file = realpathSync(resolve(root, path.slice(1)));
  if (!file.startsWith(`${root}${sep}`) || !statSync(file).isFile()) fail('asset escapes public directory');
  return readFileSync(file);
}

function boundFile(reference, prefix) {
  if (!object(reference) || !sha(reference.sha256)) fail('missing asset digest');
  const bytes = readPublic(reference.path, prefix);
  if (digest(bytes) !== reference.sha256) fail(`digest mismatch: ${reference.path}`);
  return bytes;
}

function legalDigest(name) {
  return digest(readPublic(`/legal/${name}-${TERMS_VERSION}.txt`, '/legal/'));
}

/** Main supplies qualified exact-byte artifacts; this checks consistency, not scientific validity. */
export function loadDownloads() {
  if (!object(manifest) || manifest.schema !== 1 || !Array.isArray(manifest.releases)) fail('invalid manifest');
  const seenVersions = new Set();
  const seenIds = new Set();
  const seenFiles = new Set();
  return manifest.releases.map((release) => {
    if (!object(release) || !/^\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?$/.test(release.version) ||
        seenVersions.has(release.version) || release.termsVersion !== TERMS_VERSION ||
        !Array.isArray(release.artifacts) || release.artifacts.length === 0) fail('invalid release or terms version');
    seenVersions.add(release.version);
    const evidence = JSON.parse(boundFile(release.evidence, '/downloads/evidence/').toString('utf8'));
    if (!object(evidence) || evidence.schema !== 1 || evidence.version !== release.version ||
        evidence.termsVersion !== TERMS_VERSION || evidence.approved !== true ||
        typeof evidence.reviewer !== 'string' || evidence.reviewer.trim().length === 0 ||
        !/^[a-f0-9]{40}$/.test(evidence.sourceCommit) || !Array.isArray(evidence.artifacts) ||
        evidence.artifacts.length !== release.artifacts.length) fail('release qualification does not match');
    const artifacts = release.artifacts.map((artifact) => {
      if (!object(artifact) || !safeName(artifact.id) || seenIds.has(artifact.id) ||
          !safeName(artifact.filename) || seenFiles.has(artifact.filename) ||
          typeof artifact.label !== 'string' || artifact.label.trim().length === 0 || artifact.label.length > 160 ||
          !kinds.has(artifact.kind) || !sha(artifact.sha256) ||
          !Number.isSafeInteger(artifact.bytes) || artifact.bytes <= 0) fail('invalid artifact');
      const extension = artifact.kind === 'vscode-extension';
      if (extension ? artifact.target !== 'vscode' || !artifact.filename.endsWith('.vsix') :
          !targets.has(artifact.target) || !/\.(tar\.gz|tar\.xz|zip)$/.test(artifact.filename)) fail('unsupported artifact target or format');
      seenIds.add(artifact.id);
      seenFiles.add(artifact.filename);
      const path = `/downloads/artifacts/${artifact.filename}`;
      const bytes = boundFile({ path, sha256: artifact.sha256 }, '/downloads/artifacts/');
      if (bytes.length !== artifact.bytes) fail(`size mismatch: ${artifact.filename}`);
      const subjects = evidence.artifacts.filter((subject) => subject.id === artifact.id);
      if (subjects.length !== 1) fail('artifact missing or duplicated in qualification');
      const subject = subjects[0];
      for (const key of ['filename', 'kind', 'target', 'sha256', 'bytes']) {
        if (subject[key] !== artifact[key]) fail(`qualification subject mismatch: ${key}`);
      }
      if (!object(subject.gates) || gates.some((gate) => subject.gates[gate] !== 'pass') ||
          !Array.isArray(subject.evidenceRefs) || subject.evidenceRefs.length === 0) fail('qualification gates incomplete');
      for (const reference of subject.evidenceRefs) boundFile(reference, '/downloads/evidence/');
      const required = {
        license: legalDigest(extension ? 'vscode-license' : 'sema-license'),
        terms: legalDigest('sema-terms'),
        notice: legalDigest(extension ? 'vscode-notice' : 'sema-notice'),
      };
      if (!object(subject.legalMembers)) fail('missing archive legal inventory');
      for (const [key, expected] of Object.entries(required)) {
        const member = subject.legalMembers[key];
        if (!object(member) || typeof member.member !== 'string' || member.sha256 !== expected) fail(`wrong embedded ${key}`);
      }
      if (!Array.isArray(artifact.notices) || artifact.notices.length === 0 ||
          !Array.isArray(subject.notices) || subject.notices.length !== artifact.notices.length) fail('missing upstream notices');
      artifact.notices.forEach((notice, index) => {
        if (!object(notice) || !object(subject.notices[index]) ||
            notice.path !== subject.notices[index].path || notice.sha256 !== subject.notices[index].sha256 ||
            typeof subject.notices[index].member !== 'string') fail('notice inventory differs');
        if (boundFile(notice, '/downloads/notices/').length === 0) fail('empty upstream notice');
      });
      return { ...artifact, path };
    });
    return { ...release, artifacts };
  });
}

/** Raw/LLM routes retain metadata, but direct readers use the same agreement workflow. */
export function releaseDownloadsMarkdown() {
  const releases = loadDownloads();
  if (releases.length === 0) {
    return 'No release downloads are enabled. A release is listed only after its artifacts, checksums, notices and supported-platform evidence have passed the release gates.';
  }
  const escape = (value) => value.replace(/[\\`*_{}\[\]<>()!#|]/g, '\\$&');
  return releases.map((release) => [
    `## SEMA ${release.version}`,
    `Read the [SEMA Release and Evaluation Terms, version ${TERMS_VERSION}](${TERMS_URL}) and [component licenses](/legal/licenses/). Select the initially unchecked agreement on the [downloads page](/downloads/) to enable downloads. Raw Markdown does not record or imply agreement.`,
    ...release.artifacts.map((artifact) => [
      `### ${escape(artifact.label)}`,
      `Target: ${artifact.target}. File: ${artifact.filename}. Size: ${artifact.bytes} bytes.`,
      `SHA-256: ${artifact.sha256}`,
      ...artifact.notices.map((notice, index) => `[Included third-party notices ${index + 1}](${notice.path}); SHA-256: ${notice.sha256}`),
    ].join('\n\n')),
    `[Release qualification evidence](${release.evidence.path}); SHA-256: ${release.evidence.sha256}`,
  ].join('\n\n')).join('\n\n');
}
