// Replay with capture_browser_fixture.mjs and the @codemirror/state pin.
import {EditorSelection, EditorState, Text} from '@codemirror/state';

const encoder = new TextEncoder();
const byteOffset = (text, pos) => encoder.encode(text.slice(0, pos)).length;
const observe = (selection, text) => ({
    main: selection.mainIndex,
    ranges: selection.ranges.map(range => [
        byteOffset(text, range.anchor), byteOffset(text, range.head), range.assoc,
    ]),
});

const cases = [
    ['literal-configured-separator', 'a😀bc', [[3, 1]], 0, ['ö|🎻'], '|'],
    ['separate-ranges', 'aé😀bc', [[1, 2], [4, 4]], 1, ['λ', '💡'], null],
    ['delete-reversed-range', 'abé😀z', [[5, 1]], 0, [''], null],
    ['touching-deletions', 'abcde', [[0, 2], [2, 4]], 1, [''], null],
    ['empty-insertion', 'a😀b', [[3, 3]], 0, [''], null],
];

globalThis.nativeSupport = cases.map(([id, source, ranges, main, lines, separator]) => {
    const extensions = [EditorState.allowMultipleSelections.of(true)];
    if (separator !== null) extensions.push(EditorState.lineSeparator.of(separator));
    const state = EditorState.create({
        doc: source,
        extensions,
        selection: EditorSelection.create(
            ranges.map(([anchor, head]) => EditorSelection.range(anchor, head)), main),
    });
    const inputs = ranges.map(([anchor, head]) => [byteOffset(source, anchor), byteOffset(source, head)]);
    const raw = Text.of(lines);
    const insert = raw.toString();
    const results = [raw, insert].map(replacement => {
        const tr = state.update(state.replaceSelection(replacement));
        const doc = tr.state.doc.toString();
        return {doc, planned: observe(tr.selection, doc), applied: observe(tr.state.selection, doc)};
    });
    return JSON.stringify({id, source, separator, insert, inputs, main, results});
});
