// node crates/parity-tests/tests/fixtures/collab_unit_handoff.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'collab-unit-handoff-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2] ?? scratch), scratch);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {ChangeSet, Compartment, EditorSelection, EditorState, Prec, StateEffect, Text, Transaction} = await load('@codemirror/state');
    const {collab, getClientID, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const slot = new Compartment();
    const marker = StateEffect.define({map: ([name, position], changes) => [name, changes.mapPos(position, 1)]});
    const events = [];
    const config = (clientID, startVersion) => collab({clientID, startVersion, sharedEffects(tr) {
        assert.throws(() => getSyncedVersion(tr.state), /Cyclic dependency/);
        assert.throws(() => sendableUpdates(tr.state), /Cyclic dependency/);
        events.push([clientID, tr.annotation(Transaction.time), getClientID(tr.startState), getClientID(tr.state),
            getSyncedVersion(tr.startState), sendableUpdates(tr.startState).map(update => update.clientID)]);
        return tr.effects.filter(effect => effect.is(marker) && effect.value[0] === clientID);
    }});
    let authority = Text.of(['x😀', '\ud800!']);
    let state = EditorState.create({doc: authority, selection: EditorSelection.single(2), extensions: slot.of(config('old', 7))});
    const retained = new Map();
    for (const step of [
        {name: 'queue a split pair edit under old ID', edit: [2, [0, '\udfff'], 4], time: 11, marks: [['old', 3], ['new', 0]]},
        {name: 'publish an effect-only edit', time: 12, marks: [['old', 3]]},
        {name: 'adopt unused ID and still publish with start policy', client: 'new', version: 99, time: 13, marks: [['new', 0], ['old', 5]]},
        {name: 'empty receipt retains queue IDs', batch: []},
        {name: 'receive history of adopted ID and echo old head', peer: true},
        {name: 'local effect uses adopted policy', time: 14, marks: [['old', 3], ['new', 3]]},
        {name: 'acknowledge remaining relabeled tail', echo: true},
    ]) {
        let tr, batch;
        if (step.batch || step.peer || step.echo) {
            batch = step.batch;
            if (step.peer) {
                const first = {clientID: 'new', changes: ChangeSet.of({from: 0, insert: 'β'}, authority.length), effects: [marker.of(['peer', 1])]};
                const {changes} = sendableUpdates(state)[0];
                batch = [first, {clientID: 'old', changes: changes.map(first.changes), effects: [marker.of(['discard', 2])]}];
            }
            if (step.echo) batch = sendableUpdates(state);
            tr = receiveUpdates(state, batch);
            for (const item of batch) authority = item.changes.apply(authority);
        } else {
            const effects = step.marks.map(value => marker.of(value));
            if (step.client) effects.push(slot.reconfigure(config(step.client, step.version)));
            tr = state.update({changes: step.edit ? ChangeSet.fromJSON(step.edit) : undefined,
                annotations: Transaction.time.of(step.time), effects});
        }
        state = tr.state;
        let optimistic = authority;
        const queue = sendableUpdates(state).map(({clientID, changes, origin, effects}) => {
            const stamp = origin.annotation(Transaction.time);
            assert.equal(origin, retained.get(stamp) ?? origin);
            retained.set(stamp, origin);
            optimistic = changes.apply(optimistic);
            return {client: clientID, changes: JSON.stringify(changes.toJSON()), stamp, marks: effects.map(effect => effect.value)};
        });
        assert.ok(optimistic.eq(state.doc));
        const action = {...step, batch: batch?.map(({clientID, changes, effects}) => [clientID, JSON.stringify(changes.toJSON()), effects?.map(e => e.value) ?? []]),
            edit: step.edit && JSON.stringify(step.edit)};
        console.log(JSON.stringify({kind: 'step', action, client: getClientID(state), version: getSyncedVersion(state), queue,
            doc: JSON.stringify(state.doc.toJSON()), authority: JSON.stringify(authority.toJSON()), head: state.selection.main.head,
            effects: tr.effects.filter(e => e.is(marker)).map(e => e.value), events: events.splice(0), remote: tr.annotation(Transaction.remote) === true}));
    }
    state = null;
    for (const [stamp, origin] of retained) {
        console.log(JSON.stringify({kind: 'origin', stamp, startId: getClientID(origin.startState), resultId: getClientID(origin.state),
            startQueue: sendableUpdates(origin.startState).map(item => item.clientID), resultQueue: sendableUpdates(origin.state).map(item => item.clientID)}));
    }
    let sharedCalls = 0;
    const attach = collab({clientID: 'attached', startVersion: 18, sharedEffects(tr) {
        sharedCalls++;
        return tr.effects.filter(effect => effect.is(marker));
    }});
    const unattached = EditorState.create({doc: Text.of(['\ud800']), selection: EditorSelection.single(1)});
    const effectOnly = unattached.update({effects: [StateEffect.appendConfig.of(attach), marker.of(['late', 1])]}).state;
    assert.equal(sendableUpdates(effectOnly).length, 0);
    assert.equal(sharedCalls, 0);
    const installing = unattached.update({changes: {from: 1, insert: '\udfff'}, effects: [StateEffect.appendConfig.of(attach), marker.of(['late', 2])]});
    const attached = installing.state;
    const installed = sendableUpdates(attached)[0];
    assert.throws(() => getSyncedVersion(installed.origin.startState), /Field is not present/);
    const removed = attached.update({effects: StateEffect.reconfigure.of([])}).state;
    assert.throws(() => sendableUpdates(removed), /Field is not present/);
    const reinstalled = removed.update({effects: StateEffect.appendConfig.of(collab({clientID: 'fresh', startVersion: 22}))}).state;
    console.log(JSON.stringify({kind: 'attachment', id: getClientID(attached), owner: installed.clientID, marks: installed.effects.length,
        sharedCalls, synced: getSyncedVersion(attached), doc: JSON.stringify(attached.doc.toJSON()),
        freshId: getClientID(reinstalled), freshVersion: getSyncedVersion(reinstalled), freshPending: sendableUpdates(reinstalled).length}));
    const sharedEffects = () => [];
    const merged = EditorState.create({extensions: [collab({startVersion: 0, sharedEffects}), collab({clientID: '', sharedEffects})]});
    assert.throws(() => EditorState.create({extensions: [collab({startVersion: 0}), collab({startVersion: 1})]}), /Config merge conflict/);
    const generated = collab({startVersion: 42});
    const profiles = [EditorState.create({extensions: generated}), EditorState.create({extensions: generated})];
    assert.equal(getClientID(profiles[0]), getClientID(profiles[1]));
    console.log(JSON.stringify({kind: 'config', emptyId: getClientID(merged), zeroVersion: getSyncedVersion(merged),
        version: getSyncedVersion(profiles[0]), generatedRange: /^[0-9a-z]{1,6}$/.test(getClientID(profiles[0])) && parseInt(getClientID(profiles[0]), 36) < 1e9}));
    // Deterministic generated IDs make extension ordering independent of luck.
    const random = Math.random;
    let first, second;
    try {
        Math.random = () => 0.1;
        first = collab({startVersion: 5});
        Math.random = () => 0.2;
        second = collab();
    } finally {
        Math.random = random;
    }
    const ids = [first, second].map(extension => getClientID(EditorState.create({extensions: extension})));
    assert.notEqual(...ids);
    let configured = EditorState.create({doc: 'a', extensions: first}).update({changes: {from: 1, insert: '!'}}).state;
    const initialQueue = sendableUpdates(configured);
    for (const [name, effect] of [
        ['append', StateEffect.appendConfig.of(second)],
        ['prepend by precedence', StateEffect.appendConfig.of(Prec.highest(second))],
        ['replace in reverse order', StateEffect.reconfigure.of([second, first])],
        ['replace and discard appends', StateEffect.reconfigure.of(first)],
    ]) {
        configured = configured.update({effects: effect}).state;
        console.log(JSON.stringify({kind: 'extension-order', name, id: ids.indexOf(getClientID(configured)),
            owner: ids.indexOf(sendableUpdates(configured)[0].clientID), version: getSyncedVersion(configured),
            same: sendableUpdates(configured) === initialQueue}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
