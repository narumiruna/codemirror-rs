// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs
// and local SHA-512-verified @codemirror/view 6.44.0 / @codemirror/state 6.7.6 archives.
// Chromium headless shell 159.0.8154.6 (macOS arm64), executable SHA-512:
// 8bcd9d5cb9e438c41e0b3c3468378b62e29c049d286863ed4236838a4ddd0bb9362f1881d4f2bfe4d7a65b84cc35c369b61d294837017525f572cdbb325918f8
import {EditorState, Text} from '@codemirror/state';
import {BlockWrapper, Decoration, EditorView, WidgetType} from '@codemirror/view';

const lines = [[97, 0xd83d, 0xde00, 10, 13, 0xd800], [0xdc00, 66, 67], [], [68, 69], []];
const doc = Text.of(lines.map(line => String.fromCharCode(...line)));
const wrap = (from, to, tag, label, rank = 50) => [from, to, tag, {'data-name': label}, rank];
const cases = [
    ['edge-and-precedence', [
        [wrap(0, 12, 'section', 'base'), wrap(7, 14, 'article', 'high-rank', 100)],
        [wrap(7, 7, 'aside', 'empty'), wrap(3, 12, 'div', 'later-set', 0)],
    ], []],
    ['same-markup-and-different-ranks', [[
        wrap(0, 7, 'aside', 'equal', 80), wrap(3, 15, 'aside', 'equal', 10),
        wrap(7, 12, 'aside', 'equal', 50), wrap(2, 7, 'section', 'middle'),
    ]], []],
    ['tag-and-attributes-affect-equality', [[
        wrap(0, 7, 'aside', 'same'), wrap(3, 12, 'section', 'same'),
        wrap(7, 15, 'section', 'different'),
    ]], []],
    ['multiple-blocks-at-the-same-start', [[
        wrap(0, 15, 'section', 'all'), wrap(7, 7, 'aside', 'single-boundary'),
    ]], [['widget', 7, 7, -2], ['widget', 7, 7, -1], ['widget', 7, 7, 1], ['widget', 7, 7, 2]]],
    ['replacement-and-line-joining', [
        [wrap(2, 12, 'div', 'first'), wrap(8, 14, 'aside', 'second'), wrap(15, 15, 'section', 'eof')],
        [wrap(1, 8, 'article', 'higher')],
    ], [['inline', 2, 8], ['replace', 9, 12]]],
    ['block-boundary-inside-surrogate-pair', [[
        wrap(2, 2, 'aside', 'split'), wrap(0, 4, 'section', 'heading'),
    ]], [['widget', 2, 2, -1]]],
];

class Box extends WidgetType {
    toDOM() { return document.createElement('div'); }
}

function decorations([kind, from, to, side]) {
    const value = kind === 'widget' ? Decoration.widget({widget: new Box(), block: true, side}) :
        Decoration.replace({block: kind !== 'inline'});
    return value.range(from, to);
}

globalThis.nativeSupport = cases.map(([name, sets, points]) => {
    const extensions = sets.map(set => EditorView.blockWrappers.of(BlockWrapper.set(set.map(([from, to, tagName, attributes, rank]) =>
        BlockWrapper.create({tagName, attributes, rank}).range(from, to)), true)));
    extensions.push(EditorView.decorations.of(Decoration.set(points.map(decorations), true)));
    const view = new EditorView({state: EditorState.create({doc, extensions}), parent: document.body});
    try {
        const root = view.contentDOM.cmTile;
        if (root.length !== doc.length || view.viewport.from !== 0 || view.viewport.to !== doc.length)
            throw new Error(`Incomplete display for ${name}`);
        const blocks = [], wrappers = [];
        root.blockTiles((tile, from) => {
            blocks.push([from, from + tile.length, !!tile.breakAfter, tile.isLine()]);
        });
        let index = 0;
        function visit(tile, parent) {
            for (const child of tile.children) {
                if (!child.wrapper) {
                    index++;
                    continue;
                }
                const id = wrappers.length, from = index;
                wrappers.push(null);
                visit(child, id);
                wrappers[id] = [from, index, child.dom.localName,
                    Object.fromEntries(child.dom.getAttributeNames().map(name => [name, child.dom.getAttribute(name)])), parent];
            }
        }
        visit(root, null);
        if (blocks.length !== index) throw new Error('wrong block traversal');
        return JSON.stringify({name, lines, sets, points, blocks, wrappers});
    } finally {
        view.destroy();
        view.dom.remove();
    }
});
