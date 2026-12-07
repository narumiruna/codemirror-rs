// node crates/history/tests/fixtures/history_utf16_persistence.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'history-utf16-persistence.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {history, historyField, undo, redo, undoSelection, redoSelection,
        undoDepth, redoDepth, canUndoSelection, canRedoSelection, isolateHistory} =
        await load('@codemirror/commands');
    const commands = {undo, redo, undoSelection, redoSelection};
    const fields = {history: historyField};
    const snapshot = state => ({lines: state.doc.toJSON(), selection: state.selection.toJSON(),
        depth: [undoDepth(state), redoDepth(state)], canSelect: [canUndoSelection(state), canRedoSelection(state)]});
    const selection = (...spans) => ({ranges: spans.map(([anchor, head = anchor]) => ({anchor, head})),
        main: spans.length - 1});
    const at = anchor => selection([anchor]);
    const edit = (from, to, insert, anchor) => ({changes: [{from, to, insert}], selection: at(anchor)});

    const remote = (from, to, insert = ['']) => ({changes: [{from, to, insert}], record: false});

    function scenario({name, lines, raw, separator = '|', start, prepare, replay, deferred, continueWith}) {
        const extensions = [history(), EditorState.lineSeparator.of(separator), EditorState.allowMultipleSelections.of(true)];
        let state = EditorState.create({doc: raw ?? Text.of(lines), selection: EditorSelection.fromJSON(start), extensions});
        const wire = () => JSON.parse(JSON.stringify(state.toJSON(fields)));
        const checkpoints = deferred ? [] : undefined;
        const run = command => {
            let changes = null, proposed = null;
            const handled = commands[command]({state, dispatch(tr) {
                changes = tr.changes.toJSON();
                proposed = tr.selection.toJSON();
                state = tr.state;
            }});
            return {command, handled, changes, proposed, ...snapshot(state),
                history: deferred ? wire().history : undefined};
        };
        const update = (step, i) => {
            state = state.update({
                changes: step.changes?.map(({from, to, insert}) => ({from, to,
                    insert: typeof insert === 'string' ? insert : Text.of(insert)})),
                selection: step.selection && EditorSelection.fromJSON(step.selection),
                annotations: [isolateHistory.of('full'), Transaction.time.of(1000 + i),
                    Transaction.addToHistory.of(step.record !== false)],
            }).state;
        };
        for (const [i, step] of prepare.entries()) {
            if (step.command) {
                assert.ok(run(step.command).handled);
                continue;
            }
            update(step, i);
            if (deferred && step.record === false) checkpoints.push({step: i, history: wire().history});
        }
        const saved = snapshot(state);
        const savedState = state;
        const persisted = wire();
        const live = replay.map(run);
        state = EditorState.fromJSON(persisted, {extensions}, fields);
        assert.deepEqual(snapshot(state), saved);
        assert.deepEqual(wire(), persisted);
        const restored = replay.map(run);
        assert.deepEqual(restored, live);
        let continued;
        if (continueWith) {
            const play = () => continueWith.map((step, i) => {
                if (typeof step === 'string') return run(step);
                update(step, 2000 + i);
                return {...snapshot(state), history: wire().history};
            });
            state = savedState;
            const afterUpdates = play();
            state = EditorState.fromJSON(persisted, {extensions}, fields);
            continued = play();
            assert.deepEqual(continued, afterUpdates);
        }
        console.log(JSON.stringify({name, lines, raw, separator, start, prepare, deferred, checkpoints, saved, persisted,
            restored, continueWith, continued}));
    }

    scenario({name: 'marker-only change', lines: ['a\nb', 'c'], start: at(2),
        prepare: [edit(0, 3, ['a', 'b'], 3)], replay: ['undo', 'redo', 'undo']});
    scenario({name: 'Unicode, both branches and saved selections', lines: ['😀a\nb', 'z', 'q'],
        start: selection([5, 2], [8]),
        prepare: [
            {selection: selection([5, 2], [9])},
            edit(0, 5, ['😀a', 'b'], 5),
            {selection: at(7)},
            edit(8, 9, ['é'], 9),
            edit(8, 9, ['y\r', 'Z'], 10),
            {command: 'undo'},
            {selection: selection([2], [9, 4])},
            {command: 'undoSelection'},
            {selection: at(4)},
        ],
        replay: ['redoSelection', 'undoSelection', 'redo', 'undo', 'undo', 'undo', 'undoSelection',
            'redoSelection', 'redo', 'redo', 'redo', 'redo']});
    scenario({name: 'selection-only branches', lines: ['😀é\r\na', 'b'], start: at(2),
        prepare: [{selection: at(7)}, {command: 'undoSelection'}],
        replay: ['undo', 'redo', 'redoSelection', 'undoSelection']});

    // Pass strings to the pinned parser when the native fixture keeps raw CRLF.
    // Explicit line arrays are used only where CR and LF are actual content.
    scenario({name: 'raw CRLF in both branches', raw: '😀é\r\n猫\r\nβ\r\n🦀', separator: '\r\n',
        start: selection([4, 2], [8]), prepare: [
            {selection: selection([5, 3], [10])},
            edit(4, 7, 'λ\r\n界', 7),
            edit(4, 7, '🦊\r\nη', 8),
            {command: 'undo'},
        ], replay: ['redo', 'undo', 'undo', 'redo', 'redo']});
    scenario({name: 'content CR next to a stored LF', raw: 'a😀\r\né\r\nz', separator: '\r\n', start: at(4),
        prepare: [edit(4, 5, ['α\n🦀\r', 'Ω'], 9), {selection: at(10)}, {command: 'undo'}],
        replay: ['redo', 'undo', 'redo']});

    // The removed text (one supplementary scalar or four ASCII scalars) has
    // the same byte width but different UTF-16 widths. Neither survives save.
    for (const removed of ['🐙', 'abcd']) {
        const end = 8 + removed.length;
        scenario({name: `deferred mapping removed ${removed}`, lines: ['😀a\nb', removed, 'z'],
            start: selection([5, 2]), deferred: true,
            prepare: [
                edit(0, 5, ['😀a', 'b'], 5),
                edit(end - 1, end, ['x'], end),
                edit(end - 1, end, ['y\nY', 'Z\r'], end + 2),
                {command: 'undo'},
                remote(6, 6 + removed.length),
            ],
            replay: ['redo', 'undo', 'undo', 'undo', 'redo', 'redo', 'redo']});

        // Both branches have older events. Compare each mapping, then compare
        // the whole wire after each replay moves it down one branch.
        scenario({name: `repeated maps with ${removed}`, lines: ['😀a\nb', removed, 'z'],
            start: selection([5, 2]), deferred: true,
            prepare: [
                edit(0, 5, ['😀a', 'b'], 5),
                edit(end - 1, end, ['x'], end),
                edit(end - 1, end, ['y\nY', 'Z\r'], end + 2),
                edit(end + 5, end + 5, ['é'], end + 6),
                {command: 'undo'}, {command: 'undo'},
                remote(6, 6 + removed.length), remote(2, 2, ['🦀', 'q\nQ']), remote(2, 5),
            ],
            replay: ['redo', 'redo', 'undo', 'undo', 'undo', 'undo', 'undo', 'redo', 'redo', 'redo', 'redo'],
            continueWith: [remote(2, 5, ['Ω', 'q\nQ', 'R\r']), remote(0, 2, ['🌱']), 'redo', 'undo',
                edit(0, 0, ['B\r', 'Q\nQ'], 3), 'undo', 'undo', 'undo', 'undo', 'redo', 'redo']});
    }

    // A byte save has no removed text to recover for either of these maps.
    scenario({name: 'two insertion-only branch maps', lines: ['a😀bz'], start: at(1), deferred: true,
        prepare: [edit(0, 1, ['A'], 1), edit(4, 5, ['Z'], 5), {command: 'undo'},
            {changes: [{from: 0, to: 0, insert: ['λ']}, {from: 3, to: 3, insert: ['🦀']}], record: false}],
        replay: ['redo', 'undo', 'undo', 'redo', 'redo']});

    scenario({name: 'maps pass through a dropped top event', lines: ['A', '🐙', 'z'],
        start: at(0), deferred: true,
        prepare: [edit(0, 1, ['ä'], 1), edit(5, 6, ['x'], 6), edit(6, 6, ['🦀'], 8),
            {selection: at(6)}, remote(2, 4), remote(4, 6)],
        replay: ['undoSelection', 'redoSelection', 'undo', 'undo', 'undo', 'redo', 'redo']});

    scenario({name: 'new unrecorded edit drops the restored top event', lines: ['A', '🐙', 'z'],
        start: at(0), deferred: true,
        prepare: [edit(0, 1, ['ä'], 1), edit(6, 6, ['🦀'], 8), {selection: at(5)}, remote(2, 4)],
        replay: ['undo', 'undo', 'redo', 'redo'],
        continueWith: [remote(4, 6), 'undoSelection', 'undo', 'redo']});

    scenario({name: 'mapped raw CRLF with unequal replacement widths', raw: '😀\r\n🐙\r\nz', separator: '\r\n',
        start: at(3), deferred: true,
        prepare: [edit(6, 7, 'é', 7), edit(6, 7, 'x', 7), edit(6, 7, 'y', 7), {command: 'undo'},
            remote(2, 6, '\r\n🦀\r\nλ\r\n')],
        replay: ['undo', 'undo', 'redo', 'redo', 'redo'],
        continueWith: [remote(3, 5, ['Ω']), 'redo', 'undo', edit(0, 0, ['Å\r', 'w\nu'], 4),
            'undo', 'undo', 'undo', 'undo', 'redo', 'redo']});

    scenario({name: 'nested maps and a mapped base selection', lines: ['A', 'abcd', 'É', 'z'],
        start: at(4), deferred: true,
        prepare: [{selection: at(2)}, edit(0, 1, ['Ω'], 1), remote(2, 6),
            edit(3, 4, ['界'], 4), edit(6, 6, ['🦀'], 8), remote(3, 4, ['🎈'])],
        replay: ['undo', 'undo', 'undo', 'undoSelection', 'redoSelection', 'redo', 'redo', 'redo']});

    // Keep the raw history payload nested as a string so the fixture file
    // itself is readable by Rust's Unicode-scalar JSON parser.
    const loneSurrogate = EditorState.create({doc: Text.of(['\ud800']), extensions: history()});
    const edited = loneSurrogate.update({changes: {from: 0, to: 1, insert: 'X'}}).state;
    const historyJson = JSON.stringify(edited.toJSON(fields).history);
    assert.ok(historyJson.includes('\\ud800'));
    console.log(JSON.stringify({name: 'lone surrogate in a history payload', unsupported: 'surrogate', historyJson}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
