// Capture with capture_browser_fixture.mjs and SHA-512-pinned @codemirror/merge.
import {MergeView} from '@codemirror/merge';
import {EditorState, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const first = '😀 lead', second = 'second';
const cases = [
    ['recorded CRLF at exactly 1000 units', 1000, false, false],
    ['recorded CRLF above 1000 units', 1001, false, false],
    ['content CRLF at exactly 1000 units', 999, true, false],
    ['content CRLF above 1000 units', 1000, true, false],
    ['viewport starts between content CR and LF', 1000, true, true],
];

globalThis.nativeSupport = cases.map(([name, width, contentCRLF, innerViewport]) => {
    const tail = 'x'.repeat(width - first.length - second.length - 2);
    const lines = contentCRLF ? [first + '\r\n' + second, tail] : [first, second, tail];
    const separator = contentCRLF ? '\n' : '\r\n';
    const doc = Text.of(lines);
    const config = {doc, extensions: EditorState.lineSeparator.of(separator)};
    const pair = new MergeView({a: config, b: config, parent: document.body});
    const views = [pair.a, pair.b];
    const query = [], contentHeight = [120, 60];
    const viewport = innerViewport ? first.length + 1 : doc.line(doc.lines).from;
    const byte = (view, at) => encoder.encode(view.state.sliceDoc(0, at)).length;
    try {
        if (pair.chunks.length) throw Error('expected identical documents');
        for (const [i, view] of views.entries()) {
            // Return controlled heights so a viewport resync adds a distinct spacer.
            Object.defineProperties(view, {
                documentTop: {value: 0},
                contentHeight: {value: contentHeight[i]},
                viewport: {value: {from: viewport, to: doc.length}},
                lineBlockAt: {value: at => {
                    const top = at === 0 ? 0 : i === 0 ? 35 : 20;
                    query.push([i, byte(view, at), top]);
                    return {top};
                }},
            });
        }
        pair.measure();
        const spacers = views.map(view => {
            const result = [];
            for (const set of view.state.facet(EditorView.decorations)) {
                if (typeof set === 'function') continue;
                set.between(0, doc.length, (from, _to, {spec}) => {
                    if (spec.widget?.constructor.name === 'Spacer') {
                        result.push([byte(view, from), spec.widget.height, spec.side > 0]);
                    }
                });
            }
            return result;
        });
        return JSON.stringify({name, width, contentCRLF, viewport: byte(pair.a, viewport), contentHeight, query, spacers});
    } finally {
        pair.destroy();
    }
});
