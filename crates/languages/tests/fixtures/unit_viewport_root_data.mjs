// node crates/languages/tests/fixtures/unit_viewport_root_data.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'cm-unit-viewport-root-data-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const raw = '😀\ud800';
const cases = {
    json: ['[', `  "${raw}",\r `, '  {"value": 7}', ']'],
    go: ['package p', `/* ${raw}\r raw */`, 'var tail = (7)'],
    rust: [`/* ${raw}\r raw */`, 'const TAIL: i32 = (7);'],
    lezer: [`// ${raw}\r raw`, '@top Doc { Tail }', 'Tail { "7" }'],
    cpp: [`/* ${raw}\r raw */`, 'int tail = (7);'],
    xml: ['<root>', `  <!-- ${raw}\r raw -->`, '  <tail>(7)</tail>', '</root>'],
    yaml: [`head: "${raw}"\r `, 'tail: [7]'],
    wast: [';; heading\r', '(module', '  (func (export "😀\\\ud800 name")',
        '    (result i32)', '    i32.const 7))', '(module $tail)', ''],
};

try {
    const {load, pins} = pinnedModules(archives, scratch, {offline: true});
    // Fail before the shared SHA512-verifying loader can fall back to a download.
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {EditorState, Text} = await load('@codemirror/state');
    const {Language, ParseContext, defineLanguageFacet, ensureSyntaxTree, forceParsing, languageDataProp,
        matchBrackets, sublanguageProp, syntaxTree} = await load('@codemirror/language');
    const {Tree} = await load('@lezer/common');
    Date.now = () => 0;
    function reset(state, language) {
        const LanguageState = state.field(Language.state).constructor;
        const context = ParseContext.create(language.parser, state, {from: 0, to: 0});
        return state.update({effects: Language.setState.of(new LanguageState(context))}).state;
    }
    function publish(state, upto) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, upto));
        return view.state;
    }
    for (const [name, lines] of Object.entries(cases)) {
        const {[`${name}Language`]: stock} = await load(`@codemirror/lang-${name}`);
        assert(!stock.allowsNesting);
        const doc = Text.of(lines);
        const source = doc.toString();
        const split = source.indexOf('😀') + 1;
        const probe = name === 'wast' ? source.indexOf('"') : split;
        const editAt = source.lastIndexOf('7');
        const open = Math.max(...['(', '[', '{'].map(ch => source.lastIndexOf(ch)));
        const close = source.indexOf({ '(': ')', '[': ']', '{': '}' }[source[open]], open + 1);
        assert(open > split && close > open, `${name}: tail pair`);
        const probes = [[open, 1], [close + 1, -1]];
        const brackets = state => probes.map(([pos, dir]) => {
            const hit = matchBrackets(state, pos, dir);
            const range = r => r ? [r.from, r.to] : null;
            return hit ? [range(hit.start), range(hit.end), hit.matched] : null;
        });
        const top = stock.parser.parse(source).topNode.name;
        const alternate = defineLanguageFacet({probe: 'alternate'});
        const sub = defineLanguageFacet({probe: 'string'});
        assert.equal(source.charCodeAt(split), 0xde00);
        assert.equal(source.charCodeAt(split + (name === 'wast' ? 2 : 1)), 0xd800);
        for (const custom of [false, true]) {
            const props = [];
            if (custom) props.push(languageDataProp.add({[top]: alternate}));
            if (name === 'wast') props.push(sublanguageProp.add({[top]: [{
                type: custom ? 'replace' : 'extend', facet: sub,
                test(node) { return node.name === 'String'; },
            }]}));
            const handle = props.length ? stock.configure({props}) : stock;
            const extensions = [EditorState.lineSeparator.of('::'), handle, stock.data.of({probe: 'stock'})];
            const create = doc => EditorState.create({doc, extensions});
            const sync = create(doc);
            assert.equal(syntaxTree(sync).length, doc.length);
            function inspect(state) {
                const points = state.doc.length ? [0, probe, state.doc.length] : [0];
                return {
                    regions: stock.findRegions(state).map(r => [r.from, r.to]),
                    at: points.flatMap(pos => [-1, 1].map(side => [stock.isActiveAt(state, pos, side),
                        state.languageDataAt('probe', pos, side)])),
                };
            }
            const initial = reset(sync, handle);
            const before = inspect(initial);
            assert.equal(syntaxTree(initial), Tree.empty);
            const staged = ensureSyntaxTree(initial, split);
            assert(staged.length >= split && staged.length < doc.length, `${name}: partial cutoff`);
            assert.equal(syntaxTree(initial), Tree.empty);
            const privateStage = inspect(initial);
            const plain = brackets(initial);
            const prefix = publish(initial, split);
            assert.equal(syntaxTree(prefix), staged);
            assert(staged.length < open, `${name}: bracket outside tree`);
            assert.deepEqual(brackets(prefix), plain);
            assert(plain.every(hit => hit?.[2] === true));
            const partial = inspect(prefix);
            const done = publish(prefix, doc.length);
            const full = inspect(done);
            const fullBrackets = brackets(done);
            assert.deepEqual(fullBrackets, brackets(sync));
            const edited = done.update({changes: {from: editAt, to: editAt + 1, insert: '88'}}).state;
            // This models an edit before any fresh work is published, not the pin's eager edit budget.
            const cleared = reset(edited, handle);
            assert.equal(syntaxTree(cleared), Tree.empty);
            const editedFull = inspect(publish(cleared, cleared.doc.length));
            const empty = create(Text.empty);
            const emptyBefore = reset(empty, handle);
            assert.equal(syntaxTree(emptyBefore), Tree.empty);
            assert.notEqual(syntaxTree(empty), Tree.empty);
            assert.deepEqual(inspect(publish(emptyBefore, 0)), inspect(empty));
            assert.deepEqual(inspect(initial), before);
            assert.deepEqual(privateStage, before);
            assert.deepEqual(inspect(prefix), partial);
            assert.deepEqual(full, inspect(sync));
            assert.deepEqual(editedFull, inspect(edited));
            assert.deepEqual(before.at, Array.from({length: 6}, () => [false, []]));
            const base = custom ? 'alternate' : 'stock';
            assert.deepEqual(partial.at.at(-1), [!custom, [base]]);
            if (name === 'wast') {
                assert.deepEqual(partial.at[2], [!custom, [base]]); // Before the String.
                assert.deepEqual(partial.at[3], [!custom, custom ? ['string'] : ['string', base]]);
            }
            console.log(JSON.stringify({name, custom, lines: lines.map(units), split, probe,
                edit: [editAt, editAt + 1, units('88')], before, privateStage, partial, full,
                cleared: inspect(cleared), editedFull, emptyBefore: inspect(emptyBefore), empty: inspect(empty),
                brackets: {probes, plain, full: fullBrackets}}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
