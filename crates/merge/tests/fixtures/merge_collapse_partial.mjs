// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs.
import {MergeView} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const byte = (state, pos) => encoder.encode(state.sliceDoc(0, pos)).length;
const collapse = {margin: 1, minSize: 1};

function hidden(state) {
    const ranges = [];
    for (const set of state.facet(EditorView.decorations)) {
        if (typeof set === 'function') continue;
        set.between(0, state.doc.length, (from, to, deco) => {
            if (deco.spec.widget?.type === 'collapsed-unchanged-code') ranges.push([from, to]);
        });
    }
    return ranges;
}

globalThis.nativeSupport = [
    ['expand a partial range at the end of a line', 'b', '\n', 'b', '', 'expand'],
    ['expand a partial range inside a line in A', 'a', '\r\n', '😀', 'ase 🍋', 'expand'],
    ['prune a partial range inside a line in B', 'b', '\r\n', '😀', 'ase 🍋', 'prune'],
].map(([name, edited, separator, prefix, rest, action]) => {
    const [a, b] = ['old', 'new'].map(word => ({
        doc: [prefix + 'efore', word, 'context', prefix + rest, 'last é'].join(separator),
        extensions: EditorState.lineSeparator.of(separator),
    }));
    const pair = new MergeView({a, b, collapseUnchanged: collapse, parent: document.body});
    const view = pair[edited];
    function snapshot() {
        const panes = [pair.a, pair.b].map(({state}) => ({
            doc: state.sliceDoc(),
            hidden: hidden(state).map(range => range.map(pos => byte(state, pos))),
        }));
        const chunkRanges = pair.chunks.map(({fromA, toA, fromB, toB}) =>
            [[pair.a.state, fromA, toA], [pair.b.state, fromB, toB]].flatMap(([state, from, to]) =>
                [byte(state, from), byte(state, Math.min(to, state.doc.length))]));
        return {panes, chunkRanges};
    }
    function edit(from, to, insert) {
        const changes = [byte(view.state, from), byte(view.state, to), insert];
        view.dispatch({changes: {from, to, insert}});
        return {changes, snapshot: snapshot()};
    }
    try {
        const initial = snapshot();
        const steps = [edit(prefix.length, view.state.doc.line(4).from + prefix.length, '')];
        const from = prefix.length;
        const current = hidden(view.state);
        if (current.length !== 1 || current[0][0] !== from || current[0][1] !== view.state.doc.length ||
            view.state.doc.lineAt(from).from === from) throw Error(`${name}: expected one partial range`);
        if (action === 'expand') {
            const expand = byte(view.state, from);
            const widget = view.dom.querySelector('.cm-collapsedLines');
            if (!widget || view.posAtDOM(widget) !== from) throw Error(`${name}: expected the mapped widget`);
            widget.click();
            steps.push({expand, snapshot: snapshot()});
        } else {
            const last = view.state.doc.line(2);
            steps.push(edit(last.from, last.to, 'different 🍍'));
        }
        if (hidden(view.state).length !== 0) throw Error(`${name}: expected the range to be removed`);
        return JSON.stringify({name, edited, collapse, initial, steps});
    } finally {
        pair.destroy();
    }
});
