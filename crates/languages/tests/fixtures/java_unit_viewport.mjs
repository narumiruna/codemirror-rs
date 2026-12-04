// node crates/languages/tests/fixtures/java_unit_viewport.mjs <offline archive root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'cm-java-unit-viewport.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const span = range => range == null ? null : [range.from, range.to];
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
    for (const [name, version] of [
        ['@codemirror/lang-java', '6.0.2'], ['@lezer/java', '1.2.1'],
        ['@codemirror/state', '6.7.6'], ['@codemirror/language', '6.13.1'],
    ]) assert.equal(pins.get(name).version, version);
    // Never let the shared SHA-512 verifier fetch missing archives.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {insertNewlineAndIndent} = await load('@codemirror/commands');
    const {Language, ParseContext, ensureSyntaxTree, foldable, forceParsing, getIndentation,
        syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');

    // Compare published state and services, not browser scheduling or the
    // upstream parser's work units. Model the caller-driven Rust mode by
    // resetting the eager JS language field, including after accepted edits.
    Date.now = () => 0;
    function reset(state, language) {
        const LanguageState = state.field(Language.state).constructor;
        const context = ParseContext.create(language.parser, state, {from: 0, to: 0});
        return Language.setState.of(new LanguageState(context));
    }
    function seed(doc, slot, language) {
        const state = EditorState.create({doc, extensions: [EditorState.lineSeparator.of('::'), slot.of(language), closeBrackets()]});
        return state.update({effects: reset(state, language)}).state;
    }
    const viewOf = state => ({state, dispatch(spec) { this.state = this.state.update(spec).state; }});
    function acceptEdit(view, [from, to, insert], language) {
        view.dispatch({changes: {from, to, insert}, effects: reset(view.state, language)});
        view.dispatch({effects: reset(view.state, language)});
    }
    function errorAt(run) {
        try {
            run();
        } catch (error) {
            assert(error instanceof SyntaxError);
            return Number(/^No parse at (\d+)$/.exec(error.message)[1]);
        }
        assert.fail('expected strict Java syntax error');
    }
    const input = tr => tr ? [tr.changes.toJSON(), tr.newSelection.main.head] : null;
    function select(state, at) {
        const field = state.field(Language.state, false);
        // Selection probes must not adopt a private tree in the JS adapter.
        return state.update({selection: {anchor: at}, effects: field ? Language.setState.of(field) : []}).state;
    }

    for (const top of ['Program', 'ClassContent']) {
        const language = javaLanguage.configure({top});
        const lines = ['/* 😀\r kept\r\n\ud800 */', '  void run() {', '    String s = "😀 { }";',
            '    ping(  );', '  }', '                 ', '  int old = 1;', ''];
        if (top === 'Program') {
            lines.splice(1, 0, 'class Outer {');
            lines.splice(-1, 0, '}');
        }
        const doc = Text.of(lines), source = doc.toString();
        const quote = source.indexOf('"');
        const split = source.indexOf('😀', quote) + 1;
        const gap = source.indexOf('ping(') + 6;
        const closedAt = source.indexOf('\n  }') + 4;
        const tail = source.indexOf('old');
        const foldLine = doc.lineAt(source.indexOf('void')).number;
        const probes = [0, doc.lineAt(quote).from, split, gap, doc.lineAt(tail).from];
        const quoteProbes = [quote, source.indexOf(' }', quote)];
        assert.equal(source.charCodeAt(split), 0xde00);
        assert(quoteProbes[1] > split);
        const slot = new Compartment();
        const beforeState = seed(doc, slot, language);
        const view = viewOf(beforeState);
        function snapshot(state) {
            const tree = syntaxTree(state), line = state.doc.line(foldLine);
            let enter;
            assert(insertNewlineAndIndent({state: select(state, gap), dispatch(tr) { enter = input(tr); }}));
            return {rows: tree.length ? rows(tree) : [], fold: span(foldable(state, line.from, line.to)),
                indent: probes.map(at => getIndentation(state, at)),
                quotes: quoteProbes.map(at => input(insertBracket(select(state, at), '"'))), enter};
        }
        const before = snapshot(beforeState);
        const stage = ensureSyntaxTree(beforeState, split);
        assert(stage.length > split);
        assert.deepEqual([split, split + 1, doc.length].map(at => syntaxTreeAvailable(beforeState, at)), [true, false, false]);
        assert.deepEqual(snapshot(beforeState), before);
        assert(forceParsing(view, split));
        assert.equal(syntaxTree(view.state), stage);
        const partial = snapshot(view.state);
        assert.notDeepEqual(partial.quotes, before.quotes);
        assert.equal(partial.fold, null);
        assert.deepEqual(partial.enter, before.enter);
        const published = view.state;
        assert(forceParsing(view, closedAt));
        const closed = snapshot(view.state);
        assert(closed.fold);
        assert.notDeepEqual(closed.enter, before.enter);
        assert(forceParsing(view, doc.length));
        const full = snapshot(view.state);
        const edit = [tail, tail + 3, 'newer'];
        acceptEdit(view, edit, language);
        const accepted = snapshot(view.state);
        assert.deepEqual(accepted.rows, []);
        assert.equal(accepted.fold, null);
        assert.deepEqual(accepted.indent, before.indent);
        assert(forceParsing(view, view.state.doc.length));
        const edited = snapshot(view.state);
        view.dispatch({effects: slot.reconfigure([])});
        assert(!ensureSyntaxTree(view.state, split));
        assert.deepEqual(snapshot(view.state), accepted);
        assert.deepEqual(snapshot(beforeState), before);
        assert.deepEqual(snapshot(published), partial);
        console.log(JSON.stringify({top, kind: 'syntax', lines: lines.map(units), split, gap, closedAt, foldLine,
            probes, quoteProbes, edit: [edit[0], edit[1], units(edit[2])], before, partial, closed, full, accepted, edited}));

        const strict = language.configure({strict: true});
        const first = top === 'Program' ? 'class Early {}' : 'int early = 1;';
        const last = top === 'Program' ? 'class Later {}' : 'int later = 2;';
        const valid = Text.of([first, '/* 😀 */', last, '']);
        const strictView = viewOf(seed(valid, slot, strict));
        const cutoff = 1, stop = first.length - 1;
        const at = valid.line(3).from;
        const insert = ') ';
        acceptEdit(strictView, [at, at, insert], strict);
        const invalid = strictView.state.doc;
        assert.equal(syntaxTree(strictView.state).length, 0);
        // Strict Java still recovers at an artificial end of input.
        const cutoffTree = ensureSyntaxTree(strictView.state, cutoff);
        assert(cutoffTree.toString().includes('⚠'));
        assert.equal(syntaxTree(strictView.state).length, 0);
        assert(forceParsing(strictView, stop));
        const prefix = syntaxTree(strictView.state);
        const offset = errorAt(() => forceParsing(strictView, invalid.length));
        assert.equal(offset, at);
        assert.equal(syntaxTree(strictView.state), prefix);
        acceptEdit(strictView, [at, at + insert.length, ''], strict);
        assert(forceParsing(strictView, valid.length));
        console.log(JSON.stringify({top, kind: 'strict', lines: valid.toJSON().map(units), cutoff, stop,
            edit: [at, at, units(insert)], offset, cutoffRows: rows(cutoffTree),
            staged: rows(prefix), repaired: rows(syntaxTree(strictView.state))}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
