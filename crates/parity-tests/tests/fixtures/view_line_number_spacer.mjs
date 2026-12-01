// Replay with capture_browser_fixture.mjs and the pinned @codemirror/view archives.
import {EditorState, StateEffect} from '@codemirror/state';
import {EditorView, lineNumbers} from '@codemirror/view';

const calls = [];
const records = [];
function numbers(tag) {
    return lineNumbers({formatNumber(number, state) {
        const head = state.selection.main.head;
        // No test document has exactly 9 or 99 lines. The spacer sample is
        // therefore larger than every line number that the view can draw.
        if (number > state.doc.lines) calls.push([tag, number, head]);
        return `${tag}:${number}:${head}`;
    }});
}
const first = numbers('a');
const replacement = numbers('b');
const state = EditorState.create({doc: 'first\nsecond', extensions: first});
const view = new EditorView({state, parent: document.body});
function record(step, editor = view) {
    const spacer = editor.dom.querySelector('.cm-lineNumbers > :first-child');
    if (spacer && spacer.style.visibility !== 'hidden') throw new Error('expected the line number spacer');
    records.push(JSON.stringify({step, calls: calls.splice(0), spacer: spacer?.textContent ?? null}));
}
function reconfigure(extension) {
    view.dispatch({effects: StateEffect.reconfigure.of(extension)});
}
record('initial');
record('read again');
view.dispatch({selection: {anchor: 3}});
record('selection');
view.dispatch({changes: {from: view.state.doc.length, insert: '\nx'.repeat(8)}});
record('ten lines');
view.dispatch({});
record('empty transaction');
reconfigure(replacement);
record('replace formatter');
reconfigure([]);
record('remove');
reconfigure(first);
record('reinstall');
view.setState(state);
record('replace state');
const second = new EditorView({state, parent: document.body});
record('second view', second);
view.dispatch({selection: {anchor: 2}});
record('first view changed');
record('second view unchanged', second);
second.destroy();
view.destroy();
globalThis.nativeSupport = records;
