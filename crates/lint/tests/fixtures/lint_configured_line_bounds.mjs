// Replay with the SHA-512-pinned @codemirror/lint module in headless Chromium.
import {lintGutter, setDiagnostics} from '@codemirror/lint';
import {EditorState} from '@codemirror/state';
import {EditorView, activateHover, showTooltip} from '@codemirror/view';

const policies = {
    default: [null, /\r\n?|\n/g],
    lf: ['\n', /\n/g],
    cr: ['\r', /\r/g],
    crlf: ['\r\n', /\r\n/g],
};
const encoder = new TextEncoder();
const bytes = text => encoder.encode(text).length;
const escaped = text => text.replaceAll('\r', '\\r').replaceAll('\n', '\\n');
const rows = [];

function withDiagnostics(policy, source, names, run) {
    const [separator, breaks] = policies[policy];
    const extensions = [lintGutter()];
    if (separator !== null) extensions.push(EditorState.lineSeparator.of(separator));
    const view = new EditorView({doc: source, parent: document.body, extensions});
    try {
        const position = offset => view.state.toText(source.slice(0, offset)).length;
        const diagnostics = names.map((message, i) => {
            const start = source.indexOf(message), end = start + message.length;
            if (start < 0) throw Error(`missing ${message}`);
            return {message, from: position(start), to: position(end),
                severity: i % 2 ? 'warning' : 'error'};
        });
        view.dispatch(setDiagnostics(view.state, diagnostics));
        view.measure();
        const marks = view.dom.querySelectorAll('.cm-gutter-lint .cm-lint-marker');
        const lineStarts = [0, ...[...source.matchAll(breaks)].map(m => m.index + m[0].length)];
        const raw = pos => bytes(source.slice(0, lineStarts[view.state.doc.lineAt(pos).number - 1]));
        run(view, marks, raw, position, diagnostics);
    } finally {
        view.destroy();
    }
}

function openGutter(view, mark) {
    const timer = window.setTimeout;
    let dwell;
    try {
        window.setTimeout = (callback, delay) => {
            if (dwell || delay !== 300) throw Error('unexpected gutter hover timer');
            dwell = callback;
            return 0;
        };
        mark.onmouseover();
    } finally {
        window.setTimeout = timer;
    }
    dwell();
    const tooltip = view.state.facet(showTooltip).find(Boolean);
    if (!tooltip) throw Error('gutter tooltip did not open');
    return tooltip;
}

const source = '🦀start\rinside\nmore\r\nwarn\npiece\r\nend\rtrail';
const names = ['trail', 'piece', 'warn', 'inside', 'more', 'start'];
for (const policy of Object.keys(policies)) {
    withDiagnostics(policy, source, names, (view, markers, raw) => {
        const groups = [...markers].map(mark => {
            const tip = openGutter(view, mark);
            const items = [...tip.create(view).dom.querySelectorAll('.cm-diagnosticText')];
            return `${raw(tip.pos)}:${items.map(item => item.textContent).join(',')}`;
        });
        rows.push(['gutter', policy, escaped(source), names.join(','), groups.join(';')].join('\t'));
    });
}

const body = '🦀left\r\nbefore\nwarn\nafter\r\nright';
const gutter = 'warn\n🦀detail\r\nright';
const edits = [
    ['body', body, body.indexOf('left') + 1, 'prior line'],
    ['body', body, body.indexOf('before') + 1, 'same line before lone LF'],
    ['body', body, body.indexOf('after') + 1, 'same line after lone LF'],
    ['body', body, body.indexOf('\r\nright'), 'anchor line end'],
    ['body', body, body.indexOf('right') + 1, 'later line'],
    ['gutter', gutter, gutter.indexOf('detail') + 1, 'same line after lone LF'],
    ['gutter', gutter, gutter.indexOf('right') + 1, 'later line'],
];
for (const [kind, source, offset, label] of edits) {
    withDiagnostics('crlf', source, ['warn'], (view, marks, _raw, position, [diagnostic]) => {
        if (kind === 'gutter') openGutter(view, marks[0]);
        else activateHover(view, diagnostic.from + 1, 1);
        const anchor = () => {
            const tip = view.state.facet(showTooltip).find(Boolean);
            const at = pos => bytes(view.state.sliceDoc(0, pos));
            return tip ? `${at(tip.pos)}..${at(tip.end ?? tip.pos)}` : '-';
        };
        const before = anchor();
        if (before === '-') throw Error(`tooltip did not open: ${label}`);
        view.dispatch({changes: {from: position(offset), insert: 'é'}});
        rows.push(['hover', kind, label, escaped(source), bytes(source.slice(0, offset)), before, anchor()].join('\t'));
    });
}
globalThis.nativeSupport = rows;
