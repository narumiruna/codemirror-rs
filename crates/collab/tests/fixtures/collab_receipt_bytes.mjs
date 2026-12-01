// node crates/collab/tests/fixtures/collab_receipt_bytes.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'collab-receipt-bytes.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {ChangeSet, EditorState, StateEffect, StateField} = await load('@codemirror/state');
    const {collab, getSyncedVersion, receiveUpdates} = await load('@codemirror/collab');
    for (const [name, wire] of [
        ['replacement', [[1, '猫'], 3]],
        ['split insert and delete', [1, [0, 'é'], [0, '猫'], [2], 1]],
    ]) {
        let updates = 0, creates = 0;
        const observer = StateField.define({create: () => null, update: () => { updates++; return null; }});
        const added = StateField.define({create: () => { creates++; return null; }, update: value => value});
        const state = EditorState.create({doc: 'é🦊x', extensions: [observer, collab({clientID: 'a', startVersion: 7})]});
        const effects = name === 'replacement' ? [] : [StateEffect.appendConfig.of(added)];
        const result = receiveUpdates(state, [{clientID: 'b', changes: ChangeSet.fromJSON(wire), effects}]).state;
        console.log([name, result.doc.toString(), getSyncedVersion(result), updates, creates].join('\t'));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
