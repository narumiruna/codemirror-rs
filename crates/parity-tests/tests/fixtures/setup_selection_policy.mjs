// node crates/parity-tests/tests/fixtures/setup_selection_policy.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-setup-selection.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, EditorSelection} = await load('@codemirror/state');
    const {basicSetup, minimalSetup} = await load('codemirror');
    const selection = EditorSelection.create([
        EditorSelection.cursor(0), EditorSelection.range(3, 1),
    ], 1);
    for (const [preset, setup] of [['bare', []], ['minimal', minimalSetup], ['basic', basicSetup]]) {
        for (const explicit of [false, true]) {
            const state = EditorState.create({doc: 'abc', extensions: [
                setup, explicit ? EditorState.allowMultipleSelections.of(true) : [],
            ]});
            const next = state.update({selection}).state;
            console.log(JSON.stringify({preset, explicit,
                multiple: next.facet(EditorState.allowMultipleSelections), selection: next.selection.toJSON(),
            }));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
