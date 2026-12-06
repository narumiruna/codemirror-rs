// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs
// and local SHA-512-verified @codemirror/view 6.44.0 / @codemirror/state 6.7.6 archives.
// Chromium headless shell 159.0.8154.6 (macOS arm64), executable SHA-512:
// 8bcd9d5cb9e438c41e0b3c3468378b62e29c049d286863ed4236838a4ddd0bb9362f1881d4f2bfe4d7a65b84cc35c369b61d294837017525f572cdbb325918f8
import {EditorState, Text} from '@codemirror/state';
import {Decoration, EditorView} from '@codemirror/view';

// Stored breaks are at 6, 10, 11, and 13. Units 3 (LF) and 4 (CR) are
// part of the first line. Position 2 is inside a surrogate pair.
const lines = [[65, 0xd83d, 0xde00, 10, 13, 0xd800], [0xdc00, 66, 67], [], [68], []];
const line = (at, cls) => ['line', at, at, cls];
const cases = [
    ['stored-lines', [
        [line(0, 'head  group'), line(2, 'mid-pair'), line(4, 'after-lf'), line(5, 'after-cr'),
            line(7, 'second-line'), line(11, 'empty-line'), line(12, 'before-eof'), line(14, 'eof')],
        [line(0, 'next'), line(0, 'head  group'), line(7, ''), line(11, 'also-empty')],
    ]],
    ['inline-join', [[
        line(0, 'kept'), line(2, 'inside-line'), ['inline', 2, 7, ''],
        line(6, 'covered-break'), line(7, 'joined-away'), line(10, 'already-open-at-break'),
        line(11, 'next-empty'),
        line(12, 'inline-first'), ['inline', 12, 13, ''], line(14, 'eof'),
    ]]],
    ['inclusive-block-absorbs-line-classes', [[
        line(0, 'covered-start'), ['block', 0, 6, ''], line(6, 'covered-end'),
        line(7, 'after-break'), ['block', 11, 12, ''], line(11, 'covered-empty'),
        line(12, 'covered-resume'), ['block', 14, 14, ''], line(14, 'covered-eof'),
    ]]],
    ['exclusive-block-exposes-line-classes', [[
        line(0, 'empty-before'), ['exclusive-block', 0, 7, ''], line(7, 'after-block'),
        line(8, 'already-open'), ['exclusive-block', 8, 9, ''], line(9, 'split-line'),
        line(11, 'empty-before-tail'), ['exclusive-block', 11, 14, ''], line(14, 'empty-after-tail'),
    ]]],
];

function decode([kind, from, to, cls]) {
    const decoration = kind === 'line' ? Decoration.line({class: cls}) : Decoration.replace(
        kind === 'inline' ? {} : {block: true, inclusive: kind === 'block'});
    return decoration.range(from, to);
}

const doc = Text.of(lines.map(line => String.fromCharCode(...line)));
const units = lines.map(line => line.map(unit => unit.toString(16).padStart(4, '0')).join('')).join('/');
globalThis.nativeSupport = cases.map(([name, sets]) => {
    const extensions = sets.map(set => EditorView.decorations.of(Decoration.set(set.map(decode), true)));
    const view = new EditorView({state: EditorState.create({doc, extensions}), parent: document.body});
    const root = view.contentDOM.cmTile;
    if (root.length !== doc.length || view.viewport.from !== 0 || view.viewport.to !== doc.length)
        throw new Error(`Incomplete display for ${name}`);
    const blocks = [];
    root.blockTiles((tile, from) => {
        const range = `${from}..${from + tile.length}:${Number(!!tile.breakAfter)}`;
        if (tile.isLine()) {
            const cls = tile.dom.getAttribute('class');
            if (cls !== 'cm-line' && !cls.startsWith('cm-line '))
                throw new Error(`Unexpected line class ${cls} in ${name}`);
            blocks.push(`L:${range}:${cls.slice('cm-line '.length)}`);
        } else if (tile.isWidget() && tile.isHidden) {
            blocks.push(`W:${range}`);
        } else {
            throw new Error(`Unexpected block ${tile} in ${name}`);
        }
    });
    view.destroy();
    view.dom.remove();
    return [name, units, sets.map(set => set.map(range => range.join(',')).join(';')).join('|'), ...blocks].join('\t');
});
