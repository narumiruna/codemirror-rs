// node crates/merge/tests/fixtures/merge_chunk_logical_gap.mjs <archive-dir>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const cases = [
    ['LF plus punctuation', '\n', '\n!', 1],
    ['CRLF plus punctuation', '\r\n', '\r\n!', 1],
    ['CRLF plus fullwidth punctuation', '\r\n', '\r\n！', 1],
    ['two CRLF breaks', '\r\n', '\r\n\r\n', 1],
    ['mixed breaks', '\r\n', '\r\n\n', 1],
    ['CRLF plus two punctuation marks', '\r\n', '\r\n!!', 2],
    ['CRLF plus a supplementary scalar', '\r\n', '\r\n🍋', 2],
    ['three CRLF breaks', '\r\n', '\r\n\r\n\r\n', 2],
];

function byteOffsets(raw, logical) {
    const bytes = [0];
    let pos = 0, byte = 0;
    for (const scalar of raw.match(/\r\n|[\s\S]/gu) ?? []) {
        pos += logical && scalar === '\r\n' ? 1 : scalar.length;
        bytes[pos] = byte += Buffer.byteLength(scalar);
    }
    return at => {
        assert.notEqual(bytes[at], undefined, `not a source boundary: ${at}`);
        return bytes[at];
    };
}

const scratch = mkdtempSync(join(tmpdir(), 'merge-chunk-logical-gap.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {Chunk, presentableDiff} = await load('@codemirror/merge');
    const config = {scanLimit: 500};
    for (const [name, ending, gap, count] of cases) {
        const doc = (first, second) => `head 😀${ending}${first}${gap}${second}${ending}tail é`;
        const raw = [doc('X', 'Y'), doc('Z', 'W')];
        const states = raw.map(doc => EditorState.create({doc}));
        const docs = states.map(state => state.doc);
        const [a, b] = raw.map(doc => byteOffsets(doc, true));
        function geometry(chunks) {
            return chunks.map(({fromA, toA, fromB, toB, changes}) => ({
                ranges: [a(fromA), a(Math.min(toA, docs[0].length)), b(fromB), b(Math.min(toB, docs[1].length))],
                changes: changes.map(ch => [a(fromA + ch.fromA), a(fromA + ch.toA), b(fromB + ch.fromB), b(fromB + ch.toB)]),
            }));
        }
        const chunks = geometry(Chunk.build(...docs, config));
        assert.equal(chunks.flatMap(chunk => chunk.changes).length, count, name);
        const steps = [0, 1].map(side => {
            const initial = raw.slice();
            initial[side] = side === 0 ? doc('X', 'W') : doc('Z', 'Y');
            const old = initial.map(doc => EditorState.create({doc}));
            const before = Chunk.build(...old.map(state => state.doc), config);
            const needle = side === 0 ? 'W' : 'Y', insert = side === 0 ? 'Y' : 'W';
            const from = old[side].doc.toString().indexOf(needle);
            const changes = old[side].changes({from, to: from + 1, insert});
            assert.ok(changes.apply(old[side].doc).eq(docs[side]), name);
            const update = side === 0 ? Chunk.updateA : Chunk.updateB;
            assert.deepEqual(geometry(update(before, ...docs, changes, config)), chunks, name);
            const byte = byteOffsets(initial[side], true);
            return {side, initial, edit: [byte(from), byte(from + 1)], insert};
        });
        const [rawA, rawB] = raw.map(doc => byteOffsets(doc, false));
        const presentable = presentableDiff(...raw, config).map(ch =>
            [rawA(ch.fromA), rawA(ch.toA), rawB(ch.fromB), rawB(ch.toB)]);
        console.log(JSON.stringify({name, raw, chunks, presentable, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
