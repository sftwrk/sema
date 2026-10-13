import { createHash } from 'node:crypto';
import { relative } from 'node:path';
import { fileURLToPath } from 'node:url';

import codegraph from '@colbymchenry/codegraph';

import { compilerJson, projectRoot } from './compiler.mjs';

const { DatabaseConnection, QueryBuilder } = codegraph;
const MAX_NODES = 100000;
const MAX_EDGES = 300000;
const MAX_RESULTS = 500;
const IMPACT_KINDS = ['calls', 'references', 'imports', 'implements', 'type_of'];
const NODE_KIND = {
  1: 'file', 2: 'module', 3: 'namespace', 4: 'component', 5: 'class', 6: 'method',
  7: 'property', 8: 'field', 9: 'method', 10: 'enum', 11: 'interface', 12: 'function',
  13: 'variable', 14: 'constant', 22: 'enum_member', 23: 'struct', 26: 'parameter',
  agent: 'function', circuit: 'function', equation: 'function', theorem: 'function',
  policy: 'component', model: 'variable', suite: 'component',
};
const KNOWN_KINDS = Object.fromEntries(codegraph.NODE_KINDS.map(kind => [kind, true]));
const EDGE_KINDS = Object.fromEntries([...IMPACT_KINDS, 'contains'].map(kind => [kind, true]));

export function boundedInteger(value, fallback, minimum, maximum, name) {
  if (value === undefined) return fallback;
  if (!Number.isInteger(value) || value < minimum || value > maximum) {
    throw new Error(`${name} must be an integer from ${minimum} through ${maximum}`);
  }
  return value;
}

function requiredString(value, name, maximum = 2048) {
  if (typeof value !== 'string' || value.length === 0 || value.length > maximum) {
    throw new Error(`${name} must be a nonempty string of at most ${maximum} characters`);
  }
  return value;
}

function position(value) {
  return value && Number.isInteger(value.line) && value.line >= 0 && Number.isInteger(value.character) && value.character >= 0;
}

function validateGraph(graph) {
  if (graph?.schema !== 'sema.project-graph/v1') throw new Error('SEMA toolchain does not provide sema.project-graph/v1; update the executable.');
  for (const key of ['projects', 'modules', 'symbols', 'edges', 'unresolved', 'diagnostics', 'lintDiagnostics', 'lintRules', 'resources', 'limitations']) {
    if (!Array.isArray(graph[key])) throw new Error(`Compiler graph has no ${key} array`);
  }
  if (typeof graph.complete !== 'boolean') throw new Error('Compiler graph has no completeness state');
  if (graph.modules.length + graph.symbols.length > MAX_NODES || graph.edges.length > MAX_EDGES) {
    throw new Error(`Compiler graph exceeds adapter bounds (${MAX_NODES} nodes / ${MAX_EDGES} edges)`);
  }
  const ids = new Set();
  for (const item of [...graph.modules, ...graph.symbols]) {
    requiredString(item.id, 'symbol identity', 16384);
    requiredString(item.name, 'symbol name');
    requiredString(item.uri, 'source URI', 16384);
    if (ids.has(item.id)) throw new Error(`Duplicate compiler graph identity: ${item.id}`);
    ids.add(item.id);
    if (item.selectionRange && (!position(item.selectionRange.start) || !position(item.selectionRange.end))) {
      throw new Error(`Invalid compiler location: ${item.id}`);
    }
  }
  for (const symbol of graph.symbols) {
    const range = symbol.selectionRange ?? symbol.range;
    if (!range || !position(range.start) || !position(range.end)) throw new Error(`Missing compiler symbol location: ${symbol.id}`);
  }
  for (const edge of graph.edges) {
    if (!Object.hasOwn(EDGE_KINDS, edge.kind) || !ids.has(edge.source) || !ids.has(edge.target)) {
      throw new Error(`Invalid resolved graph edge: ${edge.kind} ${edge.source} -> ${edge.target}`);
    }
  }
  return graph;
}

/** Every request obtains a fresh compiler snapshot; no guessed parsing or runtime execution. */
export async function analyze(workspace, project = '.', binary = process.env.SEMA_BIN ?? 'sema', signal) {
  const selected = await projectRoot(workspace, project);
  const graph = validateGraph(await compilerJson(['lsp', 'index', selected], binary, signal));
  return { root: selected, graph };
}

function sourcePath(root, uri) {
  const parsed = new URL(uri);
  if (parsed.protocol !== 'file:') return uri;
  return relative(root, fileURLToPath(parsed));
}

/** CodeGraph's actual FTS/edge APIs over an isolated, request-owned database.
 * Native CodeGraph sync/watch never owns this index and cannot erase SEMA rows.
 */
