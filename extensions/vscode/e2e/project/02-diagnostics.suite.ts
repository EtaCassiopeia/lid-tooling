// "Squiggles on unknown @spec references; coverage warnings on spec lines."
// The expected findings mirror `lidc check` on the fixture:
//   src/auth.ts:6           AUTH-999 is not a known spec   (reverse-orphan)
//   auth-specs.md AUTH-004  [x] with no test citation       (coverage)
//   auth-specs.md AUTH-002  [ ] but cited from code         (spec-status-counts)

import * as assert from 'assert';

import * as vscode from 'vscode';

import { activateExtension, lidDiagnostics, open, waitFor } from '../helpers';

const SPECS = 'docs/intent/auth/auth-specs.md';

suite('diagnostics', () => {
    suiteSetup(activateExtension);

    test('flags an unknown @spec citation in a source file', async () => {
        await open('src/auth.ts');
        const diags = await waitFor('unknown-spec diagnostic', () => {
            const d = lidDiagnostics('src/auth.ts');
            return d.length > 0 ? d : undefined;
        });
        assert.strictEqual(diags.length, 1, JSON.stringify(diags));
        assert.match(diags[0].message, /AUTH-999/);
        assert.strictEqual(diags[0].range.start.line, 5);
        assert.strictEqual(diags[0].severity, vscode.DiagnosticSeverity.Error);
    });

    test('a known citation gets no diagnostic', async () => {
        await open('src/session.rs');
        // Give the server time to publish, then require silence.
        await waitFor('session.rs opened', () => true);
        await new Promise((r) => setTimeout(r, 1500));
        assert.deepStrictEqual(lidDiagnostics('src/session.rs'), []);
    });

    test('flags coverage and status drift on spec lines', async () => {
        await open(SPECS);
        const diags = await waitFor('spec-file diagnostics', () => {
            const d = lidDiagnostics(SPECS);
            return d.length >= 2 ? d : undefined;
        });
        const byLine = new Map(diags.map((d) => [d.range.start.line, d]));
        // 0-based lines: AUTH-002 is on line 6, AUTH-004 on line 8.
        assert.ok(byLine.get(8), `no diagnostic for AUTH-004: ${JSON.stringify(diags)}`);
        assert.match(byLine.get(8)!.message, /AUTH-004/);
        assert.ok(byLine.get(6), `no diagnostic for AUTH-002: ${JSON.stringify(diags)}`);
        assert.match(byLine.get(6)!.message, /AUTH-002/);
        assert.ok(!byLine.has(5), 'AUTH-001 is implemented and tested; it must be clean');
        assert.ok(!byLine.has(7), 'AUTH-003 is deferred and uncited; it must be clean');
    });

    test('a diagnostic clears when the citation is fixed in the editor', async () => {
        const editor = await open('src/auth.ts');
        await waitFor('initial diagnostic', () => lidDiagnostics('src/auth.ts').length === 1);
        const line = editor.document.lineAt(5);
        await editor.edit((e) => e.replace(line.range, '// @spec AUTH-001'));
        await waitFor('diagnostic cleared after edit', () => lidDiagnostics('src/auth.ts').length === 0);
        // Restore the file for later suites.
        await editor.edit((e) => e.replace(editor.document.lineAt(5).range, '// @spec AUTH-999'));
        await waitFor('diagnostic back after undoing the fix', () => lidDiagnostics('src/auth.ts').length === 1);
    });

    test('an unsaved edit in a shell script is diagnosed', async () => {
        // Diagnostics for the saved file arrive whether or not the client sends
        // it; only a diagnostic for unsaved text proves the edit reached lid-lsp.
        const editor = await open('src/langs/billing.sh');
        const original = editor.document.lineAt(1).text;
        await editor.edit((e) => e.replace(editor.document.lineAt(1).range, '# @spec BILLING-999'));
        try {
            const d = await waitFor('diagnostic for the unsaved citation', () =>
                lidDiagnostics('src/langs/billing.sh').find((x) => /BILLING-999/.test(x.message)),
            );
            assert.strictEqual(d.range.start.line, 1);
        } finally {
            await editor.edit((e) => e.replace(editor.document.lineAt(1).range, original));
            await waitFor('diagnostic cleared after restoring', () => lidDiagnostics('src/langs/billing.sh').length === 0);
        }
    });

    test('a diagnostic after non-ASCII text covers exactly the spec ID', async () => {
        const editor = await open('src/auth.ts');
        await waitFor('initial diagnostic', () => lidDiagnostics('src/auth.ts').length === 1);
        // `é` and `—` are multi-byte in UTF-8 but one UTF-16 unit each, so
        // AUTH-999 sits at columns 13..21 here, not at its byte offsets.
        await editor.edit((e) => e.replace(editor.document.lineAt(5).range, '// é — @spec AUTH-999'));
        try {
            const d = await waitFor('diagnostic at the shifted citation', () => {
                const [diag] = lidDiagnostics('src/auth.ts');
                return diag && diag.range.start.character !== 9 ? diag : undefined;
            });
            assert.strictEqual(d.range.start.character, 13, JSON.stringify(d.range));
            assert.strictEqual(d.range.end.character, 21, JSON.stringify(d.range));
            assert.strictEqual(editor.document.getText(d.range), 'AUTH-999');
        } finally {
            await editor.edit((e) => e.replace(editor.document.lineAt(5).range, '// @spec AUTH-999'));
            await waitFor('diagnostic back at the original column', () => {
                const [diag] = lidDiagnostics('src/auth.ts');
                return diag?.range.start.character === 9;
            });
        }
    });

    test('a diagnostic clears when the spec is added to the spec file on disk', async () => {
        await open('src/auth.ts');
        await waitFor('initial diagnostic', () => lidDiagnostics('src/auth.ts').length === 1);
        // Simulate another tool (CLI, MCP agent, git checkout) writing the
        // spec file without the editor's involvement.
        const specs = vscode.Uri.joinPath(vscode.workspace.workspaceFolders![0].uri, SPECS);
        const before = Buffer.from(await vscode.workspace.fs.readFile(specs)).toString('utf8');
        const after = `${before}- [ ] **AUTH-999**: Added by another tool.\n`;
        await vscode.workspace.fs.writeFile(specs, Buffer.from(after));
        try {
            await waitFor(
                'diagnostic cleared after the spec file changed on disk',
                () => lidDiagnostics('src/auth.ts').length === 0,
            );
        } finally {
            await vscode.workspace.fs.writeFile(specs, Buffer.from(before));
        }
        await waitFor('diagnostic back after restoring the spec file', () => lidDiagnostics('src/auth.ts').length === 1);
    });

    test('every lidc check finding shows up: a typo in index.yaml is an error', async () => {
        const INDEX = 'docs/arrows/index.yaml';
        const editor = await open(INDEX);
        const doc = editor.document;
        const line = [...Array(doc.lineCount).keys()].find((i) => doc.lineAt(i).text.trim() === 'blocks: [billing]');
        assert.ok(line !== undefined, 'fixture has `blocks: [billing]`');
        const original = doc.lineAt(line).text;
        await editor.edit((e) => e.replace(doc.lineAt(line).range, original.replace('billing', 'bilming')));
        await doc.save();
        try {
            const d = await waitFor('schema error on index.yaml', () =>
                lidDiagnostics(INDEX).find((x) => x.code === 'schema'),
            );
            assert.strictEqual(d.severity, vscode.DiagnosticSeverity.Error);
            assert.match(d.message, /bilming/);
        } finally {
            await editor.edit((e) => e.replace(doc.lineAt(line).range, original));
            await doc.save();
        }
        await waitFor('schema error cleared', () => !lidDiagnostics(INDEX).some((x) => x.code === 'schema'));
    });
});
