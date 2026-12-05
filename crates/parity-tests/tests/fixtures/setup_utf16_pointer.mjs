// Replay with capture_browser_fixture.mjs and codemirror.
import {basicSetup, EditorView, minimalSetup} from 'codemirror';
import {Compartment, Text} from '@codemirror/state';

const slot = new Compartment();
const lines = ['a😀bbb', 'c\ud800xy', 'end'];
const view = new EditorView({parent: document.body, doc: Text.of(lines), extensions: slot.of(minimalSetup)});
let hit;
view.posAtCoords = () => hit;
const rows = [];
const capture = (step, action) => {
    rows.push(JSON.stringify({step, action, crosshair: view.contentDOM.style.cursor === 'crosshair',
        main: view.state.selection.mainIndex,
        ranges: view.state.selection.ranges.map(r => [r.anchor, r.head])}));
};
function key(type, flags) {
    const event = new KeyboardEvent(type, {key: 'Alt', keyCode: 18, altKey: flags, bubbles: true, cancelable: true});
    view.contentDOM.dispatchEvent(event);
    capture(`${type} Alt`, {type, alt: flags});
}
function pointer(type, target, at, alt) {
    hit = at;
    target.dispatchEvent(new MouseEvent(type, {bubbles: true, cancelable: true, clientX: -50, clientY: -50,
        detail: 1, buttons: type === 'mouseup' ? 0 : 1, button: 0, altKey: alt}));
    capture(type, {type, at, alt});
}
function install(name, extension) {
    view.dispatch({effects: slot.reconfigure(extension)});
    capture(name, {type: 'setup', value: name});
}
try {
    key('keydown', true);
    install('basic', basicSetup);
    key('keydown', false);
    key('keyup', false);
    pointer('mousemove', view.contentDOM, 1, true);
    install('repeated', [basicSetup, basicSetup]);
    view.focus();
    pointer('mousedown', view.contentDOM, 2, true);
    pointer('mousemove', view.dom.ownerDocument, view.state.doc.line(2).from + 3, true);
    pointer('mouseup', view.dom.ownerDocument, view.state.doc.line(2).from + 3, true);
    install('minimal', minimalSetup);
    key('keydown', true);
    install('basic', basicSetup);
    pointer('mousemove', view.contentDOM, 1, true);
    pointer('mousemove', view.contentDOM, 1, false);
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows;
