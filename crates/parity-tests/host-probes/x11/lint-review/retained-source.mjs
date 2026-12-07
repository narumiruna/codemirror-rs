// Capture with capture_browser_fixture.mjs and @codemirror/lint 6.9.8.
import {Compartment} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {diagnosticCount, forEachDiagnostic, forceLinting, linter, setDiagnosticsEffect} from '@codemirror/lint';

const doc = Array(500).fill('abcd').join('\n');
const pause = () => new Promise(resolve => setTimeout(resolve, 20));
const output = [];
for (const phase of ['scroll', 'edit', 'remove', 'destroy', 'edit-destroy']) {
    const providers = new Compartment();
    let resume, retained, original, row, dispatches = 0, notifications = 0;
    const gate = new Promise(resolve => { resume = resolve; });
    const view = new EditorView({parent: document.body, doc, extensions: [
        EditorView.theme({'&': {height: '100px'}, '.cm-scroller': {overflow: 'auto'}}),
        providers.of(linter(async v => {
            retained = v;
            original = v.state.doc;
            const initial = v.visibleRanges[0];
            await gate;
            const {from, to} = v.visibleRanges.at(-1);
            if (initial.from !== 0 || initial.to >= original.length || from <= 0 || to !== v.state.doc.length)
                throw Error('expected a viewport move from the first to the last line');
            output.push(`${phase} read sameDoc=${+(v.state.doc === original)} len=${v.state.doc.length} head=${v.state.selection.main.head} visible=bottom`);
            v.dispatch({selection: {anchor: to}});
            v.focus();
            output.push(`${phase} callback head=${v.state.selection.main.head} focus=${+v.hasFocus}`);
            row = {from: to - 1, to, severity: 'warning', message: phase};
            return [row];
        }, {delay: 60000})),
        EditorView.updateListener.of(u => {
            if (u.transactions.some(t => t.effects.some(e => e.is(setDiagnosticsEffect)))) notifications++;
        }),
    ], dispatchTransactions(trs, v) {
        if (trs.some(t => t.effects.some(e => e.is(setDiagnosticsEffect)))) dispatches++;
        v.update(trs);
    }});
    for (let i = 0; i < 50 && view.visibleRanges[0].to >= doc.length; i++) await pause();
    forceLinting(view);
    if (retained !== view) throw Error('expected source invocation during force');
    const edit = phase.startsWith('edit');
    view.dispatch({selection: {anchor: 1}, ...(edit && {changes: {from: 0, insert: '!'}})});
    view.scrollDOM.scrollTop = view.scrollDOM.scrollHeight;
    for (let i = 0; i < 50 && view.visibleRanges.at(-1).to !== view.state.doc.length; i++) await pause();
    if (phase === 'remove') view.dispatch({effects: providers.reconfigure([])});
    if (phase.endsWith('destroy')) view.destroy();
    resume();
    await pause();
    if (!row) throw Error(`source did not finish: ${phase}`);
    let identity = false;
    forEachDiagnostic(retained.state, (d, from, to) => { identity = d === row && from === row.from && to === row.to; });
    output.push(`${phase} published=${dispatches} notified=${notifications} count=${diagnosticCount(retained.state)} identity=${+identity}`);
    if (!phase.endsWith('destroy')) view.destroy();
}
globalThis.nativeSupport = output;
