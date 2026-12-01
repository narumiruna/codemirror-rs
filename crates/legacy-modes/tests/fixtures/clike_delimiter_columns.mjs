// Replay: bwrap --unshare-net --dev-bind / / -- node crates/legacy-modes/tests/fixtures/clike_delimiter_columns.mjs <archive directory> [chrome-headless-shell]
import assert from 'node:assert/strict';
import {execFile} from 'node:child_process';
import {existsSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {createServer} from 'node:http';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {promisify} from 'node:util';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

function collect(stock, {StringStream}, {EditorState}, {StreamLanguage, getIndentation, indentUnit}) {
    const encode = new TextEncoder();
    const edit = scalar => `f("${scalar}", inner(1,\r\n2\r\n)\r\n);`;
    const cases = [
        ['edit-bmp', edit('β')],
        ['edit-supplementary', edit('🧪')],
        ['tab-absorbs-width', 'f("🧪",\tinner(1,\n2\n)\n);'],
        ['tab-crosses-stop', 'f("🧪x",\tinner(1,\n2\n)\n);'],
        ['wide-tabs', '\tf("🧪😺", inner(1,\n2\n)\n);', 8, 3],
        ['square', 'f("🧪", values[1,\n2\n]\n);'],
        ['brace', 'f("🧪", {1,\n2\n}\n);'],
        ['unaligned', 'f("🧪", inner(\n1\n)\n);'],
    ];
    const {clike, ...exports} = stock;
    const modes = {...exports, default: clike({}), unalignedCalls: clike({dontAlignCalls: true, statementIndentUnit: 3})};
    return cases.flatMap(([id, source, tabSize = 4, unit = 2]) => {
        const groups = new Map();
        for (const [name, parser] of Object.entries(modes)) {
            const makeState = doc => EditorState.create({doc, extensions: [
                StreamLanguage.define(parser), EditorState.tabSize.of(tabSize), indentUnit.of(' '.repeat(unit)),
            ]});
            const state = makeState(source);
            const indentsAt = state => Array.from({length: state.doc.lines}, (_, i) =>
                getIndentation(state, state.doc.line(i + 1).from));
            const widths = indentsAt(state);
            if (id === 'edit-supplementary') {
                const bmp = makeState(edit('β'));
                const from = bmp.doc.toString().indexOf('β');
                const changed = bmp.update({changes: {from, to: from + 1, insert: '🧪'}}).state;
                const repaired = changed.update({changes: {from, to: from + 2, insert: 'β'}}).state;
                if (JSON.stringify(indentsAt(changed)) !== JSON.stringify(widths) ||
                    JSON.stringify(indentsAt(repaired)) !== JSON.stringify(indentsAt(bmp))) {
                    throw new Error(`${name}: incremental indentation differs from fresh indentation`);
                }
            }
            const tokens = [], indents = [];
            const raw = parser.startState(unit);
            let offset = 0;
            for (const [i, segment] of source.split(/(?<=\n)/).entries()) {
                const line = segment.replace(/\r?\n$/, '');
                indents.push([offset, widths[i]]);
                const stream = new StringStream(line, tabSize, unit);
                while (!stream.eol()) {
                    stream.start = stream.pos;
                    const style = parser.token(stream, raw);
                    if (stream.pos <= stream.start || stream.pos > line.length) {
                        throw new Error(`${name}/${id}: invalid token range`);
                    }
                    tokens.push([offset + encode.encode(line.slice(0, stream.start)).length,
                        offset + encode.encode(line.slice(0, stream.pos)).length, style ?? null]);
                }
                offset += encode.encode(segment).length;
            }
            const key = JSON.stringify([indents, tokens]);
            if (!groups.has(key)) groups.set(key, {id, source, tabSize, unit, modes: [], indents, tokens});
            groups.get(key).modes.push(name);
        }
        return [...groups.values()];
    });
}

async function inChromium(chrome, clikePath, installed, scratch, expected) {
    const routes = new Map([['/clike.mjs', readFileSync(clikePath)]]);
    const imports = {};
    for (const [name, {url}] of installed) {
        if (!url) continue;
        const path = `/pin/${name}.mjs`;
        imports[name] = path;
        routes.set(path, readFileSync(url));
    }
    routes.set('/probe.mjs', `
import * as clike from '/clike.mjs';
import * as stream from '@codemirror/streamparser';
import * as state from '@codemirror/state';
import * as language from '@codemirror/language';
const output = document.querySelector('output');
try {
    output.textContent = JSON.stringify((${collect})(clike, stream, state, language));
} catch (error) {
    output.textContent = error.message;
}
`);
    const page = `<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Legacy C-like delimiter columns</title>
<script type="importmap">${JSON.stringify({imports})}</script>
<script type="module" src="/probe.mjs"></script>
</head><body><main><h1>Legacy C-like delimiter columns</h1><output>Pending</output></main></body></html>`;
    const server = createServer((req, res) => {
        if (req.url === '/') res.writeHead(200, {'Content-Type': 'text/html;charset=utf-8'}).end(page);
        else if (routes.has(req.url)) res.writeHead(200, {'Content-Type': 'text/javascript;charset=utf-8'}).end(routes.get(req.url));
        else res.writeHead(404).end();
    });
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    try {
        const {stdout} = await promisify(execFile)(chrome, [
            '--headless', '--ozone-platform=headless', '--disable-background-networking', '--no-first-run',
            '--disable-component-update', '--disable-sync', '--no-proxy-server',
            `--user-data-dir=${join(scratch, 'profile')}`, '--dump-dom', '--virtual-time-budget=4000',
            `http://127.0.0.1:${server.address().port}`,
        ], {timeout: 15000});
        const result = stdout.match(/<output>(.*?)<\/output>/s)?.[1];
        assert.equal(result, JSON.stringify(expected), 'Chromium replay differs from Node replay');
        console.error(`Chromium agreed on all ${expected.reduce((n, row) => n + row.modes.length, 0)} cases.`);
    } finally {
        server.close();
    }
}

assert.ok(process.argv.length === 3 || process.argv.length === 4, 'supply pinned npm archives and optionally Chromium');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-clike-delimiter-columns.'));
try {
    const {pins, install, installed, load} = pinnedModules(archives, scratch);
    // Reject a missing archive before the shared loader can attempt a download.
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser', '@codemirror/language',
        '@codemirror/state', '@codemirror/view', '@lezer/common', '@lezer/highlight', '@lezer/lr',
        '@marijn/find-cluster-break', 'crelt', 'style-mod', 'w3c-keyname']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const path = join(dirname(install('@codemirror/legacy-modes').path), 'mode', 'clike.js');
    const rows = collect(await import(pathToFileURL(path)), await load('@codemirror/streamparser'),
        await load('@codemirror/state'), await load('@codemirror/language'));
    if (process.argv[3]) await inChromium(resolve(process.argv[3]), path, installed, scratch, rows);
    for (const row of rows) console.log(JSON.stringify(row));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
