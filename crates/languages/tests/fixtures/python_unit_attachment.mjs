// node python_unit_attachment.mjs <local npm archives> > python_unit_attachment.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'python-unit-attachment-'));
const emit = row => console.log(JSON.stringify(row));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const span = range => range ? [range.from, range.to] : null;
try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    assert.equal(pins.get('@codemirror/lang-python').version, '6.2.1');
    assert.equal(pins.get('@lezer/python').version, '1.1.20');
    const {EditorState, Compartment, Prec, Text} = await load('@codemirror/state');
    const {defineLanguageFacet, foldable, foldNodeProp, forceParsing, getIndentation, indentNodeProp,
        IndentContext, language, languageDataProp, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {pythonLanguage} = await load('@codemirror/lang-python');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {NodeProp} = await load('@lezer/common');
    const {getStyleTags, highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const strict = pythonLanguage.configure({strict: true});
    const json = jsonLanguage.configure({strict: true});
    const alternate = defineLanguageFacet({probe: 'alternate'});
    const configured = strict.configure({props: [
        languageDataProp.add(type => type.isTop ? alternate : undefined),
        foldNodeProp.add(type => type.name === 'Body' ? node => ({from: node.from + 2, to: node.to - 2}) :
            type.name === 'String' ? null : undefined),
        indentNodeProp.add(type => type.name === 'Body' ? () => 11 : type.name === 'String' ? null : undefined),
        NodeProp.closedBy.add({'(': [']']}),
        styleTags({Comment: tags.labelName}),
    ]}, 'configured Python');
    const emptyData = configured.configure({props: [languageDataProp.add(type => type.isTop ? null : undefined)]});

    function complete(state) {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        assert.equal(syntaxTree(view.state).length, state.doc.length);
        return view.state;
    }
    const plain = Object.keys(tags).filter(key => typeof tags[key] !== 'function').map(key => [tags[key], key]);
    const styles = plain.concat([
        [tags.special(tags.string), 'string:Special'], [tags.function(tags.variableName), 'variableName:Function'],
        [tags.function(tags.definition(tags.variableName)), 'variableName:Definition:Function'],
        [tags.definition(tags.className), 'className:Definition'], [tags.function(tags.propertyName), 'propertyName:Function'],
    ]);
    function tagNames(set) {
        return set.map(tag => {
            const entry = styles.find(([known]) => known === tag);
            assert(entry, `unexpected tag: ${tag}`);
            return entry[1];
        });
    }
    const data = strict.data.combine([])[0];
    emit({kind: 'metadata', pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), line: units(data.commentTokens.line), block: data.commentTokens.block ?? null,
        brackets: data.closeBrackets.brackets.map(units), prefixes: data.closeBrackets.stringPrefixes.map(units),
        predicates: ['', ' \t)', '\ufeffelse:', '\u0085]', '\u180e)', '\u2028}', '\r\n]', '}\n',
            'elif ', 'elif\t', 'except:', 'except ', 'finally:', 'case', 'case ', 'case\t:',
            'case  ::', 'case \ud800:', 'case 😀=x', 'case :x', 'case\u00a0\u0000']
            .map(text => [units(text), data.indentOnInput.test(text)]),
        types: strict.parser.nodeSet.types.map(type => {
            const style = getStyleTags({type, matchContext: () => false});
            return [type.id, type.name, type.isTop, type.isError,
                type.isSkipped, type.isAnonymous, type.prop(NodeProp.group) ?? null,
                type.prop(NodeProp.isolate) ?? null, type.prop(NodeProp.openedBy) ?? null,
                type.prop(NodeProp.closedBy) ?? null, !!type.prop(foldNodeProp), !!type.prop(indentNodeProp),
                !!type.prop(languageDataProp), style && [tagNames(style.tags), style.opaque, style.inherit]];
        }),
    });

    function services(step, state, extra = {}) {
        const doc = state.doc.toString(), tree = syntaxTree(state), rows = [], highlights = [];
        let depth = 0;
        tree.iterate({
            enter(node) { rows.push([depth++, node.type.id, node.name, node.from, node.to, node.type.isError]); },
            leave() { depth--; },
        });
        highlightTree(tree, {style: set => tagNames(set).join(' ')}, (from, to, tag) => {
            // Compare tag coverage, not whether adjacent runs were emitted separately.
            const last = highlights.at(-1);
            if (last && last[1] === from && last[2] === tag) last[1] = to;
            else highlights.push([from, to, tag]);
        });
        const lines = Array.from({length: state.doc.lines}, (_, i) => state.doc.line(i + 1));
        const folds = lines.map(line => [span(line), span(foldable(state, line.from, line.to))]);
        const pair = doc.indexOf('😀') + 1;
        const points = [...new Set([0, pair, doc.length])];
        const indent = [...new Set([...lines.flatMap(line => [line.from, line.from + /^\s*/.exec(line.text)[0].length]),
            pair, doc.lastIndexOf('😀') + 1, doc.length])]
            .map(at => [at, getIndentation(state, at) ?? null]);
        const simulated = ['0,', ']', 'else:', 'case 0:', 'next', '# tail'].flatMap(token => {
            const at = doc.indexOf(token);
            if (at < 0) return [];
            return [false, true].flatMap(simulateDoubleBreak => [false, true].map(override => {
                const cx = new IndentContext(state, {simulateBreak: at, simulateDoubleBreak,
                    overrideIndentation: override ? pos => pos === state.doc.lineAt(at).from ? 12 : -1 : undefined});
                return [at, simulateDoubleBreak, override, getIndentation(cx, at) ?? null];
            }));
        });
        const bracketPoints = new Set();
        for (let i = 0; i < doc.length; i++) if ('()[]{}'.includes(doc[i])) {
            bracketPoints.add(i);
            bracketPoints.add(i + 1);
        }
        const brackets = [...bracketPoints].flatMap(at => [-1, 1].map(side => {
            const result = matchBrackets(state, at, side);
            return [at, side, result ? [span(result.start), span(result.end), result.matched] : null];
        }));
        emit({kind: 'service', step, ...extra, name: state.facet(language).name, doc: units(doc), lines: lines.length,
            rows, highlights, folds, indent, simulated, brackets, points,
            regions: pythonLanguage.findRegions(state).map(span),
            active: points.map(at => [-1, 1].map(side => pythonLanguage.isActiveAt(state, at, side))),
            probe: points.map(at => [-1, 1].map(side => state.languageDataAt('probe', at, side))),
        });
    }
    const source = [
        '# 😀', 'class C:', '  def f(self, x=(0,', '                  1)):',
        '    if x:', '      try:', '        y = [ # comment', '          0,', '          1,', '        ]',
        '        z = r"""a\r😀\udc00', 'next ( )', 'end"""',
        '        fmt = FR"""\ud800{self.call(y[0])!r:>{x}}', 'end"""',
        '      except Exception:', '        x = (self', '             .value)', '      finally:', '        cleanup()',
        '    elif x:', '      return 1 ** 2', '    else:', '      return 0', '    # tail',
        '  match 2:', '    case 0:', '      while x:', '        pass', '      else:', '        pass',
        '        # tail', '        ', '    case _:', '      return 2',
    ].join('|');
    const slot = new Compartment();
    const stock = complete(EditorState.create({doc: source, extensions: [
        EditorState.lineSeparator.of('|'), slot.of([json, Prec.high(strict), strict]),
        pythonLanguage.data.of({probe: 'stock'}), alternate.of({probe: 'installed'}),
    ]}));
    assert.equal(stock.facet(language), strict);
    assert.equal(stock.doc.toString(), source.replaceAll('|', '\n'));
    services('stock', stock, {source: units(source), separator: units('|')});
    const at = stock.doc.toString().lastIndexOf('😀') + 1;
    const edit = {from: at, to: at + 1, insert: 'x\ud800'};
    const next = complete(stock.update({changes: edit, selection: {anchor: at},
        effects: slot.reconfigure([configured, strict, json])}).state);
    services('configured', next, {edit: [edit.from, edit.to, units(edit.insert)]});
    services('no root data', complete(next.update({effects: slot.reconfigure(emptyData)}).state));

    for (const [step, doc, recovering] of [
        ['kept CR and LF', Text.of(['# 😀\n# content', 'x = "\\😀\r\ud800"\r', 'y = {', '  0: 1', '}']), false],
        ['recovery', '# 😀\r\nx =\ny = 1\n', true],
        ['nesting at EOF', 'def f():\n\tif True:\n\t\tpass\n\t\t# tail\n\t\t', false],
        ['dedented blank lines', 'if True:\n  if True:\n    pass\n\n  # tail\n  pass\n\n', false],
        ['delimiters and loops', 'try:\n  for x in (a, b):\n    m = {"a": 1,\n         "b": 2}\n  else:\n    m = {\n      i for i in x\n    }\nexcept:\n  m = []\nelse:\n  m = [\n    i for i in x\n  ]\nfinally:\n  pass', false],
    ]) {
        const state = complete(EditorState.create({doc, extensions: recovering ? pythonLanguage : strict}));
        services(step, state, typeof doc === 'string' ? {source: units(doc)} :
            {stored: Array.from({length: doc.lines}, (_, i) => units(doc.line(i + 1).text))});
    }

    const parsers = {python: strict, permissive: pythonLanguage, json, bare: []};
    const pyDoc = 'def f():\n  return "😀\ud800"\n';
    const invalid = '# 😀\r\nx =\ny = 1\n';
    const jsonDoc = '["😀"]';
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
            outcome = {root: to === 'bare' ? null : syntaxTree(state).topNode.name,
                doc: units(state.doc.toString()), selection: state.selection.main.head};
        } catch (error) {
            outcome = {phase, offset: strictOffset(error)};
        }
        assert.equal(start.doc.toString(), doc);
        assert.equal(start.selection.main.head, 0);
        assert.equal(syntaxTree(start), startTree);
        emit({kind: 'switch', from, to, start: units(doc), insert: insert === null ? null : units(insert), hook, outcome});
    }
    function strictOffset(error) {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (!(error instanceof SyntaxError) || !match) throw error;
        return Number(match[1]);
    }
    run('json', 'python', jsonDoc, pyDoc);
    run('json', 'python', jsonDoc, invalid);
    run('json', 'python', jsonDoc, invalid, 'reject-change');
    run('json', 'python', jsonDoc, invalid, 'read-state');
    run('python', 'json', pyDoc, jsonDoc);
    run('python', 'json', pyDoc, null);
    run('python', 'python', pyDoc, invalid);
    run('python', 'bare', pyDoc, '😀\udc00');
    run('permissive', 'python', 'x =\n', pyDoc);
    run('permissive', 'python', 'x =\n', pyDoc, 'reject-change');
    run('bare', 'python', '', pyDoc);
    run('bare', 'python', 'x =\n', pyDoc);
    try {
        EditorState.create({doc: invalid, extensions: strict});
        assert.fail('strict Python accepted invalid initial text');
    } catch (error) {
        emit({kind: 'initial-error', doc: units(invalid), offset: strictOffset(error)});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
