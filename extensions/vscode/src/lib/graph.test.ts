import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';

import { buildGraphPayload, loadIndex } from './graph';

const FIXTURE = path.resolve(__dirname, '../../../test-fixtures/lid-project');

function project(indexYaml: string | undefined, files: Record<string, string> = {}): string {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'lid-graph-'));
    if (indexYaml !== undefined) {
        fs.mkdirSync(path.join(root, 'docs', 'arrows'), { recursive: true });
        fs.writeFileSync(path.join(root, 'docs', 'arrows', 'index.yaml'), indexYaml);
    }
    for (const [rel, content] of Object.entries(files)) {
        fs.mkdirSync(path.dirname(path.join(root, rel)), { recursive: true });
        fs.writeFileSync(path.join(root, rel), content);
    }
    return root;
}

describe('buildGraphPayload', () => {
    test('builds nodes, spec counts and block edges for the fixture project', () => {
        const payload = buildGraphPayload(FIXTURE);

        expect(payload.nodes.map((n) => [n.id, n.label, n.status])).toEqual([
            ['auth', 'auth', 'MAPPED'],
            ['billing', 'billing', 'PARTIAL'],
        ]);
        expect(payload.edges).toEqual([{ source: 'auth', target: 'billing', kind: 'blocks' }]);
        expect(payload.clusters).toEqual({});

        const auth = payload.nodes[0]!;
        expect(auth.specs).toEqual({ implemented: 2, open: 1, deferred: 1 });
        expect(auth.specPrefix).toBe('AUTH');
        expect(auth.specFile).toBe(path.join(FIXTURE, 'docs', 'intent', 'auth', 'auth-specs.md'));
        expect(auth.lldFile).toBe(path.join(FIXTURE, 'docs', 'intent', 'auth', 'auth-design.md'));
        expect(auth.specItems?.[1]).toEqual({
            marker: 'open',
            id: 'AUTH-002',
            text: 'The system shall lock an account after five failed logins.',
            line: 7,
        });
        expect(auth.decisionDocs).toBeUndefined();
    });

    test('a segment without status is UNMAPPED and has no spec info', () => {
        const root = project('arrows:\n  solo: {}\n');
        expect(buildGraphPayload(root).nodes).toEqual([
            {
                id: 'solo', label: 'solo', status: 'UNMAPPED',
                next: undefined, drift: undefined, sampled: undefined, audited: undefined,
                specs: undefined, specItems: undefined, specFile: undefined, lldFile: undefined,
                specPrefix: undefined, children: undefined, parent: undefined, decisionDocs: undefined,
            },
        ]);
    });

    test('child edges are emitted, duplicates and unknown targets are dropped', () => {
        const root = project([
            'arrows:',
            '  parent:',
            '    children: [kid, kid, ghost]',
            '    blocks: [kid, ghost]',
            '  kid:',
            '    parent: parent',
            '',
        ].join('\n'));
        expect(buildGraphPayload(root).edges).toEqual([
            { source: 'parent', target: 'kid', kind: 'blocks' },
            { source: 'parent', target: 'kid', kind: 'child' },
        ]);
    });

    test('taxonomy becomes clusters', () => {
        const root = project('arrows:\n  a: {}\n  b: {}\ntaxonomy:\n  core: [a, b]\n');
        expect(buildGraphPayload(root).clusters).toEqual({ core: ['a', 'b'] });
    });

    test('bare dates stay strings', () => {
        const root = project('arrows:\n  a:\n    sampled: 2026-01-02\n');
        expect(buildGraphPayload(root).nodes[0]!.sampled).toBe('2026-01-02');
    });

    test('a missing or unparsable index yields an empty graph', () => {
        const empty = { nodes: [], edges: [], clusters: {} };
        expect(buildGraphPayload(project(undefined))).toEqual(empty);
        expect(buildGraphPayload(project('arrows: [unclosed'))).toEqual(empty);
        expect(buildGraphPayload(project(''))).toEqual(empty);
    });
});

describe('loadIndex', () => {
    test('returns the parsed index', () => {
        expect(loadIndex(FIXTURE).arrows?.['billing']?.detail).toBe('billing.md');
    });

    test('returns an empty object when there is no index', () => {
        expect(loadIndex(project(undefined))).toEqual({});
    });
});
