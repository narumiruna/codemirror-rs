// Run from the repository root with Node 22.14+ and the pinned archive directory:
// node crates/parity-tests/tests/fixtures/markdown_inline_html_whitespace.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-inline-html-whitespace-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {commonmarkLanguage, markdownLanguage} = await load('@codemirror/lang-markdown');
    const packages = ['@codemirror/lang-markdown', '@lezer/markdown'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));

    for (const [dialect, language] of [['commonmark', commonmarkLanguage], ['extended', markdownLanguage]]) {
        for (const [name, source] of [
            ['BOM separates attributes and surrounds equals', 'Café 😀 <i\uFEFFdata-a\uFEFF=\uFEFF"猫"\uFEFFtitle=x> text'],
            ['BOM before the tag end and self-close', 'Text <span\uFEFF> and <img src=x \uFEFF/>'],
            ['BOM inside an unquoted value splits off an attribute', 'Text <i x=a\uFEFFy=one>'],
            ['BOM inside an unquoted value requires an attribute after it', 'Text <i x=a\uFEFF123>'],
            ['BOM before the closing tag end', 'Text </span\uFEFF> after'],
            ['NEL does not separate the tag name and attribute', 'Text <i\u0085x=x>'],
            ['NEL does not separate two attributes', 'Text <i a="one"\u0085b=two>'],
            ['NEL is allowed within an unquoted value', 'Text <i x=a\u0085猫>'],
            ['NEL immediately after equals is part of the value', 'Text <i x=\u0085>'],
            ['NEL is not extra whitespace after equals', 'Text <i a=\u0085"one">'],
            ['NEL is not whitespace in a closing tag', 'Text </span\u0085> after'],
            ['quoted values can contain either character', 'Text <i a="a\uFEFFb" b=\'a\u0085b\'> after'],
            ['ordinary whitespace still separates attributes', 'Text <i\t a \t=\tb\u00A0y=two\u2003/>'],
            ['multiline tag offsets with CRLF and lone CR', 'Text 😀 <i\r\n\uFEFFx=a\u0085猫\ry=b> end'],
        ]) {
            // Convert editor-normalized UTF-16 offsets to original UTF-8 byte offsets.
            const byte = [0];
            let at = 0, end = 0;
            for (const ch of source.match(/\r\n|[^]/gu)) {
                at += ch === '\r\n' ? 1 : ch.length;
                byte[at] = end += Buffer.byteLength(ch);
            }
            const nodes = [];
            language.parser.parse(source.replace(/\r\n?/g, '\n')).iterate({enter({name, from, to}) {
                nodes.push(`${name}:${byte[from]}..${byte[to]}`);
            }});
            console.log(JSON.stringify([name, dialect, source, nodes.join(' ')]));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
