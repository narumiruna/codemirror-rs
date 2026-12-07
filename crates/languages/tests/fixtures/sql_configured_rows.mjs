// node crates/languages/tests/fixtures/sql_configured_rows.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'sql-configured-rows-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {PostgreSQL} = await load('@codemirror/lang-sql');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {NodeProp} = await load('@lezer/common');
    const {defineLanguageFacet, languageDataProp, foldNodeProp, foldable, ensureSyntaxTree} = await load('@codemirror/language');
    const stock = PostgreSQL.language, marker = new NodeProp();
    const other = defineLanguageFacet(), slot = new Compartment();
    const marked = PostgreSQL.configureLanguage({props: [
        marker.add({Keyword: 'word', Statement: 'statement'}),
        languageDataProp.add(t => t.isTop ? other : undefined),
        foldNodeProp.add({Statement: n => ({from: n.from + 1, to: n.to})}),
    ]});
    const rootless = marked.configureLanguage({props: [languageDataProp.add(t => t.isTop ? null : undefined)]});
    const source = "SELECT '😀',\n  (1);";
    let state = EditorState.create({doc: source, extensions: [slot.of(stock),
        stock.data.of({scope: 'sql'}), other.of({scope: 'custom'})]});
    const out = {source};
    for (const [key, language] of [['stock', stock], ['marked', marked.language], ['removed', rootless.language], ['restored', stock]]) {
        state = state.update({effects: slot.reconfigure(language)}).state;
        assert.equal(language.data, stock.data);
        const tree = ensureSyntaxTree(state, state.doc.length, Infinity);
        const types = language.parser.nodeSet.types.map((type, i) => [i, type.name,
            type === stock.parser.nodeSet.types[i], type.prop(marker) ?? null]);
        const nodes = [];
        tree.iterate({enter(n) {nodes.push([n.type.id, n.from, n.to, n.type.prop(marker) ?? null]);}});
        const fold = foldable(state, 0, state.doc.line(1).to);
        out[key] = {types, nodes, fold: fold && [fold.from, fold.to], scope: state.languageDataAt('scope', 8)};
    }
    const sparse = "HEAD SE[ignore]LECT 'a[gap]😀' FROM t; TAIL";
    const selected = [[5, sparse.indexOf('[')], [sparse.indexOf(']') + 1, sparse.lastIndexOf('[')],
        [sparse.lastIndexOf(']') + 1, sparse.indexOf(' TAIL')]];
    const ranges = selected.map(([from, to]) => ({from, to}));
    const nodes = [];
    marked.language.parser.parse(sparse, undefined, ranges).iterate({
        enter(n) {nodes.push([n.type.id, n.from, n.to, n.type.prop(marker) ?? null]);},
    });
    out.mount = {source: sparse, selected, nodes};
    console.log(JSON.stringify(out));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
