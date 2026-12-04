// node collab_unit_queue_identity.mjs <archive-root> > collab_unit_queue_identity.jsonl
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(realpathSync(tmpdir()), 'collab-unit-queue-identity.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, ChangeSet} = await load('@codemirror/state');
    const {collab, sendableUpdates, getSyncedVersion, receiveUpdates} = await load('@codemirror/collab');
    let state = EditorState.create({doc: 'A😀Z', extensions: collab({clientID: 'me', startVersion: 7})});
    function record(name, next) {
        const before = sendableUpdates(state);
        const after = sendableUpdates(next);
        console.log(JSON.stringify({name, same: before === after, repeated: sendableUpdates(next) === after,
            version: getSyncedVersion(next), wire: after.map(update => update.changes.toJSON())}));
        state = next;
    }
    const remote = (changes, length) => ({clientID: 'peer', changes: ChangeSet.of(changes, length)});
    record('selection', state.update({selection: {anchor: 2}}).state);
    record('empty receipt with empty queue', receiveUpdates(state, []).state);
    record('peer edit with empty queue', receiveUpdates(state, [remote({from: 4, insert: '!'}, 4)]).state);
    record('local edit', state.update({changes: {from: 1, to: 2, insert: 'X'}}).state);
    record('empty receipt with pending local', receiveUpdates(state, []).state);
    record('peer identity edit with pending local', receiveUpdates(state, [remote([], 5)]).state);
    record('second local edit', state.update({changes: {from: 2, to: 3, insert: 'Y'}}).state);
    record('prefix echo', receiveUpdates(state, sendableUpdates(state).slice(0, 1)).state);
    record('final echo', receiveUpdates(state, sendableUpdates(state)).state);
    record('empty receipt after final echo', receiveUpdates(state, []).state);
} finally {
    rmSync(root, {recursive: true, force: true});
}
