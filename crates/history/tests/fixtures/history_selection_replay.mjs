// node crates/history/tests/fixtures/history_selection_replay.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'history-selection-replay.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, StateEffect, Transaction} = await load('@codemirror/state');
    const {history, undo, redo, undoSelection, redoSelection, undoDepth, redoDepth,
        canUndoSelection, canRedoSelection, invertedEffects} = await load('@codemirror/commands');
    const commands = {undo, redo, undoSelection, redoSelection};
    const mark = StateEffect.define();
    const cases = [
        {name: 'selection undo gains a same-text replacement', source: 'abc', to: 3,
            event: 'select.undo', edits: [[1, 2, 'b']],
            steps: ['undoSelection', 'undo', 'redoSelection', 'undo', 'redo', 'redoSelection']},
        {name: 'selection redo gains mixed replacements and a reversible effect', source: '甲\r\n😀x\r尾', to: 2,
            event: 'select.redo', edits: [[0, 1, '甲'], [4, 5, 'é!']], effect: 7,
            steps: ['undoSelection', 'redoSelection', 'undoSelection', 'redo', 'undo']},
        {name: 'unmodified selection replay remains selection-only', source: '😀abc', to: 2,
            steps: ['undoSelection', 'redo', 'redoSelection', 'undoSelection']},
    ];
    for (const {name, source, to, event = null, edits = [], effect = null, steps} of cases) {
        let state = EditorState.create({doc: source, extensions: [history(),
            EditorState.transactionFilter.of(tr => tr.annotation(Transaction.userEvent) !== event ? tr : [tr, {
                changes: edits.map(([from, to, insert]) => ({from, to, insert})),
                effects: effect === null ? [] : mark.of(effect),
                sequential: true,
            }]),
            invertedEffects.of(tr => tr.effects.filter(e => e.is(mark)).map(e => mark.of(-e.value))),
        ]});
        let raw = source;
        const bytes = projectedOffsets(source).byteAt;
        state = state.update({selection: {anchor: to}, userEvent: 'select.pointer',
            annotations: Transaction.time.of(1000)}).state;
        const row = {name, source, to: bytes(to), event, effect,
            edits: edits.map(([from, to, insert]) => [bytes(from), bytes(to), insert]), steps: []};
        for (const command of steps) {
            let accepted = null;
            const handled = commands[command]({state, dispatch(tr) {
                assert.equal(accepted, null);
                const changes = [];
                const {byteAt} = projectedOffsets(raw);
                tr.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                    assert(!insert.toString().includes('\n'));
                    changes.push([byteAt(from), byteAt(to), insert.toString()]);
                }, true);
                let output = Buffer.from(raw);
                for (const [from, to, insert] of changes.slice().reverse())
                    output = Buffer.concat([output.subarray(0, from), Buffer.from(insert), output.subarray(to)]);
                raw = output.toString();
                state = tr.state;
                assert.equal(state.doc.toString(), raw.replace(/\r\n?/g, '\n'));
                accepted = {changes, effects: tr.effects.map(e => { assert(e.is(mark)); return e.value; }),
                    event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView};
            }});
            assert.equal(handled, accepted !== null);
            row.steps.push({command, accepted, doc: raw, head: projectedOffsets(raw).byteAt(state.selection.main.head),
                depth: [undoDepth(state), redoDepth(state)],
                canSelect: [canUndoSelection(state), canRedoSelection(state)]});
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
