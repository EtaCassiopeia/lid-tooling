import { test } from 'node:test';
import assert from 'node:assert/strict';

import { JSDOM } from 'jsdom';

import { capture, markSaved, restore, toggleSpecList } from './panel-state.ts';

/** The parts of openPanel's edit-mode markup that hold state. */
function editMarkup(next = '', drift = ''): string {
    return `
        <button class="spec-toggle" data-count="4">▾ 4 items</button>
        <div class="spec-list" style="display:none"></div>
        <button id="btn-add-spec"></button>
        <div class="add-spec-form" id="add-spec-form">
          <input id="new-spec-id"><input id="new-spec-text">
        </div>
        <textarea id="edit-next">${next}</textarea>
        <textarea id="edit-drift">${drift}</textarea>`;
}

const VIEW_MARKUP = '<span class="badge">MAPPED</span>';

function panel(html: string): HTMLElement {
    const { document } = new JSDOM(`<div id="panel-body">${html}</div>`).window;
    return document.getElementById('panel-body')!;
}

function rebuild(body: HTMLElement, html: string): void {
    const state = capture(body);
    body.innerHTML = html;
    body.scrollTop = 0; // a browser clamps it to the new content; jsdom has no layout
    restore(body, state);
}

function el<T extends HTMLElement = HTMLTextAreaElement>(body: HTMLElement, css: string): T {
    const found = body.querySelector<T>(css);
    assert.ok(found, `${css} is in the panel`);
    return found;
}

const formOpen = (body: HTMLElement) => el(body, '#add-spec-form').classList.contains('open');

test('an open form, its text, the focus and the selection survive a rebuild', () => {
    const body = panel(editMarkup());
    el(body, '#add-spec-form').classList.add('open');
    el(body, '#new-spec-id').value = 'AUTH-005';
    el(body, '#new-spec-text').value = 'The system shall log logins.';
    el(body, '#new-spec-text').focus();
    el(body, '#new-spec-text').setSelectionRange(4, 10);

    rebuild(body, editMarkup());

    assert.equal(formOpen(body), true);
    assert.equal(el(body, '#new-spec-id').value, 'AUTH-005');
    const text = el(body, '#new-spec-text');
    assert.equal(text.value, 'The system shall log logins.');
    assert.equal(body.ownerDocument.activeElement, text);
    assert.deepEqual([text.selectionStart, text.selectionEnd], [4, 10]);
});

test('an expanded spec list and the scroll positions survive a rebuild', () => {
    const body = panel(editMarkup());
    toggleSpecList(body);
    el(body, '.spec-list').scrollTop = 30;
    body.scrollTop = 50;

    rebuild(body, editMarkup().replaceAll('4', '5'));

    assert.equal(el(body, '.spec-list').style.display, 'block');
    assert.equal(el(body, '.spec-toggle').textContent, '▴ 5 items');
    assert.equal(el(body, '.spec-list').scrollTop, 30);
    assert.equal(body.scrollTop, 50);
});

test('what was closed or untouched stays closed and unfocused', () => {
    const body = panel(editMarkup());
    rebuild(body, editMarkup());
    assert.equal(formOpen(body), false);
    assert.equal(el(body, '.spec-list').style.display, 'none');
    assert.equal(el(body, '.spec-toggle').textContent, '▾ 4 items');
    assert.equal(body.ownerDocument.activeElement, body.ownerDocument.body);
});

test('an edited field keeps its text and an untouched one takes the new value', () => {
    const body = panel(editMarkup('old next', 'old drift'));
    el(body, '#edit-next').value = 'my next';

    rebuild(body, editMarkup('disk next', 'disk drift'));
    assert.equal(el(body, '#edit-next').value, 'my next');
    assert.equal(el(body, '#edit-drift').value, 'disk drift');

    // Still a draft at the next refresh.
    rebuild(body, editMarkup('disk next 2', 'disk drift 2'));
    assert.equal(el(body, '#edit-next').value, 'my next');
    assert.equal(el(body, '#edit-drift').value, 'disk drift 2');
});

test('a field the user emptied stays empty', () => {
    const body = panel(editMarkup('old next'));
    el(body, '#edit-next').value = '';
    rebuild(body, editMarkup('disk next'));
    assert.equal(el(body, '#edit-next').value, '');
});

test('saved text follows the graph again, before or after the refresh that shows it', () => {
    const body = panel(editMarkup('old'));
    el(body, '#edit-next').value = 'mine';
    markSaved(body, 'edit-next', 'mine');
    rebuild(body, editMarkup('mine'));
    assert.equal(el(body, '#edit-next').value, 'mine');
    rebuild(body, editMarkup('disk'));
    assert.equal(el(body, '#edit-next').value, 'disk');

    el(body, '#edit-next').value = 'mine again';
    rebuild(body, editMarkup('mine again'));
    markSaved(body, 'edit-next', 'mine again');
    rebuild(body, editMarkup('disk 2'));
    assert.equal(el(body, '#edit-next').value, 'disk 2');
});

test('text typed after pressing Save is still a draft', () => {
    const body = panel(editMarkup('old'));
    el(body, '#edit-next').value = 'mine, continued';
    markSaved(body, 'edit-next', 'mine');
    rebuild(body, editMarkup('mine'));
    assert.equal(el(body, '#edit-next').value, 'mine, continued');
});

test('markup without a spec list, form or fields restores without an error', () => {
    const body = panel(VIEW_MARKUP);
    rebuild(body, VIEW_MARKUP);
    assert.equal(body.innerHTML, VIEW_MARKUP);

    const edited = panel(editMarkup());
    el(edited, '#add-spec-form').classList.add('open');
    el(edited, '#new-spec-id').value = 'AUTH-005';
    el(edited, '#new-spec-id').focus();
    toggleSpecList(edited);
    rebuild(edited, VIEW_MARKUP);
    assert.equal(edited.innerHTML, VIEW_MARKUP);
});
