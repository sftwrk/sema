import { watch, type FSWatcher } from 'node:fs';
import { stat } from 'node:fs/promises';
import { dirname, isAbsolute, relative, resolve, sep } from 'node:path';

import * as vscode from 'vscode';
import { LanguageClient } from 'vscode-languageclient/node';

import type { ProjectGraph } from './projectLinks';

interface ResourceEntry { uri: string; path: string; root: string; present: boolean }
interface WatchedDirectory { watcher: FSWatcher; resources: Set<string> }
const FILE_RESOURCE_KINDS: Record<string, true> = {
  'config-source': true,
  'file-input': true,
  'bridge-source': true,
  'ported-source': true,
};

/** Watch admitted resource directories before sampling state, including absent files. */
export class DeclaredResourceWatch implements vscode.Disposable {
  private readonly projects = new Map<string, ResourceEntry[]>();
  private entries = new Map<string, ResourceEntry>();
  private readonly directories = new Map<string, WatchedDirectory>();
  private readonly pending = new Set<string>();
  private timer: NodeJS.Timeout | undefined;
  private revision = 0;
  private disposed = false;

  constructor(private readonly client: () => LanguageClient | undefined) {}

  async update(graph: ProjectGraph): Promise<void> {
    const revision = ++this.revision;
    const moduleProjects = new Map(graph.modules.map(module => [module.uri, module.project]));
    for (const project of graph.projects) {
      const root = vscode.Uri.parse(project.uri);
      if (root.scheme !== 'file') continue;
      const resources: ResourceEntry[] = [];
      for (const resource of graph.resources) {
        if (!Object.hasOwn(FILE_RESOURCE_KINDS, resource.kind) || moduleProjects.get(resource.uri) !== project.id || !resource.path || resource.status === 'external' || resource.status === 'dynamic' || isAbsolute(resource.path)) continue;
        const path = resolve(root.fsPath, resource.path);
        const within = relative(root.fsPath, path);
        if (within === '..' || within.startsWith(`..${sep}`) || isAbsolute(within)) continue;
        resources.push({ uri: vscode.Uri.file(path).toString(), path, root: root.fsPath, present: resource.status === 'present' });
      }
      this.projects.set(project.id, resources);
    }
    const entries = new Map<string, ResourceEntry>();
    for (const resources of this.projects.values()) {
      for (const entry of resources) {
        if (entries.size >= 16384 && !entries.has(entry.uri)) throw new Error('Declared resource watch limit exceeded (16384); scope the workspace.');
        entries.set(entry.uri, entry);
      }
    }
    this.entries = entries;
    for (const directory of this.directories.values()) directory.resources.clear();
    // Native directory watch registration is synchronous. Register before stat
    // so changes during the editor's recursive-watcher startup cannot be lost.
    for (const entry of entries.values()) {
      if (this.disposed || revision !== this.revision) return;
      await this.observe(entry, revision);
    }
    for (const [path, directory] of this.directories) {
      if (directory.resources.size === 0) {
        directory.watcher.close();
        this.directories.delete(path);
      }
    }
  }

  private async observe(entry: ResourceEntry, revision: number): Promise<void> {
    let directory = dirname(entry.path);
    for (let depth = 0; depth <= 32; depth++) {
      if (this.disposed || revision !== this.revision) return;
      try {
        if (!this.directories.has(directory)) {
          if (this.directories.size >= 2048) throw new Error('Declared resource directory limit exceeded (2048).');
          const resources = new Set<string>();
          const watchedPath = directory;
          const watcher = watch(directory, { persistent: false }, event => {
            if (event === 'rename') {
              this.directories.get(watchedPath)?.watcher.close();
              this.directories.delete(watchedPath);
            }
            for (const uri of resources) this.pending.add(uri);
            this.schedule();
          });
          watcher.on('error', error => {
            this.client()?.outputChannel.appendLine(`Declared resource watcher failed: ${error.message}`);
            for (const uri of resources) this.pending.add(uri);
            this.schedule();
          });
          this.directories.set(directory, { watcher, resources });
        }
        this.directories.get(directory)!.resources.add(entry.uri);
        break;
      } catch (error) {
        const code = (error as NodeJS.ErrnoException).code;
        if ((code !== 'ENOENT' && code !== 'ENOTDIR') || directory === entry.root) throw error;
        directory = dirname(directory);
        if (depth === 32) throw new Error('Declared resource parent depth exceeds 32.');
      }
    }
    let present;
    try { await stat(entry.path); present = true; }
    catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (code !== 'ENOENT' && code !== 'ENOTDIR') throw error;
      present = false;
    }
    if (this.disposed || revision !== this.revision || present === entry.present) return;
    entry.present = present;
    const client = this.client();
    if (client) await client.sendNotification('workspace/didChangeWatchedFiles', { changes: [{ uri: entry.uri, type: present ? 1 : 3 }] });
  }

  private schedule(): void {
    if (this.disposed) return;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = undefined;
      const revision = this.revision;
      const entries = [...this.pending].map(uri => this.entries.get(uri)).filter((entry): entry is ResourceEntry => entry !== undefined);
      this.pending.clear();
      void (async () => {
        for (const entry of entries) await this.observe(entry, revision);
      })().catch(error => this.client()?.outputChannel.appendLine(`Resource invalidation failed: ${String(error)}`));
    }, 50);
  }

  reset(): void {
    this.revision++;
    this.projects.clear();
    this.entries.clear();
    this.pending.clear();
    clearTimeout(this.timer);
    for (const directory of this.directories.values()) directory.watcher.close();
    this.directories.clear();
  }

  dispose(): void {
    this.disposed = true;
    this.reset();
  }
}
