// Capture via capture_browser_fixture.mjs with the SHA-512-verified @codemirror/lint archives.
import {forEachDiagnostic, forceLinting, lintGutter, linter} from '@codemirror/lint';
import {Compartment, EditorState, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const [markerSlot, tooltipSlot, hideSlot, panelSlot, gutterSlot, unrelated] =
    Array.from({length: 6}, () => new Compartment());
const marker = linter(null, {markerFilter: rows => rows.filter(row => row.severity === 'warning')});
const tooltip = linter(null, {tooltipFilter: rows => rows.slice().reverse()});
const hide = linter(null, {hideOn: () => false});
const panel = linter(null, {autoPanel: true});
const runs = [], steps = [];
let checks = 0;
const view = new EditorView({parent: document.body, state: EditorState.create({
    doc: Text.of(['\ud83d\ude00a\r', '\udc01']),
    extensions: [
        linter(view => {
            if (view.state.doc.toString() !== '\ud83d\ude00a\r\n\udc01' &&
                view.state.doc.toString() !== '\ud83d!a\r\n\udc01') throw new Error('unexpected source text');
            const {promise, resolve} = Promise.withResolvers();
            runs.push(resolve);
            return promise;
        }, {delay: 10000, needsRefresh() { checks++; return false; }}),
        ...[markerSlot, tooltipSlot, hideSlot, panelSlot, gutterSlot, unrelated].map(slot => slot.of([])),
    ],
})});
function configure(slot, extension) {
    return () => view.dispatch({effects: slot.reconfigure(extension)});
}
function finish(run) {
    return () => runs[run - 1]([
        {from: 1, to: 2, severity: 'warning', message: `a${run}`},
        {from: 1, to: 2, severity: 'error', message: `b${run}`},
    ]);
}
async function step(label, action) {
    await action?.();
    forceLinting(view);
    const rows = [];
    forEachDiagnostic(view.state, (row, from, to) => rows.push(`${row.message}:${from}..${to}`));
    const open = Boolean(view.dom.querySelector('.cm-panel-lint'));
    steps.push([label, runs.length, checks, Number(open), rows.join(',') || '-'].join('\t'));
}
try {
    await step('initial');
    await step('install marker filter', configure(markerSlot, marker));
    await step('old run uses new marker filter', finish(1));
    await step('reuse marker registration', configure(markerSlot, marker));
    await step('install tooltip filter', configure(tooltipSlot, tooltip));
    await step('install hide callback', configure(hideSlot, hide));
    await step('enable auto panel', configure(panelSlot, panel));
    await step('old run opens panel', finish(2));
    await step('gutter settings are independent', configure(gutterSlot, lintGutter({hoverTime: 550})));
    await step('unrelated settings are independent', configure(unrelated, EditorState.tabSize.of(3)));
    await step('tooltip configuration cycle', () => {
        const off = view.state.update({effects: tooltipSlot.reconfigure([])});
        const on = off.state.update({effects: tooltipSlot.reconfigure(tooltip)});
        view.update([off, on]);
    });
    await step('remove marker filter', configure(markerSlot, []));
    await step('new run includes both markers', finish(7));
    await step('accepted surrogate-interior edit', () => view.dispatch({changes: {from: 1, to: 2, insert: '!'}}));
    await step('publish edited run', finish(8));
} finally {
    view.destroy();
}
globalThis.nativeSupport = steps;
