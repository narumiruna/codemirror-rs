// node crates/languages/tests/fixtures/go_unit_viewport.mjs <offline archive root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'cm-go-unit-viewport.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const span = value => value == null ? null : [value.from, value.to];
function rows(tree) {
    const result = [];
    let depth = 0;
    tree.iterate({
        enter(n) { result.push([depth++, n.type.id, n.name, n.from, n.to]); },
        leave() { depth--; },
    });
    return result;
}

try {
    const {load, pins} = pinnedModules(archives, scratch);
    assert.equal(pins.get('@codemirror/lang-go').version, '6.0.1');
    assert.equal(pins.get('@lezer/go').version, '1.0.1');
    // Check every local archive first so the pin loader never downloads.
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {go, goLanguage} = await load('@codemirror/lang-go');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext, closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {Language, ParseContext, ensureSyntaxTree, foldable, forceParsing, getIndentation,
        matchBrackets, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');

    // Use real state transitions with a fake dispatch target and a fixed clock.
    // Reset the initial parse to model an editor that has published no syntax.
    Date.now = () => 0;
    const reset = (state, language) => {
        const LanguageState = state.field(Language.state).constructor;
        const context = ParseContext.create(language.parser, state, {from: 0, to: 0});
        return Language.setState.of(new LanguageState(context));
    };
    const viewOf = state => ({state, viewport: {from: 0, to: state.doc.length}, dispatch(spec) {
        this.state = this.state.update(spec).state;
    }});
    const lines = ['package p', 'var prior = 1', 'func f() {', '  var raw = "😀 { }"',
        '  _ = query', '}', 'var old = 2', '/* stored\r\n 😀 */', '// \ud800', ''];
    const doc = Text.of(lines);
    const source = doc.toString();
    const open = source.indexOf('{');
    const head = source.indexOf('"');
    const split = source.indexOf('😀') + 1;
    const query = source.indexOf('query') + 2;
    const close = doc.line(6).from;
    const tail = source.indexOf('old');
    const probes = [doc.line(4).from, split, doc.line(5).from, close, doc.line(7).from];
    assert.equal(source.charCodeAt(split), 0xde00);
    assert.equal(source.charCodeAt(source.indexOf('// ') + 3), 0xd800);
    const slot = new Compartment();
    const bundle = go();
    let state = EditorState.create({doc, selection: {anchor: head}, extensions: [
        EditorState.lineSeparator.of('::'), slot.of(goLanguage), bundle.support, closeBrackets(),
    ]});
    state = state.update({effects: reset(state, goLanguage)}).state;
    const view = viewOf(state);
    const completion = (state, covered, pos) => {
        const sources = state.languageDataAt('autocomplete', pos, -1);
        assert.equal(sources.length, syntaxTree(state).length ? 2 : 0);
        // The host opts into querying stock sources only in published Go
        // coverage. In particular syntaxTreeAvailable also sees private work.
        if (!covered) return [];
        return sources.flatMap((fn, index) => {
            const result = fn(new CompletionContext(state, pos, true));
            return result ? [[result.from, index === 0 ? 'fixed' : result.options.map(o => [units(o.label), o.type])]] : [];
        });
    };
    const completionProbes = [source.indexOf('var prior') + 2, split, query, query + 1];
    function snapshot(state, parsedTo = null) {
        const line = state.doc.line(3);
        const bracket = matchBrackets(state, open, 1);
        const quote = insertBracket(state, '"');
        return {
            rows: parsedTo == null ? [] : rows(syntaxTree(state)),
            fold: span(foldable(state, line.from, line.to)),
            bracket: bracket ? [span(bracket.start), span(bracket.end), bracket.matched] : null,
            indent: probes.map(at => getIndentation(state, at)),
            quote: quote ? [quote.changes.toJSON(), quote.newSelection.main.head] : null,
            completion: [...completionProbes, state.doc.length]
                .map(at => completion(state, parsedTo != null && at <= parsedTo, at)),
        };
    }
    const before = snapshot(state);
    const stage = ensureSyntaxTree(state, split);
    assert(stage);
    assert(stage.length > split);
    assert.deepEqual([split, split + 1, doc.length].map(at => syntaxTreeAvailable(state, at)), [true, false, false]);
    assert.deepEqual(snapshot(state), before);
    assert(forceParsing(view, split));
    assert.equal(syntaxTree(view.state), stage);
    const partial = snapshot(view.state, split);
    assert(forceParsing(view, query));
    const word = snapshot(view.state, query);
    assert(syntaxTree(view.state).length > query + 1);
    assert.equal(syntaxTreeAvailable(view.state, query + 1), false);
    assert(forceParsing(view, close));
    const closed = snapshot(view.state, close);
    assert(forceParsing(view, doc.length));
    const full = snapshot(view.state, doc.length);
    const edit = [tail, tail + 3, units('newer')];
    view.dispatch({changes: {from: edit[0], to: edit[1], insert: 'newer'}});
    assert(forceParsing(view, view.state.doc.length));
    const edited = snapshot(view.state, view.state.doc.length);
    view.dispatch({effects: slot.reconfigure([])});
    const detached = snapshot(view.state);
    assert(!ensureSyntaxTree(view.state, split));
    console.log(JSON.stringify({kind: 'syntax', lines: lines.map(units), open, head, split, query, close,
        probes, completionProbes, before, partial, word, closed, full, edit, edited, detached}));

    // Use a strict live input with an error after a valid prefix. Supplying a
    // LanguageState effect is a test adapter to opt out of eager parse on edit.
    const strict = goLanguage.configure({strict: true});
    const strictLines = ['package p', 'var prior = 1', 'var later = 2', ''];
    const valid = Text.of(strictLines);
    const strictState = EditorState.create({doc: valid, extensions: [strict]});
    const strictView = viewOf(strictState.update({effects: reset(strictState, strict)}).state);
    const cutoff = 1;
    const cutoffState = strictState.update({effects: reset(strictState, strict)}).state;
    function noParseAt(run) {
        try {
            run();
        } catch (error) {
            assert(error instanceof SyntaxError);
            return +/^No parse at (\d+)$/.exec(error.message)[1];
        }
        assert.fail('expected a strict parse error');
    }
    const cutoffOffset = noParseAt(() => ensureSyntaxTree(cutoffState, cutoff));
    assert.equal(cutoffOffset, 'package'.length);
    const stop = valid.line(2).to - 1;
    assert(forceParsing(strictView, stop));
    const from = valid.line(3).to;
    strictView.dispatch({changes: {from, insert: ')'}, effects: reset(strictView.state, strict)});
    // The initial reset references the previous state; bind to the new doc.
    strictView.dispatch({effects: reset(strictView.state, strict)});
    assert(forceParsing(strictView, stop));
    const published = syntaxTree(strictView.state);
    const offset = noParseAt(() => forceParsing(strictView, strictView.state.doc.length));
    assert.equal(offset, from);
    assert.equal(syntaxTree(strictView.state), published);
    console.log(JSON.stringify({kind: 'strict error', lines: strictView.state.doc.toJSON().map(units), stop,
        offset, staged: rows(published), cutoff, cutoffOffset}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
