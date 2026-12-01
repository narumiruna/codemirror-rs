// Replay the pinned selection commands with logical hard-line geometry, not a DOM.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    {name: 'extend after Select Line', source: '前\r\n  😀x\rnext\nlast', selectLine: true,
        ranges: [[[2, 4], [2, 4]]], commands: ['selectLineUp', 'selectLineStart',
            'selectLineBoundaryBackward', 'selectLineDown', 'selectLineEnd', 'selectCharBackwardLogical']},
    {name: 'mixed direction and a non-first primary', source: 'zero\r\n  one\r\nmiddle\n  two\rlast', main: 1,
        ranges: [[[2, 1], [2, 4], true], [[4, 4], [4, 3]]],
        commands: ['selectLineBoundaryBackward', 'selectLineBoundaryForward']},
    {name: 'directed ranges still move from their head', source: 'one\r\n  é😀z\nlast',
        ranges: [[[2, 1], [2, 3]]], commands: ['selectLineStart', 'selectLineBoundaryBackward']},
    {name: 'choose the backward direction at the document start', source: '😀end\r\n',
        ranges: [[[1, 0], [1, 2], true]],
        commands: ['selectLineUp', 'selectLineStart', 'selectLineBoundaryForward', 'selectCharForwardLogical']},
    {name: 'no movement at the document end', source: 'alpha\r\né',
        ranges: [[[2, 1], [2, 1]]], commands: ['selectLineEnd', 'selectLineDown']},
];

assert.equal(process.argv.length, 3, 'usage: node commands_undirectional_line_selection.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'cm-line-selection.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const commands = await load('@codemirror/commands');
    for (const test of cases) {
        const {name, source, selectLine = false, ranges, main = 0} = test;
        const {byteAt, units} = projectedOffsets(source);
        const doc = EditorState.create({doc: source}).doc;
        assert.equal(doc.length, units);
        const at = ([line, col]) => doc.line(line).from + col;
        const initial = EditorState.create({doc, extensions: EditorState.allowMultipleSelections.of(true),
            selection: EditorSelection.create(ranges.map(([a, h, undirectional]) => undirectional
                ? EditorSelection.undirectionalRange(at(a), at(h)) : EditorSelection.range(at(a), at(h))), main)});
        const snapshot = ({selection}) => ({main: selection.mainIndex, ranges: selection.ranges.map(r =>
            [byteAt(r.anchor), byteAt(r.head), r.undirectional])});
        for (const command of test.commands) {
            let state = initial;
            if (selectLine) commands.selectLine({state, dispatch(tr) { state = tr.state; }});
            let update;
            const handled = commands[command]({state, dispatch(tr) {
                assert.equal(update, undefined);
                update = tr;
            }, lineBlockAt: pos => doc.lineAt(pos), moveToLineBoundary(range, forward) {
                const {from, to} = doc.lineAt(range.head);
                return EditorSelection.cursor(forward ? to : from);
            }, moveVertically(range, forward) {
                const line = doc.lineAt(range.head), next = line.number + (forward ? 1 : -1);
                if (next < 1 || next > doc.lines) return EditorSelection.cursor(forward ? line.to : line.from);
                const row = doc.line(next);
                return EditorSelection.cursor(Math.min(row.to, row.from + range.head - line.from));
            }});
            assert.equal(handled, !!update, name);
            if (update) assert(update.changes.empty, name);
            const result = update?.state ?? state;
            assert.equal(result.doc, doc, name);
            console.log(JSON.stringify({name, source, selectLine, command, initial: snapshot(initial),
                before: snapshot(state), handled, after: snapshot(result),
                event: update?.annotation(Transaction.userEvent) ?? null, scroll: update?.scrollIntoView ?? false}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
