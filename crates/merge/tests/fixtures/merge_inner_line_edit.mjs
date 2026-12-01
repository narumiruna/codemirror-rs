// Run with Node.js and the SHA-512 archive directory as the first argument.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

function byteOffsets(raw) {
    const offsets = new Map([[0, 0]]);
    let units = 0, bytes = 0;
    for (const scalar of raw.match(/\r\n|[\s\S]/gu) ?? []) {
        units += scalar === '\r\n' ? 1 : scalar.length;
        offsets.set(units, bytes += Buffer.byteLength(scalar));
    }
    return at => {
        const pos = offsets.get(Math.min(at, units));
        assert.notEqual(pos, undefined, `not a source boundary: ${at}`);
        return pos;
    };
}

const scratch = mkdtempSync(join(tmpdir(), 'merge-inner-line-edit.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {Chunk} = await load('@codemirror/merge');
    const config = {scanLimit: 500};
    for (const [ending, context, extra] of [
        ['\n', ' context', 'extra'],
        ['\r\n', ' café', '🍋 extra'],
        ['\n', ' b c', ''],
        ['\r\n', ' b c', ''],
    ]) {
        const tail = `${ending}keep${ending}tail`;
        const head = ['old' + context, 'new' + context];
        for (const side of [0, 1]) {
            const name = `${ending === '\n' ? 'LF' : 'CRLF'} ${extra ? 'text' : 'blank'} ${side ? 'insertion' : 'deletion'}`;
            const initial = head.map(line => line + tail);
            const insert = ending + extra;
            const raw = initial.slice();
            const at = Buffer.byteLength(head[side]);
            raw[side] = head[side] + insert + tail;
            const states = initial.map(doc => EditorState.create({doc}));
            const oldDocs = states.map(state => state.doc);
            const edits = states[side].changes({from: head[side].length, insert});
            const docs = oldDocs.map((doc, i) => i === side ? edits.apply(doc) : doc);
            const [a, b] = raw.map(byteOffsets);
            const geometry = ({fromA, toA, fromB, toB, precise, changes}) => ({
                ranges: [a(fromA), a(toA), b(fromB), b(toB)], precise,
                changes: changes.map(ch => [a(fromA + ch.fromA), a(fromA + ch.toA),
                    b(fromB + ch.fromB), b(fromB + ch.toB)]),
            });
            const chunks = Chunk.build(...docs, config).map(geometry);
            assert.equal(chunks.length, 1, name);
            assert.equal(chunks[0].changes.length, 2, name);
            assert.equal(chunks[0].changes[1][side * 2], at, name);
            const before = Chunk.build(...oldDocs, config);
            const updated = (side === 0 ? Chunk.updateA : Chunk.updateB)(before, ...docs, edits, config);
            assert.deepEqual(updated.map(geometry), chunks, name);
            console.log(JSON.stringify({name, initial, raw, side, at, insert, chunks}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
