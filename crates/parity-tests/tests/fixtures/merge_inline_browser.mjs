// Capture with capture_browser_fixture.mjs, package @codemirror/merge.
import {getChunks, getOriginalDoc, unifiedMergeView} from '@codemirror/merge';
import {Compartment} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

function byteOffsets(raw) {
    const offsets = new Map([[0, 0]]);
    let units = 0, bytes = 0;
    for (const scalar of raw.match(/\r\n|[\s\S]/gu) ?? []) {
        units += scalar === '\r\n' ? 1 : scalar.length;
        bytes += new TextEncoder().encode(scalar).length;
        offsets.set(units, bytes);
    }
    return pos => {
        if (!offsets.has(pos)) throw Error(`No UTF-8 boundary at ${pos}`);
        return offsets.get(pos);
    };
}

function snapshot(view, a, b) {
    const {state} = view;
    const original = getOriginalDoc(state);
    const aByte = byteOffsets(a), bByte = byteOffsets(b);
    const allLines = [], allDeleted = [], allChanged = [];
    const decos = state.facet(EditorView.decorations);
    for (const source of decos) {
        const set = typeof source === 'function' ? source(view) : source;
        set.between(0, state.doc.length, (from, to, value) => {
            const {spec} = value;
            if (spec.class === 'cm-inlineChangedLine') allLines.push(from);
            if (spec.class === 'cm-changedText') allChanged.push([from, to]);
            if (spec.widget?.constructor.name === 'InlineDeletion') allDeleted.push([from, spec.widget.text]);
        });
    }
    return getChunks(state).chunks.map(({fromA, fromB, endB, changes}) => {
        const lines = allLines.filter(pos => fromB <= pos && pos <= endB).map(bByte);
        if (!lines.length) return null;
        const changed = allChanged.filter(([from]) => fromB <= from && from <= endB)
            .map(([from, to]) => [bByte(from), bByte(to)]);
        const removed = changes.filter(change => change.fromA < change.toA).map(change => {
            const from = fromA + change.fromA, to = fromA + change.toA;
            const at = fromB + change.fromB;
            const text = original.sliceString(from, to);
            if (!allDeleted.some(([p, s]) => p === at && s === text)) throw Error('missing deletion widget');
            return [bByte(at), aByte(from), aByte(to)];
        });
        return {lines, changed, removed};
    });
}

function lines(count, value) {
    return Array.from({length: count}, (_, i) => `row ${i} ${value} common words follow`).join('\n');
}

const cases = [
    ['insertion only', 'keep punctuation here', 'keep new punctuation here'],
    ['short deletion', 'keep new punctuation here', 'keep punctuation here'],
    ['replacement at EOF', 'let value = old_name + amount;', 'let value = new_name + amount;'],
    ['UTF-16 count admits a short replacement', '😀 x', '😀 y'],
    ['strict deletion budget at equality', 'x 😀', 'x 🦊'],
    ['one chunk is inline, the other is a block', 'x\nkept across long bridge\nlong enough x',
        'y\nkept across long bridge\nlong enough y'],
    ['nine-line limit', lines(9, 'x'), lines(9, 'y')],
    ['ten lines stay a block', lines(10, 'x'), lines(10, 'y')],
    ['deleting a newline stays a block', 'aa \nbb words', 'aa bb words\nzz'],
    ['different line counts', 'start\nold line\nkeep', 'start\nnew line\ninserted\nkeep'],
    ['CRLF offsets', 'same\r\n😀 many x and common words\r\nend', 'same\r\n😀 many y and common words\r\nend'],
    ['no changes', 'same 😀', 'same 😀'],
];

globalThis.nativeSupport = cases.map(([name, a, b]) => {
    const compartment = new Compartment();
    const extension = allowInlineDiffs => unifiedMergeView({original: a, allowInlineDiffs});
    const view = new EditorView({doc: b, parent: document.body, extensions: compartment.of(extension(false))});
    try {
        if (snapshot(view, a, b).some(Boolean)) throw Error('inline diff enabled by default');
        view.dispatch({effects: compartment.reconfigure(extension(true))});
        return JSON.stringify({name, a, b, chunks: snapshot(view, a, b)});
    } finally {
        view.destroy();
    }
});
