// Run from the repository root with Node 22.14+ and the pinned archive directory:
// node crates/parity-tests/tests/fixtures/markdown_duplicate_references.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-duplicate-references-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {markdownLanguage, commonmarkLanguage} = await load('@codemirror/lang-markdown');
    const packages = ['@codemirror/lang-markdown', '@lezer/markdown'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));

    for (const [name, source, dialect = 'commonmark'] of [
        ['same label on consecutive lines', '[r]: /first\n[r]: /second  \n[r]: /third\n\n[r]'],
        ['case and space normalization, CRLF and Unicode', '[Café   猫]: /first\r\n   [café 猫]: <another 😀> "second" \t\r\n\r\n[café 猫]', 'extended'],
        ['quote after a root definition', '[r]: /root\n\n> [r]: /quote\n> [R]: /another\n>\n> done'],
        ['list item and its continuation', '[r]: /root\n\n- [r]: /item\n  [r]: /continuation\n- next'],
        ['quote inside list and definitions outside it', '[r]: /root\n\n1. > [r]: /inner\n   > [r]: /again\n\n[r]: /last'],
        ['nested quote with a list item', '[r]: /root\n\n> > - [r]: /inner\n> >   [r]: /again'],
        ['first definition is in a quote', '> [r]: /first\n>\n> - [r]: /nested\n> - [r]: /next\n\n[r]: /root'],
        ['tab exactly fills list indentation', '[r]: /root\n\n-   [r]: /item\n\t[r]: /continuation'],
        ['lookalike inside a multiline title is not a definition', '[r]: /first "title\n[r]: /not-real\nend"\n\n> [r]: /second'],
        ['indented code, fenced code and HTML are not definition sites', '[r]: /root\n\n    [r]: /code\n\n> ```\n> [r]: /fenced\n> ```\n\n<div>\n[r]: /html\n</div>\n\n[r]: /after'],
        ['duplicates do not interrupt a paragraph', '[r]: /root\n\n- paragraph\n  [r]: /no\n\n  [r]: /yes'],
        ['malformed definitions stay paragraphs', '[r]: /root\n\n[r]: /bad trailing\n[r]: /no\n\n[r]: /yes'],
        ['duplicate has a title on the next line', '[ref]: /first\n\n[ref]: /second\n"another"\n\n[ref]'],
        ['next-line title between consecutive duplicates', '[ref]: /first\n[ref]: <next>   \n  \'middle\' \t\n[REF]: /last\n\n[ref]'],
        ['next-line title in a quoted list item', '[Café   猫]: /root\r\n\r\n> - [café 猫]: <other 😀>\r\n>   (title 😀) \t\r\n>   [café 猫]: /third\r\n> - tail', 'extended'],
        ['duplicate title at EOF', '[r]: /first\n\n[r]: /second\n  "at EOF"'],
        ['blank line separates a duplicate and a potential title', '[r]: /first\n\n[r]: /second\n\n"separate"'],
        ['duplicate title must end its line', '[r]: /first\n\n[r]: /second\n"title" trailing\n\n[r]'],
        ['same-line title takes precedence', '[r]: /first\n\n[r]: /second "attached"\n"separate"\n\n[r]'],
        ['title outside a closed quote', '[r]: /first\n\n> [r]: /second\n\n"outside"\n\n[r]'],
    ]) {
        const parser = (dialect === 'extended' ? markdownLanguage : commonmarkLanguage).parser;
        // Map editor-normalized UTF-16 offsets to original UTF-8 byte offsets.
        const byte = [0];
        let at = 0, end = 0;
        for (const ch of source.match(/\r\n|[^]/gu)) {
            at += ch === '\r\n' ? 1 : ch.length;
            byte[at] = end += Buffer.byteLength(ch);
        }
        const nodes = [];
        parser.parse(source.replace(/\r\n?/g, '\n')).iterate({enter({name, from, to}) {
            nodes.push(`${name}:${byte[from]}..${byte[to]}`);
        }});
        console.log(JSON.stringify([name, dialect, source, nodes.join(' ')]));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
