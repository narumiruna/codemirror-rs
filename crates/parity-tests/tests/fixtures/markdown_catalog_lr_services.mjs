// node crates/parity-tests/tests/fixtures/markdown_catalog_lr_services.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

// The opening line is one-based within the fence body. WAST ships its grammar
// in its language package, so it has no separate @lezer grammar archive.
const cases = [
    ['C++', 'cpp', 'cpp', 'cppLanguage', 1, '{', [
        'int f() {', '  const char *s = "界}";', '  return 0;', '}',
    ]],
    ['Java', 'java', 'java', 'javaLanguage', 2, '{', [
        'class C {', '  void f() {', '    String s = "界}";', '  }', '}',
    ]],
    ['JSON', 'json', 'json', 'jsonLanguage', 1, '{', [
        '{', '  "label": "界}"', '}',
    ]],
    ['Rust', 'rust', 'rust', 'rustLanguage', 1, '{', [
        'fn f() {', '  let _s = "界}";', '}',
    ]],
    // Plain matching closes the module at the end of func. A mounted WAST
    // tree skips the false closing paren inside the string.
    ['WebAssembly', 'webassembly', 'wast', 'wastLanguage', 1, '(', [
        '(module', '  (func (export "界)"))', ')',
    ]],
    // Probe inside the tag name, away from the preceding '<' delimiter.
    ['XML', 'xml', 'xml', 'xmlLanguage', 1, 'oot', [
        '<root>', '  <leaf>界</leaf>', '</root>',
    ]],
    ['YAML', 'yaml', 'yaml', 'yamlLanguage', 1, '{', [
        '{', '  name: "界}"', '}',
    ]],
];

const root = realpathSync(mkdtempSync(join(tmpdir(), 'markdown-catalog-lr-services-')));
try {
    const {load, pins, install} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation, matchBrackets, syntaxTree} =
        await load('@codemirror/language');
    const packageNames = ['@codemirror/lang-markdown', '@codemirror/language-data',
        '@codemirror/state', '@codemirror/language'];
    const rows = [];
    for (const [name, info, id, stock, opening, probe, body] of cases) {
        const packageName = `@codemirror/lang-${id}`;
        packageNames.push(packageName);
        if (id !== 'wast') {
            const grammar = `@lezer/${id}`;
            install(grammar);
            packageNames.push(grammar);
        }
        const language = (await load(packageName))[stock];
        language.parser.parse(body.join('\n')).iterate({enter(node) {
            assert(!node.type.isError, `${name}: invalid fence body at ${node.from}`);
        }});
        const description = languages.find(entry => entry.name === name);
        const source = ['# 😀', '', '> ```' + info, ...body.map(line => '> ' + line), '> ```', '']
            .join('\r\n');
        const line = opening + 3;
        const extensions = [markdown({codeLanguages: languages, completeHTMLTags: false}),
            language.data.of({fenceProbe: id})];
        const create = doc => EditorState.create({doc, extensions});
        const inspect = (state, raw = source) => {
            const {byteAt} = projectedOffsets(raw);
            const span = range => range ? [byteAt(range.from), byteAt(range.to)] : null;
            const block = state.doc.line(line);
            const next = state.doc.line(line + 1);
            const open = block.from + block.text.indexOf(probe, 2);
            const site = next.from + next.text.indexOf('界');
            const bracket = matchBrackets(state, open, 1);
            const result = {
                fold: span(foldable(state, block.from, block.to)),
                bracket: bracket ? [span(bracket.start), span(bracket.end), bracket.matched] : null,
                indent: getIndentation(state, next.from + 3) ?? null,
                active: language.isActiveAt(state, site),
                markers: state.languageDataAt('fenceProbe', site),
                autocomplete: state.languageDataAt('autocomplete', site).length,
            };
            if (id === 'wast' || id === 'xml') {
                // Walk both sides of each join: previous line end, physical quote
                // prefix, included segment start (+2), and one position inside (+3).
                result.indentBoundaries = [];
                for (let n = line; n <= line + 3; n++) {
                    const {from, to} = state.doc.line(n);
                    for (const at of new Set([from, from + 1, from + 2, from + 3, to])) {
                        result.indentBoundaries.push([byteAt(at), getIndentation(state, at) ?? null]);
                    }
                }
            }
            return result;
        };
        assert(!description.support);
        const cold = create(source);
        const original = syntaxTree(cold);
        const pending = inspect(cold);
        assert(!pending.active);
        assert.equal((await description.load()).language, language);
        assert.deepEqual(inspect(cold), pending);
        const stage = ensureSyntaxTree(cold, cold.doc.length, 1000);
        assert(stage && stage !== original, `${name}: expected a staged mount`);
        assert.equal(syntaxTree(cold), original);
        const publishedState = cold.update({}).state;
        assert.equal(syntaxTree(publishedState), stage);
        const published = inspect(publishedState);
        assert.deepEqual(inspect(create(source)), published);
        assert(published.fold && published.active && published.autocomplete === 0, name);
        assert.deepEqual(published.markers, [id]);

        const from = publishedState.doc.toString().indexOf('界') + '界'.length;
        const edit = publishedState.update({changes: {from, insert: '!'}});
        const edited = inspect(edit.state, projectInput(source, edit));
        assert.deepEqual(inspect(publishedState), published);
        assert.deepEqual(inspect(cold), pending);
        rows.push({name, info, id, source, line, probe, editAt: projectedOffsets(source).byteAt(from),
            pending, published, edited});
    }
    const packages = packageNames.map(packageName => {
        const {name, version, tarball, integrity, commit} = pins.get(packageName);
        return {name, version, tarball, integrity, commit};
    });
    for (const row of [{packages}, ...rows]) console.log(JSON.stringify(row));
} finally {
    rmSync(root, {recursive: true, force: true});
}
