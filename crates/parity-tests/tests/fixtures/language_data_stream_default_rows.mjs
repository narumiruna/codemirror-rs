// node crates/parity-tests/tests/fixtures/language_data_stream_default_rows.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'language-data-stream-default-rows-'));
const path = process.env.PATH;
try {
    symlinkSync('/usr/bin/tar', join(root, 'tar'));
    symlinkSync('/usr/bin/gzip', join(root, 'gzip'));
    process.env.PATH = root; // No download fallback.
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {StreamLanguage, syntaxTree} = await load('@codemirror/language');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const rowsAt = (state, at, side) => state.facet(EditorState.languageData)
        .flatMap(provider => provider(state, at, side));
    const records = await Promise.all(languages.map(async d => {
        const support = await d.load();
        if (!(support.language instanceof StreamLanguage)) return null;
        const state = EditorState.create({doc: 'x\n', extensions: support});
        const rows = state.facet(support.language.data);
        assert.ok(rows.length <= 1, d.name);
        assert.deepEqual(rowsAt(state, 0, 1), rows, d.name);
        return [d.name, rows.length];
    }));
    const streams = records.filter(Boolean);
    console.log(JSON.stringify({streams: streams.length, withoutDefault: streams
        .filter(([, count]) => count === 0).map(([name]) => name)}));

    const http = await languages.find(d => d.name === 'HTTP').load();
    const language = new Compartment(), config = new Compartment();
    const initial = EditorState.create({doc: 'x\n', extensions: [language.of(http), config.of([])]});
    const empty = initial.update({effects: config.reconfigure(http.language.data.of({}))}).state;
    const configured = empty.update({effects: config.reconfigure(http.language.data.of({test: 'custom'}))}).state;
    for (const state of [empty, configured]) assert.equal(syntaxTree(state), syntaxTree(initial));
    const edited = configured.update({changes: {from: 0, to: 1, insert: 'y'}}).state;
    const unconfigured = edited.update({effects: config.reconfigure([])}).state;
    const detached = configured.update({effects: language.reconfigure([])}).state;
    for (const [stage, state] of Object.entries({initial, empty, configured, edited, unconfigured, detached})) {
        const probes = [0, state.doc.length].flatMap(at => [-1, 1].map(side =>
            rowsAt(state, at, side).map(row => row.test ?? null)));
        console.log(JSON.stringify({stage, probes}));
    }
} finally {
    process.env.PATH = path;
    rmSync(root, {recursive: true, force: true});
}
