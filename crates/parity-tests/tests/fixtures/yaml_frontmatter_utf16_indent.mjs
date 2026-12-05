// node yaml_frontmatter_utf16_indent.mjs <local npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'yaml-frontmatter-unit-indent-'));
const now = Date.now;
try {
    Date.now = () => 1;
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        assert(existsSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`)), name);
    }
    const {yamlFrontmatter, yamlLanguage} = await load('@codemirror/lang-yaml');
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {parseMixed} = await load('@lezer/common');
    const {forceParsing, getIndentation, IndentContext, indentNodeProp, indentUnit, syntaxTree} = await load('@codemirror/language');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');

    const yaml = yamlLanguage.configure({props: [indentNodeProp.add({
        Stream: cx => cx.continue() + 18,
        FlowSequence: cx => {
            assert.equal(cx.state.sliceDoc(cx.node.from, cx.node.from + 1), '[');
            return cx.baseIndent + 9;
        },
        QuotedLiteral: cx => cx.continue() + 7,
    })]});
    const xml = xmlLanguage.configure({props: [indentNodeProp.add({
        Document: cx => cx.continue() + 17,
        Element: cx => {
            assert.equal(cx.state.sliceDoc(cx.node.from, cx.node.from + 1), '<');
            return cx.lineIndent(cx.node.from) + cx.unit + 5;
        },
        OpenTag: cx => cx.continue() + 7,
    })]});
    const stock = yamlFrontmatter({content: xmlLanguage}).language;
    // yamlFrontmatter uses stock YAML. Add a second direct parseMixed wrapper to
    // replace that mount with the configured YAML parser, not a standalone extension.
    const configured = yamlFrontmatter({content: xml}).language.configure({
        wrap: parseMixed(node => node.name === 'FrontmatterContent' ? {parser: yaml.parser} : null),
    });
    const slot = new Compartment();
    const create = (doc, language) => EditorState.create({doc, extensions: [
        language, indentUnit.of('   '), EditorState.tabSize.of(8), EditorState.lineSeparator.of('::'),
    ]});
    const complete = state => {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 1000));
        return view.state;
    };
    function capture(name, state, extra = []) {
        const doc = state.doc;
        assert.equal(syntaxTree(state).length, doc.length);
        const lines = [], options = [...extra];
        for (let n = 1; n <= doc.lines; n++) {
            const line = doc.line(n);
            lines.push(Array.from({length: line.length}, (_, j) => line.text.charCodeAt(j)));
        }
        const columns = Array.from({length: doc.length + 1}, (_, pos) => getIndentation(state, pos));
        const adjusted = options.map(([pos, simulateBreak, simulateDoubleBreak, useOverride]) =>
            getIndentation(new IndentContext(state, {
                simulateBreak, simulateDoubleBreak,
                overrideIndentation: useOverride ? start => 5 + start % 13 : undefined,
            }), pos));
        console.log(JSON.stringify({name, lines, columns, options, adjusted}));
        return columns;
    }
    const initial = complete(create(Text.of([
        '---', 'title: bird', 'settings:', '  nested: [', '    "🦀",', '    value', '  ]',
        '  vacant: [  ]', '  literal: |', '    \ud800 text', '---', '  <root note="😀">',
        '    <child a="x">', '      \udc00', '    </child>', '  </root>',
    ]), slot.of(stock)));
    const options = state => {
        const line = n => state.doc.line(n);
        const yamlClose = line(7).from, xmlClose = line(15).from;
        const yamlOpen = line(4).to, xmlTag = line(12).from + 12;
        return [
            [yamlClose, yamlClose, false, false], [yamlClose, yamlClose, true, false],
            [xmlClose, xmlClose, false, false], [xmlClose, xmlClose, true, false],
            [line(5).from, yamlOpen, false, true], [xmlTag, xmlTag, false, true],
            [line(14).from, null, false, true],
        ];
    };
    const columns = capture('stock', initial, options(initial));
    const doc = initial.doc;
    assert.deepEqual(columns.slice(doc.line(2).from - 1, doc.line(2).from + 2), [0, 0, 0]);
    assert.deepEqual(columns.slice(doc.line(11).from - 1, doc.line(11).from + 2), [4, 0, 0]);
    assert.deepEqual(columns.slice(doc.line(12).from - 1, doc.line(12).from + 2), [0, 0, 0]);
    assert.equal(columns.at(-1), 0);

    const replacement = complete(initial.update({effects: slot.reconfigure(configured)}).state);
    const custom = capture('configured', replacement, options(replacement));
    assert.equal(custom[doc.line(2).from + 1], 18); // Stream continues to the outer default.
    assert.equal(custom[doc.line(5).from + 6], 18); // QuotedLiteral -> FlowSequence -> base indent.
    assert.deepEqual(custom.slice(doc.line(12).from - 1, doc.line(12).from + 2), [0, 0, 17]);
    const at = replacement.doc.line(10).to;
    const shifted = complete(replacement.update({changes: {from: at, insert: '🦀\ud800'}}).state);
    capture('shifted', shifted, options(shifted));
    // Re-query prior immutable states after reconfiguration and the edit.
    capture('retained-stock', initial, options(initial));
    capture('retained-configured', replacement, options(replacement));

    for (const [name, lines] of [
        ['unfinished', ['---', 'values: [', '  "😀\udc00",', '---', '\t<root>', '    <child>', '      text']],
        ['unterminated-header', ['---', 'values: [']],
        ['body-only', ['  <root>', '    <child/>', '  </root>']],
        ['empty-header', ['---', '---', '  <root/>']],
        ['empty-body', ['---', 'x: [one]', '---', '']],
        ['empty-document', ['']],
    ]) {
        const state = complete(create(Text.of(lines), stock));
        const got = capture(name, state);
        if (name === 'unfinished') {
            const seam = state.doc.line(4).from;
            // The unfinished pass prepends a YAML flow at the closing dash,
            // but not inside that dash line. It also recovers the left XML at EOF.
            assert.deepEqual(got.slice(seam - 1, seam + 2), [3, 3, 0]);
            assert.equal(got.at(-1), 7);
        } else if (name === 'unterminated-header') {
            assert.equal(got.at(-1), 3);
        }
    }
} finally {
    Date.now = now;
    rmSync(scratch, {recursive: true, force: true});
}
