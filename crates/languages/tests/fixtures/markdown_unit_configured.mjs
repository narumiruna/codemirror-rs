// node markdown_unit_configured.mjs <offline archive root> > markdown_unit_configured.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-configured.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {markdown, markdownLanguage} = await load('@codemirror/lang-markdown');
    const {html, htmlLanguage} = await load('@codemirror/lang-html');
    const {css, cssLanguage} = await load('@codemirror/lang-css');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {EditorState, Text} = await load('@codemirror/state');
    const {LanguageSupport, syntaxTree} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {IterMode, NodeProp} = await load('@lezer/common');

    const htmlBase = html({autoCloseTags: false, extraGlobalAttributes: {'data-local': null}, nestedLanguages: [
        {tag: 'script', attrs: attrs => attrs.type === 'application/json', parser: jsonLanguage.parser},
    ]});
    const stockCss = EditorState.create({doc: 'a {}', extensions: css()})
        .languageDataAt('autocomplete', 2, -1)[0];
    const defaultCss = context => stockCss(context);
    const configured = markdown({base: markdownLanguage, htmlTagLanguage: htmlBase,
        defaultCodeLanguage: new LanguageSupport(cssLanguage, cssLanguage.data.of({autocomplete: defaultCss})),
        codeLanguages: word => word === 'json' ? jsonLanguage : null});
    const lines = [
        '# title', '', '| a | b |', '| --- | --- |', '| ~~cut~~ | 2 |', '', '- [x] done', '',
        '> ```json title', '> {"x":', '>   "\ud800😀\udc00"}', '> ```', '',
        '> ```unknown', '> p {', '>   background: red;', '> }', '> ```', '',
        '> <style>', '> a {', '>   color: blue;', '> }', '> </style>', '',
        '> <script type="application/json">', '> {"html":', '>   true}', '> </script>', '',
        '<div >x</div>', '', 'prose <sp',
    ];
    const doc = Text.of(lines);
    const state = EditorState.create({doc, extensions: [configured,
        ...[[markdownLanguage, 'md'], [htmlLanguage, 'html'], [cssLanguage, 'css'], [jsonLanguage, 'json']]
            .map(([lang, owner]) => lang.data.of({owner})),
    ]});
    const outer = syntaxTree(state);
    const extended = [];
    const mounts = [];
    const names = new Set(['Table', 'Task', 'Strikethrough']);
    outer.iterate({mode: IterMode.IgnoreMounts, enter(node) {
        if (names.has(node.name)) extended.push([node.name, node.from, node.to]);
        const mount = node.tree?.prop(NodeProp.mounted);
        if (mount) mounts.push([node.name, mount.tree.type.name, mount.overlay.map(r => [node.from + r.from, node.from + r.to])]);
    }});
    assert.deepEqual(extended.map(row => row[0]), ['Table', 'Strikethrough', 'Task']);
    assert.deepEqual(mounts.map(row => row[1]), ['JsonText', 'StyleSheet', 'Document', 'Document', 'Document']);
    const at = (needle, offset = needle.length) => {
        const found = doc.toString().indexOf(needle);
        assert(found >= 0, needle);
        return found + offset;
    };
    const owners = [];
    for (const [pos, expected] of [
        [at('~~cut', 3), 'md'], [at('😀', 1), 'json'], [at('background', 4), 'css'],
        [at('color', 3), 'css'], [at('true', 2), 'json'], [at('<div '), 'html'], [at('prose', 2), 'md'],
    ]) {
        const both = [-1, 1].map(side => state.languageDataAt('owner', pos, side));
        assert.deepEqual(both, [[expected], [expected]]);
        owners.push([pos, both]);
    }
    const queries = [];
    for (const [pos, target, expectedRoles] of [
        [at('red;', 1), 'red', ['html-css', 'default']],
        [at('blue;', 1), 'blue', ['html-css', 'default']],
        [at('<div '), 'data-local', ['other']],
        [doc.length, '<span', ['other']],
        [at('true', 2), '', []],
    ]) {
        const sources = state.languageDataAt('autocomplete', pos, -1);
        const roles = sources.map(source => source === defaultCss ? 'default' : source === stockCss ? 'html-css' : 'other');
        assert.deepEqual(roles, expectedRoles);
        const spans = await Promise.all(sources.map(async source => {
            const result = await source(new CompletionContext(state, pos, true));
            assert(result?.options.some(item => item.label === target), target);
            return [result.from, result.to ?? pos];
        }));
        queries.push([pos, target, roles, spans]);
    }
    assert.equal(syntaxTree(state.update({selection: {anchor: doc.length}}).state), outer);
    console.log(JSON.stringify({pins: ['@codemirror/lang-markdown', '@codemirror/lang-html', '@codemirror/lang-css', '@codemirror/lang-json'].map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    }), lines: lines.map(units), extended, mounts, owners, queries}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
