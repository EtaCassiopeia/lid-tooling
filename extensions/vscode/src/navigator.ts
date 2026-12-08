// WebView panel that renders the arrow-of-intent DAG.
//
// The extension host reads docs/arrows/index.yaml and docs/intent/ directly
// (no LSP round-trip) and posts a serialised GraphPayload to the webview.
// The webview renders it with Cytoscape + dagre and posts node-interaction
// events back so the host can open the corresponding artifacts.

import * as crypto from 'crypto';
import * as fs from 'fs';
import * as path from 'path';

import * as vscode from 'vscode';
import * as yaml from 'js-yaml';

import {
    type ArrowEntry,
    buildScaffoldContents,
    buildSegmentBlock,
    insertIntoArrows,
    patchSegmentField,
} from './lib/index-yaml';
import { type ArrowIndex, type GraphPayload, buildGraphPayload, loadIndex } from './lib/graph';
import { navigatorHtml } from './lib/navigator-html';
import { buildSpecInfo, type SpecInfo } from './lib/spec-info';

const VIEW_TYPE = 'lid.intentNavigator';

type WebviewMessage =
    | { type: 'open'; segmentId: string }
    | { type: 'openFile'; path: string; line?: number }
    | { type: 'updateSpecStatus'; specFile: string; specId: string; line: number; newStatus: 'open' | 'implemented' | 'deferred' }
    | { type: 'addSpec'; specFile: string | undefined; segmentId: string; specId: string; text: string; specPrefix?: string }
    | { type: 'updateSegmentStatus'; segmentId: string; newStatus: string }
    | { type: 'updateSegmentMeta'; segmentId: string; next: string; drift: string }
    | { type: 'addSegment'; segmentId: string; status: string; detail: string; blocks: string[]; children: string[]; specPrefix: string }
    | { type: 'removeConnection'; kind: 'blocks' | 'blockedBy' | 'children' | 'parent'; segmentId: string; target: string };

// ── NavigatorPanel ────────────────────────────────────────────────────────────

export class NavigatorPanel {
    public static currentPanel: NavigatorPanel | undefined;

    private readonly _panel: vscode.WebviewPanel;
    private readonly _workspaceRoot: string;
    private readonly _disposables: vscode.Disposable[] = [];
    private _refreshTimer: ReturnType<typeof setTimeout> | undefined;

    // ── Public factory methods ──────────────────────────────────────────────

    public static createOrShow(extensionUri: vscode.Uri, workspaceRoot: string): void {
        const column = vscode.window.activeTextEditor
            ? vscode.ViewColumn.Beside
            : vscode.ViewColumn.One;

        if (NavigatorPanel.currentPanel) {
            NavigatorPanel.currentPanel._panel.reveal(column);
            return;
        }

        const panel = vscode.window.createWebviewPanel(
            VIEW_TYPE,
            'LID Intent Navigator',
            column,
            webviewOptions(extensionUri),
        );
        NavigatorPanel.currentPanel = new NavigatorPanel(panel, extensionUri, workspaceRoot);
    }

    public static revive(
        panel: vscode.WebviewPanel,
        extensionUri: vscode.Uri,
        workspaceRoot: string,
    ): void {
        NavigatorPanel.currentPanel = new NavigatorPanel(panel, extensionUri, workspaceRoot);
    }

    // ── Constructor ─────────────────────────────────────────────────────────

    private constructor(
        panel: vscode.WebviewPanel,
        extensionUri: vscode.Uri,
        workspaceRoot: string,
    ) {
        this._panel = panel;
        this._workspaceRoot = workspaceRoot;

        this._panel.webview.html = buildHtml(extensionUri, this._panel.webview);
        this._panel.onDidDispose(() => this.dispose(), null, this._disposables);

        this._panel.webview.onDidReceiveMessage(
            (msg: WebviewMessage) => {
                if (msg.type === 'openFile') {
                    this._openDocAtPath(msg.path, msg.line);
                } else if (msg.type === 'open') {
                    const entry = this._indexEntry(msg.segmentId);
                    const detailFile = entry?.detail ?? `${msg.segmentId}.md`;
                    void this._openArrowDoc(msg.segmentId, detailFile);
                } else {
                    void this._handleMutation(msg);
                }
            },
            null,
            this._disposables,
        );

        // Re-post graph whenever index.yaml or any intent file changes on disk.
        const repost = () => this._scheduleRefresh();
        for (const glob of ['docs/arrows/index.yaml', 'docs/intent/**/*.md']) {
            const watcher = vscode.workspace.createFileSystemWatcher(
                new vscode.RelativePattern(workspaceRoot, glob),
            );
            watcher.onDidChange(repost, null, this._disposables);
            watcher.onDidCreate(repost, null, this._disposables);
            watcher.onDidDelete(repost, null, this._disposables);
            this._disposables.push(watcher);
        }

        setTimeout(() => this._postGraph(), 150);
    }

