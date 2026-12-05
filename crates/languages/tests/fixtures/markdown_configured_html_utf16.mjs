// node markdown_configured_html_utf16.mjs <offline archive root> > markdown_configured_html_utf16.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-configured-html.'));
const bounds = ({from, to}) => [from, to];
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {markdown, commonmarkLanguage} = await load('@codemirror/lang-markdown');
    const {html, htmlLanguage} = await load('@codemirror/lang-html');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {EditorState, Text} = await load('@codemirror/state');
    const {DocInput, LanguageSupport, defineLanguageFacet, language, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {EditorView} = await load('@codemirror/view');
    const {IterMode, NodeProp} = await load('@lezer/common');

    const jsonParser = jsonLanguage.parser.configure({strict: true});
    const options = {selfClosingTags: true, nestedLanguages: [
        {tag: 'script', attrs: attrs => attrs.type === 'application/json', parser: jsonParser},
    ]};
    const base = html({...options, autoCloseTags: false, extraTags: {'x-local': {attrs: {'data-local': null}}}});
    const noSupport = new LanguageSupport(base.language, []);
    const parse = (bundle, lines) => bundle.language.parser.parse(new DocInput(Text.of(lines)));
    const nodes = tree => {
        const result = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) { result.push(node.name); }});
        return result;
    };
    const overlays = tree => {
        const result = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (mount) result.push({kind: node.name, ranges: mount.overlay.map(({from, to}) =>
                [node.from + from, node.from + to]), nodes: nodes(mount.tree)});
        }});
        return result;
    };
    const lines = ['>> <script type="application/json">', '>> {"x":', '>>   [1]}', '>> </script>', '',
        '> <style>', '> p {', '>   color: red;', '> }', '> </style>', '',
        '> <script lang="ts">', '> const n:', '>   number = 1;', '> </script>', '',
        'Prose <x-local/> and </other>.', '', '<!-- comment \ud800😀\udc00 -->'];
    const doc = Text.of(lines);
    const configured = markdown({htmlTagLanguage: base});
    const stock = markdown();
    const customTree = parse(configured, lines);
    assert.deepEqual(nodes(customTree), nodes(parse(stock, lines)));
    assert.deepEqual(overlays(customTree), overlays(parse(markdown({htmlTagLanguage: noSupport}), lines)));
    assert(overlays(customTree).some(mount => mount.nodes.includes('SelfClosingTag')));
    assert(overlays(customTree).some(mount => mount.nodes.includes('MismatchedCloseTag')));
    assert(!overlays(parse(stock, lines)).some(mount => mount.nodes.includes('MismatchedCloseTag')));
    assert.deepEqual(overlays(customTree).map(mount => mount.kind), ['HTMLBlock', 'HTMLBlock', 'HTMLBlock', 'HTMLTag', 'HTMLTag', 'CommentBlock']);
    assert(overlays(customTree)[0].ranges.length > 1);

    const facets = [[commonmarkLanguage, 'md'], [htmlLanguage, 'html'], [jsonLanguage, 'json'],
        [cssLanguage, 'css'], [javascriptLanguage, 'js']];
    const state = EditorState.create({doc, extensions: [configured,
        ...facets.map(([lang, name]) => lang.data.of({owner: name}))]});
    assert.equal(state.facet(language), configured.language);
    const at = text => doc.toString().indexOf(text);
    const owners = (state, at) => [-1, 1].map(side => state.languageDataAt('owner', at, side));
    const data = [];
    function checkOwners(pos, before, after = before) {
        const actual = owners(state, pos);
        assert.deepEqual(actual, [[before], [after]], `owner at ${pos}`);
        data.push([pos, ...actual]);
    }
    for (const [text, name] of [['"x', 'json'], ['color:', 'css'], ['number', 'js'], ['Prose', 'md'], ['comment', 'html']]) {
        checkOwners(at(text) + 1, name);
    }
    const gap = at('>>   [1]');
    checkOwners(gap, 'json', 'md');
    checkOwners(gap + 1, 'md');
    checkOwners(gap + 2, 'md', 'json');
    checkOwners(at('😀') + 1, 'html');
    const regions = Object.fromEntries(facets.map(([lang, name]) => [name, lang.findRegions(state).map(bounds)]));
    assert.deepEqual(regions.html, overlays(customTree).flatMap(mount => mount.ranges));
    assert(regions.json[0][0] < gap && regions.json[0][1] > gap);
    assert.equal(syntaxTree(state.update({selection: {anchor: gap}}).state), syntaxTree(state));
    const mounts = [];
    customTree.iterate({mode: IterMode.IgnoreMounts, enter(host) {
        const html = host.tree?.prop(NodeProp.mounted);
        if (!html) return;
        const origin = host.from + html.overlay[0].from;
        html.tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            const from = origin + node.from, to = origin + node.to;
            assert.equal(mount.overlay, null);
            assert.equal(mount.tree.length, to - from);
            const included = html.overlay.map(part => [Math.max(from, host.from + part.from), Math.min(to, host.from + part.to)])
                .filter(([a, b]) => a < b);
            mounts.push([mount.tree.type.name, [from, to], included]);
        }});
    }});

    const customFacet = defineLanguageFacet({owner: 'custom'});
    const rootChanged = base.language.configure({props: [languageDataProp.add(type => type.isTop ? customFacet : undefined)]});
    const rootRemoved = base.language.configure({props: [languageDataProp.add(type => type.isTop ? null : undefined)]});
    for (const [parser, expected] of [[rootChanged, ['custom']], [rootRemoved, []]]) {
        const editor = EditorState.create({doc, extensions: markdown({htmlTagLanguage: new LanguageSupport(parser)})});
        assert.deepEqual(owners(editor, at('comment') + 1), [expected, expected]);
        assert.deepEqual(htmlLanguage.findRegions(editor), []);
        assert.deepEqual(jsonLanguage.findRegions(editor).map(bounds), regions.json);
    }

    const cssRoot = base.language.configure({props: [languageDataProp.add(type => type.isTop ? cssLanguage.data : undefined)]});
    const cssState = EditorState.create({doc, extensions: markdown({htmlTagLanguage: new LanguageSupport(cssRoot)})});
    assert.deepEqual(cssLanguage.findRegions(cssState).map(bounds), regions.html);
    assert.deepEqual(jsonLanguage.findRegions(cssState).map(bounds), regions.json);

    const completeDoc = Text.of(['<div >x</div>', '', 'prose <x-lo']);
    const complete = async (bundle, pos) => {
        const editor = EditorState.create({doc: completeDoc, extensions: bundle});
        const sources = editor.languageDataAt('autocomplete', pos, -1);
        return Promise.all(sources.map(source => source(new CompletionContext(editor, pos, true))));
    };
    const schema = markdown({htmlTagLanguage: html({...options, extraGlobalAttributes: {'data-local': null}})});
    const bare = markdown({htmlTagLanguage: noSupport});
    assert((await complete(schema, 5)).some(result => result?.options.some(option => option.label === 'data-local')));
    assert.deepEqual(await complete(bare, 5), []);
    assert(!(await complete(schema, completeDoc.length)).some(result => result?.options.some(option => option.label === '<x-local')));
    const handlers = bundle => EditorState.create({extensions: bundle}).facet(EditorView.inputHandler).length;
    assert.equal(handlers(stock), 1);
    assert.equal(handlers(configured), 0);

    const strict = markdown({htmlTagLanguage: new LanguageSupport(base.language.configure({strict: true}))});
    const invalidHtml = ['<div foo=>'];
    const invalidJson = ['> <script type="application/json">', '> {"x":', '>   nope}', '> </script>'];
    const caught = run => {
        try { run(); } catch (error) {
            assert(error instanceof SyntaxError);
            return error.message;
        }
        assert.fail('expected SyntaxError');
    };
    const failures = [];
    for (const [bundle, invalid] of [[strict, invalidHtml], [configured, invalidJson]]) {
        const direct = caught(() => parse(bundle, invalid));
        const create = caught(() => EditorState.create({doc: Text.of(invalid), extensions: bundle}));
        const before = EditorState.create({doc: 'prose', extensions: bundle});
        const tree = syntaxTree(before);
        const transaction = before.update({changes: {from: 0, to: before.doc.length, insert: Text.of(invalid)}});
        const edit = caught(() => transaction.state);
        assert.equal(syntaxTree(before), tree);
        assert.equal(before.doc.toString(), 'prose');
        assert.equal(create, direct);
        assert.equal(edit, direct);
        const offset = Number(/^No parse at (\d+)$/.exec(direct)[1]);
        failures.push({lines: invalid.map(units), offset});
    }
    console.log(JSON.stringify({pins: ['@codemirror/lang-markdown', '@codemirror/lang-html'].map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    }), lines: lines.map(units), overlays: overlays(customTree).map(({kind, ranges}) => [kind, ranges]), mounts, data, regions, failures}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
