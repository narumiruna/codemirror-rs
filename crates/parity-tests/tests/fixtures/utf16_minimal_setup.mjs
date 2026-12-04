// Capture with capture_browser_fixture.mjs and codemirror.
import {EditorSelection, Prec, Text, Transaction} from '@codemirror/state';
import {tags} from '@lezer/highlight';

Object.defineProperty(navigator, 'platform', {value: 'Linux x86_64'});
const {EditorView, getDrawSelectionConfig, runScopeHandlers} = await import('@codemirror/view');
const {undoDepth, redoDepth} = await import('@codemirror/commands');
const {highlightingFor, syntaxTree} = await import('@codemirror/language');
const {minimalSetup} = await import('codemirror');
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const doc = Text.of(['a😀b\r\n', '\ud800x\u200b', '\udc00']);
const logs = [];
const view = new EditorView({doc, parent: document.body, selection: EditorSelection.cursor(2),
    extensions: [minimalSetup, minimalSetup,
        Prec.high(EditorView.domEventHandlers({beforeinput(event) {
            logs.push(['high', event.defaultPrevented]);
            return false;
        }})),
        Prec.low(EditorView.domEventHandlers({beforeinput(event) {
            logs.push(['low', event.defaultPrevented]);
            return false;
        }})),
        EditorView.domEventObservers({beforeinput(event) {
            logs.push(['observe', event.defaultPrevented]);
        }}),
        EditorView.updateListener.of(update => {
            for (const tx of update.transactions) {
                const user = tx.annotation(Transaction.userEvent);
                if (user === 'undo' || user === 'redo') logs.push(['update', user]);
            }
        }),
    ]});
const rows = [];
function snapshot(name, prevented, handled) {
    view.measure();
    const {state} = view;
    const {anchor, head} = state.selection.main;
    rows.push({name, prevented, handled, logs: logs.splice(0),
        lines: state.doc.toJSON().map(units), selection: [anchor, head],
        undo: undoDepth(state), redo: redoDepth(state),
        draw: getDrawSelectionConfig(state),
        fallback: highlightingFor(state, [tags.keyword]) != null,
        syntaxLength: syntaxTree(state).length,
        layers: ['cm-cursorLayer', 'cm-selectionLayer'].filter(name => view.dom.querySelector('.' + name)),
        specials: [...view.dom.querySelectorAll('.cm-specialChar')].map(mark => mark.title),
    });
}
function input(name, inputType, cancelable = true, canceled = false) {
    const event = new InputEvent('beforeinput', {inputType, bubbles: true, cancelable});
    if (canceled) event.preventDefault();
    view.contentDOM.dispatchEvent(event);
    snapshot(name, event.defaultPrevented);
}
try {
    snapshot('initial');
    input('empty-undo', 'historyUndo');
    input('uncancelable-empty-redo', 'historyRedo', false);
    view.dispatch({changes: {from: 2, to: 3, insert: 'z'}, userEvent: 'input.type'});
    snapshot('edit-at-pair-interior');
    input('already-canceled-undo', 'historyUndo', true, true);
    input('native-undo', 'historyUndo');
    const redo = new KeyboardEvent('keydown', {key: 'y', ctrlKey: true, cancelable: true});
    snapshot('command-redo', undefined, runScopeHandlers(view, redo, 'editor'));
    const all = new KeyboardEvent('keydown', {key: 'a', ctrlKey: true, cancelable: true});
    snapshot('command-select-all', undefined, runScopeHandlers(view, all, 'editor'));
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
