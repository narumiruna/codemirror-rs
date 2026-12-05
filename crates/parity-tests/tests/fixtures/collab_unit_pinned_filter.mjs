// node crates/parity-tests/tests/fixtures/collab_unit_pinned_filter.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'collab-pinned-filter-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {ChangeSet, EditorSelection, EditorState, StateEffect, Text, Transaction} = await load('@codemirror/state');
    const {collab, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const mark = StateEffect.define();
    const original = Text.of(['a\ud800', 'b']);
    const show = ({clientID, changes, effects}) => ({client: clientID, changes: JSON.stringify(changes.toJSON()), marks: effects.map(e => e.value)});
    const edit = ChangeSet.of({from: 0, to: 1, insert: '\ud902'}, 6);
    for (const [name, echoCount, keep] of [
        ['empty receipt retains its annotation', 0, true],
        ['own echo retains its annotation', 1, true],
        ['own echo drops its annotation', 1, false],
    ]) {
        let replace = false;
        let shares = 0;
        let preview = null;
        let previewOrigin = null;
        let state = EditorState.create({doc: original, extensions: [
            collab({clientID: 'me', startVersion: 7, sharedEffects(tr) {
                shares++;
                return tr.effects;
            }}),
            EditorState.transactionFilter.of(tr => {
                if (replace) {
                    preview = tr.state;
                    const last = sendableUpdates(preview).at(-1);
                    const origin = last.origin;
                    previewOrigin = {
                        start: JSON.stringify(origin.startState.doc.toJSON()),
                        result: JSON.stringify(origin.state.doc.toJSON()),
                        version: getSyncedVersion(origin.state),
                        includesSelf: sendableUpdates(origin.state).includes(last),
                    };
                }
                return tr;
            }),
            EditorState.transactionFilter.of(tr => !replace ? tr : ({
                changes: edit,
                selection: EditorSelection.single(1),
                effects: mark.of('filter'),
                annotations: keep ? tr.annotations : [],
            })),
        ]});
        const initial = [
            {changes: ChangeSet.of({from: 2, insert: '\udfff'}, state.doc.length), effects: mark.of('first')},
            {changes: ChangeSet.of({from: 5, insert: '!'}, 5), effects: mark.of('second')},
        ];
        for (const update of initial) state = state.update(update).state;
        const pending = sendableUpdates(state);
        const frame = tr => ({
            doc: JSON.stringify(tr.state.doc.toJSON()), head: tr.state.selection.main.head,
            changes: JSON.stringify(tr.changes.toJSON()), version: getSyncedVersion(tr.state),
            queue: sendableUpdates(tr.state).map(show), marks: tr.effects.map(e => e.value), shares,
            remote: tr.annotation(Transaction.remote) ?? null, history: tr.annotation(Transaction.addToHistory) ?? null,
        });
        replace = true;
        shares = 0;
        const taken = pending.slice(0, echoCount);
        const received = receiveUpdates(state, taken);
        const result = frame(received);
        assert.equal(preview, received.state);
        assert.ok(sendableUpdates(received.state).includes(pending[1]));
        const confirmed = taken.reduce((doc, update) => update.changes.apply(doc), original);
        const peer = {clientID: 'peer', changes: ChangeSet.of({from: confirmed.length, insert: 'λ'}, confirmed.length), effects: [mark.of('peer')]};
        let afterPeer = null;
        if (keep) {
            // Peer transactions bypass this filter, which remains enabled.
            afterPeer = frame(receiveUpdates(received.state, [peer]));
        }
        console.log(JSON.stringify({name, original: JSON.stringify(original.toJSON()), pending: pending.map(show),
            echoCount, keep, replacement: JSON.stringify(edit.toJSON()), result, previewSame: preview === received.state,
            previewOrigin, peer: show(peer), afterPeer}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
