// node crates/languages/tests/fixtures/wast_unit_viewport.mjs <offline archive root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'cm-wast-unit-oracle.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const range = value => value == null ? null : [value.from, value.to];
const rows = tree => {
    const result = [];
    let depth = 0;
    tree.iterate({
        enter(n) { result.push([depth++, n.type.id, n.name, n.from, n.to]); },
        leave() { depth--; },
    });
    return result;
};

try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {EditorState, Text} = await load('@codemirror/state');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {Language, ParseContext, defineLanguageFacet, ensureSyntaxTree, foldable, forceParsing,
        getIndentation, matchBrackets, sublanguageProp, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');

    // Start the pinned state field at a known frontier. This dispatch adapter
    // tests explicit requests against state only, not view scheduling.
    Date.now = () => 0;
    const sub = defineLanguageFacet({scope: 'string'});
    const rules = sublanguageProp.add({Module: [{type: 'extend', facet: sub, test(node, state) {
        return node.name === 'String' && state.selection.main.head === node.from
            && state.doc.sliceString(node.from, node.to) === '"😀\\\ud800 name"';
    }}]});
    function seed(doc, head, strict) {
        const language = wastLanguage.configure({strict, props: [rules]});
        const state = EditorState.create({doc, selection: {anchor: head},
            extensions: [language, wastLanguage.data.of({scope: 'base'}), closeBrackets()]});
        const ctx = ParseContext.create(language.parser, state, {from: 0, to: 0});
        const LanguageState = state.field(Language.state).constructor;
        return {
            state: state.update({effects: Language.setState.of(new LanguageState(ctx))}).state,
            viewport: {from: 0, to: doc.length},
            dispatch(spec) { this.state = this.state.update(spec).state; },
        };
    }
    const lines = [';; heading\r', '(module', '  (func $f (export "😀\\\ud800 name")',
        '    (result i32)', '    i32.const 7))', '(module $old)', ''];
    const doc = Text.of(lines);
    const src = doc.toString();
    const start = src.indexOf('(');
    const close = src.indexOf('))') + 2;
    const head = src.indexOf('"');
    const split = src.indexOf('😀') + 1;
    const tail = src.indexOf('old');
    assert.equal(src.charCodeAt(split), 0xde00);
    assert.equal(src.charCodeAt(split + 2), 0xd800);
    const probes = [doc.line(3).from, split, doc.line(4).from, doc.line(6).from];
    function snapshot(state) {
        const line = state.doc.line(2);
        const bracket = matchBrackets(state, start, 1);
        const quote = insertBracket(state, '"');
        return {
            rows: rows(syntaxTree(state)),
            fold: range(foldable(state, line.from, line.to)),
            bracket: bracket ? [range(bracket.start), range(bracket.end), bracket.matched] : null,
            indent: probes.map(at => getIndentation(state, at)),
            quote: quote ? [quote.changes.toJSON(), quote.newSelection.main.head] : null,
            data: [[head, -1], [head, 1], [split + 2, 1]].map(([at, side]) => state.languageDataAt('scope', at, side)),
        };
    }
    for (const strict of [false, true]) {
        const view = seed(doc, head, strict);
        const retained = view.state;
        const before = snapshot(retained);
        const tree = ensureSyntaxTree(retained, split);
        assert(tree);
        const staged = rows(tree);
        assert(staged.some(([, , name, from, to]) => name === 'String' && from === head && to > split),
            JSON.stringify({staged, head, split}));
        assert.deepEqual(snapshot(retained), before);
        assert.deepEqual([split, split + 1, doc.length].map(at => syntaxTreeAvailable(retained, at)), [true, false, false]);
        assert(forceParsing(view, split));
        assert.equal(syntaxTree(view.state), tree);
        const published = view.state;
        const partial = snapshot(published);
        const selected = published.update({selection: {anchor: head + 1}}).state;
        assert.equal(syntaxTree(selected), tree);
        const selectedData = snapshot(selected).data;
        assert(forceParsing(view, close));
        const closed = snapshot(view.state);
        assert(forceParsing(view, doc.length));
        const full = snapshot(view.state);
        assert.deepEqual(snapshot(published), partial);
        assert.deepEqual(snapshot(retained), before);
        const edit = [tail, tail + 3, units('newer')];
        view.dispatch({changes: {from: edit[0], to: edit[1], insert: 'newer'}});
        assert(forceParsing(view, view.state.doc.length));
        const edited = snapshot(view.state);
        console.log(JSON.stringify({kind: 'syntax', strict, lines: lines.map(units), start, close,
            split, head, probes, before, staged, partial, selectedData, closed, full, edit, edited}));
    }

    const view = seed(doc, head, true);
    assert(forceParsing(view, split));
    const retained = view.state;
    const offset = doc.line(6).from;
    view.dispatch({changes: {from: offset, insert: ')'}});
    assert(forceParsing(view, split));
    const published = syntaxTree(view.state);
    let errorOffset;
    try {
        forceParsing(view, view.state.doc.length);
    } catch (error) {
        assert(error instanceof SyntaxError);
        errorOffset = +/^No parse at (\d+)$/.exec(error.message)[1];
    }
    assert.equal(errorOffset, offset);
    assert.equal(syntaxTree(view.state), published);
    assert.deepEqual(rows(syntaxTree(retained)), rows(published));
    console.log(JSON.stringify({kind: 'strict edit', offset, partial: rows(published)}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
