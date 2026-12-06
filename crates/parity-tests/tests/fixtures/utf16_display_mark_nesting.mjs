// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs
// and local SHA-512-verified @codemirror/view 6.44.0 / @codemirror/state 6.7.6 archives.
// Chromium headless shell 159.0.8154.6 (macOS arm64), executable SHA-512:
// 8bcd9d5cb9e438c41e0b3c3468378b62e29c049d286863ed4236838a4ddd0bb9362f1881d4f2bfe4d7a65b84cc35c369b61d294837017525f572cdbb325918f8
import {EditorState, Text} from '@codemirror/state';
import {Decoration, EditorView, WidgetType} from '@codemirror/view';

// Positions 3 and 4 are literal LF and CR inside the line. Positions 6,
// 10 and 11 are stored breaks. Position 2 splits the surrogate pair.
const lines = [[65, 0xd83d, 0xde00, 10, 13, 0xd800], [0xdc00, 66, 67], [], [68, 69]];
const mark = (from, to, cls, start = false, end = false) => ['mark', from, to, cls, start, end];
const replace = (from, to, name) => ['replace', from, to, name];
const widget = (at, name, side) => ['widget', at, at, name, side];
const cases = [
    ['crossed-precedence-and-line-breaks', [
        [mark(0, 6, 'first'), mark(2, 9, 'crossing')],
        [mark(1, 8, 'outer'), mark(8, 12, 'second')],
    ]],
    ['same-class-seams-and-stack-changes', [
        [mark(0, 2, 'same'), mark(2, 4, 'same', true, false), mark(4, 6, 'same'), mark(8, 9, '')],
        [mark(1, 8, 'outer'), mark(5, 9, 'outer'), mark(10, 11, 'stored-break-only')],
    ]],
    ['widget-side-and-replacement-keep-visible-marks', [
        [mark(0, 2, 'first', false, true), mark(2, 9, 'next', true, false), widget(2, 'low-after', 1)],
        [mark(0, 13, 'outer'), widget(2, 'high-before', -1), replace(3, 8, 'skip'),
            widget(9, 'end-before', -1), widget(9, 'end-after', 1)],
    ]],
    ['joined-lines-and-block-reset', [
        [mark(0, 14, 'outer', true, true), mark(1, 12, 'inner')],
        [replace(3, 8, ''), ['block', 9, 12, 'block'], mark(10, 14, 'tail', true, true)],
    ]],
    ['stack-prefix-with-an-equal-class-that-ends', [
        [mark(0, 3, 'same'), mark(1, 6, 'same'), mark(4, 9, 'same')],
        [mark(0, 8, 'outer'), mark(2, 5, 'nested')],
    ]],
    ['coincident-point-and-line-decoration', [[
        mark(0, 5, 'outer'), ['line', 0, 0, 'line-class'],
        widget(1, 'a', -2), widget(1, 'b', -1), widget(1, 'c', 1), widget(1, 'd', 2),
        mark(1, 3, 'inner'),
    ]]],
    ['one-mark-spans-multiple-dom-text-chunks', [[mark(0, 1170, 'outer'), mark(1100, 1180, 'inner')]],
        [Array(1180).fill(65), [66]]],
];

class Label extends WidgetType {
    constructor(name) { super(); this.name = name; }
    eq(other) { return this.name === other.name; }
    toDOM() {
        const node = document.createElement('span');
        node.textContent = this.name;
        return node;
    }
}

function decode([kind, from, to, text, a, b]) {
    let value;
    switch (kind) {
    case 'mark': value = Decoration.mark({class: text, inclusiveStart: a, inclusiveEnd: b}); break;
    case 'widget': value = Decoration.widget({widget: new Label(text), side: a}); break;
    case 'line': value = Decoration.line({class: text}); break;
    default: value = Decoration.replace({widget: text ? new Label(text) : undefined, block: kind === 'block'});
    }
    return value.range(from, to);
}

function capture(view, name) {
    const root = view.contentDOM.cmTile;
    const length = view.state.doc.length;
    if (root.length !== length || view.viewport.from !== 0 || view.viewport.to !== length)
        throw new Error(`Incomplete display for ${name}`);
    const blocks = [], marks = [];
    root.blockTiles((tile, from) => {
        const range = [from, from + tile.length], breakAfter = !!tile.breakAfter;
        if (tile.isWidget()) {
            blocks.push(['block', range, breakAfter, tile.widget.name]);
            return;
        }
        if (!tile.isLine()) throw new Error('expected line tile');
        const block = blocks.length, runs = [];
        const children = (parent, from, markParent) => {
            let mergeText = false;
            for (const child of parent.children) {
                const to = from + child.length;
                if (child.mark) {
                    const id = marks.length, firstRun = runs.length;
                    marks.push(null);
                    children(child, from, id);
                    marks[id] = [block, firstRun, runs.length, child.dom.getAttribute('class') ?? '', markParent];
                } else if (child.isText()) {
                    if (mergeText) runs.at(-1)[1][1] = to;
                    else runs.push(['text', [from, to]]);
                } else if (child.isWidget() && child.dom.nodeName !== 'BR') {
                    runs.push(['widget', [from, to], child.widget.name ?? null]);
                }
                mergeText = child.isText();
                from = to;
            }
        };
        children(tile, from, null);
        blocks.push(['line', range, breakAfter, runs]);
    });
    return {blocks, marks};
}

globalThis.nativeSupport = cases.map(([name, sets, caseLines = lines]) => {
    const doc = Text.of(caseLines.map(line => String.fromCharCode(...line)));
    const extensions = sets.map(set => EditorView.decorations.of(Decoration.set(set.map(decode), true)));
    const view = new EditorView({state: EditorState.create({doc, extensions}), parent: document.body});
    try {
        return JSON.stringify({name, lines: caseLines, sets, ...capture(view, name)});
    } finally {
        view.destroy();
        view.dom.remove();
    }
});
