// Capture using capture_browser_fixture.mjs, @codemirror/lint, and capture_static_browser_driver.mjs.
import {diagnosticCount, linter, setDiagnostics} from '@codemirror/lint';
import {Compartment, EditorState, Text} from '@codemirror/state';
import {EditorView, activateHover, closeHoverTooltips} from '@codemirror/view';

const lines = ['😀z\r\n', '', 'Q\udc00'];
const spans = [[0, 4], [1, 2], [2, 2], [4, 7], [5, 7], [7, 9]];
const units = str => Array.from({length: str.length}, (_, at) => str.charCodeAt(at));
const diagnostics = spans.map(([from, to], index) => ({from, to, message: `${index}:\ud800`, severity: 'warning'}));
const [, install] = setDiagnostics(EditorState.create(), []).effects;
const hover = install.value[2].active;
const slot = new Compartment();
const state = EditorState.create({doc: Text.of(lines), extensions: [EditorState.lineSeparator.of('||'), slot.of([])]});
const view = new EditorView({state, parent: document.body});
const calls = [];
const filter = (name, map) => (list, state) => {
    calls.push([name, state.doc.length, list.map(d => units(d.message))]);
    return map(list);
};
const append = filter('append', list => list.map(d => ({...d, message: d.message + '!'})));
const reverse = filter('reverse', list => list.slice().reverse());
const clear = filter('clear', () => []);
const filters = {append, reverse, clear};
const rows = [];
try {
    view.dispatch(setDiagnostics(view.state, diagnostics));
    for (const configuration of [[], ['append', 'append', 'reverse', 'append'], ['clear']]) {
        view.dispatch({effects: slot.reconfigure(configuration.map(key => linter(null, {tooltipFilter: filters[key]})))});
        const hits = [];
        for (let pos = 0; pos <= view.state.doc.length; pos++) {
            for (const side of [-1, 1]) {
                view.dispatch({effects: closeHoverTooltips});
                calls.length = 0;
                activateHover(view, pos, side);
                view.measure();
                const tooltip = view.state.field(hover)[0];
                const range = tooltip ? [tooltip.pos, tooltip.end] : null;
                const messages = [...view.dom.querySelectorAll('.cm-tooltip-lint .cm-diagnosticText')].map(node => units(node.textContent));
                hits.push({pos, side, range, messages, calls: calls.slice()});
            }
        }
        rows.push({configuration, hits, count: diagnosticCount(view.state), lines: lines.map(units),
            diagnostics: diagnostics.map(d => [d.from, d.to, units(d.message)])});
    }
    globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
} finally {
    view.destroy();
}
