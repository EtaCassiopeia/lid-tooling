// The navigator's link to whatever hosts it. In VS Code that is the webview
// message channel; in Orca it is the plugin's own worker, reached through
// window.orca.plugin. The page itself only sees postMessage / onMessage.

/** Anything the host sends to the page: `graph`, `notice`, `mutationOk`, `mutationError`. */
export interface HostMessage {
    type: string;
    payload?: unknown;
    message?: string;
}

export interface NavigatorHost {
    /** True when the host cannot edit index.yaml or spec files for the page. */
    readonly readOnly: boolean;
    postMessage(message: { type: string } & Record<string, unknown>): void;
    onMessage(listener: (message: HostMessage) => void): void;
}

interface OrcaPluginApi {
    request(name: string, input: unknown): Promise<unknown>;
    on(event: string, handler: (payload: unknown) => void): unknown;
}

export interface HostGlobals {
    acquireVsCodeApi?: () => { postMessage(data: unknown): void };
    orca?: { plugin: OrcaPluginApi };
    addEventListener(type: 'message', listener: (event: { data: HostMessage }) => void): void;
}

export function connectHost(globals: HostGlobals = globalThis as unknown as HostGlobals): NavigatorHost {
    if (typeof globals.acquireVsCodeApi === 'function') {
        const api = globals.acquireVsCodeApi();
        return {
            readOnly: false,
            postMessage: (message) => api.postMessage(message),
            onMessage: (listener) => globals.addEventListener('message', (event) => listener(event.data)),
        };
    }
    if (globals.orca?.plugin) {
        return orcaHost(globals.orca.plugin);
    }
    throw new Error('LID navigator: neither VS Code nor Orca is hosting this page');
}

// Messages the Orca worker answers. Everything else edits files, which the
// Orca plugin does not do, so it is dropped here rather than sent and refused.
const ORCA_REQUESTS = new Set(['open', 'openFile']);

function orcaHost(plugin: OrcaPluginApi): NavigatorHost {
    let deliver: (message: HostMessage) => void = () => undefined;
    const reason = (error: unknown): string => (error instanceof Error ? error.message : String(error));

    return {
        readOnly: true,
        postMessage: (message) => {
            if (!ORCA_REQUESTS.has(message.type)) return;
            plugin.request('navigator.open', message).catch((error: unknown) => {
                deliver({ type: 'mutationError', message: reason(error) });
            });
        },
        onMessage: (listener) => {
            deliver = listener;
            // The worker only says that something changed: a graph can be larger than
            // what Orca lets a worker post, so the page asks for it again.
            const pull = (): void => {
                plugin.request('navigator.state', {}).then(
                    (state) => listener(state as HostMessage),
                    (error: unknown) => listener({ type: 'notice', message: `LID: ${reason(error)}` }),
                );
            };
            plugin.on('navigator.changed', pull);
            pull();
        },
    };
}
