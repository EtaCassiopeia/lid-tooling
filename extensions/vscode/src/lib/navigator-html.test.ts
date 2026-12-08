import { navigatorHtml } from './navigator-html';

describe('navigatorHtml', () => {
    test('with a nonce it locks scripts to that nonce', () => {
        const html = navigatorHtml({ scriptSrc: 'vscode-resource://x/navigator.js', nonce: 'abc123' });
        expect(html).toContain(
            `content="default-src 'none'; script-src 'nonce-abc123'; style-src 'unsafe-inline';"`,
        );
        expect(html).toContain('<script nonce="abc123" src="vscode-resource://x/navigator.js"></script>');
        expect(html).toContain('<body>');
    });

    test('without a nonce it emits a plain script tag and no CSP', () => {
        const html = navigatorHtml({ scriptSrc: 'navigator.js' });
        expect(html).not.toContain('Content-Security-Policy');
        expect(html).toContain('<script src="navigator.js"></script>');
        expect(html).not.toContain('nonce');
    });

    test('read-only marks the body so the edit controls are hidden', () => {
        const html = navigatorHtml({ scriptSrc: 'navigator.js', readOnly: true });
        expect(html).toContain('<body class="read-only">');
        expect(html).toContain('body.read-only #btn-edit');
        expect(html).toContain('body.read-only #btn-add-seg');
    });

    test('keeps the elements the webview script looks up', () => {
        const html = navigatorHtml({ scriptSrc: 'navigator.js' });
        for (const id of ['cy', 'panel', 'panel-body', 'btn-fit', 'btn-edit', 'btn-add-seg', 'empty', 'ctxmenu', 'add-seg-overlay']) {
            expect(html).toContain(`id="${id}"`);
        }
        expect(html.startsWith('<!DOCTYPE html>')).toBe(true);
        expect(html.trimEnd().endsWith('</html>')).toBe(true);
    });
});
