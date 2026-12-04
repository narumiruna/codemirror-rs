// Capture with capture_browser_fixture.mjs and @codemirror/view.
import {Compartment, Text} from '@codemirror/state';
import {EditorView, dropCursor} from '@codemirror/view';

const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const slot = new Compartment();
const doc = Text.of(['a😀z\r\n', '\ud800q', '\udc00']);
const view = new EditorView({doc, selection: {anchor: 2}, parent: document.body,
    extensions: slot.of(dropCursor())});
let target = null, measure = true;
view.posAtCoords = () => target;
view.coordsAtPos = (pos) => {
    if (!measure) return null;
    const {left, top} = view.scrollDOM.getBoundingClientRect();
    return {left: left + 10 * pos, right: left + 10 * pos, top: top + 2, bottom: top + 13};
};
const rows = [];
function capture(name, accepted) {
    view.measure();
    const marker = view.dom.querySelector('.cm-dropCursor');
    const frame = marker == null ? null : marker.style.left === '-100000px' ? 'hidden'
        : [parseFloat(marker.style.left), parseFloat(marker.style.top), parseFloat(marker.style.height)];
    rows.push({name, frame, accepted, head: view.state.selection.main.head,
        lines: view.state.doc.toJSON().map(units)});
}
function drag(name, type, next) {
    target = next;
    let count = 0;
    const dispatch = view.dispatch;
    view.dispatch = (...args) => { count++; dispatch(...args); };
    const event = new DragEvent(type, {bubbles: true, cancelable: true});
    view.contentDOM.dispatchEvent(event);
    if (event.defaultPrevented) throw new Error('drop cursor cancels a drag event');
    view.dispatch = dispatch;
    capture(name, count);
}
try {
    capture('initial');
    drag('surrogate-interior', 'dragover', 2);
    drag('same-target', 'dragover', 2);
    view.dispatch({changes: {from: 2, insert: Text.of(['\ud800\n', ''])}});
    capture('insertion-sticks-before');
    drag('move-to-inserted-break', 'dragover', 4);
    view.dispatch({changes: {from: 1, to: 5}});
    capture('delete-through-target');
    measure = false;
    view.dispatch({changes: {from: view.state.doc.length, insert: '!'}});
    capture('hidden-missing-measurement');
    measure = true;
    view.dispatch({changes: {from: view.state.doc.length - 1, insert: '?'}});
    capture('restore-measurement');
    drag('leave-clears', 'dragleave', null);
    drag('leave-empty', 'dragleave', null);
    drag('temporarily-reacquire', 'dragover', 2);
    view.dispatch({effects: slot.reconfigure([])});
    capture('disable-removes');
    drag('disabled-ignores-hit', 'dragover', 1);
    view.dispatch({effects: slot.reconfigure(dropCursor())});
    capture('reenable-empty');
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
