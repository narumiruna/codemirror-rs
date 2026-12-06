// node yaml_frontmatter_wast_sublanguage.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const root = mkdtempSync(join(tmpdir(), 'frontmatter-wast-sublanguage-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {yamlFrontmatter, yamlLanguage} = await load('@codemirror/lang-yaml');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {defineLanguageFacet, sublanguageProp} = await load('@codemirror/language');
    const trace = [];
    const watch = (kind, match) => node => {
        trace.push([kind, node.name, node.from, node.to]);
        return match(node.name);
    };
    const extend = defineLanguageFacet({probe: 'extend'}), replace = defineLanguageFacet({probe: 'replace'});
    const configured = wastLanguage.configure({strict: true, props: [sublanguageProp.add({Module: [
        {type: 'extend', facet: extend, test: watch('extend', name => name === 'DashLine' || name === 'Keyword')},
        {type: 'replace', facet: replace, test: watch('replace', name => name === 'Literal' || name === 'String')},
    ]})]});
    const body = ['(module (data "🦀")', ' (func) (func) (func))'];
    const sides = [-3, -2, -1, -0.5, '-0', 0, 0.5, 1, 2, 4, 'NaN', '-Infinity', 'Infinity'];
    for (const [name, lines] of [
        ['header and body', ['---', 'def: 😀', '---', ...body]],
        ['empty header', ['---', '---', ...body]],
        ['header without closing delimiter', ['---', 'def: 😀', 'extra: true']],
        ['empty body after header', ['---', 'def: 😀', '---', '']],
        ['body only', body],
        ['empty document', ['']],
    ]) {
        const state = EditorState.create({doc: Text.of(lines), extensions: [
            EditorState.lineSeparator.of('::'), yamlFrontmatter({content: configured}),
            wastLanguage.data.of({probe: 'body'}), yamlLanguage.data.of({probe: 'header'}),
        ]});
        const probes = Array.from({length: state.doc.length + 2}, (_, at) => sides.map(side => {
            const data = state.languageDataAt('probe', at, Number(side));
            return [data, trace.splice(0)];
        }));
        console.log(JSON.stringify({name, sides, lines: lines.map(line => line.split('').map(ch => ch.charCodeAt(0))), probes}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
