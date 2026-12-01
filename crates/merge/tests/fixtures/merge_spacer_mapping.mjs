// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs.
import {MergeView} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const byte = (state, at) => encoder.encode(state.sliceDoc(0, at)).length;

function snapshot({state}) {
    const spacers = [];
    for (const source of state.facet(EditorView.decorations)) {
        if (typeof source === 'function') continue;
        source.between(0, state.doc.length, (from, _to, {spec}) => {
            if (spec.widget?.constructor.name === 'Spacer' && spec.widget.height > 0) {
                spacers.push([byte(state, from), spec.widget.height, spec.side > 0]);
            }
        });
    }
    return {doc: state.sliceDoc(), spacers};
}

const examples = [
    ['insert at start, before a line, and after EOF', 0, '\n', ({anchor, end}) => [
        [[0, 0, 'lead 🍋\n'], [anchor, anchor, 'between 🍋\n'], [end, end, ' 🫐']],
    ]],
    ['track the break before the anchor, not the text after it', 1, '\r\n', ({anchor}) => [
        [[anchor, anchor + 6, 'next']],
        [[anchor - 1, anchor, '']],
    ]],
    ['keep a bottom spacer after replacing the last scalar', 0, '\r\n', ({end}) => [
        [[end - 2, end, '🍋\r\n']],
    ]],
    ['restore text without resurrecting the dropped spacer', 1, '\n', ({anchor}) => [
        [[anchor - 1, anchor, '']],
        [[anchor - 1, anchor - 1, '\n']],
    ]],
];

globalThis.nativeSupport = examples.map(([name, edited, separator, edits]) => {
    const short = ['head 😀', 'old', 'common 🍋', 'end 😀'].join(separator);
    const long = ['head 😀', 'new', 'extra', 'common 🍋', 'end 😀'].join(separator);
    const docs = (edited === 0 ? [short, long] : [long, short]).map(doc => ({
        doc, extensions: EditorState.lineSeparator.of(separator),
    }));
    const pair = new MergeView({a: docs[0], b: docs[1], parent: document.body});
    const views = [pair.a, pair.b];
    const target = views[edited];
    try {
        // Deterministic metrics: the shorter pane needs a header, interior,
        // and bottom spacer. Read the state before scheduled remeasurement.
        for (const [i, view] of views.entries()) {
            Object.defineProperties(view, {
                documentTop: {value: i === edited ? 0 : 6},
                contentHeight: {value: i === edited ? 80 : 140},
                viewport: {value: {from: 0, to: view.state.doc.length}},
                lineBlockAt: {value: at => ({top: (view.state.doc.lineAt(at).number - 1) * 20})},
            });
        }
        pair.measure();
        const initial = views.map(snapshot);
        if (initial[edited].spacers.length !== 3) throw Error(`expected three spacers: ${name}`);
        const doc = target.state.doc;
        const anchor = doc.line(3).from;
        const steps = edits({anchor, end: doc.length}).map(specs => {
            const state = target.state;
            const changes = specs.map(([from, to, insert]) => [byte(state, from), byte(state, to), insert]);
            target.dispatch({changes: specs.map(([from, to, insert]) => ({from, to, insert}))});
            return {changes, panes: views.map(snapshot)};
        });
        return JSON.stringify({name, edited, initial, steps});
    } finally {
        pair.destroy();
    }
});
