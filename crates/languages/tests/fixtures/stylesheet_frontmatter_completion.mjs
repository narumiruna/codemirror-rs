// node stylesheet_frontmatter_completion.mjs <local npm archives> > stylesheet_frontmatter_completion.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'stylesheet-frontmatter-'));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const emit = record => console.log(JSON.stringify(record));
const now = Date.now;
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {css, cssCompletionSource, defineCSSCompletionSource} = await load('@codemirror/lang-css');
    const {less, lessCompletionSource} = await load('@codemirror/lang-less');
    const {sass, sassCompletionSource} = await load('@codemirror/lang-sass');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {defineLanguageFacet, forceParsing, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    const languages = {css: css(), less: less(), scss: sass(), sass: sass({indented: true})};
    const callbacks = {css: cssCompletionSource, less: lessCompletionSource, sass: sassCompletionSource,
        custom: defineCSSCompletionSource(node => node.name === 'VariableName' || node.name === 'SassVariableName' || node.name === 'AtKeyword')};
    const samples = ['', '-', '--', '--tone-2', '@tone', '$tone', '--😀', '\ud800'];
    const styleKeys = ['color', 'WebkitTransform'];
    globalThis.document = {body: {style: Object.fromEntries(styleKeys.map(name => [name, '']))}};
    Date.now = () => 1;
    emit({pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), samples: samples.map(units), styleKeys: styleKeys.map(units)});
    const alternate = defineLanguageFacet({probe: 'alternate'});
    const header = ['---', 'title: "😀\ud800"', '---'];
    function fixture({name, dialect, facet = 'stock', top = 'StyleSheet', input, source, positions}) {
        const {language, support} = languages[dialect];
        const content = language.configure({top, props: facet === 'stock' ? [] : [
            languageDataProp.add(type => type.isTop ? (facet === 'replaced' ? alternate : null) : undefined),
        ]});
        const marked = [...header, ...input];
        const lines = marked.map(line => line.replace('¦', ''));
        const doc = Text.of(lines), raw = doc.toString();
        const view = {state: EditorState.create({doc, extensions: [yamlFrontmatter({content}), support,
            EditorState.lineSeparator.of('|\r\n|')]}), dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, doc.length, 5000), name);
        const {state} = view;
        const start = doc.line(4).from;
        const cursors = positions ? positions(raw, start) : [marked.join('\n').indexOf('¦')];
        const queries = cursors.map(pos => {
            assert(pos >= 0 && pos <= doc.length, name);
            const registered = [-1, 1].map(side => state.languageDataAt('autocomplete', pos, side).map(callback => {
                const kind = dialect === 'scss' ? 'sass' : dialect;
                assert.equal(callback, callbacks[kind], name);
                return kind;
            }));
            const direct = callbacks[source];
            const results = [false, true].map(explicit => {
                const context = new CompletionContext(state, pos, explicit);
                const result = direct(context);
                if (!result) return null;
                assert.equal(result.to, undefined);
                assert.equal(result.filter, undefined);
                return {from: result.from, options: result.options.map(({label, type, apply}) =>
                    [units(label), type, apply == null ? null : units(apply)]),
                    valid: samples.map(sample => result.validFor.test(sample)), shared: result.options === direct(context).options};
            });
            return {pos, node: syntaxTree(state).resolveInner(pos, -1).name, registered, results};
        });
        emit({name, dialect, facet, top, source, lines: lines.map(units), queries});
    }
    fixture({name: 'CSS with replaced root facet', dialect: 'css', facet: 'replaced', source: 'css',
        input: ['/*😀\udc00*/', 'a { --Tone: red; color: var(--T¦one); }']});
    fixture({name: 'CSS declarations-only body', dialect: 'css',
        top: 'Styles', source: 'css', input: ['col¦or: red;']});
    fixture({name: 'stock Less variable', dialect: 'less', source: 'less',
        input: ['@to¦ne: red; a { --tone: red; color: var(--tone); }']});
    fixture({name: 'direct CSS callback in a Less body', dialect: 'less', facet: 'cleared', source: 'css',
        input: ['@tone: red; a { --to¦ne: red; }']});
    fixture({name: 'SCSS with replaced root facet', dialect: 'scss', facet: 'replaced', source: 'sass',
        input: ['$to¦ne: red; a { --tone: red; color: var(--tone); }']});
    fixture({name: 'direct custom callback in an indented Sass body', dialect: 'sass', source: 'custom',
        input: ['$tone: red', 'a', '  --tone: blue', '  color: var(¦--tone)']});
    fixture({name: 'configured SCSS declarations-only body', dialect: 'scss', facet: 'cleared',
        top: 'Styles', source: 'sass', input: ['col¦or: red;']});
    fixture({name: 'indented Sass declarations-only body', dialect: 'sass',
        top: 'Styles', source: 'sass', input: ['col¦or: red']});
    fixture({name: 'Less body boundaries', dialect: 'less', source: 'less', input: ['@tone: red; @tone'],
        positions: (raw, start) => [raw.indexOf('😀') + 1, start - 1, start, raw.length]});
    fixture({name: 'empty Less body', dialect: 'less', source: 'less', input: ['¦']});
} finally {
    Date.now = now;
    rmSync(scratch, {recursive: true, force: true});
}
