// node crates/languages/tests/fixtures/sass_unit_state.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'sass-unit-state-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const interval = range => range ? [range.from, range.to] : null;

try {
    const {pins, load} = pinnedModules(archives, scratch);
    // Require local files before loading to disable the loader's download fallback.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {parser: bare} = await load('@lezer/sass');
    const {sass, sassLanguage} = await load('@codemirror/lang-sass');
    const {CharCategory, EditorState, Compartment, Prec, Text} = await load('@codemirror/state');
    const {defineLanguageFacet, foldable, foldNodeProp, forceParsing, indentNodeProp, getIndentation, IndentContext, indentUnit,
        languageDataProp, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {highlightTree, tags, tagHighlighter, styleTags} = await load('@lezer/highlight');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    assert.equal(pins.get('@lezer/sass').version, '1.1.0');
    assert.equal(pins.get('@codemirror/lang-sass').version, '6.0.2');

    const scss = sass({indented: false}).language, sassIndented = sass({indented: true}).language;
    assert.equal(scss, sassLanguage);
    assert.equal(scss.data, sassIndented.data);
    assert.deepEqual(scss.parser.nodeSet.types.filter((type, term) =>
        type !== sassIndented.parser.nodeSet.types[term]).map(type => type.name), ['RuleSet', 'Block']);
    const marker = new NodeProp();
    const prefix = ['}', ' \t}', '\r\n\uFEFF}', '\u0085}', '\uD800}', ' } ', 'x}'];
    const tagNames = Object.fromEntries(Object.keys(tags).filter(key => typeof tags[key] !== 'function')
        .map(key => [key, tags[key]]));
    tagNames['className.constant'] = tags.constant(tags.className);
    tagNames['variableName.special'] = tags.special(tags.variableName);
    const highlighter = tagHighlighter(Object.entries(tagNames).map(([cls, tag]) => ({tag, class: cls})));
    const metadata = EditorState.create({extensions: scss.extension});
    const trigger = metadata.languageDataAt('indentOnInput', 0)[0];
    console.log(JSON.stringify({name: 'stock data', comments: metadata.languageDataAt('commentTokens', 0),
        wordChars: metadata.languageDataAt('wordChars', 0), prefixes: prefix.map(units), matches: prefix.map(p => trigger.test(p))}));

    for (const [dialect, lang] of [['scss', scss], ['indented', sassIndented]]) {
        const rows = lang.parser.nodeSet.types.map(type => [type.id, type.name, type.isTop, type.isSkipped,
            type.prop(NodeProp.openedBy) ?? null, type.prop(NodeProp.closedBy) ?? null,
            type.prop(NodeProp.isolate) ?? null, !!type.prop(foldNodeProp), !!type.prop(indentNodeProp),
            type.prop(languageDataProp) === scss.data]);
        console.log(JSON.stringify({name: 'stock rows', dialect, rows}));
    }

    function config(extra) {
        return [EditorState.lineSeparator.of('|'), indentUnit.of('   '), extra];
    }
    // The editor's initial parse has a wall-clock budget. Complete it before
    // taking a synchronous reference, without creating a DOM or a view.
    function complete(state) {
        const host = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(host, state.doc.length, 10_000));
        return host.state;
    }
    function snapshot(input, simulation = []) {
        const state = complete(input);
        const tree = syntaxTree(state), nodes = [], highlights = [], queries = [];
        assert.equal(tree.length, state.doc.length);
        let depth = 0;
        tree.iterate({
            enter(node) {
                nodes.push([depth++, node.type.id, node.name, node.from, node.to, node.type.isError, node.type.prop(marker) ?? null]);
                if (node.type.prop(NodeProp.closedBy)) queries.push([node.from, 1]);
                if (node.type.prop(NodeProp.openedBy)) queries.push([node.to, -1]);
            },
            leave() { depth--; },
        });
        highlightTree(tree, highlighter, (from, to, cls) => highlights.push([from, to, cls]));
        const folds = [], indents = [];
        for (let i = 1; i <= state.doc.lines; ++i) {
            const {from, to} = state.doc.line(i);
            folds.push(interval(foldable(state, from, to)));
            indents.push(getIndentation(state, from));
        }
        const brackets = queries.map(([at, side]) => {
            const m = matchBrackets(state, at, side);
            return [at, side, m ? [interval(m.start), interval(m.end), m.matched] : null];
        });
        const indentAt = simulation.map(([position, simulateBreak, simulateDoubleBreak]) =>
            getIndentation(new IndentContext(state, {simulateBreak, simulateDoubleBreak}), position));
        const doc = state.doc.toString();
        const inner = Math.max(0, doc.indexOf('😀') + 1);
        return {nodes, highlights, folds, indents, brackets, indentAt,
            presence: [0, inner, doc.length].map(at => [-1, 1].map(side => scss.isActiveAt(state, at, side))),
            regions: [scss, sassIndented].map(lang => lang.findRegions(state).map(interval)),
            comments: state.languageDataAt('commentTokens', inner), wordChars: state.languageDataAt('wordChars', inner),
            probe: state.languageDataAt('probe', inner),
            word: ['@', '-', '$'].map(ch => state.charCategorizer(inner)(ch) === CharCategory.Word)};
    }

    const cases = [
        ['scss', 'stored CR, lone surrogates, interpolation and selectors',
            ['//😀\uD800\rkeep', 'a[data] ~ :hover {', '  width: f(1😀px,', '    2);', '  color: pre#{$v}x#{$v};', '  x: "\uDC00|";', '}']],
        ['scss', 'closed comment with interior units', ['a {', '  /*😀\uD800', '    body */', '  x: 1', '}']],
        ['scss', 'open comment and missing brace', ['a {', '  /*😀\uD800', '    body']],
        ['indented', 'nested dedents across blank lines and EOF',
            ['.outer', '\t.x', '\t\tx: 1\uDC00px', '\t\ty: 2%', '', '\tw: 3', '', 'b', '  q: 4', '', '']],
        ['indented', 'EOF dedents without physical newline', ['.outer', '\t.x', '\t\tx: 1\uDC00px']],
        ['indented', 'EOF dedent before trailing spaces', ['a', '  x: 1', ' \t']],
        ['indented', 'contextual comments and blank lines',
            ['a', '  //😀\uD800\rkeep', '    nested', '', '  .b', '    /*\uDC00', '      block', '    x: 2', '  y: 3', '']],
        ['indented', 'zero-width missing operand before physical newline', ['a', '  x: 1😀 +', '  y: 2', '']],
        ['indented', 'shorthand mixin and include', ['=mix($n)', '  x: $n', 'a', '  +mix(1\uDC00)']],
    ];
    for (const [dialect, name, lines] of cases) {
        const lang = dialect === 'scss' ? scss : sassIndented;
        const doc = Text.of(lines), input = lines.join('\n');
        const state = EditorState.create({doc, extensions: config(lang.extension)});
        assert.equal(state.sliceDoc(), lines.join('|'));
        const expected = bare.configure({dialect: dialect === 'scss' ? '' : 'indented'}).parse(input);
        assert.equal(syntaxTree(complete(state)).toString(), expected.toString());
        const call = input.indexOf('f(');
        const simulation = call < 0 ? [] : [[call + 2, call + 2, false], [call + 2, call + 2, true]];
        console.log(JSON.stringify({name, dialect, lines: lines.map(units), simulation, expected: snapshot(state, simulation)}));
    }

    const overrides = scss.configure({props: [
        foldNodeProp.add({Block: () => null}),
        indentNodeProp.add({Block: () => 13, Declaration: () => 17}),
    ]});
    const overrideLines = ['a {', '  x: f(', '    2);', '  y: 4', '}'];
    const overridden = EditorState.create({doc: Text.of(overrideLines), extensions: config(overrides.extension)});
    console.log(JSON.stringify({name: 'overridden fold and indent', lines: overrideLines.map(units),
        expected: snapshot(overridden)}));

    const mixedLines = ['a{ b', '  c', ' x: 2', ''];
    const mixed = EditorState.create({doc: Text.of(mixedLines), extensions: config(sassIndented.extension)});
    console.log(JSON.stringify({name: 'mixed brace and indent recovery', lines: mixedLines.map(units),
        expected: snapshot(mixed)}));

    // Strict parsers plus precedence, one document edit and a change of dialect.
    // Bare LR rejects an invalid winner; JS state is immutable, while Rust must
    // also avoid publishing an invalid result through its transaction API.
    const scssStrict = scss.configure({strict: true});
    const alt = defineLanguageFacet({
        probe: 'alternate', commentTokens: {line: '!'}, wordChars: '@',
    });
    const indentedStrict = sassIndented.configure({strict: true, top: 'Styles', props: [
        languageDataProp.add(node => node.name === 'Styles' ? alt : undefined),
        marker.add({Styles: 7, Unit: 8}),
        styleTags({StringLiteral: tags.labelName}),
    ]});
    const noData = indentedStrict.configure({props: [languageDataProp.add(node => node.name === 'Styles' ? null : undefined)]});
    const slot = new Compartment();
    const json = jsonLanguage.configure({strict: true});
    const before = ['a {', '  x: "😀\\\uD800";', '}'];
    const after = ['x: "😀\\\uD800"', 'y: 1\uDC00px', ''];
    const state = EditorState.create({doc: Text.of(before), extensions: config([
        slot.of([json.extension, scssStrict.extension, Prec.high(scssStrict.extension)]),
        scss.data.of({probe: 'stock'}), alt.of({probe: 'installed'}),
    ])});
    const valid = state.update({changes: {from: 0, to: state.doc.length, insert: Text.of(after)},
        effects: slot.reconfigure([indentedStrict.extension, scssStrict.extension, json.extension])}).state;
    const withoutData = valid.update({effects: slot.reconfigure(noData.extension)}).state;
    const unrelated = withoutData.update({changes: {from: 0, to: valid.doc.length, insert: '{}'},
        effects: slot.reconfigure(json.extension)}).state;
    assert.equal(syntaxTree(complete(unrelated)).topNode.name, 'JsonText');
    const errors = [[indentedStrict, 'x: "😀\\\uD800"\n\0'], [scssStrict, after.join('\n')], [json, after.join('\n')]];
    const offsets = errors.map(([lang, doc]) => {
        try { lang.parser.parse(doc); } catch (e) {
            const match = /^No parse at (\d+)$/.exec(e.message);
            if (!(e instanceof SyntaxError) || !match) throw e;
            return Number(match[1]);
        }
        assert.fail('expected strict failure');
    });
    console.log(JSON.stringify({name: 'strict switches', before: before.map(units), after: after.map(units),
        rejected: units(errors[0][1]), offsets, stock: snapshot(state), configured: snapshot(valid), noData: snapshot(withoutData)}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
