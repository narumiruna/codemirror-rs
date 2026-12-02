// node crates/history/tests/fixtures/history_unit_config.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'history-unit-config.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {ChangeSet, EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {history, historyField, isolateHistory, undo, redo, undoSelection, redoSelection,
        undoDepth, redoDepth, canUndoSelection, canRedoSelection} = await load('@codemirror/commands');
    const fields = {history: historyField};
    const commands = {undo, redo, undoSelection, redoSelection};
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const change = (from, to, ...lines) => ({from, to, lines: (lines.length ? lines : ['']).map(units)});
    const edit = (time, event, ...changes) => ({time, event, changes});
    const select = (time, anchor, head = anchor) => ({time, event: 'select.pointer', selection: [anchor, head]});
    const append = i => edit(1000 + i, 'input.paste', change(i + 2, i + 2, String.fromCharCode(65 + i)));
    const custom = {newGroupDelay: 25, customJoin: true};
    const cases = [
        ['custom edit joins and selection short-circuit', ['A😀B', 'tail'], custom, true, [
            edit(1000, 'input.type.allow', change(2, 2, '\ud83d', 'q\n')),
            edit(1001, 'input.type.allow', change(0, 1, '\ude00'), change(10, 11, '😺')),
            edit(1002, 'input.type.veto', change(0, 0, 'v')),
            edit(1003, 'input.type.compose', change(1, 1, 'x')),
            edit(1028, 'input.type.compose', change(12, 12, 'w')),
            edit(1029, 'input.paste', change(1, 1, '!')),
            select(1030, 4), select(1035, 5), select(1055, 6),
            edit(1056, 'input.type.allow', change(0, 1, '?')),
            select(1057, 7),
            edit(1058, 'input.type.compose', change(8, 8, '\ud83d')),
            {...edit(10000, 'input.type.allow', change(0, 0, 'U')), record: false, isolation: 'after'},
            edit(1082, 'input.type.allow', change(2, 2, '\ude00')),
            select(1083, 4, 2), 'undoSelection', 'redoSelection',
            edit(1500, 'input.paste', change(8, 8, 'p')),
            {restore: custom},
            edit(25, 'input.type.allow', change(1, 1, 'r')),
            edit(26, 'input.type.allow', change(9, 9, 's')),
            {...edit(27, 'input.type.veto', change(9, 9, 't')), isolation: 'after'},
            {restore: {}},
            edit(499, 'input.type.veto', change(9, 9, 'd')),
            'undo', 'undo', 'undo', 'undo', 'undo', 'undo', 'undo',
            'redo', 'redo', 'redo', 'redo', 'redo', 'redo', 'redo',
        ]],
        ['canceled edit cannot be joined', ['😀'], custom, true, [
            edit(1000, 'input.type', change(1, 1, 'x')),
            edit(1001, 'delete.backward', change(1, 2)),
            edit(1002, 'input.type.compose', change(1, 1, '\ud83d')),
            'undo', 'undo', 'redoSelection', 'redo',
        ]],
        ['depth counts an empty selection base and not a replaced top', ['😀'], {minDepth: 2}, false, [
            select(1, 2), 'undoSelection',
            ...Array.from({length: 21}, (_, i) => append(i)),
            edit(1021, 'input.type', change(23, 23, '\ude00')),
            edit(1022, 'input.paste', change(24, 24, '\ud83d')),
            'undo', 'undo', 'undo', 'undo', 'undo', 'undoSelection', 'redo',
        ]],
        ['depth reapplied after restore prunes both replay targets', ['😀'], {minDepth: 35}, false, [
            ...Array.from({length: 42}, (_, i) => append(i)),
            {restore: {minDepth: 0}},
            ...Array(21).fill('undo'), 'redo', 'undo', 'redo', 'redo', 'redo',
        ]],
    ];
    for (const [name, doc, config, exact, ops] of cases) {
        const calls = [];
        const extensions = ({customJoin, ...options}) => [history({...options, ...(customJoin ? {
            joinToEvent(tr, adjacent) {
                const {changes} = tr, event = tr.annotation(Transaction.userEvent);
                const groups = [];
                changes.iterChangedRanges((from, to, start, end) => groups.push([[from, to], [start, end]]));
                assert.throws(() => changes.mapPos(changes.length + 1, 1), RangeError);
                calls.push({event, time: tr.annotation(Transaction.time), isolation: tr.annotation(isolateHistory) ?? null,
                    adjacent, length: changes.length, end: changes.mapPos(changes.length, 1), groups,
                    changes: JSON.stringify(changes.toJSON())});
                return event === 'input.type.allow' || (event !== 'input.type.veto' && event !== 'input.type.compose' && adjacent);
            },
        } : {})}), EditorState.lineSeparator.of('|')];
        let state = EditorState.create({doc: Text.of(doc), selection: EditorSelection.cursor(1), extensions: extensions(config)});
        const steps = ops.map(op => {
            let replay = null;
            if (typeof op === 'string') {
                assert.equal(commands[op]({state, dispatch(tr) {
                    replay = JSON.stringify(tr.changes.toJSON());
                    state = tr.state;
                }}), replay !== null);
            } else if (op.restore) {
                const doc = state.doc, saved = JSON.parse(JSON.stringify(state.toJSON(fields)));
                state = EditorState.fromJSON(saved, {extensions: extensions(op.restore)}, fields);
                assert.ok(state.doc.eq(doc));
                assert.equal(JSON.stringify(state.toJSON(fields)), JSON.stringify(saved));
            } else {
                const changes = ChangeSet.of((op.changes ?? []).map(({from, to, lines}) =>
                    ({from, to, insert: Text.of(lines.map(line => String.fromCharCode(...line)))})), state.doc.length);
                const annotations = [Transaction.time.of(op.time), Transaction.addToHistory.of(op.record ?? true)];
                if (op.isolation) annotations.push(isolateHistory.of(op.isolation));
                state = state.update({changes, userEvent: op.event, annotations,
                    selection: op.selection && EditorSelection.single(...op.selection)}).state;
            }
            const field = state.toJSON(fields).history;
            return {op, calls: calls.splice(0), replay, doc: state.doc.toJSON().map(units),
                selection: state.selection.toJSON(), depth: [undoDepth(state), redoDepth(state)],
                canSelect: [canUndoSelection(state), canRedoSelection(state)],
                branches: [field.done.length, field.undone.length], history: exact ? JSON.stringify(field) : undefined};
        });
        console.log(JSON.stringify({name, doc: doc.map(units), config, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
