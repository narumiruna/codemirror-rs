// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete,@codemirror/commands.
import {autocompletion, completionStatus, currentCompletions, startCompletion} from '@codemirror/autocomplete';
import {deleteCharBackward} from '@codemirror/commands';
import {EditorSelection, EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const cases = [
    ['ASCII at the limit', 'a xyz', [1, 5], 2, false],
    ['remove a non-ASCII BMP character', 'é xyz', [1, 5], 2, false],
    ['remove a supplementary character', '😀 wxyz', [2, 7], 3, false],
    ['explicit at the limit', 'é xy', [1, 4], 2, true],
    ['below the limit', 'é xy', [1, 4], 2, false],
    ['below the limit with a non-ASCII prefix match', 'a. éy', [2, 5], 3, false],
    ['back to the start of an implicit completion', 'a x', [3], 2, false],
];
const encoder = new TextEncoder();
const byteAt = (state, pos) => encoder.encode(state.sliceDoc(0, pos)).length;
const read = view => [completionStatus(view.state), currentCompletions(view.state).map(item => item.label)];
const rows = [];
for (const [name, source, cursors, from, explicit] of cases) {
    const validations = [], label = source.slice(from);
    const view = new EditorView({doc: source, parent: document.body,
        selection: EditorSelection.create(cursors.map(pos => EditorSelection.cursor(pos)), cursors.length - 1),
        extensions: [EditorState.allowMultipleSelections.of(true), autocompletion({
            activateOnTypingDelay: 10, override: [() => ({
                from, options: [{label}],
                validFor: (text, start, end, state) => {
                    validations.push([text, byteAt(state, start), byteAt(state, end)]);
                    return true;
                },
            })],
        })],
    });
    try {
        const input = {source, cursors: cursors.map(pos => byteAt(view.state, pos)),
            from: byteAt(view.state, from), explicit, label};
        if (explicit) startCompletion(view);
        else view.dispatch({userEvent: 'input.type'});
        for (let i = 0; i < 30 && completionStatus(view.state) === 'pending'; i++) {
            await new Promise(resolve => setTimeout(resolve, 10));
        }
        const before = read(view);
        if (before[0] !== 'active' || !deleteCharBackward(view)) throw Error(`Failed to run Backspace: ${name}`);
        const {state} = view;
        rows.push({name, ...input, before, doc: state.doc.toString(),
            afterCursors: state.selection.ranges.map(range => byteAt(state, range.head)),
            after: read(view), validations});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
