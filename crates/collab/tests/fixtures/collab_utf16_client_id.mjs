// From the repository root:
// node crates/collab/tests/fixtures/collab_utf16_client_id.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(realpathSync(tmpdir()), 'collab-utf16-client-id.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState} = await load('@codemirror/state');
    const {collab, getClientID, getSyncedVersion, rebaseUpdates, receiveUpdates, sendableUpdates} =
        await load('@codemirror/collab');
    const units = id => id.split('').map(unit => unit.charCodeAt(0).toString(16)).join(',');
    const wire = updates => JSON.stringify(updates.map(update => update.changes.toJSON()));
    const queueIds = updates => updates.map(update => units(update.clientID)).join(';');
    for (const [name, local, peer] of [
        ['distinct', '\ud800', '\ud801'],
        ['replacement', '\ufffd', '\ufffd'],
    ]) {
        const startVersion = 0;
        const editor = clientID => EditorState.create({doc: '', extensions: collab({clientID, startVersion})});
        const edit = (state, insert) => state.update({changes: {from: 0, insert}}).state;
        const edited = edit(editor(local), 'A');
        const peerState = edit(editor(peer), 'B');
        const pending = sendableUpdates(edited);
        const over = sendableUpdates(peerState);
        assert.equal(getClientID(edited), local);
        assert.equal(pending[0].clientID, local);
        assert.equal(getClientID(peerState), peer);
        assert.equal(over[0].clientID, peer);
        const result = receiveUpdates(edited, over).state;
        const queue = sendableUpdates(result);
        const rebased = rebaseUpdates(pending, over);
        const described = rebaseUpdates(pending, over.map(({clientID, changes}) => ({clientID, changes: changes.desc})));
        console.log([
            name, startVersion, units(local), units(peer), wire(pending), wire(over),
            result.doc.toString(), getSyncedVersion(result), units(getClientID(result)),
            queueIds(queue), wire(queue), queueIds(rebased), wire(rebased), wire(described),
        ].join('\t'));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
