// node lsp_utf16_workspace_edit.mjs <local npm archives> > lsp_utf16_workspace_edit.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const root = mkdtempSync(join(tmpdir(), 'lsp-utf16-workspace-edit-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const uri = name => `file:///memory/${name}`;
const [a, b, missing] = ['a', 'b', 'missing'].map(uri);
const edit = (line, from, to, newText) => ({range: {
    start: {line, character: from}, end: {line, character: to},
}, newText});
const encoded = edits => edits.map(({range, newText}) => ({range, newText: units(newText)}));
const doc = (uri, lines, separator) => ({uri, lines, separator});
const simple = [doc(a, ['alpha']), doc(b, ['bravo'])];

try {
    const {pins, install, installed, load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const pin = pins.get('@codemirror/lsp-client');
    assert.equal(pin.version, '6.3.1');
    const {url} = install(pin.name);
    // Expose the internal command body after archive verification. Do not
    // replace any code: only bypass the browser prompt and form submission.
    const entry = new URL('./workspace-edit-witness.mjs', url);
    writeFileSync(entry, readFileSync(url, 'utf8') + '\nexport {doRename};\n');
    const {LSPClient, LSPPlugin, doRename} = await import(entry);
    const {EditorState, Text} = await load('@codemirror/state');
    const cases = [
        {name: 'exact-units-and-composed-mapping', docs: [
            doc(a, ['alpha\r', 'x😀\ud800y', 'end'], '||'),
            doc(b, ['prefix', 'xx\r\nword', 'last']),
        ], updates: [
            {uri: b, from: 0, to: 0, insert: 'é\ud800', sync: true},
            {uri: b, from: 1, to: 1, insert: 'X\r\nY', sync: false},
        ], result: {changes: {
            [a]: [edit(2, 3, 3, '!'), edit(1, 2, 2, '\udc00'), edit(1, 2, 2, '||Y'),
                edit(1, 2, 3, '\ud800\r\n')],
            [b]: [edit(1, 4, 8, 'Z\r\n\udc00')],
        }}},
        {name: 'document-changes-only', docs: simple, result: {documentChanges: [
            {textDocument: {uri: b, version: 0}, edits: [edit(0, 0, 5, '\ud800')]},
            {textDocument: {uri: a, version: null}, edits: [edit(0, 0, 5, '\udc00')]},
        ]}},
        {name: 'skips-unopened-and-empty', docs: simple, result: {changes: {
            [a]: [edit(0, 0, 5, 'A')], [b]: [], [missing]: [edit(0, 0, 1, 'M')],
        }}},
        {name: 'touched-endpoint', docs: simple,
            updates: [{uri: b, from: 2, to: 2, insert: '!', sync: false}],
            result: {changes: {[a]: [edit(0, 0, 5, 'A')], [b]: [edit(0, 2, 4, 'B')]}}},
        {name: 'invalid-later-target', docs: simple, result: {changes: {
            [a]: [edit(0, 0, 5, 'A')], [b]: [edit(1, 0, 1, 'B')],
        }}},
        {name: 'column-past-stored-line', docs: [simple[0], doc(b, ['one', 'two'])],
            result: {changes: {[b]: [edit(0, 4, 5, 'B')]}}},
    ];
    const rows = [{package: `${pin.name}@${pin.version}`, integrity: pin.integrity}];
    for (const {name, docs, updates = [], result} of cases) {
        const client = new LSPClient();
        const plugins = [], views = new Map(), applied = [];
        let receive, request, settled;
        const withMapping = client.withMapping.bind(client);
        client.withMapping = fn => settled = withMapping(fn);
        const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
        try {
            await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
                const msg = JSON.parse(raw);
                if (msg.method === 'initialize') queueMicrotask(() => reply(msg.id, {
                    capabilities: {textDocumentSync: 2, renameProvider: true},
                }));
                else if (msg.method === 'textDocument/rename') request = msg;
            }}).initializing;
            for (const {uri, lines, separator} of docs) {
                const [spec] = client.plugin(uri, 'plaintext')[0];
                const view = {
                    state: EditorState.create({doc: Text.of(lines), selection: {anchor: 1},
                        extensions: separator === undefined ? [] : EditorState.lineSeparator.of(separator)}),
                    plugin(plugin) { return plugin === spec.value.plugin ? lsp : null; },
                    dispatch(spec) {
                        const tr = this.state.update(spec);
                        this.state = tr.state;
                        lsp.update({docChanged: tr.docChanged, changes: tr.changes});
                        if (tr.isUserEvent('rename')) {
                            const changes = [];
                            tr.changes.iterChanges((from, to, _, _2, insert) => {
                                changes.push([from, to, insert.toJSON().map(units)]);
                            }, true);
                            applied.push({uri, changes, lines: tr.newDoc.toJSON().map(units)});
                        }
                    },
                };
                const lsp = new LSPPlugin(view, spec.value.arg);
                plugins.push(lsp);
                views.set(uri, view);
            }
            doRename(views.get(a), 'renamed');
            await Promise.resolve();
            assert.equal(request?.method, 'textDocument/rename');
            for (const {uri, from, to, insert, sync} of updates) {
                views.get(uri).dispatch({changes: {from, to, insert}});
                if (sync) client.sync();
            }
            reply(request.id, result);
            let rejected = null;
            try { await settled; }
            catch (error) { rejected = error.name; }
            const changes = result.changes && Object.fromEntries(Object.entries(result.changes)
                .map(([uri, edits]) => [uri, encoded(edits)]));
            const documentChanges = result.documentChanges?.map(({textDocument, edits}) => ({textDocument, edits: encoded(edits)}));
            rows.push({name,
                docs: docs.map(d => ({...d, lines: d.lines.map(units)})),
                updates: updates.map(u => ({...u, insert: units(u.insert)})),
                result: {changes, documentChanges}, applied, rejected,
            });
        } finally {
            for (const lsp of plugins) lsp.destroy();
            client.disconnect();
        }
    }
    assert.deepEqual(rows.slice(1).map(({applied, rejected}) => [applied.map(d => d.uri), rejected]), [
        [[a, b], null], [[], null], [[a], null], [[a, b], null], [[a], 'RangeError'], [[b], null],
    ]);
    for (const row of rows) console.log(JSON.stringify(row));
    console.error(`Verified ${installed.size} pinned offline archives.`);
} finally {
    rmSync(root, {recursive: true, force: true});
}
