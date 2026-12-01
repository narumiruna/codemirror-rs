// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {
    autocompletion, completionStatus, currentCompletions, selectedCompletion,
    selectedCompletionIndex, setSelectedCompletion, startCompletion,
} from '@codemirror/autocomplete';

const rows = [], utf8 = new TextEncoder();
for (const selectOnOpen of [true, false]) {
    const calls = [];
    const view = new EditorView({doc: '前 a', selection: {anchor: 3}, parent: document.body,
        extensions: [autocompletion({selectOnOpen, override: [cx => {
            calls.push([cx.state.doc.toString(), utf8.encode(cx.state.sliceDoc(0, cx.pos)).length, cx.explicit]);
            return {from: 2, options: [{label: 'aa'}, {label: 'ab'}], validFor: /^[a-z]*$/};
        }]})],
    });
    const read = () => [completionStatus(view.state), currentCompletions(view.state).map(o => o.label),
        selectedCompletionIndex(view.state), selectedCompletion(view.state)?.label ?? null];
    try {
        startCompletion(view);
        for (let i = 0; completionStatus(view.state) === 'pending' && i < 60; i++)
            await new Promise(resolve => setTimeout(resolve, 5));
        if (completionStatus(view.state) !== 'active') throw Error('Completion did not open');
        const opened = read();
        view.dispatch({effects: setSelectedCompletion(1)});
        const selected = read();
        view.dispatch({changes: {from: 3, insert: 'b'}, selection: {anchor: 4}, userEvent: 'input.type'});
        const narrowed = read();
        view.dispatch({changes: {from: 3, to: 4}, selection: {anchor: 3}, userEvent: 'delete.backward'});
        rows.push({selectOnOpen, opened, selected, narrowed, restored: read(), calls});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
