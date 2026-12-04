// node crates/languages/tests/fixtures/cpp_unit_viewport.mjs <local npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'cpp-unit-viewport-'));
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

function stage(parser, source, upto) {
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
    // The shared loader verifies the archives against the SHA-512 pins.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@lezer/cpp').version, '1.1.6');
    assert.equal(pins.get('@codemirror/lang-cpp').version, '6.0.3');
    const {parser} = await load('@lezer/cpp');
    const {cppLanguage: language} = await load('@codemirror/lang-cpp');
    const {EditorState, Text} = await load('@codemirror/state');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {insertNewlineAndIndent} = await load('@codemirror/commands');
    const {Language, ParseContext, ensureSyntaxTree, foldable, forceParsing, getIndentation,
        matchBrackets, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');

    // Direct stopAt on the entire string, not parse(source.slice(0, cutoff)).
    // Cover a split CRLF, token overrun inside a pair, an external raw string
    // scanner with a lone surrogate, and an ambiguous C++ template expression.
    const raw = '// 😀\r\n#define N 2\nint f() { const char *s = u8R"tag(😀\ud800\r\nraw )tag"; return g<int>(N); }';
    const firstPair = raw.indexOf('😀') + 1;
    const rawSplit = raw.lastIndexOf('😀') + 1;
    const broken = 'int f() {}\n/* 😀 */\n@';
    for (const strict of [false, true]) {
        const bare = parser.configure({strict}), configured = language.parser.configure({strict});
        for (const [name, source, cutoffs] of [
            ['empty', '', [0]],
            ['raw', raw, [0, firstPair, raw.indexOf('\n'), raw.indexOf('N'), rawSplit,
                raw.indexOf('<'), raw.length]],
            ['malformed', broken, [0, 1, broken.indexOf('😀') + 1, broken.length]],
        ]) {
            const stages = cutoffs.map(upto => {
                const expected = stage(bare, source, upto);
                assert.deepEqual(stage(configured, source, upto), expected);
                return [upto, expected];
            });
            if (!strict && name === 'raw') assert(stages[4][1].nodes[0][4] > rawSplit);
            if (strict && name === 'malformed') assert.equal(stages.at(-1)[1].offset, broken.indexOf('@'));
            emit({kind: 'job', name, strict, units: units(source), stages});
        }
    }

    // Drop eager syntax, then let the pinned ParseContext stage and publish.
    // This is an editor-state oracle, not a browser scheduling capture.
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
    function editWithoutWork(view, changes, handle) {
        view.dispatch({changes, effects: reset(view.state, handle)});
        view.dispatch({effects: reset(view.state, handle)});
    }
    const input = tr => tr ? [tr.changes.toJSON(), tr.newSelection.main.head] : null;
    const select = (state, at) => state.update({selection: {anchor: at},
        effects: Language.setState.of(state.field(Language.state))}).state;

    const lines = ['/* 😀\r\nkept */', 'int run() {',
        '  const char *raw = u8R"tag(😀\udc00\r content )tag";',
        '  const char *s = "😀 { }";', '  ping(  );', '  return 0;', '}',
        '                   ', 'int old = 2;', ''];
    const doc = Text.of(lines), source = doc.toString();
    const split = source.lastIndexOf('😀') + 1;
    const gap = source.indexOf('ping(') + 6;
    const closedAt = doc.line(7).to;
    const bracket = source.indexOf('(');
    const quoteProbes = [source.indexOf('"😀'), source.indexOf('}"') + 1];
    const probes = [doc.line(3).from, split, gap, doc.line(9).from];
    const edit = {from: source.indexOf('old'), to: source.indexOf('old') + 3, insert: 'newer'};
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
    const state = seed(doc, language), view = viewOf(state);
    const before = snapshot(state);
    const staged = ensureSyntaxTree(state, split);
    assert(staged.length > split);
    assert.deepEqual([split, split + 1, doc.length].map(at => syntaxTreeAvailable(state, at)), [true, false, false]);
    assert.deepEqual(snapshot(state), before);
    assert(forceParsing(view, split));
    assert.equal(syntaxTree(view.state), staged);
    const partial = snapshot(view.state);
    assert.equal(partial.fold, null);
    assert.notDeepEqual(partial.quotes, before.quotes);
    assert(forceParsing(view, closedAt));
    const closed = snapshot(view.state);
    assert(closed.fold);
    assert.notDeepEqual(closed.enter, before.enter);
    assert(forceParsing(view, doc.length));
    const full = snapshot(view.state);
    editWithoutWork(view, edit, language);
    const accepted = snapshot(view.state);
    assert.deepEqual(accepted.rows, []);
    assert(forceParsing(view, view.state.doc.length));
    emit({kind: 'editor', lines: lines.map(units), split, gap, closedAt, bracket, probes, quoteProbes,
        edit: [edit.from, edit.to, units(edit.insert)], before, partial, closed, full, accepted, edited: snapshot(view.state)});

    const strict = language.configure({strict: true});
    const valid = Text.of(['int early() {}', '/* 😀 */', 'int tail() {}', '']);
    const strictView = viewOf(seed(valid, strict));
    const at = valid.line(3).from;
    const invalid = {from: at, insert: '@ '};
    editWithoutWork(strictView, invalid, strict);
    assert.equal(syntaxTree(strictView.state).length, 0);
    const stop = valid.line(1).to - 1;
    assert(forceParsing(strictView, stop));
    const prefix = syntaxTree(strictView.state);
    let offset;
    try {
        forceParsing(strictView, strictView.state.doc.length);
        assert.fail('expected a strict parse error');
    } catch (error) {
        offset = errorOffset(error);
    }
    assert.equal(offset, at);
    assert.equal(syntaxTree(strictView.state), prefix);
    emit({kind: 'strict', lines: valid.toJSON().map(units), edit: [at, at, units(invalid.insert)], stop,
        offset, prefix: rows(prefix), repaired: rows(strict.parser.parse(valid.toString()))});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
