// node crates/parity-tests/tests/fixtures/collab_unit_pinned_echo.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'collab-pinned-echo-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2] ?? scratch), scratch);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {ChangeSet, EditorSelection, EditorState, StateEffect, Text, Transaction} = await load('@codemirror/state');
    const {collab, getSyncedVersion, rebaseUpdates, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const marker = StateEffect.define();
    const original = Text.of(['a😀', '\ud800']);
    const show = ({clientID, changes, effects}) => ({client: clientID, changes: JSON.stringify(changes.toJSON()), marks: effects?.map(e => e.value) ?? []});
    for (const [name, local, written] of [
        ['matching ID consumes an echo with different units', '\udfff', 'u'],
        ['matching ID consumes an echo with different width', '\udfff', 'uv'],
        ['configured ID without a queue head is a peer edit', null, '\udfff'],
    ]) {
        let state = EditorState.create({doc: original, selection: EditorSelection.single(2), extensions: collab({clientID: 'me', startVersion: 7,
            sharedEffects: tr => tr.effects})});
        const localEdit = local == null ? null : ChangeSet.of({from: 2, insert: local}, original.length);
        if (localEdit) state = state.update({changes: localEdit, effects: marker.of('local')}).state;
        const echo = {clientID: 'me', changes: ChangeSet.of({from: 2, insert: written}, original.length), effects: [marker.of('wire')]};
        const tr = receiveUpdates(state, [echo]);
        const frame = {doc: JSON.stringify(tr.state.doc.toJSON()), confirmed: JSON.stringify(echo.changes.apply(original).toJSON()),
            head: tr.state.selection.main.head, version: getSyncedVersion(tr.state), queue: sendableUpdates(tr.state).map(show),
            changes: JSON.stringify(tr.changes.toJSON()), marks: tr.effects.map(e => e.value), remote: tr.annotation(Transaction.remote) ?? null,
            history: tr.annotation(Transaction.addToHistory) ?? null};
        const rebased = rebaseUpdates(sendableUpdates(state), [echo]).map(show);
        console.log(JSON.stringify({name, original: JSON.stringify(original.toJSON()), local: localEdit && JSON.stringify(localEdit.toJSON()),
            echo: show(echo), frame, rebased}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
