// Capture with capture_browser_fixture.mjs and the verified lint archives.
import {closeLintPanel, diagnosticCount, linter, openLintPanel, setDiagnostics} from '@codemirror/lint';
import {Compartment, EditorState, StateEffect} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

// The public lazy-install transaction exposes the otherwise private lint field.
const [, append] = setDiagnostics(EditorState.create(), []).effects;
if (!append.is(StateEffect.appendConfig)) throw new Error('Expected lazy lint installation');
const [lintField] = append.value;
const config = new Compartment();
const view = new EditorView({
    state: EditorState.create({doc: 'é a b', extensions: config.of(linter(null))}),
    parent: document.body,
});
const rows = [];
let previous;
function record(label) {
    const snapshot = view.state.field(lintField);
    rows.push([label, previous ? Number(snapshot === previous) : '-', diagnosticCount(view.state),
        Number(Boolean(view.dom.querySelector('.cm-panel-lint'))), snapshot.selected?.diagnostic.message ?? '-'].join('\t'));
    previous = snapshot;
}
try {
    record('initial');
    view.dispatch({selection: {anchor: 1}});
    record('selection without markers');
    view.dispatch({changes: {from: 0, insert: '🦀'}});
    record('edit without markers');
    view.dispatch({effects: config.reconfigure(linter(null, {delay: 1000}))});
    record('provider configuration');
    view.dispatch(setDiagnostics(view.state, []));
    record('empty publication');
    view.dispatch(setDiagnostics(view.state, [
        {from: 4, to: 5, severity: 'warning', message: 'a'},
        {from: 6, to: 7, severity: 'error', message: 'b'},
    ]));
    record('publication');
    openLintPanel(view);
    record('open panel');
    view.dispatch({selection: {anchor: 0}});
    record('editor selection with panel open');
    const list = view.dom.querySelector('.cm-panel-lint [role=listbox]');
    list.dispatchEvent(new KeyboardEvent('keydown', {bubbles: true, cancelable: true, keyCode: 40}));
    record('select next panel row');
    view.dispatch({changes: {from: view.state.doc.length, insert: '!'}});
    record('edit after markers');
    view.dispatch({changes: {from: 0, insert: '!'}});
    record('edit before markers');
    closeLintPanel(view);
    record('close panel');
    view.dispatch(setDiagnostics(view.state, []));
    record('clear markers');
    view.dispatch({changes: {from: 0, to: 1}});
    record('edit after clear');
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows;
