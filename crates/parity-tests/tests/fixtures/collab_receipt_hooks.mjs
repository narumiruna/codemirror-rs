// node crates/parity-tests/tests/fixtures/collab_receipt_hooks.mjs <archive-root> \
//   > crates/parity-tests/tests/fixtures/collab_receipt_hooks.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {createRequire} from 'node:module';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(realpathSync(tmpdir()), 'collab-receipt-hooks.'));
const realNow = Date.now;
try {
    const {install, load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const name = '@codemirror/collab';
    assert.equal(pins.get(name).version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const cm = await load(name);
    const exports = ['collab', 'getClientID', 'getSyncedVersion', 'rebaseUpdates', 'receiveUpdates', 'sendableUpdates'];
    assert.deepEqual(Object.keys(cm), exports);
    assert.deepEqual(Object.keys(createRequire(install(name).path)(name)).sort(), exports);
    const {ChangeSet, EditorState, StateEffect, StateField, Transaction} = await load('@codemirror/state');
    const mark = StateEffect.define();
    const marks = effects => effects.filter(effect => effect.is(mark)).map(effect => effect.value);
    const metadata = tr => [tr.annotation(Transaction.remote) === true, tr.annotation(Transaction.addToHistory) !== false];
    const timestamp = tr => tr.annotation(Transaction.time);
    const seen = StateField.define({create: () => null, update: (_, tr) => ({
        metadata: [metadata(tr), marks(tr.effects)], time: timestamp(tr),
    })});
    let hooks; // change filter, transaction filter, extender, sharing
    let now = 1_700_000_000_000;
    const localTime = 19;
    Date.now = () => now;
    let state = EditorState.create({doc: 'é🦊a', extensions: [
        cm.collab({clientID: 'a', startVersion: 7, sharedEffects(tr) {
            hooks[3].push(timestamp(tr));
            return tr.effects.filter(effect => effect.is(mark));
        }}),
        seen,
        EditorState.changeFilter.of(tr => { hooks[0].push(timestamp(tr)); return true; }),
        EditorState.transactionFilter.of(tr => { hooks[1].push(timestamp(tr)); return tr; }),
        EditorState.transactionExtender.of(tr => {
            hooks[2].push(timestamp(tr));
            return {effects: mark.of(metadata(tr)[0] ? 'remote extension' : 'extension')};
        }),
    ]});

    function step(name, transaction) {
        hooks = [[], [], [], []];
        const expectedTime = name === 'local' ? localTime : now;
        const tr = transaction();
        const beforeApply = hooks.slice(0, 3).map(times => times.length);
        // Upstream resolves hooks at construction. Native runs them at dispatch.
        assert.equal(timestamp(tr), expectedTime);
        now += 100;
        state = tr.state;
        assert.deepEqual(beforeApply, hooks.slice(0, 3).map(times => times.length));
        for (const time of hooks.flat()) assert.equal(time, expectedTime, name);
        assert.equal(state.field(seen).time, expectedTime);
        console.log(JSON.stringify({name, hooks: hooks.map(times => times.length), seen: state.field(seen).metadata,
            timed: Number.isInteger(state.field(seen).time),
            text: state.doc.toString(), version: cm.getSyncedVersion(state),
            pending: cm.sendableUpdates(state).map(u => [u.clientID, u.changes.toJSON(), marks(u.effects), u.origin.annotation(Transaction.userEvent), timestamp(u.origin)]),
        }));
    }
    step('local', () => state.update({changes: {from: state.doc.length, insert: '!'}, userEvent: 'input', annotations: Transaction.time.of(localTime)}));
    step('empty with pending', () => cm.receiveUpdates(state, []));
    step('effect-only peer', () => cm.receiveUpdates(state, [{clientID: 'b', changes: ChangeSet.empty(4), effects: [mark.of('peer')]}]));
    step('acknowledge', () => cm.receiveUpdates(state, cm.sendableUpdates(state)));
    step('empty without pending', () => cm.receiveUpdates(state, []));
} finally {
    Date.now = realNow;
    rmSync(root, {recursive: true, force: true});
}
