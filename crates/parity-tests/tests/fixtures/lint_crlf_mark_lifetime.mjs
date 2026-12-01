// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {forEachDiagnostic, linter, setDiagnostics} from '@codemirror/lint';
import {EditorState} from '@codemirror/state';
import {EditorView, activateHover, showTooltip} from '@codemirror/view';

const encoder = new TextEncoder();
const rows = [];
for (const [separator, lineBreak] of [[null, '\r\n'], ['\n', '\r\n'], ['\n', '\n']]) {
    const source = `🦀${lineBreak}bad`;
    const extensions = [linter(null, {autoPanel: true})];
    if (separator) extensions.push(EditorState.lineSeparator.of(separator));
    const view = new EditorView({doc: source, extensions, parent: document.body});
    const units = text => (separator ? text : text.replaceAll('\r\n', '\n')).length;
    const from = units('🦀'), to = from + units(lineBreak);
    view.dispatch(setDiagnostics(view.state, [{from, to, severity: 'warning', message: 'break'}]));
    activateHover(view, from, 1);
    let raw = source;
    const byteAt = offset => {
        let prefix = '';
        for (const part of raw.match(separator ? /./gsu : /\r\n|./gsu)) {
            if (units(prefix) === offset) break;
            prefix += part;
        }
        if (units(prefix) !== offset) throw Error('invalid offset');
        return encoder.encode(prefix).length;
    };
    function snapshot() {
        const markers = [], active = [];
        forEachDiagnostic(view.state, (_d, start, end) => markers.push([byteAt(start), byteAt(end)]));
        for (const decorations of view.state.facet(EditorView.decorations)) {
            if (typeof decorations === 'function') continue;
            decorations.between(0, view.state.doc.length, (start, end, mark) => {
                if (mark.spec.class === 'cm-lintRange cm-lintRange-active')
                    active.push([byteAt(start), byteAt(end)]);
            });
        }
        const hover = view.state.facet(showTooltip).filter(Boolean)
            .map(tip => [byteAt(tip.pos), byteAt(tip.end)]);
        return {markers, active, hover, panel: Boolean(view.dom.querySelector('.cm-panel-lint'))};
    }
    const range = [byteAt(from), byteAt(to)];
    const steps = [snapshot()];
    view.dispatch({changes: {from, insert: 'é'}});
    raw = `🦀é${lineBreak}bad`;
    steps.push(snapshot());
    view.dispatch({changes: {from: from + 1, to: to + 1}});
    raw = '🦀ébad';
    steps.push(snapshot());
    view.destroy();
    rows.push({source, separator, range, steps});
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
