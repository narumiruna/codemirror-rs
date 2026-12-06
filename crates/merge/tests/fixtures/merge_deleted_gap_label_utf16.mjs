// node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archive-root> <chrome> @codemirror/merge crates/merge/tests/fixtures/merge_deleted_gap_label_utf16.mjs
import {getChunks, getOriginalDoc, originalDocChangeEffect, unifiedMergeView} from '@codemirror/merge';
import {Compartment, EditorState, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const prefix = ['near dog 🐈', 'gap '.repeat(270), 'steady one', 'steady two'];
const deleted = Array.from({length: 2005}, (_, i) => `old ${i} 🍏`);
const translations = ['\ud800 $ hidden 🐈', 'reveal $ rows \udc00'];
const key = '$ more lines';
const phrases = new Compartment();
const translate = label => EditorState.phrases.of({[key]: label});
const edit = {from: 5, to: 8, insert: 'lions 🦁\ud800'};
const view = new EditorView({doc: Text.of([...prefix, 'tail']), parent: document.body, extensions: [
    EditorState.lineSeparator.of('\r\n'), phrases.of(translate(translations[0])),
    unifiedMergeView({original: Text.of([...prefix, ...deleted, 'tail']), syntaxHighlightDeletions: false}),
]});
try {
    const steps = [];
    let previousChanges, previousWidget;
    function snapshot(action) {
        const state = view.state, a = getOriginalDoc(state), {chunks} = getChunks(state);
        const index = chunks.findIndex(ch => a.sliceString(ch.fromA, ch.fromA + 5) === 'old 0');
        const chunk = chunks[index];
        if (!chunk) throw Error(`missing deletion at ${action}`);
        const widget = [...view.contentDOM.querySelectorAll('.cm-deletedChunk')]
            .find(node => view.posAtDOM(node) === chunk.fromB);
        if (!widget) throw Error(`missing widget at ${action}`);
        const gap = widget.querySelector('.cm-collapsedLines');
        const same = chunk.changes === previousChanges;
        if (same !== (widget === previousWidget)) throw Error(`unexpected widget reuse at ${action}`);
        const {anchor, head} = state.selection.main;
        const hidden = a.lineAt(chunk.endA).number - a.lineAt(chunk.fromA).number - 1998;
        steps.push({action, index, anchors: [chunk.fromA, view.posAtDOM(widget)], same,
            selection: [anchor, head], label: gap ? units(gap.textContent) : null,
            liveLabel: units(state.phrase(key, hidden))});
        previousChanges = chunk.changes;
        previousWidget = widget;
        return gap;
    }
    snapshot('initial');
    view.dispatch({effects: phrases.reconfigure(translate(translations[1]))});
    snapshot('rephrase');
    view.dispatch({selection: {anchor: 11, head: 10}});
    snapshot('select');
    view.dispatch({changes: edit});
    snapshot('move draft');
    const originalEdit = EditorState.create({doc: getOriginalDoc(view.state)}).changes(edit);
    view.dispatch({effects: originalDocChangeEffect(view.state, originalEdit)});
    snapshot('move original');
    const draft = view.state.doc;
    view.dispatch({changes: {from: 0, to: draft.length, insert: draft}});
    snapshot('rebuild');
    view.dispatch({effects: phrases.reconfigure([])});
    const gap = snapshot('clear phrases');
    const before = view.state;
    gap.click();
    if (view.state !== before) throw Error('click changed editor state');
    snapshot('expand');
    globalThis.nativeSupport = [JSON.stringify({translations: translations.map(units),
        edit: [edit.from, edit.to, units(edit.insert)], steps})];
} finally {
    view.destroy();
}