    // ── Private helpers ─────────────────────────────────────────────────────

    private async _openArrowDoc(segmentId: string, detailFile: string): Promise<void> {
        const arrowPath = path.join(this._workspaceRoot, 'docs', 'arrows', detailFile);
        if (!fs.existsSync(arrowPath)) {
            const specPrefix = this._buildSpecInfo().get(segmentId)?.specPrefix ?? segmentId.toUpperCase();
            try {
                await this._scaffoldSegment(segmentId, detailFile, specPrefix);
            } catch (e) {
                void vscode.window.showWarningMessage(
                    `LID: could not scaffold files for ${segmentId} — ${String(e)}`,
                );
            }
        }
        this._openDocAtPath(arrowPath);
    }

    private _openDocAtPath(docPath: string, line?: number): void {
        void Promise.resolve(vscode.workspace.openTextDocument(docPath))
            .then((doc) => vscode.window.showTextDocument(doc, vscode.ViewColumn.One))
            .then((editor) => {
                if (line !== undefined && line > 0) {
                    const pos = new vscode.Position(line - 1, 0);
                    editor.revealRange(
                        new vscode.Range(pos, pos),
                        vscode.TextEditorRevealType.InCenter,
                    );
                    editor.selection = new vscode.Selection(pos, pos);
                }
            })
            .catch((err: unknown) => {
                void vscode.window.showErrorMessage(
                    `LID Navigator: could not open ${docPath} — ${String(err)}`,
                );
            });
    }

    private async _handleMutation(msg: WebviewMessage): Promise<void> {
        try {
            if (msg.type === 'updateSpecStatus') {
                await this._applySpecStatus(msg.specFile, msg.specId, msg.line, msg.newStatus);
                this._postMutationResult(true, `Spec ${msg.specId} marked as ${msg.newStatus}`);
            } else if (msg.type === 'addSpec') {
                const specFile = msg.specFile ?? path.join(
                    this._workspaceRoot, 'docs', 'intent', msg.segmentId, `${msg.segmentId}-specs.md`,
                );
                await this._appendSpec(specFile, msg.segmentId, msg.specId, msg.text, msg.specPrefix);
                this._postMutationResult(true, `Spec ${msg.specId} added`);
            } else if (msg.type === 'updateSegmentStatus') {
                await this._updateIndexEntry(msg.segmentId, { status: msg.newStatus });
                this._postMutationResult(true, `Segment ${msg.segmentId} → ${msg.newStatus}`);
            } else if (msg.type === 'updateSegmentMeta') {
                await this._updateIndexEntry(msg.segmentId, {
                    next:  msg.next  || undefined,
                    drift: msg.drift || undefined,
                });
                this._postMutationResult(true, `Segment ${msg.segmentId} metadata saved`);
            } else if (msg.type === 'addSegment') {
                const entry: Partial<ArrowEntry> = { status: msg.status, detail: msg.detail };
                if (msg.blocks.length)   { entry.blocks   = msg.blocks; }
                if (msg.children.length) { entry.children = msg.children; }
                await this._updateIndexEntry(msg.segmentId, entry, true);
                // Back-fill parent: on each existing child without a full round-trip.
                for (const child of msg.children) {
                    await this._patchIndexField(child, 'parent', msg.segmentId);
                }
                await this._scaffoldSegment(msg.segmentId, msg.detail, msg.specPrefix);
                this._postMutationResult(true, `Segment ${msg.segmentId} added`);
            } else if (msg.type === 'removeConnection') {
                await this._removeConnection(msg.kind, msg.segmentId, msg.target);
                this._postMutationResult(true, 'Connection removed');
            }
        } catch (err: unknown) {
            this._postMutationResult(false, String(err));
        }
    }

    private _postMutationResult(ok: boolean, message: string): void {
        void this._panel.webview.postMessage({ type: ok ? 'mutationOk' : 'mutationError', message });
    }

    private async _applySpecStatus(
        specFile: string,
        specId: string,
        line: number,
        newStatus: 'open' | 'implemented' | 'deferred',
    ): Promise<void> {
        const uri = vscode.Uri.file(specFile);
        const doc = await vscode.workspace.openTextDocument(uri);
        const lineIdx = line - 1;
        const lineText = doc.lineAt(lineIdx).text;
        const newMarker = newStatus === 'implemented' ? 'x' : newStatus === 'deferred' ? 'D' : ' ';
        const newText = lineText.replace(/^(\s*-\s+\[)[xX D](\].*)$/, `$1${newMarker}$2`);
        if (newText === lineText) {
            throw new Error(`No spec marker found for ${specId} on line ${line}`);
        }
        const edit = new vscode.WorkspaceEdit();
        edit.replace(uri, doc.lineAt(lineIdx).range, newText);
        await vscode.workspace.applyEdit(edit);
        await doc.save(); // flush to disk so the file watcher triggers a graph refresh
    }

