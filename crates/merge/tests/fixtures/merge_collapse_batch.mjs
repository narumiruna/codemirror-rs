// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs.
import {MergeView} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const byte = (state, at) => encoder.encode(state.sliceDoc(0, at)).length;
const collapse = {margin: 1, minSize: 1};

globalThis.nativeSupport = [
    ['drop mapped point in A', 'a', '\n', {removeBefore: true}],
    ['drop mapped point in B with CRLF', 'b', '\r\n', {removeBefore: true}],
    ['insert at mapped point without deleting before it', 'b', '\r\n', {}],
    ['widen a point before replacing adjacent text in B with CRLF', 'b', '\r\n', {removeBefore: true, widenPoint: true}],
    ['widen a point before replacing adjacent text in A', 'a', '\n', {removeBefore: true, widenPoint: true}],
    ['prune widened range against a final chunk', 'b', '\r\n', {removeBefore: true, widenPoint: true, keepChunk: true}],
].map(([name, edited, separator, {removeBefore, widenPoint, keepChunk = false}]) => {
    const docs = ['old', 'new'].map(word =>
        ['lead 😀', 'preamble', 'before', word, 'keep 🍋', ...(widenPoint ? [''] : ['tail', 'last'])].join(separator));
    const [a, b] = docs.map(doc => ({doc, extensions: EditorState.lineSeparator.of(separator)}));
    const pair = new MergeView({a, b, collapseUnchanged: collapse, parent: document.body});
    const view = pair[edited];
    const peer = pair[edited === 'a' ? 'b' : 'a'];
    const hidden = state => state.facet(EditorView.decorations).flatMap(set => {
        const ranges = [];
        if (typeof set !== 'function') set.between(0, state.doc.length, (from, to, deco) => {
            if (deco.spec.widget?.type === 'collapsed-unchanged-code') {
                ranges.push([byte(state, from), byte(state, to)]);
            }
        });
        return ranges;
    });
    const snapshot = () => [pair.a, pair.b].map(({state}) => ({doc: state.sliceDoc(), hidden: hidden(state)}));
    const changes = [];
    function prepare(state, edits) {
        changes.push(edits.map(({from, to, insert}) => [byte(state, from), byte(state, to), insert]));
        return state.update({changes: edits});
    }
    try {
        const initial = snapshot();
        const start = view.state.doc.line(6).from;
        const first = prepare(view.state, [{from: start, to: view.state.doc.length, insert: widenPoint ? 'temp 🍍' : ''}]);
        const from = byte(first.state, start), to = byte(first.state, first.state.doc.length);
        if (!hidden(first.state).some(([low, high]) => low === from && high === to)) {
            throw Error('first transaction must map the replacement to the edited suffix');
        }
        const changed = first.state.doc.line(4);
        const restore = first.state.doc.line(removeBefore ? 5 : 6).from;
        const edits = [{from: restore, to: first.state.doc.length, insert: peer.state.sliceDoc(restore)}];
        if (!keepChunk) edits.unshift({from: changed.from, to: changed.to, insert: peer.state.doc.line(4).text});
        const second = prepare(first.state, edits);
        view.dispatch([first, second]);
        const chunks = pair.chunks.length;
        if (chunks !== Number(keepChunk)) throw Error('unexpected number of final chunks');
        return JSON.stringify({name, edited, collapse, changes, initial, chunks, final: snapshot()});
    } finally {
        pair.destroy();
    }
});
