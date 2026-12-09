// "lid-lsp serves @spec highlighting": the server's semantic tokens, queried
// through VS Code's provider commands (`_workbench.captureSyntaxTokens`,
// used by the highlighting suite, only sees the TextMate grammar).

import * as assert from 'assert';

import * as vscode from 'vscode';

import { activateExtension, open, waitFor } from '../helpers';

interface Token {
    text: string;
    type: string;
    modifiers: string[];
}

async function semanticTokens(rel: string): Promise<Token[]> {
    const doc = (await open(rel)).document;
    // The server starts asynchronously: poll until it answers.
    return waitFor(`semantic tokens for ${rel}`, async () => {
        const legend = await vscode.commands.executeCommand<vscode.SemanticTokensLegend>(
            'vscode.provideDocumentSemanticTokensLegend',
            doc.uri,
        );
        const tokens = await vscode.commands.executeCommand<vscode.SemanticTokens>(
            'vscode.provideDocumentSemanticTokens',
            doc.uri,
        );
        if (!legend || !tokens || tokens.data.length === 0) {
            return undefined;
        }
        const out: Token[] = [];
        let line = 0;
        let start = 0;
        for (let i = 0; i < tokens.data.length; i += 5) {
            const [dLine, dStart, length, type, mods] = tokens.data.slice(i, i + 5);
            line += dLine;
            start = dLine === 0 ? start + dStart : dStart;
            out.push({
                text: doc.lineAt(line).text.substr(start, length),
                type: legend.tokenTypes[type],
                modifiers: legend.tokenModifiers.filter((_, bit) => (mods & (1 << bit)) !== 0),
            });
        }
        return out;
    });
}

function kinds(tokens: Token[], text: string): string[] {
    return tokens.filter((t) => t.text === text).map((t) => [t.type, ...t.modifiers].join('.'));
}

suite('semantic tokens', () => {
    suiteSetup(activateExtension);

    test('@spec and every ID in a comma list are LID tokens', async () => {
        const toks = await semanticTokens('src/session.rs');
        assert.deepStrictEqual(kinds(toks, '@spec')[0], 'keyword.lidSpec');
        assert.deepStrictEqual(kinds(toks, 'AUTH-001'), ['type.lidSpec']);
        assert.deepStrictEqual(kinds(toks, 'AUTH-002'), ['type.lidSpec']);
    });

    for (const rel of [
        'src/billing.py',
        'src/billing.go',
        'src/langs/Billing.java',
        'src/langs/Billing.cs',
        'src/langs/billing.rb',
        'src/langs/billing.c',
        'src/langs/billing.cpp',
        'src/langs/billing.js',
        'src/langs/billing.jsx',
        'src/langs/billing.tsx',
        // Matched by the extension pattern, not a language entry: plain
        // VS Code has no Scala language and shell is not listed.
        'src/langs/Billing.scala',
        'src/langs/billing.sh',
    ]) {
        test(`the cited ID in ${rel} is a LID token`, async () => {
            const toks = await semanticTokens(rel);
            assert.deepStrictEqual(kinds(toks, 'BILLING-001'), ['type.lidSpec']);
        });
    }

    test('a spec file marks its status markers and declared IDs', async () => {
        const toks = await semanticTokens('docs/intent/auth/auth-specs.md');
        assert.strictEqual(toks.filter((t) => t.type === 'enumMember').length, 4);
        assert.deepStrictEqual(
            toks.filter((t) => t.type === 'type' && t.modifiers.includes('declaration')).map((t) => t.text),
            ['AUTH-001', 'AUTH-002', 'AUTH-003', 'AUTH-004'],
        );
    });
});
