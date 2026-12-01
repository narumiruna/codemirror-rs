// node crates/parity-tests/tests/fixtures/commands_logical_char.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    {name: 'forward separates Hangul Jamo', marked: 'x§가😀', steps: ['forward', 'forward']},
    {name: 'backward separates Hangul Jamo', marked: 'x가§😀', steps: ['backward', 'backward']},
    {name: 'forward separates a prepend character', marked: 'x§\u0600az', steps: ['forward']},
    {name: 'forward joins letters across ZWJ', marked: 'é§a\u200dbz', steps: ['forward']},
    {name: 'backward joins a terminal flag pair through ZWJ', marked: 'éa\u200d🇦🇧§z', steps: ['backward']},
    {name: 'forward keeps combining marks and skin tone', marked: '§é§👋🏾x', main: 1, steps: ['forward']},
    {name: 'forward starts within a combining cluster', marked: '猫e§́x', steps: ['forward']},
    {name: 'forward pairs flags from the start of the run', marked: '🇦§🇧🇨x', steps: ['forward', 'forward']},
    {name: 'forward stops before CRLF even after ZWJ', marked: 'x§a\u200d\r\n猫', steps: ['forward', 'forward']},
    {name: 'backward stops after lone CR even before ZWJ', marked: 'x\r\u200d猫§z\r\n😀', steps: ['backward', 'backward']},
    {name: 'forward crosses a lone CR and then joins a leading ZWJ', marked: '猫\u200d§\r\u200d😀x', steps: ['forward', 'forward']},
    {name: 'backward crosses CRLF before a combining mark', marked: 'e\r\ń§z', steps: ['backward', 'backward']},
    {name: 'forward at EOF sets association once', marked: '猫\r\n😀§', steps: ['forward', 'forward']},
    {name: 'backward at BOF sets association once', marked: '§猫', steps: ['backward', 'backward']},
    {name: 'empty document switches sides', marked: '§', steps: ['forward', 'backward', 'backward']},
    {name: 'forward clears a retained goal at EOF', marked: 'é§', ranges: [[0, 0, -1, 2, 21.5]], steps: ['forward', 'forward']},
    {name: 'forward collapses a reversed selection without association', marked: '§é§xyz', ranges: [[1, 0]], steps: ['forward']},
    {name: 'backward collapses a forward selection without association', marked: 'x§é§yz', ranges: [[0, 1]], steps: ['backward']},
    {name: 'forward extension keeps movement association on a reversed range', marked: 'x§a\u200db§z§', ranges: [[2, 0]], steps: ['extendForward', 'extendForward']},
    {name: 'backward extension keeps movement association on a forward range', marked: '§xy§猫§z', ranges: [[0, 2]], steps: ['extendBackward', 'extendBackward']},
    {name: 'backward extension starts from the low edge of an undirectional range', marked: 'xab§é§yz', ranges: [[0, 1, 0, null, null, true]], steps: ['extendBackward']},
    {name: 'extension at EOF ignores an association-only change', marked: 'é§', ranges: [[0, 0, 1, 2]], steps: ['extendForward']},
    {name: 'extension at BOF still clears a retained goal', marked: '§é', ranges: [[0, 0, 0, 2, 21.5]], steps: ['extendBackward', 'extendBackward']},
    {name: 'two carets merge at the start of a cluster', marked: '🇦§🇧§x', main: 1, steps: ['backward']},
    {name: 'read-only allows logical motion', marked: 'x§א😀', readOnly: true, steps: ['forward']},
];

assert.equal(process.argv.length, 3, 'expected a directory of SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'commands-logical-char.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Transaction} = await load('@codemirror/state');
    const {
        cursorCharForwardLogical: forward, cursorCharBackwardLogical: backward,
        selectCharForwardLogical: extendForward, selectCharBackwardLogical: extendBackward,
    } = await load('@codemirror/commands');
    const commands = {forward, backward, extendForward, extendBackward};
    const normalize = source => source.replace(/\r\n?/g, '\n');
    for (const {name, marked, ranges, main = 0, readOnly = false, steps} of cases) {
        let units = 0;
        const marks = [];
        const source = marked.split('§').map((part, i) => {
            if (i) marks.push(units);
            units += normalize(part).length;
            return part;
        }).join('');
        const {byteAt} = projectedOffsets(source);
        const sourceRanges = ranges ?? marks.map((_, i) => [i, i]);
        let state = EditorState.create({doc: source,
            selection: EditorSelection.create(sourceRanges.map(([a, h, assoc, bidi, goal, undirectional]) =>
                undirectional ? EditorSelection.undirectionalRange(marks[a], marks[h])
                    : EditorSelection.range(marks[a], marks[h], goal ?? undefined, bidi, assoc)), main),
            extensions: [EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly)],
        });
        const selection = () => ({main: state.selection.mainIndex, ranges: state.selection.ranges.map(range => ({
            anchor: byteAt(range.anchor), head: byteAt(range.head), assoc: range.assoc,
            bidi: range.bidiLevel, goal: range.goalColumn ?? null, undirectional: range.undirectional,
        }))});
        const row = {name, source, readOnly, before: selection(), steps: []};
        for (const command of steps) {
            let transaction;
            const handled = commands[command]({state, dispatch(value) {
                assert.equal(transaction, undefined);
                transaction = value;
            }});
            assert.equal(handled, transaction !== undefined);
            const step = {command, handled};
            if (transaction) {
                assert(transaction.changes.empty);
                Object.assign(step, {event: transaction.annotation(Transaction.userEvent), scroll: transaction.scrollIntoView});
                state = transaction.state;
            }
            assert.equal(state.doc.toString(), normalize(source));
            row.steps.push({...step, after: selection()});
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
