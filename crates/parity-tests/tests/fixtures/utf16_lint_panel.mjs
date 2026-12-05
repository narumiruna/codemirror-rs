// Capture with capture_browser_fixture.mjs and the local @codemirror/lint archives.
import {closeLintPanel, diagnosticCount, linter, openLintPanel, setDiagnostics} from '@codemirror/lint';
import {Compartment, EditorState, Text} from '@codemirror/state';
import {EditorView, getPanel, showPanel} from '@codemirror/view';

const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const lines = ['x😀\ud800 y', 'end'];
const diagnostic = (from, to, message) => ({from, to, message, severity: 'warning'});
const diagnostics = {
    wide: diagnostic(1, 6, 'wide'),
    split: diagnostic(2, 3, 'split\udc00'),
    unit: diagnostic(3, 4, 'unit\ud800'),
    eof: diagnostic(10, 10, 'eof'),
    point: diagnostic(0, 0, 'point'),
};
const lint = new Compartment();
const config = mode => mode === 'off' ? [] : mode === 'manual' ? linter(null) : [
    linter(null, {autoPanel: false}),
    linter(null, {autoPanel: true, markerFilter: list => list.filter(d =>
        mode === 'only-unit' && (d === diagnostics.unit || d === diagnostics.point))}),
];
const view = new EditorView({parent: document.body, state: EditorState.create({
    doc: Text.of(lines), extensions: lint.of(config('manual')),
})});
const operations = [
    ['initial'], ['open'], ['open'],
    ['publish', ['eof', 'wide', 'split', 'wide', 'unit']], ['select', 'split'],
    ['edit', 2, 2, units('\udc00')], ['select', 'split'],
    ['edit', 3, 4, []], ['select', 'unit'],
    ['configure', 'hide-all'], ['publish', ['split']], ['publish', []],
    ['configure', 'only-unit'], ['publish', ['split', 'unit']], ['close'],
    ['publish', ['split', 'unit']], ['edit', 0, 10, []], ['publish', ['point']],
    ['configure', 'off'], ['close'], ['open'],
];
let previous = null;
const steps = operations.map(op => {
    let handled = null;
    switch (op[0]) {
    case 'open': handled = openLintPanel(view); break;
    case 'publish': view.dispatch(setDiagnostics(view.state, op[1].map(key => diagnostics[key]))); break;
    case 'select': {
        const row = [...previous.dom.querySelectorAll('li')].find(row => row.textContent === diagnostics[op[1]].message);
        row.click();
        break;
    }
    case 'edit': view.dispatch({changes: {from: op[1], to: op[2], insert: String.fromCharCode(...op[3])}}); break;
    case 'configure': view.dispatch({effects: lint.reconfigure(config(op[1]))}); break;
    case 'close': handled = closeLintPanel(view); break;
    }
    const [factory] = view.state.facet(showPanel).filter(Boolean);
    const panel = factory ? getPanel(view, factory) : null;
    const list = panel?.dom.querySelector('ul');
    if (panel && (!panel.dom.closest('.cm-panels-bottom') || list.getAttribute('aria-label') !== 'Diagnostics')) {
        throw new Error('expected the stock Diagnostics panel at the bottom');
    }
    if (op[0] === 'open' && document.activeElement !== list) throw new Error('Diagnostics did not receive focus');
    if (view.dom.querySelector('.cm-panel-lint') !== (panel?.dom ?? null)) throw new Error('panel lookup mismatch');
    const lifecycle = panel ? previous === panel ? 'retained' : 'mounted' : 'closed';
    previous = panel;
    const selected = list?.querySelector('[aria-selected=true]');
    const {anchor, head} = view.state.selection.main;
    return {op, handled, lifecycle, rows: list ? [...list.children].map(row => units(row.textContent)) : null,
        selected: selected ? units(selected.textContent) : null, selection: [anchor, head], count: diagnosticCount(view.state)};
});
view.destroy();
if (document.querySelector('.cm-panel-lint')) throw new Error('expected panel teardown');
globalThis.nativeSupport = [JSON.stringify({lines: lines.map(units), diagnostics: Object.fromEntries(
    Object.entries(diagnostics).map(([key, d]) => [key, [d.from, d.to, units(d.message)]])), steps})];
