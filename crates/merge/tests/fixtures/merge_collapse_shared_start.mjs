// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs.
import {MergeView} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const rows = [];
for (const [edited, separator] of [['a', '\n'], ['b', '\r\n']]) {
    const raw = ['old text', 'new text'].map(change =>
        ['lead 😀', 'before', change, 'after', 'tail 🍋'].join(separator));
    const panes = raw.map(doc => ({doc, extensions: EditorState.lineSeparator.of(separator)}));
    const pair = new MergeView({a: panes[0], b: panes[1],
        collapseUnchanged: {margin: 1, minSize: 1}, parent: document.body});
    const peer = edited === 'a' ? 'b' : 'a';
    const snapshot = () => [pair.a, pair.b].map(view => {
        const state = view.state;
        const byte = pos => encoder.encode(state.sliceDoc(0, pos)).length;
        const hidden = [];
        for (const set of state.facet(EditorView.decorations)) {
            if (typeof set !== 'function') set.between(0, state.doc.length, (from, to, deco) => {
                if (deco.spec.widget?.type === 'collapsed-unchanged-code') hidden.push([byte(from), byte(to)]);
            });
        }
        return {hidden, widgets: view.dom.querySelectorAll('.cm-collapsedLines').length};
    });
    try {
        const initial = snapshot();
        const view = pair[edited];
        view.dispatch({changes: {from: 0, to: view.state.doc.length, insert: pair[peer].state.sliceDoc()}});
        if (pair.chunks.length !== 0) throw Error('whole-document replacement did not make panes equal');
        const mapped = snapshot();
        const widget = view.dom.querySelector('.cm-collapsedLines');
        if (!widget || view.posAtDOM(widget) !== 0) throw Error('missing mapped widget at the shared start');
        widget.dispatchEvent(new MouseEvent('click', {bubbles: true}));
        const expanded = snapshot();
        rows.push(JSON.stringify({edited, raw, initial, mapped, expanded}));
    } finally {
        pair.destroy();
    }
}
globalThis.nativeSupport = rows;
