// Run with capture_browser_fixture.mjs and the @codemirror/state pin.
import {EditorState, Transaction} from '@codemirror/state';

const queries = ['', 'input', 'input.type', 'input.type.compose', 'input.typ', 'redo'];
const observe = tr => ({
    event: tr.annotation(Transaction.userEvent) ?? null,
    matches: queries.map(query => tr.isUserEvent(query)),
});

const scenarios = [
    ['no-event', []],
    ['empty-spec-event', [['spec', '']]],
    ['empty-spec-before-later-event', [['spec', ''], ['spec', 'input.type.compose']]],
    ['explicit-empty-annotation', [['annotation', '']]],
    ['explicit-empty-before-later-event', [['annotation', ''], ['spec', 'input.type.compose']]],
    ['nonempty-event-before-empty-spec', [['spec', 'input.type'], ['spec', '']]],
    ['literal-dot-prefix', [['annotation', '.pointer']]],
];

globalThis.nativeSupport = scenarios.map(([id, specs]) => {
    const hooks = [];
    const state = EditorState.create({doc: '🪶\na', extensions: [
        EditorState.transactionFilter.of(tr => {
            hooks.push(['filter', observe(tr)]);
            return tr;
        }),
        EditorState.transactionExtender.of(tr => {
            hooks.push(['extender', observe(tr)]);
            return {annotations: Transaction.userEvent.of('redo')};
        }),
    ]});
    const tr = state.update({changes: {from: state.doc.length, insert: '!'}},
        ...specs.map(([kind, event]) => kind === 'spec'
            ? {userEvent: event}
            : {annotations: Transaction.userEvent.of(event)}));
    const result = observe(tr);
    if (state.doc.toString() !== '🪶\na' || tr.state.doc.toString() !== '🪶\na!') {
        throw new Error(`Unexpected document for ${id}`);
    }
    return JSON.stringify({id, queries, specs, hooks, result});
});
