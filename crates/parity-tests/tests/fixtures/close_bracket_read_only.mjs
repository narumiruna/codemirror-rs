// Capture with capture_browser_fixture.mjs and the pinned @codemirror/autocomplete.
import {deleteBracketPair} from '@codemirror/autocomplete';
import {EditorSelection, EditorState, Transaction} from '@codemirror/state';

const encoder = new TextEncoder();
const byteAt = (text, offset) => encoder.encode(text.slice(0, offset)).length;
const cases = [
    ['default pair', 'é()', [2], 0, false],
    ['custom pairs', 'é<> <>', [2, 5], 1, true],
    ['one unmatched caret', 'é<> <x', [2, 5], 1, true],
];
globalThis.nativeSupport = cases.flatMap(([name, source, heads, main, custom]) =>
    [false, true].map(readOnly => {
        const extensions = [EditorState.readOnly.of(readOnly), EditorState.allowMultipleSelections.of(true)];
        let configReads = 0;
        if (custom) extensions.push(EditorState.languageData.of(() => {
            configReads++;
            return [{closeBrackets: {brackets: ['<']}}];
        }));
        const selection = EditorSelection.create(heads.map(head => EditorSelection.cursor(head)), main);
        let state = EditorState.create({doc: source, selection, extensions});
        let event = null, scroll = false;
        const handled = deleteBracketPair({state, dispatch(transaction) {
            state = transaction.state;
            event = transaction.annotation(Transaction.userEvent);
            scroll = transaction.scrollIntoView;
        }});
        const text = state.doc.toString();
        return JSON.stringify({
            name, readOnly, source, heads: heads.map(head => byteAt(source, head)), main, custom,
            configReads, handled, event, scroll, text,
            resultHeads: state.selection.ranges.map(range => byteAt(text, range.head)),
            resultMain: state.selection.mainIndex,
        });
    }));
