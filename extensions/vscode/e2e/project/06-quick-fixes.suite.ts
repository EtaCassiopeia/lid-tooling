// "Quick fixes: an unknown citation can be added to its spec file, and a
// spec's status marker fixed, from the lightbulb." Runs after rename, on
// the files as it left them, and saves its edits.

import * as assert from 'assert';

import * as vscode from 'vscode';

import { activateExtension, lidDiagnostics, open, uri, waitFor } from '../helpers';

const SPECS = 'docs/intent/auth/auth-specs.md';

async function quickFixes(doc: vscode.TextDocument, diag: vscode.Diagnostic): Promise<vscode.CodeAction[]> {
    return (
        (await vscode.commands.executeCommand<vscode.CodeAction[]>(
            'vscode.executeCodeActionProvider',
            doc.uri,
            diag.range,
            vscode.CodeActionKind.QuickFix.value,
        )) ?? []
    );
}

async function apply(action: vscode.CodeAction | undefined): Promise<void> {
    assert.ok(action?.edit, 'quick fix has no edit');
    assert.ok(await vscode.workspace.applyEdit(action.edit), 'quick fix edit was not applied');
    await vscode.workspace.saveAll(false);
}

suite('quick fixes', () => {
    suiteSetup(activateExtension);

    test('an unknown citation is added to the spec file that owns its prefix', async () => {
        const doc = (await open('src/auth.ts')).document;
        const diag = await waitFor('AUTH-999 diagnostic', () =>
            lidDiagnostics('src/auth.ts').find((d) => d.message.includes('AUTH-999')),
        );
        const actions = await quickFixes(doc, diag);
        await apply(actions.find((a) => a.title === `Add AUTH-999 to ${SPECS}`));

        const specs = (await vscode.workspace.openTextDocument(uri(SPECS))).getText();
        assert.match(specs, /\n- \[ \] \*\*AUTH-999\*\*: TODO: describe the requirement\n$/);
        await waitFor('AUTH-999 diagnostic clears', () =>
            lidDiagnostics('src/auth.ts').every((d) => !d.message.includes('AUTH-999')),
        );
    });

    test('an open spec with citations can be marked implemented', async () => {
        const doc = (await open(SPECS)).document;
        const diag = await waitFor('spec-status-counts diagnostic', () =>
            lidDiagnostics(SPECS).find((d) => d.code === 'spec-status-counts'),
        );
        const line = diag.range.start.line;
        const action = (await quickFixes(doc, diag)).find((a) => /^Mark \S+ implemented$/.test(a.title));
        await apply(action);

        assert.match(doc.lineAt(line).text, /^- \[x\] \*\*/);
        await waitFor('spec-status-counts diagnostic clears', () =>
            lidDiagnostics(SPECS).every((d) => !(d.code === 'spec-status-counts' && d.range.start.line === line)),
        );
    });
});
