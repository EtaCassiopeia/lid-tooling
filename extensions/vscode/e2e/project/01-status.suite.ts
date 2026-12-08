// The status bar shows the result of the server's last full check, as
// `lidc check` reports it on the fixture: 2 errors (unknown citations in
// src/Auth.java and src/auth.ts) and 2 warnings (coverage of AUTH-004 and
// status drift of AUTH-002). It follows saves, not unsaved edits.

import * as assert from 'assert';

import * as vscode from 'vscode';

import { EXTENSION_ID, activateExtension, open, sleep, waitFor } from '../helpers';

interface Api {
    statusText(): string;
    statusCommand(): string | undefined;
}

function api(): Api {
    const ext = vscode.extensions.getExtension<Api>(EXTENSION_ID);
    assert.ok(ext);
    return ext.exports;
}

async function waitStatus(text: string): Promise<void> {
    await waitFor(`status bar \`${text}\` (now \`${api().statusText()}\`)`, () => api().statusText() === text);
}

const BASELINE = '$(error) LID: 2 errors, 2 warnings';

suite('status bar', () => {
    suiteSetup(activateExtension);

    test('shows the findings count of the last check', async () => {
        await waitStatus(BASELINE);
        assert.strictEqual(api().statusCommand(), 'workbench.actions.view.problems');
    });

    test('follows a save, and not an unsaved edit', async () => {
        await waitStatus(BASELINE);
        const editor = await open('src/auth.ts');
        const original = editor.document.lineAt(5).text;
        assert.strictEqual(original, '// @spec AUTH-999');
        try {
            await editor.edit((e) => e.replace(editor.document.lineAt(5).range, '// @spec AUTH-001'));
            // Unsaved: the count is still that of the files on disk.
            await sleep(1500);
            assert.strictEqual(api().statusText(), BASELINE);
            await editor.document.save();
            await waitStatus('$(error) LID: 1 error, 2 warnings');
        } finally {
            await editor.edit((e) => e.replace(editor.document.lineAt(5).range, original));
            await editor.document.save();
        }
        await waitStatus(BASELINE);
    });
});
