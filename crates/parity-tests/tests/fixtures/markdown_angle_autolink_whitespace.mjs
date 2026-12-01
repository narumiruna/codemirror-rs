// Run from the repository root with Node 22.14+ and the pinned archive directory:
// node crates/parity-tests/tests/fixtures/markdown_angle_autolink_whitespace.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-angle-autolink-whitespace-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {markdownLanguage, commonmarkLanguage} = await load('@codemirror/lang-markdown');
    const packages = ['@codemirror/lang-markdown', '@lezer/markdown'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));

    for (const [name, source] of [
        ['BOM interrupts a URL', '😀 <ab:前\ufeff後> then <ab:ok>'],
        ['BOM before the closing bracket', 'Text <https://example.com/path\ufeff>'],
        ['BOM immediately after the scheme', 'Text <ab:\ufeffdata>'],
        ['NEL belongs to the URL', '😀 <ab:前\u0085後> and <ab:tail\u0085>'],
        ['NEL can be the entire destination', 'Text <ab:\u0085>'],
        ['ECMAScript Unicode whitespace still interrupts URLs', 'Text <ab:one\u00a0two> <ab:one\u2003two> <ab:one\u2028two> <ab:one\u2029two>'],
        ['ASCII spaces, tabs and vertical tabs interrupt URLs', 'Text <ab:one two> <ab:one\ttwo> <ab:one\vtwo>'],
        ['Other ASCII control characters stay in URLs', 'Text <ab:one\0two> <ab:one\u001ctwo>'],
        ['Editor-normalized line ending interrupts the URL', 'é <ab:one\r\ntwo> then <ab:ok>'],
        ['Empty and short schemes stay rejected; email still works', 'Text <ab:> <a:one> <a_b+1.-:two> <a.b+c@example.org>'],
    ]) {
        // Map editor-normalized UTF-16 offsets to original UTF-8 byte offsets.
        const byte = [0];
        let at = 0, end = 0;
        for (const ch of source.match(/\r\n|[^]/gu)) {
            at += ch === '\r\n' ? 1 : ch.length;
            byte[at] = end += Buffer.byteLength(ch);
        }
        for (const [dialect, language] of [['commonmark', commonmarkLanguage], ['extended', markdownLanguage]]) {
            const nodes = [];
            language.parser.parse(source.replace(/\r\n?/g, '\n')).iterate({enter({name, from, to}) {
                nodes.push(`${name}:${byte[from]}..${byte[to]}`);
            }});
            console.log(JSON.stringify([`${dialect}: ${name}`, dialect, source, nodes.join(' ')]));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
