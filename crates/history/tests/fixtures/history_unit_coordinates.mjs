// node crates/history/tests/fixtures/history_unit_coordinates.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'history-unit-coordinates.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {ChangeSet, EditorSelection, EditorState, MapMode, Text, Transaction} = await load('@codemirror/state');
    const {history, historyField, undo, redo, undoDepth, redoDepth, undoSelection, redoSelection,
        canUndoSelection, canRedoSelection} = await load('@codemirror/commands');
    const fields = {history: historyField};
    const commands = {undo, redo, undoSelection, redoSelection};
    // Numeric units preserve lone surrogates; line arrays distinguish literal LF from breaks.
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const edit = (from, to, ...lines) => ({from, to, lines: (lines.length ? lines : ['']).map(units)});
    const update = (edits, selection = null, record = true) => ({edits, selection, record});
    const makeSelection = ([anchor, head]) => EditorSelection.single(anchor, head);
    const H = '\ud83d', L = '\ude00';
    const cases = [
        ['surrogate halves and inferred redo caret', ['A😀B'], [2, 2], [
            'undo', update([edit(2, 2, 'x')], [1, 1]), 'undo', 'redo',
            update([edit(1, 2)]), update([edit(2, 3)]),
            'undo', 'undo', 'undo', 'redo', 'redo', 'redo', 'redo',
        ]],
        ['stored breaks and literal LF survive replay', ['a' + H + '\r', L + 'b\n', '�'], [5, 2], [
            update([edit(2, 4, H, L + '\n')]), 'undo', 'redo', 'undo', 'redo',
        ]],
        ['same flattened text and identical replacements are edits', ['a\nb'], [1, 1], [
            update([edit(0, 3, 'a', 'b')]), 'undo', 'redo',
            update([edit(0, 3, 'a', 'b')], [3, 3]), 'undo',
            update([], [0, 0], false), update([], [2, 2]), 'redo',
        ]],
        ['unrecorded edits compose deferred maps on both branches', ['A😀B'], [2, 2], [
            update([edit(2, 2, 'x')]), update([edit(4, 5, 'y')]),
            update([edit(5, 5, 'z')]), update([edit(4, 4, H + '\r')]),
            'undo', 'undo', update([edit(2, 2, L, '\n')], null, false),
            update([edit(1, 2)], [1, 1], false), 'redo', 'redo',
            'undo', 'undo', 'undo', 'undo', 'undo', 'redo', 'redo',
            update([edit(1, 1, H)]), 'redo', 'undo',
        ]],
        ['an erased undo event carries the first post-edit caret', ['A😀B'], [2, 2], [
            update([edit(0, 0, 'q')]), update([edit(3, 3, L)], [5, 5]),
            update([], [6, 6]), update([], [2, 2]),
            update([edit(3, 4)], [0, 0], false), 'undo', 'undo', 'redo', 'redo',
        ]],
        ['an unrecorded replacement can erase the redo event', ['A' + H + 'x' + L + 'B'], [2, 2], [
            update([edit(2, 3)]), 'undo', update([edit(2, 3, H)], null, false), 'redo', 'undo',
        ]],
        ['adjacent replacements store separate surrogate halves', ['😀A'], [1, 1], [
            update([edit(0, 1, 'x'), edit(1, 2, 'y')]),
            update([edit(2, 3, H, L)], null, false), 'undo', 'redo', 'undo',
        ]],
        ['selection commands retain even an empty initial branch base', ['A😀B'], [2, 2], [
            'undoSelection', update([], [1, 1]), update([], [3, 3]), 'undo',
            'undoSelection', 'undoSelection', 'undoSelection', 'redoSelection', 'redoSelection', 'redoSelection',
        ]],
        ['selection commands fall back to text undo and redo at the branch top', ['A😀B'], [2, 2], [
            update([edit(2, 2, 'x')], [3, 3]), update([], [5, 5]), update([], [5, 1]),
            'undoSelection', 'undoSelection', 'undoSelection', 'undoSelection',
            'redoSelection', 'redoSelection', 'redoSelection', 'redoSelection',
            'undo', 'redoSelection',
        ]],
        ['selection commands replay mapped selections on both base branches', ['A😀B'], [2, 2], [
            update([], [1, 1]), update([], [3, 3]), 'undoSelection',
            update([edit(1, 1, L, '')], null, false), 'undoSelection', 'redoSelection', 'redoSelection',
            update([edit(4, 4, '')], [2, 2], false), 'redoSelection', 'undoSelection',
        ]],
        ['a selection base survives an erased edit and later maps', [H + 'q' + L], [1, 1], [
            update([], [2, 2]), update([], [1, 1]),
            update([edit(1, 1, 'x')], [3, 3]), update([], [3, 3]), update([], [4, 4]), update([], [1, 1]),
            update([edit(1, 2)], [0, 0], false), 'undo', 'redo',
            update([edit(0, 0, L)], null, false), update([edit(3, 4, 'z')], [2, 2]),
            'undo', 'redo', 'undo',
        ]],
    ];
    for (const [name, docLines, initial, operations] of cases) {
        let state = EditorState.create({doc: Text.of(docLines), selection: makeSelection(initial),
            extensions: history({newGroupDelay: 0})});
        const captureChanges = changes => ({
            oldLength: changes.length,
            sections: changes.toJSON().map(p => Array.isArray(p) ? [p[0], ...p.slice(1).map(units)] : p),
            markers: Array.from({length: changes.length + 1}, (_, at) =>
                [changes.mapPos(at, -1), changes.mapPos(at, 1), changes.mapPos(at, -1, MapMode.TrackDel),
                    changes.mapPos(at, -1, MapMode.TrackBefore), changes.mapPos(at, 1, MapMode.TrackAfter)]),
        });
        const steps = operations.map((op, i) => {
            let replay = null;
            if (typeof op === 'string') {
                const handled = commands[op]({state, dispatch(tr) {
                    assert.equal(replay, null);
                    replay = captureChanges(tr.changes);
                    state = tr.state;
                }});
                assert.equal(handled, replay !== null);
            } else {
                const changes = ChangeSet.of(op.edits.map(({from, to, lines}) =>
                    ({from, to, insert: Text.of(lines.map(line => String.fromCharCode(...line)))})), state.doc.length);
                state = state.update({changes, selection: op.selection ? makeSelection(op.selection) : undefined,
                    annotations: [Transaction.time.of((i + 1) * 1000), Transaction.addToHistory.of(op.record)]}).state;
            }
            const {anchor, head, from, to} = state.selection.main;
            return {op, replay, lines: state.doc.toJSON().map(units), selection: [anchor, head, from, to],
                depth: [undoDepth(state), redoDepth(state)], canSelect: [canUndoSelection(state), canRedoSelection(state)],
                history: JSON.stringify(state.toJSON(fields).history)};
        });
        console.log(JSON.stringify({name, lines: docLines.map(units), initial, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
