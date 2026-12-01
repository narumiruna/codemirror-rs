// Capture with capture_browser_fixture.mjs and the pinned @codemirror/collab archive.
import {collab, getSyncedVersion, receiveUpdates, sendableUpdates} from '@codemirror/collab';
import {EditorState, StateEffect, Text, Transaction} from '@codemirror/state';

const mark = StateEffect.define();
const encoder = new TextEncoder();
const timeLabel = time => time === 0 ? 'zero' : time >= 1_000_000_000_000 ? 'epoch' : 'missing';
const label = tr => {
    let scope = 'unbound';
    try {
        tr.changes.apply(tr.startState.doc.append(Text.of(['!'])));
    } catch (error) {
        if (!(error instanceof RangeError)) throw error;
        scope = 'bound';
    }
    return `${scope}:${timeLabel(tr.annotation(Transaction.time))}`;
};
const trace = [];
for (const name of ['empty', 'echo']) {
    const hooks = [];
    const observe = (hook, tr) => {
        const value = label(tr);
        hooks.push(`${hook}:${value}`);
        return value;
    };
    let replace = false;
    let constructing = false;
    let peer;
    let state = EditorState.create({doc: 'é🦊x', extensions: [
        collab({clientID: 'a', startVersion: 7, sharedEffects: tr => tr.effects.filter(e => e.is(mark))}),
        EditorState.transactionFilter.of(tr => {
            if (tr.isUserEvent('replacement')) observe('filter', tr);
            return tr;
        }),
        EditorState.transactionFilter.of(tr => {
            if (!replace) return tr;
            observe('receipt', tr);
            // update() constructs a concrete transaction. Count only the outer
            // extender pass, which also runs for a native concrete replacement.
            constructing = true;
            try {
                return tr.startState.update(name === 'empty'
                    ? {changes: {from: 0, to: 1, insert: 'é'}, userEvent: 'replacement', filter: false}
                    : {annotations: Transaction.time.of(0), userEvent: 'replacement', filter: false});
            } finally {
                constructing = false;
            }
        }),
        EditorState.transactionExtender.of(tr => {
            if (tr.annotation(Transaction.remote)) {
                peer = `${label(tr)}:${tr.annotation(Transaction.addToHistory)}:${JSON.stringify(tr.changes.toJSON())}`;
            }
            return !constructing && tr.isUserEvent('replacement')
                ? {effects: mark.of(observe('extend', tr))} : null;
        }),
    ]});
    state = state.update({changes: {from: 4, insert: '!'}, selection: {anchor: 5},
        annotations: Transaction.time.of(11)}).state;
    const [prefix] = sendableUpdates(state);
    replace = true;
    state = receiveUpdates(state, name === 'echo' ? [prefix] : []).state;
    replace = false;
    const queue = sendableUpdates(state);
    const [, replacement] = queue;
    if (queue[0] !== prefix || queue.length !== 2 || replacement.effects.length !== 1) {
        throw new Error(`${name}: expected the original update and one new update with one mark`);
    }
    const version = getSyncedVersion(state);
    state = receiveUpdates(state, [prefix]).state;
    state = receiveUpdates(state, [{clientID: 'b', changes: state.changes({from: 3, insert: '界'})}]).state;
    const [rebased] = sendableUpdates(state);
    if (rebased.origin !== replacement.origin) throw new Error(`${name}: receipt changed the origin`);
    state = receiveUpdates(state, [rebased]).state;
    const caret = encoder.encode(state.doc.sliceString(0, state.selection.main.head)).length;
    trace.push([name, hooks.join(','), replacement.effects[0].value, label(replacement.origin),
        JSON.stringify(replacement.changes.toJSON()), version, peer, JSON.stringify(rebased.changes.toJSON()),
        state.doc.toString(), caret, getSyncedVersion(state), sendableUpdates(state).length].join('\t'));
}
globalThis.nativeSupport = trace;
