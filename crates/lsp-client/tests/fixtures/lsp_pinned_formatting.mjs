// node lsp_pinned_formatting.mjs <local npm archives> > lsp_pinned_formatting.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'lsp-pinned-formatting-'));
const uri = 'file:///memory/pinned-formatting.txt';
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {pins, load} = pinnedModules(archives, scratch, {offline: true});
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {LSPClient, LSPPlugin, formatDocument} = await load('@codemirror/lsp-client');
    const {EditorState, Text} = await load('@codemirror/state');
    const {indentUnit} = await load('@codemirror/language');
    const edit = (line, from, to, newText) => ({range: {start: {line, character: from}, end: {line, character: to}}, newText});
    const change = (from, to, insert) => ({from, to, insert});
    for (const {name, lines, raw, updates, edits, sync = false, later, unitOnly = false, indent = '  ', advertised = true} of [
        {name: 'two tabs without advertised capability', indent: '\t\t', advertised: false, unitOnly: true,
            lines: ['abc😀def'], updates: [], edits: [edit(0, 5, 6, 'X')]},
        {name: 'identity', lines: ['abcdefg'], updates: [], edits: [edit(0, 2, 4, 'XY')]},
        {name: 'mapped-twice', lines: ['abcdefg'], updates: [change(0, 0, '!')], edits: [edit(0, 2, 4, 'XY')]},
        {name: 'mapped-twice-after-sync', lines: ['abcdefg'], updates: [change(0, 0, '!')], sync: true, edits: [edit(0, 2, 4, 'XY')]},
        {name: 'mapped-range-touches-edit', lines: ['abcdefghij'], updates: [change(0, 0, '!!'), change(4, 4, '?')], edits: [edit(0, 1, 3, 'XY'), edit(0, 7, 8, 'Z')]},
        {name: 'mapped-through-stored-breaks', lines: ['😀first\r', 'é\r\nabcdefghi', 'tail'], updates: [change(0, 0, 'π||A')], edits: [edit(1, 3, 5, 'X||Y\r\n')]},
        {name: 'mapped-through-raw-crlf', raw: 'aa\r\nabcdefghi\r\nend', updates: [change(0, 0, '😀\r\n')], edits: [edit(1, 2, 4, 'X')]},
        {name: 'mapped-in-surrogate-interior', lines: ['za😀bcdefghi'], updates: [change(0, 1, '')], edits: [edit(0, 4, 6, 'XY')]},
        {name: 'second-map-outside-original', lines: ['abcdefgh'], updates: [change(0, 0, '!!')], edits: [edit(0, 7, 8, 'X')]},
        {name: 'split-pair reply and custom breaks', lines: ['x😀\ud800y', 'tail'], updates: [],
            edits: [edit(0, 2, 3, '\udc00||first\r\n'), edit(1, 0, 1, '\ud800')], unitOnly: true},
        {name: 'unsynced lone-surrogate edit and repeated mapping', lines: ['ab😀c\udc00ghijk'],
            updates: [change(0, 0, '\ud800')], edits: [edit(0, 1, 2, '\udc00')], unitOnly: true},
        {name: 'empty reply still dispatches', lines: ['\ud800😀'], updates: [], edits: [], unitOnly: true},
        {name: 'mapped twice through later sync and pending insert', lines: ['ab😀c\udc00ghijk', 'second'],
            updates: [change(0, 0, '\ud800')], sync: true, later: [change(1, 1, '\udc00')],
            edits: [edit(0, 1, 2, '\udc00||r')], unitOnly: true},
    ]) {
        const client = new LSPClient();
        const [spec] = client.plugin(uri, 'plaintext')[0];
        const formatRows = [];
        let receive, request, settled, formatDispatched = false;
        const view = {
            state: EditorState.create({doc: raw ?? Text.of(lines), extensions: [raw ? [] : EditorState.lineSeparator.of('||'), indentUnit.of(indent)]}),
            plugin(plugin) { return plugin === spec.value.plugin ? lsp : null; },
            dispatch(spec) {
                const tr = this.state.update(spec);
                this.state = tr.state;
                lsp.update({docChanged: tr.docChanged, changes: tr.changes});
                if (tr.isUserEvent('format')) {
                    formatDispatched = true;
                    tr.changes.iterChanges((from, to, _, _2, insert) => {
                        formatRows.push([from, to, insert.toJSON().map(units)]);
                    }, true);
                }
            },
        };
        const lsp = new LSPPlugin(view, spec.value.arg);
        const withMapping = client.withMapping.bind(client);
        client.withMapping = fn => settled = withMapping(fn);
        const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
        try {
            await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
                const message = JSON.parse(raw);
                if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities: {textDocumentSync: 2, ...(advertised ? {documentFormattingProvider: true} : {})}}));
                else if (message.method === 'textDocument/formatting') request = message;
            }}).initializing;
            assert(formatDocument(view));
            await Promise.resolve();
            assert(request);
            if (updates.length) view.dispatch({changes: updates});
            if (sync) client.sync();
            if (later) view.dispatch({changes: later});
            reply(request.id, edits);
            let rejected = false;
            try { await settled; }
            catch (error) {
                assert(error instanceof RangeError);
                rejected = true;
            }
            const output = {name, lines, raw, updates, edits, sync, params: request.params, rejected,
                replyJSON: JSON.stringify(edits), formatRows, result: view.state.doc.toJSON().map(units)};
            if (!advertised) Object.assign(output, {indent, advertised});
            if (unitOnly) Object.assign(output, {
                lines: lines.map(units),
                updates: updates.map(update => ({...update, insert: units(update.insert)})),
                later: later?.map(update => ({...update, insert: units(update.insert)})),
                edits: edits.map(edit => ({...edit, newText: units(edit.newText)})),
                unitOnly, formatDispatched,
            });
            console.log(JSON.stringify(output));
        } finally {
            lsp.destroy();
            client.disconnect();
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
