// Status bar text for `lid/checkSummary`, the result of the server's last
// full check. Pure, so it is tested without VS Code. The IntelliJ plugin
// formats the same strings (`CheckSummary.kt`); keep the two in step.

export interface FileSummary {
    uri: string;
    errors: number;
    warnings: number;
    infos: number;
}

export interface CheckSummary {
    status: 'checked' | 'loadError' | 'noProject';
    errors: number;
    warnings: number;
    infos: number;
    /** The load error's text, for `loadError` only. */
    message?: string;
    files: FileSummary[];
}

/** A codicon name for the text's prefix, or none. */
export type SummaryIcon = 'check' | 'error' | 'warning' | 'info' | undefined;

export interface SummaryText {
    text: string;
    tooltip: string;
    icon: SummaryIcon;
}

function plural(n: number, word: string): string {
    return `${n} ${word}${n === 1 ? '' : 's'}`;
}

/** `2 errors, 1 warning`: the non-zero counts, errors first. */
export function countsText(c: { errors: number; warnings: number; infos: number }): string {
    const parts: string[] = [];
    if (c.errors > 0) parts.push(plural(c.errors, 'error'));
    if (c.warnings > 0) parts.push(plural(c.warnings, 'warning'));
    if (c.infos > 0) parts.push(plural(c.infos, 'info'));
    return parts.join(', ');
}

export function formatSummary(s: CheckSummary): SummaryText {
    switch (s.status) {
        case 'noProject':
            return { text: 'LID', tooltip: 'No docs/arrows/index.yaml found', icon: undefined };
        case 'loadError':
            return { text: 'LID: load error', tooltip: s.message ?? 'The LID project failed to load', icon: 'error' };
        case 'checked': {
            const counts = countsText(s);
            if (counts === '') {
                return { text: 'LID ✓', tooltip: 'lidc check: no findings.', icon: 'check' };
            }
            const icon: SummaryIcon = s.errors > 0 ? 'error' : s.warnings > 0 ? 'warning' : 'info';
            return {
                text: `LID: ${counts}`,
                tooltip: `lidc check: ${counts} in ${plural(s.files.length, 'file')}. Click to open Problems.`,
                icon,
            };
        }
    }
}

/** The status bar text with its codicon: `LID ✓` shows as `$(check) LID`. */
export function statusBarText(t: SummaryText): string {
    if (t.icon === 'check') return '$(check) LID';
    return t.icon === undefined ? t.text : `$(${t.icon}) ${t.text}`;
}