export class SemanticGraph {
  constructor(root, graph) {
    this.root = root;
    this.graph = validateGraph(graph);
    this.symbols = new Map(graph.symbols.map(symbol => [symbol.id, symbol]));
    this.modules = new Map(graph.modules.map(module => [module.id, module]));
    const now = Date.now();
    const nodes = graph.modules.map(module => ({
      id: module.id, kind: 'module', name: module.name, qualifiedName: module.id,
      filePath: sourcePath(root, module.uri), language: 'unknown',
      startLine: 1, endLine: 1, startColumn: 0, endColumn: 0, updatedAt: now,
    }));
    for (const symbol of graph.symbols) {
      const range = symbol.selectionRange ?? symbol.range;
      const kind = Object.hasOwn(KNOWN_KINDS, symbol.kind) ? symbol.kind : Object.hasOwn(NODE_KIND, symbol.kind) ? NODE_KIND[symbol.kind] : 'variable';
      nodes.push({
        id: symbol.id, kind, name: symbol.name,
        qualifiedName: this.qualifiedName(symbol),
        filePath: sourcePath(root, symbol.uri), language: 'unknown',
        startLine: range.start.line + 1, endLine: range.end.line + 1,
        startColumn: range.start.character, endColumn: range.end.character,
        signature: symbol.signature, docstring: symbol.documentation,
        visibility: symbol.visibility === 'public' ? 'public' : 'private', updatedAt: now,
      });
    }
    this.db = DatabaseConnection.initialize(':memory:');
    this.queries = new QueryBuilder(this.db.getDb());
    // This digest identifies the compiler snapshot, not a fabricated source-file digest.
    this.snapshot = createHash('sha256').update(JSON.stringify(graph)).digest('hex');
    this.diagnosticCounts = { errors: 0, warnings: 0, information: 0 };
    for (const diagnostic of graph.diagnostics) {
      if (diagnostic.severity === 1) this.diagnosticCounts.errors++;
      else if (diagnostic.severity === 2) this.diagnosticCounts.warnings++;
      else this.diagnosticCounts.information++;
    }
    this.lintCounts = { errors: 0, warnings: 0, advice: 0 };
    for (const diagnostic of graph.lintDiagnostics) {
      if (diagnostic.severity === 1) this.lintCounts.errors++;
      else if (diagnostic.severity === 2) this.lintCounts.warnings++;
      else this.lintCounts.advice++;
    }
    try {
      this.db.transaction(() => {
        for (const node of nodes) this.queries.insertNode(node);
        for (const edge of graph.edges) this.queries.insertEdge({
          source: edge.source, target: edge.target, kind: edge.kind,
          line: edge.range ? edge.range.start.line + 1 : undefined, column: edge.range?.start.character,
          metadata: { producer: 'sema-compiler', sourceLanguage: 'sema', uri: edge.uri, range: edge.range },
        });
      });
    } catch (error) {
      this.db.close();
      throw error;
    }
  }

  qualifiedName(symbol) {
    const names = [symbol.name];
    const seen = new Set([symbol.id]);
    let container = symbol.container;
    for (let depth = 0; container !== undefined; depth++) {
      if (depth >= 128 || seen.has(container)) throw new Error('Invalid cyclic or over-depth lexical container chain');
      const owner = this.symbols.get(container);
      if (!owner || owner.module !== symbol.module) throw new Error(`Invalid lexical container: ${container}`);
      seen.add(container);
      names.unshift(owner.name);
      container = owner.container;
    }
    return `${this.modules.get(symbol.module)?.name ?? symbol.module}::${names.join('.')}`;
  }

  envelope(result) {
    return {
      schema: 'sema.intelligence/v1', snapshot: this.snapshot, complete: this.graph.complete,
      valid: this.graph.complete && this.diagnosticCounts.errors === 0 && this.lintCounts.errors === 0,
      diagnosticCounts: this.diagnosticCounts, lintCounts: this.lintCounts,
      limitations: this.graph.limitations, unresolvedCount: this.graph.unresolved.length,
      provenance: { producer: 'sema-compiler', graph: 'sema.project-graph/v1', queryEngine: 'CodeGraph 1.4.1', sourceLanguage: 'sema', codegraphStorageLanguage: 'unknown', lifecycle: 'fresh request-owned index; native CodeGraph sync is not used' },
      ...result,
    };
  }

  summary(limit = 100, offset = 0) {
    return this.envelope({
      projects: this.page(this.graph.projects, limit, offset),
      modules: this.page(this.graph.modules, limit, offset),
      diagnostics: this.page(this.graph.diagnostics, limit, offset),
      lintDiagnostics: this.page(this.graph.lintDiagnostics, limit, offset),
      resources: this.page(this.graph.resources, limit, offset),
      unresolved: this.page(this.graph.unresolved, limit, offset),
    });
  }

