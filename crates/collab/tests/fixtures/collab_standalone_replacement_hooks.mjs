// Capture with capture_browser_fixture.mjs and the pinned @codemirror/collab archive.
import {collab, getSyncedVersion, receiveUpdates, sendableUpdates} from '@codemirror/collab';
import {EditorState, StateEffect, Text, Transaction} from '@codemirror/state';

const mark = StateEffect.define();
const source = 'é🦊x';
const timeLabel = time => time === 0 ? 'zero' : time >= 1_000_000_000_000 ? 'epoch' : 'missing';
const scopeLabel = tr => {
    try {
        tr.changes.apply(tr.startState.doc.append(Text.of(['!'])));
        return 'unbound';
    } catch (error) {
        if (!(error instanceof RangeError)) throw error;
        return 'bound';
    }
};
const trace = [];
for (const [name, changes, time] of [
    ['edit', {from: 0, to: 1, insert: 'λ'}, undefined],
    ['effect only', undefined, 0],
]) {
    const observed = [];
    const observe = (hook, tr) => {
        const label = `${scopeLabel(tr)}:${timeLabel(tr.annotation(Transaction.time))}`;
        observed.push(`${hook}:${label}`);
        return label;
    };
    let constructing = false;
    const state = EditorState.create({doc: source, extensions: [
        collab({clientID: 'a', startVersion: 7, sharedEffects: tr => tr.effects.filter(e => e.is(mark))}),
        EditorState.transactionFilter.of(tr => {
            if (tr.isUserEvent('replacement')) observe('filter', tr);
            return tr;
        }),
        EditorState.transactionFilter.of(tr => {
            if (!tr.isUserEvent('draft')) return tr;
            // Observe only the outer dispatch. The pin constructs a concrete
            // replacement with update(), which also calls extenders.
            constructing = true;
            try {
                return tr.startState.update({changes, userEvent: 'replacement', filter: false,
                    annotations: time === undefined ? undefined : Transaction.time.of(time)});
            } finally {
                constructing = false;
            }
        }),
        EditorState.transactionExtender.of(tr => constructing || !tr.isUserEvent('replacement')
            ? null : {effects: mark.of(observe('extend', tr))}),
    ]});
    const local = state.update({changes: {from: 3, to: 4, insert: '?'}, userEvent: 'draft'}).state;
    const queue = sendableUpdates(local);
    if (queue.length !== 1 || queue[0].effects.length !== 1) throw new Error(`${name}: expected one shared mark`);
    const [update] = queue;
    const echo = receiveUpdates(local, queue).state;
    trace.push([name, observed.join(','), update.effects[0].value, local.doc.toString(),
        JSON.stringify(update.changes.toJSON()), scopeLabel(update.origin),
        timeLabel(update.origin.annotation(Transaction.time)), getSyncedVersion(echo),
        sendableUpdates(echo).length].join('\t'));
}
globalThis.nativeSupport = trace;
