// Shared build/worker bounds. Exceeding a corpus bound fails the build; no silent truncation.
export const SEARCH_SCHEMA = 'sema.docs-search/v1';
export const MAX_INDEX_BYTES = 16 * 1024 * 1024;
export const MAX_DOCUMENTS = 12000;
export const MAX_SECTION_CHARS = 2400;
export const MAX_QUERY_CHARS = 160;
export const MAX_QUERY_TERMS = 8;
export const MAX_RESULTS = 12;
export const MAX_LABEL_CHARS = 512;
export const MAX_URL_CHARS = 2048;
/** @type {import('minisearch').Options<any>} */
export const INDEX_OPTIONS = {
  fields: ['title', 'section', 'text'],
  tokenize: (text) => text.match(/[\p{L}\p{N}_]+/gu) ?? [],
  storeFields: ['title', 'section', 'topic', 'url', 'text'],
  searchOptions: { boost: { title: 5, section: 3 }, combineWith: 'AND' },
};
