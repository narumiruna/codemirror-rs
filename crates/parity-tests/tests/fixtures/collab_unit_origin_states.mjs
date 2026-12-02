// node crates/parity-tests/tests/fixtures/collab_unit_origin_states.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'collab-unit-origins-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2] ?? scratch), scratch);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {ChangeSet, Compartment, EditorState, Facet, StateEffect, StateField, Text, Transaction} = await load('@codemirror/state');
    const {collab, getClientID, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const marker = StateEffect.define({map: (point, changes) => changes.mapPos(point, 1)});
    const count = StateField.define({create: () => 0, update: (n, tr) => n + Number(tr.docChanged)});
    const summary = Facet.define();
    const slot = new Compartment();
    let confirmed = Text.of(['x😀\r', '\ud800Z']);
    const revisions = new Map([[7, confirmed]]);
    const queue = state => sendableUpdates(state).map(update => ({id: update.clientID,
        changes: JSON.stringify(update.changes.toJSON()), time: update.origin.annotation(Transaction.time),
        markers: update.effects.map(effect => effect.value)}));
    const snapshot = state => ({doc: JSON.stringify(state.doc.toJSON()), selection: state.selection.main.head,
        count: state.field(count), facets: state.facet(summary), version: getSyncedVersion(state), client: getClientID(state),
        confirmed: JSON.stringify(revisions.get(getSyncedVersion(state)).toJSON()), queue: queue(state)});
    let state = EditorState.create({doc: confirmed, extensions: [
        collab({clientID: 'unit', startVersion: 7, sharedEffects(tr) { return tr.effects.filter(effect => effect.is(marker)); }}),
        count, slot.of([]), summary.from(count, n => n), summary.compute([EditorState.tabSize], s => s.tabSize),
    ]});
    const retained = new Map();
    for (const [name, step] of [
        ['split surrogate and introduce a stored break', {time: 101, edit: {from: 2, insert: Text.of(['\udfff', 'r'])}, head: 4, point: 5}],
        ['queue only an effect and reconfigure', {time: 102, point: 0, tab: 8}],
        ['remote insertion maps both pending edits', {peer: 'λ'}],
        ['acknowledge only the first update', {echo: 1}],
        ['record after partial acknowledgement', {time: 103, edit: {from: 10, to: 11, insert: Text.of(['\ud801', 'end'])}}],
        ['acknowledge remaining updates', {echo: 2}],
    ]) {
        const action = {...step, edit: step.edit && {...step.edit, insert: JSON.stringify(step.edit.insert.toJSON())}};
        if (step.peer || step.echo) {
            const updates = step.peer ? [{clientID: 'peer', changes: ChangeSet.of({from: 0, insert: step.peer}, confirmed.length)}]
                : sendableUpdates(state).slice(0, step.echo);
            for (const update of updates) {
                confirmed = update.changes.apply(confirmed);
                revisions.set(Math.max(...revisions.keys()) + 1, confirmed);
            }
            state = receiveUpdates(state, updates).state;
        } else {
            const effects = [];
            if (step.point != null) effects.push(marker.of(step.point));
            if (step.tab) effects.push(slot.reconfigure(EditorState.tabSize.of(step.tab)));
            state = state.update({changes: step.edit, selection: step.head == null ? undefined : {anchor: step.head},
                effects, annotations: Transaction.time.of(step.time)}).state;
        }
        for (const update of sendableUpdates(state)) {
            const time = update.origin.annotation(Transaction.time);
            if (retained.has(time)) assert.equal(update.origin, retained.get(time));
            retained.set(time, update.origin);
        }
        console.log(JSON.stringify({name, action, live: snapshot(state)}));
    }
    state = null;
    for (const [time, origin] of retained) {
        assert.equal(sendableUpdates(origin.state).at(-1).origin, origin);
        console.log(JSON.stringify({time, start: snapshot(origin.startState), result: snapshot(origin.state)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
