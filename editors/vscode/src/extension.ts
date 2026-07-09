import { spawnSync } from 'node:child_process';

import * as vscode from 'vscode';
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
} from 'vscode-languageclient/node';

let client: LanguageClient | undefined;
let output: vscode.OutputChannel | undefined;

/** Returns true when the configured `sema` binary can be spawned. */
function serverBinaryAvailable(command: string): boolean {
  const probe = spawnSync(command, ['--version'], {
    timeout: 3000,
    stdio: 'ignore',
    shell: false,
  });
  return probe.error === undefined;
}

export async function activate(context: vscode.ExtensionContext): Promise<void> {
  output = vscode.window.createOutputChannel('Sema Language Server');
  context.subscriptions.push(output);

  const config = vscode.workspace.getConfiguration('sema');

  // Debugger (semad): the `sema dap` server speaks DAP over stdio (§5.48).
  const semaPath = config.get<string>('lsp.path', 'sema');
  context.subscriptions.push(
    vscode.debug.registerDebugAdapterDescriptorFactory('sema', {
      createDebugAdapterDescriptor(): vscode.ProviderResult<vscode.DebugAdapterDescriptor> {
        return new vscode.DebugAdapterExecutable(semaPath, ['dap']);
      },
    }),
    vscode.debug.registerDebugConfigurationProvider('sema', {
      resolveDebugConfiguration(folder, cfg) {
        if (!cfg.type && !cfg.request && !cfg.name) {
          cfg.type = 'sema';
          cfg.request = 'launch';
          cfg.name = 'Debug Sema project';
          cfg.program = '${workspaceFolder}';
        }
        if (!cfg.program && folder) {
          cfg.program = folder.uri.fsPath;
        }
        return cfg;
      },
    }),
  );
  if (!config.get<boolean>('lsp.enabled', true)) {
    output.appendLine('Sema language server disabled via sema.lsp.enabled; TextMate highlighting remains active.');
    return;
  }

  const command = config.get<string>('lsp.path', 'sema');
  if (!serverBinaryAvailable(command)) {
    output.appendLine(
      `Sema language server not started: could not run \`${command} --version\`. ` +
      'Install the Sema toolchain (the `sema` CLI providing `sema lsp --stdio`) ' +
      'or point sema.lsp.path at the binary. Syntax highlighting still works without it.',
    );
    return;
  }

  const serverOptions: ServerOptions = {
    command,
    args: ['lsp', '--stdio'],
  };

  const clientOptions: LanguageClientOptions = {
    documentSelector: [{ scheme: 'file', language: 'sema' }],
    outputChannel: output,
    synchronize: {
      fileEvents: vscode.workspace.createFileSystemWatcher('**/*.sema'),
    },
  };

  client = new LanguageClient('semaLanguageServer', 'Sema Language Server', serverOptions, clientOptions);

  try {
    await client.start();
    output.appendLine(`Sema language server started (${command} lsp --stdio).`);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    output.appendLine(`Sema language server failed to start: ${message}`);
    output.appendLine('Syntax highlighting still works without the server.');
    client = undefined;
  }
}

export async function deactivate(): Promise<void> {
  if (client) {
    await client.stop();
    client = undefined;
  }
}
