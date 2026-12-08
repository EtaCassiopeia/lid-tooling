// "Citation counts: a lens above each spec line counts its code and test
// citations; clicking it lists them." Driven through VS Code's provider
// command, the same path the editor takes to render lenses.

import * as assert from 'assert';

import * as vscode from 'vscode';

import { activateExtension, open, waitFor } from '../helpers';

const SPECS = 'docs/intent/auth/auth-specs.md';

suite('code lens', () => {
    suiteSetup(activateExtension);

    test('spec lines carry citation counts that open the references', async () => {
        const doc = (await open(SPECS)).document;
        const lenses = await waitFor('code lenses', async () => {
            const l = await vscode.commands.executeCommand<vscode.CodeLens[]>(
                'vscode.executeCodeLensProvider',
                doc.uri,
                100,
            );
            return l && l.length >= 4 ? l : undefined;
        });
        const at = (line: number) => lenses.find((l) => l.range.start.line === line);

        const auth001 = at(5);
        assert.strictEqual(auth001?.command?.title, '5 citations · 1 test');
        assert.strictEqual(at(6)?.command?.title, '2 citations · 0 tests');
        assert.strictEqual(at(8)?.command?.title, 'no citations');

        // The middleware swaps in the command that converts LSP arguments.
        assert.strictEqual(auth001?.command?.command, 'lid.showReferences');
        await vscode.commands.executeCommand(auth001.command.command, ...(auth001.command.arguments ?? []));
        await vscode.commands.executeCommand('closeReferenceSearch');
    });
});
