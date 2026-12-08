// Builds the Intent Navigator graph from docs/arrows/index.yaml and docs/intent/.
// Pure file-system code — no VS Code APIs.
//
// Used only by the Orca plugin (extensions/orca), which reads the project
// itself. The VS Code Navigator gets its graph from lid-lsp (`lid/graph`).
// This file, spec-info.ts, navigator-html.ts and src/webview/ go when the Orca
// plugin moves onto the lid-lsp protocol (#95).

import * as fs from 'fs';
import * as path from 'path';

import * as yaml from 'js-yaml';

import { buildSpecInfo, type SpecCounts, type SpecItem } from './spec-info';

// ── Types (must stay in sync with src/webview/navigator.ts) ──────────────────

export interface ArrowEntry {
    status?: string;
    detail?: string;
    blocks?: string[];
    children?: string[];
    parent?: string;
    next?: string;
    drift?: string;
    sampled?: string;
    audited?: string;
}

export interface ArrowIndex {
    arrows?: Record<string, ArrowEntry>;
    taxonomy?: Record<string, string[]>;
}

export interface GraphNode {
    id: string;
    label: string;
    status: string;
    next?: string;
    drift?: string;
    sampled?: string;
    audited?: string;
    specs?: SpecCounts;
    specItems?: SpecItem[];
    specFile?: string;
    lldFile?: string;
    specPrefix?: string;
    children?: string[];
    parent?: string;
    decisionDocs?: string[];
}

export interface GraphEdge {
    source: string;
    target: string;
    kind: 'blocks' | 'child';
}

export interface GraphPayload {
    nodes: GraphNode[];
    edges: GraphEdge[];
    clusters: Record<string, string[]>;
}

export function indexPath(root: string): string {
    return path.join(root, 'docs', 'arrows', 'index.yaml');
}

/**
 * Reads index.yaml. A missing or unparsable file reads as an empty index: the
 * navigator re-reads on every change, and a half-written file must not blank
 * the view with an error.
 */
export function loadIndex(root: string): ArrowIndex {
    try {
        // JSON_SCHEMA prevents js-yaml from coercing bare date strings to Date objects.
        return (yaml.load(fs.readFileSync(indexPath(root), 'utf8'), { schema: yaml.JSON_SCHEMA }) ?? {}) as ArrowIndex;
    } catch {
        return {};
    }
}

export function buildGraphPayload(root: string): GraphPayload {
    const index = loadIndex(root);
    const arrows = index.arrows ?? {};
    const clusters: Record<string, string[]> = {};
    for (const [name, ids] of Object.entries(index.taxonomy ?? {})) {
        clusters[name] = ids;
    }
    const specInfo = buildSpecInfo(path.join(root, 'docs', 'intent'));

    const nodes: GraphNode[] = Object.entries(arrows).map(([id, entry]) => {
        const info = specInfo.get(id);
        return {
            id,
            label: id,
            status: entry.status ?? 'UNMAPPED',
            next: entry.next,
            drift: entry.drift,
            sampled: entry.sampled,
            audited: entry.audited,
            specs: info?.counts,
            specItems: info?.items,
            specFile: info?.specFile,
            lldFile: info?.lldFile,
            specPrefix: info?.specPrefix,
            children: entry.children,
            parent: entry.parent,
            decisionDocs: info?.decisionDocs?.length ? info.decisionDocs : undefined,
        };
    });

    const edges: GraphEdge[] = [];
    const seen = new Set<string>();
    for (const [id, entry] of Object.entries(arrows)) {
        for (const target of entry.blocks ?? []) {
            const key = `blocks\x00${id}\x00${target}`;
            if (!seen.has(key) && target in arrows) {
                seen.add(key);
                edges.push({ source: id, target, kind: 'blocks' });
            }
        }
        for (const child of entry.children ?? []) {
            const key = `child\x00${id}\x00${child}`;
            if (!seen.has(key) && child in arrows) {
                seen.add(key);
                edges.push({ source: id, target: child, kind: 'child' });
            }
        }
    }

    return { nodes, edges, clusters };
}
