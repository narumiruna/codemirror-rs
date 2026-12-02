// node crates/parity-tests/tests/fixtures/utf16_group_motion.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const H = '\ud83d', L = '\ude00';
const cases = [
    {name: 'groups of letters, punctuation, and leading whitespace', lines: ['one  !! two'],
        ranges: [[0, 0]], paths: [['forward', 'forward', 'forward', 'forward', 'backward', 'backward', 'backward']]},
    {name: 'Windows forward skips trailing, not leading whitespace', lines: ['  one  !! two  '],
        ranges: [[0, 0]], paths: [['windows', 'windows', 'windows', 'windows', 'windows'], ['selectWindows', 'selectWindows']]},
    {name: 'literal CRLF and stored breaks take different cluster steps', lines: ['a\r\n\u0300b', '', '\u0300c'],
        ranges: [[1, 1], [5, 5]], main: 1, paths: [['forward', 'forward'], ['backward'], ['windows']]},
    {name: 'logical groups cross empty lines even with a custom separator', lines: ['a', '', '\t  b!', ' c'],
        separator: '<>', ranges: [[1, 1]], paths: [['forward', 'forward', 'forward', 'backward'], ['windows', 'windows'], ['selectForward', 'selectForward', 'selectBackward']]},
    {name: 'supplementary and lone units can share one configured word unit', lines: ['a😀' + H + 'b\ud83c\ude00' + L + 'c'],
        ranges: [[2, 2], [6, 6]], main: 1, wordBefore: [4, H], paths: [['forward'], ['backward'], ['windows']]},
    {name: 'bare surrogate halves do not join a neighboring word', lines: ['a' + H + 'b😀c' + L],
        ranges: [[1, 1], [4, 4]], paths: [['forward'], ['backward']]},
    {name: 'combining marks and ZWJ stay in their clusters', lines: ['a\u0300b !\u0300👩‍💻 c'],
        ranges: [[2, 2], [7, 7]], main: 1, paths: [['forward'], ['backward'], ['selectForward', 'selectForward']]},
    {name: 'extra word units resolve once from the moving head', lines: ['a-a  b-b'],
        ranges: [[0, 5]], wordBefore: [3, '-'], paths: [['selectForward'], ['selectBackward'], ['selectWindows']]},
    {name: 'directional selection collapses, undirectional selection may flip', lines: ['!ab cd!! ef?'],
        ranges: [[3, 1], [5, 7, 0, null, null, true]], main: 1,
        paths: [['forward'], ['backward'], ['selectForward'], ['selectBackward'], ['selectWindows']]},
    {name: 'extending ranges can merge and move the primary index', lines: ['alpha beta'],
        ranges: [[0, 0], [2, 2], [10, 10]], main: 1, paths: [['forward'], ['selectForward', 'selectForward']]},
    {name: 'unchanged heads retain metadata when another range moves', lines: ['ab cd'],
        ranges: [[0, 0, -1, 2, 4.5], [3, 3], [5, 5, 1, 1, 7.25]], main: 2,
        paths: [['forward'], ['backward'], ['selectForward'], ['selectBackward']]},
    {name: 'empty document and boundary selection do not dispatch', lines: [''],
        ranges: [[0, 0, 1, 2, 9.5]], paths: [['forward'], ['backward'], ['windows'], ['selectForward'], ['selectBackward']]},
    {name: 'undirectional range can reverse in place at the document edge', lines: ['a-b'],
        ranges: [[0, 3, 0, null, null, true]], paths: [['selectForward', 'selectWindows', 'selectBackward', 'selectBackward']]},
    {name: 'selection motion works in read-only state and ignores visual RTL', lines: ['ab אב! גד'],
        ranges: [[2, 2], [7, 7]], main: 1, readOnly: true, paths: [['forward'], ['backward'], ['selectForward']]},
];

assert.equal(process.argv.length, 3, 'expected a directory of SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'utf16-group-motion.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {Direction, EditorView} = await load('@codemirror/view');
    const commands = await load('@codemirror/commands');
    const names = {
        forward: 'cursorGroupForward', backward: 'cursorGroupBackward', windows: 'cursorGroupForwardWin',
        selectForward: 'selectGroupForward', selectBackward: 'selectGroupBackward', selectWindows: 'selectGroupForwardWin',
    };
    const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
    const show = sel => ({main: sel.mainIndex, ranges: sel.ranges.map(r =>
        [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn ?? null, r.undirectional])});
    function run(command, state) {
        let transaction;
        const view = {
            state, textDirectionAt: () => Direction.LTR, bidiCache: [],
            // Force traversal in document order. Only the spans use dummy text;
            // the pinned cluster scanner and categorizer use the original units.
            bidiSpans(line) {
                return EditorView.prototype.bidiSpans.call(this, {...line, text: 'x'.repeat(line.length)});
            },
            moveByChar: EditorView.prototype.moveByChar, moveByGroup: EditorView.prototype.moveByGroup,
            dispatch(tr) {
                assert.equal(transaction, undefined);
                transaction = tr;
            },
        };
        const handled = commands[names[command]](view);
        assert.equal(handled, transaction !== undefined);
        return transaction;
    }
    for (const {name, lines, separator, ranges, main = 0, readOnly = false, wordBefore, paths} of cases) {
        const selection = EditorSelection.create(ranges.map(([a, h, assoc, bidi, goal, undirectional]) => undirectional
            ? EditorSelection.undirectionalRange(a, h) : EditorSelection.range(a, h, goal, bidi, assoc)), main);
        const extensions = [EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly)];
        if (separator !== undefined) extensions.push(EditorState.lineSeparator.of(separator));
        if (wordBefore) {
            const [end, chars] = wordBefore;
            extensions.push(EditorState.languageData.of((_state, pos) => pos < end ? [{wordChars: chars}] : []));
        }
        const doc = Text.of(lines);
        const initial = EditorState.create({doc, selection, extensions});
        const replay = paths.map(path => {
            let state = initial;
            return path.map(command => {
                const tr = run(command, state);
                if (!tr) return {command, dispatch: null};
                assert.equal(tr.state.doc, doc, name);
                assert.equal(tr.selection, tr.state.selection, name);
                state = tr.state;
                return {command, dispatch: {selection: show(state.selection), changes: tr.changes.toJSON(),
                    event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView}};
            });
        });
        console.log(JSON.stringify({name, lines: lines.map(units), separator: separator && units(separator),
            initial: show(initial.selection), readOnly, wordBefore: wordBefore && [wordBefore[0], units(wordBefore[1])], replay}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
