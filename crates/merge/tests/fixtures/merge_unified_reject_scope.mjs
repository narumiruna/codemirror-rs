// Replay with capture_browser_fixture.mjs and SHA-512-pinned @codemirror/merge.
import {getChunks, getOriginalDoc, rejectChunk, unifiedMergeView} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const cases = [
    ['replace two lines', 'head 😀\nold A\nshared tail', 'head 😀\nβ\nextra\nshared tail', false],
    ['insert removed line', 'head 😀\nremoved\nshared tail', 'head 😀\nshared tail', false],
    ['replace at EOF', 'head 😀\nold 🍋', 'head 😀\nreplacement', false],
    ['block replacement', 'head 😀\nold A\nshared tail', 'head 😀\nβ\nextra\nshared tail', true],
];
const encoder = new TextEncoder();
const bytes = (text, end) => encoder.encode(text.slice(0, end)).length;

function snapshot([name, a, b, block]) {
    const proposals = [];
    const filter = EditorState.changeFilter.of(tr => {
        if (!tr.isUserEvent('revert')) return true;
        const length = tr.startState.doc.length;
        const edits = [];
        tr.changes.iterChanges((from, to, _fromB, _toB, insert) => {
            edits.push([bytes(b, from), bytes(b, to), insert.toString()]);
        });
        let mappedPastEnd = null;
        try {
            mappedPastEnd = tr.changes.mapPos(length + 1, 1);
        } catch (error) {
            if (!(error instanceof RangeError)) throw error;
        }
        proposals.push({edits, mappedEnd: bytes(tr.newDoc.toString(), tr.changes.mapPos(length, 1)), mappedPastEnd});
        return !block;
    });
    const view = new EditorView({doc: b, extensions: [unifiedMergeView({original: a}), filter], parent: document.body});
    try {
        const pos = getChunks(view.state).chunks[0].fromB;
        const handled = rejectChunk(view, pos);
        return JSON.stringify({name, a, b, block, at: bytes(b, pos), proposals, handled,
            editor: view.state.doc.toString(), original: getOriginalDoc(view.state).toString(),
            remaining: getChunks(view.state).chunks.length});
    } finally {
        view.destroy();
    }
}

globalThis.nativeSupport = cases.map(snapshot);
