// Capture with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs and @codemirror/autocomplete.
import {
    autocompletion, currentCompletions, selectedCompletion, selectedCompletionIndex,
    setSelectedCompletion, startCompletion,
} from '@codemirror/autocomplete';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const options = ['abacus', 'apple', 'apricot'].map(label => ({label}));
const replies = [];
const view = new EditorView({doc: '前 a', selection: {anchor: 3}, parent: document.body,
    extensions: [
        autocompletion({selectOnOpen: false, maxRenderedOptions: 1, override: [() =>
            new Promise(resolve => replies.push(resolve))]}),
        EditorState.transactionFilter.of(tr => tr.isUserEvent('test.drop') ? [] : tr),
    ],
});
const rows = [];
function read(step) {
    const popup = view.dom.querySelector('.cm-tooltip-autocomplete');
    rows.push([step, view.state.doc.toString(), currentCompletions(view.state).map(o => o.label).join(','),
        selectedCompletionIndex(view.state) ?? '-', selectedCompletion(view.state)?.label ?? '-',
        popup?.querySelector('li[aria-selected] .cm-completionLabel')?.textContent ?? '-',
        popup?.querySelector('li .cm-completionLabel')?.textContent ?? '-'].join('\t'));
}
async function reply() {
    for (let i = 0; !replies.length && i < 100; i++)
        await new Promise(resolve => setTimeout(resolve, 5));
    if (replies.length !== 1) throw new Error(`Expected one query, got ${replies.length}`);
    replies.shift()({from: 2, options, validFor: /^[a-z]*$/});
    await Promise.resolve();
}
try {
    view.dispatch({effects: setSelectedCompletion(1)});
    read('before-open');
    if (!startCompletion(view)) throw new Error('Completion did not start');
    await reply();
    read('open');
    view.dispatch({effects: setSelectedCompletion(2)});
    read('select');
    view.dispatch({changes: {from: 3, insert: 'p'}, selection: {anchor: 4}, userEvent: 'input.type',
        effects: setSelectedCompletion(0)});
    read('edit-and-select');
    view.dispatch({effects: [setSelectedCompletion(1), setSelectedCompletion(99)]});
    read('ordered-effects');
    view.dispatch({effects: setSelectedCompletion(-1), userEvent: 'test.drop'});
    read('filtered-clear');
    view.dispatch({effects: setSelectedCompletion(-1)});
    read('clear');
    if (!startCompletion(view)) throw new Error('Completion did not restart');
    view.dispatch({effects: setSelectedCompletion(1)});
    read('disabled-select');
    await reply();
    read('refresh');
    view.dispatch({changes: {from: 3, to: 4}, selection: {anchor: 3}, userEvent: 'delete.backward',
        effects: setSelectedCompletion(-1)});
    read('edit-and-clear');
    view.dispatch({effects: [setSelectedCompletion(2), setSelectedCompletion(-1)]});
    read('no-intermediate-scroll');
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows;
