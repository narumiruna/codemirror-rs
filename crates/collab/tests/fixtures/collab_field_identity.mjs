// node crates/collab/tests/fixtures/collab_field_identity.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(realpathSync(tmpdir()), 'collab-field-identity.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {ChangeSet, Compartment, EditorState, StateEffect} = await load('@codemirror/state');
    const {collab, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const slot = new Compartment();
    const first = StateEffect.define();
    const second = StateEffect.define();
    const calls = [];
    const share = (label, type) => tr => {
        calls.push(label);
        return tr.effects.filter(e => e.is(type));
    };
    const oldPolicy = share('old', first);
    const newPolicy = share('new', second);
    const config = (startVersion, sharedEffects) => collab({clientID: 'a', startVersion, sharedEffects});
    const initial = config(7, oldPolicy);
    // This pin returns the StateField as the first item of the extension.
    const field = initial[0];
    let state = EditorState.create({doc: 'é🦊x', extensions: slot.of(initial)});
    function step(name, transaction) {
        const before = state.field(field);
        state = transaction(state).state;
        console.log([name, before === state.field(field), sendableUpdates(state).length,
            getSyncedVersion(state), state.doc.toString(), calls.splice(0).join(',') || '-'].join('\t'));
    }
    step('selection', s => s.update({selection: {anchor: 1}}));
    step('unshared effect', s => s.update({effects: second.of(1)}));
    step('start version', s => s.update({effects: slot.reconfigure(config(99, oldPolicy))}));
    step('shared effect', s => s.update({effects: first.of(1)}));
    step('peer edit', s => receiveUpdates(s, [{clientID: 'b', changes: ChangeSet.of({from: 1, insert: '猫'}, 4)}]));
    step('echo', s => receiveUpdates(s, sendableUpdates(s)));
    step('empty receipt', s => receiveUpdates(s, []));
    step('share policy', s => s.update({effects: slot.reconfigure(config(99, newPolicy))}));
    step('new shared effect', s => s.update({effects: second.of(1)}));
    step('selection after change', s => s.update({selection: {anchor: 0}}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
