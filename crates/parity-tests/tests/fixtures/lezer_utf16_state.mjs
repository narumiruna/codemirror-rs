// node lezer_utf16_state.mjs <local-archive-root> > lezer_utf16_state.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'lezer-utf16-state-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {EditorState, Compartment, Text} = await load('@codemirror/state');
    const {defineLanguageFacet, forceParsing, language, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {lezerLanguage: lezer} = await load('@codemirror/lang-lezer');
    const {goLanguage} = await load('@codemirror/lang-go');
    const {NodeProp} = await load('@lezer/common');
    const marker = new NodeProp();
    const alternate = defineLanguageFacet({probe: 'alternate'});
    const strict = lezer.configure({strict: true});
    const other = goLanguage.configure({strict: true});
    const configured = strict.configure({props: [
        languageDataProp.add(row => row.isTop ? alternate : undefined),
        marker.add(row => row.isTop ? 7 : undefined),
    ]});
    const slot = new Compartment();
    const lines = ['// 😀\r ignored', "@top Main { '🦀\\\ud800' }", "@external propSource p from 'src'"];
    const probes = ['}', '\t}', '\u00a0}', '\u0085}', '}\n', '\ud800}'];
    let state = EditorState.create({doc: Text.of(lines), extensions: [
        EditorState.lineSeparator.of('::'), lezer.data.of({probe: 'stock'}), slot.of([strict, other]),
    ]});
    const complete = () => {
        if (!state.facet(language)) return;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        state = view.state;
    };
    const snapshot = (step, same = false) => {
        const tree = syntaxTree(state);
        const active = state.facet(language);
        const rows = [];
        if (active) {
            let depth = 0;
            tree.iterate({
                enter(node) { rows.push([depth++, node.type.id, node.name, node.from, node.to]); },
                leave() { depth--; },
            });
        }
        const at = state.doc.toString().indexOf('😀') + 1;
        const indent = state.languageDataAt('indentOnInput', at);
        const comments = state.languageDataAt('commentTokens', at);
        console.log(JSON.stringify({step, same, name: active?.name ?? null, units: units(state.doc.toString()),
            lines: state.doc.toJSON().map(units), rows, at, active: lezer.isActiveAt(state, at, 1),
            regions: lezer.findRegions(state).map(x => [x.from, x.to]), marker: tree.type.prop(marker) ?? null,
            probe: state.languageDataAt('probe', at), indent: indent.map(re => probes.map(probe => re.test(probe))),
            comments: comments.map(c => [c.line, c.block.open, c.block.close])}));
    };
    const update = (step, spec) => {
        const old = syntaxTree(state);
        state = state.update(spec).state;
        complete();
        snapshot(step, old === syntaxTree(state));
    };
    complete();
    snapshot('create');
    const retained = state;
    update('selection', {selection: {anchor: state.doc.toString().indexOf('😀') + 1}});
    const escaped = state.doc.toString().indexOf('\ud800');
    update('edit', {changes: {from: escaped, to: escaped + 1, insert: '\udc00'}});
    update('configured', {effects: slot.reconfigure([configured, other])});
    const closing = state.doc.toString().indexOf('}');
    const stable = state;
    try {
        state = state.update({changes: {from: closing, to: closing + 1, insert: ']'}}).state;
        complete();
        assert.fail('invalid strict edit accepted');
    } catch (error) {
        assert(error instanceof SyntaxError);
        const match = /^No parse at (\d+)$/.exec(error.message);
        assert(match, error.message);
        console.log(JSON.stringify({step: 'strict rejection', offset: Number(match[1])}));
        state = stable;
    }
    update('Go first', {effects: slot.reconfigure([other, configured]), changes: {
        from: 0, to: state.doc.length, insert: Text.of(['// 😀', 'package main', 'var x = 1']),
    }});
    update('detach', {effects: slot.reconfigure([])});
    state = retained;
    snapshot('retained');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
