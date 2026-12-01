// Replay reference destinations against the SHA-512-pinned Markdown parser.
// Pass the local archive root as the first argument. Use an offline sandbox.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-reference-unclosed-destination-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {commonmarkLanguage, markdownLanguage} = await load('@codemirror/lang-markdown');
    const packages = ['@codemirror/lang-markdown', '@lezer/markdown'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));
    for (const [name, source, dialect = 'commonmark'] of [
        ['unclosed destination before a paragraph', '[ref]: route(part\n[ref]'],
        ['multiple unmatched openers with a title at EOF', '[ref]: /a(b(c) "title"  '],
        ['quoted UTF-8 destination and CRLF', '> [ref]: /猫(😀\r\n> [ref]', 'extended'],
        ['destination in a tight list', '- [ref]: /a(b\n  [ref]', 'extended'],
        ['title on the next line', '[ref]: /a(b\n "title"\n[ref]'],
        ['consecutive definitions before a paragraph', '[one]: /a(b\n[two]: /c(d)\n[three]: /e(f\n[one]'],
        ['balanced destination', '[ref]: /a(b)\n[ref]'],
        ['escaped opener in destination', '[ref]: /a\\(b\n[ref]'],
        ['angle-delimited destination with an opener', '[ref]: </a(b>\n[ref]'],
        ['trailing non-title text rejects the definition', '[ref]: /a(b rest\n[ref]'],
        ['angle destination and title need separating space', '[ref]: </a(b>"title"\n[ref]'],
        ['a definition does not interrupt an existing paragraph', 'intro\n[ref]: /a(b'],
        ['inline destination still needs the outer closing mark', 'See [ref](/a(b)'],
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
