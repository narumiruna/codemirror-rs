// Replay with: node crates/parity-tests/tests/fixtures/collab_outbound_base.mjs <archive-root>
import assert from 'node:assert/strict';
import {accessSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), 'collab-outbound-base.'));
try {
    const {load, pins} = pinnedModules(archives, root);
    for (const name of ['@codemirror/collab', '@codemirror/state', '@marijn/find-cluster-break']) {
        accessSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`));
    }
    const {EditorState, StateEffect} = await load('@codemirror/state');
    const {collab, rebaseUpdates, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const mark = StateEffect.define();
    const start = EditorState.create({doc: 'é🦊a', extensions: collab({clientID: 'a', startVersion: 7,
        sharedEffects: tr => tr.effects})});
    const local = start.update({changes: {from: 4, insert: 'λ'}}).state;
    const marked = local.update({effects: mark.of('local mark')}).state;
    const peer = {clientID: 'b', changes: start.changes({from: 0, insert: '猫'})};
    const authority = peer.changes.apply(start.doc);

    function record(name, update, base, wrongBase) {
        assert.throws(() => update.changes.apply(wrongBase), RangeError);
        console.log(JSON.stringify({name, base: base.toString(), wrongBase: wrongBase.toString(),
            client: update.clientID, wire: update.changes.toJSON(), result: update.changes.apply(base).toString(),
            hasOrigin: update.origin != null, effects: update.effects.map(effect => effect.value)}));
    }

    const [edit, effect] = sendableUpdates(marked);
    record('queued edit', edit, start.doc, local.doc);
    record('effect-only entry', effect, local.doc, start.doc);
    const [rebased, rebasedEffect] = rebaseUpdates([edit, effect], [peer]);
    const optimistic = rebased.changes.apply(authority);
    record('authority rebase', rebased, authority, optimistic);
    record('authority rebased effect-only entry', rebasedEffect, optimistic, authority);
    const [received, receivedEffect] = sendableUpdates(receiveUpdates(marked, [peer]).state);
    record('client rebase', received, authority, optimistic);
    record('client rebased effect-only entry', receivedEffect, optimistic, authority);
} finally {
    rmSync(root, {recursive: true, force: true});
}
