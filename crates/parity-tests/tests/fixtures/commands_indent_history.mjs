// Replay with capture_browser_fixture.mjs and the pinned @codemirror/commands package.
import {indentSelection, history, redo, redoDepth, undo, undoDepth} from '@codemirror/commands';
import {indentService, indentUnit} from '@codemirror/language';
import {EditorSelection, EditorState, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const byteAt = (state, position) => encoder.encode(state.sliceDoc(0, position)).length;
const ranges = state => state.selection.ranges.map(({anchor, head}) =>
    [byteAt(state, anchor), byteAt(state, head)]);
const cases = [
    {name: 'indent caret within unchanged indentation', doc: '  x', heads: [1]},
    {name: 'unchanged and changed indent together', doc: '猫😀\r\n  x\r\n y', heads: [5, 8], main: 1},
    {name: 'unchanged tab at line start', doc: '\t猫', heads: [0], unit: '\t', column: 4},
    {name: 'caret after unchanged indentation', doc: '  x', heads: [2]},
];

globalThis.nativeSupport = cases.map(({name, doc, heads, main = 0, unit = '  ', column = 2}) => {
    let dispatched;
    const ending = doc.includes('\r\n') ? '\r\n' : '\n';
    const view = new EditorView({doc, parent: document.body,
        selection: EditorSelection.create(heads.map(head => EditorSelection.cursor(head)), main),
        extensions: [history(), EditorState.allowMultipleSelections.of(true),
            EditorState.lineSeparator.of(ending), indentUnit.of(unit), indentService.of(() => column)],
        dispatchTransactions(transactions, target) {
            if (dispatched || transactions.length !== 1) throw new Error('expected one command transaction');
            dispatched = transactions[0];
            target.update(transactions);
        },
    });
    try {
        const before = ranges(view.state);
        const steps = [indentSelection, undo, redo].map(command => {
            dispatched = null;
            const handled = command(view);
            const changes = [];
            dispatched?.changes.iterChanges((from, to, _newFrom, _newTo, insert) => {
                changes.push([byteAt(dispatched.startState, from), byteAt(dispatched.startState, to), insert.toString()]);
            }, true);
            return {handled, dispatch: dispatched ? {changes, event: dispatched.annotation(Transaction.userEvent),
                scroll: dispatched.scrollIntoView} : null, text: view.state.sliceDoc(), ranges: ranges(view.state),
                main: view.state.selection.mainIndex, depth: [undoDepth(view.state), redoDepth(view.state)]};
        });
        return JSON.stringify({name, doc, before, main, unit, column, steps});
    } finally {
        view.destroy();
    }
});
