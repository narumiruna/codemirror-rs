// Run with capture_browser_fixture.mjs, package @codemirror/lint and the verified archives.
import {lintGutter, linter, setDiagnostics} from '@codemirror/lint';
import {EditorState} from '@codemirror/state';
import {EditorView, activateHover, showTooltip} from '@codemirror/view';

const encoder = new TextEncoder();
const source = '🦀a\r\nnext';
const range = [0, 5];
const rows = [];
for (const [separator, edge, keep] of [
    ['\n', 'line end', false],
    ['\n', 'next line', false],
    ['\n', 'line end', true],
    [null, 'line end', false],
    [null, 'next line', false],
    ['\r\n', 'line end', false],
    ['\r\n', 'next line', false],
]) {
    const outcomes = {};
    for (const kind of ['body', 'gutter']) {
        const editor = new EditorView({doc: source, parent: document.body, extensions: [
            linter(null, keep ? {hideOn: () => false} : {}),
            separator === null ? [] : EditorState.lineSeparator.of(separator),
            kind === 'gutter' ? lintGutter() : [],
        ]});
        editor.dispatch(setDiagnostics(editor.state, [
            {from: 0, to: '🦀a'.length, severity: 'warning', message: 'diagnostic'},
        ]));
        if (kind === 'body') {
            activateHover(editor, 0, 1);
        } else {
            editor.measure();
            const marker = editor.dom.querySelector('.cm-lint-marker');
            const originalSetTimeout = window.setTimeout;
            let dwell;
            try {
                window.setTimeout = (callback, delay) => {
                    if (delay !== 300 || dwell) throw Error('unexpected gutter dwell');
                    dwell = callback;
                    return 0;
                };
                marker.onmouseover();
            } finally {
                window.setTimeout = originalSetTimeout;
            }
            dwell();
        }
        const active = () => editor.state.facet(showTooltip).some(Boolean);
        if (!active()) throw Error(`missing initial ${kind} tooltip`);
        const pos = edge === 'line end' ? editor.state.doc.line(1).to : editor.state.doc.line(2).from;
        editor.dispatch({changes: {from: pos, insert: 'x'}});
        outcomes[kind] = active();
        editor.destroy();
    }
    // Match the browser line bounds to positions in the original (un-normalized) string.
    const prefix = edge === 'next line' ? '🦀a\r\n' : separator === '\n' ? '🦀a\r' : '🦀a';
    rows.push({source, range, separator, edge, keep, at: encoder.encode(prefix).length, outcomes});
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
