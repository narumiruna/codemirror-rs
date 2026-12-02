// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {forEachDiagnostic, nextDiagnostic, previousDiagnostic, setDiagnostics} from '@codemirror/lint';
import {EditorState, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const cases = [
    // The first two documents have the same bytes but different stored lines.
    ['content LF', 'stored', 'default', ['😀x\n\nz'], '\n\n'],
    ['two breaks', 'stored', 'default', ['😀x', '', 'z'], '\n\n'],
    ['content CRLF', 'stored', 'crlf', ['😀x\r\nz'], '\r\n'],
    ['content LF after CR', 'stored', 'crlf', ['😀x\r\nz'], '\n', '\r'],
    ['content CR next to a break', 'stored', 'crlf', ['😀x\r', 'z'], '\r\n'],
    ['break immediately after content CR', 'stored', 'crlf', ['😀x\r', 'z'], '\n', '\r'],
    ['CR facet does not reinterpret content CR', 'stored', 'cr', ['😀x\r', 'z'], '\r'],
    ['CR facet does not override the stored break', 'stored', 'cr', ['😀x', 'z'], '\n'],
    ['parsed custom separator', 'parsed', 'custom', ['😀x||z'], '\n'],
    ['unmatched LF with a custom separator', 'parsed', 'custom', ['😀x\n||z'], '\n'],
    ['parsed CR separator', 'parsed', 'cr', ['😀x\rz'], '\n'],
    ['nine stored breaks', 'stored', 'cr', ['😀x', ...Array(8).fill(''), 'z'], '\n'.repeat(9)],
    ['ten stored breaks', 'stored', 'cr', ['😀x', ...Array(9).fill(''), 'z'], '\n'.repeat(10)],
];
const separators = {crlf: '\r\n', cr: '\r', custom: '||'};
const encoder = new TextEncoder();
const escape = text => text.replaceAll('\r', '\\r').replaceAll('\n', '\\n');
const rows = [];
for (const [label, mode, policy, lines, span, before = ''] of cases) {
    const doc = mode === 'stored' ? Text.of(lines) : lines[0];
    const extensions = policy === 'default' ? [] : [EditorState.lineSeparator.of(separators[policy])];
    const view = new EditorView({doc, extensions, parent: document.body});
    try {
        const from = '😀x'.length + before.length, to = from + span.length;
        const source = view.state.doc.toString();
        if (source.slice(from, to) !== span) throw new Error(label);
        const byte = pos => encoder.encode(source.slice(0, pos)).length;
        const range = (from, to) => `${byte(from)}..${byte(to)}`;
        view.dispatch(setDiagnostics(view.state, [{from, to, severity: 'warning', message: 'diagnostic'}]));
        const marks = [];
        for (const decorations of view.state.facet(EditorView.decorations)) {
            if (typeof decorations === 'function') continue;
            for (const mark = decorations.iter(); mark.value; mark.next()) {
                if (!mark.value.spec.diagnostics) continue;
                marks.push(`${mark.value.widget ? 'point' : 'mark'}:${range(mark.from, mark.to)}`);
            }
        }
        const mapped = [];
        forEachDiagnostic(view.state, (_, from, to) => mapped.push(range(from, to)));
        const navigate = (command, anchor) => {
            view.dispatch({selection: {anchor}});
            if (!command(view)) return '-';
            const {anchor: start, head} = view.state.selection.main;
            return range(start, head);
        };
        rows.push([label, mode, policy, lines.map(escape).join(';'), range(from, to),
            marks.join(','), mapped.join(','), navigate(nextDiagnostic, 0),
            navigate(previousDiagnostic, view.state.doc.length)].join('\t'));
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows;
