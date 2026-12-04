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
    // Confirmed text is recorded by an independent wire replay, not by the pin.
    const advance = (text, changes) => text?.length === changes.length ? changes.apply(text) : null;
    const frame = (tr, confirmed) => ({doc: JSON.stringify(tr.state.doc.toJSON()),
        confirmed: confirmed === null ? null : JSON.stringify(confirmed.toJSON()),
        head: tr.state.selection.main.head, version: getSyncedVersion(tr.state), queue: sendableUpdates(tr.state).map(show),
        changes: JSON.stringify(tr.changes.toJSON()), marks: tr.effects.map(e => e.value), remote: tr.annotation(Transaction.remote) ?? null,
        history: tr.annotation(Transaction.addToHistory) ?? null});
    for (const [name, local, written, extraBase = 0] of [
        ['matching ID consumes an echo with different units', '\udfff', 'u'],
        ['matching ID consumes an echo with different width', '\udfff', 'uv'],
        ['matching ID consumes an echo with a wrong base length', '\udfff', 'u', 1],
        ['configured ID without a queue head is a peer edit', null, '\udfff'],
    ]) {
        let state = EditorState.create({doc: original, selection: EditorSelection.single(2), extensions: collab({clientID: 'me', startVersion: 7,
            sharedEffects: tr => tr.effects})});
        const localEdit = local == null ? null : ChangeSet.of({from: 2, insert: local}, original.length);
        if (localEdit) state = state.update({changes: localEdit, effects: marker.of('local')}).state;
        const echo = {clientID: 'me', changes: ChangeSet.of({from: 2, insert: written}, original.length + extraBase), effects: [marker.of('wire')]};
        const tr = receiveUpdates(state, [echo]);
        const confirmed = advance(original, echo.changes);
        const rebased = rebaseUpdates(sendableUpdates(state), [echo]).map(show);
        const result = {name, original: JSON.stringify(original.toJSON()), local: localEdit && JSON.stringify(localEdit.toJSON()),
            echo: show(echo), frame: frame(tr, confirmed), rebased};
        if (confirmed === null) {
            const length = tr.state.doc.length;
            const peer = {clientID: 'peer', changes: ChangeSet.of({from: length, insert: '!'}, length), effects: [marker.of('next')]};
            const next = receiveUpdates(tr.state, [peer]);
            result.followUp = {peer: show(peer), frame: frame(next, advance(confirmed, peer.changes))};
            const ahead = {clientID: 'peer', changes: ChangeSet.of({from: 0, to: 1, insert: 'X'}, original.length)};
            const submission = [...sendableUpdates(state), {clientID: 'me',
                changes: ChangeSet.of({from: 1, insert: '.'}, length), effects: [marker.of('suffix')]}];
            const clean = EditorState.create({doc: original, selection: EditorSelection.single(2),
                extensions: collab({clientID: 'me', startVersion: 7})});
            const empty = {clientID: 'peer', changes: ChangeSet.empty(original.length + 10), effects: [marker.of('identity')]};
            const edit = {...ahead, effects: [marker.of('edit')]};
            result.identityBatches = [[empty, edit], [edit, empty]].map(history => ({
                history: history.map(show), frame: frame(receiveUpdates(clean, history), null),
            }));
            result.rebases = [
                [[echo], false],
                [[ahead, echo], false],
                [[ahead, echo], true],
            ].map(([history, describe]) => ({
                history: history.map(show), describe, submission: submission.map(show),
                rebased: rebaseUpdates(submission, describe ? history.map(update => ({
                    clientID: update.clientID, changes: update.changes.desc,
                })) : history).map(show),
            }));
        }
        console.log(JSON.stringify(result));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
