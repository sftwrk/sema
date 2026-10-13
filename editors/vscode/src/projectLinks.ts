import * as vscode from 'vscode';
import { LanguageClient } from 'vscode-languageclient/node';

interface Position { line: number; character: number }
interface Range { start: Position; end: Position }
interface Project { id: string; uri: string; name: string }
interface Module { id: string; project: string; name: string; uri: string }
interface Symbol {
  id: string;
  module: string;
  name: string;
  kind: number | string;
  uri: string;
  range: Range;
  selectionRange: Range;
  container?: string;
  signature?: string;
  declaredEffects?: string[];
  inferredEffects?: string[];
  effectStatus?: 'known' | 'unknown';
}
interface Edge {
  kind: 'imports' | 'calls' | 'implements' | 'references' | 'type_of' | 'contains';
  source: string;
  target: string;
  uri: string;
  range: Range;
}
interface Unresolved { uri: string; range: Range; name: string; reason: string }
interface Resource {
  uri: string;
  range: Range;
  kind: string;
  path?: string;
  status: 'present' | 'missing' | 'dynamic' | 'external';
  required: boolean;
  message: string;
}
export interface ProjectGraph {
  schema: 'sema.project-graph/v1';
  projects: Project[];
  modules: Module[];
  symbols: Symbol[];
  edges: Edge[];
  unresolved: Unresolved[];
  diagnostics: unknown[];
  generation: number;
  complete: boolean;
  limitations: string[];
  resources: Resource[];
}
type LinkNode =
  | { type: 'project'; project: Project }
  | { type: 'module'; module: Module }
  | { type: 'group'; module: Module; relation: 'imports' | 'importedBy' | 'calls' | 'calledBy' | 'unresolved' | 'resources' }
  | { type: 'location'; label: string; uri: string; range?: Range; detail?: string; warning?: boolean }
  | { type: 'message'; label: string };

/** A native workbench view over the server's graph, never a second source index. */
export class ProjectLinks implements vscode.TreeDataProvider<LinkNode>, vscode.Disposable {
  private readonly changed = new vscode.EventEmitter<LinkNode | undefined>();
  readonly onDidChangeTreeData = this.changed.event;
  private graph: ProjectGraph | undefined;
  private dirty = true;
  private revision = 0;
  private pending: Promise<void> | undefined;
  private cancellation: vscode.CancellationTokenSource | undefined;
  private timer: NodeJS.Timeout | undefined;
  private failure: string | undefined;
  private disposed = false;
  private sourceUri: vscode.Uri | undefined;
  private forceRefresh = false;

  constructor(private readonly client: () => LanguageClient | undefined, private readonly onGraph: (graph: ProjectGraph) => Promise<void>) {}

