// node crates/parity-tests/tests/fixtures/collab_unit_optional_effects.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'collab-optional-effects-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2] ?? scratch), scratch);
    const {ChangeSet, StateEffect} = await load('@codemirror/state');
    const {rebaseUpdates} = await load('@codemirror/collab');
    const mark = StateEffect.define({map: (value, changes) =>
        value === 'drop' ? undefined : changes.mapPos(value)});
    // Encode undefined as null so it stays distinct from [] in the fixture.
    const show = ({clientID, changes, effects}) => ({clientID, changes: changes.toJSON(),
        effects: effects === undefined ? null : effects.map(effect => effect.value)});
    const submitted = [
        {clientID: 'me', changes: ChangeSet.fromJSON([1, [0, 'L'], 1])},
        {clientID: 'me', changes: ChangeSet.fromJSON([2, [0, 'M'], 1]), effects: []},
        {clientID: 'me', changes: ChangeSet.fromJSON([3, [0, 'N'], 1]), effects: [mark.of('drop')]},
        {clientID: 'me', changes: ChangeSet.fromJSON([4, [0, 'O'], 1]), effects: [mark.of(3)]},
    ];
    const peer = {clientID: 'peer', changes: ChangeSet.fromJSON([[0, 'P'], 2])};
    const full = rebaseUpdates(submitted, [peer]).map(show);
    const described = rebaseUpdates(submitted, [{...peer, changes: peer.changes.desc}]).map(show);
    const empty = [];
    const suffix = rebaseUpdates(submitted, [submitted[0]]);
    const identity = [
        rebaseUpdates(submitted, []) === submitted,
        rebaseUpdates(empty, [peer]) === empty,
        suffix[0] === submitted[1],
    ];
    console.log(JSON.stringify({submitted: submitted.map(show), peer: show(peer), full, described,
        identity, suffix: suffix.map(show)}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
