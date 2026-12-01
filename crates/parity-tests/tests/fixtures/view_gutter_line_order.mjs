// Replay with capture_browser_fixture.mjs and the pinned @codemirror/view archives.
import {Prec, RangeSet} from '@codemirror/state';
import {EditorView, GutterMarker, gutter, gutterLineClass, lineNumberMarkers, lineNumbers} from '@codemirror/view';

const doc = 'a😀\n\nlast';
const calls = [];
const bytes = pos => new TextEncoder().encode(doc.slice(0, pos)).length;

class Marker extends GutterMarker {
    constructor(className, text) {
        super();
        this.elementClass = className;
        if (text !== undefined) this.toDOM = () => document.createTextNode(text);
    }
}

function custom(side) {
    return gutter({
        class: side,
        side,
        markers(view) {
            calls.push(['markers', side]);
            return RangeSet.of(new Marker(`local-${side}`).range(view.state.doc.line(3).from));
        },
        initialSpacer() {
            calls.push(['spacer', side]);
            return new Marker('', 'WW');
        },
        lineMarker(view, line, others) {
            const number = view.state.doc.lineAt(line.from).number;
            calls.push(['line', side, number, bytes(line.from), others.map(m => m.elementClass)]);
            return side === 'before' && number === 2 ? null : new Marker('', `${side}:${calls.length}`);
        },
    });
}

const view = new EditorView({doc, parent: document.body, extensions: [
    lineNumbers({formatNumber(number) {
        calls.push(['format', number]);
        return `n${number}:${calls.length}`;
    }}),
    custom('before'),
    Prec.high(custom('after')),
    lineNumberMarkers.of(RangeSet.of(new Marker('override', 'empty').range(4))),
    gutterLineClass.of(RangeSet.of(new Marker('shared').range(5))),
]});

const element = row => [row.textContent, Array.from(row.classList).slice(1)];
const slots = Array.from(view.dom.querySelectorAll('.cm-gutter'), column => {
    const side = column.parentElement.classList.contains('cm-gutters-before') ? 'before' : 'after';
    const spacer = column.firstElementChild;
    if (spacer.style.visibility !== 'hidden') throw new Error('missing spacer');
    return {side, class: column.classList[1], spacer: element(spacer), rows: Array.from(column.children).slice(1).map(element)};
});
view.destroy();
globalThis.nativeSupport = [JSON.stringify({calls, slots})];