    private async _appendSpec(specFile: string, segmentId: string, specId: string, text: string, specPrefix?: string): Promise<void> {
        const uri = vscode.Uri.file(specFile);
        const newLine = `- [ ] **${specId}**: ${text}\n`;

        let exists = true;
        try { await vscode.workspace.fs.stat(uri); }
        catch { exists = false; }

        if (exists) {
            const doc = await vscode.workspace.openTextDocument(uri);
            const end = doc.lineAt(doc.lineCount - 1).rangeIncludingLineBreak.end;
            const suffix = doc.getText().endsWith('\n') ? '' : '\n';
            const edit = new vscode.WorkspaceEdit();
            edit.insert(uri, end, suffix + newLine);
            await vscode.workspace.applyEdit(edit);
            await doc.save(); // flush to disk so the file watcher triggers a graph refresh
        } else {
            await vscode.workspace.fs.createDirectory(vscode.Uri.file(path.dirname(specFile)));
            const frontmatter = specPrefix ? `---\nprefix: ${specPrefix}\n---\n\n` : '';
            await vscode.workspace.fs.writeFile(uri, Buffer.from(`${frontmatter}# ${segmentId} specs\n\n${newLine}`));
        }
    }

    private async _scaffoldSegment(segmentId: string, detail: string, specPrefix: string): Promise<void> {
        const contents = buildScaffoldContents(segmentId, detail, specPrefix);
        const root = this._workspaceRoot;

        const intentDir = vscode.Uri.file(path.join(root, 'docs', 'intent', segmentId));
        await vscode.workspace.fs.createDirectory(intentDir);

        const specsUri = vscode.Uri.file(path.join(root, contents.specsPath));
        let specsExists = true;
        try { await vscode.workspace.fs.stat(specsUri); } catch { specsExists = false; }
        if (!specsExists) {
            await vscode.workspace.fs.writeFile(specsUri, Buffer.from(contents.specsContent));
        }

        const designUri = vscode.Uri.file(path.join(root, contents.designPath));
        let designExists = true;
        try { await vscode.workspace.fs.stat(designUri); } catch { designExists = false; }
        if (!designExists) {
            await vscode.workspace.fs.writeFile(designUri, Buffer.from(contents.designContent));
        }

        const arrowUri = vscode.Uri.file(path.join(root, contents.arrowPath));
        let arrowExists = true;
        try { await vscode.workspace.fs.stat(arrowUri); } catch { arrowExists = false; }
        if (!arrowExists) {
            await vscode.workspace.fs.createDirectory(vscode.Uri.file(path.dirname(arrowUri.fsPath)));
            await vscode.workspace.fs.writeFile(arrowUri, Buffer.from(contents.arrowContent));
        }
    }

    private async _updateIndexEntry(
        segmentId: string,
        changes: Partial<ArrowEntry>,
        create = false,
    ): Promise<void> {
        const indexPath = path.join(this._workspaceRoot, 'docs', 'arrows', 'index.yaml');

        if (create) {
            // Text-append to avoid reformatting the whole file.
            const raw = fs.readFileSync(indexPath, 'utf8');
            const block = buildSegmentBlock(segmentId, changes);
            await vscode.workspace.fs.writeFile(
                vscode.Uri.file(indexPath),
                Buffer.from(insertIntoArrows(raw, block)),
            );
            return;
        }

        // Existing-entry update: load with JSON_SCHEMA so date strings (e.g.
        // "2026-04-10") are not coerced to Date objects on re-serialisation.
        const index = this._loadIndex();
        if (!index.arrows) { index.arrows = {}; }
        if (!index.arrows[segmentId]) {
            throw new Error(`Segment '${segmentId}' not found in index.yaml`);
        }
        const merged = { ...(index.arrows[segmentId] ?? {}), ...changes };
        for (const key of Object.keys(merged)) {
            if ((merged as Record<string, unknown>)[key] === undefined) {
                delete (merged as Record<string, unknown>)[key];
            }
        }
        index.arrows[segmentId] = merged;
        // flowLevel: 3 keeps short arrays ([a, b]) inline rather than expanding
        // them to block sequences.
        const yamlStr = yaml.dump(index, { lineWidth: -1, noRefs: true, flowLevel: 3 });
        await vscode.workspace.fs.writeFile(vscode.Uri.file(indexPath), Buffer.from(yamlStr));
    }

