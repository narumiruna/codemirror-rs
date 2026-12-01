// node crates/parity-tests/tests/fixtures/collab_receipt_replacement.mjs <archive-root>
import assert from 'node:assert/strict';
import {accessSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const archives = resolve(process.argv[2]);
for (const file of ['@codemirror__collab/collab-6.1.1.tgz', '@codemirror__state/state-6.7.6.tgz',
    '@marijn__find-cluster-break/find-cluster-break-1.0.4.tgz']) accessSync(join(archives, file));
const root = mkdtempSync(join(tmpdir(), 'collab-receipt-replacement.'));
try {
    const {load} = pinnedModules(archives, root);
    const {EditorState, StateEffect, Transaction} = await load('@codemirror/state');
    const {collab, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const mark = StateEffect.define();
    let replacement;
    let shares = 0;
    let state = EditorState.create({doc: 'é🦊a', extensions: [
        collab({clientID: 'a', startVersion: 7, sharedEffects(tr) {
            shares++;
            return tr.effects.filter(effect => effect.is(mark));
        }}),
        EditorState.transactionFilter.of(tr => replacement == null ? tr : {
            changes: replacement === 14 ? {from: 3, insert: 'λ'} :
                replacement === 15 ? {from: 0, to: 1, insert: 'é'} : undefined,
            annotations: Transaction.time.of(replacement),
            selection: {anchor: 3}, effects: mark.of(replacement),
        }),
    ]});
    const snapshot = name => {
        const head = state.selection.main.head;
        console.log(JSON.stringify({name, doc: state.doc.toString(),
            selection: Buffer.byteLength(state.doc.sliceString(0, head)),
            version: getSyncedVersion(state), shares,
            pending: sendableUpdates(state).map(update => [update.clientID, update.changes.toJSON(),
                update.effects.map(effect => effect.value), update.origin.annotation(Transaction.time)]),
        }));
        shares = 0;
    };
    state = state.update({changes: {from: state.doc.length, insert: '!'}, annotations: Transaction.time.of(11)}).state;
    const [echo] = sendableUpdates(state);
    snapshot('local edit');
    replacement = 12;
    state = receiveUpdates(state, [echo]).state;
    assert.equal(sendableUpdates(state)[0], echo);
    snapshot('acknowledgement replaced by local metadata');
    replacement = 13;
    state = receiveUpdates(state, []).state;
    snapshot('empty receipt replaced by local metadata');
    replacement = 14;
    state = receiveUpdates(state, [echo]).state;
    assert.equal(sendableUpdates(state)[0], echo);
    snapshot('acknowledgement replaced by a local text edit');
    replacement = 15;
    state = receiveUpdates(state, []).state;
    snapshot('empty receipt replaced by a same-text edit');
    replacement = undefined;
    state = receiveUpdates(state, [echo]).state;
    snapshot('retry acknowledgement');
    state = receiveUpdates(state, sendableUpdates(state)).state;
    snapshot('acknowledge replacement edits and effects');
} finally {
    rmSync(root, {recursive: true, force: true});
}
