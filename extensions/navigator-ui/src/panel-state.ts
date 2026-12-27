// What a user has open or typed in the side panel. A refresh rebuilds the
// panel's markup, so this is captured before the rebuild and restored after it.
//
// The status select and the spec markers are left out: they follow the graph,
// which is how an edit the server rejected is undone on screen.

type Field = HTMLInputElement | HTMLTextAreaElement;

const FIELD_IDS = ['new-spec-id', 'new-spec-text', 'edit-next', 'edit-drift'] as const;
type FieldId = (typeof FIELD_IDS)[number];

export interface PanelState {
    specListOpen: boolean;
    specListScroll: number;
    addSpecOpen: boolean;
    /** Text the user has changed, by field. */
    drafts: Partial<Record<FieldId, string>>;
    focus?: { id: FieldId; start: number | null; end: number | null };
    scroll: number;
}

export function capture(body: HTMLElement): PanelState {
    const list = specList(body);
    const state: PanelState = {
        specListOpen: !!list && isSpecListOpen(list),
        specListScroll: list?.scrollTop ?? 0,
        addSpecOpen: !!addSpecForm(body)?.classList.contains('open'),
        drafts: {},
        scroll: body.scrollTop,
    };
    for (const id of FIELD_IDS) {
        const f = field(body, id);
        if (!f) continue;
        if (f.value !== f.defaultValue) state.drafts[id] = f.value;
        if (f === body.ownerDocument.activeElement) {
            state.focus = { id, start: f.selectionStart, end: f.selectionEnd };
        }
    }
    return state;
}

/** Put `state` back into freshly built markup; whatever it no longer has is skipped. */
export function restore(body: HTMLElement, state: PanelState): void {
    setSpecListOpen(body, state.specListOpen);
    const list = specList(body);
    if (list) list.scrollTop = state.specListScroll;
    addSpecForm(body)?.classList.toggle('open', state.addSpecOpen);
    for (const id of FIELD_IDS) {
        const f = field(body, id);
        const draft = state.drafts[id];
        if (f && draft !== undefined) f.value = draft;
    }
    if (state.focus) {
        const f = field(body, state.focus.id);
        f?.focus({ preventScroll: true });
        f?.setSelectionRange(state.focus.start, state.focus.end);
    }
    body.scrollTop = state.scroll;
}

/**
 * Note that `text` was saved from the field `id`: unless the user has typed on,
 * it is no longer a draft, and the field follows the graph again.
 */
export function markSaved(body: HTMLElement, id: 'edit-next' | 'edit-drift', text: string): void {
    const f = field(body, id);
    if (f && f.value === text) f.defaultValue = text;
}

function setSpecListOpen(body: HTMLElement, open: boolean): void {
    const list = specList(body);
    const toggle = body.querySelector<HTMLElement>('.spec-toggle');
    if (!list || !toggle) return;
    list.style.display = open ? 'block' : 'none';
    toggle.textContent = `${open ? '▴' : '▾'} ${toggle.dataset['count'] ?? ''} items`;
}

export function toggleSpecList(body: HTMLElement): void {
    const list = specList(body);
    if (list) setSpecListOpen(body, !isSpecListOpen(list));
}

function isSpecListOpen(list: HTMLElement): boolean {
    return list.style.display !== 'none';
}

function specList(body: HTMLElement): HTMLElement | null {
    return body.querySelector<HTMLElement>('.spec-list');
}

function addSpecForm(body: HTMLElement): HTMLElement | null {
    return body.querySelector<HTMLElement>('#add-spec-form');
}

function field(body: HTMLElement, id: FieldId): Field | null {
    return body.querySelector<Field>(`#${id}`);
}
