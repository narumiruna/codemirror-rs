// From the repository root, with curl blocked on PATH:
// node crates/parity-tests/tests/fixtures/search_selection_explicit_separators.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_selection_explicit_separators.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

// Convert pinned UTF-16 positions in the flattened document to UTF-8 bytes.
function nativeText(doc) {
    const source = doc.toString();
    let pos = 0, bytes = 0;
    const offsets = new Map([[0, 0]]);
    for (const scalar of source) offsets.set(pos += scalar.length, bytes += Buffer.byteLength(scalar));
    return {source, byte(at) { assert.ok(offsets.has(at), `invalid position ${at}`); return offsets.get(at); }};
}

const scratch = mkdtempSync(join(tmpdir(), 'search-selection-explicit-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Text} = await modules.load('@codemirror/state');
    const {ViewPlugin} = await modules.load('@codemirror/view');
    const {highlightSelectionMatches, selectNextOccurrence, selectSelectionMatches} = await modules.load('@codemirror/search');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6'], ['@codemirror/view', '6.44.0']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    const separator = '🦀::';
    const cases = [
        {id: 'explicit LF selection matches a content CR plus LF', separator: '\n',
            lines: ['a\r', 'b | a\r', 'b'], ranges: [[0, 4]], min: 4},
        {id: 'explicit LF selection does not add a position', separator: '\n',
            lines: ['a\r', 'b | a\r', 'b'], ranges: [[0, 4]], min: 5},
        {id: 'CRLF output does not match a logical LF alone', separator: '\r\n',
            lines: ['a', 'b | a', 'b'], ranges: [[0, 3]]},
        {id: 'CRLF output matches a content CR plus a logical LF', separator: '\r\n',
            lines: ['a', 'b | a\r', 'b'], ranges: [[3, 0]]},
        {id: 'wrapped next occurrence finds content CR in the scan', separator: '\r\n',
            lines: ['a\r', 'b | a', 'b'], ranges: [[10, 7]]},
        {id: 'custom output separator matches literal content', separator,
            lines: ['é', 'Z | é🦀::Z | é🦀::Z'], ranges: [[0, 3]], min: 3},
        {id: 'minimum length excludes serialized separator width', separator,
            lines: ['é', 'Z | é🦀::Z'], ranges: [[0, 3]], min: 4},
        {id: 'maximum selection length uses logical positions', separator,
            lines: ['a'.repeat(198), `b | ${'a'.repeat(198)}${separator}b`], ranges: [[0, 200]], min: 200},
        {id: 'selection above the logical length limit does not get marks', separator,
            lines: ['a'.repeat(199), `b | ${'a'.repeat(199)}${separator}b`], ranges: [[0, 201]]},
        {id: 'viewport must contain the entire match', separator,
            lines: ['é', 'Z | é🦀::Z | é🦀::Z'], ranges: [[0, 3]], visible: [[7, 12], [15, 21]]},
        {id: 'maximum mark count sees serialized matches', separator,
            lines: ['é', 'Z | é🦀::Z | é🦀::Z'], ranges: [[0, 3]], max: 1},
        {id: 'next occurrence compares serialized selections', separator,
            lines: ['é', 'Z | é🦀::Z | é🦀::Z'], ranges: [[0, 3], [12, 6]], main: 1},
        {id: 'single-line selections still find literal content', separator,
            lines: ['é', 'Z | é🦀::Z | é🦀::Z'], ranges: [[12, 6]]},
        {id: 'whole-word boundaries classify the entire output separator', separator: '::q',
            lines: ['! cat', 'cat | cat'], ranges: [[12, 15]], wholeWords: true},
        {id: 'whole-word selection can start on a word-like separator', separator: '::q',
            lines: ['!', 'a | ::qa'], ranges: [[1, 3]], wholeWords: true},
        {id: 'selection keeps an embedded LF as content', separator: '::',
            lines: ['x\ny | x\ny', 'x', 'y'], ranges: [[0, 3]]},
        {id: 'selection renders only stored breaks with the custom separator', separator: '::',
            lines: ['x\ny | x::y | x', 'y'], ranges: [[13, 16]]},
    ];

    for (const {id, separator, lines, ranges, main = 0, min, max, visible, wholeWords} of cases) {
        const selection = EditorSelection.create(ranges.map(([a, h]) => EditorSelection.range(a, h)), main);
        const extension = highlightSelectionMatches({minSelectionLength: min, maxMatches: max, wholeWords});
        // Exercise CRLF parsing, and use a retained Text for custom separators
        // so a line may contain a literal copy of its output separator.
        const doc = separator === '\r\n' ? lines.join(separator) : Text.of(lines);
        const state = EditorState.create({doc, selection,
            extensions: [extension, EditorState.allowMultipleSelections.of(true), EditorState.lineSeparator.of(separator)]});
        assert.deepEqual(state.doc.toJSON(), lines);
        const {source, byte} = nativeText(state.doc);
        const visibleRanges = (visible ?? [[0, state.doc.length]]).map(([from, to]) => ({from, to}));
        const plugin = extension.find(ext => ext instanceof ViewPlugin);
        assert.ok(plugin);
        const marks = [];
        for (const iter = plugin.create({state, visibleRanges}).decorations.iter(); iter.value; iter.next()) {
            marks.push([byte(iter.from), byte(iter.to), iter.value.spec.class]);
        }
        function command(run) {
            let result = state, handled, scroll = null, referenceError;
            try {
                handled = run({state, dispatch(tx) {
                    result = tx.state;
                    assert.equal(tx.docChanged, false);
                    scroll = tx.effects.length ? byte(tx.effects[0].value.range.head) : null;
                }});
            } catch (error) {
                assert.equal(run, selectSelectionMatches);
                assert.ok(error instanceof RangeError);
                assert.equal(error.message, 'A selection needs at least one range');
                handled = false;
                referenceError = error.message;
            }
            return {handled, ranges: result.selection.ranges.map(r => [byte(r.anchor), byte(r.head)]),
                main: result.selection.mainIndex, scroll, referenceError};
        }
        console.log(JSON.stringify({kind: 'selection', id, source, separator, lines,
            ranges: ranges.map(range => range.map(byte)), main, min, max, wholeWords,
            visible: visibleRanges.map(({from, to}) => [byte(from), byte(to)]),
            marks, all: command(selectSelectionMatches), next: command(selectNextOccurrence)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
