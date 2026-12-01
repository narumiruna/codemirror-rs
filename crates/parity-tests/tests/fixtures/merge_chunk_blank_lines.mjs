// node merge_chunk_blank_lines.mjs <archive-dir> > merge_chunk_blank_lines.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

// EditorState uses a single position for CRLF. Keep the input byte offsets.
function byteOffsets(raw) {
    const offsets = new Map([[0, 0]]);
    let units = 0, bytes = 0;
    for (const scalar of raw.match(/\r\n|[\s\S]/gu) ?? []) {
        units += scalar === '\r\n' ? 1 : scalar.length;
        offsets.set(units, bytes += Buffer.byteLength(scalar));
    }
    return pos => {
        assert(offsets.has(pos), `non-scalar endpoint ${pos}`);
        return offsets.get(pos);
    };
}

function snapshot(a, b, docs, chunks) {
    const ma = byteOffsets(a), mb = byteOffsets(b);
    return chunks.map(({fromA, toA, fromB, toB, changes, precise}) => ({
        // Native ranges stop at real EOF.
        range: [ma(fromA), ma(Math.min(toA, docs[0].length)), mb(fromB), mb(Math.min(toB, docs[1].length))],
        changes: changes.map(change => [
            ma(fromA + change.fromA) - ma(fromA), ma(fromA + change.toA) - ma(fromA),
            mb(fromB + change.fromB) - mb(fromB), mb(fromB + change.toB) - mb(fromB),
        ]),
        precise,
    }));
}

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-merge-blank-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {Chunk} = await load('@codemirror/merge');
    const config = {scanLimit: 500};
    function doc(first, last, ending, gap) {
        return `prefix 😀${ending}first ${first} unchanged text${ending}${gap}last ${last} and final text`;
    }
    const state = doc => EditorState.create({doc});

    for (const [name, ending, gap] of [
        ['lf-one-blank-line', '\n', '\n'],
        ['crlf-one-blank-line', '\r\n', '\r\n'],
        ['mixed-crlf-blank-line', '\n', '\r\n'],
        ['crlf-no-blank-line', '\r\n', ''],
        ['crlf-two-blank-lines', '\r\n', '\r\n\r\n'],
        ['crlf-space-on-line', '\r\n', ' \r\n'],
        ['lf-one-character-line', '\n', 'x\n'],
    ]) {
        const a = doc('🍎', 'cat', ending, gap), b = doc('🍋', 'lynx', ending, gap);
        const docs = [state(a).doc, state(b).doc];
        const chunks = snapshot(a, b, docs, Chunk.build(...docs, config));
        console.log(JSON.stringify({name, a, b, chunks}));
    }

    for (const side of ['A', 'B']) {
        const name = `crlf-update-${side}`;
        const a = doc('🍎', 'cat', '\r\n', '\r\n'), b = doc('🍋', 'cat', '\r\n', '\r\n');
        const states = [state(a), state(b)], index = side === 'A' ? 0 : 1;
        const docs = states.map(state => state.doc);
        const initial = Chunk.build(...docs, config);
        const raw = [a, b][index];
        const from = docs[index].toString().indexOf('cat'), to = from + 3, insert = 'lynx';
        const bytes = byteOffsets(raw), range = [bytes(from), bytes(to)];
        const tx = states[index].update({changes: {from, to, insert}});
        docs[index] = tx.newDoc;
        const edited = raw.replace('cat', insert);
        const latest = Chunk[`update${side}`](initial, ...docs, tx.changes.desc, config);
        const chunks = snapshot(side === 'A' ? edited : a, side === 'B' ? edited : b, docs, latest);
        console.log(JSON.stringify({name, a, b, edit: {side, range, insert}, chunks}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
