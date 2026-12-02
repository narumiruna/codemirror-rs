// Capture synthetic events on the real Diagnostics panel from @codemirror/lint 6.9.8.
import {closeLintPanel, openLintPanel, setDiagnostics} from '@codemirror/lint';
import {Annotation} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const trace = [];
const activation = Annotation.define();
const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', {fatal: true});
const realNow = Date.now;
let now = 0;
Date.now = () => 1000 + now;

function recordPanel(scenario, doc, specs, run) {
    const events = [];
    const view = new EditorView({doc, parent: document.body, extensions: EditorView.updateListener.of(update => {
        for (const tr of update.transactions) {
            const action = tr.annotation(activation);
            if (action) events.push(action);
            if (tr.selection) {
                const {anchor, head} = tr.selection.main;
                events.push(`select:${bytes(anchor)}..${bytes(head)}:${+tr.scrollIntoView}`);
            }
        }
    })});
    function bytes(unit) { return encoder.encode(view.state.sliceDoc(0, unit)).length; }
    function units(byte) { return decoder.decode(encoder.encode(view.state.doc.toString()).slice(0, byte)).length; }
    const diagnostics = specs.map(([message, from, to, ...names]) => ({message, from: units(from), to: units(to),
        severity: 'warning', actions: names.map(name => ({name, apply(view, from, to) {
            const annotations = activation.of(`${name}:${bytes(from)}..${bytes(to)}`);
            if (scenario === 'retained' && name === 'Fix') {
                view.dispatch({changes: {from, insert: 'x'}, annotations});
            } else if (name === 'Discard') {
                view.dispatch({...setDiagnostics(view.state, [diagnostics[0]]), annotations});
            } else {
                view.dispatch({annotations});
            }
        }}))}));
    const publish = rows => view.dispatch(setDiagnostics(view.state, rows));
    const list = () => view.dom.querySelector('.cm-panel-lint ul');
    const row = () => [...list().children].find(row => row.querySelector('.cm-diagnosticText').textContent === 'target');
    const fire = (step, type, ms, index = 0) => {
        now = ms;
        events.length = 0;
        const target = type === 'keydown' ? list() : row().querySelectorAll('button')[index];
        const event = type === 'keydown'
            ? new KeyboardEvent(type, {key: 'f', keyCode: 70, bubbles: true, cancelable: true})
            : new MouseEvent(type, {bubbles: true, cancelable: true});
        target.dispatchEvent(event);
        if (!event.defaultPrevented) throw Error(`Unconsumed event: ${step}`);
        const selected = list().querySelector('[aria-selected] .cm-diagnosticText')?.textContent ?? '-';
        trace.push([scenario, step, type, ms, index, events.join(',') || '-', selected].join('\t'));
    };
    try {
        publish(diagnostics);
        openLintPanel(view);
        run({view, fire, row, publish, diagnostics, units});
    } finally {
        view.destroy();
    }
}

try {
    recordPanel('retained', '😀aa\nbb cc', [
        ['lead', 4, 6], ['target', 7, 9, 'Fix', 'Format', 'Discard'],
    ], ({view, fire, row, publish, diagnostics}) => {
        const retained = row();
        fire('press', 'mousedown', 0);
        fire('paired click selects', 'click', 20);
        fire('shortcut bypasses button timer', 'keydown', 21);
        fire('independent button', 'mousedown', 25, 1);
        publish(diagnostics);
        if (row() !== retained) throw Error('Expected a retained row');
        fire('retained publication before cutoff', 'mousedown', 99);
        fire('cutoff click edits then selects', 'click', 100);
        closeLintPanel(view);
        openLintPanel(view);
        if (row() === retained) throw Error('Expected a new row after reopening');
        fire('reopened panel resets timer', 'mousedown', 101);
        fire('action removes clicked row', 'click', 102, 2);
        if (row()) throw Error('Expected the action to remove the row');
        publish(diagnostics);
        fire('new row after removal', 'mousedown', 103);
    });
    recordPanel('split', '😀abcd tail', [
        ['target', 4, 8, 'Fix'], ['point', 6, 6], ['tail', 9, 13],
    ], ({view, fire, units}) => {
        view.dispatch({changes: {from: units(6), insert: '🦀'}});
        fire('shortcut uses last marker end', 'keydown', 0);
        fire('button uses last marker end', 'mousedown', 1);
        fire('split paired click', 'click', 20);
        fire('shortcut repeats without timer', 'keydown', 20);
    });
} finally {
    Date.now = realNow;
}
globalThis.nativeSupport = trace;
