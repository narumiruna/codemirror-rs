// node crates/parity-tests/tests/fixtures/collab_mixed_history.mjs <archive-root> \
//   > crates/parity-tests/tests/fixtures/collab_mixed_history.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(realpathSync(tmpdir()), 'collab-mixed-history.'));
try {
    const {load, pins} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {ChangeSet, EditorState, MapMode, StateEffect} = await load('@codemirror/state');
    const {collab, rebaseUpdates, sendableUpdates} = await load('@codemirror/collab');
    const mark = StateEffect.define({map(pos, desc) {
        return desc.mapPos(pos, 1, MapMode.TrackDel) ?? undefined;
    }});
    const full = (client, changes) => ({client, changes, described: false});
    const desc = (client, changes) => ({client, changes, described: true});
    function record(name, source, local, history, nativeRejection = null) {
        let state = EditorState.create({doc: source, extensions: collab({
            clientID: 'a', startVersion: 7, sharedEffects: tr => tr.effects,
        })});
        let authority = state.doc;
        for (const {changes, at} of local) {
            state = state.update({changes: ChangeSet.fromJSON(changes), effects: at == null ? [] : [mark.of(at)]}).state;
        }
        const over = history.map(({client, changes, described}) => {
            changes = ChangeSet.fromJSON(changes);
            authority = changes.apply(authority);
            return {clientID: client, changes: described ? changes.desc : changes};
        });
        let optimistic = authority;
        const pending = rebaseUpdates(sendableUpdates(state), over).map(({clientID, changes, effects, origin}) => {
            optimistic = changes.apply(optimistic);
            return {client: clientID, changes: changes.toJSON(),
                marks: effects.map(effect => Buffer.byteLength(optimistic.sliceString(0, effect.value))),
                origin: origin != null};
        });
        console.log(JSON.stringify({name, source, local, history, nativeRejection,
            authority: authority.toString(), optimistic: optimistic.toString(), pending}));
    }

    // A concrete prefix normalizes split insertions when it crosses the
    // effect-only echo. A description prefix keeps the boundary until the
    // next peer edit, so the same submission is mapped to a different place.
    const splitInsert = [[0, 'X'], [0, 'B'], 1];
    const replaceTail = [1, [0, 'Z'], [2]];
    const insertion = [{changes: [1], at: 0}, {changes: [[0, '!'], 1], at: 1}];
    record('full prefix, described echo and peer', 'a', insertion,
        [full('b', splitInsert), desc('a', [3]), desc('c', replaceTail)]);
    record('described prefix, full echo and peer', 'a', insertion,
        [desc('b', splitInsert), full('a', [3]), full('c', replaceTail)]);
    record('homogeneous full history', 'a', insertion,
        [full('b', splitInsert), full('a', [3]), full('c', replaceTail)]);
    record('homogeneous described history', 'a', insertion,
        [desc('b', splitInsert), desc('a', [3]), desc('c', replaceTail)]);

    // A canonical empty peer edit does not decide the accumulated type.
    // The join between the split deletes is significant to a TrackDel mark.
    const source = 'é🦊z';
    const markOnly = [{changes: [4], at: 1}];
    const splitDelete = [[1], [2], 1];
    record('empty full edit before a described deletion', source, markOnly,
        [full('b', [4]), desc('c', splitDelete)]);
    record('empty description before a full deletion', source, markOnly,
        [desc('b', [4]), full('c', splitDelete)]);
    record('empty full edit after a described deletion', source, markOnly,
        [desc('b', splitDelete), full('c', [1])]);
    record('empty description after a full deletion', source, markOnly,
        [full('b', splitDelete), desc('c', [1])]);
    record('split unchanged sections are not a canonical empty change', source, markOnly,
        [desc('b', [1, 2, 1]), full('c', splitDelete)]);
    record('compose two nonempty peers', source, markOnly,
        [full('b', [[1], 3]), desc('c', [[2], 1])]);

    const submitted = [{changes: [4, [0, 'é']], at: 5}, {changes: [5, [0, '!']], at: 6}];
    const prefix = desc('b', [[0, '猫'], 4]);
    record('match a full echo after a description', source, submitted,
        [prefix, full('a', [5, [0, 'é']])]);
    // Upstream acknowledges by client ID. Native code keeps stronger checks.
    record('full echo checks bytes in a mixed history', source, submitted,
        [prefix, full('a', [5, [0, 'ñ']])], 'bytes');
    record('description cannot check those bytes', source, submitted,
        [full('b', prefix.changes), desc('a', [5, [0, 'ñ']])]);
    record('described echo checks geometry in a mixed history', source, submitted,
        [full('b', prefix.changes), desc('a', [4, [0, 'é'], 1])], 'geometry');
    record('mixed echoes acknowledge the whole submission', source, submitted,
        [desc('a', submitted[0].changes), full('a', submitted[1].changes)]);
    record('an empty history does not map the submission', source, submitted, []);
    record('a partial echo leaves an unmapped submission', source, submitted, [desc('a', submitted[0].changes)]);
} finally {
    rmSync(root, {recursive: true, force: true});
}
