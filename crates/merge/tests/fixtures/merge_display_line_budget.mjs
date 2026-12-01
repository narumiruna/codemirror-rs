// Replay with capture_browser_fixture.mjs and SHA-512-pinned @codemirror/merge.
import {Change, Chunk, diff, presentableDiff} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';

const cases = [
    ['ASCII', 'xab!', '.xabx\nab!'],
    ['wide UTF-8 prefix', '一aB!', '😀一aB一\naB!'],
    ['CRLF', '一aB!', '😀一aB一\r\naB!'],
    ['two UTF-16 units fit', '𐐀aB!', '.𐐀aB𐐀\naB!'],
    ['deletion', '.xabx\nab!', 'xab!'],
    // Preserve this valid mirrored edit script instead of letting raw diff pick another.
    ['override: shift left', '!bax', '!ba\nxbax.', [[3, 3, 3, 7], [4, 4, 8, 9]]],
];
const encoder = new TextEncoder();
function byteOffsets(text, logical) {
    const offsets = [0];
    let units = 0, bytes = 0;
    for (const part of text.match(logical ? /\r\n|[\s\S]/gu : /[\s\S]/gu) ?? []) {
        units += logical && part === '\r\n' ? 1 : part.length;
        offsets[units] = bytes += encoder.encode(part).length;
    }
    return at => {
        const byte = offsets[Math.min(at, units)];
        if (byte === undefined) throw new Error(`Not a UTF-16 scalar boundary: ${at}`);
        return byte;
    };
}

function changes(edits, a, b, offsetA = 0, offsetB = 0) {
    return edits.map(edit => [a(edit.fromA + offsetA), a(edit.toA + offsetA),
        b(edit.fromB + offsetB), b(edit.toB + offsetB)]);
}

function snapshot([name, a, b, override]) {
    const config = {scanLimit: 500};
    if (override) config.override = () => override.map(span => new Change(...span));
    const A = byteOffsets(a, false), B = byteOffsets(b, false);
    const raw = changes(diff(a, b, config), A, B);
    const display = changes(presentableDiff(a, b, config), A, B);
    const byteA = byteOffsets(a, true), byteB = byteOffsets(b, true);
    const doc = text => EditorState.create({doc: text}).doc;
    const chunks = Chunk.build(doc(a), doc(b), config).map(chunk => ({
        ranges: [byteA(chunk.fromA), byteA(chunk.toA), byteB(chunk.fromB), byteB(chunk.toB)],
        precise: chunk.precise,
        changes: changes(chunk.changes, byteA, byteB, chunk.fromA, chunk.fromB),
    }));
    return JSON.stringify({name, a, b, override, raw, display, chunks});
}

globalThis.nativeSupport = cases.map(snapshot);
