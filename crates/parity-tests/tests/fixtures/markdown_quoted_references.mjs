// Replay multiline link definitions inside Markdown quotes using SHA-512 pins.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-quoted-references-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {commonmarkLanguage, markdownLanguage} = await load('@codemirror/lang-markdown');
    const packages = ['@codemirror/lang-markdown', '@lezer/markdown'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));
    for (const [name, source, dialect = 'commonmark'] of [
        ['quoted destination', '> [ref]:\n> /page\n> [ref]'],
        ['quoted title with CRLF and non-ASCII text', '> [ref]: /猫\r\n> "résumé"\r\n> [ref]'],
        ['quoted label and title across lines', '> [some\n> label]: /page "title\n> continues"'],
        ['nested quote and list', '> - > [ref]:\n>   > /page\n>   > "title"\n>   > [ref]'],
        ['literal greater-than signs in title', '> [ref]: /page "x > y\n> z > w"'],
        ['title on separate lines remains a paragraph', '> [ref]: /page\n> "next\n> continues"'],
        ['tabs on continuation quotes in extended Markdown', '>> [ref]:\n>\t>\t/page\n>\t>\t"title"', 'extended'],
        ['unquoted multiline title control', '[ref]: /page "line one >\nline two"\n[ref]'],
    ]) {
        const {byteAt} = projectedOffsets(source);
        const parser = (dialect === 'extended' ? markdownLanguage : commonmarkLanguage).parser;
        const nodes = [];
        parser.parse(source.replace(/\r\n?/g, '\n')).iterate({enter({name, from, to}) {
            nodes.push(`${name}:${byteAt(from)}..${byteAt(to)}`);
        }});
        console.log(JSON.stringify([name, dialect, source, nodes.join(' ')]));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
