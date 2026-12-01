// node setup_history.mjs <archive-root> > setup_history.jsonl
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-setup-history.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Transaction} = await load('@codemirror/state');
    const {history, redo, redoDepth, undo, undoDepth} = await load('@codemirror/commands');
    const {basicSetup, minimalSetup} = await load('codemirror');
    for (const [preset, extensions] of [['basic', basicSetup], ['minimal', minimalSetup]]) {
        for (const [mode, times, checkpoints, depth, delay] of [
            ['populated', Array.from({length: 122}, (_, i) => i * 500), [99, 100, 120, 121, 122], null, null],
            ['adjacent', [0, 499, 999, 1498], [1, 2, 3, 4], null, null],
            ['custom', Array.from({length: 24}, (_, i) => i * 10), [1, 2, 21, 22, 23, 24], 2, 10],
        ]) {
            const view = {
                state: EditorState.create({doc: '', extensions: [extensions,
                    ...(depth === null ? [] : [history({minDepth: depth, newGroupDelay: delay})])]}),
                dispatch(tr) { view.state = tr.state; },
            };
            const historySteps = [], replay = [];
            for (const [i, time] of times.entries()) {
                const from = view.state.doc.length;
                view.dispatch(view.state.update({changes: {from, insert: 'x'}, selection: {anchor: from + 1},
                    userEvent: 'input.type', annotations: Transaction.time.of(time)}));
                if (checkpoints.includes(i + 1)) historySteps.push([i + 1, undoDepth(view.state)]);
            }
            for (const [action, command] of [['undo', undo], ['undo', undo], ['redo', redo], ['redo', redo]]) {
                const accepted = command(view);
                replay.push([action, accepted, view.state.doc.length, view.state.selection.main.head, undoDepth(view.state), redoDepth(view.state)]);
            }
            console.log(JSON.stringify({preset, mode, depth, delay, times, historySteps, replay}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
