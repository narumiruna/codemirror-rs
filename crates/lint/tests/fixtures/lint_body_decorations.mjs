// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {linter, setDiagnostics} from '@codemirror/lint';
import {StateEffect} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const source = '😀ab c\nz';
const diagnostics = [
    [3, 5, 'error', 'inner important'],
    [2, 6, 'warning', 'outer'],
    [4, 4, 'info', 'point-class-ignored'],
    [6, 7, 'hint', 'newline-class-ignored'],
    [7, 8, 'info', ''],
    [0, 2, 'error', 'hidden'],
];
const steps = [];
const view = new EditorView({doc: source, parent: document.body, extensions: [linter(null, {
    markerFilter: items => items.filter(item => item.markClass !== 'hidden'),
})]});
const encoder = new TextEncoder();
function record(step) {
    const bytes = pos => encoder.encode(view.state.sliceDoc(0, pos)).length;
    const marks = [];
    for (const decorations of view.state.facet(EditorView.decorations)) {
        if (typeof decorations === 'function') continue;
        for (const cursor = decorations.iter(); cursor.value; cursor.next()) {
            const {from, to, value} = cursor;
            if (!value.spec.diagnostics) continue;
            const point = value.widget !== null;
            marks.push([
                bytes(from), bytes(to),
                point ? value.widget.toDOM(view).className : value.spec.class,
                !point && value.startSide < 0,
                !point && value.endSide > 0,
            ]);
        }
    }
    steps.push([step, ...marks.map(mark => mark.join(','))].join('\t'));
}
record('initial');
view.dispatch(setDiagnostics(view.state, diagnostics.map(([from, to, severity, markClass]) => ({
    from, to, severity, markClass, message: markClass,
}))));
record('publish');
view.dispatch({changes: {from: 3, insert: 'é'}});
record('insert at overlap edge');
view.dispatch({changes: {from: 5, insert: '!'}});
record('insert at point');
view.dispatch({changes: {from: 4, to: 6}});
record('delete through point');
view.dispatch({effects: StateEffect.reconfigure.of([])});
record('disable');
view.destroy();
globalThis.nativeSupport = steps;
