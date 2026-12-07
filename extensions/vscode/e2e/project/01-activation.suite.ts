// Activation, commands and settings as documented in docs/vscode.md.

import * as assert from 'assert';

import * as vscode from 'vscode';

import { EXTENSION_ID, activateExtension, lidDiagnostics, open, waitFor } from '../helpers';

suite('activation', () => {
    test('activates automatically in a workspace with docs/arrows/index.yaml', async () => {
        const ext = vscode.extensions.getExtension(EXTENSION_ID);
        assert.ok(ext);
        // `workspaceContains:docs/arrows/index.yaml` should have fired on startup.
        await waitFor('extension activation', () => ext.isActive);
    });

    test('registers every documented command', async () => {
        await activateExtension();
        const all = await vscode.commands.getCommands(true);
        for (const id of [
            'lid.showIntentNavigator',
            'lid.initProject',
            'lid.restartServer',
            'lid.showOutputChannel',
        ]) {
            assert.ok(all.includes(id), `command ${id} is not registered`);
        }
    });

    test('contributes the documented settings', () => {
        const cfg = vscode.workspace.getConfiguration('lid');
        assert.ok(cfg.inspect('serverPath'), 'lid.serverPath is not contributed');
        assert.strictEqual(cfg.inspect('trace.server')?.defaultValue, 'off');
    });

    test('LID: Show Output Channel runs without error', async () => {
        await activateExtension();
        await vscode.commands.executeCommand('lid.showOutputChannel');
    });

    test('LID: Restart LID Server brings the server back', async () => {
        await activateExtension();
        await open('src/auth.ts');
        await waitFor('diagnostics before restart', () => lidDiagnostics('src/auth.ts').length > 0);
        await vscode.commands.executeCommand('lid.restartServer');
        // After a restart the server must serve requests again.
        const doc = (await open('src/auth.ts')).document;
        const hovers = await waitFor('hover after restart', async () => {
            const h = await vscode.commands.executeCommand<vscode.Hover[]>(
                'vscode.executeHoverProvider',
                doc.uri,
                new vscode.Position(0, 10),
            );
            return h.length > 0 ? h : undefined;
        });
        assert.ok(hovers.length > 0);
    });
});
