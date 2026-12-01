// Capture with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs and @codemirror/merge.
import {MergeView} from '@codemirror/merge';
import {EditorView} from '@codemirror/view';

function byteOffsets(raw) {
    const offsets = new Map([[0, 0]]);
    const encoder = new TextEncoder();
    let units = 0, bytes = 0;
    for (const scalar of raw.match(/\r\n|[\s\S]/gu) ?? []) {
        units += scalar === '\r\n' ? 1 : scalar.length;
        offsets.set(units, bytes += encoder.encode(scalar).length);
    }
    return position => {
        if (!offsets.has(position)) throw Error(`not a source boundary: ${position}`);
        return offsets.get(position);
    };
}

const cases = [
    ['enable after construction', 'same\nold', 'same\nnew', false, 0],
    ['reset equal collapse settings', 'keep\r\nold 🍊', 'keep\r\nnew 🍋', true, 0],
    ['unterminated opposite an empty last line', 'keep\r\nold 🍊', 'keep\r\nnew 🍋\r\n', true, 0],
    ['a completely empty pane', '', 'new', true, 0],
    ['a real unchanged suffix', 'same\nold\nkeep\nlast', 'same\nnew\nkeep\nlast', true, 0],
    ['positive margin', 'one\r\ntwo\r\nold 🍊', 'one\r\ntwo\r\nnew 🍋', true, 1],
];

globalThis.nativeSupport = cases.map(([name, a, b, installed, margin]) => {
    const collapse = {margin, minSize: 1};
    const pair = new MergeView({a: {doc: a}, b: {doc: b}, parent: document.body,
        collapseUnchanged: installed ? collapse : undefined});
    const snapshot = raw => [pair.a, pair.b].map(({state}, i) => {
        const byte = byteOffsets(raw[i]);
        const hidden = [];
        for (const set of state.facet(EditorView.decorations)) {
            if (typeof set !== 'function') set.between(0, state.doc.length, (from, to, deco) => {
                if (deco.spec.widget?.type === 'collapsed-unchanged-code') hidden.push([byte(from), byte(to)]);
            });
        }
        return hidden;
    });
    try {
        const before = snapshot([a, b]);
        const chunks = pair.chunks;
        pair.reconfigure({collapseUnchanged: collapse});
        if (pair.chunks !== chunks) throw Error(`${name}: reset rebuilt chunks`);
        const reset = snapshot([a, b]);
        const from = pair.b.state.doc.toString().indexOf('new');
        const byte = byteOffsets(b);
        const edit = [byte(from), byte(from + 3), 'fresh'];
        pair.b.dispatch({changes: {from, to: from + 3, insert: edit[2]}});
        const editor = b.slice(0, b.indexOf('new')) + edit[2] + b.slice(b.indexOf('new') + 3);
        const after = snapshot([a, editor]);
        return JSON.stringify({name, a, b, installed, collapse, before, reset, edit, editor, after});
    } finally {
        pair.destroy();
    }
});
