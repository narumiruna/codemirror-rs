// node cpp_unit_attachment.mjs <local npm archives> > cpp_unit_attachment.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'cpp-unit-attachment-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const span = range => range ? [range.from, range.to] : null;
const emit = row => console.log(JSON.stringify(row));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@lezer/cpp').version, '1.1.6');
    assert.equal(pins.get('@codemirror/lang-cpp').version, '6.0.3');
    const {EditorState, Compartment, Prec} = await load('@codemirror/state');
    const {defineLanguageFacet, foldable, foldNodeProp, forceParsing, getIndentation, indentNodeProp,
        IndentContext, language, languageDataProp, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {cppLanguage} = await load('@codemirror/lang-cpp');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const strict = cppLanguage.configure({strict: true});
    const json = jsonLanguage.configure({strict: true});
    const alternate = defineLanguageFacet({probe: 'alternate'});
    const configured = strict.configure({props: [
        languageDataProp.add(type => type.isTop ? alternate : undefined),
        foldNodeProp.add(type => type.name === 'CompoundStatement' ? node => ({from: node.from + 2, to: node.to - 1}) :
            type.name === 'BlockComment' ? null : undefined),
        indentNodeProp.add(type => type.name === 'CompoundStatement' ? () => 11 :
            type.name === 'BlockComment' ? null : undefined),
        NodeProp.closedBy.add({'(': [']']}),
        styleTags({String: tags.labelName}),
    ]}, 'configured C++');

    function complete(state) {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        assert.equal(syntaxTree(view.state).length, state.doc.length);
        return view.state;
    }
    const predicates = ['', '{', ' \t}', '\ufeffcase ', '\rcase ', 'case', 'case\t',
        'case  ', 'case x', ' default:', 'default :', 'default: ', '\u0085}', '\ud800}',
        '}\n', ' } ', '{}', '\u2028\u00a0{'];
    const data = strict.data.combine([])[0];
    emit({kind: 'metadata', line: units(data.commentTokens.line),
        block: [units(data.commentTokens.block.open), units(data.commentTokens.block.close)],
        prefixes: data.closeBrackets.stringPrefixes.map(units),
        predicates: predicates.map(text => [units(text), data.indentOnInput.test(text)]),
        foldTerms: strict.parser.nodeSet.types.filter(type => type.prop(foldNodeProp)).map(type => type.id),
        indentTerms: strict.parser.nodeSet.types.filter(type => type.prop(indentNodeProp)).map(type => type.id),
    });

    const styles = [...Object.entries(tags).filter(([, tag]) => typeof tag !== 'function'),
        ...['standard', 'special', 'definition', 'function'].flatMap(modifier =>
            ['typeName', 'string', 'name', 'propertyName', 'variableName'].map(name =>
                [`${name}.${modifier}`, tags[modifier](tags[name])])),
        ['variableName.definition.function', tags.function(tags.definition(tags.variableName))],
    ];
    function serviceRow(step, state, extra = {}) {
        const doc = state.doc.toString(), pair = doc.indexOf('😀') + 1;
        const points = [0, pair, doc.length];
        const rows = [];
        let depth = 0;
        syntaxTree(state).iterate({
            enter(node) { rows.push([depth++, node.type.id, node.name, node.from, node.to, node.type.isError]); },
            leave() { depth--; },
        });
        const brackets = units(doc).flatMap((unit, at) => '()[]{}'.includes(String.fromCharCode(unit)) ?
            [[at, 1], [at + 1, -1]] : []).map(([at, side]) => {
            const result = matchBrackets(state, at, side);
            return [at, side, result ? [span(result.start), span(result.end), result.matched] : null];
        });
        const lines = Array.from({length: state.doc.lines}, (_, i) => state.doc.line(i + 1));
        const folds = lines.map(line => [span(line), span(foldable(state, line.from, line.to))]);
        const indent = Array.from({length: doc.length + 1}, (_, at) =>
            getIndentation(new IndentContext(state), at) ?? null);
        const simulateIndent = brackets.filter(([at, side]) => side === 1 && ')}]'.includes(doc[at]))
            .flatMap(([at]) => [false, true].map(double => [at, double,
                getIndentation(new IndentContext(state, {simulateBreak: at, simulateDoubleBreak: double}), at) ?? null]));
        const highlights = [];
        highlightTree(syntaxTree(state), {style: set => set.map(tag => {
            const entry = styles.find(([, known]) => known === tag);
            assert(entry, `unexpected highlight tag ${tag}`);
            return entry[0];
        }).sort().join(' ')}, (from, to, style) => highlights.push([from, to, style]));
        const row = {kind: 'service', step, points, ...extra, name: state.facet(language).name, rows,
            doc: units(doc), lines: lines.length, regions: cppLanguage.findRegions(state).map(span),
            active: points.map(at => [-1, 1].map(side => cppLanguage.isActiveAt(state, at, side))),
            probe: points.map(at => [-1, 1].map(side => state.languageDataAt('probe', at, side))),
            brackets, folds, indent, simulateIndent, highlights};
        emit(row);
        return row;
    }
    const source = [
        '/* 😀\r', '  comment */', '#include <stdint.h>', '#define N 2',
        'namespace demo {', 'enum E {', '  A, B', '};',
        'struct S {', '  int member;', '};',
        'int f(int n) {', '  const char *text = "😀()\\n";',
        '  const char *raw = u8R"tag(😀\ud800\r', 'raw body )tag";',
        '  int nums[] = {', '    N, n', '  };',
        '  int sum = (n +', '    N);', '  if (n)', '    {', '      ++sum;', '    }',
        '  else', '    --sum;', '  try', '    {', '      f(n);', '    }', '  catch (...) {', '    throw;', '  }',
        '  switch (sum) {', '    case 1:', '      break;', '    default:', '      goto exit;', '  }',
        '  exit:', '    return', '      nums[0] + sum;', '}', '}',
    ].join('|');
    const slot = new Compartment();
    const stock = complete(EditorState.create({doc: source, extensions: [
        EditorState.lineSeparator.of('|'), slot.of([json, Prec.high(strict), strict]),
        cppLanguage.data.of({probe: 'stock'}), alternate.of({probe: 'installed'}),
    ]}));
    assert.equal(stock.facet(language), strict);
    assert.equal(stock.doc.toString(), source.replaceAll('|', '\n'));
    const ordinary = serviceRow('stock', stock, {source: units(source)});
    const replaceAt = stock.doc.toString().lastIndexOf('😀') + 1;
    const edit = {from: replaceAt, to: replaceAt + 1, insert: 'x\udc00'};
    const next = complete(stock.update({changes: edit, selection: {anchor: replaceAt},
        effects: slot.reconfigure([configured, strict, json])}).state);
    const marked = serviceRow('configured', next, {edit: [edit.from, edit.to, units(edit.insert)]});
    assert(marked.highlights.some(row => row[2] === 'labelName' && next.doc.sliceString(row[0], row[1]).startsWith('"')));
    assert.notDeepEqual(marked.folds, ordinary.folds);
    assert.notDeepEqual(marked.brackets, ordinary.brackets);
    assert.notDeepEqual(marked.indent, ordinary.indent);
    assert.deepEqual(ordinary.probe[0], [['stock', 'stock'], ['stock', 'stock']]);
    assert.deepEqual(marked.probe[0], [['installed', 'alternate', 'installed', 'alternate', 'installed', 'alternate'],
        ['installed', 'alternate', 'installed', 'alternate', 'installed', 'alternate']]);
    const recoveredSrc = 'void f() {\r\n  /* kept\r\n😀x';
    const recovery = complete(EditorState.create({doc: recoveredSrc, extensions: cppLanguage}));
    const recovered = serviceRow('recovered', recovery, {source: units(recoveredSrc)});
    assert(recovered.rows.some(row => row[5]));
    assert(recovered.folds.some(([, range]) => range && range[1] === recovery.doc.length - 2));

    const parsers = {cpp: strict, json, bare: []};
    const cppDoc = 'int f() { const char *s = R"(😀\ud800)"; return 0; }', jsonDoc = '["😀"]';
    function run(from, to, doc, insert, hook = null) {
        const slot = new Compartment();
        const extensions = [slot.of(parsers[from])];
        if (hook === 'reject-change') extensions.push(EditorState.changeFilter.of(() => false));
        if (hook === 'read-state') extensions.push(EditorState.transactionFilter.of(tr => {
            void tr.state;
            return tr;
        }));
        const start = EditorState.create({doc, extensions});
        const startTree = syntaxTree(start);
        let phase = 'prepare', outcome;
        try {
            const tr = start.update({changes: insert === null ? undefined : {from: 0, to: start.doc.length, insert},
                selection: {anchor: 1}, effects: slot.reconfigure(parsers[to])});
            phase = 'state';
            const state = complete(tr.state);
            assert.equal(state.facet(language), to === 'bare' ? null : parsers[to]);
            outcome = {root: to === 'bare' ? null : syntaxTree(state).topNode.name, doc: units(state.doc.toString())};
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) throw error;
            outcome = {phase, offset: Number(match[1])};
        }
        assert.equal(start.doc.toString(), doc);
        assert.equal(start.selection.main.head, 0);
        assert.equal(syntaxTree(start), startTree);
        emit({kind: 'switch', from, to, start: units(doc), insert: insert === null ? null : units(insert), hook, outcome});
    }
    for (const [from, to, doc, valid, invalid] of [
        ['json', 'cpp', jsonDoc, cppDoc, cppDoc + ' @'],
        ['cpp', 'json', cppDoc, jsonDoc, '["😀", ]'],
    ]) {
        run(from, to, doc, valid);
        run(from, to, doc, null);
        run(from, to, doc, invalid);
        run(from, to, doc, valid, 'reject-change');
        run(from, to, doc, invalid, 'read-state');
    }
    run('bare', 'cpp', jsonDoc, cppDoc);
    run('bare', 'cpp', '', cppDoc);
    run('cpp', 'cpp', cppDoc, cppDoc + ' @');
    run('cpp', 'bare', cppDoc, '😀\udc00');
    try {
        EditorState.create({doc: cppDoc + ' @', extensions: strict});
        assert.fail('strict C++ accepted invalid initial text');
    } catch (error) {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (!(error instanceof SyntaxError) || !match) throw error;
        emit({kind: 'initial-error', doc: units(cppDoc + ' @'), offset: Number(match[1])});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
