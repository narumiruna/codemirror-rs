// node crates/parity-tests/tests/fixtures/language_data_catalog_selection.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'language-data-catalog-selection-')));
try {
    const modules = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState} = await modules.load('@codemirror/state');
    const {ensureSyntaxTree, LanguageDescription, syntaxTree} = await modules.load('@codemirror/language');
    const {languages} = await modules.load('@codemirror/language-data');
    const {markdown} = await modules.load('@codemirror/lang-markdown');
    const {wastLanguage} = await modules.load('@codemirror/lang-wast');
    modules.install('@codemirror/lang-java');
    const byName = name => LanguageDescription.matchLanguageName(languages, name, false);
    const java = byName('Java'), js = byName('JavaScript');

    const requests = new Map();
    for (const description of languages) {
        const load = description.load.bind(description);
        description.load = () => {
            const attempt = load();
            if (!requests.has(description)) requests.set(description, []);
            requests.get(description).push(attempt);
            return attempt;
        };
    }
    const source = [
        '# 😀', '',
        '```[JaVaScRiPt]\t meta', 'value;', '```', '',
        '```JAVASCRIPT', 'const name = "λ";', '```', '',
        '```jS', 'const other = "文";', '```', '',
        '```json5', '(module $excluded)', '```', '',
        '```', '(module $bare)', '```', '',
    ].join('\r\n');
    const orders = [[js, java], [java, js]];
    const cases = orders.map(catalog => {
        const extensions = markdown({codeLanguages: catalog, defaultCodeLanguage: wastLanguage});
        const cold = EditorState.create({doc: source, extensions});
        const pending = languages.filter(d => requests.has(d) && !d.support).map(d => d.name);
        return {order: catalog.map(d => d.name), extensions, cold, pending, original: syntaxTree(cold)};
    });
    assert.deepEqual(cases.map(c => c.pending), [['JavaScript'], ['Java', 'JavaScript']]);
    assert.equal(requests.get(java).length, 1);
    assert.equal(requests.get(js).length, 5);
    const jsFromFilename = LanguageDescription.matchFilename(languages, 'script.mjs');
    assert.equal(jsFromFilename, js);
    const jsAttempt = jsFromFilename.load();
    assert(requests.get(js).every(attempt => attempt === jsAttempt));
    const [jsSupport, javaSupport] = await Promise.all([jsAttempt, requests.get(java)[0]]);
    assert.equal(js.support, jsSupport);
    assert.equal(java.support, javaSupport);

    const probePositions = ['value;', 'name =', 'other =', '$excluded', '$bare']
        .map(word => cases[0].cold.doc.toString().indexOf(word) + 1);
    const probes = probePositions.map(projectedOffsets(source).byteAt);
    const parsers = [[javaSupport.language, java.name], [jsSupport.language, js.name], [wastLanguage, 'WebAssembly']];
    const atProbes = state => probePositions.map(pos =>
        parsers.find(([language]) => language.isActiveAt(state, pos, 1))?.[1] ?? null);
    const traces = cases.map(({order, extensions, cold, pending, original}) => {
        const before = atProbes(cold);
        assert.deepEqual(before, [null, null, null, 'WebAssembly', 'WebAssembly']);
        const staged = ensureSyntaxTree(cold, cold.doc.length, 1000);
        assert(staged && staged !== original);
        assert.equal(syntaxTree(cold), original);
        const published = cold.update({}).state;
        assert.equal(syntaxTree(published), staged);
        assert.equal(published.doc, cold.doc);
        assert(published.selection.eq(cold.selection));
        const after = atProbes(published);
        assert.deepEqual(after, [order[0], 'JavaScript', 'JavaScript', 'WebAssembly', 'WebAssembly']);
        assert.deepEqual(atProbes(EditorState.create({doc: source, extensions})), after);
        return {order, pending, before, after};
    });
    assert.equal(requests.size, 2);
    assert.equal(requests.get(js).length, 6);
    assert.equal(requests.get(java).length, 1);
    console.log(JSON.stringify({source, probes, cases: traces}, null, 2));
} finally {
    rmSync(root, {recursive: true, force: true});
}
