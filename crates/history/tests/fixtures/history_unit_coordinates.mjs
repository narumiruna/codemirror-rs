// node crates/history/tests/fixtures/history_unit_coordinates.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'history-unit-coordinates.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {ChangeSet, EditorSelection, EditorState, MapMode, Text, Transaction} = await load('@codemirror/state');
    const {history, historyField, undo, redo, undoDepth, redoDepth, undoSelection, redoSelection,
        canUndoSelection, canRedoSelection, isolateHistory} = await load('@codemirror/commands');
    const fields = {history: historyField};
    const commands = {undo, redo, undoSelection, redoSelection};
    // Numeric units preserve lone surrogates; line arrays distinguish literal LF from breaks.
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const edit = (from, to, ...lines) => ({from, to, lines: (lines.length ? lines : ['']).map(units)});
    const update = (edits, selection = null, record = true) => ({edits, selection, record});
    const timed = (time, edits = [], {selection = null, event, isolation, record = true} = {}) =>
        ({...update(edits, selection, record), time, event, isolation});
    const multi = (...ranges) => ({main: ranges.length - 1, ranges: ranges.map(([anchor, head = anchor]) => ({anchor, head}))});
    const makeSelection = spec => Array.isArray(spec) ? EditorSelection.single(...spec) : EditorSelection.fromJSON(spec);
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
    const grouped = [
        ['touching inverse ranges, exact delay and user event families', ['A😀B', 'Q\nR'], [2, 2], [
            timed(1000, [edit(2, 2, H)], {event: 'input.type'}),
            timed(1499, [edit(3, 3, L)], {event: 'input.type.extra'}),
            timed(1999, [edit(2, 2, 'x')]),
            timed(2001, [edit(0, 1, H + '\r', L + '\n')]),
            timed(2002, [edit(0, 0, 'p')], {event: 'input.paste'}),
            timed(2003, [edit(0, 0, 'w')], {event: 'input.typewriter'}),
            timed(2004, [edit(0, 0, 'e')], {event: ''}),
            timed(2005, [edit(0, 1)], {event: 'delete.backward'}),
            timed(2006, [edit(0, 1, 'w')], {event: 'delete'}),
            'undo', 'undo', 'undo', 'undo', 'undo', 'undo', 'undo',
            'redo', 'redo', 'redo', 'redo', 'redo', 'redo', 'redo',
        ], null],
        ['one touching range suffices for multi-change edits', ['😀.😀.😀'], [7, 1], [
            timed(1000, [edit(0, 1, H, ''), edit(6, 7, 'a')]),
            timed(1001, [edit(4, 5, 'b')]),
            timed(1002, [edit(0, 1, 'c'), edit(5, 6, L)]),
            'undo', 'undo', 'redo', 'redo',
        ], null],
        ['zero delay rejects equal times but not backward time', ['😀'], [1, 1], [
            timed(1000, [edit(1, 1, H)]), timed(1000, [edit(2, 2, 'z')]),
            timed(999, [edit(3, 3, L)]), 'undo', 'redo',
        ], 0],
        ['composition continuation bypasses delay, selections, adjacency and isolation', ['A😀B'], [2, 2], [
            timed(1000, [edit(2, 2, 'x')]),
            timed(2000, [edit(0, 1, H)], {event: 'input.type.compose.start'}),
            timed(2100, [], {selection: [1, 1], event: 'select.pointer'}),
            timed(3000, [edit(5, 5, L)], {event: 'input.type.compose', isolation: 'full'}),
            timed(4000, [edit(5, 5, 'z')], {event: 'input.type.compose.end'}),
            'undoSelection', 'undoSelection', 'undo', 'redo', 'redoSelection', 'redo',
        ], null],
        ['isolation sides, unrecorded updates and empty no-ops', ['😀'], [1, 1], [
            timed(1000, [edit(1, 1, 'a')]),
            timed(1001, [edit(2, 2, 'b')], {isolation: 'before'}),
            timed(1002, [edit(3, 3, 'c')], {isolation: 'after'}),
            timed(1003, [edit(4, 4, 'd')]),
            timed(1004, [edit(5, 5, 'e')], {isolation: 'full'}),
            timed(1005, [edit(6, 6, 'f')]),
            timed(1006, [edit(0, 0, H)], {isolation: 'after', record: false}),
            timed(5100), timed(1007, [edit(8, 8, 'g')]),
            timed(1008, [], {isolation: 'before', record: false}),
            timed(1009, [edit(9, 9, 'h')]),
            'undo', 'undo', 'undo', 'undo', 'undo', 'undo', 'redo',
        ], null],
        ['isolation and restore reset to zero, with a custom delay', ['😀'], [1, 1], [
            timed(1000, [edit(1, 1, H)]), timed(1024, [edit(2, 2, 'x')]),
            timed(1049, [edit(3, 3, L)]), 'restore',
            timed(1050, [edit(4, 4, 'y')]),
            timed(24, [edit(5, 5, 'z')], {isolation: 'before'}),
            'undo', 'redo', timed(25, [edit(6, 6, 'w')]), 'undo',
        ], 25],
        ['selection coalescing uses the start shape and a non-sliding clock', ['AB😀CDEF'], multi([1], [6]), [
            timed(1000, [], {selection: multi([2], [7]), event: 'select.pointer'}),
            timed(1200, [], {selection: multi([3], [8]), event: 'select.pointer'}),
            timed(1500, [], {selection: multi([1], [4]), event: 'select.pointer'}),
            timed(1501, [], {selection: multi([3, 1], [5]), event: 'select.pointer'}),
            timed(1502, [], {selection: multi([0, 4], [6]), event: 'select.pointer'}),
            timed(1503, [], {selection: [3, 1], event: 'select.pointer'}),
            timed(1504, [], {selection: multi([0, 4], [5]), event: 'select.pointer'}),
            timed(1505, [], {selection: [2, 1], event: 'select.keyboard'}),
            'undoSelection', timed(1506, [], {selection: [3, 2], event: 'select.keyboard'}),
            'redoSelection', 'undoSelection', 'undoSelection', 'undoSelection', 'undoSelection',
        ], null],
        ['isolation at time zero preserves the last selection event', ['A😀B'], [2, 2], [
            timed(0, [], {selection: [1, 1], event: 'select'}),
            timed(100, [], {selection: [3, 3], event: 'select', isolation: 'full'}),
            timed(101, [edit(3, 3, H)]),
            timed(102, [], {selection: [0, 0], event: 'select'}),
            timed(103, [edit(4, 4, L)]), 'undoSelection', 'undoSelection', 'undoSelection', 'redo', 'redo',
        ], null],
        ['grouping keeps the deferred mapping on top and both branches replay lazily', ['A😀B'], [2, 2], [
            timed(1000, [edit(0, 0, 'a')]), timed(1550, [edit(3, 3, 'x')]),
            timed(1560, [edit(4, 4, 'y')]), timed(2100, [edit(6, 6, 'z')]),
            timed(2110, [edit(7, 7, H)]), timed(2700, [edit(0, 0, 'q')]), 'undo', 'undo',
            timed(3000, [edit(1, 2, L, '')], {record: false}),
            timed(3010, [edit(2, 2, H + '\r')], {record: false}),
            'redo', 'undo', timed(100, [edit(7, 7, L, '\n')]), 'redo',
            'undo', 'undo', 'undo', 'redo', 'redo',
        ], null],
        ['a canceled group keeps its map and round-trips as an empty change event', ['A😀B'], [2, 2], [
            timed(1000, [edit(0, 0, 'q')]), timed(1600, [edit(3, 3, H)]),
            timed(1630, [edit(1, 2, L)], {record: false}),
            timed(1650, [edit(3, 4)], {event: 'delete.backward', selection: [1, 1]}),
            'restore', 'undo', 'redo', 'redoSelection', 'undoSelection', 'undo', 'redo',
        ], null],
    ];
    for (const [name, docLines, initial, operations, delay] of [...cases, ...grouped]) {
        const multiple = !Array.isArray(initial);
        const extensions = [history(delay === null ? {} : {newGroupDelay: delay ?? 0}),
            EditorState.allowMultipleSelections.of(multiple)];
        let state = EditorState.create({doc: Text.of(docLines), selection: makeSelection(initial), extensions});
        const captureChanges = changes => ({
            oldLength: changes.length,
            sections: changes.toJSON().map(p => Array.isArray(p) ? [p[0], ...p.slice(1).map(units)] : p),
            markers: Array.from({length: changes.length + 1}, (_, at) =>
                [changes.mapPos(at, -1), changes.mapPos(at, 1), changes.mapPos(at, -1, MapMode.TrackDel),
                    changes.mapPos(at, -1, MapMode.TrackBefore), changes.mapPos(at, 1, MapMode.TrackAfter)]),
        });
        const steps = operations.map((op, i) => {
            let replay = null;
            if (op === 'restore') {
                const saved = JSON.parse(JSON.stringify(state.toJSON(fields)));
                const restored = EditorState.fromJSON(saved, {extensions}, fields);
                assert.ok(restored.doc.eq(state.doc));
                assert.deepEqual(restored.toJSON(fields), state.toJSON(fields));
                state = restored;
            } else if (typeof op === 'string') {
                const handled = commands[op]({state, dispatch(tr) {
                    assert.equal(replay, null);
                    replay = captureChanges(tr.changes);
                    state = tr.state;
                }});
                assert.equal(handled, replay !== null);
            } else {
                const changes = ChangeSet.of(op.edits.map(({from, to, lines}) =>
                    ({from, to, insert: Text.of(lines.map(line => String.fromCharCode(...line)))})), state.doc.length);
                const annotations = [Transaction.time.of(op.time ?? (i + 1) * 1000), Transaction.addToHistory.of(op.record)];
                if (op.isolation) annotations.push(isolateHistory.of(op.isolation));
                state = state.update({changes, selection: op.selection ? makeSelection(op.selection) : undefined,
                    userEvent: op.event, annotations}).state;
            }
            const {anchor, head, from, to} = state.selection.main;
            return {op, replay, lines: state.doc.toJSON().map(units), selection: [anchor, head, from, to],
                depth: [undoDepth(state), redoDepth(state)], canSelect: [canUndoSelection(state), canRedoSelection(state)],
                history: JSON.stringify(state.toJSON(fields).history), ranges: multiple ? state.selection.toJSON() : undefined};
        });
        console.log(JSON.stringify({name, lines: docLines.map(units), initial, delay, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
