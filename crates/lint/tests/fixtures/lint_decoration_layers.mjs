// Capture with capture_browser_fixture.mjs, @codemirror/lint, and the verified archives.
import {linter, setDiagnostics} from '@codemirror/lint';
import {EditorView} from '@codemirror/view';

const view = new EditorView({doc: '😀aabb tail', parent: document.body, extensions: linter(null)});
const encoder = new TextEncoder();
const steps = [];
const identities = new Map();
function record(step) {
    const bytes = pos => encoder.encode(view.state.sliceDoc(0, pos)).length;
    const ranges = [];
    for (const decorations of view.state.facet(EditorView.decorations)) {
        if (typeof decorations === 'function') continue;
        decorations.between(0, view.state.doc.length, (from, to, value) => {
            if (!value.spec.diagnostics) return;
            if (!identities.has(value)) identities.set(value, identities.size + 1);
            const kind = value.widget ? 'point' : 'mark';
            ranges.push(`${bytes(from)}:${bytes(to)}:${kind}:${identities.get(value)}`);
        });
    }
    steps.push([step, ...ranges].join('\t'));
}
const publish = point => view.dispatch(setDiagnostics(view.state, [
    {from: 2, to: view.state.doc.length, severity: 'warning', message: 'span'},
    {from: point, to: point, severity: 'error', message: 'point'},
]));
publish(4);
record('publish');
view.dispatch({selection: {anchor: 2}});
record('move cursor');
view.dispatch({changes: {from: 2, to: 4}});
record('remove overlap edge');
view.dispatch({changes: {from: 2, insert: 'é'}});
record('insert at point');
publish(2);
record('republish');
view.destroy();
globalThis.nativeSupport = steps;
