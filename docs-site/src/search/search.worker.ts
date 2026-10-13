import MiniSearch from 'minisearch';
import { SEARCH_SCHEMA, MAX_INDEX_BYTES, MAX_DOCUMENTS, MAX_SECTION_CHARS, MAX_LABEL_CHARS, MAX_URL_CHARS, MAX_QUERY_CHARS, MAX_QUERY_TERMS, MAX_RESULTS, INDEX_OPTIONS } from './contract.mjs';

type Request = { id: number; query: string; indexUrl: string };
type Entry = { title: string; section: string; topic: string; url: string; text: string };
let loading: Promise<MiniSearch<Entry>> | undefined;
let latest = 0;

async function loadIndex(indexUrl: string): Promise<MiniSearch<Entry>> {
  const url = new URL(indexUrl, self.location.origin);
  if (url.origin !== self.location.origin) throw new Error('Search index must be same-origin');
  const response = await fetch(url, { cache: 'no-cache', signal: AbortSignal.timeout(15000) });
  if (!response.ok || !response.body) throw new Error('Search index unavailable');
  if (Number(response.headers.get('content-length')) > MAX_INDEX_BYTES) throw new Error('Index too large');
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  const parts: string[] = [];
  let bytes = 0;
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    bytes += value.byteLength;
    if (bytes > MAX_INDEX_BYTES) { await reader.cancel(); throw new Error('Index too large'); }
    parts.push(decoder.decode(value, { stream: true }));
  }
  parts.push(decoder.decode());
  const payload = JSON.parse(parts.join(''));
  if (payload.schema !== SEARCH_SCHEMA || !Number.isInteger(payload.documentCount)
    || payload.documentCount < 1 || payload.documentCount > MAX_DOCUMENTS
    || !/^[a-f0-9]{64}$/.test(payload.sourceDigest)) throw new Error('Invalid search index');
  const records: Entry[] = Object.values(payload.index.storedFields);
  if (records.length !== payload.documentCount) throw new Error('Invalid search records');
  for (const record of records) {
    if (['title', 'section', 'topic'].some((key) => typeof record[key as keyof Entry] !== 'string' || record[key as keyof Entry].length > MAX_LABEL_CHARS)
      || typeof record.text !== 'string' || record.text.length > MAX_SECTION_CHARS
      || typeof record.url !== 'string' || record.url.length > MAX_URL_CHARS || !record.url.startsWith('/')) throw new Error('Invalid search record');
    const destination = new URL(record.url, self.location.origin);
    if (destination.origin !== self.location.origin || destination.search) throw new Error('Invalid search destination');
  }
  const index = MiniSearch.loadJS<Entry>(payload.index, INDEX_OPTIONS);
  if (index.documentCount !== payload.documentCount) throw new Error('Inconsistent search index');
  return index;
}

function snippet(text: string, terms: string[]): string {
  const lower = text.toLowerCase();
  const positions = terms.map((term) => lower.indexOf(term)).filter((position) => position >= 0);
  const match = positions.length ? Math.min(...positions) : 0;
  let start = Math.max(0, match - 72);
  if (start) { const space = text.indexOf(' ', start); if (space >= 0 && space < match) start = space + 1; }
  const end = Math.min(text.length, start + 238); // At most 240 characters including ellipses.
  return (start ? '…' : '') + text.slice(start, end).trim() + (end < text.length ? '…' : '');
}

self.onmessage = async ({ data }: MessageEvent<Request>) => {
  const { id, query, indexUrl } = data;
  latest = id;
  if (!Number.isSafeInteger(id) || typeof query !== 'string' || query.length > MAX_QUERY_CHARS) return;
  const terms = query.toLowerCase().match(/[\p{L}\p{N}_]+/gu) ?? [];
  if (terms.length > MAX_QUERY_TERMS) { self.postMessage({ id, results: [] }); return; }
  if (!terms.length) { self.postMessage({ id, results: [] }); return; }
  try {
    loading ??= loadIndex(indexUrl).catch((error) => { loading = undefined; throw error; });
    const index = await loading;
    if (id !== latest) return;
    const hits = index.search(terms.join(' '), { prefix: (term, position) => position === terms.length - 1 && term.length >= 3 });
    const seen = new Set<string>();
    const results: Array<Omit<Entry, 'text'> & { snippet: string }> = [];
    for (const hit of hits) {
      if (seen.has(hit.url)) continue;
      seen.add(hit.url);
      results.push({ title: hit.title, section: hit.section, topic: hit.topic, url: hit.url, snippet: snippet(hit.text, terms) });
      if (results.length === MAX_RESULTS) break;
    }
    self.postMessage({ id, results });
  } catch {
    if (id === latest) self.postMessage({ id, error: 'Search could not load. Check your connection, then try again.' });
  }
};
