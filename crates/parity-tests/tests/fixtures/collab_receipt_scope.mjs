// node crates/parity-tests/tests/fixtures/collab_receipt_scope.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'collab-receipt-scope.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const cm = await load('@codemirror/collab');
    const {ChangeSet, EditorState, Text, Transaction} = await load('@codemirror/state');
    function scope(tr) {
        const doc = tr.startState.doc;
        const wrongLength = doc.replace(0, 0, Text.of(['x']));
        let rejectsWrongLength = false;
        try {
            tr.changes.apply(wrongLength);
        } catch (error) {
            assert.ok(error instanceof RangeError);
            rejectsWrongLength = true;
        }
        return {wire: tr.changes.toJSON(), rejectsWrongLength};
    }
    const hooks = [];
    const source = 'é🦊a';
    let state = EditorState.create({doc: source, extensions: [
        cm.collab({clientID: 'local', startVersion: 13}),
        EditorState.changeFilter.of(tr => { hooks.push(['change filter', scope(tr)]); return true; }),
        EditorState.transactionFilter.of(tr => { hooks.push(['transaction filter', scope(tr)]); return tr; }),
        EditorState.transactionExtender.of(tr => { hooks.push(['extender', scope(tr)]); return null; }),
    ]});
    state = state.update({changes: {from: state.doc.length, insert: '界'}}).state;
    function receive(name, updates) {
        hooks.length = 0;
        const tr = cm.receiveUpdates(state, updates);
        state = tr.state;
        console.log(JSON.stringify({name, scope: scope(tr), hooks, text: state.doc.toString(),
            remote: tr.annotation(Transaction.remote) === true, version: cm.getSyncedVersion(state),
            pending: cm.sendableUpdates(state).length}));
    }
    receive('no new updates with pending', []);
    receive('empty peer edit with pending', [{clientID: 'peer', changes: ChangeSet.empty(source.length)}]);
    receive('echo only', cm.sendableUpdates(state));
    receive('delete document', [{clientID: 'peer', changes: ChangeSet.of({from: 0, to: state.doc.length}, state.doc.length)}]);
    receive('no new updates on empty document', []);
} finally {
    rmSync(root, {recursive: true, force: true});
}
