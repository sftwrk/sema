import { execFile } from 'node:child_process';
import { promisify } from 'node:util';

import * as vscode from 'vscode';
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
  State,
} from 'vscode-languageclient/node';

import { ProjectLinks } from './projectLinks';
import { DeclaredResourceWatch } from './resourceWatch';

let client: LanguageClient | undefined;
let output: vscode.OutputChannel | undefined;
let lifecycle = Promise.resolve();
let disposed = false;
let clientState: vscode.Disposable | undefined;
const execFileAsync = promisify(execFile);

/** Probe the actual configured CLI without blocking the extension host. */
async function serverVersion(command: string): Promise<string> {
  const { stdout } = await execFileAsync(command, ['--version'], { timeout: 3000, maxBuffer: 8192 });
  return stdout.trim();
}

export async function activate(context: vscode.ExtensionContext): Promise<void> {
  disposed = false;
  output = vscode.window.createOutputChannel('Sema Language Server');
  const status = vscode.window.createStatusBarItem('sema.languageServer', vscode.StatusBarAlignment.Right, 5);
  status.name = 'Sema language intelligence';
  status.command = 'sema.showLanguageServerOutput';
  const showStatus = (): void => {
    if (vscode.window.activeTextEditor?.document.languageId === 'sema') status.show();
    else status.hide();
  };
  showStatus();
  const resources = new DeclaredResourceWatch(() => client);
  const virtualChanges = new vscode.EventEmitter<vscode.Uri>();
  const invalidateVirtualSources = (): void => {
    for (const document of vscode.workspace.textDocuments) {
      if (document.uri.scheme === 'sema') virtualChanges.fire(document.uri);
    }
  };
  const links = new ProjectLinks(() => client, graph => resources.update(graph));
  const view = vscode.window.createTreeView('sema.projectLinks', { treeDataProvider: links, showCollapseAll: true });
  const sources = vscode.workspace.createFileSystemWatcher('**/*.sema');
  const manifests = vscode.workspace.createFileSystemWatcher('**/{sema.toml,sema.lock}');
  context.subscriptions.push(output, status, links, view, sources, manifests, resources, virtualChanges);

  const restart = (): Promise<void> => {
    lifecycle = lifecycle.then(async () => {
      const previous = client;
      client = undefined;
      clientState?.dispose();
      clientState = undefined;
      resources.reset();
      if (previous) await previous.stop();
      links.refresh();
      if (disposed) return;
      status.text = '$(sync~spin) Sema: starting';
      status.tooltip = 'Starting the configured SEMA language server.';
      const config = vscode.workspace.getConfiguration('sema');
      if (!config.get<boolean>('lsp.enabled', true)) {
        status.text = '$(circle-slash) Sema: disabled';
        status.tooltip = 'Enable sema.lsp.enabled to use language intelligence.';
        output?.appendLine('SEMA language server disabled via sema.lsp.enabled.');
        return;
      }
      const command = config.get<string>('lsp.path', 'sema');
      const version = await serverVersion(command);
      if (disposed) return;
      const serverOptions: ServerOptions = { command, args: ['lsp', '--stdio'] };
      const clientOptions: LanguageClientOptions = {
        documentSelector: [{ scheme: 'file', language: 'sema' }, { scheme: 'sema', language: 'sema' }],
        outputChannel: output,
        initializationOptions: { lint: { enabled: config.get<boolean>('lint.enabled', true) } },
        synchronize: { fileEvents: [sources, manifests], configurationSection: 'sema' },
        middleware: {
          async sendNotification(type, next, params) {
            await next(type, params);
            const method = typeof type === 'string' ? type : type.method;
            if (method === 'workspace/didChangeWatchedFiles') links.refresh();
          },
        },
      };
      const next = new LanguageClient('semaLanguageServer', 'Sema Language Server', serverOptions, clientOptions);
      try {
        await next.start();
      } catch (error) {
        await next.dispose();
        throw error;
      }
      if (disposed) {
        await next.stop();
        return;
      }
      client = next;
      clientState = next.onDidChangeState(event => {
        if (client !== next || disposed) return;
        links.refresh();
        if (event.newState === State.Running) {
          status.text = '$(symbol-namespace) Sema';
          status.tooltip = `${version}\n${command} lsp --stdio\nClick for server capabilities and diagnostics.`;
          invalidateVirtualSources();
        } else {
          status.text = event.newState === State.Starting ? '$(sync~spin) Sema: starting' : '$(error) Sema: unavailable';
          status.tooltip = 'The language server is not ready. Inspect output or restart it.';
        }
      });
      invalidateVirtualSources();
      const capabilities = next.initializeResult?.capabilities;
      output?.appendLine(`Started ${command} lsp --stdio (${version}).`);
      output?.appendLine(`Navigation: definitions=${Boolean(capabilities?.definitionProvider)}, references=${Boolean(capabilities?.referencesProvider)}, call hierarchy=${Boolean(capabilities?.callHierarchyProvider)}.`);
      status.text = '$(symbol-namespace) Sema';
      status.tooltip = `${version}\n${command} lsp --stdio\nClick for server capabilities and diagnostics.`;
      if (!capabilities?.definitionProvider || !capabilities?.referencesProvider) {
        status.text = '$(warning) Sema: update server';
        output?.appendLine('This external SEMA executable lacks project navigation. Update the toolchain; reinstalling this client alone does not update its server.');
      }
      links.refresh();
    }).catch(error => {
      const message = error instanceof Error ? error.message : String(error);
      status.text = '$(error) Sema: unavailable';
      status.tooltip = message;
      output?.appendLine(`SEMA language server failed: ${message}. Check sema.lsp.path or install the matching SEMA CLI.`);
      links.refresh();
    });
    return lifecycle;
  };

  context.subscriptions.push(
    vscode.commands.registerCommand('sema.restartLanguageServer', restart),
    vscode.commands.registerCommand('sema.refreshProjectLinks', () => links.refresh(true)),
    vscode.commands.registerCommand('sema.showProjectLinks', async () => {
      await vscode.commands.executeCommand('sema.projectLinks.focus');
      links.refresh();
    }),
    vscode.commands.registerCommand('sema.showLanguageServerOutput', () => output?.show(true)),
    vscode.workspace.registerTextDocumentContentProvider('sema', {
      onDidChange: virtualChanges.event,
      async provideTextDocumentContent(uri, token) {
        const active = client;
        if (!active) throw new Error('Start the SEMA language server to read embedded source.');
        const source = await active.sendRequest<{ text: string; languageId: string }>('sema/source', { uri: uri.toString() }, token);
        return source.text;
      },
    }),
    vscode.workspace.onDidOpenTextDocument(async document => {
      if (document.uri.scheme === 'sema' && document.languageId !== 'sema') {
        await vscode.languages.setTextDocumentLanguage(document, 'sema');
      }
    }),
    vscode.workspace.onDidChangeConfiguration(event => {
      if (event.affectsConfiguration('sema.lsp')) void restart();
    }),
    vscode.workspace.onDidChangeWorkspaceFolders(() => {
      resources.reset();
      links.refresh();
    }),
    vscode.workspace.onDidChangeTextDocument(event => {
      if (event.document.languageId === 'sema') links.refresh();
    }),
    vscode.workspace.onDidSaveTextDocument(document => {
      if (document.languageId === 'sema') links.refresh();
    }),
    vscode.workspace.onDidCloseTextDocument(document => {
      if (document.languageId === 'sema') links.refresh();
    }),
    vscode.window.onDidChangeActiveTextEditor(editor => {
      showStatus();
      if (editor?.document.languageId === 'sema') links.refresh();
    }),
    vscode.debug.registerDebugAdapterDescriptorFactory('sema', {
      createDebugAdapterDescriptor(): vscode.ProviderResult<vscode.DebugAdapterDescriptor> {
        const command = vscode.workspace.getConfiguration('sema').get<string>('lsp.path', 'sema');
        return new vscode.DebugAdapterExecutable(command, ['dap']);
      },
    }),
    vscode.debug.registerDebugConfigurationProvider('sema', {
      resolveDebugConfiguration(folder, config) {
        if (!config.type && !config.request && !config.name) {
          config.type = 'sema';
          config.request = 'launch';
          config.name = 'Debug Sema project';
          config.program = '${workspaceFolder}';
        }
        if (!config.program && folder) config.program = folder.uri.fsPath;
        return config;
      },
    }),
  );
  await restart();
}

export async function deactivate(): Promise<void> {
  disposed = true;
  clientState?.dispose();
  clientState = undefined;
  await lifecycle;
  const previous = client;
  client = undefined;
  if (previous) await previous.stop();
}
