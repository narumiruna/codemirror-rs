// node crates/parity-tests/tests/fixtures/collab_unit_effect_identity.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'collab-effect-identity-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {ChangeSet, EditorState, StateEffect} = await load('@codemirror/state');
    const {collab, rebaseUpdates, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const calls = [];
    const kinds = ['keep', 'replace', 'drop'];
    const types = kinds.map(kind => StateEffect.define({map(value, changes) {
        calls.push([kind, value, changes instanceof ChangeSet]);
        if (kind === 'keep') return value;
        if (kind === 'replace') return value + 1;
    }}));
    const effects = types.map((type, i) => type.of(42 + i));
    const local = EditorState.create({doc: 'ab', extensions: collab({clientID: 'a', sharedEffects: tr => tr.effects})})
        .update({effects}).state;
    const pending = sendableUpdates(local);
    const changes = ChangeSet.of({from: 1, insert: 'P'}, 2);
    for (const mode of ['receive', 'rebaseFull', 'rebaseDescription', 'direct']) {
        calls.length = 0;
        const peer = {clientID: 'b', changes: mode === 'rebaseDescription' ? changes.desc : changes};
        const mapped = mode === 'direct' ? StateEffect.mapEffects(effects, changes.desc) : mode === 'receive'
            ? sendableUpdates(receiveUpdates(local, [peer]).state)[0].effects
            : rebaseUpdates(pending, [peer])[0].effects;
        const result = mapped.map(effect => {
            const index = types.findIndex(type => effect.is(type));
            return [kinds[index], effect.value, effect === effects[index]];
        });
        assert.deepEqual(result, [['keep', 42, true], ['replace', 44, false]]);
        console.log(JSON.stringify({mode, calls, result}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
