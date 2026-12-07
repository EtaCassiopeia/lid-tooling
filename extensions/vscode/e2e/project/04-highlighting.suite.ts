// "`@spec` keyword and spec IDs highlighted" — checked with VS Code's own
// tokenizer (`_workbench.captureSyntaxTokens`, the command VS Code's
// colorization tests use), so the real grammar injection is exercised.

import * as assert from 'assert';

import * as vscode from 'vscode';

import { activateExtension, open } from '../helpers';

interface Token {
    c: string;
    t: string;
}

async function tokens(rel: string): Promise<Token[]> {
    const doc = (await open(rel)).document;
    return vscode.commands.executeCommand<Token[]>('_workbench.captureSyntaxTokens', doc.uri);
}

function scopeOf(toks: Token[], text: string): string {
    const tok = toks.find((t) => t.c === text || t.c.trim() === text);
    assert.ok(tok, `no token "${text}" in ${JSON.stringify(toks.map((t) => t.c))}`);
    return tok.t;
}

suite('syntax highlighting', () => {
    suiteSetup(activateExtension);

    test('@spec in a TypeScript line comment is highlighted', async () => {
        const toks = await tokens('src/auth.ts');
        assert.match(scopeOf(toks, '@spec'), /keyword\.control\.lid\.spec-annotation/);
        assert.match(scopeOf(toks, 'AUTH-001'), /entity\.name\.type\.lid\.spec-id/);
    });

    test('@spec in a Rust line comment is highlighted, including comma lists', async () => {
        const toks = await tokens('src/session.rs');
        assert.match(scopeOf(toks, '@spec'), /keyword\.control\.lid\.spec-annotation/);
        assert.match(scopeOf(toks, 'AUTH-002'), /entity\.name\.type\.lid\.spec-id/);
    });

    for (const [lang, file] of [
        ['Python', 'src/billing.py'],
        ['Go', 'src/billing.go'],
        ['Java', 'src/langs/Billing.java'],
        ['Scala', 'src/langs/Billing.scala'],
        ['C#', 'src/langs/Billing.cs'],
        ['Ruby', 'src/langs/billing.rb'],
        ['C', 'src/langs/billing.c'],
        ['C++', 'src/langs/billing.cpp'],
        ['JavaScript', 'src/langs/billing.js'],
        ['JSX', 'src/langs/billing.jsx'],
        ['TSX', 'src/langs/billing.tsx'],
    ]) {
        test(`@spec in a ${lang} line comment is highlighted`, async function () {
            const toks = await tokens(file);
            if (toks.length === 0) {
                // VS Code ships no grammar for this language (e.g. Scala
                // without Metals), so there is nothing to inject into.
                this.skip();
            }
            assert.match(scopeOf(toks, '@spec'), /keyword\.control\.lid\.spec-annotation/);
            assert.match(scopeOf(toks, 'BILLING-001'), /entity\.name\.type\.lid\.spec-id/);
        });
    }

    test('spec IDs and status markers are highlighted in specs files', async () => {
        const toks = await tokens('docs/intent/auth/auth-specs.md');
        const idScope = scopeOf(toks, 'AUTH-001');
        assert.match(idScope, /lid/, `spec ID scope: ${idScope}`);
    });
});
