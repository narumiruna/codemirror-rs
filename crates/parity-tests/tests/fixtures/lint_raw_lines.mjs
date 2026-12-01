// Run with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {diagnosticCount, forEachDiagnostic, lintGutter, setDiagnostics} from '@codemirror/lint';
import {EditorState} from '@codemirror/state';
import {EditorView, activateHover, showTooltip} from '@codemirror/view';

const encoder = new TextEncoder();
const rows = [];
for (const [name, source, separator] of [
    ['default mixed endings', '🦀\rbad\r\nzz\nend', null],
    ['explicit LF keeps CR as content', '🦀\rbad\nzz', '\n'],
]) {
    const units = (raw, at) => {
        const prefix = raw.slice(0, at);
        return (separator ? prefix : prefix.replaceAll('\r\n', '\n')).length;
    };
    const byteAt = (raw, position) => {
        let at = 0, count = 0;
        for (const part of raw.match(separator ? /./gsu : /\r\n|./gsu) ?? []) {
            if (count === position) break;
            count += units(part, part.length);
            at += part.length;
        }
        if (count !== position) throw Error('expected a source boundary');
        return encoder.encode(raw.slice(0, at)).length;
    };
    const gutter = lintGutter();
    const extensions = separator ? [gutter, EditorState.lineSeparator.of(separator)] : gutter;
    const view = new EditorView({doc: source, extensions, parent: document.body});
    const bad = source.indexOf('bad');
    const tail = source.indexOf('zz');
    const input = [['cr', bad - 1, bad], ['bad', bad, bad + 3],
        ['break', bad + 3, tail], ['tail', tail, tail + 2]];
    view.dispatch(setDiagnostics(view.state, input.map(([message, from, to]) => ({
        message, from: units(source, from), to: units(source, to), severity: 'warning',
    }))));
    const entries = [];
    forEachDiagnostic(view.state, (d, from, to) => {
        entries.push([d.message, byteAt(source, from), byteAt(source, to)]);
    });
    const markers = [];
    for (const it = view.state.field(gutter[1]).iter(); it.value; it.next()) {
        markers.push([byteAt(source, it.from), it.value.diagnostics.map(d => d.message)]);
    }
    const count = diagnosticCount(view.state);
    activateHover(view, units(source, bad + 1), 1);
    const hover = raw => view.state.facet(showTooltip).filter(Boolean)
        .map(t => [byteAt(raw, t.pos), byteAt(raw, t.end)]);
    const initialHover = hover(source);
    if (initialHover.length !== 1) throw Error('missing initial lint hover');
    let raw = source;
    const steps = [];
    for (const [at, insert] of [[0, 'é'], [bad + 1, 'x']]) {
        const byte = byteAt(raw, units(raw, at));
        view.dispatch({changes: {from: units(raw, at), insert}});
        raw = raw.slice(0, at) + insert + raw.slice(at);
        steps.push({byte, insert, text: raw, hover: hover(raw)});
    }
    view.destroy();
    rows.push({name, source, separator, count, entries, markers, initialHover, steps,
        hit: byteAt(source, units(source, bad + 1)),
        input: input.map(([msg, from, to]) => [msg, byteAt(source, units(source, from)),
            byteAt(source, units(source, to))]),
    });
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
