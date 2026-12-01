// node crates/merge/tests/fixtures/merge_chunk_logical_edit_size.mjs <archive-dir>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

function byteOffsets(raw, logical) {
    const bytes = [0];
    let pos = 0, byte = 0;
    for (const scalar of raw.match(/\r\n|[\s\S]/gu) ?? []) {
        if (!logical && scalar === '\r\n') bytes[pos + 1] = byte + 1;
        pos += logical && scalar === '\r\n' ? 1 : scalar.length;
        bytes[pos] = byte += Buffer.byteLength(scalar);
    }
    return at => {
        assert.notEqual(bytes[at], undefined, `not a source boundary: ${at}`);
        return bytes[at];
    };
}

const scratch = mkdtempSync(join(tmpdir(), 'merge-logical-edit-size.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {Chunk, diff, presentableDiff} = await load('@codemirror/merge');
    const options = {scanLimit: 500};
    const override = {override: (a, b) => diff(a, b, options)};
    const prefix = 'lead é🍏\r\nabc';
    const suffix = 'def\r\nnext';
    for (const [label, insert] of [
        ['LF short', '\nxy'],
        ['CRLF short ASCII', '\r\nxy'],
        ['CRLF short supplementary', '\r\n🍋'],
        ['CRLF short BMP', '\r\né'],
        ['CRLF long', '\r\nxyz'],
        ['CRLF and LF short', '\r\n\né'],
    ]) {
        for (const deletion of [false, true]) {
            const name = `${label} ${deletion ? 'deletion' : 'insertion'}`;
            const a = prefix + (deletion ? insert : '') + suffix;
            const b = prefix + (deletion ? '' : insert) + suffix;
            const [stateA, stateB] = [a, b].map(doc => EditorState.create({doc}));
            const docs = [stateA.doc, stateB.doc];
            const [ab, bb] = [a, b].map(doc => byteOffsets(doc, true));
            const ranges = (changes, ma, mb, offA = 0, offB = 0) => changes.map(ch =>
                [ma(offA + ch.fromA), ma(offA + ch.toA), mb(offB + ch.fromB), mb(offB + ch.toB)]);
            const capture = chunks => chunks.map(({fromA, toA, fromB, toB, changes}) => ({
                ranges: [ab(fromA), ab(Math.min(toA, docs[0].length)), bb(fromB), bb(Math.min(toB, docs[1].length))],
                changes: ranges(changes, ab, bb, fromA, fromB),
            }));
            const chunks = capture(Chunk.build(...docs, options));
            assert.deepEqual(capture(Chunk.build(...docs, override)), chunks, name);
            const from = prefix.replaceAll('\r\n', '\n').length;
            const to = from + insert.replaceAll('\r\n', '\n').length;
            const editB = stateA.changes({from, to: deletion ? to : from, insert: deletion ? '' : insert});
            const editA = stateB.changes({from, to: deletion ? from : to, insert: deletion ? insert : ''});
            assert.ok(editA.apply(docs[1]).eq(docs[0]), name);
            assert.ok(editB.apply(docs[0]).eq(docs[1]), name);
            for (const config of [options, override]) {
                assert.deepEqual(capture(Chunk.updateA([], ...docs, editA, config)), chunks, name);
                assert.deepEqual(capture(Chunk.updateB([], ...docs, editB, config)), chunks, name);
            }
            const [ar, br] = [a, b].map(doc => byteOffsets(doc, false));
            const raw = ranges(presentableDiff(a, b, options), ar, br);
            const before = Buffer.byteLength(prefix), after = before + Buffer.byteLength(insert);
            const edits = deletion ? [[before, before, insert], [before, after, '']]
                : [[before, after, ''], [before, before, insert]];
            console.log(JSON.stringify({name, a, b, raw, chunks, edits}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
