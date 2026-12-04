// Run with capture_browser_fixture.mjs, @codemirror/lint and the verified archives.
import {lintGutter, setDiagnostics} from '@codemirror/lint';
import {Compartment, EditorState} from '@codemirror/state';
import {EditorView, showTooltip} from '@codemirror/view';

const source = '😀pre\nbad\nskip';
const bytes = new TextEncoder();
const calls = [], actions = [];
const slot = new Compartment();
const config = initial => lintGutter({
    hoverTime: initial ? 300 : 45,
    tooltipFilter(rows, state) {
        calls.push([initial ? 'initial' : 'new', state.doc.toString(), rows.map(d => d.message)]);
        if (initial) return rows.filter(d => d.message === 'span');
        return rows.toReversed();
    },
});
const view = new EditorView({parent: document.body, state: EditorState.create({
    doc: source, extensions: slot.of(config(true)),
})});
const publish = () => {
    const start = view.state.doc.line(2).from, last = view.state.doc.line(3).from;
    const fix = name => ({name: 'Fix', apply(view, from, to) {
        const doc = view.state.doc.toString();
        actions.push([name, bytes.encode(doc.slice(0, from)).length, bytes.encode(doc.slice(0, to)).length]);
    }});
    view.dispatch(setDiagnostics(view.state, [
        {from: start, to: start + 3, severity: 'warning', message: 'span', actions: [fix('span')]},
        {from: start + 1, to: start + 2, severity: 'error', message: 'inner', actions: [fix('inner')]},
        {from: last, to: last + 4, severity: 'info', message: 'last', actions: [fix('last')]},
    ]));
};

const outputs = [];
for (const step of ['publish', 'configure', 'prefix', 'hover first', 'exit', 'hover last',
    'publish', 'hover first', 'exit', 'hover last', 'exit']) {
    let delay = null;
    if (step === 'publish') {
        publish();
    } else if (step === 'configure') {
        view.dispatch({effects: slot.reconfigure(config(false))});
    } else if (step === 'prefix') {
        view.dispatch({changes: {from: 0, insert: 'é'}});
    } else if (step === 'exit') {
        window.dispatchEvent(new MouseEvent('mousemove', {clientX: -100, clientY: -100}));
    } else {
        const markers = view.dom.querySelectorAll('.cm-lint-marker');
        if (markers.length !== 2) throw Error('expected two rendered markers');
        const marker = markers[step === 'hover first' ? 0 : 1];
        if (marker.onmouseover) {
            const timeout = window.setTimeout;
            let dwell;
            try {
                window.setTimeout = (callback, ms) => {
                    if (dwell) throw Error('unexpected second timeout');
                    dwell = callback;
                    delay = ms;
                    return 0;
                };
                marker.onmouseover();
            } finally {
                window.setTimeout = timeout;
            }
            dwell();
            view.measure();
            const button = view.dom.querySelector('.cm-tooltip-lint button');
            if (!button) throw Error('missing action button');
            button.dispatchEvent(new MouseEvent('mousedown', {bubbles: true, cancelable: true}));
        }
    }
    view.measure();
    const tip = view.state.facet(showTooltip).find(Boolean);
    const text = view.state.doc.toString();
    const messages = [...view.dom.querySelectorAll('.cm-tooltip-lint .cm-diagnosticText')]
        .map(node => node.textContent);
    outputs.push({step, text, delay, tip: tip ? {pos: bytes.encode(text.slice(0, tip.pos)).length, messages} : null,
        calls: calls.splice(0), actions: actions.splice(0)});
}
view.destroy();
globalThis.nativeSupport = [{source, outputs}].map(row => JSON.stringify(row));
