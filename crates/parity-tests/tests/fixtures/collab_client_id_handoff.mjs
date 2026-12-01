// node crates/parity-tests/tests/fixtures/collab_client_id_handoff.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(realpathSync(tmpdir()), 'collab-client-id-handoff.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {ChangeSet, Compartment, EditorState, Transaction} = await load('@codemirror/state');
    const {collab, getClientID, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const slot = new Compartment();
    const config = (clientID, startVersion) => collab({clientID, startVersion});
    let state = EditorState.create({doc: 'é🦊x', extensions: slot.of(config('old', 7))});
    let authority = state.doc;
    const origins = new Map();
    const steps = [
        ['first local edit', {changes: [4, [0, '!']], time: 11}],
        ['second local edit', {changes: [[0, '?'], 5], time: 12}],
        ['adopt an unused local ID', {client: 'new', startVersion: 99}],
        ['empty receipt does not relabel', {batch: []}],
        // The previous owner of `new` stopped sending before this handoff.
        // The authority accepted this edit before the new owner could submit.
        ['historical peer edit and old head echo', {batch: [
            ['new', [[0, 'β'], 4]], ['old', [5, [0, '!']]],
        ]}],
        ['acknowledge the relabeled tail', {echo: true}],
    ];
    for (const [name, action] of steps) {
        let tr;
        if (action.batch || action.echo) {
            const updates = action.echo ? sendableUpdates(state) : action.batch.map(([clientID, wire]) => ({
                clientID, changes: ChangeSet.fromJSON(wire),
            }));
            tr = receiveUpdates(state, updates);
            for (const update of updates) authority = update.changes.apply(authority);
        } else if (action.client) {
            tr = state.update({effects: slot.reconfigure(config(action.client, action.startVersion))});
        } else {
            tr = state.update({changes: ChangeSet.fromJSON(action.changes), annotations: Transaction.time.of(action.time)});
        }
        state = tr.state;
        let optimistic = authority;
        const pending = sendableUpdates(state).map(({clientID, changes, origin}) => {
            const time = origin.annotation(Transaction.time);
            assert.equal(origin, origins.get(time) ?? origin);
            origins.set(time, origin);
            optimistic = changes.apply(optimistic);
            return [clientID, changes.toJSON(), time];
        });
        assert.equal(optimistic.toString(), state.doc.toString());
        console.log(JSON.stringify({name, action, client: getClientID(state), version: getSyncedVersion(state),
            doc: state.doc.toString(), authority: authority.toString(), pending,
            remote: tr.annotation(Transaction.remote) === true}));
    }
    assert.equal(sendableUpdates(state).length, 0);
    assert.equal(state.doc.toString(), authority.toString());
} finally {
    rmSync(root, {recursive: true, force: true});
}
