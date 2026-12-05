// node sql_utf16_attachment.mjs <local npm archives> > sql_utf16_attachment.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'sql-utf16-attachment-'));
const units = s => s.split('').map(ch => ch.charCodeAt(0));
const range = span => span ? [span.from, span.to] : null;
const now = Date.now;
try {
    const {pins, load} = pinnedModules(archives, scratch);
    // Do not allow the loader's download fallback. It verifies each SHA-512.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const sql = await load('@codemirror/lang-sql');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {IndentContext, foldable, getIndentation, indentUnit, language, languageDataProp,
        matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, tagHighlighter, tags} = await load('@lezer/highlight');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const custom = sql.SQLDialect.define({
        keywords: 'select from kind', types: 'kind dtype', builtin: 'kind probe',
        operatorChars: '+-§😀', specialVar: '@¤', identifierQuotes: '«',
        slashComments: true, hashComments: true, spaceAfterDashes: true,
        backslashEscapes: true, treatBitsAsBytes: true,
    });
    const stock = ['StandardSQL', 'PostgreSQL', 'MySQL', 'MariaSQL', 'MSSQL', 'SQLite', 'Cassandra', 'PLSQL'];
    const languages = Object.fromEntries(stock.map(name => [name, sql[name].language]));
    Object.assign(languages, {
        Custom: custom.language,
        StrictSQL: sql.MySQL.configureLanguage({strict: true}).language,
        StrictMSSQL: sql.MSSQL.configureLanguage({strict: true}).language,
        StrictCustom: custom.configureLanguage({strict: true}).language,
        JSON: jsonLanguage.configure({strict: true}),
        Lezer: lezerLanguage.configure({strict: true}),
    });
    assert.equal(languages.StrictSQL.data, languages.MySQL.data);
    assert.equal(languages.StrictSQL.parser.nodeSet.types[25], languages.MySQL.parser.nodeSet.types[25]);
    assert.notEqual(languages.MySQL.parser.nodeSet.types[25], languages.StandardSQL.parser.nodeSet.types[25]);
    const highlighter = tagHighlighter([
        ...['keyword', 'typeName', 'number', 'string', 'bool', 'null', 'name', 'lineComment',
            'blockComment', 'operator', 'punctuation', 'paren', 'brace', 'squareBracket',
            'propertyName', 'definitionKeyword', 'modifier', 'separator', 'invalid'].map(name => ({tag: tags[name], class: name})),
        {tag: tags.standard(tags.name), class: 'standard(name)'},
        {tag: tags.special(tags.name), class: 'special(name)'},
        {tag: tags.special(tags.string), class: 'special(string)'},
        {tag: tags.definition(tags.variableName), class: 'definition(variableName)'},
    ]);
    const entries = Object.entries(languages).filter(([name]) => !name.startsWith('Strict'));
    const extensions = list => list.map(name => languages[name]);
    const defaults = [EditorState.lineSeparator.of('\r\n'), EditorState.tabSize.of(8), indentUnit.of('   '),
        ...entries.map(([name, lang]) => lang.data.of({probe: name}))];
    Date.now = () => 1; // Finish the initial parse for these small documents.
    const emit = row => console.log(JSON.stringify(row));
    function rows(tree) {
        let depth = 0;
        const out = [];
        tree.iterate({
            enter(n) { out.push([depth++, n.type.id, n.name, n.from, n.to]); },
            leave() { depth--; },
        });
        return out;
    }
    const mode = state => Object.keys(languages).find(name => languages[name] === state.facet(language)) ?? null;
    function snapshot(state) {
        const {doc} = state, tree = syntaxTree(state), name = mode(state);
        const source = doc.toString(), scoped = name && tree.type.prop(languageDataProp) === languages[name].data;
        if (name) assert.deepEqual(rows(tree), rows(languages[name].parser.parse(source)), name);
        const at = Math.floor(doc.length / 2);
        const data = [-1, 1].map(side => {
            const lookup = key => state.languageDataAt(key, at, side);
            return {
                probe: lookup('probe'),
                comments: lookup('commentTokens').map(({line, block}) =>
                    [line ? units(line) : null, block ? [units(block.open), units(block.close)] : null]),
                close: lookup('closeBrackets').map(({brackets}) => brackets.map(units)),
                autocomplete: lookup('autocomplete').length,
            };
        });
        return {name, scoped: !!scoped, lines: doc.toJSON().map(units), units: units(source),
            selection: state.selection.main.head, nodes: name ? rows(tree) : null, data};
    }
    function services(state) {
        const {doc} = state, source = doc.toString();
        const lines = Array.from({length: doc.lines}, (_, i) => doc.line(i + 1));
        // Also clip highlights at a unit boundary within a pair, when present.
        const pair = source.indexOf('😀');
        const windows = [[0, doc.length], ...(pair < 0 ? [] : [[pair + 1, pair + 2]])];
        const highlights = windows.map(([from, to]) => {
            const spans = [];
            highlightTree(syntaxTree(state), highlighter, (start, end, cls) => spans.push([start, end, cls]), from, to);
            return spans;
        });
        const folds = lines.map(line => range(foldable(state, line.from, line.to)));
        const brackets = [undefined, {brackets: '(){}', maxScanDistance: 1}].map(config => {
            const out = [];
            for (let at = 0; at <= doc.length; at++) for (const side of [-1, 1]) {
                const match = matchBrackets(state, at, side, config);
                if (match) out.push([at, side, range(match.start), range(match.end), match.matched]);
            }
            return out;
        });
        const columns = Array.from({length: doc.length + 1}, (_, at) => getIndentation(state, at));
        const splits = new Set([0, doc.length, ...lines.map(line => line.from)]);
        if (pair >= 0) splits.add(pair + 1);
        const simulated = [...splits].flatMap(at => [false, true].map(simulateDoubleBreak => [
            at, simulateDoubleBreak, getIndentation(new IndentContext(state, {
                simulateBreak: at, simulateDoubleBreak, overrideIndentation: from => from === 0 ? 11 : 5,
            }), at),
        ]));
        return {highlights, folds, brackets, columns, simulated};
    }
    const content = {
        StandardSQL: ['\tSELECT (', '  "😀\ud800", NULL, TRUE, 5, B\'01\', E\'\udc00\', @foo)', 'FROM t;'],
        PostgreSQL: ['SELECT $tag$a\r', '😀\ud800$tag$, $$\udc00$$, _utf8\'v\', a::jsonb;'],
        MySQL: ['# a\rhidden😀\ud800', 'SELECT `id😀`, 0b01, "x\udc00" FROM t; # tail'],
        MariaSQL: ['SELECT GENERATED, group_concat(', ' `😀\ud800`), 0b01 # a\rhidden', 'FROM t;'],
        MSSQL: ['SELECT [a😀\udc00', 'b], APPROX_COUNT_DISTINCT(1), NVARCHAR, @@v;'],
        SQLite: ['PRAGMA `a😀\ud800`; SELECT :id, $\'x\udc00\', @x, ?2, .12e-3;'],
        Cassandra: ['// note😀\ud800\rhidden', 'SELECT writetime("x\udc00"), frozen FROM t;'],
        PLSQL: ["SELECT q'[a😀\udc00", "b]', Q'!x!', B'01', VARCHAR2;"],
        Custom: ['SELECT KIND, DTYPE, probe, «a\ud800😀», ¤\'x\udc00\', §\ud83d y \ude00, b\'x\\\'y\';',
            ' // note\rhidden', '# note\rhidden', 'SELECT a--b;'],
    };
    for (const [label, name, lines] of [
        ...Object.entries(content).map(([name, lines]) => ['dialect ' + name, name, lines]),
        ['empty', 'StandardSQL', ['']],
        ['recorded and literal breaks', 'StandardSQL', ['-- \ud800😀\udc00\rhidden\u2028\u2029',
            "\tSELECT '--😀', -- hidden\rstill\nkept", 'FROM t', '-- tail\rhidden']],
        ['stored LF after comment', 'StandardSQL', ["SELECT -- 😀\rstill", '2;', '']],
        ['same unit stream with literal LF after comment', 'StandardSQL', ["SELECT -- 😀\rstill\n2;", '']],
        ['statement cut inside a pair', 'StandardSQL', ["SELECT '" + 'x'.repeat(91) + "😀'", 'FROM t;']],
        ['unterminated block comment cut inside a pair', 'StandardSQL', ['/* \ud800', 'x😀z']],
        ['statement and nested comment folds', 'StandardSQL', ['\tSELECT (/* 😀', ' nested /*a*/ x */ 1), {', ' 2}', 'FROM t']],
        ['quotes and groups', 'StandardSQL', ["SELECT ('[(]😀)', { [1] }), '(same line)',", '   (', ' )', 'FROM t;']],
        ['missing group at EOF', 'StandardSQL', ["\tSELECT ( '😀' -- \ud800\rhidden", '']],
        ['recovered unmatched close', 'StandardSQL', ["SELECT (1; 2), '\u001f😀';"]],
        ['reference line covered by earlier statement', 'StandardSQL', ['\tSELECT', '  1; SELECT', '  2;', '']],
    ]) {
        const state = EditorState.create({doc: Text.of(lines), extensions: [languages[name], defaults]});
        emit({kind: 'services', label, ...snapshot(state), services: services(state)});
    }
    const slot = new Compartment();
    const start = (names, lines, readResult = false) => EditorState.create({doc: Text.of(lines), extensions: [
        slot.of(extensions(names)), defaults, readResult ? EditorState.transactionFilter.of(tr => {
            void tr.state;
            return tr;
        }) : [],
    ]});
    let state = start(['StandardSQL'], ["\tSELECT ('😀',", '  1)', 'FROM t']);
    const retained = state;
    emit({kind: 'start', ...snapshot(state)});
    function step(label, {names, selection, change} = {}) {
        const before = syntaxTree(state);
        const next = state.update({selection: selection === undefined ? undefined : {anchor: selection},
            effects: names && slot.reconfigure(extensions(names)),
            changes: change && {from: change.from, to: change.to, insert: Text.of(change.insert)},
        }).state;
        const tree = syntaxTree(next);
        emit({kind: 'step', label, names, select: selection, change: change && {...change, insert: change.insert.map(units)},
            same: before === tree, sameRoot: before.type === tree.type, ...snapshot(next), services: services(next)});
        state = next;
    }
    const pair = state.doc.toString().indexOf('😀') + 1;
    step('selection inside a pair', {selection: pair});
    step('split the pair', {change: {from: pair, to: pair + 1, insert: ['x']}});
    step('same SQL beats strict neighbor', {names: ['StandardSQL', 'JSON', 'StandardSQL']});
    step('replace dialect', {names: ['Custom', 'StandardSQL']});
    const jsonLines = ['[', ' ["😀"]', ']'];
    assert.throws(() => languages.StrictMSSQL.parser.parse(jsonLines.join('\n')), SyntaxError);
    step('JSON beats inactive strict SQL', {names: ['JSON', 'StrictMSSQL'],
        change: {from: 0, to: state.doc.length, insert: jsonLines}});
    step('strict SQL parses edited document', {names: ['StrictSQL', 'JSON'],
        change: {from: 0, to: state.doc.length, insert: ['# 😀\ud800\rhidden', 'SELECT (1,', '2);']}});
    step('switch recovery on without an edit', {names: ['MySQL']});
    step('switch recovery off without an edit', {names: ['StrictSQL']});
    step('switch to recovery and leave a group open', {names: ['MySQL'],
        change: {from: state.doc.length - 2, to: state.doc.length - 1, insert: ['']}});
    step('strict Lezer parses edited document', {names: ['Lezer', 'StrictSQL'],
        change: {from: 0, to: state.doc.length, insert: ['@top T { "😀" }']}});
    step('detach', {names: []});
    step('empty strict SQL from bare', {names: ['StrictSQL'],
        change: {from: 0, to: state.doc.length, insert: ['']}});
    emit({kind: 'retained', ...snapshot(retained)});

    for (const [from, to, before, invalid] of [
        [['JSON'], ['StrictSQL'], ['[]'], ['-- \ud800\rhidden', 'SELECT (1']],
        [['JSON', 'StrictSQL'], ['StrictSQL'], ['[]'], ['SELECT (', "'😀'; 2)"]],
        [['StrictSQL'], ['StrictSQL'], ['SELECT 1'], ['SELECT (1']],
        [[], ['StrictCustom'], [''], ["SELECT '😀', 😁;"]],
        [['MySQL'], ['Lezer'], ['SELECT 1'], ['@top T { "😀" =']],
    ]) for (const readResult of [false, true]) {
        const startState = start(from, before, readResult), beforeTree = syntaxTree(startState);
        let phase = 'prepare';
        let result;
        try {
            const tr = startState.update({
                changes: {from: 0, to: startState.doc.length, insert: Text.of(invalid)},
                effects: slot.reconfigure(extensions(to)),
            });
            phase = 'result';
            void tr.state;
            assert.fail('expected a strict parse failure');
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) throw error;
            result = {phase, offset: Number(match[1])};
        }
        assert.equal(syntaxTree(startState), beforeTree);
        assert.deepEqual(startState.doc.toJSON(), before);
        emit({kind: 'reject', from, to, before: before.map(units), invalid: invalid.map(units), readResult, result});
    }
} finally {
    Date.now = now;
    rmSync(scratch, {recursive: true, force: true});
}
