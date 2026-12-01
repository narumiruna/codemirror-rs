// Capture with capture_browser_fixture.mjs and the pinned @codemirror/autocomplete.
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {autocompletion, completeAnyWord, completionStatus, currentCompletions} from '@codemirror/autocomplete';

const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
const utf8 = new TextEncoder();
const rows = [], typingDelay = 20;
for (const [wordChars, words, continuation] of [
    [null, 'far foo fizz', 'o'],
    ['-', 'f-far f-foo f-fizz', '-'],
]) {
    const source = `前 \n${words}`, calls = [], steps = [];
    const view = new EditorView({doc: source, selection: {anchor: 2}, parent: document.body, extensions: [
        ...(wordChars === null ? [] : [EditorState.languageData.of(() => [{wordChars}])]),
        autocompletion({activateOnTypingDelay: typingDelay, override: [context => {
            const result = completeAnyWord(context);
            const byte = at => utf8.encode(context.state.sliceDoc(0, at)).length;
            calls.push([byte(context.pos), context.explicit, result ? byte(result.from) : null]);
            return result;
        }]}),
    ]});
    const snapshot = () => [completionStatus(view.state), currentCompletions(view.state).map(item => item.label)];
    try {
        for (const insert of ['f', continuation, '.', 'f']) {
            const from = view.state.selection.main.head;
            view.dispatch({changes: {from, insert}, selection: {anchor: from + insert.length}, userEvent: 'input.type'});
            const immediate = snapshot();
            await wait(2 * typingDelay);
            for (let tries = 0; tries < 100 && completionStatus(view.state) === 'pending'; tries++) await wait(5);
            if (completionStatus(view.state) === 'pending') throw Error('Completion did not settle');
            steps.push({insert, immediate, settled: snapshot(), calls: calls.splice(0)});
        }
        rows.push({source, caret: utf8.encode('前 ').length, wordChars, typingDelay, steps});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
