// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {forEachDiagnostic, forceLinting, linter, setDiagnostics} from '@codemirror/lint';
import {EditorView} from '@codemirror/view';

const providers = Array.from({length: 2}, () => Promise.withResolvers());
const markerFilter = diagnostics => diagnostics.filter(d => d.message !== 'hidden').toReversed();
const view = new EditorView({doc: 'word', parent: document.body, extensions: providers.map(
    ({promise}) => linter(() => promise, {autoPanel: true, delay: 10000, markerFilter}))});
let action, retained;
const first = {from: 0, to: 2, severity: 'warning', message: 'first', actions: [{
    name: 'Fix', apply(_view, from, to) { action = `${from}..${to}`; },
}]};
const hidden = {from: 0, to: 2, severity: 'error', message: 'hidden'};
const later = {from: 0, to: 2, severity: 'hint', message: 'later'};
const steps = [];
function record(step, click = false) {
    const rows = [...view.dom.querySelectorAll('.cm-panel-lint [role=option]')];
    const text = row => row.querySelector('.cm-diagnosticText').textContent;
    const diagnostics = [];
    let original = false;
    forEachDiagnostic(view.state, diagnostic => {
        diagnostics.push(diagnostic.message);
        original ||= diagnostic === first;
    });
    action = '-';
    if (click) {
        retained.querySelector('button').dispatchEvent(new MouseEvent('mousedown', {cancelable: true}));
    }
    steps.push([step, diagnostics.join(','), rows.map(text).join(','),
        text(rows.find(row => row.hasAttribute('aria-selected'))),
        Number(original), Number(rows.includes(retained)), action].join('\t'));
    return rows[0];
}
const wait = ms => new Promise(done => setTimeout(done, ms));
forceLinting(view);
providers[0].resolve([first, hidden]);
await wait(210);
retained = record('partial');
providers[1].resolve([later]);
await wait(0);
record('complete', true);
view.dispatch(setDiagnostics(view.state, [{...first}, hidden, later]));
await wait(110);
record('replace', true);
view.destroy();
globalThis.nativeSupport = steps;
