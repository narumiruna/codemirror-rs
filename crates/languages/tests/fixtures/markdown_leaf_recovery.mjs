// node crates/languages/tests/fixtures/markdown_leaf_recovery.mjs target/cm-reference/archives
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'markdown-leaf-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable} = await load('@codemirror/language');
    for (const [source, find, insert] of [
        ['> title\nlazy text\n> ===\n> rest', '> ===', '==='],
        ['- title\nlazy text\n  ---\n  rest', '  ---', '---'],
        ['> > title\n> lazy\n> > ===\n\ntail', '> lazy', 'lazy'],
        ['> - [猫\r\nlazy](\r\n>   /😀 "a\r\n>   title")\r\n>   ---', '---', '==='],
        ['[a b]: /one\n\n[a\nb]:\n  /two "title\nwrap"\n\n[a b]', '/two', '/two(unclosed'],
        ['[a b]: /first\n\n> [a\n> b]:\n> /second\n> "title"\noutside', '> b]', 'b]'],
        ['> [a\nlazy]:\n/url\nprose\n===', '/url', '/a(b'],
        ['- [label]:\nurl\n"title"\nbody\n---', 'url', '/a(b'],
        ['> [ref]: /a(b\n> heading\n> ---\n> rest', '> heading', 'heading'],
        ['[ref]: /a(b\n---\n*text*', '---', '==='],
        ['[ref]: /a(b\n===\n*text*', '===', '---'],
        ['[ref]: /a(b\nprose\n===\nbody', '/a(b', '/a(b)'],
        ['[ref]: /a(b "first\nsecond"\n---', 'second"', 'second'],
        ['[ref]: /ok\n"incomplete\ntitle"\n---', 'incomplete\n', 'complete '],
        ['> [ref]: /one\n> > [other]: /two\n> outer\noutside', '> outer', 'outer'],
        ['- > first\n  loose\n  > ---\n\nafter', '  loose', 'loose'],
        ['> title\n===\n> tail', '===', '> ==='],
        ['> prose\nlazy\n2. [label\nwrap](url)\n3. next\n> ===', '> ===', '==='],
        ['> - one\nlazy\n    > 2. new\nnext', '2.', '1.'],
        ['> > one\n> lazy\n    > 2. new\nnext', 'lazy', '[label](url)'],
        ['> > start\n> 2. lazy\n> > ---\noutside', '2.', '1.'],
        ['- text\n02. lazy\n2) lazy\n1. starts', '02.', '1.'],
        ['> text\n01. lazy\n\n3. starts', '01.', '1)'],
        ['> text\n1. \nlazy', '1. ', '1. body'],
        ['> text\n2. lazy\n   ```\n3. code\n```', '2. lazy', '1. item'],
        ['> [ref]: /url\n2. list\n3. next', '/url', '/a(b'],
        ['1. > text\n2. sibling\n2) sibling', '2. sibling', '3. sibling'],
        ['1. outer\n   8) inner\n   9) [wrapped\nlabel](url)', '8)', '1)'],
        ['> 1. outer\n>    2) heading\n>       ===\n> 2. tail', '2) heading', '3) heading'],
        ['1. outer\n   2.      \n\n       inside\n2. last', 'inside', '*updated*'],
        ['> title\nlazy text\n    > ===\nafter', '===', '---'],
        ['- > title\n  lazy text\n      > ---\n  after', '---', '===='],
        ['> > title\r\n> lazy 😁\r\n>     > ===\r\nafter', '===', '---'],
        ['> - see [a](url\n    > \n    > "title") after', '> \n', '>   name\n'],
        ['> see [a\n    > b](url\n    > \n    > "title")', '> \n', '> more\n'],
        ['> title\n    > ===\noutside\n    > code', '===', '> ==='],
        ['> text\n    >    ===\nend', '    ===', '     ==='],
        ['> text\n    not a quote\n===\nend', 'not a quote', '> text'],
        ['abc\n    ===\nrest', '    ', '   '],
        ['# body\n\n![a\nb][some\nlabel]\n---', 'some', ''],
        ['>     code\nlazy\n===', '    ', ''],
    ]) {
        let state = EditorState.create({doc: source, extensions: [markdown()]});
        const capture = (state, raw) => {
            const {byteAt} = projectedOffsets(raw);
            const nodes = [], folds = [];
            let depth = 0;
            ensureSyntaxTree(state, state.doc.length, 10000).iterate({enter(n) {
                nodes.push([depth++, n.name, byteAt(n.from), byteAt(n.to)]);
            }, leave() { depth--; }});
            for (let i = 1; i <= state.doc.lines; i++) {
                const line = state.doc.line(i), fold = foldable(state, line.from, line.to);
                folds.push(fold ? [byteAt(fold.from), byteAt(fold.to)] : null);
            }
            return {nodes, folds};
        };
        const before = capture(state, source);
        const from = state.doc.toString().indexOf(find.replaceAll('\r\n', '\n'));
        if (from < 0) throw new Error(find);
        state = state.update({changes: {from, to: from + find.replaceAll('\r\n', '\n').length, insert}}).state;
        console.log(JSON.stringify({source, find, insert, before, after: capture(state, source.replace(find, insert))}));
    }
} finally { rmSync(scratch, {recursive: true, force: true}); }
