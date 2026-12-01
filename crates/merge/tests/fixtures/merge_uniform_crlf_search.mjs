// Capture with capture_browser_fixture.mjs and SHA-512-pinned @codemirror/merge.
import {acceptChunk, getChunks, getOriginalDoc, rejectChunk, unifiedMergeView} from '@codemirror/merge';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const bytes = (doc, at, separator) => encoder.encode(doc.sliceString(0, Math.min(at, doc.length), separator)).length;

function snapshot(state, separator) {
    const a = getOriginalDoc(state), b = state.doc;
    const A = at => bytes(a, at, separator), B = at => bytes(b, at, separator);
    return {
        a: a.sliceString(0, a.length, separator), b: b.sliceString(0, b.length, separator),
        chunks: getChunks(state).chunks.map(chunk => ({
            range: [A(chunk.fromA), A(chunk.toA), B(chunk.fromB), B(chunk.toB)],
            changes: chunk.changes.map(change => [A(chunk.fromA + change.fromA), A(chunk.fromA + change.toA),
                B(chunk.fromB + change.fromB), B(chunk.fromB + change.toB)]),
        })),
    };
}

function capture(name, a, b, separator) {
    const aRaw = a.replaceAll('\n', separator), bRaw = b.replaceAll('\n', separator);
    // Use the stock parser. Convert the browser's logical offsets and text to
    // the Rust document's requested byte representation only when capturing.
    const view = doc => new EditorView({doc, parent: document.body, extensions: unifiedMergeView({original: aRaw})});
    const fresh = view(bRaw), edited = view(aRaw);
    try {
        const initial = snapshot(fresh.state, separator);
        edited.dispatch({changes: {from: 0, to: edited.state.doc.length, insert: bRaw}});
        const updated = snapshot(edited.state, separator);
        const position = getChunks(fresh.state).chunks[0].fromB;
        const at = bytes(fresh.state.doc, position, separator);
        if (!acceptChunk(fresh, position) || !rejectChunk(edited, position)) throw Error(`missing chunk: ${name}`);
        return JSON.stringify({name, a: aRaw, b: bRaw, initial, updated, at,
            accepted: snapshot(fresh.state, separator), rejected: snapshot(edited.state, separator)});
    } finally {
        fresh.destroy();
        edited.destroy();
    }
}

globalThis.nativeSupport = [
    ['repeated short lines', '\na\n\n', 'a\na\n'],
    ['unterminated last line', '\na\na', 'aa\na\n'],
    ['supplementary prefix', 'lead 🚀\n\na\n\n', 'lead 🚀\na\na\n'],
].flatMap(([name, a, b]) => ['\n', '\r\n'].map(separator =>
    capture(`${name} ${separator === '\n' ? 'LF' : 'CRLF'}`, a, b, separator)));
