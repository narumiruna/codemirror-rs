// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {
    autocompletion, completionStatus, currentCompletions, moveCompletionSelection,
    selectedCompletionIndex, setSelectedCompletion, startCompletion,
} from '@codemirror/autocomplete';

const rows = [];
for (const mode of ['unmounted', 'limited rows', 'several rows']) {
    const view = new EditorView({parent: document.body, extensions: [autocompletion({
        interactionDelay: 0,
        selectOnOpen: false,
        maxRenderedOptions: mode === 'limited rows' ? 1 : 4,
        override: [() => ({from: 0, options: Array.from({length: 7}, (_, i) => ({label: `item ${i}`}))})],
    })]});
    try {
        startCompletion(view);
        for (let i = 0; completionStatus(view.state) === 'pending' && i < 60; i++)
            await new Promise(resolve => setTimeout(resolve, 5));
        if (completionStatus(view.state) !== 'active') throw Error('Completion did not open');
        // Keep the active editor state and dispatch path, but exercise the command
        // when the tooltip plugin cannot provide a view of that state.
        const target = mode === 'unmounted' ? {
            get state() { return view.state; }, dispatch: view.dispatch.bind(view), plugin: () => null,
        } : view;
        const options = currentCompletions(view.state).map(option => option.label);
        const steps = [];
        for (const [from, forward] of [[null, true], [null, false], [2, true], [4, false], [0, false], [6, true]]) {
            view.dispatch({effects: setSelectedCompletion(from ?? -1)});
            let visible = 0;
            if (target === view) {
                const list = view.dom.querySelector('.cm-tooltip-autocomplete');
                visible = Math.floor(list.offsetHeight / list.querySelector('li').offsetHeight);
                if (!(visible > 0)) throw Error('Expected a measurable completion list');
            }
            const handled = moveCompletionSelection(forward, 'page')(target);
            steps.push({from, forward, visible, handled, to: selectedCompletionIndex(view.state)});
        }
        rows.push({mode, options, steps});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
