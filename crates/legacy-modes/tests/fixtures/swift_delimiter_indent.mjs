// Replay offline: node crates/legacy-modes/tests/fixtures/swift_delimiter_indent.mjs <archive directory> <chrome-headless-shell>
// Swift samples are only text passed to EditorState.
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
const scratch = mkdtempSync(join(tmpdir(), 'legacy-swift-indent.'));
try {
    const {pins, install, installed} = pinnedModules(archives, scratch);
    // Require the entire archive set before install to prevent downloads.
    for (const [name, {version}] of pins) {
        const file = `${name.split('/').at(-1)}-${version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    assert.equal(pins.get('@codemirror/legacy-modes').version, '6.5.5');
    assert.equal(pins.get('@codemirror/language').version, '6.13.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const legacyRoot = dirname(install('@codemirror/legacy-modes').path);
    install('@codemirror/language');
    const swift = pathToFileURL(join(legacyRoot, 'mode', 'swift.js')).href;
    const imports = Object.fromEntries([...installed].flatMap(([name, {url}]) =>
        url ? [[name, url.href]] : []));
    const edit = prefix => `// before\r\n\touter("${prefix}", inner(first,\r\nnext,\r\n),\r\n)\r\nlet done = true`;
    const cases = [
        ['edit-bmp', edit('β')],
        ['edit-supplementary', edit('🧪')],
        ['aligned-bracket', 'outer("🧪😺", [first,\nnext,\n],\n)\nlet done = true'],
        ['aligned-brace', 'outer("🧪", { first in\nnext\n},\n)\nlet done = true'],
        ['tab-absorbs-width', 'f("🧪",\tg(first,\nnext,\n),\n)'],
        ['tab-crosses-stop', 'f("🧪", \tg(first,\nnext,\n),\n)'],
        ['wide-tab-crosses-stop', 'f("🧪", \tg(first,\nnext,\n),\n)', 8, 3],
        ['unmatched-opener-at-line-end', 'outer("🧪", inner(\nnext\n),\n)'],
        ['comment-does-not-align', 'outer("🧪", inner( // comment\nnext\n),\n)'],
        ['supplementary-after-opener', 'outer("🧪",\nnext,\n)'],
    ];
    const html = join(scratch, 'capture.html');
    writeFileSync(html, `<!doctype html><meta charset="utf-8"><pre id="result"></pre>
<script type="importmap">${JSON.stringify({imports}).replaceAll('<', '\\u003c')}</script>
<script type="module" src="capture.mjs"></script>`);
    writeFileSync(join(scratch, 'capture.mjs'), `
import {EditorState} from '@codemirror/state';
import {getIndentation, indentUnit, StreamLanguage} from '@codemirror/language';
import {swift} from ${JSON.stringify(swift)};

const language = StreamLanguage.define(swift);
function indentation(state) {
    const indents = [];
    for (let number = 1; number <= state.doc.lines; number++) {
        indents.push(getIndentation(state, state.doc.line(number).from));
    }
    return indents;
}
const records = ${JSON.stringify(cases)}.map(([id, source, tabSize = 4, unit = 2]) => {
    const state = EditorState.create({doc: source, extensions: [
        language, EditorState.tabSize.of(tabSize), indentUnit.of(' '.repeat(unit)),
    ]});
    return {state, record: {id, source, tabSize, unit, indents: indentation(state)}};
});
const [bmp, supplementary] = records;
let state = bmp.state;
const from = state.doc.toString().indexOf('β');
for (const [old, insert, expected] of [['β', '🧪', supplementary], ['🧪', 'β', bmp]]) {
    state = state.update({changes: {from, to: from + old.length, insert}}).state;
    if (state.doc.toString() !== expected.state.doc.toString() ||
        !indentation(state).every((value, i) => value === expected.record.indents[i])) {
        throw new Error('Swift indentation differs after edit: ' + expected.record.id);
    }
}
const output = records.map(({record}) => JSON.stringify(record)).join('\\n');
document.getElementById('result').replaceChildren(encodeURIComponent(output));
`);
    const dom = execFileSync(chromium, [
        '--headless', '--disable-background-networking', '--disable-dev-shm-usage',
        '--allow-file-access-from-files', `--user-data-dir=${join(scratch, 'profile')}`,
        '--dump-dom', pathToFileURL(html).href,
    ], {encoding: 'utf8', timeout: 15_000, env: {
        ...process.env,
        XDG_CONFIG_HOME: join(scratch, 'config'),
        XDG_CACHE_HOME: join(scratch, 'cache'),
    }});
    const match = dom.match(/<pre id="result">([^<]+)<\/pre>/);
    assert.ok(match, 'Chromium did not produce indentation records');
    console.log(decodeURIComponent(match[1]));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
