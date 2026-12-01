// Replay with capture_browser_fixture.mjs and the pinned @codemirror/collab archive.
import {collab, getSyncedVersion, rebaseUpdates, receiveUpdates, sendableUpdates} from '@codemirror/collab';
import {ChangeSet, EditorState} from '@codemirror/state';

const startVersion = 7;
let state = EditorState.create({doc: 'é🦊x', extensions: collab({clientID: 'a', startVersion})});
const checkpoints = [state.doc];
const accepted = [];
const trace = [];
const confirmed = version => checkpoints[version - startVersion];
function accept(update) {
    accepted.push(update);
    checkpoints.push(update.changes.apply(checkpoints.at(-1)));
}
function record(label, snapshot) {
    const version = getSyncedVersion(snapshot);
    const base = confirmed(version);
    const queue = sendableUpdates(snapshot);
    const expected = queue.reduce((text, update) => update.changes.apply(text), base);
    if (!expected.eq(snapshot.doc)) throw new Error(`Invalid authority base at ${label}`);
    trace.push([label, version, base.toString(), snapshot.doc.toString(),
        JSON.stringify(queue.map(update => update.changes.toJSON()))].join('\t'));
}
function submit(version, updates) {
    const fresh = rebaseUpdates(updates, accepted.slice(version - startVersion));
    for (const update of fresh) accept(update);
    return fresh;
}
function wireCopy({clientID, changes}) {
    return {clientID, changes: ChangeSet.fromJSON(changes.toJSON())};
}

state = state.update({changes: {from: 3, to: 4, insert: 'λ'}}).state;
const submitted = sendableUpdates(state).map(wireCopy);
const firstOrigin = sendableUpdates(state)[0].origin;
record('submitted', state);
const peer = {clientID: 'b', changes: ChangeSet.of({from: 0, to: 1, insert: 'ab'}, confirmed(7).length)};
accept(peer);
state = receiveUpdates(state, [peer]).state;
record('peer receipt', state);
state = state.update({changes: {from: 5, insert: '?'}}).state;
const secondOrigin = sendableUpdates(state)[1].origin;
const firstEcho = submit(7, submitted);
state = receiveUpdates(state, firstEcho).state;
record('partial echo', state);
const deduplicated = submit(7, submitted);
if (deduplicated.length !== 0) throw new Error('Authority accepted a duplicate submission');
record('retry', state);
state = receiveUpdates(state, submit(9, sendableUpdates(state).map(wireCopy))).state;
record('final echo', state);
state = null;
record('first origin result', firstOrigin.state);
record('second origin start', secondOrigin.startState);
record('second origin result', secondOrigin.state);
globalThis.nativeSupport = trace;
