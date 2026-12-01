// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete,@codemirror/commands.
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {hasNextSnippetField, hasPrevSnippetField, nextSnippetField, prevSnippetField, snippet} from '@codemirror/autocomplete';
import {canRedoSelection, canUndoSelection, history, redo, redoDepth, redoSelection, undo, undoDepth, undoSelection} from '@codemirror/commands';

const source = '🧪 ';
const template = '(${1:é}) [${2:文}] / ${2:β}${0}';
const utf8 = new TextEncoder();
const rows = [];
for (const [name, actions] of [
    ['next field', ['next']],
    ['previous field', ['next', 'previous']],
    ['pointer to linked field', ['click']],
    ['next field ends the snippet', ['next', 'next']],
]) {
    const view = new EditorView({doc: source, parent: document.body, extensions: [
        history(), EditorState.allowMultipleSelections.of(true),
    ]});
    const steps = [];
    function record(action, handled = true) {
        const {state} = view, doc = state.doc.toString();
        const byte = pos => utf8.encode(doc.slice(0, pos)).length;
        steps.push({action, handled, doc,
            selection: state.selection.ranges.map(range => [byte(range.anchor), byte(range.head)]),
            next: hasNextSnippetField(state), previous: hasPrevSnippetField(state),
            canUndoSelection: canUndoSelection(state), canRedoSelection: canRedoSelection(state),
            undoDepth: undoDepth(state), redoDepth: redoDepth(state)});
    }
    try {
        const pos = view.state.doc.length;
        snippet(template)(view, null, pos, pos);
        record('insert');
        for (const action of actions) {
            const handled = action === 'click' ? click() :
                (action === 'next' ? nextSnippetField : prevSnippetField)(view);
            record(action, handled);
        }
        for (const [action, command] of Object.entries({undoSelection, redoSelection, undo, redo})) {
            record(action, command(view));
        }
        rows.push({name, source, template, steps});
    } finally {
        view.destroy();
    }
    function click() {
        // Supply the position returned by host hit testing; exercise the stock pointer handler.
        view.posAtCoords = () => view.state.doc.toString().indexOf('文');
        return !view.contentDOM.dispatchEvent(new MouseEvent('mousedown', {bubbles: true, cancelable: true}));
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
