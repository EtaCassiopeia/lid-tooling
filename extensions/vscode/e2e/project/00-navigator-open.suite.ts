// "LID: Show Intent Navigator" opens the panel. Interaction inside the
// webview (clicking nodes, editing) is covered by the UI suite.

import * as assert from 'assert';

import * as vscode from 'vscode';

import { activateExtension, waitFor } from '../helpers';

function navigatorTabs(): vscode.Tab[] {
    return vscode.window.tabGroups.all
        .flatMap((g) => g.tabs)
        .filter((t) => t.input instanceof vscode.TabInputWebview && t.input.viewType.endsWith('lid.intentNavigator'));
}

suite('intent navigator (open)', () => {
    suiteSetup(activateExtension);

    test('the command opens one navigator panel, and running it again reuses it', async () => {
        await vscode.commands.executeCommand('lid.showIntentNavigator');
        try {
            await waitFor('navigator tab', () => navigatorTabs().length === 1);
        } catch (e) {
            const open = vscode.window.tabGroups.all
                .flatMap((g) => g.tabs)
                .map((t) => `${t.label} [${t.input?.constructor?.name}${t.input instanceof vscode.TabInputWebview ? ' ' + t.input.viewType : ''}]`);
            throw new Error(`${String(e)}; open tabs: ${open.join(', ') || 'none'}`);
        }
        assert.strictEqual(navigatorTabs()[0].label, 'LID Intent Navigator');
        await vscode.commands.executeCommand('lid.showIntentNavigator');
        assert.strictEqual(navigatorTabs().length, 1);
        await vscode.commands.executeCommand('workbench.action.closeAllEditors');
    });
});
