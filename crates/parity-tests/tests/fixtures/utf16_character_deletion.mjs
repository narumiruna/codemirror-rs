// node crates/parity-tests/tests/fixtures/utf16_character_deletion.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const H = '\ud83d', L = '\ude00';
const cases = [
    {name: 'caret inside a surrogate pair', lines: ['A😀B'], ranges: [[2, 2]]},
    {name: 'forward from within a pair includes combining suffix', lines: ['A😀\u0300\u0301B'], ranges: [[2, 2]]},
    {name: 'forward includes the combining suffix with its base', lines: ['A😀\u0300\u0301B'], ranges: [[1, 1]]},
    {name: 'backward separates the last mark from the combining suffix', lines: ['A😀\u0300\u0301B'], ranges: [[5, 5]]},
    {name: 'backward variation selector takes its base', lines: ['A😀\ufe0fB'], ranges: [[4, 4]]},
    {name: 'variation selector at line start does not take the stored break', lines: ['A', '\ufe0fB'], ranges: [[3, 3]]},
    {name: 'lone surrogate units on either side', lines: ['A' + H + 'B' + L + 'C'], ranges: [[2, 2], [3, 3]], main: 1},
    {name: 'ZWJ and regional indicators around carets', lines: ['x👩‍💻y🇦🇧🇨z'], ranges: [[4, 4], [9, 9]], main: 1},
    {name: 'literal CR and LF do not form a stored break', lines: [H + '\r\n' + L, 'x'], ranges: [[2, 2]]},
    {name: 'forward can include extenders after a literal LF', lines: ['A\n\u0300B', 'C'], ranges: [[1, 1]]},
    {name: 'forward does not include extenders after a stored break', lines: ['A', '\u0300B'], ranges: [[1, 1]]},
    {name: 'backspace across a stored break even between CR and LF content', lines: [H + '\r', '\n' + L], ranges: [[3, 3]]},
    {name: 'stored breaks do not join ZWJ clusters across lines', lines: ['x\u200d', '', '\u200d😀'], ranges: [[2, 2], [4, 4]], main: 1},
    {name: 'raw input with explicit CRLF separator retains literal LF and CR', raw: H + '\n\r\r\n' + L, separator: '\r\n', ranges: [[3, 3]]},
    {name: 'ranged selections keep exact endpoints and use original head association', lines: ['A😀B😀C'], ranges: [[1, 2], [6, 5]], main: 1},
    {name: 'compose overlapping caret deletions', lines: ['A😀\u0300B'], ranges: [[2, 2], [3, 3]], main: 1},
    {name: 'compose a nonempty selection with a cluster that crosses its endpoint', lines: ['a👩‍💻b'], ranges: [[3, 1], [5, 5]], main: 1},
    {name: 'compose disjoint edits and retain unmoved caret metadata', lines: ['a😀bxYZ'], ranges: [[0, 0, -1, 1, 7.5], [2, 2], [4, 4], [7, 7, 1, 2, 12.25]], main: 2},
    {name: 'deletion is in document order in RTL text', lines: ['א😀ב'], ranges: [[2, 2, -1, 1]]},
    {name: 'default indentation stops every two columns', lines: ['    x'], ranges: [[4, 4]]},
    {name: 'default indentation uses configured tab size', lines: ['\t   x'], ranges: [[4, 4]], tabSize: 3},
    {name: 'read-only blocks all deletion commands', lines: [H + 'a' + L], ranges: [[1, 2]], readOnly: true},
    {name: 'tab width contributes to the indentation remainder', lines: ['x', '\t   z'], ranges: [[6, 6]], unit: '    ', tabSize: 6},
    {name: 'indentation deletion does not consume an earlier tab', lines: ['\t x'], ranges: [[2, 2]], unit: '    ', tabSize: 6},
    {name: 'tab indent unit and trailing tab', lines: ['\t   x', '  \ty'], ranges: [[4, 4], [9, 9]], unit: '\t', tabSize: 8},
    {name: 'non-ASCII whitespace does not count as indentation here', lines: ['\u00a0   x'], ranges: [[4, 4]], unit: '    '},
    {name: 'the 200-unit indentation cutoff', lines: [' '.repeat(200) + 'x'], ranges: [[199, 199], [200, 200]], unit: '    '},
    {name: 'beginning of document', lines: [H], ranges: [[0, 0]]},
    {name: 'end of document', lines: [L], ranges: [[1, 1]]},
    {name: 'empty document', lines: [''], ranges: [[0, 0]]},
];

