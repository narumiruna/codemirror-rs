// node crates/parity-tests/tests/fixtures/commands_character_deletion.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    {name: 'forward deletion retains the unmoved EOF caret', command: 'forward', marked: '§猫ab§', assoc: [1, -1], main: 1},
    {name: 'forward separates Hangul Jamo', command: 'forward', marked: 'x§가😀'},
    {name: 'forward joins letters across a ZWJ', command: 'forward', marked: 'é§a\u200dbz'},
    {name: 'forward separates a prepend character', command: 'forward', marked: 'x§\u0600az'},
    {name: 'forward keeps combining marks and skin tone', command: 'forward', marked: '§é§👋🏾x', main: 1},
    {name: 'forward starts inside a combining cluster', command: 'forward', marked: '猫e§́x'},
    {name: 'forward pairs flags from the start of the run', command: 'forward', marked: '🇦§🇧🇨x'},
    {name: 'forward does not walk a ZWJ across CRLF', command: 'forward', marked: 'x§a\u200d\r\n猫'},
    {name: 'forward removes only a projected lone CR', command: 'forward', marked: '猫\u200d§\r😀\r\nz'},
    {name: 'forward at end is unhandled', command: 'forward', marked: '猫\r\n😀§'},
    {name: 'strict backward joins a terminal flag through a ZWJ', command: 'strict', marked: 'éa\u200d🇦§z'},
    {name: 'strict backward joins a flag pair through a ZWJ', command: 'strict', marked: 'éa\u200d🇦🇧§z'},
    {name: 'strict backward separates combining marks', command: 'strict', marked: '猫á§z'},
    {name: 'strict backward removes a variation selector with its base', command: 'strict', marked: '猫✈️§z'},
    {name: 'strict backward keeps the line break before a variation selector', command: 'strict', marked: '猫\r\n️§z'},
    {name: 'strict backward does not walk a leading ZWJ across CRLF', command: 'strict', marked: 'x\r\n\u200d猫§z'},
    {name: 'strict backward does not walk a leading ZWJ across lone CR', command: 'strict', marked: 'x\r\u200d猫§z\r\n😀'},
    {name: 'strict backward removes only the previous CRLF', command: 'strict', marked: '猫\u200d\r\n§😀'},
    {name: 'strict backward at start is unhandled', command: 'strict', marked: '§猫'},
    {name: 'indent backspace uses the projected line start', command: 'indent', marked: '猫\r\nabc\r\t   §x', unit: '    ', tabSize: 8},
    {name: 'indent backspace falls back to a stock character cluster', command: 'indent', marked: '\t  猫a\u200d🇦§z'},
    {name: 'indent backspace removes a tab directly', command: 'indent', marked: '  \t§猫', unit: '\t', tabSize: 8},
    {name: 'indent backspace does not round a 200-space prefix', command: 'indent', marked: ' '.repeat(200) + '§猫', unit: '    '},
    {name: 'strict backward does not use indent stops', command: 'strict', marked: '    §猫', unit: '    '},
    {name: 'selection deletion with a reversed range and another caret', command: 'forward', marked: '猫§é§x\r\n§가z', ranges: [[1, 0], [2, 2]], main: 1},
    {name: 'all selections bypass cluster movement', command: 'strict', marked: '猫§á§x', ranges: [[1, 0]]},
    {name: 'selection deletion associates with the original head side', command: 'forward', marked: '§猫§x§😀§z', ranges: [[0, 1], [3, 2]], main: 1},
    {name: 'read-only blocks indent backspace', command: 'indent', marked: '    §猫', readOnly: true},
];

assert.equal(process.argv.length, 3, 'expected a directory of SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'commands-character-deletion.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Transaction} = await load('@codemirror/state');
    const {indentUnit} = await load('@codemirror/language');
    const {EditorView} = await load('@codemirror/view');
    const {deleteCharForward, deleteCharBackwardStrict, deleteCharBackward} = await load('@codemirror/commands');
    const commands = {forward: deleteCharForward, strict: deleteCharBackwardStrict, indent: deleteCharBackward};
    const normalize = source => source.replace(/\r\n?/g, '\n');
    for (const {name, command, marked, ranges, assoc = [], main = 0, readOnly = false, unit = '  ', tabSize = 4} of cases) {
        let units = 0;
        const marks = [];
        const source = marked.split('§').map((part, i) => {
            if (i) marks.push(units);
            units += normalize(part).length;
            return part;
        }).join('');
        const state = EditorState.create({doc: source,
            selection: EditorSelection.create((ranges ?? marks.map((_, i) => [i, i]))
                .map(([a, h], i) => a === h ? EditorSelection.cursor(marks[a], assoc[i])
                    : EditorSelection.range(marks[a], marks[h])), main),
            extensions: [EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly),
                indentUnit.of(unit), EditorState.tabSize.of(tabSize)],
        });
        assert.equal(state.doc.toString(), normalize(source));
        const {byteAt} = projectedOffsets(source);
        const positions = (selection, at) => selection.ranges.map(r => [at(r.anchor), at(r.head)]);
        let transaction;
        const handled = commands[command]({state, dispatch(value) {
            assert.equal(transaction, undefined);
            transaction = value;
        }});
        assert.equal(handled, transaction !== undefined);
        const row = {name, command, source, before: positions(state.selection, byteAt),
            beforeAssoc: state.selection.ranges.map(r => r.assoc), main, readOnly, unit, tabSize, handled};
        if (transaction) {
            const output = projectInput(source, transaction);
            const changes = [];
            transaction.changes.iterChanges((from, to, _a, _b, insert) => {
                assert.equal(insert.length, 0);
                changes.push([byteAt(from), byteAt(to)]);
            });
            Object.assign(row, {output, changes, after: positions(transaction.newSelection, projectedOffsets(output).byteAt),
                afterAssoc: transaction.newSelection.ranges.map(r => r.assoc),
                afterMain: transaction.newSelection.mainIndex, event: transaction.annotation(Transaction.userEvent),
                scroll: transaction.scrollIntoView, announcement: transaction.effects.find(effect => effect.is(EditorView.announce))?.value ?? null});
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
