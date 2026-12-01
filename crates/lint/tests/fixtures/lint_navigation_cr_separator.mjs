// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {nextDiagnostic, previousDiagnostic, setDiagnostics} from '@codemirror/lint';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const rows = [];
for (const [policy, separator, count] of [
    ['cr', '\r', 2], ['cr', '\r', 9], ['cr', '\r', 10],
    ['lf', '\n', 2], ['default', null, 2],
]) {
    const prefix = '😀x';
    const from = prefix.length;
    const to = from + count;
    const view = new EditorView({
        doc: `${prefix}${'\r'.repeat(count)}yz`,
        extensions: separator === null ? [] : [EditorState.lineSeparator.of(separator)],
        parent: document.body,
    });
    try {
        view.dispatch(setDiagnostics(view.state, [
            {from, to, severity: 'warning', message: 'line breaks'},
            {from: to, to: to + 2, severity: 'warning', message: 'tail'},
        ]));
        for (const command of [nextDiagnostic, nextDiagnostic, previousDiagnostic, previousDiagnostic]) {
            const handled = command(view);
            const {anchor, head} = view.state.selection.main;
            const bytes = pos => encoder.encode(view.state.sliceDoc(0, pos)).length;
            rows.push([policy, count, command === nextDiagnostic ? 'next' : 'previous',
                Number(handled), bytes(anchor), bytes(head)].join('\t'));
        }
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows;
