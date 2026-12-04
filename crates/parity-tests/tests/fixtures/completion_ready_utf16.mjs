// node completion_ready_utf16.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'snippet-rank.'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version, tarball} of pins.values()) {
        const file = tarball?.split('/').at(-1) ?? `${name.split('/').at(-1)}-${version}.tgz`;
        assert(existsSync(join(archives, name.replace('/', '__'), file)));
    }
    const {EditorState} = await load('@codemirror/state');
    await load('@codemirror/autocomplete');
    const dir = join(scratch, 'node_modules', '@codemirror', 'autocomplete', 'dist');
    const module = readFileSync(join(dir, 'index.js'), 'utf8');
    assert(module.includes('function sortOptions(active, state)'));
    const exposed = join(dir, 'ranking.mjs');
    writeFileSync(exposed, `${module}\nexport { ActiveResult, setActiveEffect, sortOptions };\n`);
    const {snippet, sortOptions, autocompletion, currentCompletions, selectedCompletionIndex,
        setSelectedCompletion, ActiveResult, setActiveEffect} = await import(pathToFileURL(exposed));
    const shared = snippet('${1:foo}${0}');
    const distinct = snippet('${1:foo}${0}');
    const options = [
        {label: 'foo', id: 'text'},
        {label: 'foo', id: 'shared', apply: shared},
        {label: 'foo', id: 'shared-with-info', apply: shared, info: 'detail'},
        {label: 'foo', id: 'distinct', apply: distinct},
        {label: 'foo', id: 'another-text', apply: 'foo'},
        {label: 'foo', id: 'empty-text', apply: ''},
    ];
    const state = EditorState.create({doc: 'fo'});
    for (const filter of [false, true]) {
        const result = sortOptions([{hasResult: () => true, result: {options, filter}, from: 0, to: 2, source: {}}], state);
        console.log(JSON.stringify({filter, labels: result.map(option => option.completion.id)}));
    }
    const source = () => null;
    const result = {from: 0, filter: false, options: [{label: 'a'}, {label: 'b'}, {label: 'c'}]};
    let active = EditorState.create({extensions: autocompletion({override: [source]})});
    const effects = [
        [setSelectedCompletion(0)],
        [setActiveEffect.of([new ActiveResult(source, true, 0, result, 0, 0)])],
        [setSelectedCompletion(2), setSelectedCompletion(1)],
        [setSelectedCompletion(9)],
        [setSelectedCompletion(-1)],
        [],
        [setSelectedCompletion(2)],
    ];
    const selectionTrace = effects.map(events => {
        active = active.update({effects: events}).state;
        return [currentCompletions(active).map(item => item.label), selectedCompletionIndex(active)];
    });
    console.log(JSON.stringify({selectionTrace}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
