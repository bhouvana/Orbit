import * as vscode from 'vscode';
import { execFile } from 'child_process';

// GEN 19 (directive §32, "IDE API"): this extension never speaks Orbit's
// IPC wire protocol itself — it shells out to the real `orbit` CLI with
// `--json` (added this same generation specifically so this extension has
// something real and simple to consume, instead of re-implementing
// orbit-ipc's protocol a second time in TypeScript). If the CLI's JSON
// shape ever changes, this is the one place that needs to follow.

function orbitExePath(): string {
    const configured = vscode.workspace.getConfiguration('orbit').get<string>('cliPath');
    return configured && configured.length > 0 ? configured : 'orbit';
}

function runOrbit(args: string[]): Promise<any> {
    return new Promise((resolve, reject) => {
        execFile(orbitExePath(), [...args, '--json'], { timeout: 5000 }, (err, stdout, stderr) => {
            if (err) {
                reject(new Error(stderr || err.message));
                return;
            }
            try {
                resolve(JSON.parse(stdout));
            } catch {
                reject(new Error(`orbit did not return valid JSON: ${stdout}`));
            }
        });
    });
}

let statusBarItem: vscode.StatusBarItem;

async function refreshStatusBar(): Promise<void> {
    try {
        const resp = await runOrbit(['status']);
        const status = resp.Status;
        if (status) {
            statusBarItem.text = `$(pulse) Orbit pid=${status.pid} up=${status.uptime_secs}s`;
            statusBarItem.tooltip = `Orbit Core v${status.version}\netw.process=${status.etw_process_active}\netw.file=${status.etw_file_active}\netw.net=${status.etw_network_active}`;
        } else {
            statusBarItem.text = '$(warning) Orbit: unexpected response';
        }
    } catch (e) {
        statusBarItem.text = '$(circle-slash) Orbit: not running';
        statusBarItem.tooltip = e instanceof Error ? e.message : String(e);
    }
    statusBarItem.show();
}

export function activate(context: vscode.ExtensionContext) {
    statusBarItem = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 100);
    statusBarItem.command = 'orbit.status';
    context.subscriptions.push(statusBarItem);

    const statusCmd = vscode.commands.registerCommand('orbit.status', async () => {
        await refreshStatusBar();
        try {
            const resp = await runOrbit(['status']);
            vscode.window.showInformationMessage(`Orbit Core: ${JSON.stringify(resp.Status ?? resp)}`);
        } catch (e) {
            vscode.window.showErrorMessage(`Orbit: ${e instanceof Error ? e.message : String(e)}`);
        }
    });

    const discoverCmd = vscode.commands.registerCommand('orbit.discover', async () => {
        const folders = vscode.workspace.workspaceFolders;
        if (!folders || folders.length === 0) {
            vscode.window.showWarningMessage('Orbit: no workspace folder open');
            return;
        }
        try {
            const resp = await runOrbit(['discover', folders[0].uri.fsPath]);
            const graph = resp.WorkspaceGraph;
            const kinds = graph ? graph.components.map((c: { kind: string }) => c.kind).join(', ') : '';
            vscode.window.showInformationMessage(`Orbit: detected ${kinds || '(nothing recognized)'}`);
        } catch (e) {
            vscode.window.showErrorMessage(`Orbit: ${e instanceof Error ? e.message : String(e)}`);
        }
    });

    context.subscriptions.push(statusCmd, discoverCmd);

    refreshStatusBar();
    const interval = setInterval(refreshStatusBar, 15000);
    context.subscriptions.push({ dispose: () => clearInterval(interval) });
}

export function deactivate() {}
