// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs and @codemirror/merge.
import {MergeView} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const byte = (view, at) => encoder.encode(view.state.sliceDoc(0, at)).length;
const collapseUnchanged = {margin: 1, minSize: 1};

function snapshot(view) {
    const hidden = [];
    for (const set of view.state.facet(EditorView.decorations)) {
        if (typeof set !== 'function') set.between(0, view.state.doc.length, (from, to, decoration) => {
            if (decoration.spec.widget?.type === 'collapsed-unchanged-code') {
                hidden.push([byte(view, from), byte(view, to)]);
            }
        });
    }
    const rows = Array.from(view.contentDOM.querySelectorAll('.cm-line, .cm-collapsedLines'), node => [
        node.classList.contains('cm-line') ? 'line' : 'collapsed', byte(view, view.posAtDOM(node)),
    ]);
    return {hidden, rows};
}

globalThis.nativeSupport = [['LF', '\n', 0], ['CRLF', '\r\n', 1]].map(([name, separator, edited]) => {
    const raw = ['old text', 'new text'].map(change => [
        'lead 😀', 'next', 'before', change, 'after', 'tail one 🍋', 'tail two', 'tail three',
    ].join(separator));
    const pane = doc => ({doc, extensions: EditorState.lineSeparator.of(separator)});
    const merge = new MergeView({a: pane(raw[0]), b: pane(raw[1]), collapseUnchanged, parent: document.body});
    try {
        const views = [merge.a, merge.b];
        const target = views[edited], peer = views[1 - edited];
        const initial = views.map(snapshot);
        const from = target.state.doc.line(2).from;
        const to = target.state.doc.length;
        const insert = peer.state.sliceDoc(from);
        const changes = [byte(target, from), byte(target, to), insert];
        target.dispatch({changes: {from, to, insert}});
        if (merge.chunks.length !== 0) throw Error('expected the panes to match after the edit');
        const mapped = views.map(snapshot);
        const expansions = [0, changes[0]].map(at => {
            const widgets = target.contentDOM.querySelectorAll('.cm-collapsedLines');
            if (widgets.length !== 1 || byte(target, target.posAtDOM(widgets[0])) !== at) {
                throw Error(`expected only one collapse widget, at byte ${at}`);
            }
            widgets[0].click();
            return {at, panes: views.map(snapshot)};
        });
        return JSON.stringify({name, raw, edited, initial, changes, mapped, expansions});
    } finally {
        merge.destroy();
    }
});
