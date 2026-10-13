import { createHash } from 'node:crypto';

import { compilerJson, projectRoot } from './compiler.mjs';

export async function sourceContext(workspace, args, binary, signal) {
  const root = await projectRoot(workspace, args.project);
  const source = await compilerJson(['lsp', 'source', root, args.uri], binary, signal);
  if (typeof source.text !== 'string' || source.languageId !== 'sema') throw new Error('Compiler did not return a SEMA source record.');
  const lines = source.text.split('\n');
  const selected = lines.slice(args.startLine, args.startLine + args.lineCount);
  return {
    schema: 'sema.source-context/v1', uri: args.uri, languageId: 'sema', sourceKind: source.sourceKind,
    sourceSha256: createHash('sha256').update(source.text).digest('hex'),
    startLine: args.startLine, text: selected.join('\n'), totalLines: lines.length,
    nextLine: args.startLine + selected.length, hasMore: args.startLine + selected.length < lines.length,
    readOnly: true, provenance: 'compiler-authorized source catalog; no source execution',
  };
}

export async function lintContext(workspace, args, binary, signal) {
  const root = await projectRoot(workspace, args.project);
  const command = ['lint', root, '--json'];
  if (args.select !== undefined) command.push('--select', args.select.join(','));
  if (args.ignore !== undefined) command.push('--ignore', args.ignore.join(','));
  if (args.denyWarnings) command.push('--deny-warnings');
  const report = await compilerJson(command, binary, signal);
  if (report.schema !== 'sema.lint/v1' || !Array.isArray(report.diagnostics)) throw new Error('Compiler does not provide sema.lint/v1; update the toolchain.');
  const total = report.diagnostics.length;
  return { ...report, diagnostics: report.diagnostics.slice(args.offset, args.offset + args.limit),
    totalDiagnostics: total, offset: args.offset, hasMore: args.offset + args.limit < total,
    evidence: 'static source analysis only; dynamic rules require an explicitly requested run with --guidance',
  };
}

export async function ruleContext(workspace, _args, binary, signal) {
  await projectRoot(workspace);
  const report = await compilerJson(['lint', '--rules', '--json'], binary, signal);
  if (report.schema !== 'sema.lint-rules/v1' || !Array.isArray(report.rules)) throw new Error('Compiler does not provide the shared lint rule registry; update the toolchain.');
  return report;
}
