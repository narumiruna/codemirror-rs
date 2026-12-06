// node javascript_unit_attachment.mjs <local npm archives> > javascript_unit_attachment.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'javascript-unit-oracle.'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const span = range => range ? [range.from, range.to] : null;
const emit = row => console.log(JSON.stringify(row));
try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    // Prevent the shared loader from falling back to a download.
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    assert.equal(pins.get('@codemirror/lang-javascript').version, '6.2.5');
    assert.equal(pins.get('@lezer/javascript').version, '1.5.7');
    const {EditorState, Text} = await load('@codemirror/state');
    const {bracketMatchingHandle, defineLanguageFacet, foldable, foldNodeProp, forceParsing, getIndentation,
        indentNodeProp, IndentContext, languageDataProp, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {javascriptLanguage, typescriptLanguage, jsxLanguage, tsxLanguage} = await load('@codemirror/lang-javascript');
    const {NodeProp} = await load('@lezer/common');
    const {getStyleTags, highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const dialects = {js: javascriptLanguage, ts: typescriptLanguage, jsx: jsxLanguage, tsx: tsxLanguage};
    const plain = Object.keys(tags).filter(key => typeof tags[key] !== 'function').map(key => [tags[key], key]);
    const mods = [tags.definition, tags.function, tags.standard, tags.special];
    const styles = Array.from({length: 1 << mods.length}, (_, mask) => plain.map(([tag, name]) => {
        for (const [i, mod] of mods.entries()) if (mask & (1 << i)) {
            tag = mod(tag);
            name += ':' + ['Definition', 'Function', 'Standard', 'Special'][i];
        }
        return [tag, name];
    })).flat();
    function tagNames(set) {
        return set.map(tag => {
            const entry = styles.find(([known]) => known === tag);
            assert(entry, `unexpected tag: ${tag.id}`);
            return entry[1];
        });
    }
    const data = javascriptLanguage.data.combine([])[0];
    emit({kind: 'metadata', pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), closeBrackets: data.closeBrackets.brackets.map(units), wordChars: units(data.wordChars),
        predicates: ['', 'case ', 'case', 'default:', '}', '{', '</', ' </', '\u0085}', '\u180e}',
            '\ufeffcase ', '\t\u2028}', '}\n', '}\r\n', '</\u2029', '\ud800}']
            .map(text => [units(text), data.indentOnInput.test(text)]),
        types: javascriptLanguage.parser.nodeSet.types.map(type => {
            const style = getStyleTags({type, matchContext: () => false});
            return [type.id, type.name, type.isTop, type.isError, type.isSkipped, type.isAnonymous,
                type.prop(NodeProp.group) ?? null, type.prop(NodeProp.isolate) ?? null,
                type.prop(NodeProp.openedBy) ?? null, type.prop(NodeProp.closedBy) ?? null,
                !!type.prop(foldNodeProp), !!type.prop(indentNodeProp), !!type.prop(languageDataProp),
                style && [tagNames(style.tags), style.opaque, style.inherit]];
        }),
    });

    function services(dialect, name, doc, {strict = true, props = [], configured = false} = {}) {
        const lang = dialects[dialect].configure({strict, props});
        let state;
        try {
            state = EditorState.create({doc: Text.of(doc), extensions: lang});
        } catch (cause) {
            throw new Error(`${dialect}: ${name}`, {cause});
        }
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        const current = view.state, source = current.doc.toString(), tree = syntaxTree(current);
        assert.equal(source, doc.join('\n'));
        assert.equal(tree.length, source.length);
        const nodes = [], highlights = [];
        let depth = 0;
        tree.iterate({
            enter(node) { nodes.push([depth++, node.type.id, node.name, node.from, node.to, node.type.isError]); },
            leave() { depth--; },
        });
        highlightTree(tree, {style: set => tagNames(set).join(' ')}, (from, to, tag) => {
            const last = highlights.at(-1);
            if (last && last[1] === from && last[2] === tag) last[1] = to;
            else highlights.push([from, to, tag]);
        });
        const lines = Array.from({length: current.doc.lines}, (_, i) => current.doc.line(i + 1));
        const folds = lines.map(line => [span(line), span(foldable(current, line.from, line.to))]);
        const positions = Array.from({length: source.length + 1}, (_, pos) => pos);
        const pairs = positions.filter(pos => /[\ud800-\udbff][\udc00-\udfff]/.test(source.slice(pos - 1, pos + 1)));
        const indentPositions = dialect === 'jsx' || dialect === 'tsx' ? positions :
            [...new Set([...lines.flatMap(line => [line.from, line.from + /^\s*/.exec(line.text)[0].length]),
                ...pairs, source.length])];
        const indent = indentPositions.map(pos => [pos, getIndentation(current, pos) ?? null]);
        const simulationPoints = [...new Set(['item', '}', 'title=', '</', 'ns:attr=', 'inside', 'after', '<C', '/>',
            '</div', '<em', '<b', '    {', '>😀', '()', '{k:', '"val"', '"😀"', '</Box>'].map(token => source.indexOf(token)))];
        const simulated = simulationPoints.filter(at => at >= 0).flatMap(at => {
            return [false, true].flatMap(simulateDoubleBreak => [false, true].map(override => {
                const cx = new IndentContext(current, {simulateBreak: at, simulateDoubleBreak,
                    overrideIndentation: override ? pos => pos === current.doc.lineAt(at).from ? 12 : -1 : undefined});
                return [at, simulateDoubleBreak, override, getIndentation(cx, at) ?? null];
            }));
        });
        const brackets = positions.flatMap(pos => [-1, 1].flatMap(side => {
            const hit = matchBrackets(current, pos, side);
            return hit ? [[pos, side, [span(hit.start), span(hit.end), hit.matched]]] : [];
        }));
        const comments = [-1, 1, 0].map(side => {
            const changes = [];
            for (const pos of positions) {
                const data = current.languageDataAt('commentTokens', pos, side).map(row => [row.line ? units(row.line) : null,
                    row.block ? [units(row.block.open), units(row.block.close)] : null]);
                if (JSON.stringify(data) !== JSON.stringify(changes.at(-1)?.[1])) changes.push([pos, data]);
            }
            return changes;
        });
        emit({kind: 'service', dialect, name, strict, configured, stored: doc.map(units), nodes, highlights,
            folds, indent, simulated, brackets, comments});
    }

    const js = ['#!/usr/bin/node', '/*😀\ud800', '*/', 'function $f(item) {', '  label: if (item)', '    run(item);',
        '  else {', '    try {', '      return `😀\\n${item.call("a")}\udc00\r', 'inside`; ', '    } catch (error) {',
        '      throw new Error(error);', '    } finally {', '      after();', '    }', '  }', '  switch (item) {',
        '    case 1:', '      break;', '    default:', '      debugger;', '  }', '}',
        'class C { #x = 1; method() { return this.#x; } }', 'const obj = {', '  a: [1,', '      /a/u]', '};',
        '  const arrow = (item) =>', '    $f(item);', 'const x = a?.b / 2;'];
    const ts = ['type Box<T> = {', '  contents: T', '};', 'enum Color {', '  Red', '}',
        'interface Item {', '  x: Box<string>', '}', 'const a: Box<', 'string> = {contents: "😀"};',
        'const b = a satisfies Box<string>;'];
    const jsx = ['  const v = <div title="😀"', '      ns:attr="hi">', '    <UI.Item', '      title="a"', '    />',
        '    <svg:path/>', '    <>text😀 &amp;</>', '    {', '      item.call({k: "val"})', '    }',
        '    <em>{<b>inner</b>}</em>', '  </div>;', 'const x = true;'];
    services('js', 'functions, blocks, template, object and private property styles', js);
    services('ts', 'types and folds', ts);
    services('jsx', 'multiline tags, escapes, builtin, namespaced and member names', jsx);
    services('tsx', 'typed JSX', ['const v = <Box', '  value={item as string}', '>😀', '</Box>;']);
    services('jsx', 'JSX column after tabs and a surrogate pair', ['const v = () => {', '\treturn ["😀", <C',
        '\t\ttitle="x"', '\t/>];', '}']);
    services('jsx', 'unfinished nested JSX attributes', ['const x = <C>', '  <B', '    title=', ''], {strict: false});
    services('js', 'content LF, CR and surrogate halves', ['/*😀\udc00\n*/ let x = `\ud800`;\r', '  { let y = "😀"; }']);
    services('js', 'empty', ['']);
    services('js', 'permissive trailing comment folds inside a pair', ['/* a', '😀x'], {strict: false});
    const alternate = defineLanguageFacet({commentTokens: {line: '#'}});
    services('jsx', 'configured rows', ['/* a', '   b', '*/', 'const x = <C>{', '  item({', '    a: 1', '  })', '}</C>;'], {
        configured: true,
        props: [languageDataProp.add(type => type.name === 'Script' ? alternate : undefined),
            foldNodeProp.add(type => type.name === 'BlockComment' ? null :
                type.name === 'ObjectExpression' ? n => ({from: n.from + 1, to: n.to}) : undefined),
            indentNodeProp.add(type => type.name === 'BlockComment' ? null :
                type.name === 'ObjectExpression' ? () => 11 : undefined),
            NodeProp.closedBy.add({'(': [']']}),
            bracketMatchingHandle.add({JSXStartCloseTag: node => node.parent}),
            styleTags({BlockComment: tags.labelName, 'Property/PropertyDefinition': tags.attributeName})],
    });
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
