// Replay from the repository root with Node 22.14+ and the SHA-512-pinned archives:
// node crates/parity-tests/tests/fixtures/css_attribute_closer.mjs <archive-root>
// Add --emit to regenerate the JSONL. No browser is required.
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const unicodeHeader = '.猫[名😀 /*前😀*/\r\n  ';
const body = '{\r\n  color: red;\r\n  wid§th: 2px;\r\n}\r\nb { color: blue; }';
const cases = [
    ['bare-name', 'a[data§ { color: red; }'],
    ['value-and-flag', 'a[data^="x" i §{ color: red; }'],
    ['namespace', '[ns|data /*前😀*/ §{ color: red; }'],
    ['matched-attribute-first', '.leaf[data="["] [role §{ wid§th: 2px; }'],
    ['nested-rule', 'a { & > .b[role §{ wid§th: 2px; } color: red; }'],
    ['recover-body-separately', 'a[data §{ color: rgb(1; wid§th: 2px; }'],
    ['empty-body', 'a[data§{}'],
    ['unicode-broken', unicodeHeader + body],
    ['unicode-repaired', unicodeHeader + ']' + body],
    ['complete-selector', 'a[data = "x" i] { wid§th: 2px; }'],
    ['existing-missing-name', 'a[/*前😀*/] §{}'],
];

const scratch = mkdtempSync(join(tmpdir(), 'css-attribute-closer-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {css, cssCompletionSource} = await load('@codemirror/lang-css');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {syntaxTree, getIndentation, foldable} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const {highlightTree, tagHighlighter, tags} = await load('@lezer/highlight');
    // Only a deterministic property snapshot is needed for these queries.
    globalThis.document = {body: {style: {width: '', color: ''}}};
    const extensions = [css(), EditorState.lineSeparator.of('\n')];
    const highlighter = tagHighlighter(Object.entries(tags)
        .filter(([, tag]) => tag.id != null).map(([cls, tag]) => ({tag, class: cls})));
    const rows = cases.map(([name, input]) => {
        let doc = '';
        const positions = [], parts = input.split('§');
        for (const part of parts.slice(0, -1)) {
            doc += part;
            positions.push(doc.length);
        }
        doc += parts.at(-1);
        const at = pos => Buffer.byteLength(doc.slice(0, pos));
        const state = EditorState.create({doc, extensions});
        const tree = syntaxTree(state), nodes = [], highlights = [], lines = [];
        let depth = 0;
        tree.iterate({enter: n => nodes.push([n.name, at(n.from), at(n.to), depth++]),
            leave: () => { depth--; }});
        highlightTree(tree, highlighter, (from, to, cls) => highlights.push([at(from), at(to), cls]));
        for (let i = 1; i <= state.doc.lines; i++) {
            const line = state.doc.line(i), fold = foldable(state, line.from, line.to);
            lines.push([getIndentation(state, line.from), fold && [at(fold.from), at(fold.to)]]);
        }
        const completion = positions.map(pos => [false, true].map(explicit => {
            const [source] = state.languageDataAt('autocomplete', pos);
            assert.equal(source, cssCompletionSource);
            const result = source(new CompletionContext(state, pos, explicit));
            return result && [at(result.from), result.to == null ? null : at(result.to),
                result.options.map(({label, type, apply}) => [label, type, apply ?? null])];
        }));
        return {name, input, nodes, highlights, lines, completion};
    });
    const actual = rows.map(row => JSON.stringify(row)).join('\n') + '\n';
    if (process.argv.includes('--emit')) process.stdout.write(actual);
    else {
        assert.equal(actual, readFileSync(new URL('./css_attribute_closer.jsonl', import.meta.url), 'utf8'));
        console.log(`${rows.length} CSS attribute selector cases matched`);
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
