// node crates/parity-tests/tests/fixtures/language_data_catalog_markdown.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'language-data-catalog-markdown-')));
try {
    const modules = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState} = await modules.load('@codemirror/state');
    const {LanguageDescription, ensureSyntaxTree, syntaxTree} = await modules.load('@codemirror/language');
    const {languages} = await modules.load('@codemirror/language-data');
    const {markdown} = await modules.load('@codemirror/lang-markdown');
    const {jsonLanguage} = await modules.load('@codemirror/lang-json');
    const {wastLanguage} = await modules.load('@codemirror/lang-wast');
    modules.install('@codemirror/lang-cpp'); // The empty C fence starts a dynamic import.

    const requests = new Map();
    for (const description of languages) {
        const original = description.load.bind(description);
        description.load = () => {
            const attempt = original();
            if (!requests.has(description)) requests.set(description, []);
            requests.get(description).push(attempt);
            return attempt;
        };
    }
    const supported = () => languages.filter(d => d.support).map(d => d.name);
    const source = '# 😀\r\n\r\n> ```JsOn5\t meta\r\n> {"😀": 1}\r\n> ```\r\n\r\n```json\r\n{"b": 2}\r\n```\r\n\r\n```C\r\n```\r\n\r\n```unrecognized\r\n(module)\r\n```\r\n';
    const {byteAt} = projectedOffsets(source);
    const regions = state => [jsonLanguage, wastLanguage].map(language =>
        language.findRegions(state).map(({from, to}) => [byteAt(from), byteAt(to)]));
    const cold = supported();
    const extensions = markdown({codeLanguages: languages, defaultCodeLanguage: wastLanguage});
    const state = EditorState.create({doc: source, extensions});
    const originalTree = syntaxTree(state);
    const json = LanguageDescription.matchFilename(languages, 'data.json');
    const c = LanguageDescription.matchFilename(languages, 'source.c');
    const pending = languages.filter(d => requests.has(d)).map(d => d.name);
    const initial = {support: supported(), regions: regions(state)};
    assert.deepEqual(cold, []);
    assert.deepEqual(pending, ['C', 'JSON']);
    assert.deepEqual(initial.support, []);
    assert.deepEqual(initial.regions[0], []);
    const jsonRequests = requests.get(json);
    assert.equal(jsonRequests.length, 2);
    assert.equal(requests.get(c).length, 1);
    const joined = jsonRequests[0] === jsonRequests[1] && json.load() === jsonRequests[0];
    assert.ok(joined);

    const [cSupport, jsonSupport] = await Promise.all([requests.get(c)[0], jsonRequests[0]]);
    const settled = {support: supported(), regions: regions(state),
        cached: c.support === cSupport && json.support === jsonSupport && json.load() === jsonRequests[0]};
    assert.deepEqual(settled.support, pending);
    assert.deepEqual(settled.regions, initial.regions);
    assert.ok(settled.cached);
    const staged = ensureSyntaxTree(state, state.doc.length, 1000);
    assert.ok(staged && staged !== originalTree);
    assert.equal(syntaxTree(state), originalTree);
    const refreshed = state.update({}).state;
    assert.equal(syntaxTree(refreshed), staged);
    assert.equal(refreshed.doc, state.doc);
    assert.ok(refreshed.selection.eq(state.selection));
    const published = regions(refreshed);
    assert.equal(published[0].length, 2);
    assert.deepEqual(published[1], initial.regions[1]);
    const requestCount = [...requests.values()].reduce((sum, list) => sum + list.length, 0);
    assert.deepEqual(regions(EditorState.create({doc: source, extensions})), published);
    assert.equal([...requests.values()].reduce((sum, list) => sum + list.length, 0), requestCount);
    console.log(JSON.stringify({source, cold, pending, initial, joined, settled, published}, null, 2));
} finally {
    rmSync(root, {recursive: true, force: true});
}
