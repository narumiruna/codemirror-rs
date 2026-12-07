// node crates/languages/tests/fixtures/rust_unit_viewport.mjs <offline archive root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'cm-rust-unit-viewport.'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const span = range => range == null ? null : [range.from, range.to];
const emit = row => console.log(JSON.stringify(row));

function rows(tree) {
    const result = [];
    let depth = 0;
    tree.iterate({
        enter(n) { result.push([depth++, n.type.id, n.name, n.from, n.to, n.type.isError]); },
        leave() { depth--; },
    });
    return result;
}

function errorOffset(error) {
    const match = /^No parse at (\d+)$/.exec(error.message);
    if (!(error instanceof SyntaxError) || !match) throw error;
    return Number(match[1]);
}

function parseAt(parser, source, upto) {
    const job = parser.startParse(source);
    if (upto < source.length) job.stopAt(upto);
    try {
        for (let tree; ; ) if ((tree = job.advance())) return {nodes: rows(tree)};
    } catch (error) {
        return {offset: errorOffset(error)};
    }
}

try {
    const {load, pins} = pinnedModules(archives, scratch);
    // The shared loader verifies SHA-512; require local files before loading.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@lezer/rust').version, '1.0.3');
    assert.equal(pins.get('@codemirror/lang-rust').version, '6.0.2');
    const {parser} = await load('@lezer/rust');
    const {rustLanguage: language} = await load('@codemirror/lang-rust');
    const {EditorState, Text} = await load('@codemirror/state');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {insertNewlineAndIndent} = await load('@codemirror/commands');
    const {Language, ParseContext, ensureSyntaxTree, foldable, forceParsing, getIndentation,
        matchBrackets, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');

    const lines = ['/* 😀\r kept\r\n/* nest */ outer */', 'fn run<T>() {',
        '  let raw = br##"before 😀\udc00 #"##;', '  let s = "😀 { }";', '  ping(  );',
        '  let c = |x| x || false;', '  if ready && ready { 3.4e+5f64; }', '}',
        '                    ', 'fn old() {}', ''];
    const doc = Text.of(lines), source = doc.toString();
    const quote = source.indexOf('"😀');
    const split = quote + 2;
    const rawSplit = source.indexOf('😀', source.indexOf('br##')) + 1;
    const gap = source.indexOf('ping(') + 6;
    const closedAt = doc.line(8).to;
    const old = source.indexOf('old');
    assert.equal(source.charCodeAt(split), 0xde00);
    assert.equal(source.charCodeAt(rawSplit), 0xde00);
    const quoteProbes = [quote, source.indexOf(' }', quote)];
    const probes = [doc.line(2).from, doc.line(4).from, split, gap, doc.line(10).from];
    const bracket = source.indexOf('(', source.indexOf('fn run'));

    // Compare tree rows and cutoff errors, not the upstream work unit.
    for (const strict of [false, true]) {
        const bare = parser.configure({strict}), configured = language.parser.configure({strict});
        const stages = [1, rawSplit, split, closedAt, source.length].map(upto => {
            const expected = parseAt(bare, source, upto);
            assert.deepEqual(parseAt(configured, source, upto), expected);
            return [upto, expected];
        });
        if (!strict) assert(stages[1][1].nodes[0][4] > rawSplit);
        emit({kind: 'job', strict, units: units(source), stages});
    }

    const malformed = "/*😀*/\npub struct S<'a, 'b {\n  field: &'a str,\n}\n\nfn later<T>() {}";
    const brace = malformed.indexOf('{');
    for (const strict of [false, true]) {
        const p = parser.configure({strict});
        const stages = [];
        for (const upto of strict ? [6, malformed.length] : [6, brace - 1, brace, malformed.indexOf('field') + 1,
            malformed.indexOf('}'), malformed.indexOf('later'), malformed.length]) {
            const expected = parseAt(p, malformed, upto);
            stages.push([upto, expected]);
            if (expected.offset != null) break;
        }
        emit({kind: 'job', strict, units: units(malformed), stages});
    }

    // Drop the eager tree to model the caller-driven mode. The upstream
    // ParseContext still produces both the private and adopted syntax.
    Date.now = () => 0;
    function reset(state, handle) {
        const LanguageState = state.field(Language.state).constructor;
        return Language.setState.of(new LanguageState(ParseContext.create(handle.parser, state, {from: 0, to: 0})));
    }
    function seed(doc, handle) {
        const state = EditorState.create({doc, extensions: [EditorState.lineSeparator.of('::'), handle, closeBrackets()]});
        return state.update({effects: reset(state, handle)}).state;
    }
    const viewOf = state => ({state, dispatch(spec) { this.state = this.state.update(spec).state; }});
    function acceptEdit(view, [from, to, insert], handle) {
        view.dispatch({changes: {from, to, insert}, effects: reset(view.state, handle)});
        view.dispatch({effects: reset(view.state, handle)});
    }
    const input = tr => tr ? [tr.changes.toJSON(), tr.newSelection.main.head] : null;
    const select = (state, at) => state.update({selection: {anchor: at},
        effects: Language.setState.of(state.field(Language.state))}).state;
    function snapshot(state) {
        const tree = syntaxTree(state), line = state.doc.line(2);
        const highlights = [];
        const styles = [[tags.special(tags.string), 'special string'], [tags.string, 'string'], [tags.blockComment, 'blockComment']];
        highlightTree(tree, {style: set => styles.find(([tag]) => set.includes(tag))?.[1]},
            (from, to, style) => highlights.push([from, to, style]));
        const hit = matchBrackets(state, bracket, 1);
        let enter;
        assert(insertNewlineAndIndent({state: select(state, gap), dispatch(tr) { enter = input(tr); }}));
        return {rows: tree.length ? rows(tree) : [], fold: span(foldable(state, line.from, line.to)),
            indent: probes.map(at => getIndentation(state, at)),
            bracket: hit ? [span(hit.start), span(hit.end), hit.matched] : null,
            quotes: quoteProbes.map(at => input(insertBracket(select(state, at), '"'))), highlights, enter};
    }
    // Services read only the adopted tree. Retain a closed struct prefix
    // while an unread tail edit changes the following function's geometry.
    {
        const doc = Text.of(malformed.split('\n'));
        const view = viewOf(seed(doc, language));
        const stop = malformed.indexOf('}'), tail = malformed.indexOf('later');
        const inspect = state => {
            const tree = syntaxTree(state), fields = [];
            highlightTree(tree, {style: set => set.includes(tags.propertyName) ? 'field' : null},
                (from, to) => fields.push([from, to]));
            const line = state.doc.line(2), at = state.doc.line(3).from;
            const hit = matchBrackets(state, brace, 1);
            return {nodes: tree.length ? rows(tree) : [], fields, indent: getIndentation(state, at),
                fold: span(foldable(state, line.from, line.to)), bracket: hit && [span(hit.start), span(hit.end), hit.matched]};
        };
        const empty = inspect(view.state);
        assert(ensureSyntaxTree(view.state, stop));
        assert.deepEqual(inspect(view.state), empty);
        assert(forceParsing(view, stop));
        const prefix = inspect(view.state);
        acceptEdit(view, [tail, tail + 5, 'renamed'], language);
        assert(forceParsing(view, view.state.doc.length));
        const edited = inspect(view.state);
        acceptEdit(view, [brace, brace, '>'], language);
        assert(forceParsing(view, view.state.doc.length));
        emit({kind: 'struct-services', lines: doc.toJSON().map(units), stop, brace, tail,
            empty, prefix, edited, repaired: inspect(view.state)});
    }
    const state = seed(doc, language), view = viewOf(state);
    const before = snapshot(state), staged = ensureSyntaxTree(state, split);
    assert(staged.length > split);
    assert.deepEqual([split, split + 1, doc.length].map(at => syntaxTreeAvailable(state, at)), [true, false, false]);
    assert.deepEqual(snapshot(state), before);
    assert(forceParsing(view, split));
    assert.equal(syntaxTree(view.state), staged);
    const partial = snapshot(view.state);
    assert.equal(partial.fold, null);
    assert.notDeepEqual(partial.quotes, before.quotes);
    assert.deepEqual(partial.enter, before.enter);
    assert(forceParsing(view, closedAt));
    const closed = snapshot(view.state);
    assert(closed.fold);
    assert.notDeepEqual(closed.enter, before.enter);
    assert(forceParsing(view, doc.length));
    const full = snapshot(view.state);
    const edit = [old, old + 3, 'newer'];
    acceptEdit(view, edit, language);
    const accepted = snapshot(view.state);
    assert.deepEqual(accepted.rows, []);
    assert.deepEqual(accepted.indent, before.indent);
    assert(forceParsing(view, view.state.doc.length));
    const edited = snapshot(view.state);
    emit({kind: 'viewport', lines: lines.map(units), rawSplit, split, gap, closedAt, bracket,
        probes, quoteProbes, edit: [edit[0], edit[1], units(edit[2])], before, partial, closed, full, accepted, edited});

    const strict = language.configure({strict: true});
    const valid = Text.of(['fn early() {}', '/* 😀 */', 'fn tail() {}', '']);
    const strictView = viewOf(seed(valid, strict));
    const at = valid.line(3).from;
    const bad = [at, at, ') '];
    acceptEdit(strictView, bad, strict);
    assert.equal(syntaxTree(strictView.state).length, 0);
    const stop = valid.line(1).to - 1;
    const cutoff = 1;
    const invalid = strictView.state.doc.toString();
    const early = parseAt(strict.parser, invalid, cutoff);
    assert(forceParsing(strictView, stop));
    const prefix = syntaxTree(strictView.state);
    let offset;
    try {
        forceParsing(strictView, invalid.length);
        assert.fail('expected a strict parse error');
    } catch (error) {
        offset = errorOffset(error);
    }
    assert.equal(offset, at);
    assert.equal(syntaxTree(strictView.state), prefix);
    emit({kind: 'strict', lines: valid.toJSON().map(units), edit: [at, at, units(bad[2])],
        cutoff, early, stop, offset, prefix: rows(prefix), repaired: rows(strict.parser.parse(valid.toString()))});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
