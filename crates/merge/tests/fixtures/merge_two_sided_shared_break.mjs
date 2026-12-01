// node crates/merge/tests/fixtures/merge_two_sided_shared_break.mjs <archive-dir>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const cases = [
    ['built-in interior break', '\n.\n10aB\n\n 0á\ná0! ', '\n.\n1 一 0á\na00! '],
    ['override interior break', 'X ----\nold / keep', 'Y ----\nnew / keep', true],
    ['override at chunk start', 'same ----\nold / keep', 'same ----\nnew / keep', true],
];

const scratch = mkdtempSync(join(tmpdir(), 'merge-two-sided-shared-break.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {Change, Chunk, acceptChunk, getChunks, getOriginalDoc, originalDocChangeEffect, rejectChunk,
        unifiedMergeView} = await load('@codemirror/merge');
    function override(a, b) {
        const from = a.indexOf('\n'), to = from + 4;
        const changes = [];
        if (a[0] !== b[0]) changes.push(new Change(0, 1, 0, 1));
        if (a.slice(from, to) !== b.slice(from, to)) changes.push(new Change(from, to, from, to));
        return changes;
    }

    for (const [name, a, b, checked = false] of cases) for (const separator of ['\n', '\r\n']) {
        const raw = text => text.replaceAll('\n', separator);
        const bytes = (text, at) => Buffer.byteLength(raw(text.slice(0, at)));
        const input = [a, b];
        const config = checked ? {override} : {scanLimit: 500};
        const create = ([original, doc]) => EditorState.create({doc: raw(doc), extensions: unifiedMergeView({
            original: raw(original), diffConfig: config,
        })});
        const docs = state => [getOriginalDoc(state), state.doc];
        const serialize = state => docs(state).map(doc => raw(doc.toString()));
        const snapshot = chunks => chunks.map(({fromA, toA, fromB, toB, changes, precise}) => ({
            ranges: [bytes(a, fromA), bytes(a, toA), bytes(b, fromB), bytes(b, toB)], precise,
            changes: changes.map(c => [bytes(a, fromA + c.fromA), bytes(a, fromA + c.toA),
                bytes(b, fromB + c.fromB), bytes(b, fromB + c.toB)]),
        }));
        const fresh = create(input);
        const {chunks} = getChunks(fresh);
        assert.equal(chunks.length, 1, name);
        const chunk = chunks[0];
        const change = chunk.changes.at(-1);
        assert.equal(a[chunk.fromA + change.fromA], '\n', name);
        assert.equal(b[chunk.fromB + change.fromB], '\n', name);
        assert.equal(Math.sign(change.fromA), name.endsWith('chunk start') ? -1 : 1, name);
        assert.equal(Math.sign(change.fromB), Math.sign(change.fromA), name);
        const expected = snapshot(chunks);
        assert.deepEqual(snapshot(Chunk.build(...docs(fresh), config)), expected, name);
        const steps = input.map((text, side) => {
            const from = text.lastIndexOf('\n') + 1;
            const insert = [...text.slice(from)][0];
            const to = from + insert.length;
            const initial = input.slice();
            initial[side] = text.slice(0, from) + 'x' + text.slice(to);
            const state = create(initial);
            const old = EditorState.create({doc: raw(initial[side])});
            const changes = old.changes({from, to: from + 1, insert});
            const tr = side === 0 ? {effects: originalDocChangeEffect(state, changes)} : {changes};
            const updated = state.update(tr).state;
            assert.deepEqual(serialize(updated), input.map(raw), name);
            assert.deepEqual(snapshot(getChunks(updated).chunks), expected, name);
            const update = side === 0 ? Chunk.updateA : Chunk.updateB;
            assert.deepEqual(snapshot(update(getChunks(state).chunks, ...docs(updated), changes, config)), expected, name);
            return {initial: initial.map(raw), from: bytes(text, from), insert};
        });
        const actions = [acceptChunk, rejectChunk].map(action => {
            const view = {state: fresh, dispatch(spec) { this.state = this.state.update(spec).state; }};
            assert(action(view, chunk.fromB), name);
            assert.equal(getChunks(view.state).chunks.length, 0, name);
            return serialize(view.state);
        });
        console.log(JSON.stringify({name, separator, raw: input.map(raw), checked, chunks: expected, steps, actions}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
