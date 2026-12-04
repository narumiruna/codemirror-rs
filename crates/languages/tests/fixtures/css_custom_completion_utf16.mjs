// node css_custom_completion_utf16.mjs <local npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'css-custom-unit-'));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {cssLanguage, cssCompletionSource, defineCSSCompletionSource} = await load('@codemirror/lang-css');
    const {lessLanguage, lessCompletionSource} = await load('@codemirror/lang-less');
    const {sass, sassLanguage, sassCompletionSource} = await load('@codemirror/lang-sass');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {forceParsing} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    const css = 'a { --theme: "😀\ud800"; color: var(--theme); }';
    const dialects = {
        css: [cssLanguage, cssCompletionSource],
        less: [lessLanguage, lessCompletionSource],
        scss: [sassLanguage, sassCompletionSource],
        sass: [sass({indented: true}).language, sassCompletionSource],
        mounted: [yamlFrontmatter({content: cssLanguage}), cssCompletionSource],
    };
    const padding = 'a { width: 0; }\n';
    for (const [name, mode, lines, count] of [
        ['CSS custom predicate receives exact node context', 'css', [css], 0],
        ['Less custom predicate includes AtKeyword declarations', 'less', ['@tone: red; a { color: var(--unknown); }'], 0],
        ['SCSS custom predicate includes Sass variable declarations', 'scss', ['$tone: red; a { color: var(--unknown); }'], 0],
        ['indented Sass query uses direct declaration syntax', 'sass', ['$tone: red', 'a', '  color: var(--unknown)'], 0],
        ['mounted CSS supplies absolute callback positions', 'mounted', ['---', 'title: 😀', '---',
            'a { --theme: red; color: var(--theme); }'], 0],
        ['large CSS tree shares the first result across different sources', 'css', [css], 400],
    ]) {
        const input = lines.slice();
        input[0] = padding.repeat(count) + lines[0];
        const [language, stock] = dialects[mode];
        const view = {state: EditorState.create({doc: Text.of(input), extensions: language}),
            dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, view.state.doc.length, 5000), name);
        const {state} = view;
        const source = state.doc.toString();
        const pos = mode === 'less' ? source.indexOf('@tone') + 3 : source.lastIndexOf('var(') + 4;
        assert(pos >= 3);
        const context = new CompletionContext(state, pos, true);
        const calls = [];
        const custom = defineCSSCompletionSource(cursor => {
            const node = cursor.node ?? cursor;
            calls.push([node.name, node.parent?.name ?? null, node.nextSibling?.name ?? null, node.from, node.to]);
            return /^(PropertyName|VariableName|SassVariableName|AtKeyword)$/.test(node.name);
        });
        const first = custom(context);
        const trace = count ? null : calls.splice(0);
        calls.length = 0;
        const second = custom(context), standard = stock(context);
        assert(first && second && standard, name);
        const encoded = result => [result.from, result.to ?? null,
            result.options.map(o => [units(o.label), o.type]),
            ['', '-', '--', '--v-2', '$v', '@x'].map(v => result.validFor.test(v))];
        console.log(JSON.stringify({name, mode, lines: lines.map(units), padding: units(padding), pos, count,
            trace, subsequentCalls: count ? calls.length : null, first: encoded(first), second: encoded(second),
            standard: encoded(standard), repeatedIdentity: first.options === second.options,
            stockIdentity: first.options === standard.options}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
