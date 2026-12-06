// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {linter, nextDiagnostic, setDiagnostics} from '@codemirror/lint';
import {EditorState, Text} from '@codemirror/state';
import {EditorView, activateHover} from '@codemirror/view';

const rows = [];
for (const mode of ['replace', 'empty', 'blocked']) {
    let blockActivation = false;
    const calls = [];
    const view = new EditorView({
        parent: document.body,
        state: EditorState.create({doc: Text.of(['😀x', 'z']), extensions: [
            linter(null, {tooltipFilter(items, state) {
                const head = state.selection.main.head;
                calls.push(`${head}:${items.map(item => item.message).join(',')}`);
                return mode === 'empty' && head === 2 ? [] : items;
            }}),
            EditorState.transactionFilter.of(tr =>
                blockActivation && !tr.selection && tr.effects.length ? [] : tr),
        ]}),
    });
    function record(step, handled = '-') {
        view.measure();
        const {anchor, head} = view.state.selection.main;
        const tooltips = [...view.dom.querySelectorAll('.cm-tooltip-lint')].map(tip =>
            [...tip.querySelectorAll('.cm-diagnosticText')].map(row => row.textContent).join(',') || 'empty');
        rows.push([mode, step, handled, anchor, head, tooltips.join('/') || '-',
            calls.splice(0).join('/') || '-'].join('\t'));
    }
    try {
        view.dispatch(setDiagnostics(view.state, [
            {from: 1, to: 2, severity: 'warning', message: 'range'},
            {from: view.state.doc.length, to: view.state.doc.length, severity: 'info', message: 'end'},
        ]));
        activateHover(view, view.state.doc.length, 1);
        record('body at EOF');
        blockActivation = mode === 'blocked';
        record('next into surrogate', +nextDiagnostic(view));
        blockActivation = false;
        view.dispatch({selection: {anchor: 2}});
        record('at lock end');
        view.dispatch({selection: {anchor: 3}});
        record('past lock end');
        record('next to EOF', +nextDiagnostic(view));
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows;
