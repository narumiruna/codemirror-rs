// Replay with capture_browser_fixture.mjs and @codemirror/commands.
import {Prec, EditorState, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {history, undoDepth, redoDepth} from '@codemirror/commands';

const cases = [
    {name: 'undo then redo', input: ['historyUndo', 'historyRedo'], change: true},
    {name: 'empty undo still cancels', input: ['historyUndo']},
    {name: 'empty redo still cancels', input: ['historyRedo']},
    {name: 'noncancelable with empty history continues', input: ['historyUndo'], noncancelable: true},
    {name: 'noncancelable with an edit still replays', input: ['historyUndo'], noncancelable: true, change: true},
    {name: 'higher precedence handler consumes event', input: ['historyUndo'], change: true, high: true},
    {name: 'read-only history still cancels', input: ['historyUndo'], change: true, readonly: true},
    {name: 'unknown input is not history', input: ['insertText'], change: true},
    {name: 'history extension not installed', input: ['historyUndo'], change: true, disabled: true},
    {name: 'already canceled input does not replay', input: ['historyUndo'], change: true, canceled: true},
];
const rows = [];
for (const test of cases) {
    const log = [];
    const high = Prec.high(EditorView.domEventHandlers({beforeinput(event) {
        log.push(`high:${event.defaultPrevented}`);
        return !!test.high;
    }}));
    const low = Prec.low(EditorView.domEventHandlers({beforeinput(event) {
        log.push(`low:${event.defaultPrevented}`);
        return false;
    }}));
    const observe = EditorView.domEventObservers({beforeinput(event) {
        log.push(`observer:${event.defaultPrevented}`);
    }});
    const updated = EditorView.updateListener.of(update => {
        for (const tr of update.transactions) {
            const kind = tr.annotation(Transaction.userEvent);
            if (kind === 'undo' || kind === 'redo') log.push(kind);
        }
    });
    const parent = document.body.appendChild(document.createElement('div'));
    const editor = new EditorView({doc: 'a😀\nb', parent, extensions: [high, low, observe, updated,
        EditorState.readOnly.of(!!test.readonly), test.disabled ? [] : history()]});
    if (test.change) editor.dispatch({changes: {from: 1, to: 3, insert: '猫'}});
    const steps = test.input.map(inputType => {
        log.length = 0;
        const event = new InputEvent('beforeinput', {inputType, bubbles: true, cancelable: !test.noncancelable});
        if (test.canceled) event.preventDefault();
        editor.contentDOM.dispatchEvent(event);
        return {prevented: event.defaultPrevented, doc: editor.state.doc.toString(), log: [...log],
            undo: undoDepth(editor.state), redo: redoDepth(editor.state)};
    });
    editor.destroy();
    parent.remove();
    rows.push({...test, steps});
}

globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
