// node crates/collab/tests/fixtures/collab_generated_id.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(realpathSync(tmpdir()), 'collab-generated-id.'));
const random = Math.random;
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {EditorState, StateEffect} = await load('@codemirror/state');
    const {collab, getClientID, sendableUpdates} = await load('@codemirror/collab');
    const create = extensions => EditorState.create({doc: 'x', extensions});
    const make = sample => {
        Math.random = () => sample;
        return collab();
    };
    for (const [sample, id] of [[0, '0'], [35.5 / 1e9, 'z'], [36.5 / 1e9, '10'],
        [1 - Number.EPSILON / 2, 'gjdgxr']]) {
        const extension = make(sample);
        Math.random = () => { throw new Error('the extension already has its ID'); };
        assert.equal(getClientID(create(extension)), id);
        assert.equal(getClientID(create(extension)), id);
    }

    const first = make(35.5 / 1e9);
    const second = make(36.5 / 1e9);
    assert.equal(getClientID(create([first, second])), 'z');
    for (const clientID of ['Peer-🦊', '']) {
        assert.equal(getClientID(create([first, collab({clientID})])), clientID);
    }

    let state = create([]);
    assert.equal(getClientID(state), '');
    state = state.update({changes: {from: 1, insert: '!'}, effects: StateEffect.appendConfig.of(first)}).state;
    assert.equal(getClientID(state), 'z');
    state = state.update({changes: {from: 2, insert: '?'}}).state;
    assert.deepEqual(sendableUpdates(state).map(update => update.clientID), ['', 'z']);
    console.log('Generated IDs: edge values, reuse, precedence, explicit IDs, and attachment passed');
} finally {
    Math.random = random;
    rmSync(root, {recursive: true, force: true});
}
