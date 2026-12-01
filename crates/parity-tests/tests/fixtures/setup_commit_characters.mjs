// Replay with capture_browser_fixture.mjs and the codemirror package.
import {basicSetup, EditorView, minimalSetup} from 'codemirror';
import {EditorSelection, EditorState, Transaction} from '@codemirror/state';
import {acceptCompletion, completionStatus, pickedCompletion, selectedCompletion, setSelectedCompletion,
    startCompletion} from '@codemirror/autocomplete';
import {redo, redoDepth, selectAll, undo, undoDepth} from '@codemirror/commands';
import {keymap} from '@codemirror/view';

const encoder = new TextEncoder();
const ranges = state => state.selection.ranges.map(({anchor, head}) => {
    const byte = pos => encoder.encode(state.doc.sliceString(0, pos)).length;
    return [byte(anchor), byte(head)];
});
const snapshot = state => [state.doc.toString(), ranges(state)];
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
const rows = [];
const dateNow = Date.now;
let now = 1000;
Date.now = () => now;
try {
    for (const [mode, key, modifiers, typed] of [
        ['item', '(', {}, true],
        ['source', '(', {}, true],
        ['item-overrides-source', '(', {}, true],
        ['multiple', '(', {shiftKey: true}, true],
        ['bound-key', '(', {}, true],
        ['no-selection', '(', {}, true],
        ['control', '(', {ctrlKey: true}, false],
        ['meta', '(', {metaKey: true}, false],
        ['non-bmp', '😀', {}, true],
        ['minimal', '(', {}, true],
    ]) {
        const minimal = mode === 'minimal';
        const multiple = mode === 'multiple';
        const source = multiple ? '😀 mé\nmé' : '😀 mé';
        const item = {label: 'méthode'};
        if (mode !== 'source') item.commitCharacters = mode === 'item-overrides-source' ? [] : ['(', '😀'];
        const autocomplete = context => context.explicit
            ? {from: context.pos - 2, options: [item], commitCharacters: ['(']} : null;
        const traces = [];
        const view = new EditorView({
            doc: source,
            selection: EditorSelection.create(multiple ? [EditorSelection.cursor(5), EditorSelection.cursor(8)]
                : [EditorSelection.cursor(5)]),
            parent: document.body,
            extensions: [minimal ? minimalSetup : basicSetup,
                EditorState.languageData.of(() => [{autocomplete}]),
                mode === 'bound-key' ? keymap.of([{key: '(', run: selectAll}]) : [],
                EditorView.updateListener.of(update => {
                    for (const tr of update.transactions)
                        if (tr.isUserEvent('input')) traces.push([tr.annotation(Transaction.userEvent),
                            tr.annotation(pickedCompletion)?.label ?? null, ...snapshot(tr.state)]);
                })],
        });
        view.focus();
        const initial = snapshot(view.state);
        now += 1000;
        if (startCompletion(view) === minimal) throw Error('wrong preset for completion');
        if (!minimal) {
            for (let i = 0; !selectedCompletion(view.state) && i < 20; i++) await wait(10);
            if (!selectedCompletion(view.state) || acceptCompletion(view))
                throw Error(`${mode}: expected early selection, got ${completionStatus(view.state)}`);
        }
        if (mode === 'no-selection') view.dispatch({effects: setSelectedCompletion(-1)});
        const handled = !view.contentDOM.dispatchEvent(new KeyboardEvent('keydown', {
            key, ...modifiers, bubbles: true, cancelable: true,
        }));
        const afterKey = snapshot(view.state);
        if (typed && !handled) {
            now += 5;
            if (!document.execCommand('insertText', false, key)) throw Error('no browser edit');
            await wait(20);
        }
        const afterInput = snapshot(view.state);
        const history = [undoDepth(view.state), redoDepth(view.state)];
        const undone = undo(view) ? snapshot(view.state) : null;
        const redone = redo(view) ? snapshot(view.state) : null;
        rows.push(JSON.stringify({mode, key, modifiers, typed, initial, afterKey, handled, afterInput,
            traces, history, undone, redone}));
        view.destroy();
    }
} finally {
    Date.now = dateNow;
}
globalThis.nativeSupport = rows;
