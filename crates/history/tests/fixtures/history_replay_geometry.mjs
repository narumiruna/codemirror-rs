// node crates/history/tests/fixtures/history_replay_geometry.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'history-replay-geometry.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {EditorState, Transaction} = await load('@codemirror/state');
    const {history, undo, redo, undoDepth, redoDepth, canUndoSelection, canRedoSelection} =
        await load('@codemirror/commands');

    const cases = [
        ['same text, nonempty replacement', 'a', [[[0, 1, 'x']], [[0, 1, 'a']]]],
        ['one same-text span and one changed span', 'a-b', [[[0, 1, 'x'], [2, 3, 'y']], [[0, 1, 'a']]]],
        ['empty change after insertion and deletion', 'a', [[[0, 0, 'x']], [[0, 1, '']]]],
    ];
    for (const [name, doc, edits] of cases) {
        let state = EditorState.create({doc, extensions: history()});
        const snapshot = () => ({doc: state.doc.toString(), selection: state.selection.toJSON(),
            depth: [undoDepth(state), redoDepth(state)],
            canSelect: [canUndoSelection(state), canRedoSelection(state)]});
        for (const [i, edit] of edits.entries()) {
            state = state.update({changes: edit.map(([from, to, insert]) => ({from, to, insert})),
                selection: {anchor: 1}, userEvent: 'input.type', annotations: Transaction.time.of(1000 + i)}).state;
        }
        const grouped = snapshot();
        const replay = [undo, redo, undo, redo].map(command => {
            let changes = null;
            const handled = command({state, dispatch(tr) {
                if (!tr.changes.empty) changes = tr.changes.toJSON();
                state = tr.state;
            }});
            return {handled, changes, ...snapshot()};
        });
        console.log(JSON.stringify({name, doc, edits, grouped, replay}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
