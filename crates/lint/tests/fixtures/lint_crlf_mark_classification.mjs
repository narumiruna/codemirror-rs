// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {setDiagnostics} from '@codemirror/lint';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const prefix = '😀x';
const encoder = new TextEncoder();
const rows = [];
const policies = [['default', null], ['lf', '\n'], ['crlf', '\r\n'], ['cr', '\r']];
const samples = [
    ['CR', '\r'], ['LF', '\n'], ['CRLF', '\r\n'],
    ['CRLF+LF', '\r\n\n'], ['LF+CRLF', '\n\r\n'], ['LF+CR', '\n\r'],
];
for (const [policy, separator] of policies) {
    for (const [label, breaks] of samples) {
        const through = prefix + breaks;
        const view = new EditorView({doc: through + 'y', parent: document.body,
            extensions: separator === null ? [] : [EditorState.lineSeparator.of(separator)]});
        try {
            const from = view.state.toText(prefix).length, to = view.state.toText(through).length;
            const bytes = new Map([[from, encoder.encode(prefix).length], [to, encoder.encode(through).length]]);
            view.dispatch(setDiagnostics(view.state, [{from, to, severity: 'warning', message: 'breaks'}]));
            const marks = [];
            for (const decorations of view.state.facet(EditorView.decorations)) {
                if (typeof decorations === 'function') continue;
                for (const mark = decorations.iter(); mark.value; mark.next()) {
                    if (!mark.value.spec.diagnostics) continue;
                    const kind = mark.value.widget ? 'point' : 'mark';
                    marks.push(`${kind}:${bytes.get(mark.from)}..${bytes.get(mark.to)}`);
                }
            }
            rows.push([policy, label, ...marks].join('\t'));
        } finally {
            view.destroy();
        }
    }
}
globalThis.nativeSupport = rows;
