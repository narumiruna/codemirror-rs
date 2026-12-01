// Replay with Node and the directory of local SHA-512-pinned archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'state-sequential-effect-mapping-'));
try {
    const loader = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(loader.pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(loader.pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {EditorState, StateEffect} = await loader.load('@codemirror/state');
    const events = [];
    const toBytes = pos => Buffer.byteLength('⭐😀bc'.slice(0, pos));
    const position = StateEffect.define({map([name, pos, passes], changes) {
        const mapped = changes.mapPos(pos);
        events.push([name, changes.empty, toBytes(changes.length), toBytes(changes.newLength), toBytes(mapped)]);
        if (!(name === 'drop' && changes.empty)) return [name, mapped, passes + 1];
    }});
    const tr = EditorState.create({doc: '😀bc'}).update(
        {changes: {from: 0, insert: '⭐'}, effects: position.of(['first', 4, 0])},
        {sequential: true, changes: {from: 3, to: 4, insert: 'B'}, selection: {anchor: 5},
            effects: [position.of(['second', 3, 0]), position.of(['drop', 3, 0])]},
        {sequential: true, effects: position.of(['last', 5, 0])},
    );
    console.log(JSON.stringify({events, effects: tr.effects.map(({value: [name, pos, passes]}) =>
        [name, toBytes(pos), passes]), doc: tr.newDoc.toString(), head: toBytes(tr.newSelection.main.head)}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
