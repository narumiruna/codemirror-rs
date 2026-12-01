// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {
    acceptCompletion, autocompletion, completionStatus, currentCompletions, selectedCompletion,
    selectedCompletionIndex, setSelectedCompletion, startCompletion,
} from '@codemirror/autocomplete';

const rows = [], utf8 = new TextEncoder();
for (const selectOnOpen of [true, false]) {
    for (const reuseOptions of [true, false]) {
        const calls = [];
        const options = ['abacus', 'apple', 'apricot'].map(label => ({label}));
        const view = new EditorView({doc: '前 a', selection: {anchor: 3}, parent: document.body,
            extensions: [autocompletion({selectOnOpen, activateOnTypingDelay: 25,
                interactionDelay: 0, override: [cx => {
                    calls.push([cx.state.doc.toString(), utf8.encode(cx.state.sliceDoc(0, cx.pos)).length, cx.explicit]);
                    // Both replies are new result objects. Only the completion objects may be shared.
                    return {from: 2, options: calls.length === 1 || reuseOptions ? options : options.map(o => ({...o}))};
                }]})],
        });
        const read = () => [completionStatus(view.state), currentCompletions(view.state).map(o => o.label),
            selectedCompletionIndex(view.state), selectedCompletion(view.state)?.label ?? null];
        async function waitForResult() {
            for (let i = 0; completionStatus(view.state) === 'pending' && i < 60; i++)
                await new Promise(resolve => setTimeout(resolve, 5));
            if (completionStatus(view.state) !== 'active') throw Error('Completion did not open');
        }
        try {
            startCompletion(view);
            await waitForResult();
            const opened = read();
            view.dispatch({effects: setSelectedCompletion(2)});
            const selected = read();
            view.dispatch({changes: {from: 3, insert: 'p'}, selection: {anchor: 4}, userEvent: 'input.type'});
            const pending = read();
            await waitForResult();
            const refreshed = read();
            const picked = acceptCompletion(view);
            rows.push({selectOnOpen, reuseOptions, opened, selected, pending, refreshed, picked,
                doc: view.state.doc.toString(), calls: calls.slice()});
        } finally {
            view.destroy();
        }
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
