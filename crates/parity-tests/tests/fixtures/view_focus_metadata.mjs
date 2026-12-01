// Replay using capture_browser_fixture.mjs with the pinned @codemirror/view.
import {EditorState, StateEffect, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const focusEffect = StateEffect.define();
const captured = Promise.withResolvers();
const reports = [];
const view = new EditorView({
    doc: 'ab',
    parent: document.body,
    extensions: [
        EditorView.focusChangeEffect.of((_, focused) => focused ? focusEffect.of(null) : null),
        EditorState.transactionFilter.of(tr => tr.isUserEvent('strip') ? {userEvent: 'strip'} : tr),
        EditorView.updateListener.of(update => {
            if (update.transactions.length) {
                reports.push(JSON.stringify({
                    events: update.transactions.map(tr => tr.annotation(Transaction.userEvent) ?? null),
                    focusChanged: update.focusChanged,
                    focused: update.view.hasFocus,
                }));
            }
        }),
    ],
    dispatchTransactions(trs, target) {
        target.update(trs);
        // Get the internal focus annotation from the real focus-effect dispatch.
        const focus = trs.find(tr => tr.effects.some(effect => effect.is(focusEffect)));
        if (focus) captured.resolve(focus.annotations);
    },
});

try {
    view.focus();
    const annotations = await captured.promise;
    // Focus stays on the same editor for all four updates.
    view.dispatch({userEvent: 'control'});
    view.dispatch({annotations, userEvent: 'single'});
    const first = view.state.update({userEvent: 'batch.first'});
    view.dispatch([first, first.state.update({annotations, userEvent: 'batch.second'})]);
    view.dispatch({annotations, userEvent: 'strip'});
    globalThis.nativeSupport = reports;
} finally {
    view.destroy();
}
