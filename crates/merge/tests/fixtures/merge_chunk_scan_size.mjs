// node crates/merge/tests/fixtures/merge_chunk_scan_size.mjs <archive-dir>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

function byteOffset(text, logical) {
    const offsets = [0];
    let unit = 0, byte = 0;
    for (const scalar of text.match(/\r\n|[\s\S]/gu) ?? []) {
        if (!logical && scalar === '\r\n') offsets[unit + 1] = byte + 1;
        unit += logical && scalar === '\r\n' ? 1 : scalar.length;
        offsets[unit] = byte += Buffer.byteLength(scalar);
    }
    return offset => {
        assert.notEqual(offsets[offset], undefined, `not a source boundary: ${offset}`);
        return offsets[offset];
    };
}

const scratch = mkdtempSync(join(tmpdir(), 'merge-scan-size.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {Chunk, presentableDiff} = await load('@codemirror/merge');
    const block = ['ab'.repeat(7), 'c'.repeat(9), 'β'.repeat(8) + '🍋'].join('\n');
    const near = (marker, extra) => ['', block, block, block, block.slice(1) + extra, ''].join(marker);
    const island = '\n' + '.'.repeat(25) + '\n' + '.'.repeat(25) + '\n';
    const coarse = (marker, extra) => marker.repeat(53) + island + marker.repeat(214) + extra;
    for (const [gate, scanLimit, region, limit] of [
        ['myers', 18, near, 144],
        ['replacement', 10, coarse, 320],
    ]) {
        for (const extra of ['', '!']) {
            for (const separator of ['\n', '\r\n']) {
                const name = `${gate} ${extra ? 'above' : 'at'} limit ${separator === '\n' ? 'LF' : 'CRLF'}`;
                const bodies = [region('X', extra), region('Y', extra ? '?' : '')];
                assert.ok(bodies.every(body => body.length === limit + extra.length), name);
                const lead = `lead é🍏${separator}`, tail = `${separator}tail`;
                const [a, b] = bodies.map(body => lead + body.replaceAll('\n', separator) + tail);
                const [stateA, stateB] = [a, b].map(doc => EditorState.create({doc}));
                const options = {scanLimit};
                const [ma, mb] = [a, b].map(text => byteOffset(text, true));
                const [ra, rb] = [a, b].map(text => byteOffset(text, false));
                const ranges = (changes, pa, pb, offA = 0, offB = 0) => changes.map(ch =>
                    [pa(offA + ch.fromA), pa(offA + ch.toA), pb(offB + ch.fromB), pb(offB + ch.toB)]);
                const capture = chunks => chunks.map(({fromA, toA, fromB, toB, changes, precise}) => ({
                    ranges: [ma(fromA), ma(Math.min(toA, stateA.doc.length)), mb(fromB), mb(Math.min(toB, stateB.doc.length))],
                    changes: ranges(changes, ma, mb, fromA, fromB),
                    precise,
                }));
                const chunks = capture(Chunk.build(stateA.doc, stateB.doc, options));
                const updateB = stateA.changes({from: stateA.doc.line(2).from,
                    to: stateA.doc.line(stateA.doc.lines - 1).to, insert: bodies[1]});
                assert.ok(updateB.apply(stateA.doc).eq(stateB.doc), name);
                assert.deepEqual(capture(Chunk.updateB([], stateA.doc, stateB.doc, updateB, options)), chunks, name);
                const raw = ranges(presentableDiff(a, b, options), ra, rb);
                const edit = [Buffer.byteLength(lead), Buffer.byteLength(a) - Buffer.byteLength(tail),
                    bodies[1].replaceAll('\n', separator)];
                console.log(JSON.stringify({name, scanLimit, a, b, raw, chunks, edit}));
            }
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
