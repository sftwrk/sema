// /llms-full.txt — the entire documentation corpus as one Markdown file, ordered
// for reading. Paste it into any model that hasn't been trained on Sema.
import type { APIRoute } from 'astro';
import { getCollection } from 'astro:content';

const RANK: Record<string, number> = {
  start: 0,
  language: 1,
  neurosymbolic: 2,
  governance: 3,
  stdlib: 4,
  guides: 5,
  examples: 6,
  reference: 7,
};

export const GET: APIRoute = async ({ site }) => {
  const origin = (site ?? new URL('https://sema.49.12.246.95.sslip.io')).origin;
  const docs = (await getCollection('docs')).filter(
    (e) => e.data?.title && e.id !== 'index' && !(e.filePath ?? '').endsWith('.mdx'),
  );

  const top = (e: any) => (e.id.includes('/') ? e.id.split('/')[0] : 'root');
  const ord = (e: any) => e.data?.sidebar?.order ?? 999;
  docs.sort((a, b) => (RANK[top(a)] ?? 9) - (RANK[top(b)] ?? 9) || ord(a) - ord(b) || a.id.localeCompare(b.id));

  let out = '# Sema — the AI-native, neurosymbolic programming language\n\n';
  out += '> Complete documentation corpus for large language models. Sema has a real Rust\n';
  out += '> reference implementation; syntax is Python-shaped, but models, contracts, effects,\n';
  out += '> and semantics are language constructs. Install language support for your coding\n';
  out += `> agent at ${origin}/install-skill/.\n\n`;
  out += '---\n';

  for (const e of docs) {
    out += `\n# ${e.data.title}\n\n`;
    out += `Source: ${origin}/${e.id}/\n\n`;
    if (e.data.description) out += `> ${e.data.description}\n\n`;
    out += (e.body ?? '').trim() + '\n\n---\n';
  }

  return new Response(out, { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
};
