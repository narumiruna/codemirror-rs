// node crates/parity-tests/tests/fixtures/utf16_transpose.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const H = '\ud83d', L = '\ude00';
const cases = [
    {name: 'caret between the halves of a surrogate pair', lines: ['a😀b'], ranges: [[2, 2]]},
    {name: 'split surrogate at line start with an extending mark', lines: ['😀\u0301b'], ranges: [[1, 1]]},
    {name: 'swap lone surrogates into a pair', lines: [L + H + 'b'], ranges: [[1, 1]]},
    {name: 'caret inside a combining cluster', lines: ['ea\u0301b'], ranges: [[2, 2]]},
    {name: 'combining cluster and emoji joiner sequence', lines: ['a\u0301👩‍💻z'], ranges: [[2, 2]]},
    {name: 'paired and unpaired regional indicators', lines: ['🇨🇦🇩猫'], ranges: [[4, 4]]},
    {name: 'document order in RTL text', lines: ['א😀ב'], ranges: [[1, 1, -1, 1, 4.5]]},
    {name: 'before a stored break with a leading mark on the next line', lines: ['猫', '\u0301😀'], ranges: [[1, 1]]},
    {name: 'after a stored break before a leading mark', lines: ['猫', '\u0301😀'], ranges: [[2, 2]]},
    {name: 'swap the breaks at a blank line', lines: ['猫', '', '😀'], ranges: [[2, 2]]},
    {name: 'before the final stored break', lines: [H + 'a', ''], ranges: [[2, 2]]},
    {name: 'after the first stored break', lines: ['', 'a' + L], ranges: [[1, 1]]},
    {name: 'literal LF with extender stays content', lines: ['a\n\u0301b'], ranges: [[1, 1]]},
    {name: 'move a stored break between content CR and LF', lines: ['a\r', '\nb'], ranges: [[2, 2]], separator: '\r\n'},
    {name: 'move a stored break past a literal LF', lines: ['a', '\nb'], ranges: [[2, 2]], separator: '::'},
    {name: 'identical combining clusters still record a replacement', lines: ['a\u0301a\u0301z'], ranges: [[2, 2]]},
    {name: 'identical and distinct swaps on different lines', lines: ['😀😀', 'a猫'], ranges: [[2, 2], [6, 6]], main: 1},
    {name: 'adjacent swaps with a non-first primary', lines: ['aé😀猫'], ranges: [[1, 1], [4, 4]], main: 1},
    {name: 'overlapping swaps within a line', lines: ['é😀猫', 'x'], ranges: [[1, 1], [3, 3]], main: 1},
    {name: 'overlapping swaps of both halves of a cluster', lines: ['e\u0301👩‍💻x'], ranges: [[1, 1], [3, 3], [6, 6]], main: 2},
    {name: 'two carets swap across the same stored break', lines: [H + 'a', L + 'b'], ranges: [[2, 2], [3, 3]], main: 1},
    {name: 'skip edges and reversed selection while rebasing over overlap', lines: ['abcdefg'],
        ranges: [[0, 0, 1, 2, 2.25], [2, 2], [3, 3], [6, 4], [7, 7, -1, 3, 9.5]], main: 3},
    {name: 'skip undirectional selection and reset eligible caret metadata', lines: ['abc', '😀🐈'],
        ranges: [[0, 3, null, null, null, true], [6, 6, -1, 2, 7.5]], main: 1},
    {name: 'no eligible ranges in a nonempty document', lines: ['a😀猫'], ranges: [[0, 0], [3, 1], [4, 4]], main: 1},
    {name: 'single stored break with only document-edge carets', lines: ['', ''], ranges: [[0, 0], [1, 1]]},
    {name: 'empty document', lines: [''], ranges: [[0, 0]]},
    {name: 'read-only state with eligible caret', lines: ['a😀b'], ranges: [[1, 1]], readOnly: true},
];

assert.equal(process.argv.length, 3, 'expected a directory of SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'utf16-transpose.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {transposeChars, history, undo, redo, undoDepth, redoDepth} = await load('@codemirror/commands');
    const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
    const show = selection => ({main: selection.mainIndex, ranges: selection.ranges.map(r =>
        [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn ?? null, r.undirectional])});
    function run(command, state) {
        let tr;
        const handled = command({state, dispatch(value) {
            assert.equal(tr, undefined);
            tr = value;
        }});
        assert.equal(handled, tr !== undefined);
        return tr;
    }
    function snapshot(tr) {
        assert.ok(tr.selection, 'the command sets an explicit selection');
        assert.equal(tr.selection, tr.newSelection);
        return {
            // Store wire JSON as a string so the replay can decode lone surrogates.
            changes: JSON.stringify(tr.changes.toJSON()),
            lines: tr.newDoc.toJSON().map(units),
            selection: show(tr.newSelection),
            event: tr.annotation(Transaction.userEvent),
            scroll: tr.scrollIntoView,
            depth: [undoDepth(tr.state), redoDepth(tr.state)],
        };
    }
    for (const {name, lines, ranges, main = 0, readOnly = false, separator} of cases) {
        const selection = EditorSelection.create(ranges.map(([a, h, assoc, bidi, goal, undirectional]) =>
            undirectional ? EditorSelection.undirectionalRange(a, h) :
                EditorSelection.range(a, h, goal ?? undefined, bidi, assoc)), main);
        const extensions = [EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly), history()];
        if (separator !== undefined) extensions.push(EditorState.lineSeparator.of(separator));
        const start = EditorState.create({doc: Text.of(lines), selection, extensions});
        const tr = run(transposeChars, start);
        const steps = [];
        if (tr) {
            const reversed = run(undo, tr.state);
            assert.ok(reversed, name);
            const replayed = run(redo, reversed.state);
            assert.ok(replayed, name);
            steps.push(...[tr, reversed, replayed].map(snapshot));
        }
        console.log(JSON.stringify({name, lines: lines.map(units), before: show(start.selection), readOnly,
            separator: separator === undefined ? undefined : units(separator), steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
