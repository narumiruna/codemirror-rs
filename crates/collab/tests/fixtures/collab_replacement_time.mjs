// node crates/collab/tests/fixtures/collab_replacement_time.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'collab-replacement-time.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {EditorState, StateEffect, StateField, Transaction} = await load('@codemirror/state');
    const {collab, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const observed = StateField.define({
        create: () => null,
        update: (old, tr) => tr.isUserEvent('publish') ? tr.annotation(Transaction.time) : old,
    });
    const mark = StateEffect.define();
    const label = value => value == null ? 'missing' : value === 0 || value === 19 ? value : 'epoch';
    for (const name of ['text replacement', 'effect-only replacement', 'explicit zero', 'unchanged draft']) {
        const state = EditorState.create({doc: 'é🦊x', extensions: [
            observed,
            collab({clientID: 'a', startVersion: 7, sharedEffects: tr => [mark.of(tr.state.field(observed))]}),
            EditorState.transactionFilter.of(tr => {
                if (!tr.isUserEvent('draft')) return tr;
                return {
                    changes: name === 'effect-only replacement' ? undefined : {from: 0, to: 1, insert: 'λ'},
                    userEvent: 'publish',
                    annotations: name === 'explicit zero' ? Transaction.time.of(0) : undefined,
                };
            }),
        ]});
        const local = state.update({
            changes: {from: 3, to: 4, insert: '!'},
            userEvent: name === 'unchanged draft' ? 'publish' : 'draft',
            annotations: Transaction.time.of(19),
        }).state;
        const queue = sendableUpdates(local);
        assert.equal(queue.length, 1);
        const [entry] = queue;
        const time = entry.origin.annotation(Transaction.time);
        const field = local.field(observed);
        const effect = entry.effects[0].value;
        const echo = receiveUpdates(local, queue).state;
        console.log([name, local.doc.toString(), JSON.stringify(entry.changes.toJSON()),
            label(time), label(field), label(effect), time === field && field === effect,
            getSyncedVersion(echo), sendableUpdates(echo).length].join('\t'));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
