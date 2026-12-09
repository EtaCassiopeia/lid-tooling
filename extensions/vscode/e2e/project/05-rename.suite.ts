// "Rename: F2 on a spec ID — renames across the spec file and all @spec
// citations." Runs last in the project suite because it rewrites files.

import * as assert from 'assert';

import * as vscode from 'vscode';

import { activateExtension, lidDiagnostics, open, positionOf, uri, waitFor } from '../helpers';

const SPECS = 'docs/intent/auth/auth-specs.md';

/** Text as the editor holds it: a multi-file rename leaves files dirty. */
async function read(rel: string): Promise<string> {
    return (await vscode.workspace.openTextDocument(uri(rel))).getText();
}

suite('rename', () => {
    suiteSetup(activateExtension);

    test('prepare-rename accepts a spec ID and rejects plain text', async () => {
        const doc = (await open('src/auth.ts')).document;
        const prose = (await open(SPECS)).document;
        const ok = await vscode.commands.executeCommand<{ range: vscode.Range; placeholder: string }>(
            'vscode.prepareRename',
            doc.uri,
            positionOf(doc, 'AUTH-001').translate(0, 2),
        );
        assert.strictEqual(ok?.placeholder, 'AUTH-001');
        const shell = (await open('src/langs/billing.sh')).document;
        const inShell = await waitFor('prepare-rename in a shell script', async () =>
            vscode.commands.executeCommand<{ range: vscode.Range; placeholder: string }>(
                'vscode.prepareRename',
                shell.uri,
                positionOf(shell, 'BILLING-001').translate(0, 2),
            ).then((r) => r, () => undefined),
        );
        assert.strictEqual(inShell?.placeholder, 'BILLING-001');
        // VS Code reports "cannot rename" either as a rejection or as no result.
        const bad = await Promise.resolve(
            vscode.commands.executeCommand('vscode.prepareRename', prose.uri, positionOf(prose, 'passwords')),
        ).then((r) => r, () => undefined);
        assert.strictEqual(bad, undefined, `plain text was accepted for rename: ${JSON.stringify(bad)}`);
    });

    test('renaming from a citation rewrites the definition and every citation', async () => {
        const doc = (await open('src/auth.ts')).document;
        const edit = await vscode.commands.executeCommand<vscode.WorkspaceEdit>(
            'vscode.executeDocumentRenameProvider',
            doc.uri,
            positionOf(doc, 'AUTH-001').translate(0, 2),
            'AUTH-101',
        );
        assert.ok(edit, 'no rename edit returned');
        assert.ok(await vscode.workspace.applyEdit(edit), 'rename edit was not applied');
        await vscode.workspace.saveAll(false);

        assert.match(await read(SPECS), /\*\*AUTH-101\*\*: The system shall hash/);
        assert.doesNotMatch(await read(SPECS), /AUTH-001/);
        assert.match(await read('src/auth.ts'), /@spec AUTH-101\n/);
        assert.match(await read('src/session.rs'), /@spec AUTH-101, AUTH-002/);
        assert.match(await read('tests/auth.test.ts'), /@spec AUTH-101\n/);
    });

    test('after a rename the editor shows no stale unknown-spec errors', async () => {
        await open('src/session.rs');
        await new Promise((r) => setTimeout(r, 1500));
        await waitFor('session.rs clean after rename', () => lidDiagnostics('src/session.rs').length === 0);
    });

    test('renaming from the spec definition works too', async () => {
        const doc = (await open(SPECS)).document;
        const edit = await vscode.commands.executeCommand<vscode.WorkspaceEdit>(
            'vscode.executeDocumentRenameProvider',
            doc.uri,
            positionOf(doc, 'AUTH-002').translate(0, 2),
            'AUTH-102',
        );
        assert.ok(edit && edit.size > 0, 'no rename edit returned');
        assert.ok(await vscode.workspace.applyEdit(edit));
        await vscode.workspace.saveAll(false);
        assert.match(await read(SPECS), /\*\*AUTH-102\*\*/);
        assert.match(await read('src/session.rs'), /@spec AUTH-101, AUTH-102/);
    });
});
