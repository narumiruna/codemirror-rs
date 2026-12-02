// node crates/history/tests/fixtures/history_utf16_mapped_sections.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'history-utf16-mapped-sections.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {history, historyField, undo, redo} = await load('@codemirror/commands');
    const fields = {history: historyField};
    const doc = '😀x';
    const selection = {ranges: [{anchor: 0, head: 0}], main: 0};
    const event = (changes, mapped) => ({changes, startSelection: selection, selectionsAfter: [], mapped});
    // The earlier event still sees three UTF-16 units that the deferred map removes.
    const events = [event([2, 3, [1, 'y']]), event([2, [1, 'z']], [2, -1, 3, 0, 1, -1])];
    for (const [side, replay] of [['done', undo], ['undone', redo]]) {
        const wire = {done: [], undone: [], [side]: events};
        let state = EditorState.fromJSON({doc, selection, history: wire}, {extensions: history()}, fields);
        const save = () => JSON.parse(JSON.stringify(state.toJSON(fields).history));
        assert.deepEqual(save(), JSON.parse(JSON.stringify(wire)));
        const steps = [];
        for (let i = 0; i < 2; i++) {
            assert(replay({state, dispatch(tr) { state = tr.state; }}));
            steps.push({doc: state.doc.toString(), selection: state.selection.toJSON(), history: save()});
        }
        console.log(JSON.stringify({side, doc, wire, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
