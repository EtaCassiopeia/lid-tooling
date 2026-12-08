import { connectHost, type HostGlobals, type HostMessage } from './host';

function flush(): Promise<void> {
    return new Promise((resolve) => setImmediate(resolve));
}

describe('connectHost in VS Code', () => {
    test('posts through acquireVsCodeApi and listens for window messages', () => {
        const posted: unknown[] = [];
        let listener: ((event: { data: HostMessage }) => void) | undefined;
        const globals: HostGlobals = {
            acquireVsCodeApi: () => ({ postMessage: (data: unknown) => { posted.push(data); } }),
            addEventListener: (type, cb) => { if (type === 'message') listener = cb; },
        };
        const host = connectHost(globals);
        expect(host.readOnly).toBe(false);

        host.postMessage({ type: 'open', segmentId: 'auth' });
        expect(posted).toEqual([{ type: 'open', segmentId: 'auth' }]);

        const seen: HostMessage[] = [];
        host.onMessage((m) => seen.push(m));
        listener!({ data: { type: 'mutationOk', message: 'Done' } });
        expect(seen).toEqual([{ type: 'mutationOk', message: 'Done' }]);
    });
});

describe('connectHost in Orca', () => {
    function orca(answers: Record<string, unknown>) {
        const requests: Array<[string, unknown]> = [];
        const handlers: Record<string, (payload: unknown) => void> = {};
        const globals: HostGlobals = {
            orca: {
                plugin: {
                    request: (name, input) => {
                        requests.push([name, input]);
                        const answer = answers[name];
                        return answer instanceof Error ? Promise.reject(answer) : Promise.resolve(answer);
                    },
                    on: (event, handler) => { handlers[event] = handler; },
                },
            },
            addEventListener: () => { throw new Error('window messages are not used in Orca'); },
        };
        return { globals, requests, handlers };
    }

    test('is read-only, pulls the graph once and pulls again when the worker says it changed', async () => {
        const graph = { type: 'graph', payload: { nodes: [], edges: [], clusters: {} } };
        const answers: Record<string, unknown> = { 'navigator.state': graph };
        const { globals, requests, handlers } = orca(answers);
        const host = connectHost(globals);
        expect(host.readOnly).toBe(true);

        const seen: HostMessage[] = [];
        host.onMessage((m) => seen.push(m));
        await flush();
        expect(requests).toEqual([['navigator.state', {}]]);
        expect(seen).toEqual([graph]);

        answers['navigator.state'] = { type: 'notice', message: 'Not a LID project' };
        handlers['navigator.changed']!({ type: 'refresh' });
        await flush();
        expect(requests).toEqual([['navigator.state', {}], ['navigator.state', {}]]);
        expect(seen[1]).toEqual({ type: 'notice', message: 'Not a LID project' });
    });

    test('forwards open requests to the worker and drops mutations', async () => {
        const { globals, requests } = orca({ 'navigator.state': { type: 'notice', message: 'x' }, 'navigator.open': null });
        const host = connectHost(globals);
        host.postMessage({ type: 'openFile', path: '/repo/docs/a.md', line: 3 });
        host.postMessage({ type: 'open', segmentId: 'auth' });
        host.postMessage({ type: 'addSegment', segmentId: 'x' });
        await flush();
        expect(requests).toEqual([
            ['navigator.open', { type: 'openFile', path: '/repo/docs/a.md', line: 3 }],
            ['navigator.open', { type: 'open', segmentId: 'auth' }],
        ]);
    });

    test('a failed request surfaces as a notice instead of vanishing', async () => {
        const { globals } = orca({ 'navigator.state': new Error('worker unavailable'), 'navigator.open': new Error('no such file') });
        const host = connectHost(globals);
        const seen: HostMessage[] = [];
        host.onMessage((m) => seen.push(m));
        await flush();
        expect(seen).toEqual([{ type: 'notice', message: 'LID: worker unavailable' }]);

        host.postMessage({ type: 'open', segmentId: 'auth' });
        await flush();
        expect(seen[1]).toEqual({ type: 'mutationError', message: 'no such file' });
    });
});

test('connectHost fails loudly outside both hosts', () => {
    expect(() => connectHost({ addEventListener: () => undefined })).toThrow(/neither VS Code nor Orca/);
});
