// Authored guides in reading order, with links to the complete generated corpus.
import type { APIRoute } from 'astro';
import { getCollection } from 'astro:content';
import { compareDocs, markdownBody } from '../content-markdown';

export const GET: APIRoute = async ({ site }) => {
  const origin = (site ?? new URL('https://sema.cortex.a2olabs.com')).origin;
  const docs = (await getCollection('docs')).filter(entry => entry.data?.title).sort(compareDocs);
  let out = '# Sema — authored guides and reference index\n\n';
  out += '> This file includes every authored guide, including the landing and skill pages.\n';
  out += '> Generated specifications, API pages, grammar and citations are linked below, not\n';
  out += '> duplicated into this bounded reading corpus. These documents describe both shipped\n';
  out += '> behavior and explicitly labelled design/history; snippets carry execution boundaries.\n\n';
  out += `Full page index: ${origin}/llms.txt\n\n`;
  const generated: typeof docs = [];
  for (const entry of docs) {
    if (/^reference\/(?:language-spec\/|stdlib-api\/|native-api\/|examples-api\/|grammar$|citations$)/.test(entry.id)) {
      generated.push(entry);
      continue;
    }
    out += `# ${entry.data.title}\n\nSource: ${origin}/${entry.id === 'index' ? '' : entry.id + '/'}\n\n`;
    if (entry.data.description) out += `> ${entry.data.description}\n\n`;
    out += markdownBody(entry) + '\n\n---\n\n';
  }
  out += '# Generated reference (complete per-page Markdown)\n\n';
  for (const entry of generated) out += `- [${entry.data.title}](${origin}/${entry.id}.md)\n`;
  if (Buffer.byteLength(out, 'utf8') > 2_000_000) throw new Error('Authored LLM corpus exceeds the reviewed 2 MB publication bound; revise the reading scope explicitly.');
  return new Response(out, { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
};
