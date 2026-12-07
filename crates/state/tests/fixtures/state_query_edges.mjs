// node crates/state/tests/fixtures/state_query_edges.mjs target/cm-reference/archives
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'state-query-edges-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {ChangeSet, EditorSelection, EditorState} = await load('@codemirror/state');
    const selection = EditorSelection.single(3, 1), mappings = [];
    for (const wire of [[], [1], [1, 1], [[0, 'x']]]) {
        const changes = ChangeSet.fromJSON(wire);
        let mapped;
        try { mapped = selection.map(changes).toJSON(); }
        catch (e) { if (!(e instanceof RangeError)) throw e; mapped = null; }
        mappings.push([wire, mapped]);
    }
    const calls = [], state = EditorState.create({doc: 'a', extensions: EditorState.languageData.of((s, at, side) => {
        calls.push([at, side]);
        return [{wordChars: at === 2 ? '' : '😀-'}, {wordChars: '.'}];
    })});
    const classes = [0, 2, 3].map(at => ['-', '.', '\ud83d', '\ude00', ' '].map(state.charCategorizer(at)));
    console.log(JSON.stringify({mappings, calls, classes}));
} finally { rmSync(root, {recursive: true, force: true}); }
