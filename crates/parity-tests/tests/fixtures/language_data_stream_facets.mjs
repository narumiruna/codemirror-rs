// node crates/parity-tests/tests/fixtures/language_data_stream_facets.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'language-data-stream-facets-'));
const path = process.env.PATH;
try {
    symlinkSync('/usr/bin/tar', join(root, 'tar'));
    symlinkSync('/usr/bin/gzip', join(root, 'gzip'));
    process.env.PATH = root; // No download fallback.
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {LanguageDescription, syntaxTree} = await load('@codemirror/language');
    const {Compartment, EditorState, Prec} = await load('@codemirror/state');
    const supports = await Promise.all(['Clojure', 'edn', 'ClojureScript'].map(name =>
        LanguageDescription.matchLanguageName(languages, name, false).load()));
    const [clojure, edn] = supports.map(support => support.language.data);
    assert.notEqual(clojure, edn);
    const configure = (facet, line, brackets) => facet.of({
        commentTokens: {line},
        ...(brackets === undefined ? {} : {closeBrackets: {brackets}}),
    });
    const language = new Compartment(), config = new Compartment();
    const stock = EditorState.create({doc: '(🦀)\n', extensions: supports[2]});
    const row = state => state.facet(EditorState.languageData)[0](state, 0, 1).at(-1);
    const selected = stock.update({selection: {anchor: 3}}).state;
    const edited = selected.update({changes: {from: 3, insert: 'x'}}).state;
    console.log(JSON.stringify({stage: 'stock identity', stable: [
        row(stock) === row(selected), row(stock) === row(edited),
    ]}));
    const observe = (stage, state) => {
        const positions = [0, state.doc.line(1).to, state.doc.length];
        const probes = positions.flatMap(pos => [-1, 1].map(side => ({
            comments: state.languageDataAt('commentTokens', pos, side).map(tokens => tokens.line),
            brackets: state.languageDataAt('closeBrackets', pos, side).map(config => config.brackets),
        })));
        console.log(JSON.stringify({stage, probes}));
    };
    const state = EditorState.create({doc: '(🦀)\n', extensions: [
        language.of(supports[0]),
        config.of([configure(clojure, ';regular', ['(']), Prec.high(configure(clojure, ';high', []))]),
        configure(edn, ';edn', ['[']),
    ]});
    observe('configured Clojure', state);
    const configured = state.update({effects: config.reconfigure(configure(clojure, ';reconfigured'))}).state;
    assert.equal(syntaxTree(state), syntaxTree(configured));
    observe('reconfigure data only', configured);
    const switched = configured.update({effects: language.reconfigure(supports[1]),
        changes: {from: 3, insert: 'λ'}}).state;
    observe('switch to edn with edit', switched);
    const detached = switched.update({effects: language.reconfigure([])}).state;
    observe('detach', detached);
    observe('retained Clojure', state);
} finally {
    process.env.PATH = path;
    rmSync(root, {recursive: true, force: true});
}
