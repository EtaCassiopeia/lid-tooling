// lid-lsp marks its semantic tokens with the `lidSpec` modifier; the
// extension maps them onto the TextMate scopes the grammar uses, so colour
// customisations of those scopes keep applying.

import * as fs from 'fs';
import * as path from 'path';

const pkg = JSON.parse(fs.readFileSync(path.join(__dirname, '..', '..', 'package.json'), 'utf8'));

describe('semantic token contributions', () => {
    it('declares the lidSpec modifier', () => {
        expect(pkg.contributes.semanticTokenModifiers.map((m: { id: string }) => m.id)).toContain('lidSpec');
    });

    it('maps each lidSpec token onto the grammar scope', () => {
        const scopes = Object.assign({}, ...pkg.contributes.semanticTokenScopes.map((s: { scopes: object }) => s.scopes));
        expect(scopes).toEqual({
            'keyword.lidSpec': ['keyword.control.lid.spec-annotation'],
            'type.lidSpec': ['entity.name.type.lid.spec-id'],
            'enumMember.lidSpec': ['constant.language.lid.spec-status'],
        });
    });

    it('keeps the TextMate grammars as the fallback', () => {
        expect(pkg.contributes.grammars.length).toBeGreaterThan(0);
    });
});
