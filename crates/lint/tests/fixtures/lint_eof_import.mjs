// Run with capture_browser_fixture.mjs, @codemirror/lint and the verified archives.
// EOF replay from the lint 6.9.8 audit. This records native-facing geometry,
// row identity, and actions; renderMessage DOM is a separate host concern.
import {diagnosticCount, forEachDiagnostic, lintGutter, openLintPanel, setDiagnostics} from '@codemirror/lint';
import {EditorView, activateHover, showTooltip} from '@codemirror/view';

const rows = [];
const encoder = new TextEncoder();
for (const [name, doc, from, to] of [
    ['overlong tail', '😀tail', 2, 20],
    ['exact tail', '😀tail', 2, 6],
    ['overlong EOF point', '😀tail', 6, 20],
    ['overlong final break', '😀\n', 2, 20],
]) {
    const view = new EditorView({doc, extensions: [lintGutter()], parent: document.body});
    const bytes = p => encoder.encode(view.state.doc.sliceString(0, p)).length;
    const byteRange = (a, b) => `${bytes(a)}:${bytes(b)}`;
    let applied = '-';
    const d = {from, to, message: name, severity: 'warning', markClass: 'eof-import',
        actions: [{name: 'Fix', apply(_, a, b) { applied = byteRange(a, b); }}]};
    try {
        view.dispatch(setDiagnostics(view.state, [d]));
        openLintPanel(view);
        const panel = view.dom.querySelector('.cm-panel-lint ul');
        const row = panel.firstElementChild;
        activateHover(view, from, 1);
        function record(step, gutterAction = '-') {
            const {state} = view;
            const marks = [];
            for (const set of state.facet(EditorView.decorations)) {
                if (typeof set !== 'function') set.between(0, state.doc.length, (a, b, {spec}) => {
                    if (spec.diagnostics) marks.push(`${byteRange(a, b)}:${spec.widget ? 'point' : spec.inclusiveEnd ? 'inclusive' : 'mark'}`);
                });
            }
            const reports = [];
            forEachDiagnostic(state, (diag, a, b) => {
                if (diag !== d) throw Error('diagnostic identity changed');
                reports.push(`${diag.from}:${diag.to}:${byteRange(a, b)}`);
            });
            const tip = state.facet(showTooltip).find(Boolean);
            const selection = state.selection.main;
            rows.push([name, step, diagnosticCount(state), marks.join(',') || '-', reports.join(',') || '-',
                +(row === panel.firstElementChild), +(panel.querySelector('[aria-selected=true]') === row),
                byteRange(selection.anchor, selection.head), tip ? byteRange(tip.pos, tip.end ?? tip.pos) : '-',
                +!!view.dom.querySelector('.cm-lint-marker'), applied, gutterAction].join('\t'));
        }
        record('published');
        view.dispatch({changes: {from: view.state.doc.length, insert: '!'}});
        record('append');
        row.click();
        const press = button => button.dispatchEvent(new MouseEvent('mousedown', {bubbles: true, cancelable: true}));
        press(row.querySelector('button'));

        // Open the gutter tooltip without waiting for layout time or dwell.
        const panelAction = applied;
        const marker = view.dom.querySelector('.cm-lint-marker');
        view.measure();
        const existing = new Set(view.dom.querySelectorAll('.cm-tooltip-lint button'));
        const timeout = window.setTimeout;
        let dwell;
        try {
            window.setTimeout = callback => { dwell = callback; return 0; };
            marker.onmouseover();
        } finally { window.setTimeout = timeout; }
        dwell();
        view.measure();
        applied = '-';
        press([...view.dom.querySelectorAll('.cm-tooltip-lint button')].find(button => !existing.has(button)));
        const gutterAction = applied;
        applied = panelAction;
        window.dispatchEvent(new MouseEvent('mousemove', {clientX: -100, clientY: -100}));
        record('select + press', gutterAction);

        view.dispatch({changes: {from, to: view.state.doc.length}});
        record('delete suffix');
    } finally { view.destroy(); }
}
globalThis.nativeSupport = rows;