    /** Set a single scalar field on an existing segment using text manipulation (no round-trip). */
    private async _patchIndexField(segmentId: string, field: string, value: string): Promise<void> {
        const indexPath = path.join(this._workspaceRoot, 'docs', 'arrows', 'index.yaml');
        const raw = fs.readFileSync(indexPath, 'utf8');
        const patched = patchSegmentField(raw, segmentId, field, value);
        await vscode.workspace.fs.writeFile(vscode.Uri.file(indexPath), Buffer.from(patched));
    }

    private _loadIndex(): ArrowIndex {
        return loadIndex(this._workspaceRoot);
    }

    private _indexEntry(segmentId: string): ArrowEntry | undefined {
        return this._loadIndex().arrows?.[segmentId];
    }

    private async _removeConnection(
        kind: 'blocks' | 'blockedBy' | 'children' | 'parent',
        segmentId: string,
        target: string,
    ): Promise<void> {
        if (kind === 'blocks') {
            const entry = this._indexEntry(segmentId);
            const next = (entry?.blocks ?? []).filter(b => b !== target);
            await this._updateIndexEntry(segmentId, { blocks: next.length ? next : undefined });
        } else if (kind === 'blockedBy') {
            // segmentId is blocked by target → remove segmentId from target.blocks[]
            const entry = this._indexEntry(target);
            const next = (entry?.blocks ?? []).filter(b => b !== segmentId);
            await this._updateIndexEntry(target, { blocks: next.length ? next : undefined });
        } else if (kind === 'children') {
            const entry = this._indexEntry(segmentId);
            const next = (entry?.children ?? []).filter(c => c !== target);
            await this._updateIndexEntry(segmentId, { children: next.length ? next : undefined });
            const child = this._indexEntry(target);
            if (child?.parent === segmentId) {
                await this._updateIndexEntry(target, { parent: undefined });
            }
        } else if (kind === 'parent') {
            // clear segmentId from target.children[]
            const parentEntry = this._indexEntry(target);
            const next = (parentEntry?.children ?? []).filter(c => c !== segmentId);
            await this._updateIndexEntry(target, { children: next.length ? next : undefined });
            const entry = this._indexEntry(segmentId);
            if (entry?.parent === target) {
                await this._updateIndexEntry(segmentId, { parent: undefined });
            }
        }
    }

    private _buildSpecInfo(): Map<string, SpecInfo> {
        return buildSpecInfo(path.join(this._workspaceRoot, 'docs', 'intent'));
    }

    private _buildPayload(): GraphPayload {
        return buildGraphPayload(this._workspaceRoot);
    }

    // Debounce rapid file-system events (e.g. agent writing multiple files, mid-keystroke saves).
    // The 400 ms window lets a flurry of saves settle before we re-read disk.
    private _scheduleRefresh(): void {
        if (this._refreshTimer !== undefined) {
            clearTimeout(this._refreshTimer);
        }
        this._refreshTimer = setTimeout(() => {
            this._refreshTimer = undefined;
            this._postGraph();
        }, 400);
    }

    private _postGraph(): void {
        let payload: GraphPayload;
        try {
            payload = this._buildPayload();
        } catch {
            // Transient filesystem state (half-written file, missing dir).
            // Keep the webview unchanged until the next stable read.
            return;
        }
        void this._panel.webview.postMessage({ type: 'graph', payload });
    }

    // ── Lifecycle ───────────────────────────────────────────────────────────

    public dispose(): void {
        NavigatorPanel.currentPanel = undefined;
        if (this._refreshTimer !== undefined) {
            clearTimeout(this._refreshTimer);
            this._refreshTimer = undefined;
        }
        this._panel.dispose();
        for (const d of this._disposables) {
            d.dispose();
        }
        this._disposables.length = 0;
    }
}

// ── Serializer ────────────────────────────────────────────────────────────────

export class NavigatorPanelSerializer implements vscode.WebviewPanelSerializer {
    constructor(private readonly _extensionUri: vscode.Uri) {}

    async deserializeWebviewPanel(panel: vscode.WebviewPanel, _state: unknown): Promise<void> {
        const workspaceRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
        if (!workspaceRoot) {
            panel.dispose();
            return;
        }
        NavigatorPanel.revive(panel, this._extensionUri, workspaceRoot);
    }
}


// ── HTML builder ──────────────────────────────────────────────────────────────

function webviewOptions(
    extensionUri: vscode.Uri,
): vscode.WebviewOptions & vscode.WebviewPanelOptions {
    return {
        enableScripts: true,
        retainContextWhenHidden: true,
        localResourceRoots: [vscode.Uri.joinPath(extensionUri, 'media')],
    };
}

function buildHtml(extensionUri: vscode.Uri, webview: vscode.Webview): string {
    const scriptUri = webview.asWebviewUri(
        vscode.Uri.joinPath(extensionUri, 'media', 'navigator.js'),
    );
    return navigatorHtml({
        scriptSrc: scriptUri.toString(),
        nonce: crypto.randomBytes(16).toString('hex'),
    });
}
