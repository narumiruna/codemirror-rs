// node crates/parity-tests/tests/fixtures/language_data_catalog_stream_fences.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'catalog-stream-fences-')));
try {
    const modules = pinnedModules(resolve(process.argv[2]), root);
    const {Compartment, EditorState, Prec} = await modules.load('@codemirror/state');
    const {ensureSyntaxTree, LanguageDescription, syntaxTree} = await modules.load('@codemirror/language');
    const {languages} = await modules.load('@codemirror/language-data');
    const {markdown} = await modules.load('@codemirror/lang-markdown');
    const names = ['Clojure', 'edn', 'HTTP'];
    const descriptions = names.map(name => LanguageDescription.matchLanguageName(languages, name, false));
    const requests = descriptions.map(description => {
        const load = description.load.bind(description), calls = [];
        description.load = () => {
            const attempt = load();
            calls.push(attempt);
            return attempt;
        };
        return calls;
    });
    const slot = new Compartment();
    const source = '# 😀\r\n\r\n> ```cLoJuRe\t example\r\n> (def x "λ")\r\n> ;; next\r\n> ```\r\n\r\n```EdN\r\n{:emoji "😀"}\r\n```\r\n\r\n```Clojure\n(+ 1 2)\n```\n\n```http\nGET / HTTP/1.1\n```\n';
    const cold = EditorState.create({doc: source, extensions: [markdown({codeLanguages: languages}), slot.of([])]});
    const original = syntaxTree(cold);
    assert.deepEqual(requests.map(calls => calls.length), [2, 1, 1]);
    assert.equal(requests[0][0], requests[0][1]);
    assert(descriptions.every(d => !d.support));
    const supports = await Promise.all(requests.map(calls => calls[0]));
    const [clojure, edn, http] = supports.map(support => support.language.data);
    assert.notEqual(clojure, edn);
    assert.equal(syntaxTree(cold), original);
    assert.deepEqual(supports.map(({language}) => language.findRegions(cold)), [[], [], []]);

    const observe = (step, state, raw = source) => {
        const {byteAt} = projectedOffsets(raw);
        const doc = state.doc.toString();
        const positions = [/\(def x+ "λ"\)/, /;; next/, /\{:emoji "😀"\}/, /\(\+ 1 2\)/, /GET \/ HTTP\/1\.1/, /example/]
            .flatMap(pattern => {
                const match = pattern.exec(doc);
                assert(match, pattern);
                return [match.index, match.index + 1, match.index + match[0].length];
            });
        positions.push(doc.indexOf('> ;; next') + 1); // Inside the excluded quote prefix.
        const probes = positions.map(at => [byteAt(at), ...[-1, 1].map(side => {
            const rows = state.facet(EditorState.languageData).flatMap(provider => provider(state, at, side));
            return [rows.length, state.languageDataAt('fenceProbe', at, side),
                state.languageDataAt('commentTokens', at, side).map(tokens => tokens.line ?? null),
                state.languageDataAt('autocomplete', at, side).filter(Array.isArray).length];
        })]);
        return {step, probes};
    };
    const staged = ensureSyntaxTree(cold, cold.doc.length, 1000);
    assert(staged && staged !== original);
    assert.equal(syntaxTree(cold), original);
    const published = cold.update({}).state;
    assert.equal(syntaxTree(published), staged);
    assert.deepEqual(supports.map(({language}) => language.findRegions(published).length), [3, 1, 1]);
    const configured = published.update({effects: slot.reconfigure([
        clojure.of({fenceProbe: 'clojure', commentTokens: {line: ';clj'}}),
        Prec.high(clojure.of({fenceProbe: 'high'})), edn.of({fenceProbe: 'edn'}),
        http.of({fenceProbe: 'http'}),
    ])}).state;
    assert.equal(syntaxTree(configured), staged);
    const editAt = configured.doc.toString().indexOf('def x') + 'def x'.length;
    const edit = configured.update({changes: {from: editAt, insert: 'x'}});
    const editedSource = projectInput(source, edit);
    const byte = projectedOffsets(source).byteAt(editAt);
    const cleared = edit.state.update({effects: slot.reconfigure([])}).state;
    assert.equal(syntaxTree(cleared), syntaxTree(edit.state));
    assert.equal(syntaxTree(published), staged);
    assert.equal(syntaxTree(cold), original);
    const warm = EditorState.create({doc: source, extensions: [markdown({codeLanguages: languages}), slot.get(configured)]});
    assert.deepEqual(observe('configured', warm), observe('configured', configured));
    assert.deepEqual(requests.map(calls => calls.length), [2, 1, 1]);

    console.log(JSON.stringify({source, change: [byte, byte, 'x']}));
    for (const row of [observe('pending', cold), observe('published', published),
        observe('configured', configured), observe('edited', edit.state, editedSource),
        observe('cleared', cleared, editedSource)]) console.log(JSON.stringify(row));
} finally {
    rmSync(root, {recursive: true, force: true});
}
