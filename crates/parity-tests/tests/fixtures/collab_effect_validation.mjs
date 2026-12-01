// Replay with: node crates/parity-tests/tests/fixtures/collab_effect_validation.mjs <archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), 'collab-effect-validation.'));
try {
    const {load, pins} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    for (const name of ['@codemirror/collab', '@codemirror/state', '@marijn/find-cluster-break']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const path = join(archives, name.replace('/', '__'), file);
        assert(existsSync(path), `missing local archive: ${path}`);
    }
    const {ChangeSet, EditorState, MapMode, StateEffect} = await load('@codemirror/state');
    const {collab, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const source = 'é🦊z';
    const version = 7;
    const edit = (client, changes, marks = []) => ({client, changes, marks});
    const local = [edit('a', [4, [0, '!']], [['local head', 5]]),
        edit('a', [3, [1, 'Y'], 1], [['local tail', 4]])];
    const prefix = [edit('b', [[0, '猫'], 4], [['first peer', 1]]),
        edit('b', [5]),
        edit('c', [2, [2], 1], [['second peer', 3]])];
    const good = edit('a', [3, [0, '!']], [['ignored echo', 4]]);
    const tail = edit('a', [2, [1, 'Y'], 1]);
    const wrong = edit('a', [3, [0, '?']], [['ignored echo', 4]]);

    function record(name, batch, nativeRejection = null) {
        let calls = [];
        const mark = StateEffect.define({map([label, pos], changes) {
            calls.push([label, changes.empty]);
            const mapped = changes.mapPos(pos, 1, MapMode.TrackDel);
            return mapped === null ? undefined : [label, mapped];
        }});
        const decode = ({client, changes, marks}) => ({
            clientID: client, changes: ChangeSet.fromJSON(changes), effects: marks.map(value => mark.of(value)),
        });
        const values = (effects, doc) => effects.map(({value: [label, pos]}) =>
            [label, Buffer.byteLength(doc.sliceString(0, pos))]);
        const base = EditorState.create({doc: source, extensions: collab({
            clientID: 'a', startVersion: version, sharedEffects: tr => tr.effects,
        })});
        const state = local.map(decode).reduce((state, spec) => state.update(spec).state, base);
        const updates = batch.map(decode);
        const authority = updates.reduce((doc, {changes}) => changes.apply(doc), base.doc);
        calls = [];
        const receipt = receiveUpdates(state, updates);
        let doc = authority;
        const pending = sendableUpdates(receipt.state).map(({changes, effects, origin}) => {
            doc = changes.apply(doc);
            return {changes: changes.toJSON(), marks: values(effects, doc), origin: origin != null};
        });
        console.log(JSON.stringify({name, source, version, local, batch, nativeRejection,
            authority: authority.toString(), calls, text: receipt.state.doc.toString(),
            synced: getSyncedVersion(receipt.state), marks: values(receipt.effects, receipt.state.doc), pending}));
    }

    record('checked echo with a mapped tail', [...prefix, good]);
    // The pinned package accepts echoes by ID. Native rejects these batches
    // without mapping effects or committing any part of the receipt.
    record('wrong bytes after peer effects', [...prefix, wrong], 'bytes');
    record('extra reserved ID after two valid echoes', [...prefix, good, tail,
        edit('a', [4, [0, '?']])], 'unexpected');
} finally {
    rmSync(root, {recursive: true, force: true});
}
