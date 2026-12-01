// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs.
import {MergeView} from '@codemirror/merge';
import {Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const endings = ['\r\n', '\n', '\r\n', '\n', '\n', '\r\n', '\n'];
const lines = change => ['lead 😀', 'before', change, 'after', 'tail one 🍋', 'tail two', 'tail three', 'tail four'];
// The pin counts one unit per line break. Restore the same physical endings
// on both panes to convert its positions to native UTF-8 byte offsets.
const raw = parts => parts.map((part, i) => part + (i + 1 < parts.length ? endings[i] : '')).join('');
function byte(doc, pos) {
    return encoder.encode(raw(doc.slice(0, Math.min(pos, doc.length)).toJSON())).length;
}

function snapshot(pair) {
    return [pair.a, pair.b].map(view => {
        const state = view.state;
        const hidden = [];
        for (const set of state.facet(EditorView.decorations)) {
            if (typeof set !== 'function') set.between(0, state.doc.length, (from, to, deco) => {
                if (deco.spec.widget?.type === 'collapsed-unchanged-code') {
                    hidden.push([byte(state.doc, from), byte(state.doc, to)]);
                }
            });
        }
        return {hidden, widgets: view.dom.querySelectorAll('.cm-collapsedLines').length};
    });
}

const original = ['old text', 'new text'].map(lines);
globalThis.nativeSupport = [['a', true], ['b', true], ['a', false]].map(([edited, touch]) => {
    const panes = original.map(parts => ({doc: Text.of(parts)}));
    const pair = new MergeView({a: panes[0], b: panes[1],
        collapseUnchanged: {margin: 1, minSize: 1}, parent: document.body});
    try {
        const initial = snapshot(pair);
        const view = pair[edited], peer = pair[edited === 'a' ? 'b' : 'a'];
        const doc = view.state.doc;
        const prefix = peer.state.doc.line(5).to, changed = doc.line(7);
        const changes = [{from: 0, to: doc.line(5).to, insert: peer.state.doc.slice(0, prefix)}];
        const edits = [[0, byte(doc, doc.line(5).to), raw(changes[0].insert.toJSON())]];
        if (touch) {
            changes.push({from: changed.from, to: changed.to, insert: 'updated tail 🍊'});
            edits.push([byte(doc, changed.from), byte(doc, changed.to), 'updated tail 🍊']);
        }
        view.dispatch({changes});
        const after = snapshot(pair);
        const docs = [pair.a, pair.b].map(pane => raw(pane.state.doc.toJSON()));
        const chunks = pair.chunks.map(chunk => [
            byte(pair.a.state.doc, chunk.fromA), byte(pair.a.state.doc, chunk.toA),
            byte(pair.b.state.doc, chunk.fromB), byte(pair.b.state.doc, chunk.toB),
        ]);
        return JSON.stringify({edited, touch, raw: original.map(raw), edits, docs, initial, after, chunks});
    } finally {
        pair.destroy();
    }
});
