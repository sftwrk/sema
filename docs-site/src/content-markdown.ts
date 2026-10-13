import { releaseLegalTexts } from './release-legal';
import { releaseDownloadsMarkdown } from './downloads.mjs';

type Doc = {
  id: string;
  body?: string;
  filePath?: string;
  data: { title?: string; description?: string; sidebar?: { order?: number } };
};

export const sections: Array<[string, string]> = [
  ['root', 'Orientation and agent support'], ['start', 'Start here'],
  ['quick', 'Quick reference'], ['language', 'Language'],
  ['neurosymbolic', 'Neurosymbolic core'], ['governance', 'Governance'],
  ['stdlib', 'Standard library'], ['guides', 'Guides'],
  ['examples', 'Examples'], ['reference', 'Reference'],
  ['legal', 'Release terms and component licenses'],
];

export function compareDocs(a: Doc, b: Doc): number {
  const aRank = sections.findIndex(([key]) => key === (a.id.includes('/') ? a.id.split('/')[0] : 'root'));
  const bRank = sections.findIndex(([key]) => key === (b.id.includes('/') ? b.id.split('/')[0] : 'root'));
  return aRank - bRank || (a.data.sidebar?.order ?? 999) - (b.data.sidebar?.order ?? 999) || a.id.localeCompare(b.id);
}

// Authored MDX components have explicit raw forms. Legal text stays complete;
// unsupported imports/components still fail rather than disappearing silently.
export function markdownBody(entry: Doc): string {
  const body = (entry.body ?? '').trim();
  if (!entry.filePath?.endsWith('.mdx')) return body;
  const lines: string[] = [];
  let fence: string | undefined;
  let link: string | undefined;
  let presentationIndent = 0;
  let containsLegalText = false;
  const attr = (line: string, name: string): string => {
    const match = line.match(new RegExp(`\\b${name}="([^"]*)"`));
    if (!match) throw new Error(`${entry.id}: MDX component lacks ${name}`);
    return match[1];
  };
  for (const rawLine of body.split('\n')) {
    const line = rawLine.startsWith(' '.repeat(presentationIndent)) ? rawLine.slice(presentationIndent) : rawLine;
    const marker = line.match(/^\s*(`{3,}|~{3,})/);
    if (marker) {
      if (!fence) fence = marker[1];
      else if (marker[1][0] === fence[0] && marker[1].length >= fence.length) fence = undefined;
      lines.push(line);
      continue;
    }
    if (fence) { lines.push(line); continue; }
    if (/^import\s+.*from\s+['"]@astrojs\/starlight\/components['"];?$/.test(line)) continue;
    if (/^import (ReleaseDownloads|ReleaseLegalText) from ['"](?:\.\.\/){2,3}components\/\1\.astro['"];?$/.test(line)) continue;
    if (/^\s*<ReleaseDownloads\s*\/>\s*$/.test(line)) {
      lines.push(releaseDownloadsMarkdown());
    } else if (/^\s*<ReleaseLegalText document="[^"]+"\s*\/>\s*$/.test(line)) {
      const document = attr(line, 'document');
      if (!Object.hasOwn(releaseLegalTexts, document)) throw new Error(`${entry.id}: unknown release legal document: ${document}`);
      lines.push(releaseLegalTexts[document as keyof typeof releaseLegalTexts]);
      containsLegalText = true;
    } else if (/^\s*<LinkCard\b/.test(line)) {
      lines.push(`- [${attr(line, 'title')}](${attr(line, 'href')}): ${attr(line, 'description')}`);
    } else if (/^\s*<(Card|TabItem)\b/.test(line)) {
      presentationIndent = (rawLine.match(/^ */)?.[0].length ?? 0) + 2;
      lines.push(`\n### ${attr(line, line.includes('<TabItem') ? 'label' : 'title')}\n`);
    } else if (/^\s*<LinkButton\b/.test(line)) {
      link = attr(line, 'href');
    } else if (/^\s*<\/LinkButton>\s*$/.test(line)) {
      if (link) throw new Error(`${entry.id}: empty LinkButton`);
    } else if (/^\s*<\/?(?:Tabs|TabItem|CardGrid|Card)\b[^>]*>\s*$/.test(line)) {
      if (/^\s*<\/(?:Card|TabItem)>/.test(line)) presentationIndent = 0;
      continue;
    } else if (/^\s*(?:<\/?[A-Z]|import\s)/.test(line)) {
      throw new Error(`${entry.id}: unhandled MDX presentation: ${line.trim()}`);
    } else if (link && line.trim()) {
      lines.push(`[${line.trim()}](${link})`);
      link = undefined;
    } else {
      lines.push(line);
    }
  }
  if (fence || link) throw new Error(`${entry.id}: unclosed Markdown/MDX structure`);
  // Keep the imported legal document's terminal newline as well as its full text.
  const expanded = lines.join('\n');
  return containsLegalText ? expanded.trimStart() : expanded.trim();
}
