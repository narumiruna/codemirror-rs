// node merge_original_effect_order_utf16.mjs <local npm archives>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'merge-original-effect-order-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {ChangeSet, EditorState, Text} = await load('@codemirror/state');
    const {getChunks, getOriginalDoc, originalDocChangeEffect, unifiedMergeView} = await load('@codemirror/merge');
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    const original = Text.of(['😀\ud800']);
    const start = EditorState.create({doc: original, extensions: unifiedMergeView({original})});
    const edits = [[3, 3, 'x'], [2, 3, '\udc00!']];
    const draftEdit = [2, 3, '\udc00'];
    const spec = ([from, to, insert]) => ({from, to, insert});
    const editRow = ([from, to, insert]) => [from, to, units(insert)];
    const {version, integrity} = pins.get('@codemirror/merge');
    function snapshot(state) {
        return {original: units(getOriginalDoc(state).toString()), draft: units(state.doc.toString()),
            chunks: getChunks(state).chunks.map(chunk => [chunk.fromA, chunk.toA, chunk.fromB, chunk.toB,
                chunk.endA, chunk.endB, chunk.precise, chunk.changes.map(c => [c.fromA, c.toA, c.fromB, c.toB])])};
    }
    for (const originalEdits of [[edits[0], edits[1]], [edits[1], edits[0]], [null, edits[1]], [edits[0], null]]) {
        for (const draftEdits of [[], [draftEdit]]) {
            const batches = originalEdits.map(edit => edit ? [edit] : []);
            const effects = batches.map(batch => originalDocChangeEffect(start, ChangeSet.of(batch.map(spec), original.length)));
            const state = start.update({effects, changes: draftEdits.map(spec)}).state;
            const nextA = [[0, 0, 'Z']];
            const nextB = [[state.doc.length, state.doc.length, '\udc01']];
            const follow = state.update({
                effects: originalDocChangeEffect(state, ChangeSet.of(nextA.map(spec), getOriginalDoc(state).length)),
                changes: nextB.map(spec),
            }).state;
            console.log(JSON.stringify({version, integrity, start: units(original.toString()),
                originalEdits: batches.map(batch => batch.map(editRow)), draftEdits: draftEdits.map(editRow),
                ...snapshot(state), follow: {originalEdits: nextA.map(editRow), draftEdits: nextB.map(editRow), ...snapshot(follow)}}));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
