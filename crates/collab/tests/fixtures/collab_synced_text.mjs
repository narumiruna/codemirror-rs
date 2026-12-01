// Replay with capture_browser_fixture.mjs and the pinned @codemirror/collab archives.
import {collab, getSyncedVersion, receiveUpdates, sendableUpdates} from '@codemirror/collab';
import {ChangeSet, EditorState} from '@codemirror/state';

const trace = [];
const utf8 = new TextEncoder();
let state = EditorState.create({doc: 'é🦊a', extensions: collab({clientID: 'a', startVersion: 7})});
// The pin supplies the queue, not the confirmed text. Keep an independent authority.
let confirmed = state.doc;
function record(label) {
    let optimistic = confirmed;
    const wire = sendableUpdates(state).map(({changes}) => {
        const encoded = changes.toJSON();
        optimistic = ChangeSet.fromJSON(encoded).apply(optimistic);
        return encoded;
    });
    if (!optimistic.eq(state.doc)) throw new Error(`Queue does not reconstruct ${label}`);
    const text = confirmed.toString();
    trace.push([label, getSyncedVersion(state), text, utf8.encode(text).byteLength,
        state.doc.toString(), JSON.stringify(wire)].join('\t'));
}
function receive(update) {
    const receipt = receiveUpdates(state, [update]);
    confirmed = update.changes.apply(confirmed);
    state = receipt.state;
}
function echoHead() {
    const {clientID, changes} = sendableUpdates(state)[0];
    receive({clientID, changes: ChangeSet.fromJSON(changes.toJSON())});
}

record('initial');
state = state.update({changes: {from: 3, to: 4, insert: '!'}}).state;
record('first edit');
state = state.update({changes: {from: 3, insert: 'λ'}}).state;
record('second edit');
receive({clientID: 'b', changes: ChangeSet.of({from: 0, to: 1, insert: 'ab'}, confirmed.length)});
record('peer receipt');
echoHead();
record('partial echo');
echoHead();
record('full echo');
globalThis.nativeSupport = trace;
