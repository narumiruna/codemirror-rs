// node unit_lr_quotes.mjs <local-archive-root> > unit_lr_quotes.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-lr-quotes-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {EditorState, Text} = await load('@codemirror/state');
    const {goLanguage} = await load('@codemirror/lang-go');
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {lezer} = await load('@codemirror/lang-lezer');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const langs = {go: goLanguage, lezer: lezerLanguage, json: jsonLanguage, wast: wastLanguage,
        'frontmatter-json': yamlFrontmatter({content: jsonLanguage}),
        'frontmatter-lezer': yamlFrontmatter({content: lezer()}),
        'java-program': javaLanguage,
        'java-class-content': javaLanguage.configure({top: 'ClassContent'}),
    };
    for (const [kind, lines, token, competing] of [
        ['go', ['// 😀\r skip', 'var x = "😀  x"', 'var n = 0'], '"', ['lezer', 'json']],
        ['go', ['var x = `😀  \ud800 end`'], '`', ['json']],
        ['go', ["var x = '😀'"], "'", ['lezer']],
        ['lezer', ['// 😀\r skip', "@top Main { '😀\\\ud800 X' }"], "'", ['json', 'go']],
        ['json', ['{', '"x": "😀  a"', '}'], '"', ['lezer', 'go']],
        ['wast', [';; 😀\r skip', '(func (export "😀\\\ud800 X"))'], '"', ['go', 'json']],
        ['frontmatter-json', ['---', 'header: "😀\ud800"', '---', '{"x":"😀  x"}'], '"', ['go', 'json']],
        ['frontmatter-lezer', ['---', "header: '😀\ud800'", '---', "Main { '😀\\\ud800 X' }"], "'", ['lezer', 'json']],
        ['java-program', ['class T {', '  String s = "😀 \\" \\n \ud800";', '  String block = """', '    😀 text', '    """;', '}'], '"', ['lezer', 'json']],
        ['java-class-content', ["char c = '\\'';", "char d = '\ud800';", '// 😀'], "'", ['lezer']],
    ]) {
        const doc = Text.of(lines);
        const active = langs[kind];
        const results = [];
        for (let at = 0; at <= doc.length; at++) {
            const config = {
                doc, selection: {anchor: at}, extensions: [active, closeBrackets()],
            };
            const apply = state => {
                const tr = insertBracket(state, token);
                return tr ? {changes: tr.changes.toJSON(), selection: tr.newSelection.toJSON()} : null;
            };
            const baseline = apply(EditorState.create(config));
            const mixed = EditorState.create({ ...config, extensions: [active, ...competing.map(key => langs[key]), closeBrackets()] });
            assert.deepEqual(apply(mixed), baseline, `${kind}, ${at}`);
            results.push(baseline);
        }
        console.log(JSON.stringify({kind, competing, lines: lines.map(units), quote: units(token), results}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
