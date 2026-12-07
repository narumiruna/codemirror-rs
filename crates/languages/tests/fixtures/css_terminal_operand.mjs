// Run with Node 22.14+ and the SHA-512-pinned archives. Add --emit to capture JSONL.
// node crates/languages/tests/fixtures/css_terminal_operand.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const sheet = '/*前😀*/\r\n.猫 {\r\n  width: 2px +§ /*間😀*/\r\n    §';
const sheetTail = ';\r\n  hei§ght: 3px;\r\n}';
const inline = '--size: 2px;\r\nwidth: var(--size) /§\r\n /*間😀*/\r\n  §';
const cases = [
    ['sheet-semicolon', false, sheet + sheetTail],
    ['sheet-repaired', false, sheet + '1px§' + sheetTail],
    ['sheet-brace', false, 'a {\n  width: 2px - /* note */\n§}'],
    ['sheet-custom-value', false, 'a {\n  --size: (2px + 1px) /\n  /*間😀*/\n§}'],
    ['sheet-eof', false, 'a {\n  --size: red 2px +\n  §'],
    ['inline-semicolon', true, 'width: min(2px, 3px) * §; hei§ght: 2px;'],
    ['inline-eof', true, inline],
    ['inline-repaired', true, inline + '2§'],
    ['inline-adjacent', true, 'width: 2px +§;'],
    ['sibling-selector-operand', false, '.前 + a ~ b > c { width: 2px + §; }'],
    ['sibling-selector-repaired', false, '.前 + a ~ b > c { width: 2px + 1px§; }'],
    ['balanced-argument', true, 'width: calc(2px + §);'],
    ['complete-expression', false, 'a {\n  width: 2px + 1px;\n  hei§ght: 2px;\n}'],
];

const scratch = mkdtempSync(join(tmpdir(), 'css-terminal-operand-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {css, cssLanguage, cssCompletionSource} = await load('@codemirror/lang-css');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {syntaxTree, foldable, getIndentation} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const {highlightTree, tagHighlighter, tags} = await load('@lezer/highlight');
    globalThis.document = {body: {style: {height: '', width: ''}}};
    const support = css();
    const language = [support, [cssLanguage.configure({top: 'Styles'}), support.support]];
    const highlighter = tagHighlighter(Object.entries(tags)
        .filter(([, tag]) => tag.id != null).map(([cls, tag]) => ({tag, class: cls})));
    const rows = cases.map(([name, inline, input]) => {
        const parts = input.split('§'), positions = [];
        let doc = '';
        for (const part of parts.slice(0, -1)) {
            doc += part;
            positions.push(doc.length);
        }
        doc += parts.at(-1);
        const at = pos => Buffer.byteLength(doc.slice(0, pos));
        const state = EditorState.create({doc, extensions: [language[+inline], EditorState.lineSeparator.of('\n')]});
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
            return result && [at(result.from), result.to ?? null, result.options.length,
                result.options.slice(0, 3).map(({label, type, apply}) => [label, type, apply ?? null])];
        }));
        return {name, inline, input, nodes, highlights, lines, completion};
    });
    const actual = rows.map(row => JSON.stringify(row)).join('\n') + '\n';
    if (process.argv.includes('--emit')) process.stdout.write(actual);
    else {
        assert.equal(actual, readFileSync(new URL('./css_terminal_operand.jsonl', import.meta.url), 'utf8'));
        console.log(`${rows.length} CSS terminal operand snapshots matched`);
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
