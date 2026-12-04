// node crates/parity-tests/tests/fixtures/go_utf16_state.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'go-utf16-state-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const indentProbes = ['case', '\tdefault', '\u00a0}', '\ufeffcase', '\u0085}', 'case x', '}\n', '\ud800case'];
try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Do not allow the download fallback. The loader checks archive SHA-512.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {goLanguage: stock} = await load('@codemirror/lang-go');
    const {Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {NodeProp} = await load('@lezer/common');
    const {defineLanguageFacet, forceParsing, language, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const marker = new NodeProp();
    const alternate = defineLanguageFacet({probe: 'alternate default'});
    const configured = stock.configure({props: [
        languageDataProp.add(type => type.isTop ? alternate : undefined),
        marker.add(type => type.isTop ? 7 : undefined),
    ]}, 'configured Go');
    const strict = stock.configure({strict: true}, 'strict Go');
    const slot = new Compartment();
    const extensions = [EditorState.lineSeparator.of('\r\n'), slot.of(stock),
        stock.data.of({probe: 'stock entry'}), alternate.of({probe: 'alternate entry'}),
        Prec.high(stock.data.of({probe: 'stock first'}))];
    const lines = ['package p', '// \ud800😀\udc00\rvar hidden = @', 'var s = "🦀"', '/*a\nb\ud800*/', 'var end = 1'];
    function complete(state) {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function rows(tree) {
        const output = [];
        let depth = 0;
        tree.iterate({
            enter(node) { output.push([depth++, node.type.id, node.name, node.from, node.to]); },
            leave() { depth--; },
        });
        return output;
    }
    function snapshot(state) {
        const tree = syntaxTree(state), lang = state.facet(language);
        if (lang) assert.deepEqual(rows(tree), rows(lang.parser.parse(state.doc.toString())));
        const regions = stock.findRegions(state).map(({from, to}) => [from, to]);
        assert.deepEqual(configured.findRegions(state), stock.findRegions(state));
        // Includes an endpoint and a position between the units of a pair.
        const positions = [0, state.doc.toString().indexOf('😀') + 1, state.doc.length];
        const at = positions[1];
        const active = positions.map(pos => [-1, 1].map(side => stock.isActiveAt(state, pos, side)));
        const lookup = name => state.languageDataAt(name, at);
        return {name: lang?.name ?? null, regions, active, marker: tree.type.prop(marker) ?? null,
            lines: state.doc.toJSON().map(units), units: units(state.doc.toString()),
            rows: lang ? rows(tree) : null, data: {
                comments: lookup('commentTokens').map(({line, block}) => [units(line), units(block.open), units(block.close)]),
                brackets: lookup('closeBrackets').map(({brackets}) => brackets.map(units)),
                indent: lookup('indentOnInput').map(re => indentProbes.map(probe => re.test(probe))),
                probe: lookup('probe'),
            }};
    }
    let state = complete(EditorState.create({doc: Text.of(lines), extensions}));
    const retained = state;
    function witness(step, spec) {
        const next = spec ? complete(state.update(spec).state) : state;
        const same = syntaxTree(next) === syntaxTree(state);
        console.log(JSON.stringify({step, same, ...snapshot(next)}));
        state = next;
    }
    witness('create');
    witness('selection', {selection: {anchor: state.doc.toString().indexOf('😀') + 1}});
    const from = state.doc.toString().indexOf('🦀') + 1;
    witness('split pair', {changes: {from, to: from + 1, insert: 'x'}});
    witness('configured', {effects: slot.reconfigure([configured, stock])});
    witness('same handle', {effects: slot.reconfigure([configured, configured])});
    witness('new identity', {effects: slot.reconfigure(configured.configure({}))});
    const repair = Text.of([lines[0], '/*\ud800😀\udc00\r*/', ...lines.slice(2)]);
    witness('strict repair', {effects: slot.reconfigure(strict),
        changes: {from: 0, to: state.doc.length, insert: repair}});
    const invalid = state.doc.length - 1;
    let offset;
    try {
        complete(state.update({changes: {from: invalid, to: invalid + 1, insert: '\ud800'}}).state);
    } catch (error) {
        assert(error instanceof SyntaxError);
        const match = /^No parse at (\d+)$/.exec(error.message);
        assert(match, error.message);
        offset = Number(match[1]);
    }
    assert.equal(offset, invalid);
    console.log(JSON.stringify({step: 'strict rejects', offset}));
    witness('strict edit', {changes: {from: invalid, to: invalid + 1, insert: '20'}});
    witness('detach', {effects: slot.reconfigure([])});
    console.log(JSON.stringify({step: 'retained', same: true, ...snapshot(retained)}));
    state = complete(EditorState.create({extensions: stock}));
    witness('empty');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
