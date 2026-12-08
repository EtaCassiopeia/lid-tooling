// The VS Code side of the Navigator bridge that needs no VS Code API: the
// webview's HTML shell, the methods the page may send, and the capability
// check. The page itself is extensions/navigator-ui.

/** The only requests the page may send to the language server. */
export const NAVIGATOR_LSP_METHODS: ReadonlySet<string> = new Set(['lid/graph', 'workspace/executeCommand']);

/** The `lidNavigator` protocol version the bundled page speaks. */
export const NAVIGATOR_PROTOCOL_VERSION = 1;

export interface InitializeResultLike {
    capabilities: { experimental?: unknown };
}

/** True when the server advertises the Navigator protocol the page speaks. */
export function supportsNavigator(initializeResult: InitializeResultLike | undefined): boolean {
    const experimental = initializeResult?.capabilities.experimental as
        | { lidNavigator?: { version?: unknown } }
        | undefined;
    return experimental?.lidNavigator?.version === NAVIGATOR_PROTOCOL_VERSION;
}

function attr(s: string): string {
    return s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

export interface ShellOptions {
    /** Webview URL of media/navigator.js. */
    scriptSrc: string;
    /** Only scripts carrying this nonce may run. */
    nonce: string;
    /** File URI of the project root, passed by the page as `lid/graph`'s `root`. */
    root: string;
}

/** The page's shell: a nonce-locked CSP and the bundle, which renders the rest. */
export function navigatorShell(opts: ShellOptions): string {
    return `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <meta http-equiv="Content-Security-Policy"
        content="default-src 'none'; script-src 'nonce-${opts.nonce}'; style-src 'unsafe-inline';">
</head>
<body data-root="${attr(opts.root)}">
  <script nonce="${opts.nonce}" src="${attr(opts.scriptSrc)}"></script>
</body>
</html>`;
}
