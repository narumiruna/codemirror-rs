// Offline replay: node crates/legacy-modes/tests/fixtures/fcl_indent_columns.mjs <archive directory> <chrome-headless-shell>
// Pass FCL samples to EditorState as text. Do not execute them.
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
const scratch = mkdtempSync(join(tmpdir(), 'legacy-fcl-indent.'));
try {
    const {pins, install, installed} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    assert.equal(pins.get('@codemirror/legacy-modes').version, '6.5.5');
    assert.equal(pins.get('@codemirror/language').version, '6.13.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const mode = join(dirname(install('@codemirror/legacy-modes').path), 'mode/fcl.js');
    install('@codemirror/language');
    const imports = Object.fromEntries([...installed].flatMap(([name, {url}]) =>
        url ? [[name, url.href]] : []));
    imports['@codemirror/legacy-modes/mode/fcl'] = pathToFileURL(mode).href;

    const editSource = scalar => `FUNCTION_BLOCK ${scalar} FUZZIFY speed\r\nTERM low := 0;\r\nend_fuzzify\r\nend_function_block`;
    const cases = [
        ['edit-bmp', editSource('β')],
        ['edit-supplementary', editSource('🧪')],
        ['same-tab-stop', '🧪\tfuzzify speed\nterm low := 0;\nend_fuzzify'],
        ['next-tab-stop', 'name 🧪 \tfuzzify speed\nterm low := 0;\nend_fuzzify', 8, 3],
        ['unaligned', '\t🧪 fuzzify (* comment *)\nterm low := 0;\nend_fuzzify', 8, 3],
        ['comment-state', '🧪 fuzzify speed\n(* comment\nstill a comment *)\nend_fuzzify'],
    ];
    const html = join(scratch, 'capture.html');
    writeFileSync(html, `<!doctype html>
<html lang="en"><meta charset="utf-8"><title>FCL indentation capture</title>
<pre id="result"></pre>
<script type="importmap">${JSON.stringify({imports}).replaceAll('<', '\\u003c')}</script>
<script type="module" src="capture.mjs"></script>`);
    writeFileSync(join(scratch, 'capture.mjs'), `
import {EditorState} from '@codemirror/state';
import {getIndentation, indentUnit, StreamLanguage} from '@codemirror/language';
import {fcl} from '@codemirror/legacy-modes/mode/fcl';

const language = StreamLanguage.define(fcl);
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
        throw new Error('FCL indentation differs after edit: ' + expected.row.id);
    }
}
const output = records.map(({row}) => JSON.stringify(row)).join('\\n');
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
    assert.ok(match, 'Chromium did not produce FCL indentation records');
    console.log(decodeURIComponent(match[1]));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
