// Capture with capture_browser_fixture.mjs and the pinned @codemirror/collab archive.
import {collab, getSyncedVersion, receiveUpdates, sendableUpdates} from '@codemirror/collab';
import {ChangeSet, EditorState, StateEffect, Transaction} from '@codemirror/state';

const source = 'é🦊z';
const encoder = new TextEncoder();
const trace = [];
for (const [name, wire] of [['canonical', [5]], ['split', [1, 1, 2, 1]]]) {
    const calls = [];
    const note = StateEffect.define();
    const mark = StateEffect.define({map(pos, changes) {
        let kind = changes.empty ? 'empty' : 'split';
        changes.iterChangedRanges(() => { kind = 'edit'; });
        calls.push(kind);
        return changes.empty ? undefined : changes.mapPos(pos, 1);
    }});
    let state = EditorState.create({doc: source, extensions: collab({
        clientID: 'a', startVersion: 7, sharedEffects: tr => tr.effects,
    })});
    state = state.update({effects: note.of('local')}).state;
    state = state.update({changes: {from: 0, insert: '!'}}).state;
    const origin = sendableUpdates(state)[1].origin;
    const receipt = receiveUpdates(state, [
        {clientID: 'b', changes: ChangeSet.of({from: 0, insert: '界'}, source.length), effects: [mark.of(1)]},
        {clientID: 'a', changes: ChangeSet.fromJSON(wire), effects: [note.of('ignore echo')]},
    ]);
    state = receipt.state;
    const queue = sendableUpdates(state);
    const [tail] = queue;
    if (queue.length !== 1 || tail.origin !== origin) throw new Error(`${name}: wrong pending tail`);
    if (receipt.effects.some(effect => !effect.is(mark))) throw new Error(`${name}: leaked echo effect`);
    const marks = receipt.effects.map(({value}) => encoder.encode(state.doc.sliceString(0, value)).length);
    trace.push([name, calls.join(','), marks.join(',') || '-', receipt.annotation(Transaction.remote),
        receipt.annotation(Transaction.addToHistory), state.doc.toString(), getSyncedVersion(state),
        JSON.stringify(tail.changes.toJSON())].join('\t'));
    state = receiveUpdates(state, [tail]).state;
    if (getSyncedVersion(state) !== 10 || sendableUpdates(state).length !== 0) {
        throw new Error(`${name}: final echo did not clear the queue`);
    }
}
globalThis.nativeSupport = trace;
