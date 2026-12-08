import { NAVIGATOR_LSP_METHODS, navigatorShell, supportsNavigator } from './navigator-shell';

describe('navigatorShell', () => {
    test('locks scripts to the nonce and loads only the bundle', () => {
        const html = navigatorShell({ scriptSrc: 'vscode-resource://x/navigator.js', nonce: 'abc123', root: 'file:///repo' });
        expect(html).toContain(
            `content="default-src 'none'; script-src 'nonce-abc123'; style-src 'unsafe-inline';"`,
        );
        expect(html).toContain('<script nonce="abc123" src="vscode-resource://x/navigator.js"></script>');
        expect(html.match(/<script/g)).toHaveLength(1);
        expect(html.startsWith('<!DOCTYPE html>')).toBe(true);
    });

    test('puts the project root on the body, escaped', () => {
        const html = navigatorShell({ scriptSrc: 'n.js', nonce: 'n', root: 'file:///a%20b/"x"&<y>' });
        expect(html).toContain('<body data-root="file:///a%20b/&quot;x&quot;&amp;&lt;y&gt;">');
    });
});

describe('supportsNavigator', () => {
    test('requires experimental.lidNavigator.version 1', () => {
        expect(supportsNavigator({ capabilities: { experimental: { lidNavigator: { version: 1 } } } })).toBe(true);
        expect(supportsNavigator({ capabilities: { experimental: { lidNavigator: { version: 2 } } } })).toBe(false);
        expect(supportsNavigator({ capabilities: { experimental: { other: true } } })).toBe(false);
        expect(supportsNavigator({ capabilities: {} })).toBe(false);
        expect(supportsNavigator(undefined)).toBe(false);
    });
});

test('the page may send only lid/graph and workspace/executeCommand', () => {
    expect([...NAVIGATOR_LSP_METHODS].sort()).toEqual(['lid/graph', 'workspace/executeCommand']);
});
