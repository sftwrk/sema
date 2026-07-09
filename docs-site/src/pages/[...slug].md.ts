// Per-page raw Markdown: append `.md` to any docs URL to get the LLM-friendly
// source (e.g. /language/overview.md). Powers the "Copy page" / "View as Markdown"
// actions and the "Open in ChatGPT/Claude" deep links.
import type { APIRoute, GetStaticPaths } from 'astro';
import { getCollection } from 'astro:content';

export const getStaticPaths = (async () => {
  const docs = await getCollection('docs');
  return docs
    .filter((e) => e.id !== 'index' && e.data?.title)
    .map((e) => ({ params: { slug: e.id }, props: { entry: e } }));
}) satisfies GetStaticPaths;

export const GET: APIRoute = ({ props, site }) => {
  const entry = (props as { entry: any }).entry;
  const title: string = entry.data.title ?? entry.id;
  const desc: string = entry.data.description ? `> ${entry.data.description}\n\n` : '';
  const body: string = (entry.body ?? '').trim();
  const origin = (site ?? new URL('https://sema.49.12.246.95.sslip.io')).origin;
  const header =
    `<!-- Sema documentation — ${title}\n` +
    `     Sema is a new AI-native, neurosymbolic programming language most models\n` +
    `     have not been trained on. Full corpus: ${origin}/llms-full.txt\n` +
    `     Install language support: ${origin}/install-skill/ -->\n\n`;
  const md = `${header}# ${title}\n\n${desc}${body}\n`;
  return new Response(md, {
    headers: { 'Content-Type': 'text/markdown; charset=utf-8' },
  });
};
