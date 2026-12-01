// Capture with capture_browser_fixture.mjs, @codemirror/lint, and the verified archives.
import {lintGutter, linter, setDiagnostics} from '@codemirror/lint';
import {EditorState} from '@codemirror/state';
import {EditorView, activateHover, showTooltip} from '@codemirror/view';

const lone = '🦀pre\rwarndetail\rnext';
const mixed = '🦀pre\rwarn\ndetail\rnext';
const gutter = 'warn\r🦀next';
const cases = [
    ['earlier line maps the anchors', 'body', lone, lone.indexOf('pre') + 1],
    ['later line keeps the tooltip', 'body', lone, lone.indexOf('next') + 1],
    ['insertion at line start', 'body', lone, lone.indexOf('warn')],
    ['insertion at line end', 'body', lone, lone.indexOf('\rnext')],
    ['LF is content on the anchor line', 'body', mixed, mixed.indexOf('detail') + 1],
    ['later line keeps the gutter tooltip', 'gutter', gutter, gutter.indexOf('next') + 1],
    ['insertion at gutter line end', 'gutter', gutter, gutter.indexOf('\r')],
];

const encoder = new TextEncoder();
const rows = [];
for (const [name, kind, source, edit] of cases) {
    const extensions = [EditorState.lineSeparator.of('\r'), linter(null)];
    if (kind === 'gutter') extensions.push(lintGutter());
    const view = new EditorView({doc: source, parent: document.body, extensions});
    const from = source.indexOf('warn');
    view.dispatch(setDiagnostics(view.state, [{from, to: from + 4, severity: 'warning', message: 'warning'}]));
    const bytes = pos => encoder.encode(view.state.sliceDoc(0, pos)).length;
    const at = bytes(edit);
    if (kind === 'gutter') {
        view.measure();
        const marker = view.dom.querySelector('.cm-lint-marker');
        const setTimeout = window.setTimeout;
        let dwell;
        try {
            window.setTimeout = (callback, delay) => {
                if (dwell || delay !== 300) throw Error('unexpected gutter dwell');
                dwell = callback;
                return 0;
            };
            marker.onmouseover();
        } finally {
            window.setTimeout = setTimeout;
        }
        dwell();
    } else {
        activateHover(view, from + 1, 1);
    }
    const anchor = () => {
        const tip = view.state.facet(showTooltip).find(Boolean);
        return tip ? `${bytes(tip.pos)}..${bytes(tip.end ?? tip.pos)}` : '-';
    };
    const before = anchor();
    if (before === '-') throw Error(`tooltip did not open: ${name}`);
    view.dispatch({changes: {from: edit, insert: 'é'}});
    rows.push([name, kind, source.replaceAll('\r', '\\r').replaceAll('\n', '\\n'), at, before, anchor()].join('\t'));
    view.destroy();
}
globalThis.nativeSupport = rows;
