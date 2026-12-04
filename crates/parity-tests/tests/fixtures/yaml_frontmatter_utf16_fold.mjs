// node yaml_frontmatter_utf16_fold.mjs <local npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'yaml-frontmatter-unit-fold-'));
const now = Date.now;
try {
    Date.now = () => 1;
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        assert(existsSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`)), name);
    }
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {foldable, foldNodeProp, forceParsing, syntaxTree} = await load('@codemirror/language');
    const {Compartment, EditorState, Prec} = await load('@codemirror/state');

    const wrapper = content => yamlFrontmatter({content});
    const configured = xmlLanguage.configure({props: [foldNodeProp.add({
        Element(node, state) {
            const open = node.firstChild;
            if (open?.name !== 'OpenTag') return null;
            if (node.lastChild.name !== 'CloseTag') return null;
            assert.equal(state.sliceDoc(open.from, open.from + 1), '<');
            return {from: open.to, to: node.lastChild.from + 2};
        }
    })]});
    const removed = xmlLanguage.configure({props: [foldNodeProp.add({Element: () => null})]});
    const source = [
        '---', 'title: bird', 'settings:', '  nested: [', '    "😀",', '    value', '  ]',
        '  literal: |', '    \udc00', '    x', '---', '<root note="😀"><nest>', '  <child>',
        '    😀\udc00', '  </child>', '</nest></root>',
    ].join('\n');
    const slot = new Compartment();
    const higher = new Compartment();
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 1000));
        return view.state;
    }
    const initial = complete(EditorState.create({doc: source, extensions: [slot.of(wrapper(xmlLanguage)), higher.of([])]}));
    function capture(name, state) {
        state = complete(state);
        const tree = syntaxTree(state);
        assert.equal(tree.length, state.doc.length);
        const lines = [], queries = [];
        for (let i = 1; i <= state.doc.lines; i++) {
            const line = state.doc.line(i);
            lines.push(Array.from({length: line.length}, (_, j) => line.text.charCodeAt(j)));
            queries.push([line.from, line.to]);
        }
        if (state.doc.lines === 16) {
            // Header and body mount starts/ends, a line query starting outside the body,
            // and queries resolving on either side of an XML open tag's end.
            const header = state.doc.line(2).from, headerEnd = state.doc.line(11).from;
            const body = state.doc.line(12), openEnd = body.from + body.text.indexOf('>') + 1;
            queries.push([header, header], [headerEnd, headerEnd], [body.from, body.from],
                [state.doc.length, state.doc.length], [body.from - 2, body.to],
                [body.from, openEnd - 1], [body.from, openEnd]);
        }
        const folds = queries.map(([from, to]) => {
            const result = foldable(state, from, to);
            return result ? [result.from, result.to] : null;
        });
        console.log(JSON.stringify({name, lines, queries, folds, tree: tree.toString()}));
        return folds;
    }
    const stock = capture('stock', initial);
    assert.deepEqual(stock[2], [25, 86]); // Uses state.doc.lineAt with the absolute YAML node start.
    assert.deepEqual(stock[3], [37, 61]); // YAML flow.
    assert.deepEqual(stock[11], [107, 150]); // Outermost XML element that opens on this line.
    const replacement = initial.update({effects: slot.reconfigure(wrapper(configured))}).state;
    assert.deepEqual(capture('configured', replacement)[11], [107, 152]);
    const shifted = replacement.update({changes: {from: replacement.doc.line(9).to, insert: '🦀\ud800'}}).state;
    assert.deepEqual(capture('shifted', shifted)[11], [110, 155]);
    const disabled = shifted.update({effects: slot.reconfigure(wrapper(removed))}).state;
    assert.equal(capture('removed', disabled)[11], null);
    const shadowed = disabled.update({effects: higher.reconfigure(Prec.high(removed))}).state;
    capture('shadowed', shadowed);
    const restored = shadowed.update({effects: higher.reconfigure([])}).state;
    capture('restored', restored);
    capture('retained-stock', initial);
    capture('retained-configured', replacement);
    for (const [name, doc] of [
        ['body-only', source.slice(initial.doc.line(12).from)],
        ['empty-body', source.slice(0, initial.doc.line(12).from)],
        ['empty-header', '---\n---\n' + source.slice(initial.doc.line(12).from)],
    ]) capture(name, EditorState.create({doc, extensions: wrapper(xmlLanguage)}));
    const jsonDoc = '---\nlabel: "😀"\n---\n{\n  "list": [\n    "\ud800",\n    true\n  ]\n}';
    const json = complete(EditorState.create({doc: jsonDoc, extensions: slot.of(wrapper(jsonLanguage))}));
    assert.deepEqual(capture('json-body', json).slice(3, 5), [[21, 56], [33, 41]]);
    const configuredJson = jsonLanguage.configure({props: [foldNodeProp.add({Array(node) {
        return {from: node.firstChild.to, to: node.lastChild.from + 1};
    }, Object: () => null})]});
    capture('json-configured', json.update({effects: slot.reconfigure(wrapper(configuredJson))}).state);
    capture('json-retained', json);
    capture('json-unfinished', EditorState.create({doc: jsonDoc.slice(0, -2), extensions: wrapper(jsonLanguage)}));
} finally {
    Date.now = now;
    rmSync(scratch, {recursive:true, force:true});
}
