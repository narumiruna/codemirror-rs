// node crates/languages/tests/fixtures/lezer_unit_viewport.mjs <offline archive root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'cm-lezer-unit-viewport.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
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
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {Language, ParseContext, ensureSyntaxTree, foldable, forceParsing, getIndentation,
        matchBrackets, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');

    // Keep all budget decisions deterministic. This is a state-only dispatch
    // adapter, not a browser view or a claim about idle timing.
    Date.now = () => 0;
    function seed(doc, language, head, compartment) {
        const state = EditorState.create({doc, selection: {anchor: head},
            extensions: [compartment.of(language), closeBrackets()]});
        // Suppress the short-document initial full parse, so work begins at
        // a known frontier. Use the real state field and parse context.
        const ctx = ParseContext.create(language.parser, state, {from: 0, to: 0});
        const LanguageState = state.field(Language.state).constructor;
        return state.update({effects: Language.setState.of(new LanguageState(ctx))}).state;
    }
    const viewOf = state => ({state, viewport: {from: 0, to: state.doc.length}, dispatch(spec) {
        this.state = this.state.update(spec).state;
    }});
    const range = value => value == null ? null : [value.from, value.to];
    const lines = ['// 😀\r stored CR', '@top Main {', "  '😀\\\ud800  x'", '}', "Other { 'old' }", ' '];
    const doc = Text.of(lines);
    const src = doc.toString();
    const start = src.indexOf('{');
    const close = src.indexOf('}');
    const literal = src.indexOf("'");
    const split = src.indexOf('😀', literal) + 1;
    const tail = src.indexOf('old');
    const probes = [start + 1, doc.line(3).from, split, close, doc.line(5).from];
    const head = literal;
    assert.equal(src.charCodeAt(split), 0xde00);
    assert.equal(src.charCodeAt(literal + 4), 0xd800);
    function snapshot(state) {
        const first = state.doc.line(2);
        const bracket = matchBrackets(state, start, 1);
        const quote = insertBracket(state, "'");
        return {
            rows: rows(syntaxTree(state)),
            fold: range(foldable(state, first.from, first.to)),
            bracket: bracket ? [range(bracket.start), range(bracket.end), bracket.matched] : null,
            indent: probes.map(at => getIndentation(state, at)),
            quote: quote ? [quote.changes.toJSON(), quote.newSelection.main.head] : null,
        };
    }
    for (const strict of [false, true]) {
        const compartment = new Compartment();
        const language = lezerLanguage.configure({strict});
        const view = viewOf(seed(doc, language, head, compartment));
        const retained = view.state;
        const before = snapshot(retained);
        const tree = ensureSyntaxTree(view.state, split);
        assert(tree);
        const staged = rows(tree);
        assert(staged.some(([, , name, from, to]) => name === 'Literal' && from === literal && to > split));
        assert.deepEqual(snapshot(view.state), before);
        assert.deepEqual([split, split + 1, doc.length].map(at => syntaxTreeAvailable(view.state, at)), [true, false, false]);
        assert(forceParsing(view, split));
        assert.equal(syntaxTree(view.state), tree);
        const partial = snapshot(view.state);
        assert.deepEqual(partial.rows, staged);
        const published = view.state;
        assert(forceParsing(view, close));
        const closed = snapshot(view.state);
        assert(forceParsing(view, doc.length));
        const full = snapshot(view.state);
        assert.deepEqual(snapshot(retained), before);
        assert.deepEqual(snapshot(published), partial);

        const edit = [tail, tail + 3, units('newer')];
        view.dispatch({changes: {from: edit[0], to: edit[1], insert: 'newer'}});
        assert(forceParsing(view, view.state.doc.length));
        const edited = snapshot(view.state);
        view.dispatch({effects: compartment.reconfigure(lezerLanguage.configure({strict: !strict}))});
        assert(forceParsing(view, view.state.doc.length));
        assert.deepEqual(snapshot(view.state), edited);
        view.dispatch({effects: compartment.reconfigure([])});
        const detached = snapshot(view.state);
        assert(!ensureSyntaxTree(view.state, split));
        assert(!forceParsing(view, split));
        assert.deepEqual(snapshot(published), partial);
        console.log(JSON.stringify({kind: 'syntax', strict, lines: lines.map(units), start, close,
            split, head, probes, before, staged, partial, closed, full, edit, edited, detached}));
    }

    const malformedLines = lines.slice();
    malformedLines[4] = "Other { 'old' = }";
    const malformed = Text.of(malformedLines);
    const state = seed(doc, lezerLanguage.configure({strict: true}), head, new Compartment());
    const view = viewOf(state);
    assert(forceParsing(view, split));
    view.dispatch({changes: {from: doc.line(5).from,
        to: doc.length, insert: malformedLines.slice(4).join('\n')}});
    assert(forceParsing(view, split));
    const published = syntaxTree(view.state);
    let offset;
    try {
        forceParsing(view, malformed.length);
    } catch (error) {
        assert(error instanceof SyntaxError);
        offset = +/^No parse at (\d+)$/.exec(error.message)[1];
    }
    assert.equal(offset, malformed.toString().indexOf('='));
    assert.equal(syntaxTree(view.state), published);
    console.log(JSON.stringify({kind: 'strict error', lines: malformedLines.map(units), split, offset,
        staged: rows(published)}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