  page(items, limit = 100, offset = 0) {
    limit = boundedInteger(limit, 100, 1, MAX_RESULTS, 'limit');
    offset = boundedInteger(offset, 0, 0, MAX_EDGES, 'offset');
    return { items: items.slice(offset, offset + limit), total: items.length, offset, hasMore: offset + limit < items.length };
  }

  search(query, limit = 50) {
    requiredString(query, 'query', 256);
    limit = boundedInteger(limit, 50, 1, MAX_RESULTS, 'limit');
    const rows = this.queries.searchNodes(query, { limit: limit + 1 });
    return this.envelope({ matches: rows.slice(0, limit).map(({ node, score }) => ({ ...this.details(node.id), score })), limit, truncated: rows.length > limit });
  }

  details(id) {
    const symbol = this.symbols.get(id);
    if (symbol) return symbol;
    const module = this.modules.get(id);
    if (module) return module;
    throw new Error(`Symbol is not in the current compiler snapshot: ${id}`);
  }

  select(identity) {
    requiredString(identity, 'symbol', 16384);
    if (this.symbols.has(identity) || this.modules.has(identity)) return identity;
    const exact = this.queries.getNodesByQualifiedNameExact(identity);
    const matches = exact.length ? exact : this.queries.getNodesByName(identity);
    if (matches.length !== 1) {
      throw new Error(matches.length ? `Ambiguous symbol '${identity}'; use an id from sema_symbols.` : `No resolved symbol '${identity}' in the current snapshot.`);
    }
    return matches[0].id;
  }

  context(identity, limit = 100) {
    const id = this.select(identity);
    limit = boundedInteger(limit, 100, 1, MAX_RESULTS, 'limit');
    const incoming = this.queries.getIncomingEdges(id);
    const outgoing = this.queries.getOutgoingEdges(id);
    const render = (edge, target) => ({ ...edge, symbol: this.details(target) });
    return this.envelope({
      symbol: this.details(id),
      incoming: incoming.slice(0, limit).map(edge => render(edge, edge.source)),
      outgoing: outgoing.slice(0, limit).map(edge => render(edge, edge.target)),
      truncated: incoming.length > limit || outgoing.length > limit,
    });
  }

  references(identity, limit = 100, offset = 0) {
    const id = this.select(identity);
    const locations = new Map();
    for (const edge of this.queries.getIncomingEdges(id, IMPACT_KINDS)) {
      const { uri, range } = edge.metadata;
      const key = `${uri}:${JSON.stringify(range)}`;
      const location = locations.get(key) ?? { uri, range, kinds: [], owner: this.details(edge.source) };
      if (!location.kinds.includes(edge.kind)) location.kinds.push(edge.kind);
      locations.set(key, location);
    }
    return this.envelope({ symbol: this.details(id), locations: this.page([...locations.values()], limit, offset) });
  }

  impact(identity, depth = 3, limit = 100) {
    const id = this.select(identity);
    depth = boundedInteger(depth, 3, 0, 10, 'depth');
    limit = boundedInteger(limit, 100, 1, MAX_RESULTS, 'limit');
    const seen = new Set([id]);
    const queue = [{ id, distance: 0 }];
    const affected = [];
    let truncated = false;
    for (let offset = 0; offset < queue.length; offset++) {
      const current = queue[offset];
      const incoming = this.queries.getIncomingEdges(current.id, IMPACT_KINDS);
      for (const edge of incoming) {
        if (seen.has(edge.source)) continue;
        if (current.distance >= depth || affected.length >= limit) { truncated = true; continue; }
        seen.add(edge.source);
        const distance = current.distance + 1;
        affected.push({ symbol: this.details(edge.source), distance, via: edge });
        queue.push({ id: edge.source, distance });
      }
    }
    return this.envelope({ symbol: this.details(id), affected, depth, limit, truncated,
      guarantee: 'Resolved static incoming dependencies only; dynamic unknowns and runtime resource availability are not proved.' });
  }

  packages(limit = 100, offset = 0) {
    const sources = this.graph.modules.filter(module => module.sourceKind === 'installed' || module.sourceKind === 'stdlib' || module.sourceKind === 'native');
    return this.envelope({ projects: this.page(this.graph.projects, limit, offset), modules: this.page(sources, limit, offset) });
  }

  resources(limit = 100, offset = 0) {
    return this.envelope({ resources: this.page(this.graph.resources, limit, offset), diagnostics: this.page(this.graph.diagnostics, limit, offset) });
  }

  close() { this.db.close(); }
}
