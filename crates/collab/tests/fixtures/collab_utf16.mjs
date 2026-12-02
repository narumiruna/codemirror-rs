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
    const submissions = new Map();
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
    function save(name, id, count) {
        const state = clients.get(id).state;
        const base = getSyncedVersion(state);
        const queue = sendableUpdates(state).slice(0, count).map(u => [u.clientID, wire(u.changes)]);
        assert.equal(queue.length, count);
        submissions.set(name, {base, queue});
        row('save', name, id, base, count);
    }
    function accept(name, expectedCount) {
        const {base, queue} = submissions.get(name);
        const version = startVersion + log.length;
        const accepted = rebaseUpdates(queue.map(decode), log.slice(base - startVersion).map(decode));
        assert.equal(accepted.length, expectedCount);
        const entries = accepted.map(u => [u.clientID, wire(u.changes)]);
        for (const entry of entries) {
            log.push(entry);
            authority = decode(entry).changes.apply(authority);
        }
        row('accept', name, version, text(authority), ...entries.map(([, json]) => json));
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
    edit('b', {from: 6, insert: '!'}); // Uses the result of the preceding edit.
    save('a-first', 'a', 1);
    accept('a-first', 1);
    receive('a', 1); // Partial acknowledgement, with a second edit still local.
    save('a-second', 'a', 1);
    accept('a-second', 1);
    receive('a', 1);
    save('b-first', 'b', 1);
    accept('b-first', 1); // A stale submission across two peers.
    save('b-queue', 'b', 3);
    receive('b', 3); // Two peers, then an own echo, with two more edits to rebase.
    receive('a', 1);
    edit('a', {from: 0, to: 1, insert: 'A'}); // Keep equal-text edit geometry.
    save('a-third', 'a', 1);
    accept('a-third', 1);
    receive('a', 1);
    receive('b', 1);
    accept('b-queue', 2); // Skip the accepted head and map the rest in order.
    accept('b-first', 0); // Retry a shorter prefix after the whole queue was accepted.
    accept('b-queue', 0); // Retry the whole original queue from its old version.
    receive('a', 2);
    receive('b', 2);

    for (const {state} of clients.values()) {
        assert(state.doc.eq(authority));
        assert.equal(getSyncedVersion(state), startVersion + log.length);
        assert.equal(sendableUpdates(state).length, 0);
    }
    assert.deepEqual(authority.toJSON(), ['A\udc01!\ud802\nZ', '\udc03!']);

    // A full history entry maps through a submitted identity with mapDesc,
    // joining split inserts before composing the next peer edit.
    const over = [
        ['b', '[[0,"\\ud800"],[0,"B"],1]'],
        ['a', '[3]'],
        ['d', '[1,[0,"Z"],[2]]'],
    ].map(decode);
    const queue = [['a', '[1]'], ['a', '[[0,"!"],1]']].map(decode);
    const rebased = rebaseUpdates(queue, over);
    assert.equal(rebased.length, 1);
    const expected = '[[0,"!"],2]';
    assert.equal(wire(rebased[0].changes), expected);
    assert.notEqual(wire(rebaseUpdates(queue, over.map(u => ({...u, changes: u.changes.desc})))[0].changes), expected);
    row('identity-rebase', text(Text.of(['a'])), ...over.map(u => wire(u.changes)),
        ...queue.map(u => wire(u.changes)), expected);

    const zeroGap = [decode(['b', '[1,0]'])];
    assert.throws(() => rebaseUpdates([decode(['a', '[1,[0,"!"]]'])], zeroGap), /Mismatched change set lengths/);
    const matched = rebaseUpdates([decode(['a', '[1,[0,"!"],0]'])], zeroGap);
    assert.equal(wire(matched[0].changes), '[1,[0,"!"]]');
} finally {
    rmSync(root, {recursive: true, force: true});
}
