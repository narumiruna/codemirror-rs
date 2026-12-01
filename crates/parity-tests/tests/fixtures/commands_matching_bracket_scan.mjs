// Replay the pinned plaintext matching commands with an EditorState only.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    {name: 'forward at the UTF-16 limit over CRLF', prefix: '(', unit: '😀', count: 4999, suffix: '\r\n)'},
    {name: 'backward at the UTF-16 limit over CRLF', prefix: '(\r\n', unit: 'é', count: 9998, suffix: ')', back: true},
    {name: 'mixed line breaks and mismatched partner', prefix: '[', unit: 'é', count: 9997, suffix: '\r\n\r)'},
    {name: 'beyond the UTF-16 limit over LF', prefix: '(', unit: '😀', count: 5000, suffix: '\n)'},
    {name: 'beyond the UTF-16 limit over lone CR', prefix: '(', unit: 'x', count: 9999, suffix: '\r)'},
    {name: 'backward beyond the UTF-16 limit over lone CR', prefix: '(\r', unit: 'é', count: 9999, suffix: ')', back: true},
    {name: 'a single chunk can exceed the limit', prefix: '(', unit: '😀', count: 5000, suffix: ')'},
];

assert.equal(process.argv.length, 3, 'usage: node commands_matching_bracket_scan.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'cm-matching-bracket-scan.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const commands = await load('@codemirror/commands');
    for (const {name, prefix, unit, count, suffix, back = false} of cases) {
        const source = prefix + unit.repeat(count) + suffix;
        const {byteAt, units} = projectedOffsets(source);
        const [anchor, head] = back ? [units - 1 - unit.length, units] : [1 + unit.length, 0];
        const state = EditorState.create({doc: source, selection: EditorSelection.single(anchor, head)});
        assert.equal(state.doc.length, units);
        const snapshot = selection => [byteAt(selection.main.anchor), byteAt(selection.main.head)];
        for (const command of ['cursorMatchingBracket', 'selectMatchingBracket']) {
            let update;
            const handled = commands[command]({state, dispatch(tr) {
                assert.equal(update, undefined, name);
                update = tr;
            }});
            assert.equal(handled, !!update, name);
            if (update) {
                assert(update.changes.empty, name);
                assert.equal(update.newDoc, state.doc, name);
            }
            console.log(JSON.stringify({name, prefix, unit, count, suffix, command, handled,
                before: snapshot(state.selection), after: snapshot(update?.newSelection ?? state.selection),
                event: update?.annotation(Transaction.userEvent) ?? null, scroll: update?.scrollIntoView ?? false}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