  refresh(force = false): void {
    if (this.disposed) return;
    this.forceRefresh ||= force;
    const document = vscode.window.activeTextEditor?.document;
    if (document?.languageId === 'sema' && document.uri.scheme === 'file') this.sourceUri = document.uri;
    this.dirty = true;
    this.revision++;
    this.graph = undefined;
    this.failure = undefined;
    this.cancellation?.cancel();
    clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = undefined;
      void this.load().then(() => this.changed.fire(undefined));
    }, 200);
  }

  getTreeItem(node: LinkNode): vscode.TreeItem {
    if (node.type === 'project') {
      const item = new vscode.TreeItem(node.project.name, vscode.TreeItemCollapsibleState.Expanded);
      item.id = node.project.id;
      item.iconPath = new vscode.ThemeIcon('project');
      item.tooltip = vscode.Uri.parse(node.project.uri).fsPath;
      return item;
    }
    if (node.type === 'module') {
      const item = new vscode.TreeItem(node.module.name, vscode.TreeItemCollapsibleState.Collapsed);
      item.id = node.module.id;
      item.resourceUri = vscode.Uri.parse(node.module.uri);
      item.iconPath = new vscode.ThemeIcon('symbol-module');
      item.command = this.openCommand(node.module.uri);
      return item;
    }
    if (node.type === 'group') {
      const labels = { imports: 'Imports', importedBy: 'Imported by', calls: 'Calls', calledBy: 'Called by', unresolved: 'Unresolved links', resources: 'Resources' };
      const item = new vscode.TreeItem(labels[node.relation], vscode.TreeItemCollapsibleState.Collapsed);
      item.id = `${node.module.id}/${node.relation}`;
      item.iconPath = new vscode.ThemeIcon(node.relation === 'unresolved' ? 'warning' : 'references');
      return item;
    }
    const item = new vscode.TreeItem(node.label, vscode.TreeItemCollapsibleState.None);
    if (node.type === 'location') {
      item.description = node.detail;
      item.tooltip = node.detail ? `${node.label}\n${node.detail}` : node.label;
      item.iconPath = new vscode.ThemeIcon(node.warning ? 'warning' : 'symbol-reference');
      item.command = this.openCommand(node.uri, node.range);
    } else {
      item.iconPath = new vscode.ThemeIcon('info');
    }
    return item;
  }

  async getChildren(node?: LinkNode): Promise<LinkNode[]> {
    if (!node) {
      await this.load();
      if (!this.graph) return [{ type: 'message', label: this.failure ?? 'Open a SEMA file to inspect its project links.' }];
      const roots: LinkNode[] = this.graph.projects.map(project => ({ type: 'project', project }));
      if (this.graph.diagnostics.length) roots.unshift({ type: 'message', label: `${this.graph.diagnostics.length} indexing diagnostic(s); inspect Sema Language Server output.` });
      if (!this.graph.complete) roots.unshift({ type: 'message', label: 'Partial index: resolve diagnostics before relying on complete impact or refactoring.' });
      return roots;
    }
    if (!this.graph) return [];
    if (node.type === 'project') {
      return this.graph.modules.filter(module => module.project === node.project.id).map(module => ({ type: 'module', module }));
    }
    if (node.type === 'module') {
      return (['imports', 'importedBy', 'calls', 'calledBy', 'resources', 'unresolved'] as const)
        .filter(relation => this.links(node.module, relation).length > 0)
        .map(relation => ({ type: 'group', module: node.module, relation }));
    }
    if (node.type === 'group') return this.links(node.module, node.relation);
    return [];
  }

  private links(module: Module, relation: Extract<LinkNode, { type: 'group' }>['relation']): LinkNode[] {
    if (!this.graph) return [];
    if (relation === 'unresolved') {
      return this.graph.unresolved.filter(link => link.uri === module.uri).map(link => ({
        type: 'location', label: link.name, uri: link.uri, range: link.range, detail: link.reason, warning: true,
      }));
    }
    if (relation === 'resources') {
      return this.graph.resources.filter(resource => resource.uri === module.uri).map(resource => ({
        type: 'location', label: resource.path ?? resource.kind, uri: resource.uri, range: resource.range,
        detail: `${resource.status}: ${resource.message}`, warning: resource.status === 'missing',
      }));
    }
    const moduleById = new Map(this.graph.modules.map(value => [value.id, value]));
    const symbolById = new Map(this.graph.symbols.map(value => [value.id, value]));
    const owner = (id: string): string | undefined => moduleById.has(id) ? id : symbolById.get(id)?.module;
    const incoming = relation === 'importedBy' || relation === 'calledBy';
    const kind = relation === 'imports' || relation === 'importedBy' ? 'imports' : 'calls';
    const nodes: LinkNode[] = [];
    const seen = new Set<string>();
    for (const edge of this.graph.edges) {
      if (edge.kind !== kind || owner(incoming ? edge.target : edge.source) !== module.id) continue;
      const targetId = incoming ? edge.source : edge.target;
      if (seen.has(targetId)) continue;
      seen.add(targetId);
      const targetModule = moduleById.get(targetId);
      const targetSymbol = symbolById.get(targetId);
      if (targetModule) nodes.push({ type: 'location', label: targetModule.name, uri: targetModule.uri });
      else if (targetSymbol) nodes.push({
        type: 'location', label: targetSymbol.name, uri: targetSymbol.uri, range: targetSymbol.selectionRange,
        detail: moduleById.get(targetSymbol.module)?.name,
      });
    }
    return nodes;
  }

  private openCommand(uri: string, range?: Range): vscode.Command {
    const selection = range ? new vscode.Range(range.start.line, range.start.character, range.end.line, range.end.character) : undefined;
    return { command: 'vscode.open', title: 'Open SEMA source', arguments: [vscode.Uri.parse(uri), { selection, preview: true }] };
  }

  private async load(): Promise<void> {
    if (this.pending) {
      await this.pending;
      return;
    }
    if (!this.dirty || this.disposed) return;
    const client = this.client();
    if (!client) {
      this.failure = 'SEMA language server is not running. Check its output or restart it.';
      this.graph = undefined;
      return;
    }
    const document = this.sourceUri;
    const folder = document ? vscode.workspace.getWorkspaceFolder(document) : vscode.workspace.workspaceFolders?.[0];
    if (!document && !folder) {
      this.graph = undefined;
      this.failure = undefined;
      return;
    }
    const revision = this.revision;
    const cancellation = new vscode.CancellationTokenSource();
    this.cancellation = cancellation;
    this.pending = (async () => {
      try {
        const params = document ? { textDocument: { uri: document.toString() }, refresh: this.forceRefresh } : { rootUri: folder!.uri.toString(), refresh: this.forceRefresh };
        const graph = await client.sendRequest<ProjectGraph>('sema/projectGraph', params, cancellation.token);
        if (this.disposed || revision !== this.revision) return;
        if (graph?.schema !== 'sema.project-graph/v1') throw new Error('This server does not provide SEMA project graphs; update the SEMA toolchain.');
        await this.onGraph(graph);
        if (this.disposed || revision !== this.revision) return;
        this.forceRefresh = false;
        this.graph = graph;
        this.failure = undefined;
        this.dirty = false;
        if (graph.diagnostics.length) client.outputChannel.appendLine(`Project index diagnostics: ${JSON.stringify(graph.diagnostics)}`);
      } catch (error) {
        if (this.disposed || revision !== this.revision) return;
        this.graph = undefined;
        this.failure = error instanceof Error ? error.message : String(error);
        this.dirty = false;
        client.outputChannel.appendLine(`Project links unavailable: ${this.failure}`);
      } finally {
        cancellation.dispose();
        if (this.cancellation === cancellation) this.cancellation = undefined;
      }
    })();
    try { await this.pending; }
    finally {
      this.pending = undefined;
      if (this.dirty && !this.disposed) this.refresh();
    }
  }

  dispose(): void {
    this.disposed = true;
    clearTimeout(this.timer);
    this.cancellation?.cancel();
    this.changed.dispose();
  }
}
