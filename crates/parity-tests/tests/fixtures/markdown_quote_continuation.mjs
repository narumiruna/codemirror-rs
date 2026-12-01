// Run from the repository root with Node 22.14+ and the pinned archive directory:
// node crates/parity-tests/tests/fixtures/markdown_quote_continuation.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-quote-continuation-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {commonmarkLanguage} = await load('@codemirror/lang-markdown');
    const packages = ['@codemirror/lang-markdown', '@lezer/markdown'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));

    for (const [name, source] of [
        ['four spaces before an existing quote marker', '> a\n  > b\n   > c\n    > d'],
        ['tab before an existing quote marker', '> a\n\t> b\n> c'],
        ['mixed indentation before the marker', '> a\n \t  > b\n       > c'],
        ['nested quote continues at both levels', '> > a\n     >     > b\n> > c'],
        ['nested marker is indented relative to the outer quote', '> > a\n>     > b\n> > c'],
        ['quote item continues after its list prefix', '- > a\n      > b\n  > c\n- d'],
        ['inline syntax crosses a quote continuation', '> *one\n    > two*'],
        ['unmarked lazy text does not add a quote marker', '> a\n        text\n    > c'],
        ['logical byte offsets with mixed line endings', '> café 😀\r\n    > 猫\r\t> **fin**'],
        ['four spaces cannot open a fresh quote', '    > a\n\n> b'],
        ['tab cannot open a fresh quote', '\t> a\n\n> b'],
        ['deep indentation after the quote marker is literal', '> a\n>     > b'],
    ]) {
        // Convert editor-normalized UTF-16 offsets to original UTF-8 byte offsets.
        const byte = [0];
        let at = 0, end = 0;
        for (const ch of source.match(/\r\n|[^]/gu)) {
            at += ch === '\r\n' ? 1 : ch.length;
            byte[at] = end += Buffer.byteLength(ch);
        }
        const nodes = [];
        commonmarkLanguage.parser.parse(source.replace(/\r\n?/g, '\n')).iterate({enter({name, from, to}) {
            nodes.push(`${name}:${byte[from]}..${byte[to]}`);
        }});
        console.log(JSON.stringify([name, 'commonmark', source, nodes.join(' ')]));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
