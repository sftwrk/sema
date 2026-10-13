// /llms.txt — the llms.txt standard index: a curated, link-first map of the docs
// for language models. Each link points at the raw Markdown (.md) of a page.
import type { APIRoute } from 'astro';
import { getCollection } from 'astro:content';
import { sections as SECTIONS } from '../content-markdown';



export const GET: APIRoute = async ({ site }) => {
  const origin = (site ?? new URL('https://sema.cortex.a2olabs.com')).origin;
  const docs = (await getCollection('docs')).filter(
    (e) => e.data?.title,
  );

  const bySection = new Map<string, typeof docs>();
  for (const e of docs) {
    const top = e.id.includes('/') ? e.id.split('/')[0] : 'root';
    if (!bySection.has(top)) bySection.set(top, [] as unknown as typeof docs);
    bySection.get(top)!.push(e);
  }
  const order = (e: any) => e.data?.sidebar?.order ?? 999;

  let out = '# Sema\n\n';
  out += '> The AI-native, neurosymbolic programming language. Models, contracts, effects, ';
  out += 'and semantics are language constructs — not library calls. Most LLMs have not been ';
  out += 'trained on Sema; this file and the linked Markdown teach it.\n\n';
  out += `Authored guide corpus with links to generated references: [llms-full.txt](${origin}/llms-full.txt). `;
  out += `Install language support for your agent: [install-skill](${origin}/install-skill/).\n\n`;

  for (const [key, label] of SECTIONS) {
    const entries = (bySection.get(key) ?? []).sort((a, b) => order(a) - order(b) || a.id.localeCompare(b.id));
    if (!entries.length) continue;
    out += `## ${label}\n\n`;
    for (const e of entries) {
      const d = e.data.description ? `: ${e.data.description}` : '';
      out += `- [${e.data.title}](${origin}/${e.id}.md)${d}\n`;
    }
    out += '\n';
  }

  return new Response(out, { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
};
