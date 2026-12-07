import * as lint from '@codemirror/lint';
import {EditorView} from '@codemirror/view';

const output = [Object.keys(lint).sort().join(' ')];
let fired = 0;
const actions = ['Fix', 'FiX', '😀'].map(name => ({name, apply() { fired++; }}));
const calls = [], filters = [], row = {from: 0, to: 1, severity: 'warning', message: 'one', actions};
const source = () => { calls.push('s'); return [row]; };
const filter = name => list => { filters.push(name); return list; };
const a = filter('a'), b = filter('b');
let resolve;
const published = new Promise(r => { resolve = r; });
const view = new EditorView({doc: 'a', parent: document.body, extensions: [
    ...[a, a, b, a].map((markerFilter, i) => lint.linter(source, {markerFilter, autoPanel: i === 1})),
    EditorView.updateListener.of(u => {
        for (const tr of u.transactions) for (const e of tr.effects) if (e.is(lint.setDiagnosticsEffect)) resolve(e.value);
    }),
]});
lint.forceLinting(view);
const payload = await published;
let visits = 0;
lint.forEachDiagnostic(view.state, (d, from, to) => { if (d === row && from === 0 && to === 1) visits++; });
output.push(`sources=${calls.join('')} filters=${filters.join('')} payload=${payload.filter(d => d === row).length} count=${lint.diagnosticCount(view.state)} visits=${visits} options=${view.dom.querySelectorAll('.cm-panel-lint [role=option]').length}`);
for (const button of view.dom.querySelectorAll('.cm-diagnosticAction'))
    output.push(`panel ${JSON.stringify(button.getAttribute('aria-label'))} underline=${button.querySelector('u')?.textContent ?? '-'}`);
view.destroy();

// The bare effect can populate a gutter that has no body lint field. It can
// show buttons, but pressing one still requires that field for the live range.
const gutter = new EditorView({doc: 'a', parent: document.body, extensions: [lint.lintGutter({hoverTime: 0})]});
gutter.dispatch({effects: lint.setDiagnosticsEffect.of([row])});
gutter.dom.querySelector('.cm-lint-marker').dispatchEvent(new MouseEvent('mouseover'));
for (let i = 0; i < 50 && !gutter.dom.querySelector('.cm-diagnosticAction'); i++) await new Promise(r => setTimeout(r, 20));
const button = gutter.dom.querySelector('.cm-diagnosticAction');
let missing = false;
try { button.onmousedown(new MouseEvent('mousedown')); } catch (e) { if (!(e instanceof RangeError)) throw e; missing = true; }
output.push(`gutter ${JSON.stringify(button.getAttribute('aria-label'))} missingField=${+missing} called=${fired}`);
gutter.destroy();
globalThis.nativeSupport = output;
