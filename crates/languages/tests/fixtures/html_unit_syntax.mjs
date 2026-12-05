// node html_unit_syntax.mjs <local npm archives> > html_unit_syntax.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'html-unit-syntax-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const span = range => range ? [range.from, range.to] : null;
const emit = row => console.log(JSON.stringify(row));
try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    assert.equal(pins.get('@codemirror/lang-html').version, '6.4.12');
    assert.equal(pins.get('@lezer/html').version, '1.3.13');
    const {EditorState, Text, Compartment, Prec} = await load('@codemirror/state');
    const {cursorSyntaxLeft, cursorSyntaxRight, selectParentSyntax} = await load('@codemirror/commands');
    const {Direction} = await load('@codemirror/view');
    const {bidiIsolates, bracketMatchingHandle, defineLanguageFacet, foldable, foldNodeProp,
        forceParsing, getIndentation, indentNodeProp, IndentContext, language, languageDataProp,
        matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {parser: raw} = await load('@lezer/html');
    const {NodeProp} = await load('@lezer/common');
    const {getStyleTags, highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    const names = set => set.map(tag => {
        assert(tagNames.has(tag), `unknown tag ${tag}`);
        return tagNames.get(tag);
    });
    const stock = htmlLanguage;
    function base({dialect = '', strict = false, props = []} = {}) {
        // Lezer appends wraps. An identity wrap would leave the stock nested
        // parsers active. Replace that partial parse with the plain grammar,
        // but keep the actual CodeMirror HTML node set, not a copy of its rules.
        const decorated = stock.configure({dialect, strict, props});
        const plain = raw.configure({dialect, strict});
        plain.nodeSet = decorated.parser.nodeSet;
        assert(!plain.hasWrappers());
        return decorated.configure({wrap: (_mixed, input, fragments, ranges) =>
            plain.startParse(input, fragments, ranges)});
    }
    const direct = base();
    const data = direct.data.combine([])[0];
    emit({kind: 'metadata', pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), block: [units(data.commentTokens.block.open), units(data.commentTokens.block.close)],
        wordChars: units(data.wordChars), predicates: ['', '</', '</a', '</a>', '\ufeff\t</_A9>',
            '\r\n</a>', '</1\n', '</a>\n', '</a😀', '</a\ud800', '</a\udc00', '</aé', '</é>',
            '\u0085</a>', '</a->', '</a-', '</a ', '<a>', '</a\u0000'].map(text => [units(text), data.indentOnInput.test(text)]),
        types: direct.parser.nodeSet.types.map(type => {
            const style = getStyleTags({type, matchContext: () => false});
            return [type.id, type.name, type.isTop, type.isError, type.isSkipped, type.isAnonymous,
                type.prop(NodeProp.group) ?? null, type.prop(NodeProp.isolate) ?? null,
                type.prop(NodeProp.openedBy) ?? null, type.prop(NodeProp.closedBy) ?? null,
                !!type.prop(foldNodeProp), !!type.prop(indentNodeProp), !!type.prop(bracketMatchingHandle),
                !!type.prop(languageDataProp), style && [names(style.tags), style.opaque, style.inherit]];
        }),
    });
    const isolates = bidiIsolates({alwaysIsolate: true});
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        assert.equal(syntaxTree(view.state).length, state.doc.length);
        return view.state;
    }
    function rows(tree) {
        const result = [];
        let depth = 0;
        tree.iterate({enter(node) {
            assert(!node.tree?.prop(NodeProp.mounted), `unexpected mount: ${node.name}`);
            result.push([depth++, node.type.id, node.name, node.from, node.to]);
        }, leave() { depth--; }});
        return result;
    }
    function services(step, state, extra = {}) {
        const doc = state.doc.toString(), tree = syntaxTree(state);
        const syntax = rows(tree), highlights = [];
        assert.equal(tree.type.name, 'Document');
        assert.deepEqual(syntax, rows(raw.configure({dialect: extra.dialect}).parse(doc)));
        highlightTree(tree, {scope: type => type === tree.type, style: set => names(set).join(' ')}, (from, to, style) => {
            const last = highlights.at(-1);
            if (last && last[1] === from && last[2] === style) last[1] = to;
            else highlights.push([from, to, style]);
        });
        const lines = Array.from({length: state.doc.lines}, (_, i) => state.doc.line(i + 1));
        const folds = lines.map(line => [span(line), span(foldable(state, line.from, line.to))]);
        const points = [...new Set([0, ...Array.from(doc.matchAll(/😀|onclick|style=|return|color|&amp;/g), hit => hit.index + 1), doc.length])];
        const indent = [...new Set([...points, ...lines.flatMap(line => [line.from,
            line.from + /^\s*/.exec(line.text)[0].length])])].map(at => [at, getIndentation(state, at) ?? null]);
        const simulated = ['title=', 'return', '</section>'].flatMap(token => {
            const at = doc.indexOf(token);
            if (at < 0) return [];
            return [false, true].map(simulateDoubleBreak => {
                const cx = new IndentContext(state, {simulateBreak: at, simulateDoubleBreak,
                    overrideIndentation: pos => pos === state.doc.lineAt(at).from ? 9 : -1});
                return [at, simulateDoubleBreak, getIndentation(cx, at) ?? null];
            });
        });
        const bracketPoints = new Set(syntax.flatMap(([, , name, from, to]) =>
            ['TagName', 'StartTag', 'StartCloseTag', 'EndTag', 'SelfClosingEndTag'].includes(name) ? [from, to] : []));
        for (const hit of doc.matchAll(/[(){}\[\]]/g)) {
            bracketPoints.add(hit.index);
            bracketPoints.add(hit.index + 1);
        }
        const brackets = [...bracketPoints].flatMap(at => [-1, 1].flatMap(side => {
            const result = matchBrackets(state, at, side);
            return result ? [[at, side, [span(result.start), span(result.end), result.matched]]] : [];
        }));
        for (const at of points) assert.deepEqual(state.languageDataAt('autocomplete', at), []);
        const selection = points.map(at => {
            const selected = state.update({selection: {anchor: at}}).state;
            function run(command, read) {
                let result = null;
                command({state: selected, textDirectionAt: () => Direction.LTR, dispatch(tr) {
                    result = read(tr.state.selection.main);
                }});
                return result;
            }
            const head = range => range.head;
            return [at, run(selectParentSyntax, span), run(cursorSyntaxLeft, head), run(cursorSyntaxRight, head)];
        });
        const iso = [];
        const iter = isolates[0].create({state, visibleRanges: [{from: 0, to: doc.length}]}).decorations.iter();
        for (; iter.value; iter.next()) iso.push([iter.from, iter.to, iter.value.spec.attributes.dir]);
        emit({kind: 'service', step, ...extra, doc: units(doc), lines: lines.map(line => units(line.text)),
            syntax, highlights, folds, indent, simulated, bracketPoints: [...bracketPoints], brackets, selection, iso, points,
            regions: stock.findRegions(state).map(span),
            active: points.map(at => [-1, 1].map(side => stock.isActiveAt(state, at, side))),
            probe: points.map(at => [-1, 1].map(side => state.languageDataAt('probe', at, side))),
        });
    }
    const alternate = defineLanguageFacet({probe: 'alternate'});
    const configured = base({props: [
        languageDataProp.add(type => type.isTop ? alternate : undefined),
        foldNodeProp.add({Element: node => ({from: node.firstChild.to + 1, to: node.to - 1})}),
        indentNodeProp.add({OpenTag: () => 11}),
        NodeProp.isolate.add(type => type.name === 'AttributeValue' ? null : undefined),
        bracketMatchingHandle.add({OpenTag: node => node.getChild('StartTag')}),
        styleTags({Comment: tags.labelName}),
    ]});
    const slot = new Compartment();
    const source = ['<!doctype html><?pi 😀?>', '\t<section', ' title="אב😀\ud800 &amp; &#9;" empty=empty',
        ' style="color:red" onclick="return (42)">', '  <!-- \udc00 😀 -->',
        '  <script type="application/json">', '  {"key":[1]}\r', '  </script>',
        '  <style>p{color:red}</style>', '  <textarea>x\r\ny</textarea>',
        '  <br/><svg><path/></svg><a>😀 &bad </b></a>', '\t</section>'].join('|');
    const start = complete(EditorState.create({doc: source, extensions: [EditorState.lineSeparator.of('|'),
        slot.of([jsonLanguage, Prec.high(direct)]), stock.data.of({probe: 'stock'}),
        alternate.of({probe: 'installed'}), isolates]}));
    assert.equal(start.facet(language), direct);
    const text = start.doc.toString();
    assert.equal(text, source.replaceAll('|', '\n'));
    assert(text.includes('\r\n'));
    const pair = text.indexOf('😀', text.indexOf('title=')) + 1;
    services('stock', start, {source: units(source), separator: units('|')});
    const edit = {from: pair, to: pair + 1, insert: 'z\udc00|\r'};
    const edited = complete(start.update({changes: edit, selection: {anchor: pair},
        effects: slot.reconfigure([configured, direct, jsonLanguage])}).state);
    services('configured edit', edited, {edit: [edit.from, edit.to, units(edit.insert)]});
    assert.equal(start.doc.toString(), text);
    for (const dialect of ['', 'selfClosing', 'noMatch', 'noMatch selfClosing']) {
        const source = '<div/>\ud800</div>\r\n<div></i><p>\udc00</p></div>\r';
        services('dialect', complete(EditorState.create({doc: source, extensions: [base({dialect}), isolates]})),
            {source: units(source), dialect});
    }
    const recovering = '<a x="\udc00😀';
    services('recovering', complete(EditorState.create({doc: recovering, extensions: [direct, isolates]})),
        {source: units(recovering), dialect: ''});
    const stored = ['<main>\r', '<!-- 😀\n\ud800 -->', '  <b>\r\udc00', '  '];
    services('stored lines', complete(EditorState.create({doc: Text.of(stored), extensions: [direct, isolates]})),
        {stored: stored.map(units)});

    const strict = base({strict: true});
    const invalid = '😀\ud800<a x="';
    const valid = '<b>😀\ud800</b>';
    const switcher = new Compartment();
    const before = EditorState.create({doc: valid, extensions: [switcher.of(direct)]});
    const old = syntaxTree(before);
    const change = (insert, target) => before.update({changes: {from: 0, to: before.doc.length, insert},
        effects: switcher.reconfigure(target), selection: {anchor: 1}});
    let offset;
    const prepared = change(invalid, strict);
    assert.throws(() => prepared.state, error => {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (!(error instanceof SyntaxError) || !match) return false;
        offset = Number(match[1]);
        return true;
    });
    const after = complete(change('["😀\udc00"]', jsonLanguage).state);
    const restored = complete(after.update({changes: {from: 0, to: after.doc.length, insert: valid},
        effects: switcher.reconfigure(direct)}).state);
    assert.equal(syntaxTree(before), old);
    emit({kind: 'transaction', valid: units(valid), invalid: units(invalid), offset,
        switched: units(after.doc.toString()), top: syntaxTree(after).topNode.name,
        selection: after.selection.main.head, restored: rows(syntaxTree(restored))});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
