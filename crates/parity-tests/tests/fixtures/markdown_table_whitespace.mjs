// Run from the repository root with Node 22.14+ and the pinned archive directory:
// node crates/parity-tests/tests/fixtures/markdown_table_whitespace.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-table-whitespace-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {markdownLanguage, commonmarkLanguage} = await load('@codemirror/lang-markdown');
    const packages = ['@codemirror/lang-markdown', '@lezer/markdown'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    // Keep the Unicode whitespace visible in the line-oriented fixture.
    const emit = row => console.log(JSON.stringify(row).replace(/[\u0085\u00A0\u2003\uFEFF]/g,
        ch => `\\u${ch.charCodeAt(0).toString(16).padStart(4, '0')}`));
    emit({packages});

    const withFeff = '| café | B |\r\n| :---\uFEFF | \uFEFF---: |\r\n| **猫** | 😀 |';
    for (const [name, source, dialect = 'extended'] of [
        ['NEL in the first delimiter cell', '| A | B |\n| ---\u0085 | --- |\n| c | d |'],
        ['NEL after the last dash', 'A | B\n--- | ---\u0085\nc | d'],
        ['FEFF in both delimiter cells with CRLF', withFeff],
        ['FEFF at the end of a delimiter without a trailing pipe', 'A | B\n--- | ---\uFEFF\nc | d'],
        ['FEFF allows a table to interrupt a paragraph', 'lead\nA | B\n---\uFEFF | ---\nc | d'],
        ['NEL does not allow a table to interrupt a paragraph', 'lead\nA | B\n---\u0085 | ---\nc | d'],
        ['FEFF in a quoted delimiter with lone CR', '> A | B\r> :---\uFEFF|---: \r> c | d'],
        ['tabs, NBSP and em space in a delimiter', '| A | B |\n|\t---\u00A0|\u2003---\t|\n| c | d |'],
        ['FEFF and NEL are content in header and body cells', '| \uFEFFA\u0085 | B |\n| --- | --- |\n| \u0085c\uFEFF | d |'],
        ['commonmark does not parse a table', withFeff, 'commonmark'],
    ]) {
        // Match editor line normalization and map back to original UTF-8 bytes.
        const map = [0];
        let end = 0, offset = 0;
        for (const ch of source.match(/\r\n|[^]/gu)) {
            end += Buffer.byteLength(ch);
            offset += ch === '\r\n' ? 1 : ch.length;
            map[offset] = end;
        }
        const parser = (dialect === 'extended' ? markdownLanguage : commonmarkLanguage).parser;
        const nodes = [];
        parser.parse(source.replace(/\r\n?/g, '\n')).iterate({enter({name, from, to}) {
            assert.ok(map[from] !== undefined && map[to] !== undefined);
            nodes.push(`${name}:${map[from]}..${map[to]}`);
        }});
        emit([name, dialect, source, nodes.join(' ')]);
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
