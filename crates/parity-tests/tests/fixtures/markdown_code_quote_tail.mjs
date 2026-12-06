// node markdown_code_quote_tail.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-code-quote-tail-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {commonmarkLanguage, markdown} = await load('@codemirror/lang-markdown');
    const {parser} = await load('@lezer/markdown');
    const emit = row => console.log(JSON.stringify(row));
    emit({packages: ['@codemirror/lang-markdown', '@lezer/markdown'].map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })});

    function geometry(tree) {
        assert.ok(tree);
        let depth = 0;
        const nodes = [];
        tree.iterate({enter({name, from, to}) { nodes.push([depth++, name, from, to]); },
            leave() { depth--; }});
        return nodes;
    }

    const code = '> -     😀';
    for (const [name, input, control = false] of [
        ['LF at end of input', `${code}\n>`],
        ['raw CRLF with outside paragraph', `${code}\r\n>  \r\noutside`],
        ['stored CR and LF are padding, not line breaks', [code, '>\r\n  ', '> *outside*']],
        ['two markers before a paragraph in the quote', `${code}\n>\n>  \n> *outside*`],
        ['marker moves to the list before the next item', `${code}\n>\n> - next`],
        ['marker moves to the outer item after a nested list', '> - -     😀\n>\n>   *outer*'],
        ['ordered item hands the marker back to the quote', '> 1.     😀\n>\n> prose'],
        ['marker stays in the item when it continues with a paragraph', `${code}\n>\n>   *inside*`, true],
        ['marker stays in code when the code continues', `${code}\n>\n>       more`, true],
        ['paragraph keeps its trailing marker', '> - *prose*\n>  \n> *outside*', true],
        ['closed fence leaves the trailing marker in the item', '> - ~~~\n>   x\n>   ~~~\n>  \noutside', true],
        ['unterminated fence keeps the marker in code', '> - ~~~\n>   x\n>\noutside', true],
        ['quote inside a list still owns its marker', '- >     x\n  >\noutside', true],
        ['orphan indented code still rejoins the blank opener', '-      \n\n       x', true],
    ]) {
        const stored = Array.isArray(input);
        const doc = Text.of(stored ? input : input.split('\n'));
        const state = EditorState.create({doc, extensions: markdown({base: commonmarkLanguage})});
        const nodes = geometry(ensureSyntaxTree(state, doc.length, 1000));
        if (!stored) assert.deepEqual(nodes, geometry(parser.parse(input)), name);
        emit({name, control, ...(stored ? {lines: input} : {raw: input}), nodes});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
