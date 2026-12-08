// The page's link to its host.
//
// VS Code provides `acquireVsCodeApi`. Every other host (IntelliJ's JCEF
// browser, Orca) defines `window.__lidPostMessage` before the bundle loads.
// Either way, the host answers by posting a `message` event to the window.

import type { HostToPage, LspMethod, PageToHost } from './protocol';

declare global {
    interface Window {
        acquireVsCodeApi?: () => { postMessage(message: unknown): void };
        __lidPostMessage?: (message: PageToHost) => void;
    }
}

function connect(): (message: PageToHost) => void {
    if (typeof window.acquireVsCodeApi === 'function') {
        const api = window.acquireVsCodeApi();
        return (message) => api.postMessage(message);
    }
    const post = window.__lidPostMessage;
    if (typeof post === 'function') {
        return (message) => post(message);
    }
    throw new Error('LID Navigator: no host bridge (acquireVsCodeApi or window.__lidPostMessage)');
}

const post = connect();

interface Pending {
    resolve(result: unknown): void;
    reject(error: Error): void;
}

const pending = new Map<number, Pending>();
let nextId = 1;

export interface HostEvents {
    graphChanged(): void;
    serverUnavailable(message: string): void;
}

let events: HostEvents | undefined;

/** Send `method` to the language server through the host. */
export function request<T>(method: LspMethod, params: unknown): Promise<T> {
    const id = nextId++;
    return new Promise<T>((resolve, reject) => {
        pending.set(id, { resolve: resolve as (result: unknown) => void, reject });
        post({ type: 'lsp', id, method, params });
    });
}

/** Ask the host to open `path` in an editor, at the 1-based `line` if given. */
export function openFile(path: string, line?: number): void {
    post(line === undefined ? { type: 'openFile', path } : { type: 'openFile', path, line });
}

/** Start listening for the host and tell it the page is ready. */
export function ready(handlers: HostEvents): void {
    events = handlers;
    window.addEventListener('message', (event: MessageEvent<HostToPage>) => receive(event.data));
    post({ type: 'ready' });
}

function receive(message: HostToPage | undefined): void {
    switch (message?.type) {
        case 'lspResult':
        case 'lspError': {
            const waiting = pending.get(message.id);
            if (!waiting) return;
            pending.delete(message.id);
            if (message.type === 'lspResult') waiting.resolve(message.result);
            else waiting.reject(new Error(message.message));
            return;
        }
        case 'graphChanged':
            events?.graphChanged();
            return;
        case 'serverUnavailable':
            // Nothing in flight will be answered.
            for (const [id, waiting] of pending) {
                pending.delete(id);
                waiting.reject(new Error(message.message));
            }
            events?.serverUnavailable(message.message);
            return;
        default:
            return;
    }
}
