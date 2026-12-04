// node rust_unit_attachment.mjs <local npm archives> > rust_unit_attachment.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'rust-unit-attachment-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const span = range => range ? [range.from, range.to] : null;
const emit = row => console.log(JSON.stringify(row));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@codemirror/lang-rust').version, '6.0.2');
    assert.equal(pins.get('@lezer/rust').version, '1.0.3');
    const {EditorState, Compartment, Prec} = await load('@codemirror/state');
    const {defineLanguageFacet, foldable, foldNodeProp, forceParsing, getIndentation, indentNodeProp,
        IndentContext, language, languageDataProp, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {rustLanguage} = await load('@codemirror/lang-rust');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const strict = rustLanguage.configure({strict: true});
    const json = jsonLanguage.configure({strict: true});
    const alternate = defineLanguageFacet({probe: 'alternate'});
    const configured = strict.configure({props: [
        languageDataProp.add(type => type.isTop ? alternate : undefined),
        foldNodeProp.add(type => type.name === 'Block' ? node => ({from: node.from + 2, to: node.to - 1}) :
            type.name === 'BlockComment' ? null : undefined),
        indentNodeProp.add(type => type.name === 'Block' ? () => 11 : type.name === 'String' ? null : undefined),
        NodeProp.closedBy.add({'(': [']']}),
        styleTags({String: tags.labelName}),
    ]}, 'configured Rust');

    function complete(state) {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        assert.equal(syntaxTree(view.state).length, state.doc.length);
        return view.state;
    }
    function snapshot(state, points) {
        const active = state.facet(language), rows = [];
        let depth = 0;
        if (active) syntaxTree(state).iterate({
            enter(node) { rows.push([depth++, node.type.id, node.name, node.from, node.to, node.type.isError]); },
            leave() { depth--; },
        });
        return {name: active?.name ?? null, rows, doc: units(state.doc.toString()), lines: state.doc.lines,
            regions: rustLanguage.findRegions(state).map(span),
            active: points.map(at => [-1, 1].map(side => rustLanguage.isActiveAt(state, at, side))),
            probe: points.map(at => [-1, 1].map(side => state.languageDataAt('probe', at, side))),
        };
    }
    const predicates = ['', '{', ' \t}', '\ufeff{', '\r{', '\u0085}', '\ud800}', ' } ', '{}'];
    const data = strict.data.combine([])[0];
    emit({kind: 'metadata', line: units(data.commentTokens.line),
        block: [units(data.commentTokens.block.open), units(data.commentTokens.block.close)],
        prefixes: data.closeBrackets.stringPrefixes.map(units),
        predicates: predicates.map(text => [units(text), data.indentOnInput.test(text)]),
        foldTerms: strict.parser.nodeSet.types.filter(type => type.prop(foldNodeProp)).map(type => type.id),
        indentTerms: strict.parser.nodeSet.types.filter(type => type.prop(indentNodeProp)).map(type => type.id),
    });

    function serviceRow(step, state, extra = {}) {
        const doc = state.doc.toString(), pair = doc.indexOf('😀') + 1;
        const points = [0, pair, doc.length];
        const delimiters = [['{', 0], ['(1 +', 0], ['2);', 2], ['{ }', 0], ['😀()', 2]].flatMap(([token, offset]) => {
            const at = doc.indexOf(token);
            return at < 0 ? [] : [at + offset];
        });
        const brackets = delimiters.flatMap(at => [-1, 1].map(side => {
            const result = matchBrackets(state, at, side);
            return [at, side, result ? [span(result.start), span(result.end), result.matched] : null];
        }));
        const lines = Array.from({length: state.doc.lines}, (_, i) => state.doc.line(i + 1));
        const folds = lines.map(line => [span(line), span(foldable(state, line.from, line.to))]);
        const indentPoints = new Set([...lines.map(line => line.from), pair, doc.lastIndexOf('😀') + 1, doc.length]);
        const indent = [...indentPoints].map(at => [at, getIndentation(new IndentContext(state), at) ?? null]);
        const highlights = [];
        const styles = [[tags.labelName, 'labelName'], [tags.string, 'string'],
            [tags.special(tags.string), 'special string'], [tags.blockComment, 'blockComment']];
        highlightTree(syntaxTree(state), {style: set => styles.find(([tag]) => set.includes(tag))?.[1]},
            (from, to, style) => highlights.push([from, to, style]));
        const row = {kind: 'service', step, points, ...extra, ...snapshot(state, points), brackets, folds, indent, highlights};
        emit(row);
        return row;
    }
    const source = [
        '/* 😀\r', '  comment */', '#[allow(dead_code)]', 'fn demo() {',
        '  let text = "a😀()', 'next";', '  let raw = br#"x😀\ud800"#;',
        '  let n = (1 +', '     2);', '  if true', '  {', '    let z = match n {',
        '      0 =>', '         1,', '      _ => 2', '    };', '  }', '  else {', '    { }', '  }', '}',
    ].join('|');
    const slot = new Compartment();
    const stock = complete(EditorState.create({doc: source, extensions: [
        EditorState.lineSeparator.of('|'), slot.of([json, Prec.high(strict), strict]),
        rustLanguage.data.of({probe: 'stock'}), alternate.of({probe: 'installed'}),
    ]}));
    assert.equal(stock.facet(language), strict);
    assert.equal(stock.doc.toString(), source.replaceAll('|', '\n'));
    const ordinary = serviceRow('stock', stock, {source: units(source)});
    const replaceAt = stock.doc.toString().lastIndexOf('😀') + 1;
    const edit = {from: replaceAt, to: replaceAt + 1, insert: 'x\udc00'};
    const next = complete(stock.update({changes: edit, selection: {anchor: replaceAt},
        effects: slot.reconfigure([configured, strict, json])}).state);
    const marked = serviceRow('configured', next, {edit: [edit.from, edit.to, units(edit.insert)]});
    assert(marked.highlights.some(row => row[2] === 'labelName'));
    assert.notDeepEqual(marked.folds, ordinary.folds);
    assert.notDeepEqual(marked.brackets, ordinary.brackets);
    assert.notDeepEqual(marked.indent, ordinary.indent);
    const recoveredSrc = 'fn f() {\r\n  /* kept\r\n😀x';
    const recovery = complete(EditorState.create({doc: recoveredSrc, extensions: rustLanguage}));
    const recovered = serviceRow('recovered', recovery, {source: units(recoveredSrc)});
    assert(recovered.rows.some(row => row[5]));

    const parsers = {rust: strict, json, bare: []};
    const rustDoc = 'fn f() { let s = r"😀\ud800"; }', jsonDoc = '["😀"]';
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
        ['json', 'rust', jsonDoc, rustDoc, rustDoc + ' @'],
        ['rust', 'json', rustDoc, jsonDoc, '["😀", ]'],
    ]) {
        run(from, to, doc, valid);
        run(from, to, doc, null);
        run(from, to, doc, invalid);
        run(from, to, doc, valid, 'reject-change');
        run(from, to, doc, invalid, 'read-state');
    }
    run('bare', 'rust', jsonDoc, rustDoc);
    run('bare', 'rust', '', rustDoc);
    run('rust', 'rust', rustDoc, rustDoc + ' @');
    run('rust', 'bare', rustDoc, '😀\udc00');
    try {
        EditorState.create({doc: rustDoc + ' @', extensions: strict});
        assert.fail('strict Rust accepted invalid initial text');
    } catch (error) {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (!(error instanceof SyntaxError) || !match) throw error;
        emit({kind: 'initial-error', doc: units(rustDoc + ' @'), offset: Number(match[1])});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
