// node setup_package.mjs <offline npm archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'setup-package-'));
try {
    const pins = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    assert.equal(pins.pins.get('codemirror').version, '6.0.2');
    const setup = await pins.load('codemirror');
    const {EditorState} = await pins.load('@codemirror/state');
    const {EditorView, keymap} = await pins.load('@codemirror/view');
    assert.deepEqual(Object.keys(setup), ['EditorView', 'basicSetup', 'minimalSetup']);
    assert.equal(setup.EditorView, EditorView);
    const ac = await pins.load('@codemirror/autocomplete');
    const functions = new Map();
    for (const pkg of ['commands','search','language','lint','autocomplete']) {
        for (const [name, value] of Object.entries(await pins.load('@codemirror/' + pkg))) {
            if (typeof value === 'function') functions.set(value, name);
        }
    }
    for (const [i,name] of ['next','previous','nextPage','previousPage'].entries())
        functions.set(ac.completionKeymap[4 + i].run, name);
    const binding = b => [b.key, b.mac, b.win, b.linux, b.scope || 'editor', ...['run','shift','any'].map(field => {
        if (!b[field]) return null;
        assert(functions.has(b[field])); return functions.get(b[field]);
    }), !!b.preventDefault, !!b.stopPropagation];
    const named = new Map(), catalogs = {}, cases = [];
    for (const [name, recipe] of [['basic',setup.basicSetup], ['minimal',setup.minimalSetup]]) {
        const groups = EditorState.create({extensions: recipe}).facet(keymap);
        named.set(groups.at(-1), name); catalogs[name] = groups.at(-1).map(binding);
    }
    catalogs.completion = ac.completionKeymap.map(binding); named.set(ac.completionKeymap, 'completion');
    for (const order of ['','b','m','bb','mm','bm','mb','bmb','mbm','B','mB','Bm']) {
        const extensions = [...order].flatMap(c => c === 'm' ? [setup.minimalSetup] : c === 'b' ? [setup.basicSetup] :
            [setup.basicSetup,ac.autocompletion({defaultKeymap: false})]);
        const state = EditorState.create({extensions}), names = state.facet(keymap).map(g => {assert(named.has(g));return named.get(g)});
        cases.push([order, names, state.facet(EditorState.allowMultipleSelections)]);
    }
    console.log(JSON.stringify({catalogs,cases}));
} finally {
    rmSync(root,{recursive:true,force:true});
}
