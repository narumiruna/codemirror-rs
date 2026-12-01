// node crates/collab/tests/fixtures/collab_utf16.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-collab-utf16.'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {collab, getSyncedVersion, rebaseUpdates, receiveUpdates, sendableUpdates} =
        await load('@codemirror/collab');
    const {ChangeSet, EditorState, Text} = await load('@codemirror/state');

    const startVersion = 7;
    let authority = Text.of(['A😀Z']);
    const log = [];
    const clients = new Map(['a', 'b'].map(id => [id, {
        confirmed: authority,
        state: EditorState.create({doc: authority, extensions: collab({clientID: id, startVersion})}),
    }]));
    const row = (...fields) => console.log(fields.join('\t'));
    const text = doc => JSON.stringify(doc.toJSON());
    const wire = changes => JSON.stringify(changes.toJSON());
    const decode = ([clientID, changes]) => ({clientID, changes: ChangeSet.fromJSON(JSON.parse(changes))});
    function record(id) {
        const {state, confirmed} = clients.get(id);
        let reconstructed = confirmed;
        const queue = sendableUpdates(state).map(({clientID, changes}) => {
            const encoded = wire(changes);
            reconstructed = decode([clientID, encoded]).changes.apply(reconstructed);
            return {clientID, changes: JSON.parse(encoded)};
        });
        assert(reconstructed.eq(state.doc));
        row('replica', id, getSyncedVersion(state), text(confirmed), text(state.doc), JSON.stringify(queue));
    }
    function edit(id, spec) {
        const client = clients.get(id);
        const tr = client.state.update({changes: spec});
        client.state = tr.state;
        row('edit', id, wire(tr.changes));
        record(id);
    }
    function acceptHead(id) {
        const state = clients.get(id).state;
        const base = getSyncedVersion(state);
        const [head] = sendableUpdates(state);
        const submitted = decode([head.clientID, wire(head.changes)]);
        const [accepted] = rebaseUpdates([submitted], log.slice(base - startVersion).map(decode));
        const entry = [accepted.clientID, wire(accepted.changes)];
        row('accept', startVersion + log.length, ...entry);
        log.push(entry);
        authority = decode(entry).changes.apply(authority);
    }
    function receive(id, count) {
        const client = clients.get(id);
        const version = getSyncedVersion(client.state);
        const from = version - startVersion;
        const updates = log.slice(from, from + count).map(decode);
        assert.equal(updates.length, count);
        row('receive', id, version, count);
        client.state = receiveUpdates(client.state, updates).state;
        for (const update of updates) client.confirmed = update.changes.apply(client.confirmed);
        record(id);
    }

    row('start', startVersion, text(authority));
    record('a');
    record('b');
    // Replace different halves of one pair. Keep the result ill-formed even
    // when both edits are present. A's edit shifts B's original position.
    edit('a', {from: 1, to: 2, insert: Text.of(['\udc01!'])});
    edit('a', {from: 4, to: 5, insert: Text.of(['\nZ'])}); // Content LF.
    edit('b', {from: 2, to: 3, insert: Text.of(['\ud802'])});
    edit('b', {from: 4, insert: Text.of(['', '\udc03'])}); // Stored break.
    acceptHead('a');
    receive('a', 1); // Partial acknowledgement, with a second edit still local.
    acceptHead('a');
    receive('a', 1);
    acceptHead('b'); // Authority uses pinned rebaseUpdates on a stale submission.
    receive('b', 3); // Two peers, then an own echo, with one more edit to rebase.
    receive('a', 1);
    acceptHead('b');
    receive('a', 1);
    receive('b', 1);

    for (const {state} of clients.values()) {
        assert(state.doc.eq(authority));
        assert.equal(getSyncedVersion(state), startVersion + log.length);
        assert.equal(sendableUpdates(state).length, 0);
    }
    assert.deepEqual(authority.toJSON(), ['A\udc01!\ud802\nZ', '\udc03']);
} finally {
    rmSync(root, {recursive: true, force: true});
}