const edges = ['groupBackward', 'groupForward', 'groupWindows', 'lineStart', 'lineEnd'];
const extraCases = [
    {name: 'group scan skips exactly one ASCII space before choosing a category',
        lines: ['a b  cd !! x'], ranges: [[1, 1], [5, 5], [9, 9]], main: 1, run: edges},
    {name: 'non-ASCII and tab spaces choose their own category immediately',
        lines: ['a\u00a0\tbc\u3000d'], ranges: [[1, 1], [6, 6]], run: edges},
    {name: 'only Windows group deletion can continue across multiple stored breaks',
        lines: ['a  ', '', '\t', 'b'], ranges: [[3, 3], [8, 8]], run: edges},
    {name: 'stored and literal newlines stay distinct with custom separator',
        lines: [H + '\r\n', '\n\u0300' + L, 'z'], ranges: [[2, 2], [4, 4]], separator: '::', run: edges},
    {name: 'word characters use the caret position and include lone surrogates',
        lines: ['a-b x' + H + '-c d-e'], ranges: [[1, 1], [5, 5], [10, 10]], wordBefore: [8, '-' + H], run: edges},
    {name: 'scan clusters from a surrogate interior, combining mark, and RTL text',
        lines: ['א😀\u0300 b\u0301 !! גד', H + L + ' z'], ranges: [[2, 2], [6, 6], [16, 16]], run: edges},
    {name: 'nonempty selections bypass targets and announce in exact UTF-16 units',
        lines: ['😀abcd', 'b' + H], ranges: [[4, 1], [8, 7]], phrase: 'Deleted ' + L, run: [...edges, 'backward', 'strict', 'forward']},
    {name: 'a directional deletion suppresses a selection-deleted announcement',
        lines: ['abc', 'd  e'], ranges: [[2, 1], [5, 5]], phrase: H, run: edges},
    {name: 'all new deletions respect read-only', lines: ['abc '], ranges: [[2, 1]], readOnly: true, run: [...edges, 'trim']},
    {name: 'empty and edge carets have no group or line deletion', lines: [''], ranges: [[0, 0]], run: [...edges, 'trim']},
    {name: 'trim trailing Unicode spaces, blanks, and an EOF suffix with literal CR',
        lines: ['x😀\t\u00a0', '\r\n', '\ufeff' + L + '\u3000 ', '\u0085', 'a\r'],
        ranges: [[3, 4], [6, 6], [13, 12]], main: 1, separator: '::', run: ['trim']},
    {name: 'do not trim whitespace before interior LF content or remove NEL',
        lines: ['x \ny', '\u0085'], ranges: [[1, 1]], run: ['trim']},
    {name: 'trailing whitespace in a long line stays one deletion',
        lines: [H + 'x'.repeat(1700) + ' '.repeat(2000), '\t'], ranges: [[1800, 1000]], run: ['trim']},
];

const atomCases = [
    {name: 'forward expands into an atom after a surrogate cluster', lines: ['A😀B'], ranges: [[1, 1]], atoms: [[[1, 4]]]},
    {name: 'backspace can leave a lone low surrogate at an atomic edge', lines: ['A😀B'], ranges: [[2, 2]], atoms: [[[0, 2]]]},
    {name: 'atomic edges are not interiors', lines: ['abcdef'], ranges: [[1, 1], [5, 5]], atoms: [[[2, 4]]]},
    {name: 'ordered deletion does not revisit an earlier range set', lines: ['ab cd ef gh'], ranges: [[0, 0]],
        atoms: [[[4, 9]], [[1, 6]]], run: ['groupForward']},
    {name: 'opposite range set order can expand farther', lines: ['ab cd ef gh'], ranges: [[0, 0]],
        atoms: [[[1, 6]], [[4, 9]]], run: ['groupForward']},
    {name: 'one set only visits ranges touching the original endpoint', lines: ['ab cd ef gh'], ranges: [[0, 0]],
        atoms: [[[1, 6], [4, 9]]], run: ['groupForward']},
    {name: 'a reversed selection expands both ends and announces', lines: ['left middle right'], ranges: [[15, 2]],
        atoms: [[[0, 4], [12, 17]]], phrase: 'Removed ' + L, run: ['strict', 'groupWindows', 'lineStart', 'lineEnd']},
    {name: 'an atom can expand a deletion across a stored break without rounding units', lines: ['A\r', '\n😀B'],
        ranges: [[2, 2]], atoms: [[[1, 5]]], separator: '::', run: ['backward', 'forward', 'lineEnd']},
    {name: 'selections and carets can expand to overlapping deletions', lines: ['ab [chip] | ef gh'],
        ranges: [[0, 0], [7, 5], [12, 12]], main: 2, atoms: [[[1, 9]]], run: ['forward', 'groupForward']},
    {name: 'read-only selections do not expand into atoms', lines: ['abcd'], ranges: [[3, 2]], readOnly: true, atoms: [[[1, 4]]]},
    {name: 'no backward deletion before an atom starting at the document edge', lines: ['abc'], ranges: [[0, 0]],
        atoms: [[[0, 3]]], run: ['backward', 'strict', 'lineStart']},
];

