// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {forEachDiagnostic, forceLinting, linter, setDiagnostics} from '@codemirror/lint';
import {EditorView} from '@codemirror/view';

const steps = [], resolve = [];
const view = new EditorView({doc: 'é word', parent: document.body, extensions: [0, 1].map(index =>
    linter(() => new Promise(done => { resolve[index] = done; }), {delay: 10000, autoPanel: true}))});
const byte = pos => new TextEncoder().encode(view.state.sliceDoc(0, pos)).length;
const first = {from: 2, to: 6, severity: 'warning', message: 'first', actions: [{
    name: 'Fix', apply(_view, from, to) { applied = `${byte(from)}..${byte(to)}`; },
}]};
const second = {from: 0, to: 1, severity: 'error', message: 'second'};
const snapshot = () => Array.from(view.dom.querySelectorAll('.cm-panel-lint [role=option]'));
let retainedRow, applied;
function record(step, click = false) {
    const rows = snapshot();
    let containsOriginal = false;
    const ranges = [];
    forEachDiagnostic(view.state, (diagnostic, from, to) => {
        containsOriginal ||= diagnostic === first;
        ranges.push(`${diagnostic.message}:${byte(from)}..${byte(to)}`);
    });
    applied = '-';
    if (click) retainedRow.querySelector('button').dispatchEvent(new MouseEvent('mousedown', {cancelable: true}));
    const selected = rows.find(row => row.hasAttribute('aria-selected'));
    steps.push([step, ranges.join(',') || '-', selected?.querySelector('.cm-diagnosticText').textContent || '-',
        Number(containsOriginal), Number(rows.includes(retainedRow)), applied].join('\t'));
}
const wait = ms => new Promise(done => setTimeout(done, ms));
forceLinting(view);
resolve[0]([first]);
await wait(0);
record('waiting');
await wait(210);
retainedRow = snapshot()[0];
record('partial');
resolve[1]([second]);
await wait(0);
record('complete', true);
view.dispatch({changes: {from: 0, insert: '!'}});
await wait(110);
record('mapped', true);
view.dispatch(setDiagnostics(view.state, [{...first, from: 3, to: 7}, {...second, from: 1, to: 2}]));
await wait(110);
record('replacement', true);
view.destroy();
globalThis.nativeSupport = steps;
