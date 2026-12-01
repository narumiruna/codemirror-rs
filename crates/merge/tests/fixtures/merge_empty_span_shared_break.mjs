// Capture with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs and @codemirror/merge.
import {Change, MergeView} from '@codemirror/merge';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const cases = [
    ['built-in', '一baéaBb! 0ába0\n😀\n\n.0😀é1.\n😀ba a', '一baaB1á一áa0\n😀\n\n.0\n\n1! \na'],
    ['checked override', 'same 😀\n\nprefix old\nend', 'same 😀\n\nprefix new\nend'],
];

function capture(name, a, b, separator) {
    const position = a.indexOf('\n\n') + 1;
    const old = a.indexOf('old'), changed = b.indexOf('new');
    const diffConfig = name === 'checked override' ? {override: () => [
        new Change(position, position, position, position),
        new Change(old, old + 3, changed, changed + 3),
    ]} : undefined;
    const [rawA, rawB] = [a, b].map(text => text.replaceAll('\n', separator));
    const pair = new MergeView({a: {doc: rawA}, b: {doc: rawB}, diffConfig, parent: document.body});
    try {
        const views = [pair.a, pair.b];
        const offsets = views.map(({state}) => at => encoder.encode(state.doc.sliceString(
            0, Math.min(at, state.doc.length), separator)).length);
        const [A, B] = offsets;
        const chunk = pair.chunks.at(-1);
        const first = chunk.changes[0];
        if ([first.fromA, first.toA, first.fromB, first.toB].some(pos => pos !== -1)) {
            throw new Error('expected an empty span immediately before the chunk');
        }
        const ranges = pair.chunks.map(c => [A(c.fromA), A(c.toA), B(c.fromB), B(c.toB)]);
        const panes = views.map((view, i) => {
            const byte = offsets[i], lines = [];
            for (const source of view.state.facet(EditorView.decorations)) {
                const set = typeof source === 'function' ? source(view) : source;
                set.between(0, view.state.doc.length, (from, _to, {spec}) => {
                    if (spec.class === 'cm-changedLine') lines.push(byte(from));
                });
            }
            return {lines, viewport: [byte(view.viewport.from), byte(view.viewport.to)]};
        });
        const override = diffConfig?.override().map(c => [A(c.fromA), A(c.toA), B(c.fromB), B(c.toB)]);
        return JSON.stringify({name, separator, a: rawA, b: rawB, override, ranges, panes});
    } finally {
        pair.destroy();
    }
}

globalThis.nativeSupport = cases.flatMap(([name, a, b]) => ['\n', '\r\n'].map(separator =>
    capture(name, a, b, separator)));
