// node java_unit_folding.mjs <local npm archives> > java_unit_folding.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'java-unit-folding-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const target = type => ['Block', 'BlockComment'].includes(type.name);
try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Keep the shared loader offline.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {foldable, foldNodeProp, forceParsing, language, syntaxTree} = await load('@codemirror/language');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        assert.equal(syntaxTree(view.state).length, state.doc.length);
        return view.state;
    }
    for (const top of ['Program', 'ClassContent']) {
        const stock = top === 'Program' ? javaLanguage : javaLanguage.configure({top});
        const terms = stock.parser.nodeSet.types.filter(t => t.prop(foldNodeProp)).map(t => t.id);
        for (const [name, body] of [
            ['nested', ['void m() { if (true) { /* 😀\r', '  🦀\r\n tail */', '}', '}']],
            ['unfinished block', ['void m() {', '  String s = "😀\ud800";']],
            ['comment', ['/*\r', '  猫😀 */']],
        ]) {
            const lines = top !== 'Program' || name === 'comment' ? body :
                ['class A {', ...body, ...(name === 'nested' ? ['}'] : [])];
            const doc = Text.of(lines);
            const queries = lines.map((_, i) => {
                const line = doc.line(i + 1);
                return [line.from, line.to];
            });
            const at = doc.toString().indexOf('😀') + 1;
            if (name === 'nested') {
                const comment = doc.toString().indexOf('/*');
                queries.push([0, at], [comment, at]);
            }
            const calls = [];
            const base = stock.configure({props: [foldNodeProp.add(type => target(type)
                ? () => assert.fail('superseded fold rule ran') : undefined)]});
            const replaced = base.configure({props: [foldNodeProp.add(type => target(type)
                ? (node, state) => {
                    calls.push([node.name, node.from, node.to, state.selection.main.head]);
                    const pair = Array.from(state.doc.sliceString(node.from, node.to).matchAll(/[😀🦀]/gu)).at(-1);
                    return pair ? {from: node.from + 1, to: node.from + pair.index + 1} : null;
                } : undefined)]});
            const removed = base.configure({props: [foldNodeProp.add(type => target(type) ? null : undefined)]});
            const slot = new Compartment();
            const original = complete(EditorState.create({doc, extensions: slot.of(stock)}));
            const install = (state, extensions) => complete(state.update({effects: slot.reconfigure(extensions)}).state);
            const configured = install(original, [replaced, stock]);
            const selected = configured.update({selection: {anchor: at}}).state;
            assert.equal(syntaxTree(selected), syntaxTree(configured));
            const unset = install(selected, [removed, replaced]);
            const shadowed = install(selected, [stock, replaced]);
            const other = install(selected, [replaced, Prec.high(jsonLanguage)]);
            const result = {top, name, terms, lines: lines.map(units), queries, at};
            for (const [step, state, winner] of [
                ['stock', original, stock], ['configured', configured, replaced], ['selected', selected, replaced],
                ['removed', unset, removed], ['shadowed', shadowed, stock], ['other', other, jsonLanguage],
                ['retained', selected, replaced], ['original', original, stock],
            ]) {
                assert.equal(state.facet(language), winner);
                const spans = queries.map(([from, to]) => {
                    const span = foldable(state, from, to);
                    return span ? [span.from, span.to] : null;
                });
                const trace = calls.splice(0);
                assert.equal(trace.length > 0, winner === replaced);
                result[step] = [spans, trace];
            }
            assert.deepEqual(result.original, result.stock);
            assert.deepEqual(result.retained, result.selected);
            assert.notDeepEqual(result.stock[0], result.configured[0]);
            assert.notDeepEqual(result.removed[0], result.configured[0]);
            if (name === 'nested') {
                assert.equal(result.configured[1][0][0], 'BlockComment');
                assert.equal(result.removed[0].at(-1), null);
                assert(result.configured[0].at(-1));
            } else if (name === 'unfinished block') {
                assert(result.stock[0].some(span => span?.[1] === doc.length));
            } else if (name === 'comment') {
                assert.equal(result.stock[0][0][1], doc.length - 2);
                assert.equal(result.configured[0][0][1], at); // Between surrogate halves.
            }
            console.log(JSON.stringify(result));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
