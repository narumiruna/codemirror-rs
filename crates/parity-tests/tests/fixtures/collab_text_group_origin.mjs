// Replay in Node with the directory of SHA-512-pinned local archives.
import assert from 'node:assert/strict';
import {accessSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const archives = resolve(process.argv[2]);
for (const file of ['@codemirror__collab/collab-6.1.1.tgz', '@codemirror__state/state-6.7.6.tgz',
    '@marijn__find-cluster-break/find-cluster-break-1.0.4.tgz']) accessSync(join(archives, file));
const root = mkdtempSync(join(tmpdir(), 'collab-text-group-origin.'));
try {
    const {load} = pinnedModules(archives, root);
    const {ChangeSet, EditorState, Transaction} = await load('@codemirror/state');
    const {collab, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const start = EditorState.create({doc: 'é🦊a', extensions: collab({clientID: 'a', startVersion: 7})});
    const at = start.doc.length;
    const first = ChangeSet.of({from: at, insert: 'ni'}, at);
    const second = ChangeSet.of({from: at, to: at + 2, insert: '你好'}, first.newLength);
    // The native host groups its private marked revisions. In CodeMirror the
    // reference submits one transaction with the same composed change set.
    const before = Date.now();
    let state = start.update({changes: first.compose(second), userEvent: 'input.type.compose'}).state;
    const origin = sendableUpdates(state)[0].origin;
    const time = origin.annotation(Transaction.time);
    assert.ok(time >= before && time <= Date.now());
    const snapshot = state => ({doc: state.doc.toString(), version: getSyncedVersion(state),
        pending: sendableUpdates(state).map(update => {
            assert.equal(update.origin, origin);
            assert.equal(update.origin.annotation(Transaction.time), time);
            return {client: update.clientID, changes: update.changes.toJSON(), timed: true,
                event: update.origin.annotation(Transaction.userEvent)};
        }),
    });
    const record = (name, data) => console.log(JSON.stringify({name, ...data}));
    record('grouped local edit', snapshot(state));
    const peer = {clientID: 'b', changes: ChangeSet.of({from: 0, insert: '🙂'}, at)};
    state = receiveUpdates(state, [peer]).state;
    record('rebased group', snapshot(state));
    state = receiveUpdates(state, sendableUpdates(state)).state;
    record('acknowledged group', snapshot(state));
    state = null;
    record('retained origin', {start: snapshot(origin.startState), result: snapshot(origin.state)});
} finally {
    rmSync(root, {recursive: true, force: true});
}
