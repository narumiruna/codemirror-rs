// Replay reference continuations against the SHA-512-pinned Markdown parser.
// Pass the local archive root as the first argument. Use an offline sandbox.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-reference-lazy-continuation-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {commonmarkLanguage, markdownLanguage} = await load('@codemirror/lang-markdown');
    const packages = ['@codemirror/lang-markdown', '@lezer/markdown'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));
    for (const [name, source, dialect = 'commonmark'] of [
        ['single-line fully prefixed reference', '> [ref]: /page\nprose with *emphasis*'],
        ['fully prefixed destination on next line', '> [ref]:\n> /page\nprose with *emphasis*'],
        ['fully prefixed title on next line', '> [ref]: /page\n> "title"\nprose'],
        ['unclosed destination followed by unprefixed prose', '> [ref]: /a(b\nprose with *emphasis*'],
        ['unclosed destination in a nested quote', '> > [ref]: /a(b\n> outer prose\noutside'],
        ['unclosed destination in a list in a quote', '> - [ref]: /a(b\n> quote prose\noutside'],
        ['unclosed destination and a complete paragraph prefix', '> [ref]: /a(b\n> prose\noutside'],
        ['unclosed destination with a prefixed title and CRLF prose', '> [ref]: /猫(😀\r\n> "résumé"\r\nprose', 'extended'],
        ['unclosed destination followed by prose with blank line', '> [ref]: /a(b\n\nprose'],
        ['unclosed destination followed by another quote', '> [ref]: /a(b\nprose\n> new quote'],
        ['unclosed destination in a list', '- [ref]: /a(b\nprose'],
        ['outer list stays open after leaving a quote', '- > [ref]: /page\n  prose\nlazy'],
        ['an unprefixed indented code block starts after the quote', '> [ref]: /page  \n    code'],
        ['a Setext heading starts after the quote', '> [ref]: /page\nprose\n---'],
        ['unquoted prose cannot use a quoted thematic break as its underline', '> [ref]: /page\nprose\n> ---'],
        ['unquoted prose cannot use a quoted equals underline', '> [ref]: /page\nprose\n> ==='],
        ['fully quoted heading keeps its underline', '> [ref]: /page\n> prose\n> ---'],
        ['unindented heading starts outside the list item', '- [ref]: /page\nprose\n  ==='],
        ['unquoted Unicode prose and quoted equals line use original CRLF offsets', '> [ref]: /猫\r\nprose 😀\r\n> ===', 'extended'],
        ['consecutive references at different quote depths', '> > [first]: /page\n> [second]: /next\nprose'],
        ['reference block repair with a tab-projected list elsewhere', '> - starter\n>\t- next\n\n> [ref]: /page\nprose'],
        ['unprefixed complete title can continue the quoted reference', '> [ref]: /page\n"title"\nprose'],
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
