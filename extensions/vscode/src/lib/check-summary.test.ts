import { CheckSummary, formatSummary, statusBarText } from './check-summary';

function summary(over: Partial<CheckSummary>): CheckSummary {
    return { status: 'checked', errors: 0, warnings: 0, infos: 0, files: [], ...over };
}

function file(n: number) {
    return Array.from({ length: n }, (_, i) => ({ uri: `file:///f${i}`, errors: 0, warnings: 0, infos: 0 }));
}

describe('formatSummary', () => {
    test('a clean check is a check mark', () => {
        const t = formatSummary(summary({}));
        expect(t).toEqual({ text: 'LID ✓', tooltip: 'lidc check: no findings.', icon: 'check' });
        expect(statusBarText(t)).toBe('$(check) LID');
    });

    test('errors and warnings, errors first, with the file count', () => {
        const t = formatSummary(summary({ errors: 2, warnings: 2, files: file(3) }));
        expect(t.text).toBe('LID: 2 errors, 2 warnings');
        expect(t.tooltip).toBe('lidc check: 2 errors, 2 warnings in 3 files. Click to open Problems.');
        expect(statusBarText(t)).toBe('$(error) LID: 2 errors, 2 warnings');
    });

    test('one of each is singular', () => {
        const t = formatSummary(summary({ errors: 1, warnings: 1, infos: 1, files: file(1) }));
        expect(t.text).toBe('LID: 1 error, 1 warning, 1 info');
        expect(t.tooltip).toBe('lidc check: 1 error, 1 warning, 1 info in 1 file. Click to open Problems.');
    });

    test('warnings only show the warning icon', () => {
        const t = formatSummary(summary({ warnings: 3, files: file(2) }));
        expect(statusBarText(t)).toBe('$(warning) LID: 3 warnings');
    });

    test('infos only show the info icon', () => {
        const t = formatSummary(summary({ infos: 3, files: file(1) }));
        expect(statusBarText(t)).toBe('$(info) LID: 3 infos');
    });

    test('a load error carries its message', () => {
        const t = formatSummary(summary({ status: 'loadError', errors: 1, message: 'bad yaml', files: file(1) }));
        expect(t).toEqual({ text: 'LID: load error', tooltip: 'bad yaml', icon: 'error' });
        expect(statusBarText(t)).toBe('$(error) LID: load error');
    });

    test('no project is plain LID', () => {
        const t = formatSummary(summary({ status: 'noProject' }));
        expect(t).toEqual({ text: 'LID', tooltip: 'No docs/arrows/index.yaml found', icon: undefined });
        expect(statusBarText(t)).toBe('LID');
    });
});
