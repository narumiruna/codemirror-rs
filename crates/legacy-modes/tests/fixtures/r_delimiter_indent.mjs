// Offline replay: node crates/legacy-modes/tests/fixtures/r_delimiter_indent.mjs <archive directory> <chrome-headless-shell>
// The R samples are only document text. Chromium loads a local file, not a server.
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
const scratch = mkdtempSync(join(tmpdir(), 'legacy-r-indent.'));
try {
    const {pins, install, installed} = pinnedModules(archives, scratch);
    // Prevent the shared loader from falling back to a download.
    for (const {name, version} of pins.values()) {
        const file = `${name.split('/').at(-1)}-${version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    assert.equal(pins.get('@codemirror/legacy-modes').version, '6.5.5');
    assert.equal(pins.get('@codemirror/language').version, '6.13.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const legacyRoot = dirname(install('@codemirror/legacy-modes').path);
    install('@codemirror/language');
    const imports = Object.fromEntries([...installed].flatMap(([name, {url}]) =>
        url ? [[name, url.href]] : []));
    imports['@codemirror/legacy-modes/mode/r'] = pathToFileURL(join(legacyRoot, 'mode/r.js')).href;

    const edit = scalar => `result <- list(\r\n\t"${scalar}", sum(first,\r\nsecond\r\n),\r\nlast\r\n)\r\n`;
    const cases = [
        ['edit-bmp', edit('β')],
        ['edit-supplementary', edit('🧪')],
        ['aligned-bracket', 'matrix("🧪😺")[row,\ncol\n]'],
        ['aligned-brace', 'list("🧪", { first\nsecond\n})'],
        ['same-tab-stop', 'f("🧪",\tg(first,\nsecond\n)\n)', 8, 3],
        ['next-tab-stop', 'f("🧪", \tg(first,\nsecond\n)\n)', 8, 3],
        ['unaligned-after-comment', '\tlist("🧪", sum( # comment\nsecond\n)\n)'],
        ['ascii', 'list("a", sum(first,\nsecond\n),\nlast\n)'],
        ['supplementary outside a string', '🙂 f(first,\nsecond)'],
    ];
    const html = join(scratch, 'capture.html');
    writeFileSync(html, `<!doctype html><meta charset="utf-8"><pre id="result"></pre>
<script type="importmap">${JSON.stringify({imports}).replaceAll('<', '\\u003c')}</script>
<script type="module" src="capture.mjs"></script>`);
    writeFileSync(join(scratch, 'capture.mjs'), `
import {EditorState} from '@codemirror/state';
import {getIndentation, indentUnit, StreamLanguage} from '@codemirror/language';
import {r} from '@codemirror/legacy-modes/mode/r';

const language = StreamLanguage.define(r);
function indents(state) {
    return Array.from({length: state.doc.lines}, (_, i) => getIndentation(state, state.doc.line(i + 1).from));
}
const records = ${JSON.stringify(cases)}.map(([id, source, tabSize = 4, unit = 2]) => {
    const state = EditorState.create({doc: source, extensions: [
        language, EditorState.tabSize.of(tabSize), indentUnit.of(' '.repeat(unit)),
    ]});
    return {state, row: {id, source, tabSize, unit, indents: indents(state)}};
});
const [bmp, supplementary] = records;
let state = bmp.state;
const from = state.doc.toString().indexOf('β');
for (const [old, insert, expected] of [['β', '🧪', supplementary], ['🧪', 'β', bmp]]) {
    state = state.update({changes: {from, to: from + old.length, insert}}).state;
    if (state.doc.toString() !== expected.state.doc.toString() ||
        JSON.stringify(indents(state)) !== JSON.stringify(expected.row.indents)) {
        throw new Error('R indentation differs after edit: ' + expected.row.id);
    }
}
const output = records.map(({row}) => JSON.stringify(row)).join('\\n');
document.getElementById('result').textContent = encodeURIComponent(output);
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
    assert.ok(match, 'Chromium did not produce R indentation records');
    console.log(decodeURIComponent(match[1]));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
