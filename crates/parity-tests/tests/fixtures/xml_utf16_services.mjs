// node xml_utf16_services.mjs <local-archive-root> > xml_utf16_services.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'xml-utf16-services-'));
const units = s => s.split('').map(ch => ch.charCodeAt(0));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {xmlLanguage: xml} = await load('@codemirror/lang-xml');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {IndentContext, foldNodeProp, foldable, forceParsing, getIndentation, indentNodeProp,
        indentUnit, syntaxTree} = await load('@codemirror/language');
    const tag = node => node.firstChild?.getChild('TagName');
    const isN = (node, state) => {
        const name = tag(node);
        return name && state.doc.sliceString(name.from, name.to) === 'n';
    };
    const base = xml.configure({props: [
        foldNodeProp.add({Element: () => assert.fail('overridden fold rule ran')}),
        indentNodeProp.add({Element: () => assert.fail('overridden indent rule ran')}),
    ]});
    const configured = base.configure({props: [
        foldNodeProp.add({Element(node, state) {
            if (!isN(node, state)) return null;
            const source = state.doc.toString(), first = source.indexOf('😀'), last = source.indexOf('🦀');
            return first >= 0 && last > first ? {from: first + 1, to: last + 1} : null;
        }}),
        indentNodeProp.add({
            Element: cx => isN(cx.node, cx.state) ? cx.baseIndent + 9 : cx.continue(),
            Attribute: cx => cx.continue() + 7,
        }),
    ]});
    const removed = base.configure({props: [
        foldNodeProp.add(type => type.name === 'Element' ? null : undefined),
        indentNodeProp.add(type => ['Element', 'OpenTag', 'CloseTag', 'SelfClosingTag'].includes(type.name)
            ? null : undefined),
    ]});
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, view.state.doc.length, 5000));
        assert.equal(syntaxTree(view.state).length, view.state.doc.length);
        return view.state;
    }
    const fold = (state, [from, to]) => {
        const span = foldable(state, from, to);
        return span ? [span.from, span.to] : null;
    };
    for (const [name, lines, custom] of [
        ['nested folds and literal CR/LF', ['\t<r><n>😀\r', '  🦀\r\ntext', '</n>', '</r>'], true],
        ['multiline opening, self-closing and closing tags', ['\t<r', '\tattr="😀\r\nx"', '>',
            '  <leaf', '     a="y"', '  />', '  payload', '</\t', 'r>'], true],
        ['split before closing tag with ECMAScript space', ['\t  <r> \ufeff</r>']],
        ['NEL is not ECMAScript space', ['  <r>\u0085</r>']],
        ['closer at the 100-unit lookahead limit', ['  <r>' + ' '.repeat(99) + '</r>']],
        ['unfinished elements', ['\t<r>', ' <n>😀\ud800']],
        ['unfinished attribute and tag', [' \t<r>', '  <n a="😀']],
        ['wrong closing name', ['<r>', ' x', '</wrong>']],
        ['synthetic MissingCloseTag before ancestor close', ['<r>', ' <n>', '</r>']],
        ['base indent skips earlier sibling on the opening line', ['\t<r><other', '   attr="x"/><n>',
            ' z', '</n></r>'], true],
        ['no fold for XML leaf markup or an empty element', ['<r></r><leaf', ' a="x"/>', '<!--a',
            'b--><![CDATA[a', 'b]]>']],
    ]) {
        const slot = new Compartment();
        const doc = Text.of(lines), source = doc.toString();
        const stock = complete(EditorState.create({doc, extensions: [slot.of(xml), indentUnit.of('   '),
            EditorState.tabSize.of(8), EditorState.lineSeparator.of('::')]}));
        const lineRanges = lines.map((_, i) => {
            const line = doc.line(i + 1);
            return [line.from, line.to];
        });
        const folds = [...lineRanges];
        const pair = source.indexOf('😀');
        const n = source.indexOf('<n>');
        if (pair >= 0) folds.push([0, pair + 1]);
        if (n >= 0 && pair > n) folds.push([n, pair + 1], [n, lineRanges[0][1]]);
        const splits = new Set([0, doc.length, ...lineRanges.map(range => range[0])]);
        for (const marker of ['>', '😀', '\r\n']) {
            const at = source.indexOf(marker);
            if (at >= 0) splits.add(at + 1);
        }
        const options = [...splits].flatMap(at => [[at, at, false, false], [at, at, true, false]]);
        options.push(...lineRanges.map(([at]) => [at, null, false, true]));
        if (source.startsWith('\t<r\n')) options.push([lineRanges[1][0], 1, false, true]);
        const capture = state => ({
            folds: folds.map(q => fold(state, q)),
            columns: Array.from({length: doc.length + 1}, (_, at) => getIndentation(state, at)),
            options: options.map(([at, simulateBreak, simulateDoubleBreak, override]) =>
                getIndentation(new IndentContext(state, {simulateBreak, simulateDoubleBreak,
                    overrideIndentation: override ? from => from === 0 ? 11 : 5 : undefined}), at)),
        });
        const result = {name, lines: lines.map(units), folds, options, stock: capture(stock)};
        if (custom) {
            const customState = complete(stock.update({effects: slot.reconfigure(configured)}).state);
            result.configured = capture(customState);
            result.removed = capture(complete(customState.update({effects: slot.reconfigure(removed)}).state));
            assert.deepEqual(capture(stock), result.stock);
            assert.deepEqual(capture(customState), result.configured);
        }
        console.log(JSON.stringify(result));
    }
    const lines = ['<r>', '  😀', '</r>'];
    const doc = Text.of(lines);
    const strict = xml.configure({strict: true});
    const state = complete(EditorState.create({doc, extensions: strict}));
    const from = doc.line(3).from;
    let offset;
    assert.throws(() => state.update({changes: {from, to: doc.length}}).state, error => {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (!match) return false;
        offset = Number(match[1]);
        return error instanceof SyntaxError;
    });
    console.log(JSON.stringify({name: 'strict edit rejection', lines: lines.map(units), from, offset}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
