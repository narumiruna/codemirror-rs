// Replay: node crates/parity-tests/tests/fixtures/collab_local_scope.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'collab-local-scope.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {collab, getClientID, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const {ChangeSet, EditorState, StateEffect, Text} = await load('@codemirror/state');
    const source = 'é🦊z';
    const unrelated = Text.of([source + 'x']);
    const mark = StateEffect.define();
    function scope(changes) {
        let rejectsWrongLength = false;
        try {
            changes.apply(unrelated);
        } catch (error) {
            assert.ok(error instanceof RangeError);
            rejectsWrongLength = true;
        }
        return {wire: changes.toJSON(), empty: changes.empty, rejectsWrongLength};
    }
    const insert = {from: source.length, insert: 'λ'};
    for (const [name, changes] of [
        ['raw insertion', insert],
        ['raw effect only', undefined],
        ['bound effect only', ChangeSet.fromJSON([4])],
        ['split unchanged sections', ChangeSet.fromJSON([1, 2, 1])],
        ['rejected edit', insert],
    ]) {
        const hooks = [];
        const observe = (name, tr) => hooks.push([name, scope(tr.changes)]);
        const start = EditorState.create({doc: source, extensions: [
            collab({clientID: 'local', startVersion: 11, sharedEffects(tr) {
                observe('shared effects', tr);
                return [mark.of(tr.changes.empty)];
            }}),
            EditorState.changeFilter.of(tr => {
                observe('change filter', tr);
                return name !== 'rejected edit';
            }),
            EditorState.transactionFilter.of(tr => {
                observe('transaction filter', tr);
                return tr;
            }),
            EditorState.transactionExtender.of(tr => {
                observe('extender', tr);
                return null;
            }),
        ]});
        const edited = start.update({changes}).state;
        const pending = sendableUpdates(edited);
        assert.equal(pending.length, 1);
        const beforeEcho = hooks.splice(0);
        const echoed = receiveUpdates(edited, pending).state;
        console.log(JSON.stringify({name, hooks: beforeEcho, text: edited.doc.toString(), client: getClientID(edited),
            baseVersion: getSyncedVersion(edited), echoVersion: getSyncedVersion(echoed),
            echoPending: sendableUpdates(echoed).length, update: scope(pending[0].changes),
            origin: scope(pending[0].origin.changes), mark: pending[0].effects[0].value}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