assert.equal(process.argv.length, 3, 'expected a directory of SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'utf16-character-deletion.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, RangeSet, Text, Transaction} = await load('@codemirror/state');
    const {indentUnit} = await load('@codemirror/language');
    const {Decoration, Direction, EditorView} = await load('@codemirror/view');
    const {deleteCharBackward, deleteCharBackwardStrict, deleteCharForward, deleteGroupBackward, deleteGroupForward,
        deleteGroupForwardWin, deleteToLineStart, deleteToLineEnd, deleteTrailingWhitespace} = await load('@codemirror/commands');
    const commands = {backward: deleteCharBackward, strict: deleteCharBackwardStrict, forward: deleteCharForward,
        groupBackward: deleteGroupBackward, groupForward: deleteGroupForward, groupWindows: deleteGroupForwardWin,
        lineStart: deleteToLineStart, lineEnd: deleteToLineEnd, trim: deleteTrailingWhitespace};
    const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
    const linesOf = doc => doc.toJSON().map(units);
    const show = selection => ({main: selection.mainIndex, ranges: selection.ranges.map(r =>
        [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn ?? null, r.undirectional])});
    function run(command, state) {
        let transaction;
        // Use the real view prototype so deleteBy enters its atomic range path.
        // These commands need state and dispatch, but no DOM or visual layout.
        const view = Object.assign(Object.create(EditorView.prototype), {
            viewState: {state},
            textDirectionAt: () => Direction.LTR,
            bidiCache: [],
            bidiSpans(line) {
                // Keep spans in logical order, but scan the real code units.
                return EditorView.prototype.bidiSpans.call(this, {...line, text: 'x'.repeat(line.length)});
            },
            lineBlockAt(pos) { return state.doc.lineAt(pos); },
            dispatch(tr) {
                assert.equal(transaction, undefined);
                transaction = tr;
            },
        });
        const handled = command(view);
        assert.equal(handled, transaction !== undefined);
        if (transaction?.selection) assert.equal(transaction.selection, transaction.newSelection);
        return transaction;
    }

    for (const {name, lines, raw, ranges, main = 0, separator, unit, tabSize, readOnly = false,
        run: enabled = ['backward', 'strict', 'forward'], phrase, wordBefore, atoms} of [...cases, ...extraCases, ...atomCases]) {
        const selection = EditorSelection.create(ranges.map(([anchor, head, assoc, bidi, goal]) =>
            EditorSelection.range(anchor, head, goal, bidi, assoc)), main);
        const extensions = [EditorState.allowMultipleSelections.of(true)];
        for (const group of atoms ?? []) {
            const set = RangeSet.of(group.map(([from, to]) => Decoration.mark({}).range(from, to)));
            extensions.push(EditorView.atomicRanges.of(() => set));
        }
        if (separator !== undefined) extensions.push(EditorState.lineSeparator.of(separator));
        if (unit !== undefined) extensions.push(indentUnit.of(unit));
        if (tabSize !== undefined) extensions.push(EditorState.tabSize.of(tabSize));
        if (readOnly) extensions.push(EditorState.readOnly.of(true));
        if (phrase !== undefined) extensions.push(EditorState.phrases.of({'Selection deleted': phrase}));
        if (wordBefore) extensions.push(EditorState.languageData.of((_, pos) => pos < wordBefore[0] ? [{wordChars: wordBefore[1]}] : []));
        const state = EditorState.create({doc: lines ? Text.of(lines) : raw, selection, extensions});
        const steps = enabled.map(command => {
            const tr = run(commands[command], state);
            if (tr) assert.equal(tr.selection != null, command !== 'trim', name);
            return {command, dispatch: tr ? {
                changes: tr.changes.toJSON(), selection: show(tr.newSelection), explicit: tr.selection != null,
                lines: linesOf(tr.state.doc), scroll: tr.scrollIntoView, event: tr.annotation(Transaction.userEvent),
                announce: tr.effects.filter(effect => effect.is(EditorView.announce)).map(effect => units(effect.value)),
            } : null};
        });
        console.log(JSON.stringify({name, lines: lines?.map(units), raw: raw === undefined ? undefined : units(raw),
            separator: separator === undefined ? undefined : units(separator), beforeLines: linesOf(state.doc),
            ranges, main, unit, tabSize, readOnly, phrase: phrase !== undefined ? units(phrase) : undefined,
            wordBefore: wordBefore && [wordBefore[0], units(wordBefore[1])], atoms, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
