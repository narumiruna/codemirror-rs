// Capture with capture_browser_fixture.mjs using the pinned @codemirror/lint archive.
import {lintGutter, openLintPanel, setDiagnostics, setDiagnosticsEffect} from '@codemirror/lint';
import {EditorView, activateHover} from '@codemirror/view';

const trace = [], encoder = new TextEncoder();
const realNow = Date.now;
let now = 0, applied;
Date.now = () => 1000 + now;

function diagnostic(message, from, to, severity) {
    return {message, from, to, severity, actions: [{name: 'Fix', apply(view, from, to) {
        const bytes = pos => encoder.encode(view.state.sliceDoc(0, pos)).length;
        applied = `${message}:${bytes(from)}..${bytes(to)}`;
    }}]};
}

function press(button, ms) {
    now = ms;
    applied = '-';
    const event = new MouseEvent('mousedown', {bubbles: true, cancelable: true});
    button.dispatchEvent(event);
    if (!event.defaultPrevented) throw Error('The button did not handle the press');
    return applied;
}

const source = '😀lead\nword tail';
try {
    const view = new EditorView({doc: source, parent: document.body});
    try {
        const word = diagnostic('word', 7, 11, 'warning');
        const lead = diagnostic('lead', 2, 6, 'info');
        view.dispatch(setDiagnostics(view.state, [word]));
        openLintPanel(view);
        const panel = view.dom.querySelector('.cm-panel-lint ul');
        const button = panel.querySelector('button');
        activateHover(view, word.from, 1);
        view.measure();
        function record(step, ms) {
            trace.push(['direct', step, +panel.contains(button),
                +!!view.dom.querySelector('.cm-tooltip-lint'), press(button, ms)].join('\t'));
        }
        record('initial', 0);
        view.dispatch({effects: setDiagnosticsEffect.of([lead, word])});
        record('retained before cutoff', 20);
        record('retained at cutoff', 100);
        view.dispatch({changes: {from: 0, insert: 'é'}});
        record('mapped', 200);
        view.dispatch(setDiagnostics(view.state, [lead, word].map(d => ({...d, from: d.from + 1, to: d.to + 1}))));
        record('replaced', 300);
    } finally {
        view.destroy();
    }

    const gutter = new EditorView({doc: source, parent: document.body, extensions: lintGutter({
        hoverTime: 0,
        markerFilter: ([hidden, word, copy]) => [{...copy}, word],
    })});
    try {
        const rows = [diagnostic('hidden', 12, 16, 'error'),
            diagnostic('word', 7, 11, 'warning'), diagnostic('copy', 8, 9, 'info')];
        gutter.dispatch(setDiagnostics(gutter.state, rows));
        gutter.measure();
        const marker = gutter.dom.querySelector('.cm-lint-marker');
        marker.dispatchEvent(new MouseEvent('mouseover', {bubbles: true}));
        await new Promise(resolve => setTimeout(resolve, 0));
        const tooltip = gutter.dom.querySelector('.cm-tooltip-lint');
        const buttons = tooltip.querySelectorAll('button');
        const messages = [...tooltip.querySelectorAll('.cm-diagnosticText')].map(row => row.textContent);
        trace.push(['gutter', 'filtered marker', marker.className, messages.join(',')].join('\t'));
        trace.push(['gutter', 'copied row', press(buttons[0], 0)].join('\t'));
        trace.push(['gutter', 'retained row', press(buttons[1], 0)].join('\t'));
        gutter.dispatch({changes: {from: 0, insert: 'é'}});
        if (!gutter.dom.contains(tooltip)) throw Error('The open gutter tooltip was replaced');
        trace.push(['gutter', 'mapped row', press(buttons[1], 100)].join('\t'));
    } finally {
        gutter.destroy();
    }
} finally {
    Date.now = realNow;
}
globalThis.nativeSupport = trace;
