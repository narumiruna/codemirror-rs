// Capture with capture_browser_fixture.mjs and the pinned @codemirror/autocomplete.
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {autocompletion, completionStatus, currentCompletions, startCompletion} from '@codemirror/autocomplete';

const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
const read = view => [completionStatus(view.state), currentCompletions(view.state).map(item => item.label)];
const rows = [];
for (const separator of [null, '\r\n', '::']) {
    const lineBreak = separator ?? '\n';
    const insert = `${lineBreak}f`, expectedQuery = `é${insert}`;
    const label = `é${lineBreak}foo`;
    for (const mode of ['rank', 'reuse']) {
        const doc = mode === 'rank' ? expectedQuery : 'é';
        const validFor = [];
        let calls = 0;
        const view = new EditorView({
            doc, selection: {anchor: mode === 'rank' ? 3 : 1}, parent: document.body,
            extensions: [
                ...(separator === null ? [] : [EditorState.lineSeparator.of(separator)]),
                autocompletion({activateOnTypingDelay: 10, override: [() => {
                    calls++;
                    return {from: 0, options: [{label}], validFor: text => {
                        validFor.push(text);
                        return text === expectedQuery;
                    }};
                }]}),
            ],
        });
        try {
            startCompletion(view);
            for (let i = 0; i < 100 && completionStatus(view.state) === 'pending'; i++) await wait(5);
            const initial = read(view);
            if (mode === 'reuse') {
                const at = view.state.doc.length;
                view.dispatch({changes: {from: at, insert}, selection: {anchor: at + 2}, userEvent: 'input.type'});
            }
            const final = read(view);
            await wait(30);
            rows.push({separator, mode, doc, label, insert, initial, final, validFor, calls});
        } finally {
            view.destroy();
        }
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
