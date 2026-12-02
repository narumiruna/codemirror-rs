// node crates/parity-tests/tests/fixtures/utf16_subword_motion.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const F = 'cursorSubwordForward', B = 'cursorSubwordBackward';
const SF = 'selectSubwordForward', SB = 'selectSubwordBackward';
const H = '\ud83d', L = '\ude00';
const cases = [
    {name: 'camel case, acronyms, underscores, punctuation, digits and whitespace',
        lines: ['  XMLHttp2Request__fooBar!!Z9ZIP'], ranges: [[0, 0]],
        paths: [[F, F, F, F, F, F, F, F, F, F, B, B, B, B, B, B, B, B, B, B]]},
    {name: 'word punctuation includes a configured hyphen and an ASCII base with a mark',
        lines: ['foo-_a\u0301bÉclair'], ranges: [[0, 0]], wordBefore: [8, '-'],
        paths: [[F, F, F, F, F, B, B, B, B, B], [SF, SF, SB]]},
    {name: 'lower endpoint, not the head, supplies the positional word rule',
        lines: ['zero foo--Bar'], ranges: [[0, 8]], wordBefore: [2, '-'], paths: [[SF, SF]]},
    {name: 'forward acronym lookahead advances from the lower endpoint even when the head is higher',
        lines: ['ABc  XMLParser'], ranges: [[0, 5]], paths: [[SF, SF, SF], [F], [B]]},
    {name: 'lookahead reads a single matching high surrogate, not the full emoji',
        lines: ['AA😀z'], ranges: [[0, 0]], wordBefore: [1, H], paths: [[F, F, B, B], [SF, SF]]},
    {name: 'a configured low surrogate does not match a high surrogate in lookahead',
        lines: ['AA😀z'], ranges: [[0, 0]], wordBefore: [1, L], paths: [[F, F, B, B], [SF, SF]]},
    {name: 'surrogate interiors and unpaired units remain distinct',
        lines: [H + 'xy😀Ab' + L + 'End'], ranges: [[0, 0], [4, 4], [8, 8]], main: 1,
        paths: [[F, F], [B, B], [SF, SF], [SB, SB]]},
    {name: 'Unicode casing across supplementary letters, accents and ZWJ clusters',
        lines: ['Éclair𐐀𐐨xΣeta 👩‍💻!'], ranges: [[0, 0]],
        paths: [[F, F, F, F, F, B, B, B, B, B], [SF, SF, SF, SB]]},
    {name: 'a supplementary uppercase letter contributes two lookahead units',
        lines: ['𐐀Zé'], ranges: [[0, 0]], paths: [[F, F, B, B]]},
    {name: 'RTL stays in logical order and no locale dictionary is used',
        lines: ['ab אבגד éนานาภาษา中文'], ranges: [[2, 2], [8, 8]], main: 1, readOnly: true,
        paths: [[F, F, F], [B], [SF, SF]]},
    {name: 'literal CR and LF stay in their line while motion crosses stored breaks',
        lines: ['foo\r\n\u0300', '', ' \tBar', 'Z'], ranges: [[3, 3]], separator: '<>',
        paths: [[F, F, F, B, B, B], [SF, SF], [SB]]},
    {name: 'a stored break is whitespace for traversal but uses the separator for lookahead',
        lines: ['AA', 'Bb'], ranges: [[0, 0]], separator: 'xy', paths: [[F, F, F, F, B, B]]},
    {name: 'default LF does not split an acronym at a stored break',
        lines: ['AA', 'Bb'], ranges: [[0, 0]], paths: [[F, F, F, B, B]]},
    {name: 'a backward extension flips only the undirectional range',
        lines: ['alphaBeta camelCase'], ranges: [[5, 9, 0, null, null, true], [19, 17]], main: 1,
        paths: [[F], [B], [SF], [SB, SB]]},
    {name: 'extending ranges can merge and move the primary index',
        lines: ['fooBarBaz'], ranges: [[0, 0], [2, 2], [5, 5]], main: 2, paths: [[F], [SF, SF], [SB]]},
    {name: 'unchanged edge carets retain metadata when a different range moves',
        lines: ['ab Cd'], ranges: [[0, 0, -1, 2, 4.5], [3, 3], [5, 5, 1, 1, 7.25]], main: 2,
        paths: [[F], [B], [SF], [SB]]},
    {name: 'empty document and unchanged direction do not dispatch',
        lines: [''], ranges: [[0, 0, 1, 2, 9.5]], paths: [[F], [B], [SF], [SB]]},
    {name: 'undirectional range can reverse without moving its endpoints',
        lines: ['a-b'], ranges: [[0, 3, 0, null, null, true]], paths: [[SF, SB, SB]]},
];

assert.equal(process.argv.length, 3, 'expected a directory of SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'utf16-subword-motion.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {Direction, EditorView} = await load('@codemirror/view');
    // The headless port intentionally omits the optional locale dictionary pass.
    const segmenter = Intl.Segmenter;
    let commands;
    try {
        Intl.Segmenter = undefined;
        commands = await load('@codemirror/commands');
    } finally {
        Intl.Segmenter = segmenter;
    }
    const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
    const show = sel => ({main: sel.mainIndex, ranges: sel.ranges.map(r =>
        [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn ?? null, r.undirectional])});
    function run(command, state) {
        let transaction;
        const view = {
            state, textDirectionAt: () => Direction.LTR, bidiCache: [],
            // A single level-zero span forces document order. The pinned View still
            // runs its actual cluster scanner on the original line text.
            bidiSpans(line) {
                return EditorView.prototype.bidiSpans.call(this, {...line, text: 'x'.repeat(line.length)});
            },
            moveByChar: EditorView.prototype.moveByChar,
            dispatch(tr) {
                assert.equal(transaction, undefined);
                transaction = tr;
            },
        };
        const handled = commands[command](view);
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
