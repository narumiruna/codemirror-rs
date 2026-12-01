// Run from the repository root with Node 22.14+, pinned archives, and curl disabled:
// node crates/parity-tests/tests/fixtures/markdown_quote_tab_lists.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-quote-tab-lists-'));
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
            ['tab after opening quote and continuing quote', '>\t- A\n>\t  - B'],
            ['tab after continuing quote only', '> - A\n>\t- B'],
            ['one space after continuing quote keeps a nested list', '> - A\n>   - B'],
            ['ordered list sibling after a tab', '>\t1. A\n>\t   2. B'],
            ['consecutive list siblings and item continuation', '>\t- A\n>\t  - B\n>\t    B more\n>\t- C'],
            ['a second list with its own marker', '>\t- A\n>\t  + B'],
            ['a list marker at the full continuing item indent', '>\t- A\n>\t     - B'],
            ['a tab in the remaining indentation stays indented', '>\t- A\n>\t\t - B'],
            ['quoted task-marker candidates', '>\t- [ ] A\n>\t  - [x] B'],
            ['definitions after the quoted list retain their offsets', '>\t- [A][id]\n>\t  - B\n\n[id]: /first\n\n[id]: /second\n\nend'],
            ['non-prefix tabs stay in code spans', '>\t- `A\tB`\n>\t  - `C\tD`'],
            ['mixed line separators and UTF-8 offsets', '>\t- café\r\n>\t  - 😀\r>\t- 猫'],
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
