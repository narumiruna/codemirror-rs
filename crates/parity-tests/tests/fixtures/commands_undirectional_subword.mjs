// Replay with Node and SHA-512-pinned archives (see pinned_modules.mjs).
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    {name: 'backward after Select Line', source: 'éBefore\r\n  middlePart\r\nlastPart',
        selectLine: true, ranges: [[13, 13]], commands: ['selectSubwordBackward', 'selectSubwordForward']},
    {name: 'backward flips only the undirectional range and keeps the primary',
        source: 'éCamelCase alphaBeta', main: 1, ranges: [[6, 10, true], [20, 16]],
        commands: ['selectSubwordBackward']},
    {name: 'forward keeps an undirectional start as the anchor', source: 'alphaBetaGamma',
        ranges: [[5, 9, true]], commands: ['selectSubwordForward']},
    {name: 'backward changes direction even at the start of the document', source: 'éCamelCase',
        ranges: [[0, 6, true]], commands: ['selectSubwordBackward']},
    {name: 'forward at the document end leaves selection undirectional', source: 'alphaBeta',
        ranges: [[5, 9, true]], commands: ['selectSubwordForward']},
    {name: 'cursor motion still collapses toward the requested edge', source: 'alphaBeta',
        ranges: [[5, 9, true]], commands: ['cursorSubwordBackward', 'cursorSubwordForward']},
];

assert.equal(process.argv.length, 3, 'usage: node commands_undirectional_subword.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'cm-subword-selection.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const {Direction, EditorView} = await load('@codemirror/view');
    const commands = await load('@codemirror/commands');
    for (const {name, source, selectLine = false, ranges, main = 0, commands: names} of cases) {
        const {byteAt, units} = projectedOffsets(source);
        const initial = EditorState.create({doc: source, extensions: EditorState.allowMultipleSelections.of(true),
            selection: EditorSelection.create(ranges.map(([a, h, undirectional]) => undirectional
                ? EditorSelection.undirectionalRange(a, h) : EditorSelection.range(a, h)), main)});
        assert.equal(initial.doc.length, units, name);
        const snapshot = ({selection}) => ({main: selection.mainIndex, ranges: selection.ranges.map(r =>
            [byteAt(r.anchor), byteAt(r.head), r.undirectional])});
        for (const command of names) {
            let state = initial;
            if (selectLine) commands.selectLine({state, dispatch(tr) { state = tr.state; }});
            let update;
            // Use the pinned View's motion and BiDi spans with fixed LTR direction, no DOM or atomic ranges.
            const handled = commands[command]({state, bidiCache: [], textDirectionAt: () => Direction.LTR,
                moveByChar: EditorView.prototype.moveByChar, bidiSpans: EditorView.prototype.bidiSpans,
                dispatch(tr) {
                    assert.equal(update, undefined, name);
                    update = tr;
                }});
            assert.equal(handled, !!update, name);
            if (update) assert(update.changes.empty, name);
            const result = update?.state ?? state;
            assert.equal(result.doc, initial.doc, name);
            console.log(JSON.stringify({name, source, selectLine, command, initial: snapshot(initial),
                before: snapshot(state), handled, after: snapshot(result),
                event: update?.annotation(Transaction.userEvent) ?? null, scroll: update?.scrollIntoView ?? false}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
