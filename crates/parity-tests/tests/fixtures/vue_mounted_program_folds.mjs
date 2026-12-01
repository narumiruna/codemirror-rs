// node crates/parity-tests/tests/fixtures/vue_mounted_program_folds.mjs ARCHIVES SCRATCH
// To disable downloads, set PATH to a directory with tar and gzip but no curl.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    {name: 'TypeScript block beats the earlier HTML opener',
        source: '<template>🦀</template>\r\n<script\r\n  lang="ts">function name(): string {\r\n  return "é"\r\n}\r\n</script>',
        joinAfter: '<script'},
    {name: 'JavaScript block beats the earlier HTML opener',
        source: '<script\n  type="module">function name() {\n  return "é"\n}\n</script>'},
    {name: 'CSS rule beats the earlier HTML opener',
        source: '<style\n  scoped>.card {\n  color: red;\n}\n</style>'},
    {name: 'configured raw script uses its JSON fold', configured: true,
        source: '<script\n  type="application/json">{\n  "name": "é"\n}\n</script>'},
    {name: 'configured ordinary body uses its JSON fold', configured: true,
        source: '<data\n  lang="json">{\n  "name": "é"\n}\n</data>'},
    {name: 'a same-line CSS opener wins over the mounted fold',
        source: '<style>.card {\n  color: red;\n}\n</style>'},
    {name: 'the HTML fold is available if the mounted program has no fold',
        source: '<script\n  type="module">const first = 1;\nconst second = 2;\n</script>'},
];

assert.equal(process.argv.length, 4, 'usage: node vue_mounted_program_folds.mjs ARCHIVES SCRATCH');
const root = mkdtempSync(join(resolve(process.argv[3]), 'vue-mounted-program-pins.'));
try {
    const {load, installed, pins} = pinnedModules(resolve(process.argv[2]), root);
    const exports = await load('@codemirror/lang-vue');
    const {vue, vueLanguage} = exports;
    const {html} = await load('@codemirror/lang-html');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {EditorState} = await load('@codemirror/state');
    const {foldable, syntaxTree} = await load('@codemirror/language');
    assert.deepEqual(Object.keys(exports), ['vue', 'vueLanguage']);
    const stock = vue();
    assert.equal(stock.language, vueLanguage);
    const configuredVue = vue({base: html({nestedLanguages: [
        {tag: 'script', attrs: attrs => attrs.type === 'application/json', parser: jsonLanguage.parser},
        {tag: 'data', attrs: attrs => attrs.lang === 'json', parser: jsonLanguage.parser},
    ]})});
    assert.throws(() => vue({base: configuredVue}), RangeError);
    const create = (doc, configured) => EditorState.create({doc, extensions: configured ? configuredVue : stock});

    function folds(state, source) {
        const {byteAt, units} = projectedOffsets(source);
        assert.equal(syntaxTree(state).length, units);
        return Array.from({length: state.doc.lines}, (_, i) => {
            const {from, to} = state.doc.line(i + 1);
            const fold = foldable(state, from, to);
            return fold ? [byteAt(fold.from), byteAt(fold.to)] : null;
        });
    }

    console.log(JSON.stringify({capture: '@codemirror/lang-vue mounted program folds (UTF-8 byte ranges)',
        pins: [...installed.keys()].sort().map(name => {
            const {version, integrity} = pins.get(name);
            return [name, version, integrity];
        })}));
    for (const {name, source, configured = false, joinAfter} of cases) {
        const state = create(source, configured);
        const before = folds(state, source);
        let edit;
        if (joinAfter) {
            const doc = state.doc.toString();
            const from = doc.indexOf(joinAfter) + joinAfter.length;
            const to = from + 1;
            assert.equal(doc[from], '\n');
            const {byteAt} = projectedOffsets(source);
            const bytes = Buffer.from(source);
            const start = byteAt(from), end = byteAt(to);
            const removed = bytes.subarray(start, end).toString();
            assert.equal(removed, '\r\n');
            const insert = ' ';
            const updated = Buffer.concat([bytes.subarray(0, start), Buffer.from(insert), bytes.subarray(end)]).toString();
            const changed = state.update({changes: {from, to, insert}}).state;
            assert.equal(changed.doc.toString(), updated.replaceAll('\r\n', '\n'));
            const after = folds(changed, updated);
            assert.deepEqual(after, folds(create(updated, configured), updated));
            const restored = changed.update({changes: {from, to: from + insert.length, insert: removed}}).state;
            assert.equal(restored.doc.toString(), doc);
            assert.deepEqual(folds(restored, source), before);
            edit = {from: start, to: end, insert, after};
        }
        console.log(JSON.stringify({name, source, configured, before, edit}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
