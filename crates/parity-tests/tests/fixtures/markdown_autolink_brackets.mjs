// Run from the repository root with Node 22.14+ and the pinned archive directory:
// node crates/parity-tests/tests/fixtures/markdown_autolink_brackets.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-autolink-brackets-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {markdownLanguage, commonmarkLanguage} = await load('@codemirror/lang-markdown');
    const packages = ['@codemirror/lang-markdown', '@lezer/markdown'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));

    for (const [name, source, dialect = 'extended'] of [
        ['nested opener in an HTTP path', '[https://ex.org/a[b[c]d](dest)'],
        ['two bracket groups in a www path', '[www.ex.org/a[b[c]d[e[f]g][ref]'],
        ['image opener and Unicode path', '![café www.ex.org/a[[😀]猫](dest)'],
        ['flat balanced group', '[https://ex.org/a[b]c](dest)'],
        ['unterminated bracket group', '[https://ex.org/a[b[c'],
        ['unpaired closer terminates a URL in a link', '[https://ex.org/a]suffix'],
        ['outside a link, brackets stay in the URL', 'https://ex.org/a[b[c]d]'],
        ['commonmark does not scan for bare URLs', '[https://ex.org/a[b[c]d](dest)', 'commonmark'],
    ]) {
        const parser = (dialect === 'extended' ? markdownLanguage : commonmarkLanguage).parser;
        const byte = at => Buffer.byteLength(source.slice(0, at));
        const nodes = [];
        parser.parse(source).iterate({enter({name, from, to}) {
            nodes.push(`${name}:${byte(from)}..${byte(to)}`);
        }});
        console.log(JSON.stringify([name, dialect, source, nodes.join(' ')]));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
