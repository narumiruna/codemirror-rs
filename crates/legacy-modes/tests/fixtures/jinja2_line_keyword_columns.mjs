// Replay: node crates/legacy-modes/tests/fixtures/jinja2_line_keyword_columns.mjs <archive directory> <chrome-headless-shell>
// Set TMPDIR to a home-cache directory and deny downloads. Inputs are tokenizer text only.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync, mkdtempSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 4, 'supply the archive directory and chrome-headless-shell');
const archives = resolve(process.argv[2]);
const chromium = resolve(process.argv[3]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-jinja2-keywords.'));
try {
    const {pins, install} = pinnedModules(archives, scratch);
    for (const [name, version] of [
        ['@codemirror/legacy-modes', '6.5.5'],
        ['@codemirror/streamparser', '6.0.0'],
    ]) {
        assert.equal(pins.get(name).version, version);
        const file = `${name.split('/').at(-1)}-${version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const legacyRoot = dirname(install('@codemirror/legacy-modes').path);
    const mode = pathToFileURL(join(legacyRoot, 'mode', 'jinja2.js')).href;
    const stream = install('@codemirror/streamparser').url.href;
    const edit = prefix => `## marker\r\n#if ([\r\n${prefix}else\r\n])\r\nplain text\r\n#for item`;
    const cases = [
        ['edit-bmp', edit('β')],
        ['edit-supplementary', edit('🧪')],
        ['ascii-prefix', '#if (\nxelse\n)'],
        ['supplementary-letter', '#if [\n𐐀elif\n]'],
        ['space-prefix', '#if (\n else\n)'],
        ['tab-prefix', '#if (\n\telse\n)'],
        ['keyword-boundary', '#if (\nβelsewhere\n)'],
        ['block-tag-control', '{% if (\nβelse\n) %}'],
    ];
    const html = join(scratch, 'capture.html');
    writeFileSync(html, '<!doctype html><meta charset="utf-8"><pre id="result"></pre><script type="module" src="capture.mjs"></script>');
    writeFileSync(join(scratch, 'capture.mjs'), `
import {jinja2} from ${JSON.stringify(mode)};
import {StringStream} from ${JSON.stringify(stream)};

const encoder = new TextEncoder();
const records = [];
for (const [id, source] of ${JSON.stringify(cases)}) {
    const state = jinja2.startState(2);
    const tokens = [];
    let offset = 0;
    for (const segment of source.split(/(?<=\\n)/)) {
        const line = segment.replace(/\\r?\\n$/, '');
        // Keep the first UTF-16 unit's style for a scalar split across tokens.
        const bytes = [offset];
        for (const scalar of line) {
            const end = bytes.at(-1) + encoder.encode(scalar).length;
            for (let i = 0; i < scalar.length; i++) bytes.push(end);
        }
        const stream = new StringStream(line, 4, 2);
        while (!stream.eol()) {
            stream.start = stream.pos;
            const style = jinja2.token(stream, state);
            if (stream.pos <= stream.start || stream.pos > line.length) throw new Error(id);
            const from = bytes[stream.start], to = bytes[stream.pos];
            if (from !== to) tokens.push([from, to, style ?? null]);
        }
        offset += encoder.encode(segment).length;
    }
    records.push(JSON.stringify({id, source, tokens}));
}
document.getElementById('result').replaceChildren(encodeURIComponent(records.join('\\n')));
`);
    const dom = execFileSync(chromium, [
        '--headless', '--disable-background-networking', '--disable-dev-shm-usage',
        '--host-resolver-rules=MAP * ~NOTFOUND', '--allow-file-access-from-files',
        `--user-data-dir=${join(scratch, 'profile')}`, '--dump-dom', pathToFileURL(html).href,
    ], {encoding: 'utf8', timeout: 15_000, env: {
        ...process.env,
        XDG_CONFIG_HOME: join(scratch, 'config'),
        XDG_CACHE_HOME: join(scratch, 'cache'),
    }});
    const match = dom.match(/<pre id="result">([^<]+)<\/pre>/);
    assert.ok(match, 'Chromium did not produce tokenizer records');
    console.log(decodeURIComponent(match[1]));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
