// Capture with capture_browser_fixture.mjs and the codemirror package.
import {basicSetup, EditorView} from 'codemirror';
import {
    autocompletion, completionStatus, currentCompletions, selectedCompletion,
} from '@codemirror/autocomplete';
import {undoDepth} from '@codemirror/commands';
import {EditorState} from '@codemirror/state';

const output = [];
for (const readOnly of [true, false]) {
    const ready = Promise.withResolvers();
    let explicit;
    const view = new EditorView({
        doc: 'al',
        selection: {anchor: 2},
        parent: document.body,
        extensions: [
            basicSetup,
            EditorState.readOnly.of(readOnly),
            autocompletion({interactionDelay: 0, override: [context => {
                explicit = context.explicit;
                return {from: 0, options: [{label: 'alpha'}, {label: 'alpine'}]};
            }]}),
            EditorView.updateListener.of(({state}) => {
                if (currentCompletions(state).length) ready.resolve();
            }),
        ],
    });
    try {
        view.focus();
        const press = (key, code = key, ctrlKey = false) => {
            const event = new KeyboardEvent('keydown', {
                key, code, ctrlKey, bubbles: true, cancelable: true,
            });
            view.contentDOM.dispatchEvent(event);
            return event.defaultPrevented;
        };
        const start = [press(' ', 'Space', true), completionStatus(view.state)];
        await ready.promise;
        const options = currentCompletions(view.state).map(option => option.label);
        const next = [press('ArrowDown'), selectedCompletion(view.state)?.label ?? null];
        const accept = press('Enter');
        const escape = readOnly ? [press('Escape'), completionStatus(view.state)] : null;
        output.push(JSON.stringify({readOnly, start, explicit, options, next, accept, escape,
            doc: view.state.doc.toString(), head: view.state.selection.main.head,
            undoDepth: undoDepth(view.state)}));
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = output;
