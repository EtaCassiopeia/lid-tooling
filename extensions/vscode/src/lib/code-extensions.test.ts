import * as fs from 'fs';
import * as path from 'path';

import { CODE_EXTENSIONS, CODE_PATTERN } from './code-extensions';

const REPO = path.resolve(__dirname, '../../../..');

/** The extensions `comment_syntax_for` in lid-core treats as code. */
function coreExtensions(): Set<string> {
    const source = fs.readFileSync(path.join(REPO, 'crates/lid-core/src/parse/source.rs'), 'utf8');
    const start = source.indexOf('fn comment_syntax_for');
    const end = source.indexOf('_ => None', start);
    expect(start).toBeGreaterThan(-1);
    expect(end).toBeGreaterThan(start);
    return new Set([...source.slice(start, end).matchAll(/"(\w+)"/g)].map((m) => m[1]));
}

function difference(a: Iterable<string>, b: Set<string>): string[] {
    return [...a].filter((x) => !b.has(x)).sort();
}

describe('CODE_EXTENSIONS', () => {
    test('matches the code extensions lid-core recognises', () => {
        const core = coreExtensions();
        const client = new Set(CODE_EXTENSIONS);
        expect({ missing: difference(core, client), extra: difference(client, core) }).toEqual({ missing: [], extra: [] });
    });

    test('includes the extensions added for shell, SQL and the other new types', () => {
        for (const ext of ['sh', 'ps1', 'sql', 'tf', 'php', 'proto', 'clj', 'zig', 'kts', 'swift']) {
            expect(CODE_EXTENSIONS).toContain(ext);
        }
    });

    test('has no duplicates and only lower-case entries', () => {
        expect(new Set(CODE_EXTENSIONS).size).toBe(CODE_EXTENSIONS.length);
        expect(CODE_EXTENSIONS.filter((e) => e !== e.toLowerCase())).toEqual([]);
    });

    test('CODE_PATTERN is one brace glob over the list', () => {
        expect(CODE_PATTERN.startsWith('**/*.{rs,go,java,')).toBe(true);
        expect(CODE_PATTERN.endsWith(',clj,cljs,cljc}')).toBe(true);
        expect(CODE_PATTERN.slice('**/*.{'.length, -1).split(',')).toEqual([...CODE_EXTENSIONS]);
    });
});

describe('IntelliJ plugin.xml', () => {
    test('maps every code extension lid-core recognises by file-name pattern', () => {
        const xml = fs.readFileSync(
            path.join(REPO, 'extensions/intellij/src/main/resources/META-INF/plugin.xml'),
            'utf8',
        );
        const mapped = new Set<string>();
        for (const m of xml.matchAll(/<fileNamePatternMapping\s+patterns="([^"]*)"/g)) {
            for (const p of m[1].split(';')) {
                mapped.add(p.replace(/^\*\./, ''));
            }
        }
        expect(difference(coreExtensions(), mapped)).toEqual([]);
    });
});
