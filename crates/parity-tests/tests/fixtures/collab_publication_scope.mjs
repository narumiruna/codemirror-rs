// node crates/parity-tests/tests/fixtures/collab_publication_scope.mjs <archive-root>
import assert from 'node:assert/strict';
import {accessSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const archives = resolve(process.argv[2]);
for (const file of ['@codemirror__collab/collab-6.1.1.tgz', '@codemirror__state/state-6.7.6.tgz',
    '@marijn__find-cluster-break/find-cluster-break-1.0.4.tgz']) accessSync(join(archives, file));
const root = mkdtempSync(join(tmpdir(), 'collab-publication-scope.'));
try {
    const {load} = pinnedModules(archives, root);
    const {ChangeSet, EditorState, StateEffect, Text, Transaction} = await load('@codemirror/state');
    const {collab, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const mark = StateEffect.define();
    const source = 'é🦊z';
    const wrongBase = Text.of([`${source}x`]);
    const scope = changes => {
        let bound = false;
        try {
            changes.apply(wrongBase);
        } catch (e) {
            assert(e instanceof RangeError);
            bound = true;
        }
        return {wire: changes.toJSON(), bound};
    };
    for (const [name, spec] of [
        ['raw insertion', {changes: {from: 4, insert: 'λ'}}],
        ['raw effect only', {}],
        ['raw filter replacement', {changes: {from: 4, insert: '!'}, annotations: Transaction.userEvent.of('fixture.draft')}],
        ['split wire deletion', {changes: ChangeSet.fromJSON([[1], [2], 1])}],
    ]) {
        const hooks = [];
        let state = EditorState.create({doc: source, extensions: [
            collab({clientID: 'a', startVersion: 7, sharedEffects(tr) {
                const observed = scope(tr.changes);
                hooks.push(observed);
                return observed.bound ? [mark.of('scoped')] : [];
            }}),
            EditorState.transactionFilter.of(tr => tr.isUserEvent('fixture.draft') ?
                {changes: {from: 0, to: 1, insert: 'é'}} : tr),
        ]});
        state = state.update(spec).state;
        const pending = sendableUpdates(state).map(update => ({wire: update.changes.toJSON(),
            origin: scope(update.origin.changes), marks: update.effects.map(effect => effect.value)}));
        state = receiveUpdates(state, sendableUpdates(state)).state;
        console.log(JSON.stringify({name, source, hooks, pending, text: state.doc.toString(),
            version: getSyncedVersion(state), afterEcho: sendableUpdates(state).length}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
