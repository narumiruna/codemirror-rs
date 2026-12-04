// node crates/parity-tests/tests/fixtures/collab_unit_stateful_mapper.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'collab-stateful-mapper-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2] ?? scratch), scratch);
    const {ChangeSet, EditorState, StateEffect, Text} = await load('@codemirror/state');
    const {collab, getSyncedVersion, rebaseUpdates, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const calls = [];
    const mark = StateEffect.define({map(value, changes) {
        const ranges = [];
        changes.iterChangedRanges((from, to, fromB, toB) => ranges.push([from, to, fromB, toB]), true);
        calls.push([value, changes.length, changes.newLength, ranges]);
        // The result depends on previous calls, even across different effects.
        return value === 'drop' ? undefined : `${value}:${calls.length}`;
    }});
    const original = Text.of(['a\ud800bc']);
    const entry = (client, wire, ...marks) => ({client, wire, marks});
    const local = [entry('me', '[1,[0,"P"],3]', 'own'), entry('me', '[3,[1],1]', 'one'), entry('me', '[4]', 'two')];
    const peer = entry('peer', '[[0,"X"],4]', 'in', 'drop');
    const decode = ({client, wire, marks}) => ({clientID: client, changes: ChangeSet.fromJSON(JSON.parse(wire)), effects: marks.map(mark.of.bind(mark))});
    const show = update => entry(update.clientID, JSON.stringify(update.changes.toJSON()), ...update.effects.map(e => e.value));
    for (const [name, echo, last, rejected] of [
        ['checked geometry', '[2,[0,"P"],3]', '[6,[0,"Y"]]', false],
        ['ignored echo geometry', '[2,[0,"?"],4]', '[6,[0,"Y"]]', false],
        ['invalid terminal peer', '[2,[0,"P"],3]', '[8,[0,"Y"]]', true],
    ]) {
        const history = [peer, entry('me', echo, 'ignore echo'), entry('peer', last, 'last')];
        const wire = history.map(decode);
        let state = EditorState.create({doc: original, extensions: collab({clientID: 'me', startVersion: 7, sharedEffects: tr => tr.effects})});
        for (const {changes, effects} of local.map(decode)) state = state.update({changes, effects}).state;
        const pending = sendableUpdates(state);
        assert.equal(calls.length, 0);
        const row = {name, original: JSON.stringify(original.toJSON()), local, history};
        if (rejected) {
            assert.throws(() => receiveUpdates(state, wire), /Mismatched change set lengths/);
            row.rejected = calls.splice(0);
        } else {
            const tr = receiveUpdates(state, wire);
            assert.equal(sendableUpdates(tr.state)[0].origin, pending[1].origin);
            assert.equal(sendableUpdates(tr.state)[1].origin, pending[2].origin);
            row.receipt = {changes: JSON.stringify(tr.changes.toJSON()), marks: tr.effects.map(e => e.value),
                doc: JSON.stringify(tr.state.doc.toJSON()), version: getSyncedVersion(tr.state),
                queue: sendableUpdates(tr.state).map(show), calls: calls.splice(0)};
            row.rebases = [[], [0, 2], [0]].map(described => {
                const over = wire.map((update, index) => described.includes(index) ? {...update, changes: update.changes.desc} : update);
                const rebased = rebaseUpdates(pending, over);
                assert.ok(rebased.every(update => !update.origin));
                return {described, queue: rebased.map(show), calls: calls.splice(0)};
            });
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
