// node lsp_utf16_rename.mjs <local npm archives> > lsp_utf16_rename.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const root = mkdtempSync(join(tmpdir(), 'lsp-utf16-rename-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const [a, b, missing] = ['a', 'b', 'missing'].map(name => `file:///memory/${name}`);
const edit = (line, from, to, newText) => ({range: {
    start: {line, character: from}, end: {line, character: to},
}, newText});
const encodeEdits = edits => edits.map(e => ({...e, newText: units(e.newText)}));
const docs = [
    {uri: a, lines: ['before\r', '😀\ud800\r\nx-y  !'], separator: '||'},
    {uri: b, lines: ['😀bravo']},
];
const caret = 15; // Stored line 1, column 7, immediately before y.
const name = '\ud800😀"\\\n\t\u0000\udc00||z\r';
const originEdit = edit(1, 5, 8, name);
const cases = [
    {case: 'exact', updates: [
        {uri: a, from: 0, to: 0, insert: 'P||', sync: true},
        {uri: b, from: 0, to: 0, insert: '\udc00', sync: true},
        {uri: b, from: 1, to: 1, insert: '!', sync: false},
    ], reply: {changes: {[a]: [originEdit], [b]: [edit(0, 1, 2, '\ud800\r\n\udc00')]}}},
    // The reply omits the source. The changed dash was a word character
    // only under the editor's rule at the requested caret.
    {case: 'touched-query', updates: [{uri: a, from: 14, to: 15, insert: '!', sync: true}],
        reply: {changes: {[b]: [edit(0, 2, 7, name)]}}},
    {case: 'touched-target', updates: [{uri: b, from: 2, to: 2, insert: '?', sync: false}],
        reply: {changes: {[a]: [originEdit], [b]: [edit(0, 2, 7, name)]}}},
    {case: 'unknown-target', reply: {changes: {[a]: [originEdit], [missing]: [edit(0, 0, 1, name)]}}},
    {case: 'document-changes', reply: {documentChanges: [
        {textDocument: {uri: b, version: 0}, edits: [edit(0, 2, 7, name)]},
    ]}},
    {case: 'null', docs: [{uri: a, lines: ['😀z']}], caret: 1, wordChars: '\ude00', name: '', reply: null},
    {case: 'no-word', caret: 17}, // Between the two spaces.
];

try {
    const {pins, install, installed, load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const pin = pins.get('@codemirror/lsp-client');
    assert.equal(pin.version, '6.3.1');
    // Export the internal command from the verified bundle. This bypasses
    // only the rename prompt. The plugin, workspace and transport run as shipped.
    const {url} = install(pin.name);
    const entry = new URL('./rename-witness.mjs', url);
    writeFileSync(entry, readFileSync(url, 'utf8') + '\nexport {doRename};\n');
    const {LSPClient, LSPPlugin, doRename} = await import(entry);
    const {EditorState, Text} = await load('@codemirror/state');
    const rows = [{package: `${pin.name}@${pin.version}`, integrity: pin.integrity}];
    for (const sample of cases) {
        const {docs: files = docs, caret: at = caret, wordChars = '-', name: newName = name,
            updates = [], reply} = sample;
        const client = new LSPClient();
        const plugins = [], views = new Map(), dispatched = [];
        let receive, request, settled;
        const deliver = (id, result) => {
            const raw = JSON.stringify({jsonrpc: '2.0', id, result});
            receive(raw);
            return JSON.parse(raw).result;
        };
        const withMapping = client.withMapping.bind(client);
        client.withMapping = fn => settled = withMapping(fn);
        try {
            await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
                const msg = JSON.parse(raw);
                if (msg.method === 'initialize') queueMicrotask(() => deliver(msg.id, {
                    capabilities: {textDocumentSync: 2, renameProvider: true},
                }));
                else if (msg.method === 'textDocument/rename') {
                    assert.equal(raw, JSON.stringify(msg));
                    assert.equal(request, undefined);
                    request = msg;
                }
            }}).initializing;
            for (const {uri, lines, separator} of files) {
                const [spec] = client.plugin(uri, 'plaintext')[0];
                const view = {
                    state: EditorState.create({doc: Text.of(lines), selection: {anchor: uri === a ? at : 0},
                        extensions: [
                            separator === undefined ? [] : EditorState.lineSeparator.of(separator),
                            EditorState.languageData.of((_, pos) => pos === at ? [{wordChars}] : []),
                        ]}),
                    plugin(plugin) { return plugin === spec.value.plugin ? lsp : null; },
                    dispatch(spec) {
                        const tr = this.state.update(spec);
                        this.state = tr.state;
                        lsp.update({docChanged: tr.docChanged, changes: tr.changes});
                        if (tr.isUserEvent('rename')) {
                            const changes = [];
                            tr.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                                changes.push([from, to, insert.toJSON().map(units)]);
                            }, true);
                            dispatched.push({uri, changes, lines: tr.newDoc.toJSON().map(units)});
                        }
                    },
                };
                const lsp = new LSPPlugin(view, spec.value.arg);
                plugins.push(lsp);
                views.set(uri, view);
            }
            const outcome = doRename(views.get(a), newName);
            await Promise.resolve();
            let response = null, responseJSON = null;
            if (reply === undefined) {
                assert.equal(outcome, false);
                assert.equal(request, undefined);
            } else {
                assert.equal(request?.method, 'textDocument/rename');
                assert.equal(request.params.newName, newName);
                for (const {uri, from, to, insert, sync} of updates) {
                    views.get(uri).dispatch({changes: {from, to, insert}});
                    if (sync) client.sync();
                }
                const wire = deliver(request.id, reply);
                responseJSON = JSON.stringify(wire);
                await settled;
                if (wire?.changes) response = {changes: Object.fromEntries(Object.entries(wire.changes)
                    .map(([uri, edits]) => [uri, encodeEdits(edits)]))};
                if (wire?.documentChanges) response = {documentChanges: wire.documentChanges
                    .map(({textDocument, edits}) => ({textDocument, edits: encodeEdits(edits)}))};
            }
            rows.push({case: sample.case,
                docs: files.map(d => ({...d, lines: d.lines.map(units)})),
                caret: at, wordChars: units(wordChars), name: units(newName),
                request: request ? {method: request.method, params: JSON.stringify(request.params)} : null,
                updates: updates.map(u => ({...u, insert: units(u.insert)})),
                response, responseJSON, dispatched,
            });
        } finally {
            for (const lsp of plugins) lsp.destroy();
            client.disconnect();
        }
    }
    assert.deepEqual(rows.slice(1).map(row => row.dispatched.map(d => d.uri)), [
        [a, b], [b], [a, b], [a], [], [], [],
    ]);
    for (const row of rows) console.log(JSON.stringify(row));
    console.error(`Verified ${installed.size} pinned offline archives.`);
} finally {
    rmSync(root, {recursive: true, force: true});
}
