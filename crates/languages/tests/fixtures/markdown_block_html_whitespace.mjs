// From the repository root: node crates/languages/tests/fixtures/markdown_block_html_whitespace.mjs <offline archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-block-html-whitespace-'));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {Text} = await load('@codemirror/state');
    const {DocInput} = await load('@codemirror/language');
    const {commonmarkLanguage, markdownLanguage, markdown} = await load('@codemirror/lang-markdown');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const emit = row => console.log(JSON.stringify(row));
    emit({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity, commit} = pins.get(name);
        return {name, version, integrity, commit};
    })});

    function capture(name, lines, extended = false) {
        const base = extended ? markdownLanguage : commonmarkLanguage;
        const input = new DocInput(Text.of(lines));
        const nodes = [], overlays = [];
        let depth = 0;
        markdown({base}).language.parser.parse(input).iterate({mode: IterMode.IgnoreMounts,
            enter(node) {
                const {name, from, to} = node;
                nodes.push([depth++, name, from, to]);
                const mount = node.tree?.prop(NodeProp.mounted);
                if (mount) overlays.push([name, from, to, mount.overlay.map(r => [from + r.from, from + r.to])]);
            },
            leave() { --depth; },
        });
        const bare = [];
        base.parser.parse(input).iterate({
            enter({name, from, to}) { bare.push([depth++, name, from, to]); },
            leave() { --depth; },
        });
        assert.deepEqual(bare, nodes, name);
        emit({name, lines, extended, nodes, overlays});
    }

    capture('ordinary block continues through content CR but not a blank line',
        ['é 😀', '', '<div>', '\r', '*inside*', '</div>', ' \t', '*outside*']);
    capture('tag-only block keeps mixed content breaks and the final CR',
        ['<widget>', ' \t\r\n\t ', '😀', '\r'], true);
    capture('quote markers split a block with NBSP and content CR',
        ['é 😀', '', '> <div\u00a0x>', '> \r', '>', '> **inside**', '> </div>', '', '# outside']);
    capture('nested quote and list delimit a tag-only block with BOM',
        ['> - <my_widget\ufefftitle\u202f=\u3000"😀"\u2003>\ufeff', '>   \r', '>   *inside*', '>   </my_widget>', '> - outside']);
    capture('paragraph can be interrupted by a known block tag',
        ['é 😀', '<DIV\u00a0x', '\r', '# inside', '', '# outside']);
    capture('standalone custom tag does not interrupt a paragraph',
        ['é 😀', '<widget\u00a0x>', '*outside*']);
    capture('raw text block distinguishes its closer from a blank line',
        ['<script\ufefftype="application/x-text">', '\r', '', '# inside', '</script>', '*outside*']);
    capture('a true blank ends an ordinary tag block',
        ['<div\u00a0x/>', 'inside 😀', '', '\r', '*outside*']);
    capture('an unprefixed CR does not continue a quote',
        ['> <div>', '> \r', '> 😀', '\r', '*outside*']);
    capture('a list accepts a content CR without the item indent',
        ['- <div\u00a0x>', '\r', '  *inside*', '- outside']);
    capture('a quoted list accepts a content CR after its quote prefix',
        ['> - <div\u00a0x>', '>\r', '>   *inside*', '> - outside']);
    capture('Lezer treats a stored chunk with one LF as empty',
        ['<div\u00a0x>', '\n', '*outside*']);
    capture('a stored LF inside an opener is not a line boundary',
        ['<a-thing\nx\n=\r"é">', '\n ', '😀', '', 'outside']);

    const spaces = ['\t', '\v', '\f', '\r', ' ', '\u00a0', '\u1680',
        ...Array.from({length: 11}, (_, i) => String.fromCharCode(0x2000 + i)),
        '\u2028', '\u2029', '\u202f', '\u205f', '\u3000', '\ufeff', '\u0085', '\u180e', '\u200b'];
    for (const space of spaces) {
        const code = space.charCodeAt(0).toString(16).toUpperCase().padStart(4, '0');
        capture(`block tag delimiter U+${code}`, [`<div${space}x>`, '😀', '', '# outside']);
        capture(`tag-only delimiters U+${code}`, [`<widget${space}x=${space}é>${space}`, '😀', '', '# outside']);
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
