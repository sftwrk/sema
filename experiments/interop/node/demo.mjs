// A plain Node/TypeScript-style program using a Sema module in-process.
import { createRequire } from 'module';
const require = createRequire(import.meta.url);
const { SemaProject } = require('./sema.node');

const rag = new SemaProject('examples/graphrag');
console.log('query :', rag.call('api_query', 'approximate nearest neighbor graph'));
console.log('search:', rag.call('api_search', 'cosine'));
