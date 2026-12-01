// Replay with capture_browser_fixture.mjs and the pinned @codemirror/view archives.
import {EditorState, StateEffect} from '@codemirror/state';
import {EditorView, GutterMarker, gutter} from '@codemirror/view';

const calls = [];
class Counter extends GutterMarker {
    constructor(value) {
        super();
        this.value = value;
    }
    eq(other) { return this.value === other.value; }
    toDOM() { return document.createTextNode(String(this.value)); }
}

function counter(name, side, seed) {
    return gutter({
        class: 'fixture-spacer',
        side,
        initialSpacer() {
            calls.push(['initial', name]);
            return new Counter(seed);
        },
        updateSpacer(previous, update) {
            calls.push(['update', name, previous.value, update.docChanged, update.selectionSet]);
            return new Counter(previous.value + (name === 'b' && !update.docChanged ? 0 : 1));
        },
    });
}

const a = counter('a', 'before', 0);
const b = counter('b', 'after', 10);
const c = counter('c', 'before', 100);
const noInitial = gutter({
    class: 'fixture-spacer',
    updateSpacer() { throw new Error('update without an initial spacer'); },
});
const state = EditorState.create({doc: 'initial', extensions: [a, b]});
const view = new EditorView({state, parent: document.body});
const records = [];
function record(step, editor = view) {
    const slots = Array.from(editor.dom.querySelectorAll('.cm-gutter.fixture-spacer'), column => {
        const side = column.parentElement.classList.contains('cm-gutters-before') ? 'before' : 'after';
        const spacer = column.firstElementChild;
        if (spacer && spacer.style.visibility !== 'hidden') throw new Error('expected a spacer, not a row');
        return [side, spacer?.textContent ?? null];
    });
    records.push(JSON.stringify({step, calls: calls.splice(0), slots}));
}
function reconfigure(extensions) {
    view.dispatch({effects: StateEffect.reconfigure.of(extensions)});
}

record('initial');
view.dispatch({changes: {from: 0, insert: 'x\n'}});
record('insert');
view.dispatch({selection: {anchor: 1}});
record('selection');
view.dispatch({changes: {from: 0, to: 2}});
record('delete');
reconfigure([b, c, a, noInitial]);
record('add and reorder');
reconfigure([b, a, c, noInitial]);
record('swap same-class slots');
reconfigure([b]);
record('remove');
reconfigure([a, b]);
record('readd');
reconfigure([]);
record('remove all');
reconfigure([a, b]);
record('install again');
view.dispatch({});
record('empty transaction');
view.setState(state);
record('replace state');
const second = new EditorView({state, parent: document.body});
record('second view', second);
view.dispatch({changes: {from: 0, insert: '!'}});
record('first view edit');
record('second view unchanged', second);
second.destroy();
view.destroy();
globalThis.nativeSupport = records;
