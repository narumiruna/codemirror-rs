// Run pinned commands with scripted geometry. Do not measure a DOM.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

// Cursor positions are [one-based logical line, UTF-16 column].
const cases = [
    {name: 'extend a whole-line selection', source: '前😀abc\r\n  é🐈\rnext\nlast\r\n',
        ranges: [[[2, 3], [2, 3]]], selectLine: true,
        commands: ['selectLineUp', 'selectLineDown', 'selectPageUp', 'selectPageDown',
            'selectLineStart', 'selectLineEnd', 'selectLineBoundaryBackward', 'selectLineBoundaryForward']},
    {name: 'extend mixed ranges with second range primary', source: 'a\r\n  文b\rx\n間\r\n 😀ab\nend', main: 1,
        ranges: [[[2, 1], [2, 3]], [[5, 4], [5, 3]]], undirectional: [0],
        commands: ['selectLineUp', 'selectLineDown']},
    {name: 'top row reverses range with no vertical step', source: '😀字\r\nend',
        ranges: [[[1, 0], [1, 0]]], selectLine: true, commands: ['selectLineUp']},
    {name: 'last empty line has no next row', source: '😀字\r\n',
        ranges: [[[2, 0], [2, 0]]], selectLine: true, commands: ['selectLineUp', 'selectLineDown']},
];

assert.equal(process.argv.length, 3, 'usage: node commands_visual_line_selection.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'cm-visual-line-selection.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Transaction} = await load('@codemirror/state');
    const commands = await load('@codemirror/commands');
    for (const test of cases) {
        const {name, source, ranges, main = 0} = test;
        const {byteAt, units} = projectedOffsets(source);
        const doc = EditorState.create({doc: source}).doc;
        assert.equal(doc.length, units);
        const at = ([line, col]) => doc.line(line).from + col;
        const cursor = r => [byteAt(r.head), r.assoc, r.goalColumn ?? null, r.bidiLevel];
        const snapshot = ({selection}) => ({main: selection.mainIndex, heads: selection.ranges.map(cursor),
            ranges: selection.ranges.map(r => [byteAt(r.anchor), byteAt(r.head), r.undirectional])});
        let state = EditorState.create({doc, extensions: EditorState.allowMultipleSelections.of(true),
            selection: EditorSelection.create(ranges.map(([a, h], i) => test.undirectional?.includes(i)
                ? EditorSelection.undirectionalRange(at(a), at(h)) : EditorSelection.range(at(a), at(h))), main)});
        if (test.selectLine) commands.selectLine({state, dispatch(tr) { state = tr.state; }});
        const before = snapshot(state);
        const steps = test.commands.map(command => {
            const calls = [];
            let update;
            const handled = commands[command]({state, dispatch(tr) {
                assert.equal(update, undefined);
                update = tr;
            },
            // Stub a page equal to two rows; it is not a browser measurement.
            scrollDOM: {clientHeight: 45, scrollHeight: 90}, defaultLineHeight: 20,
            moveVertically(range, forward, distance) {
                assert(distance === undefined || distance === 40);
                const line = doc.lineAt(range.head);
                const next = line.number + (forward ? 1 : -1) * (distance === undefined ? 1 : 2);
                const goal = range.goalColumn ?? range.head - line.from;
                const target = next < 1 || next > doc.lines ? EditorSelection.cursor(range.head)
                    : EditorSelection.cursor(Math.min(doc.line(next).to, doc.line(next).from + goal), forward ? -1 : 1, 2, goal);
                calls.push({method: distance === undefined ? 'vertical' : 'page', forward,
                    start: cursor(range), result: cursor(target)});
                return target;
            }, lineBlockAt(pos) {
                const line = doc.lineAt(pos);
                calls.push({method: 'lineBlock', head: byteAt(pos), block: [byteAt(line.from), byteAt(line.to)]});
                return line;
            }, moveToLineBoundary(range, forward) {
                const line = doc.lineAt(range.head);
                const target = EditorSelection.cursor(forward ? line.to : line.from, forward ? -1 : 1);
                calls.push({method: 'boundary', forward, start: cursor(range), result: cursor(target)});
                return target;
            }});
            assert.equal(handled, !!update, name);
            if (update) assert(update.changes.empty, name);
            const result = update?.state ?? state;
            assert.equal(result.doc, doc, name);
            const events = update ? [{userEvent: update.annotation(Transaction.userEvent),
                scroll: update.scrollIntoView, docChanged: update.docChanged, announce: []}] : [];
            return {command, calls, handled, events, after: snapshot(result)};
        });
        // All commands start from the initial selection, including after selectLine.
        for (const step of steps) console.log(JSON.stringify({name: `${name}: ${step.command}`, source, before, steps: [step]}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
