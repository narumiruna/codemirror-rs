// node crates/merge/tests/fixtures/merge_chunk_shared_break.mjs <archive-dir> > crates/merge/tests/fixtures/merge_chunk_shared_break.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const cases = [
    ['lf-edit-b-separates-chunks', '\n', ['🚲 a\né\nb\n', 'a\né\nb\n'], ['B', 'b', '🍋']],
    ['lf-edit-a-separates-chunks', '\n', ['🚲 a\né\n🍋\n', 'a\né\n🍋\n'], ['A', '🍋', 'b']],
    ['lf-shared-first-line', '\n', ['🚲 a\nb\n🚲 a', '🚲 a\na\n🚲 a\nb\né\né\n🚲 a']],
    ['crlf-shared-empty-first-line', '\r\n', ['\r\n🚲 a\r\né\r\né\r\nfoo', '\r\né']],
    ['crlf-shared-nonempty-first-line', '\r\n', ['α🍎\r\nα🍎\r\na\r\nfoo', 'α🍎\r\na']],
];

// Upstream stores one UTF-16 unit for either kind of line break.
function offsets(raw) {
    const map = new Map([[0, 0]]);
    let units = 0, bytes = 0;
    for (const scalar of raw.match(/\r\n|[\s\S]/gu) ?? []) {
        units += scalar === '\r\n' ? 1 : scalar.length;
        map.set(units, bytes += Buffer.byteLength(scalar));
    }
    return pos => {
        assert(map.has(pos), `not a scalar boundary: ${pos}`);
        return map.get(pos);
    };
}

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-merge-shared-break.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {Chunk, acceptChunk, getChunks, getOriginalDoc, rejectChunk, unifiedMergeView,
        updateOriginalDoc} = await load('@codemirror/merge');
    const config = {scanLimit: 500};
    for (const [name, ending, initial, edit] of cases) {
        const [original, current] = initial.map(doc => EditorState.create({doc}));
        let state = EditorState.create({doc: current.doc, extensions: unifiedMergeView({
            original: original.doc, diffConfig: config, mergeControls: false,
        })});
        let raw = initial.slice(), step = null;
        if (edit) {
            const [side, needle, insert] = edit, i = side === 'A' ? 0 : 1;
            const doc = [original, current][i];
            const from = doc.doc.toString().lastIndexOf(needle), to = from + needle.length;
            assert(from >= 0, name);
            const byte = offsets(raw[i]);
            step = {side, range: [byte(from), byte(to)], insert};
            raw[i] = Buffer.concat([Buffer.from(raw[i]).subarray(0, byte(from)), Buffer.from(insert),
                Buffer.from(raw[i]).subarray(byte(to))]).toString();
            const changes = doc.changes({from, to, insert});
            state = state.update(side === 'A' ? {effects: updateOriginalDoc.of({
                changes, doc: changes.apply(original.doc),
            })} : {changes}).state;
        }
        const docs = [getOriginalDoc(state), state.doc];
        const serialize = doc => doc.sliceString(0, doc.length, ending);
        assert.deepEqual(docs.map(serialize), raw, name);
        const [byteA, byteB] = raw.map(offsets);
        const geometry = ({fromA, toA, fromB, toB, changes, precise}) => ({
            ranges: [byteA(fromA), byteA(Math.min(toA, docs[0].length)),
                byteB(fromB), byteB(Math.min(toB, docs[1].length))],
            // Keep the pinned absolute offsets, including the shared break
            // that may precede both displayed chunk starts.
            changes: changes.map(ch => [byteA(fromA + ch.fromA), byteA(fromA + ch.toA),
                byteB(fromB + ch.fromB), byteB(fromB + ch.toB)]),
            precise,
        });
        const {chunks} = getChunks(state);
        const snapshot = chunks.map(geometry);
        assert.deepEqual(snapshot, Chunk.build(...docs, config).map(geometry), name);
        const before = chunks.flatMap(chunk => chunk.changes.filter(ch => ch.fromA < 0 && ch.fromB < 0)
            .map(ch => chunk.fromB + ch.fromB));
        assert(before.length > 0, name);
        const action = (command, pos) => {
            const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
            if (!command(view, pos)) return null;
            return [getOriginalDoc(view.state), view.state.doc].map(serialize);
        };
        const actions = chunks.map(({fromB}) => [action(acceptChunk, fromB), action(rejectChunk, fromB)]);
        for (const pos of before) {
            assert.equal(action(acceptChunk, pos), null, name);
            assert.equal(action(rejectChunk, pos), null, name);
        }
        console.log(JSON.stringify({name, initial, step, snapshot, actions, before: before.map(byteB)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
