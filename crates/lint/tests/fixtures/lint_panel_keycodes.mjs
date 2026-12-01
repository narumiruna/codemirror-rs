// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {openLintPanel, setDiagnostics} from '@codemirror/lint';
import {EditorView} from '@codemirror/view';

const cases = [
    ['movement code', 'é', 40, '-'],
    ['action code', 'Enter', 70, '-'],
    ['home code', 'Escape', 36, '-'],
    ['unhandled code', 'ArrowDown', 9, '-'],
    ['zero code with movement name', 'ArrowDown', 0, '-'],
    ['unknown code with action name', 'f', 255, '-'],
    ['editor Enter alias', 'Enter', 10, '-'],
    ['focus code', 'Process', 13, '-'],
    ['close code', 'Process', 27, '-'],
    ['shifted action', '?', 70, 'shift'],
    ['modified action', 'Enter', 70, 'control'],
];
const encoder = new TextEncoder();
function capture([label, key, keyCode, modifier]) {
    const view = new EditorView({doc: 'é aa bb', parent: document.body});
    const calls = [];
    const offset = pos => encoder.encode(view.state.sliceDoc(0, pos)).length;
    try {
        view.dispatch(setDiagnostics(view.state, [{
            from: 2, to: 4, severity: 'warning', message: 'first',
            actions: [{name: 'Fix', apply(_view, from, to) {
                calls.push(`${offset(from)}..${offset(to)}`);
            }}],
        }, {from: 5, to: 7, severity: 'warning', message: 'second'}]));
        openLintPanel(view);
        const event = new KeyboardEvent('keydown', {
            key, keyCode, bubbles: true, cancelable: true,
            shiftKey: modifier === 'shift', ctrlKey: modifier === 'control',
        });
        const list = view.dom.querySelector('.cm-panel-lint [role=listbox]');
        list.dispatchEvent(event);
        const selected = view.dom.querySelector('.cm-panel-lint [aria-selected] .cm-diagnosticText');
        const active = document.activeElement;
        const focus = active === view.contentDOM ? 'editor' : active === list ? 'panel' : 'other';
        return [label, key, keyCode, modifier, Number(event.defaultPrevented), focus,
            selected?.textContent ?? '-', calls.join(',') || '-'].join('\t');
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = cases.map(capture);
