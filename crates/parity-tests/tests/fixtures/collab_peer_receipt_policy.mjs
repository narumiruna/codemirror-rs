// Replay with: node crates/parity-tests/tests/fixtures/collab_peer_receipt_policy.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'collab-peer-receipt-policy.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, Transaction} = await load('@codemirror/state');
    const {collab, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const {history, redoDepth, undo, undoDepth} = await load('@codemirror/commands');
    let state = EditorState.create({doc: 'é🦊x', extensions: [collab({clientID: 'a', startVersion: 7}), history()]});
    const peer = {clientID: 'b', changes: state.changes({from: 0, to: 1, insert: '猫'})};
    const dispatch = tr => { state = tr.state; };
    function record(name) {
        console.log(JSON.stringify({name, doc: state.doc.toString(), version: getSyncedVersion(state),
            depth: [undoDepth(state), redoDepth(state)], pending: sendableUpdates(state).map(update => update.changes.toJSON())}));
    }
    dispatch(state.update({changes: {from: 3, insert: '!'}, userEvent: 'input.type'}));
    record('local');
    const receipt = receiveUpdates(state, [peer]);
    assert.equal(receipt.annotation(Transaction.remote), true);
    assert.equal(receipt.annotation(Transaction.addToHistory), false);
    dispatch(receipt);
    record('peer');
    assert.ok(undo({state, dispatch}));
    record('undo local');
    dispatch(receiveUpdates(state, sendableUpdates(state)));
    record('echo');
} finally {
    rmSync(root, {recursive: true, force: true});
}
