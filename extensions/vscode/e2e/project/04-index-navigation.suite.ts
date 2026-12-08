// "index.yaml and arrow docs are navigable: `detail:` and reference paths
// are links, segment IDs go to their key and show their status, and spec
// files and the index have an outline." Driven through VS Code's provider
// commands, the same paths the editor takes.

import * as assert from 'assert';

import * as vscode from 'vscode';

import { activateExtension, hoverText, open, positionOf, uri, waitFor } from '../helpers';

const INDEX = 'docs/arrows/index.yaml';
const ARROW = 'docs/arrows/auth.md';
const SPECS = 'docs/intent/auth/auth-specs.md';

async function links(rel: string, min: number): Promise<vscode.DocumentLink[]> {
    const doc = (await open(rel)).document;
    return waitFor(`document links in ${rel}`, async () => {
        const l = await vscode.commands.executeCommand<vscode.DocumentLink[]>(
            'vscode.executeLinkProvider',
            doc.uri,
        );
        return l && l.length >= min ? l : undefined;
    });
}

async function symbols(rel: string): Promise<vscode.DocumentSymbol[]> {
    const doc = (await open(rel)).document;
    return waitFor(`document symbols in ${rel}`, async () => {
        const s = await vscode.commands.executeCommand<vscode.DocumentSymbol[]>(
            'vscode.executeDocumentSymbolProvider',
            doc.uri,
        );
        return s && s.length > 0 ? s : undefined;
    });
}

const targets = (l: vscode.DocumentLink[]) => l.map((x) => x.target?.fsPath).sort();

suite('index navigation', () => {
    suiteSetup(activateExtension);

    test('detail paths in index.yaml link to the arrow docs', async () => {
        const l = await links(INDEX, 2);
        assert.deepStrictEqual(targets(l), [uri('docs/arrows/auth.md').fsPath, uri('docs/arrows/billing.md').fsPath]);
    });

    test('reference paths in an arrow doc link to their files', async () => {
        const l = await links(ARROW, 2);
        assert.deepStrictEqual(targets(l), [
            uri('docs/intent/auth/auth-design.md').fsPath,
            uri('docs/intent/auth/auth-specs.md').fsPath,
        ]);
    });

    test('the index and spec files have an outline', async () => {
        const index = await symbols(INDEX);
        assert.deepStrictEqual(
            index.map((s) => [s.name, s.detail]),
            [
                ['auth', 'MAPPED'],
                ['billing', 'PARTIAL'],
            ],
        );
        // VS Code merges in the Markdown extension's heading outline.
        const specs = (await symbols(SPECS)).filter((s) => s.kind === vscode.SymbolKind.Constant);
        assert.deepStrictEqual(
            specs.map((s) => s.name),
            ['AUTH-001', 'AUTH-002', 'AUTH-003', 'AUTH-004'],
        );
    });

    test('a segment ID goes to its key and shows its status', async () => {
        const doc = (await open(INDEX)).document;
        const mention = positionOf(doc, 'billing', 0).translate(0, 2);
        assert.strictEqual(doc.lineAt(mention.line).text.trim(), 'blocks: [billing]');

        const defs = await waitFor('definition of billing', async () => {
            const d = await vscode.commands.executeCommand<(vscode.Location | vscode.LocationLink)[]>(
                'vscode.executeDefinitionProvider',
                doc.uri,
                mention,
            );
            return d && d.length > 0 ? d : undefined;
        });
        const def = defs[0];
        const range = 'targetRange' in def ? def.targetRange : def.range;
        assert.strictEqual(doc.getText(range), 'billing');
        assert.strictEqual(doc.lineAt(range.start.line).text, '  billing:');

        const authKey = positionOf(doc, 'auth:', 0);
        const hover = await waitFor('hover on auth', async () => {
            const h = await vscode.commands.executeCommand<vscode.Hover[]>(
                'vscode.executeHoverProvider',
                doc.uri,
                authKey,
            );
            const text = h ? hoverText(h) : '';
            return text.includes('MAPPED') ? text : undefined;
        });
        assert.ok(hover.includes('**auth**'), hover);
    });
});
