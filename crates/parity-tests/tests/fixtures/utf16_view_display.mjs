// Replay with capture_browser_fixture.mjs and @codemirror/view.
import {EditorState, Text} from '@codemirror/state';
import {Decoration, EditorView, WidgetType} from '@codemirror/view';

class Label extends WidgetType {
    constructor(id, block) {
        super();
        this.id = id;
        this.block = block;
    }
    toDOM() {
        const node = document.createElement(this.block ? 'div' : 'span');
        node.dataset.widget = this.id;
        return node;
    }
}

// Stored lines, not a split of sliceDoc(): positions 3 and 4 are content
// LF and CR, whereas position 6 is a stored break. Position 2 splits a pair.
const mixed = [[65, 0xd83d, 0xde00, 10, 13, 0xd800], [0xdc00, 66, 67], [], [68], []];
const cases = [
    ['stored-lines-and-trailing-empty-line', mixed, []],
    ['same-unit-widgets-order-across-sets', mixed, [
        [['widget', 2, 2, 'inline-after', {side: 1}],
            ['widget', 2, 2, 'block-after', {block: true, side: 1}],
            ['widget', 2, 2, 'inline-before-a', {side: -1}],
            ['widget', 2, 2, 'inline-before-zero', {}],
            ['widget', 2, 2, 'block-before', {block: true}],
            ['widget', 2, 2, 'block-inline-order', {block: true, inlineOrder: true, side: -2}]],
        [['widget', 2, 2, 'inline-before-b', {side: -1}],
            ['widget', 2, 2, 'second-block-after', {block: true, side: 2}]],
    ]],
    ['inline-join-and-hidden-suffix', mixed, [[
        ['replace', 2, 8, 'join', {}],
        ['replace', 10, 14, null, {}],
        ['mark', 1, 9, 'split-text-tiles', {}],
        ['line', 0, 0, 'label-line', {}],
    ]]],
    ['inclusive-block-attaches-to-stored-break', mixed, [[
        ['replace', 0, 6, 'cover-line', {block: true}],
        ['replace', 7, 11, null, {block: true}],
    ]]],
    ['overlap-clips-later-widget-and-suppresses-covered-points', mixed, [
        [['replace', 1, 6, 'first', {}],
            ['replace', 3, 6, 'same-end-ignored', {}],
            ['widget', 5, 5, 'interior-ignored', {block: true}]],
        [['replace', 4, 8, 'tail-only', {block: true, inclusive: false}],
            ['replace', 1, 5, 'equal-start-lower-priority', {}],
            ['widget', 8, 8, 'end-widget', {side: -1}]],
    ]],
    ['empty-document-has-one-line', [[]], []],
    ['after-block-covers-an-empty-position', [[]], [
        [['widget', 0, 0, 'before', {block: true, side: -1}],
            ['widget', 0, 0, 'after', {block: true, side: 1}]],
    ]],
    ['inclusive-empty-block-covers-eof', [[88], []], [[
        ['replace', 2, 2, 'empty-replacement', {block: true}],
    ]]],
    ['exclusive-block-leaves-empty-lines-at-edges', [[0xd800], []], [[
        ['replace', 0, 2, 'exclusive', {block: true, inclusive: false}],
    ]]],
    ['independent-block-edges', [[65], [66]], [[
        ['replace', 0, 1, 'exclude-start', {block: true, inclusiveStart: false}],
        ['replace', 2, 3, 'exclude-end', {block: true, inclusiveEnd: false}],
    ]]],
    ['marks-do-not-split-native-text-runs-and-empty-inline-replacements-survive', mixed, [[
        ['mark', 1, 5, 'outer', {}],
        ['mark', 2, 3, 'inner', {}],
        ['replace', 6, 6, null, {inclusive: true}],
    ]]],
];

function decode([kind, from, to, id, spec]) {
    const widget = id == null ? undefined : new Label(id, !!spec.block);
    const decoration = kind === 'mark' ? Decoration.mark({class: id})
        : kind === 'line' ? Decoration.line({class: id})
        : kind === 'widget' ? Decoration.widget({...spec, widget})
        : Decoration.replace({...spec, widget});
    return decoration.range(from, to);
}

function inlineRuns(line) {
    const runs = [];
    function visit(parent) {
        for (const tile of parent.children) {
            if (tile.isText()) {
                const from = tile.posAtStart, to = tile.posAtEnd;
                const last = runs.at(-1);
                if (last?.[0] === 'text' && last[2] === from) last[2] = to;
                else runs.push(['text', from, to]);
            } else if (tile.isWidget() && tile.dom.nodeName !== 'BR' && (tile.dom.dataset.widget || tile.isHidden)) {
                runs.push(['widget', tile.posAtStart, tile.posAtEnd, tile.dom.dataset.widget ?? null]);
            } else if (tile.isComposite()) {
                visit(tile);
            }
            // Ignore DOM-only cursor buffers and the trailing BR tile.
        }
    }
    visit(line);
    return runs;
}

const rows = [];
for (const [name, lines, sets] of cases) {
    const doc = Text.of(lines.map(line => String.fromCharCode(...line)));
    const extensions = sets.map(set => EditorView.decorations.of(Decoration.set(set.map(decode), true)));
    const view = new EditorView({state: EditorState.create({doc, extensions}), parent: document.body});
    const blocks = [];
    // Read the pinned editor's actual tile tree, not CSS geometry or pixels.
    const root = view.contentDOM.cmTile;
    if (root.length !== doc.length || view.viewport.from !== 0 || view.viewport.to !== doc.length)
        throw new Error(`Incomplete display for ${name}`);
    root.blockTiles((tile, from) => {
        const to = from + tile.length, after = Boolean(tile.breakAfter);
        if (tile.isLine()) blocks.push(['line', from, to, after, inlineRuns(tile)]);
        else if (tile.isWidget() && (tile.dom.dataset.widget || tile.isHidden))
            blocks.push(['widget', from, to, after, tile.dom.dataset.widget ?? null]);
        else throw new Error(`Unexpected block ${tile} in ${name}`);
    });
    rows.push(JSON.stringify({name, lines, sets, blocks}));
    view.destroy();
    view.dom.remove();
}
globalThis.nativeSupport = rows;
