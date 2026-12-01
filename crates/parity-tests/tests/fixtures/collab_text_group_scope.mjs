// Replay with Node and the directory of local pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'collab-text-group-scope.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {ChangeSet, EditorState} = await load('@codemirror/state');
    const {collab, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const start = EditorState.create({doc: 'é🦊', extensions: collab({clientID: 'a', startVersion: 7})});
    const checkpoint = start.update({changes: {from: start.doc.length, insert: '猫'}}).state;
    const inserted = checkpoint.update({changes: {from: 0, insert: 'ni'}});
    for (const [name, replacement] of [['commit', '你好'], ['cancel', '']]) {
        const provisional = inserted.state.update({changes: {from: 0, to: 2, insert: replacement}});
        const composed = inserted.changes.compose(provisional.changes);
        // The native group replaces its private revisions. Upstream supplies the
        // equivalent one-step edit and an empty receipt for the resulting document.
        const grouped = provisional.state.doc.eq(checkpoint.doc) ? ChangeSet.empty(checkpoint.doc.length) : composed;
        const state = checkpoint.update({changes: grouped}).state;
        const receipt = receiveUpdates(state, []);
        assert.throws(() => grouped.apply(start.doc), RangeError);
        assert.throws(() => receipt.changes.apply(start.doc), RangeError);
        if (replacement) {
            assert.throws(() => grouped.apply(state.doc), RangeError);
            assert.throws(() => receipt.changes.apply(checkpoint.doc), RangeError);
        }
        console.log(JSON.stringify({name, doc: receipt.state.doc.toString(), grouped: grouped.toJSON(),
            receipt: receipt.changes.toJSON(), version: getSyncedVersion(receipt.state),
            pending: sendableUpdates(receipt.state).map(u => u.changes.toJSON())}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
