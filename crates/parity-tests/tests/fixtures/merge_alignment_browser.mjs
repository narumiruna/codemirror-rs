// Capture with capture_browser_fixture.mjs, package @codemirror/merge.
import {MergeView} from '@codemirror/merge';
import {EditorView} from '@codemirror/view';

function readSpacers(view, byte) {
    const values = [];
    for (const source of view.state.facet(EditorView.decorations)) {
        if (typeof source === 'function') continue;
        source.between(0, view.state.doc.length, (from, _to, value) => {
            const {widget, side} = value.spec;
            if (widget?.constructor.name === 'Spacer' && widget.height > 0) {
                values.push([byte(from), widget.height, side > 0]);
            }
        });
    }
    return values;
}

function byteOffsets(raw) {
    const offsets = new Map([[0, 0]]);
    let units = 0, bytes = 0;
    for (const scalar of raw.match(/\r\n|[\s\S]/gu) ?? []) {
        units += scalar === '\r\n' ? 1 : scalar.length;
        offsets.set(units, bytes += new TextEncoder().encode(scalar).length);
    }
    return position => {
        const byte = offsets.get(Math.min(position, units));
        if (byte === undefined) throw Error(`not a scalar boundary: ${position}`);
        return byte;
    };
}

const padding = 'padding001\n'.repeat(112);
const examples = [
    ['unequal headers', 'shared', 'shared', [[4, 8, 0, 0, 0], [12, 8, 0, 0, 0]]],
    ['wrapped edits with Unicode and CRLF', 'same\r\nold 😀 words\r\ncommon line\r\nlast',
        'same\r\nnew 😀 words\r\ncommon line\r\nlast', [[0, 0, 0, 22, 5], [0, 0, 0, 16, 14]]],
    ['viewport sync inside a long unchanged region', 'old top\n' + padding + 'unfinished tail',
        'new top\nextra line\n' + padding + 'unfinished tail', [[0, 0, 0, 0, 0], [0, 0, 600, 30, 15]]],
    ['tolerance retains a prior height', 'first\nold words\nsame last line',
        'first\nnew words\nsame last line', [[0, 0, 0, 16, 3], [0, 0, 0, 16.75, 3]]],
    ['peer is empty', 'old\nlines\nwithout terminator', '', [[0, 0, 0, 0, 0]]],
];

globalThis.nativeSupport = examples.flatMap(([name, a, b, rounds]) => {
    const pair = new MergeView({a: {doc: a}, b: {doc: b}, parent: document.body});
    const views = [pair.a, pair.b], bytes = [byteOffsets(a), byteOffsets(b)];
    try {
        return rounds.map(([topA, topB, pos, extraA, extraB], round) => {
            const old = views.map((view, index) => readSpacers(view, bytes[index]));
            const tops = [topA, topB], extras = [extraA, extraB];
            const geometry = views.map((view, index) => {
                const doc = view.state.doc;
                const byte = bytes[index];
                const viewport = pos === 0 ? 0 : doc.lineAt(pos + index * 23).from;
                const content_height = doc.lines * 20 + extras[index] + old[index].reduce((n, s) => n + s[1], 0);
                return {document_top: tops[index], content_height, viewport_start: byte(viewport), viewport};
            });
            const queries = [];
            for (const [i, view] of views.entries()) {
                Object.defineProperties(view, {
                    documentTop: { configurable: true, value: geometry[i].document_top },
                    contentHeight: { configurable: true, value: geometry[i].content_height },
                    viewport: { configurable: true, value: {from: geometry[i].viewport, to: view.state.doc.length} },
                    lineBlockAt: { configurable: true, value(at) {
                        const line = view.state.doc.lineAt(Math.min(at, view.state.doc.length)).number;
                        const byte = bytes[i](at);
                        const oldHeight = old[i].filter(spacer => spacer[0] < byte).reduce((n, s) => n + s[1], 0);
                        const extra = line === 1 ? 0 : extras[i] * (line > 40 ? 1 : 0.5);
                        const top = (line - 1) * 20 + oldHeight + extra;
                        queries.push([i, byte, top]);
                        return {top};
                    }},
                });
            }
            pair.measure();
            const spacers = views.map((view, i) => readSpacers(view, bytes[i]));
            return JSON.stringify({name, round, a, b, geometry, old, queries, spacers});
        });
    } finally {
        pair.destroy();
    }
});
