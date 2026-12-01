// Replay with capture_browser_fixture.mjs and the SHA-512-pinned @codemirror/view archives.
import {EditorState, StateEffect} from '@codemirror/state';
import {EditorView, GutterMarker, gutter} from '@codemirror/view';

const calls = [];
class Sample extends GutterMarker {
    constructor(text) {
        super();
        this.text = text;
    }
    toDOM() { return document.createTextNode(this.text); }
}

function makeGutter(name, side, extra = {}) {
    return gutter({
        class: 'fixture-initial-spacer',
        side,
        initialSpacer(view) {
            const text = `${name}:${view.state.doc}`;
            calls.push(text);
            return new Sample(text);
        },
        ...extra,
    });
}

const plain = makeGutter('plain', 'before');
const widget = makeGutter('widget', 'after', {widgetMarker() { return null; }});
const newGutter = makeGutter('new', 'before');
const state = EditorState.create({doc: 'a', extensions: [plain, widget]});
const view = new EditorView({state, parent: document.body});
const records = [];
function record(step, editor = view) {
    const slots = Array.from(editor.dom.querySelectorAll('.fixture-initial-spacer'), column => {
        const spacer = column.firstElementChild;
        if (spacer?.style.visibility !== 'hidden') throw new Error('expected a hidden spacer');
        return spacer.textContent;
    });
    records.push(JSON.stringify({step, calls: calls.splice(0), slots}));
}
function configure(extensions) {
    view.dispatch({effects: StateEffect.reconfigure.of(extensions)});
}

record('initial');
record('read again');
view.dispatch({changes: {from: 1, insert: 'b'}});
record('edit');
configure([widget, newGutter, plain]);
record('retain and add');
configure([widget]);
record('remove');
configure([plain, widget]);
record('reinstall');
configure([]);
record('remove all');
configure([plain, widget]);
record('reinstall all');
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
