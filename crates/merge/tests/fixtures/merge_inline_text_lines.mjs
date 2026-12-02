// Capture with capture_browser_fixture.mjs and SHA-512-pinned @codemirror/merge.
import {getChunks, getOriginalDoc, unifiedMergeView} from '@codemirror/merge';
import {Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const cases = [
    ['delete content CR at a line end', ['keep 🐈 !\r', 'tail'], ['keep 🐈 !?', 'tail']],
    ['insert content CR at a line end', ['keep 🐈 !?', 'tail'], ['keep 🐈 !\r', 'tail']],
    ['content CR and LF inside one line', ['keep 🐈 !\r\n<tail>X'], ['keep 🐈 !?\n<tail>Y']],
    ['content CR counts toward the inline budget', ['X+\r', '+-Y'], ['A+\r', '+-B']],
    ['raw CRLF counts as one unit', 'X+\r\n+-Y', 'A+\r\n+-B'],
    ['raw CRLF preserves positions in both lines', 'X+ 🐈\r\n+-Y', 'A+ 🐈\r\n+-B'],
    ['deleted content LF still prevents inline display', ['keep 🐈 ![!\n?]. tail', 'keep'], ['keep 🐈 ![?]. tail', 'keep']],
    ['inserted content LF can display inline', ['keep 🐈 ![?]. tail', 'keep'], ['keep 🐈 ![!\n?]. tail', 'keep']],
];
const encoder = new TextEncoder();
const doc = input => Array.isArray(input) ? Text.of(input) : input;

function offsets(input) {
    const separator = Array.isArray(input) ? '\n' : '\r\n';
    const lines = Array.isArray(input) ? input : input.split(separator);
    const offsets = [0];
    let unit = 0, byte = 0;
    for (let i = 0; i < lines.length; i++) {
        if (i) offsets[++unit] = byte += separator.length;
        for (const ch of lines[i]) {
            unit += ch.length;
            offsets[unit] = byte += encoder.encode(ch).length;
        }
    }
    return at => {
        if (offsets[at] === undefined) throw Error(`Invalid UTF-16 scalar boundary: ${at}`);
        return offsets[at];
    };
}

function capture(view, a, b) {
    const A = offsets(a), B = offsets(b);
    const {chunks} = getChunks(view.state);
    const original = getOriginalDoc(view.state);
    if (chunks.length !== 1) throw Error('expected one chunk');
    const [{fromA, toA, fromB, toB, changes}] = chunks;
    const spans = changes.map(ch => [ch.fromA + fromA, ch.toA + fromA, ch.fromB + fromB, ch.toB + fromB]);
    const lines = [...view.contentDOM.querySelectorAll('.cm-inlineChangedLine')];
    let inline = null;
    if (lines.length) {
        const deletions = spans.filter(([start, end]) => start < end);
        const widgets = [...view.contentDOM.querySelectorAll('.cm-inlineChangedLine del.cm-deletedText')];
        if (widgets.length !== deletions.length) throw Error('unexpected inline deletion widgets');
        inline = {
            lines: lines.map(line => B(view.posAtDOM(line))),
            deleted: widgets.map((node, i) => {
                const [start, end, at] = deletions[i];
                if (view.posAtDOM(node) !== at || node.textContent !== original.sliceString(start, end)) {
                    throw Error('unexpected inline deletion');
                }
                return {at: B(at), original: [A(start), A(end)], text: node.textContent};
            }),
            changed: [...view.contentDOM.querySelectorAll('.cm-inlineChangedLine .cm-changedText')].map(node => {
                const from = view.posAtDOM(node);
                return [B(from), B(from + node.textContent.length)];
            }),
        };
    }
    return {
        ranges: [A(fromA), A(Math.min(toA, original.length)), B(fromB), B(Math.min(toB, view.state.doc.length))],
        changes: spans.map(([a0, a1, b0, b1]) => [A(a0), A(a1), B(b0), B(b1)]),
        inline,
    };
}

globalThis.nativeSupport = cases.map(([name, a, b]) => {
    const view = new EditorView({doc: doc(b), parent: document.body, extensions: unifiedMergeView({
        original: doc(a), allowInlineDiffs: true, syntaxHighlightDeletions: false,
    })});
    try {
        return JSON.stringify({name, a, b, ...capture(view, a, b)});
    } finally {
        view.destroy();
    }
});
