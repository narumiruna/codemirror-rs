// node crates/parity-tests/tests/fixtures/collab_unit_effect_payload.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'collab-effect-payload-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2] ?? scratch), scratch);
    const {ChangeSet, EditorState, StateEffect} = await load('@codemirror/state');
    const {collab, getSyncedVersion, rebaseUpdates, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const calls = [];
    function map(value, changes, readText) {
        const ranges = [];
        changes.iterChangedRanges((a, b, c, d) => ranges.push([a, b, c, d]), true);
        let inserts = null;
        if (readText && changes instanceof ChangeSet) {
            inserts = [];
            changes.iterChanges((a, b, c, d, text) => inserts.push(text.toJSON().map(line =>
                Array.from({length: line.length}, (_, i) => line.charCodeAt(i)))), true);
        }
        calls.push([value, changes.length, changes.newLength, ranges, inserts]);
        return value === 'drop' ? undefined : `${value}:${calls.length}`;
    }
    const full = StateEffect.define({map: (value, changes) => map(value, changes, true)});
    // Model native state effect types that only read the geometry.
    const legacy = StateEffect.define({map: (value, changes) => map(value, changes, false)});
    const decode = ([clientID, wire, ...marks]) => ({clientID, changes: ChangeSet.fromJSON(JSON.parse(wire)),
        effects: marks.map(mark => (mark.startsWith('legacy') ? legacy : full).of(mark))});
    const show = update => [update.clientID, JSON.stringify(update.changes.toJSON()), ...update.effects.map(e => e.value)];
    const peer = ['peer', '[[0,"\\udc00"],4]', 'incoming', 'drop', 'legacy incoming'];
    const echo = ['me', '[2,[0,"P"],3]', 'ignored'];
    const local = [['me', '[1,[0,"P"],3]', 'own'], ['me', '[3,[1],1]', 'one', 'legacy local'],
        ['me', '[4,[0,"\\ud802"]]', 'two']];
    const wrongLength = ['peer', '[8,[0,"Y"]]', 'invalid'];
    const wrongIdentity = [['peer', '[4]', 'incoming'], ['peer', '[5]', 'later']];
    const effectOnly = ['me', '[4]', 'pending'];
    for (const [name, history, described, checkedError, queued = local, rejectedRebase = false] of [
        ['wire echo text and composed receipt', [peer, ['me', '[2,[0,"\\ud800"],3]', 'ignored'],
            ['peer', '[6,[0,"\\ud801","Y"]]', 'last']], [[], [0], [2], [0, 2]], 'echo'],
        ['full rebase survives identity entries', [['peer', '[4]', 'before'], peer, echo, ['peer', '[6]', 'after']],
            [[], [0, 3], [1]], null],
        ['invalid terminal edit', [peer, echo, wrongLength], [], 'length', local, true],
        ['invalid move over own echo', [['peer', '[4]', 'before'], wrongLength, echo], [], 'length'],
        ['invalid second pending map', wrongIdentity, [], 'length', [effectOnly, ['me', '[4,[0,"P"]]', 'second']]],
        ['invalid final visible length', wrongIdentity, [], 'length', [effectOnly]],
    ]) {
        const wire = history.map(decode);
        let state = EditorState.create({doc: 'abcd', extensions: collab({clientID: 'me', startVersion: 7, sharedEffects: tr => tr.effects})});
        for (const {changes, effects} of queued.map(decode)) state = state.update({changes, effects}).state;
        const pending = sendableUpdates(state);
        assert.equal(calls.length, 0);
        const row = {name, local: queued, history, checkedError};
        if (checkedError === 'length') {
            assert.throws(() => receiveUpdates(state, wire).newDoc,
                /Mismatched change set lengths|Applying change set to a document with the wrong length/);
            row.rejected = calls.splice(0);
            assert.equal(getSyncedVersion(state), 7);
            assert.strictEqual(sendableUpdates(state), pending);
            if (rejectedRebase) {
                assert.throws(() => rebaseUpdates(pending, wire), /Mismatched change set lengths/);
                assert.equal(calls.length, 0);
                row.rejectedRebase = true;
            }
        } else {
            const tr = receiveUpdates(state, wire);
            row.receipt = {changes: JSON.stringify(tr.changes.toJSON()), marks: tr.effects.map(e => e.value),
                queue: sendableUpdates(tr.state).map(show), calls: calls.splice(0)};
            row.rebases = described.map(indices => {
                const over = wire.map((update, index) => indices.includes(index) ? {...update, changes: update.changes.desc} : update);
                return {described: indices, queue: rebaseUpdates(pending, over).map(show), calls: calls.splice(0)};
            });
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
